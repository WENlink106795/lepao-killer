//! Unit tests for UI prefs, run checkpoints, presets, offline search, and proxy parsing.

use super::progress::TMP_SEQ;
use super::regions::parse_windows_proxy_server;
use super::*;
use crate::campus::Landmark;
use crate::geo::CoordSystem;
use crate::geo::LatLon;
use crate::pace_profile::{HumanPaceProfile, PaceConfig};
use crate::routes::{LoopType, RouteDocument, RouteMode};
use crate::sim::SimRunDriver;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::Ordering;

fn temp_test_dir(tag: &str) -> PathBuf {
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "budao_rs_storage_{tag}_{}_{}",
        std::process::id(),
        seq
    ));
    let _ignored = fs::create_dir_all(&dir);
    dir
}

#[test]
fn test_ui_prefs_atomic_save_and_load_roundtrip() {
    let dir = temp_test_dir("uiprefs");
    let path = dir.join("console_ui.json");

    let prefs = UiPrefs {
        accent: "celadon".to_string(),
        mode: "light".to_string(),
        tile_layer: "amap_vec".to_string(),
        show_road_overlay: false,
        follow_runner: true,
        amap_key: "test-amap-key".to_string(),
        pace_config: PaceConfig {
            min_pace_min: 5.0,
            max_pace_min: 6.5,
            seed: Some(42),
            ..PaceConfig::default()
        },
        campus_file: Some("custom.campus.json".to_string()),
        hidden_landmark_ids: vec!["demo_lm".to_string()],
        run_target_mode: "wechat_miniapp".to_string(),
    };
    prefs.save_to(&path).expect("save UiPrefs");
    assert!(path.is_file());

    let loaded = UiPrefs::load_from(&path);
    assert_eq!(loaded, prefs);
    assert!(loaded.is_wechat_miniapp());

    let defaults = UiPrefs::load_from(&dir.join("nonexistent.json"));
    assert_eq!(defaults.accent, "fog-blue");
    assert_eq!(defaults.mode, "dark");
    assert_eq!(defaults.tile_layer, "amap_dark");
    assert!(defaults.show_road_overlay);
    assert!(!defaults.is_wechat_miniapp());

    let _ignored = fs::remove_dir_all(&dir);
}

#[test]
fn test_run_progress_store_atomic_save_load_clear_and_validation() {
    let dir = temp_test_dir("ckpt");
    let ckpt_path = dir.join("run_checkpoint.json");
    let store = RunProgressStore::new(Some(ckpt_path.clone()));

    let pace = HumanPaceProfile::new(
        PaceConfig {
            seed: Some(77),
            ..PaceConfig::default()
        },
        2050.0,
    );
    let sim = SimRunDriver::new(2.05, 2, 5.0, 39.904200, 116.407400);
    let ckpt = RunCheckpoint {
        version: 1,
        route_sig: "deadbeef12345678".to_string(),
        route_mode: "polyline".to_string(),
        route_dist_m: 412.5,
        route_run_m: 812.5,
        moved_m: 820.0,
        lat: Some(39.9046),
        lon: Some(116.4078),
        bearing: Some(45.0),
        target_km: Some(2.05),
        pace_state: Some(pace.export_state()),
        sim_state: Some(sim.export_state()),
        updated_at: 1_700_000_000.0,
    };

    store.save(&ckpt).expect("save checkpoint");
    assert!(ckpt_path.is_file());
    let has_tmp = fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .any(|e| e.file_name().to_string_lossy().contains(".tmp."));
    assert!(!has_tmp);

    let loaded = store.load().expect("load checkpoint");
    assert_eq!(loaded.version, ckpt.version);
    assert_eq!(loaded.route_sig, ckpt.route_sig);
    assert_eq!(loaded.route_mode, ckpt.route_mode);
    assert!((loaded.route_dist_m - ckpt.route_dist_m).abs() < 1e-12);
    assert!((loaded.route_run_m - ckpt.route_run_m).abs() < 1e-12);
    assert!((loaded.moved_m - ckpt.moved_m).abs() < 1e-12);
    assert_eq!(loaded.lat, ckpt.lat);
    assert_eq!(loaded.lon, ckpt.lon);
    assert_eq!(loaded.bearing, ckpt.bearing);
    assert_eq!(loaded.target_km, ckpt.target_km);
    let lp = loaded.pace_state.as_ref().unwrap();
    let cp = ckpt.pace_state.as_ref().unwrap();
    assert!((lp.session_base_pace_s - cp.session_base_pace_s).abs() < 1e-12);
    assert_eq!(lp.macro_segments.len(), cp.macro_segments.len());
    let ls = loaded.sim_state.as_ref().unwrap();
    let cs = ckpt.sim_state.as_ref().unwrap();
    assert_eq!(ls.checkpoints.len(), cs.checkpoints.len());
    assert!((ls.speed_multiplier - cs.speed_multiplier).abs() < 1e-12);

    let mut bad = ckpt.clone();
    bad.route_run_m = -10.0;
    assert!(store.save(&bad).is_err());

    assert!(store.clear());
    assert!(!ckpt_path.is_file());
    assert!(store.load().is_none());

    let _ignored = fs::remove_dir_all(&dir);
}

