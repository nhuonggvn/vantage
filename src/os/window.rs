// Module quản lý cửa sổ hệ điều hành (list, active, focus, launch, resize, minimize/maximize/close)
use crate::geometry::Rect;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::process::Command;
use std::ptr::null_mut;
use std::thread;
use std::time::{Duration, Instant};
use windows_sys::core::BOOL;
use windows_sys::Win32::{
    Foundation::{CloseHandle, HWND, LPARAM, POINT, RECT},
    Graphics::Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute},
    System::Threading::{
        AttachThreadInput, GetCurrentThreadId, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        QueryFullProcessImageNameW,
    },
    UI::WindowsAndMessaging::{
        AllowSetForegroundWindow, BringWindowToTop, EnumWindows, GA_ROOT, GW_OWNER, GWL_STYLE,
        GetAncestor, GetClassNameW, GetForegroundWindow, GetWindow, GetWindowLongW, GetWindowRect,
        GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
        IsZoomed, PostMessageW, SW_MAXIMIZE, SW_MINIMIZE, SW_RESTORE, SW_SHOW, SetForegroundWindow,
        SetWindowPos, ShowWindow, SWP_NOZORDER, WM_CLOSE, WS_CAPTION, WS_POPUP, WindowFromPoint,
    },
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WindowInfo {
    pub hwnd: isize,
    pub hwnd_hex: String,
    pub title: String,
    pub process_name: String,
    pub pid: u32,
    pub bounds: Rect,
    pub is_foreground: bool,
    pub is_minimized: bool,
    pub is_maximized: bool,
}

fn read_window_title(hwnd: HWND) -> String {
    unsafe {
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; (len as usize) + 1];
        let written = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        if written <= 0 {
            return String::new();
        }
        String::from_utf16_lossy(&buf[..written as usize])
    }
}

fn read_process_name(pid: u32) -> String {
    if pid == 0 {
        return String::new();
    }
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return String::new();
        }
        let mut buf = vec![0u16; 512];
        let mut size = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut size);
        CloseHandle(handle);
        if ok == 0 || size == 0 {
            return String::new();
        }
        let full = String::from_utf16_lossy(&buf[..size as usize]);
        Path::new(&full)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(&full)
            .to_string()
    }
}

fn is_window_cloaked(hwnd: HWND) -> bool {
    unsafe {
        let mut cloaked: u32 = 0;
        let hr = DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED as u32,
            &mut cloaked as *mut u32 as *mut _,
            std::mem::size_of::<u32>() as u32,
        );
        hr == 0 && cloaked != 0
    }
}

fn read_window_bounds(hwnd: HWND) -> Rect {
    unsafe {
        let mut r: RECT = std::mem::zeroed();
        let hr = DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS as u32,
            &mut r as *mut RECT as *mut _,
            std::mem::size_of::<RECT>() as u32,
        );
        if hr != 0 {
            let _ = GetWindowRect(hwnd, &mut r);
        }
        Rect::from_win32(r)
    }
}

/// Lấy thông tin chi tiết cửa sổ theo HWND
pub fn inspect_window(hwnd: HWND) -> Option<WindowInfo> {
    if hwnd.is_null() {
        return None;
    }
    unsafe {
        let title = read_window_title(hwnd);
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        let process_name = read_process_name(pid);
        let bounds = read_window_bounds(hwnd);
        let fg = GetForegroundWindow();
        let raw_id = hwnd as isize;

        Some(WindowInfo {
            hwnd: raw_id,
            hwnd_hex: format!("0x{:x}", raw_id as usize),
            title,
            process_name,
            pid,
            bounds,
            is_foreground: fg == hwnd,
            is_minimized: IsIconic(hwnd) != 0,
            is_maximized: IsZoomed(hwnd) != 0,
        })
    }
}

/// Lấy cửa sổ đang nằm trên cùng (foreground)
pub fn get_active_window() -> Option<WindowInfo> {
    let fg = unsafe { GetForegroundWindow() };
    inspect_window(fg)
}

