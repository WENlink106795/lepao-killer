//! Optional CLI / headless command runner & diagnostics entrypoint.
//!
//! # 无头诊断入口契约
//! - 当检测到 `--help` / `--version` / `--smoke-test` / `--sim` / `--check` 时在无 GUI 模式下执行并返回退出码；
//!   无诊断标志时返回 `None` 交由 Tauri 主窗口启动，其中 `--check` 仅做只读 7 项环境核验，严禁破坏宿主机 ADB 连接。

mod sim_suite;
#[cfg(test)]
mod tests;

pub use sim_suite::run_offline_sim_suite;

use crate::mumu::MumuClient;
use serde::{Deserialize, Serialize};

/// Result of the 7-point MuMu12 preflight environment check.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PreflightReport {
    pub ok: bool,
    pub vm_index: u32,
    pub android_version: String,
    pub app_version: String,
    pub screen_size: Option<(u32, u32)>,
    pub portrait: bool,
    pub root_detected: bool,
    pub mock_location_active: bool,
    pub has_accelerometer: bool,
    pub location_enabled: Option<bool>,
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
}

/// Summary of one offline simulation scenario.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SimScenarioResult {
    pub name: String,
    pub passed: bool,
    pub distance_km: f64,
    pub elapsed_s: f64,
    pub avg_pace_str: String,
    pub checkpoints: u32,
}

/// Raw ADB property/dumpsys snapshot evaluated by `evaluate_preflight_snapshot`.
#[derive(Debug, Clone, Default)]
pub struct PreflightSnapshot {
    pub release: String,
    pub sdk: Option<u32>,
    pub wm_size: String,
    pub dumpsys_input: String,
    pub brand: String,
    pub model: String,
    pub hardware: String,
    pub fingerprint: String,
    pub qemu: String,
    pub debuggable: String,
    pub android_id: String,
    pub which_su: String,
    pub mock_location_setting: String,
    pub mock_appops: String,
    pub sensorservice: String,
    pub package_dump: String,
    pub location_enabled: Option<bool>,
}

/// Parse `adb shell wm size` output into `(width, height)`.
pub fn parse_wm_size(text: &str) -> Option<(u32, u32)> {
    let mut last: Option<(u32, u32)> = None;
    for line in text.lines() {
        let lower = line.to_ascii_lowercase();
        let candidate = lower
            .find("size:")
            .map(|pos| line[pos + 5..].trim())
            .unwrap_or_else(|| line.trim());
        if let Some(pair) = parse_wxh(candidate) {
            last = Some(pair);
        }
    }
    last
}

fn parse_wxh(s: &str) -> Option<(u32, u32)> {
    let lower = s.to_ascii_lowercase();
    let mut parts = lower.split('x');
    let w_s = parts.next()?.trim();
    let h_s = parts.next()?.trim();
    if parts.next().is_some() {
        return None;
    }
    let w: u32 = w_s.parse().ok()?;
    let h: u32 = h_s.parse().ok()?;
    (w > 0 && h > 0).then_some((w, h))
}

fn parse_surface_orientation(dumpsys_input: &str) -> Option<u32> {
    for line in dumpsys_input.lines() {
        let Some(pos) = line.find("SurfaceOrientation:") else {
            continue;
        };
        let rest = line[pos + "SurfaceOrientation:".len()..].trim();
        let digit: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if let Ok(v) = digit.parse::<u32>() {
            return Some(v);
        }
    }
    None
}

fn parse_app_version_info(pkg_dump: &str) -> (Option<String>, Option<u32>) {
    let mut ver_name = None;
    let mut ver_code = None;
    for token in pkg_dump.split_whitespace() {
        if ver_name.is_none() {
            if let Some(v) = token.strip_prefix("versionName=").filter(|s| !s.is_empty()) {
                ver_name = Some(v.to_string());
            }
        }
        if ver_code.is_none() {
            if let Some(c) = token.strip_prefix("versionCode=") {
                ver_code = c.parse::<u32>().ok();
            }
        }
    }
    (ver_name, ver_code)
}

fn parse_version_tuple(ver: &str) -> Option<(u32, u32, u32)> {
    let mut nums = ver.split('.').filter_map(|part| {
        let digits: String = part.chars().take_while(|c| c.is_ascii_digit()).collect();
        digits.parse::<u32>().ok()
    });
    Some((nums.next()?, nums.next().unwrap_or(0), nums.next().unwrap_or(0)))
}

