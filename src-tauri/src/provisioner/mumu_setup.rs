//! MuMu12 installer downloading, UAC installation, and Android 12 instance provisioning.
//!
//! Defaults to NetEase's official latest online installer API (`DEFAULT_MUMU_DL_API`, always
//! pulling the newest MuMu 6.x release) and launches it with UAC elevation. Explicit custom URLs
//! (`LEPAO_MUMU_URL` or `custom_url`) still support `/S` silent installation when `>= 80 MB`.

use super::http_download::{
    fetch_latest_mumu_version_label, installer_filename_from_url, stream_download_verified,
    DownloadVerifySpec,
};
use super::uac::run_installer_with_uac;
use super::{
    cache_root, decode_output, ProvisionResult, DEFAULT_MUMU_DL_API, MUMU_ANDROID12_SETTINGS,
    OFFLINE_INSTALLER_MIN_BYTES, ONLINE_BOOTSTRAP_MIN_BYTES, REQUIRED_ANDROID_VERSION,
};
use crate::mumu::{
    discover_mumu, hidden_command, parse_mumu_instances_json, select_preferred_instance,
    MumuInstanceInfo,
};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

/// Downloads the latest official MuMu installer (or an explicit custom URL if supplied).
pub fn download_mumu_installer(
    dest_dir: Option<&Path>,
    custom_url: Option<&str>,
    log_cb: &(dyn Fn(&str) + Sync),
) -> Result<PathBuf, String> {
    let target_dir = dest_dir
        .map(PathBuf::from)
        .unwrap_or_else(|| cache_root().join("installers"));

    let env_url = std::env::var("LEPAO_MUMU_URL").ok();
    let explicit_url = custom_url
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| env_url.as_deref().map(str::trim).filter(|s| !s.is_empty()))
        .map(str::to_string);

    if let Some(url) = explicit_url {
        let dest = target_dir.join(installer_filename_from_url(&url));
        log_cb(&format!("正在从指定地址下载 MuMu 安装器：{url}"));
        let spec = DownloadVerifySpec {
            url: &url,
            dest: &dest,
            prefer_direct: true,
            timeout_secs: 900,
            expected_magic: b"MZ",
            min_bytes: ONLINE_BOOTSTRAP_MIN_BYTES,
            expected_sha256: None,
            label: " MuMu 安装器",
        };
        let (saved, len) = stream_download_verified(&spec, log_cb)?;
        log_cb(&format!(
            "MuMu 安装器下载完成（{:.1} MB）：{}",
            len as f64 / 1_048_576.0,
            saved.display()
        ));
        return Ok(saved);
    }

    if let Some(latest_ver) = fetch_latest_mumu_version_label() {
        log_cb(&format!("检测到网易 MuMu 官网最新正式版：{latest_ver}"));
    }

    let latest_dest = target_dir.join("MuMuPlayer-Latest-Installer.exe");
    log_cb(&format!(
        "正在从网易官网最新通道下载 MuMu 安装引导器：{DEFAULT_MUMU_DL_API}"
    ));
    let spec = DownloadVerifySpec {
        url: DEFAULT_MUMU_DL_API,
        dest: &latest_dest,
        prefer_direct: true,
        timeout_secs: 300,
        expected_magic: b"MZ",
        min_bytes: ONLINE_BOOTSTRAP_MIN_BYTES,
        expected_sha256: None,
        label: "最新版 MuMu 官方安装引导器",
    };
    let (saved, len) = stream_download_verified(&spec, log_cb)?;
    log_cb(&format!(
        "最新版 MuMu 官方安装引导器下载完成（{:.1} MB）",
        len as f64 / 1_048_576.0
    ));
    Ok(saved)
}

/// Queries `MuMuManager.exe info -v all` and parses the instance list.
fn list_mumu_instances(manager_path: &Path) -> Vec<MumuInstanceInfo> {
    let Ok(output) = hidden_command(manager_path).args(["info", "-v", "all"]).output() else {
        return Vec::new();
    };
    let (stdout, _) = decode_output(&output);
    parse_mumu_instances_json(&stdout)
}

/// Returns true if `inst` matches Android 12 (or has an empty version string).
fn is_android12_compat(inst: &MumuInstanceInfo) -> bool {
    inst.android_version.starts_with(REQUIRED_ANDROID_VERSION) || inst.android_version.trim().is_empty()
}

