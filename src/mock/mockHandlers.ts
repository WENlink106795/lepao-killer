/**
 * Table-driven mock IPC handler dispatch for browser preview mode.
 * Replaces the monolithic switch statement with small per-command handlers.
 */

import { formatPaceS, haversineM, wgs84ToGcj02 } from '../geo';
import type {
  FavoriteSpot,
  LoopType,
  NetworkReport,
  OfflineEstimate,
  OfflineJobStatus,
  PaceConfig,
  PreflightReport,
  PresetEntry,
  RouteMode,
  UiPrefs,
  UpdateInfo,
} from '../types';
import {
  advanceMockTick,
  appendMockLog,
  buildCheckpoints,
  findClosestPoint,
  getMock,
  mockRoadEdges,
  nowTimeStr,
  pushUndo,
  rebuildMockRoute,
  type MockInternals,
} from './mockState';

type MockHandler = (m: MockInternals, args: Record<string, unknown>) => unknown;

const OFFLINE_MOCK_LIMIT = 5000;
const OFFLINE_TILES_PER_KM2: Record<number, number> = {
  14: 0.25,
  15: 1.0,
  16: 4.0,
  17: 16.0,
  18: 64.0,
};

interface MockOfflineJobState {
  status: OfflineJobStatus;
  includeRoads: boolean;
  startedAt: number;
}

const mockOfflineJob: MockOfflineJobState = {
  status: {
    jobId: 0,
    state: 'idle',
    total: 0,
    done: 0,
    skipped: 0,
    failed: 0,
    bytes: 0,
    roadsState: 'skipped',
    message: '',
    elapsedMs: 0,
  },
  includeRoads: false,
  startedAt: 0,
};

function computeMockOfflineEstimate(args: Record<string, unknown>): OfflineEstimate {
  const rawLayers = Array.isArray(args.layers) ? args.layers.map(String) : [];
  const layers = Array.from(new Set(rawLayers.filter((l) => l && l !== 'offline')));
  if (layers.length === 0) {
    throw new Error('请至少选择一个底图图层');
  }
  const zMin = Number(args.zMin);
  const zMax = Number(args.zMax);
  if (!Number.isInteger(zMin) || !Number.isInteger(zMax) || zMin < 14 || zMax > 18 || zMin > zMax) {
    throw new Error('层级需在 Z14~Z18 之间');
  }
  const latMin = Number(args.latMin);
  const lonMin = Number(args.lonMin);
  const latMax = Number(args.latMax);
  const lonMax = Number(args.lonMax);
  if (
    !Number.isFinite(latMin) || !Number.isFinite(lonMin) ||
    !Number.isFinite(latMax) || !Number.isFinite(lonMax) ||
    latMax <= latMin || lonMax <= lonMin
  ) {
    throw new Error('框选范围坐标无效');
  }

  const midLat = (latMin + latMax) / 2;
  const midLon = (lonMin + lonMax) / 2;
  const widthKm = haversineM({ lat: midLat, lon: lonMin }, { lat: midLat, lon: lonMax }) / 1000;
  const heightKm = haversineM({ lat: latMin, lon: midLon }, { lat: latMax, lon: midLon }) / 1000;
  const areaKm2 = Math.max(0.01, widthKm * heightKm);

  let zoomCoefSum = 0;
  for (let z = zMin; z <= zMax; z++) {
    zoomCoefSum += OFFLINE_TILES_PER_KM2[z] ?? 16;
  }
  const perLayer = Math.max(zMax - zMin + 1, Math.round(areaKm2 * zoomCoefSum));
  const total = perLayer * layers.length;
  const cached = 0;
  const toDownload = total - cached;
  return {
    total,
    cached,
    toDownload,
    estBytes: toDownload * 32 * 1024,
    overLimit: toDownload > OFFLINE_MOCK_LIMIT,
    limit: OFFLINE_MOCK_LIMIT,
  };
}

function handleOfflineStart(args: Record<string, unknown>): OfflineJobStatus {
  if (mockOfflineJob.status.state === 'running') {
    throw new Error('已有离线包正在下载，请等待完成或先取消');
  }
  const est = computeMockOfflineEstimate(args);
  if (est.overLimit) {
    throw new Error('超过单次上限 5000 张，请缩小范围或降低最高层级');
  }
  const includeRoads = Boolean(args.includeRoads);
  mockOfflineJob.includeRoads = includeRoads;
  mockOfflineJob.startedAt = Date.now();
  mockOfflineJob.status = {
    jobId: mockOfflineJob.status.jobId + 1,
    state: 'running',
    total: est.total,
    done: 0,
    skipped: 0,
    failed: 0,
    bytes: 0,
    roadsState: includeRoads ? 'pending' : 'skipped',
    message: `正在下载离线包（0/${est.total}）…`,
    elapsedMs: 0,
  };
  return structuredClone(mockOfflineJob.status);
}

