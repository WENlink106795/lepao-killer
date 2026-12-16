//! Verified HTTP streaming downloads with magic-byte and SHA-256 enforcement.
//!
//! Every download validates leading magic bytes (`MZ` for PE/NSIS `.exe`, `PK\x03\x04` for `.apk`)
//! on the first chunk to abort early on `HTTP 200` HTML rate-limit/error pages, hashes the full
//! stream with `Sha256`, and atomically renames the `.part` file only after all checks pass.

use crate::storage::detect_system_proxy_url;
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

/// Parameters for a streaming, magic-byte- and SHA-256-verified HTTP download.
pub(crate) struct DownloadVerifySpec<'a> {
    pub url: &'a str,
    pub dest: &'a Path,
    pub prefer_direct: bool,
    pub timeout_secs: u64,
    pub expected_magic: &'a [u8],
    pub min_bytes: u64,
    pub expected_sha256: Option<&'a str>,
    pub label: &'a str,
}

/// Builds ordered `reqwest::Client` candidates (direct vs system proxy) based on `prefer_direct`.
pub(crate) fn build_http_clients(prefer_direct: bool, timeout_secs: u64) -> Vec<reqwest::Client> {
    let ua = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 LepaoProvisioner/1.3.0";
    let direct = reqwest::Client::builder()
        .no_proxy()
        .connect_timeout(Duration::from_secs(12))
        .timeout(Duration::from_secs(timeout_secs))
        .user_agent(ua)
        .build()
        .ok();
    let proxied = detect_system_proxy_url().and_then(|proxy_url| {
        let proxy = reqwest::Proxy::all(&proxy_url).ok()?;
        reqwest::Client::builder()
            .proxy(proxy)
            .connect_timeout(Duration::from_secs(12))
            .timeout(Duration::from_secs(timeout_secs))
            .user_agent(ua)
            .build()
            .ok()
    });

    let ordered = if prefer_direct {
        [direct, proxied]
    } else {
        [proxied, direct]
    };
    ordered.into_iter().flatten().collect()
}

/// Executes an async HTTP closure on a dedicated scoped current-thread Tokio runtime.
pub(crate) fn run_blocking_http<F, Fut, T>(f: F) -> Result<T, String>
where
    F: FnOnce() -> Fut + Send,
    Fut: std::future::Future<Output = Result<T, String>>,
    T: Send,
{
    thread::scope(|s| {
        s.spawn(|| {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|e| format!("创建 Tokio 运行时失败: {e}"))?;
            rt.block_on(f())
        })
        .join()
        .map_err(|_| "下载线程异常终止".to_string())?
    })
}

/// Extracts a quoted `.exe` HTTP URL from a single JS assignment line matching `marker`.
fn extract_quoted_exe_on_line(line: &str, marker: &str) -> Option<String> {
    let pos = line.find(marker)?;
    let eq_pos = line[pos + marker.len()..].find('=')?;
    let rhs = line[pos + marker.len() + eq_pos + 1..].trim();
    for quote in ['"', '\''] {
        let Some(stripped) = rhs.strip_prefix(quote) else { continue; };
        let Some(end_q) = stripped.find(quote) else { continue; };
        let url = stripped[..end_q].trim();
        if url.starts_with("http") && url.to_ascii_lowercase().contains(".exe") {
            return Some(url.to_string());
        }
    }
    None
}

/// Scans HTML for any `https://...netease.com/...exe` link as a fallback.
fn scan_netease_exe_url(html: &str) -> Option<String> {
    let mut rest = html;
    while let Some(idx) = rest.find("https://") {
        let cand_slice = &rest[idx..];
        let end = cand_slice
            .find(|c: char| matches!(c, '"' | '\'' | '<' | '>' | ' ' | '\r' | '\n' | '\t'))
            .unwrap_or(cand_slice.len());
        let url = &cand_slice[..end];
        let lower = url.to_ascii_lowercase();
        if lower.contains("netease.com/") && lower.contains(".exe") {
            return Some(url.to_string());
        }
        rest = &cand_slice[8.min(cand_slice.len())..];
    }
    None
}

