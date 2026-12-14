//! Non-destructive dual-layer `RouteDocument` editor with undo/redo, preview, build, and inspect.

use super::active::{ActiveRoute, PreparedRoute};
use super::polyline::build_polyline_route;
use super::stadium::{make_plan, StadiumBand};
use super::track_io::{format_eta_text, polyline_lap_length_m};
use super::{LoopType, RouteMode};
use crate::geo::{meters_per_degree, pace_min_to_speed, speed_to_pace_str, LatLon};
use crate::road_snap::{snap_polyline_detailed, DetourWarning, SnapDetailedResult};
use serde::{Deserialize, Serialize};

/// Dual-layer preview output comparing raw waypoints against snapped/naturalized path.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RouteLayersPreview {
    pub raw: Vec<LatLon>,
    pub resolved: Vec<LatLon>,
    pub detours: Vec<DetourWarning>,
    pub source: String,
    pub raw_length_m: f64,
    pub resolved_length_m: f64,
    pub fallback_count: usize,
}

/// Geometry and ETA inspection report for a `RouteDocument`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RouteInspectResult {
    pub ok: bool,
    pub mode: RouteMode,
    pub loop_type: LoopType,
    pub points: usize,
    pub lap_m: f64,
    pub width_m: f64,
    pub height_m: f64,
    pub laps_needed: f64,
    pub est_seconds: f64,
    pub eta_text: String,
    pub raw_length_m: f64,
    pub resolved_length_m: f64,
    pub detour_count: usize,
    pub snap_source: String,
    pub issues: Vec<String>,
    pub summary: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct DocSnapshot {
    waypoints: Vec<LatLon>,
    segment_snap: Vec<bool>,
    mode: RouteMode,
    loop_type: LoopType,
    snap_road: bool,
    anti_straight: bool,
    sway_amp_m: f64,
    snapped_points: Option<Vec<LatLon>>,
    detour_segments: Vec<DetourWarning>,
    snap_source: String,
}

/// Non-destructive dual-layer route editor document with undo/redo and `track.json` v2 compatibility.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RouteDocument {
    pub waypoints: Vec<LatLon>,
    pub segment_snap: Vec<bool>,
    pub snapped_points: Option<Vec<LatLon>>,
    pub detour_segments: Vec<DetourWarning>,
    pub snap_source: String,
    pub mode: RouteMode,
    pub loop_type: LoopType,
    pub snap_road: bool,
    pub anti_straight: bool,
    pub sway_amp_m: f64,
    pub source_path: Option<String>,
    #[serde(skip)]
    undo_stack: Vec<DocSnapshot>,
    #[serde(skip)]
    redo_stack: Vec<DocSnapshot>,
    #[serde(skip)]
    max_history: usize,
}

impl Default for RouteDocument {
    fn default() -> Self {
        Self::new(Vec::new(), RouteMode::Polyline, LoopType::Closed, false, false)
    }
}

impl RouteDocument {
    /// Create a new `RouteDocument` from initial WGS-84 waypoints and route flags.
    pub fn new(
        points_wgs: Vec<LatLon>,
        mode: RouteMode,
        loop_type: LoopType,
        snap_road: bool,
        anti_straight: bool,
    ) -> Self {
        let mut doc = Self {
            waypoints: points_wgs,
            segment_snap: Vec::new(),
            snapped_points: None,
            detour_segments: Vec::new(),
            snap_source: "none".to_string(),
            mode,
            loop_type,
            snap_road,
            anti_straight,
            sway_amp_m: 1.6,
            source_path: None,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            max_history: 100,
        };
        doc.sync_segment_snap();
        doc
    }

    /// Return the snapped path if available, otherwise the raw waypoints.
    pub fn resolved_path(&self) -> Vec<LatLon> {
        match &self.snapped_points {
            Some(pts) if !pts.is_empty() => pts.clone(),
            _ => self.waypoints.clone(),
        }
    }

    fn segment_count(&self) -> usize {
        let n = self.waypoints.len();
        if n < 2 {
            return 0;
        }
        if self.mode == RouteMode::Polyline && self.loop_type == LoopType::Closed && n >= 3 {
            n
        } else {
            n - 1
        }
    }

    pub(crate) fn sync_segment_snap(&mut self) {
        let target = self.segment_count();
        if self.segment_snap.len() < target {
            self.segment_snap.resize(target, true);
        } else if self.segment_snap.len() > target {
            self.segment_snap.truncate(target);
        }
    }

