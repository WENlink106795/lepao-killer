//! 离线区域瓦片包：枚举指定范围/层级的瓦片，后台限速下载进现有磁盘缓存（与在线浏览共用同一缓存目录）。

use super::{normalize_layer, TileCache, TileFetchOutcome};
use crate::road_snap::prefetch_roads_in_bbox;
use rand::seq::SliceRandom;
use std::collections::{HashMap, VecDeque};
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

pub const OFFLINE_MAX_TILES: usize = 5000;
pub const OFFLINE_Z_MIN: u32 = 14;
pub const OFFLINE_Z_MAX: u32 = 18;
pub const DEFAULT_RATE_PER_SEC: u32 = 10; // 全局限速，防封
const WORKERS: usize = 4;
const PENDING_REQUEUE_MAX: u8 = 3; // Pending 最多重新排队 3 次
const ESTIMATE_DISK_CHECK_THRESHOLD: usize = 50_000;
const MAX_SAMPLE_SCAN: usize = 2000;
const MAX_SAMPLE_COUNT: usize = 200;
const MIN_SAMPLE_COUNT: usize = 20;
const MAX_MERCATOR_LAT: f64 = 85.051_128_779_806_59;

/// WGS-84 geographic bounding box for offline map package estimation and download.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WgsBbox {
    pub lat_min: f64,
    pub lon_min: f64,
    pub lat_max: f64,
    pub lon_max: f64,
}

/// Validated offline region download request.
#[derive(Debug, Clone, PartialEq)]
pub struct OfflineRequest {
    pub layers: Vec<String>, // 已 normalize，不含 "offline"
    pub bbox: WgsBbox,
    pub z_min: u32,
    pub z_max: u32,
    pub include_roads: bool,
}

/// Pre-download tile count and disk size estimate.
#[derive(Debug, Clone, PartialEq)]
pub struct OfflineEstimate {
    pub total: usize,
    pub cached: usize,
    pub to_download: usize,
    pub est_bytes: u64,
    pub over_limit: bool,
    pub limit: usize,
}

/// Lifecycle state of the background offline download job.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobState {
    Idle,
    Running,
    Done,
    Cancelled,
    Failed,
}

impl JobState {
    fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Running,
            2 => Self::Done,
            3 => Self::Cancelled,
            4 => Self::Failed,
            _ => Self::Idle,
        }
    }

    fn as_u8(self) -> u8 {
        match self {
            Self::Idle => 0,
            Self::Running => 1,
            Self::Done => 2,
            Self::Cancelled => 3,
            Self::Failed => 4,
        }
    }

    /// Lowercase wire string matching the frontend DTO contract.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Running => "running",
            Self::Done => "done",
            Self::Cancelled => "cancelled",
            Self::Failed => "failed",
        }
    }
}

/// Road-prefetch sub-phase status of an offline download job.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoadsState {
    Skipped,
    Pending,
    Ok,
    Fallback, // 路网下载失败，将使用逐段步行路由吸附
}

impl RoadsState {
    fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Pending,
            2 => Self::Ok,
            3 => Self::Fallback,
            _ => Self::Skipped,
        }
    }

    fn as_u8(self) -> u8 {
        match self {
            Self::Skipped => 0,
            Self::Pending => 1,
            Self::Ok => 2,
            Self::Fallback => 3,
        }
    }

    /// Lowercase wire string matching the frontend DTO contract.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Skipped => "skipped",
            Self::Pending => "pending",
            Self::Ok => "ok",
            Self::Fallback => "fallback",
        }
    }
}

/// Live progress and completion summary snapshot of an offline download job.
#[derive(Debug, Clone, PartialEq)]
pub struct OfflineJobStatus {
    pub job_id: u64,
    pub state: JobState,
    pub total: usize,
    pub done: usize,
    pub skipped: usize,
    pub failed: usize,
    pub bytes: u64,
    pub roads_state: RoadsState,
    pub message: String,
    pub elapsed_ms: u64,
}

/// Abstract tile cache & downloader source for testability.
pub trait TileSource: Send + Sync {
    fn has_cached_on_disk(&self, layer: &str, z: u32, x: u32, y: u32) -> bool;
    fn fetch(&self, layer: &str, z: u32, x: u32, y: u32) -> TileFetchOutcome;

