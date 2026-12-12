//! MuMu Player 12 installation, process, registry, ADB, VM instance, and gateway port discovery.

use super::{decode_output, hidden_command, MumuDiscovery, MumuInstanceInfo, DEFAULT_GATEWAY_PORT};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// Checks whether `dir` is a MuMu installation root or `nx_main`/`shell` child containing `MuMuManager.exe`.
fn resolve_root_at_dir(dir: &Path) -> Option<PathBuf> {
    if !dir.is_dir() {
        return None;
    }
    let is_install_root = dir.join("nx_main").is_dir()
        || dir.join("vms").is_dir()
        || dir.join("nx_device").is_dir()
        || dir.join("shell").join("MuMuManager.exe").is_file();
    if is_install_root {
        return Some(dir.to_path_buf());
    }
    if !dir.join("MuMuManager.exe").is_file() {
        return None;
    }
    let is_sub = dir
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case("nx_main") || n.eq_ignore_ascii_case("shell"));
    if is_sub {
        if let Some(parent) = dir.parent().filter(|p| p.is_dir()) {
            return Some(parent.to_path_buf());
        }
    }
    Some(dir.to_path_buf())
}

/// Walks up to 5 parent directories from `path` to locate the MuMu installation root.
pub(crate) fn mumu_root_from_path(path: &Path) -> Option<PathBuf> {
    let mut cur = if path.is_file() { path.parent()?.to_path_buf() } else { path.to_path_buf() };
    for _ in 0..5 {
        if let Some(root) = resolve_root_at_dir(&cur) {
            return Some(root);
        }
        if !cur.pop() {
            break;
        }
    }
    None
}

#[cfg(windows)]
fn running_mumu_roots() -> Vec<PathBuf> {
    use std::mem::{size_of, zeroed};

    const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const INVALID_HANDLE_VALUE: isize = -1;

    #[repr(C)]
    struct ProcessEntry32W {
        dw_size: u32,
        cnt_usage: u32,
        th32_process_id: u32,
        th32_default_heap_id: usize,
        th32_module_id: u32,
        cnt_threads: u32,
        th32_parent_process_id: u32,
        pc_pri_class_base: i32,
        dw_flags: u32,
        sz_exe_file: [u16; 260],
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateToolhelp32Snapshot(dw_flags: u32, th32_process_id: u32) -> isize;
        fn Process32FirstW(h_snapshot: isize, lppe: *mut ProcessEntry32W) -> i32;
        fn Process32NextW(h_snapshot: isize, lppe: *mut ProcessEntry32W) -> i32;
        fn OpenProcess(dw_desired_access: u32, b_inherit_handle: i32, dw_process_id: u32) -> isize;
        fn QueryFullProcessImageNameW(
            h_process: isize,
            dw_flags: u32,
            lp_exe_name: *mut u16,
            lpdw_size: *mut u32,
        ) -> i32;
        fn CloseHandle(h_object: isize) -> i32;
    }

    let query_pid_root = |pid: u32| -> Option<PathBuf> {
        let proc_h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if proc_h == 0 || proc_h == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut buf = vec![0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = unsafe { QueryFullProcessImageNameW(proc_h, 0, buf.as_mut_ptr(), &mut len) };
        unsafe {
            CloseHandle(proc_h);
        }
        if ok == 0 || len == 0 {
            return None;
        }
        let full = String::from_utf16_lossy(&buf[..len as usize]);
        mumu_root_from_path(Path::new(&full))
    };

    let targets = ["MuMuNxMain.exe", "MuMuNxDevice.exe", "MuMuPlayer.exe", "MuMuManager.exe"];
    let mut out = Vec::new();
    let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snap == 0 || snap == INVALID_HANDLE_VALUE {
        return out;
    }

    let mut entry: ProcessEntry32W = unsafe { zeroed() };
    entry.dw_size = size_of::<ProcessEntry32W>() as u32;
    if unsafe { Process32FirstW(snap, &mut entry) } != 0 {
        loop {
            let exe_len = entry
                .sz_exe_file
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(entry.sz_exe_file.len());
            let exe_name = String::from_utf16_lossy(&entry.sz_exe_file[..exe_len]);
            if targets.iter().any(|t| exe_name.eq_ignore_ascii_case(t)) {
                if let Some(root) = query_pid_root(entry.th32_process_id) {
                    out.push(root);
                }
            }
            if unsafe { Process32NextW(snap, &mut entry) } == 0 {
                break;
            }
        }
    }
    unsafe {
        CloseHandle(snap);
    }
    out
}

#[cfg(not(windows))]
fn running_mumu_roots() -> Vec<PathBuf> {
    Vec::new()
}

#[cfg(windows)]
fn extract_reg_path_candidate(raw: &str, out: &mut Vec<PathBuf>) {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return;
    }
    let cleaned = if let Some(rest) = trimmed.strip_prefix('"') {
        rest.split('"').next().unwrap_or("")
    } else {
        trimmed.split(',').next().unwrap_or("").trim()
    };
    let cleaned = cleaned.trim().trim_matches('"');
    if cleaned.is_empty() {
        return;
    }
    let p = PathBuf::from(cleaned);
    if let Some(root) = mumu_root_from_path(&p) {
        out.push(root);
    } else if p.is_dir() {
        out.push(p);
    }
}

