//! Point/polyline road snapping, viewport road edge queries, and tile refresh.

use super::amap_walk::{amap_key, amap_walk_route};
use super::graph::RoadGraph;
use super::osm_cache::{
    bbox_overlaps, cache_state, cached_graphs_in_bbox, fetch_osm_tile, load_cached_tile,
    local_graphs_for_points, merge_graphs, resolve_cache_dir, tile_index, tiles_for_bbox,
    tiles_for_points,
};
use super::osrm::{osrm_nearest, osrm_route};
use super::{
    DetourWarning, PathMeta, PrefetchRoadsResult, RefreshRoadsResult, RoadEdgePreview,
    RoadEdgesResponse, RoadSourceSummary, SnapDetailedResult, SnapPointResult,
};
use crate::geo::{haversine_m, LatLon};
use std::collections::{HashSet, VecDeque};
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

const PREFETCH_ROADS_MAX_TILES: usize = 100;

const DEFAULT_MAX_SNAP_M: f64 = 80.0;
const DETOUR_WARN_RATIO: f64 = 1.45;

struct SegSnapOpts<'a> {
    max_snap_m: f64,
    use_online: bool,
    cache_path: &'a Path,
    allow_osm_fallback: bool,
}

/// Snap a single point offline using built-in + extra + disk-cached road graphs (never hits network).
pub fn snap_point_offline(lat: f64, lon: f64, max_dist_m: f64) -> SnapPointResult {
    snap_point_to_road_with_cache(lat, lon, max_dist_m, false, None)
}

/// Snap a single point to the nearest road (`use_online=false` strictly offline).
pub fn snap_point_to_road(lat: f64, lon: f64, max_dist_m: f64, use_online: bool) -> SnapPointResult {
    snap_point_to_road_with_cache(lat, lon, max_dist_m, use_online, None)
}

/// Snap a single point to the nearest road using an explicit disk cache directory.
pub fn snap_point_to_road_with_cache(
    lat: f64,
    lon: f64,
    max_dist_m: f64,
    use_online: bool,
    cache_dir: Option<&Path>,
) -> SnapPointResult {
    let pt = LatLon::new(lat, lon);
    if !pt.is_valid() || max_dist_m <= 0.0 {
        return SnapPointResult {
            point: pt,
            source: "none".to_string(),
        };
    }

    let cache_path = resolve_cache_dir(cache_dir);
    let mut best_local: Option<(f64, LatLon, String)> = None;
    for g in local_graphs_for_points(&[pt], &cache_path) {
        if let Some(hit) = g.nearest_edges(lat, lon, max_dist_m, 1).first() {
            if best_local.as_ref().map_or(true, |(d, _, _)| hit.dist_m < *d) {
                best_local = Some((hit.dist_m, hit.projected, g.source.clone()));
            }
        }
    }

    if let Some((dist, proj, ref src)) = best_local {
        if !use_online || dist <= 35.0 {
            return SnapPointResult {
                point: proj,
                source: src.clone(),
            };
        }
    }
    if !use_online {
        return SnapPointResult {
            point: pt,
            source: "none".to_string(),
        };
    }
    if let Some((proj, src)) = osrm_nearest(lat, lon, max_dist_m) {
        return SnapPointResult {
            point: proj,
            source: src,
        };
    }

    let (ilat, ilon) = tile_index(lat, lon);
    if load_cached_tile(&cache_path, ilat, ilon).is_none() {
        let (fetched, src_tag) = fetch_osm_tile(&cache_path, ilat, ilon);
        if let Some(hit) = fetched.as_ref().and_then(|fg| fg.nearest_edges(lat, lon, max_dist_m, 1).into_iter().next()) {
            if best_local.as_ref().map_or(true, |(d, _, _)| hit.dist_m < *d) {
                return SnapPointResult {
                    point: hit.projected,
                    source: src_tag.to_string(),
                };
            }
        }
    }

    match best_local {
        Some((_, proj, src)) => SnapPointResult { point: proj, source: src },
        None => SnapPointResult { point: pt, source: "none".to_string() },
    }
}

