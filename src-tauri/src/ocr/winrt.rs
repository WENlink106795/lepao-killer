//! Windows.Media.Ocr WinRT engine wrapper and screenshot analysis pipeline.
//!
//! Runs cropped WinRT OCR only on relevant regions (`CROP_STATS`, `CROP_POINT`, and pixel-gated
//! `CROP_DIALOG` / `CROP_CONTROLS`), degrading gracefully to `"pixel-fallback"` if WinRT OCR
//! is unavailable, and never setting `paused = true` from red pixels alone.

use super::detectors::{
    count_green_checkmarks, crop_rgba, has_dimmed_dialog, has_pause_red_button, has_visual_content,
};
use super::{
    is_face_verify_text, parse_run_regions, RunScreenState, CROP_CONTROLS, CROP_DIALOG, CROP_POINT,
    CROP_STATS,
};
use image::{DynamicImage, ImageFormat, RgbaImage};
use std::io::Cursor;

/// Encodes an `RgbaImage` into in-memory PNG bytes for WinRT `BitmapDecoder`.
#[cfg(windows)]
fn encode_rgba_to_png(img: &RgbaImage) -> Result<Vec<u8>, String> {
    let mut png_bytes = Vec::new();
    let res = DynamicImage::ImageRgba8(img.clone())
        .write_to(&mut Cursor::new(&mut png_bytes), ImageFormat::Png)
        .map_err(|e| format!("PNG 编码失败: {e}"));
    res?;
    Ok(png_bytes)
}

/// Writes PNG bytes into a seeked WinRT `InMemoryRandomAccessStream`.
#[cfg(windows)]
fn stream_from_png_bytes(
    png_bytes: &[u8],
) -> Result<windows::Storage::Streams::InMemoryRandomAccessStream, String> {
    use windows::Storage::Streams::{DataWriter, InMemoryRandomAccessStream};

    let stream = InMemoryRandomAccessStream::new().map_err(|e| format!("创建内存流失败: {e}"))?;
    let writer =
        DataWriter::CreateDataWriter(&stream).map_err(|e| format!("创建 DataWriter 失败: {e}"))?;
    let write_res = writer.WriteBytes(png_bytes).map_err(|e| format!("写入 PNG 字节失败: {e}"));
    write_res?;

    let store_op = writer.StoreAsync().map_err(|e| format!("StoreAsync 调用失败: {e}"))?;
    let _stored = store_op.get().map_err(|e| format!("StoreAsync 等待失败: {e}"))?;

    let flush_op = writer.FlushAsync().map_err(|e| format!("FlushAsync 调用失败: {e}"))?;
    let _flushed = flush_op.get().map_err(|e| format!("FlushAsync 等待失败: {e}"))?;

    let _detached = writer.DetachStream();
    let seek_res = stream.Seek(0).map_err(|e| format!("流 Seek 失败: {e}"));
    seek_res?;
    Ok(stream)
}

/// Decodes a WinRT stream into a `Bgra8` `SoftwareBitmap` compatible with `OcrEngine`.
#[cfg(windows)]
fn decode_bgra8_bitmap(
    stream: &windows::Storage::Streams::InMemoryRandomAccessStream,
) -> Result<windows::Graphics::Imaging::SoftwareBitmap, String> {
    use windows::Graphics::Imaging::{BitmapDecoder, BitmapPixelFormat, SoftwareBitmap};

    let decoder_op =
        BitmapDecoder::CreateAsync(stream).map_err(|e| format!("BitmapDecoder::CreateAsync 失败: {e}"))?;
    let decoder = decoder_op.get().map_err(|e| format!("BitmapDecoder 解码失败: {e}"))?;

    let bitmap_op = decoder
        .GetSoftwareBitmapAsync()
        .map_err(|e| format!("GetSoftwareBitmapAsync 失败: {e}"))?;
    let raw_bitmap = bitmap_op.get().map_err(|e| format!("获取 SoftwareBitmap 失败: {e}"))?;

    let fmt = raw_bitmap
        .BitmapPixelFormat()
        .map_err(|e| format!("读取像素格式失败: {e}"))?;
    if fmt == BitmapPixelFormat::Bgra8 {
        return Ok(raw_bitmap);
    }
    SoftwareBitmap::Convert(&raw_bitmap, BitmapPixelFormat::Bgra8)
        .map_err(|e| format!("转换 SoftwareBitmap 为 Bgra8 失败: {e}"))
}

