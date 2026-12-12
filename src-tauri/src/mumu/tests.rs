//! Unit tests for MuMu instance parsing, coordinate transforms, HTTP gateway, and 33Hz StepFeeder.

use super::discovery::mumu_root_from_path;
use super::gateway::find_header_end;
use super::*;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

fn extract_content_length(head: &str) -> usize {
    for line in head.lines() {
        let Some((k, v)) = line.split_once(':') else { continue; };
        if k.trim().eq_ignore_ascii_case("content-length") {
            return v.trim().parse().unwrap_or(0);
        }
    }
    0
}

fn read_mock_json_request(sock: &mut TcpStream) -> Option<serde_json::Value> {
    let mut raw = Vec::new();
    let mut tmp = [0u8; 2048];
    let mut body_start = None;
    let mut content_len = 0usize;
    while let Ok(n) = sock.read(&mut tmp) {
        if n == 0 {
            break;
        }
        raw.extend_from_slice(&tmp[..n]);
        if body_start.is_none() {
            if let Some((_, b)) = find_header_end(&raw) {
                body_start = Some(b);
                content_len = extract_content_length(&String::from_utf8_lossy(&raw[..b]));
            }
        }
        if body_start.is_some_and(|b| raw.len().saturating_sub(b) >= content_len) {
            break;
        }
    }
    let b = body_start?;
    let end = (b + content_len).min(raw.len());
    serde_json::from_slice(&raw[b..end]).ok()
}

#[test]
fn parse_single_array_and_map_instances() {
    let map_json = r#"{
        "0": {"index": "0", "name": "MuMu 15", "android_version": "15.0", "is_process_started": true, "is_android_started": true, "adb_host_ip": "127.0.0.1", "adb_port": 16384},
        "1": {"index": 1, "name": "MuMu 12", "android_version": "12.0", "is_process_started": true, "is_android_started": false, "adb_host_ip": "127.0.0.1", "adb_port": 16416}
    }"#;
    let list = parse_mumu_instances_json(map_json);
    assert_eq!(list.len(), 2);
    assert_eq!(list[0].index, 0);
    assert_eq!(list[1].index, 1);
    assert_eq!(list[1].adb_port, 16416);

    let arr_json = r#"[{"index": 2, "android_version": "12.1", "is_android_started": true, "adb_port": "16448"}]"#;
    let arr = parse_mumu_instances_json(arr_json);
    assert_eq!(arr.len(), 1);
    assert_eq!(arr[0].index, 2);
    assert_eq!(arr[0].adb_port, 16448);

    let single_json = r#"{"index": 0, "name": "Single", "android_version": "12.0"}"#;
    let single = parse_mumu_instances_json(single_json);
    assert_eq!(single.len(), 1);
    assert_eq!(single[0].name, "Single");
}

#[test]
fn never_picks_android15_when_android12_exists() {
    let instances = parse_mumu_instances_json(
        r#"{
            "0": {"index": 0, "name": "A15 Running", "android_version": "15.0", "is_process_started": true, "is_android_started": true, "adb_host_ip": "127.0.0.1", "adb_port": 16384},
            "1": {"index": 1, "name": "A12 Stopped", "android_version": "12.0", "is_process_started": false, "is_android_started": false, "adb_host_ip": "127.0.0.1", "adb_port": 16416},
            "2": {"index": 2, "name": "A12 Running", "android_version": "12.0", "is_process_started": true, "is_android_started": true, "adb_host_ip": "127.0.0.1", "adb_port": 16448}
        }"#,
    );
    let picked = select_preferred_instance(&instances, "12", None).expect("must select A12");
    assert_eq!(picked.index, 2);
    assert!(picked.android_version.starts_with("12"));

    // Even if only stopped A12 exists vs running A15, A12 still wins!
    let only_stopped_a12 = vec![instances[0].clone(), instances[1].clone()];
    let picked2 = select_preferred_instance(&only_stopped_a12, "12", None).expect("must select stopped A12");
    assert_eq!(picked2.index, 1);
}

