//! `PreparedRoute` (lap-locked stadium route) and unified `ActiveRoute` enum.

use super::polyline::Track;
use super::stadium::{route_offset, StadiumBand, StadiumPlan};
use super::{LoopType, ProjectionResult, RouteMode};
use crate::geo::LatLon;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Multi-lap stadium route pre-sampled and validated against `StadiumBand` boundaries.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PreparedRoute {
    pub plan: StadiumPlan,
    pub band: StadiumBand,
    pub track: Track,
    pub total_distance_m: f64,
    pub lap_length_m: f64,
}

impl PreparedRoute {
    /// Sample and validate a full multi-lap `PreparedRoute` inside `band`.
    pub fn new(band: StadiumBand, plan: StadiumPlan) -> Result<Self, String> {
        if plan.direction != -1 || plan.route_profile != "inner_counterclockwise_v2" {
            return Err("旧路线不符合逆时针内圈设置，请重新准备".to_string());
        }
        let distance = plan.laps * band.perimeter;
        let count = ((distance / 0.8).ceil() as usize).max(2);
        let mut pts = Vec::with_capacity(count + 1);
        for j in 0..=count {
            let progress = j as f64 / count as f64;
            let phase = plan.start_phase_m + (plan.direction as f64) * distance * progress;
            let point = band.point(phase, route_offset(&plan, phase, progress, band.perimeter));
            band.require_point(point)?;
            if let Some(&prev) = pts.last() {
                band.require_segment(prev, point)?;
            }
            pts.push(point);
        }
        let mut track = Track::new(&pts, false, 0.0, 1)?;
        track.mode = RouteMode::Stadium;
        track.loop_type = LoopType::Closed;
        let total_distance_m = track.length;
        let lap_length_m = track.length / plan.laps;
        track.total_distance_m = total_distance_m;
        track.lap_length_m = lap_length_m;
        Ok(Self {
            plan,
            band,
            track,
            total_distance_m,
            lap_length_m,
        })
    }

    /// Interpolated position at distance `d` meters.
    #[inline]
    pub fn position_at(&self, d: f64) -> LatLon {
        self.track.position_at(d)
    }

    /// Forward bearing in degrees at distance `d` meters.
    #[inline]
    pub fn bearing_at(&self, d: f64) -> f64 {
        self.track.bearing_at(d)
    }

    /// Upcoming turn angle within `lookahead_m` ahead of `d`.
    #[inline]
    pub fn turn_angle_at(&self, d: f64, lookahead_m: f64) -> f64 {
        self.track.turn_angle_at(d, lookahead_m)
    }

    fn indices_in_range(&self, lo: f64, hi: f64) -> Vec<usize> {
        let n_segs = self.track.path.len().saturating_sub(1);
        (0..n_segs)
            .filter(|&i| self.track.cum[i + 1] >= lo && self.track.cum[i] <= hi)
            .collect()
    }

    /// Lap-locked projection on multi-lap stadium route (prevents lap jumping from radial drift).
    pub fn project_point(
        &self,
        lat: f64,
        lon: f64,
        hint_dist_m: Option<f64>,
        window_m: Option<f64>,
    ) -> ProjectionResult {
        let Some(hint_raw) = hint_dist_m else {
            return self.track.project_point(lat, lon, None, window_m);
        };
        if self.lap_length_m <= 0.0 {
            return self.track.project_point(lat, lon, Some(hint_raw), window_m);
        }

        let lap = self.lap_length_m;
        let hint = hint_raw.clamp(0.0, self.total_distance_m);
        let win = window_m.unwrap_or_else(|| (lap * 0.25).clamp(80.0, 250.0));
        let half_win = (win * 0.5).min(lap * 0.25);

        let mut base_lap = (hint / lap).floor() * lap;
        if base_lap >= self.total_distance_m && self.total_distance_m > 0.0 {
            base_lap = (self.total_distance_m - lap).max(0.0);
        }
        let lap_end = (base_lap + lap).min(self.total_distance_m);

        let strict_indices = self.indices_in_range(base_lap, lap_end);
        let mut best = self
            .track
            .project_segments(lat, lon, &strict_indices, Some(hint), None);

        let near_edge = (hint - base_lap) <= half_win || (lap_end - hint) <= half_win;
        if best.map_or(true, |b| b.0 > 15.0) || near_edge {
            let lo = (base_lap - half_win).max(0.0);
            let hi = (lap_end + half_win).min(self.total_distance_m);
            let boundary_indices = self.indices_in_range(lo, hi);
            let boundary_win = best.filter(|b| b.0 <= 120.0).map(|_| half_win);
            if let Some(b_best) = self
                .track
                .project_segments(lat, lon, &boundary_indices, Some(hint), boundary_win)
            {
                if best.map_or(true, |cur| b_best.0 + 0.5 < cur.0) {
                    best = Some(b_best);
                }
            }
        }

        if let Some((err_m, _, proj_d)) = best.filter(|b| b.0 <= 120.0) {
            return ProjectionResult {
                dist_m: proj_d,
                err_m,
                bearing_deg: self.bearing_at(proj_d),
            };
        }

        let n_segs = self.track.path.len().saturating_sub(1);
        let all_indices: Vec<usize> = (0..n_segs).collect();
        if let Some(gb) = self.track.project_segments(lat, lon, &all_indices, Some(hint), None) {
            if best.map_or(true, |cur| gb.0 < cur.0) {
                best = Some(gb);
            }
        }
        let (err_m, _, proj_d) = best.unwrap_or((0.0, 0.0, 0.0));
        ProjectionResult {
            dist_m: proj_d,
            err_m,
            bearing_deg: self.bearing_at(proj_d),
        }
    }
}

