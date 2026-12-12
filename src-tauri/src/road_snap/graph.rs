//! `RoadGraph` data structure, JSON graph loader, and nearest-edge spatial lookup.

use super::{EdgeProjection, PathMeta};
use crate::geo::{haversine_m, meters_per_degree, LatLon};
use serde_json::Value;
use std::collections::HashMap;

const EXCLUDED_HIGHWAYS: &[&str] = &[
    "motorway",
    "motorway_link",
    "trunk",
    "trunk_link",
    "construction",
    "proposed",
    "raceway",
    "busway",
];

#[inline]
pub(crate) fn is_excluded_highway(hw: &str) -> bool {
    EXCLUDED_HIGHWAYS.contains(&hw)
}

#[derive(Debug, Clone)]
pub(crate) struct RawWay {
    pub(crate) id: i64,
    pub(crate) highway: String,
    pub(crate) name: Option<String>,
    pub(crate) nodes: Vec<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct GraphEdge {
    pub(crate) u: usize,
    pub(crate) v: usize,
    pub(crate) dist_m: f64,
    pub(crate) highway: String,
    pub(crate) bbox: [f64; 4],
}

/// Undirected road network graph supporting nearest-edge projection and A* shortest paths.
#[derive(Debug, Clone)]
pub struct RoadGraph {
    pub source: String,
    pub bbox: [f64; 4],
    pub(crate) node_ids: Vec<String>,
    pub(crate) nodes: Vec<LatLon>,
    pub(crate) ways: Vec<RawWay>,
    pub(crate) edges: Vec<GraphEdge>,
    pub(crate) adj: Vec<Vec<(usize, f64, usize)>>,
}

impl Default for RoadGraph {
    fn default() -> Self {
        Self {
            source: "none".to_string(),
            bbox: [0.0, 0.0, 0.0, 0.0],
            node_ids: Vec::new(),
            nodes: Vec::new(),
            ways: Vec::new(),
            edges: Vec::new(),
            adj: Vec::new(),
        }
    }
}

impl RoadGraph {
    pub(crate) fn from_raw(
        raw_nodes: HashMap<String, LatLon>,
        raw_ways: Vec<RawWay>,
        source: &str,
    ) -> Self {
        let mut node_ids = Vec::with_capacity(raw_nodes.len());
        let mut nodes = Vec::with_capacity(raw_nodes.len());
        let mut node_index = HashMap::with_capacity(raw_nodes.len());
        let (mut min_lat, mut min_lon) = (f64::INFINITY, f64::INFINITY);
        let (mut max_lat, mut max_lon) = (f64::NEG_INFINITY, f64::NEG_INFINITY);

        for (nid, coord) in raw_nodes {
            let idx = nodes.len();
            min_lat = min_lat.min(coord.lat);
            max_lat = max_lat.max(coord.lat);
            min_lon = min_lon.min(coord.lon);
            max_lon = max_lon.max(coord.lon);
            let _prev = node_index.insert(nid.clone(), idx);
            node_ids.push(nid);
            nodes.push(coord);
        }

        let mut edges = Vec::new();
        let mut adj = vec![Vec::new(); nodes.len()];
        let mut kept_ways = Vec::new();

        for way in raw_ways {
            let hw = way.highway.trim().to_ascii_lowercase();
            if is_excluded_highway(&hw) || way.nodes.len() < 2 {
                continue;
            }
            for pair in way.nodes.windows(2) {
                let (Some(&u), Some(&v)) = (node_index.get(&pair[0]), node_index.get(&pair[1])) else {
                    continue;
                };
                if u == v {
                    continue;
                }
                let (p1, p2) = (nodes[u], nodes[v]);
                let dist_m = haversine_m(p1.lat, p1.lon, p2.lat, p2.lon);
                if dist_m <= 0.0 || !dist_m.is_finite() {
                    continue;
                }
                let eidx = edges.len();
                edges.push(GraphEdge {
                    u,
                    v,
                    dist_m,
                    highway: hw.clone(),
                    bbox: [
                        p1.lat.min(p2.lat),
                        p1.lon.min(p2.lon),
                        p1.lat.max(p2.lat),
                        p1.lon.max(p2.lon),
                    ],
                });
                adj[u].push((v, dist_m, eidx));
                adj[v].push((u, dist_m, eidx));
            }
            kept_ways.push(way);
        }

        let bbox = if nodes.is_empty() {
            [0.0, 0.0, 0.0, 0.0]
        } else {
            [min_lat, min_lon, max_lat, max_lon]
        };

        Self {
            source: source.to_string(),
            bbox,
            node_ids,
            nodes,
            ways: kept_ways,
            edges,
            adj,
        }
    }

    /// Return `true` if the graph contains no road edges.
    pub fn is_empty(&self) -> bool {
        self.edges.is_empty()
    }

    /// Return the total number of undirected road segments.
    pub fn edge_count(&self) -> usize {
        self.edges.len()
    }

    /// Return `true` if `(lat, lon)` falls within `bbox` expanded by `margin_deg`.
    pub fn covers_point(&self, lat: f64, lon: f64, margin_deg: f64) -> bool {
        !self.is_empty()
            && lat >= self.bbox[0] - margin_deg
            && lat <= self.bbox[2] + margin_deg
            && lon >= self.bbox[1] - margin_deg
            && lon <= self.bbox[3] + margin_deg
    }

