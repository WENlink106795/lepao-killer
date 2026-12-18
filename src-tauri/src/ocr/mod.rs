//! Windows.Media.Ocr screenshot recognition for Lepao checkpoints & run metrics.
//!
//! ## Region Isolation & Anti-Self-Triggering Contract
//! - Pause/face detection is strictly scoped to normalized screen crops (`CROP_CONTROLS`,
//!   `CROP_DIALOG`) paired with pixel guards; full-screen OCR is forbidden so console/log text
//!   like `"已暂停"` or `"人脸"` on screen can never self-trigger a permanent pause loop.
//! - [`parse_run_regions`] ensures `is_pause_controls_text` inspects ONLY `CROP_CONTROLS`, and
//!   [`analyze_screenshot_png`] never marks `paused = true` from red pixels alone without OCR
//!   confirmation from `CROP_CONTROLS`.
//! - Resuming cruise clears transient `"face" | "pause" | "paused"` suspension reasons in the engine.

mod detectors;
mod winrt;

#[cfg(test)]
mod tests;

use serde::{Deserialize, Serialize};

pub use detectors::{
    count_green_checkmarks, has_dimmed_dialog, has_pause_red_button, relative_box,
};
pub use winrt::{
    analyze_screenshot_png, analyze_screenshot_png_for_miniapp, recognize_image_winrt,
};

/// Normalized crop box `(x1, y1, x2, y2)` for the top run-metrics card.
pub const CROP_STATS: (f32, f32, f32, f32) = (0.04, 0.055, 0.96, 0.30);
/// Normalized crop box for the bottom checkpoint status panel.
pub const CROP_POINT: (f32, f32, f32, f32) = (0.04, 0.66, 0.98, 0.91);
/// Normalized crop box for centered modal dialogs (face verification, alerts).
pub const CROP_DIALOG: (f32, f32, f32, f32) = (0.06, 0.30, 0.94, 0.72);
/// Normalized crop box for bottom pause/resume control buttons.
pub const CROP_CONTROLS: (f32, f32, f32, f32) = (0.04, 0.88, 0.96, 0.99);

const FACE_KEYWORDS: &[&str] = &[
    "需要进行人脸验证",
    "验证成功后可继续",
    "去验证",
    "人脸验证",
    "人脸识别",
    "活体检测",
    "刷脸",
    "请将面部",
    "请正对屏幕",
    "请眨眼",
    "请张嘴",
    "请摇头",
    "身份验证",
    "安全验证",
    "请完成验证",
    "滑动验证",
];

/// Structured state extracted from a Lepao running screenshot.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct RunScreenState {
    pub distance_km: Option<f64>,
    pub elapsed_s: Option<f64>,
    pub pace_s_per_km: Option<f64>,
    pub cp_done: Option<u32>,
    pub cp_total: Option<u32>,
    pub cp_dist_m: Option<f64>,
    pub face_verify: bool,
    pub paused: bool,
    pub raw_lines: Vec<String>,
    pub source: String,
}

/// Normalizes full-width ASCII and curly quotes into basic ASCII characters.
fn normalize_nfkc_basic(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '\u{3000}' => out.push(' '),
            '\u{FF01}'..='\u{FF5E}' => {
                if let Some(ascii) = char::from_u32(ch as u32 - 0xFEE0) {
                    out.push(ascii);
                }
            }
            '′' | '’' | '‘' => out.push('\''),
            '″' | '“' | '”' => out.push('"'),
            _ => out.push(ch),
        }
    }
    out
}

/// Removes all Unicode whitespace characters from `s`.
fn strip_whitespace(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace()).collect()
}

/// Removes the permanent `还需人脸验证X次` badge so it does not trigger face-verify alerts.
fn strip_face_badge(s: &str) -> String {
    let mut current = s.to_string();
    let needle = "还需人脸验证";
    while let Some(pos) = current.find(needle) {
        let after = &current[pos + needle.len()..];
        let mut skip_bytes = 0;
        for ch in after.chars() {
            if ch.is_ascii_digit() {
                skip_bytes += ch.len_utf8();
                continue;
            }
            if ch == '次' {
                skip_bytes += ch.len_utf8();
            }
            break;
        }
        current = format!("{}{}", &current[..pos], &after[skip_bytes..]);
    }
    current
}

