//! Offline/online map tile fetcher, memory LRU + persistent disk cache, Fluent Dark filter, and proxy-safe reqwest client.
//!
//! # 瓦片缓存与防封禁契约
//! - **三级查找**：内存 LRU（默认上限 `288` 张）-> 本地磁盘 PNG 缓存（校验 PNG 魔数头 + 原子写）-> 网络拉取。
//! - **失败冷却与并发去重**：同一瓦片正在下载（`inflight`）或处于 `NEGATIVE_COOLDOWN_SECS = 30s` 冷却期时直接跳过请求，
//!   防止地图拖动时高频重复请求触发上游限流或封禁。

mod offline_job;
mod render;
#[cfg(test)]
mod tests;

pub use offline_job::{
    cancel_job, count_tiles, enumerate_tiles, estimate, job_status, start_job, tile_xy_range,
    JobState, OfflineEstimate, OfflineJobStatus, OfflineRequest, RoadsState, TileSource, WgsBbox,
    DEFAULT_RATE_PER_SEC, OFFLINE_MAX_TILES, OFFLINE_Z_MAX, OFFLINE_Z_MIN,
};
pub use render::{apply_dark_map_filter, encode_rgba_png, normalize_layer};

use base64::{engine::general_purpose::STANDARD as BASE64_STANDARD, Engine as _};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Default maximum number of decoded tile PNGs kept in the in-memory LRU cache.
pub const DEFAULT_MAX_MEM_ENTRIES: usize = 288;
/// Negative-cache cooldown in seconds after a failed tile download.
pub const NEGATIVE_COOLDOWN_SECS: f64 = 30.0;

/// 单次瓦片获取的结果。前端靠它决定「马上重查」「按时间重试」还是「显示」。
#[derive(Debug, Clone, PartialEq)]
pub enum TileFetchOutcome {
    /// PNG 字节；from_cache=true 表示来自内存/磁盘缓存。
    Ready { png: Vec<u8>, from_cache: bool },
    /// 同一瓦片正在被别的请求下载，稍后（约 300ms）再查即可。
    Pending,
    /// 处于失败冷却期，retry_after_ms 后再试。
    Cooldown { retry_after_ms: u64 },
    /// 本次下载失败（已进入冷却）。
    Failed { retry_after_ms: u64, error: String },
    /// "offline" 图层或不支持的图层，不需要瓦片。
    Unsupported,
}

enum Claim {
    Claimed,
    Inflight,
    Cooldown(Duration),
}

static TMP_SEQ: AtomicU64 = AtomicU64::new(1);
static SHARED_TILE_CACHE: OnceLock<TileCache> = OnceLock::new();

/// Runtime hit/miss/network statistics for the tile cache.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TileStats {
    pub inflight: u32,
    pub mem_hits: u64,
    pub disk_hits: u64,
    pub net_ok: u64,
    pub failed: u64,
    pub last_error: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct TileKey {
    layer: String,
    z: u32,
    x: u32,
    y: u32,
}

struct MemState {
    lru_order: VecDeque<TileKey>,
    entries: HashMap<TileKey, Vec<u8>>,
    inflight: HashSet<TileKey>,
    failed_until: HashMap<TileKey, Instant>,
    mem_hits: u64,
    disk_hits: u64,
    net_ok: u64,
    failed: u64,
    last_error: String,
}

impl MemState {
    fn new() -> Self {
        Self {
            lru_order: VecDeque::new(),
            entries: HashMap::new(),
            inflight: HashSet::new(),
            failed_until: HashMap::new(),
            mem_hits: 0,
            disk_hits: 0,
            net_ok: 0,
            failed: 0,
            last_error: String::new(),
        }
    }

    fn get(&mut self, key: &TileKey) -> Option<Vec<u8>> {
        let bytes = self.entries.get(key)?.clone();
        if let Some(pos) = self.lru_order.iter().position(|k| k == key) {
            let _removed = self.lru_order.remove(pos);
        }
        self.lru_order.push_back(key.clone());
        Some(bytes)
    }

