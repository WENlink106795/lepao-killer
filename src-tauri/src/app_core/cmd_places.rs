//! Tauri IPC commands for state, place search, favorites, campus sideloading, GPS, tiles, roads, and UI prefs.
//!
//! ## Non-Blocking IPC Contract
//! - `search_place`, `set_start_position`, `read_mumu_gps`, `locate_user_gps`, `fetch_map_tile`,
//!   `refresh_viewport_roads`, and `rfd` dialogs clone inputs under `Mutex<CoreState>`, release the
//!   lock, run network/ADB/WinRT/disk I/O inside `tokio::task::spawn_blocking`, then re-lock briefly
//!   to commit results and logs.

use super::background::ensure_connected_mumu_client;
use super::dto::{
    AppStateDto, FavoriteSpotDto, LocateGpsResponseDto, LocateGpsResultDto, PlaceSearchResultDto,
    RefreshRoadsResponseDto, RoadEdgeDto, TickStateDto, TileFetchResultDto, UiPrefsDto,
};
use super::ip_geo::resolve_user_location;
use super::state::AppState;
use base64::{engine::general_purpose::STANDARD as BASE64_STANDARD, Engine as _};
use crate::campus::{export_campus_file, load_campus_file};
use crate::geo::{wgs84_to_gcj02, CoordSystem, LatLon};
use crate::road_snap::{
    get_road_edges_in_bbox, refresh_viewport_roads as snap_refresh_roads,
    register_extra_road_graph, set_amap_key,
};
use crate::routes::RouteMode;
use crate::storage::search_place_with_context as storage_search_place_with_context;
use crate::tiles::{shared_tile_cache, TileFetchOutcome};
use std::path::Path;
use std::sync::Arc;
use tauri::State;

/// Returns the complete application state snapshot.
#[tauri::command]
pub fn get_app_state(state: State<'_, AppState>) -> Result<AppStateDto, String> {
    let mut core = state.lock().map_err(|_| "内部状态锁异常".to_string())?;
    Ok(core.app_state_dto())
}

/// Returns the latest real-time motion and telemetry tick state.
#[tauri::command]
pub fn get_tick_state(state: State<'_, AppState>) -> Result<TickStateDto, String> {
    let mut core = state.lock().map_err(|_| "内部状态锁异常".to_string())?;
    Ok(core.tick_state_dto())
}

/// Searches places across coordinates, China regions, campus landmarks, favorites, and online geocoders.
#[tauri::command]
pub async fn search_place(
    state: State<'_, AppState>,
    query: String,
    amap_key: Option<String>,
    region_hint: Option<String>,
    bias_lat: Option<f64>,
    bias_lon: Option<f64>,
) -> Result<Vec<PlaceSearchResultDto>, String> {
    let (landmarks, favorites, default_key, short_name) = {
        let core = state.lock().map_err(|_| "内部状态锁异常".to_string())?;
        let visible_landmarks: Vec<_> = core
            .campus
            .landmarks
            .iter()
            .filter(|lm| !core.ui_prefs.hidden_landmark_ids.contains(&lm.id))
            .cloned()
            .collect();
        (
            visible_landmarks,
            core.preset_store.list_favorites(),
            core.ui_prefs.amap_key.clone(),
            core.campus.short_name.clone(),
        )
    };
    let effective_key = amap_key
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or(default_key);
    let bias_center = match (bias_lat, bias_lon) {
        (Some(lat), Some(lon)) if LatLon::new(lat, lon).is_valid() => Some((lat, lon)),
        _ => None,
    };

    tokio::task::spawn_blocking(move || {
        let results = storage_search_place_with_context(
            &query,
            &effective_key,
            &landmarks,
            &favorites,
            region_hint.as_deref(),
            bias_center,
            true,
        );
        results
            .into_iter()
            .map(|r| {
                let district = match r.source.as_str() {
                    "coords" => "坐标".to_string(),
                    "region" => "行政区".to_string(),
                    "landmark" => short_name.clone(),
                    "favorite" => "自定义".to_string(),
                    "amap" => "高德".to_string(),
                    "photon" => "Photon".to_string(),
                    "arcgis" => "在线检索".to_string(),
                    "nominatim" => "OSM".to_string(),
                    other => other.to_string(),
                };
                PlaceSearchResultDto {
                    name: r.name,
                    district,
                    address: r.address,
                    lat: r.lat,
                    lon: r.lon,
                    source: r.source,
                }
            })
            .collect()
    })
    .await
    .map_err(|e| format!("地名搜索任务异常: {e}"))
}

