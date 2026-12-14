/**
 * GitHub Release update checker and SHA-256-verified portable zip downloader card.
 */

import { useEffect, useState } from 'react';
import { ChevronDown, ChevronUp, Download, Loader2, RefreshCw } from 'lucide-react';
import pkg from '../../../package.json';
import { api } from '../../api';
import { formatErr } from '../../hooks/useWorkbenchActions';
import type { UpdateInfo } from '../../types';

let sharedUpdateInfo: UpdateInfo | null = null;
const updateListeners = new Set<(info: UpdateInfo | null) => void>();

/** Publishes an update check snapshot to both `TitleBar` and `UpdateSection`. */
export function publishUpdateInfo(info: UpdateInfo | null): void {
  sharedUpdateInfo = info;
  for (const listener of updateListeners) {
    listener(info);
  }
}

/** Subscribes a React state setter to shared update check snapshots. */
export function subscribeUpdateInfo(listener: (info: UpdateInfo | null) => void): () => void {
  updateListeners.add(listener);
  listener(sharedUpdateInfo);
  return () => {
    updateListeners.delete(listener);
  };
}

export function UpdateSection(): JSX.Element {
  const [info, setInfo] = useState<UpdateInfo | null>(() => sharedUpdateInfo);
  const [checking, setChecking] = useState(false);
  const [downloading, setDownloading] = useState(false);
  const [notesOpen, setNotesOpen] = useState(false);
  const [downloadedPath, setDownloadedPath] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => subscribeUpdateInfo(setInfo), []);

  const currentVersion = info?.current || pkg.version;

  const handleCheck = async () => {
    if (checking || downloading) return;
    setChecking(true);
    setError(null);
    try {
      const next = await api.check_update();
      publishUpdateInfo(next);
    } catch (err: unknown) {
      setError(formatErr(err, '检查更新失败'));
    } finally {
      setChecking(false);
    }
  };

  const handleDownload = async () => {
    if (downloading || checking) return;
    setDownloading(true);
    setError(null);
    setDownloadedPath(null);
    try {
      const savedPath = await api.download_update();
      setDownloadedPath(savedPath);
    } catch (err: unknown) {
      setError(formatErr(err, '下载更新包失败'));
    } finally {
      setDownloading(false);
    }
  };

  const publishedDate = info?.publishedAt ? info.publishedAt.slice(0, 10) : '';

  return (
    <section className="rail-card">
      <div className="rail-card-head">
        <span className="rail-card-title">软件更新</span>
        <button
          type="button"
          className="btn btn-secondary btn-xs"
          disabled={checking || downloading}
          onClick={() => void handleCheck()}
          data-tip-title="检查 GitHub Release 新版本"
          data-tip="向 GitHub 查询最新正式版本，如发现更新可走镜像加速下载并自动校验 SHA-256。"
        >
          <RefreshCw size={11} className={checking ? 'spin' : ''} />
          {checking ? '检查中…' : '检查更新'}
        </button>
      </div>

      <div className="mono tabular-nums" style={{ fontSize: '0.7rem', color: 'var(--text-secondary)' }}>
        当前版本 v{currentVersion}
      </div>

      {info && !info.hasUpdate && (
        <div style={{ fontSize: '0.7rem', color: 'var(--success)' }}>
          ✅ 已是最新版本 v{info.current}
        </div>
      )}

      {info && info.hasUpdate && (
        <div style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
          <div style={{ fontSize: '0.71rem', fontWeight: 600, color: 'var(--text-primary)' }}>
            🆕 发现新版本 v{info.latest}
            {publishedDate ? ` · ${publishedDate}` : ''}
          </div>

          <div style={{ display: 'flex', gap: 6, flexWrap: 'wrap' }}>
            {info.notes && (
              <button
                type="button"
                className="btn btn-secondary btn-xs"
                onClick={() => setNotesOpen((v) => !v)}
                data-tip-title="查看版本更新说明"
                data-tip="展开或收起 GitHub Release 发布说明。"
              >
                {notesOpen ? <ChevronUp size={11} /> : <ChevronDown size={11} />}
                查看说明
              </button>
            )}
            <button
              type="button"
              className="btn btn-primary btn-xs"
              disabled={!info.downloadable || downloading || checking}
              onClick={() => void handleDownload()}
              data-tip-title="下载新版本便携压缩包"
              data-tip="自动校验 SHA-256 后保存到系统「下载」文件夹并定位文件，不会自动覆盖正在运行的程序。"
            >
              {downloading ? <Loader2 size={11} className="spin" /> : <Download size={11} />}
              {downloading ? '下载校验中…' : '下载更新'}
            </button>
          </div>

          {notesOpen && info.notes && (
            <pre
              style={{
                margin: 0,
                padding: 8,
                borderRadius: 'var(--radius-sm)',
                background: 'var(--bg-input)',
                border: '1px solid var(--border)',
                fontSize: '0.65rem',
                color: 'var(--text-secondary)',
                whiteSpace: 'pre-wrap',
                wordBreak: 'break-word',
                maxHeight: 160,
                overflowY: 'auto',
              }}
            >
              {info.notes}
            </pre>
          )}

          {!info.downloadable && (
            <div style={{ fontSize: '0.65rem', color: 'var(--text-tertiary)' }}>
              当前发布尚未附带便携包或 SHA256SUMS.txt，请稍后再试。
            </div>
          )}
        </div>
      )}

      {downloadedPath && (
        <div className="callout is-success" style={{ fontSize: '0.67rem', flexDirection: 'column', alignItems: 'flex-start', gap: 3 }}>
          <span>已保存到「下载」文件夹并已在资源管理器中选中，请解压后替换旧版本（设置和路线不会丢失）。</span>
          <span className="mono" style={{ fontSize: '0.62rem', color: 'var(--text-tertiary)', wordBreak: 'break-all' }}>
            {downloadedPath}
          </span>
        </div>
      )}

      {error && (
        <div style={{ fontSize: '0.66rem', color: 'var(--danger)', lineHeight: 1.4 }}>
          {error}
        </div>
      )}
    </section>
  );
}
