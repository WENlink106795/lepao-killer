/**
 * Root Sotto desktop workbench shell: manages top-level `AppState`, 160ms/380ms tick polling,
 * keyboard shortcuts, and coordinates `TitleBar`, `LeftRail`, `MapWorkbench`, and `RightRail`.
 * All IPC mutations route through `useWorkbenchActions` (`runIpc`) so errors surface as toasts.
 */

import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { api } from './api';
import { ConfirmModal, type ConfirmRequest } from './components/ConfirmModal';
import {
  ContextualPromptModal,
  GuideModal,
  type ContextualPromptKind,
} from './components/GuideModal';
import { HoverTipOverlay } from './components/HoverTipOverlay';
import { LeftRail } from './components/LeftRail';
import { MapWorkbench } from './components/MapWorkbench';
import { RightRail } from './components/RightRail';
import { TitleBar } from './components/TitleBar';
import { publishUpdateInfo, subscribeUpdateInfo } from './components/rail/UpdateSection';
import { useKeyboardControls } from './hooks/useKeyboardControls';
import { useAutoSnap } from './hooks/useAutoSnap';
import { formatErr, useWorkbenchActions, type ToastAction } from './hooks/useWorkbenchActions';
import { hasResumableProgress, tickSignature } from './runState';
import type {
  AccentId,
  AppState,
  LatLon,
  MapLayerId,
  NavTab,
  NetworkReport,
  PreflightReport,
  UpdateInfo,
} from './types';

function readStorageFlag(key: string, defaultVal: boolean): boolean {
  try {
    const raw = window.localStorage.getItem(key);
    if (raw === null) return defaultVal;
    return raw === '1';
  } catch {
    return defaultVal;
  }
}

