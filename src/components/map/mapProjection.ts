/**
 * Web-Mercator tile math, `WGS-84` <-> `GCJ-02` display projection, and scale-bar utilities.
 *
 * Tile alignment contract: business coordinates remain `WGS-84`; when `isGcjMapLayer` is
 * true (`amap_vec`, `amap_sat`, or Tauri `dark`), rendering applies `wgs84ToGcj02` and pointer
 * hit-testing/clicks invert via `gcj02ToWgs84`, eliminating the ~500m Mars offset. OSM/offline
 * layers use 1:1 `WGS-84` projection.
 */

import { gcj02ToWgs84, isTauriRuntime, wgs84ToGcj02 } from '../../api';
import type { LatLon, MapLayerId } from '../../types';

export const LAYER_OPTIONS: Array<{ id: MapLayerId; label: string }> = [
  { id: 'dark', label: '暗色底图' },
  { id: 'amap_vec', label: '高德矢量' },
  { id: 'amap_sat', label: '卫星影像' },
  { id: 'osm', label: 'OSM 矢量' },
  { id: 'offline', label: '离线网格' },
];

export const TILE_SIZE = 256;

export function isGcjMapLayer(mapLayer: MapLayerId): boolean {
  return (
    mapLayer === 'amap_vec' ||
    mapLayer === 'amap_sat' ||
    (mapLayer === 'dark' && isTauriRuntime())
  );
}

export function toDisplayCoord(pt: LatLon, isGcj: boolean): LatLon {
  return isGcj ? wgs84ToGcj02(pt.lat, pt.lon) : pt;
}

export function fromDisplayCoord(pt: LatLon, isGcj: boolean): LatLon {
  return isGcj ? gcj02ToWgs84(pt.lat, pt.lon) : pt;
}

export function latLonToWorldPx(lat: number, lon: number, zoom: number): { x: number; y: number } {
  const scale = TILE_SIZE * Math.pow(2, zoom);
  const sinLat = Math.sin((lat * Math.PI) / 180);
  const clamped = Math.max(-0.9999, Math.min(0.9999, sinLat));
  const x = ((lon + 180) / 360) * scale;
  const y = (0.5 - Math.log((1 + clamped) / (1 - clamped)) / (4 * Math.PI)) * scale;
  return { x, y };
}

export function worldPxToLatLon(wx: number, wy: number, zoom: number): LatLon {
  const scale = TILE_SIZE * Math.pow(2, zoom);
  const lon = (wx / scale) * 360 - 180;
  const n = Math.PI - (2 * Math.PI * wy) / scale;
  const lat = (180 / Math.PI) * Math.atan(0.5 * (Math.exp(n) - Math.exp(-n)));
  return { lat, lon };
}

export function tileUrlPreview(layer: MapLayerId, z: number, x: number, y: number): string | null {
  if (layer === 'offline') return null;
  if (layer === 'dark') {
    const sub = ['a', 'b', 'c', 'd'][(x + y) & 3];
    return `https://${sub}.basemaps.cartocdn.com/dark_all/${z}/${x}/${y}.png`;
  }
  if (layer === 'amap_vec') {
    const sub = ((x + y) % 4) + 1;
    return `https://webrd0${sub}.is.autonavi.com/appmaptile?lang=zh_cn&size=1&scale=1&style=8&x=${x}&y=${y}&z=${z}`;
  }
  if (layer === 'amap_sat') {
    const sub = ((x + y) % 4) + 1;
    return `https://webst0${sub}.is.autonavi.com/appmaptile?style=6&x=${x}&y=${y}&z=${z}`;
  }
  const sub = ['a', 'b', 'c'][(x + y) % 3];
  return `https://${sub}.tile.openstreetmap.org/${z}/${x}/${y}.png`;
}

