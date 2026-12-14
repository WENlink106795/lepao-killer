//! `track.json` v1/v2/array serialization and deserialization for `RouteDocument`.

use super::document::RouteDocument;
use super::polyline::build_polyline_route;
use super::stadium::normalize_stadium_anchors;
use super::{LoopType, RouteMode};
use crate::geo::{convert_coord, haversine_m, CoordSystem, LatLon};
use serde_json::{Map, Value};
use std::fs;
use std::path::Path;

impl RouteDocument {
    /// Save route document as backward-compatible Python `track.json` (editor v2).
    pub fn save_track_json(
        &mut self,
        path: &Path,
        coord_system: CoordSystem,
        fixed_start: bool,
        name: Option<&str>,
    ) -> Result<(), String> {
        if self.waypoints.len() < 2 {
            return Err("至少需要 2 个点才能保存路线".to_string());
        }
        self.sync_segment_snap();

        let (final_pts_wgs, top_loop, top_snap, top_anti) =
            if self.mode == RouteMode::Stadium && self.waypoints.len() == 6 {
                let norm = normalize_stadium_anchors(&self.waypoints)?;
                (norm, self.loop_type, self.snap_road, self.anti_straight)
            } else {
                let (base_pts, _, _, _) = self.compute_snapped_layer(false);
                if self.anti_straight {
                    let route = build_polyline_route(
                        &base_pts,
                        self.loop_type,
                        2.5,
                        false,
                        true,
                        self.sway_amp_m,
                        false,
                    )?;
                    (route.path, LoopType::Closed, false, false)
                } else {
                    (base_pts, self.loop_type, false, false)
                }
            };

        let conv_pts = |pts: &[LatLon]| -> Vec<[f64; 2]> {
            pts.iter()
                .map(|p| {
                    let (clat, clon) = convert_coord(p.lat, p.lon, CoordSystem::Wgs84, coord_system);
                    let r = LatLon::new(clat, clon).rounded(6);
                    [r.lat, r.lon]
                })
                .collect()
        };

        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("route");
        let route_name = name.unwrap_or(stem);

        let payload = serde_json::json!({
            "mode": self.mode.as_str(),
            "loop": top_loop.as_str(),
            "coord_system": coord_system.as_str(),
            "fixed_start": fixed_start,
            "offset_north_m": 0,
            "offset_east_m": 0,
            "snap_road": top_snap,
            "anti_straight": top_anti,
            "sway_amp_m": (self.sway_amp_m * 1000.0).round() / 1000.0,
            "points": conv_pts(&final_pts_wgs),
            "editor": {
                "version": 2,
                "name": route_name,
                "mode": self.mode.as_str(),
                "loop": self.loop_type.as_str(),
                "coord_system": coord_system.as_str(),
                "waypoints": conv_pts(&self.waypoints),
                "segment_snap": self.segment_snap,
                "snap_road": self.snap_road,
                "anti_straight": self.anti_straight,
                "sway_amp_m": (self.sway_amp_m * 1000.0).round() / 1000.0,
                "snap_source": self.snap_source,
            }
        });

        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            fs::create_dir_all(parent).map_err(|e| format!("创建目录失败: {e}"))?;
        }
        let text = serde_json::to_string_pretty(&payload)
            .map_err(|e| format!("序列化路线失败: {e}"))?
            + "\n";
        let tmp = path.with_extension(format!("json.tmp.{}", std::process::id()));
        fs::write(&tmp, text.as_bytes()).map_err(|e| format!("写入临时路线文件失败: {e}"))?;
        if let Err(e) = fs::rename(&tmp, path) {
            let _ignored = fs::remove_file(&tmp);
            return Err(format!("替换路线文件失败: {e}"));
        }
        self.source_path = Some(path.to_string_lossy().to_string());
        Ok(())
    }

    /// Load a `track.json` file (supports Python v1, v2 editor, and plain coordinate array formats).
    pub fn load_track_json(path: &Path) -> Result<Self, String> {
        let raw = fs::read_to_string(path)
            .map_err(|e| format!("读取轨迹文件失败 {}: {e}", path.display()))?;
        let val: Value = serde_json::from_str(raw.trim_start_matches('\u{feff}'))
            .map_err(|e| format!("解析轨迹 JSON 失败: {e}"))?;

        let mut doc = if let Some(obj) = val.as_object() {
            if let Some(v2) = parse_track_v2_editor(obj)? {
                v2
            } else {
                parse_track_v1_object(obj)?
            }
        } else if let Some(arr) = val.as_array() {
            parse_track_plain_array(arr)?
        } else {
            return Err("不支持的轨迹文件格式".to_string());
        };
        doc.source_path = Some(path.to_string_lossy().to_string());
        Ok(doc)
    }
}

