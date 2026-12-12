//! Route startup, breakpoint resume/rejoin, 360° joystick, and per-tick motion stepping for `MotionEngine`.
//!
//! # 操场防漂移不变量
//! - `Natural Sway` 横向微摆仅作用于 `ActiveRoute::Track`（折线马路跑）；`ActiveRoute::Prepared`（标准操场椭圆环带）
//!   严格禁用横向随机摆动，确保每一步坐标 100% 落在 `StadiumBand` 内外边界之内。

use super::{
    MotionEngine, CORNER_LOOKAHEAD_M, MAX_REJOIN_DISTANCE_M, REJOIN_ARRIVAL_TOL_M,
    SAME_ROUTE_PAUSE_TOL_M,
};
use crate::geo::{
    bearing_deg, haversine_m, offset_meters, speed_to_pace_str, LatLon, MAX_SPEED_MS, MIN_SPEED_MS,
};
use crate::mumu::MumuClient;
use crate::pace_profile::HumanPaceProfile;
use crate::routes::ActiveRoute;
use rand::Rng;

impl MotionEngine {
    /// Start or resume cruising along `route`.
    ///
    /// When `!snap_to_start && resume`, never teleports back to start: projects current `(lat, lon)`
    /// onto `route`, preserves `route_run_m` & `pace_profile` across trajectory edits, and enables
    /// smooth rejoin (`rejoin_active = true`) when off-track > 1.5m.
    pub fn start_route(
        &mut self,
        route: ActiveRoute,
        target_km: Option<f64>,
        snap_to_start: bool,
        resume: bool,
    ) -> Result<(), String> {
        let prev_sig = self.route_sig.clone();
        let sig = route.route_sig();
        let same_route = prev_sig.as_deref() == Some(sig.as_str());

        self.route_target_m = target_km
            .filter(|&k| k.is_finite() && k > 0.0)
            .map(|k| k * 1000.0);
        let target_dist_m = self
            .route_target_m
            .unwrap_or_else(|| route.total_distance_m().max(400.0));

        let can_resume = resume && self.has_resumable_progress();
        let (cross_city_reset, proj_info) = if !snap_to_start && can_resume {
            self.project_resume_point(&route, prev_sig.is_none(), same_route)
        } else {
            (false, None)
        };

        let resume_label = if snap_to_start || !can_resume || cross_city_reset {
            self.init_fresh_route(&route, target_dist_m, snap_to_start, cross_city_reset)?
        } else {
            self.init_resumed_route(&route, prev_sig.is_some(), same_route, proj_info)
        };

        let lap_m = route.lap_length_m();
        self.route = Some(route);
        self.route_sig = Some(sig);
        self.mode = "route".to_string();
        let pace_s = self.pace_profile.session_base_pace_s();
        let base_v = (1000.0 / pace_s).clamp(MIN_SPEED_MS, MAX_SPEED_MS);
        self.target_speed_ms = base_v;
        self.push_log(format!(
            "{resume_label}（单圈 {lap_m:.1} m，基准配速 {}）",
            speed_to_pace_str(base_v)
        ));
        Ok(())
    }

    /// Starts/resumes route while deferring any `MumuClient::set_wgs84` call so callers
    /// can release any outer `AppState` mutex before performing network/IPC I/O.
    pub fn start_route_detached(
        &mut self,
        route: ActiveRoute,
        target_km: Option<f64>,
        snap_to_start: bool,
        resume: bool,
    ) -> Result<Option<(MumuClient, f64, f64)>, String> {
        self.defer_client_push = true;
        self.deferred_push = None;
        let res = self.start_route(route, target_km, snap_to_start, resume);
        self.defer_client_push = false;
        let push = self
            .deferred_push
            .take()
            .and_then(|(lat, lon)| self.client.clone().map(|c| (c, lat, lon)));
        res.map(|()| push)
    }

