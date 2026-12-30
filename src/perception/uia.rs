// Module quét cây Windows UI Automation (UIA) chuyên sâu trên luồng COM riêng + 6 Background UIA Patterns + Pruned Tree Diff
use crate::geometry::Rect;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};
use windows::Win32::{
    Foundation::HWND,
    System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
        CoUninitialize,
    },
    UI::Accessibility::{
        CUIAutomation, ExpandCollapseState_Collapsed, ExpandCollapseState_Expanded,
        ExpandCollapseState_LeafNode, ExpandCollapseState_PartiallyExpanded, IUIAutomation,
        IUIAutomationElement, IUIAutomationExpandCollapsePattern, IUIAutomationInvokePattern,
        IUIAutomationRangeValuePattern, IUIAutomationScrollPattern,
        IUIAutomationSelectionItemPattern, IUIAutomationTextPattern, IUIAutomationTogglePattern,
        IUIAutomationTreeWalker, IUIAutomationValuePattern, ScrollAmount_LargeDecrement,
        ScrollAmount_LargeIncrement, ScrollAmount_NoAmount, ScrollAmount_SmallDecrement,
        ScrollAmount_SmallIncrement, ToggleState_Indeterminate, ToggleState_Off, ToggleState_On,
        TreeScope_Element, UIA_ButtonControlTypeId, UIA_CheckBoxControlTypeId,
        UIA_ComboBoxControlTypeId, UIA_DataItemControlTypeId, UIA_DocumentControlTypeId,
        UIA_EditControlTypeId, UIA_ExpandCollapsePatternId, UIA_HyperlinkControlTypeId,
        UIA_InvokePatternId, UIA_ListControlTypeId, UIA_ListItemControlTypeId,
        UIA_MenuItemControlTypeId, UIA_RadioButtonControlTypeId, UIA_RangeValuePatternId,
        UIA_ScrollBarControlTypeId, UIA_ScrollPatternId, UIA_SelectionItemPatternId,
        UIA_SliderControlTypeId,
        UIA_SpinnerControlTypeId, UIA_TabItemControlTypeId, UIA_TextControlTypeId,
        UIA_TextPatternId, UIA_TogglePatternId, UIA_TreeItemControlTypeId, UIA_ValuePatternId,
    },
};
use windows::core::{BSTR, Interface};
use xxhash_rust::xxh3::xxh3_64;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum UiaAction {
    #[default]
    Auto,
    Invoke,
    Toggle,
    Select,
    Expand,
    Collapse,
    Scroll,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NodeLocator {
    pub hwnd: isize,
    pub bounds: Rect,
    pub role: String,
    pub name: String,
    pub automation_id: String,
}

impl NodeLocator {
    pub fn from_node(n: &UiNode) -> Self {
        Self {
            hwnd: n.hwnd,
            bounds: n.bounds,
            role: n.role.clone(),
            name: n.name.clone(),
            automation_id: n.automation_id.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NodeReadResult {
    pub text: String,
    pub source: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub toggle_state: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selected: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expand_state: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub range: Option<[f64; 3]>,
    pub patterns: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UiNode {
    pub id: u32,
    #[serde(default)]
    pub stable_ref: String,
    #[serde(default)]
    pub pid: u32,
    #[serde(default)]
    pub hwnd: isize,
    pub role: String,
    pub name: String,
    pub automation_id: String,
    pub bounds: Rect,
    pub interactive: bool,
    pub enabled: bool,
    #[serde(default)]
    pub is_password: bool,
}

/// Tạo mã tham chiếu ổn định cho phần tử UI gắn chặt pid + hwnd (chống tái sử dụng HWND sau khi app đóng)
pub fn compute_stable_ref(
    pid: u32,
    hwnd: isize,
    role: &str,
    name: &str,
    automation_id: &str,
    occurrence: u32,
) -> String {
    let key = format!(
        "{}|{}|{}|{}|{}|{}",
        pid,
        hwnd,
        role.trim(),
        name.trim(),
        automation_id.trim(),
        occurrence
    );
    let h = xxh3_64(key.as_bytes()) & 0xFFFF_FFFF_FFFF;
    format!("ref_{:012x}", h)
}

impl UiNode {
    /// Khóa định danh ổn định để tính Pruned Tree Diff giữa hai khung hình
    pub fn fingerprint(&self) -> String {
        format!(
            "{}|{}|{}|{},{},{}x{}|{}|{}",
            self.role,
            self.name,
            self.automation_id,
            self.bounds.x,
            self.bounds.y,
            self.bounds.width,
            self.bounds.height,
            self.enabled,
            self.is_password
        )
    }

    /// Định dạng dòng siêu gọn để nén 75-82% token UI
    pub fn to_compact_line(&self) -> String {
        let label = if self.is_password {
            "[PASSWORD]"
        } else if !self.name.is_empty() {
            self.name.as_str()
        } else {
            self.automation_id.as_str()
        };
        let clean_label = label.replace('|', "/").replace('\n', " ");
        let flags = match (self.enabled, self.is_password) {
            (_, true) => "|pw",
            (false, false) => "|dis",
            (true, false) => "",
        };
        format!(
            "#{}|{}|{}|{},{},{}x{}{}",
            self.id,
            self.role,
            clean_label,
            self.bounds.x,
            self.bounds.y,
            self.bounds.width,
            self.bounds.height,
            flags
        )
    }
}

/// Kiểm tra heuristic cho các ô mật khẩu khi ứng dụng web không gắn cờ CurrentIsPassword chuẩn
pub fn looks_like_password_field(role: &str, name: &str, automation_id: &str) -> bool {
    if role != "Edit" {
        return false;
    }
    let combined = format!("{} {}", name, automation_id).to_lowercase();
    let hints = ["password", "mật khẩu", "mat khau", "passcode", "passwd", "secret key", "api key"];
    hints.iter().any(|h| combined.contains(h))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiaDiffResult {
    pub mode: String,
    pub total_nodes: usize,
    pub added_or_changed: Vec<UiNode>,
    pub removed_ids: Vec<u32>,
    pub truncated: bool,
    pub elapsed_ms: u64,
}

enum UiaRequest {
    Snapshot {
        hwnd: isize,
        max_nodes: usize,
        max_depth: usize,
        timeout_ms: u64,
        reply: mpsc::Sender<Result<(Vec<UiNode>, bool), String>>,
    },
    InvokeAtPoint {
        x: i32,
        y: i32,
        reply: mpsc::Sender<Result<bool, String>>,
    },
    PerformAction {
        locator: NodeLocator,
        action: UiaAction,
        scroll_delta: i32,
        reply: mpsc::Sender<Result<String, String>>,
    },
    SetValue {
        locator: NodeLocator,
        text: String,
        reply: mpsc::Sender<Result<String, String>>,
    },
    ReadNode {
        locator: NodeLocator,
        reply: mpsc::Sender<Result<NodeReadResult, String>>,
    },
}

/// Worker UIA chạy cố định trên 1 luồng COM riêng để không bao giờ khóa async runtime
pub struct UiaWorker {
    tx: mpsc::Sender<UiaRequest>,
}

impl UiaWorker {
    pub fn spawn() -> Self {
        let (tx, rx) = mpsc::channel::<UiaRequest>();
        thread::Builder::new()
            .name("vantage-uia".to_string())
            .spawn(move || uia_thread_loop(rx))
            .expect("Không khởi tạo được luồng UIA");
        Self { tx }
    }

    pub fn snapshot(
        &self,
        hwnd: isize,
        max_nodes: usize,
        max_depth: usize,
        timeout_ms: u64,
    ) -> Result<(Vec<UiNode>, bool), String> {
        let (rtx, rrx) = mpsc::channel();
        self.tx
            .send(UiaRequest::Snapshot {
                hwnd,
                max_nodes,
                max_depth,
                timeout_ms,
                reply: rtx,
            })
            .map_err(|_| "Luồng UIA worker đã dừng".to_string())?;

        rrx.recv_timeout(Duration::from_millis(timeout_ms.saturating_add(400)))
            .map_err(|_| format!("Quét UIA vượt quá thời gian chờ ({}ms)", timeout_ms))?
    }

    pub fn try_invoke_at_point(&self, x: i32, y: i32) -> Result<bool, String> {
        let (rtx, rrx) = mpsc::channel();
        self.tx
            .send(UiaRequest::InvokeAtPoint { x, y, reply: rtx })
            .map_err(|_| "Luồng UIA worker đã dừng".to_string())?;

        rrx.recv_timeout(Duration::from_millis(600))
            .map_err(|_| "UIA InvokePattern hết thời gian chờ".to_string())?
    }

    /// Thực thi hành động UIA nền (auto / invoke / toggle / select / expand / collapse / scroll) mà không di chuột
    pub fn perform_action(
        &self,
        locator: NodeLocator,
        action: UiaAction,
        scroll_delta: i32,
    ) -> Result<String, String> {
        let (rtx, rrx) = mpsc::channel();
        self.tx
            .send(UiaRequest::PerformAction {
                locator,
                action,
                scroll_delta,
                reply: rtx,
            })
            .map_err(|_| "Luồng UIA worker đã dừng".to_string())?;

        rrx.recv_timeout(Duration::from_millis(900))
            .map_err(|_| "Thao tác UIA nền vượt quá thời gian chờ (900ms)".to_string())?
    }

    /// Đặt giá trị vào ô nhập liệu hoặc thanh trượt nền qua ValuePattern -> RangeValuePattern
    pub fn set_node_value(&self, locator: NodeLocator, text: String) -> Result<String, String> {
        let (rtx, rrx) = mpsc::channel();
        self.tx
            .send(UiaRequest::SetValue {
                locator,
                text,
                reply: rtx,
            })
            .map_err(|_| "Luồng UIA worker đã dừng".to_string())?;

        rrx.recv_timeout(Duration::from_millis(900))
            .map_err(|_| "UIA Value/RangeValue hết thời gian chờ (900ms)".to_string())?
    }

    /// Đọc nội dung văn bản, trạng thái toggle/select/expand/range và danh sách pattern hỗ trợ của phần tử nền
    pub fn read_node(&self, locator: NodeLocator) -> Result<NodeReadResult, String> {
        let (rtx, rrx) = mpsc::channel();
        self.tx
            .send(UiaRequest::ReadNode {
                locator,
                reply: rtx,
            })
            .map_err(|_| "Luồng UIA worker đã dừng".to_string())?;

        rrx.recv_timeout(Duration::from_millis(900))
            .map_err(|_| "Đọc UIA node vượt quá thời gian chờ (900ms)".to_string())?
    }
}

fn control_type_info(ct: i32) -> (&'static str, bool) {
    match ct {
        x if x == UIA_ButtonControlTypeId.0 => ("Button", true),
        x if x == UIA_EditControlTypeId.0 => ("Edit", true),
        x if x == UIA_HyperlinkControlTypeId.0 => ("Link", true),
        x if x == UIA_MenuItemControlTypeId.0 => ("MenuItem", true),
        x if x == UIA_TabItemControlTypeId.0 => ("TabItem", true),
        x if x == UIA_CheckBoxControlTypeId.0 => ("CheckBox", true),
        x if x == UIA_RadioButtonControlTypeId.0 => ("Radio", true),
        x if x == UIA_ComboBoxControlTypeId.0 => ("ComboBox", true),
        x if x == UIA_ListControlTypeId.0 => ("List", true),
        x if x == UIA_ListItemControlTypeId.0 => ("ListItem", true),
        x if x == UIA_TreeItemControlTypeId.0 => ("TreeItem", true),
        x if x == UIA_DataItemControlTypeId.0 => ("DataItem", true),
        x if x == UIA_SliderControlTypeId.0 => ("Slider", true),
        x if x == UIA_ScrollBarControlTypeId.0 => ("ScrollBar", true),
        x if x == UIA_SpinnerControlTypeId.0 => ("Spinner", true),
        x if x == UIA_DocumentControlTypeId.0 => ("Document", false),
        x if x == UIA_TextControlTypeId.0 => ("Text", false),
        _ => ("Container", false),
    }
}

fn uia_thread_loop(rx: mpsc::Receiver<UiaRequest>) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }

    let automation: Option<IUIAutomation> =
        unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok() };

    while let Ok(req) = rx.recv() {
        match req {
            UiaRequest::Snapshot {
                hwnd,
                max_nodes,
                max_depth,
                timeout_ms,
                reply,
            } => {
                let res = match automation.as_ref() {
                    Some(auto) => walk_window_uia(auto, hwnd, max_nodes, max_depth, timeout_ms),
                    None => Err("Không khởi tạo được CUIAutomation".to_string()),
                };
                let _ = reply.send(res);
            }
            UiaRequest::InvokeAtPoint { x, y, reply } => {
                let res = match automation.as_ref() {
                    Some(auto) => invoke_element_at(auto, x, y),
                    None => Ok(false),
                };
                let _ = reply.send(res);
            }
            UiaRequest::PerformAction {
                locator,
                action,
                scroll_delta,
                reply,
            } => {
                let res = match automation.as_ref() {
                    Some(auto) => execute_uia_action(auto, &locator, action, scroll_delta),
                    None => Err("Không khởi tạo được CUIAutomation".to_string()),
                };
                let _ = reply.send(res);
            }
            UiaRequest::SetValue {
                locator,
                text,
                reply,
            } => {
                let res = match automation.as_ref() {
                    Some(auto) => execute_set_value(auto, &locator, &text),
                    None => Err("Không khởi tạo được CUIAutomation".to_string()),
                };
                let _ = reply.send(res);
            }
            UiaRequest::ReadNode { locator, reply } => {
                let res = match automation.as_ref() {
                    Some(auto) => execute_read_node(auto, &locator),
                    None => Err("Không khởi tạo được CUIAutomation".to_string()),
                };
                let _ = reply.send(res);
            }
        }
    }

    unsafe {
        CoUninitialize();
    }
}

/// Tìm lại chính xác IUIAutomationElement bên trong cây của `hwnd` đích (hoạt động ngay cả khi cửa sổ ở nền bị che phủ)
fn locate_element(auto: &IUIAutomation, loc: &NodeLocator) -> Result<IUIAutomationElement, String> {
    if loc.hwnd != 0 {
        if let Ok(root) = unsafe { auto.ElementFromHandle(HWND(loc.hwnd as *mut _)) } {
            if let Ok(walker) = unsafe { auto.ControlViewWalker() } {
                let deadline = Instant::now() + Duration::from_millis(550);
                let mut queue: VecDeque<(IUIAutomationElement, usize)> = VecDeque::new();
                queue.push_back((root, 0));
                let mut visited = 0usize;
                let mut best: Option<(i32, IUIAutomationElement)> = None;
                let (tcx, tcy) = loc.bounds.center();

                while let Some((el, depth)) = queue.pop_front() {
                    if Instant::now() >= deadline || visited >= 1800 {
                        break;
                    }
                    visited += 1;

                    let ct = unsafe { el.CurrentControlType() }.map(|c| c.0).unwrap_or(0);
                    let (role, _) = control_type_info(ct);
                    if role == loc.role {
                        let name = unsafe { el.CurrentName() }
                            .map(|s| s.to_string())
                            .unwrap_or_default();
                        let aid = unsafe { el.CurrentAutomationId() }
                            .map(|s| s.to_string())
                            .unwrap_or_default();
                        let name_ok = loc.name.is_empty()
                            || loc.name == "[PASSWORD]"
                            || name.trim() == loc.name;
                        let aid_ok = loc.automation_id.is_empty() || aid.trim() == loc.automation_id;

                        if name_ok && aid_ok {
                            if let Ok(r) = unsafe { el.CurrentBoundingRectangle() } {
                                let b = Rect {
                                    x: r.left,
                                    y: r.top,
                                    width: (r.right - r.left).max(0),
                                    height: (r.bottom - r.top).max(0),
                                };
                                let (cx, cy) = b.center();
                                let dist = (cx - tcx).abs() + (cy - tcy).abs();
                                if dist <= 8 {
                                    return Ok(el);
                                }
                                let better = best.as_ref().map(|(bd, _)| dist < *bd).unwrap_or(true);
                                if better {
                                    best = Some((dist, el.clone()));
                                }
                            } else if best.is_none() {
                                best = Some((500, el.clone()));
                            }
                        }
                    }

                    if depth < 16 {
                        if let Ok(mut child) = unsafe { walker.GetFirstChildElement(&el) } {
                            let mut guard = 0usize;
                            loop {
                                queue.push_back((child.clone(), depth + 1));
                                guard += 1;
                                if guard >= 150 || Instant::now() >= deadline {
                                    break;
                                }
                                match unsafe { walker.GetNextSiblingElement(&child) } {
                                    Ok(next) => child = next,
                                    Err(_) => break,
                                }
                            }
                        }
                    }
                }

                if let Some((_, el)) = best {
                    return Ok(el);
                }
            }
        }
    }

    // Fallback sang ElementFromPoint khi không có hwnd
    let (cx, cy) = loc.bounds.center();
    let pt = windows::Win32::Foundation::POINT { x: cx, y: cy };
    unsafe { auto.ElementFromPoint(pt) }.map_err(|e| format!("Không định vị được phần tử UIA: {}", e))
}

fn invoke_element_at(auto: &IUIAutomation, x: i32, y: i32) -> Result<bool, String> {
    let pt = windows::Win32::Foundation::POINT { x, y };
    let el = unsafe { auto.ElementFromPoint(pt) }.map_err(|e| e.to_string())?;
    if let Ok(unk) = unsafe { el.GetCurrentPattern(UIA_InvokePatternId) } {
        if let Ok(invoke) = Interface::cast::<IUIAutomationInvokePattern>(&unk) {
            unsafe { invoke.Invoke() }.map_err(|e| e.to_string())?;
            return Ok(true);
        }
    }
    Ok(false)
}

fn try_invoke(el: &IUIAutomationElement) -> Result<bool, String> {
    if let Ok(unk) = unsafe { el.GetCurrentPattern(UIA_InvokePatternId) } {
        if let Ok(pat) = Interface::cast::<IUIAutomationInvokePattern>(&unk) {
            unsafe { pat.Invoke() }.map_err(|e| format!("InvokePattern lỗi: {}", e))?;
            return Ok(true);
        }
    }
    Ok(false)
}

fn try_toggle(el: &IUIAutomationElement) -> Result<Option<&'static str>, String> {
    if let Ok(unk) = unsafe { el.GetCurrentPattern(UIA_TogglePatternId) } {
        if let Ok(pat) = Interface::cast::<IUIAutomationTogglePattern>(&unk) {
            unsafe { pat.Toggle() }.map_err(|e| format!("TogglePattern lỗi: {}", e))?;
            let st = unsafe { pat.CurrentToggleState() }.ok().map(|s| match s {
                x if x == ToggleState_On => "on",
                x if x == ToggleState_Off => "off",
                x if x == ToggleState_Indeterminate => "indeterminate",
                _ => "unknown",
            });
            return Ok(Some(st.unwrap_or("toggled")));
        }
    }
    Ok(None)
}

fn try_select(el: &IUIAutomationElement) -> Result<bool, String> {
    if let Ok(unk) = unsafe { el.GetCurrentPattern(UIA_SelectionItemPatternId) } {
        if let Ok(pat) = Interface::cast::<IUIAutomationSelectionItemPattern>(&unk) {
            unsafe { pat.Select() }.map_err(|e| format!("SelectionItemPattern lỗi: {}", e))?;
            return Ok(true);
        }
    }
    Ok(false)
}

fn try_expand_collapse(el: &IUIAutomationElement, mode: UiaAction) -> Result<Option<&'static str>, String> {
    if let Ok(unk) = unsafe { el.GetCurrentPattern(UIA_ExpandCollapsePatternId) } {
        if let Ok(pat) = Interface::cast::<IUIAutomationExpandCollapsePattern>(&unk) {
            let cur = unsafe { pat.CurrentExpandCollapseState() }.unwrap_or(ExpandCollapseState_Collapsed);
            match mode {
                UiaAction::Expand => {
                    unsafe { pat.Expand() }.map_err(|e| format!("ExpandCollapsePattern::Expand lỗi: {}", e))?;
                    return Ok(Some("expanded"));
                }
                UiaAction::Collapse => {
                    unsafe { pat.Collapse() }.map_err(|e| format!("ExpandCollapsePattern::Collapse lỗi: {}", e))?;
                    return Ok(Some("collapsed"));
                }
                _ => {
                    if cur == ExpandCollapseState_Expanded || cur == ExpandCollapseState_PartiallyExpanded {
                        unsafe { pat.Collapse() }.map_err(|e| format!("ExpandCollapsePattern::Collapse lỗi: {}", e))?;
                        return Ok(Some("collapsed"));
                    } else {
                        unsafe { pat.Expand() }.map_err(|e| format!("ExpandCollapsePattern::Expand lỗi: {}", e))?;
                        return Ok(Some("expanded"));
                    }
                }
            }
        }
    }
    Ok(None)
}

fn try_scroll(el: &IUIAutomationElement, delta: i32) -> Result<bool, String> {
    if let Ok(unk) = unsafe { el.GetCurrentPattern(UIA_ScrollPatternId) } {
        if let Ok(pat) = Interface::cast::<IUIAutomationScrollPattern>(&unk) {
            if delta == 0 {
                return Ok(true);
            }
            let (amount, repeats) = if delta.abs() >= 5 {
                let amt = if delta > 0 {
                    ScrollAmount_LargeDecrement
                } else {
                    ScrollAmount_LargeIncrement
                };
                (amt, (delta.abs() / 5).clamp(1, 6))
            } else {
                let amt = if delta > 0 {
                    ScrollAmount_SmallDecrement
                } else {
                    ScrollAmount_SmallIncrement
                };
                (amt, delta.abs().clamp(1, 5))
            };
            for _ in 0..repeats {
                unsafe { pat.Scroll(ScrollAmount_NoAmount, amount) }
                    .map_err(|e| format!("ScrollPattern lỗi: {}", e))?;
            }
            return Ok(true);
        }
    }
    Ok(false)
}

fn execute_uia_action(
    auto: &IUIAutomation,
    loc: &NodeLocator,
    action: UiaAction,
    scroll_delta: i32,
) -> Result<String, String> {
    let el = locate_element(auto, loc)?;
    match action {
        UiaAction::Auto => {
            if try_invoke(&el)? {
                return Ok("InvokePattern".to_string());
            }
            if let Some(st) = try_toggle(&el)? {
                return Ok(format!("TogglePattern({})", st));
            }
            if try_select(&el)? {
                return Ok("SelectionItemPattern".to_string());
            }
            if let Some(st) = try_expand_collapse(&el, UiaAction::Auto)? {
                return Ok(format!("ExpandCollapsePattern({})", st));
            }
            Err(format!(
                "Phần tử '{}' ({}) không hỗ trợ Invoke/Toggle/SelectionItem/ExpandCollapse (đặt background=false để dùng chuột)",
                loc.name, loc.role
            ))
        }
        UiaAction::Invoke => {
            if try_invoke(&el)? {
                Ok("InvokePattern".to_string())
            } else {
                Err(format!(
                    "Phần tử '{}' ({}) không hỗ trợ InvokePattern (thử uia_action='auto' hoặc background=false)",
                    loc.name, loc.role
                ))
            }
        }
        UiaAction::Toggle => {
            if let Some(st) = try_toggle(&el)? {
                Ok(format!("TogglePattern({})", st))
            } else {
                Err(format!(
                    "Phần tử '{}' ({}) không hỗ trợ TogglePattern",
                    loc.name, loc.role
                ))
            }
        }
        UiaAction::Select => {
            if try_select(&el)? {
                Ok("SelectionItemPattern".to_string())
            } else {
                Err(format!(
                    "Phần tử '{}' ({}) không hỗ trợ SelectionItemPattern",
                    loc.name, loc.role
                ))
            }
        }
        UiaAction::Expand | UiaAction::Collapse => {
            if let Some(st) = try_expand_collapse(&el, action)? {
                Ok(format!("ExpandCollapsePattern({})", st))
            } else {
                Err(format!(
                    "Phần tử '{}' ({}) không hỗ trợ ExpandCollapsePattern",
                    loc.name, loc.role
                ))
            }
        }
        UiaAction::Scroll => {
            if try_scroll(&el, scroll_delta)? {
                Ok(format!("ScrollPattern(delta={})", scroll_delta))
            } else {
                Err(format!(
                    "Phần tử '{}' ({}) không hỗ trợ ScrollPattern (đặt background=false để cuộn bằng chuột)",
                    loc.name, loc.role
                ))
            }
        }
    }
}

fn try_set_range_value(el: &IUIAutomationElement, loc: &NodeLocator, text: &str) -> Result<Option<String>, String> {
    if let Ok(unk) = unsafe { el.GetCurrentPattern(UIA_RangeValuePatternId) } {
        if let Ok(rv) = Interface::cast::<IUIAutomationRangeValuePattern>(&unk) {
            let num: f64 = text.trim().parse().map_err(|_| {
                format!(
                    "Phần tử '{}' chỉ hỗ trợ RangeValuePattern (cần giá trị số thay vì '{}')",
                    loc.name, text
                )
            })?;
            let min_v = unsafe { rv.CurrentMinimum() }.unwrap_or(f64::MIN);
            let max_v = unsafe { rv.CurrentMaximum() }.unwrap_or(f64::MAX);
            let clamped = num.clamp(min_v, max_v);
            unsafe { rv.SetValue(clamped) }
                .map_err(|e| format!("RangeValuePattern::SetValue lỗi: {}", e))?;
            return Ok(Some(format!("RangeValuePattern({})", clamped)));
        }
    }
    Ok(None)
}

fn execute_set_value(auto: &IUIAutomation, loc: &NodeLocator, text: &str) -> Result<String, String> {
    let el = locate_element(auto, loc)?;
    let prefer_range = matches!(loc.role.as_str(), "Slider" | "ScrollBar" | "Spinner")
        && text.trim().parse::<f64>().is_ok();
    if prefer_range {
        if let Some(pat) = try_set_range_value(&el, loc, text)? {
            return Ok(pat);
        }
    }
    if let Ok(unk) = unsafe { el.GetCurrentPattern(UIA_ValuePatternId) } {
        if let Ok(val_pat) = Interface::cast::<IUIAutomationValuePattern>(&unk) {
            let bstr = BSTR::from(text);
            unsafe { val_pat.SetValue(&bstr) }
                .map_err(|e| format!("ValuePattern::SetValue lỗi: {}", e))?;
            return Ok("ValuePattern".to_string());
        }
    }
    if let Some(pat) = try_set_range_value(&el, loc, text)? {
        return Ok(pat);
    }
    Err(format!(
        "Phần tử '{}' ({}) không hỗ trợ ValuePattern hoặc RangeValuePattern (đặt fallback_to_input=true và background=false)",
        loc.name, loc.role
    ))
}

fn execute_read_node(auto: &IUIAutomation, loc: &NodeLocator) -> Result<NodeReadResult, String> {
    let el = locate_element(auto, loc)?;
    let mut patterns = Vec::new();
    let mut text = String::new();
    let mut source = "Name".to_string();

    if unsafe { el.GetCurrentPattern(UIA_InvokePatternId) }.is_ok() {
        patterns.push("Invoke".to_string());
    }

    if let Ok(unk) = unsafe { el.GetCurrentPattern(UIA_TextPatternId) } {
        patterns.push("Text".to_string());
        if let Ok(tp) = Interface::cast::<IUIAutomationTextPattern>(&unk) {
            if let Ok(range) = unsafe { tp.DocumentRange() } {
                if let Ok(bstr) = unsafe { range.GetText(4096) } {
                    let s = bstr.to_string();
                    // Chỉ nhận TextPattern khi có chữ thực; nếu rỗng thì cho phép fallback sang ValuePattern
                    if !s.is_empty() {
                        text = s;
                        source = "TextPattern".to_string();
                    }
                }
            }
        }
    }

    if let Ok(unk) = unsafe { el.GetCurrentPattern(UIA_ValuePatternId) } {
        patterns.push("Value".to_string());
        if source == "Name" {
            if let Ok(vp) = Interface::cast::<IUIAutomationValuePattern>(&unk) {
                if let Ok(bstr) = unsafe { vp.CurrentValue() } {
                    text = bstr.to_string();
                    source = "ValuePattern".to_string();
                }
            }
        }
    }

    let mut range_out = None;
    if let Ok(unk) = unsafe { el.GetCurrentPattern(UIA_RangeValuePatternId) } {
        patterns.push("RangeValue".to_string());
        if let Ok(rv) = Interface::cast::<IUIAutomationRangeValuePattern>(&unk) {
            let val = unsafe { rv.CurrentValue() }.unwrap_or(0.0);
            let mn = unsafe { rv.CurrentMinimum() }.unwrap_or(0.0);
            let mx = unsafe { rv.CurrentMaximum() }.unwrap_or(100.0);
            range_out = Some([val, mn, mx]);
            if source == "Name" {
                text = val.to_string();
                source = "RangeValuePattern".to_string();
            }
        }
    }

    let mut toggle_state = None;
    if let Ok(unk) = unsafe { el.GetCurrentPattern(UIA_TogglePatternId) } {
        patterns.push("Toggle".to_string());
        if let Ok(tp) = Interface::cast::<IUIAutomationTogglePattern>(&unk) {
            toggle_state = unsafe { tp.CurrentToggleState() }.ok().map(|s| {
                match s {
                    x if x == ToggleState_On => "on",
                    x if x == ToggleState_Off => "off",
                    x if x == ToggleState_Indeterminate => "indeterminate",
                    _ => "unknown",
                }
                .to_string()
            });
        }
    }

    let mut selected = None;
    if let Ok(unk) = unsafe { el.GetCurrentPattern(UIA_SelectionItemPatternId) } {
        patterns.push("SelectionItem".to_string());
        if let Ok(sp) = Interface::cast::<IUIAutomationSelectionItemPattern>(&unk) {
            selected = unsafe { sp.CurrentIsSelected() }.ok().map(|b| b.as_bool());
        }
    }

    let mut expand_state = None;
    if let Ok(unk) = unsafe { el.GetCurrentPattern(UIA_ExpandCollapsePatternId) } {
        patterns.push("ExpandCollapse".to_string());
        if let Ok(ep) = Interface::cast::<IUIAutomationExpandCollapsePattern>(&unk) {
            expand_state = unsafe { ep.CurrentExpandCollapseState() }.ok().map(|s| {
                match s {
                    x if x == ExpandCollapseState_Collapsed => "collapsed",
                    x if x == ExpandCollapseState_Expanded => "expanded",
                    x if x == ExpandCollapseState_PartiallyExpanded => "partially_expanded",
                    x if x == ExpandCollapseState_LeafNode => "leaf",
                    _ => "unknown",
                }
                .to_string()
            });
        }
    }

    if unsafe { el.GetCurrentPattern(UIA_ScrollPatternId) }.is_ok() {
        patterns.push("Scroll".to_string());
    }

    if source == "Name" {
        text = unsafe { el.CurrentName() }
            .map(|s| s.to_string())
            .unwrap_or_else(|_| loc.name.clone());
    }

    // Bảo mật: không bao giờ rò rỉ nội dung ô mật khẩu qua read_node
    let is_pw = unsafe { el.CurrentIsPassword() }
        .map(|b| b.as_bool())
        .unwrap_or(false)
        || looks_like_password_field(&loc.role, &loc.name, &loc.automation_id);
    if is_pw {
        text = "[PASSWORD]".to_string();
    }

    Ok(NodeReadResult {
        text,
        source,
        toggle_state,
        selected,
        expand_state,
        range: range_out,
        patterns,
    })
}

fn walk_window_uia(
    auto: &IUIAutomation,
    hwnd_val: isize,
    max_nodes: usize,
    max_depth: usize,
    timeout_ms: u64,
) -> Result<(Vec<UiNode>, bool), String> {
    let root: IUIAutomationElement = unsafe { auto.ElementFromHandle(HWND(hwnd_val as *mut _)) }
        .map_err(|e| format!("UIA ElementFromHandle thất bại: {}", e))?;

    let walker: IUIAutomationTreeWalker =
        unsafe { auto.ControlViewWalker() }.map_err(|e| format!("ControlViewWalker: {}", e))?;

    let mut owner_pid: u32 = 0;
    unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(
            hwnd_val as windows_sys::Win32::Foundation::HWND,
            &mut owner_pid,
        );
    }

    let deadline = Instant::now() + Duration::from_millis(timeout_ms.clamp(150, 3000));
    let mut nodes: Vec<UiNode> = Vec::with_capacity(max_nodes.min(256));
    let mut truncated = false;
    // Dùng BFS (VecDeque) với độ sâu lớn để quét trọn thanh Tab, Toolbar và DOM của Chrome/Brave/Electron
    let mut queue: VecDeque<(IUIAutomationElement, usize)> = VecDeque::new();
    queue.push_back((root, 0));
    let mut next_id: u32 = 1;
    let mut visited: usize = 0;
    let mut occ_counter: HashMap<(String, String, String), u32> = HashMap::new();
    let max_visited: usize = (max_nodes * 12).clamp(600, 4000);
    let _ = TreeScope_Element;

    while let Some((el, depth)) = queue.pop_front() {
        if Instant::now() >= deadline || nodes.len() >= max_nodes || visited >= max_visited {
            truncated = true;
            break;
        }
        visited += 1;

        let offscreen = unsafe { el.CurrentIsOffscreen() }
            .map(|b| b.as_bool())
            .unwrap_or(false);
        if offscreen && depth > 0 {
            continue;
        }

        let ct = unsafe { el.CurrentControlType() }.map(|c| c.0).unwrap_or(0);
        let (role, interactive) = control_type_info(ct);
        let name = unsafe { el.CurrentName() }
            .map(|s| s.to_string())
            .unwrap_or_default()
            .trim()
            .to_string();
        let automation_id = unsafe { el.CurrentAutomationId() }
            .map(|s| s.to_string())
            .unwrap_or_default()
            .trim()
            .to_string();
        let enabled = unsafe { el.CurrentIsEnabled() }
            .map(|b| b.as_bool())
            .unwrap_or(true);
        let native_pw = unsafe { el.CurrentIsPassword() }
            .map(|b| b.as_bool())
            .unwrap_or(false);
        let is_password = native_pw || looks_like_password_field(role, &name, &automation_id);

        if let Ok(r) = unsafe { el.CurrentBoundingRectangle() } {
            let bounds = Rect {
                x: r.left,
                y: r.top,
                width: (r.right - r.left).max(0),
                height: (r.bottom - r.top).max(0),
            };

            let useful = bounds.width >= 4
                && bounds.height >= 4
                && (interactive || is_password || (!name.is_empty() && role == "Text"));

            if useful {
                let short_name: String = if is_password {
                    "[PASSWORD]".to_string()
                } else {
                    name.chars().take(120).collect()
                };
                let short_aid: String = automation_id.chars().take(64).collect();
                let occ_key = (role.to_string(), short_name.clone(), short_aid.clone());
                let occ = {
                    let entry = occ_counter.entry(occ_key).or_insert(0);
                    let cur = *entry;
                    *entry += 1;
                    cur
                };
                let stable_ref =
                    compute_stable_ref(owner_pid, hwnd_val, role, &short_name, &short_aid, occ);
                nodes.push(UiNode {
                    id: next_id,
                    stable_ref,
                    pid: owner_pid,
                    hwnd: hwnd_val,
                    role: role.to_string(),
                    name: short_name,
                    automation_id: short_aid,
                    bounds,
                    interactive,
                    enabled,
                    is_password,
                });
                next_id += 1;
            }
        }

        if depth < max_depth {
            if let Ok(mut child) = unsafe { walker.GetFirstChildElement(&el) } {
                let mut child_guard = 0usize;
                loop {
                    queue.push_back((child.clone(), depth + 1));
                    child_guard += 1;
                    if child_guard >= 150 || Instant::now() >= deadline {
                        if child_guard >= 150 {
                            truncated = true;
                        }
                        break;
                    }
                    match unsafe { walker.GetNextSiblingElement(&child) } {
                        Ok(next) => child = next,
                        Err(_) => break,
                    }
                }
            }
        }
    }

    Ok((nodes, truncated))
}

