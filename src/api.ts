/// <reference types="vite/client" />
/**
 * Dual-runtime Tauri IPC client facade (`invoke()` in desktop WebView, table-driven
 * `mockInvoke()` in browser preview when `window.__TAURI_INTERNALS__` is absent).
 * Re-exports shared WGS-84/GCJ-02 geo and pace formatting utilities for UI components.
 */

import { invoke } from '@tauri-apps/api/core';
import { mockInvoke } from './mock/mockHandlers';
import type {
  AppState,
  FavoriteSpot,
  LatLon,
  LocateGpsResponse,
  LoopType,
  MapLayerId,
  NetworkReport,
  OfflineArea,
  OfflineEstimate,
  OfflineJobStatus,
  PaceConfig,
  PlaceSearchResult,
  PreflightReport,
  PresetEntry,
  ProvisionActionResult,
  RoadEdge,
  RouteMode,
  RouteState,
  TickState,
  TileFetchResult,
  UiPrefs,
  UpdateInfo,
} from './types';

export {
  bearingDeg,
  formatDuration,
  formatPaceFromMin,
  formatPaceS,
  gcj02ToWgs84,
  haversineM,
  offsetMeters,
  parsePaceInputMin,
  wgs84ToGcj02,
} from './geo';

/** Returns true when running inside the Tauri desktop WebView. */
export function isTauriRuntime(): boolean {
  return typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;
}

async function ipc<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  if (import.meta.env.DEV) {
    const w = window as unknown as { __lepaoIpcStats?: Record<string, number> };
    w.__lepaoIpcStats = w.__lepaoIpcStats ?? {};
    w.__lepaoIpcStats[command] = (w.__lepaoIpcStats[command] ?? 0) + 1;
  }
  if (isTauriRuntime()) {
    return invoke<T>(command, args);
  }
  return mockInvoke<T>(command, args);
}