    /// Evaluate whether resuming onto `route` from current `(lat, lon)` requires smooth rejoin (> 1.5m off-track).
    pub fn preview_rejoin_for(&self, route: &ActiveRoute) -> (bool, Option<LatLon>, f64, bool) {
        if !self.has_resumable_progress() {
            return (false, None, 0.0, false);
        }
        let sig = route.route_sig();
        let same_route = self.route_sig.as_deref() == Some(sig.as_str());
        let route_edited = self.route_sig.is_some() && !same_route;
        let hint = if same_route { Some(self.route_dist) } else { None };
        let pr = route.project_point(self.lat, self.lon, hint, None);
        if pr.err_m > REJOIN_ARRIVAL_TOL_M && pr.err_m < MAX_REJOIN_DISTANCE_M {
            (true, Some(route.position_at(pr.dist_m)), pr.err_m, route_edited)
        } else {
            (false, None, pr.err_m, route_edited)
        }
    }

    /// Advance motion by `dt_s` seconds (sampling 4-layer pace, corner slowdown, rejoin walk, sway, and hardware bridge).
    pub fn step(&mut self, dt_s: f64) -> super::EngineSnapshot {
        if !dt_s.is_finite() || dt_s <= 0.0 {
            if self.mode == "idle" {
                self.current_speed_ms = 0.0;
                self.pause_feeder();
            }
            return self.snapshot();
        }
        let mut remaining = dt_s.min(30.0);
        while remaining > 1e-9 {
            let chunk = if remaining > 1.5 { 1.0 } else { remaining };
            self.step_chunk(chunk);
            remaining -= chunk;
            if self.mode == "idle" {
                break;
            }
        }
        self.snapshot()
    }

    /// Advances motion while deferring the blocking `MumuClient::set_wgs84` call so callers
    /// can release any outer `AppState` mutex before performing network/IPC I/O.
    pub fn step_detached(&mut self, dt_s: f64) -> (super::EngineSnapshot, Option<(MumuClient, f64, f64)>) {
        self.defer_client_push = true;
        self.deferred_push = None;
        let snap = self.step(dt_s);
        self.defer_client_push = false;
        let push = self
            .deferred_push
            .take()
            .and_then(|(lat, lon)| self.client.clone().map(|c| (c, lat, lon)));
        (snap, push)
    }

    fn project_resume_point(
        &self,
        route: &ActiveRoute,
        no_prev_sig: bool,
        same_route: bool,
    ) -> (bool, Option<(f64, f64)>) {
        let hint = (same_route || (no_prev_sig && self.route_dist > 0.0)).then_some(self.route_dist);
        let (proj_d, off_m) = if let Some(h) = hint {
            let cur_on_track = route.position_at(h);
            let cur_off = haversine_m(self.lat, self.lon, cur_on_track.lat, cur_on_track.lon);
            if cur_off <= SAME_ROUTE_PAUSE_TOL_M {
                (h, 0.0)
            } else {
                let pr = route.project_point(self.lat, self.lon, Some(h), None);
                (pr.dist_m, pr.err_m)
            }
        } else {
            let pr = route.project_point(self.lat, self.lon, None, None);
            (pr.dist_m, pr.err_m)
        };
        if off_m >= MAX_REJOIN_DISTANCE_M {
            (true, None)
        } else {
            (false, Some((proj_d, off_m)))
        }
    }

    fn init_fresh_route(
        &mut self,
        route: &ActiveRoute,
        target_dist_m: f64,
        snap_to_start: bool,
        cross_city_reset: bool,
    ) -> Result<String, String> {
        self.route_run_m = 0.0;
        self.route_dist = 0.0;
        self.route_sway = 0.0;
        self.rejoin_active = false;
        self.rejoin_target = None;
        self.route_edited = false;

        let cfg = self.pace_profile.config().clone();
        self.pace_profile = HumanPaceProfile::new(cfg, target_dist_m);

        let start_pt = route.position_at(0.0);
        let reset_trail = !self.has_resumable_progress() || cross_city_reset || snap_to_start;
        self.set_position(start_pt.lat, start_pt.lon, true, reset_trail)?;
        self.bearing = route.bearing_at(0.0);
        Ok(if cross_city_reset {
            "跨城/远距新路线，已定位至路线起点".to_string()
        } else {
            "从起点开始".to_string()
        })
    }