#[test]
fn convert_wgs84_applies_offset_before_coord_transform() {
    let mut client = MumuClient {
        vm_index: 0,
        gateway_port: DEFAULT_GATEWAY_PORT,
        manager_path: None,
        adb_path: None,
        serial: "127.0.0.1:16384".to_string(),
        mumu_coord: "bd09".to_string(),
        offset_north_m: 12.5,
        offset_east_m: -8.0,
    };
    let lat = 39.904200;
    let lon = 116.407400;
    let (mlat, mlon) = meters_per_degree(lat);
    let adj_lat = lat + 12.5 / mlat;
    let adj_lon = lon - 8.0 / mlon;

    let (bd_lat, bd_lon) = client.convert_wgs84_for_mumu(lat, lon).unwrap();
    let (exp_bd_lon, exp_bd_lat) = wgs84_to_bd09(adj_lon, adj_lat);
    assert!((bd_lat - exp_bd_lat).abs() < 1e-10);
    assert!((bd_lon - exp_bd_lon).abs() < 1e-10);

    client.mumu_coord = "gcj02".to_string();
    let (gcj_lat, gcj_lon) = client.convert_wgs84_for_mumu(lat, lon).unwrap();
    let (exp_gcj_lon, exp_gcj_lat) = wgs84_to_gcj02(adj_lon, adj_lat);
    assert!((gcj_lat - exp_gcj_lat).abs() < 1e-10);
    assert!((gcj_lon - exp_gcj_lon).abs() < 1e-10);

    client.mumu_coord = "wgs84".to_string();
    let (w_lat, w_lon) = client.convert_wgs84_for_mumu(lat, lon).unwrap();
    assert!((w_lat - adj_lat).abs() < 1e-10);
    assert!((w_lon - adj_lon).abs() < 1e-10);
}

#[test]
fn parse_gps_dumpsys_ignores_stale_passive_provider() {
    let dump = "\
  passive provider:
    last location=Location[gps 38.000000,115.000000 hAcc=10]
  gps provider:
    last location=Location[gps 39.904200,116.407400 hAcc=5 et=+10s]
  network provider:
    last location=Location[network 31.2304,121.4737]";
    let loc = parse_gps_location_from_dumpsys(dump);
    assert_eq!(loc, Some((39.904200, 116.407400)));

    let only_passive = "\
  passive provider:
    last location=Location[gps 38.000000,115.000000 hAcc=10]";
    assert_eq!(parse_gps_location_from_dumpsys(only_passive), None);
}

#[test]
fn step_feeder_cadence_and_lifecycle() {
    let client = MumuClient {
        vm_index: 0,
        gateway_port: DEFAULT_GATEWAY_PORT,
        manager_path: None,
        adb_path: None,
        serial: "127.0.0.1:16384".to_string(),
        mumu_coord: "bd09".to_string(),
        offset_north_m: 0.0,
        offset_east_m: 0.0,
    };
    let feeder = StepFeeder::new(client, 120.0);
    assert_eq!(feeder.cadence(), MAX_CADENCE_SPM);
    feeder.set_cadence(20.0);
    assert_eq!(feeder.cadence(), MIN_CADENCE_SPM);
    feeder.set_cadence(76.0);
    assert_eq!(feeder.cadence(), 76.0);
    assert!(!feeder.is_active());

    // Verify 6'40"/km (9.0 km/h -> 173 spm) vs 5'20"/km (11.25 km/h -> 184.25 spm) produce distinct un-pinned shake rates
    let slow_shake = spm_to_shake_rate(173.0);
    let fast_shake = spm_to_shake_rate(184.25);
    assert!(slow_shake > MIN_CADENCE_SPM && slow_shake < MAX_CADENCE_SPM);
    assert!(fast_shake > slow_shake && fast_shake < MAX_CADENCE_SPM);
    assert!((fast_shake - slow_shake) > 4.5);

    feeder.start();
    assert!(feeder.is_active());
    feeder.pause();
    assert!(!feeder.is_active());
    feeder.resume();
    assert!(feeder.is_active());
    feeder.stop();
    assert!(!feeder.is_active());
    assert_eq!(feeder.steps(), 0);
}