/// Detects face-verification prompt/liveness text, excluding the permanent `还需人脸验证X次` badge.
pub fn is_face_verify_text(text: &str) -> bool {
    let cleaned = strip_whitespace(&normalize_nfkc_basic(text));
    if cleaned.is_empty() {
        return false;
    }
    let without_badge = strip_face_badge(&cleaned);
    FACE_KEYWORDS.iter().any(|kw| without_badge.contains(kw))
}

/// Detects paused bottom bar (`继续` / `结束`), excluding active running (`长按暂停`) and home (`开始乐跑`).
pub fn is_pause_controls_text(text: &str) -> bool {
    let cleaned = strip_whitespace(&normalize_nfkc_basic(text));
    if cleaned.is_empty() || cleaned.contains("长按暂停") || cleaned.contains("开始乐跑") {
        return false;
    }
    (cleaned.contains("继续") && cleaned.contains("结束"))
        || cleaned == "继续"
        || cleaned.contains("结束")
}

/// Parses a leading decimal number from `s`, returning `(value, bytes_consumed)`.
fn parse_number_prefix(s: &str) -> Option<(f64, usize)> {
    let mut end = 0;
    let mut seen_dot = false;
    let mut seen_digit = false;
    for (idx, ch) in s.char_indices() {
        if ch.is_ascii_digit() {
            seen_digit = true;
            end = idx + 1;
        } else if ch == '.' && !seen_dot && seen_digit {
            seen_dot = true;
            end = idx + 1;
        } else {
            break;
        }
    }
    if !seen_digit || s[..end].ends_with('.') {
        return None;
    }
    let val = s[..end].parse::<f64>().ok()?;
    Some((val, end))
}

/// Parses `HH:MM:SS` at the start of `parts` if valid.
fn try_parse_hms(parts: &[&str]) -> Option<f64> {
    if parts.len() < 3 {
        return None;
    }
    let (h_s, m_s) = (parts[0], parts[1]);
    let sec_s: String = parts[2].chars().take_while(|c| c.is_ascii_digit()).collect();
    if !(1..=2).contains(&h_s.len())
        || !h_s.chars().all(|c| c.is_ascii_digit())
        || m_s.len() != 2
        || !m_s.chars().all(|c| c.is_ascii_digit())
        || sec_s.len() != 2
    {
        return None;
    }
    let (h, m, sec): (u32, u32, u32) = (h_s.parse().ok()?, m_s.parse().ok()?, sec_s.parse().ok()?);
    (m < 60 && sec < 60).then_some((h * 3600 + m * 60 + sec) as f64)
}

/// Parses `MM:SS` at the start of `parts` if valid.
fn try_parse_ms(parts: &[&str]) -> Option<f64> {
    if parts.len() < 2 {
        return None;
    }
    let m_s = parts[0];
    let sec_s: String = parts[1].chars().take_while(|c| c.is_ascii_digit()).collect();
    if !(1..=2).contains(&m_s.len()) || !m_s.chars().all(|c| c.is_ascii_digit()) || sec_s.len() != 2 {
        return None;
    }
    let (m, sec): (u32, u32) = (m_s.parse().ok()?, sec_s.parse().ok()?);
    (m < 60 && sec < 60).then_some((m * 60 + sec) as f64)
}

/// Parses `HH:MM:SS` or `MM:SS` at the start of a colon-split slice.
fn try_parse_hms_or_ms(slice: &str) -> Option<f64> {
    let parts: Vec<&str> = slice.split(':').collect();
    try_parse_hms(&parts).or_else(|| try_parse_ms(&parts))
}

/// Scans `s` for an elapsed time token (`HH:MM:SS` or `MM:SS`) in seconds.
fn parse_elapsed_token(s: &str) -> Option<f64> {
    let chars: Vec<char> = s.chars().collect();
    for i in 0..chars.len() {
        if !chars[i].is_ascii_digit() {
            continue;
        }
        if i > 0 && (chars[i - 1].is_ascii_digit() || chars[i - 1] == ':') {
            continue;
        }
        let slice: String = chars[i..].iter().collect();
        if let Some(secs) = try_parse_hms_or_ms(&slice) {
            return Some(secs);
        }
    }
    None
}

