import { describe, expect, it } from 'vitest';
import { withProxyHint } from '../hooks/useWorkbenchActions';

describe('proxyHint', () => {
  it('withProxyHint 网络错误追加一次', () => {
    const once = withProxyHint('请求超时');
    expect(once).toContain('大陆直连较慢，可开启代理软件优化');
    expect(withProxyHint(once)).toBe(once);
  });

  it('withProxyHint 非网络错误不变', () => {
    expect(withProxyHint('起点坐标无效')).toBe('起点坐标无效');
  });
});
