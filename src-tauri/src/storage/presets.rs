//! Persistence for user favorite places (`favorites.json`) and saved route presets (`routes/*.json`).

use super::progress::{default_config_dir, now_unix_s, round6, write_json_atomic, TMP_SEQ};
use crate::geo::{convert_coord, wgs84_to_gcj02, CoordSystem, LatLon};
use crate::routes::RouteDocument;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Mutex;

/// A user-saved favorite spot with both WGS-84 and GCJ-02 coordinates.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FavoritePlace {
    pub id: String,
    pub name: String,
    pub lat: f64,
    pub lon: f64,
    pub gcj_lat: f64,
    pub gcj_lon: f64,
    #[serde(default)]
    pub address: String,
    #[serde(default)]
    pub note: String,
}

/// Summary metadata for a saved route preset file under `routes/`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoutePresetInfo {
    pub name: String,
    pub path: String,
    pub point_count: usize,
    pub distance_m: f64,
    pub mode: String,
    #[serde(default)]
    pub loop_type: String,
    #[serde(default)]
    pub updated_at: String,
}

/// Manages favorite spots (`favorites.json`) and saved route presets (`routes/*.json`).
pub struct PresetStore {
    base_dir: PathBuf,
    favorites_path: PathBuf,
    routes_dir: PathBuf,
    lock: Mutex<()>,
}

impl Default for PresetStore {
    fn default() -> Self {
        Self::new(None)
    }
}

fn validate_and_convert_coord(
    lat: f64,
    lon: f64,
    coord_system: CoordSystem,
    err_label: &str,
) -> Result<(f64, f64, f64, f64), String> {
    if !lat.is_finite() || !lon.is_finite() {
        return Err(format!("{err_label}坐标包含非法数值"));
    }
    if lat > 60.0 && (-60.0..=60.0).contains(&lon) {
        return Err("经纬度顺序可能填反（请先填纬度，后填经度）".to_string());
    }
    if !LatLon::new(lat, lon).is_valid() {
        return Err(format!("{err_label}坐标超出有效范围"));
    }
    let (wlat, wlon) = convert_coord(lat, lon, coord_system, CoordSystem::Wgs84);
    let (glat, glon) = wgs84_to_gcj02(wlat, wlon);
    Ok((wlat, wlon, glat, glon))
}

fn parse_favorite_obj(obj: &Map<String, Value>) -> Option<FavoritePlace> {
    let lat = obj.get("lat")?.as_f64()?;
    let lon = obj.get("lon")?.as_f64()?;
    if !LatLon::new(lat, lon).is_valid() {
        return None;
    }
    let (glat_def, glon_def) = wgs84_to_gcj02(lat, lon);
    let gcj_lat = obj
        .get("gcjLat")
        .or_else(|| obj.get("gcj_lat"))
        .and_then(|v| v.as_f64())
        .filter(|v| v.is_finite())
        .unwrap_or(glat_def);
    let gcj_lon = obj
        .get("gcjLon")
        .or_else(|| obj.get("gcj_lon"))
        .and_then(|v| v.as_f64())
        .filter(|v| v.is_finite())
        .unwrap_or(glon_def);
    Some(FavoritePlace {
        id: obj.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string(),
        name: obj.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string(),
        lat: round6(lat),
        lon: round6(lon),
        gcj_lat: round6(gcj_lat),
        gcj_lon: round6(gcj_lon),
        address: obj.get("address").and_then(|v| v.as_str()).unwrap_or("").to_string(),
        note: obj.get("note").and_then(|v| v.as_str()).unwrap_or("").to_string(),
    })
}