fn parse_track_v2_editor(obj: &Map<String, Value>) -> Result<Option<RouteDocument>, String> {
    let Some(editor) = obj.get("editor").and_then(|v| v.as_object()) else {
        return Ok(None);
    };
    if editor.get("version").and_then(|v| v.as_i64()) != Some(2) {
        return Ok(None);
    }
    let Some(raw_wps) = editor.get("waypoints").and_then(|v| v.as_array()) else {
        return Ok(None);
    };

    let coord_str = editor
        .get("coord_system")
        .or_else(|| obj.get("coord_system"))
        .and_then(|v| v.as_str())
        .unwrap_or("gcj02");
    let coord = CoordSystem::parse(coord_str)?;
    let waypoints = parse_coord_array(raw_wps, coord)?;

    let mode_str = editor
        .get("mode")
        .or_else(|| obj.get("mode"))
        .and_then(|v| v.as_str())
        .unwrap_or("polyline");
    let mode = RouteMode::parse(mode_str).unwrap_or(RouteMode::Polyline);
    let loop_str = editor
        .get("loop")
        .or_else(|| obj.get("loop"))
        .and_then(|v| v.as_str())
        .unwrap_or("closed");
    let loop_type = LoopType::parse(loop_str).unwrap_or(LoopType::Closed);
    let snap_road = editor.get("snap_road").and_then(|v| v.as_bool()).unwrap_or(false);
    let anti_straight = editor.get("anti_straight").and_then(|v| v.as_bool()).unwrap_or(false);
    let sway_amp_m = editor
        .get("sway_amp_m")
        .or_else(|| obj.get("sway_amp_m"))
        .and_then(|v| v.as_f64())
        .unwrap_or(1.6)
        .max(0.0);
    let seg_snap: Vec<bool> = editor
        .get("segment_snap")
        .and_then(|v| v.as_array())
        .map(|arr| arr.iter().filter_map(|x| x.as_bool()).collect())
        .unwrap_or_default();

    let snapped_points = parse_v2_snapped_points(obj, coord_str, snap_road, anti_straight)?;
    let snap_source = editor
        .get("snap_source")
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .unwrap_or_else(|| {
            if snapped_points.is_some() { "saved" } else { "none" }.to_string()
        });

    let mut doc = RouteDocument::new(waypoints, mode, loop_type, snap_road, anti_straight);
    doc.sway_amp_m = sway_amp_m;
    if !seg_snap.is_empty() {
        doc.segment_snap = seg_snap;
        doc.sync_segment_snap();
    }
    doc.snapped_points = snapped_points;
    doc.snap_source = snap_source;
    Ok(Some(doc))
}

fn parse_v2_snapped_points(
    obj: &Map<String, Value>,
    default_coord: &str,
    snap_road: bool,
    anti_straight: bool,
) -> Result<Option<Vec<LatLon>>, String> {
    if !snap_road || anti_straight {
        return Ok(None);
    }
    let Some(top_pts) = obj.get("points").and_then(|v| v.as_array()) else {
        return Ok(None);
    };
    if top_pts.len() < 2 {
        return Ok(None);
    }
    let top_coord_str = obj
        .get("coord_system")
        .and_then(|v| v.as_str())
        .unwrap_or(default_coord);
    let top_coord = CoordSystem::parse(top_coord_str)?;
    Ok(parse_coord_array(top_pts, top_coord).ok())
}