/// Kiểm tra cửa sổ top-level thực sự nằm trên cùng tại tọa độ pixel vật lý (x, y) bằng WindowFromPoint
pub fn window_at_point(x: i32, y: i32) -> Option<WindowInfo> {
    unsafe {
        let hit = WindowFromPoint(POINT { x, y });
        if hit.is_null() {
            return None;
        }
        let root = GetAncestor(hit, GA_ROOT);
        let top = if root.is_null() { hit } else { root };
        inspect_window(top)
    }
}

fn read_class_name(hwnd: HWND) -> String {
    unsafe {
        let mut buf = [0u16; 128];
        let len = GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        if len <= 0 {
            return String::new();
        }
        String::from_utf16_lossy(&buf[..len as usize])
    }
}

/// Phân loại thuần (dễ unit test): chỉ cho phép popup/menu/tooltip không phải modal dialog
pub fn is_non_modal_popup_class_and_style(class_name: &str, style: u32, same_owner: bool) -> bool {
    let cls = class_name.trim();
    // Hộp thoại modal chuẩn Windows (#32770) luôn bị coi là che khuất (không bao giờ bấm xuyên qua)
    if cls == "#32770" {
        return false;
    }
    // Menu xổ xuống / danh sách ComboBox / Tooltip của Windows
    if matches!(
        cls,
        "#32768" | "ComboLBox" | "tooltips_class32" | "DropDown" | "MozillaDropShadowWindowClass"
    ) {
        return true;
    }
    // Popup không thanh tiêu đề (borderless dropdown/autocomplete) có owner trỏ đúng về cửa sổ đích
    let is_popup = (style & WS_POPUP) != 0;
    let has_caption = (style & WS_CAPTION) == WS_CAPTION;
    same_owner && is_popup && !has_caption
}

/// Kiểm tra cửa sổ bị hit có phải popup/menu hợp lệ của cửa sổ đích (phân biệt rõ với modal dialog cùng pid)
pub fn is_allowed_overlay_or_popup(hit_hwnd: isize, expected_hwnd: isize) -> bool {
    if hit_hwnd == expected_hwnd || hit_hwnd == 0 {
        return true;
    }
    unsafe {
        let hit_root = {
            let r = GetAncestor(hit_hwnd as HWND, GA_ROOT);
            if r.is_null() { hit_hwnd as HWND } else { r }
        };
        let exp_root = {
            let r = GetAncestor(expected_hwnd as HWND, GA_ROOT);
            if r.is_null() { expected_hwnd as HWND } else { r }
        };
        if hit_root == exp_root {
            return true;
        }
        let title = read_window_title(hit_root);
        if title.starts_with("Vantage.Overlay") {
            return true;
        }
        let mut hit_pid: u32 = 0;
        let mut exp_pid: u32 = 0;
        GetWindowThreadProcessId(hit_root, &mut hit_pid);
        GetWindowThreadProcessId(exp_root, &mut exp_pid);
        if hit_pid == 0 || hit_pid != exp_pid {
            return false;
        }

        // Kiểm tra chuỗi owner (tối đa 4 cấp) xem có trỏ về cửa sổ đích không
        let mut same_owner = false;
        let mut cur = GetWindow(hit_root, GW_OWNER);
        for _ in 0..4 {
            if cur.is_null() {
                break;
            }
            if cur == exp_root {
                same_owner = true;
                break;
            }
            cur = GetWindow(cur, GW_OWNER);
        }

        let class_name = read_class_name(hit_root);
        let style = GetWindowLongW(hit_root, GWL_STYLE) as u32;
        is_non_modal_popup_class_and_style(&class_name, style, same_owner)
    }
}

