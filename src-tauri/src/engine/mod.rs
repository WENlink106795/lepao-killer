//! Unified motion execution engine: 4-layer human pace sampling, zero-teleport breakpoint resume, smooth trajectory rejoin, 360° joystick, and MuMu GPS/StepFeeder bridge.
//!
//! # 核心状态机与并发契约
//! 1. **零瞬移断点续跑与中途改线平滑归队**：
//!    - 全新起跑或跨城（偏离 `> MAX_REJOIN_DISTANCE_M = 3000m`）时，重置进度并直接对齐路线起点。
//!    - 同路线原地暂停（偏离 `<= SAME_ROUTE_PAUSE_TOL_M = 2.0m`）时，沿原 `route_dist` 直接续跑。
//!    - 偏离或暂停中途改线（`route_edited = true`）时，保留 `route_run_m` 与 `pace_profile` 节奏，
//!      激活 `rejoin_active = true` 绿色虚线引导状态，按拟人配速平滑步行切入最近投影点（`<= 1.5m` 后归队），
//!      **绝不**瞬移回起点或清零已跑里程。
//! 2. **锁外 I/O 并发契约（防 UI / IPC 死锁）**：
//!    - `CoreState` 的 `Mutex` 仅在微秒级内存状态迁移期间持有。`step_detached`、`start_route_detached`、
//!      `attach_client_detached`、`emergency_stop_detached` 将阻塞的 `MumuClient::set_wgs84` 网络注入与
//!      `StepFeeder` `JoinHandle::join()` 剥离到外层锁释放之后执行，防止模拟器卡顿时冻结前端全部 IPC 与急停响应。
//! 3. **连续注入失败安全熔断**：
//!    - 异步注入连续失败达到 `MAX_CONSECUTIVE_SEND_FAILURES = 5` 次时自动触发 `stop_motion()` 安全暂停，
//!      避免断连后原地空跑或产生异常位移跳变。

mod cruise;
#[cfg(test)]
mod tests;

use crate::campus::{DEFAULT_START_LAT, DEFAULT_START_LON};
use crate::geo::{haversine_m, LatLon, MAX_SPEED_MS, MIN_SPEED_MS};
use crate::mumu::{spm_to_shake_rate, MumuClient, StepFeeder};
use crate::pace_profile::{HumanPaceProfile, PaceConfig, PaceHistoryPoint, PaceSample};
use crate::routes::ActiveRoute;
use crate::sim::SimDriverState;
use crate::storage::RunCheckpoint;
use rand::SeedableRng;
use serde::{Deserialize, Serialize};
use std::thread::JoinHandle;
use std::time::{SystemTime, UNIX_EPOCH};

/// Slow walking speed (m/s) used when face-guard action is `"slow"`.
pub const FACE_SLOW_SPEED_MS: f64 = 0.65;
/// Distance threshold (m) within which smooth rejoin snaps onto the target track.
pub const REJOIN_ARRIVAL_TOL_M: f64 = 1.5;
/// Distance threshold (m) for recognizing an unmoved pause point on the same route.
pub const SAME_ROUTE_PAUSE_TOL_M: f64 = 2.0;
/// Lookahead distance (m) for anticipating sharp corners in pace modulation.
pub const CORNER_LOOKAHEAD_M: f64 = 18.0;
/// Maximum off-track distance (m) eligible for smooth rejoin before snapping to start.
pub const MAX_REJOIN_DISTANCE_M: f64 = 3000.0;
/// Consecutive GPS injection failures before the engine auto-pauses.
pub const MAX_CONSECUTIVE_SEND_FAILURES: u32 = 5;

/// Serializable live snapshot of `MotionEngine` state exposed to the UI and simulator.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineSnapshot {
    pub mode: String,
    pub hold_reason: Option<String>,
    pub lat: f64,
    pub lon: f64,
    pub bearing: f64,
    pub speed_ms: f64,
    pub target_speed_ms: f64,
    pub moved_m: f64,
    pub route_progress_m: f64,
    pub route_run_m: f64,
    pub route_lap_m: f64,
    pub route_sig: String,
    pub rejoin_active: bool,
    pub rejoin_target: Option<LatLon>,
    pub route_edited: bool,
    pub feeder_active: bool,
    pub steps: u64,
    pub natural_sway: bool,
    pub hold_joystick: bool,
    pub pace_sample: PaceSample,
    pub pace_history: Vec<PaceHistoryPoint>,
    pub trail: Vec<LatLon>,
}