    fn insert(&mut self, key: TileKey, png_bytes: Vec<u8>, max_entries: usize) {
        if max_entries == 0 {
            return;
        }
        if let Some(pos) = self.lru_order.iter().position(|k| k == &key) {
            let _removed = self.lru_order.remove(pos);
        } else {
            while self.entries.len() >= max_entries {
                let Some(oldest) = self.lru_order.pop_front() else {
                    break;
                };
                let _evicted = self.entries.remove(&oldest);
            }
        }
        self.lru_order.push_back(key.clone());
        let _prev = self.entries.insert(key, png_bytes);
    }
}

/// Thread-safe memory LRU + persistent disk cache for map tiles.
pub struct TileCache {
    max_entries: usize,
    cache_dir: PathBuf,
    mem: Mutex<MemState>,
    disk_lock: Mutex<()>,
}

impl Default for TileCache {
    fn default() -> Self {
        Self::new(None)
    }
}

impl TileCache {
    /// Create a new `TileCache` rooted at `cache_dir` (or the default OS cache directory).
    pub fn new(cache_dir: Option<PathBuf>) -> Self {
        Self {
            max_entries: DEFAULT_MAX_MEM_ENTRIES,
            cache_dir: cache_dir.unwrap_or_else(|| Self::resolve_cache_dir(None)),
            mem: Mutex::new(MemState::new()),
            disk_lock: Mutex::new(()),
        }
    }

    /// Override the maximum number of in-memory LRU tile entries.
    pub fn with_max_entries(mut self, max_entries: usize) -> Self {
        self.max_entries = max_entries.max(1);
        self
    }

    /// Resolve the tile cache directory from an explicit override, env var, or user home.
    pub fn resolve_cache_dir(override_dir: Option<&Path>) -> PathBuf {
        if let Some(dir) = override_dir {
            return dir.to_path_buf();
        }
        if let Ok(env_dir) = std::env::var("LEPAO_TILE_CACHE_DIR") {
            let trimmed = env_dir.trim();
            if !trimmed.is_empty() {
                return PathBuf::from(trimmed);
            }
        }
        directories::BaseDirs::new()
            .map(|b| b.home_dir().join(".cache").join("lepao-killer").join("tiles"))
            .unwrap_or_else(|| PathBuf::from(".cache").join("lepao-killer").join("tiles"))
    }

    /// Return the root directory used for on-disk tile persistence.
    pub fn cache_dir(&self) -> &Path {
        &self.cache_dir
    }

    /// Compute the disk file path for a tile coordinate.
    pub fn tile_path(&self, layer: &str, z: u32, x: u32, y: u32) -> PathBuf {
        let norm = normalize_layer(layer).unwrap_or(layer);
        self.cache_dir
            .join(norm)
            .join(z.to_string())
            .join(x.to_string())
            .join(format!("{y}.png"))
    }

    /// Look up PNG bytes from memory LRU or disk cache without performing network I/O.
    pub fn get_cached_png(&self, layer: &str, z: u32, x: u32, y: u32) -> Option<Vec<u8>> {
        let norm = normalize_layer(layer)?;
        if norm == "offline" {
            return None;
        }
        let key = TileKey {
            layer: norm.to_string(),
            z,
            x,
            y,
        };
        {
            let mut guard = self.mem.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(bytes) = guard.get(&key) {
                guard.mem_hits += 1;
                return Some(bytes);
            }
        }
        let disk_bytes = self.load_from_disk(&key)?;
        let mut guard = self.mem.lock().unwrap_or_else(|e| e.into_inner());
        guard.disk_hits += 1;
        guard.insert(key, disk_bytes.clone(), self.max_entries);
        Some(disk_bytes)
    }

    /// Store pre-rendered PNG bytes atomically to disk and memory LRU (useful for tests & pre-seeding).
    pub fn put_tile_png(
        &self,
        layer: &str,
        z: u32,
        x: u32,
        y: u32,
        png_bytes: &[u8],
    ) -> Result<(), String> {
        let norm = normalize_layer(layer).ok_or_else(|| format!("不支持的瓦片图层: {layer}"))?;
        let key = TileKey {
            layer: norm.to_string(),
            z,
            x,
            y,
        };
        self.save_to_disk(&key, png_bytes)?;
        let mut guard = self.mem.lock().unwrap_or_else(|e| e.into_inner());
        let _cleared = guard.failed_until.remove(&key);
        guard.insert(key, png_bytes.to_vec(), self.max_entries);
        Ok(())
    }

