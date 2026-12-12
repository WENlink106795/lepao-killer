//! Pixel-level detectors for Lepao screenshots (dimmed dialogs, pause buttons, checkmarks).
//!
//! Used as fast pre-gates for modal/control OCR crops (`CROP_DIALOG`, `CROP_CONTROLS`) and as
//! pixel-fallback checkpoint counters; red-pixel pause detection never triggers `paused` alone.

use image::{GenericImageView, RgbaImage};
use std::collections::VecDeque;

/// Computes pixel `(x1, y1, x2, y2)` bounds from normalized `(0.0..=1.0)` ratios.
pub fn relative_box(
    width: u32,
    height: u32,
    ratios: (f32, f32, f32, f32),
) -> (u32, u32, u32, u32) {
    let w = width as f32;
    let h = height as f32;
    let x1 = (w * ratios.0).round().clamp(0.0, w) as u32;
    let y1 = (h * ratios.1).round().clamp(0.0, h) as u32;
    let x2 = (w * ratios.2).round().clamp(0.0, w) as u32;
    let y2 = (h * ratios.3).round().clamp(0.0, h) as u32;
    (
        x1.min(width),
        y1.min(height),
        x2.max(x1).min(width),
        y2.max(y1).min(height),
    )
}

/// Crops an `RgbaImage` to the specified normalized `(x1, y1, x2, y2)` region.
pub(crate) fn crop_rgba(img: &RgbaImage, ratios: (f32, f32, f32, f32)) -> RgbaImage {
    let (x1, y1, x2, y2) = relative_box(img.width(), img.height(), ratios);
    let cw = x2.saturating_sub(x1).max(1);
    let ch = y2.saturating_sub(y1).max(1);
    if x1 >= img.width() || y1 >= img.height() {
        return RgbaImage::new(1, 1);
    }
    let w = cw.min(img.width() - x1);
    let h = ch.min(img.height() - y1);
    img.view(x1, y1, w, h).to_image()
}

/// Computes Rec.601 perceived luminance for an RGB pixel.
#[inline]
fn rgb_luma(r: u8, g: u8, b: u8) -> f32 {
    0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32
}

/// Samples pixel luminances across a normalized region on a bounded `(max_sx, max_sy)` grid.
fn sample_region_lumas(
    img: &RgbaImage,
    ratios: (f32, f32, f32, f32),
    grid: (u32, u32),
) -> Vec<f32> {
    let (x1, y1, x2, y2) = relative_box(img.width(), img.height(), ratios);
    let rw = x2.saturating_sub(x1);
    let rh = y2.saturating_sub(y1);
    if rw == 0 || rh == 0 {
        return Vec::new();
    }
    let sx = rw.min(grid.0).max(1);
    let sy = rh.min(grid.1).max(1);
    let mut lumas = Vec::with_capacity((sx * sy) as usize);
    for iy in 0..sy {
        let py = y1 + (iy * rh) / sy;
        for ix in 0..sx {
            let px = x1 + (ix * rw) / sx;
            let p = img.get_pixel(px, py);
            lumas.push(rgb_luma(p[0], p[1], p[2]));
        }
    }
    lumas
}

/// Samples mean luminance across a normalized region using a bounded `(max_sx, max_sy)` grid.
fn sample_region_mean_luma(
    img: &RgbaImage,
    ratios: (f32, f32, f32, f32),
    grid: (u32, u32),
) -> f32 {
    let lumas = sample_region_lumas(img, ratios, grid);
    if lumas.is_empty() {
        return 255.0;
    }
    let sum: f64 = lumas.iter().map(|&v| v as f64).sum();
    (sum / lumas.len() as f64) as f32
}

/// Computes the fraction of sampled pixels in `ratios` whose luma meets `threshold`.
fn sample_region_bright_ratio(
    img: &RgbaImage,
    ratios: (f32, f32, f32, f32),
    threshold: f32,
    grid: (u32, u32),
) -> f32 {
    let lumas = sample_region_lumas(img, ratios, grid);
    if lumas.is_empty() {
        return 0.0;
    }
    let bright = lumas.iter().filter(|&&v| v >= threshold).count();
    bright as f32 / lumas.len() as f32
}

/// Detects dimmed top stats card + bright centered modal dialog.
pub fn has_dimmed_dialog(img: &RgbaImage) -> bool {
    let top_luma = sample_region_mean_luma(img, (0.10, 0.06, 0.90, 0.12), (64, 32));
    if top_luma >= 175.0 {
        return false;
    }
    sample_region_bright_ratio(img, (0.16, 0.36, 0.84, 0.66), 175.0, (64, 48)) >= 0.15
}

/// Detects right-bottom red "结束" button when run is paused.
pub fn has_pause_red_button(img: &RgbaImage) -> bool {
    let (x1, y1, x2, y2) = relative_box(img.width(), img.height(), (0.52, 0.88, 0.96, 0.98));
    let rw = x2.saturating_sub(x1);
    let rh = y2.saturating_sub(y1);
    if rw == 0 || rh == 0 {
        return false;
    }
    let sx = rw.min(48).max(1);
    let sy = rh.min(24).max(1);
    let mut red = 0u64;
    let mut total = 0u64;
    for iy in 0..sy {
        let py = y1 + (iy * rh) / sy;
        for ix in 0..sx {
            let px = x1 + (ix * rw) / sx;
            let p = img.get_pixel(px, py);
            let (r, g, b) = (p[0] as i32, p[1] as i32, p[2] as i32);
            if r >= 170 && (r - g) >= 50 && (r - b) >= 40 {
                red += 1;
            }
            total += 1;
        }
    }
    total > 0 && (red as f32 / total as f32) >= 0.08
}

