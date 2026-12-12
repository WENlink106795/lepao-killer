//! MuMuClient: ADB connection/shell/screencap, GPS mock injection, shake, and 3-axis gravity bridge.

use super::coords::{meters_per_degree, wgs84_to_bd09, wgs84_to_gcj02};
use super::discovery::{discover_mumu, parse_mumu_instances_json};
use super::gateway::{
    check_gateway_json_errcode, post_gateway_window_at, post_gateway_window_at_with_timeout,
};
use super::{decode_output, hidden_command, MumuDiscovery, DEFAULT_GATEWAY_PORT};
use crate::gait_waveform::accel_to_mumu_gravity_deg;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Output;
use std::thread;
use std::time::Duration;

/// Stateful handle to a MuMu12 VM instance for ADB, HTTP gateway, GPS, and sensor injection.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MumuClient {
    pub vm_index: u32,
    pub gateway_port: u16,
    pub manager_path: Option<PathBuf>,
    pub adb_path: Option<PathBuf>,
    pub serial: String,
    pub mumu_coord: String,
    pub offset_north_m: f64,
    pub offset_east_m: f64,
}

impl MumuClient {
    /// Builds a `MumuClient` from a `MumuDiscovery` result, defaulting to `bd09` coordinates.
    pub fn from_discovery(disc: &MumuDiscovery) -> Self {
        let serial = disc
            .selected
            .as_ref()
            .filter(|s| s.adb_port > 0)
            .map(|s| format!("{}:{}", s.adb_host_ip, s.adb_port))
            .unwrap_or_else(|| format!("127.0.0.1:{}", 16384 + disc.vm_index * 32));
        Self {
            vm_index: disc.vm_index,
            gateway_port: if disc.gateway_port > 0 {
                disc.gateway_port
            } else {
                DEFAULT_GATEWAY_PORT
            },
            manager_path: disc.manager.clone(),
            adb_path: disc.adb.clone(),
            serial,
            mumu_coord: "bd09".to_string(),
            offset_north_m: 0.0,
            offset_east_m: 0.0,
        }
    }

    /// Discovers MuMu12 (preferring Android 12) and returns a ready `MumuClient`.
    pub fn discover_default() -> Self {
        let disc = discover_mumu("12");
        Self::from_discovery(&disc)
    }

    /// Validates and sets the emulator coordinate system (`bd09`, `gcj02`, or `wgs84`).
    pub fn with_coord(mut self, coord: &str) -> Result<Self, String> {
        let normalized = coord.trim().to_ascii_lowercase();
        if !matches!(normalized.as_str(), "bd09" | "gcj02" | "wgs84") {
            return Err(format!("不支持的模拟器坐标系：{coord}（可选 bd09 / gcj02 / wgs84）"));
        }
        self.mumu_coord = normalized;
        Ok(self)
    }

    /// Configures fine-grained north/east meter offsets applied before coordinate transformation.
    pub fn set_offset_meters(&mut self, north_m: f64, east_m: f64) {
        self.offset_north_m = north_m;
        self.offset_east_m = east_m;
    }

    /// Converts WGS-84 input (applying north/east meter offsets first) to the configured MuMu coordinate system.
    /// Returns `(lat_out, lon_out)`.
    pub fn convert_wgs84_for_mumu(&self, lat: f64, lon: f64) -> Result<(f64, f64), String> {
        let (mlat, mlon) = meters_per_degree(lat);
        let adj_lat = lat + self.offset_north_m / mlat;
        let adj_lon = lon + self.offset_east_m / mlon;
        match self.mumu_coord.as_str() {
            "bd09" => {
                let (out_lon, out_lat) = wgs84_to_bd09(adj_lon, adj_lat);
                Ok((out_lat, out_lon))
            }
            "gcj02" => {
                let (out_lon, out_lat) = wgs84_to_gcj02(adj_lon, adj_lat);
                Ok((out_lat, out_lon))
            }
            "wgs84" => Ok((adj_lat, adj_lon)),
            other => Err(format!("不支持的模拟器坐标系：{other}")),
        }
    }

    fn require_manager(&self) -> Result<&Path, String> {
        self.manager_path
            .as_deref()
            .filter(|p| p.is_file())
            .ok_or_else(|| "未找到 MuMuManager.exe，请确认已安装 MuMu 模拟器".to_string())
    }

    fn require_adb(&self) -> Result<&Path, String> {
        self.adb_path
            .as_deref()
            .filter(|p| p.is_file())
            .ok_or_else(|| "未找到 adb.exe".to_string())
    }

