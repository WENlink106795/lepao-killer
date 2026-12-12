//! Offline 11-scenario simulation suite for verifying pacing, checkpoint punching, and loop tracks.

use super::SimScenarioResult;
use crate::mumu::meters_per_degree;
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};

const R_EARTH: f64 = 6_371_008.8;

fn haversine_m(lat1: f64, lon1: f64, lat2: f64, lon2: f64) -> f64 {
    let p1 = lat1.to_radians();
    let p2 = lat2.to_radians();
    let dp = p2 - p1;
    let dl = (lon2 - lon1).to_radians();
    let a = (dp / 2.0).sin().powi(2) + p1.cos() * p2.cos() * (dl / 2.0).sin().powi(2);
    2.0 * R_EARTH * (a.sqrt().min(1.0)).asin()
}

fn offset_meters(lat: f64, lon: f64, dn: f64, de: f64) -> (f64, f64) {
    let (mlat, mlon) = meters_per_degree(lat);
    (lat + dn / mlat, lon + de / mlon)
}

fn step_toward(from: (f64, f64), to: (f64, f64), step_m: f64) -> (f64, f64) {
    let dist = haversine_m(from.0, from.1, to.0, to.1);
    if dist <= step_m || dist < 1e-6 {
        return to;
    }
    let ratio = step_m / dist;
    (
        from.0 + (to.0 - from.0) * ratio,
        from.1 + (to.1 - from.1) * ratio,
    )
}

#[derive(Clone, Copy)]
enum SimTrackKind {
    Free,
    Stadium,
    PolylineClosed,
    PolylineBackAndForth,
}

struct SimScenarioSpec {
    name: &'static str,
    start: (f64, f64),
    cps_offsets: Vec<(f64, f64)>,
    idle_s: f64,
    target_km: f64,
    track: SimTrackKind,
    seed: u64,
}

fn densify_segments(pts: &[(f64, f64)], closed: bool) -> Vec<(f64, f64)> {
    let mut dense = Vec::new();
    let n = pts.len();
    let segs = if closed { n } else { n.saturating_sub(1) };
    for i in 0..segs {
        let a = pts[i];
        let b = pts[(i + 1) % n];
        let seg_m = haversine_m(a.0, a.1, b.0, b.1);
        let sub = (seg_m / 4.0).ceil().max(4.0) as usize;
        for s in 0..sub {
            let t = s as f64 / sub as f64;
            dense.push((a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t));
        }
    }
    dense
}

fn build_stadium_loop(start: (f64, f64), angle_deg: f64) -> Vec<(f64, f64)> {
    let theta = angle_deg.to_radians();
    let raw = [
        (80.0, 0.0),
        (50.0, 30.0),
        (-50.0, 30.0),
        (-80.0, 0.0),
        (-50.0, -30.0),
        (50.0, -30.0),
    ];
    let anchors: Vec<(f64, f64)> = raw
        .iter()
        .map(|&(n, e)| {
            let rn = n * theta.cos() - e * theta.sin();
            let re = n * theta.sin() + e * theta.cos();
            offset_meters(start.0, start.1, rn, re)
        })
        .collect();
    densify_segments(&anchors, true)
}

fn build_polyline_loop(start: (f64, f64), back_and_forth: bool) -> Vec<(f64, f64)> {
    let p0 = start;
    let p1 = offset_meters(start.0, start.1, 160.0, 0.0);
    let p2 = offset_meters(start.0, start.1, 160.0, 120.0);
    let pts = if back_and_forth {
        vec![p0, p1, p2, p1, p0]
    } else {
        vec![p0, p1, p2, p0]
    };
    densify_segments(&pts, false)
}

struct SimRunnerState {
    pos: (f64, f64),
    pending_cps: Vec<(f64, f64)>,
    clock_s: f64,
    total_dist_m: f64,
    punched: u32,
    active_cp: Option<(f64, f64)>,
    dwell_s: f64,
    track_idx: usize,
    cruise_heading_rad: f64,
    max_step_m: f64,
    finish_confirm: u32,
}

