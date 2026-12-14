//! Unit tests for `app_core` DTO contracts, checkpoint recovery, and IP geolocation parsing.

use super::cmd_places::teleport_blocked_reason;
use super::cmd_route::apply_route_load_stadium6;
use super::dto::*;
use super::ip_geo::{parse_ip_sb_geoip_json, parse_ipwho_geoip_json, parse_pconline_geoip_bytes};
use super::state::{CoreState, MumuStatusState, MAX_LOG_LINES};
use crate::campus::{self, builtin_beijing_default_profile};
use crate::engine::MotionEngine;
use crate::geo::{wgs84_to_gcj02, LatLon};
use crate::pace_profile::PaceConfig;
use crate::routes::{LoopType, RouteDocument, RouteMode};
use crate::sim::SimRunDriver;
use crate::storage::{PresetStore, RunProgressStore, UiPrefs};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::Instant;

static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn temp_core_state() -> CoreState {
    let dir = std::env::temp_dir().join(format!(
        "lepao_lib_dto_test_{}_{}",
        std::process::id(),
        chrono::Local::now().timestamp_nanos_opt().unwrap_or(0)
    ));
    let _ = std::fs::create_dir_all(&dir);
    let campus = builtin_beijing_default_profile();
    let start = campus.default_start_latlon();
    let engine = MotionEngine::new(start.lat, start.lon, PaceConfig::default());
    let anchors = vec![
        LatLon::new(39.904960, 116.407360),
        LatLon::new(39.904623, 116.407774),
        LatLon::new(39.903800, 116.407822),
        LatLon::new(39.903443, 116.407430),
        LatLon::new(39.903780, 116.407016),
        LatLon::new(39.904603, 116.406968),
    ];
    let route_doc =
        RouteDocument::new(anchors, RouteMode::Stadium, LoopType::Closed, true, true);
    let sim = SimRunDriver::new(3.0, 2, 1.0, start.lat, start.lon);

    let mut core = CoreState {
        engine,
        sim,
        route_doc,
        cached_route: None,
        campus,
        ui_prefs: UiPrefs::default(),
        progress_store: RunProgressStore::new(Some(dir.join("run_checkpoint.json"))),
        preset_store: PresetStore::new(Some(PathBuf::from(&dir))),
        mumu_status: MumuStatusState::default(),
        target_km: 3.0,
        logs: VecDeque::with_capacity(MAX_LOG_LINES),
        next_log_id: 1,
        last_checkpoint_save: Instant::now(),
        was_moving: false,
        last_punched_cp_count: 0,
        ocr_cp_done: None,
        ocr_cp_total: None,
    };
    core.rebuild_route_cache(false);
    core
}

#[test]
fn dto_get_app_state_matches_typescript_contract() {
    let mut core = temp_core_state();
    let app_dto = core.app_state_dto();
    let val = serde_json::to_value(&app_dto).expect("serialize AppStateDto");

    for key in [
        "campus",
        "startPos",
        "favorites",
        "presets",
        "route",
        "paceConfig",
        "naturalSway",
        "holdJoystick",
        "uiPrefs",
        "roadSummary",
        "tick",
    ] {
        assert!(val.get(key).is_some(), "missing AppState.{key}");
    }

    let campus = &val["campus"];
    assert_eq!(campus["campusId"], "beijing-default");
    assert!(campus["defaultStart"]["lat"].is_f64());
    assert!(campus["defaultStart"]["lon"].is_f64());
    assert!(campus["stadiumAnchors"].as_array().unwrap().is_empty());
    assert!(campus["landmarks"].as_array().unwrap().is_empty());

    let prefs = &val["uiPrefs"];
    assert_eq!(prefs["mapLayer"], "dark");
    assert_eq!(prefs["colorMode"], "dark");
    assert!(prefs["showRoads"].is_boolean());
    assert!(prefs["followRunner"].is_boolean());

    let route = &val["route"];
    assert_eq!(route["mode"], "stadium");
    assert_eq!(route["loopType"], "closed");
    assert!(route["inspect"]["lapDistanceM"].as_f64().unwrap() > 300.0);
    assert!(route["stadiumInnerLoop"].as_array().unwrap().len() > 10);

    let tick = &val["tick"];
    for key in [
        "connected",
        "simMode",
        "simSpeedMultiplier",
        "simAlert",
        "running",
        "cruiseActive",
        "hasCheckpoint",
        "pausedAtCheckpoint",
        "routeEditedSincePause",
        "currentPos",
        "currentGcj",
        "headingDeg",
        "speedMs",
        "paceSPerKm",
        "paceStr",
        "cadenceSpm",
        "distanceKm",
        "targetKm",
        "elapsedS",
        "etaS",
        "cpDone",
        "cpTotal",
        "guardState",
        "guardLabel",
        "pacePhase",
        "paceHistory",
        "trail",
        "checkpoints",
        "tileStats",
        "mumu",
        "logs",
    ] {
        assert!(tick.get(key).is_some(), "missing TickState.{key}");
    }
}

