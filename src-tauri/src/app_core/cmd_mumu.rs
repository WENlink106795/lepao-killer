//! Tauri IPC commands for MuMu12 reconnection, 7-item preflight check, and one-click provisioning.
//!
//! ## Non-Blocking IPC Contract
//! - All ADB/HTTP/installer operations (`discover_and_connect_mumu`, `cli_run_preflight_check`,
//!   `install_and_configure_mumu`, `ensure_lepao_apk`, `apply_anti_auto_update`) run in
//!   `tokio::task::spawn_blocking` outside `Mutex<CoreState>`; `reconnect_mumu` and `provision_mumu12`
//!   join any detached `StepFeeder` `JoinHandle` after the lock is dropped.

use super::background::discover_and_connect_mumu;
use super::dto::{
    PreflightCheckItemDto, PreflightReportDto, ProvisionActionResultDto, TickStateDto,
};
use super::state::AppState;
use crate::campus;
use crate::cli::{
    run_preflight_check_for_mode as cli_run_preflight_check_for_mode, PreflightReport,
};
use crate::mumu::{discover_mumu, MumuClient};
use crate::provisioner::{
    apply_anti_auto_update, ensure_lepao_apk, ensure_social_app_apk, install_and_configure_mumu,
    install_lepao_apk, install_social_app_apk, SocialAppKind,
};
use std::sync::{Arc, Mutex};
use tauri::State;

/// Reconnects to a running MuMu12 emulator instance.
#[tauri::command]
pub async fn reconnect_mumu(state: State<'_, AppState>) -> Result<TickStateDto, String> {
    let (status, client_opt, log_msg) = tokio::task::spawn_blocking(discover_and_connect_mumu)
        .await
        .map_err(|e| format!("重连 MuMu12 任务异常: {e}"))?;

    let (dto, old_feeder) = {
        let mut core = state.lock().map_err(|_| "内部状态锁异常".to_string())?;
        let ok = status.connected;
        core.mumu_status = status;
        let h = core.engine.attach_client_detached(client_opt);
        core.push_log(if ok { "success" } else { "warn" }, log_msg);
        (core.tick_state_dto(), h)
    };
    if let Some(h) = old_feeder {
        let _ = h.join();
    }
    Ok(dto)
}

fn build_preflight_items(
    report: &PreflightReport,
    wechat_miniapp: bool,
) -> Vec<PreflightCheckItemDto> {
    vec![
        PreflightCheckItemDto {
            id: "android".to_string(),
            label: "Android 12 强锁检查".to_string(),
            status: if report.android_version.is_empty() {
                "error".to_string()
            } else if report.android_version.starts_with("12") {
                "pass".to_string()
            } else {
                "warn".to_string()
            },
            detail: if report.android_version.is_empty() {
                "未读取到 Android 系统版本".to_string()
            } else {
                format!("Android {} (实例 #{})", report.android_version, report.vm_index)
            },
        },
        PreflightCheckItemDto {
            id: "adb".to_string(),
            label: "ADB 与竖屏分辨率".to_string(),
            status: match report.screen_size {
                Some((_, _)) if report.portrait => "pass".to_string(),
                _ => "error".to_string(),
            },
            detail: match report.screen_size {
                Some((w, h)) => format!(
                    "{w}×{h} {}",
                    if report.portrait { "竖屏" } else { "横屏异常" }
                ),
                None => "无法读取屏幕分辨率（请确认 MuMu12 已开机）".to_string(),
            },
        },
        PreflightCheckItemDto {
            id: "app".to_string(),
            label: if wechat_miniapp {
                "校方微信小程序宿主 (微信)".to_string()
            } else {
                "步道乐跑 4.3.1 安装".to_string()
            },
            status: if report.app_version.is_empty() {
                "error".to_string()
            } else if wechat_miniapp {
                "warn".to_string()
            } else if report.app_version == "4.3.1" {
                "pass".to_string()
            } else {
                "warn".to_string()
            },
            detail: if wechat_miniapp {
                if report.app_version.is_empty() {
                    "未检测到微信 (com.tencent.mm)".to_string()
                } else {
                    format!("com.tencent.mm ({}) · 注意微信模拟器风控", report.app_version)
                }
            } else if report.app_version.is_empty() {
                "未检测到 com.lptiyu.tanke".to_string()
            } else {
                format!("com.lptiyu.tanke v{}", report.app_version)
            },
        },
        PreflightCheckItemDto {
            id: "root".to_string(),
            label: "ROOT 与调试状态".to_string(),
            status: if report.root_detected {
                "warn".to_string()
            } else {
                "pass".to_string()
            },
            detail: if report.root_detected {
                "检测到 ROOT 或 ro.debuggable=1".to_string()
            } else {
                "root_permission=false".to_string()
            },
        },
        PreflightCheckItemDto {
            id: "mock".to_string(),
            label: "Mock Location 隐身".to_string(),
            status: if report.mock_location_active {
                "warn".to_string()
            } else {
                "pass".to_string()
            },
            detail: if report.mock_location_active {
                "检测到 Mock Location 开启，建议关闭并使用 MuMu 底层定位".to_string()
            } else {
                "使用 MuMu 底层虚拟定位".to_string()
            },
        },
        PreflightCheckItemDto {
            id: "fp".to_string(),
            label: "设备指纹与只读系统盘".to_string(),
            status: if report
                .warnings
                .iter()
                .any(|w| w.contains("模拟器标识"))
            {
                "warn".to_string()
            } else {
                "pass".to_string()
            },
            detail: "已检查真机型号与设备指纹".to_string(),
        },
        PreflightCheckItemDto {
            id: "sensor".to_string(),
            label: "加速度传感器与 GPS 开关".to_string(),
            status: if report.has_accelerometer && report.location_enabled == Some(true) {
                "pass".to_string()
            } else {
                "warn".to_string()
            },
            detail: format!(
                "加速度计: {} · GPS: {}",
                if report.has_accelerometer { "在线" } else { "未检出" },
                match report.location_enabled {
                    Some(true) => "已开启",
                    Some(false) => "未开启",
                    None => "未知",
                }
            ),
        },
    ]
}