fn compute_sim_speed(spec: &SimScenarioSpec, state: &SimRunnerState, tick: usize, rng: &mut StdRng) -> f64 {
    let desired_avg_pace_s = if spec.idle_s > 0.0 { 355.0 } else { 360.0 };
    let expected_dist_m = (state.clock_s * 1000.0 / desired_avg_pace_s).max(0.0);
    let deficit_m = expected_dist_m - state.total_dist_m;
    let base_pace_s = rng.gen_range(320.0..=400.0);
    let mut speed_ms = 1000.0 / base_pace_s;
    if deficit_m > 10.0 {
        speed_ms = (speed_ms + (deficit_m / 60.0).min(1.6)).clamp(2.30, 4.40);
    } else if deficit_m < -15.0 {
        speed_ms = (speed_ms - 0.35).clamp(2.30, 4.40);
    }
    let wave = 1.0 + 0.05 * ((tick as f64) * 0.12).sin();
    (speed_ms * wave).clamp(2.30, 4.40)
}

fn advance_track_pos(
    pos: (f64, f64),
    track_pts: &[(f64, f64)],
    track_idx: &mut usize,
    step_m: f64,
) -> (f64, f64) {
    let mut rem = step_m;
    let mut cur = pos;
    while rem > 0.2 {
        let target_pt = track_pts[(*track_idx + 1) % track_pts.len()];
        let d = haversine_m(cur.0, cur.1, target_pt.0, target_pt.1);
        if d <= rem {
            cur = target_pt;
            *track_idx = (*track_idx + 1) % track_pts.len();
            rem -= d;
        } else {
            cur = step_toward(cur, target_pt, rem);
            rem = 0.0;
        }
    }
    cur
}

fn step_sim_tick(
    state: &mut SimRunnerState,
    track_pts: &[(f64, f64)],
    speed_ms: f64,
    dt: f64,
    rng: &mut StdRng,
) -> (f64, f64) {
    if let Some(cp) = state.active_cp {
        if haversine_m(state.pos.0, state.pos.1, cp.0, cp.1) <= 20.0 {
            state.dwell_s += dt;
            if state.dwell_s >= 2.0 {
                state.punched += 1;
                state.active_cp = None;
                state.dwell_s = 0.0;
            }
            return state.pos;
        }
        return step_toward(state.pos, cp, speed_ms * dt);
    }
    if !track_pts.is_empty() {
        return advance_track_pos(state.pos, track_pts, &mut state.track_idx, speed_ms * dt);
    }
    state.cruise_heading_rad += 0.025 + rng.gen_range(-0.01..=0.01);
    let dn = speed_ms * dt * state.cruise_heading_rad.cos();
    let de = speed_ms * dt * state.cruise_heading_rad.sin();
    offset_meters(state.pos.0, state.pos.1, dn, de)
}

fn run_single_sim_scenario(spec: &SimScenarioSpec) -> SimScenarioResult {
    let mut rng = StdRng::seed_from_u64(spec.seed);
    let track_pts = match spec.track {
        SimTrackKind::Free => Vec::new(),
        SimTrackKind::Stadium => build_stadium_loop(spec.start, 37.0),
        SimTrackKind::PolylineClosed => build_polyline_loop(spec.start, false),
        SimTrackKind::PolylineBackAndForth => build_polyline_loop(spec.start, true),
    };
    let pending_cps: Vec<(f64, f64)> = spec
        .cps_offsets
        .iter()
        .map(|&(dn, de)| offset_meters(spec.start.0, spec.start.1, dn, de))
        .collect();
    let cp_needed = pending_cps.len() as u32;
    let mut state = SimRunnerState {
        pos: track_pts.first().copied().unwrap_or(spec.start),
        pending_cps,
        clock_s: spec.idle_s,
        total_dist_m: 0.0,
        punched: 0,
        active_cp: None,
        dwell_s: 0.0,
        track_idx: 0,
        cruise_heading_rad: 0.0,
        max_step_m: 0.0,
        finish_confirm: 0,
    };

    let target_m = spec.target_km * 1000.0;
    let dt = 1.0f64;
    for tick in 0..8000 {
        if state.active_cp.is_none() && !state.pending_cps.is_empty() && state.total_dist_m >= 250.0 {
            state.active_cp = Some(state.pending_cps.remove(0));
            state.dwell_s = 0.0;
        }
        let speed_ms = compute_sim_speed(spec, &state, tick, &mut rng);
        let next_pos = step_sim_tick(&mut state, &track_pts, speed_ms, dt, &mut rng);
        let step = haversine_m(state.pos.0, state.pos.1, next_pos.0, next_pos.1);
        state.max_step_m = state.max_step_m.max(step);
        state.total_dist_m += step;
        state.pos = next_pos;
        state.clock_s += dt;

        if state.punched >= cp_needed && state.total_dist_m >= target_m {
            state.finish_confirm += 1;
            if state.finish_confirm >= 2 {
                break;
            }
        } else {
            state.finish_confirm = 0;
        }
    }

    let distance_km = state.total_dist_m / 1000.0;
    let avg_pace_s = if distance_km > 0.0 { state.clock_s / distance_km } else { 0.0 };
    let avg_pace_str = format!("{:}'{:02}\"", (avg_pace_s as u32) / 60, (avg_pace_s as u32) % 60);
    let passed = state.punched >= cp_needed
        && state.total_dist_m >= target_m - 5.0
        && state.total_dist_m < target_m + 100.0
        && (180.0..=660.0).contains(&avg_pace_s)
        && state.finish_confirm >= 2
        && state.max_step_m < 10.0;

    SimScenarioResult {
        name: spec.name.to_string(),
        passed,
        distance_km,
        elapsed_s: state.clock_s,
        avg_pace_str,
        checkpoints: state.punched,
    }
}