    /// Optional on-disk tile cache root used to sample average tile byte size.
    fn cache_dir(&self) -> Option<&Path> {
        None
    }
}

impl TileSource for TileCache {
    fn has_cached_on_disk(&self, layer: &str, z: u32, x: u32, y: u32) -> bool {
        self.tile_path(layer, z, x, y).is_file()
    }

    fn fetch(&self, layer: &str, z: u32, x: u32, y: u32) -> TileFetchOutcome {
        self.fetch_tile_outcome(layer, z, x, y)
    }

    fn cache_dir(&self) -> Option<&Path> {
        Some(TileCache::cache_dir(self))
    }
}

impl TileSource for &'static TileCache {
    fn has_cached_on_disk(&self, layer: &str, z: u32, x: u32, y: u32) -> bool {
        (*self).has_cached_on_disk(layer, z, x, y)
    }

    fn fetch(&self, layer: &str, z: u32, x: u32, y: u32) -> TileFetchOutcome {
        (*self).fetch(layer, z, x, y)
    }

    fn cache_dir(&self) -> Option<&Path> {
        Some(TileCache::cache_dir(*self))
    }
}

#[inline]
fn is_gcj_layer(layer: &str) -> bool {
    normalize_layer(layer).unwrap_or(layer) != "osm"
}

#[inline]
pub(crate) fn lon_to_tile_x_f(lon: f64, z: u32) -> f64 {
    let n = (1u64 << z.min(24)) as f64;
    (lon.clamp(-180.0, 180.0) + 180.0) / 360.0 * n
}

#[inline]
pub(crate) fn lat_to_tile_y_f(lat: f64, z: u32) -> f64 {
    let n = (1u64 << z.min(24)) as f64;
    let lat_rad = lat.clamp(-MAX_MERCATOR_LAT, MAX_MERCATOR_LAT).to_radians();
    let merc = (lat_rad.tan() + 1.0 / lat_rad.cos()).ln() / std::f64::consts::PI;
    (1.0 - merc) * 0.5 * n
}

#[inline]
pub(crate) fn lon_to_tile_x(lon: f64, z: u32) -> u32 {
    let z_c = z.min(24);
    let max_idx = (1u32 << z_c) - 1;
    let x = lon_to_tile_x_f(lon, z_c).floor();
    (x as i64).clamp(0, max_idx as i64) as u32
}

#[inline]
pub(crate) fn lat_to_tile_y(lat: f64, z: u32) -> u32 {
    let z_c = z.min(24);
    let max_idx = (1u32 << z_c) - 1;
    let y = lat_to_tile_y_f(lat, z_c).floor();
    (y as i64).clamp(0, max_idx as i64) as u32
}

fn project_bbox(layer: &str, bbox: WgsBbox) -> (f64, f64, f64, f64) {
    let lat_lo = bbox.lat_min.min(bbox.lat_max);
    let lat_hi = bbox.lat_min.max(bbox.lat_max);
    let lon_lo = bbox.lon_min.min(bbox.lon_max);
    let lon_hi = bbox.lon_min.max(bbox.lon_max);
    if is_gcj_layer(layer) {
        let (g_lat0, g_lon0) = crate::geo::wgs84_to_gcj02(lat_lo, lon_lo);
        let (g_lat1, g_lon1) = crate::geo::wgs84_to_gcj02(lat_hi, lon_hi);
        (
            g_lat0.min(g_lat1),
            g_lon0.min(g_lon1),
            g_lat0.max(g_lat1),
            g_lon0.max(g_lon1),
        )
    } else {
        (lat_lo, lon_lo, lat_hi, lon_hi)
    }
}

/// Compute inclusive Web-Mercator `(x0, x1, y0, y1)` tile range for `bbox` at zoom `z`.
/// GCJ layers (`amap_dark` / `amap_vec` / `amap_sat`) convert corners to GCJ-02 first.
pub fn tile_xy_range(layer: &str, bbox: WgsBbox, z: u32) -> (u32, u32, u32, u32) {
    let (lat_lo, lon_lo, lat_hi, lon_hi) = project_bbox(layer, bbox);
    let x0 = lon_to_tile_x(lon_lo, z);
    let x1 = lon_to_tile_x(lon_hi, z);
    let y0 = lat_to_tile_y(lat_hi, z);
    let y1 = lat_to_tile_y(lat_lo, z);
    (x0.min(x1), x0.max(x1), y0.min(y1), y0.max(y1))
}

