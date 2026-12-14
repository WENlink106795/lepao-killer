/**
 * Map toolbar, start-position guide bar, right-click context menu,
 * floating 360° joystick, and bottom dual-coordinate/scale HUD overlays.
 */

import { useRef, useState } from 'react';
import {
  Copy,
  Crosshair,
  Download,
  Link2,
  Loader2,
  LocateFixed,
  MapPin,
  Minus,
  Navigation,
  Plus,
  RefreshCw,
  RotateCcw,
  Route as RouteIcon,
  Star,
  Trash2,
  Unlink2,
  X,
} from 'lucide-react';
import type { LatLon, MapLayerId, NavTab, OfflineJobStatus, RoadSourceSummary, TileStats } from '../../types';
import { LAYER_OPTIONS } from './mapProjection';

interface MapToolbarProps {
  mapLayer: MapLayerId;
  showRoads: boolean;
  refreshingRoads: boolean;
  pickStartMode: boolean;
  pickSpotMode: boolean;
  boxSelectMode?: boolean;
  teleportLocked?: boolean;
  activeTab: NavTab;
  zoom: number;
  tileStats: TileStats;
  offlineJob?: OfflineJobStatus | null;
  onChangeLayer: (layer: MapLayerId) => void;
  onToggleShowRoads: (show: boolean) => void;
  onRefreshRoadsClick: () => void;
  onTogglePickStart: () => void;
  onOpenOfflineModal?: () => void;
  onRetryTilesClick: () => void;
  onZoomIn: () => void;
  onZoomOut: () => void;
  onFocusCurrent: () => void;
  onFocusStart: () => void;
  onFitRoute: () => void;
}

