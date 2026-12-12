//! Pure-sync local HTTP gateway client (`127.0.0.1:<port>/player/window`) with zero Tokio/proxy overhead.
//!
//! Using raw `std::net::TcpStream` against loopback keeps 33Hz sensor injection under `5ms`
//! and avoids accidental hijacking by host HTTP/SOCKS proxies. All responses must be checked
//! via [`check_gateway_json_errcode`] because HTTP 200 can still carry non-zero `errcode`.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

static GATEWAY_REQ_SEQ: AtomicU64 = AtomicU64::new(1);

/// Finds the end of HTTP headers (`\r\n\r\n` or `\n\n`), returning `(header_end, body_start)`.
pub(crate) fn find_header_end(buf: &[u8]) -> Option<(usize, usize)> {
    if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
        return Some((pos, pos + 4));
    }
    if let Some(pos) = buf.windows(2).position(|w| w == b"\n\n") {
        return Some((pos, pos + 2));
    }
    None
}

/// Parses a MuMu JSON response body and returns `Err` when `errcode` is non-zero.
///
/// MuMu's gateway and `MuMuManager` CLI both return HTTP 200 / exit code 0 even on API errors
/// (for example `errcode: -100` or `errcode: 302`), so `errcode == 0` must be verified explicitly.
pub(crate) fn check_gateway_json_errcode(
    body: &str,
    context: &str,
) -> Result<serde_json::Value, String> {
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return Ok(serde_json::Value::Null);
    }
    let val: serde_json::Value =
        serde_json::from_str(trimmed).map_err(|e| format!("{context} 响应非 JSON: {e}"))?;
    if let Some(errcode) = val.get("errcode").and_then(|v| v.as_i64()) {
        if errcode != 0 {
            let msg = val
                .get("errmsg")
                .or_else(|| val.get("message"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            return Err(format!("{context} 返回错误 errcode={errcode} {msg}").trim().to_string());
        }
    }
    Ok(val)
}

fn parse_content_length(head_bytes: &[u8]) -> Option<usize> {
    let head_str = String::from_utf8_lossy(head_bytes);
    for line in head_str.lines().skip(1) {
        let Some((k, v)) = line.split_once(':') else { continue; };
        if k.trim().eq_ignore_ascii_case("content-length") {
            return v.trim().parse::<usize>().ok();
        }
    }
    None
}

fn read_http_response(stream: &mut TcpStream) -> Result<Vec<u8>, String> {
    let mut raw = Vec::with_capacity(512);
    let mut tmp = [0u8; 2048];
    let mut header_end: Option<(usize, usize)> = None;
    let mut content_length: Option<usize> = None;

    loop {
        match stream.read(&mut tmp) {
            Ok(0) => break,
            Ok(n) => {
                raw.extend_from_slice(&tmp[..n]);
                if header_end.is_none() {
                    if let Some((h_end, b_start)) = find_header_end(&raw) {
                        header_end = Some((h_end, b_start));
                        content_length = parse_content_length(&raw[..h_end]);
                    }
                }
                if let (Some((_, b_start)), Some(cl)) = (header_end, content_length) {
                    if raw.len().saturating_sub(b_start) >= cl {
                        break;
                    }
                }
                if raw.len() > 256 * 1024 {
                    break;
                }
            }
            Err(e)
                if e.kind() == std::io::ErrorKind::WouldBlock
                    || e.kind() == std::io::ErrorKind::TimedOut =>
            {
                if let (Some((_, b_start)), Some(cl)) = (header_end, content_length) {
                    if raw.len().saturating_sub(b_start) >= cl {
                        break;
                    }
                }
                return Err(format!("读取 MuMu 网关响应超时: {e}"));
            }
            Err(e) => return Err(format!("读取 MuMu 网关响应失败: {e}")),
        }
    }
    Ok(raw)
}

/// Posts an action payload to `127.0.0.1:<port>/player/window` with the default 1200ms timeout.
pub(crate) fn post_gateway_window_at(
    port: u16,
    action: &str,
    params: serde_json::Value,
) -> Result<serde_json::Value, String> {
    post_gateway_window_at_with_timeout(port, action, params, Duration::from_millis(1200))
}

/// Posts an action payload to `127.0.0.1:<port>/player/window` with an explicit socket timeout.
pub(crate) fn post_gateway_window_at_with_timeout(
    port: u16,
    action: &str,
    params: serde_json::Value,
    timeout: Duration,
) -> Result<serde_json::Value, String> {
    if port == 0 {
        return Err("网关端口无效 (0)".to_string());
    }
    let seq = GATEWAY_REQ_SEQ.fetch_add(1, Ordering::Relaxed);
    let payload = serde_json::json!({
        "id": seq.to_string(),
        "action": action,
        "params": params,
    });
    let body_bytes =
        serde_json::to_vec(&payload).map_err(|e| format!("序列化网关请求失败: {e}"))?;

    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let mut stream = TcpStream::connect_timeout(&addr, timeout)
        .map_err(|e| format!("连接 MuMu 网关 127.0.0.1:{port} 失败: {e}"))?;
    let _nodelay = stream.set_nodelay(true);
    let _rt = stream.set_read_timeout(Some(timeout));
    let _wt = stream.set_write_timeout(Some(timeout));

    let header = format!(
        "POST /player/window HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body_bytes.len()
    );
    stream
        .write_all(header.as_bytes())
        .and_then(|_| stream.write_all(&body_bytes))
        .and_then(|_| stream.flush())
        .map_err(|e| format!("发送 MuMu 网关请求失败: {e}"))?;

    let raw = read_http_response(&mut stream)?;
    let (h_end, b_start) =
        find_header_end(&raw).ok_or_else(|| "MuMu 网关返回格式无效（缺少 HTTP 响应头）".to_string())?;
    let head_str = String::from_utf8_lossy(&raw[..h_end]);
    let status_line = head_str.lines().next().unwrap_or("");
    let status_code = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(0);
    if status_code != 200 {
        return Err(format!("MuMu 网关 HTTP 状态异常: {status_line}"));
    }

    let content_length = parse_content_length(&raw[..h_end]);
    let body_slice = match content_length {
        Some(cl) => &raw[b_start..(b_start + cl).min(raw.len())],
        None => &raw[b_start..],
    };
    check_gateway_json_errcode(&String::from_utf8_lossy(body_slice), "MuMu 网关")
}