/// Core motion engine coordinating route cruise, breakpoint rejoin, 360° joystick, 4-layer human pace, and MuMu hardware bridge.
pub struct MotionEngine {
    pub(crate) client: Option<MumuClient>,
    pub(crate) feeder: Option<StepFeeder>,
    pub(crate) feeder_started: bool,
    pub(crate) feeder_paused: bool,

    pub(crate) lat: f64,
    pub(crate) lon: f64,
    pub(crate) start_lat: f64,
    pub(crate) start_lon: f64,

    pub(crate) mode: String,
    pub(crate) hold_reason: Option<String>,
    pub(crate) face_action: String,
    pub(crate) bearing: f64,
    pub(crate) target_speed_ms: f64,
    pub(crate) current_speed_ms: f64,
    pub(crate) joystick_strength: f64,

    pub(crate) natural_sway: bool,
    pub(crate) hold_joystick: bool,
    pub(crate) sway_noise: f64,
    pub(crate) route_sway: f64,

    pub(crate) moved_m: f64,
    pub(crate) trail: Vec<LatLon>,

    pub(crate) route: Option<ActiveRoute>,
    pub(crate) route_sig: Option<String>,
    pub(crate) route_dist: f64,
    pub(crate) route_run_m: f64,
    pub(crate) route_target_m: Option<f64>,
    pub(crate) rejoin_active: bool,
    pub(crate) rejoin_target: Option<LatLon>,
    pub(crate) route_edited: bool,

    pub(crate) pace_profile: HumanPaceProfile,
    pub(crate) last_pace_sample: PaceSample,
    pub(crate) logs: Vec<String>,
    pub(crate) rng: rand::rngs::StdRng,
    pub(crate) consecutive_send_failures: u32,
    pub(crate) defer_client_push: bool,
    pub(crate) deferred_push: Option<(f64, f64)>,
}

impl Default for MotionEngine {
    fn default() -> Self {
        Self::new(DEFAULT_START_LAT, DEFAULT_START_LON, PaceConfig::default())
    }
}

impl MotionEngine {
    /// Create a new `MotionEngine` initialized at `(start_lat, start_lon)`.
    pub fn new(start_lat: f64, start_lon: f64, pace_config: PaceConfig) -> Self {
        let pace_profile = HumanPaceProfile::new(pace_config, 2050.0);
        let init_pace_s = pace_profile.session_base_pace_s();
        let init_speed = (1000.0 / init_pace_s).clamp(MIN_SPEED_MS, MAX_SPEED_MS);
        let last_pace_sample = PaceSample {
            speed_ms: 0.0,
            pace_s_per_km: init_pace_s,
            cadence_spm: 0.0,
            phase_label: "待机".to_string(),
            corner_factor: 1.0,
            session_base_pace_s: init_pace_s,
        };
        let seed = pace_profile.config().seed.unwrap_or(0x51A7_900D_CAFE_BEEF);

        Self {
            client: None,
            feeder: None,
            feeder_started: false,
            feeder_paused: false,
            lat: start_lat,
            lon: start_lon,
            start_lat,
            start_lon,
            mode: "idle".to_string(),
            hold_reason: None,
            face_action: "pause".to_string(),
            bearing: 0.0,
            target_speed_ms: init_speed,
            current_speed_ms: 0.0,
            joystick_strength: 0.0,
            natural_sway: true,
            hold_joystick: false,
            sway_noise: 0.0,
            route_sway: 0.0,
            moved_m: 0.0,
            trail: vec![LatLon::new(start_lat, start_lon)],
            route: None,
            route_sig: None,
            route_dist: 0.0,
            route_run_m: 0.0,
            route_target_m: None,
            rejoin_active: false,
            rejoin_target: None,
            route_edited: false,
            pace_profile,
            last_pace_sample,
            logs: Vec::new(),
            rng: rand::rngs::StdRng::seed_from_u64(seed),
            consecutive_send_failures: 0,
            defer_client_push: false,
            deferred_push: None,
        }
    }