/// Creates a WinRT `OcrEngine` preferring `zh-Hans-CN`, falling back to user profile languages.
#[cfg(windows)]
fn create_ocr_engine() -> Result<windows::Media::Ocr::OcrEngine, String> {
    use windows::core::HSTRING;
    use windows::Globalization::Language;
    use windows::Media::Ocr::OcrEngine;

    Language::CreateLanguage(&HSTRING::from("zh-Hans-CN"))
        .ok()
        .filter(|lang| OcrEngine::IsLanguageSupported(lang).unwrap_or(false))
        .and_then(|lang| OcrEngine::TryCreateFromLanguage(&lang).ok())
        .or_else(|| OcrEngine::TryCreateFromUserProfileLanguages().ok())
        .ok_or_else(|| "Windows WinRT OCR 引擎不可用（未安装简体中文语言包）".to_string())
}

/// Extracts non-empty trimmed text lines from a WinRT `OcrResult`.
#[cfg(windows)]
fn collect_ocr_lines(result: &windows::Media::Ocr::OcrResult) -> Result<Vec<String>, String> {
    let lines = result.Lines().map_err(|e| format!("读取 OCR 行结果失败: {e}"))?;
    let count = lines.Size().map_err(|e| format!("读取 OCR 行数失败: {e}"))?;
    let mut out = Vec::with_capacity(count as usize);
    for i in 0..count {
        let Ok(line) = lines.GetAt(i) else { continue; };
        let Ok(txt) = line.Text() else { continue; };
        let s = txt.to_string_lossy().trim().to_string();
        if !s.is_empty() {
            out.push(s);
        }
    }
    Ok(out)
}

/// Runs Windows native WinRT offline OCR on an `RgbaImage` and returns recognized text lines.
#[cfg(windows)]
pub fn recognize_image_winrt(img: &RgbaImage) -> Result<Vec<String>, String> {
    let png_bytes = encode_rgba_to_png(img)?;
    let stream = stream_from_png_bytes(&png_bytes)?;
    let bitmap = decode_bgra8_bitmap(&stream)?;
    let engine = create_ocr_engine()?;

    let rec_op = engine
        .RecognizeAsync(&bitmap)
        .map_err(|e| format!("RecognizeAsync 调用失败: {e}"))?;
    let result = rec_op.get().map_err(|e| format!("RecognizeAsync 识别失败: {e}"))?;
    collect_ocr_lines(&result)
}

/// Non-Windows stub returning an explicit platform error.
#[cfg(not(windows))]
pub fn recognize_image_winrt(_img: &RgbaImage) -> Result<Vec<String>, String> {
    Err("WinRT OCR 仅在 Windows 平台可用".to_string())
}

/// Crops `ratios` from `img` and runs WinRT OCR, extending `out` on success.
fn try_ocr_crop(
    img: &RgbaImage,
    ratios: (f32, f32, f32, f32),
    out: &mut Vec<String>,
) -> bool {
    let crop = crop_rgba(img, ratios);
    let Ok(lines) = recognize_image_winrt(&crop) else {
        return false;
    };
    out.extend(lines);
    true
}

/// Falls back to scanning the centered dialog region when stats OCR yields no metrics.
fn try_fallback_dialog(img: &RgbaImage, state: &mut RunScreenState) {
    let mut fallback_dialog = Vec::new();
    if !try_ocr_crop(img, CROP_DIALOG, &mut fallback_dialog) {
        return;
    }
    if is_face_verify_text(&fallback_dialog.join(" ")) {
        state.face_verify = true;
    }
    state.raw_lines.extend(fallback_dialog);
}

