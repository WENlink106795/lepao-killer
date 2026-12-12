//! MuMu Player 12 / ADB device discovery, screenshot capture, input injection, and mock GPS bridge.
//!
//! ## Protocol & Coordinate Invariants
//! - **Gateway First (`<5ms`)**: Control calls prefer pure-sync `TcpStream` to
//!   `127.0.0.1:<gateway_port>/player/window` (discovered from `vm_config.json`, fallback `24576`)
//!   to bypass Tokio runtime overhead and host HTTP proxies.
//! - **Coordinate Boundary**: Internal engine/route state is strictly `WGS-84`; MuMu's `location`
//!   gateway expects `BD-09` (`WGS-84 -> GCJ-02 -> BD-09`), whereas Android `dumpsys location`
//!   reports raw `WGS-84` (mixing them shifts coordinates by ~500-800m).
//! - **Never Use `MuMuManager simulation`**: `simulation` silently returns `{}` with `exit=0`;
//!   all gateway and `MuMuManager` calls must validate JSON `errcode == 0`.
//! - **Targeted ADB Only**: Every `adb` invocation must pass `-s 127.0.0.1:<port>`; bare
//!   `adb disconnect` is forbidden so host USB tethering (`rndis`) is never dropped.

mod adb;
mod coords;
mod discovery;
mod feeder;
mod gateway;

#[cfg(test)]
mod tests;

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub use adb::{parse_gps_location_from_dumpsys, MumuClient};
pub use coords::{gcj02_to_bd09, meters_per_degree, wgs84_to_bd09, wgs84_to_gcj02};
pub use discovery::{
    candidate_mumu_roots, discover_gateway_port, discover_mumu, find_adb,
    parse_gateway_port_from_vm_config, parse_mumu_instances_json, select_preferred_instance,
};
pub use feeder::{cadence_for_speed, clamp_cadence, spm_to_shake_rate, StepFeeder};

/// Default MuMu12 local HTTP gateway port (`24576`).
pub const DEFAULT_GATEWAY_PORT: u16 = 24576;
/// Minimum allowed MuMu `shake` cadence in cycles/min.
pub const MIN_CADENCE_SPM: f64 = 45.0;
/// Maximum allowed MuMu `shake` cadence in cycles/min.
pub const MAX_CADENCE_SPM: f64 = 84.0;
/// Default ratio mapping two-foot human cadence to MuMu `shake` cycles.
pub const SHAKE_PER_HUMAN_STEP_RATIO: f64 = 0.45;
/// Minimum interval (seconds) between consecutive `shake` impulses.
pub const MIN_SHAKE_INTERVAL_S: f64 = 0.70;
/// Default fallback starting latitude (Beijing).
pub const DEFAULT_START_LAT: f64 = 39.904200;

/// Metadata for a single MuMu emulator instance reported by `MuMuManager.exe info`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MumuInstanceInfo {
    pub index: u32,
    pub name: String,
    pub android_version: String,
    pub is_process_started: bool,
    pub is_android_started: bool,
    pub adb_host_ip: String,
    pub adb_port: u16,
}

/// Aggregated MuMu installation, ADB binary, VM instance, and gateway port discovery result.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MumuDiscovery {
    pub manager: Option<PathBuf>,
    pub adb: Option<PathBuf>,
    pub vm_index: u32,
    pub gateway_port: u16,
    pub instances: Vec<MumuInstanceInfo>,
    pub selected: Option<MumuInstanceInfo>,
}

/// Spawns a `Command` with `CREATE_NO_WINDOW` on Windows so background CLI calls never flash a console.
pub(crate) fn hidden_command(program: &Path) -> Command {
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

pub(crate) fn decode_output(output: &Output) -> (String, String) {
    (
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}
