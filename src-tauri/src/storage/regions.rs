//! Offline China region index and Windows system proxy / HTTP client helpers.

use super::places::{make_place_result, PlaceResult};
use serde::Deserialize;
use std::sync::OnceLock;
use std::time::Duration;

const SEARCH_TIMEOUT_S: u64 = 6;
static CHINA_REGIONS_INDEX: OnceLock<Vec<OfflineRegionItem>> = OnceLock::new();

#[derive(Debug, Clone)]
struct OfflineRegionItem {
    name: String,
    parent_label: String,
    search_blob: String,
    level: &'static str,
    lat: f64,
    lon: f64,
}

#[derive(Debug, Deserialize)]
struct RawRegionNode {
    n: String,
    a: f64,
    o: f64,
    #[serde(default)]
    c: Vec<RawRegionNode>,
}

fn push_city_districts(
    out: &mut Vec<OfflineRegionItem>,
    p_name: &str,
    city: RawRegionNode,
) {
    let c_name = city.n.trim().to_string();
    if !c_name.is_empty() && c_name != p_name {
        out.push(OfflineRegionItem {
            name: c_name.clone(),
            parent_label: p_name.to_string(),
            search_blob: format!("{p_name} {c_name}").to_lowercase(),
            level: "city",
            lat: city.a,
            lon: city.o,
        });
    }
    let parent = if c_name == p_name || c_name.is_empty() {
        p_name.to_string()
    } else {
        format!("{p_name} {c_name}")
    };
    for d in city.c {
        let d_name = d.n.trim().to_string();
        if d_name.is_empty() {
            continue;
        }
        out.push(OfflineRegionItem {
            name: d_name.clone(),
            parent_label: parent.clone(),
            search_blob: format!("{parent} {d_name}").to_lowercase(),
            level: "district",
            lat: d.a,
            lon: d.o,
        });
    }
}

fn china_regions_index() -> &'static [OfflineRegionItem] {
    CHINA_REGIONS_INDEX
        .get_or_init(|| {
            let raw_str = include_str!("../../data/china_regions.json");
            let Ok(provinces) = serde_json::from_str::<Vec<RawRegionNode>>(raw_str) else {
                return Vec::new();
            };
            let mut out = Vec::with_capacity(3800);
            for p in provinces {
                let p_name = p.n.trim().to_string();
                if p_name.is_empty() {
                    continue;
                }
                out.push(OfflineRegionItem {
                    name: p_name.clone(),
                    parent_label: "省级行政区".to_string(),
                    search_blob: p_name.to_lowercase(),
                    level: "province",
                    lat: p.a,
                    lon: p.o,
                });
                for c in p.c {
                    push_city_districts(&mut out, &p_name, c);
                }
            }
            out
        })
        .as_slice()
}

pub(crate) fn match_offline_china_regions(query: &str, max_items: usize) -> Vec<PlaceResult> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return Vec::new();
    }
    let tokens: Vec<&str> = q
        .split(|c: char| c.is_whitespace() || matches!(c, '-' | '/' | '·' | ',' | '，'))
        .filter(|t| !t.is_empty())
        .collect();
    if tokens.is_empty() {
        return Vec::new();
    }

    let mut scored: Vec<(u8, &OfflineRegionItem)> = Vec::new();
    for item in china_regions_index() {
        let name_low = item.name.to_lowercase();
        let score = if name_low == q {
            0
        } else if name_low.starts_with(&q) {
            1
        } else if name_low.contains(&q) {
            2
        } else if tokens.len() > 1 && tokens.iter().all(|t| item.search_blob.contains(t)) {
            3
        } else {
            continue;
        };
        let level_bias: u8 = match item.level {
            "district" => 0,
            "city" => 1,
            _ => 2,
        };
        scored.push((score * 4 + level_bias, item));
    }
    scored.sort_by_key(|(s, it)| (*s, it.name.len()));

    scored
        .into_iter()
        .take(max_items)
        .map(|(_, it)| {
            make_place_result(
                it.name.clone(),
                it.parent_label.clone(),
                it.lat,
                it.lon,
                None,
                "region",
            )
        })
        .collect()
}

pub(crate) fn parse_windows_proxy_server(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let chosen = if trimmed.contains('=') {
        pick_protocol_proxy(trimmed)?
    } else {
        trimmed
    };
    if chosen.starts_with("http://") || chosen.starts_with("https://") || chosen.starts_with("socks") {
        Some(chosen.to_string())
    } else {
        Some(format!("http://{chosen}"))
    }
}

