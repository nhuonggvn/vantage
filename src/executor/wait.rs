// Module chờ có điều kiện thông minh (WindowActive / WindowExists / WindowContains / UiaText / UiaGone / UiaStable / OcrText / PixelChanged / PixelSettled)
use crate::capture::capture_rect;
use crate::geometry::Rect;
use crate::os::window::{get_active_window, list_windows};
use crate::perception::find_hybrid;
use crate::perception::uia::UiaWorker;
use crate::safety::watchdog;
use serde::{Deserialize, Serialize};
use std::thread;
use std::time::{Duration, Instant};
use xxhash_rust::xxh3::xxh3_64;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum WaitCondition {
    WindowContains,
    /// Alias ngữ nghĩa của `window_contains` (khớp cửa sổ foreground theo title/process/hwnd/pid)
    WindowActive,
    WindowExists,
    UiaText,
    UiaGone,
    UiaStable,
    OcrText,
    PixelChanged,
    PixelSettled,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WaitOutcome {
    pub satisfied: bool,
    pub elapsed_ms: u64,
    pub detail: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub interrupted_reason: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct WaitOptions {
    pub timeout_ms: u64,
    pub poll_ms: u64,
    pub quiet_ms: Option<u64>,
    pub stable_ticks: Option<u32>,
    pub target_hwnd: Option<isize>,
}

fn uia_tree_hash(uia: &UiaWorker, hwnd: isize) -> Option<u64> {
    let (nodes, _) = uia.snapshot(hwnd, 150, 12, 320).ok()?;
    let mut sig = String::with_capacity(nodes.len() * 24);
    for n in &nodes {
        sig.push_str(&n.fingerprint());
        sig.push(';');
    }
    Some(xxh3_64(sig.as_bytes()))
}

fn window_matches_needle(w: &crate::os::window::WindowInfo, needle_lower: &str) -> bool {
    if needle_lower.is_empty() {
        return true;
    }
    w.title.to_lowercase().contains(needle_lower)
        || w.process_name.to_lowercase().contains(needle_lower)
        || w.hwnd_hex.to_lowercase() == needle_lower
        || w.pid.to_string() == needle_lower
}

pub fn wait_for_condition_ext(
    uia: &UiaWorker,
    condition: WaitCondition,
    target: Option<&str>,
    capture_bounds: Rect,
    opts: WaitOptions,
) -> WaitOutcome {
    let start = Instant::now();
    let timeout_clamped = opts.timeout_ms.clamp(80, 15_000);
    let deadline = start + Duration::from_millis(timeout_clamped);
    let interval = Duration::from_millis(opts.poll_ms.clamp(40, 500));
    let needle = target.unwrap_or("").trim().to_lowercase();
    let required_ticks = opts.stable_ticks.unwrap_or(2).clamp(2, 10);
    let quiet_duration = opts.quiet_ms.map(|ms| Duration::from_millis(ms.clamp(60, 5000)));

    let baseline_pixel_hash = match condition {
        WaitCondition::PixelChanged | WaitCondition::PixelSettled => {
            capture_rect(capture_bounds).ok().map(|f| f.pixel_hash)
        }
        _ => None,
    };
    let mut last_pixel_hash = baseline_pixel_hash;
    let mut last_uia_hash: Option<u64> = None;
    let mut stable_ticks: u32 = 0;
    let mut stable_since: Option<Instant> = None;

    while Instant::now() < deadline {
        // Kiểm tra Double-Esc / watchdog mỗi vòng để ngắt dưới 50ms
        if let Some(reason) = watchdog::check_interrupted() {
            return WaitOutcome {
                satisfied: false,
                elapsed_ms: start.elapsed().as_millis() as u64,
                detail: "Bị ngắt bởi người dùng".to_string(),
                interrupted_reason: Some(reason.to_string()),
            };
        }

        match condition {
            WaitCondition::WindowContains | WaitCondition::WindowActive => {
                if let Some(w) = get_active_window() {
                    if window_matches_needle(&w, &needle) {
                        return WaitOutcome {
                            satisfied: true,
                            elapsed_ms: start.elapsed().as_millis() as u64,
                            detail: format!(
                                "Cửa sổ foreground khớp: {} ({} / {})",
                                w.title, w.process_name, w.hwnd_hex
                            ),
                            interrupted_reason: None,
                        };
                    }
                }
            }
            WaitCondition::WindowExists => {
                let list = list_windows(if needle.is_empty() { None } else { Some(&needle) });
                if let Some(w) = list.first() {
                    return WaitOutcome {
                        satisfied: true,
                        elapsed_ms: start.elapsed().as_millis() as u64,
                        detail: format!(
                            "Cửa sổ tồn tại: {} ({} / {})",
                            w.title, w.process_name, w.hwnd_hex
                        ),
                        interrupted_reason: None,
                    };
                }
            }
            WaitCondition::UiaText => {
                let hwnd = opts.target_hwnd.or_else(|| get_active_window().map(|w| w.hwnd));
                if let Ok((matches, _)) =
                    find_hybrid(uia, &[], hwnd, capture_bounds, &needle, None, false)
                {
                    if let Some(first) = matches.first() {
                        return WaitOutcome {
                            satisfied: true,
                            elapsed_ms: start.elapsed().as_millis() as u64,
                            detail: format!("Tìm thấy UIA '{}' tại {:?}", first.text, first.center),
                            interrupted_reason: None,
                        };
                    }
                }
            }
            WaitCondition::UiaGone => {
                let hwnd = opts.target_hwnd.or_else(|| get_active_window().map(|w| w.hwnd));
                if let Ok((matches, _)) =
                    find_hybrid(uia, &[], hwnd, capture_bounds, &needle, None, false)
                {
                    if matches.is_empty() {
                        return WaitOutcome {
                            satisfied: true,
                            elapsed_ms: start.elapsed().as_millis() as u64,
                            detail: format!("Phần tử UIA '{}' đã biến mất", needle),
                            interrupted_reason: None,
                        };
                    }
                }
            }
            WaitCondition::UiaStable => {
                let hwnd = opts.target_hwnd.or_else(|| get_active_window().map(|w| w.hwnd));
                if let Some(h) = hwnd {
                    if let Some(cur_hash) = uia_tree_hash(uia, h) {
                        if Some(cur_hash) == last_uia_hash {
                            stable_ticks += 1;
                            let since = *stable_since.get_or_insert_with(Instant::now);
                            let quiet_ok = quiet_duration
                                .map(|q| since.elapsed() >= q)
                                .unwrap_or(true);
                            if stable_ticks >= required_ticks && quiet_ok {
                                return WaitOutcome {
                                    satisfied: true,
                                    elapsed_ms: start.elapsed().as_millis() as u64,
                                    detail: format!(
                                        "Cây UIA đã ổn định ({} ticks, {}ms)",
                                        stable_ticks,
                                        start.elapsed().as_millis()
                                    ),
                                    interrupted_reason: None,
                                };
                            }
                        } else {
                            last_uia_hash = Some(cur_hash);
                            stable_ticks = 1;
                            stable_since = Some(Instant::now());
                        }
                    }
                }
            }
            WaitCondition::OcrText => {
                if let Ok((matches, _)) =
                    find_hybrid(uia, &[], None, capture_bounds, &needle, None, true)
                {
                    if let Some(first) = matches.first() {
                        return WaitOutcome {
                            satisfied: true,
                            elapsed_ms: start.elapsed().as_millis() as u64,
                            detail: format!("Tìm thấy OCR '{}' tại {:?}", first.text, first.center),
                            interrupted_reason: None,
                        };
                    }
                }
            }
            WaitCondition::PixelChanged => {
                if let Ok(frame) = capture_rect(capture_bounds) {
                    if Some(frame.pixel_hash) != baseline_pixel_hash {
                        return WaitOutcome {
                            satisfied: true,
                            elapsed_ms: start.elapsed().as_millis() as u64,
                            detail: "Đã phát hiện thay đổi hình ảnh trong vùng theo dõi".to_string(),
                            interrupted_reason: None,
                        };
                    }
                }
            }
            WaitCondition::PixelSettled => {
                if let Ok(frame) = capture_rect(capture_bounds) {
                    if Some(frame.pixel_hash) == last_pixel_hash {
                        stable_ticks += 1;
                        let since = *stable_since.get_or_insert_with(Instant::now);
                        let quiet_ok = quiet_duration
                            .map(|q| since.elapsed() >= q)
                            .unwrap_or(true);
                        if stable_ticks >= required_ticks && quiet_ok {
                            return WaitOutcome {
                                satisfied: true,
                                elapsed_ms: start.elapsed().as_millis() as u64,
                                detail: format!(
                                    "Màn hình đã ổn định ({} ticks, {}ms)",
                                    stable_ticks,
                                    start.elapsed().as_millis()
                                ),
                                interrupted_reason: None,
                            };
                        }
                    } else {
                        last_pixel_hash = Some(frame.pixel_hash);
                        stable_ticks = 0;
                        stable_since = Some(Instant::now());
                    }
                }
            }
        }

        thread::sleep(interval);
    }

    WaitOutcome {
        satisfied: false,
        elapsed_ms: start.elapsed().as_millis() as u64,
        detail: format!(
            "Hết thời gian chờ ({}ms) cho điều kiện {:?}",
            timeout_clamped, condition
        ),
        interrupted_reason: None,
    }
}

/// Chờ settle siêu ngắn dùng cho batch `auto_settle=true` (không fail batch nếu quá giờ)
pub fn settle_briefly(uia: &UiaWorker, capture_bounds: Rect, target_hwnd: Option<isize>) -> bool {
    let out = wait_for_condition_ext(
        uia,
        WaitCondition::UiaStable,
        None,
        capture_bounds,
        WaitOptions {
            timeout_ms: 320,
            poll_ms: 65,
            quiet_ms: Some(110),
            stable_ticks: Some(2),
            target_hwnd,
        },
    );
    if out.satisfied {
        return true;
    }
    if out.interrupted_reason.is_some() {
        return false;
    }
    let px = wait_for_condition_ext(
        uia,
        WaitCondition::PixelSettled,
        None,
        capture_bounds,
        WaitOptions {
            timeout_ms: 180,
            poll_ms: 60,
            quiet_ms: Some(100),
            stable_ticks: Some(2),
            target_hwnd,
        },
    );
    px.satisfied
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wait_condition_serde_supports_all_s1_variants() {
        for raw in [
            "\"window_contains\"",
            "\"window_active\"",
            "\"window_exists\"",
            "\"uia_text\"",
            "\"uia_gone\"",
            "\"uia_stable\"",
            "\"ocr_text\"",
            "\"pixel_changed\"",
            "\"pixel_settled\"",
        ] {
            let parsed: WaitCondition =
                serde_json::from_str(raw).expect("Phải parse được mọi WaitCondition");
            let back = serde_json::to_string(&parsed).unwrap();
            assert_eq!(back, raw);
        }
    }
}
