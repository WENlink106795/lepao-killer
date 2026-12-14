/**
 * Interactive HiDPI map workbench supporting multi-source tiles, road overlay,
 * waypoint editing, and floating joystick control.
 *
 * All emitted coordinates (`onAddPoint`, `onMovePoint`, `onPickStartPos`, `onPickSpotPos`)
 * are unprojected back into `WGS-84` regardless of whether the active tile layer uses `GCJ-02`.
 */

import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { api, haversineM, wgs84ToGcj02 } from '../api';
import { useOfflineJob } from '../hooks/useOfflineJob';
import type {
  CampusProfile,
  FavoriteSpot,
  LatLon,
  MapLayerId,
  NavTab,
  OfflineArea,
  OfflineJobStatus,
  RejoinGuide,
  RoadEdge,
  RoadSourceSummary,
  RouteState,
  TileStats,
  VirtualCheckpoint,
} from '../types';
import { drawMapScene, type MapDrawParams } from './map/mapCanvasDraw';
import { accumulateWheel } from './map/mapInteraction';
import {
  FloatingJoystick,
  MapBottomHud,
  MapContextMenu,
  MapToolbar,
  StartGuideBar,
} from './map/MapHudOverlays';
import { OfflineDownloadModal } from './map/OfflineDownloadModal';
import {
  chooseScaleBar,
  computeViewportBbox,
  fromDisplayCoord,
  isGcjMapLayer,
  latLonToWorldPx,
  projectWgsToCanvas,
  tileUrlPreview,
  toDisplayCoord,
  unprojectCanvasToWgs,
  visibleTileRange,
  worldPxToLatLon,
} from './map/mapProjection';
import { TileLoader } from './map/tileLoader';
import { isTauriRuntime } from '../api';

interface MapWorkbenchProps {
  activeTab: NavTab;
  campus: CampusProfile;
  favorites: FavoriteSpot[];
  route: RouteState;
  startPos: LatLon;
  currentPos: LatLon;
  isMoving: boolean;
  headingDeg: number;
  trail: LatLon[];
  rejoinGuide: RejoinGuide | null;
  checkpoints: VirtualCheckpoint[];
  simMode: boolean;
  startConfirmed: boolean;
  hasResumableProgress: boolean;
  mapLayer: MapLayerId;
  showRoads: boolean;
  followRunner: boolean;
  tileStats: TileStats;
  roadSummary: RoadSourceSummary;
  focusRequest: { target: LatLon; zoom?: number; seq: number } | null;
  tileCacheEpoch?: number;
  locatingGps?: boolean;
  pickSpotMode?: boolean;
  teleportLocked?: boolean;
  onLocateUserGps: () => void;
  onPickSpotPos?: (pt: LatLon) => void;
  onCancelPickSpot?: () => void;
  onCopyCoords?: (pt: LatLon) => void;
  onDismissStartGuide?: () => void;
  onChangeLayer: (layer: MapLayerId) => void;
  onToggleShowRoads: (show: boolean) => void;
  onRefreshRoads: (bbox: { latMin: number; lonMin: number; latMax: number; lonMax: number }) => void;
  onRetryTiles: () => void;
  onConfirmStartHere: () => void;
  onPickStartPos: (pt: LatLon) => void;
  onAddPoint: (pt: LatLon) => void;
  onInsertPoint: (index: number, pt: LatLon) => void;
  onMovePoint: (index: number, pt: LatLon, recordUndo: boolean) => void;
  onRemovePoint: (index: number) => void;
  onToggleSegSnap: (segIdx: number) => void;
  onJoystickMove: (bearingDeg: number, strength: number) => void;
  onJoystickRelease: () => void;
  onNotify?: (level: 'success' | 'warn' | 'danger' | 'info', message: string) => void;
  onOfflineJobFinished?: (status: OfflineJobStatus) => void;
}

