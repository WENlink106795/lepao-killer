/**
 * Coordinate conversion (`WGS-84` <-> `GCJ-02`), geodesic distance/bearing, and pace/duration
 * formatting helpers shared across UI rendering and the browser-preview mock engine.
 *
 * Domestic map tile alignment: business state stays in `WGS-84`; AMap/domestic layers
 * project via `wgs84ToGcj02` on render and unproject pointer clicks via `gcj02ToWgs84`.
 */

import type { LatLon } from './types';

const PI = Math.PI;
const A = 6378245.0;
const EE = 0.00669342162296594323;

function outOfChina(lat: number, lon: number): boolean {
  return lon < 72.004 || lon > 137.8347 || lat < 0.8293 || lat > 55.8271;
}

function transformLat(x: number, y: number): number {
  let ret =
    -100.0 +
    2.0 * x +
    3.0 * y +
    0.2 * y * y +
    0.1 * x * y +
    0.2 * Math.sqrt(Math.abs(x));
  ret += ((20.0 * Math.sin(6.0 * x * PI) + 20.0 * Math.sin(2.0 * x * PI)) * 2.0) / 3.0;
  ret += ((20.0 * Math.sin(y * PI) + 40.0 * Math.sin((y / 3.0) * PI)) * 2.0) / 3.0;
  ret += ((160.0 * Math.sin((y / 12.0) * PI) + 320 * Math.sin((y * PI) / 30.0)) * 2.0) / 3.0;
  return ret;
}

function transformLon(x: number, y: number): number {
  let ret =
    300.0 +
    x +
    2.0 * y +
    0.1 * x * x +
    0.1 * x * y +
    0.1 * Math.sqrt(Math.abs(x));
  ret += ((20.0 * Math.sin(6.0 * x * PI) + 20.0 * Math.sin(2.0 * x * PI)) * 2.0) / 3.0;
  ret += ((20.0 * Math.sin(x * PI) + 40.0 * Math.sin((x / 3.0) * PI)) * 2.0) / 3.0;
  ret += ((150.0 * Math.sin((x / 12.0) * PI) + 300.0 * Math.sin((x / 30.0) * PI)) * 2.0) / 3.0;
  return ret;
}

/** Converts WGS-84 coordinates to GCJ-02 (Mars) coordinates inside China. */
export function wgs84ToGcj02(lat: number, lon: number): LatLon {
  if (outOfChina(lat, lon)) return { lat, lon };
  let dLat = transformLat(lon - 105.0, lat - 35.0);
  let dLon = transformLon(lon - 105.0, lat - 35.0);
  const radLat = (lat / 180.0) * PI;
  let magic = Math.sin(radLat);
  magic = 1 - EE * magic * magic;
  const sqrtMagic = Math.sqrt(magic);
  dLat = (dLat * 180.0) / (((A * (1 - EE)) / (magic * sqrtMagic)) * PI);
  dLon = (dLon * 180.0) / ((A / sqrtMagic) * Math.cos(radLat) * PI);
  return { lat: lat + dLat, lon: lon + dLon };
}

/** Converts GCJ-02 coordinates back to approximate WGS-84 coordinates. */
export function gcj02ToWgs84(lat: number, lon: number): LatLon {
  if (outOfChina(lat, lon)) return { lat, lon };
  const g = wgs84ToGcj02(lat, lon);
  return { lat: lat * 2 - g.lat, lon: lon * 2 - g.lon };
}

/** Computes great-circle distance in meters between two WGS-84 coordinates. */
export function haversineM(a: LatLon, b: LatLon): number {
  const R = 6371000.0;
  const toRad = PI / 180;
  const dLat = (b.lat - a.lat) * toRad;
  const dLon = (b.lon - a.lon) * toRad;
  const s1 = Math.sin(dLat / 2);
  const s2 = Math.sin(dLon / 2);
  const q = s1 * s1 + Math.cos(a.lat * toRad) * Math.cos(b.lat * toRad) * s2 * s2;
  return 2 * R * Math.asin(Math.min(1, Math.sqrt(q)));
}

/** Computes initial compass bearing in degrees [0, 360) from `a` to `b`. */
export function bearingDeg(a: LatLon, b: LatLon): number {
  const toRad = PI / 180;
  const y = Math.sin((b.lon - a.lon) * toRad) * Math.cos(b.lat * toRad);
  const x =
    Math.cos(a.lat * toRad) * Math.sin(b.lat * toRad) -
    Math.sin(a.lat * toRad) * Math.cos(b.lat * toRad) * Math.cos((b.lon - a.lon) * toRad);
  return ((Math.atan2(y, x) * 180) / PI + 360) % 360;
}

/** Offsets a WGS-84 coordinate by `northM` and `eastM` meters. */
export function offsetMeters(origin: LatLon, northM: number, eastM: number): LatLon {
  const dLat = northM / 111320.0;
  const dLon = eastM / (111320.0 * Math.max(0.2, Math.cos((origin.lat * PI) / 180)));
  return { lat: origin.lat + dLat, lon: origin.lon + dLon };
}

/** Formats seconds per kilometer into `M'SS"` pace string. */
export function formatPaceS(paceSPerKm: number): string {
  if (!Number.isFinite(paceSPerKm) || paceSPerKm <= 0 || paceSPerKm > 3600) return "--'--\"";
  const rounded = Math.round(paceSPerKm);
  const mins = Math.floor(rounded / 60);
  const secs = rounded % 60;
  return `${mins}'${String(secs).padStart(2, '0')}"`;
}

/** Formats decimal minutes per kilometer into `M'SS"` pace string. */
export function formatPaceFromMin(paceMin: number): string {
  return formatPaceS(paceMin * 60);
}

/** Parses user pace input (`5'30"`, `5:30`, or decimal minutes) into minutes/km. */
export function parsePaceInputMin(raw: string): number | null {
  const trimmed = raw.trim();
  if (!trimmed) return null;
  const mmss = trimmed.match(/^(\d{1,2})\s*[:'′]\s*(\d{1,2})\s*["″]?$/);
  if (mmss) {
    const m = Number(mmss[1]);
    const s = Number(mmss[2]);
    if (s >= 0 && s < 60 && m >= 2 && m <= 20) {
      return m + s / 60;
    }
    return null;
  }
  const num = Number(trimmed);
  if (Number.isFinite(num) && num >= 2.5 && num <= 20) {
    return num;
  }
  return null;
}

/** Formats elapsed seconds into `MM:SS` or `H:MM:SS`. */
export function formatDuration(seconds: number): string {
  const total = Math.max(0, Math.round(seconds));
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  if (h > 0) {
    return `${h}:${String(m).padStart(2, '0')}:${String(s).padStart(2, '0')}`;
  }
  return `${String(m).padStart(2, '0')}:${String(s).padStart(2, '0')}`;
}
