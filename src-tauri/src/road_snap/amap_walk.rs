//! 高德步行路径规划（需要用户在 UI 里填写的 Web 服务 Key）。
//! 接口返回 GCJ-02，必须转回 WGS-84 再进入路线（全局坐标不变量）。

use super::graph::{dedupe_coords, detour_limit_m};
use super::osm_cache::cache_state;
use crate::geo::{gcj02_to_wgs84, haversine_m, wgs84_to_gcj02, LatLon};
use crate::net::{self, NetRoute};
use serde_json::Value;
use std::sync::{Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};

const AMAP_CONNECT_S: u64 = 4;
const AMAP_TOTAL_S: u64 = 8;
const AMAP_MIN_INTERVAL_MS: u64 = 350;

static AMAP_KEY: OnceLock<RwLock<String>> = OnceLock::new();
static LAST_CALL: OnceLock<Mutex<Option<Instant>>> = OnceLock::new();

fn key_lock() -> &'static RwLock<String> {
    AMAP_KEY.get_or_init(|| RwLock::new(String::new()))
}

/// 全局高德 Key（由 CoreState 初始化与 save_ui_prefs 时写入）。空字符串表示未配置。
pub fn set_amap_key(key: &str) {
    let trimmed = key.trim().to_string();
    let changed = {
        let mut guard = key_lock().write().unwrap_or_else(|e| e.into_inner());
        if *guard == trimmed {
            false
        } else {
            *guard = trimmed;
            true
        }
    };
    if changed {
        if let Ok(mut guard) = cache_state().lock() {
            guard.amap_route_cache.clear();
        }
    }
}

/// 返回当前配置的高德 Key；trim 后为空则返回 `None`。
pub(crate) fn amap_key() -> Option<String> {
    let guard = key_lock().read().unwrap_or_else(|e| e.into_inner());
    let trimmed = guard.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

fn rate_limit_amap() {
    let lock = LAST_CALL.get_or_init(|| Mutex::new(None));
    let wait_dur = {
        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        let min_gap = Duration::from_millis(AMAP_MIN_INTERVAL_MS);
        let wait = guard.and_then(|prev| {
            let elapsed = now.saturating_duration_since(prev);
            (elapsed < min_gap).then(|| min_gap - elapsed)
        });
        *guard = Some(now + wait.unwrap_or(Duration::ZERO));
        wait
    };
    if let Some(d) = wait_dur {
        std::thread::sleep(d);
    }
}

/// 纯解析函数，单测用：校验高德步行 JSON 响应并转为 WGS-84。
pub(crate) fn parse_amap_walking_json(
    data: &Value,
    p1: LatLon,
    p2: LatLon,
    max_snap_m: f64,
) -> Option<Vec<LatLon>> {
    if data.get("status").and_then(|v| v.as_str()) != Some("1") {
        return None;
    }
    if data.get("infocode").and_then(|v| v.as_str()) != Some("10000") {
        return None;
    }
    let steps = data
        .get("route")?
        .get("paths")?
        .as_array()?
        .first()?
        .get("steps")?
        .as_array()?;

    let mut pts = Vec::new();
    for step in steps {
        let Some(poly) = step.get("polyline").and_then(|v| v.as_str()) else {
            continue;
        };
        for pair in poly.split(';') {
            let Some((lon_s, lat_s)) = pair.split_once(',') else {
                continue;
            };
            let (Ok(glon), Ok(glat)) = (lon_s.trim().parse::<f64>(), lat_s.trim().parse::<f64>())
            else {
                continue;
            };
            if !LatLon::new(glat, glon).is_valid() {
                continue;
            }
            let (wlat, wlon) = gcj02_to_wgs84(glat, glon);
            let pt = LatLon::new(wlat, wlon);
            if pt.is_valid() {
                pts.push(pt);
            }
        }
    }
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

fn fetch_amap_walking_json(p1: LatLon, p2: LatLon, key: String) -> Result<Value, String> {
    let (g1_lat, g1_lon) = wgs84_to_gcj02(p1.lat, p1.lon);
    let (g2_lat, g2_lon) = wgs84_to_gcj02(p2.lat, p2.lon);
    let origin = format!("{g1_lon:.6},{g1_lat:.6}");
    let destination = format!("{g2_lon:.6},{g2_lat:.6}");
    let clients = net::clients(NetRoute::DirectFirst, AMAP_CONNECT_S, AMAP_TOTAL_S);
    if clients.is_empty() {
        return Err("no http client".to_string());
    }
    net::block_on(async move {
        let mut last_err = "no http client".to_string();
        let params = [
            ("origin", origin),
            ("destination", destination),
            ("key", key),
        ];
        for (client, _via_proxy) in clients {
            match client
                .get("https://restapi.amap.com/v3/direction/walking")
                .query(&params)
                .send()
                .await
            {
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

/// 调用高德步行路径规划（直连优先、带 QPS 限速与内存缓存），返回 WGS-84 折线。
pub(crate) fn amap_walk_route(p1: LatLon, p2: LatLon, max_snap_m: f64) -> Option<Vec<LatLon>> {
    let key_str = amap_key()?;
    let cache_key = (
        (p1.lat * 1e5).round() as i64,
        (p1.lon * 1e5).round() as i64,
        (p2.lat * 1e5).round() as i64,
        (p2.lon * 1e5).round() as i64,
        (max_snap_m * 10.0).round() as i64,
    );
    if let Ok(guard) = cache_state().lock() {
        if let Some(cached) = guard.amap_route_cache.get(&cache_key) {
            return cached.clone();
        }
    }

    rate_limit_amap();
    let result = fetch_amap_walking_json(p1, p2, key_str)
        .ok()
        .and_then(|data| parse_amap_walking_json(&data, p1, p2, max_snap_m));

    if let Ok(mut guard) = cache_state().lock() {
        if guard.amap_route_cache.len() > 2048 {
            guard.amap_route_cache.clear();
        }
        let _prev = guard.amap_route_cache.insert(cache_key, result.clone());
    }
    result
}
