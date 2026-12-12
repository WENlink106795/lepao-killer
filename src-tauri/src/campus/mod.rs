//! Campus profile loading, saving, validation, and neutral Beijing default profile.
//!
//! # 侧载坐标边界契约
//! - 导入 `.campus.json` 时支持 `wgs84` / `gcj02` / `bd09`，解析阶段统一校验经纬度顺序（拦截 `[lon, lat]` 反填）
//!   并归一化为 `WGS-84` 主坐标 + `GCJ-02` 镜像字段；导出时强制剥离本机绝对路径 `source_path`。

#[cfg(test)]
mod tests;

use crate::geo::{convert_coord, wgs84_to_gcj02, CoordSystem, LatLon};
use crate::routes::normalize_stadium_anchors;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::fs;
use std::path::Path;

/// Required Android version for the target emulator environment.
pub const REQUIRED_ANDROID_VERSION: &str = "12";
/// Default fallback starting latitude (WGS-84, Beijing).
pub const DEFAULT_START_LAT: f64 = 39.904200;
/// Default fallback starting longitude (WGS-84, Beijing).
pub const DEFAULT_START_LON: f64 = 116.407400;

/// A named campus point of interest with both WGS-84 and GCJ-02 coordinates.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Landmark {
    pub id: String,
    pub name: String,
    pub category: String,
    pub lat: f64,
    pub lon: f64,
    pub gcj_lat: f64,
    pub gcj_lon: f64,
    pub note: String,
}

/// Normalized campus configuration profile stored in WGS-84 with GCJ-02 mirrors.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CampusProfile {
    pub schema_version: u32,
    pub campus_id: String,
    pub campus_name: String,
    pub short_name: String,
    pub address: String,
    pub postcode: String,
    pub coord_system: CoordSystem,
    pub default_start: [f64; 2],
    pub default_start_gcj02: [f64; 2],
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stadium_anchors_wgs84: Vec<[f64; 2]>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stadium_anchors_gcj02: Vec<[f64; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bbox: Option<[f64; 4]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roads_file: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub landmarks: Vec<Landmark>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_path: Option<String>,
}

impl CampusProfile {
    /// Return the default starting latitude in WGS-84.
    #[inline]
    pub fn default_start_lat(&self) -> f64 {
        self.default_start[0]
    }

    /// Return the default starting longitude in WGS-84.
    #[inline]
    pub fn default_start_lon(&self) -> f64 {
        self.default_start[1]
    }

    /// Return the default starting coordinate as a `LatLon`.
    #[inline]
    pub fn default_start_latlon(&self) -> LatLon {
        LatLon::new(self.default_start[0], self.default_start[1])
    }

    /// Return the stadium anchors as `LatLon` points in WGS-84.
    pub fn stadium_anchors_latlon(&self) -> Vec<LatLon> {
        self.stadium_anchors_wgs84
            .iter()
            .map(|p| LatLon::new(p[0], p[1]))
            .collect()
    }
}

#[inline]
fn round6(v: f64) -> f64 {
    (v * 1e6).round() / 1e6
}

fn to_wgs84_checked(lat: f64, lon: f64, coord: CoordSystem) -> Result<(f64, f64), String> {
    if !lat.is_finite() || !lon.is_finite() {
        return Err("校区坐标包含非法数值".to_string());
    }
    if lat > 60.0 && (-60.0..=60.0).contains(&lon) {
        return Err(format!(
            "检测到经纬度顺序可能填反 ({lat}, {lon})：应为 [纬度, 经度]"
        ));
    }
    if !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lon) {
        return Err(format!("校区坐标超出有效范围: ({lat}, {lon})"));
    }
    Ok(convert_coord(lat, lon, coord, CoordSystem::Wgs84))
}

