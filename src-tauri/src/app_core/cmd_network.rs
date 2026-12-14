//! Concurrent network reachability probes, proxy masking, and 60s cached status command.

use super::dto::{NetProbeItemDto, NetworkReportDto};
use crate::net::{self, NetRoute};
use crate::road_snap::{amap_key, OVERPASS_MIRRORS};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;
use tokio::task::JoinSet;

pub(crate) type NetProbeItem = NetProbeItemDto;

const PROBE_CACHE_TTL_SECS: u64 = 60;
const PROBE_CONNECT_S: u64 = 3;
const PROBE_TOTAL_S: u64 = 4;

static PROBE_CACHE: OnceLock<Mutex<Option<(Instant, NetworkReportDto)>>> = OnceLock::new();

fn probe_cache() -> &'static Mutex<Option<(Instant, NetworkReportDto)>> {
    PROBE_CACHE.get_or_init(|| Mutex::new(None))
}

/// "ok"：全部计入项可达；"partial"：关键项可达但有计入项不可达；"bad"：高德底图不可达。
pub(crate) fn overall_level(items: &[NetProbeItem]) -> &'static str {
    if items.iter().any(|i| i.id == "amap_tile" && !i.ok) {
        return "bad";
    }
    if items.iter().any(|i| i.counted && !i.ok) {
        return "partial";
    }
    "ok"
}

/// 只保留 host:port，去掉协议与账号密码。例如 "http://user:pw@127.0.0.1:10808" → "127.0.0.1:10808"。
pub(crate) fn mask_proxy(url: &str) -> String {
    let trimmed = url.trim();
    let without_scheme = trimmed
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(trimmed);
    let without_path = without_scheme.split('/').next().unwrap_or(without_scheme);
    without_path
        .rsplit_once('@')
        .map(|(_, hp)| hp)
        .unwrap_or(without_path)
        .to_string()
}

async fn probe_single_url(
    url: &str,
    route: NetRoute,
    require_amap_status: bool,
    query_params: Option<&[(&str, &str)]>,
) -> Option<(u64, bool)> {
    let clients = net::clients(route, PROBE_CONNECT_S, PROBE_TOTAL_S);
    for (client, via_proxy) in clients {
        let start = Instant::now();
        let mut req = client.get(url);
        if let Some(params) = query_params {
            req = req.query(params);
        }
        let Ok(resp) = req.send().await else {
            continue;
        };
        if !resp.status().is_success() {
            continue;
        }
        if require_amap_status {
            let Ok(val) = resp.json::<serde_json::Value>().await else {
                continue;
            };
            if val.get("status").and_then(|v| v.as_str()) != Some("1") {
                continue;
            }
        }
        let elapsed = start.elapsed().as_millis().min(u64::MAX as u128) as u64;
        return Some((elapsed, via_proxy));
    }
    None
}

async fn probe_overpass_mirrors() -> Option<(u64, bool)> {
    let mut set = JoinSet::new();
    for &mirror in OVERPASS_MIRRORS {
        let status_url = format!(
            "{}/status",
            mirror.trim_end_matches("/interpreter").trim_end_matches('/')
        );
        set.spawn(async move {
            probe_single_url(&status_url, NetRoute::ProxyFirst, false, None).await
        });
    }
    while let Some(res) = set.join_next().await {
        if let Ok(Some(hit)) = res {
            return Some(hit);
        }
    }
    None
}

fn make_item(
    id: &str,
    label: &str,
    counted: bool,
    fail_note: &str,
    hit: Option<(u64, bool)>,
) -> NetProbeItemDto {
    match hit {
        Some((latency_ms, via_proxy)) => NetProbeItemDto {
            id: id.to_string(),
            label: label.to_string(),
            ok: true,
            latency_ms: Some(latency_ms),
            via_proxy,
            counted,
            note: String::new(),
        },
        None => NetProbeItemDto {
            id: id.to_string(),
            label: label.to_string(),
            ok: false,
            latency_ms: None,
            via_proxy: false,
            counted,
            note: fail_note.to_string(),
        },
    }
}

