import { useState } from 'react';
import {
  BookmarkPlus,
  Compass,
  FolderOpen,
  Gamepad2,
  Link2,
  Loader2,
  LocateFixed,
  MapPin,
  Navigation,
  Plus,
  Redo2,
  Route,
  Save,
  Search,
  Settings2,
  Star,
  Trash2,
  Undo2,
  Unlink2,
} from 'lucide-react';
import { api } from '../api';
import type {
  CampusProfile,
  FavoriteSpot,
  LatLon,
  NavTab,
  PlaceSearchResult,
  PresetEntry,
  RouteState,
} from '../types';

interface LeftRailProps {
  activeTab: NavTab;
  campus: CampusProfile;
  favorites: FavoriteSpot[];
  presets: PresetEntry[];
  route: RouteState;
  currentPos: LatLon;
  amapKey: string;
  locatingGps?: boolean;
  onChangeTab: (tab: NavTab) => void;
  onFocusPoint: (pt: LatLon, label?: string) => void;
  onSetStartHere: (pt: LatLon, moveCurrent: boolean) => void;
  onLocateUserGps: () => void;
  onReadMumuGps: () => void;
  onAddFavorite: (name: string, pt: LatLon) => void;
  onRemoveFavorite: (id: string) => void;
  onSavePreset: (name: string) => void;
  onLoadPreset: (path: string) => void;
  onDeletePreset: (path: string) => void;
  onToggleSegSnap: (segIdx: number) => void;
  onRemoveWaypoint: (idx: number) => void;
  onUndo: () => void;
  onRedo: () => void;
}

const CAT_LABEL: Record<string, string> = {
  stadium: '田径场',
  gate: '校门',
  building: '建筑',
  dorm: '公寓',
  landmark: '地标',
};