/// Return the neutral built-in Beijing default profile (no school-specific or tourist preset data).
pub fn builtin_beijing_default_profile() -> CampusProfile {
    let (glat, glon) = wgs84_to_gcj02(DEFAULT_START_LAT, DEFAULT_START_LON);
    CampusProfile {
        schema_version: 1,
        campus_id: "beijing-default".to_string(),
        campus_name: "默认区域（北京）".to_string(),
        short_name: "默认区域（北京）".to_string(),
        address: "北京市".to_string(),
        postcode: "100000".to_string(),
        coord_system: CoordSystem::Wgs84,
        default_start: [DEFAULT_START_LAT, DEFAULT_START_LON],
        default_start_gcj02: [round6(glat), round6(glon)],
        stadium_anchors_wgs84: Vec::new(),
        stadium_anchors_gcj02: Vec::new(),
        bbox: Some([39.8942, 116.3974, 39.9142, 116.4174]),
        roads_file: None,
        landmarks: Vec::new(),
        source_path: None,
    }
}

fn first_nonempty_str<'a>(obj: &'a Map<String, Value>, keys: &[&str]) -> Option<&'a str> {
    keys.iter()
        .find_map(|k| obj.get(*k).and_then(|v| v.as_str()))
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn extract_default_start(obj: &Map<String, Value>) -> Result<(f64, f64), String> {
    let arr_val = obj.get("default_start").or_else(|| obj.get("start"));
    if let Some(arr) = arr_val.and_then(|v| v.as_array()) {
        if arr.len() < 2 {
            return Err("校区侧载文件 default_start 至少需要 2 个数值".to_string());
        }
        let lat = arr[0].as_f64().ok_or("default_start 纬度无效")?;
        let lon = arr[1].as_f64().ok_or("default_start 经度无效")?;
        return Ok((lat, lon));
    }
    let lat = obj.get("default_start_lat").and_then(|v| v.as_f64());
    let lon = obj.get("default_start_lon").and_then(|v| v.as_f64());
    match (lat, lon) {
        (Some(la), Some(lo)) => Ok((la, lo)),
        _ => Err("校区侧载文件缺少 default_start [lat, lon]".to_string()),
    }
}

fn parse_anchor_pair(item: &Value, anchor_sys: CoordSystem) -> Result<LatLon, String> {
    let pair = item
        .as_array()
        .ok_or_else(|| "stadium_anchors 元素必须是 [lat, lon]".to_string())?;
    if pair.len() < 2 {
        return Err("stadium_anchors 点位缺少经纬度".to_string());
    }
    let alat = pair[0].as_f64().ok_or("操场锚点纬度无效")?;
    let alon = pair[1].as_f64().ok_or("操场锚点经度无效")?;
    let (wlat, wlon) = to_wgs84_checked(alat, alon, anchor_sys)?;
    Ok(LatLon::new(wlat, wlon))
}

fn extract_stadium_anchors(
    obj: &Map<String, Value>,
    coord_sys: CoordSystem,
) -> Result<(Vec<[f64; 2]>, Vec<[f64; 2]>), String> {
    let (raw_opt, anchor_sys) = if let Some(v) = obj.get("stadium_anchors_wgs84") {
        (Some(v), CoordSystem::Wgs84)
    } else if let Some(v) = obj.get("stadium_anchors").or_else(|| obj.get("anchors")) {
        (Some(v), coord_sys)
    } else {
        (None, coord_sys)
    };
    let Some(raw_val) = raw_opt.filter(|v| !v.is_null()) else {
        return Ok((Vec::new(), Vec::new()));
    };
    let arr = raw_val
        .as_array()
        .ok_or_else(|| "stadium_anchors 必须是数组".to_string())?;
    if arr.is_empty() {
        return Ok((Vec::new(), Vec::new()));
    }
    if arr.len() != 6 {
        return Err("stadium_anchors 必须包含恰好 6 个 [纬度, 经度] 坐标点".to_string());
    }
    let mut conv = Vec::with_capacity(6);
    for item in arr {
        conv.push(parse_anchor_pair(item, anchor_sys)?);
    }
    let norm = normalize_stadium_anchors(&conv)?;
    let mut wgs84 = Vec::with_capacity(norm.len());
    let mut gcj02 = Vec::with_capacity(norm.len());
    for pt in norm {
        let (rlat, rlon) = (round6(pt.lat), round6(pt.lon));
        let (glat, glon) = wgs84_to_gcj02(rlat, rlon);
        wgs84.push([rlat, rlon]);
        gcj02.push([round6(glat), round6(glon)]);
    }
    Ok((wgs84, gcj02))
}

