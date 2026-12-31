// Bộ thực thi chuỗi hành động tốc độ cao (1-25 bước/lệnh) tích hợp FrameFence, Hit-Test, Act->Verify, Auto-Settle, Dry-Run, 6 Background UIA Patterns, Overlay và OWASP
use crate::capture::capture_rect;
use crate::executor::input::{
    MouseButton, click_physical, drag_physical, move_mouse_physical, press_key_chord,
    scroll_physical, type_unicode_text,
};
use crate::executor::wait::{
    WaitCondition, WaitOptions, settle_briefly, wait_for_condition_ext,
};
use crate::geometry::{DisplayTopology, Rect};
use crate::os::{clipboard, window};
use crate::overlay::{OverlayHandle, OverlayShape};
use crate::perception::uia::{NodeLocator, NodeReadResult, UiNode, UiaAction, UiaWorker};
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
pub enum CoordSpace {
    #[default]
    Physical,
    Norm1000,
    ImagePx,
}

/// Khung ảnh đã cấp cho model (gắn chặt frame_id để chống bấm theo ảnh cũ)
#[derive(Debug, Clone)]
pub struct ImageFrame {
    pub frame_id: u64,
    pub capture: Rect,
    pub delivered: (u32, u32),
    pub hwnd: Option<isize>,
    pub mode: String,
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub settled: Option<bool>,
    pub elapsed_ms: u64,
    pub detail: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub occluded_by: Option<OccludedBy>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NodeReadReport {
    pub step_index: usize,
    pub node_id: u32,
    #[serde(rename = "ref", skip_serializing_if = "Option::is_none")]
    pub element_ref: Option<String>,
    pub role: String,
    pub name: String,
    #[serde(flatten)]
    pub data: NodeReadResult,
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
        target_window: Option<String>,
        #[serde(default)]
        uia_action: UiaAction,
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
    /// Đọc nội dung văn bản, trạng thái toggle/select/expand/range và danh sách pattern hỗ trợ của phần tử nền
    ReadNode {
        #[serde(default)]
        node_id: Option<u32>,
        #[serde(rename = "ref", default)]
        element_ref: Option<String>,
        #[serde(default)]
        target: Option<NodeTarget>,
        #[serde(default)]
        target_window: Option<String>,
        #[serde(default = "default_true")]
        auto_rescan: bool,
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
    /// Điền chữ hoặc đặt giá trị số vào ô nhập liệu/slider qua UIA ValuePattern -> RangeValuePattern
    SetNodeValue {
        #[serde(default)]
        node_id: Option<u32>,
        #[serde(rename = "ref", default)]
        element_ref: Option<String>,
        #[serde(default)]
        target: Option<NodeTarget>,
        #[serde(default)]
        target_window: Option<String>,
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
        #[serde(default)]
        x: Option<f64>,
        #[serde(default)]
        y: Option<f64>,
        delta: i32,
        #[serde(default)]
        normalized: bool,
        #[serde(default)]
        monitor_index: Option<usize>,
        #[serde(default)]
        node_id: Option<u32>,
        #[serde(rename = "ref", default)]
        element_ref: Option<String>,
        #[serde(default)]
        target: Option<NodeTarget>,
        #[serde(default)]
        target_window: Option<String>,
        #[serde(default = "default_true")]
        auto_rescan: bool,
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
        #[serde(default)]
        quiet_ms: Option<u64>,
        #[serde(default)]
        stable_ticks: Option<u32>,
    },
}

impl BatchStep {
    pub fn op_name(&self) -> &'static str {
        match self {
            BatchStep::ClickPoint { .. } => "click_point",
            BatchStep::ClickNode { .. } => "click_node",
            BatchStep::ReadNode { .. } => "read_node",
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
    pub coord_space: CoordSpace,
    pub image_frame: Option<ImageFrame>,
    pub highlight: bool,
    pub dry_run: bool,
    pub background: bool,
    pub abort_on_mouse_move: bool,
    pub verify: bool,
    pub require_verify: bool,
    pub auto_settle: bool,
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
    pub reads: Option<Vec<NodeReadReport>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub steps: Option<Vec<StepReport>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub logs: Option<Vec<String>>,
    /// Tọa độ vật lý của cú click cuối cùng (nội bộ, dùng cho return_click_roi)
    #[serde(skip)]
    pub last_click_point: Option<(i32, i32)>,
}

impl BatchReport {
    fn base(status: &str, completed_steps: usize, total_steps: usize, elapsed_ms: u64) -> Self {
        Self {
            status: status.to_string(),
            completed_steps,
            total_steps,
            elapsed_ms,
            verified: None,
            error: None,
            interrupted_reason: None,
            occluded_by: None,
            ambiguous: None,
            candidates: None,
            next_actions: None,
            reads: None,
            steps: None,
            logs: None,
            last_click_point: None,
        }
    }
}

/// Quy đổi tọa độ từ hệ tọa độ cấp batch (physical / norm1000 / image_px) sang pixel vật lý; reject khi ngoài biên
pub fn resolve_xy_in_space(
    topo: &DisplayTopology,
    coord_space: CoordSpace,
    image_frame: Option<&ImageFrame>,
    frame_invalidated: bool,
    x: f64,
    y: f64,
    normalized: bool,
    monitor_index: Option<usize>,
) -> Result<(i32, i32), (bool, String)> {
    match coord_space {
        CoordSpace::Physical => {
            if !x.is_finite() || !y.is_finite() {
                return Err((false, "Tọa độ không phải số hữu hạn".to_string()));
            }
            if normalized {
                if !(0.0..=1.0).contains(&x) || !(0.0..=1.0).contains(&y) {
                    return Err((
                        false,
                        format!("Tọa độ normalized ({}, {}) vượt ngoài phạm vi [0..1]", x, y),
                    ));
                }
                Ok(topo.normalized_to_physical(monitor_index, x, y))
            } else {
                Ok((x.round() as i32, y.round() as i32))
            }
        }
        CoordSpace::Norm1000 => {
            if frame_invalidated {
                return Err((
                    true,
                    "stale_frame: Frame ảnh đã mất hiệu lực do thao tác chuyển cửa sổ/chờ trước đó trong batch. Hãy gọi desktop_observe lại.".to_string(),
                ));
            }
            let Some(img) = image_frame else {
                return Err((
                    true,
                    "stale_frame: coord_space='norm1000' yêu cầu frame_id khớp ảnh desktop_observe gần nhất".to_string(),
                ));
            };
            if !x.is_finite() || !y.is_finite() || !(0.0..=1000.0).contains(&x) || !(0.0..=1000.0).contains(&y) {
                return Err((
                    false,
                    format!(
                        "Tọa độ norm1000 ({}, {}) nằm ngoài phạm vi hợp lệ [0..1000] (từ chối, không clamp)",
                        x, y
                    ),
                ));
            }
            let max_dx = img.capture.width.saturating_sub(1).max(0) as f64;
            let max_dy = img.capture.height.saturating_sub(1).max(0) as f64;
            let px = img.capture.x + ((x / 1000.0) * max_dx).round() as i32;
            let py = img.capture.y + ((y / 1000.0) * max_dy).round() as i32;
            Ok((px, py))
        }
        CoordSpace::ImagePx => {
            if frame_invalidated {
                return Err((
                    true,
                    "stale_frame: Frame ảnh đã mất hiệu lực do thao tác chuyển cửa sổ/chờ trước đó trong batch. Hãy gọi desktop_observe lại.".to_string(),
                ));
            }
            let Some(img) = image_frame else {
                return Err((
                    true,
                    "stale_frame: coord_space='image_px' yêu cầu frame_id khớp ảnh desktop_observe gần nhất".to_string(),
                ));
            };
            let dw = img.delivered.0 as f64;
            let dh = img.delivered.1 as f64;
            if !x.is_finite() || !y.is_finite() || x < 0.0 || x >= dw || y < 0.0 || y >= dh {
                return Err((
                    false,
                    format!(
                        "Tọa độ image_px ({}, {}) nằm ngoài kích thước ảnh delivered {}x{} (từ chối, không clamp)",
                        x, y, img.delivered.0, img.delivered.1
                    ),
                ));
            }
            let denom_x = (dw - 1.0).max(1.0);
            let denom_y = (dh - 1.0).max(1.0);
            let max_dx = img.capture.width.saturating_sub(1).max(0) as f64;
            let max_dy = img.capture.height.saturating_sub(1).max(0) as f64;
            let px = img.capture.x + ((x / denom_x) * max_dx).round() as i32;
            let py = img.capture.y + ((y / denom_y) * max_dy).round() as i32;
            Ok((px, py))
        }
    }
}

/// Tính vùng ROI 160x160 kẹp trong virtual_bounds và trả tọa độ tương đối chính xác của điểm click bên trong ROI
pub fn compute_clamped_click_roi(virtual_bounds: Rect, cx: i32, cy: i32, size: i32) -> Option<(Rect, i32, i32)> {
    if virtual_bounds.width <= 0 || virtual_bounds.height <= 0 || size <= 0 {
        return None;
    }
    let w = size.min(virtual_bounds.width).max(1);
    let h = size.min(virtual_bounds.height).max(1);
    let max_x = virtual_bounds.x + virtual_bounds.width - w;
    let max_y = virtual_bounds.y + virtual_bounds.height - h;
    let rx = (cx - w / 2).clamp(virtual_bounds.x, max_x);
    let ry = (cy - h / 2).clamp(virtual_bounds.y, max_y);
    let rel_x = (cx - rx).clamp(0, w - 1);
    let rel_y = (cy - ry).clamp(0, h - 1);
    Some((
        Rect {
            x: rx,
            y: ry,
            width: w,
            height: h,
        },
        rel_x,
        rel_y,
    ))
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

/// Kiểm tra biên vùng hiển thị vật lý và hit-test WindowFromPoint chống bấm xuyên qua cửa sổ/modal che phủ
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
                if score > 0 { Some((n, score)) } else { None }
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

/// Tìm và tự động quét lại (auto_rescan) khi node_id bị stale hoặc nhắm vào cửa sổ nền target_window
#[allow(clippy::too_many_arguments)]
fn resolve_node_with_rescan(
    uia: &UiaWorker,
    cached_nodes: &[UiNode],
    expected_hwnd: Option<isize>,
    target_window: Option<&str>,
    node_id: Option<u32>,
    element_ref: Option<&str>,
    target: Option<&NodeTarget>,
    auto_rescan: bool,
) -> Result<UiNode, String> {
    let explicit_hwnd = target_window
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(window::resolve_hwnd)
        .map(|w| w.hwnd);

    let use_cache = explicit_hwnd.is_none()
        || cached_nodes
            .first()
            .map(|n| Some(n.hwnd) == explicit_hwnd)
            .unwrap_or(false);
    if use_cache {
        if let Some(n) = resolve_node_in_slice(cached_nodes, node_id, element_ref, target) {
            return Ok(n.clone());
        }
    }

    if auto_rescan && (element_ref.is_some() || target.is_some() || explicit_hwnd.is_some()) {
        let scan_hwnd = explicit_hwnd
            .or(expected_hwnd)
            .or_else(|| window::get_active_window().map(|w| w.hwnd));
        if let Some(h) = scan_hwnd {
            if let Ok((fresh_nodes, _)) = uia.snapshot(h, 260, 16, 700) {
                let id_for_fresh = if explicit_hwnd.is_some() { node_id } else { None };
                if let Some(n) =
                    resolve_node_in_slice(&fresh_nodes, id_for_fresh, element_ref, target)
                {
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

    let fail_dry = |status: &str,
                    idx: usize,
                    err: Option<String>,
                    occ: Option<OccludedBy>,
                    amb: Option<Vec<FoundMatch>>,
                    hints: Option<Vec<String>>,
                    step_reports: Vec<StepReport>,
                    logs: Vec<String>| {
        let mut r = BatchReport::base(status, idx, steps.len(), start.elapsed().as_millis() as u64);
        r.error = err;
        r.occluded_by = occ;
        if let Some(cands) = amb {
            r.ambiguous = Some(true);
            r.candidates = Some(cands);
        }
        r.next_actions = hints;
        r.steps = Some(step_reports);
        r.logs = Some(logs);
        r
    };

    for (idx, step) in steps.iter().enumerate() {
        let s0 = Instant::now();
        let detail = match step {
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
                        return fail_dry(
                            "dry_run_blocked",
                            idx,
                            verdict.reason,
                            None,
                            None,
                            Some(vec!["Xác nhận người dùng rồi truyền confirm_token='ALLOW_RISKY'".to_string()]),
                            step_reports,
                            logs,
                        );
                    }
                }
                let (px, py) = match resolve_xy_in_space(
                    topo,
                    opts.coord_space,
                    opts.image_frame.as_ref(),
                    false,
                    *x,
                    *y,
                    *normalized,
                    *monitor_index,
                ) {
                    Ok(pt) => pt,
                    Err((is_stale, msg)) => {
                        return fail_dry(
                            if is_stale { "stale_frame" } else { "dry_run_failed" },
                            idx,
                            Some(msg),
                            None,
                            None,
                            Some(vec!["desktop_observe(image_mode='window')".to_string()]),
                            step_reports,
                            logs,
                        );
                    }
                };
                if let Err((msg, occ)) = validate_click_target(topo, px, py, None, false) {
                    return fail_dry("dry_run_failed", idx, Some(msg), occ, None, None, step_reports, logs);
                }
                shapes.push(OverlayShape::Circle { x: px, y: py, radius: 16.0, color: amber.clone() });
                shapes.push(OverlayShape::Crosshair { x: px, y: py, color: amber.clone() });
                format!("[dry-run] click_point({}, {})", px, py)
            }
            BatchStep::ClickNode {
                node_id,
                element_ref,
                target,
                target_window,
                anchor,
                auto_rescan,
                ..
            } => {
                let node = match resolve_node_with_rescan(
                    uia,
                    cached_nodes,
                    cached_hwnd,
                    target_window.as_deref(),
                    *node_id,
                    element_ref.as_deref(),
                    target.as_ref(),
                    *auto_rescan,
                ) {
                    Ok(n) => n,
                    Err(e) => {
                        return fail_dry(
                            "dry_run_failed",
                            idx,
                            Some(e),
                            None,
                            None,
                            Some(vec![
                                "desktop_observe(uia_mode='full')".to_string(),
                                "desktop_find(query=..., scope='all_visible')".to_string(),
                            ]),
                            step_reports,
                            logs,
                        );
                    }
                };
                let verdict = assess_ui_target(&node.name);
                if verdict.level != RiskLevel::Safe && !is_confirmed(opts.confirm_token) {
                    return fail_dry("dry_run_blocked", idx, verdict.reason, None, None, None, step_reports, logs);
                }
                shapes.push(OverlayShape::Box { bounds: node.bounds, color: amber.clone() });
                let (cx, cy) = compute_anchor_point(node.bounds, *anchor);
                format!("[dry-run] click_node(#{} '{}' @ {},{})", node.id, node.name, cx, cy)
            }
            BatchStep::ReadNode {
                node_id,
                element_ref,
                target,
                target_window,
                auto_rescan,
            } => {
                let node = match resolve_node_with_rescan(
                    uia,
                    cached_nodes,
                    cached_hwnd,
                    target_window.as_deref(),
                    *node_id,
                    element_ref.as_deref(),
                    target.as_ref(),
                    *auto_rescan,
                ) {
                    Ok(n) => n,
                    Err(e) => return fail_dry("dry_run_failed", idx, Some(e), None, None, None, step_reports, logs),
                };
                shapes.push(OverlayShape::Box { bounds: node.bounds, color: amber.clone() });
                format!("[dry-run] read_node(#{} '{}')", node.id, node.name)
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
                    return fail_dry("dry_run_blocked", idx, verdict.reason, None, None, None, step_reports, logs);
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
                            return fail_dry(
                                "ambiguous",
                                idx,
                                Some(reason),
                                None,
                                Some(matches.into_iter().take(3).collect()),
                                Some(vec!["Chọn đúng ref hoặc role từ candidates rồi gọi lại".to_string()]),
                                step_reports,
                                logs,
                            );
                        }
                        let top = &matches[0];
                        shapes.push(OverlayShape::Box { bounds: top.bounds, color: amber.clone() });
                        format!("[dry-run] click_query('{}' -> {} '{}' @ {:?})", query, top.source, top.text, top.center)
                    }
                    Ok(_) => {
                        return fail_dry(
                            "dry_run_failed",
                            idx,
                            Some(format!("Không tìm thấy mục tiêu khớp '{}'", query)),
                            None,
                            None,
                            Some(vec!["Thử scope='all_visible' hoặc desktop_observe(image_mode='roi')".to_string()]),
                            step_reports,
                            logs,
                        );
                    }
                    Err(e) => return fail_dry("dry_run_failed", idx, Some(e), None, None, None, step_reports, logs),
                }
            }
            BatchStep::SetNodeValue {
                node_id,
                element_ref,
                target,
                target_window,
                auto_rescan,
                text,
                ..
            } => {
                let node = match resolve_node_with_rescan(
                    uia,
                    cached_nodes,
                    cached_hwnd,
                    target_window.as_deref(),
                    *node_id,
                    element_ref.as_deref(),
                    target.as_ref(),
                    *auto_rescan,
                ) {
                    Ok(n) => n,
                    Err(e) => {
                        return fail_dry(
                            "dry_run_failed",
                            idx,
                            Some(e),
                            None,
                            None,
                            Some(vec!["desktop_observe(uia_mode='full')".to_string()]),
                            step_reports,
                            logs,
                        );
                    }
                };
                shapes.push(OverlayShape::Box { bounds: node.bounds, color: amber.clone() });
                format!("[dry-run] set_node_value(#{} '{}', {} chars)", node.id, node.name, text.chars().count())
            }
            BatchStep::Drag { from_x, from_y, to_x, to_y, normalized, monitor_index, .. } => {
                let (sx, sy) = match resolve_xy_in_space(
                    topo, opts.coord_space, opts.image_frame.as_ref(), false, *from_x, *from_y, *normalized, *monitor_index,
                ) {
                    Ok(pt) => pt,
                    Err((is_stale, msg)) => {
                        return fail_dry(if is_stale { "stale_frame" } else { "dry_run_failed" }, idx, Some(msg), None, None, None, step_reports, logs);
                    }
                };
                let (ex, ey) = match resolve_xy_in_space(
                    topo, opts.coord_space, opts.image_frame.as_ref(), false, *to_x, *to_y, *normalized, *monitor_index,
                ) {
                    Ok(pt) => pt,
                    Err((is_stale, msg)) => {
                        return fail_dry(if is_stale { "stale_frame" } else { "dry_run_failed" }, idx, Some(msg), None, None, None, step_reports, logs);
                    }
                };
                shapes.push(OverlayShape::Box {
                    bounds: Rect {
                        x: sx.min(ex),
                        y: sy.min(ey),
                        width: (ex - sx).abs().max(8),
                        height: (ey - sy).abs().max(8),
                    },
                    color: amber.clone(),
                });
                format!("[dry-run] drag({},{})->({},{})", sx, sy, ex, ey)
            }
            BatchStep::Move { x, y, normalized, monitor_index } => {
                let (px, py) = match resolve_xy_in_space(
                    topo, opts.coord_space, opts.image_frame.as_ref(), false, *x, *y, *normalized, *monitor_index,
                ) {
                    Ok(pt) => pt,
                    Err((is_stale, msg)) => {
                        return fail_dry(if is_stale { "stale_frame" } else { "dry_run_failed" }, idx, Some(msg), None, None, None, step_reports, logs);
                    }
                };
                shapes.push(OverlayShape::Crosshair { x: px, y: py, color: amber.clone() });
                format!("[dry-run] move({}, {})", px, py)
            }
            BatchStep::Scroll { x, y, delta, normalized, monitor_index, node_id, element_ref, .. } => {
                if node_id.is_some() || element_ref.is_some() {
                    format!("[dry-run] scroll_node(delta={})", delta)
                } else {
                    let (px, py) = match resolve_xy_in_space(
                        topo, opts.coord_space, opts.image_frame.as_ref(), false, x.unwrap_or(0.0), y.unwrap_or(0.0), *normalized, *monitor_index,
                    ) {
                        Ok(pt) => pt,
                        Err((is_stale, msg)) => {
                            return fail_dry(if is_stale { "stale_frame" } else { "dry_run_failed" }, idx, Some(msg), None, None, None, step_reports, logs);
                        }
                    };
                    format!("[dry-run] scroll({}, {} delta={})", px, py, delta)
                }
            }
            BatchStep::TypeText { text } => format!("[dry-run] type_text({} chars)", text.chars().count()),
            BatchStep::PressKey { chord } => format!("[dry-run] press_key({:?})", chord),
            BatchStep::ClipboardPaste { text } => format!("[dry-run] clipboard_paste({} chars)", text.chars().count()),
            BatchStep::FocusWindow { target } => format!("[dry-run] focus_window('{}')", target),
            BatchStep::Wait { ms } => format!("[dry-run] wait({}ms)", ms),
            BatchStep::WaitFor { condition, target, timeout_ms, .. } => {
                format!("[dry-run] wait_for({:?}, {:?}, {}ms)", condition, target, timeout_ms)
            }
        };

        logs.push(detail.clone());
        step_reports.push(StepReport {
            index: idx,
            op: step.op_name().to_string(),
            status: "dry_run".to_string(),
            verified: None,
            settled: None,
            elapsed_ms: s0.elapsed().as_millis() as u64,
            detail,
            occluded_by: None,
        });
    }

    if opts.highlight && !shapes.is_empty() {
        overlay.draw(topo.virtual_bounds, shapes, 2500);
    }

    let mut r = BatchReport::base("dry_run_preview", steps.len(), steps.len(), start.elapsed().as_millis() as u64);
    if opts.trace {
        r.steps = Some(step_reports);
    }
    r.logs = Some(logs);
    r
}

enum StepErr {
    Failed(String, Option<Vec<String>>),
    StaleFrame(String),
    Occluded(String, OccludedBy),
    Ambiguous(String, Vec<FoundMatch>),
    ForegroundDenied(String),
}

/// Thực thi chuỗi tối đa 25 bước liên tiếp với tốc độ cao, hit-test, act->verify, auto-settle và 6 Background UIA patterns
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
        let mut r = BatchReport::base("rejected", 0, steps.len(), 0);
        r.error = Some("act_batch yêu cầu từ 1 đến 25 bước".to_string());
        return r;
    }

