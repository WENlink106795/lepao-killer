//! Local geodesic coordinate conversions (WGS-84, GCJ-02, BD-09) and degree-to-meter scaling.

use std::f64::consts::PI;

const EARTH_A: f64 = 6378245.0;
const EARTH_EE: f64 = 0.00669342162296594323;
const X_PI: f64 = PI * 3000.0 / 180.0;

fn out_of_china(lon: f64, lat: f64) -> bool {
    !(73.66 < lon && lon < 135.05 && 3.86 < lat && lat < 53.55)
}

fn transform_lat(lon: f64, lat: f64) -> f64 {
    let mut r = -100.0 + 2.0 * lon + 3.0 * lat + 0.2 * lat * lat + 0.1 * lon * lat
        + 0.2 * lon.abs().sqrt();
    r += (20.0 * (6.0 * lon * PI).sin() + 20.0 * (2.0 * lon * PI).sin()) * 2.0 / 3.0;
    r += (20.0 * (lat * PI).sin() + 40.0 * (lat / 3.0 * PI).sin()) * 2.0 / 3.0;
    r += (160.0 * (lat / 12.0 * PI).sin() + 320.0 * (lat * PI / 30.0).sin()) * 2.0 / 3.0;
    r
}

fn transform_lon(lon: f64, lat: f64) -> f64 {
    let mut r = 300.0 + lon + 2.0 * lat + 0.1 * lon * lon + 0.1 * lon * lat
        + 0.1 * lon.abs().sqrt();
    r += (20.0 * (6.0 * lon * PI).sin() + 20.0 * (2.0 * lon * PI).sin()) * 2.0 / 3.0;
    r += (20.0 * (lon * PI).sin() + 40.0 * (lon / 3.0 * PI).sin()) * 2.0 / 3.0;
    r += (150.0 * (lon / 12.0 * PI).sin() + 300.0 * (lon / 30.0 * PI).sin()) * 2.0 / 3.0;
    r
}

/// Converts WGS-84 `(lon, lat)` to GCJ-02 (Mars coordinates); passes through coordinates outside China.
pub fn wgs84_to_gcj02(lon: f64, lat: f64) -> (f64, f64) {
    if out_of_china(lon, lat) {
        return (lon, lat);
    }
    let mut dlat = transform_lat(lon - 105.0, lat - 35.0);
    let mut dlng = transform_lon(lon - 105.0, lat - 35.0);
    let radlat = lat / 180.0 * PI;
    let mut magic = radlat.sin();
    magic = 1.0 - EARTH_EE * magic * magic;
    let sqrtmagic = magic.sqrt();
    dlat = (dlat * 180.0) / ((EARTH_A * (1.0 - EARTH_EE)) / (magic * sqrtmagic) * PI);
    dlng = (dlng * 180.0) / (EARTH_A / sqrtmagic * radlat.cos() * PI);
    (lon + dlng, lat + dlat)
}

/// Converts GCJ-02 `(lon, lat)` to Baidu BD-09 coordinates.
pub fn gcj02_to_bd09(lon: f64, lat: f64) -> (f64, f64) {
    let z = (lon * lon + lat * lat).sqrt() + 0.00002 * (lat * X_PI).sin();
    let theta = lat.atan2(lon) + 0.000003 * (lon * X_PI).cos();
    (z * theta.cos() + 0.0065, z * theta.sin() + 0.006)
}

/// Converts WGS-84 `(lon, lat)` directly to Baidu BD-09 coordinates.
pub fn wgs84_to_bd09(lon: f64, lat: f64) -> (f64, f64) {
    let (glon, glat) = wgs84_to_gcj02(lon, lat);
    gcj02_to_bd09(glon, glat)
}

/// Returns `(meters_per_lat_deg, meters_per_lon_deg)` at `lat` on the WGS-84 ellipsoid.
pub fn meters_per_degree(lat: f64) -> (f64, f64) {
    let r = lat.to_radians();
    let mlat = 111132.92 - 559.82 * (2.0 * r).cos() + 1.175 * (4.0 * r).cos();
    let mlon = 111412.84 * r.cos() - 93.5 * (3.0 * r).cos();
    (mlat, mlon)
}