fn run_all_probes() -> Result<NetworkReportDto, String> {
    let key_opt = amap_key();
    let force_direct = net::force_direct();
    let proxy = net::system_proxy().as_deref().map(mask_proxy);

    let items = net::block_on(async move {
        let mut set: JoinSet<(usize, NetProbeItemDto)> = JoinSet::new();

        set.spawn(async {
            let hit = probe_single_url(
                "https://webrd01.is.autonavi.com/appmaptile?lang=zh_cn&size=1&scale=1&style=8&x=26979&y=12416&z=15",
                NetRoute::DirectFirst,
                false,
                None,
            )
            .await;
            (0, make_item("amap_tile", "高德底图", true, "高德底图不可达，地图底图可能无法加载", hit))
        });

        set.spawn(async {
            let hit = probe_single_url(
                "https://tile.openstreetmap.org/0/0/0.png",
                NetRoute::ProxyFirst,
                false,
                None,
            )
            .await;
            (1, make_item("osm_tile", "OSM 底图", false, "OSM 底图不可达，可改用高德底图", hit))
        });

        set.spawn(async {
            let hit = probe_overpass_mirrors().await;
            (2, make_item("overpass", "OSM 路网", true, "路网将改用逐段步行路由吸附", hit))
        });

        set.spawn(async {
            let hit = probe_single_url(
                "https://routing.openstreetmap.de/routed-foot/route/v1/foot/116.3975,39.9087;116.3985,39.9095?overview=false",
                NetRoute::DirectFirst,
                false,
                None,
            )
            .await;
            (3, make_item("osrm_foot", "步行路由吸附", true, "步行路由吸附不可达，将尝试高德或离线吸附", hit))
        });

        set.spawn(async {
            let hit = probe_single_url(
                "https://photon.komoot.io/api/?q=beijing&limit=1",
                NetRoute::DirectFirst,
                false,
                None,
            )
            .await;
            (4, make_item("photon", "免 Key 搜地名", true, "搜地名仅剩离线行政区和高德", hit))
        });

        if let Some(key) = key_opt {
            set.spawn(async move {
                let params = [
                    ("keywords", "北京"),
                    ("subdistrict", "0"),
                    ("key", key.as_str()),
                ];
                let hit = probe_single_url(
                    "https://restapi.amap.com/v3/config/district",
                    NetRoute::DirectFirst,
                    true,
                    Some(&params),
                )
                .await;
                (5, make_item("amap_rest", "高德 Web 服务", true, "高德 Web 服务不可达或 Key 无效", hit))
            });
        }

        set.spawn(async {
            let hit = probe_single_url(
                "https://api.github.com/repos/WENlink106795/lepao-killer/releases?per_page=1",
                NetRoute::DirectFirst,
                false,
                None,
            )
            .await;
            (6, make_item("github", "GitHub（检查更新）", false, "无法直连 GitHub，检查更新可能失败", hit))
        });

        let mut ordered: Vec<(usize, NetProbeItemDto)> = Vec::with_capacity(7);
        while let Some(res) = set.join_next().await {
            if let Ok(pair) = res {
                ordered.push(pair);
            }
        }
        ordered.sort_by_key(|(idx, _)| *idx);
        Ok(ordered.into_iter().map(|(_, item)| item).collect::<Vec<_>>())
    })?;

    let overall = overall_level(&items).to_string();
    let checked_at = chrono::Local::now().format("%H:%M:%S").to_string();
    Ok(NetworkReportDto {
        overall,
        proxy,
        force_direct,
        items,
        checked_at,
    })
}

/// 探测各数据源可达性与系统代理状态；`force=false` 时 60 秒内复用上次结果。
#[tauri::command]
pub async fn probe_network(force: Option<bool>) -> Result<NetworkReportDto, String> {
    let force = force.unwrap_or(false);
    if !force {
        if let Ok(guard) = probe_cache().lock() {
            if let Some((at, report)) = guard.as_ref() {
                if at.elapsed().as_secs() < PROBE_CACHE_TTL_SECS {
                    return Ok(report.clone());
                }
            }
        }
    }

    let report = tokio::task::spawn_blocking(run_all_probes)
        .await
        .map_err(|e| format!("网络探测任务异常: {e}"))??;

    if let Ok(mut guard) = probe_cache().lock() {
        *guard = Some((Instant::now(), report.clone()));
    }
    Ok(report)
}
