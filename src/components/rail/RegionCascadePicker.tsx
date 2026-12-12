/**
 * Offline 3-level China administrative region cascade picker (Province -> City -> District).
 * Automatically zooms the map and provides region hints for place search.
 */

import { useMemo, useState } from 'react';
import { X } from 'lucide-react';
import chinaRegionsRaw from '../../data/chinaRegions.json';
import type { LatLon } from '../../types';

interface RegionNode {
  n: string;
  a: number;
  o: number;
  c?: RegionNode[];
}

const CHINA_REGIONS = chinaRegionsRaw as RegionNode[];

interface RegionCascadePickerProps {
  onFocusPoint: (pt: LatLon, label?: string, zoom?: number) => void;
  onRegionChange: (hint: string, center: LatLon | null) => void;
}

export function RegionCascadePicker({ onFocusPoint, onRegionChange }: RegionCascadePickerProps) {
  const [provName, setProvName] = useState('');
  const [cityName, setCityName] = useState('');
  const [distName, setDistName] = useState('');

  const selectedProvince = useMemo(() => CHINA_REGIONS.find((p) => p.n === provName) ?? null, [provName]);
  const cities = selectedProvince?.c ?? [];
  const selectedCity = useMemo(() => cities.find((c) => c.n === cityName) ?? null, [cities, cityName]);
  const districts = selectedCity?.c ?? [];

  const activeRegionLabel = useMemo(
    () => [provName, cityName !== provName ? cityName : '', distName].filter(Boolean).join(' · '),
    [provName, cityName, distName]
  );

  const emitRegion = (p: string, c: string, d: string, node: RegionNode | null) => {
    const hint = [p, c !== p ? c : '', d].filter(Boolean).join('');
    onRegionChange(hint, node ? { lat: node.a, lon: node.o } : null);
  };

  const handleSelectProvince = (nextProv: string) => {
    setProvName(nextProv);
    setCityName('');
    setDistName('');
    const pNode = nextProv ? CHINA_REGIONS.find((p) => p.n === nextProv) ?? null : null;
    if (!pNode) {
      emitRegion('', '', '', null);
      return;
    }
    if (pNode.c && pNode.c.length === 1) {
      const onlyCity = pNode.c[0];
      setCityName(onlyCity.n);
      onFocusPoint({ lat: onlyCity.a, lon: onlyCity.o }, onlyCity.n, 11);
      emitRegion(nextProv, onlyCity.n, '', onlyCity);
    } else {
      onFocusPoint({ lat: pNode.a, lon: pNode.o }, pNode.n, 7);
      emitRegion(nextProv, '', '', pNode);
    }
  };

  const selectChildRegion = (
    nextName: string,
    list: RegionNode[],
    zoomLevel: number,
    isCity: boolean
  ) => {
    if (isCity) {
      setCityName(nextName);
      setDistName('');
    } else {
      setDistName(nextName);
    }
    const node = nextName ? list.find((item) => item.n === nextName) ?? null : null;
    if (node) {
      onFocusPoint({ lat: node.a, lon: node.o }, node.n, zoomLevel);
    }
    emitRegion(
      provName,
      isCity ? nextName : cityName,
      isCity ? '' : nextName,
      node ?? (isCity ? selectedProvince : selectedCity)
    );
  };

  const resetRegion = () => {
    setProvName('');
    setCityName('');
    setDistName('');
    onRegionChange('', null);
  };

  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: 4 }}>
      <div style={{ fontSize: '0.64rem', color: 'var(--text-tertiary)' }}>
        手选区域（省 → 市 → 区/县，选即缩放）
      </div>
      <div className="region-cascade-grid">
        <select
          className="select region-select"
          value={provName}
          onChange={(e) => handleSelectProvince(e.target.value)}
          data-tip-title="1. 选择省份 / 直辖市"
          data-tip="离线内置全国 35 个省级行政区，选中后地图自动平滑缩放至省级视野 (Z7)。"
        >
          <option value="">省份</option>
          {CHINA_REGIONS.map((p) => (
            <option key={p.n} value={p.n}>{p.n}</option>
          ))}
        </select>
        <select
          className="select region-select"
          value={cityName}
          disabled={!selectedProvince || cities.length === 0}
          onChange={(e) => selectChildRegion(e.target.value, cities, 11, true)}
          data-tip-title="2. 选择地级市"
          data-tip="选中城市后地图自动缩放至城市视野 (Z11)，并将下方地名搜索锁定在该市范围。"
        >
          <option value="">城市</option>
          {cities.map((c) => (
            <option key={c.n} value={c.n}>{c.n}</option>
          ))}
        </select>
        <select
          className="select region-select"
          value={distName}
          disabled={!selectedCity || districts.length === 0}
          onChange={(e) => selectChildRegion(e.target.value, districts, 14, false)}
          data-tip-title="3. 选择区 / 县"
          data-tip="覆盖全国 3,341 个区县，选中后直达区县级视野 (Z14)，方便快速找到大学城与校区操场。"
        >
          <option value="">区县</option>
          {districts.map((d) => (
            <option key={d.n} value={d.n}>{d.n}</option>
          ))}
        </select>
      </div>
      {activeRegionLabel && (
        <div className="region-crumb">
          <span style={{ overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
            已选：{activeRegionLabel}
          </span>
          <button type="button" className="icon-btn" style={{ width: 16, height: 16 }} title="清空区域筛选" onClick={resetRegion}>
            <X size={10} />
          </button>
        </div>
      )}
    </div>
  );
}
