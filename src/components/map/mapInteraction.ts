/**
 * Pure interaction helpers for waypoint neighbor lookup and wheel-delta accumulation.
 */

/** Neighbor indices around a dragged waypoint; open polylines lack neighbors at ends, closed loops wrap. */
export function neighborIndices(
  index: number,
  len: number,
  closed: boolean
): { prev: number | null; next: number | null } {
  if (len <= 1 || index < 0 || index >= len) {
    return { prev: null, next: null };
  }
  if (closed) {
    return {
      prev: (index - 1 + len) % len,
      next: (index + 1) % len,
    };
  }
  return {
    prev: index > 0 ? index - 1 : null,
    next: index + 1 < len ? index + 1 : null,
  };
}

/** Accumulate mouse/trackpad wheel deltas across modes and emit a discrete zoom step when threshold is reached. */
export function accumulateWheel(
  acc: number,
  deltaY: number,
  deltaMode: number,
  msSinceLast: number
): { acc: number; step: -1 | 0 | 1 } {
  const deltaPx = deltaMode === 1 ? deltaY * 40 : deltaMode === 2 ? deltaY * 800 : deltaY;
  const baseAcc = msSinceLast > 300 ? 0 : acc;
  const nextAcc = baseAcc + deltaPx;
  if (Math.abs(nextAcc) >= 100) {
    return { acc: 0, step: nextAcc < 0 ? 1 : -1 };
  }
  return { acc: nextAcc || 0, step: 0 };
}
