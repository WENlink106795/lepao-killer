//! Windows UAC elevation launcher for MuMu12 installers.
//!
//! MuMu installers carry a `requireAdministrator` manifest, so standard `Command::spawn` fails
//! with Win32 `Error 740`. Using `ShellExecuteExW("runas")` + `WaitForSingleObject` prompts UAC
//! cleanly and returns the elevated installer's exit code.

use std::path::Path;
use std::time::Duration;

#[cfg(windows)]
use std::ffi::c_void;

#[cfg(windows)]
#[repr(C)]
struct ShellExecuteInfoW {
    cb_size: u32,
    f_mask: u32,
    hwnd: isize,
    lp_verb: *const u16,
    lp_file: *const u16,
    lp_parameters: *const u16,
    lp_directory: *const u16,
    n_show: i32,
    h_inst_app: isize,
    lp_id_list: *mut c_void,
    lp_class: *const u16,
    hkey_class: isize,
    dw_hot_key: u32,
    h_icon_or_monitor: isize,
    h_process: isize,
}

#[cfg(windows)]
#[link(name = "shell32")]
extern "system" {
    fn ShellExecuteExW(p_exec_info: *mut ShellExecuteInfoW) -> i32;
}

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn GetLastError() -> u32;
    fn WaitForSingleObject(h_handle: isize, dw_milliseconds: u32) -> u32;
    fn GetExitCodeProcess(h_process: isize, lp_exit_code: *mut u32) -> i32;
    fn CloseHandle(h_object: isize) -> i32;
}

/// Encodes a Rust string into a NUL-terminated UTF-16 buffer for Win32 APIs.
#[cfg(windows)]
fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Waits for an elevated installer process handle and returns its exit code.
#[cfg(windows)]
fn wait_for_elevated_process(h_process: isize, wait_timeout: Duration) -> Result<i32, String> {
    const WAIT_OBJECT_0: u32 = 0x0000_0000;
    const WAIT_TIMEOUT: u32 = 0x0000_0102;

    let timeout_ms = wait_timeout.as_millis().min(u32::MAX as u128) as u32;
    let wait_rc = unsafe { WaitForSingleObject(h_process, timeout_ms) };
    let mut exit_code: u32 = 0;

    if wait_rc == WAIT_OBJECT_0 {
        unsafe {
            GetExitCodeProcess(h_process, &mut exit_code);
            CloseHandle(h_process);
        }
        return Ok(exit_code as i32);
    }

    unsafe {
        CloseHandle(h_process);
    }
    if wait_rc == WAIT_TIMEOUT {
        return Err(
            "等待 MuMu 安装器完成超时，若安装界面仍在运行请等待其完成后再点「一键配 MuMu12」"
                .to_string(),
        );
    }
    Err(format!("等待 MuMu 安装进程异常（状态码 {wait_rc}）"))
}

/// Launches `installer_path` with UAC elevation (`runas`) and waits up to `wait_timeout`.
#[cfg(windows)]
pub(crate) fn run_installer_with_uac(
    installer_path: &Path,
    params: &str,
    wait_timeout: Duration,
) -> Result<i32, String> {
    const SEE_MASK_NOCLOSEPROCESS: u32 = 0x0000_0040;
    const SW_SHOWNORMAL: i32 = 1;
    const ERROR_CANCELLED: u32 = 1223;

    let verb_w = to_wide("runas");
    let file_str = installer_path.to_string_lossy();
    let file_w = to_wide(&file_str);
    let params_w = to_wide(params);
    let dir_str = installer_path
        .parent()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    let dir_w = to_wide(&dir_str);

    let mut sei = ShellExecuteInfoW {
        cb_size: std::mem::size_of::<ShellExecuteInfoW>() as u32,
        f_mask: SEE_MASK_NOCLOSEPROCESS,
        hwnd: 0,
        lp_verb: verb_w.as_ptr(),
        lp_file: file_w.as_ptr(),
        lp_parameters: if params.is_empty() { std::ptr::null() } else { params_w.as_ptr() },
        lp_directory: if dir_str.is_empty() { std::ptr::null() } else { dir_w.as_ptr() },
        n_show: SW_SHOWNORMAL,
        h_inst_app: 0,
        lp_id_list: std::ptr::null_mut(),
        lp_class: std::ptr::null(),
        hkey_class: 0,
        dw_hot_key: 0,
        h_icon_or_monitor: 0,
        h_process: 0,
    };

    if unsafe { ShellExecuteExW(&mut sei) } == 0 {
        let err = unsafe { GetLastError() };
        if err == ERROR_CANCELLED {
            return Err(
                "已取消 Windows 管理员权限授权（UAC）。安装 MuMu 模拟器必须授予管理员权限，安装包已缓存，请重新点击并在弹出框点「是」。"
                    .to_string(),
            );
        }
        return Err(format!("拉起 MuMu 安装器失败（Win32 错误码 {err}）"));
    }

    if sei.h_process == 0 {
        return Ok(0);
    }
    wait_for_elevated_process(sei.h_process, wait_timeout)
}

/// Non-Windows fallback that invokes the installer directly without UAC.
#[cfg(not(windows))]
pub(crate) fn run_installer_with_uac(
    installer_path: &Path,
    params: &str,
    _wait_timeout: Duration,
) -> Result<i32, String> {
    let mut cmd = crate::mumu::hidden_command(installer_path);
    if !params.is_empty() {
        cmd.arg(params);
    }
    let cp = cmd.output().map_err(|e| format!("运行 MuMu 安装器失败: {e}"))?;
    Ok(cp.status.code().unwrap_or(-1))
}
