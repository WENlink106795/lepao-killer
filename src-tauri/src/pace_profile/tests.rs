//! Unit tests for the 4-layer human randomized pace engine.

use super::*;

#[test]
fn test_hard_safety_bounds_and_deterministic_seed() {
    let cfg = PaceConfig {
        enabled: true,
        min_pace_min: 2.0,
        max_pace_min: 12.0,
        style: PaceStyle::Wave,
        corner_slowdown: true,
        jitter_ratio: 0.06,
        seed: Some(12345),
    };
    let mut p1 = HumanPaceProfile::new(cfg.clone(), 2000.0);
    let mut p2 = HumanPaceProfile::new(cfg, 2000.0);

    for i in 0..100 {
        let d = i as f64 * 8.0;
        let s1 = p1.sample(0.5, d, 2000.0, 5.0);
        let s2 = p2.sample(0.5, d, 2000.0, 5.0);
        assert!((s1.speed_ms - s2.speed_ms).abs() < 1e-12);
        assert!(
            s1.pace_s_per_km >= PACE_HARD_MIN_S - 1e-6
                && s1.pace_s_per_km <= PACE_HARD_MAX_S + 1e-6,
            "pace={}",
            s1.pace_s_per_km
        );
    }

    let slow_cfg = PaceConfig {
        enabled: true,
        min_pace_min: 9.8,
        max_pace_min: 10.5,
        style: PaceStyle::Steady,
        corner_slowdown: false,
        jitter_ratio: 0.0,
        seed: Some(7),
    };
    let mut slow_p = HumanPaceProfile::new(slow_cfg, 2000.0);
    let mut saw_slow = false;
    for i in 0..40 {
        let s = slow_p.sample(0.5, i as f64 * 20.0, 2000.0, 0.0);
        assert!(s.pace_s_per_km <= 630.0 + 1e-6);
        if s.pace_s_per_km > 540.0 {
            saw_slow = true;
        }
    }
    assert!(saw_slow, "expected pace > 540s when configured near 10'30\"/km");
}

#[test]
fn test_steady_phases_and_slew_rate_limiter() {
    let cfg = PaceConfig {
        seed: Some(77),
        ..PaceConfig::default()
    };
    let mut profile = HumanPaceProfile::new(cfg, 2000.0);
    let s_warm = profile.sample(0.5, 50.0, 2000.0, 0.0);
    assert_eq!(s_warm.phase_label, "热身启动");

    let mut prev_speed = s_warm.speed_ms;
    for step in 1..120 {
        let d = 50.0 + step as f64 * 12.0;
        let s = profile.sample(0.5, d, 2000.0, 0.0);
        let accel = (s.speed_ms - prev_speed).abs() / 0.5;
        assert!(accel <= MAX_ACCEL_SLEW_MS2 + 1e-6, "accel={accel}");
        prev_speed = s.speed_ms;
    }

    let s_finish = profile.sample(0.5, 1900.0, 2000.0, 0.0);
    assert_eq!(s_finish.phase_label, "末段提速");
}

#[test]
fn test_sharp_corner_slowdown_and_exit_recovery() {
    let cfg = PaceConfig {
        seed: Some(99),
        corner_slowdown: true,
        ..PaceConfig::default()
    };
    let mut profile = HumanPaceProfile::new(cfg, 2000.0);
    let mut cruise_speed = 0.0;
    for _ in 0..20 {
        cruise_speed = profile.sample(0.5, 600.0, 2000.0, 0.0).speed_ms;
    }
    let mut corner_sample = profile.sample(0.5, 620.0, 2000.0, 110.0);
    for _ in 0..6 {
        corner_sample = profile.sample(0.5, 630.0, 2000.0, 110.0);
    }
    assert!(corner_sample.corner_factor <= 0.94);
    assert_eq!(corner_sample.phase_label, "急弯减速");
    assert!(corner_sample.speed_ms < cruise_speed);

    for _ in 0..16 {
        corner_sample = profile.sample(0.5, 700.0, 2000.0, 0.0);
    }
    assert!(corner_sample.corner_factor > 0.97);
}

#[test]
fn test_manual_override_rolling_history_and_state_persistence() {
    let cfg = PaceConfig {
        seed: Some(555),
        ..PaceConfig::default()
    };
    let mut profile = HumanPaceProfile::new(cfg, 2000.0);
    for i in 0..150 {
        let _sample = profile.sample(0.5, 500.0 + i as f64 * 1.5, 2000.0, 0.0);
    }
    let hist = profile.history();
    assert!(!hist.is_empty());
    assert!(hist.last().unwrap().t_s - hist.first().unwrap().t_s <= 60.5);

    profile.apply_manual_speed_override(3.6);
    let s_manual = profile.sample(0.5, 900.0, 2000.0, 0.0);
    assert_eq!(s_manual.phase_label, "手动接管");
    assert!((s_manual.session_base_pace_s - (1000.0 / 3.6)).abs() < 1e-6);

    let exported = profile.export_state();
    let json = serde_json::to_string(&exported).unwrap();
    let restored_state: PaceProfileState = serde_json::from_str(&json).unwrap();
    let mut restored = HumanPaceProfile::restore_state(restored_state);

    let next_orig = profile.sample(0.5, 905.0, 2000.0, 0.0);
    let next_restored = restored.sample(0.5, 905.0, 2000.0, 0.0);
    assert!((next_orig.speed_ms - next_restored.speed_ms).abs() < 1e-12);
}

#[test]
fn test_fade_style_and_disabled_constant_pace() {
    let mut fade = HumanPaceProfile::new(
        PaceConfig {
            style: PaceStyle::Fade,
            seed: Some(33),
            ..PaceConfig::default()
        },
        2000.0,
    );
    let early = fade.sample(0.5, 100.0, 2000.0, 0.0);
    let late = fade.sample(0.5, 1600.0, 2000.0, 0.0);
    assert_eq!(early.phase_label, "巡航波段");
    assert_eq!(late.phase_label, "稳态渐慢");

    let mut fixed = HumanPaceProfile::new(
        PaceConfig {
            enabled: false,
            seed: Some(33),
            ..PaceConfig::default()
        },
        2000.0,
    );
    let s = fixed.sample(0.5, 500.0, 2000.0, 0.0);
    assert_eq!(s.phase_label, "恒定配速");
}
