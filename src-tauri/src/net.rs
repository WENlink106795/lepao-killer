//! 统一 HTTP 客户端工厂：显式区分「直连」与「系统代理」，并提供测试用的强制直连开关。
//!
//! # 为什么需要它
//! `reqwest` 在本项目里关闭了 default-features，默认客户端只认环境变量 `HTTP(S)_PROXY`，
//! 不读 Windows 注册表里的系统代理（v2rayN / Clash 设置的就是注册表）。
//! 所以所有访问境外服务（OSM / Overpass / Photon）的请求，都必须通过这里显式挂上系统代理。
//! 访问国内服务（高德）则优先直连，避免被代理绕到海外反而变慢。

use std::time::Duration;

/// 访问顺序策略。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetRoute {
    /// 国内服务：先直连，失败再走代理（如有）。
    DirectFirst,
    /// 境外服务：有代理先走代理，再试直连。
    ProxyFirst,
}

/// 环境变量 `LEPAO_FORCE_DIRECT=1` 时忽略一切系统代理，用于在不改宿主机代理的前提下测试大陆直连。
pub fn force_direct() -> bool {
    matches!(std::env::var("LEPAO_FORCE_DIRECT").as_deref(), Ok("1"))
}

/// 当前生效的系统代理 URL（强制直连时返回 None）。
pub fn system_proxy() -> Option<String> {
    if force_direct() {
        return None;
    }
    crate::storage::detect_system_proxy_url()
}

/// 构建单个客户端；`proxy=None` 表示显式直连（`.no_proxy()`）。
pub fn build_client(proxy: Option<&str>, connect_s: u64, total_s: u64) -> Option<reqwest::Client> {
    let mut b = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(connect_s))
        .timeout(Duration::from_secs(total_s))
        .user_agent("LepaoKiller/1.3 (campus-route-planner)");
    b = match proxy {
        Some(url) => b.proxy(reqwest::Proxy::all(url).ok()?),
        None => b.no_proxy(),
    };
    b.build().ok()
}

/// 按策略返回有序客户端列表，元素为 `(client, via_proxy)`。
pub fn clients(route: NetRoute, connect_s: u64, total_s: u64) -> Vec<(reqwest::Client, bool)> {
    let proxy = system_proxy();
    let direct = build_client(None, connect_s, total_s).map(|c| (c, false));
    let proxied = proxy
        .as_deref()
        .and_then(|p| build_client(Some(p), connect_s, total_s))
        .map(|c| (c, true));
    let ordered = match route {
        NetRoute::DirectFirst => [direct, proxied],
        NetRoute::ProxyFirst => [proxied, direct],
    };
    ordered.into_iter().flatten().collect()
}

/// 在独立线程的 current-thread Tokio 运行时里执行异步 HTTP（与现有 run_http_future 等价）。
pub fn block_on<F, T>(fut: F) -> Result<T, String>
where
    F: std::future::Future<Output = Result<T, String>> + Send + 'static,
    T: Send + 'static,
{
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| format!("tokio runtime init failed: {e}"))?;
        rt.block_on(fut)
    })
    .join()
    .map_err(|_| "http worker thread panicked".to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    struct EnvRestore(&'static str, Option<String>);
    impl Drop for EnvRestore {
        fn drop(&mut self) {
            match &self.1 {
                Some(v) => std::env::set_var(self.0, v),
                None => std::env::remove_var(self.0),
            }
        }
    }

    #[test]
    fn force_direct_env_disables_system_proxy() {
        let _restore = EnvRestore("LEPAO_FORCE_DIRECT", std::env::var("LEPAO_FORCE_DIRECT").ok());
        std::env::set_var("LEPAO_FORCE_DIRECT", "1");

        assert!(force_direct());
        assert!(system_proxy().is_none());
        let list = clients(NetRoute::ProxyFirst, 3, 5);
        assert!(!list.is_empty());
        assert!(list.iter().all(|(_, via_proxy)| !via_proxy));
    }
}