/** Compact 2-row map toolbar for layers, roads, zoom, and quick camera actions. */
export function MapToolbar(props: MapToolbarProps) {
  const hintText = props.boxSelectMode
    ? '框选模式：按住左键拖出下载范围 · Esc 取消'
    : props.pickSpotMode
      ? '点选模式：左键拾取地点坐标 · Esc 取消'
      : props.pickStartMode
        ? '点选起点：左键点击地图任意位置 · Esc 取消'
        : props.activeTab === 'plan'
          ? '左键加点 · 拖拽改线 · 右键控制点弹菜单 · 滚轮缩放'
          : '滚轮缩放 · 拖拽平移 · 右键菜单';

  const offlineRunning = props.offlineJob?.state === 'running';
  const offlineProcessed = props.offlineJob
    ? props.offlineJob.done + props.offlineJob.skipped + props.offlineJob.failed
    : 0;
  const offlinePct =
    props.offlineJob && props.offlineJob.total > 0
      ? Math.min(100, Math.round((offlineProcessed / props.offlineJob.total) * 100))
      : 0;

  return (
    <div className="map-toolbar">
      <div className="map-toolbar-row">
        <select
          className="select"
          style={{ width: 112, height: 27, fontSize: '0.72rem' }}
          value={props.mapLayer}
          onChange={(e) => props.onChangeLayer(e.target.value as MapLayerId)}
          aria-label="底图图层"
          data-tip-title="切换地图底图图层"
          data-tip="支持高德深色 / 高德矢量 / 高德卫星影像 / OpenStreetMap 等多源底图，自动精确处理 GCJ-02 与 WGS-84 坐标偏移。"
        >
          {LAYER_OPTIONS.map((opt) => (
            <option key={opt.id} value={opt.id}>{opt.label}</option>
          ))}
        </select>

        <label
          style={{ display: 'inline-flex', alignItems: 'center', gap: 5, fontSize: '0.72rem', color: 'var(--text-secondary)', padding: '0 6px', cursor: 'pointer' }}
          data-tip-title="显示校园步行路网"
          data-tip="在地图上叠加绘出已缓存的校园道路拓扑线，方便查看哪些小路支持自动贴路吸附。"
        >
          <input type="checkbox" checked={props.showRoads} onChange={(e) => props.onToggleShowRoads(e.target.checked)} />
          路网
        </label>

        <button
          type="button"
          className="btn btn-secondary btn-xs"
          disabled={props.refreshingRoads}
          onClick={props.onRefreshRoadsClick}
          data-tip-title="拉取并缓存当前视野路网"
          data-tip="从 OpenStreetMap 在线拉取当前屏幕范围内的最新校园步道与操场路径并永久缓存到本地，提升自动贴路准确度。"
        >
          <RefreshCw size={11} className={props.refreshingRoads ? 'spin' : ''} />
          刷新路网
        </button>

        <button
          type="button"
          className={`btn btn-xs ${props.pickStartMode ? 'btn-primary' : 'btn-secondary'}`}
          disabled={props.teleportLocked}
          onClick={props.onTogglePickStart}
          data-tip-title="地图点选起跑点"
          data-tip={
            props.teleportLocked
              ? '巡航中不可瞬移，请先按 Space 暂停'
              : '开启后在地图任意位置点一下左键，即可将该处设为新的起跑点并将虚拟定位瞬移过去（也可随时右键地图设起点）。'
          }
          data-tip-kbd="Esc 取消"
        >
          <Crosshair size={11} />
          {props.pickStartMode ? '请在地图点击起点' : '设起点'}
        </button>

        <div style={{ marginLeft: 'auto', display: 'flex', alignItems: 'center', gap: 4 }}>
          <span
            className="status-pill"
            style={{ height: 23, fontSize: '0.65rem' }}
            data-tip-title="地图瓦片缓存状态"
            data-tip="显示当前内存与本地磁盘已缓存的地图瓦片数量；本地缓存后即使断网也可流畅浏览。"
          >
            瓦片 {props.tileStats.memoryCount + props.tileStats.cachedCount} · 失败 {props.tileStats.failedCount}
          </span>
          {props.onOpenOfflineModal && (
            offlineRunning ? (
              <button
                type="button"
                className="status-pill offline-progress-pill"
                onClick={props.onOpenOfflineModal}
                data-tip-title="离线地图包下载中"
                data-tip={`正在后台下载离线瓦片（${offlineProcessed}/${props.offlineJob?.total ?? 0}），点击查看详情或取消下载。`}
              >
                <Download size={11} />
                离线包 {offlinePct}%
              </button>
            ) : (
              <button
                type="button"
                className="btn btn-secondary btn-xs"
                onClick={props.onOpenOfflineModal}
                data-tip-title="下载离线地图包"
                data-tip="把当前视野或框选范围的地图瓦片（可选同时下载路网）保存到本地，断网或网络差时也能流畅使用。"
              >
                <Download size={11} />
                离线包
              </button>
            )
          )}
          <button
            type="button"
            className="btn btn-secondary btn-xs"
            onClick={props.onRetryTilesClick}
            data-tip-title="重新加载失败瓦片"
            data-tip="清除瓦片冷却状态并重新请求刚才因网络波动未加载成功的地图区块。"
          >
            <RotateCcw size={11} />
            重试
          </button>
        </div>
      </div>

      <div className="map-toolbar-row">
        <div style={{ display: 'inline-flex', alignItems: 'center', gap: 3 }}>
          <button type="button" className="icon-btn" style={{ width: 25, height: 25 }} onClick={props.onZoomOut} title="缩小 (可缩至全国/省级)">
            <Minus size={12} />
          </button>
          <span className="mono" style={{ fontSize: '0.7rem', padding: '0 4px', color: 'var(--text-secondary)' }}>Z{props.zoom}</span>
          <button type="button" className="icon-btn" style={{ width: 25, height: 25 }} onClick={props.onZoomIn} title="放大">
            <Plus size={12} />
          </button>
        </div>

        <button type="button" className="btn btn-secondary btn-xs" onClick={props.onFocusCurrent} data-tip-title="视角对准跑者当前位置" data-tip="将地图中心移回红点（当前实时虚拟 GPS 位置），若开启了视角跟随还会恢复自动跟随。">
          <LocateFixed size={11} />
          当前
        </button>
        <button type="button" className="btn btn-secondary btn-xs" onClick={props.onFocusStart} data-tip-title="视角回到起跑点" data-tip="将地图中心移至绿色起跑点标记处（仅移动画面视角，不会打断正在进行的跑步）。">
          <MapPin size={11} />
          起点
        </button>
        <button type="button" className="btn btn-secondary btn-xs" onClick={props.onFitRoute} data-tip-title="自适应总览整条路线" data-tip="自动计算整条规划轨迹的范围并缩放到最合适的地图视野。">
          <RouteIcon size={11} />
          路线
        </button>

        <span
          style={{
            marginLeft: 'auto',
            fontSize: '0.68rem',
            color: props.boxSelectMode || props.pickSpotMode || props.pickStartMode ? 'var(--accent)' : 'var(--text-tertiary)',
          }}
        >
          {hintText}
        </span>
      </div>
    </div>
  );
}

