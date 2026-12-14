import { describe, expect, it } from 'vitest';
import { accumulateWheel, neighborIndices } from '../mapInteraction';

describe('mapInteraction', () => {
  it('neighborIndices 开放折线', () => {
    expect(neighborIndices(0, 4, false)).toEqual({ prev: null, next: 1 });
    expect(neighborIndices(3, 4, false)).toEqual({ prev: 2, next: null });
    expect(neighborIndices(1, 4, false)).toEqual({ prev: 0, next: 2 });
  });

  it('neighborIndices 闭合折线', () => {
    expect(neighborIndices(0, 4, true)).toEqual({ prev: 3, next: 1 });
    expect(neighborIndices(3, 4, true)).toEqual({ prev: 2, next: 0 });
  });

  it('accumulateWheel 鼠标一格', () => {
    expect(accumulateWheel(0, 100, 0, 1000)).toEqual({ acc: 0, step: -1 });
    expect(accumulateWheel(0, -100, 0, 1000)).toEqual({ acc: 0, step: 1 });
  });

  it('accumulateWheel 触控板小步累积', () => {
    let state = { acc: 0, step: 0 as -1 | 0 | 1 };
    for (let i = 0; i < 3; i++) {
      state = accumulateWheel(state.acc, 30, 0, 16);
      expect(state.step).toBe(0);
    }
    state = accumulateWheel(state.acc, 30, 0, 16);
    expect(state).toEqual({ acc: 0, step: -1 });
  });

  it('accumulateWheel 超时清零', () => {
    expect(accumulateWheel(90, 30, 0, 500)).toEqual({ acc: 30, step: 0 });
  });

  it('accumulateWheel 行模式', () => {
    expect(accumulateWheel(0, 3, 1, 100)).toEqual({ acc: 0, step: -1 });
  });
});
