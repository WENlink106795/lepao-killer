/**
 * Campus landmarks chip grid and custom favorite spot manager (add/edit/map-pick/delete).
 */

import { useEffect, useState } from 'react';
import { Check, Crosshair, LocateFixed, MapPin, Pencil, Plus, Star, Trash2, X } from 'lucide-react';
import type { CampusProfile, FavoriteSpot, LatLon } from '../../types';

const CAT_LABEL: Record<string, string> = {
  stadium: '田径场',
  gate: '校门',
  building: '建筑',
  dorm: '公寓',
  landmark: '地标',
};

export function parseCoordText(raw: string): LatLon | null {
  const m = raw.trim().match(/^(-?\d+(?:\.\d+)?)\s*[,，\s]\s*(-?\d+(?:\.\d+)?)$/);
  if (!m) return null;
  const lat = Number(m[1]);
  const lon = Number(m[2]);
  if (!Number.isFinite(lat) || !Number.isFinite(lon)) return null;
  if (lat < -90 || lat > 90 || lon < -180 || lon > 180) return null;
  return { lat, lon };
}

interface LandmarksSectionProps {
  campus: CampusProfile;
  favorites: FavoriteSpot[];
  getCurrentPos: () => LatLon;
  pickSpotMode: boolean;
  pickedSpotPos: { pt: LatLon; seq: number } | null;
  teleportLocked?: boolean;
  onFocusPoint: (pt: LatLon, label?: string, zoom?: number) => void;
  onSetStartHere: (pt: LatLon, moveCurrent: boolean) => void;
  onTogglePickSpotMode: (active: boolean) => void;
  onAddFavorite: (name: string, pt: LatLon) => void;
  onUpdateFavorite: (id: string, name: string, pt: LatLon) => void;
  onRemoveFavorite: (id: string) => void;
  onRemoveLandmark: (id: string) => void;
}

