/**
 * Pure HiDPI Canvas 2D map scene renderer for tiles, road graph, routes, checkpoints, and runner.
 */

import type {
  FavoriteSpot,
  Landmark,
  LatLon,
  MapLayerId,
  NavTab,
  RejoinGuide,
  RoadEdge,
  RouteState,
  VirtualCheckpoint,
} from '../../types';
import { latLonToWorldPx, toDisplayCoord } from './mapProjection';
import { neighborIndices } from './mapInteraction';
import type { TileDrawOp } from './tileLoader';

export interface MapDrawParams {
  cw: number;
  ch: number;
  center: LatLon;
  zoom: number;
  isGcj: boolean;
  mapLayer: MapLayerId;
  showRoads: boolean;
  roadEdges: RoadEdge[];
  landmarks: Landmark[];
  favorites: FavoriteSpot[];
  route: RouteState;
  trail: LatLon[];
  rejoinGuide: RejoinGuide | null;
  checkpoints: VirtualCheckpoint[];
  simMode: boolean;
  startPos: LatLon;
  currentPos: LatLon;
  headingDeg: number;
  activeTab: NavTab;
  midpointHandles: Array<{ insertIdx: number; pos: LatLon }>;
  dragPreview: { index: number; pos: LatLon } | null;
  wgsToCanvas: (pt: LatLon) => { x: number; y: number };
  visibleTiles: Array<{ x: number; y: number; dx: number; dy: number }>;
  getTileDrawOps: (layer: MapLayerId, z: number, x: number, y: number) => TileDrawOp[];
}

interface Palette {
  accent: string;
  success: string;
  warning: string;
  danger: string;
  isDark: boolean;
}

function drawTilesAndGrid(ctx: CanvasRenderingContext2D, p: MapDrawParams, pal: Palette) {
  ctx.fillStyle = pal.isDark ? '#080a0f' : '#e8ecf4';
  ctx.fillRect(0, 0, p.cw, p.ch);

  let drewAnyTile = false;
  if (p.mapLayer !== 'offline') {
    ctx.imageSmoothingEnabled = true;
    for (const t of p.visibleTiles) {
      for (const op of p.getTileDrawOps(p.mapLayer, p.zoom, t.x, t.y)) {
        ctx.drawImage(op.img, op.sx, op.sy, op.sw, op.sh, t.dx + op.dx, t.dy + op.dy, op.dw, op.dh);
        drewAnyTile = true;
      }
    }
  }

  if (!drewAnyTile || p.mapLayer === 'offline') {
    const tileCenter = toDisplayCoord(p.center, p.isGcj);
    const cPx = latLonToWorldPx(tileCenter.lat, tileCenter.lon, p.zoom);
    ctx.strokeStyle = pal.isDark ? 'rgba(255,255,255,0.045)' : 'rgba(15,23,42,0.06)';
    ctx.lineWidth = 1;
    const step = 36;
    const ox = -(((cPx.x - p.cw / 2) % step) + step) % step;
    const oy = -(((cPx.y - p.ch / 2) % step) + step) % step;
    ctx.beginPath();
    for (let x = ox; x < p.cw; x += step) {
      ctx.moveTo(x, 0);
      ctx.lineTo(x, p.ch);
    }
    for (let y = oy; y < p.ch; y += step) {
      ctx.moveTo(0, y);
      ctx.lineTo(p.cw, y);
    }
    ctx.stroke();
  }
}

function drawRoadEdges(ctx: CanvasRenderingContext2D, p: MapDrawParams, pal: Palette) {
  if (!p.showRoads || p.zoom < 14 || p.roadEdges.length === 0) return;
  ctx.save();
  ctx.strokeStyle = pal.isDark ? 'rgba(130, 175, 255, 0.24)' : 'rgba(42, 92, 185, 0.28)';
  ctx.lineWidth = 1.4;
  ctx.beginPath();
  for (const edge of p.roadEdges) {
    const p1 = p.wgsToCanvas({ lat: edge.lat1, lon: edge.lon1 });
    const p2 = p.wgsToCanvas({ lat: edge.lat2, lon: edge.lon2 });
    ctx.moveTo(p1.x, p1.y);
    ctx.lineTo(p2.x, p2.y);
  }
  ctx.stroke();
  ctx.restore();
}