fn resolve_request_layer(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    match normalize_layer(trimmed) {
        Some("offline") => None,
        Some(norm) => Some(norm.to_string()),
        None => Some(trimmed.to_string()),
    }
}

/// Count total tiles covered by `req` without allocating memory.
pub fn count_tiles(req: &OfflineRequest) -> usize {
    if req.z_min > req.z_max {
        return 0;
    }
    let mut total = 0usize;
    for raw_layer in &req.layers {
        let Some(layer) = resolve_request_layer(raw_layer) else {
            continue;
        };
        for z in req.z_min..=req.z_max {
            let (x0, x1, y0, y1) = tile_xy_range(&layer, req.bbox, z);
            let cols = (x1 - x0) as usize + 1;
            let rows = (y1 - y0) as usize + 1;
            total = total.saturating_add(cols.saturating_mul(rows));
        }
    }
    total
}

/// Enumerate all `(layer, z, x, y)` tiles covered by `req`, ordered by zoom level then distance from bbox center.
pub fn enumerate_tiles(req: &OfflineRequest) -> Vec<(String, u32, u32, u32)> {
    if req.z_min > req.z_max {
        return Vec::new();
    }
    let layers: Vec<String> = req
        .layers
        .iter()
        .filter_map(|l| resolve_request_layer(l))
        .collect();
    if layers.is_empty() {
        return Vec::new();
    }

    let mut out = Vec::with_capacity(count_tiles(req).min(OFFLINE_MAX_TILES * 2));
    for z in req.z_min..=req.z_max {
        let mut level_tiles: Vec<(f64, String, u32, u32)> = Vec::new();
        for layer in &layers {
            let (lat_lo, lon_lo, lat_hi, lon_hi) = project_bbox(layer, req.bbox);
            let cx = lon_to_tile_x_f((lon_lo + lon_hi) * 0.5, z);
            let cy = lat_to_tile_y_f((lat_lo + lat_hi) * 0.5, z);
            let (x0, x1, y0, y1) = tile_xy_range(layer, req.bbox, z);
            for y in y0..=y1 {
                let dy = (y as f64 + 0.5) - cy;
                for x in x0..=x1 {
                    let dx = (x as f64 + 0.5) - cx;
                    level_tiles.push((dx * dx + dy * dy, layer.clone(), x, y));
                }
            }
        }
        level_tiles.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (_, layer, x, y) in level_tiles {
            out.push((layer, z, x, y));
        }
    }
    out
}

fn default_tile_bytes(layer: &str) -> u64 {
    match normalize_layer(layer).unwrap_or(layer) {
        "amap_dark" => 35 * 1024,
        "amap_vec" => 20 * 1024,
        "amap_sat" => 60 * 1024,
        "osm" => 25 * 1024,
        _ => 25 * 1024,
    }
}

fn collect_png_sizes(dir: &Path, out: &mut Vec<u64>) {
    if out.len() >= MAX_SAMPLE_SCAN || !dir.is_dir() {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if out.len() >= MAX_SAMPLE_SCAN {
            break;
        }
        let path = entry.path();
        if path.is_dir() {
            collect_png_sizes(&path, out);
        } else if path.is_file()
            && path.extension().and_then(|e| e.to_str()) == Some("png")
        {
            if let Ok(meta) = entry.metadata() {
                if meta.len() > 0 {
                    out.push(meta.len());
                }
            }
        }
    }
}

fn avg_tile_bytes(cache_dir: Option<&Path>, layer: &str) -> u64 {
    let fallback = default_tile_bytes(layer);
    let Some(root) = cache_dir else {
        return fallback;
    };
    let norm = normalize_layer(layer).unwrap_or(layer);
    let layer_dir = root.join(norm);
    let mut sizes = Vec::new();
    collect_png_sizes(&layer_dir, &mut sizes);
    if sizes.len() < MIN_SAMPLE_COUNT {
        return fallback;
    }
    let mut rng = rand::thread_rng();
    let sample_iter: Vec<u64> = if sizes.len() > MAX_SAMPLE_COUNT {
        sizes
            .choose_multiple(&mut rng, MAX_SAMPLE_COUNT)
            .copied()
            .collect()
    } else {
        sizes
    };
    let sum: u64 = sample_iter.iter().sum();
    let count = sample_iter.len() as u64;
    (sum / count.max(1)).max(1)
}

