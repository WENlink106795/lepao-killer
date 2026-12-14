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

#[test]
fn overpass_query_uses_25s_server_timeout() {
    let q = super::osm_cache::build_overpass_query([39.90, 116.39, 39.91, 116.40]);
    assert!(q.contains("[timeout:25]"), "query={q}");
    assert!(q.contains("way[\"highway\"]"), "query={q}");
    assert!(q.contains("motorway|motorway_link"), "query={q}");
}

#[test]
fn osrm_route_url_prefers_routed_foot() {
    let p1 = LatLon::new(39.9087, 116.3975);
    let p2 = LatLon::new(39.9107, 116.4005);
    let url = super::osrm::osrm_route_url(super::osrm::OSRM_FOOT_BASE, p1, p2);
    assert!(
        url.starts_with("https://routing.openstreetmap.de/routed-foot/route/v1/foot/"),
        "url={url}"
    );
    assert!(url.contains("116.397500,39.908700;116.400500,39.910700"), "url={url}");
}

#[test]
fn amap_walking_parses_gcj_and_converts_to_wgs84() {
    use crate::geo::{gcj02_to_wgs84, wgs84_to_gcj02};

    let p1 = LatLon::new(39.908700, 116.397500);
    let mid = LatLon::new(39.909200, 116.398200);
    let p2 = LatLon::new(39.909700, 116.399000);
    let (g1_lat, g1_lon) = wgs84_to_gcj02(p1.lat, p1.lon);
    let (gm_lat, gm_lon) = wgs84_to_gcj02(mid.lat, mid.lon);
    let (g2_lat, g2_lon) = wgs84_to_gcj02(p2.lat, p2.lon);

    let sample = serde_json::json!({
        "status": "1",
        "infocode": "10000",
        "route": {
            "paths": [{
                "steps": [
                    { "polyline": format!("{g1_lon:.6},{g1_lat:.6};{gm_lon:.6},{gm_lat:.6}") },
                    { "polyline": format!("{gm_lon:.6},{gm_lat:.6};{g2_lon:.6},{g2_lat:.6}") }
                ]
            }]
        }
    });

    let pts = super::amap_walk::parse_amap_walking_json(&sample, p1, p2, 80.0)
        .expect("should parse valid amap walking response");
    assert_eq!(pts.len(), 3);
    let (exp_lat, exp_lon) = gcj02_to_wgs84(
        (g1_lat * 1e6).round() / 1e6,
        (g1_lon * 1e6).round() / 1e6,
    );
    assert!((pts[0].lat - exp_lat).abs() < 1e-6);
    assert!((pts[0].lon - exp_lon).abs() < 1e-6);
}

#[test]
fn amap_walking_rejects_bad_infocode() {
    let p1 = LatLon::new(39.9087, 116.3975);
    let p2 = LatLon::new(39.9097, 116.3990);
    let sample = serde_json::json!({
        "status": "1",
        "infocode": "10001",
        "route": {
            "paths": [{
                "steps": [{ "polyline": "116.4037,39.9101;116.4052,39.9111" }]
            }]
        }
    });
    assert!(super::amap_walk::parse_amap_walking_json(&sample, p1, p2, 80.0).is_none());
}

#[test]
fn needs_online_snap_true_without_local_graph() {
    struct EnvRestore(&'static str, Option<String>);
    impl Drop for EnvRestore {
        fn drop(&mut self) {
            match &self.1 {
                Some(v) => std::env::set_var(self.0, v),
                None => std::env::remove_var(self.0),
            }
        }
    }

    let tmp = std::env::temp_dir().join(format!("budao_rs_empty_cache_{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();
    let _restore = EnvRestore("LEPAO_ROAD_CACHE_DIR", std::env::var("LEPAO_ROAD_CACHE_DIR").ok());
    std::env::set_var("LEPAO_ROAD_CACHE_DIR", &tmp);

    let pts = vec![
        LatLon::new(29.6500, 91.1000),
        LatLon::new(29.6510, 91.1010),
        LatLon::new(29.6520, 91.1000),
    ];
    let mut doc = crate::routes::RouteDocument::new(
        pts,
        crate::routes::RouteMode::Polyline,
        crate::routes::LoopType::Closed,
        true,
        false,
    );
    let preview = doc.preview_layers(false);
    assert!(preview.fallback_count > 0, "fallback_count={}", preview.fallback_count);

    let mut core = crate::app_core::CoreState::init_default();
    core.route_doc = doc.clone();
    core.rebuild_route_cache(false);
    assert!(core.route_state_dto().needs_online_snap);

    doc.snap_road = false;
    core.route_doc = doc;
    core.rebuild_route_cache(false);
    assert!(!core.route_state_dto().needs_online_snap);

    let _ = fs::remove_dir_all(&tmp);
}
