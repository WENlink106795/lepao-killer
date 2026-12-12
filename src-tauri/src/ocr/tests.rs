//! Unit tests for OCR pixel detectors, text parsers, and region isolation.

use super::*;
use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};
use std::io::Cursor;

fn fill_rect(img: &mut RgbaImage, x1: u32, y1: u32, x2: u32, y2: u32, color: Rgba<u8>) {
    for y in y1..y2.min(img.height()) {
        for x in x1..x2.min(img.width()) {
            img.put_pixel(x, y, color);
        }
    }
}

#[test]
fn dimmed_dialog_and_pause_red_button_pixel_detectors() {
    // Dimmed overlay (90,90,90) + centered bright modal (250,250,250)
    let mut dim = RgbaImage::from_pixel(540, 960, Rgba([90, 90, 90, 255]));
    fill_rect(&mut dim, 60, 380, 480, 600, Rgba([250, 250, 250, 255]));
    assert!(has_dimmed_dialog(&dim));
    assert!(!has_pause_red_button(&dim));

    // Bright run screen + red "结束" button on bottom right
    let mut paused = RgbaImage::from_pixel(540, 960, Rgba([245, 245, 245, 255]));
    fill_rect(&mut paused, 290, 860, 510, 940, Rgba([235, 75, 75, 255]));
    assert!(!has_dimmed_dialog(&paused));
    assert!(has_pause_red_button(&paused));
}

#[test]
fn count_green_checkmarks_filters_noise_and_counts_icons() {
    let mut img = RgbaImage::from_pixel(1080, 1920, Rgba([255, 255, 255, 255]));
    // Two green checkmarks at x=80..108, y=1400..1428 and y=1490..1518 (inside CROP_POINT left strip)
    fill_rect(&mut img, 80, 1400, 108, 1428, Rgba([20, 180, 100, 255]));
    fill_rect(&mut img, 80, 1490, 108, 1518, Rgba([20, 180, 100, 255]));
    // Green line in map area (y=900..1250) and bottom button (y=1780..1850) must be ignored
    fill_rect(&mut img, 70, 900, 80, 1250, Rgba([20, 180, 100, 255]));
    fill_rect(&mut img, 70, 1780, 800, 1850, Rgba([20, 180, 100, 255]));

    assert_eq!(count_green_checkmarks(&img), 2);
}

#[test]
fn face_verify_and_pause_text_rules() {
    assert!(is_face_verify_text("本次跑步需要进行人脸验证 验证成功后可继续跑步 去验证"));
    assert!(is_face_verify_text("请将面部移入框内"));
    // Permanent badge on running screen must NEVER trigger face_verify!
    assert!(!is_face_verify_text("还需人脸验证0次"));
    assert!(!is_face_verify_text("还需人脸验证1次"));
    assert!(!is_face_verify_text("5号学生公寓入口处(距你340.05米)"));

    assert!(is_pause_controls_text("继续 结束"));
    assert!(is_pause_controls_text("维续 结束"));
    assert!(!is_pause_controls_text("长按暂停"));
    assert!(!is_pause_controls_text("开始乐跑"));
}

#[test]
fn parse_run_lines_extracts_all_metrics() {
    let lines = vec![
        "2.15公里".to_string(),
        "00:12:30".to_string(),
        "5'48\"".to_string(),
        "已打卡 1/2".to_string(),
        "图书馆(距你126.58米)".to_string(),
    ];
    let st = parse_run_lines(&lines);
    assert_eq!(st.distance_km, Some(2.15));
    assert_eq!(st.elapsed_s, Some(750.0));
    assert_eq!(st.pace_s_per_km, Some(348.0));
    assert_eq!(st.cp_done, Some(1));
    assert_eq!(st.cp_total, Some(2));
    assert_eq!(st.cp_dist_m, Some(126.58));
    assert!(!st.face_verify);
    assert!(!st.paused);

    let pending_lines = vec![
        "0.12".to_string(),
        "00:45".to_string(),
        "待分配（再跑 130 米后分配打卡点）".to_string(),
    ];
    let st2 = parse_run_lines(&pending_lines);
    assert_eq!(st2.distance_km, Some(0.12));
    assert_eq!(st2.elapsed_s, Some(45.0));
    assert_eq!(st2.cp_dist_m, Some(130.0));

    let split_lines = vec![
        "１．５９".to_string(),
        "09:30".to_string(),
        "已打卡".to_string(),
        "2/2".to_string(),
        "图书馆（距您 ２６．４ 米）".to_string(),
        "还需人脸验证1次".to_string(),
    ];
    let st3 = parse_run_lines(&split_lines);
    assert_eq!(st3.distance_km, Some(1.59));
    assert_eq!(st3.elapsed_s, Some(570.0));
    assert_eq!(st3.cp_done, Some(2));
    assert_eq!(st3.cp_total, Some(2));
    assert_eq!(st3.cp_dist_m, Some(26.4));
    assert!(!st3.face_verify);
}

#[test]
fn analyze_screenshot_png_never_triggers_pause_from_red_pixels_without_controls_ocr() {
    let mut paused = RgbaImage::from_pixel(540, 960, Rgba([245, 245, 245, 255]));
    fill_rect(&mut paused, 290, 860, 510, 940, Rgba([235, 75, 75, 255]));
    fill_rect(&mut paused, 40, 700, 56, 716, Rgba([20, 180, 100, 255]));

    let mut png_bytes = Vec::new();
    let _write_res = DynamicImage::ImageRgba8(paused)
        .write_to(&mut Cursor::new(&mut png_bytes), ImageFormat::Png)
        .unwrap();

    let state = analyze_screenshot_png(&png_bytes).expect("analyze_screenshot_png should succeed");
    // Without OCR text in CROP_CONTROLS ("继续"/"结束"), red pixels alone must NOT pause!
    assert!(!state.paused);
    assert_eq!(state.cp_done, Some(1));
    assert!(!state.face_verify);
}

#[test]
fn parse_run_regions_isolates_pause_detection_to_controls_crop_only() {
    let stats = vec![
        "2.00公里".to_string(),
        "00:10:00".to_string(),
        "跑步结束后可查看详情".to_string(),
    ];
    let point = vec!["已打卡 1/2".to_string()];
    let dialog = vec!["点击继续验证".to_string()];

    // Even though stats & dialog contain "结束"/"继续", CROP_CONTROLS is empty/active-running -> NOT paused!
    let st_running = parse_run_regions(&stats, &point, &dialog, &["长按暂停".to_string()]);
    assert!(!st_running.paused);
    assert_eq!(st_running.distance_km, Some(2.0));
    assert_eq!(st_running.cp_done, Some(1));

    let st_no_ctrl = parse_run_regions(&stats, &point, &dialog, &[]);
    assert!(!st_no_ctrl.paused);

    // Only when CROP_CONTROLS itself has pause buttons ("继续 结束") does paused become true.
    let st_paused = parse_run_regions(&stats, &point, &dialog, &["继续".to_string(), "结束".to_string()]);
    assert!(st_paused.paused);
}
