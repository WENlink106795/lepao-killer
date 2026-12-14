/**
 * Browser-preview offline sandbox state & tick simulation driver.
 * Active only when `window.__TAURI_INTERNALS__` is absent.
 */

import { bearingDeg, formatPaceS, haversineM, offsetMeters, wgs84ToGcj02 } from '../geo';
import type {
  AppState,
  CampusProfile,
  LatLon,
  LoopType,
  RoadEdge,
  RouteMode,
  VirtualCheckpoint,
} from '../types';

export const BEIJING_DEFAULT_CAMPUS: CampusProfile = {
  schemaVersion: 1,
  campusId: 'beijing-default',
  campusName: '默认区域（北京）',
  shortName: '默认区域（北京）',
  address: '北京市',
  defaultStart: { lat: 39.9042, lon: 116.4074 },
  stadiumAnchors: [],
  bbox: [39.88, 116.25, 40.03, 116.45],
  landmarks: [],
};

export const mockRoadEdges: RoadEdge[] = [
  { lat1: 39.9062, lon1: 116.4035, lat2: 39.9062, lon2: 116.4115, kind: 'main_avenue' },
  { lat1: 39.9042, lon1: 116.4035, lat2: 39.9042, lon2: 116.4115, kind: 'main_avenue' },
  { lat1: 39.9018, lon1: 116.4035, lat2: 39.9018, lon2: 116.4115, kind: 'main_avenue' },
  { lat1: 39.9065, lon1: 116.4052, lat2: 39.9012, lon2: 116.4052, kind: 'north_south' },
  { lat1: 39.9065, lon1: 116.4074, lat2: 39.9012, lon2: 116.4074, kind: 'north_south' },
  { lat1: 39.9065, lon1: 116.4096, lat2: 39.9012, lon2: 116.4096, kind: 'north_south' },
];

export interface MockInternals {
  state: AppState;
  undoStack: Array<{ waypoints: LatLon[]; segmentSnap: boolean[]; mode: RouteMode; loopType: LoopType }>;
  redoStack: Array<{ waypoints: LatLon[]; segmentSnap: boolean[]; mode: RouteMode; loopType: LoopType }>;
  joystick: { bearingDeg: number; strength: number } | null;
  manualSpeedMs: number | null;
  routeProgressM: number;
  lastTickAt: number;
  logSeq: number;
  simTimeS: number;
  pausedRouteSig: string | null;
}

let _mock: MockInternals | null = null;

export function nowTimeStr(): string {
  return new Date().toTimeString().slice(0, 8);
}

export function appendMockLog(
  m: MockInternals,
  level: 'info' | 'warn' | 'error' | 'success',
  message: string
) {
  m.logSeq += 1;
  m.state.tick.logs = [
    ...m.state.tick.logs.slice(-79),
    { id: m.logSeq, time: nowTimeStr(), level, message },
  ];
}

function computeStadiumEllipse(anchors: LatLon[]): { inner: LatLon[]; outer: LatLon[]; track: LatLon[] } {
  if (anchors.length < 4) return { inner: [], outer: [], track: anchors };
  const center = anchors.reduce(
    (acc, p) => ({ lat: acc.lat + p.lat / anchors.length, lon: acc.lon + p.lon / anchors.length }),
    { lat: 0, lon: 0 }
  );
  const track: LatLon[] = [];
  const inner: LatLon[] = [];
  const outer: LatLon[] = [];
  const steps = 48;
  for (let i = 0; i <= steps; i++) {
    const t = (i / steps) * Math.PI * 2;
    const north = Math.cos(t) * 86;
    const east = Math.sin(t) * 44;
    track.push(offsetMeters(center, north, east));
    inner.push(offsetMeters(center, north * 0.9, east * 0.84));
    outer.push(offsetMeters(center, north * 1.1, east * 1.16));
  }
  return { inner, outer, track };
}

