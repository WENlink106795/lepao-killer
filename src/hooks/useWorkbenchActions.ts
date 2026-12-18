/**
 * Centralized IPC action handlers for the Sotto workbench UI.
 *
 * Error-handling contract: UI actions MUST route through `runIpc` (or explicit `.catch`
 * toast handlers) rather than bare `void api.*` calls that silently swallow backend errors.
 */

import { useCallback, useEffect, useRef, type Dispatch, type SetStateAction } from 'react';
import { api } from '../api';
import type { ConfirmRequest } from '../components/ConfirmModal';
import type { ContextualPromptKind } from '../components/GuideModal';
import { teleportVerdict } from '../runState';
import type {
  AppState,
  LatLon,
  PaceConfig,
  PreflightReport,
  RouteState,
  TickState,
  UiPrefs,
} from '../types';

export type ToastLevel = 'success' | 'warn' | 'danger' | 'info';
export type ToastAction = { label: string; onClick: () => void };

const NET_ERR_RE = /(超时|timed? ?out|timeout|连接失败|error sending request|dns|network|网络|无法连接|connection)/i;
const slowHintShownKeys = new Set<string>();

/** 网络类错误统一追加代理建议；已包含「代理」二字的不重复追加。 */
export function withProxyHint(msg: string): string {
  if (!NET_ERR_RE.test(msg) || msg.includes('代理')) return msg;
  return `${msg}（大陆直连较慢，可开启代理软件优化）`;
}

/** Formats unknown Tauri/JS errors into a concise user-facing string. */
export function formatErr(err: unknown, fallback = '操作失败'): string {
  let raw = fallback;
  if (typeof err === 'string' && err.trim()) raw = err;
  else if (err instanceof Error && err.message.trim()) raw = err.message;
  else if (err && typeof err === 'object' && 'message' in err) {
    const msg = (err as { message?: unknown }).message;
    if (typeof msg === 'string' && msg.trim()) raw = msg;
  }
  return withProxyHint(raw);
}

interface UseWorkbenchActionsParams {
  app: AppState | null;
  setApp: Dispatch<SetStateAction<AppState | null>>;
  setStartConfirmed: Dispatch<SetStateAction<boolean>>;
  setPreflight: Dispatch<SetStateAction<PreflightReport | null>>;
  setReconnecting: Dispatch<SetStateAction<boolean>>;
  setLocatingGps: Dispatch<SetStateAction<boolean>>;
  setBusyAction: Dispatch<SetStateAction<string | null>>;
  setContextPrompt: Dispatch<SetStateAction<ContextualPromptKind | null>>;
  reconnecting: boolean;
  locatingGps: boolean;
  showToast: (level: ToastLevel, message: string, opts?: { action?: ToastAction; durationMs?: number }) => void;
  requestConfirm: (req: ConfirmRequest) => void;
  requestFocus: (target: LatLon, zoom?: number) => void;
}

