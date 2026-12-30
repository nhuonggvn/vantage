// Bộ thực thi chuỗi hành động tốc độ cao (1-25 bước/lệnh) tích hợp FrameFence, Hit-Test, Act->Verify, Dry-Run, Background UIA, Overlay và OWASP
use crate::capture::capture_rect;
use crate::executor::input::{
    MouseButton, click_physical, drag_physical, move_mouse_physical, press_key_chord,
    scroll_physical, type_unicode_text,
};
use crate::executor::wait::{WaitCondition, wait_for_condition};
use crate::geometry::{DisplayTopology, Rect};
use crate::os::{clipboard, window};
use crate::overlay::{OverlayHandle, OverlayShape};
use crate::perception::uia::{UiNode, UiaWorker};
use crate::perception::{
    FindScope, FoundMatch, find_scoped, is_same_visual_element, score_text_match,
};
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

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ClickAnchor {
    #[default]
    Center,
    Left,
    Right,
    Top,
    Bottom,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct NodeTarget {
    #[serde(default)]
    pub role: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub index: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct VerifyExpect {
    #[serde(default)]
    pub uia_changed: Option<bool>,
    #[serde(default)]
    pub pixel_changed: Option<bool>,
    #[serde(default)]
    pub text_appeared: Option<String>,
    #[serde(default)]
    pub window_title_contains: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OccludedBy {
    pub hwnd: isize,
    pub hwnd_hex: String,
    pub title: String,
    pub process: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StepReport {
    pub index: usize,
    pub op: String,
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub verified: Option<bool>,
    pub elapsed_ms: u64,
    pub detail: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub occluded_by: Option<OccludedBy>,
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
        #[serde(default)]
        check_occlusion: Option<bool>,
    },
    ClickNode {
        #[serde(default)]
        node_id: Option<u32>,
        #[serde(rename = "ref", default)]
        element_ref: Option<String>,
        #[serde(default)]
        target: Option<NodeTarget>,
        #[serde(default)]
        anchor: ClickAnchor,
        #[serde(default = "default_true")]
        auto_rescan: bool,
        #[serde(default)]
        button: MouseButton,
        #[serde(default = "default_one")]
        count: u8,
        #[serde(default)]
        prefer_invoke: bool,
    },
    /// Tìm phần tử bằng UIA + WinRT OCR (hỗ trợ xuyên cửa sổ) rồi bấm ngay trong 1 lượt MCP duy nhất
    ClickQuery {
        query: String,
        #[serde(default)]
        role: Option<String>,
        #[serde(default)]
        scope: FindScope,
        #[serde(default)]
        target_window: Option<String>,
        #[serde(default)]
        auto_focus: bool,
        #[serde(default = "default_true")]
        use_ocr: bool,
        #[serde(default)]
        monitor_index: Option<usize>,
        #[serde(default)]
        anchor: ClickAnchor,
        #[serde(default = "default_min_score")]
        min_score: u32,
        #[serde(default)]
        allow_ambiguous: bool,
        #[serde(default)]
        retries: u8,
        #[serde(default)]
        button: MouseButton,
        #[serde(default = "default_one")]
        count: u8,
    },
    /// Điền chữ trực tiếp vào ô nhập liệu qua UIA ValuePattern (không giật chuột ở chế độ background)
    SetNodeValue {
        #[serde(default)]
        node_id: Option<u32>,
        #[serde(rename = "ref", default)]
        element_ref: Option<String>,
        #[serde(default)]
        target: Option<NodeTarget>,
        #[serde(default = "default_true")]
        auto_rescan: bool,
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

impl BatchStep {
    pub fn op_name(&self) -> &'static str {
        match self {
            BatchStep::ClickPoint { .. } => "click_point",
            BatchStep::ClickNode { .. } => "click_node",
            BatchStep::ClickQuery { .. } => "click_query",
            BatchStep::SetNodeValue { .. } => "set_node_value",
            BatchStep::Move { .. } => "move",
            BatchStep::Drag { .. } => "drag",
            BatchStep::Scroll { .. } => "scroll",
            BatchStep::TypeText { .. } => "type_text",
            BatchStep::PressKey { .. } => "press_key",
            BatchStep::ClipboardPaste { .. } => "clipboard_paste",
            BatchStep::FocusWindow { .. } => "focus_window",
            BatchStep::Wait { .. } => "wait",
            BatchStep::WaitFor { .. } => "wait_for",
        }
    }
}

fn default_one() -> u8 {
    1
}
fn default_true() -> bool {
    true
}
fn default_min_score() -> u32 {
    70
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
    pub verify: bool,
    pub require_verify: bool,
    pub trace: bool,
    pub expect: Option<VerifyExpect>,
    pub confirm_token: Option<&'a str>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BatchReport {
    pub status: String,
    pub completed_steps: usize,
    pub total_steps: usize,
    pub elapsed_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub verified: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub interrupted_reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub occluded_by: Option<OccludedBy>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ambiguous: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub candidates: Option<Vec<FoundMatch>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_actions: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub steps: Option<Vec<StepReport>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub logs: Option<Vec<String>>,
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

/// Tính tọa độ điểm bấm theo neo tương đối trên khung hình chữ nhật của phần tử
pub fn compute_anchor_point(bounds: Rect, anchor: ClickAnchor) -> (i32, i32) {
    let (cx, cy) = bounds.center();
    let pad_x = (bounds.width / 5).clamp(2, 14);
    let pad_y = (bounds.height / 5).clamp(2, 14);
    match anchor {
        ClickAnchor::Center => (cx, cy),
        ClickAnchor::Left => (bounds.x + pad_x, cy),
        ClickAnchor::Right => ((bounds.x + bounds.width - pad_x).max(bounds.x), cy),
        ClickAnchor::Top => (cx, bounds.y + pad_y),
        ClickAnchor::Bottom => (cx, (bounds.y + bounds.height - pad_y).max(bounds.y)),
    }
}

/// Kiểm tra biên vùng hiển thị vật lý và hit-test WindowFromPoint chống bấm đâm xuyên sang cửa sổ đang che
fn validate_click_target(
    topo: &DisplayTopology,
    px: i32,
    py: i32,
    expected_hwnd: Option<isize>,
    check_occlusion: bool,
) -> Result<(), (String, Option<OccludedBy>)> {
    if !topo.virtual_bounds.contains(px, py) {
        return Err((
            format!(
                "Tọa độ ({}, {}) nằm ngoài vùng hiển thị khả dụng ({},{},{}x{})",
                px,
                py,
                topo.virtual_bounds.x,
                topo.virtual_bounds.y,
                topo.virtual_bounds.width,
                topo.virtual_bounds.height
            ),
            None,
        ));
    }

    if check_occlusion {
        if let Some(exp_hwnd) = expected_hwnd {
            if let Some(hit_win) = window::window_at_point(px, py) {
                // Chỉ cho phép chính cửa sổ đích hoặc popup/menu không phải modal của cửa sổ đó
                if !window::is_allowed_overlay_or_popup(hit_win.hwnd, exp_hwnd) {
                    let occ = OccludedBy {
                        hwnd: hit_win.hwnd,
                        hwnd_hex: hit_win.hwnd_hex.clone(),
                        title: hit_win.title.clone(),
                        process: hit_win.process_name.clone(),
                    };
                    return Err((
                        format!(
                            "Điểm ({}, {}) đang bị cửa sổ khác che: '{}' ({} / {})",
                            px, py, hit_win.title, hit_win.process_name, hit_win.hwnd_hex
                        ),
                        Some(occ),
                    ));
                }
            }
        }
    }

    Ok(())
}

/// Kiểm tra độ mơ hồ của kết quả click_query (margin < 5 điểm và không trùng vùng IoU/containment)
pub fn evaluate_ambiguity(
    matches: &[FoundMatch],
    min_score: u32,
    allow_ambiguous: bool,
) -> Option<String> {
    let top = matches.first()?;
    if top.score < min_score {
        return Some(format!(
            "Độ khớp cao nhất chỉ đạt {}/100 (thấp hơn ngưỡng min_score={}) cho '{}'",
            top.score, min_score, top.text
        ));
    }
    if !allow_ambiguous && matches.len() >= 2 {
        let second = &matches[1];
        if !is_same_visual_element(top, second)
            && top.score < 98
            && top.score.saturating_sub(second.score) < 5
        {
            return Some(format!(
                "Có nhiều phần tử khớp gần bằng nhau: '{}' ({}) vs '{}' ({})",
                top.text, top.score, second.text, second.score
            ));
        }
    }
    None
}

/// Tìm phần tử UI theo ref ổn định, node_id hoặc bộ lọc ngữ nghĩa target{role, name, index}
pub fn resolve_node_in_slice<'a>(
    nodes: &'a [UiNode],
    node_id: Option<u32>,
    element_ref: Option<&str>,
    target: Option<&NodeTarget>,
) -> Option<&'a UiNode> {
    if let Some(r) = element_ref.map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(found) = nodes.iter().find(|n| n.stable_ref == r) {
            return Some(found);
        }
    }
    if let Some(id) = node_id {
        if let Some(found) = nodes.iter().find(|n| n.id == id) {
            return Some(found);
        }
    }
    if let Some(tgt) = target {
        let role_l = tgt.role.as_deref().map(|s| s.trim().to_lowercase());
        let name_q = tgt.name.as_deref().map(str::trim).filter(|s| !s.is_empty());
        let mut matched: Vec<(&UiNode, u32)> = nodes
            .iter()
            .filter_map(|n| {
                if let Some(ref rl) = role_l {
                    if n.role.to_lowercase() != *rl {
                        return None;
                    }
                }
                let score = match name_q {
                    Some(q) => score_text_match(&n.name, q).max(score_text_match(&n.automation_id, q)),
                    None => 80,
                };
                if score > 0 {
                    Some((n, score))
                } else {
                    None
                }
            })
            .collect();
        matched.sort_by(|a, b| b.1.cmp(&a.1));
        let idx = tgt.index.unwrap_or(0);
        if let Some((node, _)) = matched.get(idx) {
            return Some(*node);
        }
    }
    None
}

/// Tìm và tự động quét lại (auto_rescan) khi node_id bị stale hoặc giao diện vừa thay đổi nhẹ
fn resolve_node_with_rescan(
    uia: &UiaWorker,
    cached_nodes: &[UiNode],
    expected_hwnd: Option<isize>,
    node_id: Option<u32>,
    element_ref: Option<&str>,
    target: Option<&NodeTarget>,
    auto_rescan: bool,
) -> Result<UiNode, String> {
    if let Some(n) = resolve_node_in_slice(cached_nodes, node_id, element_ref, target) {
        // Nếu người dùng truyền node_id kèm ref hoặc có cửa sổ khác mới focus, ưu tiên kiểm tra stale
        return Ok(n.clone());
    }

    if auto_rescan && (element_ref.is_some() || target.is_some()) {
        let scan_hwnd = expected_hwnd.or_else(|| window::get_active_window().map(|w| w.hwnd));
        if let Some(h) = scan_hwnd {
            if let Ok((fresh_nodes, _)) = uia.snapshot(h, 260, 16, 700) {
                if let Some(n) = resolve_node_in_slice(&fresh_nodes, None, element_ref, target) {
                    return Ok(n.clone());
                }
            }
        }
    }

    let desc = if let Some(r) = element_ref {
        format!("ref='{}'", r)
    } else if let Some(id) = node_id {
        format!("node_id={}", id)
    } else {
        "target".to_string()
    };
    Err(format!(
        "Không tìm thấy phần tử {} trong snapshot hiện tại (đã stale hoặc cửa sổ đã thay đổi)",
        desc
    ))
}

struct PreVerifyState {
    fg_hwnd: Option<isize>,
    fg_title: String,
    roi: Option<Rect>,
    roi_hash: Option<u64>,
    uia_sig: Option<u64>,
}

fn capture_pre_verify(
    topo: &DisplayTopology,
    uia: &UiaWorker,
    probe_point: Option<(i32, i32)>,
    need_uia: bool,
) -> PreVerifyState {
    let fg = window::get_active_window();
    let fg_hwnd = fg.as_ref().map(|w| w.hwnd);
    let fg_title = fg.as_ref().map(|w| w.title.clone()).unwrap_or_default();

    let roi = probe_point.and_then(|(px, py)| {
        topo.virtual_bounds.clamp_subrect(Rect {
            x: px - 70,
            y: py - 70,
            width: 140,
            height: 140,
        })
    });
    let roi_hash = roi.and_then(|r| capture_rect(r).ok().map(|f| f.pixel_hash));

    let uia_sig = if need_uia {
        fg_hwnd.and_then(|h| {
            uia.snapshot(h, 120, 10, 350).ok().map(|(nodes, _)| {
                let mut acc = nodes.len() as u64;
                for n in &nodes {
                    acc = acc.wrapping_mul(31).wrapping_add(n.bounds.x as u64 ^ n.bounds.y as u64);
                }
                acc
            })
        })
    } else {
        None
    };

    PreVerifyState {
        fg_hwnd,
        fg_title,
        roi,
        roi_hash,
        uia_sig,
    }
}

fn evaluate_post_verify(
    uia: &UiaWorker,
    topo: &DisplayTopology,
    pre: &PreVerifyState,
    expect: Option<&VerifyExpect>,
) -> bool {
    // Chờ UI ổn định ngắn sau thao tác trước khi đo lại
    thread::sleep(Duration::from_millis(85));

    let fg = window::get_active_window();
    let cur_hwnd = fg.as_ref().map(|w| w.hwnd);
    let cur_title = fg.as_ref().map(|w| w.title.clone()).unwrap_or_default();

    if let Some(exp) = expect {
        if let Some(ref title_sub) = exp.window_title_contains {
            if !cur_title.to_lowercase().contains(&title_sub.trim().to_lowercase()) {
                return false;
            }
        }
        if let Some(ref text_sub) = exp.text_appeared {
            let found = find_scoped(
                uia,
                topo,
                &[],
                None,
                FindScope::Active,
                None,
                None,
                text_sub,
                None,
                true,
                1,
            )
            .map(|o| !o.matches.is_empty())
            .unwrap_or(false);
            if !found {
                return false;
            }
        }
        if exp.pixel_changed == Some(true) {
            let changed = pre
                .roi
                .and_then(|r| capture_rect(r).ok().map(|f| Some(f.pixel_hash) != pre.roi_hash))
                .unwrap_or(false);
            if !changed {
                return false;
            }
        }
        if exp.uia_changed == Some(true) {
            let cur_sig = cur_hwnd.and_then(|h| {
                uia.snapshot(h, 120, 10, 350).ok().map(|(nodes, _)| {
                    let mut acc = nodes.len() as u64;
                    for n in &nodes {
                        acc = acc
                            .wrapping_mul(31)
                            .wrapping_add(n.bounds.x as u64 ^ n.bounds.y as u64);
                    }
                    acc
                })
            });
            if cur_hwnd == pre.fg_hwnd && cur_sig == pre.uia_sig {
                return false;
            }
        }
        return true;
    }

    // Chế độ verify=true mặc định: xác nhận có thay đổi cửa sổ hoặc pixel quanh vùng tương tác
    if cur_hwnd != pre.fg_hwnd || cur_title != pre.fg_title {
        return true;
    }
    if let (Some(r), Some(prev_hash)) = (pre.roi, pre.roi_hash) {
        if let Ok(after) = capture_rect(r) {
            if after.pixel_hash != prev_hash {
                return true;
            }
        }
    }
    false
}

/// Chạy chế độ Dry-Run: kiểm tra OWASP + vẽ toàn bộ lộ trình màu hổ phách lên Overlay mà không gửi input thật
fn preview_dry_run(
    steps: &[BatchStep],
    topo: &DisplayTopology,
    cached_nodes: &[UiNode],
    cached_hwnd: Option<isize>,
    uia: &UiaWorker,
    overlay: &OverlayHandle,
    opts: &BatchOptions<'_>,
) -> BatchReport {
    let start = Instant::now();
    let mut shapes: Vec<OverlayShape> = Vec::new();
    let mut logs: Vec<String> = Vec::with_capacity(steps.len());
    let mut step_reports: Vec<StepReport> = Vec::with_capacity(steps.len());
    let amber = Some("#ffb300".to_string());

    for (idx, step) in steps.iter().enumerate() {
        let s0 = Instant::now();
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
                            verified: None,
                            error: verdict.reason,
                            interrupted_reason: None,
                            occluded_by: None,
                            ambiguous: None,
                            candidates: None,
                            next_actions: Some(vec!["Xác nhận người dùng rồi truyền confirm_token='ALLOW_RISKY'".to_string()]),
                            steps: Some(step_reports),
                            logs: Some(logs),
                        };
                    }
                }
                let (px, py) = resolve_xy(topo, *x, *y, *normalized, *monitor_index);
                if let Err((msg, occ)) = validate_click_target(topo, px, py, None, false) {
                    return BatchReport {
                        status: "dry_run_failed".to_string(),
                        completed_steps: idx,
                        total_steps: steps.len(),
                        elapsed_ms: start.elapsed().as_millis() as u64,
                        verified: None,
                        error: Some(msg),
                        interrupted_reason: None,
                        occluded_by: occ,
                        ambiguous: None,
                        candidates: None,
                        next_actions: None,
                        steps: Some(step_reports),
                        logs: Some(logs),
                    };
                }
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
                let detail = format!("[dry-run] click_point({}, {})", px, py);
                logs.push(detail.clone());
                step_reports.push(StepReport {
                    index: idx,
                    op: step.op_name().to_string(),
                    status: "dry_run".to_string(),
                    verified: None,
                    elapsed_ms: s0.elapsed().as_millis() as u64,
                    detail,
                    occluded_by: None,
                });
            }
            BatchStep::ClickNode {
                node_id,
                element_ref,
                target,
                anchor,
                auto_rescan,
                ..
            } => {
                let node = match resolve_node_with_rescan(
                    uia,
                    cached_nodes,
                    cached_hwnd,
                    *node_id,
                    element_ref.as_deref(),
                    target.as_ref(),
                    *auto_rescan,
                ) {
                    Ok(n) => n,
                    Err(e) => {
                        return BatchReport {
                            status: "dry_run_failed".to_string(),
                            completed_steps: idx,
                            total_steps: steps.len(),
                            elapsed_ms: start.elapsed().as_millis() as u64,
                            verified: None,
                            error: Some(e),
                            interrupted_reason: None,
                            occluded_by: None,
                            ambiguous: None,
                            candidates: None,
                            next_actions: Some(vec![
                                "desktop_observe(uia_mode='full')".to_string(),
                                "desktop_find(query=..., scope='all_visible')".to_string(),
                            ]),
                            steps: Some(step_reports),
                            logs: Some(logs),
                        };
                    }
                };
                let verdict = assess_ui_target(&node.name);
                if verdict.level != RiskLevel::Safe && !is_confirmed(opts.confirm_token) {
                    return BatchReport {
                        status: "dry_run_blocked".to_string(),
                        completed_steps: idx,
                        total_steps: steps.len(),
                        elapsed_ms: start.elapsed().as_millis() as u64,
                        verified: None,
                        error: verdict.reason,
                        interrupted_reason: None,
                        occluded_by: None,
                        ambiguous: None,
                        candidates: None,
                        next_actions: None,
                        steps: Some(step_reports),
                        logs: Some(logs),
                    };
                }
                shapes.push(OverlayShape::Box {
                    bounds: node.bounds,
                    color: amber.clone(),
                });
                let (cx, cy) = compute_anchor_point(node.bounds, *anchor);
                let detail = format!("[dry-run] click_node(#{} '{}' @ {},{})", node.id, node.name, cx, cy);
                logs.push(detail.clone());
                step_reports.push(StepReport {
                    index: idx,
                    op: step.op_name().to_string(),
                    status: "dry_run".to_string(),
                    verified: None,
                    elapsed_ms: s0.elapsed().as_millis() as u64,
                    detail,
                    occluded_by: None,
                });
            }
            BatchStep::ClickQuery {
                query,
                role,
                scope,
                target_window,
                use_ocr,
                monitor_index,
                min_score,
                allow_ambiguous,
                ..
            } => {
                let verdict = assess_ui_target(query);
                if verdict.level != RiskLevel::Safe && !is_confirmed(opts.confirm_token) {
                    return BatchReport {
                        status: "dry_run_blocked".to_string(),
                        completed_steps: idx,
                        total_steps: steps.len(),
                        elapsed_ms: start.elapsed().as_millis() as u64,
                        verified: None,
                        error: verdict.reason,
                        interrupted_reason: None,
                        occluded_by: None,
                        ambiguous: None,
                        candidates: None,
                        next_actions: None,
                        steps: Some(step_reports),
                        logs: Some(logs),
                    };
                }
                match find_scoped(
                    uia,
                    topo,
                    cached_nodes,
                    cached_hwnd,
                    *scope,
                    target_window.as_deref(),
                    *monitor_index,
                    query,
                    role.as_deref(),
                    *use_ocr,
                    8,
                ) {
                    Ok(out) if !out.matches.is_empty() => {
                        let matches = out.matches;
                        if let Some(reason) = evaluate_ambiguity(&matches, *min_score, *allow_ambiguous) {
                            return BatchReport {
                                status: "ambiguous".to_string(),
                                completed_steps: idx,
                                total_steps: steps.len(),
                                elapsed_ms: start.elapsed().as_millis() as u64,
                                verified: None,
                                error: Some(reason),
                                interrupted_reason: None,
                                occluded_by: None,
                                ambiguous: Some(true),
                                candidates: Some(matches.into_iter().take(3).collect()),
                                next_actions: Some(vec!["Chọn đúng ref hoặc role từ candidates rồi gọi lại".to_string()]),
                                steps: Some(step_reports),
                                logs: Some(logs),
                            };
                        }
                        let top = &matches[0];
                        shapes.push(OverlayShape::Box {
                            bounds: top.bounds,
                            color: amber.clone(),
                        });
                        let detail = format!(
                            "[dry-run] click_query('{}' -> {} '{}' @ {:?})",
                            query, top.source, top.text, top.center
                        );
                        logs.push(detail.clone());
                        step_reports.push(StepReport {
                            index: idx,
                            op: step.op_name().to_string(),
                            status: "dry_run".to_string(),
                            verified: None,
                            elapsed_ms: s0.elapsed().as_millis() as u64,
                            detail,
                            occluded_by: None,
                        });
                    }
                    Ok(_) => {
                        return BatchReport {
                            status: "dry_run_failed".to_string(),
                            completed_steps: idx,
                            total_steps: steps.len(),
                            elapsed_ms: start.elapsed().as_millis() as u64,
                            verified: None,
                            error: Some(format!("Không tìm thấy mục tiêu khớp '{}'", query)),
                            interrupted_reason: None,
                            occluded_by: None,
                            ambiguous: None,
                            candidates: None,
                            next_actions: Some(vec!["Thử scope='all_visible' hoặc desktop_observe(image_mode='roi')".to_string()]),
                            steps: Some(step_reports),
                            logs: Some(logs),
                        };
                    }
                    Err(e) => {
                        return BatchReport {
                            status: "dry_run_failed".to_string(),
                            completed_steps: idx,
                            total_steps: steps.len(),
                            elapsed_ms: start.elapsed().as_millis() as u64,
                            verified: None,
                            error: Some(e),
                            interrupted_reason: None,
                            occluded_by: None,
                            ambiguous: None,
                            candidates: None,
                            next_actions: None,
                            steps: Some(step_reports),
                            logs: Some(logs),
                        };
                    }
                }
            }
            BatchStep::SetNodeValue {
                node_id,
                element_ref,
                target,
                auto_rescan,
                text,
                ..
            } => {
                let node = match resolve_node_with_rescan(
                    uia,
                    cached_nodes,
                    cached_hwnd,
                    *node_id,
                    element_ref.as_deref(),
                    target.as_ref(),
                    *auto_rescan,
                ) {
                    Ok(n) => n,
                    Err(e) => {
                        return BatchReport {
                            status: "dry_run_failed".to_string(),
                            completed_steps: idx,
                            total_steps: steps.len(),
                            elapsed_ms: start.elapsed().as_millis() as u64,
                            verified: None,
                            error: Some(e),
                            interrupted_reason: None,
                            occluded_by: None,
                            ambiguous: None,
                            candidates: None,
                            next_actions: Some(vec!["desktop_observe(uia_mode='full')".to_string()]),
                            steps: Some(step_reports),
                            logs: Some(logs),
                        };
                    }
                };
                shapes.push(OverlayShape::Box {
                    bounds: node.bounds,
                    color: amber.clone(),
                });
                let detail = format!(
                    "[dry-run] set_node_value(#{} '{}', {} chars)",
                    node.id,
                    node.name,
                    text.chars().count()
                );
                logs.push(detail.clone());
                step_reports.push(StepReport {
                    index: idx,
                    op: step.op_name().to_string(),
                    status: "dry_run".to_string(),
                    verified: None,
                    elapsed_ms: s0.elapsed().as_millis() as u64,
                    detail,
                    occluded_by: None,
                });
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
                let detail = format!("[dry-run] drag({},{})->({},{})", sx, sy, ex, ey);
                logs.push(detail.clone());
                step_reports.push(StepReport {
                    index: idx,
                    op: step.op_name().to_string(),
                    status: "dry_run".to_string(),
                    verified: None,
                    elapsed_ms: s0.elapsed().as_millis() as u64,
                    detail,
                    occluded_by: None,
                });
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
                let detail = format!("[dry-run] move({}, {})", px, py);
                logs.push(detail.clone());
                step_reports.push(StepReport {
                    index: idx,
                    op: step.op_name().to_string(),
                    status: "dry_run".to_string(),
                    verified: None,
                    elapsed_ms: s0.elapsed().as_millis() as u64,
                    detail,
                    occluded_by: None,
                });
            }
            BatchStep::Scroll {
                x,
                y,
                delta,
                normalized,
                monitor_index,
            } => {
                let (px, py) = resolve_xy(topo, *x, *y, *normalized, *monitor_index);
                let detail = format!("[dry-run] scroll({}, {} delta={})", px, py, delta);
                logs.push(detail.clone());
                step_reports.push(StepReport {
                    index: idx,
                    op: step.op_name().to_string(),
                    status: "dry_run".to_string(),
                    verified: None,
                    elapsed_ms: s0.elapsed().as_millis() as u64,
                    detail,
                    occluded_by: None,
                });
            }
            BatchStep::TypeText { text } => {
                let detail = format!("[dry-run] type_text({} chars)", text.chars().count());
                logs.push(detail.clone());
                step_reports.push(StepReport {
                    index: idx,
                    op: step.op_name().to_string(),
                    status: "dry_run".to_string(),
                    verified: None,
                    elapsed_ms: s0.elapsed().as_millis() as u64,
                    detail,
                    occluded_by: None,
                });
            }
            BatchStep::PressKey { chord } => {
                let detail = format!("[dry-run] press_key({:?})", chord);
                logs.push(detail.clone());
                step_reports.push(StepReport {
                    index: idx,
                    op: step.op_name().to_string(),
                    status: "dry_run".to_string(),
                    verified: None,
                    elapsed_ms: s0.elapsed().as_millis() as u64,
                    detail,
                    occluded_by: None,
                });
            }
            BatchStep::ClipboardPaste { text } => {
                let detail = format!("[dry-run] clipboard_paste({} chars)", text.chars().count());
                logs.push(detail.clone());
                step_reports.push(StepReport {
                    index: idx,
                    op: step.op_name().to_string(),
                    status: "dry_run".to_string(),
                    verified: None,
                    elapsed_ms: s0.elapsed().as_millis() as u64,
                    detail,
                    occluded_by: None,
                });
            }
            BatchStep::FocusWindow { target } => {
                let detail = format!("[dry-run] focus_window('{}')", target);
                logs.push(detail.clone());
                step_reports.push(StepReport {
                    index: idx,
                    op: step.op_name().to_string(),
                    status: "dry_run".to_string(),
                    verified: None,
                    elapsed_ms: s0.elapsed().as_millis() as u64,
                    detail,
                    occluded_by: None,
                });
            }
            BatchStep::Wait { ms } => {
                let detail = format!("[dry-run] wait({}ms)", ms);
                logs.push(detail.clone());
                step_reports.push(StepReport {
                    index: idx,
                    op: step.op_name().to_string(),
                    status: "dry_run".to_string(),
                    verified: None,
                    elapsed_ms: s0.elapsed().as_millis() as u64,
                    detail,
                    occluded_by: None,
                });
            }
            BatchStep::WaitFor {
                condition,
                target,
                timeout_ms,
            } => {
                let detail = format!(
                    "[dry-run] wait_for({:?}, {:?}, {}ms)",
                    condition, target, timeout_ms
                );
                logs.push(detail.clone());
                step_reports.push(StepReport {
                    index: idx,
                    op: step.op_name().to_string(),
                    status: "dry_run".to_string(),
                    verified: None,
                    elapsed_ms: s0.elapsed().as_millis() as u64,
                    detail,
                    occluded_by: None,
                });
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
        verified: None,
        error: None,
        interrupted_reason: None,
        occluded_by: None,
        ambiguous: None,
        candidates: None,
        next_actions: None,
        steps: if opts.trace { Some(step_reports) } else { None },
        logs: Some(logs),
    }
}