    /// Fetch tile PNG bytes with full outcome status for frontend retry/backoff scheduling.
    pub fn fetch_tile_outcome(&self, layer: &str, z: u32, x: u32, y: u32) -> TileFetchOutcome {
        let Some(norm) = normalize_layer(layer) else {
            return TileFetchOutcome::Unsupported;
        };
        if norm == "offline" {
            return TileFetchOutcome::Unsupported;
        }
        if let Some(png) = self.get_cached_png(norm, z, x, y) {
            return TileFetchOutcome::Ready {
                png,
                from_cache: true,
            };
        }
        let key = TileKey {
            layer: norm.to_string(),
            z,
            x,
            y,
        };
        match self.try_claim_inflight(&key) {
            Claim::Inflight => return TileFetchOutcome::Pending,
            Claim::Cooldown(rem) => {
                return TileFetchOutcome::Cooldown {
                    retry_after_ms: (rem.as_millis() as u64).max(1),
                };
            }
            Claim::Claimed => {}
        }
        let fetched = render::download_and_process(norm, z, x, y);
        match self.finish_inflight(key, fetched) {
            Ok(png) => TileFetchOutcome::Ready {
                png,
                from_cache: false,
            },
            Err(error) => TileFetchOutcome::Failed {
                retry_after_ms: (NEGATIVE_COOLDOWN_SECS * 1000.0) as u64,
                error,
            },
        }
    }

    /// Fetch tile PNG bytes (memory LRU -> disk cache -> HTTP download + filter/composite -> atomic disk write).
    pub fn fetch_tile_png(&self, layer: &str, z: u32, x: u32, y: u32) -> Option<Vec<u8>> {
        match self.fetch_tile_outcome(layer, z, x, y) {
            TileFetchOutcome::Ready { png, .. } => Some(png),
            _ => None,
        }
    }

    fn try_claim_inflight(&self, key: &TileKey) -> Claim {
        let now = Instant::now();
        let mut guard = self.mem.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(&until) = guard.failed_until.get(key) {
            if until > now {
                return Claim::Cooldown(until.saturating_duration_since(now));
            }
            let _expired = guard.failed_until.remove(key);
        }
        if guard.inflight.contains(key) {
            return Claim::Inflight;
        }
        let _inserted = guard.inflight.insert(key.clone());
        Claim::Claimed
    }