/** Floating top bar prompting the user to confirm or pick a start position. */
export function StartGuideBar({
  locatingGps,
  pickStartMode,
  teleportLocked = false,
  startPos,
  onLocate,
  onTogglePickStart,
  onConfirmHere,
  onDismiss,
}: {
  locatingGps: boolean;
  pickStartMode: boolean;
  teleportLocked?: boolean;
  startPos: LatLon;
  onLocate: () => void;
  onTogglePickStart: () => void;
  onConfirmHere: () => void;
  onDismiss?: () => void;
}) {
  return (
    <div className="start-guide-bar" role="status" aria-label="快速定位起点">
      <span className="start-guide-bar-label">
        <MapPin size={12} style={{ color: 'var(--accent)' }} />
        未锁定起点
      </span>
      <button type="button" className="btn btn-primary btn-xs" disabled={locatingGps} onClick={onLocate}>
        {locatingGps ? <Loader2 size={11} className="spin" /> : <Navigation size={11} />}
        {locatingGps ? '定位中...' : 'GPS 定位'}
      </button>
      <button
        type="button"
        className={`btn btn-xs ${pickStartMode ? 'btn-soft' : 'btn-secondary'}`}
        disabled={teleportLocked}
        onClick={onTogglePickStart}
        title={teleportLocked ? '巡航中不可瞬移，请先按 Space 暂停' : undefined}
      >
        <Crosshair size={11} />
        {pickStartMode ? '请点击地图' : '点选起点'}
      </button>
      <button
        type="button"
        className="btn btn-secondary btn-xs"
        disabled={teleportLocked}
        onClick={onConfirmHere}
        title={
          teleportLocked
            ? '巡航中不可瞬移，请先按 Space 暂停'
            : `使用当前候选点 (${startPos.lat.toFixed(5)}, ${startPos.lon.toFixed(5)})`
        }
      >
        <LocateFixed size={11} />
        用此处起步
      </button>
      {onDismiss && (
        <button type="button" className="icon-btn" style={{ width: 20, height: 20 }} title="收起提示条" onClick={onDismiss}>
          <X size={11} />
        </button>
      )}
    </div>
  );
}

/** Right-click context menu on the map canvas. */
export function MapContextMenu({
  menu,
  teleportLocked = false,
  segSnapState = null,
  onSetStart,
  onAddPoint,
  onPickSpot,
  onRemoveWaypoint,
  onToggleSegSnap,
  onCopyCoords,
}: {
  menu: { x: number; y: number; pt: LatLon; waypointIndex?: number };
  teleportLocked?: boolean;
  segSnapState?: boolean | null;
  onSetStart: (pt: LatLon) => void;
  onAddPoint: (pt: LatLon) => void;
  onPickSpot?: (pt: LatLon) => void;
  onRemoveWaypoint?: (index: number) => void;
  onToggleSegSnap?: (segIdx: number) => void;
  onCopyCoords: (pt: LatLon) => void;
}) {
  const wpIdx = menu.waypointIndex;

  if (wpIdx !== undefined) {
    return (
      <div className="map-context-menu" style={{ left: menu.x, top: menu.y }} onPointerDown={(e) => e.stopPropagation()}>
        <div className="map-context-coord tabular-nums">
          控制点 #{wpIdx + 1} · {menu.pt.lat.toFixed(6)}, {menu.pt.lon.toFixed(6)}
        </div>
        <button type="button" className="map-context-item" onClick={() => onRemoveWaypoint?.(wpIdx)}>
          <Trash2 size={13} />
          删除此控制点
        </button>
        <button
          type="button"
          className="map-context-item"
          disabled={teleportLocked}
          style={teleportLocked ? { opacity: 0.45, cursor: 'not-allowed' } : undefined}
          title={teleportLocked ? '巡航中不可瞬移，请先按 Space 暂停' : undefined}
          onClick={() => onSetStart(menu.pt)}
        >
          <Crosshair size={13} />
          {teleportLocked ? '巡航中不可瞬移' : '设为起跑点并瞬移到此'}
        </button>
        {segSnapState !== null && onToggleSegSnap && (
          <button type="button" className="map-context-item" onClick={() => onToggleSegSnap(wpIdx)}>
            {segSnapState ? <Unlink2 size={13} /> : <Link2 size={13} />}
            {segSnapState ? '本段改为直线' : '本段改为吸附'}
          </button>
        )}
        <button type="button" className="map-context-item" onClick={() => onCopyCoords(menu.pt)}>
          <Copy size={13} />
          复制坐标 (WGS-84)
        </button>
      </div>
    );
  }

  return (
    <div className="map-context-menu" style={{ left: menu.x, top: menu.y }} onPointerDown={(e) => e.stopPropagation()}>
      <div className="map-context-coord tabular-nums">
        {menu.pt.lat.toFixed(6)}, {menu.pt.lon.toFixed(6)}
      </div>
      <button
        type="button"
        className="map-context-item"
        disabled={teleportLocked}
        style={teleportLocked ? { opacity: 0.45, cursor: 'not-allowed' } : undefined}
        title={teleportLocked ? '巡航中不可瞬移，请先按 Space 暂停' : undefined}
        onClick={() => onSetStart(menu.pt)}
      >
        <Crosshair size={13} />
        设为起跑点并瞬移到此
      </button>
      <button type="button" className="map-context-item" onClick={() => onAddPoint(menu.pt)}>
        <Plus size={13} />
        在此添加路线控制点
      </button>
      {onPickSpot && (
        <button type="button" className="map-context-item" onClick={() => onPickSpot(menu.pt)}>
          <Star size={13} />
          保存为自定义地点
        </button>
      )}
      <button type="button" className="map-context-item" onClick={() => onCopyCoords(menu.pt)}>
        <Copy size={13} />
        复制坐标 (WGS-84)
      </button>
    </div>
  );
}

