//! 33Hz hybrid 3-axis gait waveform + phase-synced `shake` step feeder for MuMu12.
//!
//! ## Hybrid Sensor & Lock-Free Concurrency Design
//! - **33Hz (`25..=50Hz`) Hybrid Injection**: Streams continuous 3-axis `gravity` tilt samples
//!   and fires `tool_click {"type":"shake"}` impulses inside the stance push-off phase window
//!   `[0.18, 0.45]`, calibrated by `SHAKE_PER_HUMAN_STEP_RATIO` (1:1 step cadence).
//! - **Lock-Free Updates**: Engine (`160ms`) and feeder (`~30ms`) threads share cadence/speed
//!   via `AtomicU64` (`f64::to_bits` with `Release`/`Acquire`), avoiding mutex contention.
//! - **Deadlock-Free Stop**: [`StepFeeder::signal_stop_and_take_handle`] detaches `JoinHandle`
//!   under the inner lock so callers holding an outer `Mutex` can drop it before `.join()`.
//! - **Clean Pause/Stop**: Transitions to inactive settle the virtual accelerometer to `(0, 0, 0)`.

use super::adb::MumuClient;
use super::{MAX_CADENCE_SPM, MIN_CADENCE_SPM, MIN_SHAKE_INTERVAL_S, SHAKE_PER_HUMAN_STEP_RATIO};
use crate::gait_waveform::{
    coupled_cadence_and_stride, GaitWaveformSynthesizer, DEFAULT_SAMPLE_RATE_HZ,
    MAX_HUMAN_CADENCE_SPM, MIN_HUMAN_CADENCE_SPM,
};
use rand::Rng;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

fn atomic_load_f64(a: &AtomicU64) -> f64 {
    f64::from_bits(a.load(Ordering::Acquire))
}

fn atomic_store_f64(a: &AtomicU64, val: f64) {
    a.store(val.to_bits(), Ordering::Release);
}

fn sleep_interruptible(target: Instant, stop_flag: &AtomicBool) {
    let now = Instant::now();
    if target <= now {
        return;
    }
    let mut remaining = target - now;
    while remaining > Duration::ZERO && !stop_flag.load(Ordering::SeqCst) {
        let chunk = remaining.min(Duration::from_millis(25));
        thread::sleep(chunk);
        remaining = remaining.saturating_sub(chunk);
    }
}

struct FeederShared {
    active: Arc<AtomicBool>,
    stop_flag: Arc<AtomicBool>,
    cadence_spm_bits: Arc<AtomicU64>,
    human_cadence_bits: Arc<AtomicU64>,
    speed_ms_bits: Arc<AtomicU64>,
    shake_ratio_bits: Arc<AtomicU64>,
    steps_counter: Arc<AtomicU64>,
    client: MumuClient,
}

struct FeederLoopState {
    synth: GaitWaveformSynthesizer,
    rng: rand::rngs::ThreadRng,
    next_at: Instant,
    ar_jitter: f64,
    use_fallback_shake: bool,
    consecutive_accel_failures: u32,
    settled_rest: bool,
    last_shake_at: Instant,
}

