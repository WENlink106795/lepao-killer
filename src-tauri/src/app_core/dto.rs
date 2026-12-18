//! Frontend-aligned DTO structs with 1:1 `camelCase` JSON serialization matching `src/types.ts`.
//!
//! ## Coordinate & Schema Contract
//! - All `lat`/`lon` and `LatLon` fields are `WGS-84` by default.
//! - Fields in Mars coordinates are explicitly suffixed (`gcjLat`/`gcjLon`, `currentGcj`).
//! - Every struct uses `#[serde(rename_all = "camelCase")]` to match the TypeScript interfaces
//!   consumed by `invoke()` and browser-preview `mockInvoke()`.

use crate::campus::{CampusProfile, Landmark};
use crate::geo::LatLon;
use crate::pace_profile::{PaceConfig, PaceHistoryPoint, PaceStyle};
use crate::road_snap::DetourWarning;
use crate::storage::{FavoritePlace, RoutePresetInfo, UiPrefs};
use crate::tiles::{OfflineEstimate, OfflineJobStatus};
use serde::{Deserialize, Serialize};

/// Campus landmark point DTO.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LandmarkDto {
    pub id: String,
    pub name: String,
    pub category: String,
    pub lat: f64,
    pub lon: f64,
    pub gcj_lat: f64,
    pub gcj_lon: f64,
    pub note: String,
}

impl From<&Landmark> for LandmarkDto {
    fn from(l: &Landmark) -> Self {
        Self {
            id: l.id.clone(),
            name: l.name.clone(),
            category: l.category.clone(),
            lat: l.lat,
            lon: l.lon,
            gcj_lat: l.gcj_lat,
            gcj_lon: l.gcj_lon,
            note: l.note.clone(),
        }
    }
}

/// Active campus profile DTO.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CampusProfileDto {
    pub schema_version: u32,
    pub campus_id: String,
    pub campus_name: String,
    pub short_name: String,
    pub address: String,
    pub default_start: LatLon,
    pub stadium_anchors: Vec<LatLon>,
    pub bbox: [f64; 4],
    pub landmarks: Vec<LandmarkDto>,
}

impl From<&CampusProfile> for CampusProfileDto {
    fn from(c: &CampusProfile) -> Self {
        let bbox = c.bbox.unwrap_or([
            c.default_start[0] - 0.008,
            c.default_start[1] - 0.009,
            c.default_start[0] + 0.008,
            c.default_start[1] + 0.009,
        ]);
        Self {
            schema_version: c.schema_version,
            campus_id: c.campus_id.clone(),
            campus_name: c.campus_name.clone(),
            short_name: c.short_name.clone(),
            address: c.address.clone(),
            default_start: c.default_start_latlon(),
            stadium_anchors: c.stadium_anchors_latlon(),
            bbox,
            landmarks: c.landmarks.iter().map(LandmarkDto::from).collect(),
        }
    }
}

/// Saved favorite spot DTO.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FavoriteSpotDto {
    pub id: String,
    pub name: String,
    pub lat: f64,
    pub lon: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created_at: Option<String>,
}

impl From<&FavoritePlace> for FavoriteSpotDto {
    fn from(f: &FavoritePlace) -> Self {
        Self {
            id: f.id.clone(),
            name: f.name.clone(),
            lat: f.lat,
            lon: f.lon,
            created_at: None,
        }
    }
}

/// Place search result item DTO.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaceSearchResultDto {
    pub name: String,
    pub district: String,
    pub address: String,
    pub lat: f64,
    pub lon: f64,
    pub source: String,
}

/// Segment detour warning DTO.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DetourWarningDto {
    pub seg_idx: usize,
    pub direct_m: f64,
    pub snapped_m: f64,
    pub ratio: f64,
}

impl From<&DetourWarning> for DetourWarningDto {
    fn from(d: &DetourWarning) -> Self {
        Self {
            seg_idx: d.index,
            direct_m: d.raw_m,
            snapped_m: d.snapped_m,
            ratio: d.ratio,
        }
    }
}