    /// Attach a `MumuClient`, stopping any active motion and joining the old feeder synchronously.
    pub fn attach_client(&mut self, client: Option<MumuClient>) {
        let _handle = self.attach_client_detached(client);
    }

    /// Attaches a new `MumuClient`, signaling any existing `StepFeeder` to stop without blocking.
    /// Returns the old feeder's `JoinHandle` so callers can join it after releasing outer locks.
    pub fn attach_client_detached(&mut self, client: Option<MumuClient>) -> Option<JoinHandle<()>> {
        self.stop_motion();
        let old_handle = self.stop_feeder_detached();
        self.client = client;
        self.hold_reason = None;
        self.consecutive_send_failures = 0;
        self.deferred_push = None;
        old_handle
    }

    /// Return `true` if the engine is currently in `"route"` or `"joystick"` mode.
    pub fn is_running(&self) -> bool {
        self.mode == "route" || self.mode == "joystick"
    }

    /// Return a reference to the attached `MumuClient`, if any.
    pub fn client(&self) -> Option<&MumuClient> {
        self.client.as_ref()
    }

    /// Return a reference to the 4-layer `HumanPaceProfile`.
    pub fn pace_profile(&self) -> &HumanPaceProfile {
        &self.pace_profile
    }

    /// Drain buffered engine log lines.
    pub fn drain_logs(&mut self) -> Vec<String> {
        std::mem::take(&mut self.logs)
    }

    pub(crate) fn push_log(&mut self, msg: impl Into<String>) {
        self.logs.push(msg.into());
        if self.logs.len() > 200 {
            let excess = self.logs.len() - 200;
            self.logs.drain(0..excess);
        }
    }

    /// Update the configured start coordinate.
    pub fn set_start(&mut self, lat: f64, lon: f64) {
        if lat.is_finite() && lon.is_finite() {
            self.start_lat = lat;
            self.start_lon = lon;
        }
    }

    /// Return the configured start coordinate.
    pub fn start_pos(&self) -> LatLon {
        LatLon::new(self.start_lat, self.start_lon)
    }

    /// Return the current simulated GPS position.
    pub fn current_pos(&self) -> LatLon {
        LatLon::new(self.lat, self.lon)
    }

    /// Enable or disable natural lateral/heading sway.
    pub fn set_natural_sway(&mut self, enabled: bool) {
        self.natural_sway = enabled;
    }

    /// Enable or disable joystick cruise lock when the stick is released.
    pub fn set_hold_joystick(&mut self, enabled: bool) {
        self.hold_joystick = enabled;
    }

    /// Set the face-guard action (`"pause"` or `"slow"`).
    pub fn set_face_action(&mut self, action: &str) {
        if matches!(action, "pause" | "slow") {
            self.face_action = action.to_string();
        }
    }

    /// Update the 4-layer pace configuration live.
    pub fn update_pace_config(&mut self, cfg: PaceConfig) {
        self.pace_profile.update_config(cfg);
    }

    /// Manually override target running speed (shifts HumanPaceProfile session center smoothly).
    pub fn set_speed_override(&mut self, speed_ms: f64) {
        if !speed_ms.is_finite() || speed_ms <= 0.1 {
            return;
        }
        let clamped = speed_ms.clamp(MIN_SPEED_MS, MAX_SPEED_MS);
        self.target_speed_ms = clamped;
        self.pace_profile.apply_manual_speed_override(clamped);
    }

    /// Clear any active manual speed override.
    pub fn clear_speed_override(&mut self) {
        self.pace_profile.clear_manual_override();
    }

    /// Move the runner to `(lat, lon)`, optionally pushing to MuMu and resetting the trail.
    pub fn set_position(
        &mut self,
        lat: f64,
        lon: f64,
        push_to_client: bool,
        reset_trail: bool,
    ) -> Result<(), String> {
        if !LatLon::new(lat, lon).is_valid() {
            return Err("目标位置坐标无效".to_string());
        }
        if push_to_client {
            if let Some(ref client) = self.client {
                if self.defer_client_push {
                    self.deferred_push = Some((lat, lon));
                } else if let Err(err) = client.set_wgs84(lat, lon) {
                    self.push_log(format!("⚠ 写入模拟器定位失败：{err}"));
                    return Err(err);
                } else {
                    self.consecutive_send_failures = 0;
                }
            }
        }
        self.lat = lat;
        self.lon = lon;
        if reset_trail {
            self.trail = vec![LatLon::new(lat, lon)];
            self.moved_m = 0.0;
        } else {
            self.append_trail(lat, lon);
        }
        Ok(())
    }