    fn finish_inflight(&self, key: TileKey, fetched: Result<Vec<u8>, String>) -> Result<Vec<u8>, String> {
        match fetched {
            Ok(png_bytes) => {
                let _saved = self.save_to_disk(&key, &png_bytes);
                let mut guard = self.mem.lock().unwrap_or_else(|e| e.into_inner());
                let _r1 = guard.inflight.remove(&key);
                let _r2 = guard.failed_until.remove(&key);
                guard.net_ok += 1;
                guard.insert(key, png_bytes.clone(), self.max_entries);
                Ok(png_bytes)
            }
            Err(err_msg) => {
                let mut guard = self.mem.lock().unwrap_or_else(|e| e.into_inner());
                let _r1 = guard.inflight.remove(&key);
                guard.failed += 1;
                guard.last_error = err_msg.clone();
                let until = Instant::now() + Duration::from_secs_f64(NEGATIVE_COOLDOWN_SECS);
                let _prev = guard.failed_until.insert(key, until);
                Err(err_msg)
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn insert_failed_until_for_test(
        &self,
        layer: &str,
        z: u32,
        x: u32,
        y: u32,
        duration: Duration,
    ) {
        let norm = normalize_layer(layer).unwrap_or(layer);
        let mut guard = self.mem.lock().unwrap_or_else(|e| e.into_inner());
        let _prev = guard.failed_until.insert(
            TileKey {
                layer: norm.to_string(),
                z,
                x,
                y,
            },
            Instant::now() + duration,
        );
    }

    #[cfg(test)]
    pub(crate) fn insert_inflight_for_test(&self, layer: &str, z: u32, x: u32, y: u32) {
        let norm = normalize_layer(layer).unwrap_or(layer);
        let mut guard = self.mem.lock().unwrap_or_else(|e| e.into_inner());
        let _inserted = guard.inflight.insert(TileKey {
            layer: norm.to_string(),
            z,
            x,
            y,
        });
    }

    /// Fetch tile and encode as `data:image/png;base64,...` ready for HTML5 Canvas `Image.src`.
    pub fn fetch_tile_data_url(&self, layer: &str, z: u32, x: u32, y: u32) -> Option<String> {
        let png = self.fetch_tile_png(layer, z, x, y)?;
        Some(format!(
            "data:image/png;base64,{}",
            BASE64_STANDARD.encode(png)
        ))
    }

    fn load_from_disk(&self, key: &TileKey) -> Option<Vec<u8>> {
        let path = self.tile_path(&key.layer, key.z, key.x, key.y);
        let _guard = self.disk_lock.lock().unwrap_or_else(|e| e.into_inner());
        if !path.is_file() {
            return None;
        }
        let bytes = fs::read(&path).ok()?;
        if bytes.len() < 8 || &bytes[..8] != b"\x89PNG\r\n\x1a\n" {
            return None;
        }
        Some(bytes)
    }

    fn save_to_disk(&self, key: &TileKey, png_bytes: &[u8]) -> Result<(), String> {
        let path = self.tile_path(&key.layer, key.z, key.x, key.y);
        let _guard = self.disk_lock.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("创建瓦片缓存目录失败: {e}"))?;
        }
        let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp = path.with_extension(format!("png.tmp.{}.{}", std::process::id(), seq));
        if let Err(e) = fs::write(&tmp, png_bytes) {
            let _ignored = fs::remove_file(&tmp);
            return Err(format!("写入临时瓦片失败: {e}"));
        }
        if let Err(e) = fs::rename(&tmp, &path) {
            let _ignored = fs::remove_file(&tmp);
            return Err(format!("替换瓦片缓存失败: {e}"));
        }
        Ok(())
    }

    /// Clear negative failure cooldown entries so failed tiles can be retried immediately.
    pub fn retry_failed(&self) -> usize {
        let mut guard = self.mem.lock().unwrap_or_else(|e| e.into_inner());
        let cleared = guard.failed_until.len();
        guard.failed_until.clear();
        cleared
    }

    /// Clear both in-memory LRU and persistent disk cache under `cache_dir`.
    pub fn clear_disk_cache(&self) -> usize {
        {
            let mut guard = self.mem.lock().unwrap_or_else(|e| e.into_inner());
            guard.lru_order.clear();
            guard.entries.clear();
        }
        let _guard = self.disk_lock.lock().unwrap_or_else(|e| e.into_inner());
        if !self.cache_dir.is_dir() {
            return 0;
        }
        count_and_remove_dir_contents(&self.cache_dir)
    }

    /// Return a snapshot of tile cache hit/miss/network statistics.
    pub fn get_stats(&self) -> TileStats {
        let guard = self.mem.lock().unwrap_or_else(|e| e.into_inner());
        TileStats {
            inflight: guard.inflight.len() as u32,
            mem_hits: guard.mem_hits,
            disk_hits: guard.disk_hits,
            net_ok: guard.net_ok,
            failed: guard.failed,
            last_error: guard.last_error.clone(),
        }
    }

    /// Return the current number of entries in the in-memory LRU cache.
    pub fn mem_len(&self) -> usize {
        let guard = self.mem.lock().unwrap_or_else(|e| e.into_inner());
        guard.entries.len()
    }
}

fn count_and_remove_dir_contents(dir: &Path) -> usize {
    let mut removed = 0usize;
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            removed += count_files_recursive(&path);
            let _ignored = fs::remove_dir_all(&path);
        } else if path.is_file() && fs::remove_file(&path).is_ok() {
            removed += 1;
        }
    }
    removed
}

fn count_files_recursive(dir: &Path) -> usize {
    let mut count = 0usize;
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            count += count_files_recursive(&p);
        } else if p.is_file() {
            count += 1;
        }
    }
    count
}

/// Process-wide shared `TileCache` instance.
pub fn shared_tile_cache() -> &'static TileCache {
    SHARED_TILE_CACHE.get_or_init(TileCache::default)
}

/// Fetch a map tile as `data:image/png;base64,...` using the shared `TileCache`.
pub fn fetch_tile_data_url(layer: &str, z: u32, x: u32, y: u32) -> Option<String> {
    shared_tile_cache().fetch_tile_data_url(layer, z, x, y)
}