#[test]
fn test_preset_store_favorites_and_routes_crud() {
    let dir = temp_test_dir("presets");
    let store = PresetStore::new(Some(dir.clone()));

    let fav = store
        .add_favorite("北京示例公园", 39.904200, 116.407400, CoordSystem::Wgs84)
        .expect("add favorite");
    assert_eq!(fav.name, "北京示例公园");
    assert!((fav.gcj_lat - 39.904200).abs() > 0.0005);

    let favs = store.list_favorites();
    assert_eq!(favs.len(), 1);

    let renamed = store
        .update_favorite(&fav.id, "东侧操场入口", 39.905100, 116.408200, CoordSystem::Wgs84)
        .expect("update favorite");
    assert_eq!(renamed.id, fav.id);
    assert_eq!(renamed.name, "东侧操场入口");
    assert!((renamed.lat - 39.905100).abs() < 1e-6);

    let mut doc = RouteDocument::new(
        vec![
            LatLon::new(39.904200, 116.407400),
            LatLon::new(39.904900, 116.407400),
            LatLon::new(39.904900, 116.408300),
        ],
        RouteMode::Polyline,
        LoopType::Closed,
        false,
        false,
    );
    let saved_path = store
        .save_route("晨跑环线", &mut doc, CoordSystem::Gcj02)
        .expect("save preset route");
    assert!(saved_path.is_file());

    let list = store.list_routes();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].name, "晨跑环线");
    assert_eq!(list[0].point_count, 3);
    assert!(list[0].distance_m > 100.0);

    let reloaded = store.load_route("晨跑环线").expect("load preset route");
    assert_eq!(reloaded.waypoints.len(), 3);

    assert!(store.delete_route("晨跑环线").unwrap());
    assert!(store.list_routes().is_empty());
    assert!(store.remove_favorite(&fav.id).unwrap());
    assert!(store.list_favorites().is_empty());

    let _ignored = fs::remove_dir_all(&dir);
}

#[test]
fn test_search_place_offline_landmarks_favorites_and_direct_coords() {
    let landmarks = vec![Landmark {
        id: "demo_stadium".to_string(),
        name: "测试主田径场".to_string(),
        category: "stadium".to_string(),
        lat: 39.9050,
        lon: 116.4075,
        gcj_lat: 39.9064,
        gcj_lon: 116.4137,
        note: "测试地标".to_string(),
    }];
    let favs = vec![FavoritePlace {
        id: "f1".to_string(),
        name: "北门打卡点".to_string(),
        lat: 39.9060,
        lon: 116.4080,
        gcj_lat: 39.9074,
        gcj_lon: 116.4142,
        address: "北京城区北侧".to_string(),
        note: "自定义".to_string(),
    }];

    let coord_hits = search_place("39.904200, 116.407400", "", &landmarks, &favs, false);
    assert_eq!(coord_hits.len(), 1);
    assert_eq!(coord_hits[0].source, "coords");
    assert!((coord_hits[0].lat - 39.904200).abs() < 1e-6);

    let lm_hits = search_place("田径场", "", &landmarks, &favs, false);
    assert!(!lm_hits.is_empty());
    assert_eq!(lm_hits[0].source, "landmark");

    let fav_hits = search_place("北门打卡", "", &landmarks, &favs, false);
    assert_eq!(fav_hits.len(), 1);
    assert_eq!(fav_hits[0].source, "favorite");

    let reg_hits = search_place("江夏区", "", &[], &[], false);
    assert!(!reg_hits.is_empty());
    assert_eq!(reg_hits[0].source, "region");
    assert_eq!(reg_hits[0].name, "江夏区");
    assert!(reg_hits[0].address.contains("武汉"));

    let combo_hits = search_place("湖北-武汉-江夏", "", &[], &[], false);
    assert!(!combo_hits.is_empty());
    assert_eq!(combo_hits[0].name, "江夏区");

    assert_eq!(
        parse_windows_proxy_server("127.0.0.1:10808"),
        Some("http://127.0.0.1:10808".to_string())
    );
    assert_eq!(
        parse_windows_proxy_server("http=127.0.0.1:7890;https=127.0.0.1:7891"),
        Some("http://127.0.0.1:7891".to_string())
    );
}

#[test]
fn photon_feature_parses_name_address_and_wgs84() {
    let feature = serde_json::json!({
        "type": "Feature",
        "geometry": {
            "type": "Point",
            "coordinates": [116.3975, 39.9087]
        },
        "properties": {
            "name": "天安门广场",
            "state": "北京市",
            "city": "北京市",
            "district": "东城区",
            "street": "东长安街"
        }
    });
    let res = super::places::parse_photon_feature(&feature, "天安门").expect("parse photon feature");
    assert_eq!(res.name, "天安门广场");
    assert_eq!(res.address, "北京市 北京市 东城区 东长安街");
    assert!((res.lat - 39.9087).abs() < 1e-6);
    assert!((res.lon - 116.3975).abs() < 1e-6);
    assert_eq!(res.source, "photon");
}