/// Creates a new Android 12 MuMu instance and polls until it appears in `MuMuManager info`.
fn create_android12_instance(
    manager_path: &Path,
    before: &HashSet<u32>,
) -> Result<MumuInstanceInfo, String> {
    let mut out = hidden_command(manager_path)
        .args(["create", "--version", REQUIRED_ANDROID_VERSION])
        .output()
        .map_err(|e| format!("调用 MuMuManager create 失败: {e}"))?;
    if !out.status.success() {
        out = hidden_command(manager_path)
            .args(["create"])
            .output()
            .map_err(|e| format!("调用 MuMuManager create 失败: {e}"))?;
    }
    if !out.status.success() {
        let (stdout, stderr) = decode_output(&out);
        return Err(format!("创建 Android 12 实例失败：{}", format!("{stderr}{stdout}").trim()));
    }

    for _ in 0..30 {
        let current = list_mumu_instances(manager_path);
        if let Some(fresh) = current
            .into_iter()
            .find(|i| !before.contains(&i.index) && is_android12_compat(i))
        {
            return Ok(fresh);
        }
        thread::sleep(Duration::from_secs(2));
    }
    Err("自动创建 Android 12 实例超时，请在 MuMu 多开器手动新建 Android 12 实例".to_string())
}

/// Boots instance `idx` if not already running, waits for `sys.boot_completed`, and locks portrait orientation.
fn boot_and_lock_portrait(
    manager_path: &Path,
    adb_path: Option<&Path>,
    idx: u32,
    serial: &mut String,
    log_cb: &(dyn Fn(&str) + Sync),
) {
    let idx_str = idx.to_string();
    let started = list_mumu_instances(manager_path)
        .iter()
        .find(|i| i.index == idx)
        .is_some_and(|i| i.is_android_started);

    if !started {
        log_cb(&format!("正在启动 Android 12 实例 #{idx}（首次开机约需 20~60 秒）…"));
        let _launch_out = hidden_command(manager_path).args(["control", "-v", &idx_str, "launch"]).output();
        let deadline = Instant::now() + Duration::from_secs(180);
        while Instant::now() < deadline {
            let cur = list_mumu_instances(manager_path);
            if let Some(running) = cur.iter().find(|i| i.index == idx && i.is_android_started) {
                if running.adb_port > 0 {
                    *serial = format!("{}:{}", running.adb_host_ip, running.adb_port);
                }
                break;
            }
            thread::sleep(Duration::from_secs(3));
        }
    }

    let Some(adb) = adb_path.filter(|p| p.is_file()) else { return; };
    let _conn_out = hidden_command(adb).args(["connect", serial.as_str()]).output();
    for _ in 0..40 {
        if let Ok(cp) = hidden_command(adb)
            .args(["-s", serial.as_str(), "shell", "getprop", "sys.boot_completed"])
            .output()
        {
            if cp.status.success() && decode_output(&cp).0.trim() == "1" {
                break;
            }
        }
        thread::sleep(Duration::from_secs(2));
    }
    for key in ["accelerometer_rotation", "user_rotation"] {
        let _rot_out = hidden_command(adb)
            .args(["-s", serial.as_str(), "shell", "settings", "put", "system", key, "0"])
            .output();
    }
}

/// Ensures an Android 12 instance exists, applies standard settings, and optionally boots it.
fn configure_mumu_android12(
    manager_path: &Path,
    adb_path: Option<&Path>,
    boot: bool,
    log_cb: &(dyn Fn(&str) + Sync),
) -> Result<(u32, String, String), String> {
    let instances = list_mumu_instances(manager_path);
    let inst = match select_preferred_instance(&instances, REQUIRED_ANDROID_VERSION, None)
        .filter(is_android12_compat)
    {
        Some(c) => {
            log_cb(&format!("检测到可用 Android 12 实例 #{}（{}）", c.index, c.name));
            c
        }
        None => {
            log_cb("未发现 Android 12 实例，正在自动创建 Android 12 实例…");
            let before: HashSet<u32> = instances.iter().map(|i| i.index).collect();
            create_android12_instance(manager_path, &before)?
        }
    };

    let was_running = inst.is_android_started || inst.is_process_started;
    let idx = inst.index;
    let idx_str = idx.to_string();
    for (key, val) in MUMU_ANDROID12_SETTINGS {
        let _set_out = hidden_command(manager_path)
            .args(["setting", "-v", &idx_str, "--key", key, "--value", val])
            .output();
    }
    log_cb(&format!(
        "已对实例 #{idx} 应用 Android 12 规范配置（DirectX 渲染模式 / 关闭 ROOT / 关闭自动旋转 / 1080×1920 竖屏）"
    ));
    if was_running {
        log_cb("提示：该实例当前正在运行，若此前为 Vulkan 渲染模式，重启一次模拟器即可生效 DirectX 模式（兼容微信）。");
    }

    let mut serial = if inst.adb_port > 0 {
        format!("{}:{}", inst.adb_host_ip, inst.adb_port)
    } else {
        format!("127.0.0.1:{}", 16384 + idx * 32)
    };

    if boot {
        boot_and_lock_portrait(manager_path, adb_path, idx, &mut serial, log_cb);
    }

    let ver = if inst.android_version.is_empty() {
        "12.0".to_string()
    } else {
        inst.android_version
    };
    Ok((idx, ver, serial))
}