function handleOfflineStatus(m: MockInternals): OfflineJobStatus {
  const s = mockOfflineJob.status;
  if (s.state === 'running') {
    const step = Math.max(1, Math.ceil(s.total / 10));
    s.done = Math.min(s.total, s.done + step);
    s.bytes = s.done * 32 * 1024;
    s.elapsedMs = Date.now() - mockOfflineJob.startedAt;
    if (s.done >= s.total) {
      s.state = 'done';
      s.roadsState = mockOfflineJob.includeRoads ? 'ok' : 'skipped';
      if (mockOfflineJob.includeRoads) {
        m.state.roadSummary = { label: 'OSM 缓存', edgeCount: mockRoadEdges.length, sourceType: 'cache' };
      }
      m.state.tick.tileStats.cachedCount += s.done;
      const mb = (s.bytes / (1024 * 1024)).toFixed(1);
      s.message = `已下载 ${s.done} 张、跳过 ${s.skipped} 张、失败 ${s.failed} 张，约 ${mb} MB${mockOfflineJob.includeRoads ? '；路网：已缓存' : ''}`;
      appendMockLog(m, 'success', s.message);
    } else {
      s.message = `正在下载离线包（${s.done}/${s.total}）…`;
    }
  }
  return structuredClone(s);
}

function handleOfflineCancel(m: MockInternals): OfflineJobStatus {
  const s = mockOfflineJob.status;
  if (s.state === 'running') {
    s.state = 'cancelled';
    s.elapsedMs = Date.now() - mockOfflineJob.startedAt;
    if (s.roadsState === 'pending') {
      s.roadsState = 'skipped';
    }
    s.message = `已取消下载，已保存 ${s.done} 张瓦片`;
    appendMockLog(m, 'info', s.message);
  }
  return structuredClone(s);
}

function handleSearchPlace(m: MockInternals, args: Record<string, unknown>) {
  const q = String(args.query ?? '').trim();
  const coordMatch = q.match(/^(-?\d+(?:\.\d+)?)\s*[,，\s]\s*(-?\d+(?:\.\d+)?)$/);
  if (coordMatch) {
    const lat = Number(coordMatch[1]);
    const lon = Number(coordMatch[2]);
    return [{ name: `指定坐标 ${lat.toFixed(5)}, ${lon.toFixed(5)}`, district: '直接跳转', address: 'WGS-84', lat, lon, source: 'coord' }];
  }
  return m.state.campus.landmarks
    .filter((l) => !q || l.name.includes(q) || l.note.includes(q))
    .map((l) => ({ name: l.name, district: m.state.campus.shortName, address: l.note, lat: l.lat, lon: l.lon, source: 'campus' }));
}

function handleSetStartPosition(m: MockInternals, args: Record<string, unknown>) {
  const lat = Number(args.lat);
  const lon = Number(args.lon);
  m.state.startPos = { lat, lon };
  if (args.moveCurrent) {
    m.state.tick.currentPos = { lat, lon };
    m.state.tick.currentGcj = wgs84ToGcj02(lat, lon);
  }
  appendMockLog(m, 'success', `已确定起点 (${lat.toFixed(5)}, ${lon.toFixed(5)}) 并瞬移到位，可在地图左键点击开始规划路线`);
  return structuredClone(m.state);
}

function handleLocateUserGps(m: MockInternals) {
  const pos = { ...m.state.startPos };
  const gcj = wgs84ToGcj02(pos.lat, pos.lon);
  m.state.startPos = pos;
  m.state.tick.currentPos = pos;
  m.state.tick.currentGcj = gcj;
  appendMockLog(m, 'success', `已通过 默认位置（预览模式） 定位至 (${pos.lat.toFixed(5)}, ${pos.lon.toFixed(5)})`);
  return structuredClone({
    location: { lat: pos.lat, lon: pos.lon, gcjLat: gcj.lat, gcjLon: gcj.lon, source: 'preview_mock', label: '默认位置（预览模式）', accuracyM: 25 },
    state: m.state,
  });
}