    /// Records the result of an asynchronous/out-of-lock position push.
    /// Returns `true` if consecutive failures reached `MAX_CONSECUTIVE_SEND_FAILURES` and triggered a pause.
    pub fn record_client_push_result(&mut self, res: Result<(), String>) -> bool {
        match res {
            Ok(()) => {
                if self.consecutive_send_failures >= 2 {
                    self.push_log("✔ 模拟器定位通信已恢复");
                }
                self.consecutive_send_failures = 0;
                false
            }
            Err(err) => {
                if self.mode == "idle" {
                    return false;
                }
                self.consecutive_send_failures += 1;
                let count = self.consecutive_send_failures;
                if count >= MAX_CONSECUTIVE_SEND_FAILURES {
                    self.push_log(format!(
                        "错误：连续 {count} 次向模拟器注入定位失败，已自动暂停，请检查 MuMu12 连接状态：{err}"
                    ));
                    self.stop_motion();
                    true
                } else {
                    self.push_log(format!(
                        "⚠ 模拟器定位注入瞬时失败 ({count}/{MAX_CONSECUTIVE_SEND_FAILURES})：{err}"
                    ));
                    false
                }
            }
        }
    }

    pub(crate) fn send_position(&mut self, lat: f64, lon: f64, enabled: bool) -> Result<(), String> {
        if !enabled || self.client.is_none() {
            return Ok(());
        }
        if self.defer_client_push {
            self.deferred_push = Some((lat, lon));
            return Ok(());
        }
        let res = self
            .client
            .as_ref()
            .expect("checked is_some")
            .set_wgs84(lat, lon);
        match res {
            Ok(()) => {
                let _paused = self.record_client_push_result(Ok(()));
                Ok(())
            }
            Err(err) => {
                let _paused = self.record_client_push_result(Err(err.clone()));
                Err(err)
            }
        }
    }

    pub(crate) fn append_trail(&mut self, lat: f64, lon: f64) {
        let should_push = self
            .trail
            .last()
            .map_or(true, |p| haversine_m(p.lat, p.lon, lat, lon) >= 1.5);
        if should_push {
            self.trail.push(LatLon::new(lat, lon));
            if self.trail.len() > 4000 {
                let drop_n = self.trail.len() - 3000;
                self.trail.drain(0..drop_n);
            }
        }
    }

    pub(crate) fn ensure_feeder_running(&mut self, cadence_spm: f64, speed_ms: f64) {
        if self.client.is_none() && self.feeder.is_none() {
            return;
        }
        let shake_rate = spm_to_shake_rate(cadence_spm);
        if self.feeder.is_none() {
            if let Some(ref client) = self.client {
                self.feeder = Some(StepFeeder::new(client.clone(), shake_rate));
            }
        }
        if let Some(ref feeder) = self.feeder {
            feeder.set_motion(cadence_spm, speed_ms);
            if !self.feeder_started {
                feeder.start();
                self.feeder_started = true;
            }
            feeder.resume();
            self.feeder_paused = false;
        }
    }

    pub(crate) fn pause_feeder(&mut self) {
        if let Some(ref feeder) = self.feeder {
            feeder.set_motion(0.0, 0.0);
            feeder.pause();
        }
        self.feeder_paused = true;
    }

    fn stop_feeder_detached(&mut self) -> Option<JoinHandle<()>> {
        let handle = self
            .feeder
            .as_ref()
            .and_then(|feeder| feeder.signal_stop_and_take_handle());
        self.feeder = None;
        self.feeder_started = false;
        self.feeder_paused = false;
        handle
    }

    /// Return `true` when the background 33Hz `StepFeeder` is running and unpaused.
    pub fn feeder_active(&self) -> bool {
        self.feeder_started && !self.feeder_paused && self.feeder.as_ref().is_some_and(|f| f.is_active())
    }

