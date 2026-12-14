//! Core application state, DTO projection helpers, and checkpoint persistence.
//!
//! ## Lock Hierarchy (`AppState = Arc<Mutex<CoreState>>`)
//! - `Mutex<CoreState>` is an in-memory state lock ONLY: hold it for microseconds to mutate
//!   fields, drain logs, or clone DTOs/clients, and **drop the `MutexGuard` before** any
//!   `MumuClient` TCP/ADB I/O, WinRT OCR, HTTP call, road fetch, or `StepFeeder` `JoinHandle::join()`.

use super::dto::{
    AppStateDto, CampusProfileDto, DetourWarningDto, FavoriteSpotDto, LogEntryDto, MumuStatusDto,
    PaceConfigDto, PaceHistoryPointDto, RejoinGuideDto, RoadSourceSummaryDto, RouteInspectDto,
    RouteStateDto, TickStateDto, TileStatsDto, UiPrefsDto, VirtualCheckpointDto,
};
use crate::campus::{builtin_beijing_default_profile, load_campus_file, CampusProfile};
use crate::engine::{EngineSnapshot, MotionEngine};
use crate::geo::{haversine_m, wgs84_to_gcj02, LatLon};
use crate::mumu::{MumuClient, DEFAULT_GATEWAY_PORT};
use crate::road_snap::{get_road_source_summary, register_extra_road_graph, set_amap_key};
use crate::routes::{ActiveRoute, LoopType, RouteDocument, RouteMode, StadiumBand};
use crate::sim::{SimRunDriver, SimSnapshot, VirtualCheckpoint};
use crate::storage::{PresetStore, RunProgressStore, UiPrefs};
use crate::tiles::shared_tile_cache;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// Maximum retained console log entries in memory.
pub const MAX_LOG_LINES: usize = 200;
/// Background motion ticker interval in milliseconds.
pub const TICK_INTERVAL_MS: u64 = 160;
/// Minimum interval between automatic checkpoint saves while moving.
pub const CHECKPOINT_SAVE_INTERVAL_SECS: u64 = 3;

/// Internal MuMu12 connection state.
#[derive(Debug, Clone)]
pub struct MumuStatusState {
    pub connected: bool,
    pub offline_mode: bool,
    pub vm_index: u32,
    pub gateway_port: u16,
    pub instance_name: String,
    pub android_version: String,
    pub app_version: String,
    pub serial: String,
    pub adb_path: Option<PathBuf>,
    pub manager_path: Option<PathBuf>,
    pub message: String,
}

impl Default for MumuStatusState {
    fn default() -> Self {
        Self {
            connected: false,
            offline_mode: true,
            vm_index: 0,
            gateway_port: DEFAULT_GATEWAY_PORT,
            instance_name: "MuMu12-Android12 (离线待命)".to_string(),
            android_version: "12".to_string(),
            app_version: String::new(),
            serial: "127.0.0.1:16384".to_string(),
            adb_path: None,
            manager_path: None,
            message: "未连接 MuMu12 · 可启用仿真演练或点击「重连」".to_string(),
        }
    }
}

impl MumuStatusState {
    /// Projects internal status into frontend `MumuStatusDto`.
    pub fn to_dto(&self) -> MumuStatusDto {
        MumuStatusDto {
            connected: self.connected,
            offline_mode: self.offline_mode,
            vm_index: self.vm_index,
            instance_name: self.instance_name.clone(),
            android_version: self.android_version.clone(),
            app_version: self.app_version.clone(),
            message: self.message.clone(),
        }
    }

    /// Builds a `MumuClient` if either `manager_path` or `adb_path` is known.
    pub fn build_client(&self) -> Option<MumuClient> {
        if self.manager_path.is_none() && self.adb_path.is_none() {
            return None;
        }
        Some(MumuClient {
            vm_index: self.vm_index,
            gateway_port: if self.gateway_port > 0 {
                self.gateway_port
            } else {
                DEFAULT_GATEWAY_PORT
            },
            manager_path: self.manager_path.clone(),
            adb_path: self.adb_path.clone(),
            serial: self.serial.clone(),
            mumu_coord: "bd09".to_string(),
            offset_north_m: 0.0,
            offset_east_m: 0.0,
        })
    }
}