fn check_android_version(snap: &PreflightSnapshot, warnings: &mut Vec<String>) {
    let Some(sdk) = snap.sdk else {
        return;
    };
    if sdk >= 35 {
        warnings.push(format!(
            "当前系统为 Android {} (API {sdk})：官方包易因 ART ABI 变更闪退或触发更高风控，强烈建议切换为 MuMu Android 12 实例。",
            snap.release
        ));
    } else if !snap.release.is_empty() && !snap.release.starts_with("12") && sdk != 31 && sdk != 32 {
        warnings.push(format!(
            "当前系统为 Android {} (API {sdk})，建议使用 MuMu Android 12。",
            snap.release
        ));
    }
}

fn check_screen_portrait(
    snap: &PreflightSnapshot,
    errors: &mut Vec<String>,
    warnings: &mut Vec<String>,
) -> (Option<(u32, u32)>, bool) {
    let screen_size = parse_wm_size(&snap.wm_size);
    let Some((w, h)) = screen_size else {
        errors.push("无法读取屏幕分辨率（adb shell wm size），请检查模拟器连接和屏幕设置。".to_string());
        return (None, false);
    };
    let mut portrait = h > w;
    if !portrait {
        errors.push(format!(
            "当前屏幕为横屏或方屏 {w}×{h}，请将 MuMu 切换为手机竖屏后重试。"
        ));
    } else {
        let ratio = h as f64 / w as f64;
        if !(1.4..=2.5).contains(&ratio) {
            warnings.push(format!(
                "屏幕比例异常 {w}×{h}（高宽比 {ratio:.2}），建议采用 720×1280、1080×1920 或 1080×2340 竖屏。"
            ));
        }
    }
    if parse_surface_orientation(&snap.dumpsys_input).is_some_and(|rot| rot % 2 == 1) && h > w {
        portrait = false;
        errors.push(
            "屏幕当前已旋转为横屏（SurfaceOrientation），请关闭自动旋转并恢复竖屏。".to_string(),
        );
    }
    (screen_size, portrait)
}

fn check_target_app_version(
    snap: &PreflightSnapshot,
    wechat_miniapp: bool,
    errors: &mut Vec<String>,
    warnings: &mut Vec<String>,
) -> String {
    let (app_ver_opt, app_code) = parse_app_version_info(&snap.package_dump);
    if wechat_miniapp {
        let Some(ref wx_ver) = app_ver_opt else {
            errors.push("未检测到微信 (com.tencent.mm)，请点击「装最新版微信 (64位)」或在模拟器内安装官方 64 位微信后打开校方小程序。".to_string());
            return String::new();
        };
        warnings.push(
            "当前为「校方定制微信小程序」模式：微信客户端对模拟器风控极严，请确保已切 DirectX 模式、关闭电脑代理且勿提前传送定位，慎用主力微信大号。".to_string(),
        );
        return format!("微信 {wx_ver}");
    }
    let Some(ref app_ver) = app_ver_opt else {
        errors.push("未检测到步道乐跑 (com.lptiyu.tanke)，请在 MuMu Android 12 实例中安装官方 v4.3.1。".to_string());
        return String::new();
    };
    let vt = parse_version_tuple(app_ver);
    if app_code.is_some_and(|c| c >= 233) || vt.is_some_and(|t| t >= (4, 3, 3)) {
        warnings.push(format!(
            "检测到步道乐跑 v{app_ver} (versionCode={app_code:?})：4.3.3+ 含模拟器检测闪退风险，建议安装官方 v4.3.1 (versionCode=231)。"
        ));
    } else if app_code.is_some_and(|c| c <= 226) || vt.is_some_and(|t| t <= (4, 2, 6)) {
        warnings.push(format!(
            "检测到步道乐跑旧版 v{app_ver} (versionCode={app_code:?})：服务端已强制要求更新，建议安装 v4.3.1 (versionCode=231)。"
        ));
    }
    app_ver.clone()
}

