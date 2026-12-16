//! SHA-256 verified Lepao APK discovery, multi-source download, ADB installation, and anti-auto-update protection.
//!
//! Builds prioritized download sources using Windows `Internet Settings` proxy detection
//! (GitHub release origins first when proxied; direct domestic mirrors first when unproxied),
//! with every download cryptographically gated by `EXPECTED_APK_SHA256`.

use super::http_download::{stream_download_verified, DownloadVerifySpec};
use super::{
    cache_root, decode_output, sha256_file, AntiUpdateStatus, EXPECTED_APK_FILENAME,
    EXPECTED_APK_PACKAGE, EXPECTED_APK_SHA256, EXPECTED_APK_VERSION_CODE, EXPECTED_APK_VERSION_NAME,
    KNOWN_APP_STORE_PACKAGES, LEPAO_APK_DIRECT_MIRRORS, LEPAO_APK_MIN_BYTES, LEPAO_APK_ORIGIN_URLS,
};
use crate::mumu::hidden_command;
use crate::storage::detect_system_proxy_url;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// Appends `02-安装包` candidate paths from `parent` and its immediate subdirectories.
fn collect_sibling_installers(parent: &Path, out: &mut Vec<PathBuf>) {
    out.push(parent.join("02-安装包").join(EXPECTED_APK_FILENAME));
    let Ok(entries) = std::fs::read_dir(parent) else { return; };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            out.push(p.join("02-安装包").join(EXPECTED_APK_FILENAME));
        }
    }
}

/// Collects candidate APK paths relative to the current executable, working directory, and user caches.
fn collect_standard_apk_candidates(candidates: &mut Vec<PathBuf>) {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join(EXPECTED_APK_FILENAME));
            candidates.push(dir.join("02-安装包").join(EXPECTED_APK_FILENAME));
            if let Some(parent) = dir.parent() {
                candidates.push(parent.join("02-安装包").join(EXPECTED_APK_FILENAME));
                if let Some(grand) = parent.parent() {
                    collect_sibling_installers(grand, candidates);
                }
            }
        }
    }

    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd.join(EXPECTED_APK_FILENAME));
        candidates.push(cwd.join("02-安装包").join(EXPECTED_APK_FILENAME));
        if let Some(parent) = cwd.parent() {
            collect_sibling_installers(parent, candidates);
            if let Some(grand) = parent.parent() {
                collect_sibling_installers(grand, candidates);
            }
        }
    }

    candidates.push(cache_root().join("apks").join(EXPECTED_APK_FILENAME));
    if let Some(base) = directories::BaseDirs::new() {
        let dot_cache = base.home_dir().join(".cache");
        for app in ["lepao-killer", "schoolrun-killer", "budao-lepao"] {
            candidates.push(dot_cache.join(app).join("apks").join(EXPECTED_APK_FILENAME));
        }
    }
}

/// Searches standard local paths for the locked `EXPECTED_APK_SHA256` Lepao APK.
pub fn find_local_lepao_apk(extra_dirs: &[PathBuf]) -> Option<PathBuf> {
    find_local_lepao_apk_with_sha256(extra_dirs, EXPECTED_APK_SHA256)
}

/// Searches `extra_dirs` and standard local paths for an APK matching `expected_sha256`.
pub fn find_local_lepao_apk_with_sha256(
    extra_dirs: &[PathBuf],
    expected_sha256: &str,
) -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    for d in extra_dirs {
        if d.is_dir() {
            candidates.push(d.join(EXPECTED_APK_FILENAME));
            candidates.push(d.join("02-安装包").join(EXPECTED_APK_FILENAME));
        } else {
            candidates.push(d.clone());
        }
    }
    collect_standard_apk_candidates(&mut candidates);

    let expected_lower = expected_sha256.trim().to_ascii_lowercase();
    let mut seen: HashSet<PathBuf> = HashSet::new();
    for cand in candidates {
        if !cand.is_file() {
            continue;
        }
        let canon = std::fs::canonicalize(&cand).unwrap_or_else(|_| cand.clone());
        if !seen.insert(canon.clone()) {
            continue;
        }
        if sha256_file(&canon).is_ok_and(|digest| digest == expected_lower) {
            return Some(canon);
        }
    }
    None
}