/// Route inspection metrics DTO.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RouteInspectDto {
    pub point_count: usize,
    pub resolved_point_count: usize,
    pub lap_distance_m: f64,
    pub target_distance_m: f64,
    pub est_duration_s: f64,
    pub laps: f64,
    pub snap_source: String,
    pub detour_warnings: Vec<DetourWarningDto>,
}

/// Full route editing and preview state DTO.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RouteStateDto {
    pub mode: String,
    pub loop_type: String,
    pub snap_road: bool,
    pub anti_straight: bool,
    pub target_km: f64,
    pub waypoints: Vec<LatLon>,
    pub segment_snap: Vec<bool>,
    pub raw_polyline: Vec<LatLon>,
    pub resolved_polyline: Vec<LatLon>,
    pub stadium_inner_loop: Vec<LatLon>,
    pub stadium_outer_loop: Vec<LatLon>,
    pub detour_segments: Vec<DetourWarningDto>,
    pub snap_source: String,
    pub needs_online_snap: bool,
    pub can_undo: bool,
    pub can_redo: bool,
    pub route_sig: String,
    pub inspect: RouteInspectDto,
}

/// Pace variation configuration DTO.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PaceConfigDto {
    pub enabled: bool,
    pub min_pace_min: f64,
    pub max_pace_min: f64,
    pub style: PaceStyle,
    pub corner_slowdown: bool,
    pub jitter_ratio: f64,
}

impl From<&PaceConfig> for PaceConfigDto {
    fn from(c: &PaceConfig) -> Self {
        Self {
            enabled: c.enabled,
            min_pace_min: c.min_pace_min,
            max_pace_min: c.max_pace_min,
            style: c.style,
            corner_slowdown: c.corner_slowdown,
            jitter_ratio: c.jitter_ratio,
        }
    }
}

impl PaceConfigDto {
    /// Clamps and converts this DTO into a validated `PaceConfig`.
    pub(crate) fn into_pace_config(self, existing_seed: Option<u64>) -> PaceConfig {
        let min_p = if self.min_pace_min.is_finite() {
            self.min_pace_min.clamp(3.5, 10.5)
        } else {
            5.3333
        };
        let max_p = if self.max_pace_min.is_finite() {
            self.max_pace_min.clamp(3.5, 10.5)
        } else {
            6.6667
        };
        PaceConfig {
            enabled: self.enabled,
            min_pace_min: min_p.min(max_p),
            max_pace_min: min_p.max(max_p),
            style: self.style,
            corner_slowdown: self.corner_slowdown,
            jitter_ratio: if self.jitter_ratio.is_finite() {
                self.jitter_ratio.clamp(0.0, 0.25)
            } else {
                0.06
            },
            seed: existing_seed,
        }
    }
}

/// Pace history sample DTO for sparkline rendering.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PaceHistoryPointDto {
    pub t_s: f64,
    pub pace_s: f64,
    pub speed_ms: f64,
    pub phase: String,
}

impl From<&PaceHistoryPoint> for PaceHistoryPointDto {
    fn from(p: &PaceHistoryPoint) -> Self {
        Self {
            t_s: p.t_s,
            pace_s: p.pace_s,
            speed_ms: p.speed_ms,
            phase: p.phase.clone(),
        }
    }
}

/// Virtual simulation checkpoint DTO.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VirtualCheckpointDto {
    pub id: String,
    pub label: String,
    pub lat: f64,
    pub lon: f64,
    pub radius_m: f64,
    pub punched: bool,
}

/// Rejoin guide vector DTO when resuming off-route.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RejoinGuideDto {
    pub active: bool,
    pub from: LatLon,
    pub to: LatLon,
    pub distance_m: f64,
    pub route_edited: bool,
}

