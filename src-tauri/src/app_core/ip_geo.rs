//! Windows system GPS, MuMu GPS, and direct domestic IP geolocation helpers.
//!
//! ## Direct-Connect & CP936/GBK Invariants
//! - **Strict `.no_proxy()`**: Physical IP geolocation MUST bypass system proxies (e.g. local
//!   `127.0.0.1:10808` tunnels), otherwise domestic users get geolocated to overseas proxy exits.
//! - **CP936/GBK fallback**: `whois.pconline.com.cn` frequently returns raw GBK bytes instead of
//!   UTF-8; `decode_utf8_or_gbk` uses Win32 `MultiByteToWideChar(936)` so Chinese province/city
//!   names never turn into `U+FFFD` replacement characters and break offline region matching.

use crate::geo::LatLon;
use crate::mumu::MumuClient;
use crate::storage::search_place_with_context as storage_search_place_with_context;
use std::time::Duration;

#[cfg(windows)]
fn try_windows_geolocation() -> Option<(f64, f64, Option<f64>)> {
    use windows::core::Interface;
    use windows::Devices::Geolocation::{GeolocationAccessStatus, Geolocator, PositionAccuracy};
    use windows::Foundation::{IReference, PropertyValue, TimeSpan};

    let access_op = Geolocator::RequestAccessAsync().ok()?;
    let status = access_op.get().ok()?;
    if status != GeolocationAccessStatus::Allowed {
        return None;
    }

    let locator = Geolocator::new().ok()?;
    let _ = locator.SetDesiredAccuracy(PositionAccuracy::High);
    if let Ok(acc_ref) = PropertyValue::CreateUInt32(50).and_then(|pv| pv.cast::<IReference<u32>>())
    {
        let _ = locator.SetDesiredAccuracyInMeters(&acc_ref);
    }

    let max_age = TimeSpan {
        Duration: 60 * 10_000_000,
    };
    let timeout = TimeSpan {
        Duration: 4 * 10_000_000,
    };
    let pos = locator
        .GetGeopositionAsyncWithAgeAndTimeout(max_age, timeout)
        .ok()?
        .get()
        .ok()?;
    let coord = pos.Coordinate().ok()?;
    let point = coord.Point().ok()?;
    let basic = point.Position().ok()?;
    let lat = basic.Latitude;
    let lon = basic.Longitude;
    if !LatLon::new(lat, lon).is_valid() || (lat.abs() <= 1e-6 && lon.abs() <= 1e-6) {
        return None;
    }
    let accuracy_m = coord.Accuracy().ok().filter(|v| v.is_finite() && *v > 0.0);
    Some((lat, lon, accuracy_m))
}

#[cfg(not(windows))]
fn try_windows_geolocation() -> Option<(f64, f64, Option<f64>)> {
    None
}

fn format_ip_geo_label(country_code: Option<&str>, region: &str, city: &str) -> String {
    let place = [region.trim(), city.trim()]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let prefix = match country_code {
        Some(cc) if cc.eq_ignore_ascii_case("CN") => "国内直连 IP 定位",
        _ => "IP 粗定位",
    };
    if place.is_empty() {
        prefix.to_string()
    } else {
        format!("{prefix} ({place})")
    }
}

/// Parses `api.ip.sb/geoip` JSON payload into `(lat, lon, label)`.
pub(crate) fn parse_ip_sb_geoip_json(payload: &serde_json::Value) -> Option<(f64, f64, String)> {
    let lat = payload.get("latitude").and_then(|v| v.as_f64())?;
    let lon = payload.get("longitude").and_then(|v| v.as_f64())?;
    if !LatLon::new(lat, lon).is_valid() || (lat.abs() <= 1e-6 && lon.abs() <= 1e-6) {
        return None;
    }
    let cc = payload.get("country_code").and_then(|v| v.as_str());
    let region = payload.get("region").and_then(|v| v.as_str()).unwrap_or("");
    let city = payload.get("city").and_then(|v| v.as_str()).unwrap_or("");
    Some((lat, lon, format_ip_geo_label(cc, region, city)))
}

/// Parses `ipwho.is` JSON payload into `(lat, lon, label)`.
pub(crate) fn parse_ipwho_geoip_json(payload: &serde_json::Value) -> Option<(f64, f64, String)> {
    if payload.get("success").and_then(|v| v.as_bool()) != Some(true) {
        return None;
    }
    let lat = payload.get("latitude").and_then(|v| v.as_f64())?;
    let lon = payload.get("longitude").and_then(|v| v.as_f64())?;
    if !LatLon::new(lat, lon).is_valid() || (lat.abs() <= 1e-6 && lon.abs() <= 1e-6) {
        return None;
    }
    let cc = payload.get("country_code").and_then(|v| v.as_str());
    let region = payload.get("region").and_then(|v| v.as_str()).unwrap_or("");
    let city = payload.get("city").and_then(|v| v.as_str()).unwrap_or("");
    Some((lat, lon, format_ip_geo_label(cc, region, city)))
}