    fn invalidate_derived(&mut self) {
        self.snapped_points = None;
        self.detour_segments.clear();
        self.snap_source = "none".to_string();
    }

    fn snapshot_state(&self) -> DocSnapshot {
        DocSnapshot {
            waypoints: self.waypoints.clone(),
            segment_snap: self.segment_snap.clone(),
            mode: self.mode,
            loop_type: self.loop_type,
            snap_road: self.snap_road,
            anti_straight: self.anti_straight,
            sway_amp_m: self.sway_amp_m,
            snapped_points: self.snapped_points.clone(),
            detour_segments: self.detour_segments.clone(),
            snap_source: self.snap_source.clone(),
        }
    }

    fn restore_state(&mut self, s: DocSnapshot) {
        self.waypoints = s.waypoints;
        self.segment_snap = s.segment_snap;
        self.mode = s.mode;
        self.loop_type = s.loop_type;
        self.snap_road = s.snap_road;
        self.anti_straight = s.anti_straight;
        self.sway_amp_m = s.sway_amp_m;
        self.snapped_points = s.snapped_points;
        self.detour_segments = s.detour_segments;
        self.snap_source = s.snap_source;
        self.sync_segment_snap();
    }

    /// Push the current state onto the undo stack and clear the redo stack.
    pub fn push_undo_snapshot(&mut self) {
        let snap = self.snapshot_state();
        self.undo_stack.push(snap);
        if self.undo_stack.len() > self.max_history.max(1) {
            let _dropped = self.undo_stack.remove(0);
        }
        self.redo_stack.clear();
    }

    /// Return `true` if an undo step is available.
    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    /// Return `true` if a redo step is available.
    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    /// Revert to the previous undo snapshot.
    pub fn undo(&mut self) -> bool {
        let Some(prev) = self.undo_stack.pop() else {
            return false;
        };
        let cur = self.snapshot_state();
        self.redo_stack.push(cur);
        self.restore_state(prev);
        true
    }

