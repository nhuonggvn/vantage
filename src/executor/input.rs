// Module giả lập chuột & bàn phím mức Win32 SendInput siêu tốc, chính xác đa màn hình tọa độ âm
use crate::geometry::DisplayTopology;
use serde::{Deserialize, Serialize};
use std::thread;
use std::time::Duration;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY,
    KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_LEFTDOWN,
    MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE,
    MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK, MOUSEEVENTF_WHEEL,
    MOUSEINPUT, SendInput, VK_BACK, VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_F1,
    VK_F2, VK_F3, VK_F4, VK_F5, VK_F6, VK_F7, VK_F8, VK_F9, VK_F10, VK_F11, VK_F12, VK_HOME,
    VK_INSERT, VK_LEFT, VK_LWIN, VK_MENU, VK_NEXT, VK_PRIOR, VK_RETURN, VK_RIGHT, VK_SHIFT,
    VK_SPACE, VK_TAB, VK_UP, VkKeyScanW,
};

/// Mã định danh riêng để watchdog phân biệt input do Vantage phát ra với input thật của người dùng
pub const VANTAGE_INPUT_EXTRA_INFO: usize = 0x5641_4E54_4147_4501usize;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MouseButton {
    #[default]
    Left,
    Right,
    Middle,
}

fn send_inputs(inputs: &[INPUT]) -> Result<(), String> {
    if inputs.is_empty() {
        return Ok(());
    }
    let sent = unsafe {
        SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            std::mem::size_of::<INPUT>() as i32,
        )
    };
    if sent as usize != inputs.len() {
        return Err(format!(
            "SendInput chỉ gửi được {}/{} sự kiện (có thể cửa sổ đích đang chạy quyền Administrator/UAC)",
            sent,
            inputs.len()
        ));
    }
    Ok(())
}

fn mouse_input(dx: i32, dy: i32, mouse_data: u32, flags: u32) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouseData: mouse_data,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: VANTAGE_INPUT_EXTRA_INFO,
            },
        },
    }
}

fn key_input(vk: u16, scan: u16, flags: u32) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: VANTAGE_INPUT_EXTRA_INFO,
            },
        },
    }
}

/// Di chuyển con trỏ tới tọa độ pixel vật lý chuẩn đa màn hình
pub fn move_mouse_physical(topo: &DisplayTopology, px: i32, py: i32) -> Result<(), String> {
    let (ax, ay) = topo.physical_to_sendinput_abs(px, py);
    let ev = mouse_input(
        ax,
        ay,
        0,
        MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
    );
    send_inputs(&[ev])
}

/// Click chuột tại tọa độ pixel vật lý (hỗ trợ single, double, triple click)
pub fn click_physical(
    topo: &DisplayTopology,
    px: i32,
    py: i32,
    button: MouseButton,
    count: u8,
) -> Result<(), String> {
    let (ax, ay) = topo.physical_to_sendinput_abs(px, py);
    let (down_flag, up_flag) = match button {
        MouseButton::Left => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
        MouseButton::Right => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP),
        MouseButton::Middle => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP),
    };

    move_mouse_physical(topo, px, py)?;
    thread::sleep(Duration::from_millis(8));

    let clicks = count.clamp(1, 3);
    for i in 0..clicks {
        let down = mouse_input(
            ax,
            ay,
            0,
            down_flag | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
        );
        let up = mouse_input(
            ax,
            ay,
            0,
            up_flag | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
        );
        send_inputs(&[down])?;
        thread::sleep(Duration::from_millis(12));
        send_inputs(&[up])?;
        if i + 1 < clicks {
            thread::sleep(Duration::from_millis(35));
        }
    }
    Ok(())
}

/// Kéo thả mượt theo đường nội suy nhiều bước (đảm bảo bôi vùng Google Sheets/Canvas không bị rớt)
pub fn drag_physical(
    topo: &DisplayTopology,
    from_x: i32,
    from_y: i32,
    to_x: i32,
    to_y: i32,
    button: MouseButton,
    steps: u32,
) -> Result<(), String> {
    let (down_flag, up_flag) = match button {
        MouseButton::Left => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
        MouseButton::Right => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP),
        MouseButton::Middle => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP),
    };

    move_mouse_physical(topo, from_x, from_y)?;
    thread::sleep(Duration::from_millis(15));

    let (sx, sy) = topo.physical_to_sendinput_abs(from_x, from_y);
    send_inputs(&[mouse_input(
        sx,
        sy,
        0,
        down_flag | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
    )])?;
    thread::sleep(Duration::from_millis(25));

    let n = steps.clamp(6, 40);
    for step in 1..=n {
        let t = (step as f64) / (n as f64);
        let cx = from_x + ((to_x - from_x) as f64 * t).round() as i32;
        let cy = from_y + ((to_y - from_y) as f64 * t).round() as i32;
        move_mouse_physical(topo, cx, cy)?;
        thread::sleep(Duration::from_millis(6));
    }

    thread::sleep(Duration::from_millis(20));
    let (ex, ey) = topo.physical_to_sendinput_abs(to_x, to_y);
    send_inputs(&[mouse_input(
        ex,
        ey,
        0,
        up_flag | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
    )])
}