/// Scans `s` for a pace token (`5'48"` or `5分48`) in seconds per kilometer.
fn parse_pace_token(s: &str) -> Option<f64> {
    let bytes = s.as_bytes();
    for i in 0..bytes.len() {
        if !bytes[i].is_ascii_digit() || (i > 0 && bytes[i - 1].is_ascii_digit()) {
            continue;
        }
        let rest = &s[i..];
        let min_s: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if min_s.is_empty() || min_s.len() > 2 {
            continue;
        }
        let after_min = &rest[min_s.len()..];
        let sep_len = if after_min.starts_with('\'') {
            1
        } else if after_min.starts_with("分") {
            "分".len()
        } else {
            continue;
        };
        let sec_s: String = after_min[sep_len..].chars().take_while(|c| c.is_ascii_digit()).collect();
        if sec_s.len() != 2 {
            continue;
        }
        let min_val: u32 = min_s.parse().ok()?;
        let sec_val: u32 = sec_s.parse().ok()?;
        if (1..=25).contains(&min_val) && sec_val < 60 {
            return Some((min_val * 60 + sec_val) as f64);
        }
    }
    None
}

/// Parses meter distances following any trigger keyword (e.g., `距你126.58米`).
fn parse_meters_after(cleaned: &str, triggers: &[&str]) -> Option<f64> {
    for trig in triggers {
        let Some(pos) = cleaned.find(trig) else { continue; };
        let after = &cleaned[pos + trig.len()..];
        let Some((val, consumed)) = parse_number_prefix(after) else { continue; };
        let unit = after[consumed..].to_ascii_lowercase();
        let is_m = unit.starts_with('米')
            || (unit.starts_with('m') && !unit[1..].starts_with(|c: char| c.is_ascii_alphabetic()));
        if is_m {
            return Some(val);
        }
    }
    None
}

/// Parses total distance in kilometers from a cleaned OCR line.
fn parse_distance_km_line(cleaned: &str) -> Option<f64> {
    if ["距你", "距您", "距离", "再跑", "'", "米"]
        .iter()
        .any(|ex| cleaned.contains(ex))
    {
        return None;
    }
    for (idx, ch) in cleaned.char_indices() {
        if !ch.is_ascii_digit() || (idx > 0 && cleaned.as_bytes()[idx - 1].is_ascii_digit()) {
            continue;
        }
        let Some((val, consumed)) = parse_number_prefix(&cleaned[idx..]) else { continue; };
        let token = &cleaned[idx..idx + consumed];
        if !token.contains('.') {
            continue;
        }
        let suffix = cleaned[idx + consumed..].to_ascii_lowercase();
        let has_km_unit = suffix.starts_with("公里") || suffix.starts_with("km");
        let standalone = idx == 0 && suffix.is_empty();
        let decimals = token.split('.').nth(1).map(|d| d.len()).unwrap_or(0);
        if (has_km_unit || standalone || decimals == 2) && (0.0..=50.0).contains(&val) {
            return Some(val);
        }
    }
    None
}

/// Parses `1/2` or `1个` following `已打卡`.
fn parse_cp_after(after: &str) -> Option<(u32, Option<u32>)> {
    let d1: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
    if d1.is_empty() {
        return None;
    }
    let rest = &after[d1.len()..];
    if let Some(after_slash) = rest.strip_prefix('/') {
        let d2: String = after_slash.chars().take_while(|c| c.is_ascii_digit()).collect();
        let (done, tot) = (d1.parse::<u32>().ok()?, d2.parse::<u32>().ok()?);
        return Some((done, Some(tot)));
    }
    if rest.is_empty() || rest.starts_with('个') {
        let done = d1.parse::<u32>().ok()?;
        return Some((done, None));
    }
    None
}

/// Parses checkpoint progress (`已打卡 1/2` or `2个已打卡`) from a cleaned OCR line.
fn parse_cp_progress_token(cleaned: &str) -> Option<(u32, Option<u32>)> {
    let pos = cleaned.find("已打卡")?;
    let after = cleaned[pos + "已打卡".len()..].trim_start_matches([':', '：']);
    if let Some(res) = parse_cp_after(after) {
        return Some(res);
    }
    let prefix = cleaned[..pos].trim_end_matches('个');
    let rev_digits: String = prefix.chars().rev().take_while(|c| c.is_ascii_digit()).collect();
    if rev_digits.is_empty() {
        return None;
    }
    let digits: String = rev_digits.chars().rev().collect();
    let done = digits.parse::<u32>().ok()?;
    Some((done, None))
}