/// Run the full 11-scenario offline simulation suite and return per-scenario results.
pub fn run_offline_sim_suite() -> Vec<SimScenarioResult> {
    let default_start = (39.904200, 116.407400);
    let mid_start = (31.230400, 121.473700);
    let five_cps = vec![
        (200.0, 160.0),
        (-120.0, 250.0),
        (100.0, -160.0),
        (-100.0, -200.0),
        (220.0, 60.0),
    ];
    let specs = [
        SimScenarioSpec { name: "常规：两个打卡点分布在起点两侧", start: default_start, cps_offsets: vec![(260.0, 240.0), (-180.0, 330.0)], idle_s: 0.0, target_km: 2.05, track: SimTrackKind::Free, seed: 101 },
        SimScenarioSpec { name: "起步拖延 60 秒：配速需要追回", start: default_start, cps_offsets: vec![(260.0, 240.0), (-180.0, 330.0)], idle_s: 60.0, target_km: 2.05, track: SimTrackKind::Free, seed: 102 },
        SimScenarioSpec { name: "打卡点在正东 520 米：方位需探测", start: default_start, cps_offsets: vec![(20.0, 520.0), (-300.0, 80.0)], idle_s: 0.0, target_km: 2.05, track: SimTrackKind::Free, seed: 103 },
        SimScenarioSpec { name: "单打卡点", start: mid_start, cps_offsets: five_cps[..1].to_vec(), idle_s: 0.0, target_km: 2.05, track: SimTrackKind::Free, seed: 104 },
        SimScenarioSpec { name: "三个打卡点", start: mid_start, cps_offsets: five_cps[..3].to_vec(), idle_s: 0.0, target_km: 2.05, track: SimTrackKind::Free, seed: 105 },
        SimScenarioSpec { name: "五个打卡点", start: mid_start, cps_offsets: five_cps.clone(), idle_s: 0.0, target_km: 3.05, track: SimTrackKind::Free, seed: 106 },
        SimScenarioSpec { name: "纯操场椭圆跑", start: mid_start, cps_offsets: Vec::new(), idle_s: 0.0, target_km: 2.05, track: SimTrackKind::Stadium, seed: 107 },
        SimScenarioSpec { name: "马路折返跑", start: mid_start, cps_offsets: Vec::new(), idle_s: 0.0, target_km: 2.05, track: SimTrackKind::PolylineBackAndForth, seed: 108 },
        SimScenarioSpec { name: "马路闭合跑", start: mid_start, cps_offsets: Vec::new(), idle_s: 0.0, target_km: 2.05, track: SimTrackKind::PolylineClosed, seed: 109 },
        SimScenarioSpec { name: "跨校坐标（北方）", start: (40.0, 116.0), cps_offsets: five_cps[..2].to_vec(), idle_s: 0.0, target_km: 2.05, track: SimTrackKind::Free, seed: 110 },
        SimScenarioSpec { name: "跨校坐标（南方）", start: (23.0, 113.0), cps_offsets: five_cps[..2].to_vec(), idle_s: 0.0, target_km: 2.05, track: SimTrackKind::Free, seed: 111 },
    ];
    specs.iter().map(run_single_sim_scenario).collect()
}
