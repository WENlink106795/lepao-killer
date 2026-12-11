import { useEffect, useRef, useState } from 'react';
import {
  AlertTriangle,
  ArrowDown,
  ArrowDownLeft,
  ArrowDownRight,
  ArrowLeft,
  ArrowRight,
  ArrowUp,
  ArrowUpLeft,
  ArrowUpRight,
  CheckCircle2,
  ChevronDown,
  ChevronUp,
  Download,
  FlaskConical,
  OctagonAlert,
  Play,
  RotateCcw,
  ShieldCheck,
  Sparkles,
  Trash2,
  Upload,
  Wrench,
  XCircle,
} from 'lucide-react';
import { formatDuration, formatPaceFromMin, parsePaceInputMin } from '../api';
import { PaceSparkline } from './PaceSparkline';
import type {
  AppState,
  LoopType,
  NavTab,
  PaceConfig,
  PaceStyle,
  PreflightReport,
  RouteMode,
} from '../types';

interface RightRailProps {
  activeTab: NavTab;
  app: AppState;
  followRunner: boolean;
  hideCursorOnTip: boolean;
  preflight: PreflightReport | null;
  busyAction: string | null;
  onToggleHideCursorOnTip: (next: boolean) => void;
  onOpenGuide: () => void;
  onEmergencyStop: () => void;
  onUpdateRouteOptions: (opts: {
    mode: RouteMode;
    loopType: LoopType;
    snapRoad: boolean;
    antiStraight: boolean;
    targetKm: number;
  }) => void;
  onSnapOnline: () => void;
  onLoadStadium6: () => void;
  onClearRoute: () => void;
  onImportRoute: () => void;
  onExportRoute: () => void;
  onStartCruise: (restart: boolean) => void;
  onClearCheckpoint: () => void;
  onTeleportToStart: () => void;
  onClearTrail: () => void;
  onUpdatePaceConfig: (cfg: PaceConfig) => void;
  onSetSpeedOverride: (speedMs: number) => void;
  onSetMotionFlags: (naturalSway: boolean, holdJoystick: boolean) => void;
  onToggleFollowRunner: (follow: boolean) => void;
  onDpadDirection: (bearingDeg: number) => void;
  onDpadStop: () => void;
  onSetSimSpeed: (multiplier: number) => void;
  onSimFaceVerify: () => void;
  onSimAppPause: () => void;
  onSimClearAlert: () => void;
  onSimReset: () => void;
  onImportCampus: () => void;
  onExportCampus: () => void;
  onRunPreflight: () => void;
  onProvisionMumu12: () => void;
  onProvisionLepao431: () => void;
  onApplyAntiUpdate: () => void;
  onSaveAmapKey: (key: string) => void;
  onReadMumuGps: () => void;
  onClearTileCache: () => void;
  onClearLogs: () => void;
}

const PACE_STYLES: Array<{ id: PaceStyle; label: string }> = [
  { id: 'steady', label: '稳健' },
  { id: 'wave', label: '随性' },
  { id: 'fade', label: '渐慢' },
];

const QUICK_SPEED_PRESETS = [
  { label: "5'00\"", speedMs: 3.333 },
  { label: "5'30\"", speedMs: 3.03 },
  { label: "6'00\"", speedMs: 2.778 },
  { label: "6'30\"", speedMs: 2.564 },
];

