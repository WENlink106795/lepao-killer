/**
 * Right workspace inspector rail: persistent telemetry KPIs, plan/run/system tab panels,
 * collapsible activity log drawer, and restart confirmation modal.
 */

import { useEffect, useMemo, useRef, useState } from 'react';
import {
  AlertTriangle,
  CheckCircle2,
  ChevronDown,
  ChevronUp,
  Download,
  OctagonAlert,
  RotateCcw,
  ShieldCheck,
  Sparkles,
  Trash2,
  Upload,
} from 'lucide-react';
import { formatDuration } from '../api';
import { hasResumableProgress, parseTargetKm } from '../runState';
import type {
  AppState,
  LoopType,
  NavTab,
  PaceConfig,
  PreflightReport,
  RouteMode,
} from '../types';
import { CruisePrimaryButton } from './rail/CruisePrimaryButton';
import { PaceConfigSection } from './rail/PaceConfigSection';
import { ProvisionSection } from './rail/ProvisionSection';

function TargetKmInput({ value, onCommit }: { value: number; onCommit: (km: number) => void }) {
  const [draft, setDraft] = useState(String(value));
  const [error, setError] = useState<string | null>(null);
  const skipBlurRef = useRef(false);

  useEffect(() => {
    setDraft(String(value));
  }, [value]);

  const commit = () => {
    const r = parseTargetKm(draft);
    if (!r.ok) {
      setError(r.error);
      setDraft(String(value));
      return;
    }
    setError(null);
    setDraft(String(r.value));
    if (r.value !== value) onCommit(r.value);
  };

  return (
    <div style={{ display: 'flex', flexDirection: 'column', alignItems: 'flex-end', gap: 3 }}>
      <input
        type="text"
        inputMode="decimal"
        className="input mono tabular-nums"
        style={{ width: 88, textAlign: 'right' }}
        value={draft}
        onChange={(e) => {
          setDraft(e.target.value);
          if (error) setError(null);
        }}
        onBlur={() => {
          if (skipBlurRef.current) {
            skipBlurRef.current = false;
            return;
          }
          commit();
        }}
        onKeyDown={(e) => {
          if (e.key === 'Enter') {
            e.currentTarget.blur();
          } else if (e.key === 'Escape') {
            skipBlurRef.current = true;
            setDraft(String(value));
            setError(null);
            e.currentTarget.blur();
          }
        }}
      />
      {error && (
        <span style={{ fontSize: '0.64rem', color: 'var(--danger)', lineHeight: 1.3 }}>
          {error}
        </span>
      )}
    </div>
  );
}

const SNAP_SOURCE_LABEL: Record<string, string> = {
  campus: '校区路网',
  cache: '本地缓存路网',
  amap_walk: '高德步行',
  osrm_foot: '在线步行路由',
  osrm_car: '在线车道路由（非步行）',
  overpass: 'OSM 路网',
  osm: 'OSM 路网',
  mixed: '多源混合',
  raw: '未吸附',
  none: '未吸附',
  stadium: '标准操场',
};

interface RightRailProps {
  activeTab: NavTab;
  app: AppState;
  followRunner: boolean;
  hideCursorOnTip: boolean;
  preflight: PreflightReport | null;
  busyAction: string | null;
  teleportLocked?: boolean;
  autoSnapping?: boolean;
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
  onProvisionWechat: () => void;
  onProvisionQq: () => void;
  onApplyAntiUpdate: () => void;
  onSaveRunTargetMode: (mode: 'lepao_app' | 'wechat_miniapp') => void;
  onSaveAmapKey: (key: string) => void;
  onReadMumuGps: () => void;
  onClearTileCache: () => void;
  onClearLogs: () => void;
}