fn try_osm_fallback_segment(
    pa: LatLon,
    pb: LatLon,
    opts: &SegSnapOpts<'_>,
    mut graphs: Vec<Arc<RoadGraph>>,
) -> Option<(Vec<LatLon>, String, PathMeta)> {
    let mut online_tag = "osm";
    let mut did_fetch = false;
    for (ilat, ilon) in tiles_for_points(&[pa, pb]) {
        if let Some(cached) = load_cached_tile(opts.cache_path, ilat, ilon) {
            graphs.push(cached);
            continue;
        }
        let (fg, tag) = fetch_osm_tile(opts.cache_path, ilat, ilon);
        if let Some(g) = fg {
            graphs.push(g);
            online_tag = tag;
            did_fetch = true;
        }
    }
    if !did_fetch {
        return None;
    }
    let combined = merge_graphs(&graphs, online_tag)?;
    let (p, m) = combined.shortest_path_with_meta(pa, pb, opts.max_snap_m);
    p.map(|path| (path, online_tag.to_string(), m))
}

fn snap_single_segment(
    pa: LatLon,
    pb: LatLon,
    opts: &SegSnapOpts<'_>,
) -> (Option<Vec<LatLon>>, String, PathMeta) {
    let mut meta = PathMeta {
        reason: "none".to_string(),
        path_len_m: None,
        rejected_m: None,
    };

    let local_graphs = local_graphs_for_points(&[pa, pb], opts.cache_path);
    if let Some(merged_local) = merge_graphs(&local_graphs, "local") {
        let (p, m) = merged_local.shortest_path_with_meta(pa, pb, opts.max_snap_m);
        meta = m;
        if let Some(path) = p {
            let has_campus = local_graphs.iter().any(|g| {
                g.source == "campus"
                    && g.covers_point(pa.lat, pa.lon, 0.0015)
                    && g.covers_point(pb.lat, pb.lon, 0.0015)
            });
            let src = if has_campus { "campus" } else { "cache" }.to_string();
            return (Some(path), src, meta);
        }
    }

    if !opts.use_online {
        return (None, "none".to_string(), meta);
    }
    let ok_meta = || PathMeta {
        reason: "ok".to_string(),
        path_len_m: None,
        rejected_m: None,
    };
    if let Some(amap_path) = amap_walk_route(pa, pb, opts.max_snap_m) {
        return (Some(amap_path), "amap_walk".to_string(), ok_meta());
    }
    if let Some((osrm_path, osrm_src)) = osrm_route(pa, pb, opts.max_snap_m) {
        return (Some(osrm_path), osrm_src.to_string(), ok_meta());
    }
    if opts.allow_osm_fallback {
        if let Some((path, src, m)) = try_osm_fallback_segment(pa, pb, opts, local_graphs) {
            return (Some(path), src, m);
        }
    }
    (None, "none".to_string(), meta)
}

fn build_segments(points: &[LatLon], closed: bool) -> (Vec<(LatLon, LatLon)>, bool) {
    let is_closed = closed && points.len() >= 3;
    let mut segments: Vec<(LatLon, LatLon)> = points.windows(2).map(|w| (w[0], w[1])).collect();
    if is_closed {
        segments.push((*points.last().unwrap(), points[0]));
    }
    (segments, is_closed)
}

fn needs_online_for_segment(pa: LatLon, pb: LatLon, cache_path: &Path, max_snap_m: f64) -> bool {
    let local_graphs = local_graphs_for_points(&[pa, pb], cache_path);
    let Some(merged_local) = merge_graphs(&local_graphs, "local") else {
        return true;
    };
    merged_local
        .shortest_path_with_meta(pa, pb, max_snap_m)
        .0
        .is_none()
}

