//! Atomic JSON persistence for UI preferences (`UiPrefs`) and run checkpoints (`RunProgressStore`).

use crate::pace_profile::{PaceConfig, PaceProfileState};
use crate::sim::SimDriverState;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

pub(crate) static TMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn default_true() -> bool {
    true
}

fn default_run_target_mode() -> String {
    "lepao_app".to_string()
}

fn default_accent() -> String {
    "fog-blue".to_string()
}

fn default_mode() -> String {
    "dark".to_string()
}

fn default_tile_layer() -> String {
    "amap_dark".to_string()
}

fn default_version_one() -> u32 {
    1
}

#[inline]
pub(crate) fn round6(v: f64) -> f64 {
    (v * 1e6).round() / 1e6
}

pub(crate) fn now_unix_s() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

/// Resolve the default configuration directory (`LEPAO_CONFIG_DIR` or `~/.config/lepao-killer`).
pub fn default_config_dir() -> PathBuf {
    if let Ok(env_dir) = std::env::var("LEPAO_CONFIG_DIR") {
        let trimmed = env_dir.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    directories::BaseDirs::new()
        .map(|b| b.home_dir().join(".config").join("lepao-killer"))
        .unwrap_or_else(|| PathBuf::from(".config").join("lepao-killer"))
}

fn write_atomic_bytes(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent).map_err(|e| format!("创建配置目录失败: {e}"))?;
    }
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = path.with_extension(format!("tmp.{}.{}", std::process::id(), seq));
    if let Err(e) = fs::write(&tmp, bytes) {
        let _ignored = fs::remove_file(&tmp);
        return Err(format!("写入临时文件失败: {e}"));
    }
    if let Err(e) = fs::rename(&tmp, path) {
        let _ignored = fs::remove_file(&tmp);
        return Err(format!("原子替换文件失败: {e}"));
    }
    Ok(())
}

pub(crate) fn write_json_atomic<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    let text = serde_json::to_string_pretty(value)
        .map_err(|e| format!("序列化 JSON 失败: {e}"))?
        + "\n";
    write_atomic_bytes(path, text.as_bytes())
}

/// Persisted user interface and pace preferences (`console_ui.json`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct UiPrefs {
    #[serde(default = "default_accent")]
    pub accent: String,
    #[serde(default = "default_mode")]
    pub mode: String,
    #[serde(default = "default_tile_layer")]
    pub tile_layer: String,
    #[serde(default = "default_true")]
    pub show_road_overlay: bool,
    #[serde(default = "default_true")]
    pub follow_runner: bool,
    #[serde(default)]
    pub amap_key: String,
    #[serde(default)]
    pub pace_config: PaceConfig,
    #[serde(default)]
    pub campus_file: Option<String>,
    #[serde(default)]
    pub hidden_landmark_ids: Vec<String>,
    /// Running target mode: `"lepao_app"` (standalone Budao Lepao 4.3.1) or `"wechat_miniapp"`
    /// (school-customized WeChat Mini-Program hosted inside `com.tencent.mm`).
    #[serde(default = "default_run_target_mode")]
    pub run_target_mode: String,
}

impl Default for UiPrefs {
    fn default() -> Self {
        Self {
            accent: default_accent(),
            mode: default_mode(),
            tile_layer: default_tile_layer(),
            show_road_overlay: true,
            follow_runner: true,
            amap_key: String::new(),
            pace_config: PaceConfig::default(),
            campus_file: None,
            hidden_landmark_ids: Vec::new(),
            run_target_mode: default_run_target_mode(),
        }
    }
}

impl UiPrefs {
    /// Returns true when the user selected the school-custom WeChat Mini-Program mode.
    pub fn is_wechat_miniapp(&self) -> bool {
        self.run_target_mode.eq_ignore_ascii_case("wechat_miniapp")
    }
    /// Resolve the path to `console_ui.json`.
    pub fn resolve_path() -> PathBuf {
        if let Ok(env_path) = std::env::var("LEPAO_UI_CONFIG_PATH") {
            let trimmed = env_path.trim();
            if !trimmed.is_empty() {
                return PathBuf::from(trimmed);
            }
        }
        default_config_dir().join("console_ui.json")
    }

    /// Load `UiPrefs` from the default path (returning defaults if missing/corrupt).
    pub fn load() -> Self {
        Self::load_from(&Self::resolve_path())
    }

