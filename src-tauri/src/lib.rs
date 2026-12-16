//! Lepao Killer Tauri v2 backend entry library.
//!
//! Exposes domain modules (`campus`, `engine`, `gait_waveform`, `mumu`, `ocr`, `provisioner`,
//! `road_snap`, `routes`, `sim`, `storage`, `tiles`) and wires the 53 Tauri v2 IPC commands from
//! `app_core` into `run()`.
//!
//! ## Core Architecture Invariants
//! - **Coordinate system**: All internal state, routes, and checkpoints use `WGS-84`; `GCJ-02`
//!   and `BD-09` conversions happen strictly at map-tile display and MuMu injection boundaries.
//! - **Non-blocking lock discipline**: `AppState` (`Arc<Mutex<CoreState>>`) is held only for
//!   microsecond-scale memory updates/cloning; all TCP/ADB, WinRT OCR, HTTP, and `JoinHandle::join()`
//!   work runs after dropping the `MutexGuard`.

pub mod app_core;
pub mod campus;
pub mod cli;
pub mod engine;
pub mod gait_waveform;
pub mod geo;
pub mod mumu;
pub mod net;
pub mod ocr;
pub mod pace_profile;
pub mod provisioner;
pub mod road_snap;
pub mod routes;
pub mod sim;
pub mod storage;
pub mod tiles;

pub use app_core::dto::*;
pub use app_core::state::{AppState, CoreState, MumuStatusState};

use app_core::background::{spawn_mumu_background_threads, spawn_ticker_thread};
use app_core::{cmd_motion, cmd_mumu, cmd_network, cmd_offline, cmd_places, cmd_route};
use std::sync::{Arc, Mutex};
use tauri::{Manager, WindowEvent};

/// Boots the Tauri desktop runtime, background ticker, auto-reconnect, and OCR guard.
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let shared_state: AppState = Arc::new(Mutex::new(CoreState::init_default()));

    // Spawn 160ms background ticker thread (lock-free network/process I/O)
    spawn_ticker_thread(Arc::clone(&shared_state));

    // Spawn background auto-reconnect (4s) + online WinRT OCR guard (2.5s) threads
    spawn_mumu_background_threads(Arc::clone(&shared_state));

    tauri::Builder::default()
        .manage(shared_state)
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { .. } = event {
                let state = window.state::<AppState>();
                if let Ok(mut core) = state.lock() {
                    core.engine.stop_motion();
                    core.save_checkpoint_now();
                };
            }
        })
        .invoke_handler(tauri::generate_handler![
            cmd_places::get_app_state,
            cmd_places::get_tick_state,
            cmd_places::search_place,
            cmd_places::set_start_position,
            cmd_places::add_favorite,
            cmd_places::update_favorite,
            cmd_places::remove_favorite,
            cmd_places::remove_campus_landmark,
            cmd_places::restore_campus_landmarks,
            cmd_places::import_campus_dialog,
            cmd_places::export_campus_dialog,
            cmd_places::read_mumu_gps,
            cmd_places::locate_user_gps,
            cmd_places::fetch_map_tile,
            cmd_places::retry_failed_tiles,
            cmd_places::clear_tile_cache,
            cmd_places::get_road_edges,
            cmd_places::refresh_viewport_roads,
            cmd_route::route_add_point,
            cmd_route::route_insert_point,
            cmd_route::route_move_point,
            cmd_route::route_remove_point,
            cmd_route::route_toggle_segment_snap,
            cmd_route::route_undo,
            cmd_route::route_redo,
            cmd_route::route_clear,
            cmd_route::route_set_options,
            cmd_route::route_snap_online,
            cmd_route::route_auto_snap,
            cmd_route::route_load_stadium6,
            cmd_route::route_save_preset,
            cmd_route::route_load_preset,
            cmd_route::route_delete_preset,
            cmd_route::route_import_dialog,
            cmd_route::route_export_dialog,
            cmd_motion::start_route_cruise,
            cmd_motion::clear_run_checkpoint,
            cmd_motion::emergency_stop,
            cmd_motion::set_joystick,
            cmd_motion::stop_joystick,
            cmd_motion::set_speed_override,
            cmd_motion::update_pace_config,
            cmd_motion::set_motion_flags,
            cmd_motion::teleport_to_start,
            cmd_motion::clear_trail,
            cmd_motion::toggle_sim_mode,
            cmd_motion::set_sim_speed,
            cmd_motion::sim_trigger_face_verify,
            cmd_motion::sim_trigger_app_pause,
            cmd_motion::sim_clear_alert,
            cmd_motion::sim_reset,
            cmd_mumu::reconnect_mumu,
            cmd_mumu::run_preflight_check,
            cmd_mumu::provision_mumu12,
            cmd_mumu::provision_lepao431,
            cmd_mumu::provision_social_app,
            cmd_mumu::apply_anti_update,
            cmd_places::save_ui_prefs,
            cmd_places::clear_logs,
            cmd_offline::offline_download_estimate,
            cmd_offline::offline_download_start,
            cmd_offline::offline_download_status,
            cmd_offline::offline_download_cancel,
            cmd_network::probe_network,
            provisioner::update_check::check_update,
            provisioner::update_check::download_update,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Lepao Killer Tauri application");
}