/// Shared mutable backend state protected by `Arc<Mutex<CoreState>>`.
pub struct CoreState {
    pub engine: MotionEngine,
    pub sim: SimRunDriver,
    pub route_doc: RouteDocument,
    pub cached_route: Option<ActiveRoute>,
    pub campus: CampusProfile,
    pub ui_prefs: UiPrefs,
    pub progress_store: RunProgressStore,
    pub preset_store: PresetStore,
    pub mumu_status: MumuStatusState,
    pub target_km: f64,
    pub logs: VecDeque<LogEntryDto>,
    pub next_log_id: u64,
    pub last_checkpoint_save: Instant,
    pub was_moving: bool,
    pub last_punched_cp_count: u32,
    pub ocr_cp_done: Option<u32>,
    pub ocr_cp_total: Option<u32>,
}

/// Thread-safe Tauri managed state handle.
pub type AppState = Arc<Mutex<CoreState>>;

fn infer_log_level(msg: &str) -> &'static str {
    if msg.contains("错误") || msg.contains("失败") || msg.contains("人脸验证") || msg.contains("异常")
    {
        "error"
    } else if msg.contains('⚠')
        || msg.contains("警告")
        || msg.contains("急停")
        || msg.contains("暂停")
        || msg.contains("护航")
    {
        "warn"
    } else if msg.contains('✔')
        || msg.contains("成功")
        || msg.contains("通过")
        || msg.contains("已完成")
        || msg.contains("打卡")
        || msg.contains("已连接")
        || msg.contains("已恢复")
    {
        "success"
    } else {
        "info"
    }
}

fn format_pace_short(pace_s: f64, active: bool) -> String {
    if !active || !pace_s.is_finite() || pace_s <= 0.0 || pace_s > 3600.0 {
        return "--'--\"".to_string();
    }
    let rounded = pace_s.round() as u32;
    let mins = rounded / 60;
    let secs = rounded % 60;
    format!("{mins}'{secs:02}\"")
}

fn expand_raw_polyline(doc: &RouteDocument) -> Vec<LatLon> {
    let wps = &doc.waypoints;
    if wps.len() < 2 {
        return wps.clone();
    }
    if doc.mode == RouteMode::Stadium || doc.loop_type == LoopType::Closed {
        let mut out = wps.clone();
        out.push(wps[0]);
        return out;
    }
    let mut out = wps.clone();
    for p in wps.iter().rev().skip(1) {
        out.push(*p);
    }
    out
}

fn build_stadium_outlines(doc: &RouteDocument) -> (Vec<LatLon>, Vec<LatLon>) {
    if doc.mode == RouteMode::Stadium && doc.waypoints.len() == 6 {
        if let Ok(band) = StadiumBand::new(&doc.waypoints, -2.0, 0.75, true) {
            return band.outline_polylines(24);
        }
    }
    (Vec::new(), Vec::new())
}

fn resolve_snap_source_label(source: &str, snap_road: bool) -> String {
    match source {
        "stadium" => "6点操场参数椭圆".to_string(),
        "campus" => "校区侧载路网".to_string(),
        "cache" | "osm" | "overpass" => "OSM 缓存路网".to_string(),
        "amap_walk" => "高德步行".to_string(),
        "osrm_foot" => "在线步行路由".to_string(),
        "osrm_car" => "在线车道路由（非步行）".to_string(),
        "mixed" => "多源混合".to_string(),
        "osrm" => "OSRM 在线路网".to_string(),
        "raw" | "none" => {
            if snap_road {
                "离线道路吸附".to_string()
            } else {
                "纯直线模式".to_string()
            }
        }
        other => other.to_string(),
    }
}

fn compute_rejoin_guide(
    snap: &EngineSnapshot,
    current_pos: LatLon,
    has_checkpoint: bool,
    cached_route: Option<&ActiveRoute>,
    engine: &MotionEngine,
) -> (Option<RejoinGuideDto>, bool) {
    if snap.rejoin_active {
        let guide = snap.rejoin_target.map(|target| RejoinGuideDto {
            active: true,
            from: current_pos,
            to: target,
            distance_m: haversine_m(snap.lat, snap.lon, target.lat, target.lon),
            route_edited: snap.route_edited,
        });
        return (guide, snap.route_edited);
    }
    if has_checkpoint {
        if let Some(route) = cached_route {
            let (needed, target_opt, err_m, edited) = engine.preview_rejoin_for(route);
            let guide = if needed {
                target_opt.map(|to| RejoinGuideDto {
                    active: true,
                    from: current_pos,
                    to,
                    distance_m: err_m,
                    route_edited: edited,
                })
            } else {
                None
            };
            return (guide, edited);
        }
        return (None, snap.route_edited);
    }
    (None, false)
}