function drawCampusAndFavorites(ctx: CanvasRenderingContext2D, p: MapDrawParams, pal: Palette) {
  for (const lm of p.landmarks) {
    const pt = p.wgsToCanvas({ lat: lm.lat, lon: lm.lon });
    if (pt.x < -40 || pt.x > p.cw + 40 || pt.y < -40 || pt.y > p.ch + 40) continue;
    ctx.beginPath();
    ctx.arc(pt.x, pt.y, 3.2, 0, Math.PI * 2);
    ctx.fillStyle = pal.isDark ? 'rgba(238,241,247,0.45)' : 'rgba(20,25,37,0.45)';
    ctx.fill();
    ctx.font = '11px "Segoe UI Variable Text", "Microsoft YaHei UI", sans-serif';
    ctx.fillStyle = pal.isDark ? 'rgba(238,241,247,0.72)' : 'rgba(20,25,37,0.75)';
    ctx.fillText(lm.name, pt.x + 6, pt.y + 4);
  }

  for (const fav of p.favorites) {
    const pt = p.wgsToCanvas({ lat: fav.lat, lon: fav.lon });
    if (pt.x < -40 || pt.x > p.cw + 40 || pt.y < -40 || pt.y > p.ch + 40) continue;
    ctx.save();
    ctx.beginPath();
    ctx.moveTo(pt.x, pt.y - 5);
    ctx.lineTo(pt.x + 5, pt.y);
    ctx.lineTo(pt.x, pt.y + 5);
    ctx.lineTo(pt.x - 5, pt.y);
    ctx.closePath();
    ctx.fillStyle = pal.accent;
    ctx.fill();
    ctx.strokeStyle = pal.isDark ? '#0e1118' : '#ffffff';
    ctx.lineWidth = 1.4;
    ctx.stroke();
    ctx.font = '600 11px "Segoe UI Variable Text", "Microsoft YaHei UI", sans-serif';
    ctx.fillStyle = pal.isDark ? 'rgba(240,244,255,0.9)' : 'rgba(20,25,37,0.9)';
    ctx.fillText(fav.name, pt.x + 8, pt.y + 4);
    ctx.restore();
  }
}

function strokeLoop(
  ctx: CanvasRenderingContext2D,
  pts: LatLon[],
  wgsToCanvas: (pt: LatLon) => { x: number; y: number },
  stroke: string,
  dash: number[],
  width: number
) {
  if (pts.length < 2) return;
  ctx.save();
  ctx.setLineDash(dash);
  ctx.strokeStyle = stroke;
  ctx.lineWidth = width;
  ctx.beginPath();
  pts.forEach((pt, idx) => {
    const c = wgsToCanvas(pt);
    if (idx === 0) ctx.moveTo(c.x, c.y);
    else ctx.lineTo(c.x, c.y);
  });
  ctx.stroke();
  ctx.restore();
}

function drawRouteLayers(ctx: CanvasRenderingContext2D, p: MapDrawParams, pal: Palette) {
  const { route } = p;
  if (p.dragPreview) {
    ctx.save();
    ctx.globalAlpha = 0.35;
  }
  if (route.stadiumInnerLoop.length > 1) {
    strokeLoop(ctx, route.stadiumInnerLoop, p.wgsToCanvas, 'rgba(139, 124, 246, 0.55)', [5, 5], 1.3);
  }
  if (route.stadiumOuterLoop.length > 1) {
    strokeLoop(ctx, route.stadiumOuterLoop, p.wgsToCanvas, 'rgba(139, 124, 246, 0.55)', [5, 5], 1.3);
  }
  if (route.rawPolyline.length >= 2) {
    strokeLoop(
      ctx,
      route.rawPolyline,
      p.wgsToCanvas,
      pal.isDark ? 'rgba(255,255,255,0.34)' : 'rgba(20,25,37,0.34)',
      [6, 5],
      1.5
    );
  }
  if (route.resolvedPolyline.length >= 2) {
    ctx.save();
    ctx.beginPath();
    route.resolvedPolyline.forEach((pt, idx) => {
      const c = p.wgsToCanvas(pt);
      if (idx === 0) ctx.moveTo(c.x, c.y);
      else ctx.lineTo(c.x, c.y);
    });
    ctx.strokeStyle = pal.accent;
    ctx.lineWidth = 3.2;
    ctx.lineCap = 'round';
    ctx.lineJoin = 'round';
    ctx.shadowColor = pal.accent;
    ctx.shadowBlur = 10;
    ctx.stroke();
    ctx.restore();
  }
  if (route.detourSegments.length > 0 && route.waypoints.length >= 2) {
    ctx.save();
    ctx.strokeStyle = pal.warning;
    ctx.lineWidth = 4;
    ctx.setLineDash([4, 4]);
    for (const det of route.detourSegments) {
      const a = route.waypoints[det.segIdx];
      const b = route.waypoints[(det.segIdx + 1) % route.waypoints.length];
      if (!a || !b) continue;
      const pa = p.wgsToCanvas(a);
      const pb = p.wgsToCanvas(b);
      ctx.beginPath();
      ctx.moveTo(pa.x, pa.y);
      ctx.lineTo(pb.x, pb.y);
      ctx.stroke();
    }
    ctx.restore();
  }
  if (p.dragPreview) {
    ctx.restore();
  }
}