/// 巡航进行中拒绝任何会写入模拟器定位的瞬移操作。
pub(crate) fn teleport_blocked_reason(engine_running: bool) -> Option<&'static str> {
    engine_running.then_some("巡航中禁止瞬移，请先按 Space 暂停后再操作")
}

/// Sets the running start position and optionally teleports the runner and MuMu12 there.
#[tauri::command]
pub async fn set_start_position(
    state: State<'_, AppState>,
    lat: f64,
    lon: f64,
    move_current: bool,
) -> Result<AppStateDto, String> {
    if !LatLon::new(lat, lon).is_valid() {
        return Err("起点坐标无效".to_string());
    }

    let sim_enabled = {
        let core = state.lock().map_err(|_| "内部状态锁异常".to_string())?;
        if move_current {
            if let Some(reason) = teleport_blocked_reason(core.engine.is_running()) {
                return Err(reason.to_string());
            }
        }
        core.sim.is_enabled()
    };

    let state_clone = Arc::clone(&*state);
    let injected = if move_current && !sim_enabled {
        tokio::task::spawn_blocking(move || -> Result<bool, String> {
            match ensure_connected_mumu_client(&state_clone) {
                Ok(client) => {
                    client.set_wgs84(lat, lon)?;
                    Ok(true)
                }
                Err(_) => Ok(false),
            }
        })
        .await
        .map_err(|e| format!("设置起点任务异常: {e}"))?
    } else {
        Ok(false)
    };

    let mut core = state.lock().map_err(|_| "内部状态锁异常".to_string())?;
    match injected {
        Err(err) => {
            core.push_log("error", format!("设置起点并注入模拟器定位失败：{err}"));
            return Err(format!("注入模拟器定位失败：{err}"));
        }
        Ok(pushed_to_mumu) => {
            core.engine.set_start(lat, lon);
            if move_current {
                let should_reset_trail = !core.engine.has_resumable_progress();
                core.engine
                    .set_position(lat, lon, false, should_reset_trail)?;
            }
            let cached = core.cached_route.clone();
            core.sim.set_route(cached, Some(lat), Some(lon), true);
            if pushed_to_mumu {
                core.push_log(
                    "success",
                    format!("已设置起跑点并同步传送至 MuMu12 ({lat:.6}, {lon:.6})"),
                );
            } else if move_current && !sim_enabled {
                core.push_log(
                    "warn",
                    format!("未检测到运行中的 MuMu12，仅在本地更新起跑点 ({lat:.6}, {lon:.6})"),
                );
            } else {
                core.push_log("info", format!("已更新起跑点 ({lat:.6}, {lon:.6})"));
            }
        }
    }
    Ok(core.app_state_dto())
}

/// Adds a favorite location spot.
#[tauri::command]
pub fn add_favorite(
    state: State<'_, AppState>,
    name: String,
    lat: f64,
    lon: f64,
) -> Result<Vec<FavoriteSpotDto>, String> {
    let mut core = state.lock().map_err(|_| "内部状态锁异常".to_string())?;
    core.preset_store
        .add_favorite(&name, lat, lon, CoordSystem::Wgs84)?;
    core.push_log("success", format!("已添加收藏点：{name}"));
    Ok(core
        .preset_store
        .list_favorites()
        .iter()
        .map(FavoriteSpotDto::from)
        .collect())
}

/// Updates an existing favorite location spot.
#[tauri::command]
pub fn update_favorite(
    state: State<'_, AppState>,
    id: String,
    name: String,
    lat: f64,
    lon: f64,
) -> Result<Vec<FavoriteSpotDto>, String> {
    let mut core = state.lock().map_err(|_| "内部状态锁异常".to_string())?;
    core.preset_store
        .update_favorite(&id, &name, lat, lon, CoordSystem::Wgs84)?;
    core.push_log("info", format!("已更新自定义地点：{name}"));
    Ok(core
        .preset_store
        .list_favorites()
        .iter()
        .map(FavoriteSpotDto::from)
        .collect())
}

