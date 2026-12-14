//! Road graph snapping, shortest-path A* routing (sideloaded campus roads + OSM/OSRM cache), and anti-straight naturalization.
//!
//! # 路网吸附与安全绕行契约
//! - **数据源优先级**：本地侧载园区路网（`campus`）> 本地磁盘瓦片缓存（`cache`）> 高德步行规划（需 Key）> 在线步行 OSRM（`routed-foot` 主源 / 演示服末位回退）> Overpass 多镜像竞速 / OSM 瓦片兜底。
//! - **双向图 A* 与绕行比预警**：A* 搜索受 `detour_limit_m` 上限约束防止跨区大绕路，且当吸附长度相对直线超过
//!   `1.45x` 时记录 `DetourWarning`，供前端提示用户切换对应分段的直连模式。
//! - **锁顺序不变量**：全局 `CACHE_STATE` `Mutex` 仅包裹内存哈希表查找/插入，严禁在持锁期间发起 HTTP 请求或文件 I/O。

mod amap_walk;
mod astar;
mod graph;
mod naturalize;
mod osm_cache;
mod osrm;
mod snapper;
#[cfg(test)]
mod tests;

pub use amap_walk::set_amap_key;
pub(crate) use amap_walk::amap_key;
pub use graph::{default_road_graph, RoadGraph};
pub use naturalize::naturalize_polyline;
pub(crate) use osm_cache::OVERPASS_MIRRORS;
pub use osm_cache::{
    clear_memory_cache, register_extra_road_graph, resolve_cache_dir, road_net_reachable_hint,
};
pub use snapper::{
    get_road_edges_in_bbox, get_road_edges_in_bbox_with_cache, get_road_source_summary,
    get_road_source_summary_with_cache, prefetch_online_segments, prefetch_roads_in_bbox,
    refresh_viewport_roads, refresh_viewport_roads_with_cache, snap_point_offline,
    snap_point_to_road, snap_point_to_road_with_cache, snap_polyline_detailed,
    snap_polyline_detailed_with_opts,
};

use crate::geo::LatLon;
use serde::{Deserialize, Serialize};

/// Warning emitted when a snapped road segment detours significantly beyond the straight line.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DetourWarning {
    pub index: usize,
    pub raw_m: f64,
    pub snapped_m: f64,
    pub ratio: f64,
    pub reason: String,
}

/// Detailed result of segment-level polyline road snapping.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SnapDetailedResult {
    pub points: Vec<LatLon>,
    pub source: String,
    pub detour_segments: Vec<DetourWarning>,
    pub snapped_count: usize,
    pub fallback_count: usize,
}

/// Result of snapping a single coordinate to the nearest road edge.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SnapPointResult {
    pub point: LatLon,
    pub source: String,
}

/// Preview segment of a road edge for map overlay rendering.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RoadEdgePreview {
    pub start: LatLon,
    pub end: LatLon,
    pub highway: String,
}

/// Road network edges and source summary for a viewport bounding box.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RoadEdgesResponse {
    pub edges: Vec<RoadEdgePreview>,
    pub sources: Vec<String>,
    pub node_count: usize,
    pub edge_count: usize,
}

/// Summary of local cached road sources near a query coordinate.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RoadSourceSummary {
    pub source: String,
    pub cache_dir: String,
    pub cached_tiles: usize,
    pub edge_count: usize,
}

/// Outcome of refreshing OSM/Overpass road tiles for a viewport.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RefreshRoadsResult {
    pub ok: bool,
    pub fallback_mode: bool,
    pub fetched_tiles: usize,
    pub edge_count: usize,
    pub source: String,
    pub error: String,
}

/// Outcome of batch-prefetching OSM road tiles across an offline region bounding box.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrefetchRoadsResult {
    pub fetched: usize,
    pub cached: usize,
    pub failed: usize,
    pub truncated: bool,
}

/// Projection of a query point onto a `RoadGraph` edge.
#[derive(Debug, Clone, Copy)]
pub struct EdgeProjection {
    pub dist_m: f64,
    pub edge_idx: usize,
    pub t: f64,
    pub projected: LatLon,
}

/// Diagnostic metadata returned by `RoadGraph::shortest_path_with_meta`.
#[derive(Debug, Clone, PartialEq)]
pub struct PathMeta {
    pub reason: String,
    pub path_len_m: Option<f64>,
    pub rejected_m: Option<f64>,
}