fn pick_protocol_proxy(raw: &str) -> Option<&str> {
    let mut https_val = None;
    let mut http_val = None;
    let mut fallback = None;
    for part in raw.split(';') {
        let Some((k, v)) = part.split_once('=') else {
            continue;
        };
        let v = v.trim();
        if v.is_empty() {
            continue;
        }
        match k.trim().to_ascii_lowercase().as_str() {
            "https" => https_val = Some(v),
            "http" => http_val = Some(v),
            _ if fallback.is_none() => fallback = Some(v),
            _ => {}
        }
    }
    https_val.or(http_val).or(fallback)
}

#[cfg(windows)]
pub(crate) fn detect_system_proxy_url() -> Option<String> {
    if crate::net::force_direct() {
        return None;
    }
    for key in ["HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy"] {
        if let Some(parsed) = std::env::var(key).ok().and_then(|v| parse_windows_proxy_server(&v)) {
            return Some(parsed);
        }
    }
    read_windows_registry_proxy()
}

#[cfg(windows)]
fn read_windows_registry_proxy() -> Option<String> {
    const HKEY_CURRENT_USER: isize = -2147483647;
    const RRF_RT_REG_DWORD: u32 = 0x0000_0010;
    const RRF_RT_REG_SZ: u32 = 0x0000_0002;
    #[link(name = "advapi32")]
    extern "system" {
        fn RegGetValueW(
            hkey: isize,
            lp_sub_key: *const u16,
            lp_value: *const u16,
            dw_flags: u32,
            pdw_type: *mut u32,
            pv_data: *mut u8,
            pcb_data: *mut u32,
        ) -> i32;
    }

    let to_wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() };
    let subkey = to_wide(r"Software\Microsoft\Windows\CurrentVersion\Internet Settings");
    let enable_name = to_wide("ProxyEnable");
    let mut enabled: u32 = 0;
    let mut enabled_len: u32 = std::mem::size_of::<u32>() as u32;
    let st = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            enable_name.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&mut enabled as *mut u32).cast::<u8>(),
            &mut enabled_len,
        )
    };
    if st != 0 || enabled == 0 {
        return None;
    }

    let server_name = to_wide("ProxyServer");
    let mut buf = vec![0u16; 512];
    let mut byte_len: u32 = (buf.len() * 2) as u32;
    let st2 = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            server_name.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buf.as_mut_ptr().cast::<u8>(),
            &mut byte_len,
        )
    };
    if st2 != 0 || byte_len < 2 {
        return None;
    }
    let u16_len = (byte_len as usize / 2).min(buf.len());
    let s = String::from_utf16_lossy(&buf[..u16_len])
        .trim_end_matches('\0')
        .to_string();
    parse_windows_proxy_server(&s)
}

#[cfg(not(windows))]
pub(crate) fn detect_system_proxy_url() -> Option<String> {
    if crate::net::force_direct() {
        return None;
    }
    for key in ["HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy"] {
        if let Some(parsed) = std::env::var(key).ok().and_then(|v| parse_windows_proxy_server(&v)) {
            return Some(parsed);
        }
    }
    None
}

pub(crate) fn build_search_clients(prefer_direct: bool) -> Vec<reqwest::Client> {
    let ua = "LepaoKiller/1.2 (campus-route-planner)";
    let direct = reqwest::Client::builder()
        .no_proxy()
        .connect_timeout(Duration::from_secs(SEARCH_TIMEOUT_S))
        .timeout(Duration::from_secs(SEARCH_TIMEOUT_S))
        .user_agent(ua)
        .build()
        .ok();
    let proxied = detect_system_proxy_url().and_then(|url| {
        let proxy = reqwest::Proxy::all(&url).ok()?;
        reqwest::Client::builder()
            .proxy(proxy)
            .connect_timeout(Duration::from_secs(SEARCH_TIMEOUT_S))
            .timeout(Duration::from_secs(SEARCH_TIMEOUT_S))
            .user_agent(ua)
            .build()
            .ok()
    });

    if prefer_direct {
        [direct, proxied].into_iter().flatten().collect()
    } else {
        [proxied, direct].into_iter().flatten().collect()
    }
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