/// Removes a favorite location spot by ID.
#[tauri::command]
pub fn remove_favorite(
    state: State<'_, AppState>,
    id: String,
) -> Result<Vec<FavoriteSpotDto>, String> {
    let core = state.lock().map_err(|_| "内部状态锁异常".to_string())?;
    core.preset_store.remove_favorite(&id)?;
    Ok(core
        .preset_store
        .list_favorites()
        .iter()
        .map(FavoriteSpotDto::from)
        .collect())
}

/// Hides a campus landmark from the active profile view.
#[tauri::command]
pub fn remove_campus_landmark(
    state: State<'_, AppState>,
    id: String,
) -> Result<AppStateDto, String> {
    let target = id.trim().to_string();
    let mut core = state.lock().map_err(|_| "内部状态锁异常".to_string())?;
    if !target.is_empty() && !core.ui_prefs.hidden_landmark_ids.contains(&target) {
        core.ui_prefs.hidden_landmark_ids.push(target);
        let _ = core.ui_prefs.save();
    }
    Ok(core.app_state_dto())
}

/// Restores all hidden campus landmarks.
#[tauri::command]
pub fn restore_campus_landmarks(state: State<'_, AppState>) -> Result<AppStateDto, String> {
    let mut core = state.lock().map_err(|_| "内部状态锁异常".to_string())?;
    core.ui_prefs.hidden_landmark_ids.clear();
    let _ = core.ui_prefs.save();
    Ok(core.app_state_dto())
}

/// Opens a file dialog to import a `.campus.json` profile.
#[tauri::command]
pub async fn import_campus_dialog(state: State<'_, AppState>) -> Result<Option<AppStateDto>, String> {
    let picked = tokio::task::spawn_blocking(|| {
        rfd::FileDialog::new()
            .set_title("导入校区配置文件 (.campus.json)")
            .add_filter("Campus Profile", &["json"])
            .pick_file()
    })
    .await
    .map_err(|e| format!("文件选择弹窗异常: {e}"))?;

    let Some(path) = picked else {
        return Ok(None);
    };
    let loaded = load_campus_file(&path)?;
    if let Some(ref rp) = loaded.roads_file {
        let _ = register_extra_road_graph(Path::new(rp));
    }

    let (start, sync_client) = {
        let mut core = state.lock().map_err(|_| "内部状态锁异常".to_string())?;
        let start = loaded.default_start_latlon();
        let name = loaded.campus_name.clone();
        core.campus = loaded;
        core.ui_prefs.campus_file = Some(path.to_string_lossy().to_string());
        core.ui_prefs.hidden_landmark_ids.clear();
        let _ = core.ui_prefs.save();

        core.engine.set_start(start.lat, start.lon);
        let sync_client = if !core.engine.has_resumable_progress() {
            let _ = core.engine.set_position(start.lat, start.lon, false, true);
            core.route_doc.set_mode(RouteMode::Polyline);
            core.route_doc.clear();
            core.rebuild_route_cache(false);
            core.push_log(
                "success",
                format!("已导入校区侧载文件：{name} · 请先确定起点并瞬移到位"),
            );
            if !core.sim.is_enabled() && core.mumu_status.connected {
                core.engine
                    .client()
                    .cloned()
                    .or_else(|| core.mumu_status.build_client())
            } else {
                None
            }
        } else {
            let cached = core.cached_route.clone();
            core.sim
                .set_route(cached, Some(start.lat), Some(start.lon), true);
            core.push_log("success", format!("已导入校区侧载文件：{name}"));
            None
        };
        (start, sync_client)
    };

    if let Some(client) = sync_client {
        let _ = tokio::task::spawn_blocking(move || client.set_wgs84(start.lat, start.lon)).await;
    }

    let mut core = state.lock().map_err(|_| "内部状态锁异常".to_string())?;
    Ok(Some(core.app_state_dto()))
}

