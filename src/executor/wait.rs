// Module chờ có điều kiện thông minh (UIA text / OCR text / Window active / Pixel changed / Pixel settled)
use crate::capture::capture_rect;
use crate::geometry::Rect;
use crate::os::window::get_active_window;
use crate::perception::find_hybrid;
use crate::perception::uia::UiaWorker;
use crate::safety::watchdog;
use serde::{Deserialize, Serialize};
use std::thread;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WaitCondition {
    WindowContains,
    UiaText,
    OcrText,
    PixelChanged,
    PixelSettled,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WaitOutcome {
    pub satisfied: bool,
    pub elapsed_ms: u64,
    pub detail: String,
    pub interrupted_reason: Option<String>,
}

pub fn wait_for_condition(
    uia: &UiaWorker,
    condition: WaitCondition,
    target: Option<&str>,
    capture_bounds: Rect,
    timeout_ms: u64,
    poll_ms: u64,
) -> WaitOutcome {
    let start = Instant::now();
    let deadline = start + Duration::from_millis(timeout_ms.clamp(100, 15_000));
    let interval = Duration::from_millis(poll_ms.clamp(40, 500));
    let needle = target.unwrap_or("").trim().to_lowercase();

    let baseline_hash = match condition {
        WaitCondition::PixelChanged | WaitCondition::PixelSettled => {
            capture_rect(capture_bounds).ok().map(|f| f.pixel_hash)
        }
        _ => None,
    };
    let mut last_hash = baseline_hash;
    let mut stable_ticks: u32 = 0;

    while Instant::now() < deadline {
        if let Some(reason) = watchdog::check_interrupted() {
            return WaitOutcome {
                satisfied: false,
                elapsed_ms: start.elapsed().as_millis() as u64,
                detail: "Bị ngắt bởi người dùng".to_string(),
                interrupted_reason: Some(reason.to_string()),
            };
        }

        match condition {
            WaitCondition::WindowContains => {
                if let Some(w) = get_active_window() {
                    if w.title.to_lowercase().contains(&needle)
                        || w.process_name.to_lowercase().contains(&needle)
                    {
                        return WaitOutcome {
                            satisfied: true,
                            elapsed_ms: start.elapsed().as_millis() as u64,
                            detail: format!("Cửa sổ đang mở: {} ({})", w.title, w.process_name),
                            interrupted_reason: None,
                        };
                    }
                }
            }
            WaitCondition::UiaText => {
                let hwnd = get_active_window().map(|w| w.hwnd);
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
                    if Some(frame.pixel_hash) != baseline_hash {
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
                    if Some(frame.pixel_hash) == last_hash {
                        stable_ticks += 1;
                        if stable_ticks >= 2 {
                            return WaitOutcome {
                                satisfied: true,
                                elapsed_ms: start.elapsed().as_millis() as u64,
                                detail: "Màn hình đã ổn định sau khi tải".to_string(),
                                interrupted_reason: None,
                            };
                        }
                    } else {
                        stable_ticks = 0;
                        last_hash = Some(frame.pixel_hash);
                    }
                }
            }
        }

        thread::sleep(interval);
    }

    WaitOutcome {
        satisfied: false,
        elapsed_ms: start.elapsed().as_millis() as u64,
        detail: format!("Hết thời gian chờ ({}ms) cho điều kiện {:?}", timeout_ms, condition),
        interrupted_reason: None,
    }
}