/// Tính Pruned Accessibility Tree Diff để tiết kiệm 70-99% token
pub fn compute_tree_diff(
    prev_nodes: &[UiNode],
    curr_nodes: &[UiNode],
    force_full: bool,
    truncated: bool,
    elapsed_ms: u64,
) -> UiaDiffResult {
    if force_full || prev_nodes.is_empty() {
        return UiaDiffResult {
            mode: "full".to_string(),
            total_nodes: curr_nodes.len(),
            added_or_changed: curr_nodes.to_vec(),
            removed_ids: Vec::new(),
            truncated,
            elapsed_ms,
        };
    }

    let prev_fp_set: HashSet<String> = prev_nodes.iter().map(|n| n.fingerprint()).collect();
    let curr_fp_set: HashSet<String> = curr_nodes.iter().map(|n| n.fingerprint()).collect();

    let added_or_changed: Vec<UiNode> = curr_nodes
        .iter()
        .filter(|n| !prev_fp_set.contains(&n.fingerprint()))
        .cloned()
        .collect();

    let removed_ids: Vec<u32> = prev_nodes
        .iter()
        .filter(|n| !curr_fp_set.contains(&n.fingerprint()))
        .map(|n| n.id)
        .collect();

    UiaDiffResult {
        mode: "diff".to_string(),
        total_nodes: curr_nodes.len(),
        added_or_changed,
        removed_ids,
        truncated,
        elapsed_ms,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tree_diff_prunes_unchanged_nodes() {
        let n1 = UiNode {
            id: 1,
            stable_ref: compute_stable_ref(500, 100, "Button", "Save", "btn_save", 0),
            pid: 500,
            hwnd: 100,
            role: "Button".into(),
            name: "Save".into(),
            automation_id: "btn_save".into(),
            bounds: Rect { x: 10, y: 10, width: 80, height: 30 },
            interactive: true,
            enabled: true,
            is_password: false,
        };
        let n2 = UiNode {
            id: 2,
            stable_ref: compute_stable_ref(500, 100, "Button", "Cancel", "btn_cancel", 0),
            pid: 500,
            hwnd: 100,
            role: "Button".into(),
            name: "Cancel".into(),
            automation_id: "btn_cancel".into(),
            bounds: Rect { x: 100, y: 10, width: 80, height: 30 },
            interactive: true,
            enabled: true,
            is_password: false,
        };
        let n3 = UiNode {
            id: 3,
            stable_ref: compute_stable_ref(500, 100, "Text", "Saved!", "", 0),
            pid: 500,
            hwnd: 100,
            role: "Text".into(),
            name: "Saved!".into(),
            automation_id: "".into(),
            bounds: Rect { x: 10, y: 50, width: 100, height: 20 },
            interactive: false,
            enabled: true,
            is_password: false,
        };

        let diff = compute_tree_diff(&[n1.clone(), n2.clone()], &[n1.clone(), n3.clone()], false, false, 12);
        assert_eq!(diff.mode, "diff");
        assert_eq!(diff.added_or_changed.len(), 1);
        assert_eq!(diff.added_or_changed[0].name, "Saved!");
        assert_eq!(diff.removed_ids, vec![2]);
        assert_eq!(n1.to_compact_line(), "#1|Button|Save|10,10,80x30");
        assert!(looks_like_password_field("Edit", "Nhập mật khẩu", ""));
        assert!(!looks_like_password_field("Button", "Password Help", ""));

        let moved_ref = compute_stable_ref(500, 100, "Button", "Save", "btn_save", 0);
        let second_ref = compute_stable_ref(500, 100, "Button", "Save", "btn_save", 1);
        let reused_hwnd_ref = compute_stable_ref(999, 100, "Button", "Save", "btn_save", 0);
        assert_eq!(n1.stable_ref, moved_ref);
        assert_ne!(n1.stable_ref, second_ref);
        assert_ne!(n1.stable_ref, reused_hwnd_ref);
    }
}