#[test]
fn startup_starts_with_empty_route_and_manual_stadium6_loads_6_points() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!(
        "lepao_lib_empty_startup_{}_{}",
        std::process::id(),
        chrono::Local::now().timestamp_nanos_opt().unwrap_or(0)
    ));
    let _ = std::fs::create_dir_all(&dir);
    std::env::set_var("LEPAO_CONFIG_DIR", &dir);
    std::env::set_var("LEPAO_PROGRESS_PATH", dir.join("run_checkpoint.json"));
    std::env::set_var("LEPAO_UI_CONFIG_PATH", dir.join("console_ui.json"));

    let mut core = CoreState::init_default();
    std::env::remove_var("LEPAO_CONFIG_DIR");
    std::env::remove_var("LEPAO_PROGRESS_PATH");
    std::env::remove_var("LEPAO_UI_CONFIG_PATH");
    let app_dto = core.app_state_dto();
    assert_eq!(app_dto.route.mode, "polyline");
    assert!(app_dto.route.waypoints.is_empty());
    assert!(app_dto.route.resolved_polyline.is_empty());

    assert!(core.campus.stadium_anchors_latlon().is_empty());
    let empty_err = apply_route_load_stadium6(&mut core).unwrap_err();
    assert!(empty_err.contains(".campus.json"));

    let generic_raw = include_str!("../../data/campuses/generic_template.campus.json");
    core.campus = campus::parse_campus_json_str(generic_raw, None).unwrap();
    let loaded_dto = apply_route_load_stadium6(&mut core).unwrap();
    assert_eq!(loaded_dto.mode, "stadium");
    assert_eq!(loaded_dto.waypoints.len(), 6);
    assert!(loaded_dto.inspect.lap_distance_m > 300.0);

    assert!(!core.engine.has_resumable_progress());
    let new_lat = 39.905500;
    let new_lon = 116.408500;
    core.engine.set_start(new_lat, new_lon);
    let should_reset_trail = !core.engine.has_resumable_progress();
    core.engine
        .set_position(new_lat, new_lon, true, should_reset_trail)
        .unwrap();
    assert_eq!(core.engine.snapshot().trail.len(), 1);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn dto_update_pace_config_and_start_route_cruise_preserve_progress() {
    let mut core = temp_core_state();

    let incoming = r#"{
        "enabled": true,
        "minPaceMin": 5.2,
        "maxPaceMin": 6.4,
        "style": "wave",
        "cornerSlowdown": true,
        "jitterRatio": 0.08
    }"#;
    let dto: PaceConfigDto = serde_json::from_str(incoming).expect("parse PaceConfigDto");
    let seed = core.engine.pace_profile().config().seed;
    let updated = dto.into_pace_config(seed);
    core.engine.update_pace_config(updated);
    let out_dto = PaceConfigDto::from(core.engine.pace_profile().config());
    let out_json = serde_json::to_value(&out_dto).unwrap();
    assert_eq!(out_json["style"], "wave");
    assert!((out_json["minPaceMin"].as_f64().unwrap() - 5.2).abs() < 1e-6);

    core.sim.set_enabled(true);
    let route = core.route_doc.build_route(core.target_km, false).unwrap();
    core.engine
        .start_route(route.clone(), Some(core.target_km), true, false)
        .unwrap();
    core.sim.set_route(Some(route), None, None, false);
    for _ in 0..10 {
        let snap = core.engine.step(0.5);
        core.sim.step(0.5, snap.lat, snap.lon, snap.speed_ms);
    }
    let ran_before = core.engine.snapshot().route_run_m;
    assert!(ran_before > 5.0);
    core.engine.emergency_stop();
    core.save_checkpoint_now();

    core.route_doc.set_mode(RouteMode::Polyline);
    core.route_doc.waypoints[0].lat += 0.0002;
    core.rebuild_route_cache(true);
    let edited_route = core.cached_route.clone().unwrap();
    core.engine
        .start_route(edited_route, Some(core.target_km), false, true)
        .unwrap();
    let tick = core.tick_state_dto();
    assert!(tick.running);
    assert!(tick.cruise_active);
    assert!(tick.distance_km * 1000.0 >= ran_before - 0.1);
    assert!(tick.sim_mode);
}