/// Applies pixel-only fallbacks and derives missing pace from distance and elapsed time.
fn finalize_screen_state(state: &mut RunScreenState, ctrl_empty: bool, green_checks: u32) {
    // Never mark paused purely from red pixels when WinRT OCR produced no controls text.
    if ctrl_empty {
        state.paused = false;
    }
    if state.cp_done.is_none() && green_checks > 0 {
        state.cp_done = Some(green_checks);
    }
    if state.pace_s_per_km.is_some() {
        return;
    }
    if let (Some(km), Some(el)) = (state.distance_km, state.elapsed_s) {
        if km > 0.02 && el > 0.0 {
            state.pace_s_per_km = Some(el / km);
        }
    }
}

/// Analyzes a PNG screenshot using pixel detectors + WinRT OCR crops (gracefully degrading to pixel-only).
pub fn analyze_screenshot_png(png_bytes: &[u8]) -> Result<RunScreenState, String> {
    let img = image::load_from_memory(png_bytes)
        .map_err(|e| format!("解码 PNG 截图失败: {e}"))?
        .to_rgba8();

    let dimmed_dialog = has_dimmed_dialog(&img);
    let pause_red = has_pause_red_button(&img);
    let green_checks = count_green_checkmarks(&img);

    let (mut dialog_lines, mut stats_lines) = (Vec::new(), Vec::new());
    let (mut point_lines, mut ctrl_lines) = (Vec::new(), Vec::new());

    // Run OCR on each relevant screen crop; dimmed_dialog and pause_red gate modal/control crops.
    let mut ocr_ok = false;
    if dimmed_dialog {
        ocr_ok |= try_ocr_crop(&img, CROP_DIALOG, &mut dialog_lines);
    }
    ocr_ok |= try_ocr_crop(&img, CROP_STATS, &mut stats_lines);
    ocr_ok |= try_ocr_crop(&img, CROP_POINT, &mut point_lines);
    if pause_red {
        ocr_ok |= try_ocr_crop(&img, CROP_CONTROLS, &mut ctrl_lines);
    }

    let mut state = if ocr_ok {
        let mut s = parse_run_regions(&stats_lines, &point_lines, &dialog_lines, &ctrl_lines);
        if s.distance_km.is_none()
            && s.elapsed_s.is_none()
            && !dimmed_dialog
            && has_visual_content(&img)
        {
            try_fallback_dialog(&img, &mut s);
        }
        s.source = "winrt-ocr".to_string();
        s
    } else {
        RunScreenState {
            source: "pixel-fallback".to_string(),
            ..Default::default()
        }
    };

    finalize_screen_state(&mut state, ctrl_lines.is_empty(), green_checks);
    Ok(state)
}

/// Generic OCR guard for school-customized WeChat Mini-Programs (`com.tencent.mm`).
///
/// Skips Lepao-4.3.1-specific red pause button and checkpoint icon pixel heuristics (which differ
/// across custom mini-program UIs) and scopes WinRT OCR strictly to `CROP_DIALOG` to catch face
/// or security verification prompts without false-pausing.
pub fn analyze_screenshot_png_for_miniapp(png_bytes: &[u8]) -> Result<RunScreenState, String> {
    let img = image::load_from_memory(png_bytes)
        .map_err(|e| format!("解码 PNG 截图失败: {e}"))?
        .to_rgba8();

    let mut dialog_lines = Vec::new();
    let ocr_ok = try_ocr_crop(&img, CROP_DIALOG, &mut dialog_lines);
    let mut state = RunScreenState {
        source: if ocr_ok {
            "winrt-ocr-miniapp".to_string()
        } else {
            "miniapp-noop".to_string()
        },
        raw_lines: dialog_lines.clone(),
        ..Default::default()
    };
    if ocr_ok && is_face_verify_text(&dialog_lines.join(" ")) {
        state.face_verify = true;
    }
    Ok(state)
}