/// Builds prioritized `(url, prefer_direct, label)` download sources according to proxy availability.
pub fn build_lepao_apk_download_sources(
    custom_url: Option<&str>,
    has_system_proxy: bool,
) -> Vec<(String, bool, String)> {
    let mut sources: Vec<(String, bool, String)> = Vec::new();
    let env_url = std::env::var("LEPAO_APK_URL").ok();
    if let Some(explicit) = custom_url
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| env_url.as_deref().map(str::trim).filter(|s| !s.is_empty()))
    {
        sources.push((explicit.to_string(), !has_system_proxy, "自定义指定源".to_string()));
    }

    let push_origins = |out: &mut Vec<(String, bool, String)>, direct: bool, tag: &str| {
        for (idx, &origin) in LEPAO_APK_ORIGIN_URLS.iter().enumerate() {
            out.push((origin.to_string(), direct, format!("GitHub 官方{tag} #{}", idx + 1)));
        }
    };
    let push_mirrors = |out: &mut Vec<(String, bool, String)>| {
        for (idx, &mirror) in LEPAO_APK_DIRECT_MIRRORS.iter().enumerate() {
            out.push((
                format!("{mirror}{}", LEPAO_APK_ORIGIN_URLS[0]),
                true,
                format!("国内直连加速节点 #{}", idx + 1),
            ));
        }
    };

    if has_system_proxy {
        push_origins(&mut sources, false, "发布源 (系统代理通道)");
        push_mirrors(&mut sources);
    } else {
        push_mirrors(&mut sources);
        push_origins(&mut sources, true, "直连源");
    }
    sources
}

/// Downloads the SHA-256-verified Lepao APK into `dest_dir` (or the default APK cache).
pub fn download_lepao_apk(
    dest_dir: Option<&Path>,
    custom_url: Option<&str>,
    log_cb: &(dyn Fn(&str) + Sync),
) -> Result<PathBuf, String> {
    let target_dir = dest_dir
        .map(PathBuf::from)
        .unwrap_or_else(|| cache_root().join("apks"));
    let dest = target_dir.join(EXPECTED_APK_FILENAME);

    if dest.is_file() {
        if sha256_file(&dest).is_ok_and(|d| d == EXPECTED_APK_SHA256) {
            log_cb(&format!("已复用缓存中 SHA-256 校验通过的步道乐跑 v4.3.1：{}", dest.display()));
            return Ok(dest);
        }
        let _rm_bad = std::fs::remove_file(&dest);
    }

    let has_proxy = detect_system_proxy_url().is_some();
    let sources = build_lepao_apk_download_sources(custom_url, has_proxy);
    let mut errors = Vec::new();

    for (url, prefer_direct, source_label) in sources {
        log_cb(&format!(
            "正在从「{source_label}」联网获取步道乐跑 v{EXPECTED_APK_VERSION_NAME} (175.3 MB)…"
        ));
        let spec = DownloadVerifySpec {
            url: &url,
            dest: &dest,
            prefer_direct,
            timeout_secs: 600,
            expected_magic: b"PK\x03\x04",
            min_bytes: LEPAO_APK_MIN_BYTES,
            expected_sha256: Some(EXPECTED_APK_SHA256),
            label: "步道乐跑 v4.3.1",
        };
        match stream_download_verified(&spec, log_cb) {
            Ok((saved, bytes_len)) => {
                log_cb(&format!(
                    "✔ 步道乐跑 v{EXPECTED_APK_VERSION_NAME} 下载完成（{:.1} MB）且 SHA-256 官方签名校验 100% 通过！",
                    bytes_len as f64 / 1_048_576.0
                ));
                return Ok(saved);
            }
            Err(err) => {
                log_cb(&format!("「{source_label}」未成功（{err}），自动尝试下一线路…"));
                errors.push(format!("{source_label}: {err}"));
            }
        }
    }

    Err(format!(
        "所有在线下载线路均未能完成步道乐跑 v4.3.1 拉取（{}）。请检查网络连接，或将 {} 手动放入程序同级目录。",
        errors.join("；"),
        EXPECTED_APK_FILENAME
    ))
}

