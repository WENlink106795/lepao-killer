/**
 * Background offline map pack polling hook: attaches on mount, polls at 500ms while
 * running, and emits categorized completion/cancellation/fallback notifications.
 */

import { useCallback, useEffect, useRef, useState } from 'react';
import { api } from '../api';
import type { MapLayerId, OfflineArea, OfflineJobStatus } from '../types';
import { formatErr } from './useWorkbenchActions';

export interface OfflineStartRequest extends OfflineArea {
  layers: MapLayerId[];
  zMin: number;
  zMax: number;
  includeRoads: boolean;
}

export function useOfflineJob(params: {
  onNotify: (level: 'success' | 'warn' | 'info', msg: string) => void;
  onFinished: (status: OfflineJobStatus) => void;
}): {
  status: OfflineJobStatus | null;
  start: (req: OfflineStartRequest) => Promise<void>;
  cancel: () => Promise<void>;
} {
  const [status, setStatus] = useState<OfflineJobStatus | null>(null);
  const prevStateRef = useRef<OfflineJobStatus['state']>('idle');
  const onNotifyRef = useRef(params.onNotify);
  const onFinishedRef = useRef(params.onFinished);

  onNotifyRef.current = params.onNotify;
  onFinishedRef.current = params.onFinished;

  const applyStatus = useCallback((next: OfflineJobStatus) => {
    const prevState = prevStateRef.current;
    prevStateRef.current = next.state;
    setStatus(next);

    if (prevState === 'running' && next.state !== 'running') {
      if (next.state === 'done') {
        let msg = next.message || '离线地图包下载完成';
        if (next.roadsState === 'fallback' && !msg.includes('代理')) {
          msg += '（路网未能下载，将使用逐段步行路由吸附；大陆直连较慢，可开启代理软件优化）';
        }
        onNotifyRef.current('success', msg);
      } else if (next.state === 'cancelled') {
        onNotifyRef.current('info', '已取消离线包下载，已下载的瓦片会保留');
      } else if (next.state === 'failed') {
        const base = next.message || '离线包下载失败';
        const msg = base.includes('代理')
          ? base
          : `${base}（大陆直连较慢，可开启代理软件优化）`;
        onNotifyRef.current('warn', msg);
      }
      onFinishedRef.current(next);
    }
  }, []);

  useEffect(() => {
    let active = true;
    void api
      .offline_download_status()
      .then((s) => {
        if (!active) return;
        prevStateRef.current = s.state;
        setStatus(s);
      })
      .catch(() => undefined);
    return () => {
      active = false;
    };
  }, []);

  const isRunning = status?.state === 'running';
  useEffect(() => {
    if (!isRunning) return;
    let cancelled = false;
    let inflight = false;
    const poll = () => {
      if (cancelled || inflight) return;
      inflight = true;
      void api
        .offline_download_status()
        .then((s) => {
          if (!cancelled) applyStatus(s);
        })
        .catch(() => undefined)
        .finally(() => {
          inflight = false;
        });
    };
    const timer = window.setInterval(poll, 500);
    return () => {
      cancelled = true;
      window.clearInterval(timer);
    };
  }, [isRunning, applyStatus]);

  const start = useCallback(
    async (req: OfflineStartRequest) => {
      try {
        const s = await api.offline_download_start(req);
        applyStatus(s);
      } catch (err: unknown) {
        onNotifyRef.current('warn', formatErr(err, '启动离线包下载失败'));
      }
    },
    [applyStatus]
  );

  const cancel = useCallback(async () => {
    try {
      const s = await api.offline_download_cancel();
      applyStatus(s);
    } catch (err: unknown) {
      onNotifyRef.current('warn', formatErr(err, '取消离线包下载失败'));
    }
  }, [applyStatus]);

  return { status, start, cancel };
}
