// @ts-ignore vitest 正在由 T2 并行接入；合并 T2 后可移除此行
import { describe, expect, it } from 'vitest';
import {
  cruiseButtonState,
  hasResumableProgress,
  parseTargetKm,
  teleportVerdict,
} from '../runState';
import type { TickState } from '../types';

function makeTick(patch: Partial<TickState> = {}): TickState {
  return {
    connected: false,
    simMode: true,
    simSpeedMultiplier: 1,
    simAlert: 'none',
    running: false,
    cruiseActive: false,
    hasCheckpoint: false,
    pausedAtCheckpoint: false,
    routeEditedSincePause: false,
    currentPos: { lat: 39.9087, lon: 116.3975 },
    currentGcj: { lat: 39.9101, lon: 116.4037 },
    headingDeg: 0,
    speedMs: 0,
    paceSPerKm: 0,
    paceStr: "--'--\"",
    cadenceSpm: 0,
    distanceKm: 0,
    targetKm: 3,
    elapsedS: 0,
    etaS: 0,
    cpDone: 0,
    cpTotal: 0,
    guardState: 'idle',
    guardLabel: '待命',
    pacePhase: 'idle',
    paceHistory: [],
    trail: [],
    rejoinGuide: null,
    checkpoints: [],
    tileStats: { cachedCount: 0, failedCount: 0, loadingCount: 0, memoryCount: 0 },
    mumu: {
      connected: false,
      offlineMode: true,
      vmIndex: 0,
      instanceName: 'MuMu12',
      androidVersion: '12',
      appVersion: '4.3.1',
      message: '',
    },
    logs: [],
    ...patch,
  };
}

describe('runState', () => {
  it('hasResumableProgress handles all 4 combinations', () => {
    expect(hasResumableProgress(makeTick())).toBe(false);
    expect(hasResumableProgress(makeTick({ hasCheckpoint: true }))).toBe(true);
    expect(hasResumableProgress(makeTick({ distanceKm: 0.006 }))).toBe(true);
    expect(
      hasResumableProgress(
        makeTick({
          rejoinGuide: {
            active: true,
            from: { lat: 39.9087, lon: 116.3975 },
            to: { lat: 39.9088, lon: 116.3976 },
            distanceM: 12,
            routeEdited: true,
          },
        })
      )
    ).toBe(true);
  });

  it('cruiseButtonState switches among start, pause, and resume', () => {
    expect(cruiseButtonState(makeTick({ running: true }))).toBe('pause');
    expect(cruiseButtonState(makeTick({ running: false, hasCheckpoint: true }))).toBe('resume');
    expect(cruiseButtonState(makeTick({ running: false, hasCheckpoint: false }))).toBe('start');
  });

  it('teleportVerdict returns blocked, confirm, or allow', () => {
    expect(teleportVerdict(makeTick({ running: true }))).toBe('blocked');
    expect(teleportVerdict(makeTick({ running: false, distanceKm: 0.2 }))).toBe('confirm');
    expect(teleportVerdict(makeTick({ running: false, distanceKm: 0 }))).toBe('allow');
  });

  it('parseTargetKm validates range, comma decimal, and rounding', () => {
    expect(parseTargetKm('12.5')).toEqual({ ok: true, value: 12.5 });
    expect(parseTargetKm('3，2')).toEqual({ ok: true, value: 3.2 });
    expect(parseTargetKm('2.46')).toEqual({ ok: true, value: 2.5 });
    expect(parseTargetKm('').ok).toBe(false);
    expect(parseTargetKm('0.').ok).toBe(false);
    expect(parseTargetKm('abc').ok).toBe(false);
    expect(parseTargetKm('25').ok).toBe(false);
  });
});