fn step_gravity_tick(shared: &FeederShared, st: &mut FeederLoopState) {
    st.settled_rest = false;
    let human_spm = atomic_load_f64(&shared.human_cadence_bits);
    let speed_ms = atomic_load_f64(&shared.speed_ms_bits);
    let ratio = atomic_load_f64(&shared.shake_ratio_bits).clamp(0.28, 0.85);
    let dt_s = st.synth.tick_interval_s();
    let sample = st.synth.next_sample(human_spm, speed_ms, dt_s);

    match shared.client.set_accelerometer(sample.ax, sample.ay, sample.az) {
        Ok(()) => {
            st.consecutive_accel_failures = 0;
            if sample.step_completed {
                shared.steps_counter.fetch_add(1, Ordering::SeqCst);
            }
            // Phase-synced hybrid magnitude impulse: MuMu12 `gravity` only rotates
            // the 9.81 m/s² sphere (`|a| ≈ 9.803`), whereas Android pedometers
            // (e.g. com.lptiyu.tanke) detect `sqrt(x²+y²+z²)` peaks; superimposing
            // fast gateway `shake()` synced to stance push-off gives both smooth
            // 33Hz 3-axis modulation and realistic `|a| > 15 m/s²` step peaks.
            if speed_ms > 0.05 {
                let (eff_spm, _) = coupled_cadence_and_stride(human_spm, speed_ms);
                let shake_spm = clamp_cadence(eff_spm * ratio);
                let base_iv_s = (60.0 / shake_spm.max(1.0)).max(MIN_SHAKE_INTERVAL_S);
                let target_iv = Duration::from_secs_f64(base_iv_s * (1.0 + st.ar_jitter));
                let max_iv = Duration::from_secs_f64(base_iv_s * 1.35);
                let elapsed = st.last_shake_at.elapsed();
                let in_stance_peak = (0.18..=0.45).contains(&sample.phase);
                if (elapsed >= target_iv && in_stance_peak) || elapsed >= max_iv {
                    st.last_shake_at = Instant::now();
                    st.ar_jitter = (0.65 * st.ar_jitter + 0.35 * st.rng.gen_range(-0.035..=0.035))
                        .clamp(-0.04, 0.04);
                    let _shake = shared.client.shake();
                }
            }
        }
        Err(err) => {
            st.consecutive_accel_failures += 1;
            if err.contains("errcode=") || st.consecutive_accel_failures >= 3 {
                st.use_fallback_shake = true;
                if shared.client.shake().is_ok() {
                    shared.steps_counter.fetch_add(1, Ordering::SeqCst);
                }
                st.next_at = Instant::now();
            }
        }
    }

    st.next_at += Duration::from_secs_f64(dt_s);
    let now = Instant::now();
    if st.next_at > now {
        sleep_interruptible(st.next_at, &shared.stop_flag);
    } else if now.duration_since(st.next_at) > Duration::from_millis(200) {
        st.next_at = now;
    }
}

fn step_fallback_shake_tick(shared: &FeederShared, st: &mut FeederLoopState) {
    if shared.client.shake().is_ok() {
        shared.steps_counter.fetch_add(1, Ordering::SeqCst);
    }
    let human_spm = atomic_load_f64(&shared.human_cadence_bits);
    let ratio = atomic_load_f64(&shared.shake_ratio_bits);
    let legacy_spm = atomic_load_f64(&shared.cadence_spm_bits);
    let spm = if human_spm.is_finite() && human_spm > 1.0 {
        clamp_cadence(human_spm * ratio)
    } else {
        legacy_spm
    };
    let base_iv = (60.0 / spm.max(1.0)).max(MIN_SHAKE_INTERVAL_S);
    // AR(1) mean-reverting stride interval jitter (positive lag-1 autocorrelation like human gait)
    st.ar_jitter = (0.65 * st.ar_jitter + 0.35 * st.rng.gen_range(-0.035..=0.035)).clamp(-0.04, 0.04);
    st.next_at += Duration::from_secs_f64(base_iv * (1.0 + st.ar_jitter));
    let now = Instant::now();
    if st.next_at > now {
        sleep_interruptible(st.next_at, &shared.stop_flag);
    } else if now.duration_since(st.next_at) > Duration::from_millis(350) {
        st.next_at = now;
    }
}

fn run_feeder_loop(shared: FeederShared, sample_rate_hz: u32) {
    let mut rng = rand::thread_rng();
    let synth = GaitWaveformSynthesizer::with_sample_rate(rng.gen(), sample_rate_hz);
    let mut st = FeederLoopState {
        synth,
        rng,
        next_at: Instant::now(),
        ar_jitter: 0.0,
        use_fallback_shake: false,
        consecutive_accel_failures: 0,
        settled_rest: true,
        last_shake_at: Instant::now() - Duration::from_secs(2),
    };

    while !shared.stop_flag.load(Ordering::SeqCst) {
        if !shared.active.load(Ordering::SeqCst) {
            if !st.settled_rest && !st.use_fallback_shake {
                let rest = st.synth.reset_to_rest();
                let _rest = shared.client.set_accelerometer(rest.ax, rest.ay, rest.az);
                st.settled_rest = true;
            }
            thread::sleep(Duration::from_millis(25));
            st.next_at = Instant::now();
            st.ar_jitter = 0.0;
            continue;
        }
        if !st.use_fallback_shake {
            step_gravity_tick(&shared, &mut st);
        } else {
            step_fallback_shake_tick(&shared, &mut st);
        }
    }

    if !st.settled_rest && !st.use_fallback_shake {
        let rest = st.synth.reset_to_rest();
        let _rest = shared.client.set_accelerometer(rest.ax, rest.ay, rest.az);
    }
}

