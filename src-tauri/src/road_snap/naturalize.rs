//! Anti-straight polyline subdivision and dual-frequency sinusoidal lateral sway.

use crate::geo::{haversine_m, meters_per_degree, offset_meters, LatLon};
use rand::{Rng, SeedableRng};
use std::f64::consts::PI;

struct NaturalizeOpts {
    closed: bool,
    step_m: f64,
    sway_amp_m: f64,
    lane_bias_m: f64,
    seed: u64,
}

struct Sample {
    lat: f64,
    lon: f64,
    s: f64,
    nx: f64,
    ny: f64,
}

fn sample_polyline_edges(points: &[LatLon], is_closed: bool, step_m: f64) -> (Vec<Sample>, f64) {
    let core: &[LatLon] = if is_closed && points.first() == points.last() {
        &points[..points.len() - 1]
    } else {
        points
    };
    let mut edges: Vec<(LatLon, LatLon)> = core.windows(2).map(|w| (w[0], w[1])).collect();
    if is_closed && core.len() >= 2 {
        edges.push((*core.last().unwrap(), core[0]));
    }

    let mut samples = Vec::new();
    let mut cum_s = 0.0;
    let edge_count = edges.len();

    for (edge_idx, &(a, b)) in edges.iter().enumerate() {
        let seg_len = haversine_m(a.lat, a.lon, b.lat, b.lon);
        let (mlat, mlon) = meters_per_degree((a.lat + b.lat) * 0.5);
        let dn = (b.lat - a.lat) * mlat;
        let de = (b.lon - a.lon) * mlon;
        let norm_len = de.hypot(dn);
        let (nx, ny) = if norm_len > 1e-9 {
            (dn / norm_len, -(de / norm_len))
        } else {
            (0.0, 0.0)
        };

        let n_sub = (seg_len / step_m).ceil().max(1.0) as usize;
        let start_k = usize::from(edge_idx != 0);
        let end_k = if is_closed && edge_idx + 1 == edge_count {
            n_sub - 1
        } else {
            n_sub
        };
        for k in start_k..=end_k {
            let t = k as f64 / n_sub as f64;
            samples.push(Sample {
                lat: a.lat + t * (b.lat - a.lat),
                lon: a.lon + t * (b.lon - a.lon),
                s: cum_s + t * seg_len,
                nx,
                ny,
            });
        }
        cum_s += seg_len;
    }
    (samples, cum_s)
}

fn naturalize_single_pass(points: &[LatLon], opts: &NaturalizeOpts) -> Vec<LatLon> {
    if points.len() < 2 {
        return points.to_vec();
    }
    let step_m = opts.step_m.max(1.0);
    let sway_amp_m = opts.sway_amp_m.max(0.0);
    let is_closed = opts.closed && points.len() >= 3;

    let (samples, total_len) = sample_polyline_edges(points, is_closed, step_m);
    if total_len <= 1e-6 || (sway_amp_m == 0.0 && opts.lane_bias_m == 0.0) {
        return samples.into_iter().map(|s| LatLon::new(s.lat, s.lon)).collect();
    }

    let mut rng = rand::rngs::StdRng::seed_from_u64(opts.seed);
    let phase1 = rng.gen_range(0.0..(2.0 * PI));
    let phase2 = rng.gen_range(0.0..(2.0 * PI));

    let k1 = (total_len / 55.0).round().max(2.0);
    let mut k2 = (total_len / 23.0).round().max(3.0);
    if (k2 - k1).abs() < 0.5 {
        k2 = k1 + 1.0;
    }

    let taper_m = step_m.min(total_len * 0.15);
    let max_lat_offset = sway_amp_m + opts.lane_bias_m.abs();
    let mut out = Vec::with_capacity(samples.len());

    for sm in samples {
        let env = if taper_m > 0.0 {
            1.0_f64.min(sm.s / taper_m).min((total_len - sm.s) / taper_m).max(0.0)
        } else {
            0.0
        };
        let (w1, w2) = if is_closed {
            (2.0 * PI * k1 * sm.s / total_len, 2.0 * PI * k2 * sm.s / total_len)
        } else {
            (2.0 * PI * sm.s / 55.0, 2.0 * PI * sm.s / 23.0)
        };
        let wave = (0.65 * (w1 + phase1).sin() + 0.35 * (w2 + phase2).sin()).clamp(-1.0, 1.0);
        let lat_offset_m =
            (env * (sway_amp_m * wave + opts.lane_bias_m)).clamp(-max_lat_offset, max_lat_offset);
        if lat_offset_m.abs() <= 1e-9 || (sm.nx == 0.0 && sm.ny == 0.0) {
            out.push(LatLon::new(sm.lat, sm.lon));
        } else {
            let (nlat, nlon) =
                offset_meters(sm.lat, sm.lon, lat_offset_m * sm.ny, lat_offset_m * sm.nx);
            out.push(LatLon::new(nlat, nlon));
        }
    }
    out
}

/// Subdivide long straight segments and apply smooth dual-frequency sinusoidal lateral sway & optional lane bias.
///
/// When `back_and_forth` is `true`, generates separated outbound + inbound paths with right-hand lane offset.
pub fn naturalize_polyline(
    points: &[LatLon],
    closed: bool,
    back_and_forth: bool,
    sway_amp_m: f64,
    lane_bias_m: f64,
) -> Vec<LatLon> {
    if points.len() < 2 || !sway_amp_m.is_finite() || !lane_bias_m.is_finite() {
        return points.to_vec();
    }
    let sway = sway_amp_m.max(0.0);
    let seed = ((points[0].lat * 1e5 + points[0].lon * 1e5 + points.last().unwrap().lat * 1e4)
        * 1000.0)
        .round() as i64 as u64;

    if !back_and_forth {
        let opts = NaturalizeOpts {
            closed,
            step_m: 12.0,
            sway_amp_m: sway,
            lane_bias_m,
            seed,
        };
        return naturalize_single_pass(points, &opts);
    }

    let bias = if lane_bias_m.abs() > 1e-6 { lane_bias_m } else { 0.9 };
    let outbound = naturalize_single_pass(
        points,
        &NaturalizeOpts {
            closed: false,
            step_m: 12.0,
            sway_amp_m: sway,
            lane_bias_m: bias,
            seed,
        },
    );
    let rev: Vec<LatLon> = points.iter().copied().rev().collect();
    let ret_seed = (((rev[0].lat * 1e5 + rev[0].lon * 1e5) * 1000.0).round() as u64) ^ 0x9E37_79B9;
    let inbound = naturalize_single_pass(
        &rev,
        &NaturalizeOpts {
            closed: false,
            step_m: 12.0,
            sway_amp_m: sway,
            lane_bias_m: bias,
            seed: ret_seed,
        },
    );
    let mut combined = outbound;
    if inbound.len() > 1 {
        combined.extend_from_slice(&inbound[1..]);
    }
    combined
}
