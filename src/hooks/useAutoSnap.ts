import { useEffect, useRef, useState } from 'react';
import { api } from '../api';
import type { RouteState } from '../types';

/**
 * 路线编辑停止 700ms 后，若后端标记 needsOnlineSnap，则自动调用 route_auto_snap。
 * 失败静默；同一会话里第一次失败时提示一次代理建议。
 */
export function useAutoSnap(params: {
  route: RouteState | null;
  applyRoute: (r: RouteState) => void;
  showToast: (level: 'info' | 'warn', msg: string) => void;
}): boolean {
  const { route, applyRoute, showToast } = params;
  const [snapping, setSnapping] = useState(false);
  const lastRequestedKeyRef = useRef<string | null>(null);
  const warnedRef = useRef(false);

  const key = route
    ? JSON.stringify([route.waypoints, route.segmentSnap, route.needsOnlineSnap])
    : '';

  useEffect(() => {
    if (!route || !route.needsOnlineSnap) {
      return;
    }
    if (lastRequestedKeyRef.current === key) {
      return;
    }

    let cancelled = false;
    const expectedWaypoints = route.waypoints;
    const expectedSegmentSnap = route.segmentSnap;

    const timer = window.setTimeout(() => {
      lastRequestedKeyRef.current = key;
      setSnapping(true);
      void api
        .route_auto_snap({ expectedWaypoints, expectedSegmentSnap })
        .then((r) => {
          if (cancelled) return;
          applyRoute(r);
          if (r.needsOnlineSnap && !warnedRef.current) {
            warnedRef.current = true;
            showToast(
              'info',
              '在线贴路失败，部分路段按直线处理（大陆直连较慢，可开启代理软件优化，或填写高德 Key）'
            );
          }
        })
        .catch(() => {
          // 静默失败
        })
        .finally(() => {
          if (!cancelled) {
            setSnapping(false);
          }
        });
    }, 700);

    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [key, route, applyRoute, showToast]);

  return snapping;
}