/// Runs the 7-item environment preflight check against MuMu12.
#[tauri::command]
pub async fn run_preflight_check(state: State<'_, AppState>) -> Result<PreflightReportDto, String> {
    let (client_opt, miniapp_mode) = {
        let core = state.lock().map_err(|_| "内部状态锁异常".to_string())?;
        (
            core.mumu_status.build_client(),
            core.ui_prefs.is_wechat_miniapp(),
        )
    };

    let report = tokio::task::spawn_blocking(move || {
        let mut client = client_opt.unwrap_or_else(MumuClient::discover_default);
        let _ = client.connect_adb();
        cli_run_preflight_check_for_mode(&client, miniapp_mode)
    })
    .await
    .map_err(|e| format!("环境自检异常: {e}"))?;

    let items = build_preflight_items(&report, miniapp_mode);
    let dto = PreflightReportDto {
        ok: report.ok,
        vm_index: report.vm_index,
        android_version: report.android_version,
        app_version: report.app_version,
        items,
        errors: report.errors,
        warnings: report.warnings,
    };

    if let Ok(mut core) = state.lock() {
        core.push_log(
            if dto.ok { "success" } else { "warn" },
            if dto.ok {
                "环境 7 项自检通过".to_string()
            } else {
                format!("环境自检完成：{} 个错误，{} 个警告", dto.errors.len(), dto.warnings.len())
            },
        );
    }

    Ok(dto)
}

/// Installs or configures MuMu12 with Android 12 and stealth device settings.
#[tauri::command]
pub async fn provision_mumu12(state: State<'_, AppState>) -> Result<ProvisionActionResultDto, String> {
    let logs_buf = Arc::new(Mutex::new(Vec::<String>::new()));
    let logs_cb = Arc::clone(&logs_buf);
    let state_for_log = Arc::clone(&*state);

    let res = tokio::task::spawn_blocking(move || {
        let prov_res = install_and_configure_mumu(None, true, true, |msg| {
            if let Ok(mut g) = logs_cb.lock() {
                g.push(msg.to_string());
            }
            if let Ok(mut core) = state_for_log.lock() {
                core.push_log("info", msg.to_string());
            }
        })?;
        let conn = discover_and_connect_mumu();
        Ok::<_, String>((prov_res, conn))
    })
    .await
    .map_err(|e| format!("配置 MuMu12 任务异常: {e}"))?;

    let collected = logs_buf.lock().map(|g| g.clone()).unwrap_or_default();
    let (res_dto, old_feeder) = {
        let mut core = state.lock().map_err(|_| "内部状态锁异常".to_string())?;

        match res {
            Ok((prov, (status, client_opt, _))) => {
                let detail = format!(
                    "已就绪 Android {} 实例 #{} ({})",
                    prov.android_version, prov.vm_index, prov.serial
                );
                let h = if status.connected {
                    core.mumu_status = status;
                    core.engine.attach_client_detached(client_opt)
                } else {
                    core.mumu_status.vm_index = prov.vm_index;
                    core.mumu_status.gateway_port = status.gateway_port;
                    core.mumu_status.android_version = prov.android_version;
                    core.mumu_status.serial = prov.serial;
                    core.mumu_status.manager_path = Some(prov.manager_path);
                    core.mumu_status.adb_path = prov.adb_path;
                    let built_client = core.mumu_status.build_client();
                    core.engine.attach_client_detached(built_client)
                };
                core.push_log("success", detail.clone());
                (
                    Ok(ProvisionActionResultDto {
                        ok: true,
                        title: "MuMu12 Android 12 部署完成".to_string(),
                        detail,
                        logs: collected,
                    }),
                    h,
                )
            }
            Err(err) => {
                core.push_log("error", format!("一键配 MuMu12 失败：{err}"));
                (
                    Ok(ProvisionActionResultDto {
                        ok: false,
                        title: "MuMu12 部署未完成".to_string(),
                        detail: err,
                        logs: collected,
                    }),
                    None,
                )
            }
        }
    };
    if let Some(h) = old_feeder {
        let _ = h.join();
    }
    res_dto
}