export function RightRail({
  activeTab,
  app,
  followRunner,
  hideCursorOnTip,
  preflight,
  busyAction,
  onToggleHideCursorOnTip,
  onOpenGuide,
  onEmergencyStop,
  onUpdateRouteOptions,
  onSnapOnline,
  onLoadStadium6,
  onClearRoute,
  onImportRoute,
  onExportRoute,
  onStartCruise,
  onClearCheckpoint,
  onTeleportToStart,
  onClearTrail,
  onUpdatePaceConfig,
  onSetSpeedOverride,
  onSetMotionFlags,
  onToggleFollowRunner,
  onDpadDirection,
  onDpadStop,
  onSetSimSpeed,
  onSimFaceVerify,
  onSimAppPause,
  onSimClearAlert,
  onSimReset,
  onImportCampus,
  onExportCampus,
  onRunPreflight,
  onProvisionMumu12,
  onProvisionLepao431,
  onApplyAntiUpdate,
  onSaveAmapKey,
  onReadMumuGps,
  onClearTileCache,
  onClearLogs,
}: RightRailProps) {
  const { tick, route, paceConfig, campus } = app;
  const [confirmRestartOpen, setConfirmRestartOpen] = useState(false);
  const [logsOpen, setLogsOpen] = useState(true);
  const [minPaceInput, setMinPaceInput] = useState(() => formatPaceFromMin(paceConfig.minPaceMin));
  const [maxPaceInput, setMaxPaceInput] = useState(() => formatPaceFromMin(paceConfig.maxPaceMin));
  const [amapKeyDraft, setAmapKeyDraft] = useState(app.uiPrefs.amapKey);
  const [speedDraft, setSpeedDraft] = useState<number>(() =>
    tick.speedMs > 0.5 ? Number(tick.speedMs.toFixed(2)) : 2.8
  );
  const draggingSpeedRef = useRef(false);
  const speedCommitTsRef = useRef(0);
  const dpadPressedRef = useRef(false);

  useEffect(() => {
    if (draggingSpeedRef.current) return;
    if (Date.now() - speedCommitTsRef.current < 600) return;
    if (tick.running && tick.speedMs > 0.5) {
      setSpeedDraft(Number(tick.speedMs.toFixed(2)));
    }
  }, [tick.running, tick.speedMs]);

  const applySpeedOverride = (val: number) => {
    const clamped = Math.max(1.58, Math.min(4.76, val));
    draggingSpeedRef.current = false;
    speedCommitTsRef.current = Date.now();
    setSpeedDraft(clamped);
    onSetSpeedOverride(clamped);
  };

  const handleSliderCommit = (val: number) => {
    if (!draggingSpeedRef.current) return;
    applySpeedOverride(val);
  };

  const handleDpadPress = (bearingDeg: number) => {
    dpadPressedRef.current = true;
    onDpadDirection(bearingDeg);
  };

  const handleDpadRelease = () => {
    if (!dpadPressedRef.current) return;
    dpadPressedRef.current = false;
    onDpadStop();
  };

  useEffect(() => {
    setMinPaceInput(formatPaceFromMin(paceConfig.minPaceMin));
    setMaxPaceInput(formatPaceFromMin(paceConfig.maxPaceMin));
  }, [paceConfig.minPaceMin, paceConfig.maxPaceMin]);

  useEffect(() => {
    setAmapKeyDraft(app.uiPrefs.amapKey);
  }, [app.uiPrefs.amapKey]);

  const paceColorClass =
    tick.paceSPerKm <= 0 || !tick.running
      ? ''
      : tick.paceSPerKm < 210 || tick.paceSPerKm > 630
        ? 'is-danger'
        : tick.paceSPerKm < 240 || tick.paceSPerKm > 570
          ? 'is-warn'
          : 'is-success';

  const guardPillClass =
    tick.guardState === 'danger'
      ? 'is-warn'
      : tick.guardState === 'warn'
        ? 'is-warn'
        : tick.guardState === 'safe'
          ? 'is-success'
          : '';

  const hasResumableProgress =
    tick.hasCheckpoint || tick.distanceKm * 1000 > 5 || tick.rejoinGuide?.active;

  const handlePrimaryCruise = () => {
    onStartCruise(false);
  };

  const handleRestartClick = () => {
    if (tick.distanceKm * 1000 > 5 || tick.hasCheckpoint) {
      setConfirmRestartOpen(true);
    } else {
      onStartCruise(true);
    }
  };

  const commitPaceInputs = (minRaw: string, maxRaw: string) => {
    const parsedMin = parsePaceInputMin(minRaw) ?? paceConfig.minPaceMin;
    const parsedMax = parsePaceInputMin(maxRaw) ?? paceConfig.maxPaceMin;
    const low = Math.max(3.5, Math.min(10.5, parsedMin, parsedMax));
    const high = Math.min(10.5, Math.max(3.5, parsedMin, parsedMax));
    setMinPaceInput(formatPaceFromMin(low));
    setMaxPaceInput(formatPaceFromMin(high));
    onUpdatePaceConfig({ ...paceConfig, minPaceMin: low, maxPaceMin: high });
  };

  return (
    <aside className="workspace-rail" aria-label="遥测与控制检查器">
      {/* Persistent Top Telemetry */}
      <section className="rail-card">
        <div className="rail-card-head">
          <span className="rail-card-title">实时遥测</span>
          <span
            className={`status-pill ${guardPillClass}`}
            style={{ height: 21, fontSize: '0.64rem' }}
            data-tip-title="Windows 原生离线 OCR 屏幕守卫"
            data-tip="后台自动监控模拟器画面：一旦识别到「人脸验证」或「暂停确认」遮罩，将在 0.2 秒内自动停表并锁死断点，防止异常移动。"
          >
            <ShieldCheck size={11} />
            {tick.guardLabel}
          </span>
        </div>

        <div className="kpi-grid-2x2">
          <div
            className="kpi-card"
            data-tip-title="累计有效里程"
            data-tip="本次巡航已跑过的真实测地线累计距离；按 Space 暂停或中途改线续跑时均完整保留，不会清零。"
          >
            <span className="kpi-label">已跑距离</span>
            <span className="kpi-value tabular-nums">{tick.distanceKm.toFixed(2)} km</span>
            <span className="kpi-sub">目标 {tick.targetKm.toFixed(1)} km</span>
          </div>
          <div
            className="kpi-card"
            data-tip-title="实时配速与双脚合步频"
            data-tip="绿色代表处于安全配速区；下方 spm 为实时步幅耦合双脚合步频（已按 MuMu12 硬件摇晃比自动折算脉冲）。"
          >
            <span className="kpi-label">当前配速</span>
            <span className={`kpi-value tabular-nums ${paceColorClass}`}>{tick.paceStr} /km</span>
            <span className="kpi-sub">
              {tick.speedMs > 0 ? `${tick.speedMs.toFixed(2)} m/s · ${Math.round(tick.cadenceSpm)} spm` : '待命'}
            </span>
          </div>
          <div
            className="kpi-card"
            data-tip-title="运动耗时与预计剩余时间"
            data-tip="根据当前实时动态配速自动估算距离达标还需运行的时间。"
          >
            <span className="kpi-label">用时 / ETA</span>
            <span className="kpi-value tabular-nums">{formatDuration(tick.elapsedS)}</span>
            <span className="kpi-sub">剩余 {formatDuration(tick.etaS)}</span>
          </div>
          <div
            className="kpi-card"
            data-tip-title="途径点打卡计数"
            data-tip="联机模式下由本地 WinRT OCR 自动识别模拟器画面已点亮的绿色打卡图标；仿真模式下模拟虚拟 CP 触发。"
          >
            <span className="kpi-label">打卡 CP</span>
            <span className="kpi-value tabular-nums">
              {tick.cpDone} / {tick.cpTotal}
            </span>
            <span className="kpi-sub">{tick.simMode ? '仿真虚拟打卡' : 'OCR 屏幕识别'}</span>
          </div>
        </div>

        <button
          type="button"
          className="btn btn-danger btn-lg btn-block"
          onClick={onEmergencyStop}
          data-tip-title="紧急停止并锁定断点"
          data-tip="立即停止虚拟定位推进与步频脉冲，并将当前进度原子持久化落盘；随后可改画路线并点「继续沿路巡航」原地续跑。"
          data-tip-kbd="Space"
        >
          <OctagonAlert size={15} />
          紧急停止 (Space)
        </button>
      </section>

      {/* TAB 1: PLAN INSPECTOR */}
      {activeTab === 'plan' && (
        <>
          <section className="rail-card">
            <div className="rail-card-head">
              <span className="rail-card-title">路线模式与参数</span>
              <span className="mono" style={{ fontSize: '0.65rem', color: 'var(--text-tertiary)' }}>
                {route.inspect.pointCount} 控制点
              </span>
            </div>

            <div className="segmented">
              <button
                type="button"
                className={`segmented-item ${route.mode === 'polyline' && route.loopType === 'closed' ? 'is-active' : ''}`}
                data-tip-title="折线闭合绕圈模式"
                data-tip="自动将最后一个控制点连回第 1 个点形成环形闭合回路，按目标里程循环绕圈直至达标。"
                onClick={() =>
                  onUpdateRouteOptions({
                    mode: 'polyline',
                    loopType: 'closed',
                    snapRoad: route.snapRoad,
                    antiStraight: route.antiStraight,
                    targetKm: route.targetKm,
                  })
                }
              >
                折线闭合
              </button>
              <button
                type="button"
                className={`segmented-item ${route.mode === 'polyline' && route.loopType === 'back_and_forth' ? 'is-active' : ''}`}
                data-tip-title="单路折返往返模式"
                data-tip="适合林荫直道或河边步道：从起点跑到终点后原路折返往复巡航，不强行首尾连成环。"
                onClick={() =>
                  onUpdateRouteOptions({
                    mode: 'polyline',
                    loopType: 'back_and_forth',
                    snapRoad: route.snapRoad,
                    antiStraight: route.antiStraight,
                    targetKm: route.targetKm,
                  })
                }
              >
                单路往返
              </button>
              <button
                type="button"
                className={`segmented-item ${route.mode === 'stadium' ? 'is-active' : ''}`}
                data-tip-title="标准 6 点田径操场模式"
                data-tip="利用 6 个跑道锚点拟合标准双半圆+直道椭圆跑道，每圈轻微随机换道避免轨迹完全重叠（可点下方「加载6点操场」快速生成）。"
                onClick={() =>
                  onUpdateRouteOptions({
                    mode: 'stadium',
                    loopType: 'closed',
                    snapRoad: route.snapRoad,
                    antiStraight: route.antiStraight,
                    targetKm: route.targetKm,
                  })
                }
              >
                6点操场
              </button>
            </div>

            <div
              className="toggle-row"
              data-tip-title="自动贴合校园道路"
              data-tip="开启后控制点连线会自动吸附到已加载的校园步行路网上，避免穿墙越楼；建议配合地图顶栏「刷新路网」使用。"
            >
              <div>
                <div className="toggle-label">自动吸附道路</div>
                <div className="toggle-desc">离线图谱 / 在线道路对齐</div>
              </div>
              <button
                type="button"
                role="switch"
                className="switch"
                aria-checked={route.snapRoad}
                onClick={() =>
                  onUpdateRouteOptions({
                    mode: route.mode,
                    loopType: route.loopType,
                    snapRoad: !route.snapRoad,
                    antiStraight: route.antiStraight,
                    targetKm: route.targetKm,
                  })
                }
              />
            </div>

            <div
              className="toggle-row"
              data-tip-title="拟人防直线微摆"
              data-tip="在长直道自动注入约 ±0.6m~1.2m 的平滑横向跑道摆动，模拟真人在道路上的自然横向偏移。"
            >
              <div>
                <div className="toggle-label">避免轨迹平直</div>
                <div className="toggle-desc">自动注入轻微步态微摆</div>
              </div>
              <button
                type="button"
                role="switch"
                className="switch"
                aria-checked={route.antiStraight}
                onClick={() =>
                  onUpdateRouteOptions({
                    mode: route.mode,
                    loopType: route.loopType,
                    snapRoad: route.snapRoad,
                    antiStraight: !route.antiStraight,
                    targetKm: route.targetKm,
                  })
                }
              />
            </div>

            <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 10 }}>
              <span style={{ fontSize: '0.73rem', fontWeight: 550 }}>目标里程 (km)</span>
              <input
                type="number"
                step="0.1"
                min="0.4"
                max="20"
                className="input mono tabular-nums"
                style={{ width: 88, textAlign: 'right' }}
                value={route.targetKm}
                onChange={(e) => {
                  const v = Math.max(0.4, Math.min(20, Number(e.target.value) || 3.0));
                  onUpdateRouteOptions({
                    mode: route.mode,
                    loopType: route.loopType,
                    snapRoad: route.snapRoad,
                    antiStraight: route.antiStraight,
                    targetKm: v,
                  });
                }}
              />
            </div>

            <div className="callout">
              <div style={{ flex: 1 }}>
                <div className="mono tabular-nums" style={{ color: 'var(--text-primary)', fontWeight: 600 }}>
                  单圈 {Math.round(route.inspect.lapDistanceM)} m · 约 {route.inspect.laps} 圈 · 预计{' '}
                  {formatDuration(route.inspect.estDurationS)}
                </div>
                <div style={{ fontSize: '0.66rem', color: 'var(--text-tertiary)', marginTop: 2 }}>
                  路网源：{route.snapSource}
                </div>
              </div>
            </div>

            {route.detourSegments.length > 0 && (
              <div className="callout is-warn">
                <AlertTriangle size={14} style={{ flexShrink: 0 }} />
                <span>
                  检测到 {route.detourSegments.length} 段吸附绕路较大（已用琥珀色虚线标出），可在左栏切换为「直线」。
                </span>
              </div>
            )}
          </section>

          {/* Breakpoint Resume & Cruise Launch Card */}
          <section className="rail-card">
            <div className="rail-card-head">
              <span className="rail-card-title">断点巡航控制</span>
              {hasResumableProgress && (
                <span className="status-pill is-accent" style={{ height: 20, fontSize: '0.62rem' }}>
                  可零瞬移续跑
                </span>
              )}
            </div>

            {tick.routeEditedSincePause && hasResumableProgress ? (
              <div className="callout is-success">
                <Sparkles size={14} style={{ flexShrink: 0 }} />
                <span>
                  轨迹已调整 · 将从当前位置接入新轨迹
                  {tick.rejoinGuide ? `（绿虚线引导 ${tick.rejoinGuide.distanceM.toFixed(1)} m）` : ''}
                </span>
              </div>
            ) : hasResumableProgress ? (
              <div className="callout is-accent">
                <CheckCircle2 size={14} style={{ flexShrink: 0 }} />
                <span>
                  已保存断点：已跑 {tick.distanceKm.toFixed(2)} km · 点击继续将原地平滑归队，绝不回起点。
                </span>
              </div>
            ) : null}

            <button
              type="button"
              className="btn btn-primary btn-lg btn-block"
              onClick={handlePrimaryCruise}
              data-tip-title={hasResumableProgress ? '零瞬移断点续跑' : '开始沿规划路线自动巡航'}
              data-tip={
                hasResumableProgress
                  ? '从当前实时停留坐标平滑步行/跑步接入最新轨迹，保留全部已跑里程与打卡记录，绝不瞬移回起点！'
                  : '按设定的拟人随机配速与耦合步频开始沿路线自动巡航（起跑前请确认已在模拟器 App 内点击开始跑步）。'
              }
            >
              <Play size={14} />
              {hasResumableProgress ? '继续沿路巡航' : '开始沿路巡航'}
            </button>

            <div style={{ display: 'grid', gridTemplateColumns: '1fr 1fr', gap: 6 }}>
              <button
                type="button"
                className="btn btn-secondary btn-sm"
                onClick={handleRestartClick}
                data-tip-title="清空当前里程从头开跑"
                data-tip="将虚拟坐标传回起跑点并重置本次里程（若已有进度会先弹窗二次确认，防止误点）。"
              >
                <RotateCcw size={12} />
                从起点重跑
              </button>
              <button
                type="button"
                className="btn btn-secondary btn-sm"
                disabled={!hasResumableProgress}
                onClick={onClearCheckpoint}
                data-tip-title="清除本地已存断点"
                data-tip="清除上次未跑完的历史断点存档，下次点击开始将作为全新一次跑步。"
              >
                <Trash2 size={12} />
                清除断点
              </button>
            </div>

            <div style={{ display: 'grid', gridTemplateColumns: '1fr 1fr', gap: 6, marginTop: 2 }}>
              <button
                type="button"
                className="btn btn-soft btn-xs"
                onClick={onSnapOnline}
                data-tip-title="在线步行路径精细贴路"
                data-tip="调用在线步行路网规划接口对当前控制点进行精细贴路重算。"
              >
                在线吸附
              </button>
              <button
                type="button"
                className="btn btn-soft btn-xs"
                onClick={onLoadStadium6}
                data-tip-title="一键生成 6 点标准操场跑道"
                data-tip="在当前起跑点或校区锚点处自动生成 6 个标准 400m 田径场控制点，拖动任意点即可贴合本校操场。"
              >
                加载6点操场
              </button>
              <button
                type="button"
                className="btn btn-secondary btn-xs"
                onClick={onTeleportToStart}
                data-tip-title="起跑前预传送到起点"
                data-tip="在尚未打开校园跑软件开跑前，先把模拟器 GPS 瞬移到规划好的起跑点（注意：App 已开跑计表中途切勿瞬移）。"
              >
                传送起点
              </button>
              <button
                type="button"
                className="btn btn-secondary btn-xs"
                onClick={onClearRoute}
                data-tip-title="清空画布上所有控制点"
                data-tip="移除当前绘制的全部控制点以便重新画线（误删可按 Ctrl+Z 撤销）。"
              >
                清空控制点
              </button>
              <button
                type="button"
                className="btn btn-secondary btn-xs"
                onClick={onImportRoute}
                data-tip-title="从本地导入 track.json 轨迹"
                data-tip="导入他人分享或之前备份的 JSON 路线文件（自动识别 WGS-84 / GCJ-02 坐标系）。"
              >
                <Upload size={11} />
                导入轨迹
              </button>
              <button
                type="button"
                className="btn btn-secondary btn-xs"
                onClick={onExportRoute}
                data-tip-title="导出当前路线为 track.json"
                data-tip="将当前控制点与贴路轨迹导出为标准 JSON 文件，便于备份或分享给同学。"
              >
                <Download size={11} />
                导出轨迹
              </button>
            </div>
          </section>
        </>
      )}

      {/* TAB 2: RUN INSPECTOR */}
      {activeTab === 'run' && (
        <>
          <section className="rail-card">
            <div className="rail-card-head">
              <span className="rail-card-title">多层拟人随机配速 (RANDOM PACE)</span>
              <button
                type="button"
                role="switch"
                className="switch"
                aria-checked={paceConfig.enabled}
                onClick={() => onUpdatePaceConfig({ ...paceConfig, enabled: !paceConfig.enabled })}
              />
            </div>

            <div style={{ display: 'grid', gridTemplateColumns: '1fr 1fr', gap: 6 }}>
              <div>
                <div style={{ fontSize: '0.65rem', color: 'var(--text-tertiary)', marginBottom: 3 }}>最快配速</div>
                <input
                  className="input mono tabular-nums"
                  value={minPaceInput}
                  onChange={(e) => setMinPaceInput(e.target.value)}
                  onBlur={() => commitPaceInputs(minPaceInput, maxPaceInput)}
                  onKeyDown={(e) => {
                    if (e.key === 'Enter') commitPaceInputs(minPaceInput, maxPaceInput);
                  }}
                />
              </div>
              <div>
                <div style={{ fontSize: '0.65rem', color: 'var(--text-tertiary)', marginBottom: 3 }}>最慢配速</div>
                <input
                  className="input mono tabular-nums"
                  value={maxPaceInput}
                  onChange={(e) => setMaxPaceInput(e.target.value)}
                  onBlur={() => commitPaceInputs(minPaceInput, maxPaceInput)}
                  onKeyDown={(e) => {
                    if (e.key === 'Enter') commitPaceInputs(minPaceInput, maxPaceInput);
                  }}
                />
              </div>
            </div>

            <div className="segmented">
              {PACE_STYLES.map((st) => (
                <button
                  key={st.id}
                  type="button"
                  className={`segmented-item ${paceConfig.style === st.id ? 'is-active' : ''}`}
                  onClick={() => onUpdatePaceConfig({ ...paceConfig, style: st.id })}
                  data-tip-title={`配速演化波形：${st.label}`}
                  data-tip={
                    st.id === 'steady'
                      ? '稳健模式：围绕基准配速做小幅呼吸起伏（±8~14秒/km），适合常规日常打卡。'
                      : st.id === 'wave'
                        ? '随性模式：带 200~400m 变速间歇感，模拟真人快慢交替的自然节奏。'
                        : '渐慢模式：前半程轻快、后半程随体能消耗自然渐慢，符合真人长跑体能衰减特征。'
                  }
                >
                  {st.label}
                </button>
              ))}
            </div>

            <label
              style={{ display: 'flex', alignItems: 'center', gap: 6, fontSize: '0.73rem', cursor: 'pointer' }}
              data-tip-title="弯道提前减速与出弯回升"
              data-tip="识别前方折角大于 28° 的路口或操场弯道，自动提前降低配速并在出弯后平滑加速恢复。"
            >
              <input
                type="checkbox"
                checked={paceConfig.cornerSlowdown}
                onChange={(e) =>
                  onUpdatePaceConfig({ ...paceConfig, cornerSlowdown: e.target.checked })
                }
              />
              急弯减速（&gt;28° 弯道提前降速再平滑提回）
            </label>

            <PaceSparkline
              history={tick.paceHistory}
              minPaceMin={paceConfig.minPaceMin}
              maxPaceMin={paceConfig.maxPaceMin}
              currentPaceS={tick.paceSPerKm}
              cadenceSpm={tick.cadenceSpm}
              phaseLabel={tick.pacePhase}
            />
          </section>

          <section className="rail-card">
            <div className="rail-card-head">
              <span className="rail-card-title">速度接管与 8 向摇杆</span>
              <span className="mono tabular-nums" style={{ fontSize: '0.68rem', color: 'var(--text-secondary)' }}>
                {speedDraft.toFixed(2)} m/s
              </span>
            </div>

            <input
              type="range"
              className="range"
              min={1.58}
              max={4.76}
              step={0.05}
              value={Math.max(1.58, Math.min(4.76, speedDraft))}
              onPointerDown={() => {
                draggingSpeedRef.current = true;
              }}
              onMouseDown={() => {
                draggingSpeedRef.current = true;
              }}
              onTouchStart={() => {
                draggingSpeedRef.current = true;
              }}
              onChange={(e) => {
                draggingSpeedRef.current = true;
                setSpeedDraft(Number(e.target.value));
              }}
              onPointerUp={(e) => handleSliderCommit(Number(e.currentTarget.value))}
              onMouseUp={(e) => handleSliderCommit(Number(e.currentTarget.value))}
              onTouchEnd={(e) => handleSliderCommit(Number(e.currentTarget.value))}
              onKeyUp={(e) => {
                if (
                  ['ArrowLeft', 'ArrowRight', 'ArrowUp', 'ArrowDown', 'Home', 'End', 'PageUp', 'PageDown'].includes(
                    e.key
                  )
                ) {
                  handleSliderCommit(Number(e.currentTarget.value));
                }
              }}
              data-tip-title="手动覆盖目标速度"
              data-tip={`拖动滑块临时接管当前跑步速度（1.58 ~ 4.76 m/s，对应 10'30" ~ 3'30"/km）；若想恢复自动随机配速，可在上方微调配速区间。`}
            />

            <div style={{ display: 'grid', gridTemplateColumns: 'repeat(4, 1fr)', gap: 4 }}>
              {QUICK_SPEED_PRESETS.map((p) => (
                <button
                  key={p.label}
                  type="button"
                  className="btn btn-secondary btn-xs mono"
                  onClick={() => applySpeedOverride(p.speedMs)}
                >
                  {p.label}
                </button>
              ))}
            </div>

            <div className="dpad-grid" style={{ marginTop: 4 }}>
              <button type="button" className="btn btn-secondary btn-sm" onMouseDown={() => handleDpadPress(315)} onMouseUp={handleDpadRelease} onMouseLeave={handleDpadRelease}>
                <ArrowUpLeft size={13} />
              </button>
              <button type="button" className="btn btn-secondary btn-sm" onMouseDown={() => handleDpadPress(0)} onMouseUp={handleDpadRelease} onMouseLeave={handleDpadRelease}>
                <ArrowUp size={13} />
              </button>
              <button type="button" className="btn btn-secondary btn-sm" onMouseDown={() => handleDpadPress(45)} onMouseUp={handleDpadRelease} onMouseLeave={handleDpadRelease}>
                <ArrowUpRight size={13} />
              </button>
              <button type="button" className="btn btn-secondary btn-sm" onMouseDown={() => handleDpadPress(270)} onMouseUp={handleDpadRelease} onMouseLeave={handleDpadRelease}>
                <ArrowLeft size={13} />
              </button>
              <button type="button" className="btn btn-soft btn-sm" onClick={onDpadStop}>
                停
              </button>
              <button type="button" className="btn btn-secondary btn-sm" onMouseDown={() => handleDpadPress(90)} onMouseUp={handleDpadRelease} onMouseLeave={handleDpadRelease}>
                <ArrowRight size={13} />
              </button>
              <button type="button" className="btn btn-secondary btn-sm" onMouseDown={() => handleDpadPress(225)} onMouseUp={handleDpadRelease} onMouseLeave={handleDpadRelease}>
                <ArrowDownLeft size={13} />
              </button>
              <button type="button" className="btn btn-secondary btn-sm" onMouseDown={() => handleDpadPress(180)} onMouseUp={handleDpadRelease} onMouseLeave={handleDpadRelease}>
                <ArrowDown size={13} />
              </button>
              <button type="button" className="btn btn-secondary btn-sm" onMouseDown={() => handleDpadPress(135)} onMouseUp={handleDpadRelease} onMouseLeave={handleDpadRelease}>
                <ArrowDownRight size={13} />
              </button>
            </div>

            <div style={{ display: 'flex', flexWrap: 'wrap', gap: 10, paddingTop: 2, fontSize: '0.71rem' }}>
              <label
                style={{ display: 'inline-flex', alignItems: 'center', gap: 4, cursor: 'pointer' }}
                data-tip-title="自然航向微抖"
                data-tip="在手动摇杆或巡航时叠加细微方向摆动，避免航向角呈绝对死板的机器直线。"
              >
                <input
                  type="checkbox"
                  checked={app.naturalSway}
                  onChange={(e) => onSetMotionFlags(e.target.checked, app.holdJoystick)}
                />
                航向微抖
              </label>
              <label
                style={{ display: 'inline-flex', alignItems: 'center', gap: 4, cursor: 'pointer' }}
                data-tip-title="摇杆松手保持推进"
                data-tip="勾选后松开鼠标摇杆仍保持最后方向匀速前进（点中间「停」或按 Space 停止）。"
              >
                <input
                  type="checkbox"
                  checked={app.holdJoystick}
                  onChange={(e) => onSetMotionFlags(app.naturalSway, e.target.checked)}
                />
                松手保持
              </label>
              <label
                style={{ display: 'inline-flex', alignItems: 'center', gap: 4, cursor: 'pointer' }}
                data-tip-title="地图视角自动跟随跑者"
                data-tip="运动进行中让地图视野跟随红点移动；当你在地图上主动拖拽找路时会自动暂停锁定，点工具栏「当前」即可恢复。"
              >
                <input
                  type="checkbox"
                  checked={followRunner}
                  onChange={(e) => onToggleFollowRunner(e.target.checked)}
                />
                视角跟随
              </label>
            </div>

            <div style={{ display: 'grid', gridTemplateColumns: '1fr 1fr', gap: 6 }}>
              <button type="button" className="btn btn-primary btn-sm" onClick={handlePrimaryCruise}>
                <Play size={12} />
                继续巡航
              </button>
              <button type="button" className="btn btn-secondary btn-sm" onClick={handleRestartClick}>
                <RotateCcw size={12} />
                从起点重跑
              </button>
            </div>
            <button type="button" className="btn btn-ghost btn-xs" onClick={onClearTrail}>
              清除绿色轨迹痕迹
            </button>
          </section>

          {/* Sim Mode Control Card */}
          {tick.simMode && (
            <section className="rail-card">
              <div className="rail-card-head">
                <span className="rail-card-title">
                  <FlaskConical size={13} />
                  仿真演练控制台
                </span>
                <span className="status-pill is-accent" style={{ height: 19, fontSize: '0.62rem' }}>
                  {tick.simSpeedMultiplier}x
                </span>
              </div>

              <div className="segmented">
                {[1, 5, 10].map((mult) => (
                  <button
                    key={mult}
                    type="button"
                    className={`segmented-item ${tick.simSpeedMultiplier === mult ? 'is-active' : ''}`}
                    onClick={() => onSetSimSpeed(mult)}
                  >
                    {mult}x 演练
                  </button>
                ))}
              </div>

              {tick.simAlert !== 'none' && (
                <div className="callout is-danger">
                  <AlertTriangle size={14} style={{ flexShrink: 0 }} />
                  <span>
                    当前拦截告警：{tick.simAlert === 'face_verify' ? '模拟人脸验证弹窗' : '模拟 App 暂停确认'}
                  </span>
                </div>
              )}

              <div style={{ display: 'grid', gridTemplateColumns: '1fr 1fr', gap: 6 }}>
                <button
                  type="button"
                  className="btn btn-secondary btn-xs"
                  onClick={onSimFaceVerify}
                  data-tip-title="演练人脸验证急停保护"
                  data-tip="模拟跑步途中 App 突然弹出人脸识别遮罩：检验引擎是否立即零延迟停表并保留断点。"
                >
                  模拟人脸验证
                </button>
                <button
                  type="button"
                  className="btn btn-secondary btn-xs"
                  onClick={onSimAppPause}
                  data-tip-title="演练 App 暂停拦截"
                  data-tip="模拟客户端被暂停计表时的自动挂起步频脉冲保护。"
                >
                  模拟暂停
                </button>
                <button
                  type="button"
                  className="btn btn-soft btn-xs"
                  onClick={onSimClearAlert}
                  data-tip-title="解除模拟告警并恢复"
                  data-tip="相当于在模拟器内完成了人脸验证，解除告警后点「继续沿路巡航」即可原地续跑。"
                >
                  清除告警
                </button>
                <button
                  type="button"
                  className="btn btn-secondary btn-xs"
                  onClick={onSimReset}
                  data-tip-title="重置仿真演练状态"
                  data-tip="清空本次仿真里程与虚拟打卡点，回到起跑初始状态。"
                >
                  重置演练
                </button>
              </div>
            </section>
          )}
        </>
      )}

      {/* TAB 3: SYSTEM INSPECTOR */}
      {activeTab === 'system' && (
        <>
          <section className="rail-card">
            <div className="rail-card-head">
              <span className="rail-card-title">校区侧载 (CAMPUS · Android 12)</span>
              <span className="status-pill is-success" style={{ height: 19, fontSize: '0.61rem' }}>
                {campus.campusId}
              </span>
            </div>
            <div style={{ fontSize: '0.73rem', fontWeight: 600 }}>{campus.campusName}</div>
            <div style={{ fontSize: '0.67rem', color: 'var(--text-tertiary)' }}>{campus.address}</div>
            <div style={{ display: 'grid', gridTemplateColumns: '1fr 1fr', gap: 6, marginTop: 2 }}>
              <button
                type="button"
                className="btn btn-secondary btn-sm"
                onClick={onImportCampus}
                data-tip-title="导入自定义校区档案 (.campus.json)"
                data-tip="载入学校专属配置文件（含默认起点、6点操场锚点、常用地标与离线路网）。"
              >
                <Upload size={12} />
                导入 .campus.json
              </button>
              <button
                type="button"
                className="btn btn-secondary btn-sm"
                onClick={onExportCampus}
                data-tip-title="导出当前校区配置"
                data-tip="把当前校区配置导出为标准 .campus.json 备份或分享。"
              >
                <Download size={12} />
                导出校区文件
              </button>
            </div>
          </section>

          <section className="rail-card">
            <div className="rail-card-head">
              <span className="rail-card-title">
                <Wrench size={13} />
                MuMu12 & 乐跑一键部署
              </span>
            </div>
            <div style={{ display: 'grid', gridTemplateColumns: '1fr 1fr', gap: 6 }}>
              <button
                type="button"
                className="btn btn-primary btn-sm"
                disabled={busyAction !== null}
                onClick={onRunPreflight}
                data-tip-title="MuMu12 环境 7 项安全体检"
                data-tip="一键核查 Android 12 版本、1080×1920 竖屏比例、乐跑 4.3.1 版本号、非 Root 状态、Mock Location 隐身与传感器状态。"
              >
                环境7项自检
              </button>
              <button
                type="button"
                className="btn btn-secondary btn-sm"
                disabled={busyAction !== null}
                onClick={onProvisionMumu12}
                data-tip-title="全自动下载静默安装 & 配置 MuMu12"
                data-tip="若电脑未装模拟器，自动联网拉取网易官方 64 位 Android 12 离线完整包并申请 Windows UAC 管理员权限静默安装；随后自动关闭 ROOT 并配置竖屏实例。"
              >
                {busyAction === 'mumu12' ? '下载部署中…' : '一键配 MuMu12'}
              </button>
              <button
                type="button"
                className="btn btn-soft btn-sm"
                disabled={busyAction !== null}
                onClick={onProvisionLepao431}
                data-tip-title="一键联网下载并安装步道乐跑 v4.3.1"
                data-tip="自动从国内直连高速镜像 / 系统代理下载官方 v4.3.1 (versionCode 231) 稳定版，强制校验 SHA-256 防篡改，自动降级/装入模拟器并锁定防更新（避免新版 4.3.3+ 闪退）。"
              >
                {busyAction === 'lepao' ? '下载安装中…' : '下载装乐跑 4.3.1'}
              </button>
              <button
                type="button"
                className="btn btn-secondary btn-sm"
                disabled={busyAction !== null}
                onClick={onApplyAntiUpdate}
                data-tip-title="锁定应用防自动更新策略"
                data-tip="通过 ADB 禁用客户端自升级安装权限 (REQUEST_INSTALL_PACKAGES=deny) 与模拟器商店自动更新，防止被静默升级到高风控版本。"
              >
                {busyAction === 'anti' ? '正在锁定…' : '锁定防更新'}
              </button>
            </div>

            {preflight && (
              <div style={{ display: 'flex', flexDirection: 'column', gap: 4, marginTop: 4 }}>
                {preflight.items.map((item) => (
                  <div key={item.id} className="list-row" style={{ alignItems: 'flex-start' }}>
                    {item.status === 'pass' ? (
                      <CheckCircle2 size={13} style={{ color: 'var(--success)', flexShrink: 0, marginTop: 2 }} />
                    ) : item.status === 'warn' ? (
                      <AlertTriangle size={13} style={{ color: 'var(--warning)', flexShrink: 0, marginTop: 2 }} />
                    ) : (
                      <XCircle size={13} style={{ color: 'var(--danger)', flexShrink: 0, marginTop: 2 }} />
                    )}
                    <div style={{ minWidth: 0 }}>
                      <div style={{ fontSize: '0.71rem', fontWeight: 600 }}>{item.label}</div>
                      <div style={{ fontSize: '0.64rem', color: 'var(--text-tertiary)' }}>{item.detail}</div>
                    </div>
                  </div>
                ))}
              </div>
            )}
          </section>

          <section className="rail-card">
            <div className="rail-card-head">
              <span className="rail-card-title">偏好与缓存</span>
              <button
                type="button"
                className="btn btn-ghost btn-xs"
                onClick={onOpenGuide}
                data-tip-title="打开完整图文操作提示弹窗"
                data-tip="查看新手四步指南、画布鼠标手势与常见问题解答。"
                data-tip-kbd="F1"
              >
                操作指南
              </button>
            </div>

            <div
              className="toggle-row"
              data-tip-title="悬浮注释浮现时隐藏指针"
              data-tip="开启后，当鼠标停留在按钮上浮现操作注释卡片时，会自动隐藏鼠标箭头避免遮挡提示文字；轻轻移动鼠标即刻恢复。"
            >
              <div>
                <div className="toggle-label">悬浮注释时隐藏指针</div>
                <div className="toggle-desc">防鼠标遮挡提示文字，微移即恢复</div>
              </div>
              <button
                type="button"
                role="switch"
                className="switch"
                aria-checked={hideCursorOnTip}
                onClick={() => onToggleHideCursorOnTip(!hideCursorOnTip)}
              />
            </div>

            <div>
              <div style={{ fontSize: '0.66rem', color: 'var(--text-tertiary)', marginBottom: 4 }}>
                高德 Web Key (可选 · 存本地 console_ui.json)
              </div>
              <div style={{ display: 'flex', gap: 5 }}>
                <input
                  type="password"
                  className="input mono"
                  value={amapKeyDraft}
                  placeholder="留空则使用本地参考地标搜索"
                  onChange={(e) => setAmapKeyDraft(e.target.value)}
                />
                <button
                  type="button"
                  className="btn btn-secondary btn-xs"
                  onClick={() => onSaveAmapKey(amapKeyDraft.trim())}
                >
                  保存
                </button>
              </div>
            </div>
            <div className="mono tabular-nums" style={{ fontSize: '0.67rem', color: 'var(--text-secondary)' }}>
              起跑坐标：{app.startPos.lat.toFixed(6)}, {app.startPos.lon.toFixed(6)}
            </div>
            <div style={{ display: 'grid', gridTemplateColumns: '1fr 1fr', gap: 6 }}>
              <button type="button" className="btn btn-secondary btn-xs" onClick={onReadMumuGps}>
                读取 MuMu GPS
              </button>
              <button type="button" className="btn btn-secondary btn-xs" onClick={onClearTileCache}>
                清空瓦片缓存
              </button>
            </div>
          </section>
        </>
      )}

      {/* Collapsible Activity Log */}
      <section className="log-drawer">
        <div
          style={{
            display: 'flex',
            alignItems: 'center',
            justifyContent: 'space-between',
            padding: '8px 10px',
            cursor: 'pointer',
          }}
          onClick={() => setLogsOpen((v) => !v)}
        >
          <span style={{ fontSize: '0.72rem', fontWeight: 600, color: 'var(--text-secondary)' }}>
            活动日志 ({tick.logs.length})
          </span>
          <div style={{ display: 'flex', alignItems: 'center', gap: 4 }}>
            <button
              type="button"
              className="btn btn-ghost btn-xs"
              onClick={(e) => {
                e.stopPropagation();
                onClearLogs();
              }}
            >
              清空
            </button>
            {logsOpen ? <ChevronUp size={13} /> : <ChevronDown size={13} />}
          </div>
        </div>
        {logsOpen && (
          <div className="log-list">
            {tick.logs.length === 0 ? (
              <span style={{ color: 'var(--text-tertiary)' }}>暂无日志</span>
            ) : (
              [...tick.logs].reverse().map((entry) => (
                <div
                  key={entry.id}
                  style={{
                    color:
                      entry.level === 'error'
                        ? 'var(--danger)'
                        : entry.level === 'warn'
                          ? 'var(--warning)'
                          : entry.level === 'success'
                            ? 'var(--success)'
                            : 'var(--text-secondary)',
                  }}
                >
                  <span style={{ color: 'var(--text-tertiary)', marginRight: 6 }}>[{entry.time}]</span>
                  {entry.message}
                </div>
              ))
            )}
          </div>
        )}
      </section>

      {/* Restart Confirmation Modal */}
      {confirmRestartOpen && (
        <div className="modal-overlay" onClick={() => setConfirmRestartOpen(false)}>
          <div className="modal" onClick={(e) => e.stopPropagation()}>
            <div className="modal-title">确认从起点重跑？</div>
            <div className="modal-desc">
              当前已累计跑步 <strong className="mono">{tick.distanceKm.toFixed(2)} km</strong>
              。选择「从起点重跑」将清空已跑距离与虚拟打卡进度并传回起点；若要继续当前进度，请取消后点击「继续沿路巡航」。
            </div>
            <div className="modal-actions">
              <button
                type="button"
                className="btn btn-secondary btn-sm"
                onClick={() => setConfirmRestartOpen(false)}
              >
                取消
              </button>
              <button
                type="button"
                className="btn btn-danger btn-sm"
                onClick={() => {
                  setConfirmRestartOpen(false);
                  onStartCruise(true);
                }}
              >
                确认从起点重跑
              </button>
            </div>
          </div>
        </div>
      )}
    </aside>
  );
}
