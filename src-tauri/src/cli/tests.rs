//! Unit tests for CLI dispatch, 7-point preflight checks, and offline simulation suite.

use super::*;

fn healthy_snapshot() -> PreflightSnapshot {
    PreflightSnapshot {
        release: "12".to_string(),
        sdk: Some(31),
        wm_size: "Physical size: 1080x1920".to_string(),
        dumpsys_input: "SurfaceOrientation: 0".to_string(),
        brand: "Xiaomi".to_string(),
        model: "2201123C".to_string(),
        hardware: "qcom".to_string(),
        fingerprint: "Xiaomi/thor/thor:12/SKQ1".to_string(),
        qemu: "0".to_string(),
        debuggable: "0".to_string(),
        android_id: "a1b2c3d4e5f60708".to_string(),
        which_su: String::new(),
        mock_location_setting: "0".to_string(),
        mock_appops: "No operations.".to_string(),
        sensorservice: "0x00000001) Goldfish Accelerometer | TYPE_ACCELEROMETER".to_string(),
        package_dump: "versionName=4.3.1 versionCode=231".to_string(),
        location_enabled: Some(true),
    }
}

#[test]
fn preflight_healthy_snapshot_passes_with_zero_warnings() {
    let report = evaluate_preflight_snapshot(0, &healthy_snapshot());
    assert!(report.ok);
    assert!(report.errors.is_empty(), "errors: {:?}", report.errors);
    assert!(report.warnings.is_empty(), "warnings: {:?}", report.warnings);
    assert_eq!(report.screen_size, Some((1080, 1920)));
    assert!(report.portrait);
    assert!(!report.root_detected);
    assert!(!report.mock_location_active);
    assert!(report.has_accelerometer);
}

#[test]
fn preflight_detects_landscape_root_mock_and_android15() {
    let mut bad = healthy_snapshot();
    bad.release = "15".to_string();
    bad.sdk = Some(35);
    bad.wm_size = "Physical size: 1920x1080\nOverride size: 1080x1920".to_string();
    bad.dumpsys_input = "SurfaceOrientation: 1".to_string();
    bad.which_su = "/system/xbin/su".to_string();
    bad.mock_location_setting = "1".to_string();
    bad.package_dump = "versionName=4.3.3 versionCode=233".to_string();

    let report = evaluate_preflight_snapshot(1, &bad);
    assert!(!report.ok);
    assert!(!report.portrait);
    assert!(report.root_detected);
    assert!(report.mock_location_active);
    assert!(!report.errors.is_empty());
    assert!(report.warnings.len() >= 4);
}

#[test]
fn preflight_wechat_miniapp_mode_accepts_wechat_host_and_warns_risk() {
    let mut snap = healthy_snapshot();
    snap.package_dump = "versionName=8.0.81 versionCode=3240".to_string();
    let report = evaluate_preflight_snapshot_for_mode(0, &snap, true);
    assert!(report.ok);
    assert!(report.errors.is_empty());
    assert_eq!(report.app_version, "微信 8.0.81");
    assert!(report.warnings.iter().any(|w| w.contains("校方定制微信小程序")));

    snap.package_dump.clear();
    let missing = evaluate_preflight_snapshot_for_mode(0, &snap, true);
    assert!(!missing.ok);
    assert!(missing.errors.iter().any(|e| e.contains("com.tencent.mm")));
}

#[test]
fn offline_sim_suite_passes_all_11_scenarios() {
    let results = run_offline_sim_suite();
    assert_eq!(results.len(), 11);
    for res in &results {
        assert!(
            res.passed,
            "scenario '{}' failed: km={:.2}, s={}, pace={}, cp={}",
            res.name, res.distance_km, res.elapsed_s, res.avg_pace_str, res.checkpoints
        );
        assert!(res.distance_km >= 2.04);
    }
}

#[test]
fn cli_args_dispatch_handles_flags_and_gui_passthrough() {
    assert_eq!(handle_cli_args(&[]), None);
    assert_eq!(handle_cli_args(&["LepaoKiller.exe".to_string()]), None);
    assert_eq!(
        handle_cli_args(&["LepaoKiller.exe".to_string(), "--smoke-test".to_string()]),
        Some(0)
    );
    assert_eq!(handle_cli_args(&["--help".to_string()]), Some(0));
    assert_eq!(handle_cli_args(&["--version".to_string()]), Some(0));
    assert_eq!(handle_cli_args(&["--sim".to_string()]), Some(0));
}
