//! Unit tests for road graph snapping, A* routing, naturalization, and tile caching.

use super::osm_cache::tile_index;
use super::*;
use crate::geo::{haversine_m, LatLon};
use std::fs;
use std::path::Path;

fn write_beijing_test_tile(dir: &Path) {
    let tile_json = serde_json::json!({
        "version": 1,
        "source": "cache",
        "bbox": [39.900, 116.400, 39.910, 116.410],
        "nodes": {
            "1": [39.9030, 116.4050],
            "2": [39.9050, 116.4050],
            "3": [39.9050, 116.4080],
            "4": [39.9030, 116.4080]
        },
        "ways": [
            { "id": 1001, "highway": "footway", "nodes": ["1", "2", "3", "4", "1"] }
        ]
    });
    let (ilat, ilon) = tile_index(39.9042, 116.4074);
    let payload = serde_json::to_string(&tile_json).unwrap();
    fs::write(dir.join(format!("osm_tile_{ilat}_{ilon}.json")), payload).unwrap();
}

#[test]
fn test_default_road_graph_starts_empty() {
    let g = default_road_graph();
    assert!(g.is_empty());
    assert_eq!(g.edge_count(), 0);
    assert_eq!(g.source, "none");
    assert!(!g.covers_point(39.9042, 116.4074, 0.001));
}

#[test]
fn test_snap_point_and_polyline_offline_on_beijing_synthetic_graph() {
    let tmp = std::env::temp_dir().join(format!("budao_rs_bj_snap_{}", std::process::id()));
    let _ignored_pre = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();
    write_beijing_test_tile(&tmp);

    let a = LatLon::new(39.90305, 116.40505);
    let snap = snap_point_to_road_with_cache(a.lat, a.lon, 80.0, false, Some(&tmp));
    assert_eq!(snap.source, "cache");
    assert!(haversine_m(a.lat, a.lon, snap.point.lat, snap.point.lon) <= 80.0);

    let b = LatLon::new(39.90495, 116.40505);
    let c = LatLon::new(39.90495, 116.40795);
    let res = snap_polyline_detailed_with_opts(
        &[a, b, c],
        false,
        None,
        false,
        80.0,
        false,
        Some(&tmp),
    );
    assert_eq!(res.source, "cache");
    assert_eq!(res.snapped_count, 2);
    assert_eq!(res.fallback_count, 0);
    assert!(res.points.len() >= 3);

    let _ignored_post = fs::remove_dir_all(&tmp);
}

#[test]
fn test_segment_snap_flags_mix_snapped_and_straight() {
    let tmp = std::env::temp_dir().join(format!("budao_rs_bj_flags_{}", std::process::id()));
    let _ignored_pre = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();
    write_beijing_test_tile(&tmp);

    let a = LatLon::new(39.90305, 116.40505);
    let b = LatLon::new(39.90495, 116.40505);
    let c = LatLon::new(39.90305, 116.40795);

    let flags = [true, false];
    let res = snap_polyline_detailed_with_opts(
        &[a, b, c],
        false,
        Some(&flags),
        false,
        80.0,
        false,
        Some(&tmp),
    );
    assert_eq!(res.snapped_count, 1);
    assert_eq!(res.fallback_count, 0);
    assert!(res.points.len() >= 3);

    let _ignored_post = fs::remove_dir_all(&tmp);
}

#[test]
fn test_naturalize_polyline_bounds_and_back_and_forth() {
    let a = LatLon::new(39.903000, 116.405000);
    let b = LatLon::new(39.904500, 116.405000);
    let nat = naturalize_polyline(&[a, b], false, true, 1.6, 0.9);
    assert!(nat.len() > 10);
    let end_dist = haversine_m(a.lat, a.lon, nat.last().unwrap().lat, nat.last().unwrap().lon);
    assert!(end_dist < 3.0, "end_dist={end_dist}");
}

#[test]
fn test_road_edges_and_source_summary_with_beijing_cache() {
    let tmp = std::env::temp_dir().join(format!("budao_rs_bj_edges_{}", std::process::id()));
    let _ignored_pre = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();
    write_beijing_test_tile(&tmp);

    let edges = get_road_edges_in_bbox_with_cache(39.900, 116.400, 39.910, 116.410, 500, Some(&tmp));
    assert_eq!(edges.edge_count, 4);
    assert!(edges.sources.contains(&"cache".to_string()));

    let summary = get_road_source_summary_with_cache(39.9042, 116.4074, Some(&tmp));
    assert_eq!(summary.source, "cache");
    assert_eq!(summary.cached_tiles, 1);
    assert_eq!(summary.edge_count, 4);

    let _ignored_post = fs::remove_dir_all(&tmp);
}

#[test]
fn test_extra_road_graph_and_cached_tile_loading() {
    let tmp = std::env::temp_dir().join(format!("budao_rs_road_test_{}", std::process::id()));
    let _ignored_pre = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();

    let road_file = tmp.join("beijing_park_roads.json");
    let road_json = serde_json::json!({
        "version": 1,
        "source": "campus",
        "bbox": [40.010, 116.390, 40.020, 116.400],
        "nodes": {
            "1": [40.012, 116.391],
            "2": [40.012, 116.394],
            "3": [40.015, 116.394]
        },
        "ways": [
            { "id": 9001, "highway": "footway", "nodes": ["1", "2", "3"] }
        ]
    });
    let payload = serde_json::to_string(&road_json).unwrap();
    fs::write(&road_file, payload).unwrap();
    let edge_count = register_extra_road_graph(&road_file).expect("register extra road graph");
    assert_eq!(edge_count, 2);

    let res = snap_polyline_detailed_with_opts(
        &[LatLon::new(40.01205, 116.39105), LatLon::new(40.01495, 116.39395)],
        false,
        None,
        false,
        80.0,
        false,
        Some(&tmp),
    );
    assert_eq!(res.source, "campus");
    assert_eq!(res.snapped_count, 1);
    assert!(res.points.len() >= 3);

    let _ignored_post = fs::remove_dir_all(&tmp);
}
