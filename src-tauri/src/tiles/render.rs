//! Tile layer normalization, Fluent Dark color filter, PNG encoding, and HTTP tile fetching.

use image::codecs::png::PngEncoder;
use image::{imageops, ImageEncoder, Rgba, RgbaImage};
use std::sync::OnceLock;
use std::time::Duration;

const TILE_TIMEOUT_SECS: u64 = 5;

const AMAP_VEC_URL: &str =
    "https://webrd0{sub}.is.autonavi.com/appmaptile?lang=zh_cn&size=1&scale=1&style=8&x={x}&y={y}&z={z}";
const AMAP_SAT_URL: &str =
    "https://webst0{sub}.is.autonavi.com/appmaptile?style=6&x={x}&y={y}&z={z}";
const AMAP_SAT_OVERLAY_URL: &str =
    "https://webst0{sub}.is.autonavi.com/appmaptile?style=8&x={x}&y={y}&z={z}";
const OSM_TILE_URL: &str = "https://tile.openstreetmap.org/{z}/{x}/{y}.png";

static HTTP_CLIENT: OnceLock<reqwest::Client> = OnceLock::new();

/// Normalize layer alias (`"dark"` -> `"amap_dark"`).
pub fn normalize_layer(layer: &str) -> Option<&'static str> {
    match layer.trim().to_ascii_lowercase().as_str() {
        "amap_dark" | "dark" => Some("amap_dark"),
        "amap_vec" | "amap" => Some("amap_vec"),
        "amap_sat" => Some("amap_sat"),
        "osm" => Some("osm"),
        "offline" => Some("offline"),
        _ => None,
    }
}

/// Apply pure-Rust Fluent Dark (`#0d111a` base, cool water tint, 0.40 saturation) to a light Amap tile.
pub fn apply_dark_map_filter(src: &RgbaImage) -> RgbaImage {
    let mut out = RgbaImage::new(src.width(), src.height());
    for (x, y, px) in src.enumerate_pixels() {
        let [r, g, b, a] = px.0;
        let r_inv = (255 - b) as f64;
        let g_inv = (255 - g) as f64;
        let b_inv = (255 - r) as f64;

        let luma = 0.299 * r_inv + 0.587 * g_inv + 0.114 * b_inv;
        let r2 = (luma + 0.40 * (r_inv - luma)).round().clamp(0.0, 255.0) as u32;
        let g2 = (luma + 0.40 * (g_inv - luma)).round().clamp(0.0, 255.0) as u32;
        let b2 = (luma + 0.40 * (b_inv - luma)).round().clamp(0.0, 255.0) as u32;

        let r_out = (13 + (r2 * 195) / 255) as u8;
        let g_out = (17 + (g2 * 199) / 255) as u8;
        let b_out = (26 + (b2 * 206) / 255) as u8;
        out.put_pixel(x, y, Rgba([r_out, g_out, b_out, a]));
    }
    out
}

/// Encode an `RgbaImage` as PNG bytes.
pub fn encode_rgba_png(img: &RgbaImage) -> Result<Vec<u8>, String> {
    let mut buf = Vec::new();
    let encoder = PngEncoder::new(&mut buf);
    encoder
        .write_image(
            img.as_raw(),
            img.width(),
            img.height(),
            image::ExtendedColorType::Rgba8,
        )
        .map_err(|e| format!("PNG 编码失败: {e}"))?;
    Ok(buf)
}

fn http_client() -> &'static reqwest::Client {
    HTTP_CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(TILE_TIMEOUT_SECS))
            .timeout(Duration::from_secs(TILE_TIMEOUT_SECS))
            .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) LepaoConsole/3.0")
            .build()
            .unwrap_or_else(|_| {
                reqwest::Client::builder()
                    .no_proxy()
                    .connect_timeout(Duration::from_secs(TILE_TIMEOUT_SECS))
                    .timeout(Duration::from_secs(TILE_TIMEOUT_SECS))
                    .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) LepaoConsole/3.0")
                    .build()
                    .expect("reqwest client build")
            })
    })
}

fn run_http_future<F, T>(fut: F) -> Result<T, String>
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
    .map_err(|_| "tile http worker thread panicked".to_string())?
}

fn format_tile_url(tpl: &str, z: u32, x: u32, y: u32) -> String {
    let sub = (x.wrapping_add(y) % 4) + 1;
    tpl.replace("{sub}", &sub.to_string())
        .replace("{z}", &z.to_string())
        .replace("{x}", &x.to_string())
        .replace("{y}", &y.to_string())
}

fn download_bytes(url: &str) -> Result<Vec<u8>, String> {
    let url_owned = url.to_string();
    let client = http_client().clone();
    run_http_future(async move {
        let req = client
            .get(&url_owned)
            .timeout(Duration::from_secs(TILE_TIMEOUT_SECS));
        let resp = req.send().await.map_err(|e| e.to_string())?;
        if !resp.status().is_success() {
            return Err(format!("HTTP {}", resp.status().as_u16()));
        }
        let bytes = resp.bytes().await.map_err(|e| e.to_string())?;
        Ok(bytes.to_vec())
    })
}

fn decode_rgba(raw: &[u8], err_prefix: &str) -> Result<RgbaImage, String> {
    let img = image::load_from_memory(raw).map_err(|e| format!("{err_prefix}: {e}"))?;
    Ok(img.to_rgba8())
}

fn download_amap_sat(z: u32, x: u32, y: u32) -> Result<Vec<u8>, String> {
    let base_url = format_tile_url(AMAP_SAT_URL, z, x, y);
    let raw_base = download_bytes(&base_url)?;
    let mut base = decode_rgba(&raw_base, "解码卫星底图失败")?;
    let overlay_url = format_tile_url(AMAP_SAT_OVERLAY_URL, z, x, y);
    if let Ok(raw_overlay) = download_bytes(&overlay_url) {
        if let Ok(overlay_dyn) = image::load_from_memory(&raw_overlay) {
            let overlay = overlay_dyn.to_rgba8();
            if overlay.dimensions() == base.dimensions() {
                imageops::overlay(&mut base, &overlay, 0, 0);
            }
        }
    }
    encode_rgba_png(&base)
}

pub(crate) fn download_and_process(layer: &str, z: u32, x: u32, y: u32) -> Result<Vec<u8>, String> {
    match layer {
        "amap_dark" => {
            let url = format_tile_url(AMAP_VEC_URL, z, x, y);
            let raw = download_bytes(&url)?;
            let img = decode_rgba(&raw, "解码瓦片失败")?;
            encode_rgba_png(&apply_dark_map_filter(&img))
        }
        "amap_vec" => {
            let url = format_tile_url(AMAP_VEC_URL, z, x, y);
            let raw = download_bytes(&url)?;
            let img = decode_rgba(&raw, "解码瓦片失败")?;
            encode_rgba_png(&img)
        }
        "amap_sat" => download_amap_sat(z, x, y),
        "osm" => {
            let url = format_tile_url(OSM_TILE_URL, z, x, y);
            let raw = download_bytes(&url)?;
            let img = decode_rgba(&raw, "解码 OSM 瓦片失败")?;
            encode_rgba_png(&img)
        }
        other => Err(format!("不支持的瓦片图层: {other}")),
    }
}
