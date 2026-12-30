// Thanh trạng thái nổi (Floating Status Pill) opt-in (--status-pill / VANTAGE_STATUS_PILL=1)
// Dùng Win32 GetMessageW + PostMessageW + SetTimer/KillTimer: 0% CPU khi ẩn và không bao giờ deadlock SendMessage/UIA
use crate::geometry::Rect;
use crate::safety::watchdog;
use std::collections::VecDeque;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use tiny_skia::{Color, FillRule, Paint, PathBuilder, Pixmap, Stroke, Transform};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM},
    Graphics::Gdi::{
        AC_SRC_ALPHA, AC_SRC_OVER, ANTIALIASED_QUALITY, BI_RGB, BITMAPINFO, BITMAPINFOHEADER,
        BLENDFUNCTION, CreateCompatibleDC, CreateDIBSection, CreateFontW, DIB_RGB_COLORS, DeleteDC,
        DeleteObject, DrawTextW, DT_LEFT, DT_SINGLELINE, DT_VCENTER, FW_SEMIBOLD, GetDC, ReleaseDC,
        SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
    },
    System::LibraryLoader::GetModuleHandleW,
    UI::WindowsAndMessaging::{
        CS_HREDRAW, CS_VREDRAW, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
        GetMessageW, KillTimer, MSG, PostMessageW, RegisterClassW, SW_HIDE, SW_SHOWNOACTIVATE,
        SetTimer, SetWindowDisplayAffinity, ShowWindow, TranslateMessage, ULW_ALPHA,
        UpdateLayeredWindow, WM_APP, WM_TIMER, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
        WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
    },
};

const WDA_EXCLUDEFROMCAPTURE_FLAG: u32 = 0x0000_0011;
const WM_PILL_CMD: u32 = WM_APP + 1;
const PILL_TIMER_ID: usize = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PillMode {
    Acting,
    DryRun,
    Locked,
}

enum PillCmd {
    Show {
        monitor_bounds: Rect,
        scale: f64,
        mode: PillMode,
    },
    HideAfter {
        delay_ms: u64,
    },
    HideNow,
}

struct PillShared {
    hwnd: AtomicIsize,
    queue: Mutex<VecDeque<PillCmd>>,
}

#[derive(Clone)]
pub struct PillHandle {
    shared: Option<Arc<PillShared>>,
}

impl PillHandle {
    /// Chỉ khởi tạo luồng & cửa sổ pill khi người dùng chủ động bật (--status-pill hoặc VANTAGE_STATUS_PILL=1)
    pub fn new(enabled: bool) -> Self {
        if !enabled {
            return Self { shared: None };
        }
        let shared = Arc::new(PillShared {
            hwnd: AtomicIsize::new(0),
            queue: Mutex::new(VecDeque::new()),
        });
        let bg = Arc::clone(&shared);
        let _ = thread::Builder::new()
            .name("vantage-pill".to_string())
            .spawn(move || pill_thread_loop(bg));
        Self {
            shared: Some(shared),
        }
    }

    fn send(&self, cmd: PillCmd) {
        if let Some(ref sh) = self.shared {
            if let Ok(mut q) = sh.queue.lock() {
                q.push_back(cmd);
            }
            let raw = sh.hwnd.load(Ordering::Acquire);
            if raw != 0 {
                unsafe {
                    let _ = PostMessageW(raw as HWND, WM_PILL_CMD, 0, 0);
                }
            }
        }
    }

    pub fn show(&self, monitor_bounds: Rect, scale: f64, mode: PillMode) {
        self.send(PillCmd::Show {
            monitor_bounds,
            scale,
            mode,
        });
    }

    pub fn hide_after(&self, delay_ms: u64) {
        self.send(PillCmd::HideAfter { delay_ms });
    }

    pub fn hide_now(&self) {
        self.send(PillCmd::HideNow);
    }
}

unsafe extern "system" fn pill_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