/// Opens a file dialog to export the active campus profile to JSON.
#[tauri::command]
pub async fn export_campus_dialog(state: State<'_, AppState>) -> Result<Option<String>, String> {
    let campus = {
        let core = state.lock().map_err(|_| "内部状态锁异常".to_string())?;
        core.campus.clone()
    };
    let default_name = format!("{}.campus.json", campus.campus_id);
    let picked = tokio::task::spawn_blocking(move || {
        rfd::FileDialog::new()
            .set_title("导出校区配置文件 (.campus.json)")
            .set_file_name(&default_name)
            .add_filter("Campus Profile", &["json"])
            .save_file()
    })
    .await
    .map_err(|e| format!("保存弹窗异常: {e}"))?;

    let Some(path) = picked else {
        return Ok(None);
    };
    export_campus_file(&campus, &path)?;
    let path_str = path.to_string_lossy().to_string();
    if let Ok(mut core) = state.lock() {
        core.push_log("success", format!("已导出校区文件：{path_str}"));
    }
    Ok(Some(path_str))
}

/// Reads the current GPS coordinates from the connected MuMu12 emulator.
#[tauri::command]
pub async fn read_mumu_gps(state: State<'_, AppState>) -> Result<Option<LatLon>, String> {
    let state_clone = Arc::clone(&*state);
    let client = match tokio::task::spawn_blocking(move || ensure_connected_mumu_client(&state_clone))
        .await
        .map_err(|e| format!("连接 MuMu12 异常: {e}"))?
    {
        Ok(c) => c,
        Err(reason) => {
            if let Ok(mut core) = state.lock() {
                core.push_log("warn", format!("读取 MuMu12 GPS 失败：{reason}"));
            }
            return Err(format!("未能连接 MuMu12：{reason}"));
        }
    };

    let gps = tokio::task::spawn_blocking(move || client.gps_status())
        .await
        .map_err(|e| format!("读取 MuMu GPS 异常: {e}"))?;

    match gps {
        Ok(Some((lat, lon))) => {
            if !LatLon::new(lat, lon).is_valid() || (lat.abs() <= 1e-6 && lon.abs() <= 1e-6) {
                let msg = "MuMu GPS 尚未获取到有效坐标（0, 0），请先在模拟器内打开乐跑或地图定位页";
                if let Ok(mut core) = state.lock() {
                    core.push_log("warn", msg);
                }
                return Err(msg.to_string());
            }
            if let Ok(mut core) = state.lock() {
                if !core.engine.is_running() {
                    let has_progress = core.engine.has_resumable_progress();
                    let _ = core.engine.set_position(lat, lon, false, !has_progress);
                    if !has_progress {
                        core.engine.set_start(lat, lon);
                        let cached = core.cached_route.clone();
                        core.sim.set_route(cached, Some(lat), Some(lon), false);
                    }
                }
                core.push_log(
                    "success",
                    format!("已读取 MuMu12 实时 GPS ({lat:.6}, {lon:.6})"),
                );
            }
            Ok(Some(LatLon::new(lat, lon)))
        }
        Ok(None) => {
            let msg = "MuMu12 GPS 暂无缓存定位点（请先在模拟器内触发一次定位或直接点「传送起点」）";
            if let Ok(mut core) = state.lock() {
                core.push_log("warn", msg);
            }
            Err(msg.to_string())
        }
        Err(err) => {
            if let Ok(mut core) = state.lock() {
                core.push_log("warn", format!("读取 MuMu GPS 失败：{err}"));
            }
            Err(format!("读取 MuMu GPS 失败：{err}"))
        }
    }
}