/// Map tile cache statistics DTO.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TileStatsDto {
    pub cached_count: u64,
    pub failed_count: u64,
    pub loading_count: u64,
    pub memory_count: u64,
}

/// Single map tile fetch response DTO.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TileFetchResultDto {
    pub data_url: Option<String>,
    pub from_cache: bool,
    pub failed: bool,
    pub status: String,
    pub retry_after_ms: u64,
}

/// Road network edge DTO for map overlay.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoadEdgeDto {
    pub lat1: f64,
    pub lon1: f64,
    pub lat2: f64,
    pub lon2: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
}

/// Road network source summary DTO.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoadSourceSummaryDto {
    pub label: String,
    pub edge_count: usize,
    pub source_type: String,
}

/// Response DTO for `refresh_viewport_roads`, carrying fallback state and message.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RefreshRoadsResponseDto {
    pub state: AppStateDto,
    pub ok: bool,
    pub fallback: bool,
    pub message: String,
}

/// Geolocation result DTO.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocateGpsResultDto {
    pub lat: f64,
    pub lon: f64,
    pub gcj_lat: f64,
    pub gcj_lon: f64,
    pub source: String,
    pub label: String,
    pub accuracy_m: Option<f64>,
}

/// Geolocation command response DTO containing updated `AppStateDto`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocateGpsResponseDto {
    pub location: LocateGpsResultDto,
    pub state: AppStateDto,
}

fn default_run_target_mode_dto() -> String {
    "lepao_app".to_string()
}

/// Persisted UI preferences DTO.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UiPrefsDto {
    pub accent: String,
    pub color_mode: String,
    pub map_layer: String,
    pub show_roads: bool,
    pub follow_runner: bool,
    pub amap_key: String,
    #[serde(default = "default_run_target_mode_dto")]
    pub run_target_mode: String,
}

impl From<&UiPrefs> for UiPrefsDto {
    fn from(u: &UiPrefs) -> Self {
        let map_layer = match u.tile_layer.as_str() {
            "amap_dark" | "dark" => "dark".to_string(),
            "amap_vec" | "amap" => "amap_vec".to_string(),
            "amap_sat" => "amap_sat".to_string(),
            "osm" => "osm".to_string(),
            "offline" => "offline".to_string(),
            _ => "dark".to_string(),
        };
        let color_mode = if u.mode.eq_ignore_ascii_case("light") {
            "light".to_string()
        } else {
            "dark".to_string()
        };
        let run_target_mode = if u.is_wechat_miniapp() {
            "wechat_miniapp".to_string()
        } else {
            "lepao_app".to_string()
        };
        Self {
            accent: u.accent.clone(),
            color_mode,
            map_layer,
            show_roads: u.show_road_overlay,
            follow_runner: u.follow_runner,
            amap_key: u.amap_key.clone(),
            run_target_mode,
        }
    }
}

/// MuMu12 emulator connection status DTO.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MumuStatusDto {
    pub connected: bool,
    pub offline_mode: bool,
    pub vm_index: u32,
    pub instance_name: String,
    pub android_version: String,
    pub app_version: String,
    pub message: String,
}

/// Single preflight check item DTO.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreflightCheckItemDto {
    pub id: String,
    pub label: String,
    pub status: String,
    pub detail: String,
}

/// Full environment preflight report DTO.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreflightReportDto {
    pub ok: bool,
    pub vm_index: u32,
    pub android_version: String,
    pub app_version: String,
    pub items: Vec<PreflightCheckItemDto>,
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
}

/// Provisioning action outcome DTO.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProvisionActionResultDto {
    pub ok: bool,
    pub title: String,
    pub detail: String,
    pub logs: Vec<String>,
}

/// Console log entry DTO.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LogEntryDto {
    pub id: u64,
    pub time: String,
    pub level: String,
    pub message: String,
}