function buildPolylineResolved(m: MockInternals) {
  const r = m.state.route;
  const wps = r.waypoints;
  r.stadiumInnerLoop = [];
  r.stadiumOuterLoop = [];
  if (wps.length >= 2 && r.loopType === 'closed') {
    r.rawPolyline = [...wps, wps[0]];
  } else if (wps.length >= 2 && r.loopType === 'back_and_forth') {
    r.rawPolyline = [...wps, ...wps.slice(0, -1).reverse()];
  } else {
    r.rawPolyline = [...wps];
  }

  const resolved: LatLon[] = [];
  for (let i = 0; i < r.rawPolyline.length; i++) {
    const p = r.rawPolyline[i];
    resolved.push(p);
    if (i + 1 < r.rawPolyline.length) {
      const q = r.rawPolyline[i + 1];
      const segSnap = r.segmentSnap[i % Math.max(1, r.segmentSnap.length)] ?? r.snapRoad;
      if (segSnap && r.snapRoad && haversineM(p, q) > 15) {
        const sway = r.antiStraight ? 0.000045 * Math.sin(i * 1.7 + 0.6) : 0;
        resolved.push({ lat: (p.lat + q.lat) / 2 + sway, lon: (p.lon + q.lon) / 2 - sway * 0.8 });
      }
    }
  }
  r.resolvedPolyline = resolved;
  r.snapSource = r.snapRoad ? '本地离线图谱' : '纯直线模式';
  r.needsOnlineSnap = false;
  r.detourSegments = [];
}

/** Recomputes mock polylines, route metrics, and rejoin guide after a route edit. */
export function rebuildMockRoute(m: MockInternals) {
  const r = m.state.route;
  const wps = r.waypoints;
  if (r.mode === 'stadium') {
    const anchors = wps.length === 6 ? wps : m.state.campus.stadiumAnchors;
    const { inner, outer, track } = computeStadiumEllipse(anchors);
    r.stadiumInnerLoop = inner;
    r.stadiumOuterLoop = outer;
    r.rawPolyline = anchors.length ? [...anchors, anchors[0]] : [];
    r.resolvedPolyline = track;
    r.snapSource = '6点操场参数椭圆';
    r.detourSegments = [];
  } else {
    buildPolylineResolved(m);
  }

  let lapDist = 0;
  for (let i = 1; i < r.resolvedPolyline.length; i++) {
    lapDist += haversineM(r.resolvedPolyline[i - 1], r.resolvedPolyline[i]);
  }
  const targetM = Math.max(100, r.targetKm * 1000);
  const avgPaceS = ((m.state.paceConfig.minPaceMin + m.state.paceConfig.maxPaceMin) / 2) * 60;
  r.routeSig = `${r.mode}:${r.loopType}:${wps.length}:${lapDist.toFixed(1)}`;
  r.inspect = {
    pointCount: wps.length,
    resolvedPointCount: r.resolvedPolyline.length,
    lapDistanceM: lapDist,
    targetDistanceM: targetM,
    estDurationS: (targetM / 1000) * avgPaceS,
    laps: lapDist > 1 ? Math.max(1, Math.round((targetM / lapDist) * 10) / 10) : 0,
    snapSource: r.snapSource,
    detourWarnings: r.detourSegments,
  };

  if (m.pausedRouteSig && m.pausedRouteSig !== r.routeSig && m.state.tick.hasCheckpoint) {
    m.state.tick.routeEditedSincePause = true;
    const closest = findClosestPoint(m.state.tick.currentPos, r.resolvedPolyline);
    if (closest && closest.distM > 2.5) {
      m.state.tick.rejoinGuide = {
        active: true,
        from: m.state.tick.currentPos,
        to: closest.point,
        distanceM: closest.distM,
        routeEdited: true,
      };
    }
  }
}

export function findClosestPoint(
  pos: LatLon,
  poly: LatLon[]
): { point: LatLon; distM: number; alongM: number } | null {
  if (poly.length === 0) return null;
  let bestP = poly[0];
  let bestD = haversineM(pos, poly[0]);
  let bestAlong = 0;
  let acc = 0;
  for (let i = 0; i < poly.length; i++) {
    if (i > 0) acc += haversineM(poly[i - 1], poly[i]);
    const d = haversineM(pos, poly[i]);
    if (d < bestD) {
      bestD = d;
      bestP = poly[i];
      bestAlong = acc;
    }
  }
  return { point: bestP, distM: bestD, alongM: bestAlong };
}

function positionAlongPolyline(poly: LatLon[], distM: number): { pos: LatLon; heading: number } {
  if (poly.length === 0) return { pos: BEIJING_DEFAULT_CAMPUS.defaultStart, heading: 0 };
  if (poly.length === 1) return { pos: poly[0], heading: 0 };
  let total = 0;
  const segLens: number[] = [];
  for (let i = 1; i < poly.length; i++) {
    const l = haversineM(poly[i - 1], poly[i]);
    segLens.push(l);
    total += l;
  }
  if (total < 0.5) return { pos: poly[0], heading: 0 };
  let rem = ((distM % total) + total) % total;
  for (let i = 0; i < segLens.length; i++) {
    const l = segLens[i];
    if (rem <= l || i === segLens.length - 1) {
      const t = l > 0.01 ? rem / l : 0;
      const a = poly[i];
      const b = poly[i + 1];
      return {
        pos: { lat: a.lat + (b.lat - a.lat) * t, lon: a.lon + (b.lon - a.lon) * t },
        heading: bearingDeg(a, b),
      };
    }
    rem -= l;
  }
  return { pos: poly[0], heading: 0 };
}

