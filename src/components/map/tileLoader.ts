/**
 * Deep map tile loader with bounded LRU cache, concurrency cap, priority queue,
 * exponential backoff retries, and parent/child zoom-level fallback draw ops.
 */

import type { MapLayerId, TileFetchResult } from '../../types';

const TILE_SIZE = 256;
const DEFAULT_MAX_ENTRIES = 512;
const DEFAULT_MAX_CONCURRENT = 6;
const RETRY_TICK_MS = 1000;
const PENDING_RETRY_MS = 300;
const MAX_BACKOFF_MS = 30_000;
const MAX_PARENT_ZOOM_DELTA = 3;

/** 一次绘制指令：把 img 的源矩形 (sx,sy,sw,sh) 画到「目标瓦片自身坐标系」的 (dx,dy,dw,dh)。 */
export interface TileDrawOp {
  img: CanvasImageSource;
  sx: number;
  sy: number;
  sw: number;
  sh: number;
  dx: number;
  dy: number;
  dw: number;
  dh: number;
}

export interface TileLoaderOptions {
  maxEntries?: number;
  maxConcurrent?: number;
  fetchTile: (layer: MapLayerId, z: number, x: number, y: number) => Promise<TileFetchResult>;
  loadImage: (src: string) => Promise<CanvasImageSource>;
  now?: () => number;
  onChange: () => void;
}

export interface ViewportTiles {
  layer: MapLayerId;
  z: number;
  tiles: Array<{ x: number; y: number }>;
  center: { x: number; y: number };
}

interface TileTask {
  key: string;
  layer: MapLayerId;
  z: number;
  x: number;
  y: number;
}

interface RetryEntry {
  task: TileTask;
  nextRetryAt: number;
}

function tileKey(layer: MapLayerId, z: number, x: number, y: number): string {
  return `${layer}/${z}/${x}/${y}`;
}

/** 第 n 次失败后的等待时间：1s, 2s, 4s, 8s, 16s, 之后封顶 30s。attempt 从 1 开始。 */
export function backoffMs(attempt: number): number {
  const safeAttempt = Math.max(1, Math.floor(attempt));
  return Math.min(MAX_BACKOFF_MS, 1000 * Math.pow(2, safeAttempt - 1));
}

/** 父级裁剪：子瓦片 (x,y) 上溯 dz 级后的父瓦片坐标与源矩形。size = 256 >> dz。 */
export function parentSourceRect(
  x: number,
  y: number,
  dz: number
): { px: number; py: number; sx: number; sy: number; size: number } {
  const px = x >> dz;
  const py = y >> dz;
  const size = TILE_SIZE >> dz;
  const sx = (x - (px << dz)) * size;
  const sy = (y - (py << dz)) * size;
  return { px, py, sx, sy, size };
}

/** 只统计 ready 项的 LRU；get 会刷新新近度；超过上限淘汰最久未用的，但 pinned 集合里的键不淘汰。 */
export class LruMap<K, V> {
  private readonly map = new Map<K, V>();
  private readonly maxEntries: number;

  constructor(maxEntries = DEFAULT_MAX_ENTRIES) {
    this.maxEntries = Math.max(1, Math.floor(maxEntries));
  }

  get size(): number {
    return this.map.size;
  }

  has(key: K): boolean {
    return this.map.has(key);
  }

  /** Read without refreshing recency (used for fallback lookups). */
  peek(key: K): V | undefined {
    return this.map.get(key);
  }

  get(key: K): V | undefined {
    if (!this.map.has(key)) return undefined;
    const val = this.map.get(key) as V;
    this.map.delete(key);
    this.map.set(key, val);
    return val;
  }

  set(key: K, value: V, pinned?: Set<K>): void {
    if (this.map.has(key)) {
      this.map.delete(key);
    }
    this.map.set(key, value);
    this.evict(pinned ?? new Set<K>());
  }

  delete(key: K): boolean {
    return this.map.delete(key);
  }

  clear(): void {
    this.map.clear();
  }

  evict(pinned: Set<K> = new Set<K>()): number {
    let removed = 0;
    for (const key of this.map.keys()) {
      if (this.map.size <= this.maxEntries) break;
      if (pinned.has(key)) continue;
      this.map.delete(key);
      removed += 1;
    }
    return removed;
  }
}

/** Coordinates viewport-prioritized tile fetching, bounded concurrency, backoff retries, and fallback draw ops. */
export class TileLoader {
  private readonly opts: TileLoaderOptions;
  private readonly maxConcurrent: number;
  private readonly now: () => number;
  private readonly ready: LruMap<string, CanvasImageSource>;
  private readonly queued = new Map<string, TileTask>();
  private readonly inflight = new Set<string>();
  private readonly retryMap = new Map<string, RetryEntry>();
  private readonly attemptsMap = new Map<string, number>();
  private readonly offlineKeys = new Set<string>();

