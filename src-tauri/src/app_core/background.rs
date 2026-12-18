//! Background MuMu12 discovery, 160ms motion ticker, auto-reconnect, and WinRT OCR guard.
//!
//! ## Decoupled Threading & Non-Blocking Lock Discipline
//! - **160ms ticker thread**: Computes `engine.step_detached()` under `Mutex<CoreState>`, drops
//!   the lock, and pushes `client.set_wgs84()` over TCP/ADB outside the lock so UI `get_tick_state`
//!   calls never stall on emulator I/O.
//! - **Auto-reconnect (4s) & WinRT OCR guard (2.5s)**: Separated onto dedicated threads so ADB
//!   probing and screenshot OCR never block the 160ms motion cadence; `attach_client_detached()`
//!   hands back the previous `StepFeeder` `JoinHandle` to be joined after dropping `MutexGuard`.

use super::state::{
    AppState, MumuStatusState, CHECKPOINT_SAVE_INTERVAL_SECS, TICK_INTERVAL_MS,
};
use crate::campus;
use crate::geo::LatLon;
use crate::mumu::{discover_mumu, MumuClient};
use crate::ocr;
use crate::provisioner::EXPECTED_APK_PACKAGE;
use std::sync::Arc;
use std::time::{Duration, Instant};

fn build_offline_status(
    vm_index: u32,
    gateway_port: u16,
    instance_name: String,
    android_version: String,
    serial: String,
    adb_path: Option<std::path::PathBuf>,
    manager_path: Option<std::path::PathBuf>,
    message: String,
) -> MumuStatusState {
    MumuStatusState {
        connected: false,
        offline_mode: true,
        vm_index,
        gateway_port,
        instance_name,
        android_version,
        app_version: String::new(),
        serial,
        adb_path,
        manager_path,
        message,
    }
}

/// Discovers a running MuMu12 instance and connects over ADB + location gateway.
pub(crate) fn discover_and_connect_mumu() -> (MumuStatusState, Option<MumuClient>, String) {
    let disc = discover_mumu(campus::REQUIRED_ANDROID_VERSION);
    let mut client = MumuClient::from_discovery(&disc);

    let instance_name = disc
        .selected
        .as_ref()
        .map(|s| s.name.clone())
        .unwrap_or_else(|| format!("MuMu12 #{}", disc.vm_index));
    let mut android_version = disc
        .selected
        .as_ref()
        .map(|s| s.android_version.clone())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "12".to_string());

    if disc.manager.is_none() || disc.adb.is_none() {
        let status = build_offline_status(
            disc.vm_index,
            disc.gateway_port,
            instance_name,
            android_version,
            client.serial.clone(),
            disc.adb.clone(),
            disc.manager.clone(),
            "未检测到 MuMu12 安装目录 · 可启用仿真模式或一键配 MuMu12".to_string(),
        );
        return (status, None, "未检测到 MuMu12（进入离线待命）".to_string());
    }

    match client.connect_adb() {
        Ok(serial) => {
            if let Ok(boot) = client.adb_shell(&["getprop", "sys.boot_completed"]) {
                let b = boot.trim();
                if !b.is_empty() && b != "1" {
                    let status = build_offline_status(
                        client.vm_index,
                        client.gateway_port,
                        instance_name,
                        android_version,
                        serial,
                        client.adb_path.clone(),
                        client.manager_path.clone(),
                        "MuMu12 正在开机启动，等待 Android 系统就绪…".to_string(),
                    );
                    return (
                        status,
                        None,
                        "MuMu12 正在开机启动，等待系统就绪后自动连接".to_string(),
                    );
                }
            }

            if let Ok(rel) = client.adb_shell(&["getprop", "ro.build.version.release"]) {
                if !rel.trim().is_empty() {
                    android_version = rel.trim().to_string();
                }
            }
            let app_version = client
                .adb_shell(&["dumpsys", "package", EXPECTED_APK_PACKAGE])
                .ok()
                .and_then(|dump| {
                    dump.split_whitespace()
                        .find_map(|tok| tok.strip_prefix("versionName=").map(str::to_string))
                })
                .unwrap_or_default();

            let msg = format!(
                "已连接 {instance_name} (Android {android_version} · {serial} · 网关:{})",
                client.gateway_port
            );
            let status = MumuStatusState {
                connected: true,
                offline_mode: false,
                vm_index: client.vm_index,
                gateway_port: client.gateway_port,
                instance_name,
                android_version,
                app_version,
                serial,
                adb_path: client.adb_path.clone(),
                manager_path: client.manager_path.clone(),
                message: msg.clone(),
            };
            (status, Some(client), msg)
        }
        Err(err) => {
            let status = build_offline_status(
                disc.vm_index,
                disc.gateway_port,
                instance_name,
                android_version,
                client.serial.clone(),
                disc.adb.clone(),
                disc.manager.clone(),
                format!("MuMu12 未连接：{err}"),
            );
            (status, None, format!("MuMu12 重连失败：{err}"))
        }
    }
}