export function chooseScaleBar(metersPerPx: number): { meters: number; px: number; label: string } {
  const candidates = [
    10, 20, 50, 100, 200, 500, 1000, 2000, 5000, 10000, 20000, 50000, 100000, 200000, 500000,
  ];
  const targetPx = 86;
  let best = candidates[2];
  let bestDiff = Infinity;
  for (const m of candidates) {
    const px = m / Math.max(0.01, metersPerPx);
    const diff = Math.abs(px - targetPx);
    if (diff < bestDiff) {
      bestDiff = diff;
      best = m;
    }
  }
  return {
    meters: best,
    px: Math.max(24, Math.min(140, best / Math.max(0.01, metersPerPx))),
    label: best >= 1000 ? `${best / 1000} km` : `${best} m`,
  };
}

export function projectWgsToCanvas(
  pt: LatLon,
  center: LatLon,
  zoom: number,
  cw: number,
  ch: number,
  isGcj: boolean
): { x: number; y: number } {
  const dispCenter = toDisplayCoord(center, isGcj);
  const dispPt = toDisplayCoord(pt, isGcj);
  const cPx = latLonToWorldPx(dispCenter.lat, dispCenter.lon, zoom);
  const pPx = latLonToWorldPx(dispPt.lat, dispPt.lon, zoom);
  return { x: pPx.x - cPx.x + cw / 2, y: pPx.y - cPx.y + ch / 2 };
}

export function unprojectCanvasToWgs(
  cx: number,
  cy: number,
  center: LatLon,
  zoom: number,
  cw: number,
  ch: number,
  isGcj: boolean
): LatLon {
  const dispCenter = toDisplayCoord(center, isGcj);
  const cPx = latLonToWorldPx(dispCenter.lat, dispCenter.lon, zoom);
  return fromDisplayCoord(worldPxToLatLon(cPx.x + (cx - cw / 2), cPx.y + (cy - ch / 2), zoom), isGcj);
}

export function computeViewportBbox(
  center: LatLon,
  zoom: number,
  cw: number,
  ch: number,
  isGcj: boolean
) {
  const dispCenter = toDisplayCoord(center, isGcj);
  const cPx = latLonToWorldPx(dispCenter.lat, dispCenter.lon, zoom);
  const tl = fromDisplayCoord(worldPxToLatLon(cPx.x - cw / 2, cPx.y - ch / 2, zoom), isGcj);
  const br = fromDisplayCoord(worldPxToLatLon(cPx.x + cw / 2, cPx.y + ch / 2, zoom), isGcj);
  return {
    latMin: Math.min(tl.lat, br.lat),
    lonMin: Math.min(tl.lon, br.lon),
    latMax: Math.max(tl.lat, br.lat),
    lonMax: Math.max(tl.lon, br.lon),
  };
}

/** 计算当前视野需要的瓦片列表（与 drawTilesAndGrid 的范围计算完全一致），供 TileLoader.setViewport 使用。 */
export function visibleTileRange(
  center: LatLon,
  zoom: number,
  cw: number,
  ch: number,
  isGcj: boolean
): {
  tiles: Array<{ x: number; y: number; dx: number; dy: number }>;
  centerTile: { x: number; y: number };
} {
  const tileCenter = toDisplayCoord(center, isGcj);
  const cPx = latLonToWorldPx(tileCenter.lat, tileCenter.lon, zoom);
  const minTileX = Math.floor((cPx.x - cw / 2) / TILE_SIZE);
  const maxTileX = Math.floor((cPx.x + cw / 2) / TILE_SIZE);
  const minTileY = Math.floor((cPx.y - ch / 2) / TILE_SIZE);
  const maxTileY = Math.floor((cPx.y + ch / 2) / TILE_SIZE);
  const maxIndex = Math.pow(2, zoom);

  const tiles: Array<{ x: number; y: number; dx: number; dy: number }> = [];
  for (let tx = minTileX; tx <= maxTileX; tx++) {
    for (let ty = minTileY; ty <= maxTileY; ty++) {
      if (ty < 0 || ty >= maxIndex) continue;
      const wrappedX = ((tx % maxIndex) + maxIndex) % maxIndex;
      const dx = tx * TILE_SIZE - (cPx.x - cw / 2);
      const dy = ty * TILE_SIZE - (cPx.y - ch / 2);
      tiles.push({ x: wrappedX, y: ty, dx, dy });
    }
  }
  return {
    tiles,
    centerTile: { x: cPx.x / TILE_SIZE, y: cPx.y / TILE_SIZE },
  };
}