    fn run_manager(&self, args: &[&str]) -> Result<String, String> {
        let mgr = self.require_manager()?;
        let output = hidden_command(mgr)
            .args(args)
            .output()
            .map_err(|e| format!("执行 MuMuManager 失败: {e}"))?;
        let (stdout, stderr) = decode_output(&output);
        if !output.status.success() {
            let msg = format!("{stdout}{stderr}").trim().to_string();
            return Err(format!("MuMuManager 返回错误: {msg}"));
        }
        Ok(stdout)
    }

    fn resolve_target_serial(&self) -> Result<String, String> {
        let fallback = format!("127.0.0.1:{}", 16384 + self.vm_index * 32);
        let Some(ref mgr) = self.manager_path else { return Ok(fallback); };
        if !mgr.is_file() {
            return Ok(fallback);
        }
        let Ok(output) = hidden_command(mgr)
            .args(["info", "-v", &self.vm_index.to_string()])
            .output()
        else {
            return Ok(fallback);
        };
        let parsed = parse_mumu_instances_json(&decode_output(&output).0);
        if let Some(inst) = parsed.into_iter().find(|i| i.index == self.vm_index) {
            if inst.adb_port == 0 {
                return Err(format!("MuMu 实例 #{} 尚未启动或未分配 ADB 端口", self.vm_index));
            }
            return Ok(format!("{}:{}", inst.adb_host_ip, inst.adb_port));
        }
        Ok(fallback)
    }

    /// Connects ADB to the target MuMu instance (recovering targeted `offline` serials) and enables GPS.
    ///
    /// Always targets `-s <serial>` and only runs `adb disconnect <serial>` when that exact
    /// serial is stuck `offline`; bare `adb disconnect` is forbidden to protect host USB `rndis`.
    pub fn connect_adb(&mut self) -> Result<String, String> {
        let adb = self.require_adb()?.to_path_buf();
        let target_serial = self.resolve_target_serial()?;

        let query_state = |serial: &str| -> Result<Option<String>, String> {
            let devs_out = hidden_command(&adb)
                .args(["devices"])
                .output()
                .map_err(|e| format!("执行 adb devices 失败: {e}"))?;
            for line in decode_output(&devs_out).0.lines() {
                let mut parts = line.split_whitespace();
                if let (Some(s), Some(st)) = (parts.next(), parts.next()) {
                    if s == serial {
                        return Ok(Some(st.to_string()));
                    }
                }
            }
            Ok(None)
        };

        // Only disconnect the exact target serial if it is currently stuck in `offline` state.
        if query_state(&target_serial)?.as_deref() == Some("offline") {
            let _disc = hidden_command(&adb).args(["disconnect", &target_serial]).output();
        }

        let conn_out = hidden_command(&adb)
            .args(["connect", &target_serial])
            .output()
            .map_err(|e| format!("执行 adb connect 失败: {e}"))?;
        let (conn_stdout, conn_stderr) = decode_output(&conn_out);
        if !conn_out.status.success() {
            return Err(format!(
                "adb connect {} 失败: {}",
                target_serial,
                format!("{conn_stdout}{conn_stderr}").trim()
            ));
        }

        let mut dev_state = query_state(&target_serial)?;
        if dev_state.as_deref() == Some("offline") {
            let _disc = hidden_command(&adb).args(["disconnect", &target_serial]).output();
            thread::sleep(Duration::from_millis(150));
            let _reconn = hidden_command(&adb).args(["connect", &target_serial]).output();
            dev_state = query_state(&target_serial)?;
        }

        if dev_state.as_deref() != Some("device") {
            return Err(format!("ADB 设备 {target_serial} 未就绪（offline 或未连接）"));
        }
        self.serial = target_serial.clone();
        let _gps = self.ensure_gps_enabled();
        Ok(target_serial)
    }

    /// Executes `adb -s <serial> shell <args...>` with automatic single reconnect on transient ADB errors.
    pub fn adb_shell(&self, args: &[&str]) -> Result<String, String> {
        let adb = self.require_adb()?;
        let run_once = || -> Result<Output, String> {
            hidden_command(adb)
                .arg("-s")
                .arg(&self.serial)
                .arg("shell")
                .args(args)
                .output()
                .map_err(|e| format!("执行 adb shell 失败: {e}"))
        };

        let mut out = run_once()?;
        let (mut stdout, mut stderr) = decode_output(&out);
        let combined_lower = format!("{stdout}{stderr}").to_ascii_lowercase();
        let needs_reconnect = !out.status.success()
            && !self.serial.trim().is_empty()
            && ["not found", "offline", "closed", "cannot connect"]
                .iter()
                .any(|kw| combined_lower.contains(kw));
        if needs_reconnect {
            if combined_lower.contains("offline") {
                let _disc = hidden_command(adb).args(["disconnect", &self.serial]).output();
            }
            let _conn = hidden_command(adb).args(["connect", &self.serial]).output();
            out = run_once()?;
            (stdout, stderr) = decode_output(&out);
        }

        if !out.status.success() {
            let err_msg = if stderr.trim().is_empty() { stdout.trim() } else { stderr.trim() };
            return Err(format!("模拟器 ADB 命令失败：{err_msg}"));
        }
        Ok(stdout.trim().to_string())
    }

