//! Unit tests for MotionEngine pace sampling, breakpoint resume, rejoin, and fault tolerance.

use super::*;
use crate::geo::offset_meters;
use crate::routes::{build_polyline_route, make_plan, LoopType, PreparedRoute, StadiumBand};

fn make_rect_route(shift_east_m: f64, corner_radius_m: f64) -> ActiveRoute {
    let raw = [
        (39.904200, 116.407400),
        (39.905100, 116.407400),
        (39.905100, 116.408600),
        (39.904200, 116.408600),
    ];
    let pts: Vec<LatLon> = raw
        .iter()
        .map(|&(lat, lon)| {
            let (nlat, nlon) = offset_meters(lat, lon, 0.0, shift_east_m);
            LatLon::new(nlat, nlon)
        })
        .collect();
    let track = build_polyline_route(
        &pts,
        LoopType::Closed,
        corner_radius_m,
        false,
        false,
        0.0,
        false,
    )
    .expect("rect route");
    ActiveRoute::Track(track)
}

#[test]
fn test_four_layer_pace_sampling_and_corner_slowdown_in_engine() {
    let cfg = PaceConfig {
        enabled: true,
        min_pace_min: 5.5,
        max_pace_min: 6.2,
        corner_slowdown: true,
        seed: Some(123),
        ..PaceConfig::default()
    };
    let route = make_rect_route(0.0, 0.0);
    let mut engine = MotionEngine::new(DEFAULT_START_LAT, DEFAULT_START_LON, cfg);
    engine.set_natural_sway(false);
    engine.start_route(route.clone(), Some(2.0), true, false).unwrap();

    for _ in 0..40 {
        let _s = engine.step(0.5);
    }
    let straight_snap = engine.snapshot();
    assert!(!straight_snap.pace_history.is_empty());

    engine.route_dist = 88.0;
    let corner_angle = route.turn_angle_at(88.0, CORNER_LOOKAHEAD_M);
    assert!(corner_angle > 60.0, "corner_angle={corner_angle}");

    let mut corner_snap = engine.snapshot();
    for _ in 0..6 {
        corner_snap = engine.step(0.5);
    }
    assert!(corner_snap.pace_sample.corner_factor < 0.965);
    assert_eq!(corner_snap.pace_sample.phase_label, "急弯减速");
    assert!(corner_snap.speed_ms < straight_snap.speed_ms);
}

#[test]
fn test_zero_teleport_breakpoint_resume_and_back_and_forth_leg_preservation() {
    let pts = vec![
        LatLon::new(39.904200, 116.407400),
        LatLon::new(39.905450, 116.407400),
    ];
    let track = build_polyline_route(
        &pts,
        LoopType::BackAndForth,
        0.0,
        false,
        true,
        1.2,
        false,
    )
    .unwrap();
    let route = ActiveRoute::Track(track);

    let mut engine = MotionEngine::new(
        DEFAULT_START_LAT,
        DEFAULT_START_LON,
        PaceConfig {
            seed: Some(88),
            ..PaceConfig::default()
        },
    );
    engine.start_route(route.clone(), Some(2.0), true, false).unwrap();

    let half = route.lap_length_m() * 0.5;
    while engine.snapshot().route_progress_m <= half + 15.0 {
        let _s = engine.step(0.5);
    }
    let paused_snap = engine.snapshot();
    let paused_lat = paused_snap.lat;
    let paused_lon = paused_snap.lon;
    let paused_progress = paused_snap.route_progress_m;
    let paused_run_m = paused_snap.route_run_m;

    engine.stop_motion();
    engine.start_route(route, Some(2.0), false, true).unwrap();
    let resumed_snap = engine.snapshot();

    assert!((resumed_snap.lat - paused_lat).abs() < 1e-7);
    assert!((resumed_snap.lon - paused_lon).abs() < 1e-7);
    assert!((resumed_snap.route_progress_m - paused_progress).abs() <= 2.0);
    assert!((resumed_snap.route_run_m - paused_run_m).abs() < 1e-6);
    assert!(!resumed_snap.rejoin_active);
}