#[test]
fn discover_gateway_port_reads_vm_config_and_falls_back_to_24576() {
    let tmp = std::env::temp_dir().join(format!(
        "lepao_mumu_vmcfg_{}_{}",
        std::process::id(),
        chrono::Local::now().timestamp_nanos_opt().unwrap_or(0)
    ));
    let vm_cfg_dir = tmp.join("vms").join("MuMuPlayer-12.0-0").join("configs");
    std::fs::create_dir_all(&vm_cfg_dir).unwrap();
    std::fs::write(
        vm_cfg_dir.join("vm_config.json"),
        r#"{"vm":{"nat":{"port_forward":{"gateway":{"host_port":24999}}}}}"#,
    )
    .unwrap();

    assert_eq!(discover_gateway_port(&[tmp.clone()], 0), 24999);
    assert_eq!(discover_gateway_port(&[tmp.clone()], 1), DEFAULT_GATEWAY_PORT);

    // Also verify mumu_root_from_path resolves nx_device/12.0/shell/MuMuNxDevice.exe to install root
    let nx_main = tmp.join("nx_main");
    let nx_shell = tmp.join("nx_device").join("12.0").join("shell");
    std::fs::create_dir_all(&nx_main).unwrap();
    std::fs::create_dir_all(&nx_shell).unwrap();
    let fake_exe = nx_shell.join("MuMuNxDevice.exe");
    std::fs::write(&fake_exe, b"").unwrap();
    assert_eq!(mumu_root_from_path(&fake_exe).as_deref(), Some(tmp.as_path()));

    let _rm = std::fs::remove_dir_all(&tmp);
}

#[test]
fn http_gateway_mock_server_handles_location_shake_and_errcode() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock gateway");
    let port = listener.local_addr().unwrap().port();
    let captured = Arc::new(Mutex::new(Vec::<serde_json::Value>::new()));
    let captured_srv = Arc::clone(&captured);

    let srv = thread::spawn(move || {
        for idx in 0..3 {
            let (mut sock, _) = listener.accept().unwrap();
            let json_body = read_mock_json_request(&mut sock).expect("valid json payload");
            let id_str = json_body["id"].as_str().unwrap_or("1").to_string();
            captured_srv.lock().unwrap().push(json_body);

            let resp_json = if idx < 2 {
                format!(r#"{{"id":"{id_str}","errcode":0,"message":"OK"}}"#)
            } else {
                format!(r#"{{"id":"{id_str}","errcode":500,"errmsg":"mock fail"}}"#)
            };
            let http_resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                resp_json.len(),
                resp_json
            );
            sock.write_all(http_resp.as_bytes()).unwrap();
        }
    });

    let client = MumuClient {
        vm_index: 0,
        gateway_port: port,
        manager_path: None,
        adb_path: None,
        serial: "127.0.0.1:16384".to_string(),
        mumu_coord: "bd09".to_string(),
        offset_north_m: 0.0,
        offset_east_m: 0.0,
    };

    client.set_wgs84(39.9042, 116.4074).expect("gateway location ok");
    client.shake().expect("gateway shake ok");
    let err = client.shake().unwrap_err();
    assert!(err.contains("errcode=500"));

    srv.join().unwrap();
    let reqs = captured.lock().unwrap();
    assert_eq!(reqs.len(), 3);
    assert_eq!(reqs[0]["action"], "location");
    let (exp_lon, exp_lat) = wgs84_to_bd09(116.4074, 39.9042);
    assert!((reqs[0]["params"]["latitude"].as_f64().unwrap() - exp_lat).abs() < 1e-8);
    assert!((reqs[0]["params"]["longitude"].as_f64().unwrap() - exp_lon).abs() < 1e-8);
    assert_eq!(reqs[1]["action"], "tool_click");
    assert_eq!(reqs[1]["params"]["type"], "shake");
}

