//! 4-Layer Human Randomized Pace Engine (session base pace, cosine macro waves, sharp-corner slowdown, AR(1) jitter & slew-rate limiter).
//!
//! # 四层拟人配速叠加契约
//! 1. **会话基准配速**：开跑时在 `[min_pace, max_pace]` 区间内按确定性种子抽取本次会话中心配速。
//! 2. **宏观疲劳与中观波段**：按 `Steady`（前 12% 热身 + 后 12% 冲刺）/ `Wave` / `Fade` 曲线与分段余弦波调制目标速度。
//! 3. **急弯预减速**：当 `turn_angle_deg > 28°`（配合引擎 `18m` 前瞻）时触发 `6%..18%` 平滑减速，出弯后指数恢复。
//! 4. **AR(1) 微抖动与加速度限幅**：一阶自回归微抖动叠加 `MAX_ACCEL_SLEW_MS2 = 0.45 m/s²` 斜率限制，
//!    并受硬物理边界 `[PACE_HARD_MIN_S = 210s, PACE_HARD_MAX_S = 630s]`（`3'30"~10'30"/km`）保护。

#[cfg(test)]
mod tests;

use crate::geo::cadence_for_speed_kmh;
use rand::{Rng, SeedableRng};
use serde::{Deserialize, Serialize};
use std::f64::consts::PI;

/// Hard minimum pace in seconds per kilometer (3'30"/km).
pub const PACE_HARD_MIN_S: f64 = 210.0;
/// Hard maximum pace in seconds per kilometer (10'30"/km).
pub const PACE_HARD_MAX_S: f64 = 630.0;
/// Maximum acceleration/deceleration slew rate in m/s^2.
pub const MAX_ACCEL_SLEW_MS2: f64 = 0.45;
/// Minimum turn angle (degrees) that triggers sharp-corner slowdown.
pub const CORNER_ANGLE_THRESHOLD_DEG: f64 = 28.0;

/// Macro pacing curve style across a running session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PaceStyle {
    #[default]
    Steady,
    Wave,
    Fade,
}

impl PaceStyle {
    /// Parse a pace style string (English or Chinese label).
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "" | "steady" | "稳健" => Ok(Self::Steady),
            "wave" | "随性" => Ok(Self::Wave),
            "fade" | "渐慢" => Ok(Self::Fade),
            other => Err(format!("不支持的配速风格：{other}（可选 steady / wave / fade）")),
        }
    }
}

/// User-facing configuration for the 4-layer human pace engine.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PaceConfig {
    pub enabled: bool,
    pub min_pace_min: f64,
    pub max_pace_min: f64,
    pub style: PaceStyle,
    pub corner_slowdown: bool,
    pub jitter_ratio: f64,
    pub seed: Option<u64>,
}

impl Default for PaceConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            min_pace_min: 5.3333,
            max_pace_min: 6.6667,
            style: PaceStyle::Steady,
            corner_slowdown: true,
            jitter_ratio: 0.06,
            seed: None,
        }
    }
}

/// Instantaneous output sample emitted on each simulation tick.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PaceSample {
    pub speed_ms: f64,
    pub pace_s_per_km: f64,
    pub cadence_spm: f64,
    pub phase_label: String,
    pub corner_factor: f64,
    pub session_base_pace_s: f64,
}

/// Rolling history point retained for UI pace-sparkline visualization.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PaceHistoryPoint {
    pub t_s: f64,
    pub pace_s: f64,
    pub speed_ms: f64,
    pub phase: String,
}

/// Piecewise cosine wave segment along cumulative route distance.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MacroSegment {
    pub start_m: f64,
    pub end_m: f64,
    pub offset_ratio: f64,
}

/// Serializable snapshot of `HumanPaceProfile` internal state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PaceProfileState {
    pub config: PaceConfig,
    pub resolved_seed: u64,
    pub session_base_pace_s: f64,
    pub manual_override_pace_s: Option<f64>,
    pub target_distance_m: f64,
    pub macro_segments: Vec<MacroSegment>,
    pub elapsed_s: f64,
    pub current_speed_ms: f64,
    pub ar_jitter: f64,
    pub corner_factor: f64,
    pub step_counter: u64,
    pub history: Vec<PaceHistoryPoint>,
}

/// Stateful 4-layer human pace generator with deterministic seed support.
#[derive(Debug, Clone)]
pub struct HumanPaceProfile {
    state: PaceProfileState,
}