fn resolve_guard_badge(
    sim_alert: &str,
    hold_reason: Option<&str>,
    running: bool,
    sim_enabled: bool,
    has_checkpoint: bool,
    mumu_connected: bool,
) -> (String, String) {
    if sim_alert == "face_verify" {
        return ("danger".to_string(), "模拟人脸验证拦截".to_string());
    }
    if sim_alert == "app_pause" {
        return ("warn".to_string(), "模拟 App 暂停".to_string());
    }
    if let Some(hr) = hold_reason {
        return match hr {
            "face" => (
                "danger".to_string(),
                "OCR 检测到人脸验证 · 已暂停保护".to_string(),
            ),
            "paused" | "pause" => (
                "warn".to_string(),
                "OCR 检测到 App 暂停 · 护航等待".to_string(),
            ),
            _ => ("warn".to_string(), format!("运行护航暂停 ({hr})")),
        };
    }
    if running && sim_enabled {
        ("safe".to_string(), "仿真巡航中".to_string())
    } else if running {
        ("safe".to_string(), "巡航保护中".to_string())
    } else if has_checkpoint {
        ("warn".to_string(), "已保留断点".to_string())
    } else if sim_enabled {
        ("safe".to_string(), "仿真演练就绪".to_string())
    } else if mumu_connected {
        ("safe".to_string(), "MuMu12 就绪".to_string())
    } else {
        ("idle".to_string(), "离线待命".to_string())
    }
}

impl CoreState {
    /// Initializes `CoreState` from persisted UI preferences, campus file, and checkpoint.
    pub fn init_default() -> Self {
        let ui_prefs = UiPrefs::load();
        set_amap_key(&ui_prefs.amap_key);
        let has_custom_campus = ui_prefs
            .campus_file
            .as_deref()
            .map(|s| !s.trim().is_empty())
            .unwrap_or(false);
        let mut campus = builtin_beijing_default_profile();
        if let Some(ref cp_path) = ui_prefs.campus_file {
            let trimmed = cp_path.trim();
            if !trimmed.is_empty() {
                if let Ok(loaded) = load_campus_file(Path::new(trimmed)) {
                    campus = loaded;
                }
            }
        }
        if let Some(ref rp) = campus.roads_file {
            let _ = register_extra_road_graph(Path::new(rp));
        }

        let start = campus.default_start_latlon();
        let engine = MotionEngine::new(start.lat, start.lon, ui_prefs.pace_config.clone());
        let route_doc =
            RouteDocument::new(Vec::new(), RouteMode::Polyline, LoopType::Closed, true, true);
        let target_km = 3.0_f64;
        let sim = SimRunDriver::new(target_km, 2, 1.0, start.lat, start.lon);

        let mut core = Self {
            engine,
            sim,
            route_doc,
            cached_route: None,
            campus,
            ui_prefs,
            progress_store: RunProgressStore::default(),
            preset_store: PresetStore::default(),
            mumu_status: MumuStatusState::default(),
            target_km,
            logs: VecDeque::with_capacity(MAX_LOG_LINES),
            next_log_id: 1,
            last_checkpoint_save: Instant::now(),
            was_moving: false,
            last_punched_cp_count: 0,
            ocr_cp_done: None,
            ocr_cp_total: None,
        };

        core.rebuild_route_cache(false);
        core.restore_saved_checkpoint(start, has_custom_campus);
        core.push_log(
            "info",
            format!(
                "Sotto 控制台已就绪 · 校区「{}」· 请先确定本次跑步起点",
                core.campus.short_name
            ),
        );
        core
    }