export function RightRail(props: RightRailProps) {
  const { activeTab, app, followRunner, hideCursorOnTip, preflight, busyAction, teleportLocked = false } = props;
  const { tick, route, paceConfig, campus } = app;
  const [confirmRestartOpen, setConfirmRestartOpen] = useState(false);
  const [logsOpen, setLogsOpen] = useState(true);

  const paceColorClass =
    tick.paceSPerKm <= 0 || !tick.running
      ? ''
      : tick.paceSPerKm < 210 || tick.paceSPerKm > 630
        ? 'is-danger'
        : tick.paceSPerKm < 240 || tick.paceSPerKm > 570
          ? 'is-warn'
          : 'is-success';

  const guardPillClass =
    tick.guardState === 'danger' || tick.guardState === 'warn'
      ? 'is-warn'
      : tick.guardState === 'safe'
        ? 'is-success'
        : '';

  const resumable = hasResumableProgress(tick);
  const lastLogId = tick.logs.length ? tick.logs[tick.logs.length - 1].id : -1;
  // eslint-disable-next-line react-hooks/exhaustive-deps
  const reversedLogs = useMemo(() => [...tick.logs].reverse(), [tick.logs.length, lastLogId]);

  const handleRestartClick = () => {
    if (tick.distanceKm * 1000 > 5 || tick.hasCheckpoint) setConfirmRestartOpen(true);
    else props.onStartCruise(true);
  };

  const updateOpts = (patch: Partial<Parameters<RightRailProps['onUpdateRouteOptions']>[0]>) =>
    props.onUpdateRouteOptions({
      mode: route.mode,
      loopType: route.loopType,
      snapRoad: route.snapRoad,
      antiStraight: route.antiStraight,
      targetKm: route.targetKm,
      ...patch,
    });

  return (
    <aside className="workspace-rail" aria-label="遥测与控制检查器">
      <section className="rail-card">
        <div className="rail-card-head">
          <span className="rail-card-title">实时遥测</span>
          <span className={`status-pill ${guardPillClass}`} style={{ height: 21, fontSize: '0.64rem' }} data-tip-title="Windows 原生离线 OCR 屏幕守卫" data-tip="后台自动监控模拟器画面：一旦识别到「人脸验证」或「暂停确认」遮罩，将在 0.2 秒内自动停表并锁死断点，防止异常移动。">
            <ShieldCheck size={11} />
            {tick.guardLabel}
          </span>
        </div>

        <div className="kpi-grid-2x2">
          <div className="kpi-card" data-tip-title="累计有效里程" data-tip="本次巡航已跑过的真实测地线累计距离；按 Space 暂停或中途改线续跑时均完整保留，不会清零。">
            <span className="kpi-label">已跑距离</span>
            <span className="kpi-value tabular-nums">{tick.distanceKm.toFixed(2)} km</span>
            <span className="kpi-sub">目标 {tick.targetKm.toFixed(1)} km</span>
          </div>
          <div className="kpi-card" data-tip-title="实时配速与双脚合步频" data-tip="绿色代表处于安全配速区；下方 spm 为实时步幅耦合双脚合步频（已按 MuMu12 硬件摇晃比自动折算脉冲）。">
            <span className="kpi-label">当前配速</span>
            <span className={`kpi-value tabular-nums ${paceColorClass}`}>{tick.paceStr} /km</span>
            <span className="kpi-sub">{tick.speedMs > 0 ? `${tick.speedMs.toFixed(2)} m/s · ${Math.round(tick.cadenceSpm)} spm` : '待命'}</span>
          </div>
          <div className="kpi-card" data-tip-title="运动耗时与预计剩余时间" data-tip="根据当前实时动态配速自动估算距离达标还需运行的时间。">
            <span className="kpi-label">用时 / ETA</span>
            <span className="kpi-value tabular-nums">{formatDuration(tick.elapsedS)}</span>
            <span className="kpi-sub">剩余 {formatDuration(tick.etaS)}</span>
          </div>
          <div className="kpi-card" data-tip-title="途径点打卡计数" data-tip="联机模式下由本地 WinRT OCR 自动识别模拟器画面已点亮的绿色打卡图标；仿真模式下模拟虚拟 CP 触发。">
            <span className="kpi-label">打卡 CP</span>
            <span className="kpi-value tabular-nums">{tick.cpDone} / {tick.cpTotal}</span>
            <span className="kpi-sub">{tick.simMode ? '仿真虚拟打卡' : 'OCR 屏幕识别'}</span>
          </div>
        </div>

        <button type="button" className="btn btn-danger btn-sm btn-block" onClick={props.onEmergencyStop} data-tip-title="紧急停止并锁定断点" data-tip="立即停止虚拟定位推进与步频脉冲，并将当前进度原子持久化落盘；随后可改画路线并点「继续沿路巡航」原地续跑。" data-tip-kbd="Space">
          <OctagonAlert size={14} />
          紧急停止 (Space)
        </button>
      </section>

      {activeTab === 'plan' && (
        <>
          <section className="rail-card">
            <div className="rail-card-head">
              <span className="rail-card-title">路线模式与参数</span>
              <span className="mono" style={{ fontSize: '0.65rem', color: 'var(--text-tertiary)' }}>{route.inspect.pointCount} 控制点</span>
            </div>

            <div className="segmented">
              <button type="button" className={`segmented-item ${route.mode === 'polyline' && route.loopType === 'closed' ? 'is-active' : ''}`} data-tip-title="折线闭合绕圈模式" data-tip="自动将最后一个控制点连回第 1 个点形成环形闭合回路，按目标里程循环绕圈直至达标。" onClick={() => updateOpts({ mode: 'polyline', loopType: 'closed' })}>折线闭合</button>
              <button type="button" className={`segmented-item ${route.mode === 'polyline' && route.loopType === 'back_and_forth' ? 'is-active' : ''}`} data-tip-title="单路折返往返模式" data-tip="适合林荫直道或河边步道：从起点跑到终点后原路折返往复巡航，不强行首尾连成环。" onClick={() => updateOpts({ mode: 'polyline', loopType: 'back_and_forth' })}>单路往返</button>
              <button type="button" className={`segmented-item ${route.mode === 'stadium' ? 'is-active' : ''}`} data-tip-title="标准 6 点田径操场模式" data-tip="利用 6 个跑道锚点拟合标准双半圆+直道椭圆跑道，每圈轻微随机换道避免轨迹完全重叠（可点下方「加载6点操场」快速生成）。" onClick={() => updateOpts({ mode: 'stadium', loopType: 'closed' })}>6点操场</button>
            </div>

            <div className="toggle-row" data-tip-title="自动贴合校园道路" data-tip="开启后控制点连线会自动吸附到已加载的校园步行路网上，避免穿墙越楼；建议配合地图顶栏「刷新路网」使用。">
              <div><div className="toggle-label">自动吸附道路</div><div className="toggle-desc">离线图谱 / 在线道路对齐</div></div>
              <button type="button" role="switch" className="switch" aria-checked={route.snapRoad} onClick={() => updateOpts({ snapRoad: !route.snapRoad })} />
            </div>

            <div className="toggle-row" data-tip-title="拟人防直线微摆" data-tip="在长直道自动注入约 ±0.6m~1.2m 的平滑横向跑道摆动，模拟真人在道路上的自然横向偏移。">
              <div><div className="toggle-label">避免轨迹平直</div><div className="toggle-desc">自动注入轻微步态微摆</div></div>
              <button type="button" role="switch" className="switch" aria-checked={route.antiStraight} onClick={() => updateOpts({ antiStraight: !route.antiStraight })} />
            </div>

            <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 10 }}>
              <span style={{ fontSize: '0.73rem', fontWeight: 550 }}>目标里程 (km)</span>
              <TargetKmInput value={route.targetKm} onCommit={(km) => updateOpts({ targetKm: km })} />
            </div>

            <div className="callout">
              <div style={{ flex: 1 }}>
                <div className="mono tabular-nums" style={{ color: 'var(--text-primary)', fontWeight: 600 }}>
                  单圈 {Math.round(route.inspect.lapDistanceM)} m · 约 {route.inspect.laps} 圈 · 预计 {formatDuration(route.inspect.estDurationS)}
                </div>
                <div style={{ fontSize: '0.66rem', color: 'var(--text-tertiary)', marginTop: 2 }}>
                  路网源：{SNAP_SOURCE_LABEL[route.snapSource] ?? route.snapSource}
                  {props.autoSnapping ? ' · 正在在线贴路…' : ''}
                </div>
              </div>
            </div>

            {route.detourSegments.length > 0 && (
              <div className="callout is-warn">
                <AlertTriangle size={14} style={{ flexShrink: 0 }} />
                <span>检测到 {route.detourSegments.length} 段吸附绕路较大（已用琥珀色虚线标出），可在左栏切换为「直线」。</span>
              </div>
            )}
          </section>

          <section className="rail-card">
            <div className="rail-card-head">
              <span className="rail-card-title">断点巡航控制</span>
              {resumable && <span className="status-pill is-accent" style={{ height: 20, fontSize: '0.62rem' }}>可零瞬移续跑</span>}
            </div>

            {tick.routeEditedSincePause && resumable ? (
              <div className="callout is-success">
                <Sparkles size={14} style={{ flexShrink: 0 }} />
                <span>轨迹已调整 · 将从当前位置接入新轨迹{tick.rejoinGuide ? `（绿虚线引导 ${tick.rejoinGuide.distanceM.toFixed(1)} m）` : ''}</span>
              </div>
            ) : resumable ? (
              <div className="callout is-accent">
                <CheckCircle2 size={14} style={{ flexShrink: 0 }} />
                <span>已保存断点：已跑 {tick.distanceKm.toFixed(2)} km · 点击继续将原地平滑归队，绝不回起点。</span>
              </div>
            ) : null}

            <CruisePrimaryButton
              tick={tick}
              size="lg"
              onStart={() => props.onStartCruise(false)}
              onPause={props.onEmergencyStop}
            />

            <div style={{ display: 'grid', gridTemplateColumns: '1fr 1fr', gap: 6 }}>
              <button type="button" className="btn btn-secondary btn-sm" disabled={tick.running} onClick={handleRestartClick} data-tip-title="清空当前里程从头开跑" data-tip={tick.running ? '巡航进行中不可重跑，请先按 Space 暂停' : '将虚拟坐标传回起跑点并重置本次里程（若已有进度会先弹窗二次确认，防止误点）。'}>
                <RotateCcw size={12} />从起点重跑
              </button>
              <button type="button" className="btn btn-secondary btn-sm" disabled={!resumable} onClick={props.onClearCheckpoint} data-tip-title="清除本地已存断点" data-tip="清除上次未跑完的历史断点存档，下次点击开始将作为全新一次跑步。">
                <Trash2 size={12} />清除断点
              </button>
            </div>

            <div style={{ display: 'grid', gridTemplateColumns: '1fr 1fr', gap: 6, marginTop: 2 }}>
              <button type="button" className="btn btn-soft btn-xs" onClick={props.onSnapOnline} data-tip-title="在线步行路径精细贴路" data-tip="调用在线步行路网规划接口对当前控制点进行精细贴路重算。">在线吸附</button>
              <button type="button" className="btn btn-soft btn-xs" onClick={props.onLoadStadium6} data-tip-title="一键生成 6 点标准操场跑道" data-tip="在当前起跑点或校区锚点处自动生成 6 个标准 400m 田径场控制点，拖动任意点即可贴合本校操场。">加载6点操场</button>
              <button type="button" className="btn btn-secondary btn-xs" disabled={teleportLocked} onClick={props.onTeleportToStart} data-tip-title="起跑前预传送到起点" data-tip={teleportLocked ? '巡航中不可瞬移，请先按 Space 暂停' : '在尚未打开校园跑软件开跑前，先把模拟器 GPS 瞬移到规划好的起跑点（注意：App 已开跑计表中途切勿瞬移）。'}>传送起点</button>
              <button type="button" className="btn btn-secondary btn-xs" onClick={props.onClearRoute} data-tip-title="清空画布上所有控制点" data-tip="移除当前绘制的全部控制点以便重新画线（误删可按 Ctrl+Z 撤销）。">清空控制点</button>
              <button type="button" className="btn btn-secondary btn-xs" onClick={props.onImportRoute} data-tip-title="从本地导入 track.json 轨迹" data-tip="导入他人分享或之前备份的 JSON 路线文件（自动识别 WGS-84 / GCJ-02 坐标系）。"><Upload size={11} />导入轨迹</button>
              <button type="button" className="btn btn-secondary btn-xs" onClick={props.onExportRoute} data-tip-title="导出当前路线为 track.json" data-tip="将当前控制点与贴路轨迹导出为标准 JSON 文件，便于备份或分享给同学。"><Download size={11} />导出轨迹</button>
            </div>
          </section>
        </>
      )}

      {activeTab === 'run' && (
        <PaceConfigSection
          tick={tick}
          paceConfig={paceConfig}
          naturalSway={app.naturalSway}
          holdJoystick={app.holdJoystick}
          followRunner={followRunner}
          onUpdatePaceConfig={props.onUpdatePaceConfig}
          onSetSpeedOverride={props.onSetSpeedOverride}
          onSetMotionFlags={props.onSetMotionFlags}
          onToggleFollowRunner={props.onToggleFollowRunner}
          onDpadDirection={props.onDpadDirection}
          onDpadStop={props.onDpadStop}
          onPrimaryCruise={() => props.onStartCruise(false)}
          onPause={props.onEmergencyStop}
          onRestartClick={handleRestartClick}
          onClearTrail={props.onClearTrail}
          onSetSimSpeed={props.onSetSimSpeed}
          onSimFaceVerify={props.onSimFaceVerify}
          onSimAppPause={props.onSimAppPause}
          onSimClearAlert={props.onSimClearAlert}
          onSimReset={props.onSimReset}
        />
      )}

      {activeTab === 'system' && (
        <ProvisionSection
          campus={campus}
          startPos={app.startPos}
          amapKey={app.uiPrefs.amapKey}
          runTargetMode={app.uiPrefs.runTargetMode === 'wechat_miniapp' ? 'wechat_miniapp' : 'lepao_app'}
          hideCursorOnTip={hideCursorOnTip}
          preflight={preflight}
          busyAction={busyAction}
          onImportCampus={props.onImportCampus}
          onExportCampus={props.onExportCampus}
          onRunPreflight={props.onRunPreflight}
          onProvisionMumu12={props.onProvisionMumu12}
          onProvisionLepao431={props.onProvisionLepao431}
          onProvisionWechat={props.onProvisionWechat}
          onProvisionQq={props.onProvisionQq}
          onApplyAntiUpdate={props.onApplyAntiUpdate}
          onSaveRunTargetMode={props.onSaveRunTargetMode}
          onOpenGuide={props.onOpenGuide}
          onToggleHideCursorOnTip={props.onToggleHideCursorOnTip}
          onSaveAmapKey={props.onSaveAmapKey}
          onReadMumuGps={props.onReadMumuGps}
          onClearTileCache={props.onClearTileCache}
        />
      )}

      <section className="log-drawer">
        <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', padding: '8px 10px', cursor: 'pointer' }} onClick={() => setLogsOpen((v) => !v)}>
          <span style={{ fontSize: '0.72rem', fontWeight: 600, color: 'var(--text-secondary)' }}>活动日志 ({tick.logs.length})</span>
          <div style={{ display: 'flex', alignItems: 'center', gap: 4 }}>
            <button type="button" className="btn btn-ghost btn-xs" onClick={(e) => { e.stopPropagation(); props.onClearLogs(); }}>清空</button>
            {logsOpen ? <ChevronUp size={13} /> : <ChevronDown size={13} />}
          </div>
        </div>
        {logsOpen && (
          <div className="log-list">
            {reversedLogs.length === 0 ? (
              <span style={{ color: 'var(--text-tertiary)' }}>暂无日志</span>
            ) : (
              reversedLogs.map((entry) => (
                <div key={entry.id} style={{ color: entry.level === 'error' ? 'var(--danger)' : entry.level === 'warn' ? 'var(--warning)' : entry.level === 'success' ? 'var(--success)' : 'var(--text-secondary)' }}>
                  <span style={{ color: 'var(--text-tertiary)', marginRight: 6 }}>[{entry.time}]</span>
                  {entry.message}
                </div>
              ))
            )}
          </div>
        )}
      </section>

      {confirmRestartOpen && (
        <div className="modal-overlay" onClick={() => setConfirmRestartOpen(false)}>
          <div className="modal" onClick={(e) => e.stopPropagation()}>
            <div className="modal-title">确认从起点重跑？</div>
            <div className="modal-desc">
              当前已累计跑步 <strong className="mono">{tick.distanceKm.toFixed(2)} km</strong>。选择「从起点重跑」将清空已跑距离与虚拟打卡进度并传回起点；若要继续当前进度，请取消后点击「继续沿路巡航」。
            </div>
            <div className="modal-actions">
              <button type="button" className="btn btn-secondary btn-sm" onClick={() => setConfirmRestartOpen(false)}>取消</button>
              <button type="button" className="btn btn-danger btn-sm" onClick={() => { setConfirmRestartOpen(false); props.onStartCruise(true); }}>确认从起点重跑</button>
            </div>
          </div>
        </div>
      )}
    </aside>
  );
}
