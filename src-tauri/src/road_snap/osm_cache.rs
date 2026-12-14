//! OSM/Overpass road tile fetcher, disk/memory tile cache, and sideloaded campus graph registry.

use super::graph::{graph_from_json_value, is_excluded_highway, RawWay, RoadGraph};
use crate::geo::LatLon;
use crate::net::{self, NetRoute};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

const TILE_STEP_DEG: f64 = 0.01;
const TILE_MARGIN_DEG: f64 = 0.002;
const OSM_TIMEOUT_S: u64 = 12;
const OVERPASS_CONNECT_S: u64 = 3;
const OVERPASS_TOTAL_S: u64 = 20;
const OVERPASS_SERVER_TIMEOUT_S: u64 = 25;
const TILE_FAIL_COOLDOWN_S: f64 = 60.0;
const ROAD_NET_UNREACHABLE_COOLDOWN_S: u64 = 120;

const OSM_MAP_API_URL: &str = "https://api.openstreetmap.org/api/0.6/map.json";
pub(crate) const OVERPASS_MIRRORS: &[&str] = &[
    "https://overpass-api.de/api/interpreter",
    "https://overpass.kumi.systems/api/interpreter",
    "https://maps.mail.ru/osm/tools/overpass/api/interpreter",
    "https://overpass.private.coffee/api/interpreter",
];

pub(crate) struct RoadCacheState {
    pub(crate) extra_graphs: HashMap<String, Arc<RoadGraph>>,
    pub(crate) tile_mem_cache: HashMap<(String, i32, i32), Option<Arc<RoadGraph>>>,
    pub(crate) tile_fail_cache: HashMap<(String, i32, i32), Instant>,
    pub(crate) osrm_nearest_cache: HashMap<(i64, i64, i64), Option<(LatLon, String)>>,
    pub(crate) osrm_route_cache: HashMap<(i64, i64, i64, i64, i64), Option<(Vec<LatLon>, &'static str)>>,
    pub(crate) amap_route_cache: HashMap<(i64, i64, i64, i64, i64), Option<Vec<LatLon>>>,
    pub(crate) net_unreachable_until: Option<Instant>,
}

impl RoadCacheState {
    fn new() -> Self {
        Self {
            extra_graphs: HashMap::new(),
            tile_mem_cache: HashMap::new(),
            tile_fail_cache: HashMap::new(),
            osrm_nearest_cache: HashMap::new(),
            osrm_route_cache: HashMap::new(),
            amap_route_cache: HashMap::new(),
            net_unreachable_until: None,
        }
    }
}

static CACHE_STATE: OnceLock<Mutex<RoadCacheState>> = OnceLock::new();

pub(crate) fn cache_state() -> &'static Mutex<RoadCacheState> {
    CACHE_STATE.get_or_init(|| Mutex::new(RoadCacheState::new()))
}

/// Clear in-memory road caches (used in unit tests for isolation).
pub fn clear_memory_cache() {
    if let Ok(mut guard) = cache_state().lock() {
        guard.extra_graphs.clear();
        guard.tile_mem_cache.clear();
        guard.tile_fail_cache.clear();
        guard.osrm_nearest_cache.clear();
        guard.osrm_route_cache.clear();
        guard.amap_route_cache.clear();
        guard.net_unreachable_until = None;
    }
}

/// Return `false` if all Overpass mirrors and OSM API recently failed with connect/timeout errors.
pub fn road_net_reachable_hint() -> bool {
    cache_state()
        .lock()
        .map(|g| g.net_unreachable_until.map_or(true, |u| Instant::now() >= u))
        .unwrap_or(true)
}

/// Resolve road tile disk cache directory: explicit `cache_dir` > `LEPAO_ROAD_CACHE_DIR` > `~/.cache/lepao-killer/roads`.
pub fn resolve_cache_dir(cache_dir: Option<&Path>) -> PathBuf {
    if let Some(dir) = cache_dir.filter(|d| !d.as_os_str().is_empty()) {
        return dir.to_path_buf();
    }
    if let Ok(env_dir) = std::env::var("LEPAO_ROAD_CACHE_DIR") {
        let trimmed = env_dir.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    if let Some(base) = directories::BaseDirs::new() {
        return base.home_dir().join(".cache").join("lepao-killer").join("roads");
    }
    if let Ok(home) = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")) {
        return PathBuf::from(home).join(".cache").join("lepao-killer").join("roads");
    }
    PathBuf::from(".cache").join("lepao-killer").join("roads")
}

