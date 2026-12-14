/**
 * Title bar network reachability pill badge and detailed probe popover.
 */

import { useEffect, useRef, useState } from 'react';
import { RefreshCw } from 'lucide-react';
import type { NetworkReport } from '../types';

interface NetworkBadgeProps {
  report: NetworkReport | null;
  probing: boolean;
  onReprobe: () => void;
}

export function NetworkBadge({ report, probing, onReprobe }: NetworkBadgeProps): JSX.Element {
  const [open, setOpen] = useState(false);
  const wrapRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!open) return;
    const onDocClick = (e: MouseEvent) => {
      if (wrapRef.current && !wrapRef.current.contains(e.target as Node)) {
        setOpen(false);
      }
    };
    window.addEventListener('mousedown', onDocClick);
    return () => window.removeEventListener('mousedown', onDocClick);
  }, [open]);

  const isLoading = probing || report === null;
  const toneClass = isLoading
    ? ''
    : report.overall === 'ok'
      ? 'is-success'
      : report.overall === 'partial'
        ? 'is-warn'
        : 'is-danger';

  const labelText = isLoading
    ? '检测网络…'
    : report.overall === 'ok'
      ? '网络正常'
      : report.overall === 'partial'
        ? '网络受限'
        : '网络异常';

  const dangerStyle =
    !isLoading && report.overall === 'bad'
      ? {
          borderColor: 'var(--danger-line)',
          background: 'var(--danger-soft)',
          color: 'color-mix(in srgb, var(--danger) 84%, var(--text-primary))',
        }
      : undefined;

  return (
    <div className="accent-picker-wrap" ref={wrapRef}>
      <button
        type="button"
        className={`status-pill is-clickable ${toneClass}`}
        style={dangerStyle}
        onClick={() => setOpen((v) => !v)}
        data-tip-title="数据源与代理连通状态"
        data-tip="查看高德底图、OSM 路网、步行路由吸附、地名搜索与 GitHub 的实时连通性及系统代理检测结果。"
      >
        <span className="pill-dot" />
        {labelText}
      </button>

      {open && (
        <div
          className="accent-popover"
          style={{ width: 356, padding: 12, display: 'flex', flexDirection: 'column', gap: 8 }}
        >
          <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 8 }}>
            <span style={{ fontSize: '0.73rem', fontWeight: 600, color: 'var(--text-primary)' }}>
              网络状态 · 检测于 {report ? report.checkedAt : '--:--:--'}
            </span>
            <button
              type="button"
              className="btn btn-secondary btn-xs"
              disabled={probing}
              onClick={onReprobe}
              data-tip-title="重新探测网络连通性"
              data-tip="强制忽略 60 秒缓存，立即并发重测所有数据源与系统代理状态。"
            >
              <RefreshCw size={11} className={probing ? 'spin' : ''} />
              重新检测
            </button>
          </div>

          <div style={{ fontSize: '0.69rem', color: 'var(--text-secondary)' }}>
            系统代理：{report?.proxy ? `已检测到 ${report.proxy}` : '未检测到，当前为直连'}
          </div>

          {report ? (
            <table style={{ width: '100%', borderCollapse: 'collapse', fontSize: '0.69rem' }}>
              <thead>
                <tr style={{ color: 'var(--text-tertiary)', borderBottom: '1px solid var(--border)' }}>
                  <th style={{ textAlign: 'left', padding: '4px 2px', fontWeight: 500 }}>项目</th>
                  <th style={{ textAlign: 'center', padding: '4px 4px', fontWeight: 500 }}>状态</th>
                  <th style={{ textAlign: 'right', padding: '4px 4px', fontWeight: 500 }}>延迟</th>
                  <th style={{ textAlign: 'right', padding: '4px 2px', fontWeight: 500 }}>通道</th>
                </tr>
              </thead>
              <tbody>
                {report.items.map((item) => (
                  <tr key={item.id} style={{ borderBottom: '1px solid var(--border-subtle)' }}>
                    <td style={{ padding: '5px 2px', color: 'var(--text-primary)' }}>
                      <div>{item.label}</div>
                      {!item.ok && item.note && (
                        <div style={{ fontSize: '0.62rem', color: 'var(--text-tertiary)', marginTop: 1 }}>
                          {item.note}
                        </div>
                      )}
                    </td>
                    <td style={{ textAlign: 'center', padding: '5px 4px' }}>{item.ok ? '✅' : '❌'}</td>
                    <td className="mono tabular-nums" style={{ textAlign: 'right', padding: '5px 4px', color: 'var(--text-secondary)' }}>
                      {item.latencyMs !== null ? `${item.latencyMs}ms` : '—'}
                    </td>
                    <td style={{ textAlign: 'right', padding: '5px 2px', color: 'var(--text-secondary)' }}>
                      {item.ok ? (item.viaProxy ? '代理' : '直连') : '—'}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          ) : (
            <div style={{ fontSize: '0.7rem', color: 'var(--text-tertiary)', padding: '6px 0' }}>
              正在并发探测各数据源连通性…
            </div>
          )}

          {report && (report.overall === 'partial' || report.overall === 'bad') && (
            <div className="callout is-warn" style={{ fontSize: '0.67rem', padding: '6px 8px' }}>
              部分境外数据源不可达：路网会改用步行路由吸附、搜地名会较慢。可开启代理软件优化。
            </div>
          )}

          {report?.forceDirect && (
            <div className="callout" style={{ fontSize: '0.67rem', padding: '6px 8px' }}>
              当前处于强制直连测试模式（LEPAO_FORCE_DIRECT=1）。
            </div>
          )}
        </div>
      )}
    </div>
  );
}