fn create_pill_window() -> Option<HWND> {
    unsafe {
        let hinstance = GetModuleHandleW(null());
        let class_name: Vec<u16> = "VantageStatusPillClass\0".encode_utf16().collect();
        let title: Vec<u16> = "Vantage.Overlay.Pill\0".encode_utf16().collect();

        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(pill_wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinstance,
            hIcon: null_mut(),
            hCursor: null_mut(),
            hbrBackground: null_mut(),
            lpszMenuName: null(),
            lpszClassName: class_name.as_ptr(),
        };
        RegisterClassW(&wc);

        let ex_style = WS_EX_LAYERED
            | WS_EX_TRANSPARENT
            | WS_EX_TOPMOST
            | WS_EX_TOOLWINDOW
            | WS_EX_NOACTIVATE;

        let hwnd = CreateWindowExW(
            ex_style,
            class_name.as_ptr(),
            title.as_ptr(),
            WS_POPUP,
            0,
            0,
            1,
            1,
            null_mut(),
            null_mut(),
            hinstance,
            null(),
        );
        if hwnd.is_null() {
            return None;
        }
        let _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE_FLAG);
        Some(hwnd)
    }
}

fn rounded_rect_path(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<tiny_skia::Path> {
    let rad = r.min(w * 0.5).min(h * 0.5);
    let mut pb = PathBuilder::new();
    pb.move_to(x + rad, y);
    pb.line_to(x + w - rad, y);
    pb.quad_to(x + w, y, x + w, y + rad);
    pb.line_to(x + w, y + h - rad);
    pb.quad_to(x + w, y + h, x + w - rad, y + h);
    pb.line_to(x + rad, y + h);
    pb.quad_to(x, y + h, x, y + h - rad);
    pb.line_to(x, y + rad);
    pb.quad_to(x, y, x + rad, y);
    pb.close();
    pb.finish()
}

/// Vẽ chữ bằng GDI lên DIB phụ nền đen (alpha grayscale) rồi trộn premultiplied BGRA lên buffer pill
fn composite_gdi_text(
    hdc_screen: *mut std::ffi::c_void,
    dst_bgra: &mut [u8],
    width: i32,
    height: i32,
    text_x: i32,
    text: &str,
    font_px: i32,
) {
    unsafe {
        let hdc_txt = CreateCompatibleDC(hdc_screen);
        if hdc_txt.is_null() {
            return;
        }
        let mut bmi: BITMAPINFO = std::mem::zeroed();
        bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = width;
        bmi.bmiHeader.biHeight = -height;
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB;

        let mut bits: *mut std::ffi::c_void = null_mut();
        let hbm = CreateDIBSection(hdc_txt, &bmi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if !hbm.is_null() && !bits.is_null() {
            let total_bytes = (width as usize) * (height as usize) * 4;
            std::ptr::write_bytes(bits as *mut u8, 0, total_bytes);
            let old_bm = SelectObject(hdc_txt, hbm);

            let face: Vec<u16> = "Segoe UI\0".encode_utf16().collect();
            let hfont = CreateFontW(
                -font_px,
                0,
                0,
                0,
                FW_SEMIBOLD as i32,
                0,
                0,
                0,
                0,
                0,
                0,
                ANTIALIASED_QUALITY as u32,
                0,
                face.as_ptr(),
            );
            let old_font = if !hfont.is_null() {
                SelectObject(hdc_txt, hfont)
            } else {
                null_mut()
            };

            SetBkMode(hdc_txt, TRANSPARENT as i32);
            SetTextColor(hdc_txt, 0x00FF_FFFF);

            let wide: Vec<u16> = text.encode_utf16().collect();
            let mut rc = RECT {
                left: text_x,
                top: 0,
                right: width - 8,
                bottom: height,
            };
            DrawTextW(
                hdc_txt,
                wide.as_ptr(),
                wide.len() as i32,
                &mut rc,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE,
            );

            let mask = std::slice::from_raw_parts(bits as *const u8, total_bytes);
            for (m, d) in mask.chunks_exact(4).zip(dst_bgra.chunks_exact_mut(4)) {
                let cov = m[0].max(m[1]).max(m[2]) as u32;
                if cov > 0 {
                    let inv = 255 - cov;
                    let nr = (242 * cov + (d[2] as u32) * inv) / 255;
                    let ng = (248 * cov + (d[1] as u32) * inv) / 255;
                    let nb = (255 * cov + (d[0] as u32) * inv) / 255;
                    let na = (255 * cov + (d[3] as u32) * inv) / 255;
                    d[0] = nb.min(255) as u8;
                    d[1] = ng.min(255) as u8;
                    d[2] = nr.min(255) as u8;
                    d[3] = na.min(255) as u8;
                }
            }

            if !hfont.is_null() {
                SelectObject(hdc_txt, old_font);
                DeleteObject(hfont);
            }
            SelectObject(hdc_txt, old_bm);
            DeleteObject(hbm);
        }
        DeleteDC(hdc_txt);
    }
}

fn render_pill(hwnd: HWND, monitor_bounds: Rect, scale: f64, mode: PillMode) {
    let sc = scale.clamp(1.0, 2.5) as f32;
    let (label, accent) = match mode {
        PillMode::Acting => ("vantage · Acting...", Color::from_rgba8(0, 229, 255, 255)),
        PillMode::DryRun => ("vantage · Dry-Run", Color::from_rgba8(255, 179, 0, 255)),
        PillMode::Locked => (
            "vantage · Locked (Double-Esc)",
            Color::from_rgba8(255, 77, 79, 255),
        ),
    };

    let base_w = if mode == PillMode::Locked { 268.0 } else { 196.0 };
    let w = (base_w * sc).round() as i32;
    let h = (32.0 * sc).round() as i32;
    let x = monitor_bounds.x + (monitor_bounds.width - w) / 2;
    let y = monitor_bounds.y + (12.0 * sc).round() as i32;

    let Some(mut pixmap) = Pixmap::new(w as u32, h as u32) else {
        return;
    };

    if let Some(bg_path) =
        rounded_rect_path(1.5, 1.5, w as f32 - 3.0, h as f32 - 3.0, (h as f32) * 0.48)
    {
        let mut bg_paint = Paint::default();
        bg_paint.anti_alias = true;
        bg_paint.set_color(Color::from_rgba8(13, 20, 28, 228));
        pixmap.fill_path(&bg_path, &bg_paint, FillRule::Winding, Transform::identity(), None);

        let mut border_paint = Paint::default();
        border_paint.anti_alias = true;
        border_paint.set_color(accent);
        let stroke = Stroke {
            width: 1.8 * sc,
            ..Stroke::default()
        };
        pixmap.stroke_path(&bg_path, &border_paint, &stroke, Transform::identity(), None);
    }

    let dot_cx = 16.0 * sc;
    let dot_cy = (h as f32) * 0.5;
    if let Some(dot) = PathBuilder::from_circle(dot_cx, dot_cy, 4.5 * sc) {
        let mut dot_paint = Paint::default();
        dot_paint.anti_alias = true;
        dot_paint.set_color(accent);
        pixmap.fill_path(&dot, &dot_paint, FillRule::Winding, Transform::identity(), None);
    }

    unsafe {
        let hdc_screen = GetDC(null_mut());
        if hdc_screen.is_null() {
            return;
        }
        let hdc_mem = CreateCompatibleDC(hdc_screen);
        if hdc_mem.is_null() {
            ReleaseDC(null_mut(), hdc_screen);
            return;
        }

        let mut bmi: BITMAPINFO = std::mem::zeroed();
        bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = w;
        bmi.bmiHeader.biHeight = -h;
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB;

        let mut bits: *mut std::ffi::c_void = null_mut();
        let hbm = CreateDIBSection(hdc_mem, &bmi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if !hbm.is_null() && !bits.is_null() {
            let src = pixmap.data();
            let dst = std::slice::from_raw_parts_mut(bits as *mut u8, src.len());
            for (s, d) in src.chunks_exact(4).zip(dst.chunks_exact_mut(4)) {
                d[0] = s[2];
                d[1] = s[1];
                d[2] = s[0];
                d[3] = s[3];
            }

            let text_x = (28.0 * sc).round() as i32;
            let font_px = (14.0 * sc).round() as i32;
            composite_gdi_text(hdc_screen, dst, w, h, text_x, label, font_px);

            let old = SelectObject(hdc_mem, hbm);
            let dst_pt = POINT { x, y };
            let src_pt = POINT { x: 0, y: 0 };
            let size = SIZE { cx: w, cy: h };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };

            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            let _ = UpdateLayeredWindow(
                hwnd,
                hdc_screen,
                &dst_pt,
                &size,
                hdc_mem,
                &src_pt,
                0,
                &blend,
                ULW_ALPHA,
            );

            SelectObject(hdc_mem, old);
            DeleteObject(hbm);
        }

        DeleteDC(hdc_mem);
        ReleaseDC(null_mut(), hdc_screen);
    }
}

fn pill_thread_loop(shared: Arc<PillShared>) {
    let Some(hwnd) = create_pill_window() else {
        return;
    };
    shared.hwnd.store(hwnd as isize, Ordering::Release);
    // Đánh thức nếu đã có lệnh gửi trước khi hwnd tạo xong
    unsafe {
        let _ = PostMessageW(hwnd, WM_PILL_CMD, 0, 0);
    }

    let mut visible = false;
    let mut cur_bounds = Rect {
        x: 0,
        y: 0,
        width: 1920,
        height: 1080,
    };
    let mut cur_scale = 1.0f64;
    let mut cur_mode = PillMode::Acting;
    let mut hide_at: Option<Instant> = None;

    unsafe {
        let mut msg: MSG = std::mem::zeroed();
        // GetMessageW ngủ hoàn toàn trong kernel khi ẩn (0% CPU) nhưng vẫn xử lý 100% SendMessage/UIA tức thì
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            if msg.message == WM_PILL_CMD {
                let pending: Vec<PillCmd> = shared
                    .queue
                    .lock()
                    .map(|mut q| q.drain(..).collect())
                    .unwrap_or_default();
                for cmd in pending {
                    match cmd {
                        PillCmd::Show {
                            monitor_bounds,
                            scale,
                            mode,
                        } => {
                            cur_bounds = monitor_bounds;
                            cur_scale = scale;
                            cur_mode = mode;
                            hide_at = None;
                            if !visible {
                                visible = true;
                                SetTimer(hwnd, PILL_TIMER_ID, 100, None);
                            }
                            render_pill(hwnd, cur_bounds, cur_scale, cur_mode);
                        }
                        PillCmd::HideAfter { delay_ms } => {
                            if watchdog::check_session_killed().is_some() {
                                cur_mode = PillMode::Locked;
                                hide_at = None;
                                if !visible {
                                    visible = true;
                                    SetTimer(hwnd, PILL_TIMER_ID, 100, None);
                                }
                                render_pill(hwnd, cur_bounds, cur_scale, cur_mode);
                            } else if visible {
                                hide_at = Some(Instant::now() + Duration::from_millis(delay_ms));
                            }
                        }
                        PillCmd::HideNow => {
                            hide_at = None;
                            if visible {
                                visible = false;
                                KillTimer(hwnd, PILL_TIMER_ID);
                                ShowWindow(hwnd, SW_HIDE);
                            }
                        }
                    }
                }
            } else if msg.message == WM_TIMER && visible {
                let locked = watchdog::check_session_killed().is_some();
                if locked && cur_mode != PillMode::Locked {
                    cur_mode = PillMode::Locked;
                    hide_at = None;
                    render_pill(hwnd, cur_bounds, cur_scale, cur_mode);
                } else if !locked {
                    if let Some(deadline) = hide_at {
                        if Instant::now() >= deadline {
                            hide_at = None;
                            visible = false;
                            KillTimer(hwnd, PILL_TIMER_ID);
                            ShowWindow(hwnd, SW_HIDE);
                        }
                    }
                }
            } else {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }

        if visible {
            KillTimer(hwnd, PILL_TIMER_ID);
        }
        shared.hwnd.store(0, Ordering::Release);
        DestroyWindow(hwnd);
    }
}
