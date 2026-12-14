//! Tauri IPC commands for route cruise, joystick, pace configuration, teleportation, and simulation.
//!
//! ## Non-Blocking IPC Contract
//! - `start_route_cruise` and `teleport_to_start` compute/clone targets under `Mutex<CoreState>`,
//!   release the lock, and execute `client.set_wgs84()` inside `tokio::task::spawn_blocking`.
//! - `emergency_stop` calls `emergency_stop_detached()` under lock and joins the old `StepFeeder`
//!   thread only after releasing `MutexGuard`, preventing deadlocks with the 33Hz gait feeder.

use super::background::ensure_connected_mumu_client;
use super::cmd_places::teleport_blocked_reason;
use super::dto::{PaceConfigDto, TickStateDto};
use super::state::AppState;
use std::sync::Arc;
use tauri::State;

/// Starts or resumes automated route cruising.
#[tauri::command]
pub async fn start_route_cruise(
    state: State<'_, AppState>,
    restart: Option<bool>,
) -> Result<TickStateDto, String> {
    let do_restart = restart.unwrap_or(false);
    let push_opt = {
        let mut core = state.lock().map_err(|_| "内部状态锁异常".to_string())?;
        let active_route = match core.route_doc.build_route(core.target_km, false) {
            Ok(r) => r,
            Err(err) => {
                core.push_log("warn", err);
                return Ok(core.tick_state_dto());
            }
        };
        core.cached_route = Some(active_route.clone());

        let snap_to_start = do_restart;
        let resume = !do_restart;
        let target_km = core.target_km;
        let start = core.engine.start_pos();

        core.sim.clear_mock_alert();
        if matches!(core.engine.hold_reason(), Some("face" | "pause" | "paused")) {
            core.engine.set_hold(None);
        }

        let push = core.engine.start_route_detached(
            active_route.clone(),
            Some(target_km),
            snap_to_start,
            resume,
        )?;

        if do_restart {
            core.sim
                .reset(Some(active_route), Some(start.lat), Some(start.lon));
            core.last_punched_cp_count = 0;
            core.ocr_cp_done = None;
            core.ocr_cp_total = None;
        } else {
            core.sim.set_route(Some(active_route), None, None, true);
        }

        if !core.sim.is_enabled() && !core.mumu_status.connected {
            core.push_log(
                "warn",
                "当前未连接 MuMu12，将以离线轨迹预览模式运行（不会向模拟器写入定位）",
            );
        }

        core.drain_engine_logs();
        core.save_checkpoint_now();
        push
    };

    if let Some((client, lat, lon)) = push_opt {
        let res = tokio::task::spawn_blocking(move || client.set_wgs84(lat, lon))
            .await
            .map_err(|e| format!("起跑推送定位任务异常: {e}"))?;
        if let Err(err) = res {
            if let Ok(mut core) = state.lock() {
                core.engine.stop_motion();
                core.push_log("error", format!("起跑注入模拟器起点定位失败：{err}"));
            }
            return Err(format!("起跑注入模拟器起点定位失败：{err}"));
        }
    }

    let mut core = state.lock().map_err(|_| "内部状态锁异常".to_string())?;
    Ok(core.tick_state_dto())
}

/// Clears saved run progress, trail, and simulation checkpoints.
#[tauri::command]
pub fn clear_run_checkpoint(state: State<'_, AppState>) -> Result<TickStateDto, String> {
    let mut core = state.lock().map_err(|_| "内部状态锁异常".to_string())?;
    core.engine.stop_motion();
    core.engine.clear_route_progress();
    core.engine.clear_trail();
    core.progress_store.clear();
    let start = core.engine.start_pos();
    let cached = core.cached_route.clone();
    core.sim.reset(cached, Some(start.lat), Some(start.lon));
    core.last_punched_cp_count = 0;
    core.ocr_cp_done = None;
    core.ocr_cp_total = None;
    core.push_log("info", "已清除运行断点与历史进度");
    Ok(core.tick_state_dto())
}

/// Immediately stops motion and saves the current checkpoint.
#[tauri::command]
pub fn emergency_stop(state: State<'_, AppState>) -> Result<TickStateDto, String> {
    let (dto, old_feeder) = {
        let mut core = state.lock().map_err(|_| "内部状态锁异常".to_string())?;
        let h = core.engine.emergency_stop_detached();
        core.drain_engine_logs();
        core.save_checkpoint_now();
        (core.tick_state_dto(), h)
    };
    if let Some(h) = old_feeder {
        let _ = h.join();
    }
    Ok(dto)
}

