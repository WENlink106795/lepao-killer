/**
 * Left sidebar navigation, GPS/region/place search, landmarks & custom spots,
 * route presets, and waypoint list inspector.
 */

import { memo, useState } from 'react';
import {
  Compass,
  FolderOpen,
  Gamepad2,
  Link2,
  Loader2,
  LocateFixed,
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
  X,
} from 'lucide-react';
import { api } from '../api';
import { withProxyHint } from '../hooks/useWorkbenchActions';
import type {
  CampusProfile,
  FavoriteSpot,
  LatLon,
  NavTab,
  PlaceSearchResult,
  PresetEntry,
  RouteState,
} from '../types';
import { LandmarksSection, parseCoordText } from './rail/LandmarksSection';
import { RegionCascadePicker } from './rail/RegionCascadePicker';

const SEARCH_SOURCE_LABEL: Record<string, string> = {
  photon: 'Photon',
  arcgis: 'ArcGIS',
  amap: '高德',
  region: '行政区',
  nominatim: 'OSM',
  coords: '坐标',
  favorite: '自定义',
};

interface LeftRailProps {
  activeTab: NavTab;
  campus: CampusProfile;
  favorites: FavoriteSpot[];
  presets: PresetEntry[];
  route: RouteState;
  getCurrentPos: () => LatLon;
  amapKey: string;
  locatingGps?: boolean;
  pickSpotMode?: boolean;
  pickedSpotPos?: { pt: LatLon; seq: number } | null;
  teleportLocked?: boolean;
  onChangeTab: (tab: NavTab) => void;
  onFocusPoint: (pt: LatLon, label?: string, zoom?: number) => void;
  onSetStartHere: (pt: LatLon, moveCurrent: boolean) => void;
  onLocateUserGps: () => void;
  onReadMumuGps: () => void;
  onTogglePickSpotMode: (active: boolean) => void;
  onAddFavorite: (name: string, pt: LatLon) => void;
  onUpdateFavorite: (id: string, name: string, pt: LatLon) => void;
  onRemoveFavorite: (id: string) => void;
  onRemoveLandmark: (id: string) => void;
  onSavePreset: (name: string) => void;
  onLoadPreset: (path: string) => void;
  onDeletePreset: (path: string) => void;
  onToggleSegSnap: (segIdx: number) => void;
  onRemoveWaypoint: (idx: number) => void;
  onUndo: () => void;
  onRedo: () => void;
}