/** Provides memoized IPC action callbacks for `TitleBar`, `LeftRail`, `MapWorkbench`, and `RightRail`. */
export function useWorkbenchActions({
  app,
  setApp,
  setStartConfirmed,
  setPreflight,
  setReconnecting,
  setLocatingGps,
  setBusyAction,
  setContextPrompt,
  reconnecting,
  locatingGps,
  showToast,
  requestConfirm,
  requestFocus,
}: UseWorkbenchActionsParams) {
  const appRef = useRef(app);
  useEffect(() => {
    appRef.current = app;
  }, [app]);

  const applyRoute = useCallback((route: RouteState) => {
    setApp((prev) => (prev ? { ...prev, route } : prev));
  }, [setApp]);

  const applyTick = useCallback((tick: TickState) => {
    setApp((prev) => (prev ? { ...prev, tick } : prev));
  }, [setApp]);

  const runIpc = useCallback(
    async <T,>(
      fn: () => Promise<T>,
      fallbackErr: string,
      opts?: { slowHintMs?: number; slowHintKey?: string }
    ): Promise<T | undefined> => {
      let slowTimer: number | undefined;
      if (opts?.slowHintMs && opts.slowHintMs > 0) {
        const key = opts.slowHintKey;
        if (!key || !slowHintShownKeys.has(key)) {
          slowTimer = window.setTimeout(() => {
            if (key) {
              if (slowHintShownKeys.has(key)) return;
              slowHintShownKeys.add(key);
            }
            showToast('info', '网络较慢，请稍候…（大陆直连较慢，可开启代理软件优化）');
          }, opts.slowHintMs);
        }
      }
      try {
        return await fn();
      } catch (err: unknown) {
        showToast('warn', formatErr(err, fallbackErr));
        return undefined;
      } finally {
        if (slowTimer !== undefined) window.clearTimeout(slowTimer);
      }
    },
    [showToast]
  );

  const updateUiPrefs = useCallback(
    (next: UiPrefs) => {
      setApp((prev) => (prev ? { ...prev, uiPrefs: next } : prev));
      void runIpc(async () => {
        const saved = await api.save_ui_prefs({ prefs: next });
        setApp((prev) => (prev ? { ...prev, uiPrefs: saved } : prev));
      }, '保存界面偏好失败');
    },
    [runIpc, setApp]
  );

  /**
   * 所有会移动模拟器 GPS 的操作都必须经过这里。
   * label 用于确认文案，例如「把起点设到这里并瞬移过去」。
   */
  const guardTeleport = useCallback(
    (label: string, action: () => void) => {
      const curApp = appRef.current;
      if (!curApp) return;
      const verdict = teleportVerdict(curApp.tick);
      if (verdict === 'blocked') {
        showToast('warn', '巡航中禁止瞬移，请先按 Space 暂停后再操作');
        return;
      }
      if (verdict === 'confirm') {
        requestConfirm({
          title: '确认瞬移？',
          message: `当前已跑 ${curApp.tick.distanceKm.toFixed(2)} km 并保存了断点。瞬移会让跑步 App 记录到一次位置跳变，可能导致本次成绩无效。确定要${label}吗？`,
          confirmText: '仍然瞬移',
          danger: true,
          onConfirm: action,
        });
        return;
      }
      action();
    },
    [showToast, requestConfirm]
  );

  const commitStartPosition = useCallback(
    (pt: LatLon, moveCurrent = true) => {
      void runIpc(async () => {
        const nextState = await api.set_start_position({ lat: pt.lat, lon: pt.lon, moveCurrent });
        setApp(nextState);
        setStartConfirmed(true);
        requestFocus(moveCurrent ? nextState.tick.currentPos : nextState.startPos);
        const coordText = `(${nextState.startPos.lat.toFixed(5)}, ${nextState.startPos.lon.toFixed(5)})`;
        if (moveCurrent && nextState.tick.mumu.connected) {
          showToast('success', `已设置起点并同步传送至模拟器 ${coordText}`);
        } else {
          showToast('info', `已在地图更新起跑点 ${coordText}`);
        }
      }, '设置起点/传送失败');
    },
    [requestFocus, runIpc, setApp, setStartConfirmed, showToast]
  );

  const handleReadMumuGps = useCallback(() => {
    void runIpc(async () => {
      const pt = await api.read_mumu_gps();
      if (!pt) {
        showToast('warn', '未能从模拟器读取定位，请确认 MuMu12 已启动');
        return;
      }
      try {
        const nextState = await api.get_app_state();
        setApp(nextState);
      } catch {
        // Keep current state if refresh fails, still focus on read point
      }
      setStartConfirmed(true);
      requestFocus(pt, 16);
      showToast('success', `已从模拟器读取定位 (${pt.lat.toFixed(5)}, ${pt.lon.toFixed(5)})`);
    }, '未能从模拟器读取定位，请确认 MuMu12 已启动');
  }, [requestFocus, runIpc, setApp, setStartConfirmed, showToast]);

  const handleLocateUserGps = useCallback(() => {
    if (locatingGps) return;
    setLocatingGps(true);
    void api
      .locate_user_gps()
      .then((res) => {
        setApp(res.state);
        requestFocus({ lat: res.location.lat, lon: res.location.lon });
        const acc = res.location.accuracyM ? ` (±${Math.round(res.location.accuracyM)}m)` : '';
        showToast('success', `已通过「${res.location.label}」定位至 ${res.location.lat.toFixed(5)}, ${res.location.lon.toFixed(5)}${acc}`);
      })
      .catch((err: unknown) => {
        showToast('warn', formatErr(err, '自动定位失败，请在地图点选或搜索位置'));
      })
      .finally(() => setLocatingGps(false));
  }, [locatingGps, requestFocus, setApp, setLocatingGps, showToast]);

  const handleEmergencyStop = useCallback(() => {
    void runIpc(async () => {
      const tick = await api.emergency_stop();
      applyTick(tick);
      if (tick.distanceKm * 1000 > 5 || tick.hasCheckpoint) {
        showToast('info', '已紧急停表并锁死当前断点！现在可直接拖动地图控制点改线，点「继续沿路巡航」将原地平滑归队。');
      } else {
        showToast('info', '已紧急停表');
      }
    }, '紧急停表失败');
  }, [applyTick, runIpc, showToast]);

  const handleUndo = useCallback(() => {
    void runIpc(async () => applyRoute(await api.route_undo()), '撤销路线操作失败');
  }, [applyRoute, runIpc]);

  const handleRedo = useCallback(() => {
    void runIpc(async () => applyRoute(await api.route_redo()), '重做路线操作失败');
  }, [applyRoute, runIpc]);

  const handleJoystickMove = useCallback(
    (bearingDeg: number, strength: number) => {
      void runIpc(() => api.set_joystick({ bearingDeg, strength }), '摇杆方向控制失败');
    },
    [runIpc]
  );

  const handleJoystickStop = useCallback(() => {
    void runIpc(() => api.stop_joystick(), '停止摇杆失败');
  }, [runIpc]);

  const handleToggleSimMode = useCallback(() => {
    const curApp = appRef.current;
    if (!curApp) return;
    void runIpc(async () => {
      const tick = await api.toggle_sim_mode({ enabled: !curApp.tick.simMode });
      applyTick(tick);
      showToast('info', tick.simMode ? '已开启离线仿真演练模式' : '已退出离线仿真模式');
    }, '切换仿真模式失败');
  }, [applyTick, runIpc, showToast]);

  const handleReconnect = useCallback(() => {
    if (reconnecting) return;
    setReconnecting(true);
    void api
      .reconnect_mumu()
      .then((tick) => {
        applyTick(tick);
        if (tick.mumu.connected) {
          showToast('success', tick.mumu.message || `已连接 MuMu12 (Android ${tick.mumu.androidVersion || '12'})`);
        } else {
          showToast('warn', '未检测到运行中的 MuMu12 实例，请确认模拟器已开机');
        }
      })
      .catch((err: unknown) => showToast('warn', formatErr(err, '重连 MuMu12 失败')))
      .finally(() => setReconnecting(false));
  }, [applyTick, reconnecting, setReconnecting, showToast]);

  const handleStartCruise = useCallback(
    (restart: boolean) => {
      const curApp = appRef.current;
      if (!curApp) return;
      if (curApp.route.waypoints.length < 2) {
        setContextPrompt({ kind: 'empty-route' });
        return;
      }
      if (!curApp.tick.simMode && !curApp.tick.mumu.connected) {
        setContextPrompt({ kind: 'offline-cruise', restart });
        return;
      }
      void runIpc(async () => {
        const tick = await api.start_route_cruise({ restart });
        applyTick(tick);
        const msg = restart
          ? '已重置进度并从起点开始沿路巡航'
          : tick.rejoinGuide?.active
            ? '已开启平滑归队并恢复沿路巡航'
            : '已启动沿路自动巡航';
        showToast('success', msg);
      }, '启动沿路巡航失败');
    },
    [applyTick, runIpc, setContextPrompt, showToast]
  );

  const handleLoadStadium6 = useCallback(() => {
    void runIpc(async () => {
      const r = await api.route_load_stadium6();
      applyRoute(r);
      setStartConfirmed(true);
      if (r.waypoints[0]) requestFocus(r.waypoints[0]);
      showToast('success', '已生成 6 点标准操场跑道，可拖动控制点贴合你的学校操场！');
    }, '加载6点操场失败');
  }, [applyRoute, requestFocus, runIpc, setStartConfirmed, showToast]);

  const executeProvision = useCallback(
    (target: 'mumu12' | 'lepao' | 'wechat' | 'qq') => {
      setBusyAction(target);
      setContextPrompt({ kind: 'provision', target, status: 'running' });
      const call =
        target === 'mumu12'
          ? api.provision_mumu12
          : target === 'lepao'
            ? api.provision_lepao431
            : () => api.provision_social_app(target);
      const fallback =
        target === 'mumu12'
          ? '配置 MuMu12 异常'
          : target === 'lepao'
            ? '下载/安装步道乐跑 v4.3.1 异常'
            : target === 'wechat'
              ? '下载/安装微信 (64位) 异常'
              : '下载/安装 QQ (64位) 异常';
      void call()
        .then(async (res) => {
          setContextPrompt((prev) =>
            prev && prev.kind === 'provision' && prev.target === target
              ? { ...prev, status: res.ok ? 'ok' : 'error', summary: res.detail }
              : prev
          );
          showToast(res.ok ? 'success' : 'warn', res.detail);
          applyTick(await api.get_tick_state());
        })
        .catch((err: unknown) => {
          const msg = formatErr(err, fallback);
          setContextPrompt((prev) =>
            prev && prev.kind === 'provision' && prev.target === target
              ? { ...prev, status: 'error', summary: msg }
              : prev
          );
          showToast('warn', msg);
        })
        .finally(() => setBusyAction(null));
    },
    [applyTick, setBusyAction, setContextPrompt, showToast]
  );

  const handleProvision = useCallback(
    (target: 'mumu12' | 'lepao' | 'wechat' | 'qq') => {
      if (target === 'wechat') {
        requestConfirm({
          title: '⚠️ 腾讯微信模拟器风控提醒',
          message:
            '腾讯微信对 Android 模拟器风控极严，在模拟器内直接登录微信账号极易触发异常环境验证或临时限制。\n\n' +
            '• 强烈推荐（零风控）：先在真机打开校园跑 App 绑定手机号并设置密码，回到模拟器直接用「手机号 + 验证码 / 密码」登录，无需安装或登录微信。\n' +
            '• 次选方案：若账号已绑定 QQ，可优先使用 QQ 授权登录。\n' +
            '• 确需微信授权时：登录前先关闭电脑代理且切勿提前传送定位，授权后立即退出模拟器微信，切勿挂着微信跑虚拟定位。',
          cancelText: '取消（改用手机号登录）',
          confirmText: '我已知晓风险，仍安装微信',
          danger: true,
          onConfirm: () => executeProvision('wechat'),
        });
        return;
      }
      executeProvision(target);
    },
    [executeProvision, requestConfirm]
  );

  const handleRunPreflight = useCallback(() => {
    setBusyAction('preflight');
    void api
      .run_preflight_check()
      .then((report) => {
        setPreflight(report);
        showToast(
          report.ok ? 'success' : 'warn',
          report.ok
            ? '环境 7 项安全自检全部通过'
            : `环境自检发现 ${report.errors.length} 项错误、${report.warnings.length} 项警告`
        );
      })
      .catch((err: unknown) => showToast('warn', formatErr(err, '环境 7 项自检失败')))
      .finally(() => setBusyAction(null));
  }, [setBusyAction, setPreflight, showToast]);

  const handleUpdatePaceConfig = useCallback(
    (cfg: PaceConfig) => {
      setApp((prev) => (prev ? { ...prev, paceConfig: cfg } : prev));
      void runIpc(async () => {
        const saved = await api.update_pace_config({ cfg });
        setApp((prev) => (prev ? { ...prev, paceConfig: saved } : prev));
      }, '更新配速配置失败');
    },
    [runIpc, setApp]
  );

  return {
    applyRoute,
    applyTick,
    runIpc,
    updateUiPrefs,
    guardTeleport,
    commitStartPosition,
    handleReadMumuGps,
    handleLocateUserGps,
    handleEmergencyStop,
    handleUndo,
    handleRedo,
    handleJoystickMove,
    handleJoystickStop,
    handleToggleSimMode,
    handleReconnect,
    handleStartCruise,
    handleLoadStadium6,
    handleProvision,
    handleRunPreflight,
    handleUpdatePaceConfig,
  };
}
