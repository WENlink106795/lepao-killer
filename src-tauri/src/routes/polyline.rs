//! Polyline `Track` geometry, corner rounding, projection, and `build_polyline_route`.

use super::{LoopType, ProjectionResult, RouteMode};
use crate::geo::{angle_diff_deg, haversine_m, meters_per_degree, LatLon};
use crate::road_snap::{naturalize_polyline, snap_polyline_detailed, SnapDetailedResult};
use serde::{Deserialize, Serialize};

/// Sampled polyline track with cumulative arc-length table and optional road-snap metadata.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Track {
    pub raw: Vec<LatLon>,
    pub path: Vec<LatLon>,
    pub cum: Vec<f64>,
    pub length: f64,
    pub closed: bool,
    pub mode: RouteMode,
    pub loop_type: LoopType,
    pub total_distance_m: f64,
    pub lap_length_m: f64,
    pub snap_info: Option<SnapDetailedResult>,
}

impl Track {
    /// Build a `Track` from waypoints with optional quadratic Bezier corner rounding.
    pub fn new(
        waypoints: &[LatLon],
        closed: bool,
        corner_radius_m: f64,
        corner_segments: usize,
    ) -> Result<Self, String> {
        if waypoints.len() < 2 {
            return Err("至少需要 2 个顶点".to_string());
        }
        let mut pts = waypoints.to_vec();
        if closed && pts.first() != pts.last() {
            pts.push(pts[0]);
        }
        let raw = pts.clone();
        let rounded = if corner_radius_m > 0.0 {
            Self::round_corners(&pts, corner_radius_m, corner_segments.max(1), closed)
        } else {
            pts
        };
        let path = Self::dedupe(&rounded, 1e-9);
        if path.len() < 2 {
            return Err("路径点数不足 2".to_string());
        }
        let mut cum = Vec::with_capacity(path.len());
        cum.push(0.0);
        for w in path.windows(2) {
            let d = haversine_m(w[0].lat, w[0].lon, w[1].lat, w[1].lon);
            cum.push(*cum.last().unwrap() + d);
        }
        let length = *cum.last().unwrap();
        if length <= 0.0 || !length.is_finite() {
            return Err("路径长度为 0".to_string());
        }
        Ok(Self {
            raw,
            path,
            cum,
            length,
            closed,
            mode: RouteMode::Polyline,
            loop_type: if closed {
                LoopType::Closed
            } else {
                LoopType::BackAndForth
            },
            total_distance_m: length,
            lap_length_m: length,
            snap_info: None,
        })
    }

    fn dedupe(pts: &[LatLon], eps: f64) -> Vec<LatLon> {
        let mut out = vec![pts[0]];
        for &p in &pts[1..] {
            let last = *out.last().unwrap();
            if (p.lat - last.lat).abs() > eps || (p.lon - last.lon).abs() > eps {
                out.push(p);
            }
        }
        out
    }

    #[inline]
    fn toward(src: LatLon, dst: LatLon, dist: f64, total: f64) -> LatLon {
        if total <= 0.0 {
            return src;
        }
        let t = (dist / total).min(1.0);
        LatLon::new(src.lat + (dst.lat - src.lat) * t, src.lon + (dst.lon - src.lon) * t)
    }

    fn append_rounded_corner(
        out: &mut Vec<LatLon>,
        p_prev: LatLon,
        p_cur: LatLon,
        p_next: LatLon,
        radius_m: f64,
        segments: usize,
    ) {
        let d1 = haversine_m(p_cur.lat, p_cur.lon, p_prev.lat, p_prev.lon);
        let d2 = haversine_m(p_cur.lat, p_cur.lon, p_next.lat, p_next.lon);
        let lim1 = if d1 > 0.0 { d1 / 2.5 } else { radius_m };
        let lim2 = if d2 > 0.0 { d2 / 2.5 } else { radius_m };
        let r = radius_m.min(lim1).min(lim2);
        if r <= 0.5 {
            out.push(p_cur);
            return;
        }
        let a = Self::toward(p_cur, p_prev, r, d1);
        let b = Self::toward(p_cur, p_next, r, d2);
        for k in 0..=segments {
            let t = k as f64 / segments as f64;
            let omt = 1.0 - t;
            let lat = omt * omt * a.lat + 2.0 * omt * t * p_cur.lat + t * t * b.lat;
            let lon = omt * omt * a.lon + 2.0 * omt * t * p_cur.lon + t * t * b.lon;
            out.push(LatLon::new(lat, lon));
        }
    }