/// 对需要联网的分段（want_snap 且本地路网求不出路径）并发预热在线路由缓存，最多 4 个线程。
/// 预热只写 amap/osrm 内存缓存，不改变任何结果；之后再调用 snap_polyline_detailed(use_online=true) 会全部命中缓存。
pub fn prefetch_online_segments(
    points: &[LatLon],
    closed: bool,
    segment_snap_flags: Option<&[bool]>,
    max_snap_m: f64,
) {
    if points.len() < 2 {
        return;
    }
    let (segments, _) = build_segments(points, closed);
    let cache_path = resolve_cache_dir(None);
    let pending: VecDeque<(LatLon, LatLon)> = segments
        .into_iter()
        .enumerate()
        .filter(|&(idx, (pa, pb))| {
            let want_snap = segment_snap_flags
                .and_then(|f| f.get(idx).copied())
                .unwrap_or(true);
            want_snap && needs_online_for_segment(pa, pb, &cache_path, max_snap_m)
        })
        .map(|(_, seg)| seg)
        .collect();
    if pending.is_empty() {
        return;
    }

    let workers = pending.len().min(4);
    let queue = Mutex::new(pending);
    let has_amap = amap_key().is_some();
    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| loop {
                let next = {
                    let mut guard = queue.lock().unwrap_or_else(|e| e.into_inner());
                    guard.pop_front()
                };
                let Some((pa, pb)) = next else {
                    break;
                };
                if has_amap && amap_walk_route(pa, pb, max_snap_m).is_some() {
                    continue;
                }
                let _ = osrm_route(pa, pb, max_snap_m);
            });
        }
    });
}

/// Segment-level road snapping with per-segment snap/straight control and detour warnings.
pub fn snap_polyline_detailed(
    points: &[LatLon],
    closed: bool,
    segment_snap_flags: Option<&[bool]>,
    use_online: bool,
) -> SnapDetailedResult {
    snap_polyline_detailed_with_opts(
        points,
        closed,
        segment_snap_flags,
        use_online,
        DEFAULT_MAX_SNAP_M,
        true,
        None,
    )
}

/// Segment-level road snapping with configurable snap radius, OSM fallback, and cache directory.
pub fn snap_polyline_detailed_with_opts(
    points: &[LatLon],
    closed: bool,
    segment_snap_flags: Option<&[bool]>,
    use_online: bool,
    max_snap_m: f64,
    allow_osm_fallback: bool,
    cache_dir: Option<&Path>,
) -> SnapDetailedResult {
    if points.len() < 2 {
        return SnapDetailedResult {
            points: points.to_vec(),
            source: "none".to_string(),
            detour_segments: Vec::new(),
            snapped_count: 0,
            fallback_count: 0,
        };
    }

    let (segments, is_closed) = build_segments(points, closed);

    let cache_path = resolve_cache_dir(cache_dir);
    let opts = SegSnapOpts {
        max_snap_m,
        use_online,
        cache_path: &cache_path,
        allow_osm_fallback,
    };

    let mut out_pts: Vec<LatLon> = Vec::new();
    let mut detour_segments = Vec::new();
    let mut snapped_count = 0usize;
    let mut fallback_count = 0usize;
    let mut active_sources = HashSet::new();

    for (idx, &(pa, pb)) in segments.iter().enumerate() {
        let want_snap = segment_snap_flags.and_then(|f| f.get(idx).copied()).unwrap_or(true);
        let seg_path = if !want_snap {
            vec![pa, pb]
        } else {
            resolve_segment_path(
                idx,
                pa,
                pb,
                &opts,
                &mut snapped_count,
                &mut fallback_count,
                &mut active_sources,
                &mut detour_segments,
            )
        };
        append_deduped(&mut out_pts, seg_path);
    }

    if is_closed && out_pts.len() >= 3 {
        let first = out_pts[0];
        let last = *out_pts.last().unwrap();
        if haversine_m(first.lat, first.lon, last.lat, last.lon) < 0.5 {
            let _popped = out_pts.pop();
        }
    }

    let source = match active_sources.len() {
        0 => "none".to_string(),
        1 => active_sources.into_iter().next().unwrap(),
        _ => "mixed".to_string(),
    };
    SnapDetailedResult {
        points: out_pts,
        source,
        detour_segments,
        snapped_count,
        fallback_count,
    }
}