fn decode_utf8_or_gbk(bytes: &[u8]) -> String {
    if let Ok(s) = std::str::from_utf8(bytes) {
        if !s.contains('\u{FFFD}') {
            return s.to_string();
        }
    }
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        extern "system" {
            fn MultiByteToWideChar(
                code_page: u32,
                dw_flags: u32,
                lp_multi_byte_str: *const u8,
                cb_multi_byte: i32,
                lp_wide_char_str: *mut u16,
                cch_wide_char: i32,
            ) -> i32;
        }
        if !bytes.is_empty() && bytes.len() <= i32::MAX as usize {
            unsafe {
                let wlen = MultiByteToWideChar(
                    936,
                    0,
                    bytes.as_ptr(),
                    bytes.len() as i32,
                    std::ptr::null_mut(),
                    0,
                );
                if wlen > 0 {
                    let mut wbuf = vec![0u16; wlen as usize];
                    let written = MultiByteToWideChar(
                        936,
                        0,
                        bytes.as_ptr(),
                        bytes.len() as i32,
                        wbuf.as_mut_ptr(),
                        wlen,
                    );
                    if written > 0 {
                        return String::from_utf16_lossy(&wbuf[..written as usize]);
                    }
                }
            }
        }
    }
    String::from_utf8_lossy(bytes).into_owned()
}

/// Decodes `whois.pconline.com.cn` UTF-8/GBK JSON bytes into `(province, city)`.
pub(crate) fn parse_pconline_geoip_bytes(bytes: &[u8]) -> Option<(String, String)> {
    let text = decode_utf8_or_gbk(bytes);
    let val = serde_json::from_str::<serde_json::Value>(text.trim()).ok()?;
    let pro = val
        .get("pro")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    let city = val
        .get("city")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    if pro.is_empty() && city.is_empty() {
        None
    } else {
        Some((pro, city))
    }
}

async fn fetch_json_geoip(
    client: &reqwest::Client,
    url: &str,
    parser: fn(&serde_json::Value) -> Option<(f64, f64, String)>,
) -> Option<(f64, f64, String)> {
    let resp = client.get(url).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let val = resp.json::<serde_json::Value>().await.ok()?;
    parser(&val)
}

async fn fetch_pconline_geoip(client: &reqwest::Client, url: &str) -> Option<(f64, f64, String)> {
    let resp = client.get(url).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let bytes = resp.bytes().await.ok()?;
    let (pro, city) = parse_pconline_geoip_bytes(&bytes)?;
    let query = format!("{pro} {city}").trim().to_string();
    let hits = storage_search_place_with_context(&query, "", &[], &[], None, None, true);
    let hit = hits.first()?;
    if !LatLon::new(hit.lat, hit.lon).is_valid() {
        return None;
    }
    Some((
        hit.lat,
        hit.lon,
        format_ip_geo_label(Some("CN"), &pro, &city),
    ))
}

fn try_ip_geolocation() -> Option<(f64, f64, String)> {
    const IP_SB_URL: &str = "https://api.ip.sb/geoip";
    const PCONLINE_URL: &str = "https://whois.pconline.com.cn/ipJson.jsp?json=true";
    const IPWHO_URL: &str = "https://ipwho.is/";

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .ok()?;

    rt.block_on(async {
        // Strictly bypass system proxy (`no_proxy()`) so domestic IP isn't hijacked to proxy exit!
        let client = reqwest::Client::builder()
            .no_proxy()
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(5))
            .user_agent("lepao-killer/1.2")
            .build()
            .ok()?;

        if let Some(res) = fetch_json_geoip(&client, IP_SB_URL, parse_ip_sb_geoip_json).await {
            return Some(res);
        }
        if let Some(res) = fetch_pconline_geoip(&client, PCONLINE_URL).await {
            return Some(res);
        }
        fetch_json_geoip(&client, IPWHO_URL, parse_ipwho_geoip_json).await
    })
}

/// Resolves the user's current location via Windows GPS, MuMu GPS, or direct IP geolocation.
pub(crate) fn resolve_user_location(
    mumu_client: Option<MumuClient>,
) -> Result<(f64, f64, String, String, Option<f64>), String> {
    if let Some((lat, lon, acc)) = try_windows_geolocation() {
        return Ok((
            lat,
            lon,
            "windows_gps".to_string(),
            "Windows 系统 GPS".to_string(),
            acc,
        ));
    }

    if let Some(client) = mumu_client {
        if let Ok(Some((lat, lon))) = client.gps_status() {
            if LatLon::new(lat, lon).is_valid() && (lat.abs() > 1e-6 || lon.abs() > 1e-6) {
                return Ok((
                    lat,
                    lon,
                    "mumu_gps".to_string(),
                    "MuMu 模拟器当前定位".to_string(),
                    None,
                ));
            }
        }
    }

    if let Some((lat, lon, label)) = try_ip_geolocation() {
        return Ok((lat, lon, "ip_geo".to_string(), label, None));
    }

    Err("未能自动获取系统 GPS 或网络定位，请检查定位权限或直接在地图点选/搜索位置".to_string())
}