/// Real-time motion & telemetry tick DTO.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TickStateDto {
    pub connected: bool,
    pub sim_mode: bool,
    pub sim_speed_multiplier: f64,
    pub sim_alert: String,
    pub running: bool,
    pub cruise_active: bool,
    pub has_checkpoint: bool,
    pub paused_at_checkpoint: bool,
    pub route_edited_since_pause: bool,
    pub current_pos: LatLon,
    pub current_gcj: LatLon,
    pub heading_deg: f64,
    pub speed_ms: f64,
    pub pace_s_per_km: f64,
    pub pace_str: String,
    pub cadence_spm: f64,
    pub distance_km: f64,
    pub target_km: f64,
    pub elapsed_s: f64,
    pub eta_s: f64,
    pub cp_done: u32,
    pub cp_total: u32,
    pub guard_state: String,
    pub guard_label: String,
    pub pace_phase: String,
    pub pace_history: Vec<PaceHistoryPointDto>,
    pub trail: Vec<LatLon>,
    pub rejoin_guide: Option<RejoinGuideDto>,
    pub checkpoints: Vec<VirtualCheckpointDto>,
    pub tile_stats: TileStatsDto,
    pub mumu: MumuStatusDto,
    pub logs: Vec<LogEntryDto>,
}

/// Complete application snapshot DTO returned on init and major mutations.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppStateDto {
    pub campus: CampusProfileDto,
    pub start_pos: LatLon,
    pub favorites: Vec<FavoriteSpotDto>,
    pub presets: Vec<RoutePresetInfo>,
    pub route: RouteStateDto,
    pub pace_config: PaceConfigDto,
    pub natural_sway: bool,
    pub hold_joystick: bool,
    pub ui_prefs: UiPrefsDto,
    pub road_summary: RoadSourceSummaryDto,
    pub tick: TickStateDto,
}

/// Offline region map pack pre-download estimate DTO.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OfflineEstimateDto {
    pub total: usize,
    pub cached: usize,
    pub to_download: usize,
    pub est_bytes: u64,
    pub over_limit: bool,
    pub limit: usize,
}

impl From<OfflineEstimate> for OfflineEstimateDto {
    fn from(e: OfflineEstimate) -> Self {
        Self {
            total: e.total,
            cached: e.cached,
            to_download: e.to_download,
            est_bytes: e.est_bytes,
            over_limit: e.over_limit,
            limit: e.limit,
        }
    }
}

/// Offline region map pack background download status DTO.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OfflineJobStatusDto {
    pub job_id: u64,
    pub state: String,
    pub total: usize,
    pub done: usize,
    pub skipped: usize,
    pub failed: usize,
    pub bytes: u64,
    pub roads_state: String,
    pub message: String,
    pub elapsed_ms: u64,
}

impl From<OfflineJobStatus> for OfflineJobStatusDto {
    fn from(s: OfflineJobStatus) -> Self {
        Self {
            job_id: s.job_id,
            state: s.state.as_str().to_string(),
            total: s.total,
            done: s.done,
            skipped: s.skipped,
            failed: s.failed,
            bytes: s.bytes,
            roads_state: s.roads_state.as_str().to_string(),
            message: s.message,
            elapsed_ms: s.elapsed_ms,
        }
    }
}

/// Single network endpoint reachability probe item DTO.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetProbeItemDto {
    pub id: String,
    pub label: String,
    pub ok: bool,
    pub latency_ms: Option<u64>,
    pub via_proxy: bool,
    pub counted: bool,
    pub note: String,
}

/// Aggregated network probe report DTO.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkReportDto {
    pub overall: String,
    pub proxy: Option<String>,
    pub force_direct: bool,
    pub items: Vec<NetProbeItemDto>,
    pub checked_at: String,
}

/// GitHub Release update check metadata DTO.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfoDto {
    pub current: String,
    pub latest: String,
    pub has_update: bool,
    pub published_at: String,
    pub notes: String,
    pub html_url: String,
    pub downloadable: bool,
}