fn spawn_mock_gateway(
    reject_gravity: bool,
) -> (u16, Arc<Mutex<Vec<serde_json::Value>>>, Arc<AtomicBool>, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock gateway");
    let port = listener.local_addr().unwrap().port();
    let captured = Arc::new(Mutex::new(Vec::<serde_json::Value>::new()));
    let captured_srv = Arc::clone(&captured);
    let stop_flag = Arc::new(AtomicBool::new(false));
    let stop_srv = Arc::clone(&stop_flag);

    let handle = thread::spawn(move || {
        let _nb = listener.set_nonblocking(true);
        while !stop_srv.load(Ordering::SeqCst) {
            match listener.accept() {
                Ok((mut sock, _)) => {
                    let _rt = sock.set_read_timeout(Some(Duration::from_millis(200)));
                    let Some(json_body) = read_mock_json_request(&mut sock) else { continue; };
                    let id_str = json_body["id"].as_str().unwrap_or("1").to_string();
                    let is_gravity = json_body["action"] == "gravity";
                    captured_srv.lock().unwrap().push(json_body);
                    let resp = if reject_gravity && is_gravity {
                        format!(r#"{{"id":"{id_str}","errcode":302,"message":"API_ACTION_NOT_SUPPORTED"}}"#)
                    } else {
                        format!(r#"{{"id":"{id_str}","errcode":0,"message":"OK"}}"#)
                    };
                    let http_resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        resp.len(),
                        resp
                    );
                    let _wr = sock.write_all(http_resp.as_bytes());
                }
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(5));
                }
                Err(_) => break,
            }
        }
    });
    (port, captured, stop_flag, handle)
}

#[test]
fn step_feeder_streams_33hz_gravity_waveform_and_falls_back_to_shake() {
    // Part A: 33Hz gravity stream + pause settle-to-gravity + stop
    let (port_a, captured_a, stop_srv_a, srv_a) = spawn_mock_gateway(false);
    let client_a = MumuClient {
        vm_index: 0,
        gateway_port: port_a,
        manager_path: None,
        adb_path: None,
        serial: "127.0.0.1:16384".to_string(),
        mumu_coord: "bd09".to_string(),
        offset_north_m: 0.0,
        offset_east_m: 0.0,
    };
    let feeder_a = StepFeeder::new(client_a, 78.0);
    feeder_a.set_motion(180.0, 3.2);
    feeder_a.start();
    thread::sleep(Duration::from_millis(480));
    feeder_a.pause();
    thread::sleep(Duration::from_millis(80));
    feeder_a.stop();
    stop_srv_a.store(true, Ordering::SeqCst);
    let _join_a = srv_a.join();

    let reqs_a = captured_a.lock().unwrap();
    let grav_reqs: Vec<&serde_json::Value> =
        reqs_a.iter().filter(|r| r["action"] == "gravity").collect();
    let shake_reqs: Vec<&serde_json::Value> = reqs_a
        .iter()
        .filter(|r| r["action"] == "tool_click" && r["params"]["type"] == "shake")
        .collect();
    assert!(
        grav_reqs.len() >= 10,
        "expected >=10 33Hz gravity samples in 480ms, got {}",
        grav_reqs.len()
    );
    assert!(
        !shake_reqs.is_empty(),
        "expected phase-synced hybrid shake impulse alongside gravity stream"
    );
    let last_grav = grav_reqs.last().unwrap();
    assert_eq!(last_grav["params"]["x"], 0.0);
    assert_eq!(last_grav["params"]["y"], 0.0);
    assert_eq!(last_grav["params"]["z"], 0.0);
    assert!(feeder_a.steps() >= 1, "steps={}", feeder_a.steps());

    // Part B: errcode=302 unsupported triggers automatic seamless fallback to shake()
    let (port_b, captured_b, stop_srv_b, srv_b) = spawn_mock_gateway(true);
    let client_b = MumuClient {
        vm_index: 0,
        gateway_port: port_b,
        manager_path: None,
        adb_path: None,
        serial: "127.0.0.1:16384".to_string(),
        mumu_coord: "bd09".to_string(),
        offset_north_m: 0.0,
        offset_east_m: 0.0,
    };
    let feeder_b = StepFeeder::new(client_b, 78.0);
    feeder_b.set_motion(180.0, 3.2);
    feeder_b.start();
    thread::sleep(Duration::from_millis(200));
    feeder_b.stop();
    stop_srv_b.store(true, Ordering::SeqCst);
    let _join_b = srv_b.join();

    let reqs_b = captured_b.lock().unwrap();
    assert!(reqs_b.iter().any(|r| r["action"] == "gravity"));
    assert!(reqs_b
        .iter()
        .any(|r| r["action"] == "tool_click" && r["params"]["type"] == "shake"));
    assert!(feeder_b.steps() >= 1);
}
