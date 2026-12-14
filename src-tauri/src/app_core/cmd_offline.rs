//! Tauri IPC commands for offline region map pack estimation, background download, status polling, and cancellation.

use super::dto::{OfflineEstimateDto, OfflineJobStatusDto};
use crate::geo::LatLon;
use crate::tiles::{
    cancel_job, estimate, job_status, normalize_layer, shared_tile_cache, start_job,
    OfflineRequest, TileSource, WgsBbox, DEFAULT_RATE_PER_SEC, OFFLINE_Z_MAX, OFFLINE_Z_MIN,
};
use std::sync::Arc;

fn build_request(
    layers: Vec<String>,
    lat_min: f64,
    lon_min: f64,
    lat_max: f64,
    lon_max: f64,
    z_min: u32,
    z_max: u32,
    include_roads: bool,
) -> Result<OfflineRequest, String> {
    if z_min < OFFLINE_Z_MIN || z_max > OFFLINE_Z_MAX || z_min > z_max {
        return Err("层级需在 Z14~Z18 之间".to_string());
    }
    if !LatLon::new(lat_min, lon_min).is_valid()
        || !LatLon::new(lat_max, lon_max).is_valid()
        || lat_max <= lat_min
        || lon_max <= lon_min
    {
        return Err("框选范围坐标无效".to_string());
    }
    let mut normalized = Vec::new();
    for raw in layers {
        let Some(norm) = normalize_layer(&raw) else {
            continue;
        };
        if norm == "offline" {
            continue;
        }
        if !normalized.iter().any(|existing: &String| existing == norm) {
            normalized.push(norm.to_string());
        }
    }
    if normalized.is_empty() {
        return Err("请至少选择一个底图图层".to_string());
    }
    Ok(OfflineRequest {
        layers: normalized,
        bbox: WgsBbox {
            lat_min,
            lon_min,
            lat_max,
            lon_max,
        },
        z_min,
        z_max,
        include_roads,
    })
}

/// Estimates tile count, already-cached count, and approximate disk size for an offline map pack.
#[tauri::command]
pub async fn offline_download_estimate(
    layers: Vec<String>,
    lat_min: f64,
    lon_min: f64,
    lat_max: f64,
    lon_max: f64,
    z_min: u32,
    z_max: u32,
) -> Result<OfflineEstimateDto, String> {
    let req = build_request(layers, lat_min, lon_min, lat_max, lon_max, z_min, z_max, false)?;
    tokio::task::spawn_blocking(move || estimate(&req, shared_tile_cache()).into())
        .await
        .map_err(|e| format!("估算离线包异常: {e}"))
}

/// Starts a background offline tile (and optional road network) download job.
#[tauri::command]
pub async fn offline_download_start(
    layers: Vec<String>,
    lat_min: f64,
    lon_min: f64,
    lat_max: f64,
    lon_max: f64,
    z_min: u32,
    z_max: u32,
    include_roads: bool,
) -> Result<OfflineJobStatusDto, String> {
    let req = build_request(
        layers,
        lat_min,
        lon_min,
        lat_max,
        lon_max,
        z_min,
        z_max,
        include_roads,
    )?;
    tokio::task::spawn_blocking(move || {
        let src: Arc<dyn TileSource> = Arc::new(shared_tile_cache());
        start_job(req, src, DEFAULT_RATE_PER_SEC).map(Into::into)
    })
    .await
    .map_err(|e| format!("启动离线包下载异常: {e}"))?
}

/// Returns the current background offline download job status snapshot.
#[tauri::command]
pub fn offline_download_status() -> OfflineJobStatusDto {
    job_status().into()
}

/// Requests cancellation of the active offline download job and returns its latest status.
#[tauri::command]
pub fn offline_download_cancel() -> OfflineJobStatusDto {
    cancel_job().into()
}