    fn restore_saved_checkpoint(&mut self, start: LatLon, has_custom_campus: bool) {
        let Some(ckpt) = self.progress_store.load() else {
            self.sim
                .set_route(self.cached_route.clone(), Some(start.lat), Some(start.lon), false);
            return;
        };
        if !self.engine.restore_progress(&ckpt, true) {
            return;
        }
        let mut sim_start = start;
        if !has_custom_campus {
            if let (Some(clat), Some(clon)) = (ckpt.lat, ckpt.lon) {
                if LatLon::new(clat, clon).is_valid()
                    && haversine_m(start.lat, start.lon, clat, clon) > 3000.0
                {
                    self.engine.set_start(clat, clon);
                    sim_start = LatLon::new(clat, clon);
                }
            }
        }
        if let Some(tk) = ckpt.target_km.filter(|&k| k.is_finite() && k > 0.0) {
            self.target_km = tk;
            self.sim.set_target_km(tk);
        }
        if let Some(ref sim_state) = ckpt.sim_state {
            let _ = self.sim.restore_state(sim_state);
        }
        self.sim.set_route(
            self.cached_route.clone(),
            Some(sim_start.lat),
            Some(sim_start.lon),
            true,
        );
        self.last_punched_cp_count = self.sim.checkpoints().iter().filter(|c| c.punched).count() as u32;
        self.push_log(
            "success",
            format!(
                "已恢复上次运行断点（累计 {:.2} km · 零瞬移续跑就绪）",
                ckpt.route_run_m.max(ckpt.moved_m) / 1000.0
            ),
        );
    }

    /// Appends a timestamped log entry to the bounded ring buffer.
    pub fn push_log(&mut self, level: &str, message: impl Into<String>) {
        let time = chrono::Local::now().format("%H:%M:%S").to_string();
        let id = self.next_log_id;
        self.next_log_id += 1;
        if self.logs.len() >= MAX_LOG_LINES {
            self.logs.pop_front();
        }
        self.logs.push_back(LogEntryDto {
            id,
            time,
            level: level.to_string(),
            message: message.into(),
        });
    }

    /// Drains pending engine log lines into the console log buffer.
    pub fn drain_engine_logs(&mut self) {
        for msg in self.engine.drain_logs() {
            let level = infer_log_level(&msg);
            self.push_log(level, msg);
        }
    }

    /// Rebuilds the cached `ActiveRoute` and synchronizes the simulation driver.
    pub fn rebuild_route_cache(&mut self, preserve_sim_progress: bool) {
        self.cached_route = self.route_doc.build_route(self.target_km, false).ok();
        let start = self.engine.start_pos();
        self.sim.set_target_km(self.target_km);
        self.sim.set_route(
            self.cached_route.clone(),
            Some(start.lat),
            Some(start.lon),
            preserve_sim_progress,
        );
    }

    /// Persists the current run checkpoint if resumable progress exists.
    pub fn save_checkpoint_now(&mut self) {
        let has_sim_progress = self.sim.is_enabled() && self.sim.distance_m() > 0.5;
        if !self.engine.has_resumable_progress() && !has_sim_progress {
            return;
        }
        let sim_state = Some(self.sim.export_state());
        let mut ckpt = self.engine.export_progress(sim_state);
        if ckpt.target_km.is_none() {
            ckpt.target_km = Some(self.target_km);
        }
        let _ = self.progress_store.save(&ckpt);
        self.last_checkpoint_save = Instant::now();
    }