    /// Set or release 360° virtual joystick direction (`bearing` in degrees, `strength` in `0..=1`).
    pub fn set_joystick(&mut self, bearing: Option<f64>, strength: f64) {
        let valid = bearing.filter(|b| b.is_finite() && strength.is_finite() && strength > 0.0);
        let Some(b) = valid else {
            if self.mode == "joystick" && !self.hold_joystick {
                self.mode = "idle".to_string();
                self.joystick_strength = 0.0;
                self.current_speed_ms = 0.0;
                self.pause_feeder();
            }
            return;
        };
        let was_route = self.mode == "route";
        self.mode = "joystick".to_string();
        self.rejoin_active = false;
        self.rejoin_target = None;
        self.bearing = b.rem_euclid(360.0);
        self.joystick_strength = strength.clamp(0.15, 1.0);
        if was_route {
            self.push_log(format!("摇杆接管控制：已切换为手动方向 {:.0}°", self.bearing));
        }
    }

    /// Pause motion and step pulses while preserving route progress for later resume.
    pub fn stop_motion(&mut self) {
        let was_moving = self.mode != "idle";
        self.mode = "idle".to_string();
        self.joystick_strength = 0.0;
        self.current_speed_ms = 0.0;
        self.pause_feeder();
        if was_moving {
            self.push_log(format!("已停止移动与步频脉冲（累计 {:.0} m）", self.moved_m));
        }
    }

    /// Immediately zero speed and stop the `StepFeeder` thread.
    pub fn emergency_stop(&mut self) {
        let _handle = self.emergency_stop_detached();
    }

    /// Immediately zeroes speed and signals `StepFeeder` to stop without blocking on TCP/join I/O.
    /// Returns the feeder `JoinHandle` so callers can join it after dropping any outer `AppState` lock.
    pub fn emergency_stop_detached(&mut self) -> Option<JoinHandle<()>> {
        self.mode = "idle".to_string();
        self.hold_reason = None;
        self.joystick_strength = 0.0;
        self.current_speed_ms = 0.0;
        self.rejoin_active = false;
        self.rejoin_target = None;
        let handle = self.stop_feeder_detached();
        self.push_log("紧急停止：已归零速度并终止步频脉冲");
        handle
    }

    /// Engage or clear a temporary escort hold (e.g., `"face"` or `"manual"`).
    pub fn set_hold(&mut self, reason: Option<String>) {
        let normalized = reason
            .map(|r| r.trim().to_string())
            .filter(|t| !t.is_empty());
        if normalized == self.hold_reason {
            return;
        }
        let prev = self.hold_reason.take();
        self.hold_reason = normalized.clone();
        if let Some(ref r) = normalized {
            self.pause_feeder();
            if r != "face" || self.face_action != "slow" {
                self.current_speed_ms = 0.0;
            }
            self.push_log(format!("触发运行护航暂停：{r}"));
        } else if prev.is_some() {
            self.push_log("护航暂停已解除，恢复控制");
        }
    }

    /// Return the active hold reason, if any.
    pub fn hold_reason(&self) -> Option<&str> {
        self.hold_reason.as_deref()
    }

    /// Clear route progress counters without changing the runner's current position.
    pub fn clear_route_progress(&mut self) {
        self.route_dist = 0.0;
        self.route_run_m = 0.0;
        self.route_sig = None;
        self.rejoin_active = false;
        self.rejoin_target = None;
        self.route_edited = false;
    }

    /// Clear the breadcrumb trail down to the current position.
    pub fn clear_trail(&mut self) {
        self.trail = vec![LatLon::new(self.lat, self.lon)];
    }

    /// Stop motion, clear route progress, and teleport back to `start_pos`.
    pub fn reset_to_start(&mut self) -> Result<(), String> {
        self.stop_motion();
        self.clear_route_progress();
        let cfg = self.pace_profile.config().clone();
        let target_m = self.route_target_m.unwrap_or(2050.0);
        self.pace_profile = HumanPaceProfile::new(cfg, target_m);
        self.set_position(self.start_lat, self.start_lon, true, true)?;
        self.push_log(format!(
            "已复位到起点 ({:.6}, {:.6})",
            self.start_lat, self.start_lon
        ));
        Ok(())
    }

    /// Return `true` if there is any non-zero progress that can be resumed.
    pub fn has_resumable_progress(&self) -> bool {
        self.route_dist > 0.5 || self.route_run_m > 0.5 || self.moved_m > 0.5
    }

