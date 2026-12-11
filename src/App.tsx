import { useCallback, useEffect, useRef, useState } from 'react';
import { api } from './api';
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
import type {
  AccentId,
  AppState,
  LatLon,
  MapLayerId,
  NavTab,
  PaceConfig,
  PreflightReport,
  RouteState,
  TickState,
  UiPrefs,
} from './types';

function formatErr(err: unknown, fallback = '操作失败'): string {
  if (typeof err === 'string' && err.trim()) return err;
  if (err instanceof Error && err.message.trim()) return err.message;
  if (err && typeof err === 'object' && 'message' in err) {
    const msg = (err as { message?: unknown }).message;
    if (typeof msg === 'string' && msg.trim()) return msg;
  }
  return fallback;
}

function isEditableTarget(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  const tag = target.tagName.toLowerCase();
  if (tag === 'textarea' || tag === 'select' || target.isContentEditable) return true;
  if (tag === 'input') {
    const type = (target as HTMLInputElement).type.toLowerCase();
    return type !== 'range' && type !== 'checkbox' && type !== 'radio' && type !== 'button';
  }
  return false;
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
  } | null>(null);
  const toastTimerRef = useRef<number | undefined>(undefined);
  const [busyAction, setBusyAction] = useState<string | null>(null);
  const [hideCursorOnTip, setHideCursorOnTip] = useState<boolean>(() => {
    try {
      return window.localStorage.getItem('sotto.hideCursorOnTip') !== '0';
    } catch {
      return true;
    }
  });
  const [guideOpen, setGuideOpen] = useState<boolean>(() => {
    try {
      return window.localStorage.getItem('sotto.guideSeen.v122') !== '1';
    } catch {
      return false;
    }
  });
  const [contextPrompt, setContextPrompt] = useState<ContextualPromptKind | null>(null);
  const [focusRequest, setFocusRequest] = useState<{
    target: LatLon;
    zoom?: number;
    seq: number;
  } | null>(null);
  const focusSeqRef = useRef(0);
  const wasdSetRef = useRef<Set<string>>(new Set());

  const showToast = useCallback(
    (level: 'success' | 'warn' | 'danger' | 'info', message: string) => {
      setToast({ level, message });
      if (toastTimerRef.current !== undefined) {
        window.clearTimeout(toastTimerRef.current);
      }
      toastTimerRef.current = window.setTimeout(() => {
        setToast(null);
      }, 4500);
    },
    []
  );

  useEffect(() => {
    return () => {
      if (toastTimerRef.current !== undefined) {
        window.clearTimeout(toastTimerRef.current);
      }
    };
  }, []);

  const requestFocus = useCallback((target: LatLon, zoom?: number) => {
    focusSeqRef.current += 1;
    setFocusRequest({ target, zoom, seq: focusSeqRef.current });
  }, []);

  // Initial load
  useEffect(() => {
    let mounted = true;
    void api
      .get_app_state()
      .then((state) => {
        if (!mounted) return;
        setApp(state);
        const hasResume =
          state.tick.hasCheckpoint ||
          state.tick.distanceKm * 1000 > 5 ||
          Boolean(state.tick.rejoinGuide?.active);
        if (state.route.waypoints.length > 0 || hasResume) {
          setStartConfirmed(true);
        }
        requestFocus(hasResume ? state.tick.currentPos : state.startPos);
      })
      .catch((err: unknown) => {
        if (!mounted) return;
        setInitError(formatErr(err, '初始化读取应用状态失败'));
      });
    return () => {
      mounted = false;
    };
  }, [requestFocus]);

  // Apply accent & color mode to <html>
  useEffect(() => {
    if (!app) return;
    const html = document.documentElement;
    html.setAttribute('data-accent', app.uiPrefs.accent);
    html.setAttribute('data-mode', app.uiPrefs.colorMode);
  }, [app?.uiPrefs.accent, app?.uiPrefs.colorMode]);

  // Live tick polling
  useEffect(() => {
    let timer: number | undefined;
    let cancelled = false;
    let inflight = false;

    const poll = async () => {
      if (cancelled || inflight) return;
      inflight = true;
      try {
        const tick = await api.get_tick_state();
        if (!cancelled) {
          setApp((prev) => (prev ? { ...prev, tick } : prev));
        }
      } catch {
        // Ignore transient poll error
      } finally {
        inflight = false;
      }
    };

    const intervalMs = app?.tick.running ? 160 : 380;
    timer = window.setInterval(() => void poll(), intervalMs);
    return () => {
      cancelled = true;
      if (timer !== undefined) window.clearInterval(timer);
    };
  }, [app?.tick.running]);

  const applyRoute = useCallback((route: RouteState) => {
    setApp((prev) => (prev ? { ...prev, route } : prev));
  }, []);

  const applyTick = useCallback((tick: TickState) => {
    setApp((prev) => (prev ? { ...prev, tick } : prev));
  }, []);

  const updateUiPrefs = useCallback(
    (next: UiPrefs) => {
      setApp((prev) => (prev ? { ...prev, uiPrefs: next } : prev));
      void api
        .save_ui_prefs({ prefs: next })
        .then((saved) => {
          setApp((prev) => (prev ? { ...prev, uiPrefs: saved } : prev));
        })
        .catch((err: unknown) => {
          showToast('warn', formatErr(err, '保存界面偏好失败'));
        });
    },
    [showToast]
  );

  const handleToggleHideCursorOnTip = useCallback((next: boolean) => {
    setHideCursorOnTip(next);
    try {
      window.localStorage.setItem('sotto.hideCursorOnTip', next ? '1' : '0');
    } catch {
      // Ignore storage error
    }
  }, []);

  const handleCloseGuide = useCallback(() => {
    setGuideOpen(false);
    try {
      window.localStorage.setItem('sotto.guideSeen.v122', '1');
    } catch {
      // Ignore storage error
    }
  }, []);

  const handleEmergencyStop = useCallback(() => {
    void api
      .emergency_stop()
      .then((tick) => {
        applyTick(tick);
        if (tick.distanceKm * 1000 > 5 || tick.hasCheckpoint) {
          showToast(
            'info',
            '已紧急停表并锁死当前断点！现在可直接拖动地图控制点改线，点「继续沿路巡航」将原地平滑归队。'
          );
        } else {
          showToast('info', '已紧急停表');
        }
      })
      .catch((err: unknown) => {
        showToast('warn', formatErr(err, '紧急停表失败'));
      });
  }, [applyTick, showToast]);

  const handleUndo = useCallback(() => {
    void api
      .route_undo()
      .then(applyRoute)
      .catch((err: unknown) => {
        showToast('warn', formatErr(err, '撤销路线操作失败'));
      });
  }, [applyRoute, showToast]);

  const handleRedo = useCallback(() => {
    void api
      .route_redo()
      .then(applyRoute)
      .catch((err: unknown) => {
        showToast('warn', formatErr(err, '重做路线操作失败'));
      });
  }, [applyRoute, showToast]);

  const handleJoystickMove = useCallback(
    (bearingDeg: number, strength: number) => {
      void api.set_joystick({ bearingDeg, strength }).catch((err: unknown) => {
        showToast('warn', formatErr(err, '摇杆方向控制失败'));
      });
    },
    [showToast]
  );

  const handleJoystickStop = useCallback(() => {
    void api.stop_joystick().catch((err: unknown) => {
      showToast('warn', formatErr(err, '停止摇杆失败'));
    });
  }, [showToast]);

  // Global keyboard shortcuts (Ctrl+1/2/3, Ctrl+Z/Y, Space emergency stop, WASD in run mode)
  useEffect(() => {
    const computeWasdBearing = (): number | null => {
      const keys = wasdSetRef.current;
      let north = 0;
      let east = 0;
      if (keys.has('w') || keys.has('arrowup')) north += 1;
      if (keys.has('s') || keys.has('arrowdown')) north -= 1;
      if (keys.has('d') || keys.has('arrowright')) east += 1;
      if (keys.has('a') || keys.has('arrowleft')) east -= 1;
      if (north === 0 && east === 0) return null;
      return ((Math.atan2(east, north) * 180) / Math.PI + 360) % 360;
    };

    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'F1') {
        e.preventDefault();
        setGuideOpen((v) => !v);
        return;
      }
      if (e.key === 'Escape' && guideOpen) {
        e.preventDefault();
        handleCloseGuide();
        return;
      }
      if (e.ctrlKey && e.key === '1') {
        e.preventDefault();
        setActiveTab('plan');
        return;
      }
      if (e.ctrlKey && e.key === '2') {
        e.preventDefault();
        setActiveTab('run');
        return;
      }
      if (e.ctrlKey && e.key === '3') {
        e.preventDefault();
        setActiveTab('system');
        return;
      }

      if (isEditableTarget(e.target)) return;

      if (e.code === 'Space') {
        e.preventDefault();
        handleEmergencyStop();
        return;
      }

      if (e.ctrlKey && e.key.toLowerCase() === 'z' && !e.shiftKey) {
        e.preventDefault();
        handleUndo();
        return;
      }
      if ((e.ctrlKey && e.key.toLowerCase() === 'y') || (e.ctrlKey && e.shiftKey && e.key.toLowerCase() === 'z')) {
        e.preventDefault();
        handleRedo();
        return;
      }

      if (activeTab === 'run') {
        const lower = e.key.toLowerCase();
        if (['w', 'a', 's', 'd', 'arrowup', 'arrowdown', 'arrowleft', 'arrowright'].includes(lower)) {
          e.preventDefault();
          wasdSetRef.current.add(lower);
          const b = computeWasdBearing();
          if (b !== null) handleJoystickMove(b, 1);
        }
      }
    };

    const onKeyUp = (e: KeyboardEvent) => {
      const lower = e.key.toLowerCase();
      if (!wasdSetRef.current.has(lower)) return;
      wasdSetRef.current.delete(lower);
      const b = computeWasdBearing();
      if (b !== null) {
        handleJoystickMove(b, 1);
      } else {
        handleJoystickStop();
      }
    };

    window.addEventListener('keydown', onKeyDown);
    window.addEventListener('keyup', onKeyUp);
    return () => {
      window.removeEventListener('keydown', onKeyDown);
      window.removeEventListener('keyup', onKeyUp);
    };
  }, [
    activeTab,
    guideOpen,
    handleCloseGuide,
    handleEmergencyStop,
    handleJoystickMove,
    handleJoystickStop,
    handleRedo,
    handleUndo,
  ]);

  const commitStartPosition = useCallback(
    (pt: LatLon, moveCurrent = true) => {
      void api
        .set_start_position({ lat: pt.lat, lon: pt.lon, moveCurrent })
        .then((nextState) => {
          setApp(nextState);
          setStartConfirmed(true);
          requestFocus(moveCurrent ? nextState.tick.currentPos : nextState.startPos);
          const coordText = `(${nextState.startPos.lat.toFixed(5)}, ${nextState.startPos.lon.toFixed(5)})`;
          if (moveCurrent && nextState.tick.mumu.connected) {
            showToast('success', `已设置起点并同步传送至模拟器 ${coordText}`);
          } else {
            showToast('info', `已在地图更新起跑点 ${coordText}`);
          }
        })
        .catch((err: unknown) => {
          showToast('warn', formatErr(err, '设置起点/传送失败'));
        });
    },
    [requestFocus, showToast]
  );

  const handleConfirmStartHere = useCallback(() => {
    if (!app) return;
    commitStartPosition(app.startPos, true);
  }, [app, commitStartPosition]);

  const handleReadMumuGps = useCallback(() => {
    void api
      .read_mumu_gps()
      .then(async (pt) => {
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
      })
      .catch((err: unknown) => {
        showToast('warn', formatErr(err, '未能从模拟器读取定位，请确认 MuMu12 已启动'));
      });
  }, [requestFocus, showToast]);

  const handleLocateUserGps = useCallback(() => {
    if (locatingGps) return;
    setLocatingGps(true);
    void api
      .locate_user_gps()
      .then((res) => {
        setApp(res.state);
        requestFocus({ lat: res.location.lat, lon: res.location.lon });
        const acc = res.location.accuracyM
          ? ` (±${Math.round(res.location.accuracyM)}m)`
          : '';
        showToast(
          'success',
          `已通过「${res.location.label}」定位至 ${res.location.lat.toFixed(5)}, ${res.location.lon.toFixed(5)}${acc}`
        );
      })
      .catch((err: unknown) => {
        const msg =
          typeof err === 'string'
            ? err
            : err instanceof Error
              ? err.message
              : '自动定位失败，请在地图点选或搜索位置';
        showToast('warn', msg);
      })
      .finally(() => {
        setLocatingGps(false);
      });
  }, [locatingGps, requestFocus, showToast]);

  const hasResumableProgress =
    app !== null &&
    (app.tick.hasCheckpoint ||
      app.tick.distanceKm * 1000 > 5 ||
      Boolean(app.tick.rejoinGuide?.active));

  if (!app) {
    return (
      <div className="app-root" style={{ alignItems: 'center', justifyContent: 'center' }}>
        <div style={{ color: initError ? 'var(--danger)' : 'var(--text-secondary)', fontSize: '0.85rem' }}>
          {initError ? `初始化失败：${initError}` : '正在初始化 步道乐跑 · Sotto 工作台...'}
        </div>
      </div>
    );
  }

  return (
    <div className="app-root">
      <TitleBar
        campusName={app.campus.shortName || app.campus.campusName}
        activeTab={activeTab}
        mumu={app.tick.mumu}
        simMode={app.tick.simMode}
        accent={app.uiPrefs.accent}
        colorMode={app.uiPrefs.colorMode}
        reconnecting={reconnecting}
        onToggleSimMode={() => {
          void api
            .toggle_sim_mode({ enabled: !app.tick.simMode })
            .then((tick) => {
              applyTick(tick);
              showToast('info', tick.simMode ? '已开启离线仿真演练模式' : '已退出离线仿真模式');
            })
            .catch((err: unknown) => {
              showToast('warn', formatErr(err, '切换仿真模式失败'));
            });
        }}
        onChangeAccent={(accent: AccentId) => updateUiPrefs({ ...app.uiPrefs, accent })}
        onToggleColorMode={() =>
          updateUiPrefs({
            ...app.uiPrefs,
            colorMode: app.uiPrefs.colorMode === 'dark' ? 'light' : 'dark',
          })
        }
        onReconnect={() => {
          if (reconnecting) return;
          setReconnecting(true);
          void api
            .reconnect_mumu()
            .then((tick) => {
              applyTick(tick);
              if (tick.mumu.connected) {
                showToast(
                  'success',
                  tick.mumu.message || `已连接 MuMu12 (Android ${tick.mumu.androidVersion || '12'})`
                );
              } else {
                showToast('warn', '未检测到运行中的 MuMu12 实例，请确认模拟器已开机');
              }
            })
            .catch((err: unknown) => {
              showToast('warn', formatErr(err, '重连 MuMu12 失败'));
            })
            .finally(() => setReconnecting(false));
        }}
        onOpenGuide={() => setGuideOpen(true)}
      />

      <main className="app-body">
        <LeftRail
          activeTab={activeTab}
          campus={app.campus}
          favorites={app.favorites}
          presets={app.presets}
          route={app.route}
          currentPos={app.tick.currentPos}
          amapKey={app.uiPrefs.amapKey}
          locatingGps={locatingGps}
          pickSpotMode={pickSpotMode}
          pickedSpotPos={pickedSpotPos}
          onChangeTab={setActiveTab}
          onFocusPoint={(pt, _label, zoom) => requestFocus(pt, zoom)}
          onSetStartHere={(pt, moveCurrent) => commitStartPosition(pt, moveCurrent)}
          onLocateUserGps={handleLocateUserGps}
          onReadMumuGps={handleReadMumuGps}
          onTogglePickSpotMode={setPickSpotMode}
          onAddFavorite={(name, pt) => {
            void api
              .add_favorite({ name, lat: pt.lat, lon: pt.lon })
              .then((favorites) => {
                setApp((prev) => (prev ? { ...prev, favorites } : prev));
                showToast('success', `已添加自定义地点「${name}」`);
              })
              .catch((err: unknown) => {
                showToast('warn', formatErr(err, '添加自定义地点失败'));
              });
          }}
          onUpdateFavorite={(id, name, pt) => {
            void api
              .update_favorite({ id, name, lat: pt.lat, lon: pt.lon })
              .then((favorites) => {
                setApp((prev) => (prev ? { ...prev, favorites } : prev));
                showToast('success', `已更新自定义地点「${name}」`);
              })
              .catch((err: unknown) => {
                showToast('warn', formatErr(err, '更新自定义地点失败'));
              });
          }}
          onRemoveFavorite={(id) => {
            void api
              .remove_favorite({ id })
              .then((favorites) => {
                setApp((prev) => (prev ? { ...prev, favorites } : prev));
                showToast('info', '已删除自定义地点');
              })
              .catch((err: unknown) => {
                showToast('warn', formatErr(err, '删除自定义地点失败'));
              });
          }}
          onRemoveLandmark={(id) => {
            void api
              .remove_campus_landmark({ id })
              .then((nextState) => {
                setApp(nextState);
                showToast('info', '已移除该校区地标');
              })
              .catch((err: unknown) => {
                showToast('warn', formatErr(err, '移除校区地标失败'));
              });
          }}
          onSavePreset={(name) => {
            void api
              .route_save_preset({ name })
              .then((presets) => {
                setApp((prev) => (prev ? { ...prev, presets } : prev));
                showToast('success', `已保存预设路线「${name}」`);
              })
              .catch((err: unknown) => {
                showToast('warn', formatErr(err, '保存预设路线失败'));
              });
          }}
          onLoadPreset={(path) => {
            void api
              .route_load_preset({ path })
              .then((r) => {
                applyRoute(r);
                setStartConfirmed(true);
                if (r.waypoints[0]) requestFocus(r.waypoints[0]);
                showToast('success', `已载入预设路线（${r.waypoints.length} 个控制点）`);
              })
              .catch((err: unknown) => {
                showToast('warn', formatErr(err, '载入预设路线失败'));
              });
          }}
          onDeletePreset={(path) => {
            void api
              .route_delete_preset({ path })
              .then((presets) => {
                setApp((prev) => (prev ? { ...prev, presets } : prev));
                showToast('info', '已删除预设路线');
              })
              .catch((err: unknown) => {
                showToast('warn', formatErr(err, '删除预设路线失败'));
              });
          }}
          onToggleSegSnap={(segIdx) => {
            void api
              .route_toggle_segment_snap({ segIdx })
              .then(applyRoute)
              .catch((err: unknown) => {
                showToast('warn', formatErr(err, '切换路段吸附模式失败'));
              });
          }}
          onRemoveWaypoint={(index) => {
            void api
              .route_remove_point({ index })
              .then(applyRoute)
              .catch((err: unknown) => {
                showToast('warn', formatErr(err, '删除控制点失败'));
              });
          }}
          onUndo={handleUndo}
          onRedo={handleRedo}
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
          hasResumableProgress={hasResumableProgress}
          mapLayer={app.uiPrefs.mapLayer}
          showRoads={app.uiPrefs.showRoads}
          followRunner={app.uiPrefs.followRunner}
          tileStats={app.tick.tileStats}
          roadSummary={app.roadSummary}
          focusRequest={focusRequest}
          locatingGps={locatingGps}
          pickSpotMode={pickSpotMode}
          onLocateUserGps={handleLocateUserGps}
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
          onChangeLayer={(mapLayer: MapLayerId) => updateUiPrefs({ ...app.uiPrefs, mapLayer })}
          onToggleShowRoads={(showRoads) => updateUiPrefs({ ...app.uiPrefs, showRoads })}
          onRefreshRoads={(bbox) => {
            void api
              .refresh_viewport_roads(bbox)
              .then((nextState) => {
                setApp(nextState);
                showToast('success', `已刷新视野路网（${nextState.roadSummary.label}）`);
              })
              .catch((err: unknown) => {
                showToast('warn', formatErr(err, '刷新视野路网失败'));
              });
          }}
          onRetryTiles={() => {
            void api
              .retry_failed_tiles()
              .then((count) => {
                showToast('info', count > 0 ? `已触发重试 ${count} 张失败瓦片` : '当前无失败瓦片需要重试');
              })
              .catch((err: unknown) => {
                showToast('warn', formatErr(err, '重试地图瓦片失败'));
              });
          }}
          onConfirmStartHere={handleConfirmStartHere}
          onPickStartPos={(pt) => commitStartPosition(pt, true)}
          onAddPoint={(pt) => {
            setStartConfirmed(true);
            void api
              .route_add_point({ lat: pt.lat, lon: pt.lon })
              .then(applyRoute)
              .catch((err: unknown) => {
                showToast('warn', formatErr(err, '添加控制点失败'));
              });
          }}
          onInsertPoint={(index, pt) => {
            void api
              .route_insert_point({ index, lat: pt.lat, lon: pt.lon })
              .then(applyRoute)
              .catch((err: unknown) => {
                showToast('warn', formatErr(err, '插入控制点失败'));
              });
          }}
          onMovePoint={(index, pt, recordUndo) => {
            void api
              .route_move_point({ index, lat: pt.lat, lon: pt.lon, recordUndo })
              .then(applyRoute)
              .catch((err: unknown) => {
                showToast('warn', formatErr(err, '移动控制点失败'));
              });
          }}
          onRemovePoint={(index) => {
            void api
              .route_remove_point({ index })
              .then(applyRoute)
              .catch((err: unknown) => {
                showToast('warn', formatErr(err, '删除控制点失败'));
              });
          }}
          onJoystickMove={handleJoystickMove}
          onJoystickRelease={handleJoystickStop}
        />

        <RightRail
          activeTab={activeTab}
          app={app}
          followRunner={app.uiPrefs.followRunner}
          hideCursorOnTip={hideCursorOnTip}
          preflight={preflight}
          busyAction={busyAction}
          onToggleHideCursorOnTip={handleToggleHideCursorOnTip}
          onOpenGuide={() => setGuideOpen(true)}
          onEmergencyStop={handleEmergencyStop}
          onUpdateRouteOptions={(opts) => {
            void api
              .route_set_options(opts)
              .then(applyRoute)
              .catch((err: unknown) => {
                showToast('warn', formatErr(err, '更新路线参数失败'));
              });
          }}
          onSnapOnline={() => {
            void api
              .route_snap_online()
              .then((r) => {
                applyRoute(r);
                showToast('success', `已完成在线贴路重算（${r.snapSource}）`);
              })
              .catch((err: unknown) => {
                showToast('warn', formatErr(err, '在线吸附失败'));
              });
          }}
          onLoadStadium6={() => {
            void api
              .route_load_stadium6()
              .then((r) => {
                applyRoute(r);
                setStartConfirmed(true);
                if (r.waypoints[0]) requestFocus(r.waypoints[0]);
                showToast('success', '已生成 6 点标准操场跑道');
              })
              .catch((err: unknown) => {
                showToast('warn', formatErr(err, '加载6点操场失败'));
              });
          }}
          onClearRoute={() => {
            void api
              .route_clear()
              .then((r) => {
                applyRoute(r);
                showToast('info', '已清空全部控制点');
              })
              .catch((err: unknown) => {
                showToast('warn', formatErr(err, '清空控制点失败'));
              });
          }}
          onImportRoute={() => {
            void api
              .route_import_dialog()
              .then((r) => {
                if (r) {
                  applyRoute(r);
                  setStartConfirmed(true);
                  if (r.waypoints[0]) requestFocus(r.waypoints[0]);
                  showToast('success', `已导入轨迹（${r.waypoints.length} 个控制点）`);
                }
              })
              .catch((err: unknown) => {
                showToast('warn', formatErr(err, '导入轨迹失败'));
              });
          }}
          onExportRoute={() => {
            void api
              .route_export_dialog()
              .then((savedPath) => {
                if (savedPath) {
                  showToast('success', `已导出轨迹至 ${savedPath}`);
                }
              })
              .catch((err: unknown) => {
                showToast('warn', formatErr(err, '导出轨迹失败'));
              });
          }}
          onStartCruise={(restart) => {
            if (app.route.waypoints.length < 2) {
              setContextPrompt({ kind: 'empty-route' });
              return;
            }
            if (!app.tick.simMode && !app.tick.mumu.connected) {
              setContextPrompt({ kind: 'offline-cruise', restart });
              return;
            }
            void api
              .start_route_cruise({ restart })
              .then((tick) => {
                applyTick(tick);
                showToast(
                  'success',
                  restart
                    ? '已重置进度并从起点开始沿路巡航'
                    : tick.rejoinGuide?.active
                      ? '已开启平滑归队并恢复沿路巡航'
                      : '已启动沿路自动巡航'
                );
              })
              .catch((err: unknown) => {
                showToast('warn', formatErr(err, '启动沿路巡航失败'));
              });
          }}
          onClearCheckpoint={() => {
            void api
              .clear_run_checkpoint()
              .then((tick) => {
                applyTick(tick);
                showToast('info', '已清除历史断点存档');
              })
              .catch((err: unknown) => {
                showToast('warn', formatErr(err, '清除断点失败'));
              });
          }}
          onTeleportToStart={() => {
            void api
              .teleport_to_start()
              .then((tick) => {
                applyTick(tick);
                requestFocus(tick.currentPos);
                if (tick.mumu.connected) {
                  showToast('success', '已将模拟器定位传送回起跑点');
                } else if (tick.simMode) {
                  showToast('info', '仿真演练：已将虚拟跑者传送回起跑点');
                } else {
                  showToast('info', '当前未连接 MuMu12，已在本地地图重置定位至起跑点');
                }
              })
              .catch((err: unknown) => {
                showToast('warn', formatErr(err, '传送至起跑点失败'));
              });
          }}
          onClearTrail={() => {
            void api
              .clear_trail()
              .then((tick) => {
                applyTick(tick);
                showToast('info', '已清除绿色轨迹痕迹');
              })
              .catch((err: unknown) => {
                showToast('warn', formatErr(err, '清除轨迹痕迹失败'));
              });
          }}
          onUpdatePaceConfig={(cfg: PaceConfig) => {
            setApp((prev) => (prev ? { ...prev, paceConfig: cfg } : prev));
            void api
              .update_pace_config({ cfg })
              .then((saved) => {
                setApp((prev) => (prev ? { ...prev, paceConfig: saved } : prev));
              })
              .catch((err: unknown) => {
                showToast('warn', formatErr(err, '更新配速配置失败'));
              });
          }}
          onSetSpeedOverride={(speedMs) => {
            void api
              .set_speed_override({ speedMs })
              .then((tick) => {
                applyTick(tick);
                showToast('info', `已手动接管速度：${speedMs.toFixed(2)} m/s (${tick.paceStr}/km)`);
              })
              .catch((err: unknown) => {
                showToast('warn', formatErr(err, '设置手动速度失败'));
              });
          }}
          onSetMotionFlags={(naturalSway, holdJoystick) => {
            setApp((prev) => (prev ? { ...prev, naturalSway, holdJoystick } : prev));
            void api.set_motion_flags({ naturalSway, holdJoystick }).catch((err: unknown) => {
              showToast('warn', formatErr(err, '更新运动参数失败'));
            });
          }}
          onToggleFollowRunner={(followRunner) =>
            updateUiPrefs({ ...app.uiPrefs, followRunner })
          }
          onDpadDirection={(bearingDeg) => handleJoystickMove(bearingDeg, 1)}
          onDpadStop={handleJoystickStop}
          onSetSimSpeed={(multiplier) => {
            void api
              .set_sim_speed({ multiplier })
              .then(applyTick)
              .catch((err: unknown) => {
                showToast('warn', formatErr(err, '设置仿真倍速失败'));
              });
          }}
          onSimFaceVerify={() => {
            void api
              .sim_trigger_face_verify()
              .then(applyTick)
              .catch((err: unknown) => {
                showToast('warn', formatErr(err, '触发模拟人脸验证失败'));
              });
          }}
          onSimAppPause={() => {
            void api
              .sim_trigger_app_pause()
              .then(applyTick)
              .catch((err: unknown) => {
                showToast('warn', formatErr(err, '触发模拟暂停失败'));
              });
          }}
          onSimClearAlert={() => {
            void api
              .sim_clear_alert()
              .then((tick) => {
                applyTick(tick);
                showToast('success', '已解除仿真告警，可继续巡航');
              })
              .catch((err: unknown) => {
                showToast('warn', formatErr(err, '清除仿真告警失败'));
              });
          }}
          onSimReset={() => {
            void api
              .sim_reset()
              .then((tick) => {
                applyTick(tick);
                showToast('info', '已重置仿真演练状态');
              })
              .catch((err: unknown) => {
                showToast('warn', formatErr(err, '重置仿真演练失败'));
              });
          }}
          onImportCampus={() => {
            void api
              .import_campus_dialog()
              .then((nextState) => {
                if (nextState) {
                  setApp(nextState);
                  const hasResume =
                    nextState.tick.hasCheckpoint ||
                    nextState.tick.distanceKm * 1000 > 5 ||
                    Boolean(nextState.tick.rejoinGuide?.active);
                  setStartConfirmed(nextState.route.waypoints.length > 0 || hasResume);
                  requestFocus(hasResume ? nextState.tick.currentPos : nextState.startPos);
                  showToast('success', `已导入校区配置「${nextState.campus.campusName}」`);
                }
              })
              .catch((err: unknown) => {
                showToast('warn', formatErr(err, '导入校区文件失败'));
              });
          }}
          onExportCampus={() => {
            void api
              .export_campus_dialog()
              .then((savedPath) => {
                if (savedPath) {
                  showToast('success', `已导出校区配置至 ${savedPath}`);
                }
              })
              .catch((err: unknown) => {
                showToast('warn', formatErr(err, '导出校区文件失败'));
              });
          }}
          onRunPreflight={() => {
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
              .catch((err: unknown) => {
                showToast('warn', formatErr(err, '环境 7 项自检失败'));
              })
              .finally(() => setBusyAction(null));
          }}
          onProvisionMumu12={() => {
            setBusyAction('mumu12');
            setContextPrompt({ kind: 'provision', target: 'mumu12', status: 'running' });
            void api
              .provision_mumu12()
              .then((res) => {
                setContextPrompt((prev) =>
                  prev && prev.kind === 'provision' && prev.target === 'mumu12'
                    ? { ...prev, status: res.ok ? 'ok' : 'error', summary: res.detail }
                    : prev
                );
                showToast(res.ok ? 'success' : 'warn', res.detail);
                return api.get_tick_state().then(applyTick);
              })
              .catch((err: unknown) => {
                const msg = typeof err === 'string' ? err : '配置 MuMu12 异常';
                setContextPrompt((prev) =>
                  prev && prev.kind === 'provision' && prev.target === 'mumu12'
                    ? { ...prev, status: 'error', summary: msg }
                    : prev
                );
                showToast('warn', msg);
              })
              .finally(() => setBusyAction(null));
          }}
          onProvisionLepao431={() => {
            setBusyAction('lepao');
            setContextPrompt({ kind: 'provision', target: 'lepao', status: 'running' });
            void api
              .provision_lepao431()
              .then((res) => {
                setContextPrompt((prev) =>
                  prev && prev.kind === 'provision' && prev.target === 'lepao'
                    ? { ...prev, status: res.ok ? 'ok' : 'error', summary: res.detail }
                    : prev
                );
                showToast(res.ok ? 'success' : 'warn', res.detail);
                return api.get_tick_state().then(applyTick);
              })
              .catch((err: unknown) => {
                const msg = typeof err === 'string' ? err : '下载/安装步道乐跑 v4.3.1 异常';
                setContextPrompt((prev) =>
                  prev && prev.kind === 'provision' && prev.target === 'lepao'
                    ? { ...prev, status: 'error', summary: msg }
                    : prev
                );
                showToast('warn', msg);
              })
              .finally(() => setBusyAction(null));
          }}
          onApplyAntiUpdate={() => {
            setBusyAction('anti');
            void api
              .apply_anti_update()
              .then((res) => {
                showToast(res.ok ? 'success' : 'warn', res.detail);
              })
              .catch((err: unknown) => {
                showToast('warn', formatErr(err, '锁定防更新策略失败'));
              })
              .finally(() => setBusyAction(null));
          }}
          onSaveAmapKey={(amapKey) => {
            updateUiPrefs({ ...app.uiPrefs, amapKey });
            showToast('success', amapKey ? '已保存高德 Web Key' : '已清空高德 Web Key');
          }}
          onReadMumuGps={handleReadMumuGps}
          onClearTileCache={() => {
            void api
              .clear_tile_cache()
              .then(() => {
                showToast('info', '已清空地图瓦片缓存');
              })
              .catch((err: unknown) => {
                showToast('warn', formatErr(err, '清空瓦片缓存失败'));
              });
          }}
          onClearLogs={() => {
            void api
              .clear_logs()
              .then((tick) => {
                applyTick(tick);
                showToast('info', '已清空活动日志');
              })
              .catch((err: unknown) => {
                showToast('warn', formatErr(err, '清空日志失败'));
              });
          }}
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
            void api
              .toggle_sim_mode({ enabled: true })
              .then((tick) => {
                applyTick(tick);
                showToast('info', '已开启离线仿真演练模式：在地图上左键点选几个点，再点「开始沿路巡航」即可体验！');
              })
              .catch((err: unknown) => {
                showToast('warn', formatErr(err, '开启仿真模式失败'));
              });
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
        onLoadStadium6={() => {
          void api
            .route_load_stadium6()
            .then((r) => {
              applyRoute(r);
              setStartConfirmed(true);
              if (r.waypoints[0]) requestFocus(r.waypoints[0]);
              showToast('success', '已生成 6 点标准操场跑道，可拖动控制点贴合你的学校操场！');
            })
            .catch((err: unknown) => {
              showToast('warn', formatErr(err, '加载6点操场失败'));
            });
        }}
        onFocusPlanTab={() => setActiveTab('plan')}
        onStartSimCruise={(restart) => {
          void api
            .toggle_sim_mode({ enabled: true })
            .then(async () => {
              const tick = await api.start_route_cruise({ restart });
              applyTick(tick);
              showToast('success', '已开启离线仿真模式并启动沿路巡航！');
            })
            .catch((err: unknown) => {
              showToast('warn', formatErr(err, '开启仿真巡航失败'));
            });
        }}
        onForceOfflineCruise={(restart) => {
          void api
            .start_route_cruise({ restart })
            .then((tick) => {
              applyTick(tick);
              showToast('info', '已启动本地离线巡航（仅在软件地图预览）');
            })
            .catch((err: unknown) => {
              showToast('warn', formatErr(err, '启动离线巡航失败'));
            });
        }}
        onJumpToSystemTab={() => setActiveTab('system')}
      />

      <HoverTipOverlay hideCursorOnTip={hideCursorOnTip} />

      {toast && (
        <div
          className={`sotto-toast ${
            toast.level === 'success'
              ? 'is-success'
              : toast.level === 'warn'
                ? 'is-warn'
                : toast.level === 'danger'
                  ? 'is-danger'
                  : ''
          }`}
          role="status"
          onClick={() => setToast(null)}
          style={{ cursor: 'pointer' }}
        >
          <span>{toast.message}</span>
        </div>
      )}
    </div>
  );
}