fn collect_osm_element(
    el: &Value,
    raw_nodes: &mut HashMap<String, LatLon>,
    raw_ways: &mut Vec<RawWay>,
) {
    let Some(obj) = el.as_object() else {
        return;
    };
    match obj.get("type").and_then(|v| v.as_str()) {
        Some("node") => {
            let id_str = obj.get("id").and_then(|v| {
                v.as_i64().map(|n| n.to_string()).or_else(|| v.as_str().map(str::to_string))
            });
            if let (Some(id), Some(lat), Some(lon)) = (
                id_str,
                obj.get("lat").and_then(|v| v.as_f64()),
                obj.get("lon").and_then(|v| v.as_f64()),
            ) {
                let pt = LatLon::new(lat, lon);
                if pt.is_valid() {
                    let _prev = raw_nodes.insert(id, pt);
                }
            }
        }
        Some("way") => {
            let Some(tags) = obj.get("tags").and_then(|v| v.as_object()) else {
                return;
            };
            let hw = tags
                .get("highway")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase();
            if hw.is_empty() || is_excluded_highway(&hw) {
                return;
            }
            let way_id = obj.get("id").and_then(|v| v.as_i64()).unwrap_or(0);
            let name = tags.get("name").and_then(|v| v.as_str()).map(str::to_string);
            let nodes = obj
                .get("nodes")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|x| x.as_str().map(str::to_string).or_else(|| x.as_i64().map(|n| n.to_string())))
                        .collect()
                })
                .unwrap_or_default();
            raw_ways.push(RawWay {
                id: way_id,
                highway: hw,
                name,
                nodes,
            });
        }
        _ => {}
    }
}

fn parse_osm_elements_to_json(elements: &[Value], bbox: [f64; 4], source: &str) -> Value {
    let mut raw_nodes: HashMap<String, LatLon> = HashMap::new();
    let mut raw_ways: Vec<RawWay> = Vec::new();
    for el in elements {
        collect_osm_element(el, &mut raw_nodes, &mut raw_ways);
    }

    let mut used = HashSet::new();
    let mut kept_ways = Vec::new();
    for w in &raw_ways {
        let nds: Vec<&str> = w
            .nodes
            .iter()
            .filter(|nid| raw_nodes.contains_key(*nid))
            .map(String::as_str)
            .collect();
        if nds.len() < 2 {
            continue;
        }
        for nid in &nds {
            let _ins = used.insert((*nid).to_string());
        }
        let mut w_obj = serde_json::Map::new();
        let _i1 = w_obj.insert("id".to_string(), Value::from(w.id));
        let _i2 = w_obj.insert("highway".to_string(), Value::from(w.highway.as_str()));
        let _i3 = w_obj.insert("nodes".to_string(), Value::from(nds));
        if let Some(ref nm) = w.name {
            let _i4 = w_obj.insert("name".to_string(), Value::from(nm.as_str()));
        }
        kept_ways.push(Value::Object(w_obj));
    }

    let mut sorted_used: Vec<String> = used.into_iter().collect();
    sorted_used.sort();
    let mut kept_nodes = serde_json::Map::new();
    for nid in sorted_used {
        if let Some(pt) = raw_nodes.get(&nid) {
            let r_lat = (pt.lat * 1e7).round() / 1e7;
            let r_lon = (pt.lon * 1e7).round() / 1e7;
            let _ins = kept_nodes.insert(nid, serde_json::json!([r_lat, r_lon]));
        }
    }

    serde_json::json!({
        "version": 1,
        "source": source,
        "bbox": bbox,
        "nodes": Value::Object(kept_nodes),
        "ways": Value::Array(kept_ways),
    })
}

