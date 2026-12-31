// Module quản lý cửa sổ hệ điều hành (list, active, focus, launch, resize, minimize/maximize/close)
use crate::geometry::Rect;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::ptr::null_mut;
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};
use windows_sys::core::BOOL;
use windows_sys::Win32::{
    Foundation::{CloseHandle, HWND, LPARAM, POINT, RECT},
    Graphics::Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute},
    System::Threading::{
        AttachThreadInput, GetCurrentThreadId, GetExitCodeProcess, OpenProcess,
        PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
    },
    UI::Shell::ShellExecuteW,
    UI::WindowsAndMessaging::{
        AllowSetForegroundWindow, BringWindowToTop, EnumWindows, GA_ROOT, GW_OWNER, GWL_STYLE,
        GetAncestor, GetClassNameW, GetCursorPos, GetForegroundWindow, GetWindow, GetWindowLongW,
        GetWindowRect, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsIconic,
        IsWindow, IsWindowVisible, IsZoomed, PostMessageW, SW_MAXIMIZE, SW_MINIMIZE, SW_RESTORE,
        SW_SHOW, SW_SHOWNORMAL, SetForegroundWindow, SetWindowPos, ShowWindow, SWP_NOZORDER,
        WM_CLOSE, WS_CAPTION, WS_POPUP, WindowFromPoint,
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

/// Lấy tọa độ vật lý hiện tại của con trỏ chuột (dùng để đánh dấu trên ảnh annotate)
pub fn get_cursor_pos() -> Option<(i32, i32)> {
    let mut pt = POINT { x: 0, y: 0 };
    if unsafe { GetCursorPos(&mut pt) } != 0 {
        Some((pt.x, pt.y))
    } else {
        None
    }
}

/// Lấy cửa sổ đang nằm trên cùng (foreground)
pub fn get_active_window() -> Option<WindowInfo> {
    let fg = unsafe { GetForegroundWindow() };
    inspect_window(fg)
}

/// Kiểm tra nhanh (5 điểm mẫu) xem cửa sổ có đang bị cửa sổ khác che phủ khi chụp WYSIWYG hay không
pub fn is_window_occluded(win: &WindowInfo) -> bool {
    if win.is_foreground || win.bounds.width < 12 || win.bounds.height < 12 {
        return false;
    }
    let b = win.bounds;
    let pts = [
        b.center(),
        (b.x + b.width / 4, b.y + b.height / 4),
        (b.x + (b.width * 3) / 4, b.y + b.height / 4),
        (b.x + b.width / 4, b.y + (b.height * 3) / 4),
        (b.x + (b.width * 3) / 4, b.y + (b.height * 3) / 4),
    ];
    for (px, py) in pts {
        if let Some(hit) = window_at_point(px, py) {
            if !is_allowed_overlay_or_popup(hit.hwnd, win.hwnd) {
                return true;
            }
        }
    }
    false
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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CloseResult {
    pub closed: String,
    pub hwnd: String,
    pub pid: u32,
    pub window_closed: bool,
    pub process_exited: bool,
}

fn is_process_exited(pid: u32) -> bool {
    if pid == 0 {
        return true;
    }
    const STILL_ACTIVE: u32 = 259;
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return true;
        }
        let mut code: u32 = 0;
        let ok = GetExitCodeProcess(handle, &mut code);
        CloseHandle(handle);
        ok != 0 && code != STILL_ACTIVE
    }
}

