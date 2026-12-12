//! 6-point stadium annular track model (`StadiumBand`, `StadiumPlan`, `normalize_stadium_anchors`).

use crate::geo::{haversine_m, meters_per_degree, LatLon};
use rand::{Rng, SeedableRng};
use serde::{Deserialize, Serialize};
use std::f64::consts::PI;

/// Normalize 6 stadium control anchors in arbitrary order into strict clockwise order:
/// `[0: N tip, 1: NE tangent, 2: SE tangent, 3: S tip, 4: SW tangent, 5: NW tangent]`.
pub fn normalize_stadium_anchors(anchors: &[LatLon]) -> Result<Vec<LatLon>, String> {
    if anchors.len() != 6 {
        return Err("跑道环带需要六个控制点".to_string());
    }
    for p in anchors {
        if !p.lat.is_finite() || !p.lon.is_finite() {
            return Err("跑道控制点包含非法坐标值".to_string());
        }
        if p.lat > 60.0 && (-60.0..=60.0).contains(&p.lon) {
            return Err(format!(
                "检测到经纬度顺序可能填反 ({}, {})：应为 [纬度, 经度]",
                p.lat, p.lon
            ));
        }
        if !p.is_valid() {
            return Err(format!("跑道控制点超出有效经纬度范围: ({}, {})", p.lat, p.lon));
        }
    }

    let lat0 = anchors.iter().map(|p| p.lat).sum::<f64>() / 6.0;
    let lon0 = anchors.iter().map(|p| p.lon).sum::<f64>() / 6.0;
    let (mlat, mlon) = meters_per_degree(lat0);
    let xy: Vec<(f64, f64)> = anchors
        .iter()
        .map(|p| ((p.lon - lon0) * mlon, (p.lat - lat0) * mlat))
        .collect();

    let (ia, ib, best_dist) = find_farthest_pair(&xy);
    if best_dist < 10.0 {
        return Err("操场控制点间距过小，无法识别长轴".to_string());
    }

    let (i_north, i_south) = if xy[ia].1 > xy[ib].1 + 1e-6
        || ((xy[ia].1 - xy[ib].1).abs() <= 1e-6 && xy[ia].0 >= xy[ib].0)
    {
        (ia, ib)
    } else {
        (ib, ia)
    };

    let p_n = xy[i_north];
    let p_s = xy[i_south];
    let axis_len = (p_n.0 - p_s.0).hypot(p_n.1 - p_s.1);
    let up = ((p_n.0 - p_s.0) / axis_len, (p_n.1 - p_s.1) / axis_len);
    let right = (up.1, -up.0);
    let mid = ((p_n.0 + p_s.0) * 0.5, (p_n.1 + p_s.1) * 0.5);

    let mut scored: Vec<(f64, f64, usize)> = (0..6)
        .filter(|&k| k != i_north && k != i_south)
        .map(|k| {
            let dx = xy[k].0 - mid.0;
            let dy = xy[k].1 - mid.1;
            (dx * right.0 + dy * right.1, dx * up.0 + dy * up.1, k)
        })
        .collect();

    scored.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut left_side = scored[..2].to_vec();
    let mut right_side = scored[2..].to_vec();
    left_side.sort_by(|a, b| a.1.total_cmp(&b.1));
    right_side.sort_by(|a, b| a.1.total_cmp(&b.1));

    if left_side[1].0 >= 0.0 || right_side[0].0 <= 0.0 {
        return Err("六个控制点未能分布在跑道主轴两侧，请核对坐标是否构成闭合操场".to_string());
    }

    let order = [
        i_north,
        right_side[1].2,
        right_side[0].2,
        i_south,
        left_side[0].2,
        left_side[1].2,
    ];
    Ok(order.into_iter().map(|idx| anchors[idx]).collect())
}

fn find_farthest_pair(xy: &[(f64, f64)]) -> (usize, usize, f64) {
    let mut best_pair = (0usize, 1usize);
    let mut best_dist = -1.0_f64;
    for i in 0..xy.len() {
        for j in (i + 1)..xy.len() {
            let d = (xy[i].0 - xy[j].0).hypot(xy[i].1 - xy[j].1);
            if d > best_dist {
                best_dist = d;
                best_pair = (i, j);
            }
        }
    }
    (best_pair.0, best_pair.1, best_dist)
}

/// 6-point stadium annular track model ported faithfully from `lepao/routes.py`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StadiumBand {
    pub anchors: Vec<LatLon>,
    pub origin: LatLon,
    pub scale: (f64, f64),
    pub north: (f64, f64),
    pub south: (f64, f64),
    pub straight: f64,
    pub up: (f64, f64),
    pub right: (f64, f64),
    pub axis_bearing_deg: f64,
    pub radius: f64,
    pub inner: f64,
    pub outer: f64,
    pub perimeter: f64,
}

