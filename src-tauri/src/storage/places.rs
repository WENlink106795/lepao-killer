//! Multi-tier place search (direct coords, landmarks, favorites, offline China regions, Amap, Photon, ArcGIS, Nominatim).

use super::presets::FavoritePlace;
use super::progress::round6;
use super::regions::{build_search_clients, match_offline_china_regions, run_http_future};
use crate::campus::Landmark;
use crate::geo::{gcj02_to_wgs84, wgs84_to_gcj02, LatLon};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;
use std::time::Duration;

const SEARCH_TIMEOUT_S: u64 = 6;
const PHOTON_TIMEOUT_S: u64 = 12;

/// Unified search result returned by local and online geocoders.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaceResult {
    pub name: String,
    pub address: String,
    pub lat: f64,
    pub lon: f64,
    pub gcj_lat: f64,
    pub gcj_lon: f64,
    pub source: String,
}

pub(crate) fn make_place_result(
    name: impl Into<String>,
    address: impl Into<String>,
    lat: f64,
    lon: f64,
    gcj_override: Option<(f64, f64)>,
    source: impl Into<String>,
) -> PlaceResult {
    let (glat, glon) = gcj_override.unwrap_or_else(|| wgs84_to_gcj02(lat, lon));
    PlaceResult {
        name: name.into(),
        address: address.into(),
        lat: round6(lat),
        lon: round6(lon),
        gcj_lat: round6(glat),
        gcj_lon: round6(glon),
        source: source.into(),
    }
}

fn parse_direct_lat_lon(query: &str) -> Option<(f64, f64)> {
    let normalized = query.trim().replace('，', ",");
    let parts: Vec<&str> = if normalized.contains(',') {
        normalized.split(',').map(str::trim).collect()
    } else {
        normalized.split_whitespace().collect()
    };
    if parts.len() != 2 {
        return None;
    }
    let lat = parts[0].parse::<f64>().ok()?;
    let lon = parts[1].parse::<f64>().ok()?;
    if !lat.is_finite() || !lon.is_finite() {
        return None;
    }
    if lat > 60.0 && (-60.0..=60.0).contains(&lon) {
        return None;
    }
    LatLon::new(lat, lon).is_valid().then_some((lat, lon))
}

async fn fetch_json_with_clients(
    clients: Vec<reqwest::Client>,
    url: &str,
    params: &[(&str, String)],
    timeout_s: u64,
) -> Result<Value, String> {
    let mut last_err = "no http client".to_string();
    for client in clients {
        let req = client
            .get(url)
            .query(params)
            .timeout(Duration::from_secs(timeout_s));
        match req.send().await {
            Ok(resp) if resp.status().is_success() => match resp.json::<Value>().await {
                Ok(val) => return Ok(val),
                Err(e) => last_err = e.to_string(),
            },
            Ok(resp) => last_err = format!("HTTP {}", resp.status()),
            Err(e) => last_err = e.to_string(),
        }
    }
    Err(last_err)
}

fn apply_region_hint(query: &str, region_hint: Option<&str>) -> String {
    let q = query.trim();
    match region_hint.map(str::trim).filter(|s| !s.is_empty()) {
        Some(hint) if !q.contains(hint) && q.chars().count() <= 14 => format!("{hint} {q}"),
        _ => q.to_string(),
    }
}

fn parse_amap_poi(poi: &Value, fallback_query: &str) -> Option<PlaceResult> {
    let loc = poi.get("location").and_then(|v| v.as_str())?;
    let (glon_s, glat_s) = loc.split_once(',')?;
    let glon = glon_s.trim().parse::<f64>().ok()?;
    let glat = glat_s.trim().parse::<f64>().ok()?;
    if !LatLon::new(glat, glon).is_valid() {
        return None;
    }
    let (wlat, wlon) = gcj02_to_wgs84(glat, glon);
    let addr = poi
        .get("address")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| {
            ["pname", "cityname", "adname"]
                .iter()
                .filter_map(|k| poi.get(*k).and_then(|v| v.as_str()))
                .collect::<String>()
        });
    let name = poi
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or(fallback_query)
        .to_string();
    Some(make_place_result(name, addr, wlat, wlon, Some((glat, glon)), "amap"))
}