fn parse_track_v1_object(obj: &Map<String, Value>) -> Result<RouteDocument, String> {
    let raw_pts = obj
        .get("points")
        .or_else(|| obj.get("anchors"))
        .and_then(|v| v.as_array())
        .ok_or_else(|| "轨迹文件格式错误：缺少 points".to_string())?;
    let coord_str = obj
        .get("coord_system")
        .or_else(|| obj.get("track_coord"))
        .and_then(|v| v.as_str())
        .unwrap_or("gcj02");
    let coord = CoordSystem::parse(coord_str)?;
    let mut wgs = parse_coord_array(raw_pts, coord)?;
    if wgs.len() < 2 {
        return Err("轨迹文件格式错误：至少需要 2 个点".to_string());
    }
    let default_mode = if wgs.len() == 6 { "stadium" } else { "polyline" };
    let mode_str = obj
        .get("mode")
        .or_else(|| obj.get("track_mode"))
        .and_then(|v| v.as_str())
        .unwrap_or(default_mode);
    let mode = RouteMode::parse(mode_str)?;
    if mode == RouteMode::Stadium {
        wgs = normalize_stadium_anchors(&wgs)?;
    }
    let default_loop = if wgs.len() == 2 { "back_and_forth" } else { "closed" };
    let loop_str = obj
        .get("loop")
        .or_else(|| obj.get("track_loop"))
        .and_then(|v| v.as_str())
        .unwrap_or(default_loop);
    let loop_type = LoopType::parse(loop_str)?;
    let snap_road = obj.get("snap_road").and_then(|v| v.as_bool()).unwrap_or(false);
    let anti_straight = obj.get("anti_straight").and_then(|v| v.as_bool()).unwrap_or(false);
    let sway_amp_m = obj.get("sway_amp_m").and_then(|v| v.as_f64()).unwrap_or(1.6).max(0.0);

    let mut doc = RouteDocument::new(wgs, mode, loop_type, snap_road, anti_straight);
    doc.sway_amp_m = sway_amp_m;
    Ok(doc)
}

fn parse_track_plain_array(arr: &[Value]) -> Result<RouteDocument, String> {
    let mut wgs = parse_coord_array(arr, CoordSystem::Gcj02)?;
    if wgs.len() < 2 {
        return Err("轨迹文件格式错误：至少需要 2 个点".to_string());
    }
    let mode = if wgs.len() == 6 {
        wgs = normalize_stadium_anchors(&wgs)?;
        RouteMode::Stadium
    } else {
        RouteMode::Polyline
    };
    let loop_type = if wgs.len() == 2 {
        LoopType::BackAndForth
    } else {
        LoopType::Closed
    };
    Ok(RouteDocument::new(wgs, mode, loop_type, false, false))
}

fn parse_coord_array(arr: &[Value], coord: CoordSystem) -> Result<Vec<LatLon>, String> {
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let pair = item
            .as_array()
            .ok_or_else(|| "坐标点必须是 [lat, lon] 数组".to_string())?;
        if pair.len() < 2 {
            return Err("坐标点至少需要 2 个数值".to_string());
        }
        let lat = pair[0].as_f64().ok_or_else(|| "纬度必须是数值".to_string())?;
        let lon = pair[1].as_f64().ok_or_else(|| "经度必须是数值".to_string())?;
        if !lat.is_finite() || !lon.is_finite() {
            return Err("路径坐标包含非法数值".to_string());
        }
        if lat > 60.0 && (-60.0..=60.0).contains(&lon) {
            return Err(format!(
                "检测到经纬度顺序可能填反 ({lat}, {lon})：应为 [纬度, 经度]"
            ));
        }
        if !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lon) {
            return Err(format!("路径坐标超出有效经纬度范围: ({lat}, {lon})"));
        }
        let (wlat, wlon) = convert_coord(lat, lon, coord, CoordSystem::Wgs84);
        out.push(LatLon::new(wlat, wlon));
    }
    Ok(out)
}

pub(crate) fn polyline_lap_length_m(pts: &[LatLon], loop_type: LoopType) -> f64 {
    if pts.len() < 2 {
        return 0.0;
    }
    let mut total: f64 = pts
        .windows(2)
        .map(|w| haversine_m(w[0].lat, w[0].lon, w[1].lat, w[1].lon))
        .sum();
    if loop_type == LoopType::BackAndForth || pts.len() == 2 {
        return total * 2.0;
    }
    if pts.len() >= 3 {
        let last = pts.last().unwrap();
        total += haversine_m(last.lat, last.lon, pts[0].lat, pts[0].lon);
    }
    total
}

pub(crate) fn format_eta_text(est_seconds: f64) -> String {
    if !est_seconds.is_finite() || est_seconds < 0.0 {
        return "--".to_string();
    }
    let total_s = est_seconds.round() as u32;
    let mins = total_s / 60;
    let secs = total_s % 60;
    if mins >= 60 {
        format!("{}:{:02}:{:02}", mins / 60, mins % 60, secs)
    } else {
        format!("{mins}:{secs:02}")
    }
}
