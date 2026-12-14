/**
 * Run tab inspector cards: random pace profile, sparkline, speed override slider,
 * 8-way D-pad, motion flags, and offline simulation controls.
 */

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
  FlaskConical,
  RotateCcw,
} from 'lucide-react';
import { formatPaceFromMin, parsePaceInputMin } from '../../api';
import type { PaceConfig, PaceStyle, TickState } from '../../types';
import { PaceSparkline } from '../PaceSparkline';
import { CruisePrimaryButton } from './CruisePrimaryButton';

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

interface PaceConfigSectionProps {
  tick: TickState;
  paceConfig: PaceConfig;
  naturalSway: boolean;
  holdJoystick: boolean;
  followRunner: boolean;
  onUpdatePaceConfig: (cfg: PaceConfig) => void;
  onSetSpeedOverride: (speedMs: number) => void;
  onSetMotionFlags: (naturalSway: boolean, holdJoystick: boolean) => void;
  onToggleFollowRunner: (follow: boolean) => void;
  onDpadDirection: (bearingDeg: number) => void;
  onDpadStop: () => void;
  onPrimaryCruise: () => void;
  onPause: () => void;
  onRestartClick: () => void;
  onClearTrail: () => void;
  onSetSimSpeed: (multiplier: number) => void;
  onSimFaceVerify: () => void;
  onSimAppPause: () => void;
  onSimClearAlert: () => void;
  onSimReset: () => void;
}