export const LeftRail = memo(function LeftRail(props: LeftRailProps) {
  const {
    activeTab, campus, favorites, presets, route, getCurrentPos, amapKey,
    locatingGps = false, pickSpotMode = false, pickedSpotPos = null, teleportLocked = false,
    onChangeTab, onFocusPoint, onSetStartHere,
  } = props;

  const [query, setQuery] = useState('');
  const [searching, setSearching] = useState(false);
  const [searchTouched, setSearchTouched] = useState(false);
  const [searchError, setSearchError] = useState<string | null>(null);
  const [searchResults, setSearchResults] = useState<PlaceSearchResult[]>([]);
  const [regionHint, setRegionHint] = useState('');
  const [regionCenter, setRegionCenter] = useState<LatLon | null>(null);
  const [presetName, setPresetName] = useState('');

  const clearSearch = () => {
    setQuery('');
    setSearchResults([]);
    setSearchTouched(false);
    setSearchError(null);
  };

  const handleSearch = async () => {
    const q = query.trim();
    if (!q) { clearSearch(); return; }
    if (/^(-?\d+(?:\.\d+)?)\s*[,，\s]\s*(-?\d+(?:\.\d+)?)$/.test(q)) {
      const parsed = parseCoordText(q);
      if (!parsed) {
        setSearchResults([]);
        setSearchTouched(true);
        setSearchError('坐标超出有效范围：纬度需在 -90~90、经度需在 -180~180 之间');
        return;
      }
      onFocusPoint(parsed, '坐标跳转', 17);
    }
    setSearching(true);
    setSearchTouched(true);
    setSearchError(null);
    try {
      const pos = getCurrentPos();
      const res = await api.search_place({
        query: q,
        amapKey: amapKey || undefined,
        regionHint: regionHint || undefined,
        biasLat: regionCenter?.lat ?? pos.lat,
        biasLon: regionCenter?.lon ?? pos.lon,
      });
      setSearchResults(res);
    } catch (err: unknown) {
      setSearchResults([]);
      setSearchError(withProxyHint(typeof err === 'string' ? err : '地名搜索失败，请检查网络或直接用省-市-区选区'));
    } finally {
      setSearching(false);
    }
  };

  return (
    <aside className="app-sidebar" aria-label="主导航与定位库">
      <div className="nav-group">
        <div className="sidebar-heading">工作台导航</div>
        <button type="button" className={`nav-item ${activeTab === 'plan' ? 'is-active' : ''}`} onClick={() => onChangeTab('plan')} data-tip-title="路线规划模式" data-tip="在地图上左键点选校园道路生成跑步轨迹，配置折线闭合 / 单路往返 / 6点操场与道路吸附参数。" data-tip-kbd="Ctrl+1">
          <span className="nav-icon"><Route size={15} /></span>
          <span>路线规划</span>
          <span className="nav-shortcut">Ctrl+1</span>
        </button>
        <button type="button" className={`nav-item ${activeTab === 'run' ? 'is-active' : ''}`} onClick={() => onChangeTab('run')} data-tip-title="摇杆巡航与拟人配速" data-tip="实时调节多层随机配速区间、步态波形、急弯减速，或用 360° 浮层摇杆与 WASD 键手动接管方向。" data-tip-kbd="Ctrl+2">
          <span className="nav-icon"><Gamepad2 size={15} /></span>
          <span>摇杆巡航</span>
          <span className="nav-shortcut">Ctrl+2</span>
        </button>
        <button type="button" className={`nav-item ${activeTab === 'system' ? 'is-active' : ''}`} onClick={() => onChangeTab('system')} data-tip-title="设备与全自动部署" data-tip="执行 MuMu12 环境 7 项自检、一键下载最新版 MuMu 并配置 Android 12 (DirectX 渲染)、一键安装步道乐跑 v4.3.1 与官方 64 位微信/QQ。" data-tip-kbd="Ctrl+3">
          <span className="nav-icon"><Settings2 size={15} /></span>
          <span>设备与配置</span>
          <span className="nav-shortcut">Ctrl+3</span>
        </button>
      </div>

      <section className="rail-card">
        <div className="rail-card-head">
          <span className="rail-card-title"><Compass size={13} />定位与选区</span>
        </div>

        <div style={{ display: 'grid', gridTemplateColumns: '1fr 1fr', gap: 5 }}>
          <button type="button" className="btn btn-soft btn-xs" disabled={locatingGps} onClick={props.onLocateUserGps} data-tip-title="自动三级 GPS 定位" data-tip="依次尝试 Windows 系统定位服务 → MuMu12 实时虚拟定位 → 网络 IP 粗定位，快速飞移到你当前所在城市或校区。">
            {locatingGps ? <Loader2 size={11} className="spin" /> : <LocateFixed size={11} />}
            {locatingGps ? '定位中...' : 'GPS 定位'}
          </button>
          <button type="button" className="btn btn-secondary btn-xs" onClick={props.onReadMumuGps} data-tip-title="读取模拟器当前坐标" data-tip="从已连接的 MuMu12 模拟器读取当前 GPS 坐标并跳转地图视野。">
            <Navigation size={11} />
            读取 MuMu
          </button>
        </div>

        <RegionCascadePicker
          onFocusPoint={onFocusPoint}
          onRegionChange={(hint, center) => { setRegionHint(hint); setRegionCenter(center); }}
        />

        <div style={{ display: 'flex', gap: 5 }}>
          <input
            className="input"
            value={query}
            placeholder={regionHint ? '在当前区域搜学校/操场...' : '搜学校、地名或 lat, lon'}
            onChange={(e) => { setQuery(e.target.value); if (!e.target.value.trim()) clearSearch(); }}
            onKeyDown={(e) => { if (e.key === 'Enter') void handleSearch(); }}
          />
          {query && (
            <button type="button" className="icon-btn" onClick={clearSearch} title="清空搜索">
              <X size={12} />
            </button>
          )}
          <button type="button" className="icon-btn" onClick={() => void handleSearch()} disabled={searching} title={searching ? '正在搜索…国内直连较慢，请稍候' : undefined} data-tip-title="多源智能地名检索" data-tip="支持搜索大学、校区、田径场名称，也支持直接输入「纬度, 经度」回车秒跳（自动识别系统代理与离线行政区）。" data-tip-kbd="Enter">
            {searching ? <Loader2 size={13} className="spin" /> : <Search size={13} />}
          </button>
        </div>

        {!amapKey && (
          <div style={{ fontSize: '0.62rem', color: 'var(--text-tertiary)', lineHeight: 1.45 }}>
            国内直连搜索较慢（约 8 秒），可开启代理软件优化，或在「设备与配置」填写高德 Key 提速。
          </div>
        )}

        {searchError && <div style={{ fontSize: '0.64rem', color: 'var(--danger)', lineHeight: 1.4 }}>{searchError}</div>}
        {!searching && searchTouched && !searchError && searchResults.length === 0 && (
          <div style={{ fontSize: '0.64rem', color: 'var(--text-tertiary)', lineHeight: 1.45 }}>
            未找到「{query.trim()}」，可尝试先选上方省/市/区再搜，或直接粘贴「纬度, 经度」。
          </div>
        )}

        {searchResults.length > 0 && (
          <div style={{ display: 'flex', flexDirection: 'column', gap: 4 }}>
            {searchResults.slice(0, 6).map((item, idx) => (
              <div key={`${item.name}-${idx}`} className="list-row" style={{ justifyContent: 'space-between' }}>
                <button type="button" style={{ flex: 1, textAlign: 'left', minWidth: 0 }} onClick={() => onFocusPoint({ lat: item.lat, lon: item.lon }, item.name, item.source === 'region' ? 13 : 16)}>
                  <div style={{ fontSize: '0.72rem', fontWeight: 550, overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>{item.name}</div>
                  <div style={{ fontSize: '0.61rem', color: 'var(--text-tertiary)', overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>[{item.district || SEARCH_SOURCE_LABEL[item.source] || item.source}] {item.address}</div>
                </button>
                <button type="button" className="icon-btn" style={{ width: 22, height: 22 }} onClick={() => props.onAddFavorite(item.name, { lat: item.lat, lon: item.lon })} title="保存到自定义地点">
                  <Star size={11} />
                </button>
                <button
                  type="button"
                  className="btn btn-soft btn-xs"
                  disabled={teleportLocked}
                  onClick={() => onSetStartHere({ lat: item.lat, lon: item.lon }, true)}
                  title={teleportLocked ? '巡航中不可瞬移，请先按 Space 暂停' : '设为起跑点并移至此处'}
                >
                  设为起点
                </button>
              </div>
            ))}
          </div>
        )}

        <LandmarksSection
          campus={campus}
          favorites={favorites}
          getCurrentPos={getCurrentPos}
          pickSpotMode={pickSpotMode}
          pickedSpotPos={pickedSpotPos}
          teleportLocked={teleportLocked}
          onFocusPoint={onFocusPoint}
          onSetStartHere={onSetStartHere}
          onTogglePickSpotMode={props.onTogglePickSpotMode}
          onAddFavorite={props.onAddFavorite}
          onUpdateFavorite={props.onUpdateFavorite}
          onRemoveFavorite={props.onRemoveFavorite}
          onRemoveLandmark={props.onRemoveLandmark}
        />
      </section>

      <section className="rail-card">
        <div className="rail-card-head">
          <span className="rail-card-title"><FolderOpen size={13} />预设路线库</span>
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
                props.onSavePreset(presetName.trim());
                setPresetName('');
              }
            }}
          />
          <button
            type="button"
            className="btn btn-secondary btn-xs"
            onClick={() => { props.onSavePreset(presetName.trim() || `路线 ${presets.length + 1}`); setPresetName(''); }}
            data-tip-title="保存当前路线到预设库"
            data-tip="把地图上画好的控制点与贴路轨迹保存在本地预设库，下次打开一键载入即可直接起跑。"
          >
            <Save size={11} />
            存
          </button>
        </div>

        <div style={{ display: 'flex', flexDirection: 'column', gap: 4 }}>
          {presets.map((p) => (
            <div key={p.path} className="list-row">
              <button type="button" style={{ flex: 1, textAlign: 'left', minWidth: 0 }} onClick={() => props.onLoadPreset(p.path)} title="点击加载该预设路线">
                <div style={{ fontSize: '0.72rem', fontWeight: 550, overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>{p.name}</div>
                <div className="mono" style={{ fontSize: '0.62rem', color: 'var(--text-tertiary)' }}>{p.pointCount} 点 · {Math.round(p.distanceM)} m</div>
              </button>
              <button type="button" className="btn btn-soft btn-xs" onClick={() => props.onLoadPreset(p.path)}>载入</button>
              <button type="button" className="icon-btn" style={{ width: 22, height: 22 }} title="删除预设" onClick={() => props.onDeletePreset(p.path)}>
                <Trash2 size={11} />
              </button>
            </div>
          ))}
        </div>
      </section>

      {activeTab === 'plan' && (
        <section className="rail-card">
          <div className="rail-card-head">
            <span className="rail-card-title"><Plus size={13} />控制点清单 ({route.waypoints.length})</span>
            <div style={{ display: 'flex', gap: 3 }}>
              <button type="button" className="icon-btn" style={{ width: 24, height: 24 }} disabled={!route.canUndo} onClick={props.onUndo} data-tip-title="撤销上一步路线编辑" data-tip="回退刚才添加、移动或删除的控制点操作。" data-tip-kbd="Ctrl+Z">
                <Undo2 size={12} />
              </button>
              <button type="button" className="icon-btn" style={{ width: 24, height: 24 }} disabled={!route.canRedo} onClick={props.onRedo} data-tip-title="重做路线编辑" data-tip="恢复刚刚撤销的控制点修改。" data-tip-kbd="Ctrl+Y">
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
                const canToggleSeg = route.mode === 'polyline' && (idx + 1 < route.waypoints.length || (route.loopType === 'closed' && route.waypoints.length > 2));
                return (
                  <div key={idx} className="list-row">
                    <span className="mono" style={{ width: 22, fontSize: '0.68rem', fontWeight: 700, color: 'var(--accent)', flexShrink: 0 }}>#{idx + 1}</span>
                    <button type="button" className="mono" style={{ flex: 1, textAlign: 'left', fontSize: '0.66rem', color: 'var(--text-secondary)' }} onClick={() => onFocusPoint(pt, `控制点 #${idx + 1}`)} title="居中查看此控制点">
                      {pt.lat.toFixed(5)}, {pt.lon.toFixed(5)}
                    </button>
                    {canToggleSeg && (
                      <button
                        type="button"
                        className={`btn btn-xs ${segSnapped ? 'btn-soft' : 'btn-secondary'}`}
                        style={{ padding: '0 6px', height: 22, fontSize: '0.63rem' }}
                        onClick={() => props.onToggleSegSnap(idx)}
                        data-tip-title={`第 ${idx + 1} 段连接方式：${segSnapped ? '贴路吸附' : '直线直连'}`}
                        data-tip="若某段校园内部通道无路网导致吸附绕远（地图呈橙色虚线），点击此按钮可将该段单独改为直线通过。"
                      >
                        {segSnapped ? <Link2 size={10} /> : <Unlink2 size={10} />}
                        {segSnapped ? '吸附' : '直线'}
                      </button>
                    )}
                    <button type="button" className="icon-btn" style={{ width: 22, height: 22 }} onClick={() => props.onRemoveWaypoint(idx)} title="删除控制点">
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
});
