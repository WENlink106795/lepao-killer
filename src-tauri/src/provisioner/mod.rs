//! Android 12 mock-location helper, UAC-elevated latest MuMu installer, SHA-256 verified Lepao APK, & official 64-bit WeChat/QQ APK installer.
//!
//! ## Provisioning & Verification Invariants
//! - **Official Latest MuMu Channel**: Defaults to NetEase's official `DEFAULT_MUMU_DL_API`
//!   (`gw-win`) bootstrapper so users always install the latest MuMu release (V6.x+) instead of
//!   the frozen legacy V4.1.4 offline package; explicit `LEPAO_MUMU_URL` overrides still support
//!   `/S` silent install when the package is `>= 80 MB`.
//! - **DirectX Renderer (`renderer_mode=dx`)**: Android 12 provisioning explicitly forces DirectX
//!   mode to avoid WeChat black-screen / crash incompatibilities under Vulkan.
//! - **Win32 UAC Elevation**: Launches `requireAdministrator` installers via
//!   `ShellExecuteExW("runas")` and waits for exit code (plain `Command::spawn` fails with
//!   Win32 `Error 740`).
//! - **Proxy-Aware Racing & Integrity**: Reads Windows `Internet Settings` proxy for overseas
//!   GitHub assets while racing direct domestic mirrors; [`stream_download_verified`] enforces
//!   leading magic bytes (`.exe`=`MZ`, `.apk`=`PK\x03\x04`) to reject `HTTP 200` HTML error pages
//!   and verifies streaming `SHA-256` before atomic rename.

mod apk_setup;
mod http_download;
mod mumu_setup;
pub mod social_apps;
mod uac;
pub mod update_check;

#[cfg(test)]
mod tests;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::Output;

pub use apk_setup::{
    apply_anti_auto_update, build_lepao_apk_download_sources, check_anti_auto_update,
    download_lepao_apk, ensure_lepao_apk, find_local_lepao_apk, find_local_lepao_apk_with_sha256,
    install_lepao_apk, parse_version_code,
};
pub use http_download::extract_offline_mumu_exe_url;
pub use mumu_setup::{download_mumu_installer, install_and_configure_mumu};
pub use social_apps::{
    ensure_social_app_apk, install_social_app_apk, parse_qq_x64_apk_from_json,
    parse_wechat_arm64_apk_from_html, ResolvedSocialApk, SocialAppKind,
};
pub use update_check::{check_update, download_update};

/// Target Android major version required for MuMu12 provisioning.
pub const REQUIRED_ANDROID_VERSION: &str = "12";
/// Locked Lepao Android package identifier.
pub const EXPECTED_APK_PACKAGE: &str = "com.lptiyu.tanke";
/// Locked Lepao version string.
pub const EXPECTED_APK_VERSION_NAME: &str = "4.3.1";
/// Locked Lepao integer version code.
pub const EXPECTED_APK_VERSION_CODE: u32 = 231;
/// Canonical cached filename for the locked Lepao APK.
pub const EXPECTED_APK_FILENAME: &str = "budao-lepao-4.3.1.apk";
/// Expected lowercase SHA-256 digest of the locked Lepao APK.
pub const EXPECTED_APK_SHA256: &str =
    "48f0b9a90e3844db2fec8e11ec7d7ee836fa5338d12917e7c85023c259a68c5b";

/// Legacy NetEase 64-bit offline installer page (frozen at V4.1.4; kept only for parser compatibility).
pub const OFFLINE_MUMU_PAGE_URL: &str = "https://adl.netease.com/d/g/a11/c/offline_installer_64";
/// NetEase official latest Windows MuMu installer download API (`gw-win`, used by `mumu.163.com`).
pub const DEFAULT_MUMU_DL_API: &str = "https://mumu.nie.netease.com/api/dl/win?channel=gw-win";
/// NetEase official Windows MuMu release version metadata endpoint.
pub const MUMU_VERSION_INFO_API: &str =
    "https://api.mumu.nie.netease.com/api/website/download_version_info?usage=0";

/// Immutable SHA-256-verified upstream APK release asset URLs (`versionCode=231`, `v4.3.1`).
pub const LEPAO_APK_ORIGIN_URLS: &[&str] = &[
    "https://github.com/WENlink106795/lepao-killer/releases/download/apk-v4.3.1/budao-lepao-4.3.1.apk",
    "https://github.com/WENlink106795/schoolrun-killer/releases/download/apk-v4.3.1/budao-lepao-4.3.1.apk",
];