enum StepErr {
    Failed(String, Option<Vec<String>>),
    Occluded(String, OccludedBy),
    Ambiguous(String, Vec<FoundMatch>),
    ForegroundDenied(String),
}

/// Thực thi chuỗi tối đa 25 bước liên tiếp với tốc độ cao, hit-test, act->verify và đầy đủ hàng rào bảo vệ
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
            verified: None,
            error: Some("act_batch yêu cầu từ 1 đến 25 bước".to_string()),
            interrupted_reason: None,
            occluded_by: None,
            ambiguous: None,
            candidates: None,
            next_actions: None,
            steps: None,
            logs: None,
        };
    }

    let cached_hwnd = fence.and_then(|f| f.expected_hwnd);

    // Kiểm tra topology hash của DisplayFrameFence trước cả dry-run
    if let Some(f) = fence {
        if let Some(ref exp_hash) = f.expected_topology_hash {
            if exp_hash != &topo.topology_hash {
                return BatchReport {
                    status: "stale_fence".to_string(),
                    completed_steps: 0,
                    total_steps: steps.len(),
                    elapsed_ms: 0,
                    verified: None,
                    error: Some(
                        "Bố cục màn hình/DPI đã thay đổi so với frame_id trước. Hãy observe lại."
                            .to_string(),
                    ),
                    interrupted_reason: None,
                    occluded_by: None,
                    ambiguous: None,
                    candidates: None,
                    next_actions: Some(vec!["desktop_observe(uia_mode='full')".to_string()]),
                    steps: None,
                    logs: None,
                };
            }
        }
    }

    if opts.dry_run {
        return preview_dry_run(steps, topo, cached_nodes, cached_hwnd, uia, overlay, opts);
    }

    // Chuẩn Skydive: chỉ chặn bắt đầu batch mới khi người dùng đã bấm Double-Esc khóa cứng
    if let Some(reason) = watchdog::check_session_killed() {
        return BatchReport {
            status: "blocked_by_kill_switch".to_string(),
            completed_steps: 0,
            total_steps: steps.len(),
            elapsed_ms: 0,
            verified: None,
            error: Some(format!(
                "Hệ thống đang tạm khóa ({}). Gọi safety_control(action=\"reset\") sau khi người dùng sẵn sàng.",
                reason
            )),
            interrupted_reason: Some(reason.to_string()),
            occluded_by: None,
            ambiguous: None,
            candidates: None,
            next_actions: Some(vec!["safety_control(action='reset')".to_string()]),
            steps: None,
            logs: None,
        };
    }

    let canvas: Rect = topo.virtual_bounds;
    let mut logs = Vec::with_capacity(steps.len());
    let mut step_reports = Vec::with_capacity(steps.len());
    let mut completed = 0usize;
    let mut current_expected_hwnd = cached_hwnd;
    // require_verify=true tự động bật hậu kiểm để không bao giờ pass im lặng
    let effective_verify = opts.verify || opts.require_verify;
    let batch_pre = if opts.expect.is_some() {
        let need_uia = opts.expect.as_ref().and_then(|e| e.uia_changed) == Some(true);
        Some(capture_pre_verify(topo, uia, None, need_uia))
    } else {
        None
    };

    watchdog::begin_batch_guard(opts.abort_on_mouse_move);

    for (idx, step) in steps.iter().enumerate() {
        let step_start = Instant::now();
        // Kiểm tra ngắt tức thì từ Double-Esc hoặc người dùng chạm chuột/phím
        if let Some(reason) = watchdog::check_interrupted() {
            watchdog::end_batch_guard();
            return BatchReport {
                status: "interrupted".to_string(),
                completed_steps: completed,
                total_steps: steps.len(),
                elapsed_ms: start.elapsed().as_millis() as u64,
                verified: Some(false),
                error: Some(format!("Dừng khẩn cấp tại bước {}: {}", idx + 1, reason)),
                interrupted_reason: Some(reason.to_string()),
                occluded_by: None,
                ambiguous: None,
                candidates: None,
                next_actions: Some(vec!["safety_control(action='reset')".to_string()]),
                steps: Some(step_reports),
                logs: Some(logs),
            };
        }

        // Trong chế độ strict, kiểm tra cửa sổ foreground không bị nhảy đột ngột
        if opts.fence_mode == FenceMode::Strict && !opts.background {
            if let Some(exp_hwnd) = current_expected_hwnd {
                if !matches!(step, BatchStep::FocusWindow { .. } | BatchStep::ClickQuery { .. }) {
                    if let Some(fg) = window::get_active_window() {
                        if fg.hwnd != exp_hwnd {
                            watchdog::end_batch_guard();
                            return BatchReport {
                                status: "stale_fence".to_string(),
                                completed_steps: completed,
                                total_steps: steps.len(),
                                elapsed_ms: start.elapsed().as_millis() as u64,
                                verified: Some(false),
                                error: Some(format!(
                                    "DisplayFrameFence (strict): Cửa sổ foreground đổi sang '{}' ({}) tại bước {}",
                                    fg.title,
                                    fg.hwnd_hex,
                                    idx + 1
                                )),
                                interrupted_reason: None,
                                occluded_by: Some(OccludedBy {
                                    hwnd: fg.hwnd,
                                    hwnd_hex: fg.hwnd_hex,
                                    title: fg.title,
                                    process: fg.process_name,
                                }),
                                ambiguous: None,
                                candidates: None,
                                next_actions: Some(vec![
                                    "Thêm op='focus_window' hoặc gọi desktop_observe lại".to_string(),
                                ]),
                                steps: Some(step_reports),
                                logs: Some(logs),
                            };
                        }
                    }
                }
            }
        }

        let step_result: Result<(String, Option<bool>), StepErr> = match step {
            BatchStep::ClickPoint {
                x,
                y,
                normalized,
                monitor_index,
                button,
                count,
                target_label,
                check_occlusion,
            } => {
                let mut blocked_reason = None;
                if let Some(lbl) = target_label {
                    let verdict = assess_ui_target(lbl);
                    if verdict.level != RiskLevel::Safe && !is_confirmed(opts.confirm_token) {
                        blocked_reason = Some(
                            verdict
                                .reason
                                .unwrap_or_else(|| "Bị chặn bởi OWASP LLM06".to_string()),
                        );
                    }
                }
                if let Some(reason) = blocked_reason {
                    Err(StepErr::Failed(reason, None))
                } else {
                    let (px, py) = resolve_xy(topo, *x, *y, *normalized, *monitor_index);
                    let do_occ = check_occlusion.unwrap_or(opts.fence_mode == FenceMode::Strict);
                    match validate_click_target(topo, px, py, current_expected_hwnd, do_occ && !opts.background) {
                        Err((msg, Some(occ))) => Err(StepErr::Occluded(msg, occ)),
                        Err((msg, None)) => Err(StepErr::Failed(msg, None)),
                        Ok(()) => {
                            let pre = if effective_verify {
                                Some(capture_pre_verify(topo, uia, Some((px, py)), false))
                            } else {
                                None
                            };
                            if opts.highlight {
                                overlay.flash_point(canvas, px, py);
                            }
                            let exec_res = if opts.background {
                                match uia.try_invoke_at_point(px, py) {
                                    Ok(true) => Ok(format!("bg_invoke_point({}, {})", px, py)),
                                    _ => Err(StepErr::Failed(
                                        format!(
                                            "Chế độ background: điểm ({},{}) không hỗ trợ UIA InvokePattern (tắt background=false nếu cho phép di chuột)",
                                            px, py
                                        ),
                                        None,
                                    )),
                                }
                            } else {
                                click_physical(topo, px, py, *button, *count)
                                    .map(|_| format!("click_point({}, {})", px, py))
                                    .map_err(|e| StepErr::Failed(e, None))
                            };
                            exec_res.map(|msg| {
                                let v = pre.map(|p| evaluate_post_verify(uia, topo, &p, None));
                                (msg, v)
                            })
                        }
                    }
                }
            }
            BatchStep::ClickNode {
                node_id,
                element_ref,
                target,
                anchor,
                auto_rescan,
                button,
                count,
                prefer_invoke,
            } => {
                match resolve_node_with_rescan(
                    uia,
                    cached_nodes,
                    current_expected_hwnd,
                    *node_id,
                    element_ref.as_deref(),
                    target.as_ref(),
                    *auto_rescan,
                ) {
                    Ok(node) => {
                        let verdict = assess_ui_target(&node.name);
                        if verdict.level != RiskLevel::Safe && !is_confirmed(opts.confirm_token) {
                            Err(StepErr::Failed(
                                verdict
                                    .reason
                                    .unwrap_or_else(|| "Bị chặn bởi OWASP LLM06".to_string()),
                                None,
                            ))
                        } else {
                            let (cx, cy) = compute_anchor_point(node.bounds, *anchor);
                            let node_hwnd = if node.hwnd != 0 {
                                Some(node.hwnd)
                            } else {
                                current_expected_hwnd
                            };
                            let try_invoke = *prefer_invoke || opts.background;
                            if opts.highlight {
                                overlay.flash_box(canvas, node.bounds);
                            }
                            let pre = if effective_verify {
                                Some(capture_pre_verify(topo, uia, Some((cx, cy)), false))
                            } else {
                                None
                            };

                            let mut invoked = false;
                            if try_invoke && *count == 1 && matches!(button, MouseButton::Left) {
                                invoked = uia.try_invoke_at_point(cx, cy).unwrap_or(false);
                            }
                            if invoked {
                                let v = pre.map(|p| evaluate_post_verify(uia, topo, &p, None));
                                Ok((format!("invoke_node(#{} '{}')", node.id, node.name), v))
                            } else if opts.background {
                                Err(StepErr::Failed(
                                    format!(
                                        "Chế độ background: node #{} '{}' không hỗ trợ UIA InvokePattern (tắt background=false để dùng chuột)",
                                        node.id, node.name
                                    ),
                                    None,
                                ))
                            } else {
                                match validate_click_target(topo, cx, cy, node_hwnd, true) {
                                    Err((msg, Some(occ))) => Err(StepErr::Occluded(msg, occ)),
                                    Err((msg, None)) => Err(StepErr::Failed(msg, None)),
                                    Ok(()) => click_physical(topo, cx, cy, *button, *count)
                                        .map(|_| {
                                            let v = pre.map(|p| evaluate_post_verify(uia, topo, &p, None));
                                            (
                                                format!(
                                                    "click_node(#{} '{}' [{}] @ {},{})",
                                                    node.id, node.name, node.stable_ref, cx, cy
                                                ),
                                                v,
                                            )
                                        })
                                        .map_err(|e| StepErr::Failed(e, None)),
                                }
                            }
                        }
                    }
                    Err(e) => Err(StepErr::Failed(
                        e,
                        Some(vec![
                            "desktop_observe(uia_mode='full')".to_string(),
                            "desktop_find(query=..., scope='all_visible')".to_string(),
                        ]),
                    )),
                }
            }
            BatchStep::ClickQuery {
                query,
                role,
                scope,
                target_window,
                auto_focus,
                use_ocr,
                monitor_index,
                anchor,
                min_score,
                allow_ambiguous,
                retries,
                button,
                count,
            } => {
                let q_verdict = assess_ui_target(query);
                if q_verdict.level != RiskLevel::Safe && !is_confirmed(opts.confirm_token) {
                    Err(StepErr::Failed(
                        q_verdict
                            .reason
                            .unwrap_or_else(|| "Bị chặn bởi OWASP LLM06".to_string()),
                        None,
                    ))
                } else {
                    let max_attempts = (*retries).min(3) + 1;
                    let mut final_matches: Vec<FoundMatch> = Vec::new();
                    let mut find_err: Option<String> = None;

                    for attempt in 0..max_attempts {
                        match find_scoped(
                            uia,
                            topo,
                            &[],
                            None,
                            *scope,
                            target_window.as_deref(),
                            *monitor_index,
                            query,
                            role.as_deref(),
                            *use_ocr,
                            8,
                        ) {
                            Ok(out) => {
                                final_matches = out.matches;
                                find_err = None;
                                if !final_matches.is_empty()
                                    && final_matches[0].score >= *min_score
                                {
                                    break;
                                }
                            }
                            Err(e) => {
                                find_err = Some(e);
                            }
                        }
                        if attempt + 1 < max_attempts {
                            thread::sleep(Duration::from_millis(120 * (attempt as u64 + 1)));
                        }
                    }

                    if let Some(e) = find_err {
                        Err(StepErr::Failed(e, None))
                    } else if final_matches.is_empty() {
                        Err(StepErr::Failed(
                            format!("click_query không tìm thấy mục tiêu khớp '{}'", query),
                            Some(vec![
                                "desktop_find(query=..., scope='all_visible')".to_string(),
                                "desktop_observe(image_mode='roi')".to_string(),
                            ]),
                        ))
                    } else if let Some(reason) =
                        evaluate_ambiguity(&final_matches, *min_score, *allow_ambiguous)
                    {
                        Err(StepErr::Ambiguous(
                            reason,
                            final_matches.into_iter().take(3).collect(),
                        ))
                    } else {
                        let top = &final_matches[0];
                        let t_verdict = assess_ui_target(&top.text);
                        if t_verdict.level != RiskLevel::Safe && !is_confirmed(opts.confirm_token) {
                            Err(StepErr::Failed(
                                t_verdict
                                    .reason
                                    .unwrap_or_else(|| "Bị chặn bởi OWASP LLM06".to_string()),
                                None,
                            ))
                        } else {
                            let mut chosen = top.clone();
                            let mut focus_denied_err: Option<String> = None;
                            let mut reground_failed_err: Option<String> = None;

                            // Nếu phần tử ở cửa sổ nền và bật auto_focus, bắt buộc focus + re-ground đúng hwnd/pid trước khi bấm
                            if *auto_focus && !opts.background {
                                if let Some(mh) = chosen.hwnd {
                                    let active_h = window::get_active_window().map(|w| w.hwnd);
                                    if active_h != Some(mh) {
                                        match window::focus_window(mh) {
                                            Ok(focused) if focused.is_foreground => {
                                                current_expected_hwnd = Some(focused.hwnd);
                                                thread::sleep(Duration::from_millis(50));
                                                let mut regrounded = false;
                                                if let Ok(re_out) = find_scoped(
                                                    uia,
                                                    topo,
                                                    &[],
                                                    None,
                                                    FindScope::Window,
                                                    Some(&focused.hwnd_hex),
                                                    *monitor_index,
                                                    query,
                                                    role.as_deref(),
                                                    *use_ocr,
                                                    1,
                                                ) {
                                                    if let Some(fresh) = re_out
                                                        .matches
                                                        .into_iter()
                                                        .find(|m| {
                                                            m.hwnd == Some(focused.hwnd)
                                                                && m.pid == Some(focused.pid)
                                                        })
                                                    {
                                                        chosen = fresh;
                                                        regrounded = true;
                                                    }
                                                }
                                                if !regrounded {
                                                    reground_failed_err = Some(format!(
                                                        "Đã focus '{}' ({}) nhưng re-ground không còn tìm thấy '{}' khớp hwnd/pid (hủy click để tránh trượt tọa độ)",
                                                        focused.title, focused.hwnd_hex, query
                                                    ));
                                                }
                                            }
                                            Ok(focused) => {
                                                focus_denied_err = Some(format!(
                                                    "Windows từ chối SetForegroundWindow cho '{}' ({}) sau 450ms",
                                                    focused.title, focused.hwnd_hex
                                                ));
                                            }
                                            Err(e) => {
                                                focus_denied_err = Some(e);
                                            }
                                        }
                                    } else {
                                        current_expected_hwnd = Some(mh);
                                    }
                                }
                            }

                            if let Some(f_err) = focus_denied_err {
                                Err(StepErr::ForegroundDenied(f_err))
                            } else if let Some(rg_err) = reground_failed_err {
                                Err(StepErr::Failed(
                                    rg_err,
                                    Some(vec![
                                        "desktop_find(query=..., scope='window')".to_string(),
                                        "desktop_observe(uia_mode='full')".to_string(),
                                    ]),
                                ))
                            } else {
                                let (cx, cy) = compute_anchor_point(chosen.bounds, *anchor);
                                if opts.highlight {
                                    overlay.flash_box(canvas, chosen.bounds);
                                }
                                let pre = if effective_verify {
                                    Some(capture_pre_verify(topo, uia, Some((cx, cy)), false))
                                } else {
                                    None
                                };

                                if opts.background {
                                    match uia.try_invoke_at_point(cx, cy) {
                                        Ok(true) => {
                                            let v = pre.map(|p| evaluate_post_verify(uia, topo, &p, None));
                                            Ok((
                                                format!(
                                                    "bg_click_query('{}' -> {} '{}' @ {},{})",
                                                    query, chosen.source, chosen.text, cx, cy
                                                ),
                                                v,
                                            ))
                                        }
                                        _ => Err(StepErr::Failed(
                                            format!(
                                                "Chế độ background: '{}' không hỗ trợ UIA InvokePattern",
                                                chosen.text
                                            ),
                                            None,
                                        )),
                                    }
                                } else {
                                    match validate_click_target(topo, cx, cy, chosen.hwnd, true) {
                                        Err((msg, Some(occ))) => Err(StepErr::Occluded(msg, occ)),
                                        Err((msg, None)) => Err(StepErr::Failed(msg, None)),
                                        Ok(()) => click_physical(topo, cx, cy, *button, *count)
                                            .map(|_| {
                                                let v = pre.map(|p| evaluate_post_verify(uia, topo, &p, None));
                                                (
                                                    format!(
                                                        "click_query('{}' -> {} '{}' @ {},{})",
                                                        query, chosen.source, chosen.text, cx, cy
                                                    ),
                                                    v,
                                                )
                                            })
                                            .map_err(|e| StepErr::Failed(e, None)),
                                    }
                                }
                            }
                        }
                    }
                }
            }
            BatchStep::SetNodeValue {
                node_id,
                element_ref,
                target,
                auto_rescan,
                text,
                fallback_to_input,
            } => {
                match resolve_node_with_rescan(
                    uia,
                    cached_nodes,
                    current_expected_hwnd,
                    *node_id,
                    element_ref.as_deref(),
                    target.as_ref(),
                    *auto_rescan,
                ) {
                    Ok(node) => {
                        let (cx, cy) = node.bounds.center();
                        if opts.highlight {
                            overlay.flash_box(canvas, node.bounds);
                        }
                        let pre = if effective_verify {
                            Some(capture_pre_verify(topo, uia, Some((cx, cy)), false))
                        } else {
                            None
                        };
                        match uia.try_set_value_at_point(cx, cy, text.clone()) {
                            Ok(true) => {
                                let v = pre.map(|p| evaluate_post_verify(uia, topo, &p, None));
                                Ok((
                                    format!(
                                        "set_node_value(#{} '{}', {} chars via UIA)",
                                        node.id,
                                        node.name,
                                        text.chars().count()
                                    ),
                                    v,
                                ))
                            }
                            _ if *fallback_to_input && !opts.background => {
                                click_physical(topo, cx, cy, MouseButton::Left, 1)
                                    .and_then(|_| press_key_chord(&["Ctrl".to_string(), "a".to_string()]))
                                    .and_then(|_| type_unicode_text(text))
                                    .map(|_| {
                                        let v = pre.map(|p| evaluate_post_verify(uia, topo, &p, None));
                                        (
                                            format!(
                                                "set_node_value(#{} '{}', {} chars via input fallback)",
                                                node.id,
                                                node.name,
                                                text.chars().count()
                                            ),
                                            v,
                                        )
                                    })
                                    .map_err(|e| StepErr::Failed(e, None))
                            }
                            _ => Err(StepErr::Failed(
                                format!(
                                    "Node #{} '{}' không hỗ trợ UIA ValuePattern (đặt fallback_to_input=true và background=false để gõ trực tiếp)",
                                    node.id, node.name
                                ),
                                None,
                            )),
                        }
                    }
                    Err(e) => Err(StepErr::Failed(
                        e,
                        Some(vec!["desktop_observe(uia_mode='full')".to_string()]),
                    )),
                }
            }
            BatchStep::Move {
                x,
                y,
                normalized,
                monitor_index,
            } => {
                let (px, py) = resolve_xy(topo, *x, *y, *normalized, *monitor_index);
                match validate_click_target(topo, px, py, None, false) {
                    Err((msg, _)) => Err(StepErr::Failed(msg, None)),
                    Ok(()) => move_mouse_physical(topo, px, py)
                        .map(|_| (format!("move({}, {})", px, py), None))
                        .map_err(|e| StepErr::Failed(e, None)),
                }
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
                if let Err((msg, _)) = validate_click_target(topo, sx, sy, None, false)
                    .and_then(|_| validate_click_target(topo, ex, ey, None, false))
                {
                    Err(StepErr::Failed(msg, None))
                } else {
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
                    let pre = if effective_verify {
                        Some(capture_pre_verify(topo, uia, Some((ex, ey)), false))
                    } else {
                        None
                    };
                    drag_physical(topo, sx, sy, ex, ey, *button, *drag_steps)
                        .map(|_| {
                            let v = pre.map(|p| evaluate_post_verify(uia, topo, &p, None));
                            (format!("drag({},{})->({},{})", sx, sy, ex, ey), v)
                        })
                        .map_err(|e| StepErr::Failed(e, None))
                }
            }
            BatchStep::Scroll {
                x,
                y,
                delta,
                normalized,
                monitor_index,
            } => {
                let (px, py) = resolve_xy(topo, *x, *y, *normalized, *monitor_index);
                match validate_click_target(topo, px, py, None, false) {
                    Err((msg, _)) => Err(StepErr::Failed(msg, None)),
                    Ok(()) => {
                        let pre = if effective_verify {
                            Some(capture_pre_verify(topo, uia, Some((px, py)), false))
                        } else {
                            None
                        };
                        scroll_physical(topo, px, py, *delta)
                            .map(|_| {
                                let v = pre.map(|p| evaluate_post_verify(uia, topo, &p, None));
                                (format!("scroll({}, {} delta={})", px, py, delta), v)
                            })
                            .map_err(|e| StepErr::Failed(e, None))
                    }
                }
            }
            BatchStep::TypeText { text } => {
                let pre = if effective_verify {
                    Some(capture_pre_verify(topo, uia, None, false))
                } else {
                    None
                };
                type_unicode_text(text)
                    .map(|_| {
                        let v = pre.map(|p| evaluate_post_verify(uia, topo, &p, None));
                        (format!("type_text({} chars)", text.chars().count()), v)
                    })
                    .map_err(|e| StepErr::Failed(e, None))
            }
            BatchStep::PressKey { chord } => {
                let pre = if effective_verify {
                    Some(capture_pre_verify(topo, uia, None, false))
                } else {
                    None
                };
                press_key_chord(chord)
                    .map(|_| {
                        let v = pre.map(|p| evaluate_post_verify(uia, topo, &p, None));
                        (format!("press_key({:?})", chord), v)
                    })
                    .map_err(|e| StepErr::Failed(e, None))
            }
            BatchStep::ClipboardPaste { text } => clipboard::write_text(text)
                .and_then(|n| {
                    thread::sleep(Duration::from_millis(20));
                    press_key_chord(&["Ctrl".to_string(), "v".to_string()])
                        .map(|_| (format!("clipboard_paste({} chars)", n), None))
                })
                .map_err(|e| StepErr::Failed(e, None)),
            BatchStep::FocusWindow { target } => match window::resolve_hwnd(target) {
                Some(win) => match window::focus_window(win.hwnd) {
                    Ok(w) if w.is_foreground => {
                        current_expected_hwnd = Some(w.hwnd);
                        Ok((format!("focus_window('{}' fg=true)", w.title), Some(true)))
                    }
                    Ok(w) => Err(StepErr::ForegroundDenied(format!(
                        "Windows từ chối đưa '{}' ({}) lên foreground sau 450ms (có thể bị cửa sổ Admin/UAC chặn)",
                        w.title, w.hwnd_hex
                    ))),
                    Err(e) => Err(StepErr::Failed(e, None)),
                },
                None => Err(StepErr::Failed(
                    format!("Không tìm thấy cửa sổ khớp '{}'", target),
                    Some(vec!["window_manage(action='list')".to_string()]),
                )),
            },
            BatchStep::Wait { ms } => {
                let capped = (*ms).min(5000);
                thread::sleep(Duration::from_millis(capped));
                Ok((format!("wait({}ms)", capped), None))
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
                    Err(StepErr::Failed(format!("interrupted: {}", reason), None))
                } else if out.satisfied {
                    Ok((
                        format!("wait_for OK ({}ms): {}", out.elapsed_ms, out.detail),
                        Some(true),
                    ))
                } else {
                    Err(StepErr::Failed(out.detail, None))
                }
            }
        };

        let step_ms = step_start.elapsed().as_millis() as u64;
        match step_result {
            Ok((msg, verified)) => {
                completed += 1;
                logs.push(msg.clone());
                step_reports.push(StepReport {
                    index: idx,
                    op: step.op_name().to_string(),
                    status: "ok".to_string(),
                    verified,
                    elapsed_ms: step_ms,
                    detail: msg,
                    occluded_by: None,
                });
            }
            Err(StepErr::Occluded(err, occ)) => {
                watchdog::end_batch_guard();
                step_reports.push(StepReport {
                    index: idx,
                    op: step.op_name().to_string(),
                    status: "occluded".to_string(),
                    verified: Some(false),
                    elapsed_ms: step_ms,
                    detail: err.clone(),
                    occluded_by: Some(occ.clone()),
                });
                return BatchReport {
                    status: "occluded".to_string(),
                    completed_steps: completed,
                    total_steps: steps.len(),
                    elapsed_ms: start.elapsed().as_millis() as u64,
                    verified: Some(false),
                    error: Some(format!("Bị che khuất tại bước {}: {}", idx + 1, err)),
                    interrupted_reason: None,
                    occluded_by: Some(occ),
                    ambiguous: None,
                    candidates: None,
                    next_actions: Some(vec![
                        "Gọi window_manage(action='focus', target=...) rồi thử lại".to_string(),
                    ]),
                    steps: Some(step_reports),
                    logs: Some(logs),
                };
            }
            Err(StepErr::ForegroundDenied(err)) => {
                watchdog::end_batch_guard();
                step_reports.push(StepReport {
                    index: idx,
                    op: step.op_name().to_string(),
                    status: "foreground_denied".to_string(),
                    verified: Some(false),
                    elapsed_ms: step_ms,
                    detail: err.clone(),
                    occluded_by: None,
                });
                return BatchReport {
                    status: "foreground_denied".to_string(),
                    completed_steps: completed,
                    total_steps: steps.len(),
                    elapsed_ms: start.elapsed().as_millis() as u64,
                    verified: Some(false),
                    error: Some(format!("Từ chối foreground tại bước {}: {}", idx + 1, err)),
                    interrupted_reason: None,
                    occluded_by: None,
                    ambiguous: None,
                    candidates: None,
                    next_actions: Some(vec![
                        "Đóng hộp thoại Admin/UAC đang đè hoặc chạy vantage cùng quyền rồi thử lại".to_string(),
                    ]),
                    steps: Some(step_reports),
                    logs: Some(logs),
                };
            }
            Err(StepErr::Ambiguous(err, candidates)) => {
                watchdog::end_batch_guard();
                step_reports.push(StepReport {
                    index: idx,
                    op: step.op_name().to_string(),
                    status: "ambiguous".to_string(),
                    verified: Some(false),
                    elapsed_ms: step_ms,
                    detail: err.clone(),
                    occluded_by: None,
                });
                return BatchReport {
                    status: "ambiguous".to_string(),
                    completed_steps: completed,
                    total_steps: steps.len(),
                    elapsed_ms: start.elapsed().as_millis() as u64,
                    verified: Some(false),
                    error: Some(format!("Mục tiêu mơ hồ tại bước {}: {}", idx + 1, err)),
                    interrupted_reason: None,
                    occluded_by: None,
                    ambiguous: Some(true),
                    candidates: Some(candidates),
                    next_actions: Some(vec![
                        "Chọn đúng ref/role trong candidates hoặc đặt allow_ambiguous=true".to_string(),
                    ]),
                    steps: Some(step_reports),
                    logs: Some(logs),
                };
            }
            Err(StepErr::Failed(err, hints)) => {
                watchdog::end_batch_guard();
                step_reports.push(StepReport {
                    index: idx,
                    op: step.op_name().to_string(),
                    status: "failed".to_string(),
                    verified: Some(false),
                    elapsed_ms: step_ms,
                    detail: err.clone(),
                    occluded_by: None,
                });
                return BatchReport {
                    status: "failed".to_string(),
                    completed_steps: completed,
                    total_steps: steps.len(),
                    elapsed_ms: start.elapsed().as_millis() as u64,
                    verified: Some(false),
                    error: Some(format!("Lỗi tại bước {}: {}", idx + 1, err)),
                    interrupted_reason: watchdog::check_interrupted().map(|s| s.to_string()),
                    occluded_by: None,
                    ambiguous: None,
                    candidates: None,
                    next_actions: hints,
                    steps: Some(step_reports),
                    logs: Some(logs),
                };
            }
        }
    }

    watchdog::end_batch_guard();

    // Đánh giá tổng thể Act -> Verify; require_verify=true bắt buộc có bằng chứng verified=true
    let batch_verified = if let (Some(pre), Some(exp)) = (batch_pre.as_ref(), opts.expect.as_ref()) {
        Some(evaluate_post_verify(uia, topo, pre, Some(exp)))
    } else if effective_verify {
        let step_vs: Vec<bool> = step_reports.iter().filter_map(|s| s.verified).collect();
        if step_vs.is_empty() {
            if opts.require_verify { Some(false) } else { None }
        } else {
            Some(step_vs.iter().any(|&v| v))
        }
    } else {
        None
    };

    if opts.require_verify && batch_verified != Some(true) {
        return BatchReport {
            status: "verify_failed".to_string(),
            completed_steps: completed,
            total_steps: steps.len(),
            elapsed_ms: start.elapsed().as_millis() as u64,
            verified: Some(false),
            error: Some("Hậu kiểm Act->Verify không có bằng chứng thay đổi UI hoặc không thỏa expect (require_verify=true)".to_string()),
            interrupted_reason: None,
            occluded_by: None,
            ambiguous: None,
            candidates: None,
            next_actions: Some(vec!["Truyền expect={...} hoặc gọi desktop_observe(image_mode='roi') để kiểm tra".to_string()]),
            steps: Some(step_reports),
            logs: Some(logs),
        };
    }

    BatchReport {
        status: "completed".to_string(),
        completed_steps: completed,
        total_steps: steps.len(),
        elapsed_ms: start.elapsed().as_millis() as u64,
        verified: batch_verified,
        error: None,
        interrupted_reason: None,
        occluded_by: None,
        ambiguous: None,
        candidates: None,
        next_actions: None,
        steps: if opts.trace { Some(step_reports) } else { None },
        logs: if opts.trace { Some(logs) } else { None },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::perception::dedupe_and_sort_matches;
    use crate::perception::uia::compute_stable_ref;

    fn sample_match(source: &str, text: &str, bounds: Rect, score: u32) -> FoundMatch {
        let (cx, cy) = bounds.center();
        FoundMatch {
            source: source.to_string(),
            node_id: if source == "uia" { Some(1) } else { None },
            element_ref: Some("ref_000000000001".to_string()),
            role: if source == "uia" { "Button" } else { "OcrText" }.to_string(),
            text: text.to_string(),
            bounds,
            center: [cx, cy],
            score,
            pid: Some(1234),
            hwnd: Some(100),
            hwnd_hex: Some("0x64".to_string()),
            window_title: Some("Demo".to_string()),
            monitor_index: Some(0),
            interactive: source == "uia",
        }
    }

    #[test]
    fn anchor_points_and_ambiguity_guard_work() {
        let r = Rect { x: 100, y: 200, width: 100, height: 40 };
        assert_eq!(compute_anchor_point(r, ClickAnchor::Center), (150, 220));
        assert_eq!(compute_anchor_point(r, ClickAnchor::Left), (114, 220));
        assert_eq!(compute_anchor_point(r, ClickAnchor::Right), (186, 220));
        assert_eq!(compute_anchor_point(r, ClickAnchor::Top), (150, 208));
        assert_eq!(compute_anchor_point(r, ClickAnchor::Bottom), (150, 232));

        // Điểm thấp dưới ngưỡng min_score=70 phải báo mơ hồ
        let low = vec![sample_match("uia", "Save", Rect { x: 70, y: 85, width: 60, height: 30 }, 62)];
        assert!(evaluate_ambiguity(&low, 70, false).is_some());

        // Hai nút khác vị trí chênh < 5 điểm (88 vs 84) phải báo mơ hồ khi allow_ambiguous=false
        let tie = vec![
            sample_match("uia", "Open", Rect { x: 70, y: 85, width: 60, height: 30 }, 88),
            sample_match("uia", "Open Folder", Rect { x: 320, y: 85, width: 90, height: 30 }, 84),
        ];
        assert!(evaluate_ambiguity(&tie, 70, false).is_some());
        assert!(evaluate_ambiguity(&tie, 70, true).is_none());

        // OCR word nằm gọn bên trong nút UIA rộng phải được gộp là cùng 1 phần tử (không báo ambiguous oan)
        let mut mixed = vec![
            sample_match("uia", "Save Changes", Rect { x: 100, y: 100, width: 260, height: 40 }, 92),
            sample_match("ocr", "Save Changes", Rect { x: 115, y: 110, width: 95, height: 20 }, 91),
        ];
        dedupe_and_sort_matches(&mut mixed, Some(100));
        assert_eq!(mixed.len(), 1);
        assert_eq!(mixed[0].source, "uia");
        assert!(evaluate_ambiguity(&mixed, 70, false).is_none());

        // Hai nút nhỏ nằm sát nhau trên toolbar (không overlap, khác văn bản) KHÔNG được gộp nhầm
        let mut adjacent_icons = vec![
            sample_match("uia", "Bold", Rect { x: 100, y: 100, width: 20, height: 20 }, 90),
            sample_match("uia", "Italic", Rect { x: 122, y: 100, width: 20, height: 20 }, 90),
        ];
        dedupe_and_sort_matches(&mut adjacent_icons, Some(100));
        assert_eq!(adjacent_icons.len(), 2);

        // Một kết quả điểm 95 vượt trội (cách biệt >= 5) phải đi qua bình thường
        let clear = vec![
            sample_match("uia", "Submit", Rect { x: 70, y: 85, width: 60, height: 30 }, 95),
            sample_match("uia", "Submit Form", Rect { x: 320, y: 85, width: 90, height: 30 }, 84),
        ];
        assert!(evaluate_ambiguity(&clear, 70, false).is_none());
    }

    #[test]
    fn stable_ref_resolves_after_node_id_renumber_and_move() {
        let ref_save = compute_stable_ref(777, 42, "Button", "Save", "btn_save", 0);
        let moved_nodes = vec![
            UiNode {
                id: 1,
                stable_ref: compute_stable_ref(777, 42, "Button", "Cancel", "btn_cancel", 0),
                pid: 777,
                hwnd: 42,
                role: "Button".into(),
                name: "Cancel".into(),
                automation_id: "btn_cancel".into(),
                bounds: Rect { x: 10, y: 10, width: 60, height: 24 },
                interactive: true,
                enabled: true,
                is_password: false,
            },
            UiNode {
                id: 9,
                stable_ref: ref_save.clone(),
                pid: 777,
                hwnd: 42,
                role: "Button".into(),
                name: "Save".into(),
                automation_id: "btn_save".into(),
                bounds: Rect { x: 120, y: 24, width: 60, height: 24 },
                interactive: true,
                enabled: true,
                is_password: false,
            },
        ];

        // node_id cũ (=2) đã biến mất, nhưng stable_ref vẫn tìm trúng node #9 sau khi dịch tọa độ
        let found = resolve_node_in_slice(&moved_nodes, Some(2), Some(&ref_save), None)
            .expect("Phải tìm được bằng stable_ref");
        assert_eq!(found.id, 9);
        assert_eq!(found.name, "Save");

        // Nếu pid khác (tái sử dụng HWND), ref cũ không được khớp nhầm
        let wrong_pid_ref = compute_stable_ref(888, 42, "Button", "Save", "btn_save", 0);
        assert!(resolve_node_in_slice(&moved_nodes, None, Some(&wrong_pid_ref), None).is_none());

        // Tìm theo target ngữ nghĩa {role, name}
        let tgt = NodeTarget {
            role: Some("Button".into()),
            name: Some("Cancel".into()),
            index: Some(0),
        };
        let found2 = resolve_node_in_slice(&moved_nodes, None, None, Some(&tgt))
            .expect("Phải tìm được bằng target ngữ nghĩa");
        assert_eq!(found2.id, 1);
    }

    #[test]
    fn click_query_auto_focus_defaults_to_false() {
        let step: BatchStep = serde_json::from_value(serde_json::json!({
            "op": "click_query",
            "query": "Save"
        }))
        .expect("Parse click_query thất bại");
        match step {
            BatchStep::ClickQuery { auto_focus, .. } => assert!(!auto_focus),
            _ => panic!("Sai variant"),
        }
    }
}
