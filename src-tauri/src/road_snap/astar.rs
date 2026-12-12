//! A* shortest-path search between road-edge projections on `RoadGraph`.

use super::graph::{dedupe_coords, detour_limit_m, make_path_meta, RoadGraph};
use super::{EdgeProjection, PathMeta};
use crate::geo::{haversine_m, LatLon};
use std::cmp::Ordering;
use std::collections::BinaryHeap;

#[derive(Copy, Clone, PartialEq)]
struct OrdF64(f64);

impl Eq for OrdF64 {}

impl Ord for OrdF64 {
    #[inline]
    fn cmp(&self, other: &Self) -> Ordering {
        self.0.total_cmp(&other.0)
    }
}

impl PartialOrd for OrdF64 {
    #[inline]
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

#[derive(Copy, Clone, Eq, PartialEq)]
struct HeapState {
    f_score: OrdF64,
    node: usize,
}

impl Ord for HeapState {
    #[inline]
    fn cmp(&self, other: &Self) -> Ordering {
        other.f_score.cmp(&self.f_score)
    }
}

impl PartialOrd for HeapState {
    #[inline]
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn reconstruct_path(came_from: &[usize], src_id: usize, dst_id: usize) -> Option<Vec<usize>> {
    let mut path_ids = vec![dst_id];
    let mut trace = dst_id;
    while trace != src_id {
        trace = came_from[trace];
        if trace == usize::MAX {
            return None;
        }
        path_ids.push(trace);
    }
    path_ids.reverse();
    Some(path_ids)
}

impl RoadGraph {
    fn astar_between_projections(
        &self,
        cand_src: EdgeProjection,
        cand_dst: EdgeProjection,
    ) -> Option<(Vec<LatLon>, f64)> {
        let e1 = &self.edges[cand_src.edge_idx];
        let e2 = &self.edges[cand_dst.edge_idx];
        let s_coord = cand_src.projected;
        let d_coord = cand_dst.projected;

        let n = self.nodes.len();
        let (src_id, dst_id) = (n, n + 1);
        let mut src_neighbors = vec![
            (e1.u, cand_src.t * e1.dist_m),
            (e1.v, (1.0 - cand_src.t) * e1.dist_m),
        ];
        let same_edge = cand_src.edge_idx == cand_dst.edge_idx
            || (e1.u == e2.u && e1.v == e2.v)
            || (e1.u == e2.v && e1.v == e2.u);
        if same_edge {
            src_neighbors.push((dst_id, haversine_m(s_coord.lat, s_coord.lon, d_coord.lat, d_coord.lon)));
        }

        let dst_u_w = cand_dst.t * e2.dist_m;
        let dst_v_w = (1.0 - cand_dst.t) * e2.dist_m;
        let coord_of = |nid: usize| -> LatLon {
            if nid == src_id {
                s_coord
            } else if nid == dst_id {
                d_coord
            } else {
                self.nodes[nid]
            }
        };

        let mut g_score = vec![f64::INFINITY; n + 2];
        let mut came_from = vec![usize::MAX; n + 2];
        let mut closed = vec![false; n + 2];
        let mut pq = BinaryHeap::new();

        g_score[src_id] = 0.0;
        let h0 = haversine_m(s_coord.lat, s_coord.lon, d_coord.lat, d_coord.lon);
        pq.push(HeapState {
            f_score: OrdF64(h0),
            node: src_id,
        });

        while let Some(HeapState { node: cur, .. }) = pq.pop() {
            if cur == dst_id {
                let ids = reconstruct_path(&came_from, src_id, dst_id)?;
                let coords = ids.into_iter().map(coord_of).collect();
                return Some((coords, g_score[dst_id]));
            }
            if closed[cur] {
                continue;
            }
            closed[cur] = true;
            let cur_g = g_score[cur];

            let mut relax = |nxt: usize, w: f64| {
                if closed[nxt] {
                    return;
                }
                let tentative = cur_g + w;
                if tentative < g_score[nxt] {
                    g_score[nxt] = tentative;
                    came_from[nxt] = cur;
                    let nc = coord_of(nxt);
                    let h = haversine_m(nc.lat, nc.lon, d_coord.lat, d_coord.lon);
                    pq.push(HeapState {
                        f_score: OrdF64(tentative + h),
                        node: nxt,
                    });
                }
            };

            if cur == src_id {
                for &(nxt, w) in &src_neighbors {
                    relax(nxt, w);
                }
            } else if cur < n {
                for &(nxt, w, _) in &self.adj[cur] {
                    relax(nxt, w);
                }
                if cur == e2.u {
                    relax(dst_id, dst_u_w);
                }
                if cur == e2.v {
                    relax(dst_id, dst_v_w);
                }
            }
        }
        None
    }

    /// Find the shortest road path between `p1` and `p2` within `max_snap_m`, returning path + diagnostics.
    pub fn shortest_path_with_meta(
        &self,
        p1: LatLon,
        p2: LatLon,
        max_snap_m: f64,
    ) -> (Option<Vec<LatLon>>, PathMeta) {
        let cands1 = self.nearest_edges(p1.lat, p1.lon, max_snap_m, 5);
        let cands2 = self.nearest_edges(p2.lat, p2.lon, max_snap_m, 5);
        if cands1.is_empty() || cands2.is_empty() {
            return (None, make_path_meta("no_road_near_endpoint", None, None));
        }

        let direct = haversine_m(p1.lat, p1.lon, p2.lat, p2.lon);
        let max_allowed_m = detour_limit_m(direct, 3.5, 160.0, 250.0);

        let mut pairs = Vec::with_capacity(cands1.len() * cands2.len());
        for &c1 in &cands1 {
            for &c2 in &cands2 {
                pairs.push((c1.dist_m + c2.dist_m, c1, c2));
            }
        }
        pairs.sort_by(|a, b| a.0.total_cmp(&b.0));

        let mut shortest_rejected: Option<f64> = None;
        for (_, c1, c2) in pairs {
            if let Some((coords, path_len)) = self.astar_between_projections(c1, c2) {
                if path_len <= max_allowed_m {
                    return (
                        Some(dedupe_coords(&coords, 0.3)),
                        make_path_meta("ok", Some(path_len), None),
                    );
                }
                if shortest_rejected.map_or(true, |prev| path_len < prev) {
                    shortest_rejected = Some(path_len);
                }
            }
        }

        if let Some(rej) = shortest_rejected {
            (None, make_path_meta("detour_limit_exceeded", None, Some(rej)))
        } else {
            (None, make_path_meta("disconnected", None, None))
        }
    }

    /// Find the shortest road path between `p1` and `p2` within `max_snap_m`.
    pub fn shortest_path(&self, p1: LatLon, p2: LatLon, max_snap_m: f64) -> Option<Vec<LatLon>> {
        self.shortest_path_with_meta(p1, p2, max_snap_m).0
    }
}