#[test]
fn test_pause_edit_trajectory_45m_east_resume_smooth_rejoin_preserves_run_m_and_pace() {
    let route_a = make_rect_route(0.0, 2.5);
    let mut engine = MotionEngine::new(
        DEFAULT_START_LAT,
        DEFAULT_START_LON,
        PaceConfig {
            seed: Some(2026),
            ..PaceConfig::default()
        },
    );
    engine.set_natural_sway(false);
    engine.start_route(route_a, Some(2.0), true, false).unwrap();

    for _ in 0..80 {
        let _s = engine.step(0.5);
    }
    let before_pause = engine.snapshot();
    assert!(before_pause.route_run_m > 80.0);
    let saved_run_m = before_pause.route_run_m;
    let saved_base_pace = before_pause.pace_sample.session_base_pace_s;
    let saved_pos = LatLon::new(before_pause.lat, before_pause.lon);

    engine.stop_motion();
    let route_b = make_rect_route(45.0, 2.5);
    assert_ne!(before_pause.route_sig, route_b.route_sig());

    engine.start_route(route_b.clone(), Some(2.0), false, true).unwrap();
    let after_resume = engine.snapshot();
    assert_eq!(after_resume.mode, "route");
    assert!(after_resume.rejoin_active);
    assert!(after_resume.route_edited);
    assert!((after_resume.lat - saved_pos.lat).abs() < 1e-9);
    assert!((after_resume.lon - saved_pos.lon).abs() < 1e-9);
    assert!((after_resume.route_run_m - saved_run_m).abs() < 1e-6);
    assert!((after_resume.pace_sample.session_base_pace_s - saved_base_pace).abs() < 1e-6);

    let mut joined = false;
    for _ in 0..80 {
        let s = engine.step(0.5);
        if !s.rejoin_active {
            joined = true;
            break;
        }
    }
    assert!(joined, "runner must smoothly walk onto edited route 45m east");
    let final_snap = engine.snapshot();
    assert!(final_snap.route_run_m >= saved_run_m + 40.0);
    let proj = route_b.project_point(final_snap.lat, final_snap.lon, None, None);
    assert!(proj.err_m <= 2.5, "err_m={}", proj.err_m);
}

#[test]
fn test_stadium_prepared_route_zero_lateral_drift_and_auto_stop() {
    let anchors = vec![
        LatLon::new(39.904960, 116.407360),
        LatLon::new(39.904623, 116.407774),
        LatLon::new(39.903800, 116.407822),
        LatLon::new(39.903443, 116.407430),
        LatLon::new(39.903780, 116.407016),
        LatLon::new(39.904603, 116.406968),
    ];
    let band = StadiumBand::new(&anchors, -2.0, 0.75, true).unwrap();
    let plan = make_plan(&band, 2.0, Some(0.0), Some(1)).unwrap();
    let prep = PreparedRoute::new(band.clone(), plan).unwrap();
    let route = ActiveRoute::Prepared(prep);

    let mut engine = MotionEngine::new(
        DEFAULT_START_LAT,
        DEFAULT_START_LON,
        PaceConfig {
            seed: Some(11),
            ..PaceConfig::default()
        },
    );
    engine.set_natural_sway(true);
    engine.start_route(route, Some(0.08), true, false).unwrap();

    for _ in 0..80 {
        let s = engine.step(0.5);
        band.require_point(LatLon::new(s.lat, s.lon))
            .expect("PreparedRoute must never drift outside stadium band");
        if s.mode == "idle" {
            break;
        }
    }
    let end = engine.snapshot();
    assert_eq!(end.mode, "idle");
    assert!(end.route_run_m >= 80.0);
}