/// Background 33Hz 3-axis gait + phase-synced `shake` injector with lock-free cadence/speed updates.
pub struct StepFeeder {
    active: Arc<AtomicBool>,
    stop_flag: Arc<AtomicBool>,
    cadence_spm_bits: Arc<AtomicU64>,
    human_cadence_bits: Arc<AtomicU64>,
    speed_ms_bits: Arc<AtomicU64>,
    shake_ratio_bits: Arc<AtomicU64>,
    sample_rate_hz: u32,
    steps_counter: Arc<AtomicU64>,
    client: MumuClient,
    handle: Mutex<Option<JoinHandle<()>>>,
}

impl StepFeeder {
    pub fn new(client: MumuClient, cadence_spm: f64) -> Self {
        Self::with_sample_rate(client, cadence_spm, DEFAULT_SAMPLE_RATE_HZ)
    }

    pub fn with_sample_rate(client: MumuClient, cadence_spm: f64, sample_rate_hz: u32) -> Self {
        let clamped = clamp_cadence(cadence_spm);
        let init_human = if cadence_spm.is_finite() && cadence_spm > MAX_CADENCE_SPM {
            cadence_spm.clamp(MIN_HUMAN_CADENCE_SPM, MAX_HUMAN_CADENCE_SPM)
        } else {
            (clamped / SHAKE_PER_HUMAN_STEP_RATIO)
                .clamp(MIN_HUMAN_CADENCE_SPM, MAX_HUMAN_CADENCE_SPM)
        };
        Self {
            active: Arc::new(AtomicBool::new(false)),
            stop_flag: Arc::new(AtomicBool::new(false)),
            cadence_spm_bits: Arc::new(AtomicU64::new(clamped.to_bits())),
            human_cadence_bits: Arc::new(AtomicU64::new(init_human.to_bits())),
            speed_ms_bits: Arc::new(AtomicU64::new(2.78f64.to_bits())),
            shake_ratio_bits: Arc::new(AtomicU64::new(SHAKE_PER_HUMAN_STEP_RATIO.to_bits())),
            sample_rate_hz: crate::gait_waveform::clamp_sample_rate_hz(sample_rate_hz),
            steps_counter: Arc::new(AtomicU64::new(0)),
            client,
            handle: Mutex::new(None),
        }
    }

    /// Starts (or resumes) the background step-feeder thread.
    pub fn start(&self) {
        let mut guard = self.handle.lock().unwrap_or_else(|e| e.into_inner());
        if guard.is_some() {
            self.active.store(true, Ordering::SeqCst);
            return;
        }
        self.stop_flag.store(false, Ordering::SeqCst);
        self.active.store(true, Ordering::SeqCst);

        let shared = FeederShared {
            active: Arc::clone(&self.active),
            stop_flag: Arc::clone(&self.stop_flag),
            cadence_spm_bits: Arc::clone(&self.cadence_spm_bits),
            human_cadence_bits: Arc::clone(&self.human_cadence_bits),
            speed_ms_bits: Arc::clone(&self.speed_ms_bits),
            shake_ratio_bits: Arc::clone(&self.shake_ratio_bits),
            steps_counter: Arc::clone(&self.steps_counter),
            client: self.client.clone(),
        };
        let sample_rate_hz = self.sample_rate_hz;
        *guard = thread::Builder::new()
            .name("mumu-step-feeder".to_string())
            .spawn(move || run_feeder_loop(shared, sample_rate_hz))
            .ok();
    }

