//! Official 64-bit Android APK resolver, downloader, and ADB installer for WeChat and QQ.
//!
//! ## Official Resolution Strategy
//! - **WeChat (`com.tencent.mm`)**: Fetches `https://weixin.qq.com/` and scans all
//!   `https://dldir1*.qq.com/weixin/android/weixin*arm64*.apk` links, selecting the highest
//!   numeric `(major, build)` pair so legacy Android 7 fallbacks (e.g. `8034`) are never chosen.
//! - **QQ (`com.tencent.mobileqq`)**: Queries Tencent's official `mobileConfig.json`
//!   (primary CDN + `im.qq.com` proxy fallback) and reads `android.x64Link` + `android.version`.
//! - **Cache & Integrity**: Files are stored under `<cache_root>/apks/` using the resolved
//!   versioned filename so upstream updates automatically trigger fresh downloads while identical
//!   versions reuse verified (`PK\x03\x04`, `>= 80 MB`) local caches.

use super::apk_setup::run_adb_install_apk;
use super::http_download::{
    build_http_clients, run_blocking_http, stream_download_verified, DownloadVerifySpec,
};
use super::{cache_root, decode_output, file_has_magic};
use crate::mumu::hidden_command;
use std::path::{Path, PathBuf};

/// Official WeChat homepage carrying the latest 64-bit Android APK link.
pub const WECHAT_OFFICIAL_PAGE_URL: &str = "https://weixin.qq.com/";
/// Official QQ mobile download JSON endpoints (primary CDN + `im.qq.com` fallback).
pub const QQ_OFFICIAL_CONFIG_URLS: &[&str] = &[
    "https://qq-web.cdn-go.cn/im.qq.com_new/latest/rainbow/mobileConfig.json",
    "https://im.qq.com/proxy/domain/qq-web.cdn-go.cn/im.qq.com_new/latest/rainbow/mobileConfig.json",
];
/// Minimum expected size for a genuine 64-bit WeChat or QQ Android APK (80 MB).
pub(crate) const SOCIAL_APK_MIN_BYTES: u64 = 80 * 1024 * 1024;

/// Supported companion social apps downloadable directly from their official websites.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SocialAppKind {
    WeChat,
    Qq,
}

impl SocialAppKind {
    /// Parses a frontend/IPC identifier (`"wechat"` or `"qq"`).
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "wechat" | "weixin" => Ok(Self::WeChat),
            "qq" | "mobileqq" => Ok(Self::Qq),
            other => Err(format!("不支持的官方应用标识：{other}（仅支持 wechat / qq）")),
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::WeChat => "微信 (64位)",
            Self::Qq => "QQ (64位)",
        }
    }

    pub fn package_name(self) -> &'static str {
        match self {
            Self::WeChat => "com.tencent.mm",
            Self::Qq => "com.tencent.mobileqq",
        }
    }

    pub fn official_site_label(self) -> &'static str {
        match self {
            Self::WeChat => "weixin.qq.com",
            Self::Qq => "im.qq.com",
        }
    }
}

/// Resolved official 64-bit APK metadata prior to downloading.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedSocialApk {
    pub kind: SocialAppKind,
    pub version: String,
    pub url: String,
    pub filename: String,
}

fn format_wechat_major(major: u64) -> String {
    if (1000..=9999).contains(&major) {
        format!("{}.{}.{}", major / 1000, (major / 100) % 10, major % 100)
    } else {
        major.to_string()
    }
}

/// Extracts `(major_num, build_num)` from a WeChat APK filename like `weixin8081android3240_..._arm64_1.apk`.
fn parse_wechat_url_version_key(url: &str) -> Option<(u64, u64)> {
    let lower = url.to_ascii_lowercase();
    let after_prefix = lower.split("/weixin/android/weixin").nth(1)?;
    let major_digits: String = after_prefix
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    if major_digits.is_empty() {
        return None;
    }
    let major = major_digits.parse::<u64>().ok()?;
    let rest = &after_prefix[major_digits.len()..];
    let build = rest
        .strip_prefix("android")
        .map(|s| {
            let digits: String = s.chars().take_while(|c| c.is_ascii_digit()).collect();
            digits.parse::<u64>().unwrap_or(0)
        })
        .unwrap_or(0);
    Some((major, build))
}