#[test]
fn test_joystick_override_hold_and_checkpoint_restore() {
    let mut engine = MotionEngine::new(
        DEFAULT_START_LAT,
        DEFAULT_START_LON,
        PaceConfig {
            seed: Some(7),
            ..PaceConfig::default()
        },
    );
    engine.set_speed_override(3.5);
    engine.set_joystick(Some(90.0), 1.0);
    let s1 = engine.step(1.0);
    assert_eq!(s1.mode, "joystick");
    assert!(s1.moved_m > 2.0);
    assert_eq!(s1.pace_sample.phase_label, "手动接管");

    engine.set_hold_joystick(true);
    engine.set_joystick(None, 0.0);
    assert_eq!(engine.snapshot().mode, "joystick");

    let ckpt = engine.export_progress(None);
    let mut engine2 = MotionEngine::default();
    assert!(engine2.restore_progress(&ckpt, true));
    assert!(engine2.has_resumable_progress());
    assert!((engine2.snapshot().moved_m - s1.moved_m).abs() < 1e-2);

    engine.emergency_stop();
    assert_eq!(engine.snapshot().mode, "idle");
    assert_eq!(engine.snapshot().speed_ms, 0.0);
}

#[test]
fn test_fresh_start_and_cross_city_snap_directly_to_route_start_without_rejoin() {
    let route_far = make_rect_route(500.0, 0.0);
    let route_start = route_far.position_at(0.0);
    let mut engine = MotionEngine::new(DEFAULT_START_LAT, DEFAULT_START_LON, PaceConfig::default());
    assert!(!engine.has_resumable_progress());

    engine.start_route(route_far, Some(2.0), false, true).unwrap();
    let snap = engine.snapshot();
    assert_eq!(snap.mode, "route");
    assert!(!snap.rejoin_active);
    assert_eq!(snap.route_progress_m, 0.0);
    assert!((snap.lat - route_start.lat).abs() < 1e-8);
    assert!((snap.lon - route_start.lon).abs() < 1e-8);

    let _s = engine.step(2.0);
    engine.stop_motion();
    assert!(engine.has_resumable_progress());

    let shanghai_pts = vec![
        LatLon::new(31.230400, 121.473700),
        LatLon::new(31.231400, 121.473700),
        LatLon::new(31.231400, 121.474900),
        LatLon::new(31.230400, 121.474900),
    ];
    let remote_track = build_polyline_route(&shanghai_pts, LoopType::Closed, 0.0, false, false, 0.0, false).unwrap();
    let remote_route = ActiveRoute::Track(remote_track);
    let remote_start = remote_route.position_at(0.0);

    engine.start_route(remote_route, Some(2.0), false, true).unwrap();
    let snap2 = engine.snapshot();
    assert!(!snap2.rejoin_active);
    assert_eq!(snap2.route_run_m, 0.0);
    assert_eq!(snap2.route_progress_m, 0.0);
    assert!((snap2.lat - remote_start.lat).abs() < 1e-8);
    assert!((snap2.lon - remote_start.lon).abs() < 1e-8);
}

#[test]
fn test_send_position_transient_failures_tolerate_under_threshold_and_pause_at_five() {
    use crate::mumu::MumuClient;
    use std::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let dead_port = listener.local_addr().unwrap().port();
    drop(listener);

    let dead_client = MumuClient {
        vm_index: 0,
        gateway_port: dead_port,
        manager_path: None,
        adb_path: None,
        serial: "127.0.0.1:16384".to_string(),
        mumu_coord: "bd09".to_string(),
        offset_north_m: 0.0,
        offset_east_m: 0.0,
    };

    let mut engine = MotionEngine::default();
    engine.attach_client(Some(dead_client));
    engine.set_joystick(Some(90.0), 1.0);

    for i in 1..MAX_CONSECUTIVE_SEND_FAILURES {
        let snap = engine.step(0.2);
        assert_eq!(snap.mode, "joystick", "transient failure #{i} must not stop motion");
    }
    let logs_before = engine.drain_logs();
    assert!(logs_before.iter().any(|l| l.contains("(1/5)")));
    assert!(logs_before.iter().any(|l| l.contains("(4/5)")));

    let snap5 = engine.step(0.2);
    assert_eq!(snap5.mode, "idle");
    let logs5 = engine.drain_logs();
    assert!(logs5.iter().any(|l| l.contains("连续 5 次") && l.contains("自动暂停")));
}