/// Resolves split-line checkpoint counts (`已打卡` on one line, `2/2` on another).
fn resolve_split_cp_done(lines: &[String], state: &mut RunScreenState) {
    for raw in lines {
        let trimmed = strip_whitespace(&normalize_nfkc_basic(raw));
        if let Some((a, b)) = trimmed.split_once('/') {
            let digits_ok = !a.is_empty()
                && !b.is_empty()
                && a.chars().all(|c| c.is_ascii_digit())
                && b.chars().all(|c| c.is_ascii_digit());
            if digits_ok {
                if let (Ok(done), Ok(tot)) = (a.parse::<u32>(), b.parse::<u32>()) {
                    state.cp_done = Some(done);
                    state.cp_total = Some(tot);
                    return;
                }
            }
        }
        if trimmed.len() == 1 && trimmed.chars().all(|c| c.is_ascii_digit()) {
            if let Ok(d) = trimmed.parse::<u32>() {
                state.cp_done = Some(d);
                return;
            }
        }
    }
}

/// Updates checkpoint progress counters on `state` from a single cleaned line.
fn update_cp_from_line(
    cleaned: &str,
    state: &mut RunScreenState,
    saw_punched_label: &mut bool,
    completed_rows: &mut u32,
) {
    if let Some((done, total)) = parse_cp_progress_token(cleaned) {
        state.cp_done = Some(done);
        if total.is_some() {
            state.cp_total = total;
        }
        return;
    }
    if cleaned == "已打卡" || cleaned == "已打卡(个)" {
        *saw_punched_label = true;
        return;
    }
    let is_row = (cleaned.contains("已打卡")
        || ['✓', '✔', '√', '☑'].iter().any(|c| cleaned.starts_with(*c)))
        && !cleaned.contains("未打卡");
    if is_row {
        *completed_rows += 1;
    }
}

/// Parses recognized OCR text lines into a structured `RunScreenState` (metrics + face verify).
fn parse_metrics_lines(lines: &[String]) -> RunScreenState {
    let mut state = RunScreenState {
        raw_lines: lines.to_vec(),
        source: "lines".to_string(),
        ..Default::default()
    };
    let mut completed_rows = 0u32;
    let mut saw_punched_label = false;

    for raw in lines {
        let cleaned = strip_whitespace(&normalize_nfkc_basic(raw));
        if cleaned.is_empty() {
            continue;
        }
        state.distance_km = state.distance_km.or_else(|| parse_distance_km_line(&cleaned));
        state.elapsed_s = state.elapsed_s.or_else(|| parse_elapsed_token(&cleaned));
        state.pace_s_per_km = state.pace_s_per_km.or_else(|| parse_pace_token(&cleaned));
        state.cp_dist_m = state.cp_dist_m.or_else(|| {
            parse_meters_after(&cleaned, &["距离你", "距离您", "距你", "距您", "再跑"])
        });
        update_cp_from_line(&cleaned, &mut state, &mut saw_punched_label, &mut completed_rows);
    }

    if state.cp_done.is_none() && saw_punched_label {
        resolve_split_cp_done(lines, &mut state);
    }
    if state.cp_done.is_none() && completed_rows > 0 {
        state.cp_done = Some(completed_rows.min(5));
    }
    state.face_verify = is_face_verify_text(&lines.join(" "));
    state
}

/// Parses recognized OCR text lines into a structured `RunScreenState`.
pub fn parse_run_lines(lines: &[String]) -> RunScreenState {
    let mut state = parse_metrics_lines(lines);
    state.paused = is_pause_controls_text(&lines.join(" "));
    state
}

/// Parses region-isolated OCR text lines so `is_pause_controls_text` ONLY inspects `CROP_CONTROLS`.
pub fn parse_run_regions(
    stats_lines: &[String],
    point_lines: &[String],
    dialog_lines: &[String],
    ctrl_lines: &[String],
) -> RunScreenState {
    let mut metrics_lines =
        Vec::with_capacity(stats_lines.len() + point_lines.len() + dialog_lines.len());
    metrics_lines.extend_from_slice(dialog_lines);
    metrics_lines.extend_from_slice(stats_lines);
    metrics_lines.extend_from_slice(point_lines);

    let mut state = parse_metrics_lines(&metrics_lines);
    state.paused = !ctrl_lines.is_empty() && is_pause_controls_text(&ctrl_lines.join(" "));
    if !ctrl_lines.is_empty() {
        state.raw_lines.extend_from_slice(ctrl_lines);
    }
    state
}