    /// Find up to `limit` nearest road edges within `max_dist_m` of `(lat, lon)`.
    pub fn nearest_edges(
        &self,
        lat: f64,
        lon: f64,
        max_dist_m: f64,
        limit: usize,
    ) -> Vec<EdgeProjection> {
        if self.is_empty() || max_dist_m <= 0.0 || limit == 0 {
            return Vec::new();
        }
        let (mlat, mlon) = meters_per_degree(lat);
        let pad_lat = max_dist_m / mlat + 1e-5;
        let pad_lon = max_dist_m / mlon.max(1.0) + 1e-5;

        let mut hits = Vec::new();
        for (idx, edge) in self.edges.iter().enumerate() {
            let [emin_lat, emin_lon, emax_lat, emax_lon] = edge.bbox;
            if lat < emin_lat - pad_lat
                || lat > emax_lat + pad_lat
                || lon < emin_lon - pad_lon
                || lon > emax_lon + pad_lon
            {
                continue;
            }
            if let Some(proj) = self.project_onto_edge(idx, lat, lon, (mlat, mlon), max_dist_m) {
                hits.push(proj);
            }
        }
        hits.sort_by(|a, b| a.dist_m.total_cmp(&b.dist_m));
        hits.truncate(limit);
        hits
    }

    fn project_onto_edge(
        &self,
        idx: usize,
        lat: f64,
        lon: f64,
        scale: (f64, f64),
        max_dist_m: f64,
    ) -> Option<EdgeProjection> {
        let edge = &self.edges[idx];
        let p1 = self.nodes[edge.u];
        let p2 = self.nodes[edge.v];
        let (mlat, mlon) = scale;
        let ax = (p1.lon - lon) * mlon;
        let ay = (p1.lat - lat) * mlat;
        let dx = (p2.lon - lon) * mlon - ax;
        let dy = (p2.lat - lat) * mlat - ay;
        let len2 = dx * dx + dy * dy;
        let t = if len2 <= 1e-12 {
            0.0
        } else {
            (-(ax * dx + ay * dy) / len2).clamp(0.0, 1.0)
        };
        let dist_m = (ax + t * dx).hypot(ay + t * dy);
        if dist_m > max_dist_m {
            return None;
        }
        let projected = LatLon::new(p1.lat + t * (p2.lat - p1.lat), p1.lon + t * (p2.lon - p1.lon));
        Some(EdgeProjection {
            dist_m,
            edge_idx: idx,
            t,
            projected,
        })
    }
}

/// Return the default built-in empty road graph (sideloaded campus files and OSM tiles populate runtime graphs).
pub fn default_road_graph() -> RoadGraph {
    RoadGraph::default()
}

#[inline]
pub(crate) fn detour_limit_m(direct_m: f64, ratio: f64, min_floor_m: f64, extra_m: f64) -> f64 {
    if direct_m > 20.0 {
        (direct_m * ratio).max(direct_m + extra_m)
    } else {
        (direct_m * (ratio + 1.0)).max(min_floor_m)
    }
}

pub(crate) fn dedupe_coords(pts: &[LatLon], min_dist_m: f64) -> Vec<LatLon> {
    if pts.len() <= 1 {
        return pts.to_vec();
    }
    let mut out = vec![pts[0]];
    for &p in &pts[1..] {
        let last = *out.last().unwrap();
        if haversine_m(last.lat, last.lon, p.lat, p.lon) >= min_dist_m {
            out.push(p);
        }
    }
    if out.len() == 1 && pts.len() >= 2 {
        out.push(*pts.last().unwrap());
    }
    out
}

pub(crate) fn graph_from_json_value(data: &Value, source: &str) -> Option<RoadGraph> {
    let obj = data.as_object()?;
    let raw_nodes_obj = obj.get("nodes")?.as_object()?;
    let raw_ways_arr = obj.get("ways")?.as_array()?;

    let mut nodes = HashMap::with_capacity(raw_nodes_obj.len());
    for (nid, coord_val) in raw_nodes_obj {
        let Some(arr) = coord_val.as_array().filter(|a| a.len() >= 2) else {
            continue;
        };
        if let (Some(lat), Some(lon)) = (arr[0].as_f64(), arr[1].as_f64()) {
            let pt = LatLon::new(lat, lon);
            if pt.is_valid() {
                let _prev = nodes.insert(nid.clone(), pt);
            }
        }
    }

    let ways: Vec<RawWay> = raw_ways_arr
        .iter()
        .filter_map(|wv| {
            let wobj = wv.as_object()?;
            let hw = wobj
                .get("highway")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase();
            let id = wobj.get("id").and_then(|v| v.as_i64()).unwrap_or(0);
            let name = wobj.get("name").and_then(|v| v.as_str()).map(str::to_string);
            let nds = wobj
                .get("nodes")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|x| x.as_str().map(str::to_string).or_else(|| x.as_i64().map(|n| n.to_string())))
                        .collect()
                })
                .unwrap_or_default();
            Some(RawWay {
                id,
                highway: hw,
                name,
                nodes: nds,
            })
        })
        .collect();

    let graph = RoadGraph::from_raw(nodes, ways, source);
    (!graph.is_empty()).then_some(graph)
}

pub(crate) fn make_path_meta(reason: &str, path_len_m: Option<f64>, rejected_m: Option<f64>) -> PathMeta {
    PathMeta {
        reason: reason.to_string(),
        path_len_m,
        rejected_m,
    }
}