impl StadiumBand {
    /// Construct a `StadiumBand` from 6 control points and inner/outer radial offsets.
    pub fn new(
        anchors: &[LatLon],
        inner_offset: f64,
        outer_offset: f64,
        auto_normalize: bool,
    ) -> Result<Self, String> {
        let norm = if auto_normalize {
            normalize_stadium_anchors(anchors)?
        } else {
            if anchors.len() != 6 {
                return Err("跑道环带需要六个控制点".to_string());
            }
            anchors.to_vec()
        };

        let origin = LatLon::new(
            norm.iter().map(|p| p.lat).sum::<f64>() / 6.0,
            norm.iter().map(|p| p.lon).sum::<f64>() / 6.0,
        );
        let scale = meters_per_degree(origin.lat);
        let p: Vec<(f64, f64)> = norm
            .iter()
            .map(|pt| ((pt.lon - origin.lon) * scale.1, (pt.lat - origin.lat) * scale.0))
            .collect();
        let north = ((p[1].0 + p[5].0) * 0.5, (p[1].1 + p[5].1) * 0.5);
        let south = ((p[2].0 + p[4].0) * 0.5, (p[2].1 + p[4].1) * 0.5);
        let straight = (north.0 - south.0).hypot(north.1 - south.1);
        if straight < 5.0 {
            return Err("跑道中心轴无效".to_string());
        }
        let up = ((north.0 - south.0) / straight, (north.1 - south.1) / straight);
        let right = (up.1, -up.0);
        let axis_bearing_deg = up.0.atan2(up.1).to_degrees().rem_euclid(360.0);

        let r1 = (p[1].0 - p[5].0).hypot(p[1].1 - p[5].1) * 0.5;
        let r2 = (p[2].0 - p[4].0).hypot(p[2].1 - p[4].1) * 0.5;
        let r3 = (p[0].0 - north.0) * up.0 + (p[0].1 - north.1) * up.1;
        let r4 = (south.0 - p[3].0) * up.0 + (south.1 - p[3].1) * up.1;
        let radius = r1.min(r2).min(r3).min(r4);
        if radius < 5.0 || !(-radius < inner_offset && inner_offset < outer_offset) {
            return Err(
                "跑道内外边界无效（若这 6 个点是沿马路取的而非标准操场，请使用 polyline 模式）"
                    .to_string(),
            );
        }

        let inner = radius + inner_offset;
        let outer = radius + outer_offset;
        let perimeter = 2.0 * straight + 2.0 * PI * radius;

        Ok(Self {
            anchors: norm,
            origin,
            scale,
            north,
            south,
            straight,
            up,
            right,
            axis_bearing_deg,
            radius,
            inner,
            outer,
            perimeter,
        })
    }

    /// Project a WGS-84 coordinate into local `(east_m, north_m)` relative to `origin`.
    #[inline]
    pub fn xy(&self, p: LatLon) -> (f64, f64) {
        (
            (p.lon - self.origin.lon) * self.scale.1,
            (p.lat - self.origin.lat) * self.scale.0,
        )
    }

    /// Convert local `(east_m, north_m)` back to WGS-84.
    #[inline]
    pub fn location(&self, xy: (f64, f64)) -> LatLon {
        LatLon::new(
            self.origin.lat + xy.1 / self.scale.0,
            self.origin.lon + xy.0 / self.scale.1,
        )
    }

    /// Compute radial distance from the stadium center-axis capsule.
    pub fn radial_distance(&self, p: LatLon) -> f64 {
        let q = self.xy(p);
        let t = ((q.0 - self.south.0) * self.up.0 + (q.1 - self.south.1) * self.up.1)
            .clamp(0.0, self.straight);
        let proj = (self.south.0 + t * self.up.0, self.south.1 + t * self.up.1);
        (q.0 - proj.0).hypot(q.1 - proj.1)
    }

    /// Verify that `p` lies strictly within `[inner, outer]` radial bounds.
    pub fn require_point(&self, p: LatLon) -> Result<(), String> {
        let d = self.radial_distance(p);
        if !d.is_finite() || !(self.inner..=self.outer).contains(&d) {
            return Err("定位离开跑道环带（进入草坪或超出外沿），已停止下发".to_string());
        }
        Ok(())
    }

    /// Verify that every 0.5m step along segment `a..=b` stays inside the stadium band.
    pub fn require_segment(&self, a: LatLon, b: LatLon) -> Result<(), String> {
        let n = (haversine_m(a.lat, a.lon, b.lat, b.lon) / 0.5)
            .ceil()
            .max(1.0) as usize;
        for j in 0..=n {
            let t = j as f64 / n as f64;
            let p = LatLon::new(a.lat * (1.0 - t) + b.lat * t, a.lon * (1.0 - t) + b.lon * t);
            self.require_point(p)?;
        }
        Ok(())
    }