/// Sets manual joystick heading and normalized strength.
#[tauri::command]
pub fn set_joystick(
    state: State<'_, AppState>,
    bearing_deg: f64,
    strength: f64,
) -> Result<(), String> {
    let mut core = state.lock().map_err(|_| "内部状态锁异常".to_string())?;
    core.engine.set_joystick(Some(bearing_deg), strength);
    core.drain_engine_logs();
    Ok(())
}

/// Stops manual joystick motion.
#[tauri::command]
pub fn stop_joystick(state: State<'_, AppState>) -> Result<(), String> {
    let mut core = state.lock().map_err(|_| "内部状态锁异常".to_string())?;
    core.engine.set_joystick(None, 0.0);
    core.drain_engine_logs();
    Ok(())
}

/// Overrides the target running speed in meters per second.
#[tauri::command]
pub fn set_speed_override(
    state: State<'_, AppState>,
    speed_ms: f64,
) -> Result<TickStateDto, String> {
    let mut core = state.lock().map_err(|_| "内部状态锁异常".to_string())?;
    core.engine.set_speed_override(speed_ms);
    core.push_log(
        "info",
        format!("手动覆盖目标速度：{speed_ms:.2} m/s"),
    );
    Ok(core.tick_state_dto())
}

/// Updates and persists the variable pace profile configuration.
#[tauri::command]
pub fn update_pace_config(
    state: State<'_, AppState>,
    cfg: PaceConfigDto,
) -> Result<PaceConfigDto, String> {
    let mut core = state.lock().map_err(|_| "内部状态锁异常".to_string())?;
    let seed = core.engine.pace_profile().config().seed;
    let new_cfg = cfg.into_pace_config(seed);
    core.engine.update_pace_config(new_cfg.clone());
    core.engine.clear_speed_override();
    core.ui_prefs.pace_config = new_cfg.clone();
    let _ = core.ui_prefs.save();
    Ok(PaceConfigDto::from(&new_cfg))
}

/// Updates natural sway and joystick hold flags.
#[tauri::command]
pub fn set_motion_flags(
    state: State<'_, AppState>,
    natural_sway: bool,
    hold_joystick: bool,
) -> Result<(), String> {
    let mut core = state.lock().map_err(|_| "内部状态锁异常".to_string())?;
    core.engine.set_natural_sway(natural_sway);
    core.engine.set_hold_joystick(hold_joystick);
    Ok(())
}

/// Teleports the runner (and MuMu12 if connected) back to the configured start position.
#[tauri::command]
pub async fn teleport_to_start(state: State<'_, AppState>) -> Result<TickStateDto, String> {
    let (start, sim_enabled) = {
        let core = state.lock().map_err(|_| "内部状态锁异常".to_string())?;
        if let Some(reason) = teleport_blocked_reason(core.engine.is_running()) {
            return Err(reason.to_string());
        }
        (core.engine.start_pos(), core.sim.is_enabled())
    };

    let state_clone = Arc::clone(&*state);
    let injected = if !sim_enabled {
        tokio::task::spawn_blocking(move || -> Result<bool, String> {
            match ensure_connected_mumu_client(&state_clone) {
                Ok(client) => {
                    client.set_wgs84(start.lat, start.lon)?;
                    Ok(true)
                }
                Err(_) => Ok(false),
            }
        })
        .await
        .map_err(|e| format!("传送起点任务异常: {e}"))?
    } else {
        Ok(false)
    };

    let mut core = state.lock().map_err(|_| "内部状态锁异常".to_string())?;
    match injected {
        Err(err) => {
            core.push_log("error", format!("传送至起跑点失败：{err}"));
            return Err(format!("传送至起跑点失败：{err}"));
        }
        Ok(pushed_to_mumu) => {
            let should_reset_trail = !core.engine.has_resumable_progress();
            core.engine
                .set_position(start.lat, start.lon, false, should_reset_trail)?;
            if pushed_to_mumu {
                core.push_log(
                    "success",
                    format!("已将 MuMu12 定位传送至起跑点 ({:.6}, {:.6})", start.lat, start.lon),
                );
            } else if sim_enabled {
                core.push_log(
                    "info",
                    format!("仿真模式：已将虚拟跑者复位至起跑点 ({:.6}, {:.6})", start.lat, start.lon),
                );
            } else {
                core.push_log(
                    "warn",
                    format!(
                        "未检测到运行中的 MuMu12，仅在本地地图定位至起跑点 ({:.6}, {:.6})",
                        start.lat, start.lon
                    ),
                );
            }
        }
    }
    Ok(core.tick_state_dto())
}

