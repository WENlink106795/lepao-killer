/**
 * Offline region map pack download modal: region mode (viewport / box select),
 * multi-layer checkboxes, Z14-Z18 range, road prefetch toggle, debounced estimate,
 * and live background job progress view.
 */

import { useEffect, useMemo, useRef, useState } from 'react';
import { Download, Loader2, SquareDashedMousePointer, X } from 'lucide-react';
import { api, haversineM } from '../../api';
import { formatErr } from '../../hooks/useWorkbenchActions';
import type {
  MapLayerId,
  OfflineArea,
  OfflineEstimate,
  OfflineJobStatus,
  OfflineRoadsState,
} from '../../types';

const OFFLINE_ZOOM_LEVELS = [14, 15, 16, 17, 18] as const;

const OFFLINE_LAYER_CHOICES: Array<{ id: MapLayerId; label: string }> = [
  { id: 'dark', label: '暗色底图' },
  { id: 'amap_vec', label: '高德矢量' },
  { id: 'amap_sat', label: '卫星影像' },
  { id: 'osm', label: 'OSM（直连可能失败）' },
];

function defaultLayerFor(layer: MapLayerId): MapLayerId {
  return layer === 'offline' ? 'dark' : layer;
}

function formatBytes(bytes: number): string {
  if (bytes < 1024 * 100) {
    return `${Math.max(1, Math.round(bytes / 1024))} KB`;
  }
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

function formatEstDuration(toDownload: number): string {
  const sec = toDownload / 10;
  if (sec < 60) {
    return `约 ${Math.max(1, Math.round(sec))} 秒`;
  }
  return `约 ${Math.max(1, Math.round(sec / 60))} 分钟`;
}

function formatRoadsStatus(roadsState: OfflineRoadsState): string {
  switch (roadsState) {
    case 'pending':
      return '待预取/预取中…';
    case 'ok':
      return '已缓存';
    case 'fallback':
      return '将使用步行路由吸附';
    default:
      return '未勾选';
  }
}

export function OfflineDownloadModal(props: {
  open: boolean;
  viewportArea: OfflineArea;
  boxArea: OfflineArea | null;
  currentLayer: MapLayerId;
  job: OfflineJobStatus | null;
  onClose: () => void;
  onRequestBoxSelect: () => void;
  onStart: (req: {
    layers: MapLayerId[];
    zMin: number;
    zMax: number;
    includeRoads: boolean;
    area: OfflineArea;
  }) => void;
  onCancelJob: () => void;
}): JSX.Element | null {
  const { open, viewportArea, boxArea, currentLayer, job, onClose, onRequestBoxSelect, onStart, onCancelJob } = props;

  const [areaMode, setAreaMode] = useState<'viewport' | 'box'>('viewport');
  const [layers, setLayers] = useState<MapLayerId[]>(() => [defaultLayerFor(currentLayer)]);
  const [zMin, setZMin] = useState(15);
  const [zMax, setZMax] = useState(18);
  const [includeRoads, setIncludeRoads] = useState(true);
  const [estimating, setEstimating] = useState(false);
  const [estimate, setEstimate] = useState<OfflineEstimate | null>(null);
  const [estimateError, setEstimateError] = useState<string | null>(null);

  const prevLayerRef = useRef<MapLayerId>(currentLayer);
  const prevBoxAreaRef = useRef<OfflineArea | null>(boxArea);

  useEffect(() => {
    if (prevLayerRef.current !== currentLayer) {
      prevLayerRef.current = currentLayer;
      if (!open) {
        setLayers([defaultLayerFor(currentLayer)]);
      }
    }
  }, [currentLayer, open]);

  useEffect(() => {
    if (boxArea && boxArea !== prevBoxAreaRef.current) {
      setAreaMode('box');
    } else if (!boxArea && areaMode === 'box') {
      setAreaMode('viewport');
    }
    prevBoxAreaRef.current = boxArea;
  }, [boxArea, areaMode]);

  useEffect(() => {
    if (!open) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.preventDefault();
        onClose();
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [open, onClose]);

  const activeArea = areaMode === 'box' && boxArea ? boxArea : viewportArea;
  const isRunning = job?.state === 'running';

  useEffect(() => {
    if (!open || isRunning) return;
    if (layers.length === 0) {
      setEstimating(false);
      setEstimate(null);
      setEstimateError(null);
      return;
    }

    let cancelled = false;
    setEstimating(true);
    setEstimateError(null);
    const timer = window.setTimeout(() => {
      void api
        .offline_download_estimate({
          layers,
          zMin,
          zMax,
          latMin: activeArea.latMin,
          lonMin: activeArea.lonMin,
          latMax: activeArea.latMax,
          lonMax: activeArea.lonMax,
        })
        .then((res) => {
          if (cancelled) return;
          setEstimate(res);
          setEstimating(false);
        })
        .catch((err: unknown) => {
          if (cancelled) return;
          setEstimate(null);
          setEstimateError(formatErr(err, '估算离线包失败'));
          setEstimating(false);
        });
    }, 300);

    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [
    open,
    isRunning,
    layers,
    zMin,
    zMax,
    activeArea.latMin,
    activeArea.lonMin,
    activeArea.latMax,
    activeArea.lonMax,
  ]);

  const areaSpanLabel = useMemo(() => {
    const midLat = (activeArea.latMin + activeArea.latMax) / 2;
    const midLon = (activeArea.lonMin + activeArea.lonMax) / 2;
    const widthKm = haversineM({ lat: midLat, lon: activeArea.lonMin }, { lat: midLat, lon: activeArea.lonMax }) / 1000;
    const heightKm = haversineM({ lat: activeArea.latMin, lon: midLon }, { lat: activeArea.latMax, lon: midLon }) / 1000;
    const wStr = widthKm < 0.1 ? widthKm.toFixed(2) : widthKm.toFixed(1);
    const hStr = heightKm < 0.1 ? heightKm.toFixed(2) : heightKm.toFixed(1);
    return `约 ${wStr} km × ${hStr} km`;
  }, [activeArea]);

  if (!open) return null;

  const toggleLayer = (id: MapLayerId) => {
    setLayers((prev) => (prev.includes(id) ? prev.filter((item) => item !== id) : [...prev, id]));
  };

  const handleZMinChange = (nextMin: number) => {
    setZMin(nextMin);
    if (nextMin > zMax) setZMax(nextMin);
  };

  const handleZMaxChange = (nextMax: number) => {
    setZMax(nextMax);
    if (nextMax < zMin) setZMin(nextMax);
  };

  if (isRunning && job) {
    const processed = job.done + job.skipped + job.failed;
    const pct = job.total > 0 ? Math.min(100, Math.round((processed / job.total) * 100)) : 0;
    return (
      <div className="modal-overlay" onClick={onClose}>
        <div
          className="modal"
          style={{ maxWidth: 430 }}
          role="dialog"
          aria-modal="true"
          aria-label="下载离线地图包"
          onClick={(e) => e.stopPropagation()}
        >
          <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 8 }}>
            <div className="modal-title" style={{ display: 'flex', alignItems: 'center', gap: 7 }}>
              <Loader2 size={15} className="spin" style={{ color: 'var(--accent)' }} />
              离线地图包下载中
            </div>
            <button type="button" className="icon-btn" onClick={onClose} title="收起弹窗（后台继续下载）">
              <X size={14} />
            </button>
          </div>

          <div style={{ display: 'flex', flexDirection: 'column', gap: 8 }}>
            <div
              style={{
                height: 8,
                borderRadius: 999,
                background: 'var(--bg-active)',
                overflow: 'hidden',
                border: '1px solid var(--border-subtle)',
              }}
            >
              <div
                style={{
                  width: `${pct}%`,
                  height: '100%',
                  background: 'var(--accent)',
                  transition: 'width 200ms var(--ease-out)',
                }}
              />
            </div>
            <div style={{ display: 'flex', justifyContent: 'space-between', fontSize: '0.73rem', color: 'var(--text-primary)' }} className="tabular-nums">
              <span>{job.message || `正在下载离线包（${processed}/${job.total}）…`}</span>
              <span className="mono">{pct}%</span>
            </div>
            <div className="callout" style={{ flexDirection: 'column', gap: 4 }}>
              <div className="tabular-nums">
                已下载 {job.done.toLocaleString()} 张 · 跳过 {job.skipped.toLocaleString()} 张 · 失败 {job.failed.toLocaleString()} 张 · 已写入 {(job.bytes / (1024 * 1024)).toFixed(2)} MB
              </div>
              <div>路网状态：{formatRoadsStatus(job.roadsState)}</div>
            </div>
          </div>

          <div className="modal-actions">
            <button type="button" className="btn btn-secondary btn-sm" onClick={onClose}>
              后台运行
            </button>
            <button
              type="button"
              className="btn btn-danger-soft btn-sm"
              onClick={onCancelJob}
              data-tip-title="取消离线包下载"
              data-tip="立即中止剩余下载任务，已经成功写入磁盘的瓦片会继续保留。"
            >
              取消下载
            </button>
          </div>
        </div>
      </div>
    );
  }

  const startDisabled =
    layers.length === 0 ||
    estimating ||
    Boolean(estimateError) ||
    !estimate ||
    estimate.overLimit ||
    estimate.toDownload === 0;

  return (
    <div className="modal-overlay" onClick={onClose}>
      <div
        className="modal"
        style={{ maxWidth: 430 }}
        role="dialog"
        aria-modal="true"
        aria-label="下载离线地图包"
        onClick={(e) => e.stopPropagation()}
      >
        <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 8 }}>
          <div className="modal-title" style={{ display: 'flex', alignItems: 'center', gap: 7 }}>
            <Download size={15} style={{ color: 'var(--accent)' }} />
            下载离线地图包
          </div>
          <button type="button" className="icon-btn" onClick={onClose} title="关闭">
            <X size={14} />
          </button>
        </div>

        <div style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
          <div style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
            <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 8 }}>
              <span style={{ fontSize: '0.73rem', fontWeight: 600, color: 'var(--text-secondary)' }}>范围</span>
              <span className="mono" style={{ fontSize: '0.68rem', color: 'var(--text-tertiary)' }}>{areaSpanLabel}</span>
            </div>
            <div style={{ display: 'flex', alignItems: 'center', flexWrap: 'wrap', gap: 10, fontSize: '0.74rem' }}>
              <label style={{ display: 'inline-flex', alignItems: 'center', gap: 5, cursor: 'pointer' }}>
                <input
                  type="radio"
                  name="offline-area-mode"
                  checked={areaMode === 'viewport'}
                  onChange={() => setAreaMode('viewport')}
                />
                当前视野
              </label>
              <label
                style={{
                  display: 'inline-flex',
                  alignItems: 'center',
                  gap: 5,
                  cursor: boxArea ? 'pointer' : 'not-allowed',
                  opacity: boxArea ? 1 : 0.5,
                }}
              >
                <input
                  type="radio"
                  name="offline-area-mode"
                  checked={areaMode === 'box'}
                  disabled={!boxArea}
                  onChange={() => setAreaMode('box')}
                />
                框选区域
              </label>
              <button
                type="button"
                className="btn btn-soft btn-xs"
                style={{ marginLeft: 'auto' }}
                onClick={onRequestBoxSelect}
                data-tip-title="在地图上框选下载范围"
                data-tip="暂时收起弹窗，在地图上按住鼠标左键拖出一个矩形区域作为离线包范围。"
              >
                <SquareDashedMousePointer size={11} />
                在地图上框选
              </button>
            </div>
          </div>

          <div style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
            <span style={{ fontSize: '0.73rem', fontWeight: 600, color: 'var(--text-secondary)' }}>图层</span>
            <div style={{ display: 'grid', gridTemplateColumns: 'repeat(2, minmax(0, 1fr))', gap: 6, fontSize: '0.73rem' }}>
              {OFFLINE_LAYER_CHOICES.map((opt) => (
                <label key={opt.id} style={{ display: 'inline-flex', alignItems: 'center', gap: 6, cursor: 'pointer' }}>
                  <input
                    type="checkbox"
                    checked={layers.includes(opt.id)}
                    onChange={() => toggleLayer(opt.id)}
                  />
                  {opt.label}
                </label>
              ))}
            </div>
          </div>

          <div style={{ display: 'flex', alignItems: 'center', gap: 10 }}>
            <span style={{ fontSize: '0.73rem', fontWeight: 600, color: 'var(--text-secondary)', flexShrink: 0 }}>层级</span>
            <label style={{ display: 'inline-flex', alignItems: 'center', gap: 6, fontSize: '0.73rem', flex: 1 }}>
              最低
              <select
                className="select"
                style={{ height: 27, fontSize: '0.72rem' }}
                value={zMin}
                onChange={(e) => handleZMinChange(Number(e.target.value))}
                aria-label="最低缩放层级"
              >
                {OFFLINE_ZOOM_LEVELS.map((z) => (
                  <option key={z} value={z}>Z{z}</option>
                ))}
              </select>
            </label>
            <label style={{ display: 'inline-flex', alignItems: 'center', gap: 6, fontSize: '0.73rem', flex: 1 }}>
              最高
              <select
                className="select"
                style={{ height: 27, fontSize: '0.72rem' }}
                value={zMax}
                onChange={(e) => handleZMaxChange(Number(e.target.value))}
                aria-label="最高缩放层级"
              >
                {OFFLINE_ZOOM_LEVELS.map((z) => (
                  <option key={z} value={z}>Z{z}</option>
                ))}
              </select>
            </label>
          </div>

          <label style={{ display: 'inline-flex', alignItems: 'center', gap: 6, fontSize: '0.74rem', cursor: 'pointer' }}>
            <input
              type="checkbox"
              checked={includeRoads}
              onChange={(e) => setIncludeRoads(e.target.checked)}
            />
            同时预取该区域路网（用于自动贴路）
          </label>

          {layers.length === 0 ? (
            <div className="callout is-warn">请至少选择一个底图图层</div>
          ) : estimating ? (
            <div className="callout">
              <Loader2 size={13} className="spin" style={{ flexShrink: 0 }} />
              <span>正在估算…</span>
            </div>
          ) : estimateError ? (
            <div className="callout is-danger">{estimateError}</div>
          ) : estimate?.overLimit ? (
            <div className="callout is-danger tabular-nums">
              共 {estimate.total.toLocaleString()} 张 · 需下载 {estimate.toDownload.toLocaleString()} 张 · 超过单次上限 {estimate.limit.toLocaleString()} 张，请缩小范围或降低最高层级
            </div>
          ) : estimate && estimate.toDownload === 0 ? (
            <div className="callout is-success tabular-nums">
              共 {estimate.total.toLocaleString()} 张 · 已缓存 {estimate.cached.toLocaleString()} 张 · 该范围已全部缓存
            </div>
          ) : estimate ? (
            <div className="callout tabular-nums">
              共 {estimate.total.toLocaleString()} 张 · 已缓存 {estimate.cached.toLocaleString()} 张 · 需下载 {estimate.toDownload.toLocaleString()} 张 · 约 {formatBytes(estimate.estBytes)} · 预计{formatEstDuration(estimate.toDownload)}
            </div>
          ) : null}
        </div>

        <div className="modal-actions">
          <button type="button" className="btn btn-secondary btn-sm" onClick={onClose}>
            取消
          </button>
          <button
            type="button"
            className="btn btn-primary btn-sm"
            disabled={startDisabled}
            onClick={() =>
              onStart({
                layers,
                zMin,
                zMax,
                includeRoads,
                area: activeArea,
              })
            }
            data-tip-title="开始下载离线地图包"
            data-tip="按每秒 10 张限速在后台下载所选瓦片到本地缓存目录，单次最多 5000 张。"
          >
            <Download size={12} />
            开始下载
          </button>
        </div>
      </div>
    </div>
  );
}