export function LandmarksSection({
  campus,
  favorites,
  getCurrentPos,
  pickSpotMode,
  pickedSpotPos,
  teleportLocked = false,
  onFocusPoint,
  onSetStartHere,
  onTogglePickSpotMode,
  onAddFavorite,
  onUpdateFavorite,
  onRemoveFavorite,
  onRemoveLandmark,
}: LandmarksSectionProps) {
  const [spotFormOpen, setSpotFormOpen] = useState(false);
  const [editingSpotId, setEditingSpotId] = useState<string | null>(null);
  const [spotName, setSpotName] = useState('');
  const [spotCoordText, setSpotCoordText] = useState('');
  const [spotError, setSpotError] = useState<string | null>(null);

  useEffect(() => {
    if (!pickedSpotPos) return;
    setSpotFormOpen(true);
    setSpotCoordText(`${pickedSpotPos.pt.lat.toFixed(6)}, ${pickedSpotPos.pt.lon.toFixed(6)}`);
    setSpotError(null);
  }, [pickedSpotPos]);

  const openAddForm = () => {
    const pos = getCurrentPos();
    setEditingSpotId(null);
    setSpotName(`地点 ${favorites.length + 1}`);
    setSpotCoordText(`${pos.lat.toFixed(6)}, ${pos.lon.toFixed(6)}`);
    setSpotError(null);
    setSpotFormOpen(true);
  };

  const openEditForm = (fav: FavoriteSpot) => {
    setEditingSpotId(fav.id);
    setSpotName(fav.name);
    setSpotCoordText(`${fav.lat.toFixed(6)}, ${fav.lon.toFixed(6)}`);
    setSpotError(null);
    setSpotFormOpen(true);
  };

  const closeForm = () => {
    setSpotFormOpen(false);
    setEditingSpotId(null);
    setSpotError(null);
    if (pickSpotMode) onTogglePickSpotMode(false);
  };

  const handleSave = () => {
    const parsed = parseCoordText(spotCoordText);
    if (!parsed) {
      setSpotError('请输入有效坐标：纬度, 经度（如 39.9042, 116.4074）');
      return;
    }
    const cleanName = spotName.trim() || `地点 ${favorites.length + 1}`;
    if (editingSpotId) onUpdateFavorite(editingSpotId, cleanName, parsed);
    else onAddFavorite(cleanName, parsed);
    closeForm();
  };

  return (
    <>
      {campus.landmarks.length > 0 && (
        <>
          <div style={{ fontSize: '0.65rem', color: 'var(--text-tertiary)', marginTop: 2 }}>
            校区地标（点 × 可移除）
          </div>
          <div className="chip-grid-2">
            {campus.landmarks.map((lm) => (
              <div key={lm.id} className="landmark-chip-wrap">
                <button
                  type="button"
                  className="landmark-chip"
                  title={
                    teleportLocked
                      ? `${lm.name}${lm.note ? ` · ${lm.note}` : ''}（单击定位，巡航中不可瞬移）`
                      : `${lm.name}${lm.note ? ` · ${lm.note}` : ''}（单击定位，双击设为起点）`
                  }
                  onClick={() => onFocusPoint({ lat: lm.lat, lon: lm.lon }, lm.name)}
                  onDoubleClick={() => {
                    if (teleportLocked) onFocusPoint({ lat: lm.lat, lon: lm.lon }, lm.name);
                    else onSetStartHere({ lat: lm.lat, lon: lm.lon }, true);
                  }}
                >
                  <span className="landmark-chip-name">{lm.name}</span>
                  <span className="landmark-chip-cat">{CAT_LABEL[lm.category] ?? lm.category}</span>
                </button>
                <button
                  type="button"
                  className="landmark-chip-del"
                  title={`移除地标「${lm.name}」`}
                  onClick={(e) => { e.stopPropagation(); onRemoveLandmark(lm.id); }}
                >
                  <X size={10} />
                </button>
              </div>
            ))}
          </div>
        </>
      )}

      <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', marginTop: 2 }}>
        <span style={{ fontSize: '0.66rem', color: 'var(--text-tertiary)', display: 'flex', alignItems: 'center', gap: 4 }}>
          <Star size={11} /> 自定义地点 ({favorites.length})
        </span>
        <button
          type="button"
          className="btn btn-ghost btn-xs"
          onClick={() => (spotFormOpen ? closeForm() : openAddForm())}
          data-tip-title="添加自定义常用地点"
          data-tip="将本校操场入口、宿舍楼或打卡点存为自定义书签，支持地图点选拾取坐标，后续双击即可瞬移设起点。"
        >
          <Plus size={11} />
          {spotFormOpen ? '收起' : '添加地点'}
        </button>
      </div>

      {spotFormOpen && (
        <div className="custom-spot-form">
          <input
            className="input"
            value={spotName}
            placeholder="地点名称（如 东操场 / 北门）"
            onChange={(e) => setSpotName(e.target.value)}
            onKeyDown={(e) => { if (e.key === 'Enter') handleSave(); }}
          />
          <input
            className="input"
            value={spotCoordText}
            placeholder="纬度, 经度（如 39.9042, 116.4074）"
            onChange={(e) => { setSpotCoordText(e.target.value); setSpotError(null); }}
            onKeyDown={(e) => { if (e.key === 'Enter') handleSave(); }}
          />
          <div style={{ display: 'grid', gridTemplateColumns: '1fr 1fr', gap: 4 }}>
            <button
              type="button"
              className="btn btn-secondary btn-xs"
              onClick={() => {
                const pos = getCurrentPos();
                setSpotCoordText(`${pos.lat.toFixed(6)}, ${pos.lon.toFixed(6)}`);
                setSpotError(null);
              }}
              title="填入当前定位坐标"
            >
              <LocateFixed size={10} />
              用当前点
            </button>
            <button
              type="button"
              className={`btn btn-xs ${pickSpotMode ? 'btn-soft' : 'btn-secondary'}`}
              onClick={() => onTogglePickSpotMode(!pickSpotMode)}
              title="在地图上左键点击拾取坐标"
            >
              <Crosshair size={10} />
              {pickSpotMode ? '请点击地图' : '地图点选'}
            </button>
          </div>
          {spotError && <div style={{ fontSize: '0.62rem', color: 'var(--danger)' }}>{spotError}</div>}
          <div style={{ display: 'flex', justifyContent: 'flex-end', gap: 4 }}>
            <button type="button" className="btn btn-secondary btn-xs" onClick={closeForm}>取消</button>
            <button type="button" className="btn btn-primary btn-xs" onClick={handleSave}>
              <Check size={10} />
              {editingSpotId ? '保存修改' : '保存地点'}
            </button>
          </div>
        </div>
      )}

      {favorites.length > 0 ? (
        <div style={{ display: 'flex', flexDirection: 'column', gap: 4 }}>
          {favorites.map((fav) => (
            <div key={fav.id} className="list-row">
              <MapPin size={11} style={{ color: 'var(--accent)', flexShrink: 0 }} />
              <button
                type="button"
                style={{ flex: 1, textAlign: 'left', minWidth: 0 }}
                title={
                  teleportLocked
                    ? `${fav.name} (${fav.lat.toFixed(5)}, ${fav.lon.toFixed(5)}) — 单击定位，巡航中不可瞬移`
                    : `${fav.name} (${fav.lat.toFixed(5)}, ${fav.lon.toFixed(5)}) — 单击定位，双击设为起点`
                }
                onClick={() => onFocusPoint({ lat: fav.lat, lon: fav.lon }, fav.name)}
                onDoubleClick={() => {
                  if (teleportLocked) onFocusPoint({ lat: fav.lat, lon: fav.lon }, fav.name);
                  else onSetStartHere({ lat: fav.lat, lon: fav.lon }, true);
                }}
              >
                <div style={{ fontSize: '0.71rem', fontWeight: 550, overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>{fav.name}</div>
                <div className="custom-spot-meta">{fav.lat.toFixed(5)}, {fav.lon.toFixed(5)}</div>
              </button>
              <button
                type="button"
                className="icon-btn"
                style={{ width: 22, height: 22 }}
                disabled={teleportLocked}
                title={teleportLocked ? '巡航中不可瞬移，请先按 Space 暂停' : '设为起点并瞬移到此'}
                onClick={() => onSetStartHere({ lat: fav.lat, lon: fav.lon }, true)}
              >
                <Crosshair size={11} />
              </button>
              <button type="button" className="icon-btn" style={{ width: 22, height: 22 }} title="编辑名称与坐标" onClick={() => openEditForm(fav)}>
                <Pencil size={11} />
              </button>
              <button type="button" className="icon-btn" style={{ width: 22, height: 22 }} title="删除自定义地点" onClick={() => onRemoveFavorite(fav.id)}>
                <Trash2 size={11} />
              </button>
            </div>
          ))}
        </div>
      ) : (
        !spotFormOpen && (
          <div style={{ fontSize: '0.65rem', color: 'var(--text-tertiary)', lineHeight: 1.45 }}>
            暂无自定义地点，点击「添加地点」可用当前位置、地图点选或手动坐标保存常用起跑点。
          </div>
        )
      )}
    </>
  );
}