  private viewport: ViewportTiles | null = null;
  private viewportKeys = new Set<string>();
  private retryTimer: ReturnType<typeof setInterval> | null = null;
  private generation = 0;
  private disposed = false;

  constructor(opts: TileLoaderOptions) {
    this.opts = opts;
    this.maxConcurrent = Math.max(1, opts.maxConcurrent ?? DEFAULT_MAX_CONCURRENT);
    this.now = opts.now ?? (() => Date.now());
    this.ready = new LruMap<string, CanvasImageSource>(opts.maxEntries ?? DEFAULT_MAX_ENTRIES);
  }

  /** 声明当前视野需要哪些瓦片：重排队列、丢弃不再需要的「尚未发出」请求、补发到期的重试。 */
  setViewport(v: ViewportTiles): void {
    if (this.disposed) return;
    this.viewport = v;

    if (v.layer === 'offline') {
      this.viewportKeys = new Set();
      this.queued.clear();
      this.ready.evict(this.viewportKeys);
      this.syncRetryTimer();
      return;
    }

    const nextKeys = new Set<string>();
    for (const t of v.tiles) {
      nextKeys.add(tileKey(v.layer, v.z, t.x, t.y));
    }
    this.viewportKeys = nextKeys;

    for (const key of this.queued.keys()) {
      if (!nextKeys.has(key)) {
        this.queued.delete(key);
      }
    }
    this.ready.evict(nextKeys);

    const curNow = this.now();
    for (const t of v.tiles) {
      const key = tileKey(v.layer, v.z, t.x, t.y);
      if (this.ready.has(key) || this.inflight.has(key) || this.queued.has(key) || this.offlineKeys.has(key)) {
        continue;
      }
      const retry = this.retryMap.get(key);
      if (retry) {
        if (curNow < retry.nextRetryAt) continue;
        this.retryMap.delete(key);
      }
      this.queued.set(key, { key, layer: v.layer, z: v.z, x: t.x, y: t.y });
    }

    this.syncRetryTimer();
    this.pump();
  }

  /** 取某个瓦片的绘制指令：精确命中 → 父级（最多上溯 3 级，裁剪放大）→ 子级（下探 1 级，最多 4 张拼合）→ 空数组。 */
  getDrawOps(layer: MapLayerId, z: number, x: number, y: number): TileDrawOp[] {
    if (layer === 'offline') return [];
    const exact = this.ready.get(tileKey(layer, z, x, y));
    if (exact) {
      return [{ img: exact, sx: 0, sy: 0, sw: TILE_SIZE, sh: TILE_SIZE, dx: 0, dy: 0, dw: TILE_SIZE, dh: TILE_SIZE }];
    }

    for (let dz = 1; dz <= MAX_PARENT_ZOOM_DELTA; dz++) {
      if (z - dz < 0) break;
      const p = parentSourceRect(x, y, dz);
      const parentImg = this.ready.peek(tileKey(layer, z - dz, p.px, p.py));
      if (parentImg) {
        return [{ img: parentImg, sx: p.sx, sy: p.sy, sw: p.size, sh: p.size, dx: 0, dy: 0, dw: TILE_SIZE, dh: TILE_SIZE }];
      }
    }

    const ops: TileDrawOp[] = [];
    const half = TILE_SIZE / 2;
    for (let i = 0; i <= 1; i++) {
      for (let j = 0; j <= 1; j++) {
        const childImg = this.ready.peek(tileKey(layer, z + 1, x * 2 + i, y * 2 + j));
        if (childImg) {
          ops.push({
            img: childImg,
            sx: 0,
            sy: 0,
            sw: TILE_SIZE,
            sh: TILE_SIZE,
            dx: i * half,
            dy: j * half,
            dw: half,
            dh: half,
          });
        }
      }
    }
    return ops;
  }

  /** 清空所有失败退避（手动「重试」按钮）。 */
  retryAllFailed(): void {
    if (this.disposed) return;
    this.retryMap.clear();
    this.attemptsMap.clear();
    this.offlineKeys.clear();
    this.syncRetryTimer();
    if (this.viewport) {
      this.setViewport(this.viewport);
    }
  }

  /** 清空全部缓存与队列（清空瓦片缓存后调用）。 */
  clear(): void {
    this.generation += 1;
    this.ready.clear();
    this.queued.clear();
    this.inflight.clear();
    this.retryMap.clear();
    this.attemptsMap.clear();
    this.offlineKeys.clear();
    this.syncRetryTimer();
  }