fn query_amap_places(
    query: &str,
    amap_key: &str,
    region_hint: Option<&str>,
    limit: usize,
) -> Vec<PlaceResult> {
    let mut params: Vec<(&str, String)> = vec![
        ("key", amap_key.to_string()),
        ("keywords", query.to_string()),
        ("offset", limit.to_string()),
        ("page", "1".to_string()),
        ("extensions", "base".to_string()),
    ];
    if let Some(c) = region_hint.map(str::trim).filter(|s| !s.is_empty()) {
        params.push(("city", c.to_string()));
    }
    let clients = build_search_clients(true);
    let owned_params: Vec<(String, String)> =
        params.into_iter().map(|(k, v)| (k.to_string(), v)).collect();
    let res = run_http_future(async move {
        let refs: Vec<(&str, String)> = owned_params
            .iter()
            .map(|(k, v)| (k.as_str(), v.clone()))
            .collect();
        fetch_json_with_clients(
            clients,
            "https://restapi.amap.com/v3/place/text",
            &refs,
            SEARCH_TIMEOUT_S,
        )
        .await
    });
    let Ok(data) = res else {
        return Vec::new();
    };
    if data.get("status").and_then(|v| v.as_str()) == Some("0") {
        return Vec::new();
    }
    let Some(pois) = data.get("pois").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    pois.iter()
        .filter_map(|poi| parse_amap_poi(poi, query))
        .collect()
}