export function buildCheckpoints(poly: LatLon[]): VirtualCheckpoint[] {
  if (poly.length < 2) return [];
  let total = 0;
  for (let i = 1; i < poly.length; i++) total += haversineM(poly[i - 1], poly[i]);
  const cp1 = positionAlongPolyline(poly, total * 0.34).pos;
  const cp2 = positionAlongPolyline(poly, total * 0.72).pos;
  return [
    { id: 'cp1', label: 'CP1', lat: cp1.lat, lon: cp1.lon, radiusM: 18, punched: false },
    { id: 'cp2', label: 'CP2', lat: cp2.lat, lon: cp2.lon, radiusM: 18, punched: false },
  ];
}

export function pushUndo(m: MockInternals) {
  const r = m.state.route;
  m.undoStack.push({
    waypoints: r.waypoints.map((p) => ({ ...p })),
    segmentSnap: [...r.segmentSnap],
    mode: r.mode,
    loopType: r.loopType,
  });
  if (m.undoStack.length > 40) m.undoStack.shift();
  m.redoStack = [];
  r.canUndo = m.undoStack.length > 0;
  r.canRedo = false;
}

/** Returns the singleton browser-preview mock state, initializing it on first access. */
export function getMock(): MockInternals {
  if (_mock) return _mock;
  const start = { ...BEIJING_DEFAULT_CAMPUS.defaultStart };
  const gcj = wgs84ToGcj02(start.lat, start.lon);
  const paceHistory = Array.from({ length: 24 }, (_, idx) => {
    const wave = Math.sin(idx * 0.4) * 14 + Math.cos(idx * 0.17) * 8;
    const paceS = 358 + wave;
    return {
      tS: idx * 2.5,
      paceS,
      speedMs: 1000 / paceS,
      phase: idx < 5 ? '热身启动' : '巡航波段',
    };
  });

  const m: MockInternals = {
    undoStack: [],
    redoStack: [],
    joystick: null,
    manualSpeedMs: null,
    routeProgressM: 0,
    lastTickAt: Date.now(),
    logSeq: 3,
    simTimeS: 60,
    pausedRouteSig: null,
    state: {
      campus: BEIJING_DEFAULT_CAMPUS,
      startPos: start,
      favorites: [
        { id: 'fav-1', name: '中心参考起点', lat: 39.9042, lon: 116.4074 },
        { id: 'fav-2', name: '奥森南园参考点', lat: 40.015, lon: 116.3925 },
      ],
      presets: [
        {
          name: '北京中轴环线示例 (3.0 km)',
          path: 'preset://beijing_demo_loop.json',
          pointCount: 4,
          distanceM: 1650,
          mode: 'polyline',
          updatedAt: '2026-12-10 11:30',
        },
      ],
      route: {
        mode: 'polyline',
        loopType: 'closed',
        snapRoad: true,
        antiStraight: true,
        targetKm: 3.0,
        waypoints: [],
        segmentSnap: [],
        rawPolyline: [],
        resolvedPolyline: [],
        stadiumInnerLoop: [],
        stadiumOuterLoop: [],
        detourSegments: [],
        snapSource: '本地离线图谱',
        needsOnlineSnap: false,
        canUndo: false,
        canRedo: false,
        routeSig: '',
        inspect: {
          pointCount: 0,
          resolvedPointCount: 0,
          lapDistanceM: 0,
          targetDistanceM: 3000,
          estDurationS: 0,
          laps: 0,
          snapSource: '本地离线图谱',
          detourWarnings: [],
        },
      },
      paceConfig: {
        enabled: true,
        minPaceMin: 5.3333,
        maxPaceMin: 6.6667,
        style: 'steady',
        cornerSlowdown: true,
        jitterRatio: 0.06,
      },
      naturalSway: true,
      holdJoystick: false,
      uiPrefs: {
        accent: 'fog-blue',
        colorMode: 'dark',
        mapLayer: 'dark',
        showRoads: true,
        followRunner: false,
        amapKey: '',
      },
      roadSummary: {
        label: '无本地路网（点刷新路网加载）',
        edgeCount: 0,
        sourceType: 'none',
      },
      tick: {
        connected: false,
        simMode: true,
        simSpeedMultiplier: 1,
        simAlert: 'none',
        running: false,
        cruiseActive: false,
        hasCheckpoint: false,
        pausedAtCheckpoint: false,
        routeEditedSincePause: false,
        currentPos: start,
        currentGcj: gcj,
        headingDeg: 15,
        speedMs: 0,
        paceSPerKm: 360,
        paceStr: "6'00\"",
        cadenceSpm: 0,
        distanceKm: 0,
        targetKm: 3.0,
        elapsedS: 0,
        etaS: 1080,
        cpDone: 0,
        cpTotal: 2,
        guardState: 'safe',
        guardLabel: '仿真演练就绪',
        pacePhase: '巡航波段',
        paceHistory,
        trail: [],
        rejoinGuide: null,
        checkpoints: [],
        tileStats: { cachedCount: 0, failedCount: 0, loadingCount: 0, memoryCount: 0 },
        mumu: {
          connected: false,
          offlineMode: true,
          vmIndex: 0,
          instanceName: 'MuMu12-Android12 (预览模式)',
          androidVersion: '12',
          appVersion: '4.3.1',
          message: '浏览器预览模式 · 已启用仿真演练',
        },
        logs: [
          { id: 1, time: nowTimeStr(), level: 'info', message: 'Sotto 控制台已就绪（浏览器预览沙盒）' },
          { id: 2, time: nowTimeStr(), level: 'success', message: '已载入默认区域（北京），支持 GPS 自动定位或导入 .campus.json' },
          { id: 3, time: nowTimeStr(), level: 'info', message: '可直接在画布规划控制点，或切到「摇杆巡航」体验随机配速与断点续跑' },
        ],
      },
    },
  };
  rebuildMockRoute(m);
  m.state.tick.checkpoints = buildCheckpoints(m.state.route.resolvedPolyline);
  _mock = m;
  return m;
}