function handleRouteUndoRedo(m: MockInternals, isUndo: boolean) {
  const fromStack = isUndo ? m.undoStack : m.redoStack;
  const toStack = isUndo ? m.redoStack : m.undoStack;
  const item = fromStack.pop();
  if (item) {
    toStack.push({
      waypoints: m.state.route.waypoints.map((p) => ({ ...p })),
      segmentSnap: [...m.state.route.segmentSnap],
      mode: m.state.route.mode,
      loopType: m.state.route.loopType,
    });
    m.state.route.waypoints = item.waypoints;
    m.state.route.segmentSnap = item.segmentSnap;
    m.state.route.mode = item.mode;
    m.state.route.loopType = item.loopType;
    rebuildMockRoute(m);
  }
  m.state.route.canUndo = m.undoStack.length > 0;
  m.state.route.canRedo = m.redoStack.length > 0;
  return structuredClone(m.state.route);
}

function handleLoadStadium6(m: MockInternals) {
  if (m.state.campus.stadiumAnchors.length !== 6) {
    throw new Error('当前未导入包含 6 点操场坐标的校区侧载文件（.campus.json），请先在「设备与配置」导入校区文件或直接在地图点选路线。');
  }
  pushUndo(m);
  m.state.route.mode = 'stadium';
  m.state.route.waypoints = m.state.campus.stadiumAnchors.map((p) => ({ ...p }));
  m.state.route.segmentSnap = m.state.route.waypoints.map(() => true);
  rebuildMockRoute(m);
  m.state.tick.checkpoints = buildCheckpoints(m.state.route.resolvedPolyline);
  m.state.tick.cpTotal = m.state.tick.checkpoints.length;
  appendMockLog(m, 'success', `已载入「${m.state.campus.shortName}」6点标准操场轨迹`);
  return structuredClone(m.state.route);
}

function handleStartCruise(m: MockInternals, args: Record<string, unknown>) {
  const poly = m.state.route.resolvedPolyline;
  if (poly.length < 2) {
    appendMockLog(m, 'warn', '请先在地图上规划至少 2 个控制点或载入 6 点操场');
    return structuredClone(m.state.tick);
  }
  if (Boolean(args.restart) || !m.state.tick.hasCheckpoint) {
    m.routeProgressM = 0;
    m.state.tick.distanceKm = 0;
    m.state.tick.elapsedS = 0;
    m.state.tick.trail = [];
    m.state.tick.currentPos = { ...poly[0] };
    m.state.tick.currentGcj = wgs84ToGcj02(poly[0].lat, poly[0].lon);
    m.state.tick.checkpoints = buildCheckpoints(poly);
    m.state.tick.cpDone = 0;
    m.state.tick.cpTotal = m.state.tick.checkpoints.length;
    m.state.tick.rejoinGuide = null;
    m.state.tick.routeEditedSincePause = false;
    appendMockLog(m, 'success', '已从起点开始沿路巡航');
  } else {
    const closest = findClosestPoint(m.state.tick.currentPos, poly);
    if (closest && closest.distM > 2.5) {
      m.state.tick.rejoinGuide = { active: true, from: { ...m.state.tick.currentPos }, to: closest.point, distanceM: closest.distM, routeEdited: m.state.tick.routeEditedSincePause };
      appendMockLog(m, 'success', `断点继续：将从当前位置平滑接入轨迹 (${closest.distM.toFixed(1)} m)`);
    } else {
      m.state.tick.rejoinGuide = null;
      appendMockLog(m, 'success', '断点继续沿路巡航（零瞬移）');
    }
  }
  m.state.tick.running = true;
  m.state.tick.cruiseActive = true;
  m.state.tick.pausedAtCheckpoint = false;
  m.state.tick.simAlert = 'none';
  m.state.tick.guardState = 'safe';
  m.state.tick.guardLabel = m.state.tick.simMode ? '仿真巡航中' : '巡航保护中';
  m.pausedRouteSig = m.state.route.routeSig;
  return structuredClone(m.state.tick);
}