    /// Builds the `RouteStateDto` snapshot for the frontend.
    pub fn route_state_dto(&self) -> RouteStateDto {
        let layers = self.route_doc.preview_layers(false);
        let raw_polyline = expand_raw_polyline(&self.route_doc);
        let (stadium_inner_loop, stadium_outer_loop) = build_stadium_outlines(&self.route_doc);

        let resolved_polyline = if self.route_doc.mode == RouteMode::Polyline
            && !self.route_doc.anti_straight
            && layers.resolved.len() >= 2
        {
            match self.route_doc.loop_type {
                LoopType::Closed => {
                    let mut v = layers.resolved.clone();
                    if v.first() != v.last() {
                        v.push(v[0]);
                    }
                    v
                }
                LoopType::BackAndForth => self
                    .cached_route
                    .as_ref()
                    .map(|r| r.path().to_vec())
                    .unwrap_or_else(|| {
                        let mut v = layers.resolved.clone();
                        v.extend(layers.resolved.iter().rev().skip(1).copied());
                        v
                    }),
            }
        } else {
            layers.resolved.clone()
        };

        let lap_distance_m = self
            .cached_route
            .as_ref()
            .map(ActiveRoute::lap_length_m)
            .unwrap_or(layers.resolved_length_m);
        let target_distance_m = (self.target_km * 1000.0).max(100.0);
        let pace_cfg = self.engine.pace_profile().config();
        let avg_pace_s = ((pace_cfg.min_pace_min + pace_cfg.max_pace_min) * 0.5) * 60.0;
        let est_duration_s = (target_distance_m / 1000.0) * avg_pace_s;
        let laps = if lap_distance_m > 1.0 {
            ((target_distance_m / lap_distance_m) * 10.0).round() / 10.0
        } else {
            0.0
        };

        let detours: Vec<DetourWarningDto> =
            layers.detours.iter().map(DetourWarningDto::from).collect();
        let snap_source_label =
            resolve_snap_source_label(layers.source.as_str(), self.route_doc.snap_road);
        let needs_online_snap = self.route_doc.snap_road
            && self.route_doc.mode == RouteMode::Polyline
            && self.route_doc.snapped_points.is_none()
            && self.route_doc.waypoints.len() >= 2
            && layers.fallback_count > 0;
        let route_sig = self
            .cached_route
            .as_ref()
            .map(ActiveRoute::route_sig)
            .unwrap_or_default();

        RouteStateDto {
            mode: self.route_doc.mode.as_str().to_string(),
            loop_type: self.route_doc.loop_type.as_str().to_string(),
            snap_road: self.route_doc.snap_road,
            anti_straight: self.route_doc.anti_straight,
            target_km: self.target_km,
            waypoints: self.route_doc.waypoints.clone(),
            segment_snap: self.route_doc.segment_snap.clone(),
            raw_polyline,
            resolved_polyline: resolved_polyline.clone(),
            stadium_inner_loop,
            stadium_outer_loop,
            detour_segments: detours.clone(),
            snap_source: snap_source_label.clone(),
            needs_online_snap,
            can_undo: self.route_doc.can_undo(),
            can_redo: self.route_doc.can_redo(),
            route_sig,
            inspect: RouteInspectDto {
                point_count: self.route_doc.waypoints.len(),
                resolved_point_count: resolved_polyline.len(),
                lap_distance_m,
                target_distance_m,
                est_duration_s,
                laps,
                snap_source: snap_source_label,
                detour_warnings: detours,
            },
        }
    }

    /// Builds the `RoadSourceSummaryDto` for the current start position.
    pub fn road_summary_dto(&self) -> RoadSourceSummaryDto {
        let start = self.engine.start_pos();
        let summary = get_road_source_summary(start.lat, start.lon);
        let (source_type, label) = match summary.source.as_str() {
            "none" => ("none".to_string(), "未加载路网".to_string()),
            s if s.contains("osm") || s.contains("cache") || s.contains("overpass") => (
                "cache".to_string(),
                format!("OSM缓存 ({}边)", summary.edge_count),
            ),
            _ => (
                "sideload".to_string(),
                format!("侧载路网 ({}边)", summary.edge_count),
            ),
        };
        RoadSourceSummaryDto {
            label,
            edge_count: summary.edge_count,
            source_type,
        }
    }