#[allow(clippy::too_many_arguments)]
fn resolve_segment_path(
    idx: usize,
    pa: LatLon,
    pb: LatLon,
    opts: &SegSnapOpts<'_>,
    snapped_count: &mut usize,
    fallback_count: &mut usize,
    active_sources: &mut HashSet<String>,
    detours: &mut Vec<DetourWarning>,
) -> Vec<LatLon> {
    let raw_m = haversine_m(pa.lat, pa.lon, pb.lat, pb.lon);
    let (maybe_path, seg_source, meta) = snap_single_segment(pa, pb, opts);
    let Some(path) = maybe_path else {
        *fallback_count += 1;
        if meta.reason == "detour_limit_exceeded" {
            let rej_m = meta.rejected_m.unwrap_or(raw_m);
            detours.push(DetourWarning {
                index: idx,
                raw_m: (raw_m * 100.0).round() / 100.0,
                snapped_m: (rej_m * 100.0).round() / 100.0,
                ratio: ((rej_m / raw_m.max(1.0)) * 1000.0).round() / 1000.0,
                reason: "detour_limit_exceeded".to_string(),
            });
        }
        return vec![pa, pb];
    };

    *snapped_count += 1;
    let _ins = active_sources.insert(seg_source);
    let snapped_m: f64 = path
        .windows(2)
        .map(|w| haversine_m(w[0].lat, w[0].lon, w[1].lat, w[1].lon))
        .sum();
    let ratio = if raw_m > 1.0 { snapped_m / raw_m } else { 1.0 };
    if raw_m >= 8.0 && (snapped_m - raw_m) >= 5.0 && ratio > DETOUR_WARN_RATIO {
        detours.push(DetourWarning {
            index: idx,
            raw_m: (raw_m * 100.0).round() / 100.0,
            snapped_m: (snapped_m * 100.0).round() / 100.0,
            ratio: (ratio * 1000.0).round() / 1000.0,
            reason: "high_detour".to_string(),
        });
    }
    path
}

fn append_deduped(out_pts: &mut Vec<LatLon>, seg_path: Vec<LatLon>) {
    for pt in seg_path {
        let should_push = out_pts
            .last()
            .map_or(true, |last| haversine_m(last.lat, last.lon, pt.lat, pt.lon) >= 0.3);
        if should_push {
            out_pts.push(pt);
        }
    }
}

/// Extract road edges intersecting the viewport bounding box from local/cached road graphs (never hits network).
pub fn get_road_edges_in_bbox(
    lat_min: f64,
    lon_min: f64,
    lat_max: f64,
    lon_max: f64,
    max_edges: usize,
) -> RoadEdgesResponse {
    get_road_edges_in_bbox_with_cache(lat_min, lon_min, lat_max, lon_max, max_edges, None)
}

/// Extract road edges intersecting the viewport bounding box using an explicit cache directory.
pub fn get_road_edges_in_bbox_with_cache(
    lat_min: f64,
    lon_min: f64,
    lat_max: f64,
    lon_max: f64,
    max_edges: usize,
    cache_dir: Option<&Path>,
) -> RoadEdgesResponse {
    let (lat_lo, lat_hi) = (lat_min.min(lat_max), lat_min.max(lat_max));
    let (lon_lo, lon_hi) = (lon_min.min(lon_max), lon_min.max(lon_max));
    if !LatLon::new(lat_lo, lon_lo).is_valid() || !LatLon::new(lat_hi, lon_hi).is_valid() {
        return RoadEdgesResponse {
            edges: Vec::new(),
            sources: Vec::new(),
            node_count: 0,
            edge_count: 0,
        };
    }

    let cache_path = resolve_cache_dir(cache_dir);
    let target_bbox = [lat_lo, lon_lo, lat_hi, lon_hi];
    let graphs = cached_graphs_in_bbox(target_bbox, &cache_path);

    let mut edges_out = Vec::new();
    let mut seen_edges = HashSet::new();
    let mut used_nodes = HashSet::new();
    let mut sources = Vec::new();
    let mut seen_sources = HashSet::new();

    'outer: for g in graphs {
        let mut contributed = false;
        for edge in g.edges.iter().filter(|e| bbox_overlaps(e.bbox, target_bbox)) {
            let (p1, p2) = (g.nodes[edge.u], g.nodes[edge.v]);
            let k1 = ((p1.lat * 1e6).round() as i64, (p1.lon * 1e6).round() as i64);
            let k2 = ((p2.lat * 1e6).round() as i64, (p2.lon * 1e6).round() as i64);
            let canon = if k1 <= k2 { (k1, k2) } else { (k2, k1) };
            if !seen_edges.insert(canon) {
                continue;
            }
            edges_out.push(RoadEdgePreview {
                start: p1,
                end: p2,
                highway: edge.highway.clone(),
            });
            let _n1 = used_nodes.insert(k1);
            let _n2 = used_nodes.insert(k2);
            contributed = true;
            if max_edges > 0 && edges_out.len() >= max_edges {
                if seen_sources.insert(g.source.clone()) {
                    sources.push(g.source.clone());
                }
                break 'outer;
            }
        }
        if contributed && seen_sources.insert(g.source.clone()) {
            sources.push(g.source.clone());
        }
    }

    let edge_count = edges_out.len();
    RoadEdgesResponse {
        edges: edges_out,
        sources,
        node_count: used_nodes.len(),
        edge_count,
    }
}