function computeMockPaceTarget(m: MockInternals): { targetPaceS: number; phase: string } {
  const tick = m.state.tick;
  const cfg = m.state.paceConfig;
  const minS = Math.min(cfg.minPaceMin, cfg.maxPaceMin) * 60;
  const maxS = Math.max(cfg.minPaceMin, cfg.maxPaceMin) * 60;
  const midS = (minS + maxS) / 2;
  const halfSpan = Math.max(8, (maxS - minS) / 2);

  if (m.manualSpeedMs !== null) {
    return { targetPaceS: 1000 / Math.max(0.8, m.manualSpeedMs), phase: '手动接管' };
  }
  if (!cfg.enabled) {
    return { targetPaceS: midS, phase: '巡航波段' };
  }

  const t = m.simTimeS;
  const progress = Math.min(1, tick.distanceKm / Math.max(0.5, tick.targetKm));
  let targetPaceS = midS;
  let phase = '巡航波段';

  if (tick.elapsedS < 35 && cfg.style === 'steady') {
    targetPaceS = midS + halfSpan * 0.45;
    phase = '热身启动';
  } else if (cfg.style === 'fade') {
    targetPaceS = minS + (maxS - minS) * (0.25 + 0.6 * progress) + Math.sin(t * 0.19) * 9;
    phase = progress > 0.72 ? '末段续航' : '巡航波段';
  } else if (cfg.style === 'wave') {
    targetPaceS = midS + Math.sin(t * 0.22) * halfSpan * 0.78 + Math.cos(t * 0.53) * 6;
  } else if (progress > 0.85) {
    targetPaceS = minS + halfSpan * 0.25 + Math.sin(t * 0.4) * 5;
    phase = '末段提速';
  } else {
    targetPaceS = midS + Math.sin(t * 0.14) * halfSpan * 0.52 + Math.cos(t * 0.41) * 4;
  }

  if (cfg.cornerSlowdown && Math.sin(t * 0.37) > 0.86) {
    targetPaceS = Math.min(maxS + 14, targetPaceS * 1.11);
    phase = '急弯减速';
  }
  return { targetPaceS, phase };
}