export function LeftRail({
  activeTab,
  campus,
  favorites,
  presets,
  route,
  currentPos,
  amapKey,
  locatingGps = false,
  onChangeTab,
  onFocusPoint,
  onSetStartHere,
  onLocateUserGps,
  onReadMumuGps,
  onAddFavorite,
  onRemoveFavorite,
  onSavePreset,
  onLoadPreset,
  onDeletePreset,
  onToggleSegSnap,
  onRemoveWaypoint,
  onUndo,
  onRedo,
}: LeftRailProps) {
  const [query, setQuery] = useState('');
  const [searching, setSearching] = useState(false);
  const [searchResults, setSearchResults] = useState<PlaceSearchResult[]>([]);
  const [presetName, setPresetName] = useState('');

  const handleSearch = async () => {
    const q = query.trim();
    if (!q) {
      setSearchResults([]);
      return;
    }
    const coordMatch = q.match(/^(-?\d+(?:\.\d+)?)\s*[,，\s]\s*(-?\d+(?:\.\d+)?)$/);
    if (coordMatch) {
      const lat = Number(coordMatch[1]);
      const lon = Number(coordMatch[2]);
      if (Number.isFinite(lat) && Number.isFinite(lon)) {
        onFocusPoint({ lat, lon }, '坐标跳转');
      }
    }
    setSearching(true);
    try {
      const res = await api.search_place({ query: q, amapKey: amapKey || undefined });
      setSearchResults(res);
    } finally {
      setSearching(false);
    }
  };

  return (
    <aside className="app-sidebar" aria-label="主导航与定位库">
      <div className="nav-group">
        <div className="sidebar-heading">工作台导航</div>
        <button
          type="button"
          className={`nav-item ${activeTab === 'plan' ? 'is-active' : ''}`}
          onClick={() => onChangeTab('plan')}
        >
          <span className="nav-icon">
            <Route size={15} />
          </span>
          <span>路线规划</span>
          <span className="nav-shortcut">Ctrl+1</span>
        </button>
        <button
          type="button"
          className={`nav-item ${activeTab === 'run' ? 'is-active' : ''}`}
          onClick={() => onChangeTab('run')}
        >
          <span className="nav-icon">
            <Gamepad2 size={15} />
          </span>
          <span>摇杆巡航</span>
          <span className="nav-shortcut">Ctrl+2</span>
        </button>
        <button
          type="button"
          className={`nav-item ${activeTab === 'system' ? 'is-active' : ''}`}
          onClick={() => onChangeTab('system')}
        >
          <span className="nav-icon">
            <Settings2 size={15} />
          </span>
          <span>设备与配置</span>
          <span className="nav-shortcut">Ctrl+3</span>
        </button>
      </div>

      {/* 定位与地标卡 */}
      <section className="rail-card">
        <div className="rail-card-head">
          <span className="rail-card-title">
            <Compass size={13} />
            定位与地标
          </span>
        </div>

        <div style={{ display: 'grid', gridTemplateColumns: '1fr 1fr', gap: 5 }}>
          <button
            type="button"
            className="btn btn-soft btn-xs"
            disabled={locatingGps}
            onClick={onLocateUserGps}
            title="自动获取 Windows 系统 GPS / MuMu 定位 / 网络定位"
          >
            {locatingGps ? <Loader2 size={11} className="spin" /> : <LocateFixed size={11} />}
            {locatingGps ? '定位中...' : 'GPS 定位'}
          </button>
          <button
            type="button"
            className="btn btn-secondary btn-xs"
            onClick={onReadMumuGps}
            title="从 MuMu12 读取当前虚拟定位"
          >
            <Navigation size={11} />
            读取 MuMu GPS
          </button>
        </div>

        <div style={{ display: 'flex', gap: 5 }}>
          <input
            className="input"
            value={query}
            placeholder="搜地名或输入 lat, lon"
            onChange={(e) => setQuery(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === 'Enter') void handleSearch();
            }}
          />
          <button
            type="button"
            className="icon-btn"
            onClick={() => void handleSearch()}
            disabled={searching}
            title="搜索地名或直接跳转到坐标"
          >
            <Search size={13} />
          </button>
        </div>

        {searchResults.length > 0 && (
          <div style={{ display: 'flex', flexDirection: 'column', gap: 4 }}>
            {searchResults.slice(0, 5).map((item, idx) => (
              <div key={`${item.name}-${idx}`} className="list-row" style={{ justifyContent: 'space-between' }}>
                <button
                  type="button"
                  style={{ flex: 1, textAlign: 'left', minWidth: 0 }}
                  onClick={() => onFocusPoint({ lat: item.lat, lon: item.lon }, item.name)}
                >
                  <div style={{ fontSize: '0.72rem', fontWeight: 550, overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
                    {item.name}
                  </div>
                  <div style={{ fontSize: '0.62rem', color: 'var(--text-tertiary)', overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
                    {item.address || item.district}
                  </div>
                </button>
                <button
                  type="button"
                  className="btn btn-soft btn-xs"
                  onClick={() => onSetStartHere({ lat: item.lat, lon: item.lon }, true)}
                  title="设为起跑点并移至此处"
                >
                  设为起点
                </button>
              </div>
            ))}
          </div>
        )}

        <div style={{ fontSize: '0.65rem', color: 'var(--text-tertiary)', marginTop: 2 }}>
          区域参考点 / 校区地标
        </div>
        <div className="chip-grid-2">
          {campus.landmarks.map((lm) => (
            <button
              key={lm.id}
              type="button"
              className="landmark-chip"
              title={`${lm.name} · ${lm.note} (双击或点后可设为起点)`}
              onClick={() => onFocusPoint({ lat: lm.lat, lon: lm.lon }, lm.name)}
              onDoubleClick={() => onSetStartHere({ lat: lm.lat, lon: lm.lon }, true)}
            >
              <span className="landmark-chip-name">{lm.name}</span>
              <span className="landmark-chip-cat">{CAT_LABEL[lm.category] ?? lm.category}</span>
            </button>
          ))}
        </div>

        <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', marginTop: 2 }}>
          <span style={{ fontSize: '0.66rem', color: 'var(--text-tertiary)', display: 'flex', alignItems: 'center', gap: 4 }}>
            <Star size={11} /> 常用收藏点 ({favorites.length})
          </span>
          <button
            type="button"
            className="btn btn-ghost btn-xs"
            onClick={() => onAddFavorite(`收藏点 ${favorites.length + 1}`, currentPos)}
          >
            <BookmarkPlus size={11} />+ 收藏当前
          </button>
        </div>

        {favorites.length > 0 && (
          <div style={{ display: 'flex', flexDirection: 'column', gap: 4 }}>
            {favorites.map((fav) => (
              <div key={fav.id} className="list-row">
                <MapPin size={11} style={{ color: 'var(--accent)', flexShrink: 0 }} />
                <button
                  type="button"
                  style={{ flex: 1, textAlign: 'left', fontSize: '0.71rem', overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}
                  onClick={() => onFocusPoint({ lat: fav.lat, lon: fav.lon }, fav.name)}
                >
                  {fav.name}
                </button>
                <button
                  type="button"
                  className="icon-btn"
                  style={{ width: 22, height: 22 }}
                  title="删除收藏"
                  onClick={() => onRemoveFavorite(fav.id)}
                >
                  <Trash2 size={11} />
                </button>
              </div>
            ))}
          </div>
        )}
      </section>

      {/* 预设路线库卡 */}
      <section className="rail-card">
        <div className="rail-card-head">
          <span className="rail-card-title">
            <FolderOpen size={13} />
            预设路线库
          </span>
          <span style={{ fontSize: '0.65rem', color: 'var(--text-tertiary)' }}>{presets.length} 条</span>
        </div>

        <div style={{ display: 'flex', gap: 5 }}>
          <input
            className="input"
            value={presetName}
            placeholder="输入新预设名称..."
            onChange={(e) => setPresetName(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === 'Enter' && presetName.trim()) {
                onSavePreset(presetName.trim());
                setPresetName('');
              }
            }}
          />
          <button
            type="button"
            className="btn btn-secondary btn-xs"
            onClick={() => {
              onSavePreset(presetName.trim() || `路线 ${presets.length + 1}`);
              setPresetName('');
            }}
            title="保存当前路线为预设"
          >
            <Save size={11} />
            存
          </button>
        </div>

        <div style={{ display: 'flex', flexDirection: 'column', gap: 4 }}>
          {presets.map((p) => (
            <div key={p.path} className="list-row">
              <button
                type="button"
                style={{ flex: 1, textAlign: 'left', minWidth: 0 }}
                onClick={() => onLoadPreset(p.path)}
                title="点击加载该预设路线"
              >
                <div style={{ fontSize: '0.72rem', fontWeight: 550, overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
                  {p.name}
                </div>
                <div className="mono" style={{ fontSize: '0.62rem', color: 'var(--text-tertiary)' }}>
                  {p.pointCount} 点 · {Math.round(p.distanceM)} m
                </div>
              </button>
              <button
                type="button"
                className="btn btn-soft btn-xs"
                onClick={() => onLoadPreset(p.path)}
              >
                载入
              </button>
              <button
                type="button"
                className="icon-btn"
                style={{ width: 22, height: 22 }}
                title="删除预设"
                onClick={() => onDeletePreset(p.path)}
              >
                <Trash2 size={11} />
              </button>
            </div>
          ))}
        </div>
      </section>

      {/* 控制点清单卡 (plan 模式) */}
      {activeTab === 'plan' && (
        <section className="rail-card">
          <div className="rail-card-head">
            <span className="rail-card-title">
              <Plus size={13} />
              控制点清单 ({route.waypoints.length})
            </span>
            <div style={{ display: 'flex', gap: 3 }}>
              <button
                type="button"
                className="icon-btn"
                style={{ width: 24, height: 24 }}
                disabled={!route.canUndo}
                onClick={onUndo}
                title="撤销 (Ctrl+Z)"
              >
                <Undo2 size={12} />
              </button>
              <button
                type="button"
                className="icon-btn"
                style={{ width: 24, height: 24 }}
                disabled={!route.canRedo}
                onClick={onRedo}
                title="重做 (Ctrl+Y)"
              >
                <Redo2 size={12} />
              </button>
            </div>
          </div>

          {route.waypoints.length === 0 ? (
            <div style={{ fontSize: '0.69rem', color: 'var(--text-tertiary)', lineHeight: 1.5 }}>
              在地图左键点击添加控制点，拖动点位微调，或点中点「+」插入控制点。
            </div>
          ) : (
            <div style={{ display: 'flex', flexDirection: 'column', gap: 4, maxHeight: 220, overflowY: 'auto' }}>
              {route.waypoints.map((pt, idx) => {
                const segSnapped = route.segmentSnap[idx] ?? route.snapRoad;
                const canToggleSeg =
                  route.mode === 'polyline' &&
                  (idx + 1 < route.waypoints.length || (route.loopType === 'closed' && route.waypoints.length > 2));
                return (
                  <div key={idx} className="list-row">
                    <span
                      className="mono"
                      style={{
                        width: 22,
                        fontSize: '0.68rem',
                        fontWeight: 700,
                        color: 'var(--accent)',
                        flexShrink: 0,
                      }}
                    >
                      #{idx + 1}
                    </span>
                    <button
                      type="button"
                      className="mono"
                      style={{ flex: 1, textAlign: 'left', fontSize: '0.66rem', color: 'var(--text-secondary)' }}
                      onClick={() => onFocusPoint(pt, `控制点 #${idx + 1}`)}
                      title="居中查看此控制点"
                    >
                      {pt.lat.toFixed(5)}, {pt.lon.toFixed(5)}
                    </button>
                    {canToggleSeg && (
                      <button
                        type="button"
                        className={`btn btn-xs ${segSnapped ? 'btn-soft' : 'btn-secondary'}`}
                        style={{ padding: '0 6px', height: 22, fontSize: '0.63rem' }}
                        onClick={() => onToggleSegSnap(idx)}
                        title="切换该段「道路吸附 / 直线」"
                      >
                        {segSnapped ? <Link2 size={10} /> : <Unlink2 size={10} />}
                        {segSnapped ? '吸附' : '直线'}
                      </button>
                    )}
                    <button
                      type="button"
                      className="icon-btn"
                      style={{ width: 22, height: 22 }}
                      onClick={() => onRemoveWaypoint(idx)}
                      title="删除控制点"
                    >
                      <Trash2 size={11} />
                    </button>
                  </div>
                );
              })}
            </div>
          )}
        </section>
      )}
    </aside>
  );
}
