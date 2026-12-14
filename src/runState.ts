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