function drawProgressAndMarkers(ctx: CanvasRenderingContext2D, p: MapDrawParams, pal: Palette) {
  if (p.trail.length >= 2) {
    ctx.save();
    ctx.beginPath();
    p.trail.forEach((pt, idx) => {
      const c = p.wgsToCanvas(pt);
      if (idx === 0) ctx.moveTo(c.x, c.y);
      else ctx.lineTo(c.x, c.y);
    });
    ctx.strokeStyle = pal.success;
    ctx.lineWidth = 2.6;
    ctx.lineCap = 'round';
    ctx.stroke();
    ctx.restore();
  }

  if (p.rejoinGuide?.active) {
    const pFrom = p.wgsToCanvas(p.rejoinGuide.from);
    const pTo = p.wgsToCanvas(p.rejoinGuide.to);
    ctx.save();
    ctx.setLineDash([6, 4]);
    ctx.strokeStyle = pal.success;
    ctx.lineWidth = 2.4;
    ctx.beginPath();
    ctx.moveTo(pFrom.x, pFrom.y);
    ctx.lineTo(pTo.x, pTo.y);
    ctx.stroke();
    ctx.setLineDash([]);
    ctx.beginPath();
    ctx.arc(pTo.x, pTo.y, 5.5, 0, Math.PI * 2);
    ctx.fillStyle = pal.success;
    ctx.fill();
    ctx.lineWidth = 2;
    ctx.strokeStyle = '#ffffff';
    ctx.stroke();
    ctx.restore();
  }

  if (p.simMode && p.checkpoints.length > 0) {
    for (const cp of p.checkpoints) {
      const c = p.wgsToCanvas({ lat: cp.lat, lon: cp.lon });
      ctx.save();
      ctx.beginPath();
      ctx.arc(c.x, c.y, 13, 0, Math.PI * 2);
      ctx.fillStyle = cp.punched ? 'rgba(69, 181, 138, 0.22)' : 'rgba(224, 165, 88, 0.18)';
      ctx.fill();
      ctx.lineWidth = 1.6;
      ctx.strokeStyle = cp.punched ? pal.success : pal.warning;
      ctx.stroke();
      ctx.font = 'bold 10px "Cascadia Mono", monospace';
      ctx.fillStyle = cp.punched ? pal.success : pal.warning;
      ctx.textAlign = 'center';
      ctx.fillText(cp.label, c.x, c.y - 16);
      ctx.restore();
    }
  }

  const sp = p.wgsToCanvas(p.startPos);
  ctx.save();
  ctx.beginPath();
  ctx.arc(sp.x, sp.y, 6, 0, Math.PI * 2);
  ctx.fillStyle = pal.success;
  ctx.fill();
  ctx.lineWidth = 2;
  ctx.strokeStyle = '#ffffff';
  ctx.stroke();
  ctx.font = '600 10px "Segoe UI Variable Text", "Microsoft YaHei UI", sans-serif';
  ctx.fillStyle = pal.success;
  ctx.fillText('起点', sp.x + 9, sp.y + 3);
  ctx.restore();
}

function drawWaypointsAndRunner(ctx: CanvasRenderingContext2D, p: MapDrawParams, pal: Palette) {
  if (p.activeTab === 'plan') {
    for (const mid of p.midpointHandles) {
      const mp = p.wgsToCanvas(mid.pos);
      ctx.save();
      ctx.beginPath();
      ctx.arc(mp.x, mp.y, 7, 0, Math.PI * 2);
      ctx.fillStyle = pal.isDark ? 'rgba(25, 30, 40, 0.9)' : 'rgba(255, 255, 255, 0.92)';
      ctx.fill();
      ctx.lineWidth = 1.3;
      ctx.strokeStyle = pal.accent;
      ctx.stroke();
      ctx.fillStyle = pal.accent;
      ctx.font = 'bold 11px sans-serif';
      ctx.textAlign = 'center';
      ctx.textBaseline = 'middle';
      ctx.fillText('+', mp.x, mp.y + 0.5);
      ctx.restore();
    }
  }

  if (p.dragPreview) {
    ctx.save();
    ctx.globalAlpha = 0.35;
  }
  p.route.waypoints.forEach((wp, idx) => {
    const c = p.wgsToCanvas(wp);
    ctx.save();
    ctx.beginPath();
    ctx.arc(c.x, c.y, p.activeTab === 'plan' ? 9.5 : 7, 0, Math.PI * 2);
    ctx.fillStyle = pal.accent;
    ctx.fill();
    ctx.lineWidth = 2;
    ctx.strokeStyle = '#ffffff';
    ctx.stroke();
    ctx.fillStyle = '#ffffff';
    ctx.font = 'bold 10px "Cascadia Mono", monospace';
    ctx.textAlign = 'center';
    ctx.textBaseline = 'middle';
    ctx.fillText(String(idx + 1), c.x, c.y + 0.5);
    ctx.restore();
  });
  if (p.dragPreview) {
    ctx.restore();
    drawDragPreview(ctx, p, pal);
  }

  const rp = p.wgsToCanvas(p.currentPos);
  const rad = ((p.headingDeg - 90) * Math.PI) / 180;
  ctx.save();
  ctx.translate(rp.x, rp.y);
  ctx.beginPath();
  ctx.moveTo(0, 0);
  ctx.arc(0, 0, 26, rad - 0.38, rad + 0.38);
  ctx.closePath();
  ctx.fillStyle = 'rgba(79, 141, 247, 0.25)';
  ctx.fill();
  ctx.beginPath();
  ctx.arc(0, 0, 12, 0, Math.PI * 2);
  ctx.fillStyle = 'rgba(79, 141, 247, 0.2)';
  ctx.fill();
  ctx.beginPath();
  ctx.arc(0, 0, 6.5, 0, Math.PI * 2);
  ctx.fillStyle = pal.danger;
  ctx.fill();
  ctx.lineWidth = 2.2;
  ctx.strokeStyle = '#ffffff';
  ctx.stroke();
  ctx.restore();
}

