//! Online OSRM foot-routing & nearest-road HTTP client with in-memory memoization.

use super::graph::{dedupe_coords, detour_limit_m};
use super::osm_cache::cache_state;
use crate::geo::{haversine_m, LatLon};
use serde_json::Value;
use std::sync::OnceLock;
use std::time::Duration;

const OSRM_TIMEOUT_S: u64 = 4;
const OSM_TIMEOUT_S: u64 = 4;
const OSRM_BASE_URL: &str = "https://router.project-osrm.org";

static HTTP_CLIENT: OnceLock<reqwest::Client> = OnceLock::new();

pub(crate) fn http_client() -> &'static reqwest::Client {
    HTTP_CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(OSRM_TIMEOUT_S))
            .timeout(Duration::from_secs(OSM_TIMEOUT_S))
            .user_agent("lepao-killer/1.0")
            .build()
            .unwrap_or_else(|_| {
                reqwest::Client::builder()
                    .no_proxy()
                    .connect_timeout(Duration::from_secs(OSRM_TIMEOUT_S))
                    .timeout(Duration::from_secs(OSM_TIMEOUT_S))
                    .user_agent("lepao-killer/1.0")
                    .build()
                    .expect("reqwest client build")
            })
    })
}

pub(crate) fn run_http_future<F, T>(fut: F) -> Result<T, String>
where
    F: std::future::Future<Output = Result<T, String>> + Send + 'static,
    T: Send + 'static,
{
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| format!("tokio runtime init failed: {e}"))?;
        rt.block_on(fut)
    })
    .join()
    .map_err(|_| "http worker thread panicked".to_string())?
}

fn fetch_json_get(url: String) -> Result<Value, String> {
    let client = http_client().clone();
    run_http_future(async move {
        let req = client.get(&url).timeout(Duration::from_secs(OSRM_TIMEOUT_S));
        let resp = req.send().await.map_err(|e| e.to_string())?;
        resp.json::<Value>().await.map_err(|e| e.to_string())
    })
}

fn parse_osrm_nearest_json(data: &Value, lat: f64, lon: f64, max_dist_m: f64) -> Option<(LatLon, String)> {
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
        .then(|| (pt, "osrm".to_string()))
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

    let url = format!("{OSRM_BASE_URL}/nearest/v1/foot/{lon:.6},{lat:.6}?number=1");
    let result = fetch_json_get(url)
        .ok()
        .and_then(|data| parse_osrm_nearest_json(&data, lat, lon, max_dist_m));

    if let Ok(mut guard) = cache_state().lock() {
        if guard.osrm_nearest_cache.len() > 2048 {
            guard.osrm_nearest_cache.clear();
        }
        let _prev = guard.osrm_nearest_cache.insert(key, result.clone());
    }
    result
}

fn parse_osrm_route_json(data: &Value, p1: LatLon, p2: LatLon, max_snap_m: f64) -> Option<Vec<LatLon>> {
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

pub(crate) fn osrm_route(p1: LatLon, p2: LatLon, max_snap_m: f64) -> Option<Vec<LatLon>> {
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

    let url = format!(
        "{OSRM_BASE_URL}/route/v1/foot/{:.6},{:.6};{:.6},{:.6}?overview=full&geometries=geojson",
        p1.lon, p1.lat, p2.lon, p2.lat
    );
    let result = fetch_json_get(url)
        .ok()
        .and_then(|data| parse_osrm_route_json(&data, p1, p2, max_snap_m));

    if let Ok(mut guard) = cache_state().lock() {
        if guard.osrm_route_cache.len() > 2048 {
            guard.osrm_route_cache.clear();
        }
        let _prev = guard.osrm_route_cache.insert(key, result.clone());
    }
    result
}