/// Gửi WM_CLOSE và poll best-effort tối đa 350ms để báo rõ cửa sổ đã đóng và tiến trình đã thoát hay ẩn xuống tray
pub fn close_window_verified(hwnd_val: isize) -> Result<CloseResult, String> {
    let hwnd = hwnd_val as HWND;
    let info = inspect_window(hwnd).ok_or_else(|| "Không đọc được cửa sổ cần đóng".to_string())?;
    let ok = unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
    if ok == 0 {
        return Err("Không gửi được thông điệp WM_CLOSE tới cửa sổ".to_string());
    }

    let deadline = Instant::now() + Duration::from_millis(350);
    let mut window_closed = false;
    let mut process_exited = false;
    while Instant::now() < deadline {
        window_closed = unsafe { IsWindow(hwnd) == 0 || IsWindowVisible(hwnd) == 0 };
        process_exited = is_process_exited(info.pid);
        if window_closed && process_exited {
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }

    Ok(CloseResult {
        closed: info.title,
        hwnd: info.hwnd_hex,
        pid: info.pid,
        window_closed,
        process_exited,
    })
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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LaunchResult {
    pub message: String,
    pub method: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub window: Option<WindowInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaunchMatch {
    None,
    Single { name: String, target: String },
    Ambiguous(Vec<String>),
}

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Gọi Win32 ShellExecuteW trực tiếp (không đi qua `cmd /C start`) cho URL, .lnk và shell:AppsFolder
fn shell_execute_open(target: &str, params: Option<&str>) -> Result<(), String> {
    let verb = to_wide_null("open");
    let file = to_wide_null(target);
    let p_wide = params.map(to_wide_null);
    let p_ptr = p_wide.as_ref().map(|v| v.as_ptr()).unwrap_or(null_mut());
    let ret = unsafe {
        ShellExecuteW(
            null_mut(),
            verb.as_ptr(),
            file.as_ptr(),
            p_ptr,
            null_mut(),
            SW_SHOWNORMAL,
        )
    } as isize;
    if ret <= 32 {
        return Err(format!("ShellExecuteW thất bại (mã {}) cho '{}'", ret, target));
    }
    Ok(())
}

/// Chặn ký tự shell-injection nguy hiểm trong tên ứng dụng
pub fn has_unsafe_launch_chars(target: &str) -> bool {
    target
        .chars()
        .any(|c| matches!(c, '&' | '|' | ';' | '`' | '$' | '>' | '<' | '\r' | '\n'))
}

/// Chấm điểm danh sách ứng viên Start Menu / AppsFolder theo truy vấn (trả Ambiguous nếu nhiều ứng viên ngang điểm)
pub fn rank_launch_candidates(query: &str, entries: &[(String, String)]) -> LaunchMatch {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return LaunchMatch::None;
    }
    let mut scored: Vec<(u32, &str, &str)> = Vec::new();
    for (name, target) in entries {
        let nl = name.trim().to_lowercase();
        if nl.is_empty()
            || nl.contains("uninst")
            || nl.contains("gỡ cài đặt")
            || nl.starts_with("readme")
            || nl.starts_with("help ")
        {
            continue;
        }
        let score = if nl == q {
            100
        } else if nl.starts_with(&q) {
            88
        } else if nl.split_whitespace().any(|tok| tok == q) {
            84
        } else if nl.contains(&q) {
            72
        } else {
            0
        };
        if score > 0 {
            scored.push((score, name.as_str(), target.as_str()));
        }
    }
    if scored.is_empty() {
        return LaunchMatch::None;
    }
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.len().cmp(&b.1.len())));
    // Loại bỏ trùng tên (ví dụ cùng shortcut ở cả ProgramData và AppData)
    let mut dedup: Vec<(u32, String, String)> = Vec::new();
    for (sc, nm, tg) in scored {
        if !dedup.iter().any(|(_, existing, _)| existing.eq_ignore_ascii_case(nm)) {
            dedup.push((sc, nm.to_string(), tg.to_string()));
        }
    }
    if dedup.len() >= 2 && dedup[0].0 < 100 && dedup[0].0.saturating_sub(dedup[1].0) < 10 {
        let cands: Vec<String> = dedup.into_iter().take(5).map(|(_, n, _)| n).collect();
        return LaunchMatch::Ambiguous(cands);
    }
    LaunchMatch::Single {
        name: dedup[0].1.clone(),
        target: dedup[0].2.clone(),
    }
}

/// Quét thuần Rust tất cả shortcut `.lnk` trong Start Menu (ProgramData + AppData, tối đa 4 cấp, < 15ms)
pub fn collect_start_menu_lnks_in_dirs(roots: &[PathBuf]) -> Vec<(String, String)> {
    fn walk(dir: &Path, depth: usize, out: &mut Vec<(String, String)>) {
        if depth > 4 || out.len() >= 800 {
            return;
        }
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in rd.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, depth + 1, out);
            } else if path
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.eq_ignore_ascii_case("lnk"))
                .unwrap_or(false)
            {
                if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                    out.push((stem.to_string(), path.to_string_lossy().to_string()));
                }
            }
        }
    }
    let mut out = Vec::new();
    for root in roots {
        if root.exists() {
            walk(root, 0, &mut out);
        }
    }
    out
}

fn default_start_menu_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(pd) = std::env::var("ProgramData") {
        dirs.push(PathBuf::from(pd).join("Microsoft\\Windows\\Start Menu\\Programs"));
    }
    if let Ok(ad) = std::env::var("APPDATA") {
        dirs.push(PathBuf::from(ad).join("Microsoft\\Windows\\Start Menu\\Programs"));
    }
    dirs
}