  /** 停止内部计时器（组件卸载时调用）。 */
  dispose(): void {
    this.disposed = true;
    this.clear();
    this.viewport = null;
    this.viewportKeys.clear();
  }

  stats(): { entries: number; inflight: number; queued: number; failed: number } {
    return {
      entries: this.ready.size,
      inflight: this.inflight.size,
      queued: this.queued.size,
      failed: this.retryMap.size,
    };
  }

  private pickNextTask(): TileTask | null {
    if (this.queued.size === 0) return null;
    const vp = this.viewport;
    let best: TileTask | null = null;
    let bestTier = 2;
    let bestDist = Infinity;

    for (const task of this.queued.values()) {
      const tier = vp && task.layer === vp.layer && task.z === vp.z ? 0 : 1;
      const dist = vp ? Math.hypot(task.x + 0.5 - vp.center.x, task.y + 0.5 - vp.center.y) : 0;
      if (tier < bestTier || (tier === bestTier && dist < bestDist)) {
        best = task;
        bestTier = tier;
        bestDist = dist;
      }
    }
    if (best) {
      this.queued.delete(best.key);
    }
    return best;
  }

  private pump(): void {
    while (!this.disposed && this.inflight.size < this.maxConcurrent && this.queued.size > 0) {
      const next = this.pickNextTask();
      if (!next) break;
      this.inflight.add(next.key);
      void this.runTask(next, this.generation);
    }
  }

  private async runTask(task: TileTask, gen: number): Promise<void> {
    const { key, layer, z, x, y } = task;
    try {
      const res = await this.opts.fetchTile(layer, z, x, y);
      if (this.disposed || gen !== this.generation) return;

      if (res.status === 'ok' && res.dataUrl) {
        try {
          const img = await this.opts.loadImage(res.dataUrl);
          if (this.disposed || gen !== this.generation) return;
          this.ready.set(key, img, this.viewportKeys);
          this.retryMap.delete(key);
          this.attemptsMap.delete(key);
          this.opts.onChange();
        } catch {
          if (this.disposed || gen !== this.generation) return;
          this.scheduleRetry(task, 0, true);
        }
        return;
      }

      if (res.status === 'offline') {
        this.offlineKeys.add(key);
        this.retryMap.delete(key);
        this.attemptsMap.delete(key);
        return;
      }

      if (res.status === 'pending') {
        const waitMs = res.retryAfterMs > 0 ? res.retryAfterMs : PENDING_RETRY_MS;
        this.scheduleRetry(task, waitMs, false);
        return;
      }

      this.scheduleRetry(task, res.retryAfterMs ?? 0, true);
    } catch {
      if (this.disposed || gen !== this.generation) return;
      this.scheduleRetry(task, 0, true);
    } finally {
      if (!this.disposed && gen === this.generation) {
        this.inflight.delete(key);
        this.syncRetryTimer();
        this.pump();
      }
    }
  }

  private scheduleRetry(task: TileTask, retryAfterMs: number, incrementAttempts: boolean): void {
    const prevAttempts = this.attemptsMap.get(task.key) ?? 0;
    const attempts = incrementAttempts ? prevAttempts + 1 : prevAttempts;
    if (incrementAttempts) {
      this.attemptsMap.set(task.key, attempts);
    }
    const delay = incrementAttempts
      ? Math.max(retryAfterMs, backoffMs(attempts))
      : retryAfterMs;
    this.retryMap.set(task.key, {
      task,
      nextRetryAt: this.now() + delay,
    });
  }

  private tickRetries(): void {
    if (this.disposed) return;
    const curNow = this.now();
    let enqueuedAny = false;
    for (const [key, entry] of this.retryMap.entries()) {
      if (curNow < entry.nextRetryAt) continue;
      if (!this.viewportKeys.has(key)) continue;
      this.retryMap.delete(key);
      if (!this.ready.has(key) && !this.inflight.has(key) && !this.queued.has(key)) {
        this.queued.set(key, entry.task);
        enqueuedAny = true;
      }
    }
    this.syncRetryTimer();
    if (enqueuedAny) {
      this.pump();
    }
  }

  private syncRetryTimer(): void {
    if (!this.disposed && this.retryMap.size > 0) {
      if (!this.retryTimer) {
        this.retryTimer = setInterval(() => this.tickRetries(), RETRY_TICK_MS);
      }
    } else if (this.retryTimer) {
      clearInterval(this.retryTimer);
      this.retryTimer = null;
    }
  }
}
