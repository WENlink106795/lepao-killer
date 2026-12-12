//! Unit tests for SHA-256 verification, NetEase URL extraction, APK discovery, and streaming downloads.

use super::http_download::{stream_download_verified, DownloadVerifySpec};
use super::*;
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::net::TcpListener;

#[test]
fn sha256_file_computes_exact_lowercase_hex() {
    let dir = std::env::temp_dir().join(format!("lepao-sha-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file_path = dir.join("sample.bin");
    std::fs::write(&file_path, b"budao-lepao-4.3.1").unwrap();

    let digest = sha256_file(&file_path).unwrap();
    let mut expected = Sha256::new();
    expected.update(b"budao-lepao-4.3.1");
    let exp_hex: String = expected
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    assert_eq!(digest, exp_hex);
    assert_eq!(digest.len(), 64);

    let _rm_dir = std::fs::remove_dir_all(&dir);
}

#[test]
fn find_local_lepao_apk_verifies_strict_sha256() {
    let dir = std::env::temp_dir().join(format!("lepao-apk-test-{}", std::process::id()));
    let sub = dir.join("02-安装包");
    std::fs::create_dir_all(&sub).unwrap();
    let apk_file = sub.join(EXPECTED_APK_FILENAME);
    std::fs::write(&apk_file, b"fake-apk-bytes-for-test").unwrap();

    let digest = sha256_file(&apk_file).unwrap();
    assert!(find_local_lepao_apk_with_sha256(&[sub.clone()], &"0".repeat(64)).is_none());
    let found = find_local_lepao_apk_with_sha256(&[dir.clone()], &digest);
    assert!(found.is_some());
    assert_eq!(
        found.unwrap().file_name().and_then(|n| n.to_str()),
        Some(EXPECTED_APK_FILENAME)
    );

    let _rm_dir = std::fs::remove_dir_all(&dir);
}

#[test]
fn parse_version_code_from_dumpsys() {
    let dump = "  Package [com.lptiyu.tanke] (12345):\n    versionCode=231 minSdk=24 targetSdk=30\n    versionName=4.3.1";
    assert_eq!(parse_version_code(dump), Some(231));
    assert_eq!(parse_version_code("no version here"), None);
}

#[test]
fn extract_offline_mumu_exe_url_parses_adl_netease_page() {
    let sample_html = r#"
    <script>
      var android_link = "http://mumu.163.com";
      var pc_link = "https://a11.gdl.netease.com/MuMuNG-setup-V4.1.4.3475-1108101437.exe?key1=abc&key2=def";
      var win64_link = "";
    </script>
    "#;
    assert_eq!(
        extract_offline_mumu_exe_url(sample_html),
        Some("https://a11.gdl.netease.com/MuMuNG-setup-V4.1.4.3475-1108101437.exe?key1=abc&key2=def".to_string())
    );
}

#[test]
fn build_lepao_apk_sources_prioritizes_by_proxy_state() {
    let direct_sources = build_lepao_apk_download_sources(None, false);
    assert!(direct_sources.len() >= 6);
    assert!(direct_sources[0].0.starts_with("https://g.blfrp.cn/"));
    assert!(direct_sources[0].1);

    let proxied_sources = build_lepao_apk_download_sources(None, true);
    assert!(proxied_sources[0].0.starts_with("https://github.com/WENlink106795/"));
    assert!(!proxied_sources[0].1);
}

/// Spawns a single-use local HTTP server serving `body` to test `stream_download_verified`.
fn spawn_mock_dl_server(body: Vec<u8>, max_conns: usize) -> (std::net::SocketAddr, std::thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = std::thread::spawn(move || {
        for _ in 0..max_conns {
            let Ok((mut sock, _)) = listener.accept() else { break; };
            let mut req = [0u8; 512];
            let _read_res = sock.read(&mut req);
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _wr_hdr = sock.write_all(resp.as_bytes());
            let _wr_body = sock.write_all(&body);
        }
    });
    (addr, handle)
}

#[test]
fn stream_download_verified_enforces_magic_and_sha256() {
    let payload = b"PK\x03\x04mock-apk-payload-bytes-v4.3.1";
    let mut hasher = Sha256::new();
    hasher.update(payload);
    let expected_sha: String = hasher.finalize().iter().map(|b| format!("{b:02x}")).collect();

    let (addr_bad, h_bad) = spawn_mock_dl_server(b"<html>Rate Limited</html>".to_vec(), 2);
    let dir = std::env::temp_dir().join(format!("lepao-dl-test-{}", std::process::id()));
    let bad_dest = dir.join("bad.apk");
    let bad_url = format!("http://{addr_bad}/bad.apk");
    let bad_spec = DownloadVerifySpec {
        url: &bad_url,
        dest: &bad_dest,
        prefer_direct: true,
        timeout_secs: 5,
        expected_magic: b"PK\x03\x04",
        min_bytes: 8,
        expected_sha256: Some(&expected_sha),
        label: "测试包",
    };
    let bad_res = stream_download_verified(&bad_spec, &|_| {});
    assert!(bad_res.is_err());
    assert!(!bad_dest.exists());
    drop(h_bad);

    let (addr_ok, h_ok) = spawn_mock_dl_server(payload.to_vec(), 1);
    let ok_dest = dir.join("good.apk");
    let ok_url = format!("http://{addr_ok}/good.apk");
    let ok_spec = DownloadVerifySpec {
        url: &ok_url,
        dest: &ok_dest,
        prefer_direct: true,
        timeout_secs: 5,
        expected_magic: b"PK\x03\x04",
        min_bytes: 8,
        expected_sha256: Some(&expected_sha),
        label: "测试包",
    };
    let (saved, size) = stream_download_verified(&ok_spec, &|_| {}).unwrap();
    assert_eq!(size, payload.len() as u64);
    assert_eq!(sha256_file(&saved).unwrap(), expected_sha);
    let _join_ok = h_ok.join();
    let _rm_dir = std::fs::remove_dir_all(&dir);
}

#[test]
fn constants_match_locked_spec() {
    assert_eq!(EXPECTED_APK_FILENAME, "budao-lepao-4.3.1.apk");
    assert_eq!(
        EXPECTED_APK_SHA256,
        "48f0b9a90e3844db2fec8e11ec7d7ee836fa5338d12917e7c85023c259a68c5b"
    );
    assert_eq!(
        DEFAULT_MUMU_DL_API,
        "https://mumu.nie.netease.com/api/dl/win?channel=gw-win"
    );
}