/// Locates the user via Windows GPS, MuMu GPS, or direct IP geolocation and updates start position.
#[tauri::command]
pub async fn locate_user_gps(state: State<'_, AppState>) -> Result<LocateGpsResponseDto, String> {
    let client_opt = {
        let core = state.lock().map_err(|_| "内部状态锁异常".to_string())?;
        if core.mumu_status.connected {
            if let Some(reason) = teleport_blocked_reason(core.engine.is_running()) {
                return Err(reason.to_string());
            }
            core.mumu_status.build_client()
        } else {
            None
        }
    };

    let (lat, lon, source, label, accuracy_m) =
        tokio::task::spawn_blocking(move || resolve_user_location(client_opt))
            .await
            .map_err(|e| format!("自动定位任务异常: {e}"))??;

    // Inject outside the global AppState lock; never fail locate_user_gps if injection errs.
    let connected_client = {
        let core = state.lock().map_err(|_| "内部状态锁异常".to_string())?;
        if core.mumu_status.connected {
            if let Some(reason) = teleport_blocked_reason(core.engine.is_running()) {
                return Err(reason.to_string());
            }
            core.engine
                .client()
                .cloned()
                .or_else(|| core.mumu_status.build_client())
        } else {
            None
        }
    };

    let inject_res: Option<Result<(), String>> = if let Some(client) = connected_client {
        if source == "mumu_gps" {
            Some(Ok(()))
        } else {
            Some(
                tokio::task::spawn_blocking(move || client.set_wgs84(lat, lon))
                    .await
                    .map_err(|e| format!("同步模拟器定位异常: {e}"))
                    .and_then(|r| r),
            )
        }
    } else {
        None
    };

    let (gcj_lat, gcj_lon) = wgs84_to_gcj02(lat, lon);
    let mut core = state.lock().map_err(|_| "内部状态锁异常".to_string())?;
    core.engine.set_start(lat, lon);
    let should_reset_trail = !core.engine.has_resumable_progress();
    let _ = core.engine.set_position(lat, lon, false, should_reset_trail);
    let cached = core.cached_route.clone();
    core.sim.set_route(cached, Some(lat), Some(lon), true);

    match inject_res {
        Some(Ok(())) => core.push_log(
            "success",
            format!("已通过 {label} 定位至 ({lat:.6}, {lon:.6}) 并同步至 MuMu12"),
        ),
        Some(Err(err)) => core.push_log(
            "warn",
            format!("已通过 {label} 定位至 ({lat:.6}, {lon:.6})，但同步写入模拟器失败：{err}"),
        ),
        None => core.push_log(
            "success",
            format!("已通过 {label} 定位至 ({lat:.6}, {lon:.6})"),
        ),
    }

    Ok(LocateGpsResponseDto {
        location: LocateGpsResultDto {
            lat,
            lon,
            gcj_lat,
            gcj_lon,
            source,
            label,
            accuracy_m,
        },
        state: core.app_state_dto(),
    })
}

/// Fetches a single map tile as a base64 data URL from disk cache or network.
#[tauri::command]
pub async fn fetch_map_tile(
    layer: String,
    z: u32,
    x: u32,
    y: u32,
) -> Result<TileFetchResultDto, String> {
    tokio::task::spawn_blocking(move || {
        match shared_tile_cache().fetch_tile_outcome(&layer, z, x, y) {
            TileFetchOutcome::Ready { png, from_cache } => TileFetchResultDto {
                data_url: Some(format!(
                    "data:image/png;base64,{}",
                    BASE64_STANDARD.encode(png)
                )),
                from_cache,
                failed: false,
                status: "ok".to_string(),
                retry_after_ms: 0,
            },
            TileFetchOutcome::Pending => TileFetchResultDto {
                data_url: None,
                from_cache: false,
                failed: false,
                status: "pending".to_string(),
                retry_after_ms: 300,
            },
            TileFetchOutcome::Cooldown { retry_after_ms } => TileFetchResultDto {
                data_url: None,
                from_cache: false,
                failed: true,
                status: "cooldown".to_string(),
                retry_after_ms,
            },
            TileFetchOutcome::Failed {
                retry_after_ms,
                error: _,
            } => TileFetchResultDto {
                data_url: None,
                from_cache: false,
                failed: true,
                status: "failed".to_string(),
                retry_after_ms,
            },
            TileFetchOutcome::Unsupported => TileFetchResultDto {
                data_url: None,
                from_cache: false,
                failed: false,
                status: "offline".to_string(),
                retry_after_ms: 0,
            },
        }
    })
    .await
    .map_err(|e| format!("加载地图瓦片异常: {e}"))
}

/// Retries all previously failed map tiles and returns the cleared count.
#[tauri::command]
pub fn retry_failed_tiles() -> usize {
    shared_tile_cache().retry_failed()
}