    /// Captures a PNG screenshot via `adb exec-out screencap -p`.
    pub fn screencap_png(&self) -> Result<Vec<u8>, String> {
        let adb = self.require_adb()?;
        let run_cap = || -> Result<Output, String> {
            hidden_command(adb)
                .args(["-s", &self.serial, "exec-out", "screencap", "-p"])
                .output()
                .map_err(|e| format!("执行 adb screencap 失败: {e}"))
        };

        let mut out = run_cap()?;
        if !out.status.success() || out.stdout.len() < 8 {
            let _conn = hidden_command(adb).args(["connect", &self.serial]).output();
            out = run_cap()?;
        }
        if !out.status.success() || out.stdout.is_empty() {
            let (_, stderr) = decode_output(&out);
            return Err(format!("截图失败: {}", stderr.trim()));
        }
        Ok(out.stdout)
    }

    /// Posts an action to the MuMu HTTP gateway using the default 1200ms timeout.
    pub fn post_gateway_window(
        &self,
        action: &str,
        params: serde_json::Value,
    ) -> Result<serde_json::Value, String> {
        let port = if self.gateway_port > 0 { self.gateway_port } else { DEFAULT_GATEWAY_PORT };
        post_gateway_window_at(port, action, params)
    }

    /// Posts an action to the MuMu HTTP gateway using a fast 350ms timeout for real-time sensor streams.
    pub fn post_gateway_window_fast(
        &self,
        action: &str,
        params: serde_json::Value,
    ) -> Result<serde_json::Value, String> {
        let port = if self.gateway_port > 0 { self.gateway_port } else { DEFAULT_GATEWAY_PORT };
        post_gateway_window_at_with_timeout(port, action, params, Duration::from_millis(350))
    }

    /// Injects a 3-axis accelerometer sample `(ax, ay, az)` in `m/s²` over the loopback HTTP gateway.
    ///
    /// Protocol notes:
    /// - MuMu12 `/player/window` `action: "gravity"` requires JSON keys `{"x", "y", "z"}` in
    ///   degrees `[-90, 90]` (passing CLI-style `gyro_x/y/z` fails with `errcode=-100`).
    /// - Inside MuMu's virtual sensor HAL, `gravity` only rotates the constant-magnitude vector
    ///   (`|a| == 9.804 m/s²`), which alone does not cross Android hardware pedometer thresholds;
    ///   [`StepFeeder`](super::StepFeeder) therefore pairs it with `tool_click {"type":"shake"}`
    ///   magnitude impulses (`|a| ≈ 31-48 m/s²`).
    pub fn set_accelerometer(&self, ax: f64, ay: f64, az: f64) -> Result<(), String> {
        let (dx, dy, dz) = accel_to_mumu_gravity_deg(ax, ay, az);
        let rx = (dx * 1000.0).round() / 1000.0;
        let ry = (dy * 1000.0).round() / 1000.0;
        let rz = (dz * 1000.0).round() / 1000.0;
        self.post_gateway_window_fast(
            "gravity",
            serde_json::json!({ "x": rx, "y": ry, "z": rz }),
        )
        .map(|_| ())
    }

    /// Injects a WGS-84 location into MuMu via HTTP gateway, falling back to `MuMuManager.exe`.
    ///
    /// Converts input `WGS-84` to the configured emulator CRS (default `BD-09`) before sending;
    /// never uses `MuMuManager simulation` (which silently no-ops with `{}` and `exit=0`).
    pub fn set_wgs84(&self, lat: f64, lon: f64) -> Result<(), String> {
        let (out_lat, out_lon) = self.convert_wgs84_for_mumu(lat, lon)?;
        let gw_res = self.post_gateway_window(
            "location",
            serde_json::json!({
                "address": "",
                "latitude": out_lat,
                "longitude": out_lon,
            }),
        );
        if gw_res.is_ok() {
            return Ok(());
        }

        let idx_str = self.vm_index.to_string();
        let lon_str = format!("{out_lon:.7}");
        let lat_str = format!("{out_lat:.7}");
        let mgr_res = self
            .run_manager(&[
                "control", "-v", &idx_str, "tool", "location",
                "--longitude", &lon_str, "--latitude", &lat_str,
            ])
            .and_then(|stdout| check_gateway_json_errcode(&stdout, "MuMuManager location").map(|_| ()));

        match (gw_res, mgr_res) {
            (_, Ok(())) | (Ok(_), Err(_)) => Ok(()),
            (Err(gw_err), Err(mgr_err)) => {
                Err(format!("注入定位失败（HTTP 网关: {gw_err}；命令行回退: {mgr_err}）"))
            }
        }
    }