function handlePreflightCheck(m: MockInternals): PreflightReport {
  const report: PreflightReport = {
    ok: true,
    vmIndex: 0,
    androidVersion: '12',
    appVersion: '4.3.1',
    items: [
      { id: 'android', label: 'Android 12 强锁检查', status: 'pass', detail: '已锁定 Android 12 实例 (#0)' },
      { id: 'adb', label: 'ADB 与竖屏分辨率', status: 'pass', detail: '1080×1920 竖屏 · 480dpi' },
      { id: 'app', label: '步道乐跑 4.3.1 安装', status: 'pass', detail: 'com.lptiyu.tanke v4.3.1 (SHA256 已验)' },
      { id: 'root', label: 'ROOT 与调试状态', status: 'pass', detail: 'root_permission=false' },
      { id: 'mock', label: 'Mock Location 隐身', status: 'pass', detail: '使用 MuMu 底层虚拟定位' },
      { id: 'fp', label: '设备指纹与只读系统盘', status: 'pass', detail: 'system_disk_readonly=true' },
      { id: 'sensor', label: '加速度传感器与 GPS 开关', status: 'pass', detail: '加速度计在线 · 位置服务已开启' },
    ],
    errors: [],
    warnings: [],
  };
  appendMockLog(m, 'success', '环境 7 项自检全部通过');
  return report;
}

