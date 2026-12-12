//! Unit tests for campus profile parsing, coordinate conversion, and persistence.

use super::*;

#[test]
fn test_builtin_beijing_default_profile_matches_defaults() {
    let profile = builtin_beijing_default_profile();
    assert_eq!(profile.campus_id, "beijing-default");
    assert_eq!(profile.campus_name, "默认区域（北京）");
    assert_eq!(profile.address, "北京市");
    assert!((profile.default_start_lat() - DEFAULT_START_LAT).abs() < 1e-6);
    assert!((profile.default_start_lon() - DEFAULT_START_LON).abs() < 1e-6);
    assert!(profile.stadium_anchors_wgs84.is_empty());
    assert!(profile.landmarks.is_empty());
    assert_eq!(REQUIRED_ANDROID_VERSION, "12");
}

#[test]
fn test_load_generic_gcj02_template_auto_converts_to_wgs84() {
    let generic_raw = include_str!("../../data/campuses/generic_template.campus.json");
    let prof = parse_campus_json_str(generic_raw, None).unwrap();
    assert_eq!(prof.coord_system, CoordSystem::Wgs84);
    assert!((prof.default_start_lat() - 39.9042).abs() > 0.0005);
    assert!((prof.default_start_lon() - 116.4074).abs() > 0.001);
    assert!((prof.default_start_gcj02[0] - 39.9042).abs() < 2e-5);
    assert!((prof.default_start_gcj02[1] - 116.4074).abs() < 2e-5);
    assert_eq!(prof.stadium_anchors_wgs84.len(), 6);
    assert_eq!(prof.landmarks.len(), 1);
}

#[test]
fn test_load_bd09_and_export_roundtrip() {
    let (blat, blon) = convert_coord(
        DEFAULT_START_LAT,
        DEFAULT_START_LON,
        CoordSystem::Wgs84,
        CoordSystem::Bd09,
    );
    let bd_json = serde_json::json!({
        "campus_id": "test-bd09",
        "campus_name": "测试 BD09 校区",
        "coord_system": "bd09",
        "default_start": [blat, blon],
        "landmarks": [
            { "id": "gate", "name": "正门", "lat": blat, "lon": blon }
        ]
    });
    let tmp_in = std::env::temp_dir().join(format!("budao_rs_campus_in_{}.campus.json", std::process::id()));
    let tmp_out = std::env::temp_dir().join(format!("budao_rs_campus_out_{}.campus.json", std::process::id()));
    let payload = serde_json::to_string(&bd_json).unwrap();
    fs::write(&tmp_in, payload).unwrap();

    let loaded = load_campus_file(&tmp_in).unwrap();
    assert!((loaded.default_start_lat() - DEFAULT_START_LAT).abs() < 1e-4);
    assert!((loaded.default_start_lon() - DEFAULT_START_LON).abs() < 1e-4);

    export_campus_file(&loaded, &tmp_out).unwrap();
    let reloaded = load_campus_file(&tmp_out).unwrap();
    assert_eq!(reloaded.campus_id, "test-bd09");
    assert_eq!(reloaded.landmarks.len(), 1);

    let _ignored_in = fs::remove_file(&tmp_in);
    let _ignored_out = fs::remove_file(&tmp_out);
}

#[test]
fn test_rejects_swapped_lat_lon_and_invalid_anchor_count() {
    let swapped = r#"{
        "campus_name": "Bad Order",
        "coord_system": "wgs84",
        "default_start": [116.40, 39.90]
    }"#;
    assert!(parse_campus_json_str(swapped, None).is_err());

    let bad_anchors = r#"{
        "campus_name": "Bad Anchors",
        "coord_system": "wgs84",
        "default_start": [39.90, 116.40],
        "stadium_anchors": [[39.90, 116.40], [39.91, 116.40]]
    }"#;
    assert!(parse_campus_json_str(bad_anchors, None).is_err());
}