/// Register an extra sideloaded campus road graph JSON file (idempotent by canonical path).
pub fn register_extra_road_graph(path: &Path) -> Result<usize, String> {
    let canonical = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let key = canonical.to_string_lossy().to_string();

    if let Ok(guard) = cache_state().lock() {
        if let Some(g) = guard.extra_graphs.get(&key) {
            return Ok(g.edge_count());
        }
    }

    let raw = fs::read_to_string(&canonical)
        .map_err(|e| format!("读取路网文件失败 {}: {e}", canonical.display()))?;
    let val: Value = serde_json::from_str(raw.trim_start_matches('\u{feff}'))
        .map_err(|e| format!("解析路网 JSON 失败: {e}"))?;
    let graph = graph_from_json_value(&val, "campus")
        .ok_or_else(|| "路网文件不包含有效道路边".to_string())?;
    let edges = graph.edge_count();
    let arc_g = Arc::new(graph);
    if let Ok(mut guard) = cache_state().lock() {
        let _prev = guard.extra_graphs.insert(key, arc_g);
    }
    Ok(edges)
}

#[inline]
pub(crate) fn tile_index(lat: f64, lon: f64) -> (i32, i32) {
    (
        (lat / TILE_STEP_DEG).floor() as i32,
        (lon / TILE_STEP_DEG).floor() as i32,
    )
}

#[inline]
fn tile_bbox(ilat: i32, ilon: i32) -> [f64; 4] {
    let lat0 = (ilat as f64) * TILE_STEP_DEG;
    let lon0 = (ilon as f64) * TILE_STEP_DEG;
    [
        ((lat0 - TILE_MARGIN_DEG) * 1e6).round() / 1e6,
        ((lon0 - TILE_MARGIN_DEG) * 1e6).round() / 1e6,
        ((lat0 + TILE_STEP_DEG + TILE_MARGIN_DEG) * 1e6).round() / 1e6,
        ((lon0 + TILE_STEP_DEG + TILE_MARGIN_DEG) * 1e6).round() / 1e6,
    ]
}

#[inline]
fn tile_path(cache_path: &Path, ilat: i32, ilon: i32) -> PathBuf {
    cache_path.join(format!("osm_tile_{ilat}_{ilon}.json"))
}

pub(crate) fn load_cached_tile(cache_path: &Path, ilat: i32, ilon: i32) -> Option<Arc<RoadGraph>> {
    let key = (cache_path.to_string_lossy().to_string(), ilat, ilon);
    if let Ok(guard) = cache_state().lock() {
        if let Some(cached) = guard.tile_mem_cache.get(&key) {
            return cached.clone();
        }
    }

    let fpath = tile_path(cache_path, ilat, ilon);
    let loaded = if fpath.is_file() {
        fs::read_to_string(&fpath)
            .ok()
            .and_then(|s| serde_json::from_str::<Value>(s.trim_start_matches('\u{feff}')).ok())
            .and_then(|v| graph_from_json_value(&v, "cache"))
            .map(Arc::new)
    } else {
        None
    };

    if let Ok(mut guard) = cache_state().lock() {
        let _prev = guard.tile_mem_cache.insert(key, loaded.clone());
    }
    loaded
}

fn save_tile_cache(
    cache_path: &Path,
    ilat: i32,
    ilon: i32,
    payload: &Value,
    source_tag: &str,
) -> Option<Arc<RoadGraph>> {
    let graph = graph_from_json_value(payload, source_tag).map(Arc::new);
    let key = (cache_path.to_string_lossy().to_string(), ilat, ilon);

    if let Ok(serialized) = serde_json::to_string(payload) {
        if fs::create_dir_all(cache_path).is_ok() {
            let fpath = tile_path(cache_path, ilat, ilon);
            let tmp = cache_path.join(format!("osm_tile_{ilat}_{ilon}.{}.tmp", std::process::id()));
            if fs::write(&tmp, serialized.as_bytes()).is_ok() {
                let _ren = fs::rename(&tmp, &fpath);
            }
            if tmp.exists() {
                let _rem = fs::remove_file(&tmp);
            }
        }
    }

    if let Ok(mut guard) = cache_state().lock() {
        let _p1 = guard.tile_mem_cache.insert(key.clone(), graph.clone());
        let _p2 = guard.tile_fail_cache.remove(&key);
    }
    graph
}