/// Downloads and runs the MuMu12 installer with UAC elevation, then polls for `MuMuManager.exe`.
fn install_mumu_via_uac(
    custom_url: Option<&str>,
    log_cb: &(dyn Fn(&str) + Sync),
) -> Result<(crate::mumu::MumuDiscovery, PathBuf), String> {
    let installer = download_mumu_installer(None, custom_url, log_cb)?;
    let is_offline_full = std::fs::metadata(&installer)
        .map(|m| m.len() >= OFFLINE_INSTALLER_MIN_BYTES)
        .unwrap_or(false);

    if is_offline_full {
        log_cb(&format!(
            "正在请求管理员权限静默安装 MuMu 模拟器 12（请在弹出的 Windows 授权框点「是」，约需 1~3 分钟）：{}",
            installer.display()
        ));
        let code = run_installer_with_uac(&installer, "/S", Duration::from_secs(600))?;
        if code != 0 && code != 3010 {
            log_cb(&format!("静默安装返回状态码 {code}，尝试以可视化安装界面重试…"));
            let _ui_code = run_installer_with_uac(&installer, "", Duration::from_secs(900))?;
        }
    } else {
        log_cb("已拉起最新版官方 MuMu 安装引导器：请在弹出的 Windows 授权框点「是」，并在安装窗口点击「快速安装」，本程序正在后台自动等待安装完成并配置 Android 12 (DirectX 模式)…");
        let _ui_code = run_installer_with_uac(&installer, "", Duration::from_secs(900))?;
    }

    for _ in 0..90 {
        let disc = discover_mumu(REQUIRED_ANDROID_VERSION);
        if disc.manager.is_some() {
            return Ok((disc, installer));
        }
        thread::sleep(Duration::from_secs(2));
    }
    Ok((discover_mumu(REQUIRED_ANDROID_VERSION), installer))
}

/// Discovers or installs MuMu12, provisions an Android 12 instance, and returns connection details.
pub fn install_and_configure_mumu(
    custom_url: Option<&str>,
    download_if_missing: bool,
    boot: bool,
    log_cb: impl Fn(&str) + Sync,
) -> Result<ProvisionResult, String> {
    let mut disc = discover_mumu(REQUIRED_ANDROID_VERSION);
    let mut downloaded_installer: Option<PathBuf> = None;

    if disc.manager.is_none() {
        if !download_if_missing {
            return Err("未检测到 MuMu 模拟器且未开启自动下载".to_string());
        }
        let (fresh_disc, installer) = install_mumu_via_uac(custom_url, &log_cb)?;
        disc = fresh_disc;
        downloaded_installer = Some(installer);
    }

    let manager_path = disc.manager.ok_or_else(|| {
        "安装程序已退出，但在默认路径与注册表中仍未检测到 MuMuManager.exe；若安装到了自定义目录，请先打开一次 MuMu 模拟器后再点击「重连」或「一键配 MuMu12」"
            .to_string()
    })?;
    let adb_path = disc.adb;
    let (vm_index, android_version, serial) =
        configure_mumu_android12(&manager_path, adb_path.as_deref(), boot, &log_cb)?;

    Ok(ProvisionResult {
        vm_index,
        android_version,
        serial,
        manager_path,
        adb_path,
        downloaded_installer,
    })
}