/// Clears the on-disk map tile cache.
#[tauri::command]
pub fn clear_tile_cache(state: State<'_, AppState>) -> Result<(), String> {
    let removed = shared_tile_cache().clear_disk_cache();
    let mut core = state.lock().map_err(|_| "内部状态锁异常".to_string())?;
    core.push_log("info", format!("已清空地图瓦片缓存（清理 {removed} 个文件）"));
    Ok(())
}

/// Queries road network edges inside the given WGS-84 bounding box.
#[tauri::command]
pub fn get_road_edges(
    lat_min: f64,
    lon_min: f64,
    lat_max: f64,
    lon_max: f64,
) -> Vec<RoadEdgeDto> {
    let resp = get_road_edges_in_bbox(lat_min, lon_min, lat_max, lon_max, 2500);
    resp.edges
        .into_iter()
        .map(|e| RoadEdgeDto {
            lat1: e.start.lat,
            lon1: e.start.lon,
            lat2: e.end.lat,
            lon2: e.end.lon,
            kind: Some(e.highway),
        })
        .collect()
}

/// Refreshes OSM road tiles covering the current map viewport.
#[tauri::command]
pub async fn refresh_viewport_roads(
    state: State<'_, AppState>,
    lat_min: f64,
    lon_min: f64,
    lat_max: f64,
    lon_max: f64,
) -> Result<RefreshRoadsResponseDto, String> {
    let res = tokio::task::spawn_blocking(move || {
        snap_refresh_roads(lat_min, lon_min, lat_max, lon_max, true)
    })
    .await
    .map_err(|e| format!("刷新路网任务异常: {e}"))?;

    let mut core = state.lock().map_err(|_| "内部状态锁异常".to_string())?;
    let (ok, fallback, message) = if res.ok {
        core.rebuild_route_cache(true);
        let msg = format!(
            "已刷新视野路网（新增 {} 瓦片 · {} 条道路边）",
            res.fetched_tiles, res.edge_count
        );
        core.push_log("success", msg.clone());
        (true, false, msg)
    } else {
        let level = if res.fallback_mode { "info" } else { "warn" };
        core.push_log(level, format!("刷新路网未更新：{}", res.error));
        (false, res.fallback_mode, res.error)
    };
    Ok(RefreshRoadsResponseDto {
        state: core.app_state_dto(),
        ok,
        fallback,
        message,
    })
}

/// Persists UI theme, map layer, and AMap key preferences.
#[tauri::command]
pub fn save_ui_prefs(state: State<'_, AppState>, prefs: UiPrefsDto) -> Result<UiPrefsDto, String> {
    let mut core = state.lock().map_err(|_| "内部状态锁异常".to_string())?;
    core.ui_prefs.accent = prefs.accent.clone();
    core.ui_prefs.mode = if prefs.color_mode.eq_ignore_ascii_case("light") {
        "light".to_string()
    } else {
        "dark".to_string()
    };
    core.ui_prefs.tile_layer = match prefs.map_layer.as_str() {
        "dark" | "amap_dark" => "amap_dark".to_string(),
        "amap_vec" | "amap" => "amap_vec".to_string(),
        "amap_sat" => "amap_sat".to_string(),
        "osm" => "osm".to_string(),
        "offline" => "offline".to_string(),
        _ => "amap_dark".to_string(),
    };
    core.ui_prefs.show_road_overlay = prefs.show_roads;
    core.ui_prefs.follow_runner = prefs.follow_runner;
    core.ui_prefs.amap_key = prefs.amap_key.clone();
    core.ui_prefs.run_target_mode = if prefs.run_target_mode.eq_ignore_ascii_case("wechat_miniapp") {
        "wechat_miniapp".to_string()
    } else {
        "lepao_app".to_string()
    };
    core.ui_prefs.save()?;
    set_amap_key(&core.ui_prefs.amap_key);
    Ok(UiPrefsDto::from(&core.ui_prefs))
}

/// Clears all in-memory console log entries.
#[tauri::command]
pub fn clear_logs(state: State<'_, AppState>) -> Result<TickStateDto, String> {
    let mut core = state.lock().map_err(|_| "内部状态锁异常".to_string())?;
    core.logs.clear();
    Ok(core.tick_state_dto())
}