export default function App() {
  const [app, setApp] = useState<AppState | null>(null);
  const [initError, setInitError] = useState<string | null>(null);
  const [activeTab, setActiveTab] = useState<NavTab>('plan');
  const [startConfirmed, setStartConfirmed] = useState(false);
  const [preflight, setPreflight] = useState<PreflightReport | null>(null);
  const [reconnecting, setReconnecting] = useState(false);
  const [locatingGps, setLocatingGps] = useState(false);
  const [pickSpotMode, setPickSpotMode] = useState(false);
  const [pickedSpotPos, setPickedSpotPos] = useState<{ pt: LatLon; seq: number } | null>(null);
  const pickedSpotSeqRef = useRef(0);
  const [toast, setToast] = useState<{
    level: 'success' | 'warn' | 'danger' | 'info';
    message: string;
    action?: ToastAction;
  } | null>(null);
  const toastTimerRef = useRef<number | undefined>(undefined);
  const [confirmReq, setConfirmReq] = useState<ConfirmRequest | null>(null);
  const [pendingPresetDeletes, setPendingPresetDeletes] = useState<Set<string>>(() => new Set());
  const presetDeleteTimers = useRef<Map<string, number>>(new Map());
  const [busyAction, setBusyAction] = useState<string | null>(null);
  const [hideCursorOnTip, setHideCursorOnTip] = useState<boolean>(() => readStorageFlag('sotto.hideCursorOnTip', true));
  const [guideOpen, setGuideOpen] = useState<boolean>(() => !readStorageFlag('sotto.guideSeen.v122', false));
  const [contextPrompt, setContextPrompt] = useState<ContextualPromptKind | null>(null);
  const [focusRequest, setFocusRequest] = useState<{ target: LatLon; zoom?: number; seq: number } | null>(null);
  const [tileCacheEpoch, setTileCacheEpoch] = useState(0);
  const focusSeqRef = useRef(0);
  const [networkReport, setNetworkReport] = useState<NetworkReport | null>(null);
  const [networkProbing, setNetworkProbing] = useState(false);
  const [updateInfo, setUpdateInfo] = useState<UpdateInfo | null>(null);
  const silentUpdateCheckedRef = useRef(false);
  const appRef = useRef<AppState | null>(null);
  const lastTickSigRef = useRef<string>('');

  useEffect(() => {
    appRef.current = app;
    lastTickSigRef.current = app ? tickSignature(app.tick) : '';
  }, [app]);

  const showToast = useCallback(
    (
      level: 'success' | 'warn' | 'danger' | 'info',
      message: string,
      opts?: { action?: ToastAction; durationMs?: number }
    ) => {
      setToast({ level, message, action: opts?.action });
      if (toastTimerRef.current !== undefined) window.clearTimeout(toastTimerRef.current);
      const durationMs = opts?.durationMs ?? (opts?.action ? 6000 : 4500);
      toastTimerRef.current = window.setTimeout(() => setToast(null), durationMs);
    },
    []
  );

  const requestConfirm = useCallback((req: ConfirmRequest) => {
    setConfirmReq(req);
  }, []);

  useEffect(() => () => {
    if (toastTimerRef.current !== undefined) window.clearTimeout(toastTimerRef.current);
    // 组件卸载时清掉尚未到期的预设删除计时器（未落盘的延迟删除视为取消，避免退出时误删）
    for (const timer of presetDeleteTimers.current.values()) {
      window.clearTimeout(timer);
    }
    presetDeleteTimers.current.clear();
  }, []);

  const requestFocus = useCallback((target: LatLon, zoom?: number) => {
    focusSeqRef.current += 1;
    setFocusRequest({ target, zoom, seq: focusSeqRef.current });
  }, []);

  useEffect(() => {
    let mounted = true;
    const loadInit = async () => {
      try {
        const state = await api.get_app_state();
        if (!mounted) return;
        setApp(state);
        const hasResume = hasResumableProgress(state.tick);
        if (state.route.waypoints.length > 0 || hasResume) setStartConfirmed(true);
        requestFocus(hasResume ? state.tick.currentPos : state.startPos);
      } catch (err: unknown) {
        if (mounted) setInitError(formatErr(err, '初始化读取应用状态失败'));
      }
    };
    void loadInit();
    return () => { mounted = false; };
  }, [requestFocus]);

  useEffect(() => {
    if (!app) return;
    document.documentElement.setAttribute('data-accent', app.uiPrefs.accent);
    document.documentElement.setAttribute('data-mode', app.uiPrefs.colorMode);
  }, [app?.uiPrefs.accent, app?.uiPrefs.colorMode]);

  useEffect(() => {
    let cancelled = false;
    let inflight = false;
    const poll = async () => {
      if (cancelled || inflight || !appRef.current) return;
      inflight = true;
      try {
        const tick = await api.get_tick_state();
        if (cancelled) return;
        const sig = tickSignature(tick);
        if (sig === lastTickSigRef.current) return;
        lastTickSigRef.current = sig;
        setApp((prev) => (prev ? { ...prev, tick } : prev));
      } catch {
        // Ignore transient poll error
      } finally {
        inflight = false;
      }
    };
    const timer = window.setInterval(() => void poll(), app?.tick.running ? 160 : 380);
    return () => { cancelled = true; window.clearInterval(timer); };
  }, [app?.tick.running]);

  useEffect(() => subscribeUpdateInfo(setUpdateInfo), []);

  const runNetworkProbe = useCallback((force: boolean) => {
    setNetworkProbing(true);
    void api
      .probe_network({ force })
      .then((report) => {
        setNetworkReport(report);
        const githubOk = report.items.some((item) => item.id === 'github' && item.ok);
        if (githubOk && !silentUpdateCheckedRef.current) {
          silentUpdateCheckedRef.current = true;
          void api
            .check_update()
            .then((info) => {
              publishUpdateInfo(info);
            })
            .catch(() => undefined);
        }
      })
      .catch(() => undefined)
      .finally(() => setNetworkProbing(false));
  }, []);

  const appLoaded = Boolean(app);
  useEffect(() => {
    if (!appLoaded) return;
    runNetworkProbe(false);
    const timer = window.setInterval(() => runNetworkProbe(true), 10 * 60 * 1000);
    return () => window.clearInterval(timer);
  }, [appLoaded, runNetworkProbe]);

  const actions = useWorkbenchActions({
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
  });

  const handleGuardedLocateUserGps = useCallback(() => {
    if (appRef.current?.tick.mumu.connected) {
      actions.guardTeleport('用 GPS 定位并同步到模拟器', actions.handleLocateUserGps);
    } else {
      actions.handleLocateUserGps();
    }
  }, [actions.guardTeleport, actions.handleLocateUserGps]);

  const handleDeletePreset = useCallback((path: string) => {
    if (presetDeleteTimers.current.has(path)) return;
    const presetName = appRef.current?.presets.find((p) => p.path === path)?.name ?? '未命名预设';
    setPendingPresetDeletes((prev) => {
      const next = new Set(prev);
      next.add(path);
      return next;
    });

    const timer = window.setTimeout(() => {
      presetDeleteTimers.current.delete(path);
      void actions.runIpc(async () => {
        const presets = await api.route_delete_preset({ path });
        setApp((prev) => (prev ? { ...prev, presets } : prev));
      }, '删除预设路线失败').finally(() => {
        setPendingPresetDeletes((prev) => {
          const next = new Set(prev);
          next.delete(path);
          return next;
        });
      });
    }, 6000);
    presetDeleteTimers.current.set(path, timer);

    showToast('info', `已删除预设「${presetName}」`, {
      action: {
        label: '撤销',
        onClick: () => {
          const pendingTimer = presetDeleteTimers.current.get(path);
          if (pendingTimer !== undefined) {
            window.clearTimeout(pendingTimer);
            presetDeleteTimers.current.delete(path);
          }
          setPendingPresetDeletes((prev) => {
            const next = new Set(prev);
            next.delete(path);
            return next;
          });
        },
      },
    });
  }, [actions.runIpc, showToast]);

  const handleReprobeNetwork = useCallback(() => runNetworkProbe(true), [runNetworkProbe]);
  const handleOpenUpdate = useCallback(() => setActiveTab('system'), []);
  const handleOpenGuide = useCallback(() => setGuideOpen(true), []);

  const handleChangeAccent = useCallback(
    (accent: AccentId) => {
      if (appRef.current) actions.updateUiPrefs({ ...appRef.current.uiPrefs, accent });
    },
    [actions.updateUiPrefs]
  );

  const handleToggleColorMode = useCallback(() => {
    if (appRef.current) {
      actions.updateUiPrefs({
        ...appRef.current.uiPrefs,
        colorMode: appRef.current.uiPrefs.colorMode === 'dark' ? 'light' : 'dark',
      });
    }
  }, [actions.updateUiPrefs]);

  const getCurrentPos = useCallback(
    (): LatLon => appRef.current?.tick.currentPos ?? { lat: 39.9087, lon: 116.3975 },
    []
  );

  const handleFocusPoint = useCallback(
    (pt: LatLon, _label?: string, zoom?: number) => requestFocus(pt, zoom),
    [requestFocus]
  );

  const handleSetStartHere = useCallback(
    (pt: LatLon, moveCurrent: boolean) => {
      if (moveCurrent) {
        actions.guardTeleport('把起点设到这里并瞬移过去', () => actions.commitStartPosition(pt, true));
      } else {
        actions.commitStartPosition(pt, false);
      }
    },
    [actions.guardTeleport, actions.commitStartPosition]
  );

  const handleAddFavorite = useCallback(
    (name: string, pt: LatLon) => {
      void actions.runIpc(async () => {
        const favorites = await api.add_favorite({ name, lat: pt.lat, lon: pt.lon });
        setApp((prev) => (prev ? { ...prev, favorites } : prev));
        showToast('success', `已添加自定义地点「${name}」`);
      }, '添加自定义地点失败');
    },
    [actions.runIpc, showToast]
  );

  const handleUpdateFavorite = useCallback(
    (id: string, name: string, pt: LatLon) => {
      void actions.runIpc(async () => {
        const favorites = await api.update_favorite({ id, name, lat: pt.lat, lon: pt.lon });
        setApp((prev) => (prev ? { ...prev, favorites } : prev));
        showToast('success', `已更新自定义地点「${name}」`);
      }, '更新自定义地点失败');
    },
    [actions.runIpc, showToast]
  );

  const handleRemoveFavorite = useCallback(
    (id: string) => {
      void actions.runIpc(async () => {
        const favorites = await api.remove_favorite({ id });
        setApp((prev) => (prev ? { ...prev, favorites } : prev));
        showToast('info', '已删除自定义地点');
      }, '删除自定义地点失败');
    },
    [actions.runIpc, showToast]
  );

  const handleRemoveLandmark = useCallback(
    (id: string) => {
      void actions.runIpc(async () => {
        setApp(await api.remove_campus_landmark({ id }));
        showToast('info', '已移除该校区地标');
      }, '移除校区地标失败');
    },
    [actions.runIpc, showToast]
  );

  const handleSavePreset = useCallback(
    (name: string) => {
      void actions.runIpc(async () => {
        const presets = await api.route_save_preset({ name });
        setApp((prev) => (prev ? { ...prev, presets } : prev));
        showToast('success', `已保存预设路线「${name}」`);
      }, '保存预设路线失败');
    },
    [actions.runIpc, showToast]
  );

  const handleLoadPreset = useCallback(
    (path: string) => {
      void actions.runIpc(async () => {
        const r = await api.route_load_preset({ path });
        actions.applyRoute(r);
        setStartConfirmed(true);
        if (r.waypoints[0]) requestFocus(r.waypoints[0]);
        showToast('success', `已载入预设路线（${r.waypoints.length} 个控制点）`);
      }, '载入预设路线失败');
    },
    [actions.applyRoute, actions.runIpc, requestFocus, showToast]
  );

  const handleToggleSegSnap = useCallback(
    (segIdx: number) => {
      void actions.runIpc(
        async () => actions.applyRoute(await api.route_toggle_segment_snap({ segIdx })),
        '切换路段吸附模式失败'
      );
    },
    [actions.applyRoute, actions.runIpc]
  );

  const handleRemoveWaypoint = useCallback(
    (index: number) => {
      void actions.runIpc(
        async () => actions.applyRoute(await api.route_remove_point({ index })),
        '删除控制点失败'
      );
    },
    [actions.applyRoute, actions.runIpc]
  );

  const visiblePresets = useMemo(
    () => (app ? app.presets.filter((p) => !pendingPresetDeletes.has(p.path)) : []),
    [app?.presets, pendingPresetDeletes]
  );

  const autoSnapping = useAutoSnap({
    route: app?.route ?? null,
    applyRoute: actions.applyRoute,
    showToast,
  });

  const handleToggleHideCursorOnTip = useCallback((next: boolean) => {
    setHideCursorOnTip(next);
    try { window.localStorage.setItem('sotto.hideCursorOnTip', next ? '1' : '0'); } catch { /* ignore */ }
  }, []);

  const handleCloseGuide = useCallback(() => {
    setGuideOpen(false);
    try { window.localStorage.setItem('sotto.guideSeen.v122', '1'); } catch { /* ignore */ }
  }, []);

  useKeyboardControls({
    activeTab,
    guideOpen,
    onToggleGuide: useCallback(() => setGuideOpen((v) => !v), []),
    onCloseGuide: handleCloseGuide,
    onChangeTab: setActiveTab,
    onEmergencyStop: actions.handleEmergencyStop,
    onUndo: actions.handleUndo,
    onRedo: actions.handleRedo,
    onJoystickMove: actions.handleJoystickMove,
    onJoystickStop: actions.handleJoystickStop,
  });

  if (!app) {
    return (
      <div className="app-root" style={{ alignItems: 'center', justifyContent: 'center' }}>
        <div style={{ color: initError ? 'var(--danger)' : 'var(--text-secondary)', fontSize: '0.85rem' }}>
          {initError ? `初始化失败：${initError}` : '正在初始化 步道乐跑 · Sotto 工作台...'}
        </div>
      </div>
    );
  }

  const resumable = hasResumableProgress(app.tick);
  const teleportLocked = app.tick.running;

  return (
    <div className="app-root">
      <TitleBar
        campusName={app.campus.shortName || app.campus.campusName}
        activeTab={activeTab}
        mumuConnected={app.tick.mumu.connected}
        mumuAndroidVersion={app.tick.mumu.androidVersion}
        mumuMessage={app.tick.mumu.message}
        simMode={app.tick.simMode}
        accent={app.uiPrefs.accent}
        colorMode={app.uiPrefs.colorMode}
        reconnecting={reconnecting}
        network={networkReport}
        networkProbing={networkProbing}
        onReprobeNetwork={handleReprobeNetwork}
        updateInfo={updateInfo}
        onOpenUpdate={handleOpenUpdate}
        onToggleSimMode={actions.handleToggleSimMode}
        onChangeAccent={handleChangeAccent}
        onToggleColorMode={handleToggleColorMode}
        onReconnect={actions.handleReconnect}
        onOpenGuide={handleOpenGuide}
      />

      <main className="app-body">
        <LeftRail
          activeTab={activeTab}
          campus={app.campus}
          favorites={app.favorites}
          presets={visiblePresets}
          route={app.route}
          getCurrentPos={getCurrentPos}
          amapKey={app.uiPrefs.amapKey}
          locatingGps={locatingGps}
          pickSpotMode={pickSpotMode}
          pickedSpotPos={pickedSpotPos}
          teleportLocked={teleportLocked}
          onChangeTab={setActiveTab}
          onFocusPoint={handleFocusPoint}
          onSetStartHere={handleSetStartHere}
          onLocateUserGps={handleGuardedLocateUserGps}
          onReadMumuGps={actions.handleReadMumuGps}
          onTogglePickSpotMode={setPickSpotMode}
          onAddFavorite={handleAddFavorite}
          onUpdateFavorite={handleUpdateFavorite}
          onRemoveFavorite={handleRemoveFavorite}
          onRemoveLandmark={handleRemoveLandmark}
          onSavePreset={handleSavePreset}
          onLoadPreset={handleLoadPreset}
          onDeletePreset={handleDeletePreset}
          onToggleSegSnap={handleToggleSegSnap}
          onRemoveWaypoint={handleRemoveWaypoint}
          onUndo={actions.handleUndo}
          onRedo={actions.handleRedo}
        />

        <MapWorkbench
          activeTab={activeTab}
          campus={app.campus}
          favorites={app.favorites}
          route={app.route}
          startPos={app.startPos}
          currentPos={app.tick.currentPos}
          isMoving={app.tick.running || app.tick.speedMs > 0.05}
          headingDeg={app.tick.headingDeg}
          trail={app.tick.trail}
          rejoinGuide={app.tick.rejoinGuide}
          checkpoints={app.tick.checkpoints}
          simMode={app.tick.simMode}
          startConfirmed={startConfirmed}
          hasResumableProgress={resumable}
          mapLayer={app.uiPrefs.mapLayer}
          showRoads={app.uiPrefs.showRoads}
          followRunner={app.uiPrefs.followRunner}
          tileStats={app.tick.tileStats}
          roadSummary={app.roadSummary}
          focusRequest={focusRequest}
          tileCacheEpoch={tileCacheEpoch}
          locatingGps={locatingGps}
          pickSpotMode={pickSpotMode}
          teleportLocked={teleportLocked}
          onLocateUserGps={handleGuardedLocateUserGps}
          onPickSpotPos={(pt) => {
            pickedSpotSeqRef.current += 1;
            setPickedSpotPos({ pt, seq: pickedSpotSeqRef.current });
            setPickSpotMode(false);
            showToast('info', `已拾取坐标 ${pt.lat.toFixed(5)}, ${pt.lon.toFixed(5)}，请在左侧确认保存`);
          }}
          onCancelPickSpot={() => setPickSpotMode(false)}
          onCopyCoords={(pt) => {
            const text = `${pt.lat.toFixed(6)}, ${pt.lon.toFixed(6)}`;
            void navigator.clipboard?.writeText(text).catch(() => undefined);
            showToast('success', `已复制坐标 ${text}`);
          }}
          onDismissStartGuide={() => setStartConfirmed(true)}
          onChangeLayer={(mapLayer: MapLayerId) => actions.updateUiPrefs({ ...app.uiPrefs, mapLayer })}
          onToggleShowRoads={(showRoads) => actions.updateUiPrefs({ ...app.uiPrefs, showRoads })}
          onRefreshRoads={(bbox) => void actions.runIpc(async () => {
            const res = await api.refresh_viewport_roads(bbox);
            setApp(res.state);
            showToast(
              res.ok ? 'success' : res.fallback ? 'info' : 'warn',
              res.ok ? `已刷新视野路网（${res.state.roadSummary.label}）` : res.message
            );
          }, '刷新视野路网失败', { slowHintMs: 5000, slowHintKey: 'refresh-roads' })}
          onRetryTiles={() => void actions.runIpc(async () => {
            const count = await api.retry_failed_tiles();
            showToast('info', count > 0 ? `已触发重试 ${count} 张失败瓦片` : '当前无失败瓦片需要重试');
          }, '重试地图瓦片失败')}
          onConfirmStartHere={() => actions.guardTeleport('把起点设到这里并瞬移过去', () => actions.commitStartPosition(app.startPos, true))}
          onPickStartPos={(pt) => actions.guardTeleport('把起点设到这里并瞬移过去', () => actions.commitStartPosition(pt, true))}
          onAddPoint={(pt) => {
            setStartConfirmed(true);
            void actions.runIpc(async () => actions.applyRoute(await api.route_add_point(pt)), '添加控制点失败');
          }}
          onInsertPoint={(index, pt) => void actions.runIpc(async () => actions.applyRoute(await api.route_insert_point({ index, ...pt })), '插入控制点失败')}
          onMovePoint={(index, pt, recordUndo) => void actions.runIpc(async () => actions.applyRoute(await api.route_move_point({ index, ...pt, recordUndo })), '移动控制点失败')}
          onRemovePoint={(index) => void actions.runIpc(async () => actions.applyRoute(await api.route_remove_point({ index })), '删除控制点失败')}
          onToggleSegSnap={(segIdx) => void actions.runIpc(async () => actions.applyRoute(await api.route_toggle_segment_snap({ segIdx })), '切换路段吸附模式失败')}
          onJoystickMove={actions.handleJoystickMove}
          onJoystickRelease={actions.handleJoystickStop}
          onNotify={showToast}
          onOfflineJobFinished={() => {
            void api.get_app_state().then(setApp).catch(() => undefined);
          }}
        />

        <RightRail
          activeTab={activeTab}
          app={app}
          followRunner={app.uiPrefs.followRunner}
          hideCursorOnTip={hideCursorOnTip}
          preflight={preflight}
          busyAction={busyAction}
          teleportLocked={teleportLocked}
          autoSnapping={autoSnapping}
          onToggleHideCursorOnTip={handleToggleHideCursorOnTip}
          onOpenGuide={() => setGuideOpen(true)}
          onEmergencyStop={actions.handleEmergencyStop}
          onUpdateRouteOptions={(opts) => void actions.runIpc(async () => actions.applyRoute(await api.route_set_options(opts)), '更新路线参数失败')}
          onSnapOnline={() => void actions.runIpc(async () => {
            const r = await api.route_snap_online();
            actions.applyRoute(r);
            showToast('success', `已完成在线贴路重算（${r.snapSource}）`);
          }, '在线吸附失败', { slowHintMs: 5000, slowHintKey: 'snap-online' })}
          onLoadStadium6={actions.handleLoadStadium6}
          onClearRoute={() => {
            const n = app.route.waypoints.length;
            if (n === 0) {
              showToast('info', '当前没有控制点');
              return;
            }
            void actions.runIpc(async () => {
              actions.applyRoute(await api.route_clear());
              showToast('info', `已清空 ${n} 个控制点`, {
                action: { label: '撤销', onClick: actions.handleUndo },
              });
            }, '清空控制点失败');
          }}
          onImportRoute={() => void actions.runIpc(async () => {
            const r = await api.route_import_dialog();
            if (!r) return;
            actions.applyRoute(r);
            setStartConfirmed(true);
            if (r.waypoints[0]) requestFocus(r.waypoints[0]);
            showToast('success', `已导入轨迹（${r.waypoints.length} 个控制点）`);
          }, '导入轨迹失败')}
          onExportRoute={() => void actions.runIpc(async () => { const p = await api.route_export_dialog(); if (p) showToast('success', `已导出轨迹至 ${p}`); }, '导出轨迹失败')}
          onStartCruise={actions.handleStartCruise}
          onClearCheckpoint={() => void actions.runIpc(async () => { actions.applyTick(await api.clear_run_checkpoint()); showToast('info', '已清除历史断点存档'); }, '清除断点失败')}
          onTeleportToStart={() => actions.guardTeleport('传送回起跑点', () => {
            void actions.runIpc(async () => {
              const tick = await api.teleport_to_start();
              actions.applyTick(tick);
              requestFocus(tick.currentPos);
              showToast(tick.mumu.connected ? 'success' : 'info', tick.mumu.connected ? '已将模拟器定位传送回起跑点' : tick.simMode ? '仿真演练：已将虚拟跑者传送回起跑点' : '当前未连接 MuMu12，已在本地地图重置定位至起跑点');
            }, '传送至起跑点失败');
          })}
          onClearTrail={() => void actions.runIpc(async () => { actions.applyTick(await api.clear_trail()); showToast('info', '已清除绿色轨迹痕迹'); }, '清除轨迹痕迹失败')}
          onUpdatePaceConfig={actions.handleUpdatePaceConfig}
          onSetSpeedOverride={(speedMs) => void actions.runIpc(async () => {
            const tick = await api.set_speed_override({ speedMs });
            actions.applyTick(tick);
            showToast('info', `已手动接管速度：${speedMs.toFixed(2)} m/s (${tick.paceStr}/km)`);
          }, '设置手动速度失败')}
          onSetMotionFlags={(naturalSway, holdJoystick) => {
            setApp((prev) => (prev ? { ...prev, naturalSway, holdJoystick } : prev));
            void actions.runIpc(() => api.set_motion_flags({ naturalSway, holdJoystick }), '更新运动参数失败');
          }}
          onToggleFollowRunner={(followRunner) => actions.updateUiPrefs({ ...app.uiPrefs, followRunner })}
          onDpadDirection={(bearingDeg) => actions.handleJoystickMove(bearingDeg, 1)}
          onDpadStop={actions.handleJoystickStop}
          onSetSimSpeed={(multiplier) => void actions.runIpc(async () => actions.applyTick(await api.set_sim_speed({ multiplier })), '设置仿真倍速失败')}
          onSimFaceVerify={() => void actions.runIpc(async () => actions.applyTick(await api.sim_trigger_face_verify()), '触发模拟人脸验证失败')}
          onSimAppPause={() => void actions.runIpc(async () => actions.applyTick(await api.sim_trigger_app_pause()), '触发模拟暂停失败')}
          onSimClearAlert={() => void actions.runIpc(async () => { actions.applyTick(await api.sim_clear_alert()); showToast('success', '已解除仿真告警，可继续巡航'); }, '清除仿真告警失败')}
          onSimReset={() => void actions.runIpc(async () => { actions.applyTick(await api.sim_reset()); showToast('info', '已重置仿真演练状态'); }, '重置仿真演练失败')}
          onImportCampus={() => void actions.runIpc(async () => {
            const nextState = await api.import_campus_dialog();
            if (!nextState) return;
            setApp(nextState);
            const hasResume = hasResumableProgress(nextState.tick);
            setStartConfirmed(nextState.route.waypoints.length > 0 || hasResume);
            requestFocus(hasResume ? nextState.tick.currentPos : nextState.startPos);
            showToast('success', `已导入校区配置「${nextState.campus.campusName}」`);
          }, '导入校区文件失败')}
          onExportCampus={() => void actions.runIpc(async () => { const p = await api.export_campus_dialog(); if (p) showToast('success', `已导出校区配置至 ${p}`); }, '导出校区文件失败')}
          onRunPreflight={actions.handleRunPreflight}
          onProvisionMumu12={() => actions.handleProvision('mumu12')}
          onProvisionLepao431={() => actions.handleProvision('lepao')}
          onProvisionWechat={() => actions.handleProvision('wechat')}
          onProvisionQq={() => actions.handleProvision('qq')}
          onApplyAntiUpdate={() => {
            setBusyAction('anti');
            void api.apply_anti_update()
              .then((res) => showToast(res.ok ? 'success' : 'warn', res.detail))
              .catch((err: unknown) => showToast('warn', formatErr(err, '锁定防更新策略失败')))
              .finally(() => setBusyAction(null));
          }}
          onSaveRunTargetMode={(runTargetMode) => {
            actions.updateUiPrefs({ ...app.uiPrefs, runTargetMode });
            showToast(
              'info',
              runTargetMode === 'wechat_miniapp'
                ? '已切至「校方定制微信小程序」模式：自检核验微信宿主，OCR 切为通用验证弹窗守卫'
                : '已切回「步道乐跑 4.3.1 独立版」模式'
            );
          }}
          onSaveAmapKey={(amapKey) => { actions.updateUiPrefs({ ...app.uiPrefs, amapKey }); showToast('success', amapKey ? '已保存高德 Web Key' : '已清空高德 Web Key'); }}
          onReadMumuGps={actions.handleReadMumuGps}
          onClearTileCache={() => void actions.runIpc(async () => { await api.clear_tile_cache(); setTileCacheEpoch((n) => n + 1); showToast('info', '已清空地图瓦片缓存'); }, '清空瓦片缓存失败')}
          onClearLogs={() => void actions.runIpc(async () => { actions.applyTick(await api.clear_logs()); showToast('info', '已清空活动日志'); }, '清空日志失败')}
        />
      </main>

      <GuideModal
        open={guideOpen}
        appName="Lepao Killer"
        multiApp={false}
        hideCursorOnTip={hideCursorOnTip}
        onToggleHideCursorOnTip={handleToggleHideCursorOnTip}
        onClose={handleCloseGuide}
        onEnableSimDemo={() => {
          if (!app.tick.simMode) {
            void actions.runIpc(async () => {
              actions.applyTick(await api.toggle_sim_mode({ enabled: true }));
              showToast('info', '已开启离线仿真演练模式：在地图上左键点选几个点，再点「开始沿路巡航」即可体验！');
            }, '开启仿真模式失败');
          } else {
            showToast('info', '已处于离线仿真演练模式：在地图上左键点选几个点，再点「开始沿路巡航」即可体验！');
          }
        }}
        onJumpToSystemTab={() => setActiveTab('system')}
      />

      <ContextualPromptModal
        prompt={contextPrompt}
        logs={app.tick.logs}
        onClose={() => setContextPrompt(null)}
        onLoadStadium6={actions.handleLoadStadium6}
        onFocusPlanTab={() => setActiveTab('plan')}
        onStartSimCruise={(restart) => void actions.runIpc(async () => {
          await api.toggle_sim_mode({ enabled: true });
          actions.applyTick(await api.start_route_cruise({ restart }));
          showToast('success', '已开启离线仿真模式并启动沿路巡航！');
        }, '开启仿真巡航失败')}
        onForceOfflineCruise={(restart) => void actions.runIpc(async () => {
          actions.applyTick(await api.start_route_cruise({ restart }));
          showToast('info', '已启动本地离线巡航（仅在软件地图预览）');
        }, '启动离线巡航失败')}
        onJumpToSystemTab={() => setActiveTab('system')}
      />

      <HoverTipOverlay hideCursorOnTip={hideCursorOnTip} />

      <ConfirmModal request={confirmReq} onClose={() => setConfirmReq(null)} />

      {toast && (
        <div
          className={`sotto-toast ${toast.level === 'success' ? 'is-success' : toast.level === 'warn' ? 'is-warn' : toast.level === 'danger' ? 'is-danger' : ''}`}
          role="status"
          onClick={() => {
            if (toastTimerRef.current !== undefined) {
              window.clearTimeout(toastTimerRef.current);
              toastTimerRef.current = undefined;
            }
            setToast(null);
          }}
          style={{ cursor: 'pointer' }}
        >
          <span>{toast.message}</span>
          {toast.action && (
            <button
              type="button"
              className="btn btn-ghost btn-xs"
              onClick={(e) => {
                e.stopPropagation();
                const act = toast.action;
                if (toastTimerRef.current !== undefined) {
                  window.clearTimeout(toastTimerRef.current);
                  toastTimerRef.current = undefined;
                }
                setToast(null);
                act?.onClick();
              }}
            >
              {toast.action.label}
            </button>
          )}
        </div>
      )}
    </div>
  );
}