/// Scans `https://weixin.qq.com/` HTML and returns `(version_label, url)` for the newest 64-bit (`arm64`) APK.
pub fn parse_wechat_arm64_apk_from_html(html: &str) -> Option<(String, String)> {
    let mut best: Option<((u64, u64), String)> = None;
    let mut rest = html;
    while let Some(idx) = rest.find("https://") {
        let slice = &rest[idx..];
        let end = slice
            .find(|c: char| matches!(c, '"' | '\'' | '<' | '>' | ' ' | '\r' | '\n' | '\t' | '\\'))
            .unwrap_or(slice.len());
        let url = &slice[..end];
        let lower = url.to_ascii_lowercase();
        if lower.contains("qq.com/weixin/android/weixin")
            && lower.contains("arm64")
            && lower.ends_with(".apk")
        {
            if let Some(key) = parse_wechat_url_version_key(url) {
                let is_newer = best.as_ref().is_none_or(|(best_key, _)| key > *best_key);
                if is_newer {
                    best = Some((key, url.to_string()));
                }
            }
        }
        rest = &slice[8.min(slice.len())..];
    }
    best.map(|((major, _), url)| (format_wechat_major(major), url))
}

/// Parses Tencent's official `mobileConfig.json` and returns `(version, x64_apk_url)` for Android QQ (64-bit).
pub fn parse_qq_x64_apk_from_json(json_str: &str) -> Option<(String, String)> {
    let val: serde_json::Value = serde_json::from_str(json_str).ok()?;
    let android = val.get("android")?;
    let x64 = android
        .get("x64Link")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|u| u.starts_with("https://") && u.to_ascii_lowercase().contains(".apk"))?;
    let ver = android
        .get("version")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .unwrap_or("latest")
        .to_string();
    Some((ver, x64.to_string()))
}

fn sanitize_apk_filename(url: &str, fallback_prefix: &str, version: &str) -> String {
    let clean = url.split('?').next().unwrap_or(url);
    if let Some(last) = clean.rsplit('/').next() {
        let trimmed = last.trim();
        let valid = !trimmed.is_empty()
            && trimmed.to_ascii_lowercase().ends_with(".apk")
            && trimmed
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
        if valid {
            return trimmed.to_string();
        }
    }
    let safe_ver: String = version
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '.')
        .collect();
    format!("{fallback_prefix}-{safe_ver}-arm64.apk")
}

/// Queries the official website to resolve the latest 64-bit Android APK URL for `kind`.
pub fn resolve_latest_social_apk(kind: SocialAppKind) -> Result<ResolvedSocialApk, String> {
    match kind {
        SocialAppKind::WeChat => run_blocking_http(|| async {
            let clients = build_http_clients(true, 20);
            let mut last_err = "无法连接微信官网 (weixin.qq.com)".to_string();
            for client in clients {
                match client.get(WECHAT_OFFICIAL_PAGE_URL).send().await {
                    Ok(resp) if resp.status().is_success() => {
                        if let Ok(html) = resp.text().await {
                            if let Some((ver, url)) = parse_wechat_arm64_apk_from_html(&html) {
                                let filename = sanitize_apk_filename(&url, "wechat", &ver);
                                return Ok(ResolvedSocialApk {
                                    kind,
                                    version: ver,
                                    url,
                                    filename,
                                });
                            }
                            last_err = "未能从微信官网页面解析出 64 位 Android APK 直链".to_string();
                        }
                    }
                    Ok(resp) => last_err = format!("微信官网返回 HTTP {}", resp.status()),
                    Err(e) => last_err = format!("请求微信官网失败: {e}"),
                }
            }
            Err(last_err)
        }),
        SocialAppKind::Qq => run_blocking_http(|| async {
            let clients = build_http_clients(true, 20);
            let mut last_err = "无法连接 QQ 官网配置接口 (im.qq.com)".to_string();
            for &cfg_url in QQ_OFFICIAL_CONFIG_URLS {
                for client in &clients {
                    match client.get(cfg_url).send().await {
                        Ok(resp) if resp.status().is_success() => {
                            if let Ok(body) = resp.text().await {
                                if let Some((ver, url)) = parse_qq_x64_apk_from_json(&body) {
                                    let filename = sanitize_apk_filename(&url, "qq", &ver);
                                    return Ok(ResolvedSocialApk {
                                        kind,
                                        version: ver,
                                        url,
                                        filename,
                                    });
                                }
                                last_err = "QQ 官网配置中未找到 64 位 Android APK 直链".to_string();
                            }
                        }
                        Ok(resp) => last_err = format!("QQ 官网接口返回 HTTP {}", resp.status()),
                        Err(e) => last_err = format!("请求 QQ 官网接口失败: {e}"),
                    }
                }
            }
            Err(last_err)
        }),
    }
}