pub(crate) fn merge_graphs(graphs: &[Arc<RoadGraph>], source: &str) -> Option<RoadGraph> {
    let mut nodes: HashMap<String, LatLon> = HashMap::new();
    let mut ways: Vec<RawWay> = Vec::new();
    let mut seen_way_ids: HashSet<i64> = HashSet::new();

    for g in graphs.iter().filter(|g| !g.is_empty()) {
        for (idx, nid) in g.node_ids.iter().enumerate() {
            let _prev = nodes.insert(nid.clone(), g.nodes[idx]);
        }
        for w in &g.ways {
            if w.id != 0 && !seen_way_ids.insert(w.id) {
                continue;
            }
            ways.push(w.clone());
        }
    }

    if nodes.is_empty() || ways.is_empty() {
        return None;
    }
    let merged = RoadGraph::from_raw(nodes, ways, source);
    (!merged.is_empty()).then_some(merged)
}

pub(crate) fn tiles_for_points(pts: &[LatLon]) -> Vec<(i32, i32)> {
    if pts.is_empty() {
        return Vec::new();
    }
    let (mut min_lat, mut min_lon) = (f64::INFINITY, f64::INFINITY);
    let (mut max_lat, mut max_lon) = (f64::NEG_INFINITY, f64::NEG_INFINITY);
    for p in pts {
        min_lat = min_lat.min(p.lat);
        max_lat = max_lat.max(p.lat);
        min_lon = min_lon.min(p.lon);
        max_lon = max_lon.max(p.lon);
    }
    if (max_lat - min_lat) > 0.05 || (max_lon - min_lon) > 0.05 {
        return Vec::new();
    }
    let (ilat0, ilon0) = tile_index(min_lat, min_lon);
    let (ilat1, ilon1) = tile_index(max_lat, max_lon);
    let mut tiles = Vec::new();
    for ilat in ilat0..=ilat1 {
        for ilon in ilon0..=ilon1 {
            tiles.push((ilat, ilon));
            if tiles.len() >= 4 {
                return tiles;
            }
        }
    }
    tiles
}

pub(crate) fn tiles_for_bbox(
    lat_min: f64,
    lon_min: f64,
    lat_max: f64,
    lon_max: f64,
    max_tiles: usize,
) -> Vec<(i32, i32)> {
    let (ilat0, ilon0) = tile_index(lat_min, lon_min);
    let (ilat1, ilon1) = tile_index(lat_max, lon_max);
    let (c_lat, c_lon) = ((lat_min + lat_max) * 0.5, (lon_min + lon_max) * 0.5);
    let mut candidates = Vec::new();
    for ilat in ilat0..=ilat1 {
        for ilon in ilon0..=ilon1 {
            let t_lat = (ilat as f64 + 0.5) * TILE_STEP_DEG;
            let t_lon = (ilon as f64 + 0.5) * TILE_STEP_DEG;
            candidates.push(((t_lat - c_lat).powi(2) + (t_lon - c_lon).powi(2), ilat, ilon));
        }
    }
    candidates.sort_by(|a, b| a.0.total_cmp(&b.0));
    candidates.into_iter().take(max_tiles).map(|(_, la, lo)| (la, lo)).collect()
}

#[inline]
pub(crate) fn bbox_overlaps(a: [f64; 4], b: [f64; 4]) -> bool {
    !(a[2] < b[0] || a[0] > b[2] || a[3] < b[1] || a[1] > b[3])
}

pub(crate) fn local_graphs_for_points(pts: &[LatLon], cache_path: &Path) -> Vec<Arc<RoadGraph>> {
    let mut graphs = Vec::new();
    if let Ok(guard) = cache_state().lock() {
        for eg in guard.extra_graphs.values() {
            if pts.iter().any(|p| eg.covers_point(p.lat, p.lon, 0.0015)) {
                graphs.push(Arc::clone(eg));
            }
        }
    }
    let tile_graphs: Vec<Arc<RoadGraph>> = tiles_for_points(pts)
        .into_iter()
        .filter_map(|(ilat, ilon)| load_cached_tile(cache_path, ilat, ilon))
        .collect();
    if let Some(merged_tiles) = merge_graphs(&tile_graphs, "cache") {
        graphs.push(Arc::new(merged_tiles));
    }
    graphs
}

fn parse_tile_filename(name_str: &str) -> Option<(i32, i32)> {
    let stem = name_str.strip_prefix("osm_tile_")?.strip_suffix(".json")?;
    let mut parts = stem.split('_');
    let (a, b, None) = (parts.next()?, parts.next()?, parts.next()) else {
        return None;
    };
    Some((a.parse().ok()?, b.parse().ok()?))
}