function advanceMockMotion(m: MockInternals, stepM: number) {
  const tick = m.state.tick;
  const poly = m.state.route.resolvedPolyline;

  if (m.joystick && m.joystick.strength > 0.05) {
    const moveM = stepM * m.joystick.strength;
    const rad = (m.joystick.bearingDeg * Math.PI) / 180;
    tick.currentPos = offsetMeters(tick.currentPos, Math.cos(rad) * moveM, Math.sin(rad) * moveM);
    tick.headingDeg = m.joystick.bearingDeg;
    tick.distanceKm += moveM / 1000;
    return;
  }
  if (!tick.cruiseActive || poly.length < 2) return;

  if (tick.rejoinGuide?.active) {
    const dist = haversineM(tick.currentPos, tick.rejoinGuide.to);
    if (dist <= Math.max(2.0, stepM)) {
      tick.currentPos = { ...tick.rejoinGuide.to };
      const proj = findClosestPoint(tick.currentPos, poly);
      if (proj) m.routeProgressM = proj.alongM;
      tick.rejoinGuide = null;
      appendMockLog(m, 'success', '已平滑接入新轨迹，恢复沿路巡航');
    } else {
      const b = bearingDeg(tick.currentPos, tick.rejoinGuide.to);
      const rad = (b * Math.PI) / 180;
      tick.currentPos = offsetMeters(tick.currentPos, Math.cos(rad) * stepM, Math.sin(rad) * stepM);
      tick.headingDeg = b;
      tick.rejoinGuide = { ...tick.rejoinGuide, from: tick.currentPos, distanceM: dist - stepM };
    }
    tick.distanceKm += stepM / 1000;
    return;
  }

  m.routeProgressM += stepM;
  const next = positionAlongPolyline(poly, m.routeProgressM);
  tick.currentPos = next.pos;
  tick.headingDeg = next.heading;
  tick.distanceKm += stepM / 1000;
}

/** Advances the browser-preview simulation tick based on elapsed wall time. */
export function advanceMockTick(m: MockInternals) {
  const now = Date.now();
  const rawDt = Math.min(0.5, Math.max(0.01, (now - m.lastTickAt) / 1000));
  m.lastTickAt = now;
  const tick = m.state.tick;
  const dt = rawDt * (tick.simMode ? tick.simSpeedMultiplier : 1);

  if (!tick.running || tick.simAlert !== 'none') {
    if (!tick.running) {
      tick.speedMs = 0;
      tick.cadenceSpm = 0;
    }
    return;
  }

  m.simTimeS += dt;
  const { targetPaceS, phase } = computeMockPaceTarget(m);
  const speedMs = 1000 / Math.max(210, Math.min(630, targetPaceS));
  advanceMockMotion(m, speedMs * dt);

  tick.currentGcj = wgs84ToGcj02(tick.currentPos.lat, tick.currentPos.lon);
  tick.elapsedS += dt;
  tick.speedMs = speedMs;
  tick.paceSPerKm = targetPaceS;
  tick.paceStr = formatPaceS(targetPaceS);
  tick.cadenceSpm = Math.round(154 + (speedMs - 2.3) * 14);
  tick.pacePhase = phase;
  tick.hasCheckpoint = tick.distanceKm > 0.002;
  tick.etaS = Math.max(0, ((tick.targetKm - tick.distanceKm) * 1000) / Math.max(0.8, speedMs));

  const lastHist = tick.paceHistory[tick.paceHistory.length - 1];
  if (!lastHist || m.simTimeS - lastHist.tS >= 1.5) {
    tick.paceHistory = [...tick.paceHistory.slice(-39), { tS: m.simTimeS, paceS: targetPaceS, speedMs, phase }];
  }
  if (tick.trail.length === 0 || haversineM(tick.trail[tick.trail.length - 1], tick.currentPos) > 4) {
    tick.trail = [...tick.trail.slice(-400), { ...tick.currentPos }];
  }

  for (const cp of tick.checkpoints) {
    if (!cp.punched && haversineM(tick.currentPos, { lat: cp.lat, lon: cp.lon }) <= cp.radiusM) {
      cp.punched = true;
      appendMockLog(m, 'success', `虚拟打卡点 ${cp.label} 已触发打卡`);
    }
  }
  tick.cpDone = tick.checkpoints.filter((c) => c.punched).length;
  tick.cpTotal = tick.checkpoints.length;

  if (tick.distanceKm >= tick.targetKm) {
    tick.running = false;
    tick.cruiseActive = false;
    tick.pausedAtCheckpoint = true;
    tick.guardState = 'safe';
    tick.guardLabel = '已完成目标里程';
    appendMockLog(m, 'success', `已达到目标距离 ${tick.targetKm.toFixed(2)} km，自动停表保护`);
  }
}