fn check_fingerprint_and_sensors(
    snap: &PreflightSnapshot,
    warnings: &mut Vec<String>,
) -> (bool, bool, bool) {
    let root_detected = !snap.which_su.trim().is_empty() || snap.debuggable.trim() == "1";
    if root_detected {
        warnings.push("检测到 ROOT 或调试模式（su/ro.debuggable=1），易触发风控或闪退，请在 MuMu 设置中关闭 ROOT。".to_string());
    }

    let mock_ops_lower = snap.mock_appops.trim().to_ascii_lowercase();
    let mock_location_active = snap.mock_location_setting.trim() == "1"
        || (!mock_ops_lower.is_empty()
            && !mock_ops_lower.contains("no operations")
            && !mock_ops_lower.contains("error"));
    if mock_location_active {
        warnings.push("检测到系统启用了模拟定位（Mock Location / addTestProvider），请关闭第三方模拟定位，仅使用 MuMu 网关定位。".to_string());
    }

    let aid = snap.android_id.trim();
    let android_id_present = !aid.is_empty() && !aid.eq_ignore_ascii_case("null");
    let fp_blob = format!("{} {} {} {}", snap.brand, snap.model, snap.hardware, snap.fingerprint)
        .to_ascii_lowercase();
    let emu_tokens = ["generic", "goldfish", "ranchu", "vbox", "sdk_gphone", "emulator", "test-keys"];
    if snap.qemu.trim() == "1" || emu_tokens.iter().any(|tok| fp_blob.contains(tok)) || !android_id_present {
        warnings.push(format!(
            "设备特征疑似暴露模拟器标识（brand={:?}, model={:?}, hw={:?}, qemu={:?}），建议在 MuMu 设备设置中选择真机型号。",
            snap.brand, snap.model, snap.hardware, snap.qemu
        ));
    }

    let has_accelerometer = snap.sensorservice.to_ascii_lowercase().contains("accelerometer");
    if !has_accelerometer {
        warnings.push("未检测到加速度计传感器（TYPE_ACCELEROMETER）：请确认模拟器传感器正常并保持 StepFeeder 开启。".to_string());
    }
    if snap.location_enabled == Some(false) {
        warnings.push("模拟器定位总开关未开启（运行前将自动尝试开启）。".to_string());
    }
    (root_detected, mock_location_active, has_accelerometer)
}

/// Evaluate a collected `PreflightSnapshot` into a 7-point `PreflightReport`.
pub fn evaluate_preflight_snapshot(vm_index: u32, snap: &PreflightSnapshot) -> PreflightReport {
    evaluate_preflight_snapshot_for_mode(vm_index, snap, false)
}

/// Evaluate a collected `PreflightSnapshot` for either standalone Lepao 4.3.1 or WeChat Mini-Program mode.
pub fn evaluate_preflight_snapshot_for_mode(
    vm_index: u32,
    snap: &PreflightSnapshot,
    wechat_miniapp: bool,
) -> PreflightReport {
    let mut errors = Vec::new();
    let mut warnings = Vec::new();
    check_android_version(snap, &mut warnings);
    let (screen_size, portrait) = check_screen_portrait(snap, &mut errors, &mut warnings);
    let app_version = check_target_app_version(snap, wechat_miniapp, &mut errors, &mut warnings);
    let (root_detected, mock_location_active, has_accelerometer) =
        check_fingerprint_and_sensors(snap, &mut warnings);

    PreflightReport {
        ok: errors.is_empty(),
        vm_index,
        android_version: snap.release.clone(),
        app_version,
        screen_size,
        portrait,
        root_detected,
        mock_location_active,
        has_accelerometer,
        location_enabled: snap.location_enabled,
        errors,
        warnings,
    }
}

/// Run the live 7-point MuMu12 preflight inspection over ADB (standalone Lepao 4.3.1 mode).
pub fn run_preflight_check(client: &MumuClient) -> PreflightReport {
    run_preflight_check_for_mode(client, false)
}