/// Extracts the signed `https://...gdl.netease.com/MuMuNG-setup-*.exe?...` link from NetEase's `offline_installer_64` HTML.
pub fn extract_offline_mumu_exe_url(html: &str) -> Option<String> {
    for marker in ["win64_link", "pc_link"] {
        for line in html.lines() {
            if let Some(url) = extract_quoted_exe_on_line(line, marker) {
                return Some(url);
            }
        }
    }
    scan_netease_exe_url(html)
}

/// Derives a sanitized `.exe` filename from a download URL, falling back to `MuMuPlayer-12-Installer.exe`.
pub(crate) fn installer_filename_from_url(url: &str) -> String {
    let clean = url.split('?').next().unwrap_or(url);
    if let Some(last) = clean.rsplit('/').next() {
        let trimmed = last.trim();
        let valid_chars = trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
        if trimmed.to_ascii_lowercase().ends_with(".exe") && !trimmed.is_empty() && valid_chars {
            return trimmed.to_string();
        }
    }
    "MuMuPlayer-12-Installer.exe".to_string()
}

/// Checks leading magic bytes as the first chunk(s) arrive.
fn check_magic_prefix(
    chunk: &[u8],
    header_buf: &mut Vec<u8>,
    expected_magic: &[u8],
) -> Result<(), String> {
    if header_buf.len() >= expected_magic.len() {
        return Ok(());
    }
    let need = expected_magic.len() - header_buf.len();
    header_buf.extend_from_slice(&chunk[..need.min(chunk.len())]);
    if header_buf.len() == expected_magic.len() && header_buf.as_slice() != expected_magic {
        return Err("远端返回了非安装包内容（可能为限流或错误网页）".to_string());
    }
    Ok(())
}

/// Emits periodic download progress logs by percentage or megabytes transferred.
fn report_download_progress(
    downloaded: u64,
    total_opt: Option<u64>,
    next_pct: &mut u64,
    next_mb: &mut u64,
    label: &str,
    log_cb: &(dyn Fn(&str) + Sync),
) {
    if let Some(tot) = total_opt {
        let pct = (downloaded * 100) / tot;
        if pct >= *next_pct && *next_pct < 100 {
            log_cb(&format!(
                "正在下载{label}：{:.1} / {:.1} MB ({pct}%)",
                downloaded as f64 / 1_048_576.0,
                tot as f64 / 1_048_576.0
            ));
            *next_pct = ((pct / 15) + 1) * 15;
        }
    } else if downloaded >= *next_mb {
        log_cb(&format!(
            "正在下载{label}：已传输 {:.1} MB…",
            downloaded as f64 / 1_048_576.0
        ));
        *next_mb += 35 * 1024 * 1024;
    }
}

/// Verifies minimum file size and optional SHA-256 digest after streaming completes.
fn verify_stream_integrity(
    downloaded: u64,
    min_bytes: u64,
    hasher: Sha256,
    expected_sha256: Option<&str>,
) -> Result<(), String> {
    if downloaded < min_bytes {
        return Err(format!(
            "下载文件体积过小（仅 {:.2} MB，预期至少 {:.0} MB）",
            downloaded as f64 / 1_048_576.0,
            min_bytes as f64 / 1_048_576.0
        ));
    }
    let Some(exp_sha) = expected_sha256 else {
        return Ok(());
    };
    let digest_bytes = hasher.finalize();
    let mut actual_hex = String::with_capacity(64);
    for b in digest_bytes {
        use std::fmt::Write as _;
        let _fmt_ok = write!(&mut actual_hex, "{b:02x}");
    }
    if !actual_hex.eq_ignore_ascii_case(exp_sha.trim()) {
        return Err(format!(
            "SHA-256 完整性校验未通过（期望 {}…，实际 {}…）",
            &exp_sha[..12.min(exp_sha.len())],
            &actual_hex[..12]
        ));
    }
    Ok(())
}

