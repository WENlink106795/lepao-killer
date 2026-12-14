//! Tauri IPC commands for route editing, snapping, stadium6, presets, and track import/export.
//!
//! ## Non-Blocking IPC Contract
//! - `route_snap_online` snapshots waypoints under `Mutex<CoreState>`, drops the guard, runs
//!   `snap_polyline_detailed` (Overpass/OSRM HTTP) in `spawn_blocking`, then re-acquires the lock
//!   to apply the snapped result. File dialogs (`rfd`) likewise run in `spawn_blocking`.

use super::dto::RouteStateDto;
use super::state::{AppState, CoreState};
use crate::geo::{CoordSystem, LatLon};
use crate::road_snap::{prefetch_online_segments, snap_polyline_detailed};
use crate::routes::{LoopType, RouteDocument, RouteMode};
use crate::storage::RoutePresetInfo;
use tauri::State;

/// Appends a waypoint to the active route.
#[tauri::command]
pub fn route_add_point(state: State<'_, AppState>, lat: f64, lon: f64) -> Result<RouteStateDto, String> {
    let mut core = state.lock().map_err(|_| "内部状态锁异常".to_string())?;
    if core.route_doc.mode == RouteMode::Stadium {
        core.route_doc.set_mode(RouteMode::Polyline);
    }
    core.route_doc.add_point(lat, lon);
    core.rebuild_route_cache(true);
    Ok(core.route_state_dto())
}

/// Inserts a waypoint at `index`.
#[tauri::command]
pub fn route_insert_point(
    state: State<'_, AppState>,
    index: usize,
    lat: f64,
    lon: f64,
) -> Result<RouteStateDto, String> {
    let mut core = state.lock().map_err(|_| "内部状态锁异常".to_string())?;
    core.route_doc.insert_point(index, lat, lon);
    core.rebuild_route_cache(true);
    Ok(core.route_state_dto())
}

/// Moves an existing waypoint at `index` to `(lat, lon)`.
#[tauri::command]
pub fn route_move_point(
    state: State<'_, AppState>,
    index: usize,
    lat: f64,
    lon: f64,
    record_undo: bool,
) -> Result<RouteStateDto, String> {
    let mut core = state.lock().map_err(|_| "内部状态锁异常".to_string())?;
    core.route_doc.move_point(index, lat, lon, record_undo);
    core.rebuild_route_cache(true);
    Ok(core.route_state_dto())
}

/// Removes the waypoint at `index`.
#[tauri::command]
pub fn route_remove_point(state: State<'_, AppState>, index: usize) -> Result<RouteStateDto, String> {
    let mut core = state.lock().map_err(|_| "内部状态锁异常".to_string())?;
    core.route_doc.remove_point(index);
    core.rebuild_route_cache(true);
    Ok(core.route_state_dto())
}

/// Toggles road snapping on an individual route segment.
#[tauri::command]
pub fn route_toggle_segment_snap(
    state: State<'_, AppState>,
    seg_idx: usize,
) -> Result<RouteStateDto, String> {
    let mut core = state.lock().map_err(|_| "内部状态锁异常".to_string())?;
    core.route_doc.toggle_segment_snap(seg_idx)?;
    core.rebuild_route_cache(true);
    Ok(core.route_state_dto())
}

/// Undoes the last route edit.
#[tauri::command]
pub fn route_undo(state: State<'_, AppState>) -> Result<RouteStateDto, String> {
    let mut core = state.lock().map_err(|_| "内部状态锁异常".to_string())?;
    if core.route_doc.undo() {
        core.rebuild_route_cache(true);
    }
    Ok(core.route_state_dto())
}

/// Redoes the previously undone route edit.
#[tauri::command]
pub fn route_redo(state: State<'_, AppState>) -> Result<RouteStateDto, String> {
    let mut core = state.lock().map_err(|_| "内部状态锁异常".to_string())?;
    if core.route_doc.redo() {
        core.rebuild_route_cache(true);
    }
    Ok(core.route_state_dto())
}

/// Clears all waypoints and resets mode to polyline.
#[tauri::command]
pub fn route_clear(state: State<'_, AppState>) -> Result<RouteStateDto, String> {
    let mut core = state.lock().map_err(|_| "内部状态锁异常".to_string())?;
    core.route_doc.clear_to_polyline();
    core.rebuild_route_cache(true);
    Ok(core.route_state_dto())
}