impl HumanPaceProfile {
    /// Create a new 4-layer human pace engine for a target run distance (in meters).
    pub fn new(config: PaceConfig, target_distance_m: f64) -> Self {
        let resolved_seed = config.seed.unwrap_or_else(|| rand::thread_rng().gen());
        let mut rng = rand::rngs::StdRng::seed_from_u64(resolved_seed);

        let (lo_s, hi_s) = clamped_pace_bounds_s(&config);
        let span = hi_s - lo_s;
        let session_base_pace_s = if span > 12.0 {
            rng.gen_range((lo_s + 0.15 * span)..=(hi_s - 0.15 * span))
        } else if span > 0.1 {
            rng.gen_range(lo_s..=hi_s)
        } else {
            lo_s
        };

        let target_dist = target_distance_m.max(400.0);
        let macro_segments = generate_macro_segments(config.style, target_dist + 4000.0, &mut rng);

        let initial_pace_s = match config.style {
            PaceStyle::Steady if config.enabled => (session_base_pace_s * 1.11).min(PACE_HARD_MAX_S),
            PaceStyle::Fade if config.enabled => (session_base_pace_s * 0.96).max(PACE_HARD_MIN_S),
            _ => session_base_pace_s,
        };
        let initial_speed_ms = 1000.0 / initial_pace_s;

        Self {
            state: PaceProfileState {
                config,
                resolved_seed,
                session_base_pace_s,
                manual_override_pace_s: None,
                target_distance_m: target_dist,
                macro_segments,
                elapsed_s: 0.0,
                current_speed_ms: initial_speed_ms,
                ar_jitter: 0.0,
                corner_factor: 1.0,
                step_counter: 0,
                history: Vec::new(),
            },
        }
    }

    /// Return the active pace configuration.
    pub fn config(&self) -> &PaceConfig {
        &self.state.config
    }

    /// Return the active session base pace (or manual override if active) in s/km.
    pub fn session_base_pace_s(&self) -> f64 {
        self.state.manual_override_pace_s.unwrap_or(self.state.session_base_pace_s)
    }

    /// Return the rolling 60-second pace history buffer.
    pub fn history(&self) -> &[PaceHistoryPoint] {
        &self.state.history
    }

    /// Update configuration dynamically while preserving running smoothness and current speed.
    pub fn update_config(&mut self, mut config: PaceConfig) {
        if config.seed.is_none() {
            config.seed = Some(self.state.resolved_seed);
        }
        let style_changed = config.style != self.state.config.style;
        self.state.config = config;

        let (lo_s, hi_s) = clamped_pace_bounds_s(&self.state.config);
        self.state.session_base_pace_s = self.state.session_base_pace_s.clamp(lo_s, hi_s);
        if style_changed {
            let mut rng = rand::rngs::StdRng::seed_from_u64(
                self.state.resolved_seed ^ self.state.step_counter.wrapping_mul(0x9E37_79B9),
            );
            self.state.macro_segments = generate_macro_segments(
                self.state.config.style,
                self.state.target_distance_m + 4000.0,
                &mut rng,
            );
        }
    }

    /// Shift the session pace center smoothly when the user adjusts speed manually.
    pub fn apply_manual_speed_override(&mut self, speed_ms: f64) {
        if !speed_ms.is_finite() || speed_ms <= 0.1 {
            return;
        }
        let target_pace_s = (1000.0 / speed_ms).clamp(PACE_HARD_MIN_S, PACE_HARD_MAX_S);
        self.state.manual_override_pace_s = Some(target_pace_s);
        self.state.session_base_pace_s = target_pace_s;
    }

    /// Clear any active manual speed override and resume automatic pacing.
    pub fn clear_manual_override(&mut self) {
        self.state.manual_override_pace_s = None;
    }

