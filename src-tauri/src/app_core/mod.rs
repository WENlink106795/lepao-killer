//! Application core: DTOs, shared `CoreState`, background threads, and Tauri IPC commands.

pub mod background;
pub mod cmd_motion;
pub mod cmd_mumu;
pub mod cmd_network;
pub mod cmd_offline;
pub mod cmd_places;
pub mod cmd_route;
pub mod dto;
pub mod ip_geo;
pub mod state;

#[cfg(test)]
mod app_tests;

pub use dto::*;
pub use state::{AppState, CoreState, MumuStatusState, MAX_LOG_LINES};