    /// Re-apply the most recently undone snapshot.
    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo_stack.pop() else {
            return false;
        };
        let cur = self.snapshot_state();
        self.undo_stack.push(cur);
        self.restore_state(next);
        true
    }

    /// Append a waypoint to the end of the route.
    pub fn add_point(&mut self, lat: f64, lon: f64) {
        self.push_undo_snapshot();
        self.waypoints.push(LatLon::new(lat, lon));
        self.sync_segment_snap();
        self.invalidate_derived();
    }

    /// Insert a waypoint at `index`, preserving per-segment snap flags.
    pub fn insert_point(&mut self, index: usize, lat: f64, lon: f64) {
        self.push_undo_snapshot();
        let old_len = self.waypoints.len();
        let idx = index.min(old_len);
        self.waypoints.insert(idx, LatLon::new(lat, lon));
        if !self.segment_snap.is_empty() {
            if idx < self.segment_snap.len() {
                let inherit = self.segment_snap[idx.saturating_sub(1)];
                self.segment_snap.insert(idx, inherit);
            } else if self.mode == RouteMode::Polyline
                && self.loop_type == LoopType::Closed
                && old_len >= 3
                && idx == old_len
            {
                let last_flag = *self.segment_snap.last().unwrap();
                self.segment_snap.push(last_flag);
            }
        }
        self.sync_segment_snap();
        self.invalidate_derived();
    }

    /// Move waypoint at `index` to `(lat, lon)`.
    pub fn move_point(&mut self, index: usize, lat: f64, lon: f64, record_undo: bool) {
        if index < self.waypoints.len() {
            if record_undo {
                self.push_undo_snapshot();
            }
            self.waypoints[index] = LatLon::new(lat, lon);
            self.invalidate_derived();
        }
    }

    /// Remove waypoint at `index`.
    pub fn remove_point(&mut self, index: usize) -> Option<LatLon> {
        if index >= self.waypoints.len() {
            return None;
        }
        self.push_undo_snapshot();
        let pt = self.waypoints.remove(index);
        if index < self.segment_snap.len() {
            let _removed = self.segment_snap.remove(index);
        }
        self.sync_segment_snap();
        self.invalidate_derived();
        Some(pt)
    }

    /// Remove and return the last waypoint.
    pub fn pop_point(&mut self) -> Option<LatLon> {
        if self.waypoints.is_empty() {
            return None;
        }
        self.push_undo_snapshot();
        let pt = self.waypoints.pop();
        self.sync_segment_snap();
        self.invalidate_derived();
        pt
    }

    /// Toggle road-snapping for segment `seg_idx`.
    pub fn toggle_segment_snap(&mut self, seg_idx: usize) -> Result<bool, String> {
        self.sync_segment_snap();
        if seg_idx >= self.segment_snap.len() {
            return Err(format!("分段索引超出范围：{seg_idx}"));
        }
        self.push_undo_snapshot();
        self.segment_snap[seg_idx] = !self.segment_snap[seg_idx];
        self.invalidate_derived();
        Ok(self.segment_snap[seg_idx])
    }

    /// Replace all waypoints and optionally update `snap_road` / `anti_straight`.
    pub fn replace_points(
        &mut self,
        points_wgs: Vec<LatLon>,
        snap_road: Option<bool>,
        anti_straight: Option<bool>,
    ) {
        self.push_undo_snapshot();
        self.waypoints = points_wgs;
        if let Some(sr) = snap_road {
            self.snap_road = sr;
        }
        if let Some(as_flag) = anti_straight {
            self.anti_straight = as_flag;
        }
        self.segment_snap.clear();
        self.sync_segment_snap();
        self.invalidate_derived();
    }

    /// Clear all waypoints and derived layers.
    pub fn clear(&mut self) {
        if !self.waypoints.is_empty() || self.snapped_points.is_some() {
            self.push_undo_snapshot();
        }
        self.waypoints.clear();
        self.segment_snap.clear();
        self.invalidate_derived();
    }

    /// 清空全部控制点并切回折线模式，只压入一次撤销快照（一次 Ctrl+Z 能完整恢复，包括 6 点操场模式）。
    pub fn clear_to_polyline(&mut self) {
        if self.waypoints.is_empty()
            && self.snapped_points.is_none()
            && self.mode == RouteMode::Polyline
        {
            return;
        }
        self.push_undo_snapshot();
        self.mode = RouteMode::Polyline;
        self.waypoints.clear();
        self.segment_snap.clear();
        self.sync_segment_snap();
        self.invalidate_derived();
    }

    /// Change route mode (`Polyline` vs `Stadium`).
    pub fn set_mode(&mut self, mode: RouteMode) {
        if mode != self.mode {
            self.push_undo_snapshot();
            self.mode = mode;
            self.sync_segment_snap();
            self.invalidate_derived();
        }
    }

    /// Change loop type (`Closed` vs `BackAndForth`).
    pub fn set_loop_type(&mut self, loop_type: LoopType) {
        if loop_type != self.loop_type {
            self.push_undo_snapshot();
            self.loop_type = loop_type;
            self.sync_segment_snap();
            self.invalidate_derived();
        }
    }

    fn set_snap_result(
        &mut self,
        resolved_pts: Vec<LatLon>,
        detours: Vec<DetourWarning>,
        source: &str,
    ) {
        let has_pts = resolved_pts.len() >= 2;
        self.snapped_points = (!resolved_pts.is_empty()).then_some(resolved_pts);
        self.detour_segments = detours;
        self.snap_source = if source.trim().is_empty() {
            "none".to_string()
        } else {
            source.to_string()
        };
        if has_pts && self.snap_source != "none" {
            self.snap_road = true;
        }
    }

    /// Store precomputed road-snap results into the document.
    pub fn apply_snap_result(
        &mut self,
        resolved_pts: Vec<LatLon>,
        detours: Vec<DetourWarning>,
        source: &str,
    ) {
        self.push_undo_snapshot();
        self.set_snap_result(resolved_pts, detours, source);
    }

    /// 与 apply_snap_result 相同，但不压入撤销栈——自动在线吸附是「派生结果」，不能占用户的撤销步数。
    pub fn apply_snap_result_silent(
        &mut self,
        resolved_pts: Vec<LatLon>,
        detours: Vec<DetourWarning>,
        source: &str,
    ) {
        self.set_snap_result(resolved_pts, detours, source);
    }

    pub(crate) fn compute_snapped_layer(
        &self,
        use_online: bool,
    ) -> (Vec<LatLon>, Vec<DetourWarning>, String, usize) {
        if let Some(ref pts) = self.snapped_points {
            if !pts.is_empty() {
                return (
                    pts.clone(),
                    self.detour_segments.clone(),
                    self.snap_source.clone(),
                    0,
                );
            }
        }
        if !self.snap_road || self.mode == RouteMode::Stadium || self.waypoints.len() < 2 {
            return (self.waypoints.clone(), Vec::new(), "raw".to_string(), 0);
        }
        let closed = self.loop_type == LoopType::Closed && self.waypoints.len() >= 3;
        let res = snap_polyline_detailed(&self.waypoints, closed, Some(&self.segment_snap), use_online);
        let pts = if res.points.is_empty() {
            self.waypoints.clone()
        } else {
            res.points
        };
        (pts, res.detour_segments, res.source, res.fallback_count)
    }

    fn preview_stadium(&self, raw_pts: Vec<LatLon>) -> RouteLayersPreview {
        let raw_len = polyline_lap_length_m(&raw_pts, LoopType::Closed);
        let mut resolved = raw_pts.clone();
        let mut resolved_len = raw_len;
        let mut source = "raw".to_string();
        if raw_pts.len() == 6 {
            if let Ok(band) = StadiumBand::new(&raw_pts, -2.0, 0.75, true) {
                if let Ok(plan) = make_plan(&band, 1.0, Some(0.0), Some(1)) {
                    if let Ok(prep) = PreparedRoute::new(band.clone(), plan) {
                        resolved = prep.track.path;
                        resolved_len = band.perimeter;
                        source = "stadium".to_string();
                    }
                }
            }
        }
        RouteLayersPreview {
            raw: raw_pts,
            resolved,
            detours: Vec::new(),
            source,
            raw_length_m: raw_len,
            resolved_length_m: resolved_len,
            fallback_count: 0,
        }
    }

    /// Preview raw and resolved/naturalized route layers without mutating the document.
    pub fn preview_layers(&self, use_online: bool) -> RouteLayersPreview {
        let raw_pts = self.waypoints.clone();
        if raw_pts.len() < 2 {
            return RouteLayersPreview {
                raw: raw_pts.clone(),
                resolved: raw_pts,
                detours: Vec::new(),
                source: "none".to_string(),
                raw_length_m: 0.0,
                resolved_length_m: 0.0,
                fallback_count: 0,
            };
        }
        if self.mode == RouteMode::Stadium {
            return self.preview_stadium(raw_pts);
        }

        let raw_len = polyline_lap_length_m(&raw_pts, self.loop_type);
        let (base_pts, detours, source, fallback_count) = self.compute_snapped_layer(use_online);
        let (resolved, resolved_len) = if self.anti_straight {
            match build_polyline_route(&base_pts, self.loop_type, 2.5, false, true, self.sway_amp_m, false) {
                Ok(route) => (route.path, route.length),
                Err(_) => {
                    let l = polyline_lap_length_m(&base_pts, self.loop_type);
                    (base_pts, l)
                }
            }
        } else {
            let l = polyline_lap_length_m(&base_pts, self.loop_type);
            (base_pts, l)
        };

        RouteLayersPreview {
            raw: raw_pts,
            resolved,
            detours,
            source,
            raw_length_m: raw_len,
            resolved_length_m: resolved_len,
            fallback_count,
        }
    }

    /// Compile the document into an executable `ActiveRoute` for `target_km`.
    pub fn build_route(&self, target_km: f64, use_online: bool) -> Result<ActiveRoute, String> {
        if self.waypoints.len() < 2 {
            return Err("路线至少需要 2 个点".to_string());
        }
        if self.mode == RouteMode::Stadium {
            if self.waypoints.len() != 6 {
                return Err(format!(
                    "标准操场模式需要恰好 6 个控制点（当前 {} 个），沿马路跑请切换为折线模式",
                    self.waypoints.len()
                ));
            }
            let band = StadiumBand::new(&self.waypoints, -2.0, 0.75, true)?;
            let laps = ((target_km * 1000.0 + 400.0) / band.perimeter).ceil().max(2.0);
            let plan = make_plan(&band, laps, Some(0.0), Some(1))?;
            return Ok(ActiveRoute::Prepared(PreparedRoute::new(band, plan)?));
        }

        let corner_r = if self.loop_type == LoopType::BackAndForth { 0.0 } else { 2.5 };
        if let Some(ref snapped) = self.snapped_points.as_ref().filter(|s| s.len() >= 2) {
            let t = build_polyline_route(snapped, self.loop_type, corner_r, false, self.anti_straight, self.sway_amp_m, false)?;
            return Ok(ActiveRoute::Track(t));
        }
        if self.snap_road && self.segment_snap.iter().any(|&f| !f) {
            let (base_pts, detours, source, _) = self.compute_snapped_layer(use_online);
            let mut t = build_polyline_route(&base_pts, self.loop_type, corner_r, false, self.anti_straight, self.sway_amp_m, false)?;
            let snapped_count = self.segment_snap.iter().filter(|&&f| f).count();
            t.snap_info = Some(SnapDetailedResult {
                points: base_pts,
                source,
                detour_segments: detours,
                snapped_count,
                fallback_count: self.segment_snap.len().saturating_sub(snapped_count),
            });
            return Ok(ActiveRoute::Track(t));
        }
        let t = build_polyline_route(&self.waypoints, self.loop_type, corner_r, self.snap_road, self.anti_straight, self.sway_amp_m, use_online)?;
        Ok(ActiveRoute::Track(t))
    }

    fn inspect_error(&self, layers: Option<&RouteLayersPreview>, msg: String) -> RouteInspectResult {
        RouteInspectResult {
            ok: false,
            mode: self.mode,
            loop_type: self.loop_type,
            points: self.waypoints.len(),
            lap_m: 0.0,
            width_m: 0.0,
            height_m: 0.0,
            laps_needed: 0.0,
            est_seconds: 0.0,
            eta_text: "--".to_string(),
            raw_length_m: layers.map_or(0.0, |l| l.raw_length_m),
            resolved_length_m: layers.map_or(0.0, |l| l.resolved_length_m),
            detour_count: layers.map_or(0, |l| l.detours.len()),
            snap_source: layers.map_or_else(|| "none".to_string(), |l| l.source.clone()),
            issues: vec![msg.clone()],
            summary: msg,
        }
    }

    /// Inspect route geometry, bounds, estimated laps & ETA at `pace_min` min/km.
    pub fn inspect(&self, target_km: f64, pace_min: f64) -> RouteInspectResult {
        let n = self.waypoints.len();
        if n < 2 {
            return self.inspect_error(None, "当前点数不足 2 个，无法构成路线。".to_string());
        }
        let layers = self.preview_layers(false);
        let route = match self.build_route(target_km, false) {
            Ok(r) => r,
            Err(err) => return self.inspect_error(Some(&layers), err),
        };

        let lap_m = route.lap_length_m();
        let (min_lat, min_lon, max_lat, max_lon) = route.bbox();
        let (mlat, mlon) = meters_per_degree((min_lat + max_lat) * 0.5);
        let height_m = (max_lat - min_lat) * mlat;
        let width_m = (max_lon - min_lon) * mlon;

        let speed_ms = pace_min_to_speed(pace_min);
        let laps_needed = (target_km * 1000.0) / lap_m.max(1.0);
        let est_seconds = (target_km * 1000.0) / speed_ms.max(0.5);
        let eta_text = format_eta_text(est_seconds);
        let detour_count = layers.detours.len();

        let mut issues = Vec::new();
        if lap_m < 40.0 {
            issues.push(format!("单圈长度过短（{lap_m:.1}m），建议扩大取点范围"));
        }
        if width_m > 3000.0 || height_m > 3000.0 {
            issues.push(format!(
                "包围盒超过 3km（{width_m:.0}m × {height_m:.0}m），请检查是否混入错误坐标"
            ));
        }
        if detour_count > 0 {
            issues.push(format!(
                "检测到 {detour_count} 处道路吸附绕行，建议检查分段吸附开关"
            ));
        }

        let mins = (est_seconds / 60.0).floor() as u32;
        let secs = (est_seconds % 60.0).round() as u32 % 60;
        let conclusion = if issues.is_empty() {
            "✔ 轨迹有效，可以直接开跑".to_string()
        } else {
            format!("⚠ {}", issues.join("；"))
        };
        let summary = format!(
            "模式: {} ({})\n控制点: {} 个 | 单圈长: {:.1} m (原始 {:.1} m)\n包围盒: {:.0} m × {:.0} m\n目标 {:.2} km 约需 {:.1} 圈，按 {} 预计用时 {} 分 {:02} 秒 ({})\n结论: {}",
            self.mode.as_str(),
            self.loop_type.as_str(),
            n,
            lap_m,
            layers.raw_length_m,
            width_m,
            height_m,
            target_km,
            laps_needed,
            speed_to_pace_str(speed_ms),
            mins,
            secs,
            eta_text,
            conclusion
        );

        RouteInspectResult {
            ok: issues.is_empty(),
            mode: self.mode,
            loop_type: self.loop_type,
            points: n,
            lap_m,
            width_m,
            height_m,
            laps_needed,
            est_seconds,
            eta_text,
            raw_length_m: layers.raw_length_m,
            resolved_length_m: layers.resolved_length_m,
            detour_count,
            snap_source: layers.source,
            issues,
            summary,
        }
    }
}