/// Liệt kê tất cả cửa sổ người dùng đang mở (loại bỏ cửa sổ hệ thống vô hình và UWP cloaked)
pub fn list_windows(filter: Option<&str>) -> Vec<WindowInfo> {
    struct Ctx {
        windows: Vec<WindowInfo>,
        filter_lower: Option<String>,
    }

    let mut ctx = Ctx {
        windows: Vec::new(),
        filter_lower: filter.map(|s| s.trim().to_lowercase()).filter(|s| !s.is_empty()),
    };

    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = unsafe { &mut *(lparam as *mut Ctx) };
        if unsafe { IsWindowVisible(hwnd) } == 0 || is_window_cloaked(hwnd) {
            return 1;
        }
        let title = read_window_title(hwnd);
        if title.trim().is_empty() {
            return 1;
        }
        let bounds = read_window_bounds(hwnd);
        // Bỏ qua các cửa sổ tiện ích kích thước bằng 0 trừ khi đang bị thu nhỏ
        if bounds.width < 10 && bounds.height < 10 && unsafe { IsIconic(hwnd) } == 0 {
            return 1;
        }
        if let Some(info) = inspect_window(hwnd) {
            // Bỏ qua chính lớp phủ overlay và tiến trình của vantage
            if info.title.starts_with("Vantage.Overlay") || info.pid == std::process::id() {
                return 1;
            }
            if let Some(ref f) = ctx.filter_lower {
                let matched = info.title.to_lowercase().contains(f)
                    || info.process_name.to_lowercase().contains(f)
                    || info.hwnd_hex.to_lowercase() == *f
                    || info.pid.to_string() == *f;
                if !matched {
                    return 1;
                }
            }
            ctx.windows.push(info);
        }
        1
    }

    unsafe {
        EnumWindows(Some(enum_proc), &mut ctx as *mut Ctx as LPARAM);
    }
    ctx.windows
}

/// Tìm HWND theo tên tiêu đề, tên process, PID hoặc hex HWND
pub fn resolve_hwnd(target: &str) -> Option<WindowInfo> {
    let trimmed = target.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(hex) = trimmed.strip_prefix("0x").or_else(|| trimmed.strip_prefix("0X")) {
        if let Ok(val) = usize::from_str_radix(hex, 16) {
            if let Some(info) = inspect_window(val as HWND) {
                return Some(info);
            }
        }
    }
    let all = list_windows(Some(trimmed));
    // Ưu tiên khớp chính xác tên process hoặc tiêu đề rồi mới tới chứa chuỗi con
    let lower = trimmed.to_lowercase();
    all.iter()
        .find(|w| w.title.to_lowercase() == lower || w.process_name.to_lowercase() == lower)
        .or_else(|| all.first())
        .cloned()
}

/// Đưa cửa sổ lên foreground chắc chắn bằng AttachThreadInput kèm xác thực GetForegroundWindow
pub fn focus_window(hwnd_val: isize) -> Result<WindowInfo, String> {
    let hwnd = hwnd_val as HWND;
    if hwnd.is_null() {
        return Err("HWND không hợp lệ".to_string());
    }
    let attempt_focus = || unsafe {
        let mut target_pid: u32 = 0;
        let target_tid = GetWindowThreadProcessId(hwnd, &mut target_pid);
        if target_pid != 0 {
            let _ = AllowSetForegroundWindow(target_pid);
        }
        if IsIconic(hwnd) != 0 {
            ShowWindow(hwnd, SW_RESTORE);
        } else {
            ShowWindow(hwnd, SW_SHOW);
        }

        let fg = GetForegroundWindow();
        let cur_tid = GetCurrentThreadId();
        let fg_tid = if !fg.is_null() {
            GetWindowThreadProcessId(fg, null_mut())
        } else {
            0
        };

        // Gắn tạm luồng input để vượt cơ chế chặn SetForegroundWindow của Windows
        let attached_fg = fg_tid != 0 && fg_tid != cur_tid && AttachThreadInput(cur_tid, fg_tid, 1) != 0;
        let attached_target =
            target_tid != 0 && target_tid != cur_tid && AttachThreadInput(cur_tid, target_tid, 1) != 0;

        let _ = BringWindowToTop(hwnd);
        let _ = SetForegroundWindow(hwnd);

        if attached_target {
            AttachThreadInput(cur_tid, target_tid, 0);
        }
        if attached_fg {
            AttachThreadInput(cur_tid, fg_tid, 0);
        }
    };

    attempt_focus();

    // Chờ xác thực cửa sổ thực sự lên foreground (tối đa 450ms, nhịp 25ms, thử lại ở 150ms & 300ms)
    let start = Instant::now();
    let deadline = start + Duration::from_millis(450);
    let mut retries_done = 0u8;
    while Instant::now() < deadline {
        if unsafe { GetForegroundWindow() } == hwnd {
            break;
        }
        let elapsed = start.elapsed().as_millis();
        if (retries_done == 0 && elapsed >= 150) || (retries_done == 1 && elapsed >= 300) {
            retries_done += 1;
            attempt_focus();
        }
        thread::sleep(Duration::from_millis(25));
    }

    inspect_window(hwnd).ok_or_else(|| "Không đọc được trạng thái cửa sổ sau khi focus".to_string())
}