/// Ensures the verified Lepao APK is available locally, downloading it if missing.
pub fn ensure_lepao_apk(
    extra_dirs: &[PathBuf],
    custom_url: Option<&str>,
    log_cb: &(dyn Fn(&str) + Sync),
) -> Result<(PathBuf, bool), String> {
    if custom_url.map(str::trim).filter(|s| !s.is_empty()).is_none() {
        if let Some(local) = find_local_lepao_apk(extra_dirs) {
            log_cb(&format!(
                "检测到本地已就绪的步道乐跑 v4.3.1 安装包（SHA-256 已验）：{}",
                local.display()
            ));
            return Ok((local, false));
        }
    }
    let downloaded = download_lepao_apk(None, custom_url, log_cb)?;
    Ok((downloaded, true))
}

/// Parses `versionCode=<N>` from `adb shell dumpsys package` output.
pub fn parse_version_code(dumpsys_output: &str) -> Option<u32> {
    for token in dumpsys_output.split_whitespace() {
        let Some(rest) = token.strip_prefix("versionCode=") else { continue; };
        if let Ok(v) = rest.parse::<u32>() {
            return Some(v);
        }
    }
    None
}

/// Queries the installed `versionCode` of `EXPECTED_APK_PACKAGE` via ADB.
fn adb_version_code(adb: &Path, serial: &str) -> Option<u32> {
    let out = hidden_command(adb)
        .args(["-s", serial, "shell", "dumpsys", "package", EXPECTED_APK_PACKAGE])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    parse_version_code(&decode_output(&out).0)
}

/// Inspects current anti-auto-update protections on the emulator for Lepao.
pub fn check_anti_auto_update(adb: &Path, serial: &str) -> AntiUpdateStatus {
    let ver = adb_version_code(adb, serial);
    let op_out = hidden_command(adb)
        .args([
            "-s", serial, "shell", "cmd", "appops", "get",
            EXPECTED_APK_PACKAGE, "REQUEST_INSTALL_PACKAGES",
        ])
        .output()
        .ok()
        .map(|o| decode_output(&o).0.trim().to_string())
        .unwrap_or_default();

    let op_lower = op_out.to_ascii_lowercase();
    let install_blocked = op_lower.contains("deny") || op_lower.contains("ignore");

    let auto_update_apps = hidden_command(adb)
        .args(["-s", serial, "shell", "settings", "get", "global", "auto_update_apps"])
        .output()
        .ok()
        .map(|o| decode_output(&o).0.trim().to_string())
        .unwrap_or_default();

    let version_locked = ver == Some(EXPECTED_APK_VERSION_CODE);
    AntiUpdateStatus {
        version_code: ver,
        version_locked,
        request_install_packages: if op_out.is_empty() { "unknown".to_string() } else { op_out },
        install_blocked,
        auto_update_apps,
        disabled_stores: Vec::new(),
        protected: version_locked && install_blocked,
    }
}

/// Applies appops, global settings, and app-store disable rules to prevent silent APK upgrades.
pub fn apply_anti_auto_update(adb: &Path, serial: &str) -> Result<AntiUpdateStatus, String> {
    let _appops_out = hidden_command(adb)
        .args([
            "-s", serial, "shell", "cmd", "appops", "set",
            EXPECTED_APK_PACKAGE, "REQUEST_INSTALL_PACKAGES", "deny",
        ])
        .output()
        .map_err(|e| format!("设置 REQUEST_INSTALL_PACKAGES 失败: {e}"))?;

    let _settings_out = hidden_command(adb)
        .args(["-s", serial, "shell", "settings", "put", "global", "auto_update_apps", "0"])
        .output()
        .map_err(|e| format!("设置 auto_update_apps 失败: {e}"))?;

    let pkgs_out = hidden_command(adb)
        .args(["-s", serial, "shell", "pm", "list", "packages"])
        .output()
        .map_err(|e| format!("列出已安装应用失败: {e}"))?;
    let installed: HashSet<String> = decode_output(&pkgs_out)
        .0
        .lines()
        .filter_map(|line| line.trim().strip_prefix("package:"))
        .map(|s| s.trim().to_string())
        .collect();

    let mut disabled_stores = Vec::new();
    for &pkg in KNOWN_APP_STORE_PACKAGES {
        if !installed.contains(pkg) {
            continue;
        }
        let Ok(res) = hidden_command(adb)
            .args(["-s", serial, "shell", "pm", "disable-user", "--user", "0", pkg])
            .output()
        else {
            continue;
        };
        if res.status.success() {
            disabled_stores.push(pkg.to_string());
        }
    }

    let mut status = check_anti_auto_update(adb, serial);
    status.disabled_stores = disabled_stores;
    Ok(status)
}