pub(crate) fn cached_graphs_in_bbox(target_bbox: [f64; 4], cache_path: &Path) -> Vec<Arc<RoadGraph>> {
    let mut graphs = Vec::new();
    if let Ok(guard) = cache_state().lock() {
        for eg in guard.extra_graphs.values() {
            if !eg.is_empty() && bbox_overlaps(eg.bbox, target_bbox) {
                graphs.push(Arc::clone(eg));
            }
        }
    }

    let (ilat0, ilon0) = tile_index(target_bbox[0], target_bbox[1]);
    let (ilat1, ilon1) = tile_index(target_bbox[2], target_bbox[3]);
    let span_count = (ilat1 - ilat0 + 1).max(0) as i64 * (ilon1 - ilon0 + 1).max(0) as i64;
    let tile_coords: Vec<(i32, i32)> = if span_count <= 64 {
        (ilat0..=ilat1)
            .flat_map(|la| (ilon0..=ilon1).map(move |lo| (la, lo)))
            .collect()
    } else if let Ok(entries) = fs::read_dir(cache_path) {
        entries
            .flatten()
            .filter_map(|e| parse_tile_filename(&e.file_name().to_string_lossy()))
            .filter(|&(la, lo)| bbox_overlaps(tile_bbox(la, lo), target_bbox))
            .collect()
    } else {
        Vec::new()
    };

    for (ilat, ilon) in tile_coords {
        if let Some(g) = load_cached_tile(cache_path, ilat, ilon) {
            if !g.is_empty() && bbox_overlaps(g.bbox, target_bbox) {
                graphs.push(g);
            }
        }
    }
    graphs
}

pub(crate) fn build_overpass_query(bbox: [f64; 4]) -> String {
    format!(
        "[out:json][timeout:{OVERPASS_SERVER_TIMEOUT_S}];way[\"highway\"][\"highway\"!~\"motorway|motorway_link|trunk|trunk_link|construction|proposed\"]({:.6},{:.6},{:.6},{:.6});(._;>;);out body;",
        bbox[0], bbox[1], bbox[2], bbox[3]
    )
}

fn overpass_race_classified(query: &str) -> Result<(Vec<Value>, String), (String, bool)> {
    let clients = net::clients(NetRoute::ProxyFirst, OVERPASS_CONNECT_S, OVERPASS_TOTAL_S);
    if clients.is_empty() {
        return Err(("no http client".to_string(), false));
    }
    let query_owned = query.to_string();
    let res = net::block_on(async move {
        let mut set = tokio::task::JoinSet::new();
        for (client, _via_proxy) in clients {
            for &mirror in OVERPASS_MIRRORS {
                let c = client.clone();
                let q = query_owned.clone();
                let url = mirror.to_string();
                set.spawn(async move {
                    let resp = match c.post(&url).form(&[("data", q)]).send().await {
                        Ok(r) => r,
                        Err(e) => {
                            let is_net = e.is_connect() || e.is_timeout();
                            return Err((e.to_string(), is_net));
                        }
                    };
                    if !resp.status().is_success() {
                        return Err((format!("HTTP {}", resp.status()), false));
                    }
                    let val = match resp.json::<Value>().await {
                        Ok(v) => v,
                        Err(e) => {
                            let is_net = e.is_connect() || e.is_timeout();
                            return Err((e.to_string(), is_net));
                        }
                    };
                    let Some(elements) = val.get("elements").and_then(|v| v.as_array()).cloned() else {
                        return Err(("overpass response missing elements".to_string(), false));
                    };
                    let host = url
                        .trim_start_matches("https://")
                        .trim_start_matches("http://")
                        .split('/')
                        .next()
                        .unwrap_or("overpass")
                        .to_string();
                    Ok((elements, host))
                });
            }
        }

        let mut last_err = "overpass race failed".to_string();
        let mut all_net = true;
        let mut had_attempt = false;
        while let Some(joined) = set.join_next().await {
            had_attempt = true;
            match joined {
                Ok(Ok(hit)) => {
                    set.abort_all();
                    return Ok(Ok(hit));
                }
                Ok(Err((err, is_net))) => {
                    last_err = err;
                    all_net &= is_net;
                }
                Err(e) => {
                    last_err = e.to_string();
                    all_net = false;
                }
            }
        }
        Ok(Err((last_err, had_attempt && all_net)))
    });
    match res {
        Ok(inner) => inner,
        Err(e) => Err((e, false)),
    }
}

