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
        AllowSetForegroundWindow, ASFW_ANY, BringWindowToTop, EnumWindows, GA_ROOT, GetAncestor,
        GetForegroundWindow, GetWindowRect, GetWindowTextLengthW, GetWindowTextW,
        GetWindowThreadProcessId, IsIconic, IsWindowVisible, IsZoomed, PostMessageW, SW_MAXIMIZE,
        SW_MINIMIZE, SW_RESTORE, SW_SHOW, SetForegroundWindow, SetWindowPos, ShowWindow,
        SWP_NOZORDER, WM_CLOSE, WindowFromPoint,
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
            // Bỏ qua chính lớp phủ overlay của Vantage nếu có
            if info.title.starts_with("Vantage.Overlay") {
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
        let _ = AllowSetForegroundWindow(ASFW_ANY);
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
        let target_tid = GetWindowThreadProcessId(hwnd, null_mut());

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

    // Chờ xác thực cửa sổ thực sự lên foreground (tối đa 160ms, thử lại 1 lần ở mốc 70ms)
    let deadline = Instant::now() + Duration::from_millis(160);
    let mut retried = false;
    while Instant::now() < deadline {
        if unsafe { GetForegroundWindow() } == hwnd {
            break;
        }
        if !retried && deadline.saturating_duration_since(Instant::now()) <= Duration::from_millis(90) {
            retried = true;
            attempt_focus();
        }
        thread::sleep(Duration::from_millis(15));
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
