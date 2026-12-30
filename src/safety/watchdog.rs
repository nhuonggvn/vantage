// Lớp giám sát an toàn cấp hệ thống chuẩn Skydive: Double-Esc Kill Switch + lọc chuẩn cờ phím/chuột ảo (INJECTED)
use crate::executor::input::VANTAGE_INPUT_EXTRA_INFO;
use serde::{Deserialize, Serialize};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};
use windows_sys::Win32::{
    Foundation::{LPARAM, LRESULT, WPARAM},
    UI::{
        Input::KeyboardAndMouse::VK_ESCAPE,
        WindowsAndMessaging::{
            CallNextHookEx, DispatchMessageW, GetMessageW, KBDLLHOOKSTRUCT, MSG, MSLLHOOKSTRUCT,
            SetWindowsHookExW, TranslateMessage, UnhookWindowsHookEx, WH_KEYBOARD_LL, WH_MOUSE_LL,
            WM_KEYDOWN, WM_LBUTTONDOWN, WM_MOUSEMOVE, WM_RBUTTONDOWN, WM_SYSKEYDOWN,
        },
    },
};

static KILLED_BY_DOUBLE_ESC: AtomicBool = AtomicBool::new(false);
static INTERRUPTED_BY_USER_INPUT: AtomicBool = AtomicBool::new(false);
static BATCH_ACTIVE: AtomicBool = AtomicBool::new(false);
static WATCH_PHYSICAL_TAKEOVER: AtomicBool = AtomicBool::new(false);
static LAST_ESC_MS: AtomicU64 = AtomicU64::new(0);
static LAST_USER_MOUSE_X: AtomicI32 = AtomicI32::new(i32::MIN);
static LAST_USER_MOUSE_Y: AtomicI32 = AtomicI32::new(i32::MIN);
static WATCHDOG_STARTED: AtomicBool = AtomicBool::new(false);

const DOUBLE_ESC_WINDOW_MS: u64 = 800;
const TAKEOVER_MOUSE_DELTA_PX: i32 = 36;
// Cờ chuẩn của Windows đánh dấu sự kiện sinh bởi phần mềm (SendInput / bộ gõ IME như Unikey/EVKey)
const LLKHF_INJECTED_FLAG: u32 = 0x0000_0010;
const LLKHF_LOWER_IL_INJECTED_FLAG: u32 = 0x0000_0002;
const LLMHF_INJECTED_FLAG: u32 = 0x0000_0001;
const LLMHF_LOWER_IL_INJECTED_FLAG: u32 = 0x0000_0002;

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub fn is_injected_key(flags: u32, extra: usize) -> bool {
    extra == VANTAGE_INPUT_EXTRA_INFO
        || (flags & (LLKHF_INJECTED_FLAG | LLKHF_LOWER_IL_INJECTED_FLAG)) != 0
}

pub fn is_injected_mouse(flags: u32, extra: usize) -> bool {
    extra == VANTAGE_INPUT_EXTRA_INFO
        || (flags & (LLMHF_INJECTED_FLAG | LLMHF_LOWER_IL_INJECTED_FLAG)) != 0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WatchdogStatus {
    pub running: bool,
    pub killed_by_double_esc: bool,
    pub interrupted_by_user_input: bool,
    pub batch_active: bool,
    pub mode: String,
}

unsafe extern "system" fn ll_keyboard_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 && (wparam as u32 == WM_KEYDOWN || wparam as u32 == WM_SYSKEYDOWN) {
        let info = unsafe { &*(lparam as *const KBDLLHOOKSTRUCT) };
        // Lọc tuyệt đối mọi phím ảo (SendInput / bộ gõ tiếng Việt IME tái phát sự kiện)
        if !is_injected_key(info.flags, info.dwExtraInfo) && BATCH_ACTIVE.load(Ordering::Relaxed) {
            if info.vkCode == VK_ESCAPE as u32 {
                let t = now_ms();
                let prev = LAST_ESC_MS.swap(t, Ordering::SeqCst);
                if t.saturating_sub(prev) <= DOUBLE_ESC_WINDOW_MS {
                    KILLED_BY_DOUBLE_ESC.store(true, Ordering::SeqCst);
                    INTERRUPTED_BY_USER_INPUT.store(true, Ordering::SeqCst);
                }
            } else if WATCH_PHYSICAL_TAKEOVER.load(Ordering::Relaxed) {
                INTERRUPTED_BY_USER_INPUT.store(true, Ordering::SeqCst);
            }
        }
    }
    unsafe { CallNextHookEx(null_mut(), code, wparam, lparam) }
}

unsafe extern "system" fn ll_mouse_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0
        && BATCH_ACTIVE.load(Ordering::Relaxed)
        && WATCH_PHYSICAL_TAKEOVER.load(Ordering::Relaxed)
    {
        let info = unsafe { &*(lparam as *const MSLLHOOKSTRUCT) };
        if !is_injected_mouse(info.flags, info.dwExtraInfo) {
            let msg = wparam as u32;
            if msg == WM_LBUTTONDOWN || msg == WM_RBUTTONDOWN {
                INTERRUPTED_BY_USER_INPUT.store(true, Ordering::SeqCst);
            } else if msg == WM_MOUSEMOVE {
                let px = info.pt.x;
                let py = info.pt.y;
                let prev_x = LAST_USER_MOUSE_X.swap(px, Ordering::Relaxed);
                let prev_y = LAST_USER_MOUSE_Y.swap(py, Ordering::Relaxed);
                if prev_x != i32::MIN {
                    let dx = (px - prev_x).abs();
                    let dy = (py - prev_y).abs();
                    if dx + dy >= TAKEOVER_MOUSE_DELTA_PX {
                        INTERRUPTED_BY_USER_INPUT.store(true, Ordering::SeqCst);
                    }
                }
            }
        }
    }
    unsafe { CallNextHookEx(null_mut(), code, wparam, lparam) }
}

