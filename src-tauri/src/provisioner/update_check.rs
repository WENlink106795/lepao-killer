//! GitHub Release update checker and SHA-256-verified portable zip downloader.
//!
//! Never replaces the running executable: downloads the verified portable archive into
//! the user's Downloads folder and reveals it in Windows Explorer.

use super::http_download::{stream_download_verified, DownloadVerifySpec};
use super::{cache_root, LEPAO_APK_DIRECT_MIRRORS};
use crate::app_core::dto::UpdateInfoDto;
use crate::app_core::state::AppState;
use crate::net::{self, NetRoute};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tauri::State;

const RELEASES_API: &str =
    "https://api.github.com/repos/WENlink106795/lepao-killer/releases?per_page=20";
const RELEASE_DOWNLOAD_MIN_BYTES: u64 = 2 * 1024 * 1024;
const RELEASE_DOWNLOAD_TIMEOUT_SECS: u64 = 600;
const CONNECT_ERROR_HINT: &str = "无法连接 GitHub 检查更新（大陆直连较慢，可开启代理软件优化）";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReleaseInfo {
    pub version: String,
    pub published_at: String,
    pub notes: String,
    pub html_url: String,
    pub zip_url: Option<String>,
    pub sums_url: Option<String>,
}

fn parse_semver_tuple(s: &str) -> Option<(u64, u64, u64)> {
    let clean = s.trim().strip_prefix('v').or_else(|| s.trim().strip_prefix('V')).unwrap_or(s.trim());
    let mut parts = clean.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next()?.parse::<u64>().ok()?;
    let patch = parts.next()?.parse::<u64>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

/// 语义化版本比较，"1.2.10" > "1.2.9"。
pub(crate) fn semver_gt(a: &str, b: &str) -> bool {
    match (parse_semver_tuple(a), parse_semver_tuple(b)) {
        (Some(va), Some(vb)) => va > vb,
        _ => false,
    }
}

fn parse_release_tag(tag: &str) -> Option<String> {
    let trimmed = tag.trim();
    let ver = trimmed.strip_prefix('v')?;
    let mut parts = ver.split('.');
    let mut count = 0;
    for p in parts.by_ref() {
        if p.is_empty() || !p.chars().all(|c| c.is_ascii_digit()) {
            return None;
        }
        count += 1;
    }
    (count == 3).then(|| ver.to_string())
}

/// 从 Releases 列表里挑出最新的正式版：draft=false、prerelease=false、tag 匹配 ^v\d+\.\d+\.\d+$（会自动排除 apk-v4.3.1 这类资源 tag）。
pub(crate) fn pick_latest_release(releases: &Value) -> Option<ReleaseInfo> {
    let list = releases.as_array()?;
    let mut best: Option<ReleaseInfo> = None;

    for item in list {
        if item.get("draft").and_then(|v| v.as_bool()).unwrap_or(false) {
            continue;
        }
        if item.get("prerelease").and_then(|v| v.as_bool()).unwrap_or(false) {
            continue;
        }
        let Some(tag) = item.get("tag_name").and_then(|v| v.as_str()) else {
            continue;
        };
        let Some(version) = parse_release_tag(tag) else {
            continue;
        };

        let expected_zip = format!("lepao-killer-v{version}-win64-portable.zip");
        let mut zip_url = None;
        let mut sums_url = None;
        if let Some(assets) = item.get("assets").and_then(|v| v.as_array()) {
            for asset in assets {
                let Some(name) = asset.get("name").and_then(|v| v.as_str()) else {
                    continue;
                };
                let Some(dl_url) = asset.get("browser_download_url").and_then(|v| v.as_str()) else {
                    continue;
                };
                if name == expected_zip {
                    zip_url = Some(dl_url.to_string());
                } else if name == "SHA256SUMS.txt" {
                    sums_url = Some(dl_url.to_string());
                }
            }
        }

        let notes: String = item
            .get("body")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .chars()
            .take(2000)
            .collect();

        let candidate = ReleaseInfo {
            version,
            published_at: item
                .get("published_at")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            notes,
            html_url: item
                .get("html_url")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            zip_url,
            sums_url,
        };

        let replace = match &best {
            None => true,
            Some(prev) => semver_gt(&candidate.version, &prev.version),
        };
        if replace {
            best = Some(candidate);
        }
    }

    best
}

/// 从 SHA256SUMS.txt 中找指定文件名的哈希（格式 "<64位hex>  <文件名>"，允许一个或多个空格、可选的 * 前缀）。
pub(crate) fn find_sha256_for(sums_txt: &str, filename: &str) -> Option<String> {
    let target = filename.trim();
    if target.is_empty() {
        return None;
    }
    for line in sums_txt.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut parts = trimmed.splitn(2, char::is_whitespace);
        let Some(hash) = parts.next().map(str::trim) else {
            continue;
        };
        let Some(rest) = parts.next().map(str::trim) else {
            continue;
        };
        let file_part = rest.strip_prefix('*').unwrap_or(rest).trim();
        if hash.len() == 64
            && hash.chars().all(|c| c.is_ascii_hexdigit())
            && file_part == target
        {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

fn fetch_latest_release() -> Result<Option<ReleaseInfo>, String> {
    net::block_on(async move {
        let clients = net::clients(NetRoute::DirectFirst, 4, 10);
        for (client, _) in clients {
            let Ok(resp) = client.get(RELEASES_API).send().await else {
                continue;
            };
            if !resp.status().is_success() {
                continue;
            }
            if let Ok(json) = resp.json::<Value>().await {
                return Ok(pick_latest_release(&json));
            }
        }
        Err(CONNECT_ERROR_HINT.to_string())
    })
}

fn fetch_sums_text(sums_url: &str) -> Result<String, String> {
    let mut urls = Vec::with_capacity(1 + LEPAO_APK_DIRECT_MIRRORS.len());
    urls.push(sums_url.to_string());
    for &mirror in LEPAO_APK_DIRECT_MIRRORS {
        urls.push(format!("{mirror}{sums_url}"));
    }

    net::block_on(async move {
        for url in urls {
            let clients = net::clients(NetRoute::DirectFirst, 4, 12);
            for (client, _) in clients {
                let Ok(resp) = client.get(&url).send().await else {
                    continue;
                };
                if !resp.status().is_success() {
                    continue;
                }
                if let Ok(text) = resp.text().await {
                    if !text.trim().is_empty() {
                        return Ok(text);
                    }
                }
            }
        }
        Err("无法下载 SHA256SUMS.txt 校验文件（大陆直连较慢，可开启代理软件优化）".to_string())
    })
}

fn update_download_dir() -> PathBuf {
    directories::UserDirs::new()
        .and_then(|u| u.download_dir().map(Path::to_path_buf))
        .unwrap_or_else(cache_root)
}

fn build_release_download_sources(zip_url: &str) -> Vec<String> {
    let mut out = Vec::with_capacity(1 + LEPAO_APK_DIRECT_MIRRORS.len());
    out.push(zip_url.to_string());
    for &mirror in LEPAO_APK_DIRECT_MIRRORS {
        out.push(format!("{mirror}{zip_url}"));
    }
    out
}

/// 当前版本取 `env!("CARGO_PKG_VERSION")`。
#[tauri::command]
pub async fn check_update() -> Result<UpdateInfoDto, String> {
    let release_opt = tokio::task::spawn_blocking(fetch_latest_release)
        .await
        .map_err(|e| format!("检查更新任务异常: {e}"))??;

    let current = env!("CARGO_PKG_VERSION").to_string();
    match release_opt {
        Some(rel) => {
            let has_update = semver_gt(&rel.version, &current);
            let downloadable = rel.zip_url.is_some() && rel.sums_url.is_some();
            Ok(UpdateInfoDto {
                current,
                latest: rel.version,
                has_update,
                published_at: rel.published_at,
                notes: rel.notes,
                html_url: rel.html_url,
                downloadable,
            })
        }
        None => Ok(UpdateInfoDto {
            current: current.clone(),
            latest: current,
            has_update: false,
            published_at: String::new(),
            notes: String::new(),
            html_url: String::new(),
            downloadable: false,
        }),
    }
}

/// 下载最新便携包到用户「下载」文件夹，并在资源管理器中选中它。不替换正在运行的程序。
#[tauri::command]
pub async fn download_update(state: State<'_, AppState>) -> Result<String, String> {
    let state_for_log = Arc::clone(&*state);

    let saved_path = tokio::task::spawn_blocking(move || -> Result<PathBuf, String> {
        let current = env!("CARGO_PKG_VERSION");
        let rel = fetch_latest_release()?
            .ok_or_else(|| "当前没有可用的正式发布版本".to_string())?;
        if !semver_gt(&rel.version, current) {
            return Err(format!("当前版本 v{current} 已是最新版本"));
        }
        let zip_url = rel
            .zip_url
            .ok_or_else(|| "新版本缺少便携压缩包资产，请前往 GitHub 发布页查看".to_string())?;
        let sums_url = rel
            .sums_url
            .ok_or_else(|| "新版本缺少 SHA256SUMS.txt 校验文件，已禁止下载".to_string())?;

        let zip_filename = format!("lepao-killer-v{}-win64-portable.zip", rel.version);
        let sums_txt = fetch_sums_text(&sums_url)?;
        let expected_sha256 = find_sha256_for(&sums_txt, &zip_filename)
            .ok_or_else(|| format!("SHA256SUMS.txt 中未找到 {zip_filename} 的校验哈希，已中止下载"))?;

        let dest = update_download_dir().join(&zip_filename);
        let log_cb = |msg: &str| {
            if let Ok(mut core) = state_for_log.lock() {
                core.push_log("info", msg.to_string());
            }
        };
        log_cb(&format!("开始下载更新包 v{}（强制校验 SHA-256）…", rel.version));

        let sources = build_release_download_sources(&zip_url);
        let mut last_err = "所有下载源均失败".to_string();
        for src_url in &sources {
            let spec = DownloadVerifySpec {
                url: src_url,
                dest: &dest,
                prefer_direct: true,
                timeout_secs: RELEASE_DOWNLOAD_TIMEOUT_SECS,
                expected_magic: b"PK\x03\x04",
                min_bytes: RELEASE_DOWNLOAD_MIN_BYTES,
                expected_sha256: Some(&expected_sha256),
                label: "Lepao Killer 更新包",
            };
            match stream_download_verified(&spec, &log_cb) {
                Ok((saved, _bytes)) => {
                    if let Ok(mut core) = state_for_log.lock() {
                        core.push_log(
                            "success",
                            format!("更新包 SHA-256 校验通过，已保存至 {}", saved.display()),
                        );
                    }
                    let _ = std::process::Command::new("explorer")
                        .arg(format!("/select,{}", saved.display()))
                        .spawn();
                    return Ok(saved);
                }
                Err(err) => {
                    last_err = err;
                }
            }
        }
        Err(format!(
            "下载更新包失败（{last_err}）（大陆直连较慢，可开启代理软件优化）"
        ))
    })
    .await
    .map_err(|e| format!("下载更新任务异常: {e}"))??;

    Ok(saved_path.display().to_string())
}
