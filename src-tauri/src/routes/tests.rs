//! Unit tests for Track projection, StadiumBand, PreparedRoute, and RouteDocument.

use super::*;
use crate::geo::{CoordSystem, LatLon};
use std::fs;

fn synthetic_beijing_anchors() -> Vec<LatLon> {
    vec![
        LatLon::new(39.904960, 116.407360),
        LatLon::new(39.904623, 116.407774),
        LatLon::new(39.903800, 116.407822),
        LatLon::new(39.903443, 116.407430),
        LatLon::new(39.903780, 116.407016),
        LatLon::new(39.904603, 116.406968),
    ]
}

#[test]
fn test_track_position_bearing_turn_angle_and_projection() {
    let p0 = LatLon::new(39.903000, 116.405000);
    let p1 = LatLon::new(39.904000, 116.405000);
    let p2 = LatLon::new(39.904000, 116.406350);
    let track = Track::new(&[p0, p1, p2], false, 0.0, 1).unwrap();

    let b_start = track.bearing_at(10.0);
    assert!(b_start < 1.0 || b_start > 359.0, "b_start={b_start}");

    assert!(track.turn_angle_at(20.0, 15.0) < 5.0);
    let turn_near_corner = track.turn_angle_at(102.0, 15.0);
    assert!(turn_near_corner > 75.0 && turn_near_corner < 105.0, "turn={turn_near_corner}");

    let mid = track.position_at(50.0);
    let proj = track.project_point(mid.lat, mid.lon, Some(48.0), None);
    assert!((proj.dist_m - 50.0).abs() < 1.0, "dist={}", proj.dist_m);
    assert!(proj.err_m < 0.5);
}

#[test]
fn test_back_and_forth_projection_does_not_wrap_around_to_return_leg() {
    let a = LatLon::new(39.903368, 116.405320);
    let b = LatLon::new(39.905000, 116.405320);
    let route = build_polyline_route(
        &[a, b],
        LoopType::BackAndForth,
        0.0,
        false,
        true,
        1.6,
        false,
    )
    .unwrap();

    let p_out = route.position_at(12.0);
    let proj = route.project_point(p_out.lat, p_out.lon, Some(12.0), None);
    assert!((proj.dist_m - 12.0).abs() < 3.0, "proj={}", proj.dist_m);
    assert!(proj.dist_m < route.length * 0.25);
}

#[test]
fn test_stadium_band_outlines_and_prepared_route_lap_lock() {
    let mut shuffled = synthetic_beijing_anchors();
    shuffled.swap(0, 3);
    shuffled.swap(1, 4);
    let band = StadiumBand::new(&shuffled, -2.0, 0.75, true).unwrap();
    assert!((band.perimeter - 400.0).abs() < 30.0, "perim={}", band.perimeter);

    let (inner, outer) = band.outline_polylines(24);
    assert_eq!(inner.len(), 49);
    assert_eq!(outer.len(), 49);
    assert_eq!(inner.first(), inner.last());

    let plan = make_plan(&band, 3.0, Some(0.0), Some(42)).unwrap();
    let prep = PreparedRoute::new(band, plan).unwrap();
    assert!((prep.total_distance_m - 3.0 * prep.lap_length_m).abs() < 1.0);

    let lap2_d = prep.lap_length_m + 50.0;
    let pt = prep.position_at(lap2_d);
    let proj = prep.project_point(pt.lat, pt.lon, Some(lap2_d - 2.0), None);
    assert!((proj.dist_m - lap2_d).abs() < 3.0, "lap-locked proj={}", proj.dist_m);

    let active = ActiveRoute::Prepared(prep);
    assert_eq!(active.route_sig().len(), 16);
}