    /// Triggers a MuMu shake impulse via HTTP gateway, falling back to `MuMuManager.exe`.
    pub fn shake(&self) -> Result<(), String> {
        let gw_res = self.post_gateway_window_fast("tool_click", serde_json::json!({ "type": "shake" }));
        if gw_res.is_ok() {
            return Ok(());
        }

        let idx_str = self.vm_index.to_string();
        let mgr_res = self
            .run_manager(&["control", "-v", &idx_str, "tool", "func", "--name", "shake"])
            .and_then(|stdout| check_gateway_json_errcode(&stdout, "MuMuManager shake").map(|_| ()));

        match (gw_res, mgr_res) {
            (_, Ok(())) | (Ok(_), Err(_)) => Ok(()),
            (Err(gw_err), Err(mgr_err)) => {
                Err(format!("触发摇晃失败（HTTP 网关: {gw_err}；命令行回退: {mgr_err}）"))
            }
        }
    }

    /// Checks whether Android location services are currently enabled on the emulator.
    pub fn location_enabled(&self) -> Result<bool, String> {
        if let Ok(ans) = self.adb_shell(&["cmd", "location", "is-location-enabled"]) {
            let lower = ans.trim().to_ascii_lowercase();
            if lower == "true" {
                return Ok(true);
            }
            if lower == "false" {
                return Ok(false);
            }
        }
        let mode = self.adb_shell(&["settings", "get", "secure", "location_mode"])?;
        match mode.trim() {
            "0" => Ok(false),
            "1" | "2" | "3" => Ok(true),
            _ => Err("无法读取位置开关状态，请检查所选系统镜像的定位服务".to_string()),
        }
    }

    /// Ensures Android location services are turned on.
    pub fn ensure_gps_enabled(&self) -> Result<(), String> {
        let _cmd_res = self.adb_shell(&["cmd", "location", "set-location-enabled", "true"]);
        if self.location_enabled().ok() == Some(true) {
            return Ok(());
        }
        self.adb_shell(&["settings", "put", "secure", "location_mode", "3"])?;
        if self.location_enabled()? {
            Ok(())
        } else {
            Err("GPS 开关未成功开启，请检查模拟器的位置设置".to_string())
        }
    }

    /// Reads the current `gps provider` coordinates from `adb shell dumpsys location`.
    pub fn gps_status(&self) -> Result<Option<(f64, f64)>, String> {
        let dump = self.adb_shell(&["dumpsys", "location"])?;
        Ok(parse_gps_location_from_dumpsys(&dump))
    }
}

/// Extracts `(lat, lon)` exclusively from the `gps provider:` block in `dumpsys location`.
///
/// Android `dumpsys location` returns raw `WGS-84` coordinates; isolating `gps provider:`
/// prevents stale `passive provider:` or `network provider:` caches from leaking through.
pub fn parse_gps_location_from_dumpsys(dump: &str) -> Option<(f64, f64)> {
    let lines: Vec<&str> = dump.lines().collect();
    if let Some((start_idx, start_line)) = lines
        .iter()
        .enumerate()
        .find(|(_, l)| l.trim_start().eq_ignore_ascii_case("gps provider:"))
    {
        let indent = start_line.len() - start_line.trim_start().len();
        let mut end_idx = lines.len();
        for (i, line) in lines.iter().enumerate().skip(start_idx + 1) {
            let trimmed = line.trim_start();
            if !trimmed.is_empty() && (line.len() - trimmed.len()) <= indent {
                end_idx = i;
                break;
            }
        }
        return extract_location_gps(&lines[start_idx + 1..end_idx].join("\n"));
    }

    let has_other_provider = lines.iter().any(|l| {
        let t = l.trim_start().to_ascii_lowercase();
        t.ends_with("provider:") && !t.starts_with("gps")
    });
    if has_other_provider {
        return None;
    }
    extract_location_gps(dump)
}

fn extract_location_gps(text: &str) -> Option<(f64, f64)> {
    for line in text.lines() {
        let lower = line.to_ascii_lowercase();
        let Some(pos) = lower.find("location[gps") else { continue; };
        let rest = line[pos + "location[gps".len()..].trim_start();
        let mut parts = rest.split(|c: char| c == ',' || c == ' ' || c == ']');
        let lat_s = parts.find(|s| !s.is_empty())?;
        let lon_s = parts.find(|s| !s.is_empty())?;
        if let (Ok(lat), Ok(lon)) = (lat_s.parse::<f64>(), lon_s.parse::<f64>()) {
            if lat.is_finite() && lon.is_finite() {
                return Some((lat, lon));
            }
        }
    }
    None
}