/// Summarize currently available local road network sources and edge count near `(lat, lon)`.
pub fn get_road_source_summary(lat: f64, lon: f64) -> RoadSourceSummary {
    get_road_source_summary_with_cache(lat, lon, None)
}

/// Summarize local road network sources near `(lat, lon)` using an explicit cache directory.
pub fn get_road_source_summary_with_cache(
    lat: f64,
    lon: f64,
    cache_dir: Option<&Path>,
) -> RoadSourceSummary {
    let cache_path = resolve_cache_dir(cache_dir);
    let cached_tiles = if cache_path.is_dir() {
        fs::read_dir(&cache_path)
            .map(|entries| {
                entries
                    .flatten()
                    .filter(|e| {
                        let s = e.file_name();
                        let n = s.to_string_lossy();
                        n.starts_with("osm_tile_") && n.ends_with(".json")
                    })
                    .count()
            })
            .unwrap_or(0)
    } else {
        0
    };

    let pt = LatLon::new(lat, lon);
    if !pt.is_valid() {
        return RoadSourceSummary {
            source: "none".to_string(),
            cache_dir: cache_path.to_string_lossy().to_string(),
            cached_tiles,
            edge_count: 0,
        };
    }

    let mut source = "none".to_string();
    let mut edge_count = 0usize;
    for g in local_graphs_for_points(&[pt], &cache_path) {
        edge_count += g.edge_count();
        if g.source == "campus" {
            source = "campus".to_string();
        } else if source == "none" {
            source = g.source.clone();
        }
    }

    RoadSourceSummary {
        source,
        cache_dir: cache_path.to_string_lossy().to_string(),
        cached_tiles,
        edge_count,
    }
}

/// Download or refresh OSM road tiles inside the viewport bounding box (capped at 4 tiles).
pub fn refresh_viewport_roads(
    lat_min: f64,
    lon_min: f64,
    lat_max: f64,
    lon_max: f64,
    force: bool,
) -> RefreshRoadsResult {
    refresh_viewport_roads_with_cache(lat_min, lon_min, lat_max, lon_max, force, None)
}