/// Run the live 7-point MuMu12 preflight inspection over ADB for the selected running target mode.
pub fn run_preflight_check_for_mode(client: &MumuClient, wechat_miniapp: bool) -> PreflightReport {
    let release = match client.adb_shell(&["getprop", "ro.build.version.release"]) {
        Ok(r) => r.trim().to_string(),
        Err(e) => {
            return PreflightReport {
                ok: false,
                vm_index: client.vm_index,
                android_version: String::new(),
                app_version: String::new(),
                screen_size: None,
                portrait: false,
                root_detected: false,
                mock_location_active: false,
                has_accelerometer: false,
                location_enabled: None,
                errors: vec![format!(
                    "无法通过 ADB 连接到 MuMu 实例 #{}（{e}），请确认该实例已启动完成。",
                    client.vm_index
                )],
                warnings: Vec::new(),
            };
        }
    };

    let safe = |args: &[&str]| -> String { client.adb_shell(args).unwrap_or_default().trim().to_string() };
    let sdk = safe(&["getprop", "ro.build.version.sdk"]).parse::<u32>().ok();
    let pkg = if wechat_miniapp {
        "com.tencent.mm"
    } else {
        "com.lptiyu.tanke"
    };
    let snap = PreflightSnapshot {
        release,
        sdk,
        wm_size: safe(&["wm", "size"]),
        dumpsys_input: safe(&["dumpsys", "input"]),
        brand: safe(&["getprop", "ro.product.brand"]),
        model: safe(&["getprop", "ro.product.model"]),
        hardware: safe(&["getprop", "ro.hardware"]),
        fingerprint: safe(&["getprop", "ro.build.fingerprint"]),
        qemu: safe(&["getprop", "ro.kernel.qemu"]),
        debuggable: safe(&["getprop", "ro.debuggable"]),
        android_id: safe(&["settings", "get", "secure", "android_id"]),
        which_su: safe(&["which", "su"]),
        mock_location_setting: safe(&["settings", "get", "secure", "mock_location"]),
        mock_appops: safe(&["cmd", "appops", "query-op", "--user", "0", "MOCK_LOCATION", "allow"]),
        sensorservice: safe(&["dumpsys", "sensorservice"]),
        package_dump: safe(&["dumpsys", "package", pkg]),
        location_enabled: client.location_enabled().ok(),
    };
    evaluate_preflight_snapshot_for_mode(client.vm_index, &snap, wechat_miniapp)
}

fn run_sim_cli() -> i32 {
    let results = run_offline_sim_suite();
    println!(
        "{:<34} {:>8} {:>8} {:>8} {:>4} {:>6}",
        "场景", "里程(km)", "用时(s)", "均速", "打卡", "结果"
    );
    println!("{}", "-".repeat(74));
    let mut all_ok = true;
    for r in &results {
        if !r.passed {
            all_ok = false;
        }
        println!(
            "{:<34} {:>8.2} {:>8.0} {:>8} {:>4} {:>6}",
            r.name,
            r.distance_km,
            r.elapsed_s,
            r.avg_pace_str,
            r.checkpoints,
            if r.passed { "通过" } else { "失败" }
        );
    }
    if all_ok { 0 } else { 1 }
}

fn run_check_cli() -> i32 {
    let mut client = MumuClient::discover_default();
    let _conn = client.connect_adb();
    let report = run_preflight_check(&client);
    println!("=== MuMu12 环境 7 项自检 (实例 #{}) ===", report.vm_index);
    println!(
        "Android: {} | App: {} | 屏幕: {:?} | 竖屏: {} | ROOT: {} | Mock: {} | 加速度计: {} | GPS: {:?}",
        if report.android_version.is_empty() { "?" } else { &report.android_version },
        if report.app_version.is_empty() { "未安装" } else { &report.app_version },
        report.screen_size,
        report.portrait,
        report.root_detected,
        report.mock_location_active,
        report.has_accelerometer,
        report.location_enabled
    );
    for err in &report.errors {
        println!("[错误] {err}");
    }
    for warn in &report.warnings {
        println!("[警告] {warn}");
    }
    if report.ok && report.warnings.is_empty() {
        println!("[通过] 全部 7 项关键检查正常");
    }
    if report.ok { 0 } else { 1 }
}

/// Dispatch CLI flags (`--help`, `--version`, `--smoke-test`, `--sim`, `--check`).
/// Returns `Some(exit_code)` when handled in headless mode, or `None` to launch the GUI.
pub fn handle_cli_args(args: &[String]) -> Option<i32> {
    let skip_first = args.first().is_some_and(|s| !s.starts_with('-'));
    let flags: Vec<&str> = args
        .iter()
        .skip(usize::from(skip_first))
        .map(String::as_str)
        .collect();

    for &arg in &flags {
        match arg {
            "--help" | "-h" => {
                println!(
                    "lepao-killer v{}\n用法: LepaoKiller.exe [选项]\n选项:\n  -h, --help        显示帮助信息\n  -V, --version     显示版本号\n      --smoke-test  运行烟雾自检\n      --sim         运行 11 场景离线仿真套件\n      --check       执行 MuMu12 环境 7 项自检",
                    env!("CARGO_PKG_VERSION")
                );
                return Some(0);
            }
            "--version" | "-V" => {
                println!("lepao-killer {}", env!("CARGO_PKG_VERSION"));
                return Some(0);
            }
            "--smoke-test" => {
                println!("LEPAO_KILLER_SMOKE_OK");
                return Some(0);
            }
            "--sim" => return Some(run_sim_cli()),
            "--check" => return Some(run_check_cli()),
            _ => {}
        }
    }
    None
}