fn extract_bbox(obj: &Map<String, Value>) -> Option<[f64; 4]> {
    let arr = obj.get("bbox")?.as_array()?;
    if arr.len() != 4 {
        return None;
    }
    let vals = [
        arr[0].as_f64()?,
        arr[1].as_f64()?,
        arr[2].as_f64()?,
        arr[3].as_f64()?,
    ];
    vals.iter().all(|v| v.is_finite()).then_some(vals)
}

fn extract_roads_file(obj: &Map<String, Value>, source_path: Option<&Path>) -> Option<String> {
    let raw_rp = first_nonempty_str(obj, &["roads_file"])?;
    let rp = Path::new(raw_rp);
    if rp.is_absolute() {
        return Some(rp.to_string_lossy().to_string());
    }
    if let Some(sp) = source_path.and_then(|p| p.parent()) {
        let cand = sp.join(rp);
        if cand.exists() {
            let resolved = fs::canonicalize(&cand).unwrap_or(cand);
            return Some(resolved.to_string_lossy().to_string());
        }
    }
    Some(raw_rp.to_string())
}

fn parse_landmark_item(
    idx: usize,
    item: &Value,
    default_coord: &str,
) -> Result<Option<Landmark>, String> {
    let Some(lm_obj) = item.as_object() else {
        return Ok(None);
    };
    let (Some(lat_v), Some(lon_v)) = (
        lm_obj.get("lat").and_then(|v| v.as_f64()),
        lm_obj.get("lon").and_then(|v| v.as_f64()),
    ) else {
        return Ok(None);
    };
    let lm_sys_str = lm_obj
        .get("coord_system")
        .and_then(|v| v.as_str())
        .unwrap_or(default_coord);
    let lm_sys = CoordSystem::parse(lm_sys_str)?;
    let (wlat, wlon) = to_wgs84_checked(lat_v, lon_v, lm_sys)?;
    let (glat, glon) = wgs84_to_gcj02(wlat, wlon);

    let id = lm_obj
        .get("id")
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .unwrap_or_else(|| format!("lm_{}", idx + 1));
    let name = lm_obj
        .get("name")
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .unwrap_or_else(|| format!("地标 {}", idx + 1));
    let category = lm_obj
        .get("category")
        .and_then(|v| v.as_str())
        .unwrap_or("landmark")
        .to_string();
    let note = lm_obj
        .get("note")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    Ok(Some(Landmark {
        id,
        name,
        category,
        lat: round6(wlat),
        lon: round6(wlon),
        gcj_lat: round6(glat),
        gcj_lon: round6(glon),
        note,
    }))
}

fn extract_landmarks(
    obj: &Map<String, Value>,
    default_coord: &str,
) -> Result<Vec<Landmark>, String> {
    let Some(lm_arr) = obj.get("landmarks").and_then(|v| v.as_array()) else {
        return Ok(Vec::new());
    };
    let mut landmarks = Vec::new();
    for (idx, item) in lm_arr.iter().enumerate() {
        if let Some(lm) = parse_landmark_item(idx, item, default_coord)? {
            landmarks.push(lm);
        }
    }
    Ok(landmarks)
}