/** 1:1 typed Tauri IPC command contract matching `app_core::cmd_*`. */
export const api = {
  get_app_state: (): Promise<AppState> => ipc('get_app_state'),
  get_tick_state: (): Promise<TickState> => ipc('get_tick_state'),

  search_place: (args: {
    query: string;
    amapKey?: string;
    regionHint?: string;
    biasLat?: number;
    biasLon?: number;
  }): Promise<PlaceSearchResult[]> => ipc('search_place', args),
  set_start_position: (args: {
    lat: number;
    lon: number;
    moveCurrent: boolean;
  }): Promise<AppState> => ipc('set_start_position', args),
  add_favorite: (args: { name: string; lat: number; lon: number }): Promise<FavoriteSpot[]> =>
    ipc('add_favorite', args),
  update_favorite: (args: {
    id: string;
    name: string;
    lat: number;
    lon: number;
  }): Promise<FavoriteSpot[]> => ipc('update_favorite', args),
  remove_favorite: (args: { id: string }): Promise<FavoriteSpot[]> => ipc('remove_favorite', args),
  remove_campus_landmark: (args: { id: string }): Promise<AppState> =>
    ipc('remove_campus_landmark', args),
  restore_campus_landmarks: (): Promise<AppState> => ipc('restore_campus_landmarks'),
  import_campus_dialog: (): Promise<AppState | null> => ipc('import_campus_dialog'),
  export_campus_dialog: (): Promise<string | null> => ipc('export_campus_dialog'),
  read_mumu_gps: (): Promise<LatLon | null> => ipc('read_mumu_gps'),
  locate_user_gps: (): Promise<LocateGpsResponse> => ipc('locate_user_gps'),

  fetch_map_tile: (args: {
    layer: MapLayerId;
    z: number;
    x: number;
    y: number;
  }): Promise<TileFetchResult> => ipc('fetch_map_tile', args),
  retry_failed_tiles: (): Promise<number> => ipc('retry_failed_tiles'),
  clear_tile_cache: (): Promise<void> => ipc('clear_tile_cache'),
  get_road_edges: (args: {
    latMin: number;
    lonMin: number;
    latMax: number;
    lonMax: number;
  }): Promise<RoadEdge[]> => ipc('get_road_edges', args),
  refresh_viewport_roads: (args: {
    latMin: number;
    lonMin: number;
    latMax: number;
    lonMax: number;
  }): Promise<{ state: AppState; ok: boolean; fallback: boolean; message: string }> =>
    ipc('refresh_viewport_roads', args),

  route_add_point: (args: { lat: number; lon: number }): Promise<RouteState> =>
    ipc('route_add_point', args),
  route_insert_point: (args: { index: number; lat: number; lon: number }): Promise<RouteState> =>
    ipc('route_insert_point', args),
  route_move_point: (args: {
    index: number;
    lat: number;
    lon: number;
    recordUndo: boolean;
  }): Promise<RouteState> => ipc('route_move_point', args),
  route_remove_point: (args: { index: number }): Promise<RouteState> =>
    ipc('route_remove_point', args),
  route_toggle_segment_snap: (args: { segIdx: number }): Promise<RouteState> =>
    ipc('route_toggle_segment_snap', args),
  route_undo: (): Promise<RouteState> => ipc('route_undo'),
  route_redo: (): Promise<RouteState> => ipc('route_redo'),
  route_clear: (): Promise<RouteState> => ipc('route_clear'),
  route_set_options: (args: {
    mode: RouteMode;
    loopType: LoopType;
    snapRoad: boolean;
    antiStraight: boolean;
    targetKm: number;
  }): Promise<RouteState> => ipc('route_set_options', args),
  route_snap_online: (): Promise<RouteState> => ipc('route_snap_online'),
  route_auto_snap: (args: {
    expectedWaypoints: LatLon[];
    expectedSegmentSnap: boolean[];
  }): Promise<RouteState> => ipc('route_auto_snap', args),
  route_load_stadium6: (): Promise<RouteState> => ipc('route_load_stadium6'),
  route_save_preset: (args: { name: string }): Promise<PresetEntry[]> =>
    ipc('route_save_preset', args),
  route_load_preset: (args: { path: string }): Promise<RouteState> =>
    ipc('route_load_preset', args),
  route_delete_preset: (args: { path: string }): Promise<PresetEntry[]> =>
    ipc('route_delete_preset', args),
  route_import_dialog: (): Promise<RouteState | null> => ipc('route_import_dialog'),
  route_export_dialog: (): Promise<string | null> => ipc('route_export_dialog'),

  start_route_cruise: (args: { restart: boolean }): Promise<TickState> =>
    ipc('start_route_cruise', args),
  clear_run_checkpoint: (): Promise<TickState> => ipc('clear_run_checkpoint'),
  emergency_stop: (): Promise<TickState> => ipc('emergency_stop'),
  set_joystick: (args: { bearingDeg: number; strength: number }): Promise<void> =>
    ipc('set_joystick', args),
  stop_joystick: (): Promise<void> => ipc('stop_joystick'),
  set_speed_override: (args: { speedMs: number }): Promise<TickState> =>
    ipc('set_speed_override', args),
  update_pace_config: (args: { cfg: PaceConfig }): Promise<PaceConfig> =>
    ipc('update_pace_config', args),
  set_motion_flags: (args: { naturalSway: boolean; holdJoystick: boolean }): Promise<void> =>
    ipc('set_motion_flags', args),
  teleport_to_start: (): Promise<TickState> => ipc('teleport_to_start'),
  clear_trail: (): Promise<TickState> => ipc('clear_trail'),

  toggle_sim_mode: (args: { enabled: boolean }): Promise<TickState> =>
    ipc('toggle_sim_mode', args),
  set_sim_speed: (args: { multiplier: number }): Promise<TickState> => ipc('set_sim_speed', args),
  sim_trigger_face_verify: (): Promise<TickState> => ipc('sim_trigger_face_verify'),
  sim_trigger_app_pause: (): Promise<TickState> => ipc('sim_trigger_app_pause'),
  sim_clear_alert: (): Promise<TickState> => ipc('sim_clear_alert'),
  sim_reset: (): Promise<TickState> => ipc('sim_reset'),

  reconnect_mumu: (): Promise<TickState> => ipc('reconnect_mumu'),
  run_preflight_check: (): Promise<PreflightReport> => ipc('run_preflight_check'),
  provision_mumu12: (): Promise<ProvisionActionResult> => ipc('provision_mumu12'),
  provision_lepao431: (): Promise<ProvisionActionResult> => ipc('provision_lepao431'),
  provision_social_app: (app: 'wechat' | 'qq'): Promise<ProvisionActionResult> =>
    ipc('provision_social_app', { app }),
  apply_anti_update: (): Promise<ProvisionActionResult> => ipc('apply_anti_update'),
  save_ui_prefs: (args: { prefs: UiPrefs }): Promise<UiPrefs> => ipc('save_ui_prefs', args),
  clear_logs: (): Promise<TickState> => ipc('clear_logs'),
  probe_network: (args?: { force?: boolean }): Promise<NetworkReport> =>
    ipc('probe_network', args ?? {}),
  check_update: (): Promise<UpdateInfo> => ipc('check_update'),
  download_update: (): Promise<string> => ipc('download_update'),

  offline_download_estimate: (
    args: { layers: MapLayerId[]; zMin: number; zMax: number } & OfflineArea
  ): Promise<OfflineEstimate> => ipc('offline_download_estimate', { ...args }),
  offline_download_start: (
    args: { layers: MapLayerId[]; zMin: number; zMax: number; includeRoads: boolean } & OfflineArea
  ): Promise<OfflineJobStatus> => ipc('offline_download_start', { ...args }),
  offline_download_status: (): Promise<OfflineJobStatus> => ipc('offline_download_status'),
  offline_download_cancel: (): Promise<OfflineJobStatus> => ipc('offline_download_cancel'),
};
