//! Online OSRM foot-routing & nearest-road HTTP client with in-memory memoization.

use super::graph::{dedupe_coords, detour_limit_m};
use super::osm_cache::cache_state;
use crate::geo::{haversine_m, LatLon};
use crate::net::{self, NetRoute};
use serde_json::Value;

pub(crate) const OSRM_FOOT_BASE: &str = "https://routing.openstreetmap.de/routed-foot";
const OSRM_DEMO_BASE: &str = "https://router.project-osrm.org";
const OSRM_CONNECT_S: u64 = 4;
const OSRM_TOTAL_S: u64 = 8;

pub(crate) fn osrm_route_url(base: &str, p1: LatLon, p2: LatLon) -> String {
    format!(
        "{base}/route/v1/foot/{:.6},{:.6};{:.6},{:.6}?overview=full&geometries=geojson",
        p1.lon, p1.lat, p2.lon, p2.lat
    )
}

pub(crate) fn osrm_nearest_url(base: &str, lat: f64, lon: f64) -> String {
    format!("{base}/nearest/v1/foot/{lon:.6},{lat:.6}?number=1")
}

fn fetch_json_get(url: String) -> Result<Value, String> {
    let clients = net::clients(NetRoute::DirectFirst, OSRM_CONNECT_S, OSRM_TOTAL_S);
    if clients.is_empty() {
        return Err("no http client".to_string());
    }
    net::block_on(async move {
        let mut last_err = "no http client".to_string();
        for (client, _via_proxy) in clients {
            match client.get(&url).send().await {
                Ok(resp) if resp.status().is_success() => match resp.json::<Value>().await {
                    Ok(val) => return Ok(val),
                    Err(e) => last_err = e.to_string(),
                },
                Ok(resp) => last_err = format!("HTTP {}", resp.status()),
                Err(e) => last_err = e.to_string(),
            }
        }
        Err(last_err)
    })
}

fn parse_osrm_nearest_json(
    data: &Value,
    lat: f64,
    lon: f64,
    max_dist_m: f64,
    source: &str,
) -> Option<(LatLon, String)> {
    if data.get("code").and_then(|v| v.as_str()) != Some("Ok") {
        return None;
    }
    let loc = data
        .get("waypoints")?
        .as_array()?
        .first()?
        .get("location")?
        .as_array()?;
    if loc.len() < 2 {
        return None;
    }
    let pt = LatLon::new(loc[1].as_f64()?, loc[0].as_f64()?);
    (pt.is_valid() && haversine_m(lat, lon, pt.lat, pt.lon) <= max_dist_m)
        .then(|| (pt, source.to_string()))
}

pub(crate) fn osrm_nearest(lat: f64, lon: f64, max_dist_m: f64) -> Option<(LatLon, String)> {
    let key = (
        (lat * 1e5).round() as i64,
        (lon * 1e5).round() as i64,
        (max_dist_m * 10.0).round() as i64,
    );
    if let Ok(guard) = cache_state().lock() {
        if let Some(cached) = guard.osrm_nearest_cache.get(&key) {
            return cached.clone();
        }
    }

    let result = [(OSRM_FOOT_BASE, "osrm_foot"), (OSRM_DEMO_BASE, "osrm_car")]
        .into_iter()
        .find_map(|(base, src)| {
            let url = osrm_nearest_url(base, lat, lon);
            fetch_json_get(url)
                .ok()
                .and_then(|data| parse_osrm_nearest_json(&data, lat, lon, max_dist_m, src))
        });

    if let Ok(mut guard) = cache_state().lock() {
        if guard.osrm_nearest_cache.len() > 2048 {
            guard.osrm_nearest_cache.clear();
        }
        let _prev = guard.osrm_nearest_cache.insert(key, result.clone());
    }
    result
}

fn parse_osrm_route_json(
    data: &Value,
    p1: LatLon,
    p2: LatLon,
    max_snap_m: f64,
) -> Option<Vec<LatLon>> {
    if data.get("code").and_then(|v| v.as_str()) != Some("Ok") {
        return None;
    }
    let coords = data
        .get("routes")?
        .as_array()?
        .first()?
        .get("geometry")?
        .get("coordinates")?
        .as_array()?;
    let pts: Vec<LatLon> = coords
        .iter()
        .filter_map(|c| {
            let arr = c.as_array()?;
            if arr.len() < 2 {
                return None;
            }
            let pt = LatLon::new(arr[1].as_f64()?, arr[0].as_f64()?);
            pt.is_valid().then_some(pt)
        })
        .collect();
    if pts.len() < 2 {
        return None;
    }
    let d_start = haversine_m(p1.lat, p1.lon, pts[0].lat, pts[0].lon);
    let last = *pts.last().unwrap();
    let d_end = haversine_m(p2.lat, p2.lon, last.lat, last.lon);
    if d_start > max_snap_m || d_end > max_snap_m {
        return None;
    }
    let route_dist: f64 = pts
        .windows(2)
        .map(|w| haversine_m(w[0].lat, w[0].lon, w[1].lat, w[1].lon))
        .sum();
    let direct = haversine_m(p1.lat, p1.lon, p2.lat, p2.lon);
    let max_allowed = detour_limit_m(direct, 3.0, 140.0, 200.0);
    (route_dist <= max_allowed).then(|| dedupe_coords(&pts, 0.3))
}

pub(crate) fn osrm_route(
    p1: LatLon,
    p2: LatLon,
    max_snap_m: f64,
) -> Option<(Vec<LatLon>, &'static str)> {
    let key = (
        (p1.lat * 1e5).round() as i64,
        (p1.lon * 1e5).round() as i64,
        (p2.lat * 1e5).round() as i64,
        (p2.lon * 1e5).round() as i64,
        (max_snap_m * 10.0).round() as i64,
    );
    if let Ok(guard) = cache_state().lock() {
        if let Some(cached) = guard.osrm_route_cache.get(&key) {
            return cached.clone();
        }
    }

    let result = [(OSRM_FOOT_BASE, "osrm_foot"), (OSRM_DEMO_BASE, "osrm_car")]
        .into_iter()
        .find_map(|(base, src)| {
            let url = osrm_route_url(base, p1, p2);
            fetch_json_get(url)
                .ok()
                .and_then(|data| parse_osrm_route_json(&data, p1, p2, max_snap_m))
                .map(|pts| (pts, src))
        });

    if let Ok(mut guard) = cache_state().lock() {
        if guard.osrm_route_cache.len() > 2048 {
            guard.osrm_route_cache.clear();
        }
        let _prev = guard.osrm_route_cache.insert(key, result.clone());
    }
    result
}