/** Draws the dashed neighbor preview segments and active waypoint marker while dragging. */
function drawDragPreview(ctx: CanvasRenderingContext2D, p: MapDrawParams, pal: Palette) {
  const preview = p.dragPreview;
  if (!preview) return;
  const { index, pos } = preview;
  const wps = p.route.waypoints;
  if (index < 0 || index >= wps.length) return;

  const closed = p.route.mode === 'polyline' && p.route.loopType === 'closed' && wps.length > 2;
  const { prev, next } = neighborIndices(index, wps.length, closed);
  const cPos = p.wgsToCanvas(pos);

  ctx.save();
  ctx.setLineDash([6, 5]);
  ctx.lineWidth = 2.5;
  ctx.strokeStyle = pal.accent;
  ctx.beginPath();
  if (prev !== null) {
    const cPrev = p.wgsToCanvas(wps[prev]);
    ctx.moveTo(cPrev.x, cPrev.y);
    ctx.lineTo(cPos.x, cPos.y);
  }
  if (next !== null) {
    const cNext = p.wgsToCanvas(wps[next]);
    ctx.moveTo(cPos.x, cPos.y);
    ctx.lineTo(cNext.x, cNext.y);
  }
  ctx.stroke();
  ctx.restore();

  const radius = (p.activeTab === 'plan' ? 9.5 : 7) + 1.5;
  ctx.save();
  ctx.beginPath();
  ctx.arc(cPos.x, cPos.y, radius, 0, Math.PI * 2);
  ctx.fillStyle = pal.accent;
  ctx.fill();
  ctx.lineWidth = 2;
  ctx.strokeStyle = '#ffffff';
  ctx.stroke();
  ctx.fillStyle = '#ffffff';
  ctx.font = 'bold 10px "Cascadia Mono", monospace';
  ctx.textAlign = 'center';
  ctx.textBaseline = 'middle';
  ctx.fillText(String(index + 1), cPos.x, cPos.y + 0.5);

  ctx.font = '600 11px "Cascadia Mono", monospace';
  ctx.textAlign = 'left';
  ctx.textBaseline = 'middle';
  ctx.fillStyle = pal.accent;
  ctx.fillText(`#${index + 1}`, cPos.x + radius + 5, cPos.y);
  ctx.restore();
}

/** Renders the complete HiDPI map scene onto the 2D canvas context. */
export function drawMapScene(ctx: CanvasRenderingContext2D, params: MapDrawParams) {
  const styles = getComputedStyle(document.documentElement);
  const pal: Palette = {
    accent: styles.getPropertyValue('--accent').trim() || '#4f8df7',
    success: styles.getPropertyValue('--success').trim() || '#45b58a',
    warning: styles.getPropertyValue('--warning').trim() || '#e0a558',
    danger: styles.getPropertyValue('--danger').trim() || '#e16b6b',
    isDark: document.documentElement.getAttribute('data-mode') !== 'light',
  };

  drawTilesAndGrid(ctx, params, pal);
  drawRoadEdges(ctx, params, pal);
  drawCampusAndFavorites(ctx, params, pal);
  drawRouteLayers(ctx, params, pal);
  drawProgressAndMarkers(ctx, params, pal);
  drawWaypointsAndRunner(ctx, params, pal);
}