    /// Advance the 4-layer pace engine by `dt_s` seconds and compute the instantaneous `PaceSample`.
    pub fn sample(
        &mut self,
        dt_s: f64,
        dist_m: f64,
        target_distance_m: f64,
        turn_angle_deg: f64,
    ) -> PaceSample {
        let dt = dt_s.clamp(0.01, 2.0);
        if target_distance_m.is_finite() && target_distance_m > 100.0 {
            self.state.target_distance_m = target_distance_m;
        }
        self.ensure_segments_cover(dist_m + 2000.0);

        let center_pace_s = self.session_base_pace_s();
        let (macro_pace_s, mut phase_label) = self.compute_macro_pace(dist_m, center_pace_s);

        let corner_factor = self.update_corner_factor(dt, turn_angle_deg);
        if corner_factor < 0.965 {
            phase_label = "急弯减速";
        }

        let jitter_mult = self.step_ar_jitter(dt);
        let min_speed_hard = 1000.0 / PACE_HARD_MAX_S;
        let max_speed_hard = 1000.0 / PACE_HARD_MIN_S;
        let target_speed_ms =
            ((1000.0 / macro_pace_s) * corner_factor * jitter_mult).clamp(min_speed_hard, max_speed_hard);

        let max_dv = MAX_ACCEL_SLEW_MS2 * dt;
        let dv = (target_speed_ms - self.state.current_speed_ms).clamp(-max_dv, max_dv);
        self.state.current_speed_ms =
            (self.state.current_speed_ms + dv).clamp(min_speed_hard, max_speed_hard);

        self.state.elapsed_s += dt;
        let speed_ms = self.state.current_speed_ms;
        let pace_s_per_km = 1000.0 / speed_ms;
        let cadence_spm = cadence_for_speed_kmh(speed_ms * 3.6);
        let phase_str = phase_label.to_string();
        self.record_history_if_due(speed_ms, pace_s_per_km, &phase_str);

        PaceSample {
            speed_ms,
            pace_s_per_km,
            cadence_spm,
            phase_label: phase_str,
            corner_factor,
            session_base_pace_s: center_pace_s,
        }
    }

    /// Export a serializable snapshot of the engine state.
    pub fn export_state(&self) -> PaceProfileState {
        self.state.clone()
    }

    /// Restore a `HumanPaceProfile` from a previously exported state snapshot.
    pub fn restore_state(state: PaceProfileState) -> Self {
        Self { state }
    }

    fn compute_macro_pace(&self, dist_m: f64, center_pace_s: f64) -> (f64, &'static str) {
        let has_override = self.state.manual_override_pace_s.is_some();
        if !self.state.config.enabled {
            let label = if has_override { "手动接管" } else { "恒定配速" };
            return (center_pace_s.clamp(PACE_HARD_MIN_S, PACE_HARD_MAX_S), label);
        }
        let progress = (dist_m / self.state.target_distance_m.max(100.0)).clamp(0.0, 1.0);
        let wave_ratio = sample_cosine_wave(&self.state.macro_segments, dist_m);
        let (style_ratio, style_label) =
            compute_style_modulation(self.state.config.style, progress, wave_ratio);

        let raw_macro = center_pace_s * (1.0 + style_ratio);
        let clamped = if has_override {
            raw_macro.clamp(PACE_HARD_MIN_S, PACE_HARD_MAX_S)
        } else {
            let (lo_s, hi_s) = clamped_pace_bounds_s(&self.state.config);
            let soft_hi = (hi_s * 1.12).min(PACE_HARD_MAX_S);
            let soft_lo = lo_s.max(PACE_HARD_MIN_S);
            raw_macro.clamp(soft_lo, soft_hi.max(soft_lo))
        };
        let label = if has_override { "手动接管" } else { style_label };
        (clamped, label)
    }

    fn update_corner_factor(&mut self, dt: f64, turn_angle_deg: f64) -> f64 {
        let active = self.state.config.corner_slowdown
            && turn_angle_deg.is_finite()
            && turn_angle_deg > CORNER_ANGLE_THRESHOLD_DEG;
        let target = if active {
            let sev = ((turn_angle_deg - CORNER_ANGLE_THRESHOLD_DEG)
                / (180.0 - CORNER_ANGLE_THRESHOLD_DEG))
                .clamp(0.0, 1.0);
            1.0 - (0.06 + 0.12 * sev)
        } else {
            1.0
        };
        let tau = if target < self.state.corner_factor { 0.7 } else { 1.6 };
        let alpha = 1.0 - (-dt / tau).exp();
        self.state.corner_factor += alpha * (target - self.state.corner_factor);
        self.state.corner_factor
    }

    fn step_ar_jitter(&mut self, dt: f64) -> f64 {
        if !self.state.config.enabled {
            self.state.ar_jitter = 0.0;
            return 1.0;
        }
        self.state.step_counter = self.state.step_counter.wrapping_add(1);
        let step_seed = self.state.resolved_seed
            ^ self.state.step_counter.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let mut step_rng = rand::rngs::StdRng::seed_from_u64(step_seed);
        let phi = (-dt / 2.2).exp();
        let innovation = step_rng.gen_range(-1.0..=1.0) * 1.732_050_8;
        self.state.ar_jitter =
            (phi * self.state.ar_jitter + (1.0 - phi * phi).sqrt() * innovation).clamp(-2.2, 2.2);
        let jr = self.state.config.jitter_ratio.clamp(0.0, 0.25);
        1.0 + jr * 0.45 * self.state.ar_jitter
    }