    let cached_hwnd = fence.and_then(|f| f.expected_hwnd);

    if let Some(f) = fence {
        if let Some(ref exp_hash) = f.expected_topology_hash {
            if exp_hash != &topo.topology_hash {
                let mut r = BatchReport::base("stale_fence", 0, steps.len(), 0);
                r.error = Some("Bố cục màn hình/DPI đã thay đổi so với frame_id trước. Hãy observe lại.".to_string());
                r.next_actions = Some(vec!["desktop_observe(uia_mode='full')".to_string()]);
                return r;
            }
        }
    }

    if opts.dry_run {
        return preview_dry_run(steps, topo, cached_nodes, cached_hwnd, uia, overlay, opts);
    }

    if let Some(reason) = watchdog::check_session_killed() {
        let mut r = BatchReport::base("blocked_by_kill_switch", 0, steps.len(), 0);
        r.error = Some(format!(
            "Hệ thống đang tạm khóa ({}). Gọi safety_control(action=\"reset\") sau khi người dùng sẵn sàng.",
            reason
        ));
        r.interrupted_reason = Some(reason.to_string());
        r.next_actions = Some(vec!["safety_control(action='reset')".to_string()]);
        return r;
    }

    let canvas: Rect = topo.virtual_bounds;
    let primary_bounds = topo.primary().map(|m| m.bounds).unwrap_or(topo.virtual_bounds);
    let mut logs = Vec::with_capacity(steps.len());
    let mut step_reports = Vec::with_capacity(steps.len());
    let mut reads: Vec<NodeReadReport> = Vec::new();
    let mut completed = 0usize;
    let mut current_expected_hwnd = cached_hwnd;
    let mut image_frame_invalidated = false;
    let mut last_click_point: Option<(i32, i32)> = None;
    let bg_saved_fg = if opts.background {
        window::get_active_window().map(|w| w.hwnd)
    } else {
        None
    };
    let restore_bg_fg = |target_hwnd: Option<isize>| {
        if let Some(prev_h) = bg_saved_fg {
            if target_hwnd != Some(prev_h) {
                if let Some(cur) = window::get_active_window() {
                    if cur.hwnd != prev_h {
                        let _ = window::focus_window(prev_h);
                    }
                }
            }
        }
    };
    let attach_reads = |r: &mut BatchReport, reads: Vec<NodeReadReport>| {
        if !reads.is_empty() {
            r.reads = Some(reads);
        }
    };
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
        if let Some(reason) = watchdog::check_interrupted() {
            watchdog::end_batch_guard();
            let mut r = BatchReport::base("interrupted", completed, steps.len(), start.elapsed().as_millis() as u64);
            r.verified = Some(false);
            r.error = Some(format!("Dừng khẩn cấp tại bước {}: {}", idx + 1, reason));
            r.interrupted_reason = Some(reason.to_string());
            r.next_actions = Some(vec!["safety_control(action='reset')".to_string()]);
            attach_reads(&mut r, reads);
            r.steps = Some(step_reports);
            r.logs = Some(logs);
            return r;
        }

