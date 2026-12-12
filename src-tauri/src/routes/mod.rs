//! Route modeling, 6-point stadium ellipse model, Track projection, and dual-layer RouteDocument.
//!
//! # 双层非破坏式路线契约
//! - **控制层 (`waypoints` + `segment_snap`)**：始终保留用户手绘控制点与每段独立吸附开关，支持随时撤销/重做与局部重算。
//! - **执行层 (`snapped_points` / `Track` / `PreparedRoute`)**：根据 `snap_road` 与 `anti_straight` 生成高密执行轨迹，
//!   并通过 `ActiveRoute::route_sig()` 生成 16 位 SHA-256 签名，供 `MotionEngine` 匹配断点续跑或触发平滑归队。

mod active;
mod document;
mod polyline;
mod stadium;
#[cfg(test)]
mod tests;
mod track_io;

pub use active::{ActiveRoute, PreparedRoute};
pub use document::{RouteDocument, RouteInspectResult, RouteLayersPreview};
pub use polyline::{build_polyline_route, Track};
pub use stadium::{make_plan, normalize_stadium_anchors, route_offset, StadiumBand, StadiumPlan};

use serde::{Deserialize, Serialize};

/// Route geometry mode: freeform `Polyline` or 6-point `Stadium` oval.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RouteMode {
    #[default]
    Polyline,
    Stadium,
}

impl RouteMode {
    /// Parse a route mode string (`"polyline"` or `"stadium"`).
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "polyline" | "road" | "path" | "line" => Ok(Self::Polyline),
            "stadium" | "oval" => Ok(Self::Stadium),
            other => Err(format!("不支持的轨迹模式：{other}（可选 stadium / polyline）")),
        }
    }

    /// Return the canonical lowercase string identifier.
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Polyline => "polyline",
            Self::Stadium => "stadium",
        }
    }
}

/// Loop traversal behavior for polyline routes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LoopType {
    #[default]
    Closed,
    BackAndForth,
}

impl LoopType {
    /// Parse a loop type string (`"closed"` or `"back_and_forth"`).
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "closed" | "loop" | "ring" => Ok(Self::Closed),
            "back_and_forth" | "back-and-forth" | "shuttle" | "pingpong" | "open" => {
                Ok(Self::BackAndForth)
            }
            other => Err(format!(
                "不支持的循环方式：{other}（可选 closed / back_and_forth）"
            )),
        }
    }

    /// Return the canonical snake_case string identifier.
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Closed => "closed",
            Self::BackAndForth => "back_and_forth",
        }
    }
}

/// Orthogonal projection result of a GPS point onto a route.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ProjectionResult {
    pub dist_m: f64,
    pub err_m: f64,
    pub bearing_deg: f64,
}