    fn init_resumed_route(
        &mut self,
        route: &ActiveRoute,
        has_prev_sig: bool,
        same_route: bool,
        proj_info: Option<(f64, f64)>,
    ) -> String {
        let (proj_d, off_m) = proj_info.unwrap_or((0.0, 0.0));
        self.route_dist = proj_d;
        if let Some(tm) = self.route_target_m {
            if self.route_run_m >= tm {
                self.route_run_m = 0.0;
            }
        }
        self.route_edited = has_prev_sig && !same_route;
        self.route_sway = 0.0;

        if off_m > REJOIN_ARRIVAL_TOL_M {
            self.rejoin_active = true;
            self.rejoin_target = Some(route.position_at(proj_d));
            let tag = if self.route_edited {
                "接入新轨迹平滑归队"
            } else {
                "断点平滑归队"
            };
            return format!("{tag}（偏离 {off_m:.1}m，进度 {proj_d:.0}m）");
        }
        self.rejoin_active = false;
        self.rejoin_target = None;
        if self.route_edited && self.route_run_m > 0.5 {
            format!("沿着更正后轨迹续跑（进度 {proj_d:.0}m，累计 {:.0}m）", self.route_run_m)
        } else if proj_d > 0.5 {
            format!("断点续跑（进度 {proj_d:.0}m）")
        } else {
            "沿路线起跑".to_string()
        }
    }

    fn step_chunk(&mut self, dt: f64) {
        if self.hold_reason.is_some() {
            self.step_hold(dt);
            return;
        }
        match self.mode.as_str() {
            "idle" => {
                self.current_speed_ms = 0.0;
                self.pause_feeder();
            }
            "joystick" => self.step_joystick(dt),
            "route" => self.step_route(dt),
            _ => {}
        }
    }

    fn step_hold(&mut self, dt: f64) {
        let is_face_slow = self.hold_reason.as_deref() == Some("face")
            && self.face_action == "slow"
            && self.mode != "idle"
            && dt > 0.0;
        self.pause_feeder();
        if !is_face_slow {
            self.current_speed_ms = 0.0;
            return;
        }
        let rad = self.bearing.to_radians();
        let dist = super::FACE_SLOW_SPEED_MS * dt;
        let (nlat, nlon) = offset_meters(self.lat, self.lon, rad.cos() * dist, rad.sin() * dist);
        if self.send_position(nlat, nlon, true).is_ok() {
            self.lat = nlat;
            self.lon = nlon;
            self.current_speed_ms = super::FACE_SLOW_SPEED_MS;
            self.moved_m += dist;
            self.append_trail(nlat, nlon);
        }
    }

    fn step_joystick(&mut self, dt: f64) {
        let target_dist = self.route_target_m.unwrap_or(2050.0);
        let sample = self.pace_profile.sample(dt, self.moved_m, target_dist, 0.0);
        let v = if self.joystick_strength < 0.999 {
            (sample.speed_ms * self.joystick_strength).max(MIN_SPEED_MS * 0.5)
        } else {
            sample.speed_ms
        };
        self.last_pace_sample = sample.clone();
        self.target_speed_ms = 1000.0 / sample.session_base_pace_s;

        let eff_bearing = if self.natural_sway {
            self.sway_noise = self.sway_noise * 0.80 + self.rng.gen_range(-1.0..=1.0) * 0.20;
            (self.bearing + self.sway_noise * 2.5).rem_euclid(360.0)
        } else {
            self.bearing
        };

        let dist_m = v * dt;
        let rad = eff_bearing.to_radians();
        let (nlat, nlon) = offset_meters(self.lat, self.lon, rad.cos() * dist_m, rad.sin() * dist_m);
        if self.send_position(nlat, nlon, true).is_err() {
            return;
        }
        self.lat = nlat;
        self.lon = nlon;
        self.current_speed_ms = v;
        self.moved_m += dist_m;
        self.append_trail(nlat, nlon);
        self.ensure_feeder_running(sample.cadence_spm, v);
    }