/// Download or refresh OSM road tiles inside the viewport bounding box using an explicit cache directory.
pub fn refresh_viewport_roads_with_cache(
    lat_min: f64,
    lon_min: f64,
    lat_max: f64,
    lon_max: f64,
    force: bool,
    cache_dir: Option<&Path>,
) -> RefreshRoadsResult {
    let (lat_lo, lat_hi) = (lat_min.min(lat_max), lat_min.max(lat_max));
    let (lon_lo, lon_hi) = (lon_min.min(lon_max), lon_min.max(lon_max));
    if !LatLon::new(lat_lo, lon_lo).is_valid() || !LatLon::new(lat_hi, lon_hi).is_valid() {
        return RefreshRoadsResult {
            ok: false,
            fallback_mode: false,
            fetched_tiles: 0,
            edge_count: 0,
            source: "none".to_string(),
            error: "视野坐标无效".to_string(),
        };
    }
    if (lat_hi - lat_lo) > 0.15 || (lon_hi - lon_lo) > 0.15 {
        return RefreshRoadsResult {
            ok: false,
            fallback_mode: false,
            fetched_tiles: 0,
            edge_count: 0,
            source: "none".to_string(),
            error: "视野范围过大，请放大地图后再刷新路网".to_string(),
        };
    }

    let cache_path = resolve_cache_dir(cache_dir);
    if force {
        if let Ok(mut guard) = cache_state().lock() {
            guard.net_unreachable_until = None;
        }
    }
    let mut fetched_tiles = 0usize;
    let mut last_source = "none".to_string();

    for (ilat, ilon) in tiles_for_bbox(lat_lo, lon_lo, lat_hi, lon_hi, 4) {
        let key = (cache_path.to_string_lossy().to_string(), ilat, ilon);
        if force {
            if let Ok(mut guard) = cache_state().lock() {
                let _rem = guard.tile_fail_cache.remove(&key);
            }
        } else if let Some(cached) = load_cached_tile(&cache_path, ilat, ilon) {
            if last_source == "none" {
                last_source = cached.source.clone();
            }
            continue;
        }
        let (fg, src_tag) = fetch_osm_tile(&cache_path, ilat, ilon);
        if fg.is_some() {
            fetched_tiles += 1;
            last_source = src_tag.to_string();
        }
    }

    let summary = get_road_edges_in_bbox_with_cache(lat_lo, lon_lo, lat_hi, lon_hi, 0, Some(&cache_path));
    if fetched_tiles > 0 {
        return RefreshRoadsResult {
            ok: true,
            fallback_mode: false,
            fetched_tiles,
            edge_count: summary.edge_count,
            source: last_source,
            error: String::new(),
        };
    }
    if !force && !summary.sources.is_empty() {
        return RefreshRoadsResult {
            ok: true,
            fallback_mode: false,
            fetched_tiles: 0,
            edge_count: summary.edge_count,
            source: summary.sources[0].clone(),
            error: String::new(),
        };
    }

    RefreshRoadsResult {
        ok: false,
        fallback_mode: true,
        fetched_tiles: 0,
        edge_count: summary.edge_count,
        source: summary.sources.first().cloned().unwrap_or_else(|| "none".to_string()),
        error: "当前网络无法下载 OSM 路网，已改用逐段步行路由吸附（大陆直连较慢，可开启代理软件优化）".to_string(),
    }
}

/// 按 0.01° 路网瓦片遍历 bbox 并下载（复用 `fetch_osm_tile`，内部已是 Overpass 多镜像竞速）。
/// 最多 100 块，超出时优先离中心近的，并置 `truncated = true`。每块之间检查 `cancel`。
pub fn prefetch_roads_in_bbox(
    lat_min: f64,
    lon_min: f64,
    lat_max: f64,
    lon_max: f64,
    cancel: &AtomicBool,
) -> PrefetchRoadsResult {
    let (lat_lo, lat_hi) = (lat_min.min(lat_max), lat_min.max(lat_max));
    let (lon_lo, lon_hi) = (lon_min.min(lon_max), lon_min.max(lon_max));
    if !LatLon::new(lat_lo, lon_lo).is_valid() || !LatLon::new(lat_hi, lon_hi).is_valid() {
        return PrefetchRoadsResult {
            fetched: 0,
            cached: 0,
            failed: 0,
            truncated: false,
        };
    }

    let (ilat0, ilon0) = tile_index(lat_lo, lon_lo);
    let (ilat1, ilon1) = tile_index(lat_hi, lon_hi);
    let span_lat = (ilat1 - ilat0 + 1).max(0) as u64;
    let span_lon = (ilon1 - ilon0 + 1).max(0) as u64;
    let truncated = span_lat.saturating_mul(span_lon) > PREFETCH_ROADS_MAX_TILES as u64;

    let tiles = tiles_for_bbox(lat_lo, lon_lo, lat_hi, lon_hi, PREFETCH_ROADS_MAX_TILES);
    let cache_path = resolve_cache_dir(None);
    let mut fetched = 0usize;
    let mut cached = 0usize;
    let mut failed = 0usize;

    for (ilat, ilon) in tiles {
        if cancel.load(Ordering::Acquire) {
            break;
        }
        if load_cached_tile(&cache_path, ilat, ilon).is_some() {
            cached += 1;
            continue;
        }
        let (fg, _src_tag) = fetch_osm_tile(&cache_path, ilat, ilon);
        if fg.is_some() {
            fetched += 1;
        } else {
            failed += 1;
        }
    }

    PrefetchRoadsResult {
        fetched,
        cached,
        failed,
        truncated,
    }
}