    /// Load `UiPrefs` from a specific path (returning defaults if missing/corrupt).
    pub fn load_from(path: &Path) -> Self {
        let Ok(raw) = fs::read_to_string(path) else {
            return Self::default();
        };
        serde_json::from_str::<Self>(raw.trim_start_matches('\u{feff}')).unwrap_or_default()
    }

    /// Persist `UiPrefs` atomically to the default path.
    pub fn save(&self) -> Result<PathBuf, String> {
        let path = Self::resolve_path();
        self.save_to(&path)?;
        Ok(path)
    }

    /// Persist `UiPrefs` atomically to `path`.
    pub fn save_to(&self, path: &Path) -> Result<(), String> {
        write_json_atomic(path, self)
    }
}

/// Serializable run checkpoint for cross-restart breakpoint resume.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunCheckpoint {
    #[serde(default = "default_version_one")]
    pub version: u32,
    #[serde(default)]
    pub route_sig: String,
    #[serde(default)]
    pub route_mode: String,
    #[serde(default)]
    pub route_dist_m: f64,
    #[serde(default)]
    pub route_run_m: f64,
    #[serde(default)]
    pub moved_m: f64,
    #[serde(default)]
    pub lat: Option<f64>,
    #[serde(default)]
    pub lon: Option<f64>,
    #[serde(default)]
    pub bearing: Option<f64>,
    #[serde(default)]
    pub target_km: Option<f64>,
    #[serde(default)]
    pub pace_state: Option<PaceProfileState>,
    #[serde(default)]
    pub sim_state: Option<SimDriverState>,
    #[serde(default)]
    pub updated_at: f64,
}

impl RunCheckpoint {
    /// Validate that distances are finite non-negative and coordinates (if present) are in bounds.
    pub fn is_valid(&self) -> bool {
        let dists_ok = self.route_dist_m.is_finite()
            && self.route_dist_m >= 0.0
            && self.route_run_m.is_finite()
            && self.route_run_m >= 0.0
            && self.moved_m.is_finite()
            && self.moved_m >= 0.0;
        if !dists_ok {
            return false;
        }
        match (self.lat, self.lon) {
            (Some(lat), Some(lon)) => {
                lat.is_finite()
                    && lon.is_finite()
                    && (-90.0..=90.0).contains(&lat)
                    && (-180.0..=180.0).contains(&lon)
            }
            (None, None) => true,
            _ => false,
        }
    }
}

/// Atomic cross-restart run checkpoint persistence (`run_checkpoint.json`).
pub struct RunProgressStore {
    path: PathBuf,
    lock: Mutex<()>,
}

impl Default for RunProgressStore {
    fn default() -> Self {
        Self::new(None)
    }
}

impl RunProgressStore {
    /// Create a `RunProgressStore` backed by `path` (or the default checkpoint path).
    pub fn new(path: Option<PathBuf>) -> Self {
        Self {
            path: path.unwrap_or_else(Self::resolve_default_path),
            lock: Mutex::new(()),
        }
    }

    /// Resolve the default `run_checkpoint.json` path.
    pub fn resolve_default_path() -> PathBuf {
        if let Ok(env_path) = std::env::var("LEPAO_PROGRESS_PATH") {
            let trimmed = env_path.trim();
            if !trimmed.is_empty() {
                return PathBuf::from(trimmed);
            }
        }
        default_config_dir().join("run_checkpoint.json")
    }

    /// Return the underlying checkpoint file path.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Validate and atomically save `ckpt` to disk.
    pub fn save(&self, ckpt: &RunCheckpoint) -> Result<PathBuf, String> {
        if !ckpt.is_valid() {
            return Err("断点数据包含非法经纬度或负里程".to_string());
        }
        let mut normalized = ckpt.clone();
        if normalized.version == 0 {
            normalized.version = 1;
        }
        if !normalized.updated_at.is_finite() || normalized.updated_at <= 0.0 {
            normalized.updated_at = now_unix_s();
        }
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        write_json_atomic(&self.path, &normalized)?;
        Ok(self.path.clone())
    }

    /// Load and validate the persisted checkpoint, if present.
    pub fn load(&self) -> Option<RunCheckpoint> {
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        if !self.path.is_file() {
            return None;
        }
        let raw = fs::read_to_string(&self.path).ok()?;
        let ckpt: RunCheckpoint = serde_json::from_str(raw.trim_start_matches('\u{feff}')).ok()?;
        ckpt.is_valid().then_some(ckpt)
    }

    /// Delete the persisted checkpoint file if it exists.
    pub fn clear(&self) -> bool {
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        self.path.is_file() && fs::remove_file(&self.path).is_ok()
    }
}
