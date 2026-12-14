import { afterEach, describe, expect, it, vi } from 'vitest';
import type { MapLayerId, TileFetchResult } from '../../../types';
import { backoffMs, LruMap, parentSourceRect, TileLoader } from '../tileLoader';

function fakeImage(id: string): CanvasImageSource {
  return { id } as unknown as CanvasImageSource;
}

function okResult(url = 'data:image/png;base64,ok'): TileFetchResult {
  return { dataUrl: url, fromCache: false, failed: false, status: 'ok', retryAfterMs: 0 };
}

function pendingResult(retryAfterMs = 300): TileFetchResult {
  return { dataUrl: null, fromCache: false, failed: false, status: 'pending', retryAfterMs };
}

function failedResult(retryAfterMs = 0): TileFetchResult {
  return { dataUrl: null, fromCache: false, failed: true, status: 'failed', retryAfterMs };
}

async function flushMicrotasks(rounds = 6): Promise<void> {
  for (let i = 0; i < rounds; i++) {
    await Promise.resolve();
  }
}

describe('tileLoader', () => {
  afterEach(() => {
    vi.useRealTimers();
  });

  it('backoffMs 序列', () => {
    expect([1, 2, 3, 4, 5, 6, 9].map(backoffMs)).toEqual([
      1000, 2000, 4000, 8000, 16000, 30000, 30000,
    ]);
  });

  it('parentSourceRect', () => {
    expect(parentSourceRect(5, 6, 1)).toEqual({ px: 2, py: 3, size: 128, sx: 128, sy: 0 });
    expect(parentSourceRect(5, 6, 2)).toEqual({ px: 1, py: 1, size: 64, sx: 64, sy: 128 });
  });

  it('LruMap 淘汰与刷新', () => {
    const lru = new LruMap<string, number>(2);
    lru.set('a', 1);
    lru.set('b', 2);
    expect(lru.get('a')).toBe(1);
    lru.set('c', 3);

    expect(lru.has('b')).toBe(false);
    expect(lru.has('a')).toBe(true);
    expect(lru.has('c')).toBe(true);

    // Pinned keys are never evicted even when exceeding maxEntries.
    lru.set('d', 4, new Set(['a']));
    expect(lru.has('a')).toBe(true);
    expect(lru.has('c')).toBe(false);
    expect(lru.has('d')).toBe(true);
  });

  it('并发不超过 6', () => {
    const fetchTile = vi.fn(() => new Promise<TileFetchResult>(() => {}));
    const loader = new TileLoader({
      fetchTile,
      loadImage: async (src) => fakeImage(src),
      onChange: vi.fn(),
    });

    const tiles = Array.from({ length: 20 }, (_, i) => ({ x: 100 + i, y: 200 }));
    loader.setViewport({ layer: 'dark', z: 16, tiles, center: { x: 100, y: 200 } });

    expect(fetchTile).toHaveBeenCalledTimes(6);
    expect(loader.stats().inflight).toBe(6);
    expect(loader.stats().queued).toBe(14);
    loader.dispose();
  });

  it('切换视野丢弃未发出的请求', async () => {
    const resolvers: Array<(res: TileFetchResult) => void> = [];
    const requested: Array<{ layer: MapLayerId; z: number; x: number; y: number }> = [];
    const fetchTile = vi.fn((layer: MapLayerId, z: number, x: number, y: number) => {
      requested.push({ layer, z, x, y });
      return new Promise<TileFetchResult>((resolve) => {
        resolvers.push(resolve);
      });
    });

    const loader = new TileLoader({
      fetchTile,
      loadImage: async (src) => fakeImage(src),
      onChange: vi.fn(),
    });

    const oldTiles = Array.from({ length: 20 }, (_, i) => ({ x: 10 + i, y: 20 }));
    loader.setViewport({ layer: 'dark', z: 16, tiles: oldTiles, center: { x: 10, y: 20 } });
    expect(requested).toHaveLength(6);

    const newTiles = Array.from({ length: 4 }, (_, i) => ({ x: 30 + i, y: 40 }));
    loader.setViewport({ layer: 'dark', z: 17, tiles: newTiles, center: { x: 30, y: 40 } });

    for (const r of resolvers.splice(0, 6)) {
      r(okResult());
    }
    await flushMicrotasks();

    const followUps = requested.slice(6);
    expect(followUps).toHaveLength(4);
    expect(followUps.every((r) => r.z === 17)).toBe(true);
    loader.dispose();
  });

  it('pending 300ms 后重查', async () => {
    vi.useFakeTimers();
    let callCount = 0;
    const fetchTile = vi.fn(async () => {
      callCount += 1;
      return callCount === 1 ? pendingResult(300) : failedResult(0);
    });

    const loader = new TileLoader({
      fetchTile,
      loadImage: async (src) => fakeImage(src),
      onChange: vi.fn(),
    });

    loader.setViewport({ layer: 'dark', z: 16, tiles: [{ x: 1, y: 2 }], center: { x: 1, y: 2 } });
    await flushMicrotasks();
    expect(fetchTile).toHaveBeenCalledTimes(1);

    await vi.advanceTimersByTimeAsync(299);
    await flushMicrotasks();
    expect(fetchTile).toHaveBeenCalledTimes(1);

    // Timer ticks at 1000ms: pending (300ms) is due and retried; 2nd call returns failed -> backoff 1s (not 2s), proving attempts was not incremented by pending.
    await vi.advanceTimersByTimeAsync(701);
    await flushMicrotasks();
    expect(fetchTile).toHaveBeenCalledTimes(2);

    // Verify attempts remained 0 before the first failure -> next retry waits 1000ms (not 2000ms).
    await vi.advanceTimersByTimeAsync(1000);
    await flushMicrotasks();
    expect(fetchTile).toHaveBeenCalledTimes(3);
    loader.dispose();
  });

  it('failed 按退避重试', async () => {
    vi.useFakeTimers();
    const fetchTile = vi.fn(async () => failedResult(0));
    const loader = new TileLoader({
      fetchTile,
      loadImage: async (src) => fakeImage(src),
      onChange: vi.fn(),
    });

    loader.setViewport({ layer: 'dark', z: 16, tiles: [{ x: 3, y: 4 }], center: { x: 3, y: 4 } });
    await flushMicrotasks();
    expect(fetchTile).toHaveBeenCalledTimes(1);

    // 1st failure -> backoff 1000ms: no retry before 1000ms.
    await vi.advanceTimersByTimeAsync(999);
    await flushMicrotasks();
    expect(fetchTile).toHaveBeenCalledTimes(1);

    // At 1000ms -> retries (call #2), fails again -> backoff 2000ms.
    await vi.advanceTimersByTimeAsync(1);
    await flushMicrotasks();
    expect(fetchTile).toHaveBeenCalledTimes(2);

    // 1000ms after 2nd failure -> still waiting (needs 2000ms).
    await vi.advanceTimersByTimeAsync(1000);
    await flushMicrotasks();
    expect(fetchTile).toHaveBeenCalledTimes(2);

    // 2000ms after 2nd failure -> retries (call #3).
    await vi.advanceTimersByTimeAsync(1000);
    await flushMicrotasks();
    expect(fetchTile).toHaveBeenCalledTimes(3);
    loader.dispose();
  });

  it('getDrawOps 父级兜底', async () => {
    const parentImg = fakeImage('parent-15-2-3');
    const loader = new TileLoader({
      fetchTile: async (_layer, z, x, y) => okResult(`${z}/${x}/${y}`),
      loadImage: async () => parentImg,
      onChange: vi.fn(),
    });

    loader.setViewport({ layer: 'dark', z: 15, tiles: [{ x: 2, y: 3 }], center: { x: 2, y: 3 } });
    await flushMicrotasks();

    const ops = loader.getDrawOps('dark', 16, 5, 6);
    expect(ops).toEqual([
      { img: parentImg, sx: 128, sy: 0, sw: 128, sh: 128, dx: 0, dy: 0, dw: 256, dh: 256 },
    ]);
    loader.dispose();
  });

  it('getDrawOps 子级兜底', async () => {
    const imgs = new Map<string, CanvasImageSource>();
    const loader = new TileLoader({
      fetchTile: async (_layer, z, x, y) => okResult(`${z}/${x}/${y}`),
      loadImage: async (src) => {
        const img = fakeImage(src);
        imgs.set(src, img);
        return img;
      },
      onChange: vi.fn(),
    });

    // Ready two children at z=17 under z=16 (5, 6) -> (10, 12) and (11, 13)
    loader.setViewport({
      layer: 'dark',
      z: 17,
      tiles: [{ x: 10, y: 12 }, { x: 11, y: 13 }],
      center: { x: 10.5, y: 12.5 },
    });
    await flushMicrotasks();

    const ops = loader.getDrawOps('dark', 16, 5, 6);
    expect(ops).toEqual([
      { img: imgs.get('17/10/12'), sx: 0, sy: 0, sw: 256, sh: 256, dx: 0, dy: 0, dw: 128, dh: 128 },
      { img: imgs.get('17/11/13'), sx: 0, sy: 0, sw: 256, sh: 256, dx: 128, dy: 128, dw: 128, dh: 128 },
    ]);
    loader.dispose();
  });
});