/// Estimate total, cached, to-download tile counts and byte size for `req`.
pub fn estimate(req: &OfflineRequest, src: &dyn TileSource) -> OfflineEstimate {
    let total = count_tiles(req);
    if req.z_min > req.z_max || total == 0 {
        return OfflineEstimate {
            total: 0,
            cached: 0,
            to_download: 0,
            est_bytes: 0,
            over_limit: false,
            limit: OFFLINE_MAX_TILES,
        };
    }

    let layers: Vec<String> = req
        .layers
        .iter()
        .filter_map(|l| resolve_request_layer(l))
        .collect();
    let mut avg_by_layer: HashMap<String, u64> = HashMap::new();
    let cache_dir = src.cache_dir();
    for layer in &layers {
        avg_by_layer
            .entry(layer.clone())
            .or_insert_with(|| avg_tile_bytes(cache_dir, layer));
    }

    if total > ESTIMATE_DISK_CHECK_THRESHOLD {
        let mut est_bytes = 0u64;
        for layer in &layers {
            let avg = avg_by_layer.get(layer).copied().unwrap_or(25 * 1024);
            let mut layer_count = 0u64;
            for z in req.z_min..=req.z_max {
                let (x0, x1, y0, y1) = tile_xy_range(layer, req.bbox, z);
                let cols = (x1 - x0) as u64 + 1;
                let rows = (y1 - y0) as u64 + 1;
                layer_count = layer_count.saturating_add(cols.saturating_mul(rows));
            }
            est_bytes = est_bytes.saturating_add(layer_count.saturating_mul(avg));
        }
        return OfflineEstimate {
            total,
            cached: 0,
            to_download: total,
            est_bytes,
            over_limit: true,
            limit: OFFLINE_MAX_TILES,
        };
    }

    let mut cached = 0usize;
    let mut to_download = 0usize;
    let mut est_bytes = 0u64;

    for layer in &layers {
        let avg = avg_by_layer.get(layer).copied().unwrap_or(25 * 1024);
        for z in req.z_min..=req.z_max {
            let (x0, x1, y0, y1) = tile_xy_range(layer, req.bbox, z);
            for y in y0..=y1 {
                for x in x0..=x1 {
                    if src.has_cached_on_disk(layer, z, x, y) {
                        cached += 1;
                    } else {
                        to_download += 1;
                        est_bytes = est_bytes.saturating_add(avg);
                    }
                }
            }
        }
    }

    OfflineEstimate {
        total,
        cached,
        to_download,
        est_bytes,
        over_limit: to_download > OFFLINE_MAX_TILES,
        limit: OFFLINE_MAX_TILES,
    }
}

struct TileTask {
    layer: String,
    z: u32,
    x: u32,
    y: u32,
    pending_retries: u8,
}

struct JobRuntime {
    job_id: u64,
    started_at: Instant,
    cancel: AtomicBool,
    total: usize,
    done: AtomicUsize,
    skipped: AtomicUsize,
    failed: AtomicUsize,
    bytes: AtomicU64,
    state: AtomicU8,
    roads_state: AtomicU8,
    final_elapsed_ms: AtomicU64,
    final_message: Mutex<String>,
}

const ELAPSED_UNSET: u64 = u64::MAX;

impl JobRuntime {
    fn new(job_id: u64, total: usize, include_roads: bool) -> Self {
        Self {
            job_id,
            started_at: Instant::now(),
            cancel: AtomicBool::new(false),
            total,
            done: AtomicUsize::new(0),
            skipped: AtomicUsize::new(0),
            failed: AtomicUsize::new(0),
            bytes: AtomicU64::new(0),
            state: AtomicU8::new(JobState::Running.as_u8()),
            roads_state: AtomicU8::new(if include_roads {
                RoadsState::Pending.as_u8()
            } else {
                RoadsState::Skipped.as_u8()
            }),
            final_elapsed_ms: AtomicU64::new(ELAPSED_UNSET),
            final_message: Mutex::new(String::new()),
        }
    }