    pub fn pause(&self) {
        self.active.store(false, Ordering::SeqCst);
    }

    pub fn resume(&self) {
        self.active.store(true, Ordering::SeqCst);
    }

    /// Signals the worker thread to stop and returns its `JoinHandle` without blocking,
    /// so callers holding an outer `Mutex` can drop the lock before joining.
    pub fn signal_stop_and_take_handle(&self) -> Option<JoinHandle<()>> {
        self.active.store(false, Ordering::SeqCst);
        self.stop_flag.store(true, Ordering::SeqCst);
        let mut guard = self.handle.lock().unwrap_or_else(|e| e.into_inner());
        guard.take()
    }

    pub fn stop(&self) {
        if let Some(handle) = self.signal_stop_and_take_handle() {
            let _join = handle.join();
        }
    }

    pub fn set_cadence(&self, spm: f64) {
        let clamped = clamp_cadence(spm);
        atomic_store_f64(&self.cadence_spm_bits, clamped);
        let ratio = atomic_load_f64(&self.shake_ratio_bits).max(0.2);
        let inferred_human = if spm.is_finite() && spm > MAX_CADENCE_SPM {
            spm.clamp(MIN_HUMAN_CADENCE_SPM, MAX_HUMAN_CADENCE_SPM)
        } else {
            (clamped / ratio).clamp(MIN_HUMAN_CADENCE_SPM, MAX_HUMAN_CADENCE_SPM)
        };
        atomic_store_f64(&self.human_cadence_bits, inferred_human);
    }

    /// Lock-free atomic update of instantaneous two-foot running cadence (spm) and speed (m/s).
    pub fn set_motion(&self, human_spm: f64, speed_ms: f64) {
        let ratio = atomic_load_f64(&self.shake_ratio_bits).max(0.2);
        let clean_speed = if speed_ms.is_finite() && speed_ms > 0.0 {
            speed_ms.clamp(0.0, 5.5)
        } else {
            0.0
        };
        let clean_human = if human_spm.is_finite() && human_spm > 1.0 {
            human_spm.clamp(MIN_HUMAN_CADENCE_SPM, MAX_HUMAN_CADENCE_SPM)
        } else {
            0.0
        };
        atomic_store_f64(&self.speed_ms_bits, clean_speed);
        atomic_store_f64(&self.human_cadence_bits, clean_human);
        if clean_human > 0.0 {
            atomic_store_f64(&self.cadence_spm_bits, clamp_cadence(clean_human * ratio));
        }
    }

    pub fn set_shake_ratio(&self, ratio: f64) {
        if ratio.is_finite() {
            atomic_store_f64(&self.shake_ratio_bits, ratio.clamp(0.28, 0.85));
        }
    }

    pub fn cadence(&self) -> f64 {
        atomic_load_f64(&self.cadence_spm_bits)
    }

    pub fn steps(&self) -> u64 {
        self.steps_counter.load(Ordering::SeqCst)
    }

    pub fn is_active(&self) -> bool {
        self.active.load(Ordering::SeqCst) && !self.stop_flag.load(Ordering::SeqCst)
    }
}

impl Drop for StepFeeder {
    fn drop(&mut self) {
        self.stop();
    }
}

pub fn clamp_cadence(spm: f64) -> f64 {
    if !spm.is_finite() {
        return 80.0;
    }
    spm.clamp(MIN_CADENCE_SPM, MAX_CADENCE_SPM)
}

/// Convert two-foot human cadence (e.g. `170..185 spm`) into MuMu `shake` cycles/min (`~2 steps` per shake cycle).
#[inline]
pub fn spm_to_shake_rate(human_spm: f64) -> f64 {
    if !human_spm.is_finite() {
        return 78.0;
    }
    clamp_cadence(human_spm * SHAKE_PER_HUMAN_STEP_RATIO)
}

pub fn cadence_for_speed(speed_kmh: f64) -> f64 {
    spm_to_shake_rate(128.0 + speed_kmh * 5.0)
}