    fn step_route(&mut self, dt: f64) {
        let Some(route) = self.route.clone() else {
            self.stop_motion();
            return;
        };
        let turn_angle = route.turn_angle_at(self.route_dist, CORNER_LOOKAHEAD_M);
        let target_dist = self
            .route_target_m
            .unwrap_or_else(|| route.total_distance_m().max(400.0));
        let sample = self
            .pace_profile
            .sample(dt, self.route_run_m, target_dist, turn_angle);
        let v = sample.speed_ms;
        let dist_m = v * dt;
        self.last_pace_sample = sample.clone();
        self.target_speed_ms = 1000.0 / sample.session_base_pace_s;

        if self.rejoin_active && self.step_rejoin(&route, v, dist_m, sample.cadence_spm) {
            return;
        }

        let mut next_dist = self.route_dist + dist_m;
        let total_len = route.total_distance_m();
        let lap_len = route.lap_length_m();
        if next_dist >= total_len && lap_len > 0.0 {
            next_dist = next_dist.rem_euclid(lap_len);
        }

        let mut pos = route.position_at(next_dist);
        let bearing = route.bearing_at(next_dist);
        if self.natural_sway && matches!(route, ActiveRoute::Track(_)) {
            pos = self.apply_route_sway(pos, bearing);
        }

        if self.send_position(pos.lat, pos.lon, true).is_err() {
            return;
        }
        self.route_dist = next_dist;
        self.bearing = bearing;
        self.lat = pos.lat;
        self.lon = pos.lon;
        self.current_speed_ms = v;
        self.moved_m += dist_m;
        self.route_run_m += dist_m;
        self.append_trail(pos.lat, pos.lon);
        self.ensure_feeder_running(sample.cadence_spm, v);
        self.check_target_reached();
    }

    fn step_rejoin(&mut self, route: &ActiveRoute, v: f64, dist_m: f64, cadence_spm: f64) -> bool {
        let target = route.position_at(self.route_dist);
        self.rejoin_target = Some(target);
        let rem_m = haversine_m(self.lat, self.lon, target.lat, target.lon);
        if rem_m <= REJOIN_ARRIVAL_TOL_M {
            self.rejoin_active = false;
            self.rejoin_target = None;
            return false;
        }
        let rejoin_bearing = bearing_deg(self.lat, self.lon, target.lat, target.lon);
        let move_m = dist_m.min(rem_m);
        let rad = rejoin_bearing.to_radians();
        let (nlat, nlon) = offset_meters(self.lat, self.lon, rad.cos() * move_m, rad.sin() * move_m);
        if self.send_position(nlat, nlon, true).is_err() {
            return true;
        }
        self.bearing = rejoin_bearing;
        self.lat = nlat;
        self.lon = nlon;
        self.current_speed_ms = v;
        self.moved_m += move_m;
        self.route_run_m += move_m;
        self.append_trail(nlat, nlon);
        self.ensure_feeder_running(cadence_spm, v);

        if haversine_m(self.lat, self.lon, target.lat, target.lon) <= REJOIN_ARRIVAL_TOL_M {
            self.rejoin_active = false;
            self.rejoin_target = None;
        }
        self.check_target_reached();
        true
    }

    fn apply_route_sway(&mut self, pos: LatLon, bearing: f64) -> LatLon {
        self.route_sway = (self.route_sway * 0.80 + self.rng.gen_range(-1.0..=1.0) * 0.35)
            .clamp(-1.0, 1.0);
        let lateral_m = self.route_sway * 1.2;
        if lateral_m.abs() <= 1e-6 {
            return pos;
        }
        let perp_rad = (bearing + 90.0).to_radians();
        let (slat, slon) = offset_meters(
            pos.lat,
            pos.lon,
            perp_rad.cos() * lateral_m,
            perp_rad.sin() * lateral_m,
        );
        LatLon::new(slat, slon)
    }

    fn check_target_reached(&mut self) {
        if let Some(tm) = self.route_target_m {
            if self.route_run_m >= tm {
                self.push_log(format!(
                    "✔ 路线巡航已达到设定里程 {:.2} km，已自动停下。",
                    self.route_run_m / 1000.0
                ));
                self.stop_motion();
            }
        }
    }
}