pub fn minimize_window(hwnd_val: isize) -> Result<(), String> {
    unsafe {
        ShowWindow(hwnd_val as HWND, SW_MINIMIZE);
    }
    Ok(())
}

pub fn maximize_window(hwnd_val: isize) -> Result<(), String> {
    unsafe {
        ShowWindow(hwnd_val as HWND, SW_MAXIMIZE);
    }
    Ok(())
}

pub fn close_window(hwnd_val: isize) -> Result<(), String> {
    let ok = unsafe { PostMessageW(hwnd_val as HWND, WM_CLOSE, 0, 0) };
    if ok == 0 {
        return Err("Không gửi được thông điệp WM_CLOSE tới cửa sổ".to_string());
    }
    Ok(())
}

pub fn resize_move_window(hwnd_val: isize, x: i32, y: i32, width: i32, height: i32) -> Result<WindowInfo, String> {
    let hwnd = hwnd_val as HWND;
    unsafe {
        if IsIconic(hwnd) != 0 || IsZoomed(hwnd) != 0 {
            ShowWindow(hwnd, SW_RESTORE);
        }
        let ok = SetWindowPos(hwnd, null_mut(), x, y, width.max(100), height.max(80), SWP_NOZORDER);
        if ok == 0 {
            return Err("SetWindowPos thất bại".to_string());
        }
    }
    inspect_window(hwnd).ok_or_else(|| "Không đọc được cửa sổ sau khi đổi kích thước".to_string())
}

/// Khởi chạy ứng dụng hoặc mở URL bằng Windows Shell mặc định
pub fn launch_app_or_url(target: &str, args: Option<&[String]>) -> Result<String, String> {
    let trimmed = target.trim();
    if trimmed.is_empty() {
        return Err("Target khởi chạy rỗng".to_string());
    }
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        let mut cmd = Command::new("cmd");
        cmd.args(["/C", "start", "", trimmed]);
        cmd.spawn()
            .map_err(|e| format!("Không thể mở URL '{}': {}", trimmed, e))?;
        return Ok(format!("Đã mở URL: {}", trimmed));
    }

    let mut cmd = Command::new(trimmed);
    if let Some(arg_list) = args {
        cmd.args(arg_list);
    }
    match cmd.spawn() {
        Ok(child) => Ok(format!("Đã khởi chạy '{}' (PID {})", trimmed, child.id())),
        Err(_) => {
            // Fallback sang ShellExecute qua `cmd /C start` cho ứng dụng UWP / App Alias
            let mut shell_cmd = Command::new("cmd");
            shell_cmd.args(["/C", "start", "", trimmed]);
            if let Some(arg_list) = args {
                shell_cmd.args(arg_list);
            }
            shell_cmd
                .spawn()
                .map_err(|e| format!("Không thể khởi chạy '{}': {}", trimmed, e))?;
            Ok(format!("Đã khởi chạy qua Windows Shell: {}", trimmed))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn popup_classifier_blocks_same_pid_modal_dialog() {
        // Modal dialog #32770 hoặc dialog có thanh tiêu đề WS_CAPTION luôn phải bị báo occluded
        assert!(!is_non_modal_popup_class_and_style("#32770", WS_POPUP | WS_CAPTION, true));
        assert!(!is_non_modal_popup_class_and_style("Chrome_WidgetWin_1", WS_POPUP | WS_CAPTION, true));
        // Cửa sổ thường không có owner trỏ về target phải bị báo occluded
        assert!(!is_non_modal_popup_class_and_style("Chrome_WidgetWin_1", WS_POPUP, false));
        // Popup menu / dropdown / tooltip hoặc borderless owned popup mới được cho qua
        assert!(is_non_modal_popup_class_and_style("#32768", WS_POPUP, true));
        assert!(is_non_modal_popup_class_and_style("tooltips_class32", WS_POPUP, false));
        assert!(is_non_modal_popup_class_and_style("Chrome_WidgetWin_2", WS_POPUP, true));
    }
}