export function PaceConfigSection(props: PaceConfigSectionProps) {
  const { tick, paceConfig } = props;
  const [minPaceInput, setMinPaceInput] = useState(() => formatPaceFromMin(paceConfig.minPaceMin));
  const [maxPaceInput, setMaxPaceInput] = useState(() => formatPaceFromMin(paceConfig.maxPaceMin));
  const [speedDraft, setSpeedDraft] = useState<number>(() => (tick.speedMs > 0.5 ? Number(tick.speedMs.toFixed(2)) : 2.8));
  const draggingSpeedRef = useRef(false);
  const speedCommitTsRef = useRef(0);
  const dpadPressedRef = useRef(false);

  useEffect(() => {
    if (draggingSpeedRef.current || Date.now() - speedCommitTsRef.current < 600) return;
    if (tick.running && tick.speedMs > 0.5) setSpeedDraft(Number(tick.speedMs.toFixed(2)));
  }, [tick.running, tick.speedMs]);

  useEffect(() => {
    setMinPaceInput(formatPaceFromMin(paceConfig.minPaceMin));
    setMaxPaceInput(formatPaceFromMin(paceConfig.maxPaceMin));
  }, [paceConfig.minPaceMin, paceConfig.maxPaceMin]);

  const applySpeedOverride = (val: number) => {
    const clamped = Math.max(1.58, Math.min(4.76, val));
    draggingSpeedRef.current = false;
    speedCommitTsRef.current = Date.now();
    setSpeedDraft(clamped);
    props.onSetSpeedOverride(clamped);
  };

  const commitPaceInputs = (minRaw: string, maxRaw: string) => {
    const parsedMin = parsePaceInputMin(minRaw) ?? paceConfig.minPaceMin;
    const parsedMax = parsePaceInputMin(maxRaw) ?? paceConfig.maxPaceMin;
    const low = Math.max(3.5, Math.min(10.5, parsedMin, parsedMax));
    const high = Math.min(10.5, Math.max(3.5, parsedMin, parsedMax));
    setMinPaceInput(formatPaceFromMin(low));
    setMaxPaceInput(formatPaceFromMin(high));
    props.onUpdatePaceConfig({ ...paceConfig, minPaceMin: low, maxPaceMin: high });
  };

  const dpadBtn = (bearing: number, icon: React.ReactNode) => (
    <button
      type="button"
      className="btn btn-secondary btn-sm"
      onMouseDown={() => { dpadPressedRef.current = true; props.onDpadDirection(bearing); }}
      onMouseUp={() => { if (dpadPressedRef.current) { dpadPressedRef.current = false; props.onDpadStop(); } }}
      onMouseLeave={() => { if (dpadPressedRef.current) { dpadPressedRef.current = false; props.onDpadStop(); } }}
    >
      {icon}
    </button>
  );

  return (
    <>
      <section className="rail-card">
        <div className="rail-card-head">
          <span className="rail-card-title">多层拟人随机配速 (RANDOM PACE)</span>
          <button
            type="button"
            role="switch"
            className="switch"
            aria-checked={paceConfig.enabled}
            onClick={() => props.onUpdatePaceConfig({ ...paceConfig, enabled: !paceConfig.enabled })}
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
              onKeyDown={(e) => { if (e.key === 'Enter') commitPaceInputs(minPaceInput, maxPaceInput); }}
            />
          </div>
          <div>
            <div style={{ fontSize: '0.65rem', color: 'var(--text-tertiary)', marginBottom: 3 }}>最慢配速</div>
            <input
              className="input mono tabular-nums"
              value={maxPaceInput}
              onChange={(e) => setMaxPaceInput(e.target.value)}
              onBlur={() => commitPaceInputs(minPaceInput, maxPaceInput)}
              onKeyDown={(e) => { if (e.key === 'Enter') commitPaceInputs(minPaceInput, maxPaceInput); }}
            />
          </div>
        </div>

        <div className="segmented">
          {PACE_STYLES.map((st) => (
            <button
              key={st.id}
              type="button"
              className={`segmented-item ${paceConfig.style === st.id ? 'is-active' : ''}`}
              onClick={() => props.onUpdatePaceConfig({ ...paceConfig, style: st.id })}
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
            onChange={(e) => props.onUpdatePaceConfig({ ...paceConfig, cornerSlowdown: e.target.checked })}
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
          onPointerDown={() => { draggingSpeedRef.current = true; }}
          onChange={(e) => { draggingSpeedRef.current = true; setSpeedDraft(Number(e.target.value)); }}
          onPointerUp={(e) => { if (draggingSpeedRef.current) applySpeedOverride(Number(e.currentTarget.value)); }}
          onKeyUp={(e) => {
            if (['ArrowLeft', 'ArrowRight', 'ArrowUp', 'ArrowDown', 'Home', 'End', 'PageUp', 'PageDown'].includes(e.key)) {
              if (draggingSpeedRef.current) applySpeedOverride(Number(e.currentTarget.value));
            }
          }}
          data-tip-title="手动覆盖目标速度"
          data-tip={`拖动滑块临时接管当前跑步速度（1.58 ~ 4.76 m/s，对应 10'30" ~ 3'30"/km）；若想恢复自动随机配速，可在上方微调配速区间。`}
        />

        <div style={{ display: 'grid', gridTemplateColumns: 'repeat(4, 1fr)', gap: 4 }}>
          {QUICK_SPEED_PRESETS.map((p) => (
            <button key={p.label} type="button" className="btn btn-secondary btn-xs mono" onClick={() => applySpeedOverride(p.speedMs)}>
              {p.label}
            </button>
          ))}
        </div>

        <div className="dpad-grid" style={{ marginTop: 4 }}>
          {dpadBtn(315, <ArrowUpLeft size={13} />)}
          {dpadBtn(0, <ArrowUp size={13} />)}
          {dpadBtn(45, <ArrowUpRight size={13} />)}
          {dpadBtn(270, <ArrowLeft size={13} />)}
          <button type="button" className="btn btn-soft btn-sm" onClick={props.onDpadStop}>停</button>
          {dpadBtn(90, <ArrowRight size={13} />)}
          {dpadBtn(225, <ArrowDownLeft size={13} />)}
          {dpadBtn(180, <ArrowDown size={13} />)}
          {dpadBtn(135, <ArrowDownRight size={13} />)}
        </div>

        <div style={{ display: 'flex', flexWrap: 'wrap', gap: 10, paddingTop: 2, fontSize: '0.71rem' }}>
          <label style={{ display: 'inline-flex', alignItems: 'center', gap: 4, cursor: 'pointer' }} data-tip-title="自然航向微抖" data-tip="在手动摇杆或巡航时叠加细微方向摆动，避免航向角呈绝对死板的机器直线。">
            <input type="checkbox" checked={props.naturalSway} onChange={(e) => props.onSetMotionFlags(e.target.checked, props.holdJoystick)} />
            航向微抖
          </label>
          <label style={{ display: 'inline-flex', alignItems: 'center', gap: 4, cursor: 'pointer' }} data-tip-title="摇杆松手保持推进" data-tip="勾选后松开鼠标摇杆仍保持最后方向匀速前进（点中间「停」或按 Space 停止）。">
            <input type="checkbox" checked={props.holdJoystick} onChange={(e) => props.onSetMotionFlags(props.naturalSway, e.target.checked)} />
            松手保持
          </label>
          <label style={{ display: 'inline-flex', alignItems: 'center', gap: 4, cursor: 'pointer' }} data-tip-title="地图视角自动跟随跑者" data-tip="运动进行中让地图视野跟随红点移动；当你在地图上主动拖拽找路时会自动暂停锁定，点工具栏「当前」即可恢复。">
            <input type="checkbox" checked={props.followRunner} onChange={(e) => props.onToggleFollowRunner(e.target.checked)} />
            视角跟随
          </label>
        </div>

        <div style={{ display: 'grid', gridTemplateColumns: '1fr 1fr', gap: 6 }}>
          <CruisePrimaryButton
            tick={tick}
            size="sm"
            onStart={props.onPrimaryCruise}
            onPause={props.onPause}
          />
          <button type="button" className="btn btn-secondary btn-sm" disabled={tick.running} onClick={props.onRestartClick} title={tick.running ? '巡航进行中不可重跑，请先按 Space 暂停' : undefined}>
            <RotateCcw size={12} />
            从起点重跑
          </button>
        </div>
        <button type="button" className="btn btn-ghost btn-xs" onClick={props.onClearTrail}>
          清除绿色轨迹痕迹
        </button>
      </section>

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
                onClick={() => props.onSetSimSpeed(mult)}
              >
                {mult}x 演练
              </button>
            ))}
          </div>

          {tick.simAlert !== 'none' && (
            <div className="callout is-danger">
              <AlertTriangle size={14} style={{ flexShrink: 0 }} />
              <span>当前拦截告警：{tick.simAlert === 'face_verify' ? '模拟人脸验证弹窗' : '模拟 App 暂停确认'}</span>
            </div>
          )}

          <div style={{ display: 'grid', gridTemplateColumns: '1fr 1fr', gap: 6 }}>
            <button type="button" className="btn btn-secondary btn-xs" onClick={props.onSimFaceVerify} data-tip-title="演练人脸验证急停保护" data-tip="模拟跑步途中 App 突然弹出人脸识别遮罩：检验引擎是否立即零延迟停表并保留断点。">模拟人脸验证</button>
            <button type="button" className="btn btn-secondary btn-xs" onClick={props.onSimAppPause} data-tip-title="演练 App 暂停拦截" data-tip="模拟客户端被暂停计表时的自动挂起步频脉冲保护。">模拟暂停</button>
            <button type="button" className="btn btn-soft btn-xs" onClick={props.onSimClearAlert} data-tip-title="解除模拟告警并恢复" data-tip="相当于在模拟器内完成了人脸验证，解除告警后点「继续沿路巡航」即可原地续跑。">清除告警</button>
            <button type="button" className="btn btn-secondary btn-xs" onClick={props.onSimReset} data-tip-title="重置仿真演练状态" data-tip="清空本次仿真里程与虚拟打卡点，回到起跑初始状态。">重置演练</button>
          </div>
        </section>
      )}
    </>
  );
}