/// 并发请求所有 Overpass 镜像（每个镜像 × 每个可用客户端），取第一个返回合法 `elements` 数组的结果，其余立即 abort。
/// 返回 (elements, 命中的镜像 host)。
#[allow(dead_code)]
pub(crate) fn overpass_race(query: &str) -> Result<(Vec<Value>, String), String> {
    overpass_race_classified(query).map_err(|(e, _)| e)
}

fn fetch_osm_map_json(osm_url: String) -> Result<Vec<Value>, bool> {
    let clients = net::clients(NetRoute::ProxyFirst, 3, OSM_TIMEOUT_S);
    if clients.is_empty() {
        return Err(false);
    }
    let res = net::block_on(async move {
        let mut all_net = true;
        let mut had_attempt = false;
        for (client, _via_proxy) in clients {
            had_attempt = true;
            match client.get(&osm_url).send().await {
                Ok(resp) if resp.status().is_success() => match resp.json::<Value>().await {
                    Ok(val) => {
                        if let Some(els) = val.get("elements").and_then(|v| v.as_array()).cloned() {
                            return Ok(Ok(els));
                        }
                        all_net = false;
                    }
                    Err(e) => all_net &= e.is_connect() || e.is_timeout(),
                },
                Ok(_) => all_net = false,
                Err(e) => all_net &= e.is_connect() || e.is_timeout(),
            }
        }
        Ok(Err(had_attempt && all_net))
    });
    match res {
        Ok(inner) => inner,
        Err(_) => Err(false),
    }
}

pub(crate) fn fetch_osm_tile(
    cache_path: &Path,
    ilat: i32,
    ilon: i32,
) -> (Option<Arc<RoadGraph>>, &'static str) {
    let key = (cache_path.to_string_lossy().to_string(), ilat, ilon);
    if let Ok(guard) = cache_state().lock() {
        if guard
            .net_unreachable_until
            .is_some_and(|until| Instant::now() < until)
        {
            return (None, "none");
        }
        if guard
            .tile_fail_cache
            .get(&key)
            .is_some_and(|t| t.elapsed().as_secs_f64() < TILE_FAIL_COOLDOWN_S)
        {
            return (None, "none");
        }
    }

    let bbox = tile_bbox(ilat, ilon);
    let query = build_overpass_query(bbox);
    let ov_all_net = match overpass_race_classified(&query) {
        Ok((elements, _host)) => {
            let payload = parse_osm_elements_to_json(&elements, bbox, "overpass");
            if let Some(g) = save_tile_cache(cache_path, ilat, ilon, &payload, "overpass") {
                if let Ok(mut guard) = cache_state().lock() {
                    guard.net_unreachable_until = None;
                }
                return (Some(g), "overpass");
            }
            false
        }
        Err((_err, all_net)) => all_net,
    };

    let osm_url = format!(
        "{OSM_MAP_API_URL}?bbox={:.6},{:.6},{:.6},{:.6}",
        bbox[1], bbox[0], bbox[3], bbox[2]
    );
    let osm_all_net = match fetch_osm_map_json(osm_url) {
        Ok(elements) => {
            let payload = parse_osm_elements_to_json(&elements, bbox, "osm");
            if let Some(g) = save_tile_cache(cache_path, ilat, ilon, &payload, "osm") {
                if let Ok(mut guard) = cache_state().lock() {
                    guard.net_unreachable_until = None;
                }
                return (Some(g), "osm");
            }
            false
        }
        Err(all_net) => all_net,
    };

    if let Ok(mut guard) = cache_state().lock() {
        if ov_all_net && osm_all_net {
            guard.net_unreachable_until =
                Some(Instant::now() + Duration::from_secs(ROAD_NET_UNREACHABLE_COOLDOWN_S));
        }
        if guard.tile_fail_cache.len() > 2048 {
            guard.tile_fail_cache.clear();
        }
        let _prev = guard.tile_fail_cache.insert(key, Instant::now());
    }
    (None, "none")
}