/// Updates route mode, loop type, snapping flags, and target distance.
#[tauri::command]
pub fn route_set_options(
    state: State<'_, AppState>,
    mode: String,
    loop_type: String,
    snap_road: bool,
    anti_straight: bool,
    target_km: f64,
) -> Result<RouteStateDto, String> {
    let parsed_mode = RouteMode::parse(&mode)?;
    let parsed_loop = LoopType::parse(&loop_type)?;

    let mut core = state.lock().map_err(|_| "内部状态锁异常".to_string())?;
    core.route_doc.set_mode(parsed_mode);
    core.route_doc.set_loop_type(parsed_loop);
    if core.route_doc.snap_road != snap_road {
        core.route_doc.push_undo_snapshot();
        core.route_doc.snap_road = snap_road;
        core.route_doc.snapped_points = None;
        core.route_doc.detour_segments.clear();
        core.route_doc.snap_source = "none".to_string();
    }
    core.route_doc.anti_straight = anti_straight;
    if target_km.is_finite() && target_km > 0.0 {
        core.target_km = target_km.clamp(0.4, 30.0);
    }
    core.rebuild_route_cache(true);
    Ok(core.route_state_dto())
}

/// Snaps the current polyline against online/cached road networks.
#[tauri::command]
pub async fn route_snap_online(state: State<'_, AppState>) -> Result<RouteStateDto, String> {
    let (waypoints, closed, seg_snap, mode) = {
        let core = state.lock().map_err(|_| "内部状态锁异常".to_string())?;
        let closed = core.route_doc.loop_type == LoopType::Closed
            && core.route_doc.waypoints.len() >= 3;
        (
            core.route_doc.waypoints.clone(),
            closed,
            core.route_doc.segment_snap.clone(),
            core.route_doc.mode,
        )
    };

    if mode == RouteMode::Stadium || waypoints.len() < 2 {
        let core = state.lock().map_err(|_| "内部状态锁异常".to_string())?;
        return Ok(core.route_state_dto());
    }

    let snap_res = tokio::task::spawn_blocking(move || {
        snap_polyline_detailed(&waypoints, closed, Some(&seg_snap), true)
    })
    .await
    .map_err(|e| format!("在线道路吸附异常: {e}"))?;

    let mut core = state.lock().map_err(|_| "内部状态锁异常".to_string())?;
    let source_name = snap_res.source.clone();
    let pt_count = snap_res.points.len();
    core.route_doc.apply_snap_result(
        snap_res.points,
        snap_res.detour_segments,
        &snap_res.source,
    );
    core.rebuild_route_cache(true);
    core.push_log(
        "success",
        format!("已完成在线道路吸附（源：{source_name}，{pt_count} 点）"),
    );
    Ok(core.route_state_dto())
}

pub(crate) fn auto_snap_snapshot_matches(
    doc: &RouteDocument,
    wp: &[LatLon],
    ss: &[bool],
) -> bool {
    doc.waypoints == wp && doc.segment_snap == ss
}

/// 自动在线吸附：只有当后端当前路线仍与前端发来的快照一致时才应用，防止覆盖用户刚做的编辑。
#[tauri::command]
pub async fn route_auto_snap(
    state: State<'_, AppState>,
    expected_waypoints: Vec<LatLon>,
    expected_segment_snap: Vec<bool>,
) -> Result<RouteStateDto, String> {
    let (waypoints, closed, seg_snap) = {
        let core = state.lock().map_err(|_| "内部状态锁异常".to_string())?;
        if !auto_snap_snapshot_matches(&core.route_doc, &expected_waypoints, &expected_segment_snap)
            || !core.route_doc.snap_road
            || core.route_doc.mode == RouteMode::Stadium
            || core.route_doc.waypoints.len() < 2
        {
            return Ok(core.route_state_dto());
        }
        let closed = core.route_doc.loop_type == LoopType::Closed
            && core.route_doc.waypoints.len() >= 3;
        (
            core.route_doc.waypoints.clone(),
            closed,
            core.route_doc.segment_snap.clone(),
        )
    };

    let wp_run = waypoints.clone();
    let ss_run = seg_snap.clone();
    let snap_res = tokio::task::spawn_blocking(move || {
        prefetch_online_segments(&wp_run, closed, Some(&ss_run), 80.0);
        snap_polyline_detailed(&wp_run, closed, Some(&ss_run), true)
    })
    .await
    .map_err(|e| format!("自动在线吸附异常: {e}"))?;

    let mut core = state.lock().map_err(|_| "内部状态锁异常".to_string())?;
    if !auto_snap_snapshot_matches(&core.route_doc, &expected_waypoints, &expected_segment_snap)
        || !core.route_doc.snap_road
        || core.route_doc.mode == RouteMode::Stadium
        || core.route_doc.waypoints.len() < 2
    {
        return Ok(core.route_state_dto());
    }

    if snap_res.snapped_count > 0 {
        let source_name = snap_res.source.clone();
        let fallback_count = snap_res.fallback_count;
        core.route_doc.apply_snap_result_silent(
            snap_res.points,
            snap_res.detour_segments,
            &snap_res.source,
        );
        core.rebuild_route_cache(true);
        core.push_log(
            "success",
            format!("已自动在线贴路（源：{source_name}，直线兜底 {fallback_count} 段）"),
        );
    }
    Ok(core.route_state_dto())
}