#[test]
fn dto_locate_gps_response_matches_typescript_contract() {
    let mut core = temp_core_state();
    let (glat, glon) = wgs84_to_gcj02(39.9042, 116.4074);
    let resp = LocateGpsResponseDto {
        location: LocateGpsResultDto {
            lat: 39.9042,
            lon: 116.4074,
            gcj_lat: glat,
            gcj_lon: glon,
            source: "windows_gps".to_string(),
            label: "Windows 系统 GPS".to_string(),
            accuracy_m: Some(15.0),
        },
        state: core.app_state_dto(),
    };
    let val = serde_json::to_value(&resp).expect("serialize LocateGpsResponseDto");
    assert!(val.get("state").is_some());
    let loc = &val["location"];
    assert!(loc["lat"].is_f64());
    assert!(loc["lon"].is_f64());
    assert!(loc["gcjLat"].is_f64());
    assert!(loc["gcjLon"].is_f64());
    assert_eq!(loc["source"], "windows_gps");
    assert_eq!(loc["label"], "Windows 系统 GPS");
    assert_eq!(loc["accuracyM"], 15.0);
}

#[test]
fn checkpoint_recovery_updates_default_beijing_start_pos_for_remote_city() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!(
        "lepao_lib_remote_ckpt_{}_{}",
        std::process::id(),
        chrono::Local::now().timestamp_nanos_opt().unwrap_or(0)
    ));
    let _ = std::fs::create_dir_all(&dir);
    let ckpt_path = dir.join("run_checkpoint.json");

    let mut eng = MotionEngine::default();
    eng.set_position(31.2304, 121.4737, false, true).unwrap();
    eng.set_joystick(Some(90.0), 1.0);
    eng.step(1.0);
    eng.stop_motion();
    let ckpt = eng.export_progress(None);
    RunProgressStore::new(Some(ckpt_path.clone()))
        .save(&ckpt)
        .unwrap();

    std::env::set_var("LEPAO_CONFIG_DIR", &dir);
    std::env::set_var("LEPAO_PROGRESS_PATH", &ckpt_path);
    std::env::set_var("LEPAO_UI_CONFIG_PATH", dir.join("console_ui.json"));
    let core = CoreState::init_default();
    std::env::remove_var("LEPAO_CONFIG_DIR");
    std::env::remove_var("LEPAO_PROGRESS_PATH");
    std::env::remove_var("LEPAO_UI_CONFIG_PATH");

    let sp = core.engine.start_pos();
    assert!((sp.lat - 31.2304).abs() < 0.01);
    assert!((sp.lon - 121.4737).abs() < 0.01);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn parse_direct_china_ip_geo_helpers_extract_valid_coords() {
    let sb: serde_json::Value = serde_json::from_str(
        r#"{"country_code":"CN","region":"Hubei","city":"Wuhan","latitude":30.5851,"longitude":114.2662}"#,
    )
    .unwrap();
    let (lat, lon, label) = parse_ip_sb_geoip_json(&sb).expect("valid ip.sb");
    assert!((lat - 30.5851).abs() < 1e-6);
    assert!((lon - 114.2662).abs() < 1e-6);
    assert!(label.contains("Wuhan"));

    let bad: serde_json::Value = serde_json::from_str(r#"{"latitude":0.0,"longitude":0.0}"#).unwrap();
    assert!(parse_ip_sb_geoip_json(&bad).is_none());

    let ipwho: serde_json::Value = serde_json::from_str(
        r#"{"success":true,"country_code":"CN","region":"Shanghai","city":"Shanghai","latitude":31.2304,"longitude":121.4737}"#,
    )
    .unwrap();
    let (wlat, wlon, _) = parse_ipwho_geoip_json(&ipwho).expect("valid ipwho");
    assert!((wlat - 31.2304).abs() < 1e-6);
    assert!((wlon - 121.4737).abs() < 1e-6);
}

#[test]
fn parse_pconline_gbk_bytes_decodes_chinese_province_and_city() {
    // GBK bytes for {"pro":"湖北省","city":"武汉市"}
    let mut gbk_json = Vec::new();
    gbk_json.extend_from_slice(br#"{"pro":""#);
    gbk_json.extend_from_slice(&[0xBA, 0xFE, 0xB1, 0xB1, 0xCA, 0xA1]);
    gbk_json.extend_from_slice(br#"","city":""#);
    gbk_json.extend_from_slice(&[0xCE, 0xE4, 0xBA, 0xBA, 0xCA, 0xD0]);
    gbk_json.extend_from_slice(br#""}"#);

    let (pro, city) = parse_pconline_geoip_bytes(&gbk_json).expect("decode GBK pconline JSON");
    assert_eq!(pro, "湖北省");
    assert_eq!(city, "武汉市");
}

#[test]
fn teleport_blocked_only_while_running() {
    assert!(teleport_blocked_reason(true).is_some());
    assert!(teleport_blocked_reason(false).is_none());
}

#[test]
fn auto_snap_snapshot_mismatch_is_rejected() {
    use super::cmd_route::auto_snap_snapshot_matches;

    let mut doc = RouteDocument::new(
        vec![
            LatLon::new(39.9087, 116.3975),
            LatLon::new(39.9097, 116.3990),
        ],
        RouteMode::Polyline,
        LoopType::Closed,
        true,
        false,
    );
    let wp = doc.waypoints.clone();
    let ss = doc.segment_snap.clone();
    assert!(auto_snap_snapshot_matches(&doc, &wp, &ss));

    let mut wp_diff = wp.clone();
    wp_diff[0].lat += 0.0005;
    assert!(!auto_snap_snapshot_matches(&doc, &wp_diff, &ss));

    doc.toggle_segment_snap(0).unwrap();
    assert!(!auto_snap_snapshot_matches(&doc, &wp, &ss));
}

#[test]
fn overall_level_rules() {
    use super::cmd_network::overall_level;

    let item = |id: &str, ok: bool, counted: bool| NetProbeItemDto {
        id: id.to_string(),
        label: id.to_string(),
        ok,
        latency_ms: ok.then_some(50),
        via_proxy: false,
        counted,
        note: String::new(),
    };

    assert_eq!(
        overall_level(&[
            item("amap_tile", false, true),
            item("overpass", true, true),
        ]),
        "bad"
    );
    assert_eq!(
        overall_level(&[
            item("amap_tile", true, true),
            item("overpass", false, true),
            item("github", true, false),
        ]),
        "partial"
    );
    assert_eq!(
        overall_level(&[
            item("amap_tile", true, true),
            item("overpass", true, true),
            item("osm_tile", false, false),
            item("github", false, false),
        ]),
        "ok"
    );
}

#[test]
fn mask_proxy_strips_scheme_and_credentials() {
    use super::cmd_network::mask_proxy;

    assert_eq!(
        mask_proxy("http://user:pw@127.0.0.1:10808"),
        "127.0.0.1:10808"
    );
    assert_eq!(mask_proxy("socks5://127.0.0.1:1080"), "127.0.0.1:1080");
}
