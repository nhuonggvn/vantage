// Bộ thực thi chuỗi hành động tốc độ cao (1-25 bước/lệnh) tích hợp FrameFence, Dry-Run, Background UIA, Overlay và OWASP
use crate::executor::input::{
    MouseButton, click_physical, drag_physical, move_mouse_physical, press_key_chord,
    scroll_physical, type_unicode_text,
};
use crate::executor::wait::{WaitCondition, wait_for_condition};
use crate::geometry::{DisplayTopology, Rect};
use crate::os::{clipboard, window};
use crate::overlay::{OverlayHandle, OverlayShape};
use crate::perception::find_hybrid;
use crate::perception::uia::{UiNode, UiaWorker};
use crate::safety::guard::{RiskLevel, assess_ui_target, is_confirmed};
use crate::safety::watchdog;
use serde::{Deserialize, Serialize};
use std::thread;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FenceMode {
    #[default]
    Relaxed,
    Strict,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum BatchStep {
    ClickPoint {
        x: f64,
        y: f64,
        #[serde(default)]
        normalized: bool,
        #[serde(default)]
        monitor_index: Option<usize>,
        #[serde(default)]
        button: MouseButton,
        #[serde(default = "default_one")]
        count: u8,
        #[serde(default)]
        target_label: Option<String>,
    },
    ClickNode {
        node_id: u32,
        #[serde(default)]
        button: MouseButton,
        #[serde(default = "default_one")]
        count: u8,
        #[serde(default)]
        prefer_invoke: bool,
    },
    /// Tìm phần tử bằng UIA + WinRT OCR rồi bấm ngay trong 1 lượt MCP duy nhất (giảm 50% độ trễ)
    ClickQuery {
        query: String,
        #[serde(default)]
        role: Option<String>,
        #[serde(default = "default_true")]
        use_ocr: bool,
        #[serde(default)]
        monitor_index: Option<usize>,
        #[serde(default)]
        button: MouseButton,
        #[serde(default = "default_one")]
        count: u8,
    },
    /// Điền chữ trực tiếp vào ô nhập liệu qua UIA ValuePattern (không giật chuột ở chế độ background)
    SetNodeValue {
        node_id: u32,
        text: String,
        #[serde(default)]
        fallback_to_input: bool,
    },
    Move {
        x: f64,
        y: f64,
        #[serde(default)]
        normalized: bool,
        #[serde(default)]
        monitor_index: Option<usize>,
    },
    Drag {
        from_x: f64,
        from_y: f64,
        to_x: f64,
        to_y: f64,
        #[serde(default)]
        normalized: bool,
        #[serde(default)]
        monitor_index: Option<usize>,
        #[serde(default)]
        button: MouseButton,
        #[serde(default = "default_drag_steps")]
        steps: u32,
    },
    Scroll {
        x: f64,
        y: f64,
        delta: i32,
        #[serde(default)]
        normalized: bool,
        #[serde(default)]
        monitor_index: Option<usize>,
    },
    TypeText {
        text: String,
    },
    PressKey {
        chord: Vec<String>,
    },
    ClipboardPaste {
        text: String,
    },
    FocusWindow {
        target: String,
    },
    Wait {
        ms: u64,
    },
    WaitFor {
        condition: WaitCondition,
        #[serde(default)]
        target: Option<String>,
        #[serde(default = "default_wait_timeout")]
        timeout_ms: u64,
    },
}

fn default_one() -> u8 {
    1
}
fn default_true() -> bool {
    true
}
fn default_drag_steps() -> u32 {
    14
}
fn default_wait_timeout() -> u64 {
    3000
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FrameFence {
    pub frame_id: u64,
    pub expected_hwnd: Option<isize>,
    pub expected_topology_hash: Option<String>,
}

#[derive(Debug, Clone)]
pub struct BatchOptions<'a> {
    pub fence_mode: FenceMode,
    pub highlight: bool,
    pub dry_run: bool,
    pub background: bool,
    pub abort_on_mouse_move: bool,
    pub confirm_token: Option<&'a str>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BatchReport {
    pub status: String,
    pub completed_steps: usize,
    pub total_steps: usize,
    pub elapsed_ms: u64,
    pub error: Option<String>,
    pub interrupted_reason: Option<String>,
    pub logs: Vec<String>,
}

fn resolve_xy(
    topo: &DisplayTopology,
    x: f64,
    y: f64,
    normalized: bool,
    monitor_index: Option<usize>,
) -> (i32, i32) {
    if normalized {
        topo.normalized_to_physical(monitor_index, x, y)
    } else {
        (x.round() as i32, y.round() as i32)
    }
}

/// Chạy chế độ Dry-Run: kiểm tra OWASP + vẽ toàn bộ lộ trình màu hổ phách lên Overlay mà không gửi input thật
fn preview_dry_run(
    steps: &[BatchStep],
    topo: &DisplayTopology,
    cached_nodes: &[UiNode],
    uia: &UiaWorker,
    overlay: &OverlayHandle,
    opts: &BatchOptions<'_>,
) -> BatchReport {
    let start = Instant::now();
    let mut shapes: Vec<OverlayShape> = Vec::new();
    let mut logs: Vec<String> = Vec::with_capacity(steps.len());
    let amber = Some("#ffb300".to_string());

    for (idx, step) in steps.iter().enumerate() {
        match step {
            BatchStep::ClickPoint {
                x,
                y,
                normalized,
                monitor_index,
                target_label,
                ..
            } => {
                if let Some(lbl) = target_label {
                    let verdict = assess_ui_target(lbl);
                    if verdict.level != RiskLevel::Safe && !is_confirmed(opts.confirm_token) {
                        return BatchReport {
                            status: "dry_run_blocked".to_string(),
                            completed_steps: idx,
                            total_steps: steps.len(),
                            elapsed_ms: start.elapsed().as_millis() as u64,
                            error: verdict.reason,
                            interrupted_reason: None,
                            logs,
                        };
                    }
                }
                let (px, py) = resolve_xy(topo, *x, *y, *normalized, *monitor_index);
                shapes.push(OverlayShape::Circle {
                    x: px,
                    y: py,
                    radius: 16.0,
                    color: amber.clone(),
                });
                shapes.push(OverlayShape::Crosshair {
                    x: px,
                    y: py,
                    color: amber.clone(),
                });
                logs.push(format!("[dry-run] click_point({}, {})", px, py));
            }
            BatchStep::ClickNode { node_id, .. } => {
                let Some(node) = cached_nodes.iter().find(|n| n.id == *node_id) else {
                    return BatchReport {
                        status: "dry_run_failed".to_string(),
                        completed_steps: idx,
                        total_steps: steps.len(),
                        elapsed_ms: start.elapsed().as_millis() as u64,
                        error: Some(format!("Không tìm thấy node_id={} trong snapshot hiện tại", node_id)),
                        interrupted_reason: None,
                        logs,
                    };
                };
                let verdict = assess_ui_target(&node.name);
                if verdict.level != RiskLevel::Safe && !is_confirmed(opts.confirm_token) {
                    return BatchReport {
                        status: "dry_run_blocked".to_string(),
                        completed_steps: idx,
                        total_steps: steps.len(),
                        elapsed_ms: start.elapsed().as_millis() as u64,
                        error: verdict.reason,
                        interrupted_reason: None,
                        logs,
                    };
                }
                shapes.push(OverlayShape::Box {
                    bounds: node.bounds,
                    color: amber.clone(),
                });
                let (cx, cy) = node.bounds.center();
                logs.push(format!(
                    "[dry-run] click_node(#{} '{}' @ {},{})",
                    node_id, node.name, cx, cy
                ));
            }
            BatchStep::ClickQuery {
                query,
                role,
                use_ocr,
                monitor_index,
                ..
            } => {
                let verdict = assess_ui_target(query);
                if verdict.level != RiskLevel::Safe && !is_confirmed(opts.confirm_token) {
                    return BatchReport {
                        status: "dry_run_blocked".to_string(),
                        completed_steps: idx,
                        total_steps: steps.len(),
                        elapsed_ms: start.elapsed().as_millis() as u64,
                        error: verdict.reason,
                        interrupted_reason: None,
                        logs,
                    };
                }
                let bounds = topo
                    .monitor_by_index(*monitor_index)
                    .map(|m| m.bounds)
                    .unwrap_or(topo.virtual_bounds);
                let active_hwnd = window::get_active_window().map(|w| w.hwnd);
                match find_hybrid(uia, cached_nodes, active_hwnd, bounds, query, role.as_deref(), *use_ocr) {
                    Ok((matches, _)) if !matches.is_empty() => {
                        let top = &matches[0];
                        shapes.push(OverlayShape::Box {
                            bounds: top.bounds,
                            color: amber.clone(),
                        });
                        logs.push(format!(
                            "[dry-run] click_query('{}' -> {} '{}' @ {:?})",
                            query, top.source, top.text, top.center
                        ));
                    }
                    Ok(_) => {
                        return BatchReport {
                            status: "dry_run_failed".to_string(),
                            completed_steps: idx,
                            total_steps: steps.len(),
                            elapsed_ms: start.elapsed().as_millis() as u64,
                            error: Some(format!("Không tìm thấy mục tiêu khớp '{}'", query)),
                            interrupted_reason: None,
                            logs,
                        };
                    }
                    Err(e) => {
                        return BatchReport {
                            status: "dry_run_failed".to_string(),
                            completed_steps: idx,
                            total_steps: steps.len(),
                            elapsed_ms: start.elapsed().as_millis() as u64,
                            error: Some(e),
                            interrupted_reason: None,
                            logs,
                        };
                    }
                }
            }
            BatchStep::SetNodeValue { node_id, text, .. } => {
                let Some(node) = cached_nodes.iter().find(|n| n.id == *node_id) else {
                    return BatchReport {
                        status: "dry_run_failed".to_string(),
                        completed_steps: idx,
                        total_steps: steps.len(),
                        elapsed_ms: start.elapsed().as_millis() as u64,
                        error: Some(format!("Không tìm thấy node_id={} trong snapshot hiện tại", node_id)),
                        interrupted_reason: None,
                        logs,
                    };
                };
                shapes.push(OverlayShape::Box {
                    bounds: node.bounds,
                    color: amber.clone(),
                });
                logs.push(format!(
                    "[dry-run] set_node_value(#{} '{}', {} chars)",
                    node_id,
                    node.name,
                    text.chars().count()
                ));
            }
            BatchStep::Drag {
                from_x,
                from_y,
                to_x,
                to_y,
                normalized,
                monitor_index,
                ..
            } => {
                let (sx, sy) = resolve_xy(topo, *from_x, *from_y, *normalized, *monitor_index);
                let (ex, ey) = resolve_xy(topo, *to_x, *to_y, *normalized, *monitor_index);
                shapes.push(OverlayShape::Box {
                    bounds: Rect {
                        x: sx.min(ex),
                        y: sy.min(ey),
                        width: (ex - sx).abs().max(8),
                        height: (ey - sy).abs().max(8),
                    },
                    color: amber.clone(),
                });
                logs.push(format!("[dry-run] drag({},{})->({},{})", sx, sy, ex, ey));
            }
            BatchStep::Move {
                x,
                y,
                normalized,
                monitor_index,
            } => {
                let (px, py) = resolve_xy(topo, *x, *y, *normalized, *monitor_index);
                shapes.push(OverlayShape::Crosshair {
                    x: px,
                    y: py,
                    color: amber.clone(),
                });
                logs.push(format!("[dry-run] move({}, {})", px, py));
            }
            BatchStep::Scroll {
                x,
                y,
                delta,
                normalized,
                monitor_index,
            } => {
                let (px, py) = resolve_xy(topo, *x, *y, *normalized, *monitor_index);
                logs.push(format!("[dry-run] scroll({}, {} delta={})", px, py, delta));
            }
            BatchStep::TypeText { text } => {
                logs.push(format!("[dry-run] type_text({} chars)", text.chars().count()));
            }
            BatchStep::PressKey { chord } => {
                logs.push(format!("[dry-run] press_key({:?})", chord));
            }
            BatchStep::ClipboardPaste { text } => {
                logs.push(format!("[dry-run] clipboard_paste({} chars)", text.chars().count()));
            }
            BatchStep::FocusWindow { target } => {
                logs.push(format!("[dry-run] focus_window('{}')", target));
            }
            BatchStep::Wait { ms } => {
                logs.push(format!("[dry-run] wait({}ms)", ms));
            }
            BatchStep::WaitFor {
                condition,
                target,
                timeout_ms,
            } => {
                logs.push(format!(
                    "[dry-run] wait_for({:?}, {:?}, {}ms)",
                    condition, target, timeout_ms
                ));
            }
        }
    }

    if opts.highlight && !shapes.is_empty() {
        overlay.draw(topo.virtual_bounds, shapes, 2500);
    }

    BatchReport {
        status: "dry_run_preview".to_string(),
        completed_steps: steps.len(),
        total_steps: steps.len(),
        elapsed_ms: start.elapsed().as_millis() as u64,
        error: None,
        interrupted_reason: None,
        logs,
    }
}

/// Thực thi chuỗi tối đa 25 bước liên tiếp với tốc độ cao và đầy đủ hàng rào bảo vệ
pub fn execute_batch(
    steps: &[BatchStep],
    topo: &DisplayTopology,
    cached_nodes: &[UiNode],
    uia: &UiaWorker,
    overlay: &OverlayHandle,
    fence: Option<&FrameFence>,
    opts: &BatchOptions<'_>,
) -> BatchReport {
    let start = Instant::now();
    if steps.is_empty() || steps.len() > 25 {
        return BatchReport {
            status: "rejected".to_string(),
            completed_steps: 0,
            total_steps: steps.len(),
            elapsed_ms: 0,
            error: Some("act_batch yêu cầu từ 1 đến 25 bước".to_string()),
            interrupted_reason: None,
            logs: Vec::new(),
        };
    }

    // Kiểm tra topology hash của DisplayFrameFence trước cả dry-run
    if let Some(f) = fence {
        if let Some(ref exp_hash) = f.expected_topology_hash {
            if exp_hash != &topo.topology_hash {
                return BatchReport {
                    status: "stale_fence".to_string(),
                    completed_steps: 0,
                    total_steps: steps.len(),
                    elapsed_ms: 0,
                    error: Some(
                        "Bố cục màn hình/DPI đã thay đổi so với frame_id trước. Hãy observe lại."
                            .to_string(),
                    ),
                    interrupted_reason: None,
                    logs: Vec::new(),
                };
            }
        }
    }

    if opts.dry_run {
        return preview_dry_run(steps, topo, cached_nodes, uia, overlay, opts);
    }

    // Chuẩn Skydive: chỉ chặn bắt đầu batch mới khi người dùng đã bấm Double-Esc khóa cứng
    if let Some(reason) = watchdog::check_session_killed() {
        return BatchReport {
            status: "blocked_by_kill_switch".to_string(),
            completed_steps: 0,
            total_steps: steps.len(),
            elapsed_ms: 0,
            error: Some(format!(
                "Hệ thống đang tạm khóa ({}). Gọi safety_control(action=\"reset\") sau khi người dùng sẵn sàng.",
                reason
            )),
            interrupted_reason: Some(reason.to_string()),
            logs: Vec::new(),
        };
    }

    let canvas: Rect = topo.virtual_bounds;
    let mut logs = Vec::with_capacity(steps.len());
    let mut completed = 0usize;
    let mut current_expected_hwnd = fence.and_then(|f| f.expected_hwnd);

    watchdog::begin_batch_guard(opts.abort_on_mouse_move);

    for (idx, step) in steps.iter().enumerate() {
        // Kiểm tra ngắt tức thì từ Double-Esc hoặc người dùng chạm chuột/phím
        if let Some(reason) = watchdog::check_interrupted() {
            watchdog::end_batch_guard();
            return BatchReport {
                status: "interrupted".to_string(),
                completed_steps: completed,
                total_steps: steps.len(),
                elapsed_ms: start.elapsed().as_millis() as u64,
                error: Some(format!("Dừng khẩn cấp tại bước {}: {}", idx + 1, reason)),
                interrupted_reason: Some(reason.to_string()),
                logs,
            };
        }

        // Trong chế độ strict, kiểm tra cửa sổ foreground không bị nhảy đột ngột
        if opts.fence_mode == FenceMode::Strict && !opts.background {
            if let Some(exp_hwnd) = current_expected_hwnd {
                if !matches!(step, BatchStep::FocusWindow { .. }) {
                    if let Some(fg) = window::get_active_window() {
                        if fg.hwnd != exp_hwnd {
                            watchdog::end_batch_guard();
                            return BatchReport {
                                status: "stale_fence".to_string(),
                                completed_steps: completed,
                                total_steps: steps.len(),
                                elapsed_ms: start.elapsed().as_millis() as u64,
                                error: Some(format!(
                                    "DisplayFrameFence (strict): Cửa sổ foreground đổi sang '{}' ({}) tại bước {}",
                                    fg.title,
                                    fg.hwnd_hex,
                                    idx + 1
                                )),
                                interrupted_reason: None,
                                logs,
                            };
                        }
                    }
                }
            }
        }

        let step_result: Result<String, String> = match step {
            BatchStep::ClickPoint {
                x,
                y,
                normalized,
                monitor_index,
                button,
                count,
                target_label,
            } => {
                if let Some(lbl) = target_label {
                    let verdict = assess_ui_target(lbl);
                    if verdict.level != RiskLevel::Safe && !is_confirmed(opts.confirm_token) {
                        Err(verdict
                            .reason
                            .unwrap_or_else(|| "Bị chặn bởi OWASP LLM06".to_string()))
                    } else if opts.background {
                        let (px, py) = resolve_xy(topo, *x, *y, *normalized, *monitor_index);
                        if opts.highlight {
                            overlay.flash_point(canvas, px, py);
                        }
                        match uia.try_invoke_at_point(px, py) {
                            Ok(true) => Ok(format!("bg_invoke_point({}, {})", px, py)),
                            _ => Err(format!(
                                "Chế độ background: điểm ({},{}) không hỗ trợ UIA InvokePattern (tắt background=false nếu cho phép di chuột)",
                                px, py
                            )),
                        }
                    } else {
                        let (px, py) = resolve_xy(topo, *x, *y, *normalized, *monitor_index);
                        if opts.highlight {
                            overlay.flash_point(canvas, px, py);
                        }
                        click_physical(topo, px, py, *button, *count)
                            .map(|_| format!("click_point({}, {})", px, py))
                    }
                } else {
                    let (px, py) = resolve_xy(topo, *x, *y, *normalized, *monitor_index);
                    if opts.highlight {
                        overlay.flash_point(canvas, px, py);
                    }
                    if opts.background {
                        match uia.try_invoke_at_point(px, py) {
                            Ok(true) => Ok(format!("bg_invoke_point({}, {})", px, py)),
                            _ => Err(format!(
                                "Chế độ background: điểm ({},{}) không hỗ trợ UIA InvokePattern",
                                px, py
                            )),
                        }
                    } else {
                        click_physical(topo, px, py, *button, *count)
                            .map(|_| format!("click_point({}, {})", px, py))
                    }
                }
            }
            BatchStep::ClickNode {
                node_id,
                button,
                count,
                prefer_invoke,
            } => {
                if let Some(node) = cached_nodes.iter().find(|n| n.id == *node_id) {
                    let verdict = assess_ui_target(&node.name);
                    if verdict.level != RiskLevel::Safe && !is_confirmed(opts.confirm_token) {
                        Err(verdict
                            .reason
                            .unwrap_or_else(|| "Bị chặn bởi OWASP LLM06".to_string()))
                    } else {
                        let (cx, cy) = node.bounds.center();
                        if opts.highlight {
                            overlay.flash_box(canvas, node.bounds);
                        }
                        let try_invoke = *prefer_invoke || opts.background;
                        let mut invoked = false;
                        if try_invoke && *count == 1 && matches!(button, MouseButton::Left) {
                            invoked = uia.try_invoke_at_point(cx, cy).unwrap_or(false);
                        }
                        if invoked {
                            Ok(format!("invoke_node(#{} '{}')", node_id, node.name))
                        } else if opts.background {
                            Err(format!(
                                "Chế độ background: node #{} '{}' không hỗ trợ UIA InvokePattern (tắt background=false để dùng chuột)",
                                node_id, node.name
                            ))
                        } else {
                            click_physical(topo, cx, cy, *button, *count).map(|_| {
                                format!("click_node(#{} '{}' @ {},{})", node_id, node.name, cx, cy)
                            })
                        }
                    }
                } else {
                    Err(format!(
                        "Không tìm thấy node_id={} trong snapshot hiện tại. Hãy gọi desktop_observe hoặc desktop_find.",
                        node_id
                    ))
                }
            }
            BatchStep::ClickQuery {
                query,
                role,
                use_ocr,
                monitor_index,
                button,
                count,
            } => {
                let q_verdict = assess_ui_target(query);
                if q_verdict.level != RiskLevel::Safe && !is_confirmed(opts.confirm_token) {
                    Err(q_verdict
                        .reason
                        .unwrap_or_else(|| "Bị chặn bởi OWASP LLM06".to_string()))
                } else {
                    let bounds = topo
                        .monitor_by_index(*monitor_index)
                        .map(|m| m.bounds)
                        .unwrap_or(topo.virtual_bounds);
                    let active_hwnd = window::get_active_window().map(|w| w.hwnd);
                    // Quét mới trực tiếp trên cửa sổ active để luôn trúng phần tử sau các bước trước đó
                    match find_hybrid(uia, &[], active_hwnd, bounds, query, role.as_deref(), *use_ocr) {
                        Ok((matches, _)) if !matches.is_empty() => {
                            let top = &matches[0];
                            let t_verdict = assess_ui_target(&top.text);
                            if t_verdict.level != RiskLevel::Safe && !is_confirmed(opts.confirm_token) {
                                Err(t_verdict
                                    .reason
                                    .unwrap_or_else(|| "Bị chặn bởi OWASP LLM06".to_string()))
                            } else {
                                let [cx, cy] = top.center;
                                if opts.highlight {
                                    overlay.flash_box(canvas, top.bounds);
                                }
                                if opts.background {
                                    match uia.try_invoke_at_point(cx, cy) {
                                        Ok(true) => Ok(format!(
                                            "bg_click_query('{}' -> {} '{}' @ {},{})",
                                            query, top.source, top.text, cx, cy
                                        )),
                                        _ => Err(format!(
                                            "Chế độ background: '{}' không hỗ trợ UIA InvokePattern",
                                            top.text
                                        )),
                                    }
                                } else {
                                    click_physical(topo, cx, cy, *button, *count).map(|_| {
                                        format!(
                                            "click_query('{}' -> {} '{}' @ {},{})",
                                            query, top.source, top.text, cx, cy
                                        )
                                    })
                                }
                            }
                        }
                        Ok(_) => Err(format!("click_query không tìm thấy mục tiêu khớp '{}'", query)),
                        Err(e) => Err(e),
                    }
                }
            }
            BatchStep::SetNodeValue {
                node_id,
                text,
                fallback_to_input,
            } => {
                if let Some(node) = cached_nodes.iter().find(|n| n.id == *node_id) {
                    let (cx, cy) = node.bounds.center();
                    if opts.highlight {
                        overlay.flash_box(canvas, node.bounds);
                    }
                    match uia.try_set_value_at_point(cx, cy, text.clone()) {
                        Ok(true) => Ok(format!(
                            "set_node_value(#{} '{}', {} chars via UIA)",
                            node_id,
                            node.name,
                            text.chars().count()
                        )),
                        _ if *fallback_to_input && !opts.background => {
                            click_physical(topo, cx, cy, MouseButton::Left, 1)
                                .and_then(|_| press_key_chord(&["Ctrl".to_string(), "a".to_string()]))
                                .and_then(|_| type_unicode_text(text))
                                .map(|_| {
                                    format!(
                                        "set_node_value(#{} '{}', {} chars via input fallback)",
                                        node_id,
                                        node.name,
                                        text.chars().count()
                                    )
                                })
                        }
                        _ => Err(format!(
                            "Node #{} '{}' không hỗ trợ UIA ValuePattern (đặt fallback_to_input=true và background=false để gõ trực tiếp)",
                            node_id, node.name
                        )),
                    }
                } else {
                    Err(format!(
                        "Không tìm thấy node_id={} trong snapshot hiện tại",
                        node_id
                    ))
                }
            }
            BatchStep::Move {
                x,
                y,
                normalized,
                monitor_index,
            } => {
                let (px, py) = resolve_xy(topo, *x, *y, *normalized, *monitor_index);
                move_mouse_physical(topo, px, py).map(|_| format!("move({}, {})", px, py))
            }
            BatchStep::Drag {
                from_x,
                from_y,
                to_x,
                to_y,
                normalized,
                monitor_index,
                button,
                steps: drag_steps,
            } => {
                let (sx, sy) = resolve_xy(topo, *from_x, *from_y, *normalized, *monitor_index);
                let (ex, ey) = resolve_xy(topo, *to_x, *to_y, *normalized, *monitor_index);
                if opts.highlight {
                    overlay.flash_box(
                        canvas,
                        Rect {
                            x: sx.min(ex),
                            y: sy.min(ey),
                            width: (ex - sx).abs().max(8),
                            height: (ey - sy).abs().max(8),
                        },
                    );
                }
                drag_physical(topo, sx, sy, ex, ey, *button, *drag_steps)
                    .map(|_| format!("drag({},{})->({},{})", sx, sy, ex, ey))
            }
            BatchStep::Scroll {
                x,
                y,
                delta,
                normalized,
                monitor_index,
            } => {
                let (px, py) = resolve_xy(topo, *x, *y, *normalized, *monitor_index);
                scroll_physical(topo, px, py, *delta)
                    .map(|_| format!("scroll({}, {} delta={})", px, py, delta))
            }
            BatchStep::TypeText { text } => {
                type_unicode_text(text).map(|_| format!("type_text({} chars)", text.chars().count()))
            }
            BatchStep::PressKey { chord } => {
                press_key_chord(chord).map(|_| format!("press_key({:?})", chord))
            }
            BatchStep::ClipboardPaste { text } => clipboard::write_text(text).and_then(|n| {
                thread::sleep(Duration::from_millis(20));
                press_key_chord(&["Ctrl".to_string(), "v".to_string()])
                    .map(|_| format!("clipboard_paste({} chars)", n))
            }),
            BatchStep::FocusWindow { target } => match window::resolve_hwnd(target) {
                Some(win) => window::focus_window(win.hwnd).map(|w| {
                    current_expected_hwnd = Some(w.hwnd);
                    thread::sleep(Duration::from_millis(60));
                    format!("focus_window('{}')", w.title)
                }),
                None => Err(format!("Không tìm thấy cửa sổ khớp '{}'", target)),
            },
            BatchStep::Wait { ms } => {
                let capped = (*ms).min(5000);
                thread::sleep(Duration::from_millis(capped));
                Ok(format!("wait({}ms)", capped))
            }
            BatchStep::WaitFor {
                condition,
                target,
                timeout_ms,
            } => {
                let bounds = topo.primary().map(|m| m.bounds).unwrap_or(topo.virtual_bounds);
                let out = wait_for_condition(
                    uia,
                    condition.clone(),
                    target.as_deref(),
                    bounds,
                    *timeout_ms,
                    80,
                );
                if let Some(reason) = out.interrupted_reason {
                    Err(format!("interrupted: {}", reason))
                } else if out.satisfied {
                    Ok(format!("wait_for OK ({}ms): {}", out.elapsed_ms, out.detail))
                } else {
                    Err(out.detail)
                }
            }
        };

        match step_result {
            Ok(msg) => {
                completed += 1;
                logs.push(msg);
            }
            Err(err) => {
                watchdog::end_batch_guard();
                return BatchReport {
                    status: "failed".to_string(),
                    completed_steps: completed,
                    total_steps: steps.len(),
                    elapsed_ms: start.elapsed().as_millis() as u64,
                    error: Some(format!("Lỗi tại bước {}: {}", idx + 1, err)),
                    interrupted_reason: watchdog::check_interrupted().map(|s| s.to_string()),
                    logs,
                };
            }
        }
    }

    watchdog::end_batch_guard();

    BatchReport {
        status: "completed".to_string(),
        completed_steps: completed,
        total_steps: steps.len(),
        elapsed_ms: start.elapsed().as_millis() as u64,
        error: None,
        interrupted_reason: None,
        logs,
    }
}