const MOCK_HANDLERS: Record<string, MockHandler> = {
  get_app_state: (m) => structuredClone(m.state),
  get_tick_state: (m) => structuredClone(m.state.tick),
  search_place: handleSearchPlace,
  set_start_position: handleSetStartPosition,
  add_favorite: (m, a) => {
    const item: FavoriteSpot = { id: `fav-${Date.now()}`, name: String(a.name || '未命名收藏点'), lat: Number(a.lat), lon: Number(a.lon) };
    m.state.favorites = [...m.state.favorites, item];
    return structuredClone(m.state.favorites);
  },
  update_favorite: (m, a) => {
    const id = String(a.id || '');
    m.state.favorites = m.state.favorites.map((f) => (f.id === id ? { ...f, name: String(a.name || f.name), lat: Number(a.lat), lon: Number(a.lon) } : f));
    return structuredClone(m.state.favorites);
  },
  remove_favorite: (m, a) => {
    m.state.favorites = m.state.favorites.filter((f) => f.id !== a.id);
    return structuredClone(m.state.favorites);
  },
  remove_campus_landmark: (m, a) => {
    m.state.campus = { ...m.state.campus, landmarks: m.state.campus.landmarks.filter((lm) => lm.id !== String(a.id || '')) };
    return structuredClone(m.state);
  },
  restore_campus_landmarks: (m) => structuredClone(m.state),
  import_campus_dialog: (m) => { appendMockLog(m, 'info', '浏览器预览模式不支持系统文件框，请在 Tauri 桌面端使用 .campus.json 导入'); return null; },
  route_import_dialog: (m) => { appendMockLog(m, 'info', '浏览器预览模式不支持系统文件框，请在 Tauri 桌面端使用 .campus.json 导入'); return null; },
  export_campus_dialog: (m) => { appendMockLog(m, 'info', '浏览器预览模式跳过导出弹窗'); return null; },
  route_export_dialog: (m) => { appendMockLog(m, 'info', '浏览器预览模式跳过导出弹窗'); return null; },
  read_mumu_gps: (m) => structuredClone(m.state.tick.currentPos),
  locate_user_gps: handleLocateUserGps,
  fetch_map_tile: () => ({ dataUrl: null, fromCache: false, failed: false, status: 'offline', retryAfterMs: 0 }),
  retry_failed_tiles: (m) => { m.state.tick.tileStats.failedCount = 0; return 0; },
  clear_tile_cache: (m) => {
    m.state.tick.tileStats = { cachedCount: 0, failedCount: 0, loadingCount: 0, memoryCount: 0 };
    appendMockLog(m, 'info', '已清空瓦片缓存');
  },
  get_road_edges: () => structuredClone(mockRoadEdges),
  refresh_viewport_roads: (m) => {
    m.state.roadSummary = { label: 'OSM 缓存', edgeCount: mockRoadEdges.length, sourceType: 'cache' };
    appendMockLog(m, 'success', '已刷新视野路网（预览模式使用本地离线图谱）');
    return { state: structuredClone(m.state), ok: true, fallback: false, message: '' };
  },
  route_add_point: (m, a) => {
    pushUndo(m);
    if (m.state.route.mode === 'stadium') m.state.route.mode = 'polyline';
    m.state.route.waypoints.push({ lat: Number(a.lat), lon: Number(a.lon) });
    m.state.route.segmentSnap.push(m.state.route.snapRoad);
    rebuildMockRoute(m);
    return structuredClone(m.state.route);
  },
  route_insert_point: (m, a) => {
    pushUndo(m);
    const idx = Math.max(0, Math.min(m.state.route.waypoints.length, Number(a.index)));
    m.state.route.waypoints.splice(idx, 0, { lat: Number(a.lat), lon: Number(a.lon) });
    m.state.route.segmentSnap.splice(idx, 0, m.state.route.snapRoad);
    rebuildMockRoute(m);
    return structuredClone(m.state.route);
  },
  route_move_point: (m, a) => {
    if (a.recordUndo) pushUndo(m);
    const idx = Number(a.index);
    if (m.state.route.waypoints[idx]) {
      m.state.route.waypoints[idx] = { lat: Number(a.lat), lon: Number(a.lon) };
      rebuildMockRoute(m);
    }
    return structuredClone(m.state.route);
  },
  route_remove_point: (m, a) => {
    pushUndo(m);
    const idx = Number(a.index);
    m.state.route.waypoints.splice(idx, 1);
    m.state.route.segmentSnap.splice(idx, 1);
    rebuildMockRoute(m);
    return structuredClone(m.state.route);
  },
  route_toggle_segment_snap: (m, a) => {
    pushUndo(m);
    const s = Number(a.segIdx);
    m.state.route.segmentSnap[s] = !(m.state.route.segmentSnap[s] ?? true);
    rebuildMockRoute(m);
    return structuredClone(m.state.route);
  },
  route_undo: (m) => handleRouteUndoRedo(m, true),
  route_redo: (m) => handleRouteUndoRedo(m, false),
  route_clear: (m) => {
    pushUndo(m);
    m.state.route.mode = 'polyline';
    m.state.route.waypoints = [];
    m.state.route.segmentSnap = [];
    rebuildMockRoute(m);
    return structuredClone(m.state.route);
  },
  route_set_options: (m, a) => {
    m.state.route.mode = a.mode as RouteMode;
    m.state.route.loopType = a.loopType as LoopType;
    m.state.route.snapRoad = Boolean(a.snapRoad);
    m.state.route.antiStraight = Boolean(a.antiStraight);
    m.state.route.targetKm = Number(a.targetKm);
    m.state.tick.targetKm = Number(a.targetKm);
    rebuildMockRoute(m);
    return structuredClone(m.state.route);
  },
  route_snap_online: (m) => {
    m.state.route.snapRoad = true;
    rebuildMockRoute(m);
    appendMockLog(m, 'success', '已完成道路吸附重算');
    return structuredClone(m.state.route);
  },
  route_auto_snap: (m) => structuredClone(m.state.route),
  route_load_stadium6: handleLoadStadium6,
  route_save_preset: (m, a) => {
    const name = String(a.name || `路线_${m.state.presets.length + 1}`);
    const entry: PresetEntry = { name, path: `preset://${Date.now()}.json`, pointCount: m.state.route.waypoints.length, distanceM: Math.round(m.state.route.inspect.lapDistanceM), mode: m.state.route.mode, updatedAt: nowTimeStr() };
    m.state.presets = [entry, ...m.state.presets];
    appendMockLog(m, 'success', `已保存预设路线：${name}`);
    return structuredClone(m.state.presets);
  },
  route_load_preset: (m, a) => {
    if (String(a.path).includes('stadium6')) return handleLoadStadium6(m);
    pushUndo(m);
    m.state.route.mode = 'polyline';
    m.state.route.loopType = 'closed';
    m.state.route.waypoints = [{ lat: 39.9042, lon: 116.4074 }, { lat: 39.9062, lon: 116.4074 }, { lat: 39.9062, lon: 116.4102 }, { lat: 39.9042, lon: 116.4102 }];
    m.state.route.segmentSnap = [true, true, true, true];
    rebuildMockRoute(m);
    appendMockLog(m, 'info', '已载入预设示例路线');
    return structuredClone(m.state.route);
  },
  route_delete_preset: (m, a) => {
    m.state.presets = m.state.presets.filter((p) => p.path !== a.path);
    return structuredClone(m.state.presets);
  },
  start_route_cruise: handleStartCruise,
  clear_run_checkpoint: (m) => {
    m.routeProgressM = 0;
    Object.assign(m.state.tick, { hasCheckpoint: false, pausedAtCheckpoint: false, routeEditedSincePause: false, distanceKm: 0, elapsedS: 0, trail: [], rejoinGuide: null });
    m.pausedRouteSig = null;
    appendMockLog(m, 'info', '已清除运行断点');
    return structuredClone(m.state.tick);
  },
  emergency_stop: (m) => {
    Object.assign(m.state.tick, { running: false, cruiseActive: false, speedMs: 0, cadenceSpm: 0, guardState: 'warn', guardLabel: '已急停保留断点' });
    m.joystick = null;
    if (m.state.tick.hasCheckpoint) { m.state.tick.pausedAtCheckpoint = true; m.pausedRouteSig = m.state.route.routeSig; }
    appendMockLog(m, 'warn', '紧急停止 (Space)：已保留当前位置与断点进度');
    return structuredClone(m.state.tick);
  },
  set_joystick: (m, a) => {
    m.joystick = { bearingDeg: Number(a.bearingDeg), strength: Number(a.strength) };
    Object.assign(m.state.tick, { running: true, cruiseActive: false, guardState: 'safe', guardLabel: '摇杆接管中' });
  },
  stop_joystick: (m) => {
    m.joystick = null;
    if (!m.state.holdJoystick && !m.state.tick.cruiseActive) { m.state.tick.running = false; m.state.tick.speedMs = 0; }
  },
  set_speed_override: (m, a) => {
    m.manualSpeedMs = Number(a.speedMs);
    m.state.tick.paceSPerKm = 1000 / Math.max(0.8, m.manualSpeedMs);
    m.state.tick.paceStr = formatPaceS(m.state.tick.paceSPerKm);
    return structuredClone(m.state.tick);
  },
  update_pace_config: (m, a) => {
    m.state.paceConfig = { ...(a.cfg as PaceConfig) };
    m.manualSpeedMs = null;
    rebuildMockRoute(m);
    return structuredClone(m.state.paceConfig);
  },
  set_motion_flags: (m, a) => {
    m.state.naturalSway = Boolean(a.naturalSway);
    m.state.holdJoystick = Boolean(a.holdJoystick);
  },
  teleport_to_start: (m) => {
    m.state.tick.currentPos = { ...m.state.startPos };
    m.state.tick.currentGcj = wgs84ToGcj02(m.state.startPos.lat, m.state.startPos.lon);
    m.state.tick.rejoinGuide = null;
    appendMockLog(m, 'info', '已将当前虚拟定位传送至起点');
    return structuredClone(m.state.tick);
  },
  clear_trail: (m) => { m.state.tick.trail = []; return structuredClone(m.state.tick); },
  toggle_sim_mode: (m, a) => {
    m.state.tick.simMode = Boolean(a.enabled);
    m.state.tick.guardLabel = m.state.tick.simMode ? '仿真演练就绪' : '离线模式';
    appendMockLog(m, 'info', m.state.tick.simMode ? '已开启无 MuMu 仿真演练模式' : '已退出仿真模式');
    return structuredClone(m.state.tick);
  },
  set_sim_speed: (m, a) => { m.state.tick.simSpeedMultiplier = Number(a.multiplier); return structuredClone(m.state.tick); },
  sim_trigger_face_verify: (m) => {
    Object.assign(m.state.tick, { simAlert: 'face_verify', running: false, pausedAtCheckpoint: m.state.tick.hasCheckpoint, guardState: 'danger', guardLabel: '模拟人脸验证拦截' });
    appendMockLog(m, 'error', '仿真告警：检测到「人脸验证」弹窗，已自动停表并保断点');
    return structuredClone(m.state.tick);
  },
  sim_trigger_app_pause: (m) => {
    Object.assign(m.state.tick, { simAlert: 'app_pause', running: false, pausedAtCheckpoint: m.state.tick.hasCheckpoint, guardState: 'warn', guardLabel: '模拟 App 暂停' });
    appendMockLog(m, 'warn', '仿真告警：App 进入暂停确认状态，已暂停步频脉冲');
    return structuredClone(m.state.tick);
  },
  sim_clear_alert: (m) => {
    Object.assign(m.state.tick, { simAlert: 'none', guardState: 'safe', guardLabel: '仿真演练就绪' });
    appendMockLog(m, 'success', '已清除仿真告警，可直接点击「继续沿路巡航」');
    return structuredClone(m.state.tick);
  },
  sim_reset: (m) => {
    m.routeProgressM = 0;
    Object.assign(m.state.tick, {
      running: false, cruiseActive: false, simAlert: 'none', distanceKm: 0, elapsedS: 0, hasCheckpoint: false, pausedAtCheckpoint: false, trail: [],
      checkpoints: buildCheckpoints(m.state.route.resolvedPolyline), cpDone: 0, currentPos: { ...m.state.startPos },
      currentGcj: wgs84ToGcj02(m.state.startPos.lat, m.state.startPos.lon), guardState: 'safe', guardLabel: '仿真演练已重置',
    });
    return structuredClone(m.state.tick);
  },
  reconnect_mumu: (m) => { appendMockLog(m, 'info', '预览沙盒模式：跳过 MuMu ADB 重连'); return structuredClone(m.state.tick); },
  run_preflight_check: handlePreflightCheck,
  provision_mumu12: (m) => { appendMockLog(m, 'info', '一键配 MuMu12 仅在 Tauri Windows 桌面端执行'); return { ok: true, title: 'MuMu12 配置预览', detail: '预览模式下已模拟 Android 12 + DirectX 渲染配置', logs: [] }; },
  provision_lepao431: (m) => { appendMockLog(m, 'info', '装乐跑 4.3.1 仅在 Tauri Windows 桌面端执行'); return { ok: true, title: '乐跑 4.3.1 安装预览', detail: '预览模式下已校验包名 com.lptiyu.tanke 4.3.1', logs: [] }; },
  provision_social_app: (m, a) => {
    const appName = a.app === 'qq' ? 'QQ (64位)' : '微信 (64位)';
    appendMockLog(m, 'info', `官网下载并安装 ${appName} 仅在 Tauri Windows 桌面端执行`);
    return { ok: true, title: `${appName} 安装预览`, detail: `预览模式下已模拟从官网获取最新版 ${appName}`, logs: [] };
  },
  apply_anti_update: (m) => { appendMockLog(m, 'success', '已锁定防自动更新规则 (预览)'); return { ok: true, title: '防自动更新已锁定', detail: 'REQUEST_INSTALL_PACKAGES=deny, auto_update_apps=0', logs: [] }; },
  save_ui_prefs: (m, a) => { m.state.uiPrefs = { ...(a.prefs as UiPrefs) }; return structuredClone(m.state.uiPrefs); },
  clear_logs: (m) => { m.state.tick.logs = []; return structuredClone(m.state.tick); },
  probe_network: (): NetworkReport => ({
    overall: 'ok',
    proxy: null,
    forceDirect: false,
    checkedAt: nowTimeStr(),
    items: [
      { id: 'amap_tile', label: '高德底图', ok: true, latencyMs: 48, viaProxy: false, counted: true, note: '' },
      { id: 'osm_tile', label: 'OSM 底图', ok: true, latencyMs: 185, viaProxy: false, counted: false, note: '' },
      { id: 'overpass', label: 'OSM 路网', ok: true, latencyMs: 260, viaProxy: false, counted: true, note: '' },
      { id: 'osrm_foot', label: '步行路由吸附', ok: true, latencyMs: 210, viaProxy: false, counted: true, note: '' },
      { id: 'photon', label: '免 Key 搜地名', ok: true, latencyMs: 320, viaProxy: false, counted: true, note: '' },
      { id: 'github', label: 'GitHub（检查更新）', ok: true, latencyMs: 195, viaProxy: false, counted: false, note: '' },
    ],
  }),
  check_update: (): UpdateInfo => ({
    current: '1.3.1',
    latest: '1.3.1',
    hasUpdate: false,
    publishedAt: '',
    notes: '',
    htmlUrl: 'https://github.com/WENlink106795/lepao-killer/releases',
    downloadable: false,
  }),
  download_update: () => {
    throw new Error('浏览器预览模式不支持下载更新');
  },
  offline_download_estimate: (_m, a) => computeMockOfflineEstimate(a),
  offline_download_start: (_m, a) => handleOfflineStart(a),
  offline_download_status: (m) => handleOfflineStatus(m),
  offline_download_cancel: (m) => handleOfflineCancel(m),
};

/** Executes a mock Tauri IPC command against the in-memory browser sandbox. */
export async function mockInvoke<T>(command: string, args: Record<string, unknown> = {}): Promise<T> {
  const m = getMock();
  advanceMockTick(m);
  const handler = MOCK_HANDLERS[command];
  if (!handler) {
    throw new Error(`Unknown command: ${command}`);
  }
  return handler(m, args) as T;
}