/// Builds a downsampled boolean mask of green pixels inside the checkpoint icon strip.
fn build_green_grid(
    img: &RgbaImage,
    bounds: (u32, u32, u32, u32),
    dims: (usize, usize),
) -> Vec<bool> {
    let (left, top, right, bottom) = bounds;
    let (rw, rh) = dims;
    let (w, h) = (img.width(), img.height());
    let mut grid = vec![false; rw * rh];
    for sy in 0..rh {
        let py = top + ((sy as u32) * (bottom - top)) / (rh as u32);
        for sx in 0..rw {
            let px = left + ((sx as u32) * (right - left)) / (rw as u32);
            let p = img.get_pixel(px.min(w - 1), py.min(h - 1));
            let (r, g, b) = (p[0] as i32, p[1] as i32, p[2] as i32);
            if g > 75 && (g - r) > 30 && (g - b) > 12 {
                grid[sy * rw + sx] = true;
            }
        }
    }
    grid
}

/// Flood-fills one connected green component and returns true if its size matches a checkmark icon.
fn is_checkmark_component(
    grid: &[bool],
    visited: &mut [bool],
    dims: (usize, usize),
    start: (usize, usize),
    icon_scale: f32,
) -> bool {
    let (rw, rh) = dims;
    let mut queue = VecDeque::new();
    visited[start.1 * rw + start.0] = true;
    queue.push_back(start);

    let (mut min_x, mut max_x) = (start.0, start.0);
    let (mut min_y, mut max_y) = (start.1, start.1);
    let mut area = 0usize;

    while let Some((cx, cy)) = queue.pop_front() {
        area += 1;
        min_x = min_x.min(cx);
        max_x = max_x.max(cx);
        min_y = min_y.min(cy);
        max_y = max_y.max(cy);

        let neighbors = [
            (cx.wrapping_sub(1), cy),
            (cx + 1, cy),
            (cx, cy.wrapping_sub(1)),
            (cx, cy + 1),
        ];
        for (nx, ny) in neighbors {
            if nx >= rw || ny >= rh {
                continue;
            }
            let nidx = ny * rw + nx;
            if grid[nidx] && !visited[nidx] {
                visited[nidx] = true;
                queue.push_back((nx, ny));
            }
        }
    }

    let cw = (max_x - min_x + 1) as f32;
    let ch = (max_y - min_y + 1) as f32;
    let ratio = cw / ch.max(1.0);
    area >= 8
        && cw.min(ch) >= 0.008 * icon_scale
        && cw.max(ch) <= 0.055 * icon_scale
        && (0.5..=2.0).contains(&ratio)
}

/// Counts compact green checkmarks in the left icon strip of the checkpoint panel (`CROP_POINT`).
pub fn count_green_checkmarks(img: &RgbaImage) -> u32 {
    let (w, h) = (img.width(), img.height());
    if w == 0 || h == 0 {
        return 0;
    }
    let left = ((w as f32) * 0.04).round() as u32;
    let right = ((w as f32) * 0.16).round().min(w as f32) as u32;
    let top = ((h as f32) * 0.66).round() as u32;
    let bottom = ((h as f32) * 0.91).round().min(h as f32) as u32;
    if right <= left || bottom <= top {
        return 0;
    }

    let factor = (540.0 / w as f32).min(1.0);
    let rw = (((right - left) as f32) * factor).round().max(1.0) as usize;
    let rh = (((bottom - top) as f32) * factor).round().max(1.0) as usize;
    let icon_scale = (w as f32) * factor;

    let grid = build_green_grid(img, (left, top, right, bottom), (rw, rh));
    let mut visited = vec![false; rw * rh];
    let mut count = 0u32;

    for sy in 0..rh {
        for sx in 0..rw {
            let idx = sy * rw + sx;
            if !grid[idx] || visited[idx] {
                continue;
            }
            if is_checkmark_component(&grid, &mut visited, (rw, rh), (sx, sy), icon_scale) {
                count += 1;
            }
        }
    }
    count.min(5)
}

/// Returns true if the image has sufficient luminance contrast to contain UI content.
pub(crate) fn has_visual_content(img: &RgbaImage) -> bool {
    let mut lo = 255u8;
    let mut hi = 0u8;
    let step_x = (img.width() / 64).max(1);
    let step_y = (img.height() / 64).max(1);
    let mut y = 0;
    while y < img.height() {
        let mut x = 0;
        while x < img.width() {
            let p = img.get_pixel(x, y);
            let l = rgb_luma(p[0], p[1], p[2]).round() as u8;
            lo = lo.min(l);
            hi = hi.max(l);
            if hi - lo >= 16 {
                return true;
            }
            x += step_x;
        }
        y += step_y;
    }
    false
}