/// Pushes and installs `apk_path` via `adb install -r` (plus `-d` when `allow_downgrade` is true),
/// copying to an ASCII temp path when the source path contains non-ASCII characters.
pub(crate) fn run_adb_install_apk(
    adb: &Path,
    serial: &str,
    apk_path: &Path,
    allow_downgrade: bool,
) -> Result<(), String> {
    let raw_str = apk_path.to_string_lossy();
    let (install_src, temp_copy) = if !raw_str.is_ascii() {
        let tmp = std::env::temp_dir().join(format!("lepao-adb-install-{}.apk", std::process::id()));
        let cp_res = std::fs::copy(apk_path, &tmp).map_err(|e| format!("复制 APK 到临时路径失败: {e}"));
        cp_res?;
        (tmp.clone(), Some(tmp))
    } else {
        (apk_path.to_path_buf(), None)
    };

    let mut args = vec!["-s", serial, "install", "-r"];
    if allow_downgrade {
        args.push("-d");
    }
    let install_res = hidden_command(adb).args(&args).arg(&install_src).output();

    if let Some(tmp) = temp_copy {
        let _rm_tmp = std::fs::remove_file(tmp);
    }

    let cp = install_res.map_err(|e| format!("执行 adb install 失败: {e}"))?;
    let (stdout, stderr) = decode_output(&cp);
    let combined = format!("{stdout}{stderr}");
    if !cp.status.success() || !combined.contains("Success") {
        return Err(format!("APK 安装失败：{}", combined.trim()));
    }
    Ok(())
}

/// Verifies `apk_path` SHA-256, installs/downgrades Lepao on `serial`, and optionally applies anti-update rules.
pub fn install_lepao_apk(
    adb: &Path,
    serial: &str,
    apk_path: &Path,
    prevent_update: bool,
    log_cb: impl Fn(&str) + Sync,
) -> Result<AntiUpdateStatus, String> {
    if !apk_path.is_file() {
        return Err(format!("APK 文件不存在：{}", apk_path.display()));
    }
    let digest = sha256_file(apk_path)?;
    if digest != EXPECTED_APK_SHA256 {
        return Err(format!("APK SHA256 校验失败：期望 {EXPECTED_APK_SHA256}，实际 {digest}"));
    }

    let _conn_out = hidden_command(adb).args(["connect", serial]).output();
    let cur = adb_version_code(adb, serial);
    if cur == Some(EXPECTED_APK_VERSION_CODE) {
        log_cb(&format!(
            "检测到模拟器内已安装目标版本 v{EXPECTED_APK_VERSION_NAME} (versionCode={EXPECTED_APK_VERSION_CODE})，跳过重复覆盖。"
        ));
    } else {
        if cur.is_some_and(|c| c > EXPECTED_APK_VERSION_CODE) {
            log_cb(&format!(
                "检测到过高风控版本 versionCode={}，正在自动卸载并降级回退至安全版 v{EXPECTED_APK_VERSION_NAME}…",
                cur.unwrap_or_default()
            ));
            let _uninst_out = hidden_command(adb)
                .args(["-s", serial, "uninstall", EXPECTED_APK_PACKAGE])
                .output();
        }
        log_cb("正在通过 ADB 向 MuMu12 (Android 12) 推送安装步道乐跑 v4.3.1（约需 10~25 秒）…");
        run_adb_install_apk(adb, serial, apk_path, true)?;
        let new_ver = adb_version_code(adb, serial);
        if new_ver != Some(EXPECTED_APK_VERSION_CODE) {
            return Err(format!("安装后 versionCode={new_ver:?}，预期为 {EXPECTED_APK_VERSION_CODE}"));
        }
    }

    if !prevent_update {
        return Ok(check_anti_auto_update(adb, serial));
    }
    let status = apply_anti_auto_update(adb, serial)?;
    log_cb(&format!(
        "已启用防自动更新保护：versionCode={:?} | REQUEST_INSTALL_PACKAGES={}",
        status.version_code,
        if status.install_blocked { "禁止" } else { &status.request_install_packages }
    ));
    Ok(status)
}