/// Cuộn chuột tại tọa độ chỉ định (delta dương = cuộn lên, delta âm = cuộn xuống)
pub fn scroll_physical(topo: &DisplayTopology, px: i32, py: i32, delta_notches: i32) -> Result<(), String> {
    move_mouse_physical(topo, px, py)?;
    thread::sleep(Duration::from_millis(10));
    let wheel_delta = (delta_notches.clamp(-30, 30) * 120) as u32;
    send_inputs(&[mouse_input(0, 0, wheel_delta, MOUSEEVENTF_WHEEL)])
}

/// Gõ chuỗi Unicode nguyên bản (hỗ trợ đầy đủ tiếng Việt có dấu và ký tự đặc biệt)
pub fn type_unicode_text(text: &str) -> Result<(), String> {
    if text.is_empty() {
        return Ok(());
    }
    let mut events = Vec::with_capacity(text.len() * 2);
    for unit in text.encode_utf16() {
        if unit == b'\n' as u16 {
            events.push(key_input(VK_RETURN, 0, 0));
            events.push(key_input(VK_RETURN, 0, KEYEVENTF_KEYUP));
        } else if unit == b'\t' as u16 {
            events.push(key_input(VK_TAB, 0, 0));
            events.push(key_input(VK_TAB, 0, KEYEVENTF_KEYUP));
        } else if unit != b'\r' as u16 {
            events.push(key_input(0, unit, KEYEVENTF_UNICODE));
            events.push(key_input(0, unit, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP));
        }
    }
    // Gửi từng lô 64 sự kiện để tránh tràn bộ đệm phím của ứng dụng đích
    for chunk in events.chunks(64) {
        send_inputs(chunk)?;
        thread::sleep(Duration::from_millis(4));
    }
    Ok(())
}

/// Ánh xạ tên phím người đọc sang Virtual-Key Windows + cờ extended
fn parse_key_name(name: &str) -> Result<(u16, bool), String> {
    let norm = name.trim().to_lowercase();
    let res = match norm.as_str() {
        "ctrl" | "control" => (VK_CONTROL, false),
        "alt" | "menu" => (VK_MENU, false),
        "shift" => (VK_SHIFT, false),
        "win" | "meta" | "super" | "cmd" => (VK_LWIN, true),
        "enter" | "return" => (VK_RETURN, false),
        "tab" => (VK_TAB, false),
        "esc" | "escape" => (VK_ESCAPE, false),
        "space" => (VK_SPACE, false),
        "backspace" | "back" => (VK_BACK, false),
        "delete" | "del" => (VK_DELETE, true),
        "insert" | "ins" => (VK_INSERT, true),
        "home" => (VK_HOME, true),
        "end" => (VK_END, true),
        "pageup" | "pgup" => (VK_PRIOR, true),
        "pagedown" | "pgdn" => (VK_NEXT, true),
        "up" => (VK_UP, true),
        "down" => (VK_DOWN, true),
        "left" => (VK_LEFT, true),
        "right" => (VK_RIGHT, true),
        "f1" => (VK_F1, false),
        "f2" => (VK_F2, false),
        "f3" => (VK_F3, false),
        "f4" => (VK_F4, false),
        "f5" => (VK_F5, false),
        "f6" => (VK_F6, false),
        "f7" => (VK_F7, false),
        "f8" => (VK_F8, false),
        "f9" => (VK_F9, false),
        "f10" => (VK_F10, false),
        "f11" => (VK_F11, false),
        "f12" => (VK_F12, false),
        other if other.chars().count() == 1 => {
            let ch = other.chars().next().unwrap();
            let vk_raw = unsafe { VkKeyScanW(ch as u16) };
            if vk_raw == -1 {
                return Err(format!("Không ánh xạ được phím '{}'", name));
            }
            ((vk_raw & 0xFF) as u16, false)
        }
        _ => return Err(format!("Tên phím không được hỗ trợ: '{}'", name)),
    };
    Ok(res)
}

/// Nhấn tổ hợp phím (ví dụ ["Ctrl", "v"] hoặc ["Alt", "F4"])
pub fn press_key_chord(chord: &[String]) -> Result<(), String> {
    if chord.is_empty() {
        return Err("Tổ hợp phím rỗng".to_string());
    }
    let mut parsed = Vec::with_capacity(chord.len());
    for k in chord {
        parsed.push(parse_key_name(k)?);
    }

    let mut down_events = Vec::with_capacity(parsed.len());
    for &(vk, ext) in &parsed {
        let flags = if ext { KEYEVENTF_EXTENDEDKEY } else { 0 };
        down_events.push(key_input(vk, 0, flags));
    }
    send_inputs(&down_events)?;
    thread::sleep(Duration::from_millis(18));

    let mut up_events = Vec::with_capacity(parsed.len());
    for &(vk, ext) in parsed.iter().rev() {
        let flags = KEYEVENTF_KEYUP | if ext { KEYEVENTF_EXTENDEDKEY } else { 0 };
        up_events.push(key_input(vk, 0, flags));
    }
    send_inputs(&up_events)
}