    /// Return `true` if `route` has the same signature as the active/paused route.
    pub fn matches_route_sig(&self, route: &ActiveRoute) -> bool {
        self.route_sig
            .as_deref()
            .is_some_and(|sig| sig == route.route_sig())
    }

    /// Export a serializable `RunCheckpoint` for breakpoint persistence.
    pub fn export_progress(&self, sim_state: Option<SimDriverState>) -> RunCheckpoint {
        let route_mode = self
            .route
            .as_ref()
            .map(|r| r.mode().as_str().to_string())
            .unwrap_or_default();
        let updated_at = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0);
        RunCheckpoint {
            version: 1,
            route_sig: self.route_sig.clone().unwrap_or_default(),
            route_mode,
            route_dist_m: (self.route_dist * 1000.0).round() / 1000.0,
            route_run_m: (self.route_run_m * 1000.0).round() / 1000.0,
            moved_m: (self.moved_m * 1000.0).round() / 1000.0,
            lat: Some(self.lat),
            lon: Some(self.lon),
            bearing: Some((self.bearing * 100.0).round() / 100.0),
            target_km: self
                .route_target_m
                .map(|m| ((m / 1000.0) * 10000.0).round() / 10000.0),
            pace_state: Some(self.pace_profile.export_state()),
            sim_state,
            updated_at,
        }
    }

    /// Restore route/pace progress from a persisted `RunCheckpoint`.
    pub fn restore_progress(&mut self, ckpt: &RunCheckpoint, apply_position: bool) -> bool {
        if !ckpt.is_valid() {
            return false;
        }
        self.route_sig = (!ckpt.route_sig.trim().is_empty()).then(|| ckpt.route_sig.clone());
        self.route_dist = ckpt.route_dist_m.max(0.0);
        self.route_run_m = ckpt.route_run_m.max(0.0);
        self.moved_m = ckpt.moved_m.max(0.0);
        self.route_target_m = ckpt
            .target_km
            .filter(|&k| k.is_finite() && k > 0.0)
            .map(|k| k * 1000.0);
        self.rejoin_active = false;
        self.rejoin_target = None;
        if let Some(b) = ckpt.bearing.filter(|v| v.is_finite()) {
            self.bearing = b.rem_euclid(360.0);
        }
        if let Some(ref pace_state) = ckpt.pace_state {
            self.pace_profile = HumanPaceProfile::restore_state(pace_state.clone());
            let base_s = self.pace_profile.session_base_pace_s();
            self.target_speed_ms = (1000.0 / base_s).clamp(MIN_SPEED_MS, MAX_SPEED_MS);
        }
        if apply_position {
            if let (Some(lat), Some(lon)) = (ckpt.lat, ckpt.lon) {
                self.lat = lat;
                self.lon = lon;
                self.append_trail(lat, lon);
            }
        }
        true
    }

    /// Build a point-in-time `EngineSnapshot` for UI/simulator consumption.
    pub fn snapshot(&self) -> EngineSnapshot {
        let lap_m = self.route.as_ref().map_or(0.0, |r| r.lap_length_m());
        let steps = self.feeder.as_ref().map_or(0, |f| f.steps());
        EngineSnapshot {
            mode: if self.hold_reason.is_some() {
                "hold".to_string()
            } else {
                self.mode.clone()
            },
            hold_reason: self.hold_reason.clone(),
            lat: self.lat,
            lon: self.lon,
            bearing: self.bearing,
            speed_ms: self.current_speed_ms,
            target_speed_ms: self.target_speed_ms,
            moved_m: self.moved_m,
            route_progress_m: self.route_dist,
            route_run_m: self.route_run_m,
            route_lap_m: lap_m,
            route_sig: self.route_sig.clone().unwrap_or_default(),
            rejoin_active: self.rejoin_active,
            rejoin_target: self.rejoin_target,
            route_edited: self.route_edited,
            feeder_active: self.feeder_active(),
            steps,
            natural_sway: self.natural_sway,
            hold_joystick: self.hold_joystick,
            pace_sample: self.last_pace_sample.clone(),
            pace_history: self.pace_profile.history().to_vec(),
            trail: self.trail.clone(),
        }
    }
}