        if opts.fence_mode == FenceMode::Strict && !opts.background {
            if let Some(exp_hwnd) = current_expected_hwnd {
                if !matches!(
                    step,
                    BatchStep::FocusWindow { .. } | BatchStep::ClickQuery { .. } | BatchStep::ReadNode { .. }
                ) {
                    if let Some(fg) = window::get_active_window() {
                        if fg.hwnd != exp_hwnd {
                            watchdog::end_batch_guard();
                            let mut r = BatchReport::base("stale_fence", completed, steps.len(), start.elapsed().as_millis() as u64);
                            r.verified = Some(false);
                            r.error = Some(format!(
                                "DisplayFrameFence (strict): Cửa sổ foreground đổi sang '{}' ({}) tại bước {}",
                                fg.title, fg.hwnd_hex, idx + 1
                            ));
                            r.occluded_by = Some(OccludedBy {
                                hwnd: fg.hwnd,
                                hwnd_hex: fg.hwnd_hex,
                                title: fg.title,
                                process: fg.process_name,
                            });
                            r.next_actions = Some(vec!["Thêm op='focus_window' hoặc gọi desktop_observe lại".to_string()]);
                            attach_reads(&mut r, reads);
                            r.steps = Some(step_reports);
                            r.logs = Some(logs);
                            return r;
                        }
                    }
                }
            }
        }

