//! Local JSON persistence for UI prefs, run checkpoints, favorite spots, route presets, and 3-tier place search.
//!
//! # 原子落盘与三级搜地名契约
//! - **防崩溃原子写**：`UiPrefs`、`RunProgressStore`、`PresetStore` 均先写入带 PID 与递增序号的 `.tmp` 临时文件，
//!   再通过 `fs::rename` 原子替换目标文件，防止运行中强退或断电导致配置/断点损坏。
//! - **三级搜地名与代理探测**：直解析经纬度/本地地标/收藏/离线省市区索引（0ms）-> 高德 POI（直连优先）
//!   -> ArcGIS / OSM Nominatim（自动读取环境变量及 Windows 注册表 `Internet Settings` 系统代理）。

mod places;
mod presets;
mod progress;
mod regions;
#[cfg(test)]
mod tests;

pub use places::{search_place, search_place_with_context, PlaceResult};
pub use presets::{FavoritePlace, PresetStore, RoutePresetInfo};
pub use progress::{default_config_dir, RunCheckpoint, RunProgressStore, UiPrefs};
pub(crate) use regions::detect_system_proxy_url;