    /// Builds the real-time `TickStateDto` snapshot.
    pub fn tick_state_dto(&mut self) -> TickStateDto {
        let snap = self.engine.snapshot();
        let current_pos = LatLon::new(snap.lat, snap.lon);
        let (glat, glon) = wgs84_to_gcj02(snap.lat, snap.lon);
        let current_gcj = LatLon::new(glat, glon);

        let sim_enabled = self.sim.is_enabled();
        let sim_snap: SimSnapshot = self.sim.current_snapshot(snap.lat, snap.lon);
        let sim_alert = if sim_snap.face_verify {
            "face_verify".to_string()
        } else if sim_snap.paused {
            "app_pause".to_string()
        } else {
            "none".to_string()
        };

        let running = snap.mode == "route" || snap.mode == "joystick";
        let cruise_active = snap.mode == "route";
        let has_checkpoint = self.engine.has_resumable_progress()
            || (sim_enabled && self.sim.distance_m() > 0.5);
        let paused_at_checkpoint = !running && has_checkpoint;

        let (rejoin_guide, route_edited_since_pause) = compute_rejoin_guide(
            &snap,
            current_pos,
            has_checkpoint,
            self.cached_route.as_ref(),
            &self.engine,
        );

        let pace_state = self.engine.pace_profile().export_state();
        let distance_m = if sim_enabled {
            self.sim.distance_m().max(snap.route_run_m)
        } else {
            snap.route_run_m.max(snap.moved_m)
        };
        let distance_km = (distance_m / 1000.0 * 10000.0).round() / 10000.0;
        let elapsed_s = if sim_enabled {
            self.sim.elapsed_s().max(pace_state.elapsed_s)
        } else {
            pace_state.elapsed_s
        };
        let rem_m = (self.target_km * 1000.0 - distance_m).max(0.0);
        let ref_speed = if snap.speed_ms > 0.5 {
            snap.speed_ms
        } else {
            1000.0 / snap.pace_sample.session_base_pace_s.max(210.0)
        };
        let eta_s = rem_m / ref_speed.max(0.8);

        let active_pace_s = if running && snap.speed_ms > 0.3 {
            snap.pace_sample.pace_s_per_km
        } else if snap.pace_sample.session_base_pace_s > 0.0 {
            snap.pace_sample.session_base_pace_s
        } else {
            360.0
        };
        let pace_str = format_pace_short(active_pace_s, running || snap.speed_ms > 0.1);
        let (guard_state, guard_label) = resolve_guard_badge(
            &sim_alert,
            snap.hold_reason.as_deref(),
            running,
            sim_enabled,
            has_checkpoint,
            self.mumu_status.connected,
        );

        let punch_radius = self.sim.punch_radius_m();
        let checkpoints: Vec<VirtualCheckpointDto> = sim_snap
            .checkpoints
            .iter()
            .map(|cp: &VirtualCheckpoint| VirtualCheckpointDto {
                id: format!("cp{}", cp.index + 1),
                label: format!("CP{}", cp.index + 1),
                lat: cp.lat,
                lon: cp.lon,
                radius_m: punch_radius,
                punched: cp.punched,
            })
            .collect();

        let tile_cache = shared_tile_cache();
        let raw_stats = tile_cache.get_stats();
        let tile_stats = TileStatsDto {
            cached_count: raw_stats.disk_hits + raw_stats.net_ok,
            failed_count: raw_stats.failed,
            loading_count: raw_stats.inflight as u64,
            memory_count: tile_cache.mem_len() as u64,
        };

        let (cp_done, cp_total) = if sim_enabled {
            (sim_snap.cp_done, sim_snap.cp_total)
        } else {
            (
                self.ocr_cp_done.unwrap_or(0),
                self.ocr_cp_total.unwrap_or(2),
            )
        };

        TickStateDto {
            connected: self.mumu_status.connected,
            sim_mode: sim_enabled,
            sim_speed_multiplier: sim_snap.speed_multiplier,
            sim_alert,
            running,
            cruise_active,
            has_checkpoint,
            paused_at_checkpoint,
            route_edited_since_pause,
            current_pos,
            current_gcj,
            heading_deg: snap.bearing,
            speed_ms: snap.speed_ms,
            pace_s_per_km: active_pace_s,
            pace_str,
            cadence_spm: snap.pace_sample.cadence_spm,
            distance_km,
            target_km: self.target_km,
            elapsed_s,
            eta_s,
            cp_done,
            cp_total,
            guard_state,
            guard_label,
            pace_phase: snap.pace_sample.phase_label,
            pace_history: snap
                .pace_history
                .iter()
                .map(PaceHistoryPointDto::from)
                .collect(),
            trail: snap.trail,
            rejoin_guide,
            checkpoints,
            tile_stats,
            mumu: self.mumu_status.to_dto(),
            logs: self.logs.iter().cloned().collect(),
        }
    }

    /// Builds the full `AppStateDto` snapshot.
    pub fn app_state_dto(&mut self) -> AppStateDto {
        let favorites = self
            .preset_store
            .list_favorites()
            .iter()
            .map(FavoriteSpotDto::from)
            .collect();
        let presets = self.preset_store.list_routes();
        let route = self.route_state_dto();
        let road_summary = self.road_summary_dto();
        let snap = self.engine.snapshot();
        let pace_config = PaceConfigDto::from(self.engine.pace_profile().config());
        let ui_prefs = UiPrefsDto::from(&self.ui_prefs);
        let mut campus = CampusProfileDto::from(&self.campus);
        if !self.ui_prefs.hidden_landmark_ids.is_empty() {
            campus
                .landmarks
                .retain(|lm| !self.ui_prefs.hidden_landmark_ids.contains(&lm.id));
        }
        let start_pos = self.engine.start_pos();
        let tick = self.tick_state_dto();

        AppStateDto {
            campus,
            start_pos,
            favorites,
            presets,
            route,
            pace_config,
            natural_sway: snap.natural_sway,
            hold_joystick: snap.hold_joystick,
            ui_prefs,
            road_summary,
            tick,
        }
    }
}