    fn is_running(&self) -> bool {
        JobState::from_u8(self.state.load(Ordering::Acquire)) == JobState::Running
    }

    fn snapshot(&self) -> OfflineJobStatus {
        let state = JobState::from_u8(self.state.load(Ordering::Acquire));
        let roads_state = RoadsState::from_u8(self.roads_state.load(Ordering::Acquire));
        let done = self.done.load(Ordering::Relaxed);
        let skipped = self.skipped.load(Ordering::Relaxed);
        let failed = self.failed.load(Ordering::Relaxed);
        let bytes = self.bytes.load(Ordering::Relaxed);
        let elapsed_frozen = self.final_elapsed_ms.load(Ordering::Acquire);
        let elapsed_ms = if elapsed_frozen != ELAPSED_UNSET {
            elapsed_frozen
        } else {
            self.started_at.elapsed().as_millis() as u64
        };
        let message = if state == JobState::Running {
            let processed = done + skipped + failed;
            if processed >= self.total && roads_state == RoadsState::Pending {
                "瓦片已就绪，正在预取区域路网…".to_string()
            } else {
                format!("正在下载离线包（{processed}/{}）…", self.total)
            }
        } else {
            self.final_message
                .lock()
                .map(|g| g.clone())
                .unwrap_or_default()
        };

        OfflineJobStatus {
            job_id: self.job_id,
            state,
            total: self.total,
            done,
            skipped,
            failed,
            bytes,
            roads_state,
            message,
            elapsed_ms,
        }
    }
}

struct JobSlot {
    next_id: u64,
    current: Option<Arc<JobRuntime>>,
}

static JOB: OnceLock<Mutex<JobSlot>> = OnceLock::new();
static RATE_LIMITER: OnceLock<Mutex<Instant>> = OnceLock::new();

fn job_slot() -> &'static Mutex<JobSlot> {
    JOB.get_or_init(|| {
        Mutex::new(JobSlot {
            next_id: 1,
            current: None,
        })
    })
}

fn rate_limiter() -> &'static Mutex<Instant> {
    RATE_LIMITER.get_or_init(|| Mutex::new(Instant::now()))
}

fn acquire_rate_slot(interval: Duration, cancel: &AtomicBool) -> bool {
    let wait_until = {
        let mut next = rate_limiter().lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        let slot = if *next > now { *next } else { now };
        *next = slot + interval;
        slot
    };
    while !cancel.load(Ordering::Acquire) {
        let now = Instant::now();
        if now >= wait_until {
            return true;
        }
        let rem = wait_until.saturating_duration_since(now);
        std::thread::sleep(rem.min(Duration::from_millis(25)));
    }
    false
}

fn format_bytes_human(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else {
        format!("{:.0} KB", bytes as f64 / 1024.0)
    }
}

fn build_final_message(
    state: JobState,
    total: usize,
    done: usize,
    skipped: usize,
    failed: usize,
    bytes: u64,
    roads_state: RoadsState,
) -> String {
    let size_str = format_bytes_human(bytes);
    let roads_suffix = match roads_state {
        RoadsState::Ok => "；路网：已缓存",
        RoadsState::Fallback => "；路网：下载失败（将使用逐段步行路由吸附）",
        RoadsState::Skipped | RoadsState::Pending => "",
    };
    match state {
        JobState::Cancelled => format!(
            "已取消：已下载 {done} 张、跳过 {skipped} 张、失败 {failed} 张，约 {size_str}{roads_suffix}"
        ),
        JobState::Failed => format!(
            "下载失败：共 {failed}/{total} 张全部失败（约 {size_str}）{roads_suffix}"
        ),
        _ => format!(
            "已下载 {done} 张、跳过 {skipped} 张、失败 {failed} 张，约 {size_str}{roads_suffix}"
        ),
    }
}