fn format_arcgis_addr(attrs: Option<&Value>, match_addr: Option<&str>, name: &str) -> String {
    let region_parts: Vec<&str> = ["Region", "City", "Subregion"]
        .iter()
        .filter_map(|k| {
            attrs
                .and_then(|a| a.get(*k))
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
        .collect();
    if region_parts.is_empty() {
        return match_addr.unwrap_or("在线地图检索").to_string();
    }
    let joined = region_parts.join(" ");
    match match_addr {
        Some(ma) if ma != name && !joined.contains(ma) => format!("{joined} · {ma}"),
        _ => joined,
    }
}

fn parse_arcgis_candidate(cand: &Value, fallback_query: &str) -> Option<PlaceResult> {
    let loc = cand.get("location")?;
    let lon = loc.get("x").and_then(|v| v.as_f64())?;
    let lat = loc.get("y").and_then(|v| v.as_f64())?;
    if !LatLon::new(lat, lon).is_valid() {
        return None;
    }
    let attrs = cand.get("attributes");
    let place_name = attrs
        .and_then(|a| a.get("PlaceName"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let match_addr = cand
        .get("address")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let name = place_name.or(match_addr).unwrap_or(fallback_query).to_string();
    let addr = format_arcgis_addr(attrs, match_addr, &name);
    Some(make_place_result(name, addr, lat, lon, None, "arcgis"))
}

fn query_arcgis_places(
    query: &str,
    region_hint: Option<&str>,
    bias_center: Option<(f64, f64)>,
    limit: usize,
) -> Vec<PlaceResult> {
    let q = query.trim();
    let single_line = apply_region_hint(q, region_hint);
    let mut params: Vec<(String, String)> = vec![
        ("SingleLine".to_string(), single_line),
        ("countryCode".to_string(), "CHN".to_string()),
        ("outFields".to_string(), "Match_addr,PlaceName,City,Region,Subregion".to_string()),
        ("maxLocations".to_string(), limit.to_string()),
        ("langCode".to_string(), "zh-CN".to_string()),
        ("f".to_string(), "json".to_string()),
    ];
    if let Some((lat, lon)) = bias_center.filter(|(la, lo)| LatLon::new(*la, *lo).is_valid()) {
        params.push(("location".to_string(), format!("{lon:.5},{lat:.5}")));
    }
    let clients = build_search_clients(false);
    let res = run_http_future(async move {
        let refs: Vec<(&str, String)> = params.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
        fetch_json_with_clients(
            clients,
            "https://geocode.arcgis.com/arcgis/rest/services/World/GeocodeServer/findAddressCandidates",
            &refs,
            SEARCH_TIMEOUT_S,
        )
        .await
    });
    let Ok(data) = res else {
        return Vec::new();
    };
    let Some(cands) = data.get("candidates").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    cands
        .iter()
        .filter_map(|c| parse_arcgis_candidate(c, q))
        .collect()
}

fn parse_nominatim_item(item: &Value, fallback_query: &str) -> Option<PlaceResult> {
    let lat = item
        .get("lat")
        .and_then(|v| v.as_str().and_then(|s| s.parse::<f64>().ok()).or_else(|| v.as_f64()))?;
    let lon = item
        .get("lon")
        .and_then(|v| v.as_str().and_then(|s| s.parse::<f64>().ok()).or_else(|| v.as_f64()))?;
    if !LatLon::new(lat, lon).is_valid() {
        return None;
    }
    let disp = item
        .get("display_name")
        .and_then(|v| v.as_str())
        .unwrap_or(fallback_query)
        .to_string();
    let short = item
        .get("name")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| {
            disp.split(',')
                .next()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(fallback_query)
                .to_string()
        });
    Some(make_place_result(short, disp, lat, lon, None, "nominatim"))
}

fn query_nominatim_places(
    query: &str,
    region_hint: Option<&str>,
    limit: usize,
) -> Vec<PlaceResult> {
    let q = apply_region_hint(query, region_hint);
    let params = vec![
        ("q".to_string(), q),
        ("format".to_string(), "json".to_string()),
        ("limit".to_string(), limit.to_string()),
        ("accept-language".to_string(), "zh-CN".to_string()),
        ("countrycodes".to_string(), "cn".to_string()),
    ];
    let clients = build_search_clients(false);
    let res = run_http_future(async move {
        let refs: Vec<(&str, String)> = params.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
        fetch_json_with_clients(
            clients,
            "https://nominatim.openstreetmap.org/search",
            &refs,
            SEARCH_TIMEOUT_S,
        )
        .await
    });
    let Ok(Value::Array(items)) = res else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| parse_nominatim_item(item, query))
        .collect()
}

pub(crate) fn parse_photon_feature(f: &Value, fallback_query: &str) -> Option<PlaceResult> {
    let coords = f.get("geometry")?.get("coordinates")?.as_array()?;
    if coords.len() < 2 {
        return None;
    }
    let lon = coords[0].as_f64()?;
    let lat = coords[1].as_f64()?;
    if !LatLon::new(lat, lon).is_valid() {
        return None;
    }
    let props = f.get("properties");
    let prop_str = |key: &str| -> Option<&str> {
        props
            .and_then(|p| p.get(key))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
    };
    let name = prop_str("name")
        .or_else(|| prop_str("street"))
        .unwrap_or(fallback_query)
        .to_string();
    let addr_parts: Vec<&str> = ["state", "city", "district", "street"]
        .into_iter()
        .filter_map(prop_str)
        .collect();
    let address = if addr_parts.is_empty() {
        "Photon 在线检索".to_string()
    } else {
        addr_parts.join(" ")
    };
    Some(make_place_result(name, address, lat, lon, None, "photon"))
}

/// Photon（komoot，OSM 数据，免 Key）。大陆直连可用但较慢（实测约 8 秒），请求超时设 12 秒。
/// GET https://photon.komoot.io/api/?q=...&limit=8[&lat=..&lon=..]
fn query_photon_places(
    query: &str,
    region_hint: Option<&str>,
    bias_center: Option<(f64, f64)>,
    limit: usize,
) -> Vec<PlaceResult> {
    let q_full = apply_region_hint(query, region_hint);
    let mut params = vec![
        ("q".to_string(), q_full),
        ("limit".to_string(), limit.to_string()),
    ];
    if let Some((lat, lon)) = bias_center.filter(|(la, lo)| LatLon::new(*la, *lo).is_valid()) {
        params.push(("lat".to_string(), format!("{lat:.5}")));
        params.push(("lon".to_string(), format!("{lon:.5}")));
    }
    let clients = build_search_clients(true);
    let res = run_http_future(async move {
        let refs: Vec<(&str, String)> = params.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
        fetch_json_with_clients(clients, "https://photon.komoot.io/api/", &refs, PHOTON_TIMEOUT_S)
            .await
    });
    let Ok(data) = res else {
        return Vec::new();
    };
    let Some(features) = data.get("features").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    features
        .iter()
        .filter_map(|f| parse_photon_feature(f, query))
        .collect()
}

fn push_unique_place(
    results: &mut Vec<PlaceResult>,
    seen: &mut HashSet<(i64, i64, String)>,
    limit: usize,
    rec: PlaceResult,
) {
    if results.len() >= limit {
        return;
    }
    let key = (
        (rec.lat * 1e5).round() as i64,
        (rec.lon * 1e5).round() as i64,
        rec.name.clone(),
    );
    if seen.insert(key) {
        results.push(rec);
    }
}

fn collect_local_matches(
    q: &str,
    campus_landmarks: &[Landmark],
    favorites: &[FavoritePlace],
    limit: usize,
) -> (Vec<PlaceResult>, HashSet<(i64, i64, String)>) {
    let q_low = q.to_lowercase();
    let tokens: Vec<&str> = q_low.split_whitespace().collect();
    let matches = |hay: &str| -> bool {
        let low = hay.to_lowercase();
        low.contains(&q_low) || (tokens.len() > 1 && tokens.iter().all(|t| low.contains(t)))
    };

    let mut results = Vec::new();
    let mut seen: HashSet<(i64, i64, String)> = HashSet::new();

    if let Some((lat, lon)) = parse_direct_lat_lon(q) {
        push_unique_place(
            &mut results,
            &mut seen,
            limit,
            make_place_result(format!("{lat:.6}, {lon:.6}"), "直接坐标定位 (WGS-84)", lat, lon, None, "coords"),
        );
    }
    for lm in campus_landmarks {
        let blob = format!("{} {} {} {}", lm.name, lm.category, lm.note, lm.id);
        if matches(&blob) {
            let addr = if lm.note.is_empty() { "校园地标".to_string() } else { lm.note.clone() };
            push_unique_place(
                &mut results,
                &mut seen,
                limit,
                make_place_result(lm.name.clone(), addr, lm.lat, lm.lon, Some((lm.gcj_lat, lm.gcj_lon)), "landmark"),
            );
        }
    }
    for fav in favorites {
        let blob = format!("{} {} {} {}", fav.name, fav.address, fav.note, fav.id);
        if matches(&blob) {
            let addr = if !fav.address.is_empty() {
                fav.address.clone()
            } else if !fav.note.is_empty() {
                fav.note.clone()
            } else {
                "自定义地点".to_string()
            };
            push_unique_place(
                &mut results,
                &mut seen,
                limit,
                make_place_result(fav.name.clone(), addr, fav.lat, fav.lon, Some((fav.gcj_lat, fav.gcj_lon)), "favorite"),
            );
        }
    }
    for rec in match_offline_china_regions(q, 4) {
        push_unique_place(&mut results, &mut seen, limit, rec);
    }
    (results, seen)
}

/// Multi-tier place search (without region/bias context).
pub fn search_place(
    query: &str,
    amap_key: &str,
    campus_landmarks: &[Landmark],
    favorites: &[FavoritePlace],
    include_online: bool,
) -> Vec<PlaceResult> {
    search_place_with_context(
        query,
        amap_key,
        campus_landmarks,
        favorites,
        None,
        None,
        include_online,
    )
}

/// Multi-tier place search:
/// 1) Direct `lat, lon` + instant offline campus landmarks, favorites & embedded China regions;
/// 2) Amap Place Text API when `amap_key` is non-empty;
/// 3) Direct-friendly order without proxy: Photon -> ArcGIS -> OSM Nominatim;
/// 4) Proxied order when system proxy is detected: ArcGIS -> OSM Nominatim -> Photon.
pub fn search_place_with_context(
    query: &str,
    amap_key: &str,
    campus_landmarks: &[Landmark],
    favorites: &[FavoritePlace],
    region_hint: Option<&str>,
    bias_center: Option<(f64, f64)>,
    include_online: bool,
) -> Vec<PlaceResult> {
    let q = query.trim();
    if q.is_empty() {
        return Vec::new();
    }
    let limit = 8usize;
    let (mut results, mut seen) = collect_local_matches(q, campus_landmarks, favorites, limit);
    if results.len() >= limit || !include_online {
        return results;
    }

    let key_trimmed = amap_key.trim();
    if !key_trimmed.is_empty() {
        let before = results.len();
        for rec in query_amap_places(q, key_trimmed, region_hint, limit) {
            push_unique_place(&mut results, &mut seen, limit, rec);
        }
        if results.len() > before || results.len() >= limit {
            return results;
        }
    }

    enum OnlineProvider {
        Photon,
        Arcgis,
        Nominatim,
    }
    let order = if crate::net::system_proxy().is_some() {
        [
            OnlineProvider::Arcgis,
            OnlineProvider::Nominatim,
            OnlineProvider::Photon,
        ]
    } else {
        [
            OnlineProvider::Photon,
            OnlineProvider::Arcgis,
            OnlineProvider::Nominatim,
        ]
    };

    for provider in order {
        let before = results.len();
        let hits = match provider {
            OnlineProvider::Photon => query_photon_places(q, region_hint, bias_center, limit),
            OnlineProvider::Arcgis => query_arcgis_places(q, region_hint, bias_center, limit),
            OnlineProvider::Nominatim => query_nominatim_places(q, region_hint, limit),
        };
        for rec in hits {
            push_unique_place(&mut results, &mut seen, limit, rec);
        }
        if results.len() > before || results.len() >= limit {
            return results;
        }
    }
    results
}