    /// Sample a WGS-84 point at arc-length `distance` and radial `offset` from the centerline.
    pub fn point(&self, distance: f64, offset: f64) -> LatLon {
        let s = distance.rem_euclid(self.perimeter);
        let arc = PI * self.radius;
        let r = self.radius + offset;
        let (centre, normal) = if s < self.straight {
            (
                (self.north.0 - s * self.up.0, self.north.1 - s * self.up.1),
                self.right,
            )
        } else if s < self.straight + arc {
            let theta = (s - self.straight) / self.radius;
            (
                self.south,
                (
                    self.right.0 * theta.cos() - self.up.0 * theta.sin(),
                    self.right.1 * theta.cos() - self.up.1 * theta.sin(),
                ),
            )
        } else if s < 2.0 * self.straight + arc {
            let t = s - self.straight - arc;
            (
                (self.south.0 + t * self.up.0, self.south.1 + t * self.up.1),
                (-self.right.0, -self.right.1),
            )
        } else {
            let theta = (s - 2.0 * self.straight - arc) / self.radius;
            (
                self.north,
                (
                    -self.right.0 * theta.cos() + self.up.0 * theta.sin(),
                    -self.right.1 * theta.cos() + self.up.1 * theta.sin(),
                ),
            )
        };
        self.location((centre.0 + r * normal.0, centre.1 + r * normal.1))
    }

    fn sample_loop(&self, radius_m: f64, samples_per_arc: usize) -> Vec<LatLon> {
        let n_arc = samples_per_arc.max(8);
        let mut pts = Vec::with_capacity(n_arc * 2 + 1);
        pts.push(self.location((
            self.north.0 + radius_m * self.right.0,
            self.north.1 + radius_m * self.right.1,
        )));
        for j in 1..=n_arc {
            let theta = PI * j as f64 / n_arc as f64;
            let normal = (
                self.right.0 * theta.cos() - self.up.0 * theta.sin(),
                self.right.1 * theta.cos() - self.up.1 * theta.sin(),
            );
            pts.push(self.location((
                self.south.0 + radius_m * normal.0,
                self.south.1 + radius_m * normal.1,
            )));
        }
        for j in 1..=n_arc {
            let theta = PI * j as f64 / n_arc as f64;
            let normal = (
                -self.right.0 * theta.cos() + self.up.0 * theta.sin(),
                -self.right.1 * theta.cos() + self.up.1 * theta.sin(),
            );
            pts.push(self.location((
                self.north.0 + radius_m * normal.0,
                self.north.1 + radius_m * normal.1,
            )));
        }
        if let Some(&first) = pts.first() {
            if let Some(last) = pts.last_mut() {
                *last = first;
            }
        }
        pts
    }

    /// Return `(inner_loop, outer_loop)` closed boundary polylines in WGS-84.
    pub fn outline_polylines(&self, samples_per_arc: usize) -> (Vec<LatLon>, Vec<LatLon>) {
        (
            self.sample_loop(self.inner, samples_per_arc),
            self.sample_loop(self.outer, samples_per_arc),
        )
    }
}

/// Multi-lap counterclockwise stadium running plan parameters.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StadiumPlan {
    pub laps: f64,
    pub start_phase_m: f64,
    pub offset_start_m: f64,
    pub offset_end_m: f64,
    pub wave_phase: f64,
    pub wave_phase2: f64,
    pub direction: i32,
    pub route_profile: String,
    pub start: LatLon,
}

/// Compute the smooth lane offset (meters) at `phase` and normalized `progress`.
pub fn route_offset(plan: &StadiumPlan, phase: f64, progress: f64, perimeter: f64) -> f64 {
    let theta = 2.0 * PI * phase / perimeter;
    plan.offset_start_m
        + (plan.offset_end_m - plan.offset_start_m) * progress
        + 0.06 * (2.0 * theta + plan.wave_phase).sin()
        + 0.04 * (3.0 * theta + plan.wave_phase2).sin()
}

/// Generate a counterclockwise inner-lane `StadiumPlan` for `laps` laps.
pub fn make_plan(
    band: &StadiumBand,
    laps: f64,
    fixed_phase_m: Option<f64>,
    seed: Option<u64>,
) -> Result<StadiumPlan, String> {
    if !(laps > 0.0 && laps <= 200.0) {
        return Err("圈数应为 0～200".to_string());
    }
    let mut rng = match seed {
        Some(s) => rand::rngs::StdRng::seed_from_u64(s),
        None => rand::rngs::StdRng::from_entropy(),
    };
    let (phase, lo, hi, wave1, wave2) = if let Some(fp) = fixed_phase_m {
        (fp.rem_euclid(band.perimeter), -1.25, -0.80, 0.0, 0.0)
    } else {
        let ph = rng.gen_range(0.0..band.perimeter);
        let mut lo = rng.gen_range(-1.75..-1.65);
        let mut hi = rng.gen_range(-0.80..-0.70);
        if rng.gen_bool(0.5) {
            std::mem::swap(&mut lo, &mut hi);
        }
        (
            ph,
            lo,
            hi,
            rng.gen_range(0.0..(2.0 * PI)),
            rng.gen_range(0.0..(2.0 * PI)),
        )
    };
    let mut plan = StadiumPlan {
        laps,
        start_phase_m: phase,
        offset_start_m: lo,
        offset_end_m: hi,
        wave_phase: wave1,
        wave_phase2: wave2,
        direction: -1,
        route_profile: "inner_counterclockwise_v2".to_string(),
        start: LatLon::new(0.0, 0.0),
    };
    let off0 = route_offset(&plan, phase, 0.0, band.perimeter);
    plan.start = band.point(phase, off0);
    Ok(plan)
}