fn read_route_preset_info(p: &Path) -> Option<RoutePresetInfo> {
    let raw = fs::read_to_string(p).ok()?;
    let doc = RouteDocument::load_track_json(p).ok()?;
    let val = serde_json::from_str::<Value>(raw.trim_start_matches('\u{feff}')).ok();
    let stem = p
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("route")
        .to_string();
    let display_name = val
        .as_ref()
        .and_then(|v| v.get("editor"))
        .and_then(|e| e.get("name"))
        .and_then(|s| s.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or(stem);

    let layers = doc.preview_layers(false);
    let distance_m = (layers.resolved_length_m * 10.0).round() / 10.0;
    let updated_at = fs::metadata(p)
        .and_then(|m| m.modified())
        .ok()
        .map(|t| {
            let dt: chrono::DateTime<chrono::Local> = t.into();
            dt.format("%Y-%m-%d %H:%M").to_string()
        })
        .unwrap_or_default();

    Some(RoutePresetInfo {
        name: display_name,
        path: p.to_string_lossy().to_string(),
        point_count: doc.waypoints.len(),
        distance_m,
        mode: doc.mode.as_str().to_string(),
        loop_type: doc.loop_type.as_str().to_string(),
        updated_at,
    })
}

impl PresetStore {
    /// Create a `PresetStore` rooted at `base_dir` (or the default config directory).
    pub fn new(base_dir: Option<PathBuf>) -> Self {
        let base = base_dir.unwrap_or_else(default_config_dir);
        let favorites_path = base.join("favorites.json");
        let routes_dir = base.join("routes");
        Self {
            base_dir: base,
            favorites_path,
            routes_dir,
            lock: Mutex::new(()),
        }
    }

    /// Return the base configuration directory.
    pub fn base_dir(&self) -> &Path {
        &self.base_dir
    }

    /// Return the directory where saved route presets are stored.
    pub fn routes_dir(&self) -> &Path {
        &self.routes_dir
    }

    /// List all saved favorite places.
    pub fn list_favorites(&self) -> Vec<FavoritePlace> {
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        self.read_favorites_unlocked()
    }

    fn read_favorites_unlocked(&self) -> Vec<FavoritePlace> {
        if !self.favorites_path.is_file() {
            return Vec::new();
        }
        let Ok(raw) = fs::read_to_string(&self.favorites_path) else {
            return Vec::new();
        };
        let Ok(arr) = serde_json::from_str::<Vec<Value>>(raw.trim_start_matches('\u{feff}'))
        else {
            return Vec::new();
        };
        arr.iter()
            .filter_map(|item| item.as_object().and_then(parse_favorite_obj))
            .collect()
    }

    /// Add or update (by name) a favorite place, normalizing coordinates to WGS-84 + GCJ-02.
    pub fn add_favorite(
        &self,
        name: &str,
        lat: f64,
        lon: f64,
        coord_system: CoordSystem,
    ) -> Result<FavoritePlace, String> {
        let (wlat, wlon, glat, glon) = validate_and_convert_coord(lat, lon, coord_system, "收藏")?;
        let clean_name = name.trim();
        let final_name = if clean_name.is_empty() {
            "未命名收藏".to_string()
        } else {
            clean_name.to_string()
        };

        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut items = self.read_favorites_unlocked();
        let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let id = format!("fav_{:x}_{}", now_unix_s() as u64, seq);

        let entry = FavoritePlace {
            id,
            name: final_name.clone(),
            lat: round6(wlat),
            lon: round6(wlon),
            gcj_lat: round6(glat),
            gcj_lon: round6(glon),
            address: String::new(),
            note: String::new(),
        };

        if let Some(pos) = items.iter().position(|it| it.name == final_name) {
            let mut updated = entry;
            updated.id = items[pos].id.clone();
            items[pos] = updated.clone();
            write_json_atomic(&self.favorites_path, &items)?;
            return Ok(updated);
        }

        items.push(entry.clone());
        write_json_atomic(&self.favorites_path, &items)?;
        Ok(entry)
    }

    /// Update an existing favorite place by `id`.
    pub fn update_favorite(
        &self,
        id: &str,
        name: &str,
        lat: f64,
        lon: f64,
        coord_system: CoordSystem,
    ) -> Result<FavoritePlace, String> {
        let target_id = id.trim();
        if target_id.is_empty() {
            return Err("自定义地点 ID 不能为空".to_string());
        }
        let (wlat, wlon, glat, glon) = validate_and_convert_coord(lat, lon, coord_system, "地点")?;
        let clean_name = name.trim();
        let final_name = if clean_name.is_empty() {
            "未命名地点".to_string()
        } else {
            clean_name.to_string()
        };

        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut items = self.read_favorites_unlocked();
        let Some(pos) = items.iter().position(|it| it.id == target_id) else {
            return Err(format!("未找到自定义地点：{target_id}"));
        };
        items[pos].name = final_name;
        items[pos].lat = round6(wlat);
        items[pos].lon = round6(wlon);
        items[pos].gcj_lat = round6(glat);
        items[pos].gcj_lon = round6(glon);
        let updated = items[pos].clone();
        write_json_atomic(&self.favorites_path, &items)?;
        Ok(updated)
    }

    /// Remove a favorite place by `id` or `name`. Returns `true` if removed.
    pub fn remove_favorite(&self, id_or_name: &str) -> Result<bool, String> {
        let target = id_or_name.trim();
        if target.is_empty() {
            return Ok(false);
        }
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let items = self.read_favorites_unlocked();
        let prev_len = items.len();
        let kept: Vec<FavoritePlace> = items
            .into_iter()
            .filter(|it| it.id != target && it.name != target)
            .collect();
        if kept.len() == prev_len {
            return Ok(false);
        }
        write_json_atomic(&self.favorites_path, &kept)?;
        Ok(true)
    }

    fn safe_route_stem(name: &str) -> String {
        let cleaned: String = name
            .trim()
            .chars()
            .map(|ch| {
                if matches!(ch, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                    '_'
                } else {
                    ch
                }
            })
            .collect();
        let trimmed = cleaned.trim_matches(|c| c == ' ' || c == '.');
        if trimmed.is_empty() {
            "route".to_string()
        } else {
            trimmed.to_string()
        }
    }

    /// Save a `RouteDocument` as a named preset under `routes/`.
    pub fn save_route(
        &self,
        name: &str,
        doc: &mut RouteDocument,
        coord_system: CoordSystem,
    ) -> Result<PathBuf, String> {
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        fs::create_dir_all(&self.routes_dir).map_err(|e| format!("创建预设目录失败: {e}"))?;
        let stem = Self::safe_route_stem(name);
        let target = self.routes_dir.join(format!("{stem}.json"));
        doc.save_track_json(&target, coord_system, true, Some(name.trim()))?;
        Ok(target)
    }

    /// Load a route preset by file path or preset name.
    pub fn load_route(&self, name_or_path: &str) -> Result<RouteDocument, String> {
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let p = Path::new(name_or_path);
        if p.is_file() {
            return RouteDocument::load_track_json(p);
        }
        let candidate = self
            .routes_dir
            .join(format!("{}.json", Self::safe_route_stem(name_or_path)));
        if candidate.is_file() {
            return RouteDocument::load_track_json(&candidate);
        }
        Err(format!("未找到预设路线：{name_or_path}"))
    }

    /// Delete a route preset by file path or preset name.
    pub fn delete_route(&self, name_or_path: &str) -> Result<bool, String> {
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let p = PathBuf::from(name_or_path);
        let target = if p.is_file() {
            p
        } else {
            self.routes_dir
                .join(format!("{}.json", Self::safe_route_stem(name_or_path)))
        };
        if target.is_file() {
            fs::remove_file(&target).map_err(|e| format!("删除预设路线失败: {e}"))?;
            Ok(true)
        } else {
            Ok(false)
        }
    }

    /// List metadata for all saved route presets in `routes/`.
    pub fn list_routes(&self) -> Vec<RoutePresetInfo> {
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        if !self.routes_dir.is_dir() {
            return Vec::new();
        }
        let Ok(entries) = fs::read_dir(&self.routes_dir) else {
            return Vec::new();
        };
        let mut paths: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("json") && p.is_file())
            .collect();
        paths.sort();
        paths
            .iter()
            .filter_map(|p| read_route_preset_info(p))
            .collect()
    }
}