/// Ensures an active `MumuClient` without holding `AppState` across `discover_and_connect_mumu()`.
pub(crate) fn ensure_connected_mumu_client(state: &AppState) -> Result<MumuClient, String> {
    if let Ok(core) = state.lock() {
        if core.mumu_status.connected {
            if let Some(c) = core
                .engine
                .client()
                .cloned()
                .or_else(|| core.mumu_status.build_client())
            {
                return Ok(c);
            }
        }
    }

    let (status, client_opt, log_msg) = discover_and_connect_mumu();
    let old_feeder = if let Ok(mut core) = state.lock() {
        let ok = status.connected;
        core.mumu_status = status.clone();
        let h = if let Some(ref c) = client_opt {
            core.engine.attach_client_detached(Some(c.clone()))
        } else {
            None
        };
        if ok {
            core.push_log("success", log_msg);
        }
        h
    } else {
        None
    };
    if let Some(h) = old_feeder {
        let _ = h.join();
    }
    client_opt.ok_or_else(|| status.message)
}

/// Spawns the 160ms background motion ticker thread with lock-free GPS push.
pub(crate) fn spawn_ticker_thread(state: AppState) {
    std::thread::spawn(move || {
        let mut last_tick = Instant::now();
        loop {
            std::thread::sleep(Duration::from_millis(TICK_INTERVAL_MS));
            let now = Instant::now();
            let raw_dt = now.duration_since(last_tick).as_secs_f64().clamp(0.01, 1.0);
            last_tick = now;

            let push_opt = {
                let Ok(mut core) = state.lock() else {
                    continue;
                };

                let sim_enabled = core.sim.is_enabled();
                if sim_enabled {
                    if core.sim.is_face_verify() {
                        core.engine.set_hold(Some("face".to_string()));
                    } else if core.sim.is_paused() {
                        core.engine.set_hold(Some("pause".to_string()));
                    } else if matches!(core.engine.hold_reason(), Some("face" | "pause")) {
                        core.engine.set_hold(None);
                    }
                }

                let sim_mult = if sim_enabled {
                    core.sim.speed_multiplier()
                } else {
                    1.0
                };
                let (snap, push_opt) = core.engine.step_detached(raw_dt * sim_mult);

                if sim_enabled {
                    let sim_snap = core.sim.step(raw_dt, snap.lat, snap.lon, snap.speed_ms);
                    if sim_snap.cp_done > core.last_punched_cp_count {
                        core.last_punched_cp_count = sim_snap.cp_done;
                        core.push_log(
                            "success",
                            format!(
                                "虚拟打卡点已触发打卡 ({}/{})",
                                sim_snap.cp_done, sim_snap.cp_total
                            ),
                        );
                    }
                }

                core.drain_engine_logs();

                let is_moving = snap.mode == "route" || snap.mode == "joystick";
                if (is_moving
                    && core.last_checkpoint_save.elapsed()
                        >= Duration::from_secs(CHECKPOINT_SAVE_INTERVAL_SECS))
                    || (core.was_moving && !is_moving)
                {
                    core.save_checkpoint_now();
                }
                core.was_moving = is_moving;
                push_opt
            };

            if let Some((client, lat, lon)) = push_opt {
                let res = client.set_wgs84(lat, lon);
                if let Ok(mut core) = state.lock() {
                    let triggered_pause = core.engine.record_client_push_result(res);
                    if triggered_pause {
                        core.mumu_status.connected = false;
                        core.mumu_status.offline_mode = true;
                        core.mumu_status.message =
                            "MuMu12 定位通信连续失败，已自动暂停并等待重连…".to_string();
                    }
                    core.drain_engine_logs();
                }
            }
        }
    });
}

fn sync_initial_mumu_gps(state: &AppState, client: &MumuClient) {
    let Ok(Some((lat, lon))) = client.gps_status() else {
        return;
    };
    if !LatLon::new(lat, lon).is_valid() || (lat.abs() <= 1e-6 && lon.abs() <= 1e-6) {
        return;
    }
    let Ok(mut core) = state.lock() else {
        return;
    };
    if core.route_doc.waypoints.is_empty()
        && !core.engine.has_resumable_progress()
        && !core.engine.is_running()
    {
        core.engine.set_start(lat, lon);
        let _ = core.engine.set_position(lat, lon, false, true);
        let cached = core.cached_route.clone();
        core.sim.set_route(cached, Some(lat), Some(lon), false);
        core.push_log(
            "info",
            format!("已读取 MuMu12 当前定位并同步地图起点 ({lat:.6}, {lon:.6})"),
        );
    }
}