#[test]
fn test_route_document_undo_redo_dual_layer_and_track_v2_roundtrip() {
    let road_tmp = std::env::temp_dir().join(format!("budao_rs_routes_graph_{}.json", std::process::id()));
    let road_json = serde_json::json!({
        "version": 1,
        "source": "campus",
        "bbox": [39.960, 116.360, 39.965, 116.365],
        "nodes": {
            "1": [39.9610, 116.3610],
            "2": [39.9625, 116.3613],
            "3": [39.9640, 116.3610],
            "4": [39.9640, 116.3640],
            "5": [39.9610, 116.3640]
        },
        "ways": [
            { "id": 7001, "highway": "footway", "nodes": ["1", "2", "3", "4", "5", "1"] }
        ]
    });
    fs::write(&road_tmp, serde_json::to_string(&road_json).unwrap()).unwrap();
    crate::road_snap::register_extra_road_graph(&road_tmp).unwrap();

    let mut doc = RouteDocument::new(
        vec![
            LatLon::new(39.96105, 116.36105),
            LatLon::new(39.96395, 116.36105),
        ],
        RouteMode::Polyline,
        LoopType::Closed,
        true,
        false,
    );
    doc.add_point(39.96105, 116.36395);
    assert_eq!(doc.waypoints.len(), 3);
    assert!(doc.can_undo());

    let flag = doc.toggle_segment_snap(1).unwrap();
    assert!(!flag);
    let preview = doc.preview_layers(false);
    assert_eq!(preview.raw.len(), 3);
    assert!(preview.resolved.len() > 3, "len={}", preview.resolved.len());

    assert!(doc.undo());
    assert!(doc.segment_snap[1]);
    assert!(doc.redo());
    assert!(!doc.segment_snap[1]);

    let inspect = doc.inspect(2.05, 6.0);
    assert!(inspect.lap_m > 100.0);
    assert_ne!(inspect.eta_text, "--");

    let tmp = std::env::temp_dir().join(format!("budao_rs_track_v2_{}.json", std::process::id()));
    doc.save_track_json(&tmp, CoordSystem::Gcj02, true, Some("beijing_test"))
        .unwrap();
    let loaded = RouteDocument::load_track_json(&tmp).unwrap();
    assert_eq!(loaded.waypoints.len(), 3);
    assert_eq!(loaded.segment_snap, vec![true, false, true]);
    assert!(loaded.snap_road);
    let _ignored_tmp = fs::remove_file(&tmp);
    let _ignored_road = fs::remove_file(&road_tmp);
}

#[test]
fn test_route_document_insert_move_remove_pop_and_apply_snap() {
    let mut doc = RouteDocument::default();
    doc.add_point(39.903368, 116.405320);
    doc.add_point(39.905800, 116.405200);
    doc.insert_point(1, 39.904500, 116.405250);
    assert_eq!(doc.waypoints.len(), 3);
    doc.move_point(1, 39.904600, 116.405300, true);
    assert!((doc.waypoints[1].lat - 39.904600).abs() < 1e-9);

    doc.apply_snap_result(
        vec![
            LatLon::new(39.903368, 116.405320),
            LatLon::new(39.904600, 116.405300),
            LatLon::new(39.905800, 116.405200),
        ],
        vec![],
        "campus",
    );
    assert_eq!(doc.snap_source, "campus");
    assert!(doc.remove_point(1).is_some());
    assert_eq!(doc.waypoints.len(), 2);
    assert!(doc.pop_point().is_some());
    assert_eq!(doc.waypoints.len(), 1);
}

#[test]
fn clear_to_polyline_single_undo_restores_stadium() {
    let mut doc = RouteDocument::new(
        synthetic_beijing_anchors(),
        RouteMode::Stadium,
        LoopType::Closed,
        true,
        true,
    );
    assert_eq!(doc.mode, RouteMode::Stadium);
    assert_eq!(doc.waypoints.len(), 6);

    doc.clear_to_polyline();
    assert!(doc.waypoints.is_empty());
    assert_eq!(doc.mode, RouteMode::Polyline);

    assert!(doc.undo());
    assert_eq!(doc.mode, RouteMode::Stadium);
    assert_eq!(doc.waypoints.len(), 6);
}

#[test]
fn apply_snap_result_silent_keeps_undo_depth() {
    let mut doc = RouteDocument::default();
    doc.add_point(39.9087, 116.3975);
    doc.add_point(39.9097, 116.3990);
    assert!(doc.can_undo());
    doc.apply_snap_result_silent(
        vec![
            LatLon::new(39.9087, 116.3975),
            LatLon::new(39.9092, 116.3982),
            LatLon::new(39.9097, 116.3990),
        ],
        vec![],
        "osrm_foot",
    );
    assert_eq!(doc.snap_source, "osrm_foot");
    assert_eq!(doc.snapped_points.as_ref().map(|p| p.len()), Some(3));
    assert!(doc.can_undo());
    // One undo should revert the second add_point directly (silent snap added no undo entry).
    assert!(doc.undo());
    assert_eq!(doc.waypoints.len(), 1);
}