/// Streams a single HTTP response body into `tmp` while hashing and checking magic bytes.
async fn write_response_to_tmp(
    mut resp: reqwest::Response,
    tmp: &Path,
    spec: &DownloadVerifySpec<'_>,
    log_cb: &(dyn Fn(&str) + Sync),
) -> Result<u64, String> {
    let total_opt = resp.content_length().filter(|&n| n > 0);
    let file = File::create(tmp).map_err(|e| format!("创建临时下载文件失败: {e}"))?;
    let mut writer = BufWriter::with_capacity(256 * 1024, file);
    let mut hasher = Sha256::new();
    let mut downloaded: u64 = 0;
    let mut header_buf: Vec<u8> = Vec::with_capacity(spec.expected_magic.len());
    let mut next_pct: u64 = 15;
    let mut next_mb: u64 = 35 * 1024 * 1024;

    while let Some(chunk) = resp.chunk().await.map_err(|e| format!("读取下载数据流中断: {e}"))? {
        if chunk.is_empty() {
            continue;
        }
        check_magic_prefix(&chunk, &mut header_buf, spec.expected_magic)?;
        let wr_res = writer.write_all(&chunk).map_err(|e| format!("写入磁盘失败: {e}"));
        wr_res?;
        hasher.update(&chunk);
        downloaded += chunk.len() as u64;
        report_download_progress(downloaded, total_opt, &mut next_pct, &mut next_mb, spec.label, log_cb);
    }

    let fl_res = writer.flush().map_err(|e| format!("刷新磁盘缓冲失败: {e}"));
    fl_res?;
    drop(writer);
    verify_stream_integrity(downloaded, spec.min_bytes, hasher, spec.expected_sha256)?;
    Ok(downloaded)
}

/// Downloads `spec.url` into `spec.dest` atomically, validating magic bytes, min size, and SHA-256.
pub(crate) fn stream_download_verified(
    spec: &DownloadVerifySpec<'_>,
    log_cb: &(dyn Fn(&str) + Sync),
) -> Result<(PathBuf, u64), String> {
    if let Some(parent) = spec.dest.parent() {
        let mk_res = std::fs::create_dir_all(parent).map_err(|e| format!("创建下载缓存目录失败: {e}"));
        mk_res?;
    }

    run_blocking_http(|| async move {
        let clients = build_http_clients(spec.prefer_direct, spec.timeout_secs);
        if clients.is_empty() {
            return Err("无法初始化 HTTP 下载客户端".to_string());
        }

        let mut last_err = "未知网络错误".to_string();
        for client in clients {
            let req_res = client.get(spec.url).send().await;
            let resp = match req_res {
                Ok(r) if r.status().is_success() => r,
                Ok(r) => {
                    last_err = format!("HTTP 状态码 {}", r.status());
                    continue;
                }
                Err(e) => {
                    last_err = format!("连接失败: {e}");
                    continue;
                }
            };

            let fname = spec.dest.file_name().and_then(|n| n.to_str()).unwrap_or("download.bin");
            let tmp = spec.dest.with_file_name(format!(".{fname}.{}.part", std::process::id()));
            match write_response_to_tmp(resp, &tmp, spec, log_cb).await {
                Ok(bytes_len) => {
                    if spec.dest.exists() {
                        let _rm_old = std::fs::remove_file(spec.dest);
                    }
                    let rn_res = std::fs::rename(&tmp, spec.dest).map_err(|e| format!("保存下载文件失败: {e}"));
                    rn_res?;
                    return Ok((spec.dest.to_path_buf(), bytes_len));
                }
                Err(err) => {
                    let _rm_tmp = std::fs::remove_file(&tmp);
                    last_err = err;
                }
            }
        }
        Err(last_err)
    })
}

/// Best-effort query to NetEase's official MuMu version metadata endpoint (e.g. `V6.8.23`).
pub(crate) fn fetch_latest_mumu_version_label() -> Option<String> {
    run_blocking_http(|| async {
        let clients = build_http_clients(true, 8);
        for client in clients {
            let Ok(resp) = client.get(super::MUMU_VERSION_INFO_API).send().await else {
                continue;
            };
            if !resp.status().is_success() {
                continue;
            }
            let Ok(body) = resp.json::<serde_json::Value>().await else {
                continue;
            };
            if let Some(ver) = body
                .get("data")
                .and_then(|d| d.as_array())
                .and_then(|arr| {
                    arr.iter()
                        .find(|item| item.get("platform").and_then(|p| p.as_str()) == Some("win"))
                        .or_else(|| arr.first())
                })
                .and_then(|item| item.get("version"))
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|v| !v.is_empty())
            {
                return Ok(format!("V{}", ver.trim_start_matches(['V', 'v'])));
            }
        }
        Err("unavailable".to_string())
    })
    .ok()
}