/// Unified active route enum (`Track` or `PreparedRoute`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "data")]
pub enum ActiveRoute {
    Track(Track),
    Prepared(PreparedRoute),
}

impl ActiveRoute {
    /// Total route length in meters.
    pub fn length(&self) -> f64 {
        match self {
            Self::Track(t) => t.length,
            Self::Prepared(p) => p.total_distance_m,
        }
    }

    /// Single-lap length in meters.
    pub fn lap_length_m(&self) -> f64 {
        match self {
            Self::Track(t) => t.lap_length_m,
            Self::Prepared(p) => p.lap_length_m,
        }
    }

    /// Total configured distance in meters.
    pub fn total_distance_m(&self) -> f64 {
        match self {
            Self::Track(t) => t.total_distance_m,
            Self::Prepared(p) => p.total_distance_m,
        }
    }

    /// Whether the underlying track wraps modularly.
    pub fn closed(&self) -> bool {
        match self {
            Self::Track(t) => t.closed,
            Self::Prepared(_) => false,
        }
    }

    /// Route geometry mode (`Polyline` or `Stadium`).
    pub fn mode(&self) -> RouteMode {
        match self {
            Self::Track(t) => t.mode,
            Self::Prepared(_) => RouteMode::Stadium,
        }
    }

    /// Loop behavior (`Closed` or `BackAndForth`).
    pub fn loop_type(&self) -> LoopType {
        match self {
            Self::Track(t) => t.loop_type,
            Self::Prepared(_) => LoopType::Closed,
        }
    }

    /// Underlying path vertices in WGS-84.
    pub fn path(&self) -> &[LatLon] {
        match self {
            Self::Track(t) => &t.path,
            Self::Prepared(p) => &p.track.path,
        }
    }

    /// Interpolated position at distance `d` meters.
    pub fn position_at(&self, d: f64) -> LatLon {
        match self {
            Self::Track(t) => t.position_at(d),
            Self::Prepared(p) => p.position_at(d),
        }
    }

    /// Forward bearing in degrees at distance `d` meters.
    pub fn bearing_at(&self, d: f64) -> f64 {
        match self {
            Self::Track(t) => t.bearing_at(d),
            Self::Prepared(p) => p.bearing_at(d),
        }
    }

    /// Upcoming turn angle within `lookahead_m` ahead of `d`.
    pub fn turn_angle_at(&self, d: f64, lookahead_m: f64) -> f64 {
        match self {
            Self::Track(t) => t.turn_angle_at(d, lookahead_m),
            Self::Prepared(p) => p.turn_angle_at(d, lookahead_m),
        }
    }

    /// Project `(lat, lon)` onto the route with optional distance hint.
    pub fn project_point(
        &self,
        lat: f64,
        lon: f64,
        hint_dist_m: Option<f64>,
        window_m: Option<f64>,
    ) -> ProjectionResult {
        match self {
            Self::Track(t) => t.project_point(lat, lon, hint_dist_m, window_m),
            Self::Prepared(p) => p.project_point(lat, lon, hint_dist_m, window_m),
        }
    }

    /// Axis-aligned bounding box `(min_lat, min_lon, max_lat, max_lon)`.
    pub fn bbox(&self) -> (f64, f64, f64, f64) {
        match self {
            Self::Track(t) => t.bbox(),
            Self::Prepared(p) => p.track.bbox(),
        }
    }

    /// Compute a stable 16-hex-char SHA-256 route signature for breakpoint matching.
    pub fn route_sig(&self) -> String {
        let payload = match self {
            Self::Prepared(p) => {
                let anchors: Vec<[f64; 2]> = p
                    .band
                    .anchors
                    .iter()
                    .map(|a| {
                        let r = a.rounded(6);
                        [r.lat, r.lon]
                    })
                    .collect();
                let perim = (p.band.perimeter * 100.0).round() / 100.0;
                serde_json::json!(["stadium", perim, anchors])
            }
            Self::Track(t) => {
                let lap_len = (t.lap_length_m * 100.0).round() / 100.0;
                let mut samples = Vec::new();
                if t.path.len() >= 2 {
                    let step = (t.path.len() / 8).max(1);
                    for pt in t.path.iter().step_by(step).take(8) {
                        let r = pt.rounded(6);
                        samples.push([r.lat, r.lon]);
                    }
                    if let Some(last) = t.path.last() {
                        let r = last.rounded(6);
                        samples.push([r.lat, r.lon]);
                    }
                }
                serde_json::json!([t.mode.as_str(), t.loop_type.as_str(), lap_len, samples])
            }
        };
        let raw = serde_json::to_vec(&payload).unwrap_or_default();
        let digest = Sha256::digest(&raw);
        digest.iter().take(8).map(|b| format!("{b:02x}")).collect()
    }
}