/// Khởi động luồng Low-Level Hook theo dõi Double-Esc (và tùy chọn Physical Takeover)
pub fn start_watchdog() {
    if WATCHDOG_STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    let _ = thread::Builder::new()
        .name("vantage-watchdog".to_string())
        .spawn(|| unsafe {
            let kb_hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(ll_keyboard_proc), null_mut(), 0);
            let ms_hook = SetWindowsHookExW(WH_MOUSE_LL, Some(ll_mouse_proc), null_mut(), 0);

            let mut msg: MSG = std::mem::zeroed();
            while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }

            if !kb_hook.is_null() {
                UnhookWindowsHookEx(kb_hook);
            }
            if !ms_hook.is_null() {
                UnhookWindowsHookEx(ms_hook);
            }
        });
}

/// Bắt đầu giám sát 1 batch; mặc định chuẩn Skydive chỉ ngắt khi bấm Double-Esc trừ khi bật physical_takeover
pub fn begin_batch_guard(watch_physical_takeover: bool) {
    INTERRUPTED_BY_USER_INPUT.store(false, Ordering::SeqCst);
    LAST_USER_MOUSE_X.store(i32::MIN, Ordering::SeqCst);
    LAST_USER_MOUSE_Y.store(i32::MIN, Ordering::SeqCst);
    WATCH_PHYSICAL_TAKEOVER.store(watch_physical_takeover, Ordering::SeqCst);
    BATCH_ACTIVE.store(true, Ordering::SeqCst);
}

pub fn end_batch_guard() {
    BATCH_ACTIVE.store(false, Ordering::SeqCst);
    WATCH_PHYSICAL_TAKEOVER.store(false, Ordering::SeqCst);
    // Chỉ giữ khóa phiên khi người dùng chủ động nhấn Double-Esc
    if !KILLED_BY_DOUBLE_ESC.load(Ordering::SeqCst) {
        INTERRUPTED_BY_USER_INPUT.store(false, Ordering::SeqCst);
    }
}

/// Kiểm tra xem phiên có đang bị khóa cứng bởi Double-Esc trước khi chạy batch mới không
pub fn check_session_killed() -> Option<&'static str> {
    if KILLED_BY_DOUBLE_ESC.load(Ordering::SeqCst) {
        return Some("killed_by_double_esc");
    }
    None
}

/// Kiểm tra ngắt ngay trong lúc batch đang chạy
pub fn check_interrupted() -> Option<&'static str> {
    if KILLED_BY_DOUBLE_ESC.load(Ordering::SeqCst) {
        return Some("killed_by_double_esc");
    }
    if INTERRUPTED_BY_USER_INPUT.load(Ordering::SeqCst) {
        return Some("interrupted_by_user_takeover");
    }
    None
}

pub fn reset_interrupts() {
    KILLED_BY_DOUBLE_ESC.store(false, Ordering::SeqCst);
    INTERRUPTED_BY_USER_INPUT.store(false, Ordering::SeqCst);
    BATCH_ACTIVE.store(false, Ordering::SeqCst);
    WATCH_PHYSICAL_TAKEOVER.store(false, Ordering::SeqCst);
}

pub fn status() -> WatchdogStatus {
    WatchdogStatus {
        running: WATCHDOG_STARTED.load(Ordering::Relaxed),
        killed_by_double_esc: KILLED_BY_DOUBLE_ESC.load(Ordering::SeqCst),
        interrupted_by_user_input: INTERRUPTED_BY_USER_INPUT.load(Ordering::SeqCst),
        batch_active: BATCH_ACTIVE.load(Ordering::Relaxed),
        mode: if WATCH_PHYSICAL_TAKEOVER.load(Ordering::Relaxed) {
            "double_esc_and_physical".to_string()
        } else {
            "double_esc_only".to_string()
        },
    }
}

#[cfg(test)]
pub fn simulate_double_esc_for_test() {
    KILLED_BY_DOUBLE_ESC.store(true, Ordering::SeqCst);
    INTERRUPTED_BY_USER_INPUT.store(true, Ordering::SeqCst);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn injected_flags_filter_out_ime_and_software_events() {
        // Phím tái phát bởi Unikey/EVKey có extra=0 nhưng gắn LLKHF_INJECTED phải bị lọc bỏ
        assert!(is_injected_key(LLKHF_INJECTED_FLAG, 0));
        assert!(is_injected_key(0, VANTAGE_INPUT_EXTRA_INFO));
        assert!(!is_injected_key(0, 0));

        assert!(is_injected_mouse(LLMHF_INJECTED_FLAG, 0));
        assert!(is_injected_mouse(0, VANTAGE_INPUT_EXTRA_INFO));
        assert!(!is_injected_mouse(0, 0));
    }

    #[test]
    fn watchdog_state_transition_roundtrip() {
        reset_interrupts();
        assert_eq!(check_session_killed(), None);

        begin_batch_guard(false);
        assert!(status().batch_active);
        simulate_double_esc_for_test();
        assert_eq!(check_interrupted(), Some("killed_by_double_esc"));
        end_batch_guard();
        assert!(!status().batch_active);
        // Double-Esc phải giữ khóa phiên cho tới khi người dùng reset rõ ràng
        assert_eq!(check_session_killed(), Some("killed_by_double_esc"));

        reset_interrupts();
        assert_eq!(check_session_killed(), None);
        assert!(!status().killed_by_double_esc);
        assert!(!status().interrupted_by_user_input);
    }
}