        let mut step_settled: Option<bool> = None;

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
                        blocked_reason = Some(verdict.reason.unwrap_or_else(|| "Bị chặn bởi OWASP LLM06".to_string()));
                    }
                }
                if let Some(reason) = blocked_reason {
                    Err(StepErr::Failed(reason, None))
                } else {
                    match resolve_xy_in_space(
                        topo,
                        opts.coord_space,
                        opts.image_frame.as_ref(),
                        image_frame_invalidated,
                        *x,
                        *y,
                        *normalized,
                        *monitor_index,
                    ) {
                        Err((true, msg)) => Err(StepErr::StaleFrame(msg)),
                        Err((false, msg)) => Err(StepErr::Failed(msg, None)),
                        Ok((px, py)) => {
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
                                        last_click_point = Some((px, py));
                                        let v = pre.map(|p| evaluate_post_verify(uia, topo, &p, None));
                                        (msg, v)
                                    })
                                }
                            }
                        }
                    }
                }
            }
            BatchStep::ClickNode {
                node_id,
                element_ref,
                target,
                target_window,
                uia_action,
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
                    target_window.as_deref(),
                    *node_id,
                    element_ref.as_deref(),
                    target.as_ref(),
                    *auto_rescan,
                ) {
                    Ok(node) => {
                        let verdict = assess_ui_target(&node.name);
                        if verdict.level != RiskLevel::Safe && !is_confirmed(opts.confirm_token) {
                            Err(StepErr::Failed(
                                verdict.reason.unwrap_or_else(|| "Bị chặn bởi OWASP LLM06".to_string()),
                                None,
                            ))
                        } else {
                            let (cx, cy) = compute_anchor_point(node.bounds, *anchor);
                            let node_hwnd = if node.hwnd != 0 { Some(node.hwnd) } else { current_expected_hwnd };
                            if opts.highlight {
                                overlay.flash_box(canvas, node.bounds);
                            }
                            let pre = if effective_verify {
                                Some(capture_pre_verify(topo, uia, Some((cx, cy)), false))
                            } else {
                                None
                            };

                            let is_primary_single = *count == 1 && *button == MouseButton::Left;
                            let explicit_pattern = *uia_action != UiaAction::Auto;

                            // Chỉ dùng UIA pattern khi thao tác là 1 lần bấm nút chính; tránh âm thầm bỏ qua right-click/double-click
                            let res = if (explicit_pattern || opts.background) && !is_primary_single {
                                Err(StepErr::Failed(
                                    format!(
                                        "click_node với background={} hoặc uia_action={:?} không hỗ trợ button={:?}, count={} (UIA pattern chỉ thực hiện 1 hành động chính; đặt background=false và uia_action='auto' để right-click/double-click)",
                                        opts.background, uia_action, button, count
                                    ),
                                    None,
                                ))
                            } else if explicit_pattern || opts.background || (is_primary_single && *prefer_invoke) {
                                let loc = NodeLocator::from_node(&node);
                                let pat_res = uia.perform_action(loc, *uia_action, -3);
                                // Luôn khôi phục foreground khi background=true kể cả khi action lỗi
                                if opts.background {
                                    restore_bg_fg(node_hwnd);
                                }
                                match pat_res {
                                    Ok(pat_name) => Ok(format!(
                                        "bg_click_node(#{} '{}' via {})",
                                        node.id, node.name, pat_name
                                    )),
                                    Err(err) if explicit_pattern || opts.background => {
                                        // Không tự ý fallback sang click chuột khi caller ép pattern cụ thể hoặc bật background
                                        Err(StepErr::Failed(err, None))
                                    }
                                    Err(_) => {
                                        match validate_click_target(topo, cx, cy, node_hwnd, true) {
                                            Err((msg, Some(occ))) => Err(StepErr::Occluded(msg, occ)),
                                            Err((msg, None)) => Err(StepErr::Failed(msg, None)),
                                            Ok(()) => click_physical(topo, cx, cy, *button, *count)
                                                .map(|_| {
                                                    format!(
                                                        "click_node(#{} '{}' [{}] @ {},{})",
                                                        node.id, node.name, node.stable_ref, cx, cy
                                                    )
                                                })
                                                .map_err(|e| StepErr::Failed(e, None)),
                                        }
                                    }
                                }
                            } else {
                                match validate_click_target(topo, cx, cy, node_hwnd, true) {
                                    Err((msg, Some(occ))) => Err(StepErr::Occluded(msg, occ)),
                                    Err((msg, None)) => Err(StepErr::Failed(msg, None)),
                                    Ok(()) => click_physical(topo, cx, cy, *button, *count)
                                        .map(|_| {
                                            format!(
                                                "click_node(#{} '{}' [{}] @ {},{})",
                                                node.id, node.name, node.stable_ref, cx, cy
                                            )
                                        })
                                        .map_err(|e| StepErr::Failed(e, None)),
                                }
                            };

                            res.map(|msg| {
                                last_click_point = Some((cx, cy));
                                if opts.auto_settle {
                                    step_settled = Some(settle_briefly(uia, primary_bounds, node_hwnd));
                                }
                                let v = pre.map(|p| evaluate_post_verify(uia, topo, &p, None));
                                (msg, v)
                            })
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
            BatchStep::ReadNode {
                node_id,
                element_ref,
                target,
                target_window,
                auto_rescan,
            } => {
                match resolve_node_with_rescan(
                    uia,
                    cached_nodes,
                    current_expected_hwnd,
                    target_window.as_deref(),
                    *node_id,
                    element_ref.as_deref(),
                    target.as_ref(),
                    *auto_rescan,
                ) {
                    Ok(node) => {
                        let loc = NodeLocator::from_node(&node);
                        match uia.read_node(loc) {
                            Ok(data) => {
                                let detail = format!(
                                    "read_node(#{} '{}' via {} = {} chars)",
                                    node.id,
                                    node.name,
                                    data.source,
                                    data.text.chars().count()
                                );
                                reads.push(NodeReadReport {
                                    step_index: idx,
                                    node_id: node.id,
                                    element_ref: if node.stable_ref.is_empty() {
                                        None
                                    } else {
                                        Some(node.stable_ref.clone())
                                    },
                                    role: node.role.clone(),
                                    name: node.name.clone(),
                                    data,
                                });
                                // read_node là thao tác chỉ đọc, không được tính là bằng chứng thay đổi UI cho require_verify
                                Ok((detail, None))
                            }
                            Err(e) => Err(StepErr::Failed(e, None)),
                        }
                    }
                    Err(e) => Err(StepErr::Failed(
                        e,
                        Some(vec!["desktop_observe(uia_mode='full')".to_string()]),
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
                        q_verdict.reason.unwrap_or_else(|| "Bị chặn bởi OWASP LLM06".to_string()),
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
                                if !final_matches.is_empty() && final_matches[0].score >= *min_score {
                                    break;
                                }
                            }
                            Err(e) => find_err = Some(e),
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
                                t_verdict.reason.unwrap_or_else(|| "Bị chặn bởi OWASP LLM06".to_string()),
                                None,
                            ))
                        } else {
                            let mut chosen = top.clone();
                            let mut focus_denied_err: Option<String> = None;
                            let mut reground_failed_err: Option<String> = None;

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
                                                    if let Some(fresh) = re_out.matches.into_iter().find(|m| {
                                                        m.hwnd == Some(focused.hwnd) && m.pid == Some(focused.pid)
                                                    }) {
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
                                            Err(e) => focus_denied_err = Some(e),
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

                                let res = if opts.background {
                                    if *count != 1 || *button != MouseButton::Left {
                                        Err(StepErr::Failed(
                                            format!(
                                                "click_query ở chế độ background=true không hỗ trợ button={:?}, count={} (đặt background=false để right-click/double-click)",
                                                button, count
                                            ),
                                            None,
                                        ))
                                    } else {
                                        let loc = NodeLocator {
                                            hwnd: chosen.hwnd.unwrap_or(0),
                                            bounds: chosen.bounds,
                                            role: chosen.role.clone(),
                                            name: chosen.text.clone(),
                                            automation_id: String::new(),
                                        };
                                        let pat_res = uia.perform_action(loc, UiaAction::Auto, 0);
                                        restore_bg_fg(chosen.hwnd);
                                        pat_res
                                            .map(|pat| {
                                                format!(
                                                    "bg_click_query('{}' -> {} '{}' via {})",
                                                    query, chosen.source, chosen.text, pat
                                                )
                                            })
                                            .map_err(|e| StepErr::Failed(e, None))
                                    }
                                } else {
                                    match validate_click_target(topo, cx, cy, chosen.hwnd, true) {
                                        Err((msg, Some(occ))) => Err(StepErr::Occluded(msg, occ)),
                                        Err((msg, None)) => Err(StepErr::Failed(msg, None)),
                                        Ok(()) => click_physical(topo, cx, cy, *button, *count)
                                            .map(|_| {
                                                format!(
                                                    "click_query('{}' -> {} '{}' @ {},{})",
                                                    query, chosen.source, chosen.text, cx, cy
                                                )
                                            })
                                            .map_err(|e| StepErr::Failed(e, None)),
                                    }
                                };

                                res.map(|msg| {
                                    last_click_point = Some((cx, cy));
                                    if opts.auto_settle {
                                        step_settled = Some(settle_briefly(uia, primary_bounds, chosen.hwnd));
                                    }
                                    let v = pre.map(|p| evaluate_post_verify(uia, topo, &p, None));
                                    (msg, v)
                                })
                            }
                        }
                    }
                }
            }
            BatchStep::SetNodeValue {
                node_id,
                element_ref,
                target,
                target_window,
                auto_rescan,
                text,
                fallback_to_input,
            } => {
                match resolve_node_with_rescan(
                    uia,
                    cached_nodes,
                    current_expected_hwnd,
                    target_window.as_deref(),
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
                        let loc = NodeLocator::from_node(&node);
                        let node_hwnd = if node.hwnd != 0 { Some(node.hwnd) } else { None };
                        let set_res = uia.set_node_value(loc, text.clone());
                        if opts.background {
                            restore_bg_fg(node_hwnd);
                        }
                        match set_res {
                            Ok(pat_name) => {
                                let v = pre.map(|p| evaluate_post_verify(uia, topo, &p, None));
                                Ok((
                                    format!(
                                        "set_node_value(#{} '{}', {} chars via {})",
                                        node.id,
                                        node.name,
                                        text.chars().count(),
                                        pat_name
                                    ),
                                    v,
                                ))
                            }
                            Err(_) if *fallback_to_input && !opts.background => {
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
                            Err(err) => Err(StepErr::Failed(err, None)),
                        }
                    }
                    Err(e) => Err(StepErr::Failed(
                        e,
                        Some(vec!["desktop_observe(uia_mode='full')".to_string()]),
                    )),
                }
            }
            BatchStep::Move { x, y, normalized, monitor_index } => {
                match resolve_xy_in_space(
                    topo, opts.coord_space, opts.image_frame.as_ref(), image_frame_invalidated, *x, *y, *normalized, *monitor_index,
                ) {
                    Err((true, msg)) => Err(StepErr::StaleFrame(msg)),
                    Err((false, msg)) => Err(StepErr::Failed(msg, None)),
                    Ok((px, py)) => match validate_click_target(topo, px, py, None, false) {
                        Err((msg, _)) => Err(StepErr::Failed(msg, None)),
                        Ok(()) => move_mouse_physical(topo, px, py)
                            .map(|_| (format!("move({}, {})", px, py), None))
                            .map_err(|e| StepErr::Failed(e, None)),
                    },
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
                let p1 = resolve_xy_in_space(
                    topo, opts.coord_space, opts.image_frame.as_ref(), image_frame_invalidated, *from_x, *from_y, *normalized, *monitor_index,
                );
                let p2 = resolve_xy_in_space(
                    topo, opts.coord_space, opts.image_frame.as_ref(), image_frame_invalidated, *to_x, *to_y, *normalized, *monitor_index,
                );
                match (p1, p2) {
                    (Err((true, msg)), _) | (_, Err((true, msg))) => Err(StepErr::StaleFrame(msg)),
                    (Err((false, msg)), _) | (_, Err((false, msg))) => Err(StepErr::Failed(msg, None)),
                    (Ok((sx, sy)), Ok((ex, ey))) => {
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
                }
            }
            BatchStep::Scroll {
                x,
                y,
                delta,
                normalized,
                monitor_index,
                node_id,
                element_ref,
                target,
                target_window,
                auto_rescan,
            } => {
                let has_node_selector =
                    node_id.is_some() || element_ref.is_some() || target.is_some();
                if has_node_selector {
                    match resolve_node_with_rescan(
                        uia,
                        cached_nodes,
                        current_expected_hwnd,
                        target_window.as_deref(),
                        *node_id,
                        element_ref.as_deref(),
                        target.as_ref(),
                        *auto_rescan,
                    ) {
                        Ok(node) => {
                            let (cx, cy) = node.bounds.center();
                            let pre = if effective_verify {
                                Some(capture_pre_verify(topo, uia, Some((cx, cy)), false))
                            } else {
                                None
                            };
                            let loc = NodeLocator::from_node(&node);
                            let node_hwnd = if node.hwnd != 0 { Some(node.hwnd) } else { None };
                            let scroll_res = uia.perform_action(loc, UiaAction::Scroll, *delta);
                            if opts.background {
                                restore_bg_fg(node_hwnd);
                            }
                            match scroll_res {
                                Ok(pat) => {
                                    let v = pre.map(|p| evaluate_post_verify(uia, topo, &p, None));
                                    Ok((format!("scroll_node(#{} '{}' via {})", node.id, node.name, pat), v))
                                }
                                Err(err) if opts.background => Err(StepErr::Failed(err, None)),
                                Err(_) => scroll_physical(topo, cx, cy, *delta)
                                    .map(|_| {
                                        let v = pre.map(|p| evaluate_post_verify(uia, topo, &p, None));
                                        (format!("scroll({}, {} delta={})", cx, cy, delta), v)
                                    })
                                    .map_err(|e| StepErr::Failed(e, None)),
                            }
                        }
                        Err(e) => Err(StepErr::Failed(e, None)),
                    }
                } else if opts.background {
                    Err(StepErr::Failed(
                        "scroll ở chế độ background=true yêu cầu truyền node_id, ref hoặc target".to_string(),
                        None,
                    ))
                } else {
                    match resolve_xy_in_space(
                        topo,
                        opts.coord_space,
                        opts.image_frame.as_ref(),
                        image_frame_invalidated,
                        x.unwrap_or(0.0),
                        y.unwrap_or(0.0),
                        *normalized,
                        *monitor_index,
                    ) {
                        Err((true, msg)) => Err(StepErr::StaleFrame(msg)),
                        Err((false, msg)) => Err(StepErr::Failed(msg, None)),
                        Ok((px, py)) => match validate_click_target(topo, px, py, None, false) {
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
                        },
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
                        if opts.auto_settle {
                            step_settled = Some(settle_briefly(uia, primary_bounds, current_expected_hwnd));
                        }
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
                        if opts.auto_settle {
                            step_settled = Some(settle_briefly(uia, primary_bounds, current_expected_hwnd));
                        }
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
                        // Chuyển cửa sổ làm vô hiệu frame ảnh trước đó cho các bước tọa độ ảnh về sau
                        image_frame_invalidated = true;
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
                quiet_ms,
                stable_ticks,
            } => {
                let prev_fg = window::get_active_window().map(|w| w.hwnd);
                let out = wait_for_condition_ext(
                    uia,
                    condition.clone(),
                    target.as_deref(),
                    primary_bounds,
                    WaitOptions {
                        timeout_ms: *timeout_ms,
                        poll_ms: 80,
                        quiet_ms: *quiet_ms,
                        stable_ticks: *stable_ticks,
                        target_hwnd: current_expected_hwnd,
                    },
                );
                if let Some(reason) = out.interrupted_reason {
                    Err(StepErr::Failed(format!("interrupted: {}", reason), None))
                } else if out.satisfied {
                    let new_fg = window::get_active_window().map(|w| w.hwnd);
                    if new_fg != prev_fg {
                        image_frame_invalidated = true;
                    }
                    Ok((format!("wait_for OK ({}ms): {}", out.elapsed_ms, out.detail), Some(true)))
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
                    settled: step_settled,
                    elapsed_ms: step_ms,
                    detail: msg,
                    occluded_by: None,
                });
            }
            Err(StepErr::StaleFrame(err)) => {
                watchdog::end_batch_guard();
                step_reports.push(StepReport {
                    index: idx,
                    op: step.op_name().to_string(),
                    status: "stale_frame".to_string(),
                    verified: Some(false),
                    settled: step_settled,
                    elapsed_ms: step_ms,
                    detail: err.clone(),
                    occluded_by: None,
                });
                let mut r = BatchReport::base("stale_frame", completed, steps.len(), start.elapsed().as_millis() as u64);
                r.verified = Some(false);
                r.error = Some(format!("Frame ảnh đã cũ tại bước {}: {}", idx + 1, err));
                r.next_actions = Some(vec!["Gọi desktop_observe(image_mode='window') lấy frame_id mới".to_string()]);
                r.last_click_point = last_click_point;
                attach_reads(&mut r, reads);
                r.steps = Some(step_reports);
                r.logs = Some(logs);
                return r;
            }
            Err(StepErr::Occluded(err, occ)) => {
                watchdog::end_batch_guard();
                step_reports.push(StepReport {
                    index: idx,
                    op: step.op_name().to_string(),
                    status: "occluded".to_string(),
                    verified: Some(false),
                    settled: step_settled,
                    elapsed_ms: step_ms,
                    detail: err.clone(),
                    occluded_by: Some(occ.clone()),
                });
                let mut r = BatchReport::base("occluded", completed, steps.len(), start.elapsed().as_millis() as u64);
                r.verified = Some(false);
                r.error = Some(format!("Bị che khuất tại bước {}: {}", idx + 1, err));
                r.occluded_by = Some(occ);
                r.next_actions = Some(vec!["Gọi window_manage(action='focus', target=...) rồi thử lại".to_string()]);
                attach_reads(&mut r, reads);
                r.steps = Some(step_reports);
                r.logs = Some(logs);
                return r;
            }
            Err(StepErr::ForegroundDenied(err)) => {
                watchdog::end_batch_guard();
                step_reports.push(StepReport {
                    index: idx,
                    op: step.op_name().to_string(),
                    status: "foreground_denied".to_string(),
                    verified: Some(false),
                    settled: step_settled,
                    elapsed_ms: step_ms,
                    detail: err.clone(),
                    occluded_by: None,
                });
                let mut r = BatchReport::base("foreground_denied", completed, steps.len(), start.elapsed().as_millis() as u64);
                r.verified = Some(false);
                r.error = Some(format!("Từ chối foreground tại bước {}: {}", idx + 1, err));
                r.next_actions = Some(vec!["Đóng hộp thoại Admin/UAC đang đè hoặc chạy vantage cùng quyền rồi thử lại".to_string()]);
                attach_reads(&mut r, reads);
                r.steps = Some(step_reports);
                r.logs = Some(logs);
                return r;
            }
            Err(StepErr::Ambiguous(err, candidates)) => {
                watchdog::end_batch_guard();
                step_reports.push(StepReport {
                    index: idx,
                    op: step.op_name().to_string(),
                    status: "ambiguous".to_string(),
                    verified: Some(false),
                    settled: step_settled,
                    elapsed_ms: step_ms,
                    detail: err.clone(),
                    occluded_by: None,
                });
                let mut r = BatchReport::base("ambiguous", completed, steps.len(), start.elapsed().as_millis() as u64);
                r.verified = Some(false);
                r.error = Some(format!("Mục tiêu mơ hồ tại bước {}: {}", idx + 1, err));
                r.ambiguous = Some(true);
                r.candidates = Some(candidates);
                r.next_actions = Some(vec!["Chọn đúng ref/role trong candidates hoặc đặt allow_ambiguous=true".to_string()]);
                attach_reads(&mut r, reads);
                r.steps = Some(step_reports);
                r.logs = Some(logs);
                return r;
            }
            Err(StepErr::Failed(err, hints)) => {
                watchdog::end_batch_guard();
                step_reports.push(StepReport {
                    index: idx,
                    op: step.op_name().to_string(),
                    status: "failed".to_string(),
                    verified: Some(false),
                    settled: step_settled,
                    elapsed_ms: step_ms,
                    detail: err.clone(),
                    occluded_by: None,
                });
                let mut r = BatchReport::base("failed", completed, steps.len(), start.elapsed().as_millis() as u64);
                r.verified = Some(false);
                r.error = Some(format!("Lỗi tại bước {}: {}", idx + 1, err));
                r.interrupted_reason = watchdog::check_interrupted().map(|s| s.to_string());
                r.next_actions = hints;
                attach_reads(&mut r, reads);
                r.steps = Some(step_reports);
                r.logs = Some(logs);
                return r;
            }
        }
    }

    watchdog::end_batch_guard();

    let batch_verified = if let (Some(pre), Some(exp)) = (batch_pre.as_ref(), opts.expect.as_ref()) {
        Some(evaluate_post_verify(uia, topo, pre, Some(exp)))
    } else if effective_verify {
        // Chỉ xét các bước hành động có bằng chứng verified; yêu cầu toàn bộ hành động đó đều pass để tránh pass khống
        let step_vs: Vec<bool> = step_reports.iter().filter_map(|s| s.verified).collect();
        if step_vs.is_empty() {
            if opts.require_verify { Some(false) } else { None }
        } else {
            Some(step_vs.iter().all(|&v| v))
        }
    } else {
        None
    };

    if opts.require_verify && batch_verified != Some(true) {
        let mut r = BatchReport::base("verify_failed", completed, steps.len(), start.elapsed().as_millis() as u64);
        r.verified = Some(false);
        r.error = Some("Hậu kiểm Act->Verify không có bằng chứng thay đổi UI hoặc không thỏa expect (require_verify=true)".to_string());
        r.next_actions = Some(vec!["Truyền expect={...} hoặc gọi desktop_observe(image_mode='roi') để kiểm tra".to_string()]);
        r.last_click_point = last_click_point;
        attach_reads(&mut r, reads);
        r.steps = Some(step_reports);
        r.logs = Some(logs);
        return r;
    }

    let mut r = BatchReport::base("completed", completed, steps.len(), start.elapsed().as_millis() as u64);
    r.verified = batch_verified;
    r.last_click_point = last_click_point;
    attach_reads(&mut r, reads);
    if opts.trace {
        r.steps = Some(step_reports);
        r.logs = Some(logs);
    }
    r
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

        let low = vec![sample_match("uia", "Save", Rect { x: 70, y: 85, width: 60, height: 30 }, 62)];
        assert!(evaluate_ambiguity(&low, 70, false).is_some());

        let tie = vec![
            sample_match("uia", "Open", Rect { x: 70, y: 85, width: 60, height: 30 }, 88),
            sample_match("uia", "Open Folder", Rect { x: 320, y: 85, width: 90, height: 30 }, 84),
        ];
        assert!(evaluate_ambiguity(&tie, 70, false).is_some());
        assert!(evaluate_ambiguity(&tie, 70, true).is_none());

        let mut mixed = vec![
            sample_match("uia", "Save Changes", Rect { x: 100, y: 100, width: 260, height: 40 }, 92),
            sample_match("ocr", "Save Changes", Rect { x: 115, y: 110, width: 95, height: 20 }, 91),
        ];
        dedupe_and_sort_matches(&mut mixed, Some(100));
        assert_eq!(mixed.len(), 1);
        assert_eq!(mixed[0].source, "uia");
        assert!(evaluate_ambiguity(&mixed, 70, false).is_none());

        let mut adjacent_icons = vec![
            sample_match("uia", "Bold", Rect { x: 100, y: 100, width: 20, height: 20 }, 90),
            sample_match("uia", "Italic", Rect { x: 122, y: 100, width: 20, height: 20 }, 90),
        ];
        dedupe_and_sort_matches(&mut adjacent_icons, Some(100));
        assert_eq!(adjacent_icons.len(), 2);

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

        let found = resolve_node_in_slice(&moved_nodes, Some(2), Some(&ref_save), None)
            .expect("Phải tìm được bằng stable_ref");
        assert_eq!(found.id, 9);
        assert_eq!(found.name, "Save");

        let wrong_pid_ref = compute_stable_ref(888, 42, "Button", "Save", "btn_save", 0);
        assert!(resolve_node_in_slice(&moved_nodes, None, Some(&wrong_pid_ref), None).is_none());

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

    #[test]
    fn coord_space_norm1000_image_px_rejects_oob_and_maps_accurately() {
        use crate::geometry::MonitorInfo;
        let topo = DisplayTopology {
            monitors: vec![MonitorInfo {
                index: 0,
                id: "M0".into(),
                primary: true,
                bounds: Rect { x: 0, y: 0, width: 2560, height: 1440 },
                work_area: Rect { x: 0, y: 0, width: 2560, height: 1400 },
                dpi_x: 120,
                scale_factor: 1.25,
            }],
            virtual_bounds: Rect { x: -1080, y: 0, width: 3640, height: 1920 },
            topology_hash: "h".into(),
        };
        let img = ImageFrame {
            frame_id: 7,
            capture: Rect { x: 200, y: 100, width: 1001, height: 501 },
            delivered: (1001, 501),
            hwnd: Some(99),
            mode: "window".into(),
        };

        // norm1000 chính xác tới pixel trên cửa sổ phụ
        assert_eq!(
            resolve_xy_in_space(&topo, CoordSpace::Norm1000, Some(&img), false, 500.0, 500.0, false, None).unwrap(),
            (700, 350)
        );
        assert_eq!(
            resolve_xy_in_space(&topo, CoordSpace::Norm1000, Some(&img), false, 0.0, 1000.0, false, None).unwrap(),
            (200, 600)
        );
        // Ngoài [0..1000] phải reject, không clamp
        assert!(resolve_xy_in_space(&topo, CoordSpace::Norm1000, Some(&img), false, 1001.0, 500.0, false, None).is_err());
        assert!(resolve_xy_in_space(&topo, CoordSpace::Norm1000, Some(&img), false, -1.0, 500.0, false, None).is_err());
        // Frame bị vô hiệu phải báo is_stale=true
        let (is_stale, _) =
            resolve_xy_in_space(&topo, CoordSpace::Norm1000, Some(&img), true, 500.0, 500.0, false, None).unwrap_err();
        assert!(is_stale);

        // image_px trên ảnh 2K resize về 1920x1080
        let img2k = ImageFrame {
            frame_id: 8,
            capture: Rect { x: 0, y: 0, width: 2560, height: 1440 },
            delivered: (1920, 1080),
            hwnd: None,
            mode: "full".into(),
        };
        let (px, py) = resolve_xy_in_space(&topo, CoordSpace::ImagePx, Some(&img2k), false, 960.0, 540.0, false, None).unwrap();
        assert!((px - 1280).abs() <= 1 && (py - 720).abs() <= 1);
        assert!(resolve_xy_in_space(&topo, CoordSpace::ImagePx, Some(&img2k), false, 1920.0, 10.0, false, None).is_err());

        // ROI clamp sát mép trái màn phụ tọa độ âm (-1080, 0) giữ đúng tọa độ tương đối
        let (roi, rx, ry) = compute_clamped_click_roi(topo.virtual_bounds, -1070, 12, 160).unwrap();
        assert_eq!(roi, Rect { x: -1080, y: 0, width: 160, height: 160 });
        assert_eq!((rx, ry), (10, 12));
    }
}