/// Applies the 6-point stadium route from the active campus profile.
pub(crate) fn apply_route_load_stadium6(core: &mut CoreState) -> Result<RouteStateDto, String> {
    let anchors = core.campus.stadium_anchors_latlon();
    if anchors.len() != 6 {
        return Err("当前未导入包含 6 点操场坐标的校区侧载文件（.campus.json），请先在「设备与配置」导入校区文件或直接在地图点选路线。".to_string());
    }
    core.route_doc.set_mode(RouteMode::Stadium);
    core.route_doc
        .replace_points(anchors, Some(true), Some(true));
    core.rebuild_route_cache(true);
    let msg = format!("已载入「{}」6点标准操场轨迹", core.campus.short_name);
    core.push_log("success", msg);
    Ok(core.route_state_dto())
}

/// Loads the 6-point stadium route from the active campus profile.
#[tauri::command]
pub fn route_load_stadium6(state: State<'_, AppState>) -> Result<RouteStateDto, String> {
    let mut core = state.lock().map_err(|_| "内部状态锁异常".to_string())?;
    apply_route_load_stadium6(&mut core)
}

/// Saves the current route as a named preset.
#[tauri::command]
pub fn route_save_preset(
    state: State<'_, AppState>,
    name: String,
) -> Result<Vec<RoutePresetInfo>, String> {
    let mut core = state.lock().map_err(|_| "内部状态锁异常".to_string())?;
    let clean_name = if name.trim().is_empty() {
        format!("路线_{}", core.preset_store.list_routes().len() + 1)
    } else {
        name.trim().to_string()
    };
    let mut doc_clone = core.route_doc.clone();
    core.preset_store
        .save_route(&clean_name, &mut doc_clone, CoordSystem::Wgs84)?;
    core.route_doc.source_path = doc_clone.source_path;
    core.push_log("success", format!("已保存预设路线：{clean_name}"));
    Ok(core.preset_store.list_routes())
}

/// Loads a saved route preset from disk.
#[tauri::command]
pub fn route_load_preset(
    state: State<'_, AppState>,
    path: String,
) -> Result<RouteStateDto, String> {
    let mut core = state.lock().map_err(|_| "内部状态锁异常".to_string())?;
    let loaded = core.preset_store.load_route(&path)?;
    core.route_doc = loaded;
    core.rebuild_route_cache(true);
    core.push_log("info", format!("已载入预设路线：{path}"));
    Ok(core.route_state_dto())
}

/// Deletes a saved route preset from disk.
#[tauri::command]
pub fn route_delete_preset(
    state: State<'_, AppState>,
    path: String,
) -> Result<Vec<RoutePresetInfo>, String> {
    let mut core = state.lock().map_err(|_| "内部状态锁异常".to_string())?;
    core.preset_store.delete_route(&path)?;
    core.push_log("info", format!("已删除预设路线：{path}"));
    Ok(core.preset_store.list_routes())
}

/// Opens a file dialog to import a `track.json` route file.
#[tauri::command]
pub async fn route_import_dialog(
    state: State<'_, AppState>,
) -> Result<Option<RouteStateDto>, String> {
    let picked = tokio::task::spawn_blocking(|| {
        rfd::FileDialog::new()
            .set_title("导入轨迹文件 (track.json)")
            .add_filter("Track JSON", &["json"])
            .pick_file()
    })
    .await
    .map_err(|e| format!("导入弹窗异常: {e}"))?;

    let Some(path) = picked else {
        return Ok(None);
    };
    let loaded = RouteDocument::load_track_json(&path)?;
    let mut core = state.lock().map_err(|_| "内部状态锁异常".to_string())?;
    core.route_doc = loaded;
    core.rebuild_route_cache(true);
    core.push_log("success", format!("已导入轨迹：{}", path.display()));
    Ok(Some(core.route_state_dto()))
}

/// Opens a file dialog to export the current route as `track.json`.
#[tauri::command]
pub async fn route_export_dialog(state: State<'_, AppState>) -> Result<Option<String>, String> {
    let mut doc = {
        let core = state.lock().map_err(|_| "内部状态锁异常".to_string())?;
        core.route_doc.clone()
    };
    let picked = tokio::task::spawn_blocking(|| {
        rfd::FileDialog::new()
            .set_title("导出轨迹文件 (track.json)")
            .set_file_name("track.json")
            .add_filter("Track JSON", &["json"])
            .save_file()
    })
    .await
    .map_err(|e| format!("导出弹窗异常: {e}"))?;

    let Some(path) = picked else {
        return Ok(None);
    };
    doc.save_track_json(&path, CoordSystem::Wgs84, true, None)?;
    let path_str = path.to_string_lossy().to_string();
    if let Ok(mut core) = state.lock() {
        core.push_log("success", format!("已导出轨迹文件：{path_str}"));
    }
    Ok(Some(path_str))
}