    fn record_history_if_due(&mut self, speed_ms: f64, pace_s: f64, phase_str: &str) {
        let should_record = self
            .state
            .history
            .last()
            .map_or(true, |last| (self.state.elapsed_s - last.t_s) >= 0.45);
        if !should_record {
            return;
        }
        let t_now = self.state.elapsed_s;
        self.state.history.push(PaceHistoryPoint {
            t_s: t_now,
            pace_s,
            speed_ms,
            phase: phase_str.to_string(),
        });
        self.state.history.retain(|pt| (t_now - pt.t_s) <= 60.0);
    }

    fn ensure_segments_cover(&mut self, needed_m: f64) {
        let cur_end = self
            .state
            .macro_segments
            .last()
            .map(|s| s.end_m)
            .unwrap_or(0.0);
        if cur_end >= needed_m {
            return;
        }
        let mut rng = rand::rngs::StdRng::seed_from_u64(
            self.state.resolved_seed
                ^ (self.state.macro_segments.len() as u64 + 1).wrapping_mul(0xBF58_476D),
        );
        let extra = generate_macro_segments_from(self.state.config.style, cur_end, needed_m, &mut rng);
        self.state.macro_segments.extend(extra);
    }
}

fn compute_style_modulation(
    style: PaceStyle,
    progress: f64,
    wave_ratio: f64,
) -> (f64, &'static str) {
    match style {
        PaceStyle::Steady if progress < 0.12 => {
            let u = progress / 0.12;
            (0.12 * 0.5 * (1.0 + (PI * u).cos()), "热身启动")
        }
        PaceStyle::Steady if progress >= 0.88 => {
            let u = (progress - 0.88) / 0.12;
            (-0.09 * 0.5 * (1.0 - (PI * u).cos()), "末段提速")
        }
        PaceStyle::Steady => (wave_ratio * 0.045, "巡航波段"),
        PaceStyle::Wave => (wave_ratio * 0.085, "巡航波段"),
        PaceStyle::Fade => {
            let drift = -0.055 + 0.145 * (0.5 * (1.0 - (PI * progress).cos()));
            let label = if progress > 0.55 { "稳态渐慢" } else { "巡航波段" };
            (drift + wave_ratio * 0.035, label)
        }
    }
}

fn clamped_pace_bounds_s(cfg: &PaceConfig) -> (f64, f64) {
    let a = (cfg.min_pace_min * 60.0).clamp(PACE_HARD_MIN_S, PACE_HARD_MAX_S);
    let b = (cfg.max_pace_min * 60.0).clamp(PACE_HARD_MIN_S, PACE_HARD_MAX_S);
    (a.min(b), a.max(b))
}

fn segment_len_range(style: PaceStyle) -> (f64, f64) {
    match style {
        PaceStyle::Wave => (180.0, 420.0),
        PaceStyle::Steady | PaceStyle::Fade => (200.0, 400.0),
    }
}

fn generate_macro_segments(
    style: PaceStyle,
    cover_m: f64,
    rng: &mut rand::rngs::StdRng,
) -> Vec<MacroSegment> {
    generate_macro_segments_from(style, 0.0, cover_m, rng)
}

fn generate_macro_segments_from(
    style: PaceStyle,
    start_m: f64,
    cover_m: f64,
    rng: &mut rand::rngs::StdRng,
) -> Vec<MacroSegment> {
    let (min_seg, max_seg) = segment_len_range(style);
    let mut segs = Vec::new();
    let mut cursor = start_m;
    while cursor < cover_m {
        let len = rng.gen_range(min_seg..=max_seg);
        let offset_ratio = rng.gen_range(-1.0..=1.0);
        segs.push(MacroSegment {
            start_m: cursor,
            end_m: cursor + len,
            offset_ratio,
        });
        cursor += len;
    }
    segs
}

fn sample_cosine_wave(segments: &[MacroSegment], dist_m: f64) -> f64 {
    if segments.is_empty() {
        return 0.0;
    }
    let d = dist_m.max(0.0);
    let idx = segments
        .iter()
        .position(|s| d < s.end_m)
        .unwrap_or(segments.len() - 1);
    let cur = &segments[idx];
    let seg_len = (cur.end_m - cur.start_m).max(1.0);
    let u = ((d - cur.start_m) / seg_len).clamp(0.0, 1.0);
    let next_val = segments
        .get(idx + 1)
        .map(|s| s.offset_ratio)
        .unwrap_or(cur.offset_ratio);
    let w = 0.5 * (1.0 - (PI * u).cos());
    cur.offset_ratio * (1.0 - w) + next_val * w
}