fn run_reconnect_cycle(state: &AppState, first_probe: bool) {
    let should_probe = state
        .lock()
        .map(|core| !core.mumu_status.connected && !core.sim.is_enabled())
        .unwrap_or(false);
    if !should_probe {
        return;
    }

    let (status, client_opt, log_msg) = discover_and_connect_mumu();
    let (sync_client, old_feeder) = if status.connected && client_opt.is_some() {
        let mut sync_target = None;
        let mut detached_h = None;
        if let Ok(mut core) = state.lock() {
            if !core.mumu_status.connected && !core.sim.is_enabled() {
                core.mumu_status = status;
                detached_h = core.engine.attach_client_detached(client_opt.clone());
                core.push_log("success", log_msg);
                if core.route_doc.waypoints.is_empty()
                    && !core.engine.has_resumable_progress()
                    && !core.engine.is_running()
                {
                    sync_target = client_opt;
                }
            }
        }
        (sync_target, detached_h)
    } else {
        if first_probe {
            if let Ok(mut core) = state.lock() {
                if !core.mumu_status.connected {
                    core.mumu_status = status;
                    core.push_log("info", log_msg);
                }
            }
        }
        (None, None)
    };

    if let Some(h) = old_feeder {
        let _ = h.join();
    }
    if let Some(client) = sync_client {
        sync_initial_mumu_gps(state, &client);
    }
}

fn run_ocr_guard_cycle(state: &AppState) {
    let (client_opt, miniapp_mode) = state
        .lock()
        .ok()
        .map(|core| {
            let active_or_held = core.engine.is_running()
                || matches!(core.engine.hold_reason(), Some("face" | "paused"));
            let c = if core.mumu_status.connected && !core.sim.is_enabled() && active_or_held {
                core.engine
                    .client()
                    .cloned()
                    .or_else(|| core.mumu_status.build_client())
            } else {
                None
            };
            (c, core.ui_prefs.is_wechat_miniapp())
        })
        .unwrap_or((None, false));

    let Some(client) = client_opt else {
        return;
    };
    let Ok(png) = client.screencap_png() else {
        return;
    };
    let screen_res = if miniapp_mode {
        ocr::analyze_screenshot_png_for_miniapp(&png)
    } else {
        ocr::analyze_screenshot_png(&png)
    };
    let Ok(screen) = screen_res else {
        return;
    };

    if let Ok(mut core) = state.lock() {
        if !core.mumu_status.connected || core.sim.is_enabled() {
            return;
        }
        if let Some(tot) = screen.cp_total {
            core.ocr_cp_total = Some(tot);
        }
        if let Some(done) = screen.cp_done {
            let increased = core.ocr_cp_done.map_or(done > 0, |prev| done > prev);
            core.ocr_cp_done = Some(done);
            if increased {
                let tot_s = core
                    .ocr_cp_total
                    .map_or("?".to_string(), |t| t.to_string());
                core.push_log("success", format!("✔ OCR 识别到打卡完成：{done}/{tot_s}"));
            }
        }

        if screen.face_verify {
            core.engine.set_hold(Some("face".to_string()));
            core.save_checkpoint_now();
        } else if screen.paused {
            core.engine.set_hold(Some("paused".to_string()));
            core.save_checkpoint_now();
        } else if matches!(core.engine.hold_reason(), Some("face" | "paused")) {
            core.engine.set_hold(None);
        }
        core.drain_engine_logs();
    }
}

/// Spawns background auto-reconnect (4s) and online WinRT OCR guard (2.5s) threads.
pub(crate) fn spawn_mumu_background_threads(state: AppState) {
    let reconnect_state = Arc::clone(&state);
    std::thread::Builder::new()
        .name("mumu-auto-reconnect".to_string())
        .spawn(move || {
            let mut first_probe = true;
            loop {
                run_reconnect_cycle(&reconnect_state, first_probe);
                first_probe = false;
                std::thread::sleep(Duration::from_secs(4));
            }
        })
        .ok();

    let ocr_state = Arc::clone(&state);
    std::thread::Builder::new()
        .name("mumu-ocr-guard".to_string())
        .spawn(move || loop {
            std::thread::sleep(Duration::from_millis(2500));
            run_ocr_guard_cycle(&ocr_state);
        })
        .ok();
}