/// Downloads, verifies SHA-256, and installs Budao Lepao v4.3.1 into MuMu12.
#[tauri::command]
pub async fn provision_lepao431(state: State<'_, AppState>) -> Result<ProvisionActionResultDto, String> {
    let client_opt = {
        let core = state.lock().map_err(|_| "内部状态锁异常".to_string())?;
        core.mumu_status.build_client()
    };

    let logs_buf = Arc::new(Mutex::new(Vec::<String>::new()));
    let logs_cb = Arc::clone(&logs_buf);
    let state_for_log = Arc::clone(&*state);

    let res = tokio::task::spawn_blocking(move || -> Result<(String, bool), String> {
        let push_live = |msg: &str| {
            if let Ok(mut g) = logs_cb.lock() {
                g.push(msg.to_string());
            }
            if let Ok(mut core) = state_for_log.lock() {
                core.push_log("info", msg.to_string());
            }
        };

        let (apk, downloaded_online) = ensure_lepao_apk(&[], None, &push_live)?;

        let mut client = client_opt.unwrap_or_else(MumuClient::discover_default);
        match (client.adb_path.clone(), client.connect_adb()) {
            (Some(adb), Ok(live_serial)) if adb.is_file() => {
                let status = install_lepao_apk(&adb, &live_serial, &apk, true, &push_live)?;
                Ok((
                    format!(
                        "已{}并安装步道乐跑 v4.3.1 (实例 #{}, versionCode={:?}, 防自动更新={})",
                        if downloaded_online { "联网下载" } else { "校验本地包" },
                        client.vm_index,
                        status.version_code,
                        status.protected
                    ),
                    true,
                ))
            }
            _ => Ok((
                format!(
                    "已{}步道乐跑 v4.3.1 官方包（SHA-256 校验通过，已缓存于 {}）；当前未检测到已启动的 MuMu12 实例，启动模拟器后再点一次即可直接装入。",
                    if downloaded_online { "联网下载" } else { "就绪" },
                    apk.display()
                ),
                false,
            )),
        }
    })
    .await
    .map_err(|e| format!("下载/安装乐跑任务异常: {e}"))?;

    let collected = logs_buf.lock().map(|g| g.clone()).unwrap_or_default();
    let mut core = state.lock().map_err(|_| "内部状态锁异常".to_string())?;

    match res {
        Ok((detail, installed_into_vm)) => {
            if installed_into_vm {
                core.mumu_status.app_version = "4.3.1".to_string();
            }
            core.push_log("success", detail.clone());
            Ok(ProvisionActionResultDto {
                ok: true,
                title: if installed_into_vm {
                    "步道乐跑 4.3.1 下载并安装完成".to_string()
                } else {
                    "步道乐跑 4.3.1 已下载缓存就绪".to_string()
                },
                detail,
                logs: collected,
            })
        }
        Err(err) => {
            core.push_log("error", format!("获取/安装乐跑 4.3.1 失败：{err}"));
            Ok(ProvisionActionResultDto {
                ok: false,
                title: "获取/安装乐跑 4.3.1 失败".to_string(),
                detail: err,
                logs: collected,
            })
        }
    }
}