/// Clears the recorded breadcrumb trail.
#[tauri::command]
pub fn clear_trail(state: State<'_, AppState>) -> Result<TickStateDto, String> {
    let mut core = state.lock().map_err(|_| "内部状态锁异常".to_string())?;
    core.engine.clear_trail();
    Ok(core.tick_state_dto())
}

/// Enables or disables offline simulation mode.
#[tauri::command]
pub fn toggle_sim_mode(state: State<'_, AppState>, enabled: bool) -> Result<TickStateDto, String> {
    let mut core = state.lock().map_err(|_| "内部状态锁异常".to_string())?;
    core.sim.set_enabled(enabled);
    if !enabled && matches!(core.engine.hold_reason(), Some("face" | "pause" | "paused")) {
        core.engine.set_hold(None);
    }
    core.push_log(
        "info",
        if enabled {
            "已开启无 MuMu 仿真演练模式（保留进度与打卡状态）"
        } else {
            "已退出仿真演练模式"
        },
    );
    Ok(core.tick_state_dto())
}

/// Sets the simulation speed multiplier.
#[tauri::command]
pub fn set_sim_speed(state: State<'_, AppState>, multiplier: f64) -> Result<TickStateDto, String> {
    let mut core = state.lock().map_err(|_| "内部状态锁异常".to_string())?;
    let actual = core.sim.set_speed_multiplier(multiplier);
    core.push_log("info", format!("仿真倍速已切换为 {actual:.0}x"));
    Ok(core.tick_state_dto())
}

/// Triggers a simulated face-verification hold alert.
#[tauri::command]
pub fn sim_trigger_face_verify(state: State<'_, AppState>) -> Result<TickStateDto, String> {
    let mut core = state.lock().map_err(|_| "内部状态锁异常".to_string())?;
    core.sim.trigger_face_verify();
    core.engine.set_hold(Some("face".to_string()));
    core.save_checkpoint_now();
    core.push_log(
        "error",
        "仿真告警：检测到「人脸验证」弹窗，已自动停表并保留断点",
    );
    Ok(core.tick_state_dto())
}

/// Triggers a simulated app-pause hold alert.
#[tauri::command]
pub fn sim_trigger_app_pause(state: State<'_, AppState>) -> Result<TickStateDto, String> {
    let mut core = state.lock().map_err(|_| "内部状态锁异常".to_string())?;
    core.sim.trigger_app_pause();
    core.engine.set_hold(Some("pause".to_string()));
    core.save_checkpoint_now();
    core.push_log(
        "warn",
        "仿真告警：App 进入暂停确认状态，已暂停步频脉冲",
    );
    Ok(core.tick_state_dto())
}

/// Clears any active simulated alert and releases the hold.
#[tauri::command]
pub fn sim_clear_alert(state: State<'_, AppState>) -> Result<TickStateDto, String> {
    let mut core = state.lock().map_err(|_| "内部状态锁异常".to_string())?;
    core.sim.clear_mock_alert();
    if matches!(core.engine.hold_reason(), Some("face" | "pause" | "paused")) {
        core.engine.set_hold(None);
    }
    core.push_log("success", "已清除仿真告警，可直接点击「继续沿路巡航」");
    Ok(core.tick_state_dto())
}

/// Resets the simulation driver and clears checkpoints.
#[tauri::command]
pub fn sim_reset(state: State<'_, AppState>) -> Result<TickStateDto, String> {
    let mut core = state.lock().map_err(|_| "内部状态锁异常".to_string())?;
    core.engine.stop_motion();
    core.engine.set_hold(None);
    core.engine.clear_route_progress();
    core.engine.clear_trail();
    let start = core.engine.start_pos();
    let _ = core.engine.set_position(start.lat, start.lon, false, true);
    let cached = core.cached_route.clone();
    core.sim.reset(cached, Some(start.lat), Some(start.lon));
    core.last_punched_cp_count = 0;
    core.ocr_cp_done = None;
    core.ocr_cp_total = None;
    core.progress_store.clear();
    core.push_log("info", "仿真演练已重置");
    Ok(core.tick_state_dto())
}