/// Resolves and ensures the latest official 64-bit APK is present in local cache, returning `(path, meta, downloaded_online)`.
pub fn ensure_social_app_apk(
    kind: SocialAppKind,
    dest_dir: Option<&Path>,
    log_cb: &(dyn Fn(&str) + Sync),
) -> Result<(PathBuf, ResolvedSocialApk, bool), String> {
    log_cb(&format!(
        "正在查询 {} 官网（{}）最新 64 位 Android 版本…",
        kind.display_name(),
        kind.official_site_label()
    ));
    let resolved = resolve_latest_social_apk(kind)?;
    log_cb(&format!(
        "已解析官方最新 {} v{}（{}）",
        kind.display_name(),
        resolved.version,
        resolved.filename
    ));

    let dir = dest_dir
        .map(PathBuf::from)
        .unwrap_or_else(|| cache_root().join("apks"));
    let dest = dir.join(&resolved.filename);
    if file_has_magic(&dest, b"PK\x03\x04", SOCIAL_APK_MIN_BYTES) {
        log_cb(&format!(
            "复用已缓存的官方最新 {} v{}：{}",
            kind.display_name(),
            resolved.version,
            dest.display()
        ));
        return Ok((dest, resolved, false));
    }

    let label = format!("{} v{}", kind.display_name(), resolved.version);
    log_cb(&format!("开始从官网直链高速下载 {label}…"));
    let spec = DownloadVerifySpec {
        url: &resolved.url,
        dest: &dest,
        prefer_direct: true,
        timeout_secs: 1200,
        expected_magic: b"PK\x03\x04",
        min_bytes: SOCIAL_APK_MIN_BYTES,
        expected_sha256: None,
        label: &label,
    };
    let (saved, bytes_len) = stream_download_verified(&spec, log_cb)?;
    log_cb(&format!(
        "{label} 下载完成（{:.1} MB，ZIP/APK 文件头校验通过）",
        bytes_len as f64 / 1_048_576.0
    ));
    Ok((saved, resolved, true))
}

/// Parses `versionName=<ver>` from `adb shell dumpsys package <pkg>` output.
pub(crate) fn parse_version_name(dumpsys_text: &str) -> Option<String> {
    for line in dumpsys_text.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("versionName=") {
            let ver = rest.split_whitespace().next().unwrap_or("").trim();
            if !ver.is_empty() {
                return Some(ver.to_string());
            }
        }
    }
    None
}

/// Installs the official 64-bit WeChat or QQ APK into MuMu12 via `adb -s <serial> install -r`.
pub fn install_social_app_apk(
    adb: &Path,
    serial: &str,
    kind: SocialAppKind,
    apk_path: &Path,
    log_cb: &(dyn Fn(&str) + Sync),
) -> Result<Option<String>, String> {
    if !apk_path.is_file() {
        return Err(format!("APK 文件不存在：{}", apk_path.display()));
    }
    let _conn_out = hidden_command(adb).args(["connect", serial]).output();
    log_cb(&format!(
        "正在通过 ADB 向 MuMu12 推送安装 {}（包体较大，约需 20~60 秒）…",
        kind.display_name()
    ));
    run_adb_install_apk(adb, serial, apk_path, false)?;

    let installed_ver = hidden_command(adb)
        .args(["-s", serial, "shell", "dumpsys", "package", kind.package_name()])
        .output()
        .ok()
        .filter(|cp| cp.status.success())
        .and_then(|cp| parse_version_name(&decode_output(&cp).0));
    log_cb(&format!(
        "{} 安装成功（包名 {}，已装版本 {:?}）",
        kind.display_name(),
        kind.package_name(),
        installed_ver
    ));
    Ok(installed_ver)
}