    fn round_corners(pts: &[LatLon], radius_m: f64, segments: usize, closed: bool) -> Vec<LatLon> {
        if !closed {
            if pts.len() < 3 {
                return pts.to_vec();
            }
            let mut out = vec![pts[0]];
            for i in 1..(pts.len() - 1) {
                Self::append_rounded_corner(&mut out, pts[i - 1], pts[i], pts[i + 1], radius_m, segments);
            }
            out.push(*pts.last().unwrap());
            return out;
        }
        if pts.len() < 4 {
            return pts.to_vec();
        }
        let core = if pts.first() == pts.last() {
            &pts[..pts.len() - 1]
        } else {
            pts
        };
        let n = core.len();
        let mut out = Vec::new();
        for i in 0..n {
            Self::append_rounded_corner(
                &mut out,
                core[(i + n - 1) % n],
                core[i],
                core[(i + 1) % n],
                radius_m,
                segments,
            );
        }
        if let Some(&first) = out.first() {
            out.push(first);
        }
        out
    }

    /// Interpolated position at distance `d` meters along the track.
    pub fn position_at(&self, distance_m: f64) -> LatLon {
        let d = if self.closed {
            distance_m.rem_euclid(self.length)
        } else {
            distance_m.clamp(0.0, self.length)
        };
        let mut lo = 0usize;
        let mut hi = self.cum.len() - 1;
        while lo + 1 < hi {
            let mid = (lo + hi) / 2;
            if self.cum[mid] <= d {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        let seg = self.cum[hi] - self.cum[lo];
        let t = if seg <= 0.0 { 0.0 } else { (d - self.cum[lo]) / seg };
        let a = self.path[lo];
        let b = self.path[hi];
        LatLon::new(a.lat + (b.lat - a.lat) * t, a.lon + (b.lon - a.lon) * t)
    }

    /// Forward bearing in degrees `[0.0, 360.0)` at distance `d`.
    pub fn bearing_at(&self, distance_m: f64) -> f64 {
        let probe_m = 6.0;
        let a = self.position_at(distance_m);
        let b = self.position_at(distance_m + probe_m);
        let (mlat, mlon) = meters_per_degree(a.lat);
        let dn = (b.lat - a.lat) * mlat;
        let de = (b.lon - a.lon) * mlon;
        if dn == 0.0 && de == 0.0 {
            return 0.0;
        }
        de.atan2(dn).to_degrees().rem_euclid(360.0)
    }

    /// Compute maximum upcoming turn angle (in degrees `0..=180`) within `lookahead_m` ahead of `d`.
    pub fn turn_angle_at(&self, distance_m: f64, lookahead_m: f64) -> f64 {
        let la = lookahead_m.max(2.0);
        let b0 = self.bearing_at(distance_m);
        let mut max_turn = 0.0_f64;
        for frac in [0.35, 0.7, 1.0] {
            let d_ahead = distance_m + la * frac;
            if !self.closed && d_ahead >= self.length {
                continue;
            }
            let b_ahead = self.bearing_at(d_ahead);
            max_turn = max_turn.max(angle_diff_deg(b0, b_ahead));
        }
        max_turn
    }

    fn eval_segment_proj(
        &self,
        i: usize,
        lat: f64,
        lon: f64,
        scale: (f64, f64),
        hint_dist_m: Option<f64>,
        window_m: Option<f64>,
    ) -> Option<(f64, f64, f64)> {
        let (mlat, mlon) = scale;
        let a = self.path[i];
        let b = self.path[i + 1];
        let ax = (a.lon - lon) * mlon;
        let ay = (a.lat - lat) * mlat;
        let dx = (b.lon - lon) * mlon - ax;
        let dy = (b.lat - lat) * mlat - ay;
        let len2 = dx * dx + dy * dy;
        let t = if len2 <= 1e-12 {
            0.0
        } else {
            (-(ax * dx + ay * dy) / len2).clamp(0.0, 1.0)
        };
        let err = (ax + t * dx).hypot(ay + t * dy);
        let proj_d = self.cum[i] + t * (self.cum[i + 1] - self.cum[i]);
        let diff = match hint_dist_m {
            Some(hint) => {
                let mut d = (proj_d - hint).abs();
                if self.closed && self.length > 0.0 {
                    d = d.min(self.length - d);
                }
                if window_m.is_some_and(|win| d > win + 1e-6) {
                    return None;
                }
                d
            }
            None => 0.0,
        };
        Some((err, diff, proj_d))
    }

    pub(crate) fn project_segments(
        &self,
        lat: f64,
        lon: f64,
        seg_indices: &[usize],
        hint_dist_m: Option<f64>,
        window_m: Option<f64>,
    ) -> Option<(f64, f64, f64)> {
        let scale = meters_per_degree(lat);
        let hint_weight = if hint_dist_m.is_some() { 0.05 } else { 0.0 };
        let mut best: Option<(f64, f64, f64)> = None;
        for &i in seg_indices {
            let Some(cand) = self.eval_segment_proj(i, lat, lon, scale, hint_dist_m, window_m) else {
                continue;
            };
            let cand_score = cand.0 + hint_weight * cand.1;
            let replace = match best {
                None => true,
                Some(b) => {
                    let best_score = b.0 + hint_weight * b.1;
                    (cand_score + 1e-6 < best_score)
                        || ((cand_score - best_score).abs() <= 1e-6 && cand.1 < b.1)
                }
            };
            if replace {
                best = Some(cand);
            }
        }
        best
    }

    fn windowed_indices(&self, hint: f64, win: f64, n_segs: usize) -> Vec<usize> {
        let allow_wrap = self.closed && self.loop_type != LoopType::BackAndForth;
        let shifts: &[f64] = if allow_wrap {
            &[0.0, -self.length, self.length]
        } else {
            &[0.0]
        };
        (0..n_segs)
            .filter(|&i| {
                let s0 = self.cum[i];
                let s1 = self.cum[i + 1];
                shifts.iter().any(|&sh| s1 >= hint - win + sh && s0 <= hint + win + sh)
            })
            .collect()
    }

    /// Orthogonal projection in local meters onto the track, with `back_and_forth` leg guard and `err + 0.05 * diff` tie-break.
    pub fn project_point(
        &self,
        lat: f64,
        lon: f64,
        hint_dist_m: Option<f64>,
        window_m: Option<f64>,
    ) -> ProjectionResult {
        let n_segs = self.path.len().saturating_sub(1);
        let all_indices: Vec<usize> = (0..n_segs).collect();
        let norm_hint = hint_dist_m.map(|h| {
            if self.closed && self.length > 0.0 {
                h.rem_euclid(self.length)
            } else {
                h.clamp(0.0, self.length)
            }
        });

        let mut best = norm_hint.filter(|_| self.length > 0.0).and_then(|hint| {
            let win = window_m.unwrap_or_else(|| (self.length * 0.25).clamp(80.0, 250.0));
            let win_indices = self.windowed_indices(hint, win, n_segs);
            let mut local = self.project_segments(lat, lon, &win_indices, Some(hint), Some(win));
            if local.is_some_and(|b| b.0 > 120.0) {
                if let Some(gb) = self.project_segments(lat, lon, &all_indices, Some(hint), None) {
                    if gb.0 < local.unwrap().0 {
                        local = Some(gb);
                    }
                }
            }
            local
        });

        if best.is_none() {
            best = self.project_segments(lat, lon, &all_indices, norm_hint, None);
        }

        let (err_m, _, mut proj_d) = best.unwrap_or((0.0, 0.0, 0.0));
        proj_d = if self.closed && self.length > 0.0 {
            proj_d.rem_euclid(self.length)
        } else {
            proj_d.clamp(0.0, self.length)
        };
        ProjectionResult {
            dist_m: proj_d,
            err_m,
            bearing_deg: self.bearing_at(proj_d),
        }
    }

    /// Axis-aligned bounding box `(min_lat, min_lon, max_lat, max_lon)`.
    pub fn bbox(&self) -> (f64, f64, f64, f64) {
        let mut min_lat = f64::INFINITY;
        let mut max_lat = f64::NEG_INFINITY;
        let mut min_lon = f64::INFINITY;
        let mut max_lon = f64::NEG_INFINITY;
        for p in &self.path {
            min_lat = min_lat.min(p.lat);
            max_lat = max_lat.max(p.lat);
            min_lon = min_lon.min(p.lon);
            max_lon = max_lon.max(p.lon);
        }
        (min_lat, min_lon, max_lat, max_lon)
    }
}

/// Construct a polyline `Track` with optional road snapping, corner rounding, and anti-straight naturalization.
pub fn build_polyline_route(
    points_wgs: &[LatLon],
    loop_type: LoopType,
    corner_radius_m: f64,
    snap_road: bool,
    anti_straight: bool,
    sway_amp_m: f64,
    use_online: bool,
) -> Result<Track, String> {
    if points_wgs.len() < 2 {
        return Err("折线轨迹至少需要 2 个点".to_string());
    }
    let mut pts = points_wgs.to_vec();
    let is_shuttle = loop_type == LoopType::BackAndForth || pts.len() == 2;
    let mut snap_info = None;

    if snap_road {
        let closed = !is_shuttle && pts.len() >= 3;
        let res = snap_polyline_detailed(&pts, closed, None, use_online);
        if res.points.len() >= 2 {
            pts = res.points.clone();
        }
        snap_info = Some(res);
    }

    let mut route = if is_shuttle {
        let seq = if anti_straight {
            naturalize_polyline(&pts, false, true, sway_amp_m, 0.9)
        } else {
            let mut s = pts.clone();
            if pts.len() > 1 {
                for &p in pts[..pts.len() - 1].iter().rev() {
                    s.push(p);
                }
            }
            s
        };
        let mut t = Track::new(&seq, true, 0.0, 1)?;
        t.loop_type = LoopType::BackAndForth;
        t
    } else {
        if anti_straight {
            pts = naturalize_polyline(&pts, true, false, sway_amp_m, 0.0);
        }
        let mut t = Track::new(&pts, true, corner_radius_m.max(0.0), 6)?;
        t.loop_type = LoopType::Closed;
        t
    };

    route.mode = RouteMode::Polyline;
    route.total_distance_m = route.length;
    route.lap_length_m = route.length;
    route.snap_info = snap_info;
    Ok(route)
}