/** Floating 360° interactive joystick overlay visible in `run` mode. */
export function FloatingJoystick({
  onMove,
  onRelease,
}: {
  onMove: (bearingDeg: number, strength: number) => void;
  onRelease: () => void;
}) {
  const padRef = useRef<HTMLDivElement>(null);
  const [knob, setKnob] = useState<{ x: number; y: number; active: boolean; bearing: number }>({
    x: 0,
    y: 0,
    active: false,
    bearing: 0,
  });

  const updateFromPointer = (clientX: number, clientY: number) => {
    const pad = padRef.current;
    if (!pad) return;
    const rect = pad.getBoundingClientRect();
    const cx = rect.left + rect.width / 2;
    const cy = rect.top + rect.height / 2;
    const maxR = rect.width / 2 - 16;
    const dx = clientX - cx;
    const dy = clientY - cy;
    const dist = Math.hypot(dx, dy);
    const clampedDist = Math.min(maxR, dist);
    const ratio = dist > 0.01 ? clampedDist / dist : 0;
    const bearing = ((Math.atan2(dx, -dy) * 180) / Math.PI + 360) % 360;
    setKnob({ x: dx * ratio, y: dy * ratio, active: true, bearing });
    onMove(bearing, Math.min(1, clampedDist / maxR));
  };

  const reset = () => {
    setKnob({ x: 0, y: 0, active: false, bearing: 0 });
    onRelease();
  };

  return (
    <div className="floating-joystick">
      <div style={{ fontSize: '0.66rem', color: 'var(--text-secondary)', fontWeight: 600 }}>
        360° 浮层摇杆 {knob.active ? `· ${Math.round(knob.bearing)}°` : ''}
      </div>
      <div
        ref={padRef}
        className="joystick-pad"
        onPointerDown={(e) => { e.currentTarget.setPointerCapture(e.pointerId); updateFromPointer(e.clientX, e.clientY); }}
        onPointerMove={(e) => { if (e.buttons > 0) updateFromPointer(e.clientX, e.clientY); }}
        onPointerUp={reset}
        onPointerCancel={reset}
      >
        <span className="joystick-compass n">N</span>
        <span className="joystick-compass s">S</span>
        <span className="joystick-compass w">W</span>
        <span className="joystick-compass e">E</span>
        <div
          className="joystick-knob"
          style={{ transform: `translate(calc(-50% + ${knob.x}px), calc(-50% + ${knob.y}px))` }}
        />
      </div>
    </div>
  );
}

/** Bottom scale bar, WGS/GCJ dual-coordinate readout, and road network summary pill. */
export function MapBottomHud({
  scaleInfo,
  zoom,
  cursorWgs,
  cursorGcj,
  roadSummary,
}: {
  scaleInfo: { label: string; px: number };
  zoom: number;
  cursorWgs: LatLon;
  cursorGcj: LatLon;
  roadSummary: RoadSourceSummary;
}) {
  return (
    <div className="map-hud-bottom">
      <div className="map-hud-pill">
        <div className="scale-bar-box">
          <span className="scale-bar-label">{scaleInfo.label} · Z{zoom}</span>
          <div className="scale-bar-line" style={{ width: scaleInfo.px }} />
        </div>
      </div>

      <div className="map-hud-pill mono tabular-nums" style={{ gap: 12 }}>
        <span>WGS {cursorWgs.lat.toFixed(5)}, {cursorWgs.lon.toFixed(5)}</span>
        <span style={{ color: 'var(--text-tertiary)' }}>|</span>
        <span>GCJ {cursorGcj.lat.toFixed(5)}, {cursorGcj.lon.toFixed(5)}</span>
      </div>

      <div className="map-hud-pill">
        <span>{roadSummary.sourceType === 'none' ? '无本地路网（点刷新路网加载）' : roadSummary.label}</span>
      </div>
    </div>
  );
}