/// Fallback cuối (có cache) cho ứng dụng Microsoft Store / UWP không có file `.lnk` cổ điển
fn cached_start_apps() -> Vec<(String, String)> {
    static CACHE: OnceLock<Mutex<Option<Vec<(String, String)>>>> = OnceLock::new();
    let lock = CACHE.get_or_init(|| Mutex::new(None));
    let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(ref list) = *guard {
        return list.clone();
    }
    // Không bao giờ nội suy input người dùng vào PowerShell; chỉ liệt kê danh sách rồi lọc trong Rust
    let output = Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-WindowStyle",
            "Hidden",
            "-Command",
            "Get-StartApps | ForEach-Object { ($_.Name -replace '\\|',' ') + '|' + $_.AppID }",
        ])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output();

    let mut apps = Vec::new();
    if let Ok(out) = output {
        if out.status.success() {
            let text = String::from_utf8_lossy(&out.stdout);
            for line in text.lines() {
                if let Some((name, app_id)) = line.split_once('|') {
                    let n = name.trim();
                    let id = app_id.trim();
                    if !n.is_empty() && !id.is_empty() {
                        apps.push((n.to_string(), id.to_string()));
                    }
                }
            }
        }
    }
    *guard = Some(apps.clone());
    apps
}

fn poll_launched_window(before_hwnds: &HashSet<isize>, spawned_pid: Option<u32>, hint: &str) -> Option<WindowInfo> {
    let deadline = Instant::now() + Duration::from_millis(1600);
    let hint_l = hint.trim().to_lowercase();
    while Instant::now() < deadline {
        let cur = list_windows(None);
        // Ưu tiên khớp chính xác PID vừa spawn (không bao giờ nhận nhầm cửa sổ cũ trong before_hwnds)
        if let Some(pid) = spawned_pid {
            if let Some(w) = cur.iter().find(|w| w.pid == pid && !before_hwnds.contains(&w.hwnd)) {
                return Some(w.clone());
            }
        }
        if let Some(w) = cur.iter().find(|w| !before_hwnds.contains(&w.hwnd)) {
            return Some(w.clone());
        }
        // Chỉ fallback theo hint khi KHÔNG có spawned_pid (trường hợp ShellExecuteW kích hoạt lại app single-instance)
        if spawned_pid.is_none() && !hint_l.is_empty() {
            if let Some(w) = cur.iter().find(|w| {
                w.is_foreground
                    && (w.title.to_lowercase().contains(&hint_l)
                        || w.process_name.to_lowercase().contains(&hint_l))
            }) {
                return Some(w.clone());
            }
        }
        thread::sleep(Duration::from_millis(80));
    }
    None
}