/// Direct mainland-China acceleration mirrors (all downloads are cryptographically gated by `EXPECTED_APK_SHA256`).
pub const LEPAO_APK_DIRECT_MIRRORS: &[&str] = &[
    "https://g.blfrp.cn/",
    "https://ghproxy.icu/",
    "https://pull.525301.xyz/",
    "https://cfgh.ikgy.top/",
    "https://ghgo.de5.net/",
];

pub(crate) const OFFLINE_INSTALLER_MIN_BYTES: u64 = 80 * 1024 * 1024;
pub(crate) const ONLINE_BOOTSTRAP_MIN_BYTES: u64 = 2 * 1024 * 1024;
pub(crate) const LEPAO_APK_MIN_BYTES: u64 = 120 * 1024 * 1024;

/// Known Android app store packages disabled by anti-auto-update protection.
pub const KNOWN_APP_STORE_PACKAGES: &[&str] = &[
    "com.android.vending",
    "com.tencent.android.qqdownloader",
    "com.netease.mumu.store",
    "com.netease.mumu.appstore",
    "com.mumu.store",
    "com.huawei.appmarket",
    "com.xiaomi.market",
];

/// Standard MuMu12 Android 12 settings applied during provisioning.
/// Uses DirectX (`renderer_mode=dx`) instead of Vulkan for better compatibility with WeChat/QQ.
pub const MUMU_ANDROID12_SETTINGS: &[(&str, &str)] = &[
    ("renderer_mode", "dx"),
    ("root_permission", "false"),
    ("window_auto_rotate", "false"),
    ("resolution_mode", "phone.3"),
    ("resolution_width.custom", "1080.000000"),
    ("resolution_height.custom", "1920.000000"),
    ("resolution_dpi.custom", "480.000000"),
    ("system_disk_readonly", "true"),
];

/// Summary returned after provisioning or connecting a MuMu12 Android 12 instance.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProvisionResult {
    pub vm_index: u32,
    pub android_version: String,
    pub serial: String,
    pub manager_path: PathBuf,
    pub adb_path: Option<PathBuf>,
    pub downloaded_installer: Option<PathBuf>,
}

/// Snapshot of anti-auto-update protections applied to the Lepao package on the emulator.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AntiUpdateStatus {
    pub version_code: Option<u32>,
    pub version_locked: bool,
    pub request_install_packages: String,
    pub install_blocked: bool,
    pub auto_update_apps: String,
    pub disabled_stores: Vec<String>,
    pub protected: bool,
}

/// Decodes stdout and stderr from a `std::process::Output` as lossy UTF-8 strings.
pub(crate) fn decode_output(output: &Output) -> (String, String) {
    (
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

/// Resolves the root cache directory for installers and verified APKs.
pub fn cache_root() -> PathBuf {
    if let Ok(custom) = std::env::var("LEPAO_CACHE_DIR") {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    if let Some(base) = directories::BaseDirs::new() {
        return base.home_dir().join(".cache").join("lepao-killer");
    }
    if let Ok(home) = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")) {
        return PathBuf::from(home).join(".cache").join("lepao-killer");
    }
    std::env::temp_dir().join("lepao-killer-cache")
}

/// Computes the lowercase hex SHA-256 digest of a file on disk.
pub fn sha256_file(path: &Path) -> Result<String, String> {
    let file = File::open(path).map_err(|e| format!("无法打开文件 {}: {e}", path.display()))?;
    let mut reader = BufReader::with_capacity(256 * 1024, file);
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = reader
            .read(&mut buf)
            .map_err(|e| format!("读取文件失败 {}: {e}", path.display()))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let digest = hasher.finalize();
    let mut out = String::with_capacity(digest.len() * 2);
    for b in digest {
        use std::fmt::Write;
        let _fmt_ok = write!(&mut out, "{b:02x}");
    }
    Ok(out)
}

/// Returns true if `path` is at least `min_bytes` long and begins with `magic`.
pub(crate) fn file_has_magic(path: &Path, magic: &[u8], min_bytes: u64) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if meta.len() < min_bytes {
        return false;
    }
    let Ok(mut f) = File::open(path) else {
        return false;
    };
    let mut head = vec![0u8; magic.len()];
    f.read_exact(&mut head).is_ok() && head.as_slice() == magic
}