/// Applies Android anti-auto-update restrictions inside MuMu12.
#[tauri::command]
pub async fn apply_anti_update(state: State<'_, AppState>) -> Result<ProvisionActionResultDto, String> {
    let (adb_opt, serial) = {
        let core = state.lock().map_err(|_| "内部状态锁异常".to_string())?;
        (core.mumu_status.adb_path.clone(), core.mumu_status.serial.clone())
    };

    let res = tokio::task::spawn_blocking(move || -> Result<String, String> {
        let adb = match adb_opt {
            Some(p) if p.is_file() => p,
            _ => {
                let disc = discover_mumu(campus::REQUIRED_ANDROID_VERSION);
                disc.adb.ok_or_else(|| "未找到 adb.exe，请先连接 MuMu12".to_string())?
            }
        };
        let status = apply_anti_auto_update(&adb, &serial)?;
        Ok(format!(
            "REQUEST_INSTALL_PACKAGES={}, auto_update_apps={}, 已禁用商店 {} 个",
            status.request_install_packages,
            status.auto_update_apps,
            status.disabled_stores.len()
        ))
    })
    .await
    .map_err(|e| format!("锁定防更新异常: {e}"))?;

    let mut core = state.lock().map_err(|_| "内部状态锁异常".to_string())?;
    match res {
        Ok(detail) => {
            core.push_log("success", format!("已锁定防自动更新规则：{detail}"));
            Ok(ProvisionActionResultDto {
                ok: true,
                title: "防自动更新已锁定".to_string(),
                detail,
                logs: Vec::new(),
            })
        }
        Err(err) => {
            core.push_log("error", format!("锁定防自动更新失败：{err}"));
            Ok(ProvisionActionResultDto {
                ok: false,
                title: "锁定防自动更新失败".to_string(),
                detail: err,
                logs: Vec::new(),
            })
        }
    }
}

/// Resolves and downloads the latest official 64-bit WeChat or QQ Android APK and installs it into MuMu12.
#[tauri::command]
pub async fn provision_social_app(
    state: State<'_, AppState>,
    app: String,
) -> Result<ProvisionActionResultDto, String> {
    let kind = SocialAppKind::parse(&app)?;
    let client_opt = {
        let core = state.lock().map_err(|_| "内部状态锁异常".to_string())?;
        core.mumu_status.build_client()
    };

    let logs_buf = Arc::new(Mutex::new(Vec::<String>::new()));
    let logs_cb = Arc::clone(&logs_buf);
    let state_for_log = Arc::clone(&*state);

    let res = tokio::task::spawn_blocking(move || -> Result<(String, bool), String> {
        let push_live = |msg: &str| {
            if let Ok(mut g) = logs_cb.lock() {
                g.push(msg.to_string());
            }
            if let Ok(mut core) = state_for_log.lock() {
                core.push_log("info", msg.to_string());
            }
        };

        let (apk, meta, downloaded_online) = ensure_social_app_apk(kind, None, &push_live)?;
        let mut client = client_opt.unwrap_or_else(MumuClient::discover_default);
        match (client.adb_path.clone(), client.connect_adb()) {
            (Some(adb), Ok(live_serial)) if adb.is_file() => {
                let installed_ver = install_social_app_apk(&adb, &live_serial, kind, &apk, &push_live)?;
                let ver_show = installed_ver.unwrap_or_else(|| meta.version.clone());
                Ok((
                    format!(
                        "已{}并向模拟器实例 #{} 安装官方最新版 {} v{}",
                        if downloaded_online { "从官网下载" } else { "校验本地缓存" },
                        client.vm_index,
                        kind.display_name(),
                        ver_show
                    ),
                    true,
                ))
            }
            _ => Ok((
                format!(
                    "已{}官方最新版 {} v{}（已缓存于 {}）；当前未检测到已启动的 MuMu 模拟器，启动后再点一次即可直接装入。",
                    if downloaded_online { "从官网下载" } else { "就绪" },
                    kind.display_name(),
                    meta.version,
                    apk.display()
                ),
                false,
            )),
        }
    })
    .await
    .map_err(|e| format!("下载/安装 {} 任务异常: {e}", kind.display_name()))?;

    let collected = logs_buf.lock().map(|g| g.clone()).unwrap_or_default();
    let mut core = state.lock().map_err(|_| "内部状态锁异常".to_string())?;
    match res {
        Ok((detail, installed_into_vm)) => {
            core.push_log(if installed_into_vm { "success" } else { "info" }, detail.clone());
            Ok(ProvisionActionResultDto {
                ok: true,
                title: if installed_into_vm {
                    format!("{} 安装完成", kind.display_name())
                } else {
                    format!("{} 官网安装包已就绪", kind.display_name())
                },
                detail,
                logs: collected,
            })
        }
        Err(err) => {
            core.push_log("error", format!("一键安装 {} 失败：{err}", kind.display_name()));
            Ok(ProvisionActionResultDto {
                ok: false,
                title: format!("{} 安装未完成", kind.display_name()),
                detail: err,
                logs: collected,
            })
        }
    }
}