fn run_job_coordinator(
    rt: Arc<JobRuntime>,
    req: OfflineRequest,
    tasks: Vec<(String, u32, u32, u32)>,
    src: Arc<dyn TileSource>,
    rate_per_sec: u32,
) {
    let interval = Duration::from_secs_f64(1.0 / rate_per_sec.max(1) as f64);
    let queue: Mutex<VecDeque<TileTask>> = Mutex::new(
        tasks
            .into_iter()
            .map(|(layer, z, x, y)| TileTask {
                layer,
                z,
                x,
                y,
                pending_retries: 0,
            })
            .collect(),
    );

    std::thread::scope(|s| {
        for _ in 0..WORKERS {
            s.spawn(|| loop {
                if rt.cancel.load(Ordering::Acquire) {
                    break;
                }
                let next_task = {
                    let mut guard = queue.lock().unwrap_or_else(|e| e.into_inner());
                    guard.pop_front()
                };
                let Some(mut task) = next_task else {
                    break;
                };
                if rt.cancel.load(Ordering::Acquire) {
                    break;
                }
                if src.has_cached_on_disk(&task.layer, task.z, task.x, task.y) {
                    rt.skipped.fetch_add(1, Ordering::Relaxed);
                    continue;
                }
                if !acquire_rate_slot(interval, &rt.cancel) {
                    break;
                }
                match src.fetch(&task.layer, task.z, task.x, task.y) {
                    TileFetchOutcome::Ready { png, from_cache } => {
                        if from_cache {
                            rt.skipped.fetch_add(1, Ordering::Relaxed);
                        } else {
                            rt.done.fetch_add(1, Ordering::Relaxed);
                            rt.bytes.fetch_add(png.len() as u64, Ordering::Relaxed);
                        }
                    }
                    TileFetchOutcome::Pending => {
                        if task.pending_retries < PENDING_REQUEUE_MAX {
                            task.pending_retries += 1;
                            let mut guard = queue.lock().unwrap_or_else(|e| e.into_inner());
                            guard.push_back(task);
                        } else {
                            rt.failed.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                    TileFetchOutcome::Cooldown { .. } | TileFetchOutcome::Failed { .. } => {
                        rt.failed.fetch_add(1, Ordering::Relaxed);
                    }
                    TileFetchOutcome::Unsupported => {
                        rt.skipped.fetch_add(1, Ordering::Relaxed);
                    }
                }
            });
        }
    });

    let mut roads_state = if req.include_roads {
        RoadsState::Pending
    } else {
        RoadsState::Skipped
    };

    if rt.cancel.load(Ordering::Acquire) {
        if req.include_roads {
            roads_state = RoadsState::Skipped;
            rt.roads_state.store(roads_state.as_u8(), Ordering::Release);
        }
    } else if req.include_roads {
        rt.roads_state
            .store(RoadsState::Pending.as_u8(), Ordering::Release);
        let road_res = prefetch_roads_in_bbox(
            req.bbox.lat_min,
            req.bbox.lon_min,
            req.bbox.lat_max,
            req.bbox.lon_max,
            &rt.cancel,
        );
        if rt.cancel.load(Ordering::Acquire) {
            roads_state = if road_res.fetched > 0 || road_res.cached > 0 {
                RoadsState::Ok
            } else {
                RoadsState::Skipped
            };
        } else {
            roads_state = if road_res.fetched > 0 || road_res.cached > 0 {
                RoadsState::Ok
            } else {
                RoadsState::Fallback
            };
        }
        rt.roads_state.store(roads_state.as_u8(), Ordering::Release);
    }

    let done = rt.done.load(Ordering::Relaxed);
    let skipped = rt.skipped.load(Ordering::Relaxed);
    let failed = rt.failed.load(Ordering::Relaxed);
    let bytes = rt.bytes.load(Ordering::Relaxed);

    let final_state = if rt.cancel.load(Ordering::Acquire) {
        JobState::Cancelled
    } else if failed == rt.total && rt.total > 0 {
        JobState::Failed
    } else {
        JobState::Done
    };

    let msg = build_final_message(
        final_state,
        rt.total,
        done,
        skipped,
        failed,
        bytes,
        roads_state,
    );
    if let Ok(mut guard) = rt.final_message.lock() {
        *guard = msg;
    }
    rt.final_elapsed_ms
        .store(rt.started_at.elapsed().as_millis() as u64, Ordering::Release);
    rt.state.store(final_state.as_u8(), Ordering::Release);
}

/// Start a background offline tile + optional road download job.
pub fn start_job(
    req: OfflineRequest,
    src: Arc<dyn TileSource>,
    rate_per_sec: u32,
) -> Result<OfflineJobStatus, String> {
    {
        let guard = job_slot().lock().unwrap_or_else(|e| e.into_inner());
        if guard.current.as_ref().is_some_and(|j| j.is_running()) {
            return Err("已有离线包正在下载，请等待完成或先取消".to_string());
        }
    }

    let est = estimate(&req, src.as_ref());
    if est.over_limit {
        return Err(format!(
            "超过单次上限 {OFFLINE_MAX_TILES} 张，请缩小范围或降低最高层级"
        ));
    }

    let tasks = enumerate_tiles(&req);
    let total = tasks.len();

    let rt = {
        let mut guard = job_slot().lock().unwrap_or_else(|e| e.into_inner());
        if guard.current.as_ref().is_some_and(|j| j.is_running()) {
            return Err("已有离线包正在下载，请等待完成或先取消".to_string());
        }
        let job_id = guard.next_id;
        guard.next_id += 1;
        let rt = Arc::new(JobRuntime::new(job_id, total, req.include_roads));
        guard.current = Some(Arc::clone(&rt));
        rt
    };

    let effective_rate = if rate_per_sec == 0 {
        DEFAULT_RATE_PER_SEC
    } else {
        rate_per_sec
    };
    let rt_bg = Arc::clone(&rt);
    if let Err(err) = std::thread::Builder::new()
        .name(format!("offline-job-{}", rt.job_id))
        .spawn(move || run_job_coordinator(rt_bg, req, tasks, src, effective_rate))
    {
        if let Ok(mut guard) = rt.final_message.lock() {
            *guard = format!("启动后台下载线程失败: {err}");
        }
        rt.final_elapsed_ms
            .store(rt.started_at.elapsed().as_millis() as u64, Ordering::Release);
        rt.state.store(JobState::Failed.as_u8(), Ordering::Release);
        return Err(format!("启动后台下载线程失败: {err}"));
    }

    Ok(rt.snapshot())
}

/// Return the current offline job snapshot (or `Idle` when no job has started yet).
pub fn job_status() -> OfflineJobStatus {
    let current = {
        let guard = job_slot().lock().unwrap_or_else(|e| e.into_inner());
        guard.current.as_ref().map(Arc::clone)
    };
    match current {
        Some(rt) => rt.snapshot(),
        None => OfflineJobStatus {
            job_id: 0,
            state: JobState::Idle,
            total: 0,
            done: 0,
            skipped: 0,
            failed: 0,
            bytes: 0,
            roads_state: RoadsState::Skipped,
            message: String::new(),
            elapsed_ms: 0,
        },
    }
}

/// Signal cancellation for the active offline job and return its latest snapshot.
pub fn cancel_job() -> OfflineJobStatus {
    let current = {
        let guard = job_slot().lock().unwrap_or_else(|e| e.into_inner());
        guard.current.as_ref().map(Arc::clone)
    };
    if let Some(rt) = current {
        rt.cancel.store(true, Ordering::Release);
        rt.snapshot()
    } else {
        job_status()
    }
}

#[cfg(test)]
pub(crate) fn lock_job_for_test() -> std::sync::MutexGuard<'static, ()> {
    static TEST_JOB_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    let guard = TEST_JOB_LOCK
        .get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    reset_job_for_test();
    guard
}

#[cfg(test)]
pub(crate) fn reset_job_for_test() {
    let prev = {
        let guard = job_slot().lock().unwrap_or_else(|e| e.into_inner());
        guard.current.as_ref().map(Arc::clone)
    };
    if let Some(rt) = prev {
        rt.cancel.store(true, Ordering::Release);
        let deadline = Instant::now() + Duration::from_secs(5);
        while rt.is_running() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    if let Ok(mut guard) = job_slot().lock() {
        guard.current = None;
    }
    if let Ok(mut next) = rate_limiter().lock() {
        *next = Instant::now();
    }
}
