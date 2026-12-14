import type { TickState } from './types';

/** 是否存在可零瞬移续跑的进度（替换项目里 4 处复制的判断）。 */
export function hasResumableProgress(tick: TickState): boolean {
  return tick.hasCheckpoint || tick.distanceKm * 1000 > 5 || Boolean(tick.rejoinGuide?.active);
}

/** 主按钮应处于的状态。 */
export type CruiseButtonState = 'start' | 'pause' | 'resume';
export function cruiseButtonState(tick: TickState): CruiseButtonState {
  if (tick.running) return 'pause';
  return hasResumableProgress(tick) ? 'resume' : 'start';
}

/** 瞬移守卫：running 时禁止，有断点时需要确认，否则直接执行。 */
export type TeleportVerdict = 'blocked' | 'confirm' | 'allow';
export function teleportVerdict(tick: TickState): TeleportVerdict {
  if (tick.running) return 'blocked';
  return hasResumableProgress(tick) ? 'confirm' : 'allow';
}

/** 解析目标里程输入；支持中文逗号小数点，保留 1 位小数，范围 0.4~20。 */
export function parseTargetKm(draft: string): { ok: true; value: number } | { ok: false; error: string } {
  const v = Number(draft.trim().replace('，', '.').replace(',', '.'));
  if (!Number.isFinite(v) || v < 0.4 || v > 20) {
    return { ok: false, error: '请输入 0.4 ~ 20 之间的数字' };
  }
  return { ok: true, value: Math.round(v * 10) / 10 };
}

/**
 * 生成能代表「界面可见变化」的签名；签名相同则跳过 setApp。
 * 注意：后续若在 TickState 中新增会显示到界面的字段，必须同步加入此签名。
 */
export function tickSignature(t: TickState): string {
  const lastLog = t.logs.length ? t.logs[t.logs.length - 1].id : -1;
  return [
    t.connected,
    t.running,
    t.cruiseActive,
    t.simMode,
    t.simSpeedMultiplier,
    t.simAlert,
    t.hasCheckpoint,
    t.pausedAtCheckpoint,
    t.routeEditedSincePause,
    t.currentPos.lat.toFixed(7),
    t.currentPos.lon.toFixed(7),
    t.headingDeg.toFixed(1),
    t.speedMs.toFixed(2),
    t.paceStr,
    Math.round(t.cadenceSpm),
    t.distanceKm.toFixed(4),
    t.targetKm.toFixed(1),
    t.elapsedS,
    Math.round(t.etaS),
    t.cpDone,
    t.cpTotal,
    t.guardState,
    t.guardLabel,
    t.pacePhase,
    t.trail.length,
    t.paceHistory.length,
    t.rejoinGuide
      ? `${t.rejoinGuide.active}:${t.rejoinGuide.distanceM.toFixed(1)}:${t.rejoinGuide.to.lat.toFixed(6)},${t.rejoinGuide.to.lon.toFixed(6)}`
      : '-',
    t.mumu.connected,
    t.mumu.offlineMode,
    t.mumu.androidVersion,
    t.mumu.message,
    t.logs.length,
    lastLog,
    t.tileStats.cachedCount,
    t.tileStats.failedCount,
    t.tileStats.loadingCount,
    t.tileStats.memoryCount,
    t.checkpoints.length,
    t.checkpoints.filter((c) => c.punched).length,
  ].join('|');
}