/// Khởi chạy ứng dụng hoặc mở URL bằng đường nhanh trực tiếp -> Start Menu .lnk (ShellExecuteW) -> AppsFolder fallback
pub fn launch_app_or_url(target: &str, args: Option<&[String]>) -> Result<LaunchResult, String> {
    let trimmed = target.trim();
    if trimmed.is_empty() {
        return Err("Target khởi chạy rỗng".to_string());
    }
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        shell_execute_open(trimmed, None)?;
        return Ok(LaunchResult {
            message: format!("Đã mở URL: {}", trimmed),
            method: "shell_execute_url".to_string(),
            pid: None,
            window: None,
        });
    }
    if has_unsafe_launch_chars(trimmed) {
        return Err(format!(
            "Target '{}' chứa ký tự điều khiển shell không hợp lệ (OWASP LLM06)",
            trimmed
        ));
    }

    let before_hwnds: HashSet<isize> = list_windows(None).into_iter().map(|w| w.hwnd).collect();
    let joined_params = args.filter(|a| !a.is_empty()).map(|a| a.join(" "));

    // 1. Nếu là đường dẫn .lnk tồn tại trực tiếp -> ShellExecuteW ngay
    let as_path = Path::new(trimmed);
    if as_path.exists()
        && as_path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("lnk"))
            .unwrap_or(false)
    {
        shell_execute_open(trimmed, joined_params.as_deref())?;
        let hint = as_path.file_stem().and_then(|s| s.to_str()).unwrap_or(trimmed);
        let win = poll_launched_window(&before_hwnds, None, hint);
        return Ok(LaunchResult {
            message: format!("Đã khởi chạy shortcut '{}'", trimmed),
            method: "shell_execute_lnk".to_string(),
            pid: win.as_ref().map(|w| w.pid),
            window: win,
        });
    }

    // 2. Đường nhanh trực tiếp (exe có trong PATH hoặc đường dẫn đầy đủ; đóng hẳn stdio để không giữ pipe MCP)
    let mut cmd = Command::new(trimmed);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(arg_list) = args {
        cmd.args(arg_list);
    }
    if let Ok(child) = cmd.spawn() {
        let spawned_pid = child.id();
        let win = poll_launched_window(&before_hwnds, Some(spawned_pid), trimmed);
        return Ok(LaunchResult {
            message: format!("Đã khởi chạy '{}' (PID {})", trimmed, spawned_pid),
            method: "direct_spawn".to_string(),
            pid: Some(spawned_pid),
            window: win,
        });
    }

    // 3. Quét Start Menu .lnk thuần Rust (< 15ms) -> mở bằng ShellExecuteW
    let lnks = collect_start_menu_lnks_in_dirs(&default_start_menu_dirs());
    match rank_launch_candidates(trimmed, &lnks) {
        LaunchMatch::Single { name, target: lnk_path } => {
            shell_execute_open(&lnk_path, joined_params.as_deref())?;
            let win = poll_launched_window(&before_hwnds, None, &name);
            return Ok(LaunchResult {
                message: format!("Đã khởi chạy '{}' qua Start Menu ({})", name, lnk_path),
                method: "start_menu_lnk".to_string(),
                pid: win.as_ref().map(|w| w.pid),
                window: win,
            });
        }
        LaunchMatch::Ambiguous(cands) => {
            return Err(format!(
                "Nhiều ứng dụng Start Menu khớp '{}': {}. Hãy truyền tên đầy đủ hơn.",
                trimmed,
                cands.join(", ")
            ));
        }
        LaunchMatch::None => {}
    }

    // 4. Fallback cuối: danh sách AppsFolder (có cache) cho ứng dụng Microsoft Store / UWP
    let apps = cached_start_apps();
    match rank_launch_candidates(trimmed, &apps) {
        LaunchMatch::Single { name, target: app_id } => {
            let uri = format!("shell:AppsFolder\\{}", app_id);
            shell_execute_open(&uri, None)?;
            let win = poll_launched_window(&before_hwnds, None, &name);
            Ok(LaunchResult {
                message: format!("Đã khởi chạy '{}' qua AppsFolder ({})", name, app_id),
                method: "apps_folder".to_string(),
                pid: win.as_ref().map(|w| w.pid),
                window: win,
            })
        }
        LaunchMatch::Ambiguous(cands) => Err(format!(
            "Nhiều ứng dụng AppsFolder khớp '{}': {}. Hãy truyền tên đầy đủ hơn.",
            trimmed,
            cands.join(", ")
        )),
        LaunchMatch::None => Err(format!(
            "Không tìm thấy ứng dụng '{}' trong PATH, Start Menu (.lnk) hoặc AppsFolder",
            trimmed
        )),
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

    #[test]
    fn launch_matcher_handles_fuzzy_ambiguity_synthetic_lnk_and_injection() {
        assert!(has_unsafe_launch_chars("notepad & calc"));
        assert!(has_unsafe_launch_chars("imou; rm -rf"));
        assert!(!has_unsafe_launch_chars("Imou Life"));

        let entries = vec![
            ("Imou".to_string(), "C:\\Start\\Imou.lnk".to_string()),
            ("Imou.uninst".to_string(), "C:\\Start\\Imou.uninst.lnk".to_string()),
            ("Uninstall Imou Life".to_string(), "C:\\Start\\Uninstall Imou Life.lnk".to_string()),
            ("Visual Studio Code".to_string(), "C:\\Start\\VSCode.lnk".to_string()),
            ("Visual Studio 2022".to_string(), "C:\\Start\\VS2022.lnk".to_string()),
        ];

        // Bỏ qua cả Imou.uninst và Uninstall, khớp duy nhất "Imou" ngay cả khi gõ tiền tố "imo"
        assert_eq!(
            rank_launch_candidates("imo", &entries),
            LaunchMatch::Single {
                name: "Imou".to_string(),
                target: "C:\\Start\\Imou.lnk".to_string()
            }
        );

        // Nhiều ứng viên ngang điểm -> trả Ambiguous, không chọn bừa
        match rank_launch_candidates("visual studio", &entries) {
            LaunchMatch::Ambiguous(list) => assert_eq!(list.len(), 2),
            other => panic!("Phải trả Ambiguous cho 'visual studio', nhận: {:?}", other),
        }

        // Kiểm tra quét thư mục .lnk giả lập thật trên đĩa tạm
        let tmp_dir = std::env::temp_dir().join(format!("vantage_lnk_test_{}", std::process::id()));
        let sub = tmp_dir.join("Imou");
        std::fs::create_dir_all(&sub).unwrap();
        let fake_lnk = sub.join("Imou Life.lnk");
        std::fs::write(&fake_lnk, b"").unwrap();
        let found = collect_start_menu_lnks_in_dirs(std::slice::from_ref(&tmp_dir));
        let _ = std::fs::remove_dir_all(&tmp_dir);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].0, "Imou Life");
    }
}