/// Parse a `.campus.json` string, automatically converting `wgs84` / `gcj02` / `bd09` coordinates to WGS-84 + GCJ-02.
pub fn parse_campus_json_str(raw: &str, source_path: Option<&Path>) -> Result<CampusProfile, String> {
    let val: Value = serde_json::from_str(raw.trim_start_matches('\u{feff}'))
        .map_err(|e| format!("解析校区侧载 JSON 失败: {e}"))?;
    let obj = val
        .as_object()
        .ok_or_else(|| "校区侧载文件顶层必须是 JSON 对象".to_string())?;

    let campus_name = first_nonempty_str(obj, &["campus_name", "name"])
        .ok_or_else(|| "校区侧载文件缺少 campus_name".to_string())?
        .to_string();
    let short_name = first_nonempty_str(obj, &["short_name"])
        .unwrap_or(&campus_name)
        .to_string();
    let fallback_id = source_path
        .and_then(|p| p.file_stem())
        .and_then(|s| s.to_str())
        .unwrap_or("custom-campus");
    let campus_id = first_nonempty_str(obj, &["campus_id"])
        .unwrap_or(fallback_id)
        .to_string();
    let address = first_nonempty_str(obj, &["address", "campus_address"])
        .unwrap_or("")
        .to_string();
    let postcode = first_nonempty_str(obj, &["postcode", "campus_postcode"])
        .unwrap_or("")
        .to_string();

    let coord_str = first_nonempty_str(obj, &["coord_system"]).unwrap_or("wgs84");
    let coord_sys = CoordSystem::parse(coord_str)?;
    let (start_lat_raw, start_lon_raw) = extract_default_start(obj)?;
    let (start_wlat, start_wlon) = to_wgs84_checked(start_lat_raw, start_lon_raw, coord_sys)?;
    let (start_glat, start_glon) = wgs84_to_gcj02(start_wlat, start_wlon);

    let (stadium_anchors_wgs84, stadium_anchors_gcj02) = extract_stadium_anchors(obj, coord_sys)?;
    let bbox = extract_bbox(obj);
    let roads_file = extract_roads_file(obj, source_path);
    let landmarks = extract_landmarks(obj, coord_str)?;
    let schema_version = obj
        .get("schema_version")
        .and_then(|v| v.as_u64())
        .unwrap_or(1) as u32;

    Ok(CampusProfile {
        schema_version,
        campus_id,
        campus_name,
        short_name,
        address,
        postcode,
        coord_system: CoordSystem::Wgs84,
        default_start: [round6(start_wlat), round6(start_wlon)],
        default_start_gcj02: [round6(start_glat), round6(start_glon)],
        stadium_anchors_wgs84,
        stadium_anchors_gcj02,
        bbox,
        roads_file,
        landmarks,
        source_path: source_path.map(|p| p.to_string_lossy().to_string()),
    })
}

/// Load a `.campus.json` file from disk, supporting `wgs84` / `gcj02` / `bd09` auto-conversion.
pub fn load_campus_file(path: &Path) -> Result<CampusProfile, String> {
    let raw = fs::read_to_string(path)
        .map_err(|e| format!("读取校区侧载文件失败 {}: {e}", path.display()))?;
    let abs = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    parse_campus_json_str(&raw, Some(&abs))
}

/// Export a `CampusProfile` to a `.campus.json` file on disk (WGS-84 normalized with GCJ-02 mirrors).
pub fn export_campus_file(profile: &CampusProfile, path: &Path) -> Result<(), String> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent).map_err(|e| format!("创建目录失败: {e}"))?;
    }
    let mut out = profile.clone();
    out.coord_system = CoordSystem::Wgs84;
    out.source_path = None;
    let payload = serde_json::to_string_pretty(&out)
        .map_err(|e| format!("序列化校区配置失败: {e}"))?
        + "\n";
    let tmp = path.with_extension(format!("campus.tmp.{}", std::process::id()));
    fs::write(&tmp, payload.as_bytes()).map_err(|e| format!("写入校区文件失败: {e}"))?;
    if let Err(e) = fs::rename(&tmp, path) {
        let _ignored = fs::remove_file(&tmp);
        return Err(format!("保存校区文件失败: {e}"));
    }
    Ok(())
}