#[cfg(windows)]
fn registry_mumu_roots() -> Vec<PathBuf> {
    use std::ptr;

    const HKEY_CURRENT_USER: isize = 0x8000_0001u32 as i32 as isize;
    const HKEY_LOCAL_MACHINE: isize = 0x8000_0002u32 as i32 as isize;
    const KEY_READ: u32 = 0x0002_0019;
    const KEY_WOW64_64KEY: u32 = 0x0100;
    const RRF_RT_REG_SZ_OR_EXPAND: u32 = 0x0000_0006;

    #[link(name = "advapi32")]
    extern "system" {
        fn RegOpenKeyExW(
            h_key: isize,
            lp_sub_key: *const u16,
            ul_options: u32,
            sam_desired: u32,
            phk_result: *mut isize,
        ) -> i32;
        fn RegGetValueW(
            h_key: isize,
            lp_sub_key: *const u16,
            lp_value: *const u16,
            dw_flags: u32,
            pdw_type: *mut u32,
            pv_data: *mut u8,
            pcb_data: *mut u32,
        ) -> i32;
        fn RegCloseKey(h_key: isize) -> i32;
    }

    let to_wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() };
    let keys: &[(isize, &str)] = &[
        (HKEY_LOCAL_MACHINE, r"SOFTWARE\Netease\MuMuPlayer"),
        (HKEY_LOCAL_MACHINE, r"SOFTWARE\WOW6432Node\Netease\MuMuPlayer"),
        (HKEY_CURRENT_USER, r"SOFTWARE\Netease\MuMuPlayer"),
        (HKEY_LOCAL_MACHINE, r"SOFTWARE\Netease\MuMuPlayer-12.0"),
        (HKEY_LOCAL_MACHINE, r"SOFTWARE\WOW6432Node\Netease\MuMuPlayer-12.0"),
        (HKEY_CURRENT_USER, r"SOFTWARE\Netease\MuMuPlayer-12.0"),
        (HKEY_LOCAL_MACHINE, r"SOFTWARE\Netease\MuMuPlayer-5.0"),
        (HKEY_CURRENT_USER, r"SOFTWARE\Netease\MuMuPlayer-5.0"),
        (HKEY_LOCAL_MACHINE, r"SOFTWARE\Netease\MuMuPlayerGlobal-12.0"),
        (HKEY_CURRENT_USER, r"SOFTWARE\Netease\MuMuPlayerGlobal-12.0"),
        (HKEY_LOCAL_MACHINE, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\MuMuPlayer-12.0"),
        (HKEY_LOCAL_MACHINE, r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\MuMuPlayer-12.0"),
        (HKEY_LOCAL_MACHINE, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\MuMuPlayer-5.0"),
        (HKEY_LOCAL_MACHINE, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\MuMuPlayer"),
        (HKEY_CURRENT_USER, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\MuMuPlayer-12.0"),
        (HKEY_CURRENT_USER, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\MuMuPlayer"),
    ];
    let value_names = ["InstallDir", "InstallLocation", "DisplayIcon", "UninstallString"];
    let mut out = Vec::new();

    for &(hive, subkey) in keys {
        let sub_w = to_wide(subkey);
        let mut hkey: isize = 0;
        let opened = unsafe {
            RegOpenKeyExW(hive, sub_w.as_ptr(), 0, KEY_READ | KEY_WOW64_64KEY, &mut hkey) == 0
                || RegOpenKeyExW(hive, sub_w.as_ptr(), 0, KEY_READ, &mut hkey) == 0
        };
        if !opened {
            continue;
        }
        for vname in value_names {
            let val_w = to_wide(vname);
            let mut cb_data: u32 = 0;
            let status = unsafe {
                RegGetValueW(
                    hkey,
                    ptr::null(),
                    val_w.as_ptr(),
                    RRF_RT_REG_SZ_OR_EXPAND,
                    ptr::null_mut(),
                    ptr::null_mut(),
                    &mut cb_data,
                )
            };
            if status != 0 || !(2..=65_536).contains(&cb_data) {
                continue;
            }
            let mut buf = vec![0u16; (cb_data as usize + 1) / 2];
            let mut actual_bytes = (buf.len() * 2) as u32;
            let ok = unsafe {
                RegGetValueW(
                    hkey,
                    ptr::null(),
                    val_w.as_ptr(),
                    RRF_RT_REG_SZ_OR_EXPAND,
                    ptr::null_mut(),
                    buf.as_mut_ptr() as *mut u8,
                    &mut actual_bytes,
                )
            };
            if ok == 0 {
                let wide_len = (actual_bytes as usize / 2).min(buf.len());
                let raw = String::from_utf16_lossy(&buf[..wide_len])
                    .trim_end_matches('\0')
                    .to_string();
                extract_reg_path_candidate(&raw, &mut out);
            }
        }
        unsafe {
            RegCloseKey(hkey);
        }
    }
    out
}

#[cfg(not(windows))]
fn registry_mumu_roots() -> Vec<PathBuf> {
    Vec::new()
}

/// Collects deduplicated candidate MuMu installation directories from env, running processes, registry, and standard paths.
pub fn candidate_mumu_roots() -> Vec<PathBuf> {
    let mut raw_roots: Vec<PathBuf> = Vec::new();
    if let Ok(env_home) = std::env::var("MUMU_HOME") {
        let trimmed = env_home.trim();
        if !trimmed.is_empty() {
            let p = PathBuf::from(trimmed);
            raw_roots.push(p.clone());
            if let Some(r) = mumu_root_from_path(&p) {
                raw_roots.push(r);
            }
        }
    }
    if let Ok(env_mgr) = std::env::var("MUMU_MANAGER") {
        let trimmed = env_mgr.trim();
        if !trimmed.is_empty() {
            if let Some(r) = mumu_root_from_path(Path::new(trimmed)) {
                raw_roots.push(r);
            }
        }
    }

    raw_roots.extend(running_mumu_roots());
    raw_roots.extend(registry_mumu_roots());

    let drives = ["C:", "D:", "F:", "G:"];
    let subs = [
        r"\Program Files\NetEase\MuMu",
        r"\Program Files\Netease\MuMuPlayer-12.0",
        r"\Program Files\Netease\MuMuPlayer",
        r"\Program Files\Netease\MuMuPlayer-5.0",
        r"\Program Files\Netease\MuMu Player 12",
        r"\Program Files\MuMuPlayer-12.0",
        r"\Program Files (x86)\Netease\MuMuPlayer-12.0",
        r"\Program Files (x86)\NetEase\MuMu",
        r"\MuMuPlayer-12.0",
        r"\MuMu Player 12",
        r"\Netease\MuMu",
        r"\Netease\MuMuPlayer",
        r"\Netease\MuMuPlayer-12.0",
        r"\MuMu",
    ];
    for drive in drives {
        for sub in subs {
            raw_roots.push(PathBuf::from(format!("{drive}{sub}")));
        }
    }
    if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
        let trimmed = local_app.trim();
        if !trimmed.is_empty() {
            let base = PathBuf::from(trimmed);
            raw_roots.push(base.join("Netease").join("MuMuPlayer-12.0"));
            raw_roots.push(base.join("Netease").join("MuMu"));
        }
    }

    let mut seen = HashSet::new();
    raw_roots
        .into_iter()
        .filter(|r| r.is_dir() && seen.insert(r.to_string_lossy().to_lowercase()))
        .collect()
}

fn find_manager(roots: &[PathBuf]) -> Option<PathBuf> {
    if let Ok(env_mgr) = std::env::var("MUMU_MANAGER") {
        let p = PathBuf::from(env_mgr.trim());
        if p.is_file() {
            return Some(p);
        }
    }
    let rels = [
        Path::new("nx_main").join("MuMuManager.exe"),
        Path::new("shell").join("MuMuManager.exe"),
        PathBuf::from("MuMuManager.exe"),
    ];
    for root in roots {
        for rel in &rels {
            let cand = root.join(rel);
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    None
}

fn find_adb_in_root(root: &Path) -> Option<PathBuf> {
    for rel in [
        Path::new("nx_main").join("adb.exe"),
        Path::new("shell").join("adb.exe"),
        PathBuf::from("adb.exe"),
    ] {
        let cand = root.join(rel);
        if cand.is_file() {
            return Some(cand);
        }
    }
    let entries = std::fs::read_dir(root.join("nx_device")).ok()?;
    let mut subdirs: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
    subdirs.sort();
    subdirs.reverse();
    subdirs
        .into_iter()
        .map(|sub| sub.join("shell").join("adb.exe"))
        .find(|cand| cand.is_file())
}

/// Locates `adb.exe` across env overrides, MuMu roots (`nx_main`, `shell`, `nx_device`), and `PATH`.
pub fn find_adb(roots: &[PathBuf]) -> Option<PathBuf> {
    for var in ["MUMU_ADB", "ADB_PATH"] {
        if let Ok(env_adb) = std::env::var(var) {
            let p = PathBuf::from(env_adb.trim());
            if p.is_file() {
                return Some(p);
            }
        }
    }
    if let Some(hit) = roots.iter().find_map(|r| find_adb_in_root(r)) {
        return Some(hit);
    }
    let path_var = std::env::var("PATH").ok()?;
    for dir in std::env::split_paths(&path_var) {
        for bin in ["adb.exe", "adb"] {
            let cand = dir.join(bin);
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    None
}

fn json_u32(val: Option<&serde_json::Value>) -> Option<u32> {
    let v = val?;
    v.as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .or_else(|| v.as_str().and_then(|s| s.trim().parse::<u32>().ok()))
}

fn json_u16(val: Option<&serde_json::Value>) -> Option<u16> {
    let v = val?;
    v.as_u64()
        .and_then(|n| u16::try_from(n).ok())
        .or_else(|| v.as_str().and_then(|s| s.trim().parse::<u16>().ok()))
}

fn json_bool(val: Option<&serde_json::Value>) -> bool {
    let Some(v) = val else { return false; };
    if let Some(b) = v.as_bool() {
        return b;
    }
    if let Some(n) = v.as_u64() {
        return n != 0;
    }
    v.as_str().is_some_and(|s| {
        let lower = s.trim().to_ascii_lowercase();
        lower == "true" || lower == "1"
    })
}

fn parse_instance_value(val: &serde_json::Value) -> Option<MumuInstanceInfo> {
    let obj = val.as_object()?;
    let index = json_u32(obj.get("index"))?;
    let name = obj
        .get("name")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("实例 #{index}"));
    let android_version = obj
        .get("android_version")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    let adb_host_ip = obj
        .get("adb_host_ip")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("127.0.0.1")
        .to_string();
    Some(MumuInstanceInfo {
        index,
        name,
        android_version,
        is_process_started: json_bool(obj.get("is_process_started")),
        is_android_started: json_bool(obj.get("is_android_started")),
        adb_host_ip,
        adb_port: json_u16(obj.get("adb_port")).unwrap_or(0),
    })
}

/// Parses `MuMuManager.exe info -v all` JSON output (array, map, or single object) into sorted instances.
pub fn parse_mumu_instances_json(raw: &str) -> Vec<MumuInstanceInfo> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let parsed: Option<serde_json::Value> = serde_json::from_str(trimmed).ok().or_else(|| {
        trimmed.char_indices().find_map(|(idx, ch)| {
            matches!(ch, '{' | '[').then(|| serde_json::from_str(&trimmed[idx..]).ok()).flatten()
        })
    });
    let Some(val) = parsed else { return Vec::new(); };

    let mut out = Vec::new();
    match &val {
        serde_json::Value::Array(arr) => {
            out.extend(arr.iter().filter_map(parse_instance_value));
        }
        serde_json::Value::Object(map) if map.contains_key("index") => {
            if let Some(info) = parse_instance_value(&val) {
                out.push(info);
            }
        }
        serde_json::Value::Object(map) => {
            out.extend(map.values().filter_map(parse_instance_value));
        }
        _ => {}
    }
    out.sort_by_key(|x| x.index);
    out
}

/// Selects the best MuMu instance, honoring `explicit_vm_index` or prioritizing `prefer_android_version` and running state.
pub fn select_preferred_instance(
    instances: &[MumuInstanceInfo],
    prefer_android_version: &str,
    explicit_vm_index: Option<u32>,
) -> Option<MumuInstanceInfo> {
    if let Some(idx) = explicit_vm_index {
        return instances.iter().find(|i| i.index == idx).cloned();
    }
    let prefer = prefer_android_version.trim();
    if !prefer.is_empty() {
        let mut preferred: Vec<&MumuInstanceInfo> = instances
            .iter()
            .filter(|i| i.android_version.starts_with(prefer))
            .collect();
        if !preferred.is_empty() {
            preferred.sort_by_key(|i| (!i.is_android_started, !i.is_process_started, i.index));
            return preferred.first().copied().cloned();
        }
    }
    let mut fallback: Vec<&MumuInstanceInfo> = instances.iter().collect();
    fallback.sort_by_key(|i| (!i.is_android_started, !i.is_process_started, i.index));
    fallback.first().copied().cloned()
}

/// Extracts `/vm/nat/port_forward/gateway/host_port` from a MuMu `vm_config.json` string.
pub fn parse_gateway_port_from_vm_config(raw: &str) -> Option<u16> {
    let val: serde_json::Value = serde_json::from_str(raw).ok()?;
    json_u16(val.pointer("/vm/nat/port_forward/gateway/host_port")).filter(|&p| p > 0)
}

/// Discovers the local HTTP gateway port for `vm_index`, falling back to `DEFAULT_GATEWAY_PORT`.
///
/// Reads `/vm/nat/port_forward/gateway/host_port` from `vm_config.json` (fallback `24576`),
/// honoring `MUMU_GATEWAY_PORT` when set.
pub fn discover_gateway_port(roots: &[PathBuf], vm_index: u32) -> u16 {
    if let Ok(env_port) = std::env::var("MUMU_GATEWAY_PORT") {
        if let Some(p) = env_port.trim().parse::<u16>().ok().filter(|&p| p > 0) {
            return p;
        }
    }
    let suffix = format!("-{vm_index}");
    for root in roots {
        let Ok(entries) = std::fs::read_dir(root.join("vms")) else { continue; };
        let mut dirs: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.is_dir()
                    && p.file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|name| name.ends_with(&suffix))
            })
            .collect();
        dirs.sort();
        for vm_dir in dirs {
            let cfg_path = vm_dir.join("configs").join("vm_config.json");
            if let Ok(raw) = std::fs::read_to_string(&cfg_path) {
                if let Some(port) = parse_gateway_port_from_vm_config(&raw) {
                    return port;
                }
            }
        }
    }
    DEFAULT_GATEWAY_PORT
}

/// Discovers MuMuManager, ADB, VM instances, and gateway port, preferring `prefer_android_version`.
pub fn discover_mumu(prefer_android_version: &str) -> MumuDiscovery {
    let explicit_env = std::env::var("MUMU_VM_INDEX")
        .ok()
        .and_then(|s| s.trim().parse::<u32>().ok());

    let roots = candidate_mumu_roots();
    let manager = find_manager(&roots);

    let mut search_roots = Vec::new();
    if let Some(ref mgr) = manager {
        if let Some(root) = mumu_root_from_path(mgr) {
            search_roots.push(root);
        }
    }
    search_roots.extend(roots);
    let adb = find_adb(&search_roots);

    let instances = manager
        .as_ref()
        .and_then(|mgr| hidden_command(mgr).args(["info", "-v", "all"]).output().ok())
        .map(|output| parse_mumu_instances_json(&decode_output(&output).0))
        .unwrap_or_default();

    let selected = select_preferred_instance(&instances, prefer_android_version, explicit_env);
    let vm_index = selected.as_ref().map(|s| s.index).or(explicit_env).unwrap_or(0);
    let gateway_port = discover_gateway_port(&search_roots, vm_index);

    MumuDiscovery {
        manager,
        adb,
        vm_index,
        gateway_port,
        instances,
        selected,
    }
}