export function MapWorkbench(props: MapWorkbenchProps) {
  const {
    activeTab, campus, favorites, route, startPos, currentPos, isMoving, headingDeg,
    trail, rejoinGuide, checkpoints, simMode, startConfirmed, hasResumableProgress,
    mapLayer, showRoads, followRunner, tileStats, roadSummary, focusRequest,
    locatingGps = false, pickSpotMode = false, teleportLocked = false,
  } = props;

  const wrapRef = useRef<HTMLDivElement>(null);
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const [zoom, setZoom] = useState(17);
  const [center, setCenter] = useState<LatLon>(campus.defaultStart);
  const zoomRef = useRef(17);
  const centerRef = useRef<LatLon>(campus.defaultStart);
  const prevPosRef = useRef<LatLon>(currentPos);
  const userPannedRef = useRef(false);
  const [isPanning, setIsPanning] = useState(false);
  const [pickStartMode, setPickStartMode] = useState(false);
  const [cursorWgs, setCursorWgs] = useState<LatLon>(campus.defaultStart);
  const [roadEdges, setRoadEdges] = useState<RoadEdge[]>([]);
  const [refreshingRoads, setRefreshingRoads] = useState(false);
  const [canvasSize, setCanvasSize] = useState<{ w: number; h: number }>({ w: 720, h: 520 });
  const [hoverHandle, setHoverHandle] = useState(false);
  const [tileTick, setTileTick] = useState(0);
  const [dragPreview, setDragPreview] = useState<{ index: number; pos: LatLon } | null>(null);
  const [contextMenu, setContextMenu] = useState<{ x: number; y: number; pt: LatLon; waypointIndex?: number } | null>(null);
  const [boxSelectMode, setBoxSelectMode] = useState(false);
  const [boxDrag, setBoxDrag] = useState<{ x0: number; y0: number; x1: number; y1: number } | null>(null);
  const [boxArea, setBoxArea] = useState<OfflineArea | null>(null);
  const [offlineModalOpen, setOfflineModalOpen] = useState(false);
  const [modalViewportArea, setModalViewportArea] = useState<OfflineArea>(() =>
    computeViewportBbox(campus.defaultStart, 17, 720, 520, isGcjMapLayer(mapLayer))
  );
  const tileLoaderRef = useRef<TileLoader | null>(null);
  const prevCacheEpochRef = useRef(props.tileCacheEpoch);
  const roadReqSeqRef = useRef(0);
  const dragFallbackTimerRef = useRef<number | null>(null);
  const wheelAccRef = useRef(0);
  const wheelLastTsRef = useRef(0);
  const dragRef = useRef<
    | { kind: 'none' }
    | { kind: 'pan'; startX: number; startY: number; origCenter: LatLon; moved: boolean; suppressClick: boolean }
    | { kind: 'waypoint'; index: number; origPos: LatLon; moved: boolean }
    | { kind: 'box'; startX: number; startY: number }
  >({ kind: 'none' });

  const offlineJob = useOfflineJob({
    onNotify: (level, msg) => props.onNotify?.(level, msg),
    onFinished: (status) => props.onOfflineJobFinished?.(status),
  });

  const applyZoom = useCallback((next: number | ((prev: number) => number)) => {
    const resolved = typeof next === 'function' ? next(zoomRef.current) : next;
    zoomRef.current = resolved;
    setZoom(resolved);
  }, []);

  const applyCenter = useCallback((next: LatLon) => {
    centerRef.current = next;
    setCenter(next);
  }, []);

  useEffect(() => {
    if (!focusRequest) return;
    applyCenter(focusRequest.target);
    if (typeof focusRequest.zoom === 'number') {
      applyZoom(Math.max(4, Math.min(19, focusRequest.zoom)));
    } else if (zoomRef.current < 15) {
      applyZoom(16);
    }
  }, [focusRequest, applyCenter, applyZoom]);

  const isGcj = isGcjMapLayer(mapLayer);
  const getViewportBbox = useCallback(
    () => computeViewportBbox(center, zoom, canvasSize.w, canvasSize.h, isGcj),
    [canvasSize, center, zoom, isGcj]
  );

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key !== 'Escape') return;
      if (boxSelectMode) {
        if (dragRef.current.kind === 'box') dragRef.current = { kind: 'none' };
        setBoxDrag(null);
        setBoxSelectMode(false);
        setModalViewportArea(getViewportBbox());
        setOfflineModalOpen(true);
        return;
      }
      if (dragRef.current.kind === 'waypoint') {
        dragRef.current = { kind: 'none' };
        setDragPreview(null);
      }
      if (contextMenu) setContextMenu(null);
      if (pickStartMode) setPickStartMode(false);
      if (pickSpotMode && props.onCancelPickSpot) props.onCancelPickSpot();
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [boxSelectMode, contextMenu, pickStartMode, pickSpotMode, props.onCancelPickSpot, getViewportBbox]);

  useEffect(() => {
    if (dragFallbackTimerRef.current !== null) {
      window.clearTimeout(dragFallbackTimerRef.current);
      dragFallbackTimerRef.current = null;
    }
    setDragPreview(null);
  }, [route.waypoints]);

  useEffect(() => {
    return () => {
      if (dragFallbackTimerRef.current !== null) {
        window.clearTimeout(dragFallbackTimerRef.current);
      }
    };
  }, []);

  useEffect(() => {
    if (followRunner) {
      userPannedRef.current = false;
      if (activeTab === 'run' && isMoving) applyCenter(currentPos);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [followRunner]);

  useEffect(() => {
    const prev = prevPosRef.current;
    if (Math.abs(currentPos.lat - prev.lat) <= 1e-6 && Math.abs(currentPos.lon - prev.lon) <= 1e-6) return;
    prevPosRef.current = currentPos;
    if (followRunner && activeTab === 'run' && isMoving && !userPannedRef.current) {
      applyCenter(currentPos);
    }
  }, [followRunner, activeTab, isMoving, currentPos, applyCenter]);

  useEffect(() => {
    const el = wrapRef.current;
    if (!el) return;
    const ro = new ResizeObserver((entries) => {
      for (const entry of entries) {
        const { width, height } = entry.contentRect;
        if (width > 10 && height > 10) setCanvasSize({ w: Math.round(width), h: Math.round(height) });
      }
    });
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  useEffect(() => {
    if (!showRoads || zoom < 14) { setRoadEdges([]); return; }
    const seq = ++roadReqSeqRef.current;
    const timer = window.setTimeout(() => {
      void api.get_road_edges(getViewportBbox())
        .then((edges) => { if (seq === roadReqSeqRef.current) setRoadEdges(edges); })
        .catch(() => undefined);
    }, 250);
    return () => window.clearTimeout(timer);
  }, [showRoads, zoom, getViewportBbox, roadSummary.edgeCount]);

  const wgsToCanvas = useCallback(
    (pt: LatLon) => projectWgsToCanvas(pt, center, zoom, canvasSize.w, canvasSize.h, isGcj),
    [center, zoom, canvasSize, isGcj]
  );

  const canvasToWgs = useCallback(
    (cx: number, cy: number): LatLon => unprojectCanvasToWgs(cx, cy, center, zoom, canvasSize.w, canvasSize.h, isGcj),
    [center, zoom, canvasSize, isGcj]
  );

  const midpointHandles = useMemo(() => {
    if (dragPreview || activeTab !== 'plan' || route.mode !== 'polyline' || route.waypoints.length < 2) return [];
    const pts = route.waypoints;
    const list: Array<{ insertIdx: number; pos: LatLon }> = [];
    for (let i = 0; i + 1 < pts.length; i++) {
      list.push({ insertIdx: i + 1, pos: { lat: (pts[i].lat + pts[i + 1].lat) / 2, lon: (pts[i].lon + pts[i + 1].lon) / 2 } });
    }
    if (route.loopType === 'closed' && pts.length > 2) {
      const last = pts[pts.length - 1];
      list.push({ insertIdx: pts.length, pos: { lat: (last.lat + pts[0].lat) / 2, lon: (last.lon + pts[0].lon) / 2 } });
    }
    return list;
  }, [dragPreview, activeTab, route.mode, route.loopType, route.waypoints]);

  const getTileLoader = useCallback(() => {
    if (!tileLoaderRef.current) {
      tileLoaderRef.current = new TileLoader({
        fetchTile: async (layer, z, x, y) => {
          if (isTauriRuntime()) {
            return api.fetch_map_tile({ layer, z, x, y });
          }
          const url = tileUrlPreview(layer, z, x, y);
          if (!url) {
            return { dataUrl: null, fromCache: false, failed: false, status: 'offline', retryAfterMs: 0 };
          }
          return { dataUrl: url, fromCache: false, failed: false, status: 'ok', retryAfterMs: 0 };
        },
        loadImage: (src) =>
          new Promise<CanvasImageSource>((resolve, reject) => {
            const img = new Image();
            img.crossOrigin = 'anonymous';
            img.onload = () => resolve(img);
            img.onerror = () => reject(new Error('Tile image load failed'));
            img.src = src;
          }),
        onChange: () => setTileTick((n) => (n + 1) % 100000),
      });
    }
    return tileLoaderRef.current;
  }, []);

  useEffect(() => {
    return () => {
      tileLoaderRef.current?.dispose();
      tileLoaderRef.current = null;
    };
  }, []);

  useEffect(() => {
    if (props.tileCacheEpoch === prevCacheEpochRef.current) return;
    prevCacheEpochRef.current = props.tileCacheEpoch;
    tileLoaderRef.current?.clear();
    setTileTick((n) => (n + 1) % 100000);
  }, [props.tileCacheEpoch]);

  const drawParamsRef = useRef<Omit<MapDrawParams, 'visibleTiles' | 'getTileDrawOps'> | null>(null);
  const rafRef = useRef<number | null>(null);

  useEffect(() => {
    drawParamsRef.current = {
      cw: canvasSize.w,
      ch: canvasSize.h,
      center,
      zoom,
      isGcj,
      mapLayer,
      showRoads,
      roadEdges,
      landmarks: campus.landmarks,
      favorites,
      route,
      trail,
      rejoinGuide,
      checkpoints,
      simMode,
      startPos,
      currentPos,
      headingDeg,
      activeTab,
      midpointHandles,
      dragPreview,
      wgsToCanvas,
    };
    if (rafRef.current !== null) return;
    rafRef.current = requestAnimationFrame(() => {
      rafRef.current = null;
      const p = drawParamsRef.current;
      const canvas = canvasRef.current;
      if (!p || !canvas) return;
      const dpr = window.devicePixelRatio || 1;
      const pw = Math.round(p.cw * dpr);
      const ph = Math.round(p.ch * dpr);
      if (canvas.width !== pw || canvas.height !== ph) {
        canvas.width = pw;
        canvas.height = ph;
      }
      const ctx = canvas.getContext('2d');
      if (!ctx) return;

      const loader = getTileLoader();
      const vt = visibleTileRange(p.center, p.zoom, p.cw, p.ch, p.isGcj);
      loader.setViewport({ layer: p.mapLayer, z: p.zoom, tiles: vt.tiles, center: vt.centerTile });

      ctx.save();
      ctx.scale(dpr, dpr);
      drawMapScene(ctx, {
        ...p,
        visibleTiles: vt.tiles,
        getTileDrawOps: (l, z, x, y) => loader.getDrawOps(l, z, x, y),
      });
      ctx.restore();
    });
  }, [
    canvasSize, center, zoom, isGcj, mapLayer, showRoads, roadEdges, campus.landmarks, favorites,
    route, trail, rejoinGuide, checkpoints, simMode, startPos, currentPos, headingDeg,
    activeTab, midpointHandles, dragPreview, wgsToCanvas, getTileLoader, tileTick,
  ]);

  useEffect(() => () => {
    if (rafRef.current !== null) {
      cancelAnimationFrame(rafRef.current);
      rafRef.current = null;
    }
  }, []);

  const hitTestPoint = (cx: number, cy: number) => {
    for (let i = route.waypoints.length - 1; i >= 0; i--) {
      const p = wgsToCanvas(route.waypoints[i]);
      if (Math.hypot(p.x - cx, p.y - cy) <= 12) return { kind: 'waypoint' as const, index: i };
    }
    if (activeTab !== 'plan') return null;
    for (const mid of midpointHandles) {
      const p = wgsToCanvas(mid.pos);
      if (Math.hypot(p.x - cx, p.y - cy) <= 9) return { kind: 'midpoint' as const, insertIdx: mid.insertIdx, pos: mid.pos };
    }
    return null;
  };

  const handlePointerDown = (e: React.PointerEvent<HTMLCanvasElement>) => {
    if (contextMenu) setContextMenu(null);
    if (dragFallbackTimerRef.current !== null) {
      window.clearTimeout(dragFallbackTimerRef.current);
      dragFallbackTimerRef.current = null;
    }
    if (e.button === 1) e.preventDefault();
    if (e.button === 2) return;
    const rect = e.currentTarget.getBoundingClientRect();
    const cx = e.clientX - rect.left;
    const cy = e.clientY - rect.top;
    if (boxSelectMode) {
      if (e.button === 0) {
        e.currentTarget.setPointerCapture(e.pointerId);
        dragRef.current = { kind: 'box', startX: cx, startY: cy };
        setBoxDrag({ x0: cx, y0: cy, x1: cx, y1: cy });
      }
      return;
    }
    const forcePan = e.button === 1 || (e.button === 0 && e.shiftKey);
    if (!forcePan) {
      if (boxSelectMode) {
      setHoverHandle(false);
      if (e.currentTarget.hasAttribute('data-tip')) {
        e.currentTarget.removeAttribute('data-tip');
        e.currentTarget.removeAttribute('data-tip-title');
      }
      return;
    }

    const hit = hitTestPoint(cx, cy);
      if (hit?.kind === 'waypoint' && activeTab === 'plan' && e.button === 0) {
        e.currentTarget.setPointerCapture(e.pointerId);
        dragRef.current = { kind: 'waypoint', index: hit.index, origPos: route.waypoints[hit.index], moved: false };
        return;
      }
      if (hit?.kind === 'midpoint' && e.button === 0) {
        props.onInsertPoint(hit.insertIdx, hit.pos);
        return;
      }
    }
    e.currentTarget.setPointerCapture(e.pointerId);
    dragRef.current = { kind: 'pan', startX: cx, startY: cy, origCenter: centerRef.current, moved: false, suppressClick: forcePan };
  };

  const handlePointerMove = (e: React.PointerEvent<HTMLCanvasElement>) => {
    const rect = e.currentTarget.getBoundingClientRect();
    const cx = e.clientX - rect.left;
    const cy = e.clientY - rect.top;
    setCursorWgs(canvasToWgs(cx, cy));
    const drag = dragRef.current;

    if (drag.kind === 'box') {
      setBoxDrag({ x0: drag.startX, y0: drag.startY, x1: cx, y1: cy });
      return;
    }
    if (drag.kind === 'waypoint') {
      drag.moved = true;
      setDragPreview({ index: drag.index, pos: canvasToWgs(cx, cy) });
      return;
    }
    if (drag.kind === 'pan') {
      const dx = cx - drag.startX;
      const dy = cy - drag.startY;
      if (drag.moved || Math.hypot(dx, dy) >= 5) {
        if (!drag.moved) { drag.moved = true; userPannedRef.current = true; setIsPanning(true); }
        const z = zoomRef.current;
        const dispOrig = toDisplayCoord(drag.origCenter, isGcj);
        const origPx = latLonToWorldPx(dispOrig.lat, dispOrig.lon, z);
        applyCenter(fromDisplayCoord(worldPxToLatLon(origPx.x - dx, origPx.y - dy, z), isGcj));
      }
      return;
    }

    if (boxSelectMode) {
      setHoverHandle(false);
      if (e.currentTarget.hasAttribute('data-tip')) {
        e.currentTarget.removeAttribute('data-tip');
        e.currentTarget.removeAttribute('data-tip-title');
      }
      return;
    }

    const hit = hitTestPoint(cx, cy);
    setHoverHandle(Boolean(hit));
    if (hit?.kind === 'waypoint') {
      e.currentTarget.setAttribute('data-tip-title', `路线控制点 #${hit.index + 1}`);
      e.currentTarget.setAttribute('data-tip', activeTab === 'plan'
        ? '按住左键拖拽改线（松手后吸附）；右键弹出菜单可删除、改直线或设为起点。'
        : '切回「路线规划 (Ctrl+1)」可拖拽微调或右键删除此控制点。');
    } else if (hit?.kind === 'midpoint') {
      e.currentTarget.setAttribute('data-tip-title', '线段中点插点 (+)');
      e.currentTarget.setAttribute('data-tip', '单击左键在此两控制点中间插入一个新控制点，用于精细贴合弯道。');
    } else if (e.currentTarget.hasAttribute('data-tip')) {
      e.currentTarget.removeAttribute('data-tip');
      e.currentTarget.removeAttribute('data-tip-title');
    }
  };

  const handlePointerUp = (e: React.PointerEvent<HTMLCanvasElement>) => {
    const rect = e.currentTarget.getBoundingClientRect();
    const cx = e.clientX - rect.left;
    const cy = e.clientY - rect.top;
    const drag = dragRef.current;
    dragRef.current = { kind: 'none' };
    setIsPanning(false);

    if (drag.kind === 'box') {
      setBoxDrag(null);
      if (Math.abs(cx - drag.startX) < 20 || Math.abs(cy - drag.startY) < 20) {
        props.onNotify?.('info', '框选区域太小，请按住左键拖出更大的矩形范围');
        return;
      }
      const p1 = canvasToWgs(drag.startX, drag.startY);
      const p2 = canvasToWgs(cx, cy);
      setBoxArea({
        latMin: Math.min(p1.lat, p2.lat),
        lonMin: Math.min(p1.lon, p2.lon),
        latMax: Math.max(p1.lat, p2.lat),
        lonMax: Math.max(p1.lon, p2.lon),
      });
      setBoxSelectMode(false);
      setModalViewportArea(getViewportBbox());
      setOfflineModalOpen(true);
      return;
    }

    if (drag.kind === 'waypoint') {
      if (drag.moved) {
        props.onMovePoint(drag.index, canvasToWgs(cx, cy), true);
        if (dragFallbackTimerRef.current !== null) window.clearTimeout(dragFallbackTimerRef.current);
        dragFallbackTimerRef.current = window.setTimeout(() => {
          dragFallbackTimerRef.current = null;
          setDragPreview(null);
        }, 2000);
      }
      return;
    }
    if (drag.kind !== 'pan' || drag.moved || drag.suppressClick || e.button !== 0 || e.shiftKey) return;

    const pt = canvasToWgs(cx, cy);
    if (pickSpotMode && props.onPickSpotPos) props.onPickSpotPos(pt);
    else if (pickStartMode) { setPickStartMode(false); props.onPickStartPos(pt); }
    else if (activeTab === 'plan') props.onAddPoint(pt);
  };

  const handleContextMenu = (e: React.MouseEvent<HTMLCanvasElement>) => {
    e.preventDefault();
    if (boxSelectMode) return;
    const rect = e.currentTarget.getBoundingClientRect();
    const cx = e.clientX - rect.left;
    const cy = e.clientY - rect.top;
    const hit = hitTestPoint(cx, cy);
    const clampedX = Math.max(8, Math.min(rect.width - 198, cx));
    const clampedY = Math.max(8, Math.min(rect.height - 200, cy));
    if (hit?.kind === 'waypoint' && activeTab === 'plan') {
      setContextMenu({
        x: clampedX,
        y: clampedY,
        pt: route.waypoints[hit.index],
        waypointIndex: hit.index,
      });
      return;
    }
    setContextMenu({
      x: clampedX,
      y: clampedY,
      pt: canvasToWgs(cx, cy),
    });
  };

  const handleWheel = (e: React.WheelEvent<HTMLCanvasElement>) => {
    e.preventDefault();
    setContextMenu(null);
    const now = performance.now();
    const msSinceLast = wheelLastTsRef.current === 0 ? 1000 : now - wheelLastTsRef.current;
    wheelLastTsRef.current = now;
    const { acc, step } = accumulateWheel(wheelAccRef.current, e.deltaY, e.deltaMode, msSinceLast);
    wheelAccRef.current = acc;
    if (step === 0) return;

    const curZoom = zoomRef.current;
    const nextZoom = Math.max(4, Math.min(19, curZoom + step));
    if (nextZoom === curZoom) return;

    const rect = e.currentTarget.getBoundingClientRect();
    const mx = e.clientX - rect.left;
    const my = e.clientY - rect.top;
    const anchorWgs = unprojectCanvasToWgs(mx, my, centerRef.current, curZoom, canvasSize.w, canvasSize.h, isGcj);
    const dispAnchor = toDisplayCoord(anchorWgs, isGcj);
    const anchorPxNext = latLonToWorldPx(dispAnchor.lat, dispAnchor.lon, nextZoom);
    const newCenter = fromDisplayCoord(
      worldPxToLatLon(anchorPxNext.x - (mx - canvasSize.w / 2), anchorPxNext.y - (my - canvasSize.h / 2), nextZoom),
      isGcj
    );
    applyZoom(nextZoom);
    applyCenter(newCenter);
  };

  const fitRouteView = () => {
    const pts = route.resolvedPolyline.length > 0 ? route.resolvedPolyline : route.waypoints;
    if (pts.length === 0) { applyCenter(startPos); return; }
    const avgLat = pts.reduce((s, p) => s + p.lat, 0) / pts.length;
    const avgLon = pts.reduce((s, p) => s + p.lon, 0) / pts.length;
    applyCenter({ lat: avgLat, lon: avgLon });
    const maxSpan = pts.reduce((m, p) => Math.max(m, haversineM({ lat: avgLat, lon: avgLon }, p)), 0);
    applyZoom(maxSpan > 900 ? 15 : maxSpan > 400 ? 16 : 17);
  };

  const cursorGcj = wgs84ToGcj02(cursorWgs.lat, cursorWgs.lon);
  const showStartGuide = !startConfirmed && route.waypoints.length === 0 && !hasResumableProgress;
  const scaleInfo = chooseScaleBar((156543.03392 * Math.cos((center.lat * Math.PI) / 180)) / Math.pow(2, zoom));
  const contextSegSnapState = useMemo(() => {
    const idx = contextMenu?.waypointIndex;
    if (idx === undefined) return null;
    const len = route.waypoints.length;
    const canToggle = route.mode === 'polyline' && (idx + 1 < len || (route.loopType === 'closed' && len > 2));
    return canToggle ? (route.segmentSnap[idx] ?? route.snapRoad) : null;
  }, [contextMenu?.waypointIndex, route.mode, route.loopType, route.waypoints.length, route.segmentSnap, route.snapRoad]);

  return (
    <section className="map-stage" aria-label="交互地图工作区">
      <MapToolbar
        mapLayer={mapLayer}
        showRoads={showRoads}
        refreshingRoads={refreshingRoads}
        pickStartMode={pickStartMode}
        pickSpotMode={pickSpotMode}
        boxSelectMode={boxSelectMode}
        teleportLocked={teleportLocked}
        activeTab={activeTab}
        zoom={zoom}
        tileStats={tileStats}
        offlineJob={offlineJob.status}
        onChangeLayer={props.onChangeLayer}
        onToggleShowRoads={props.onToggleShowRoads}
        onRefreshRoadsClick={() => {
          setRefreshingRoads(true);
          void Promise.resolve(props.onRefreshRoads(getViewportBbox())).finally(() => setRefreshingRoads(false));
        }}
        onTogglePickStart={() => setPickStartMode((v) => !v)}
        onOpenOfflineModal={() => {
          setBoxSelectMode(false);
          setBoxDrag(null);
          setModalViewportArea(getViewportBbox());
          setOfflineModalOpen(true);
        }}
        onRetryTilesClick={() => { getTileLoader().retryAllFailed(); props.onRetryTiles(); }}
        onZoomIn={() => applyZoom((z) => Math.min(19, z + 1))}
        onZoomOut={() => applyZoom((z) => Math.max(4, z - 1))}
        onFocusCurrent={() => { userPannedRef.current = false; applyCenter(currentPos); }}
        onFocusStart={() => applyCenter(startPos)}
        onFitRoute={fitRouteView}
      />

      <div className="map-canvas-wrap" ref={wrapRef}>
        <canvas
          ref={canvasRef}
          className={`map-canvas ${isPanning ? 'is-panning' : hoverHandle ? 'is-hover-handle' : ''}`}
          onPointerDown={handlePointerDown}
          onPointerMove={handlePointerMove}
          onPointerUp={handlePointerUp}
          onPointerCancel={() => { dragRef.current = { kind: 'none' }; setIsPanning(false); setDragPreview(null); setBoxDrag(null); }}
          onContextMenu={handleContextMenu}
          onWheel={handleWheel}
        />

        {boxSelectMode && boxDrag && (
          <div
            className="map-box-select"
            style={{
              left: Math.min(boxDrag.x0, boxDrag.x1),
              top: Math.min(boxDrag.y0, boxDrag.y1),
              width: Math.abs(boxDrag.x1 - boxDrag.x0),
              height: Math.abs(boxDrag.y1 - boxDrag.y0),
            }}
          />
        )}

        {showStartGuide && (
          <StartGuideBar
            locatingGps={locatingGps}
            pickStartMode={pickStartMode}
            teleportLocked={teleportLocked}
            startPos={startPos}
            onLocate={() => { setPickStartMode(false); props.onLocateUserGps(); }}
            onTogglePickStart={() => setPickStartMode((v) => !v)}
            onConfirmHere={() => { setPickStartMode(false); applyCenter(startPos); props.onConfirmStartHere(); }}
            onDismiss={props.onDismissStartGuide}
          />
        )}

        {contextMenu && (
          <MapContextMenu
            menu={contextMenu}
            teleportLocked={teleportLocked}
            segSnapState={contextSegSnapState}
            onSetStart={(pt) => { setContextMenu(null); setPickStartMode(false); props.onPickStartPos(pt); }}
            onAddPoint={(pt) => { setContextMenu(null); props.onAddPoint(pt); }}
            onPickSpot={props.onPickSpotPos ? (pt) => { setContextMenu(null); props.onPickSpotPos!(pt); } : undefined}
            onRemoveWaypoint={(index) => { setContextMenu(null); props.onRemovePoint(index); }}
            onToggleSegSnap={(segIdx) => { setContextMenu(null); props.onToggleSegSnap(segIdx); }}
            onCopyCoords={(pt) => {
              setContextMenu(null);
              if (props.onCopyCoords) props.onCopyCoords(pt);
              else void navigator.clipboard?.writeText(`${pt.lat.toFixed(6)}, ${pt.lon.toFixed(6)}`);
            }}
          />
        )}

        {activeTab === 'run' && (
          <FloatingJoystick onMove={props.onJoystickMove} onRelease={props.onJoystickRelease} />
        )}

        <MapBottomHud
          scaleInfo={scaleInfo}
          zoom={zoom}
          cursorWgs={cursorWgs}
          cursorGcj={cursorGcj}
          roadSummary={roadSummary}
        />
      </div>

      <OfflineDownloadModal
        open={offlineModalOpen}
        viewportArea={modalViewportArea}
        boxArea={boxArea}
        currentLayer={mapLayer}
        job={offlineJob.status}
        onClose={() => setOfflineModalOpen(false)}
        onRequestBoxSelect={() => {
          setOfflineModalOpen(false);
          setPickStartMode(false);
          setContextMenu(null);
          setBoxSelectMode(true);
        }}
        onStart={(req) => {
          void offlineJob.start({
            layers: req.layers,
            zMin: req.zMin,
            zMax: req.zMax,
            includeRoads: req.includeRoads,
            ...req.area,
          });
        }}
        onCancelJob={() => {
          void offlineJob.cancel();
        }}
      />
    </section>
  );
}
