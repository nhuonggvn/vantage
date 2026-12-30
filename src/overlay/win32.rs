// Lớp phủ Win32 Click-Through Overlay vẽ khung highlight mục tiêu bằng tiny-skia (ẩn khỏi ảnh chụp)
use crate::geometry::Rect;
use serde::{Deserialize, Serialize};
use std::ptr::{null, null_mut};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};
use tiny_skia::{Color, Paint, PathBuilder, Pixmap, Stroke, Transform};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM},
    Graphics::Gdi::{
        AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
        CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC,
        ReleaseDC, SelectObject,
    },
    System::LibraryLoader::GetModuleHandleW,
    UI::WindowsAndMessaging::{
        CS_HREDRAW, CS_VREDRAW, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
        MSG, PM_REMOVE, PeekMessageW, RegisterClassW, SW_HIDE, SW_SHOWNOACTIVATE,
        SetWindowDisplayAffinity, ShowWindow, TranslateMessage, ULW_ALPHA, UpdateLayeredWindow,
        WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
        WS_EX_TRANSPARENT, WS_POPUP,
    },
};

const WDA_EXCLUDEFROMCAPTURE_FLAG: u32 = 0x0000_0011;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum OverlayShape {
    Box {
        bounds: Rect,
        #[serde(default)]
        color: Option<String>,
    },
    Circle {
        x: i32,
        y: i32,
        radius: f32,
        #[serde(default)]
        color: Option<String>,
    },
    Crosshair {
        x: i32,
        y: i32,
        #[serde(default)]
        color: Option<String>,
    },
}

enum OverlayCmd {
    Draw {
        canvas: Rect,
        shapes: Vec<OverlayShape>,
        ttl_ms: u64,
    },
    Clear,
}

#[derive(Clone)]
pub struct OverlayHandle {
    tx: mpsc::Sender<OverlayCmd>,
}

impl OverlayHandle {
    pub fn spawn() -> Self {
        let (tx, rx) = mpsc::channel::<OverlayCmd>();
        let _ = thread::Builder::new()
            .name("vantage-overlay".to_string())
            .spawn(move || overlay_thread_loop(rx));
        Self { tx }
    }

    pub fn draw(&self, canvas: Rect, shapes: Vec<OverlayShape>, ttl_ms: u64) {
        let _ = self.tx.send(OverlayCmd::Draw {
            canvas,
            shapes,
            ttl_ms,
        });
    }

    pub fn flash_point(&self, canvas: Rect, px: i32, py: i32) {
        self.draw(
            canvas,
            vec![
                OverlayShape::Circle {
                    x: px,
                    y: py,
                    radius: 16.0,
                    color: Some("#00e5ff".to_string()),
                },
                OverlayShape::Crosshair {
                    x: px,
                    y: py,
                    color: Some("#00e5ff".to_string()),
                },
            ],
            450,
        );
    }

    pub fn flash_box(&self, canvas: Rect, bounds: Rect) {
        self.draw(
            canvas,
            vec![OverlayShape::Box {
                bounds,
                color: Some("#00e5ff".to_string()),
            }],
            600,
        );
    }

    pub fn clear(&self) {
        let _ = self.tx.send(OverlayCmd::Clear);
    }
}

fn parse_hex_color(hex: Option<&str>) -> Color {
    let raw = hex.unwrap_or("#00e5ff").trim().trim_start_matches('#');
    if raw.len() == 6 {
        if let (Ok(r), Ok(g), Ok(b)) = (
            u8::from_str_radix(&raw[0..2], 16),
            u8::from_str_radix(&raw[2..4], 16),
            u8::from_str_radix(&raw[4..6], 16),
        ) {
            return Color::from_rgba8(r, g, b, 235);
        }
    }
    Color::from_rgba8(0, 229, 255, 235)
}

unsafe extern "system" fn overlay_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

fn create_overlay_window() -> Option<HWND> {
    unsafe {
        let hinstance = GetModuleHandleW(null());
        let class_name: Vec<u16> = "VantageOverlayClass\0".encode_utf16().collect();
        let title: Vec<u16> = "Vantage.Overlay\0".encode_utf16().collect();

        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(overlay_wnd_proc),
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

        // Loại trừ cửa sổ overlay khỏi WGC/BitBlt để AI không bao giờ chụp dính khung vẽ của chính mình
        let _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE_FLAG);
        Some(hwnd)
    }
}

/// Tính khung bao tối thiểu của các hình cần vẽ để tránh cấp phát Pixmap cho toàn virtual desktop
fn compute_tight_canvas(full_canvas: Rect, shapes: &[OverlayShape]) -> Option<Rect> {
    if shapes.is_empty() {
        return None;
    }
    let mut min_x = i32::MAX;
    let mut min_y = i32::MAX;
    let mut max_x = i32::MIN;
    let mut max_y = i32::MIN;
    const PAD: i32 = 16;

    for shape in shapes {
        match shape {
            OverlayShape::Box { bounds, .. } => {
                min_x = min_x.min(bounds.x - PAD);
                min_y = min_y.min(bounds.y - PAD);
                max_x = max_x.max(bounds.x + bounds.width + PAD);
                max_y = max_y.max(bounds.y + bounds.height + PAD);
            }
            OverlayShape::Circle { x, y, radius, .. } => {
                let r = radius.clamp(4.0, 200.0).ceil() as i32 + PAD;
                min_x = min_x.min(*x - r);
                min_y = min_y.min(*y - r);
                max_x = max_x.max(*x + r);
                max_y = max_y.max(*y + r);
            }
            OverlayShape::Crosshair { x, y, .. } => {
                let r = 12 + PAD;
                min_x = min_x.min(*x - r);
                min_y = min_y.min(*y - r);
                max_x = max_x.max(*x + r);
                max_y = max_y.max(*y + r);
            }
        }
    }

    if min_x >= max_x || min_y >= max_y {
        return None;
    }
    full_canvas.clamp_subrect(Rect {
        x: min_x,
        y: min_y,
        width: max_x - min_x,
        height: max_y - min_y,
    })
}

fn render_and_present(hwnd: HWND, full_canvas: Rect, shapes: &[OverlayShape]) {
    let Some(canvas) = compute_tight_canvas(full_canvas, shapes) else {
        unsafe {
            ShowWindow(hwnd, SW_HIDE);
        }
        return;
    };
    if canvas.width <= 0 || canvas.height <= 0 {
        unsafe {
            ShowWindow(hwnd, SW_HIDE);
        }
        return;
    }

    let w = canvas.width as u32;
    let h = canvas.height as u32;
    let Some(mut pixmap) = Pixmap::new(w, h) else {
        return;
    };

    for shape in shapes {
        let mut paint = Paint::default();
        paint.anti_alias = true;
        let stroke = Stroke {
            width: 3.0,
            ..Stroke::default()
        };

        match shape {
            OverlayShape::Box { bounds, color } => {
                let c = parse_hex_color(color.as_deref());
                let x = (bounds.x - canvas.x) as f32;
                let y = (bounds.y - canvas.y) as f32;
                let bw = bounds.width.max(4) as f32;
                let bh = bounds.height.max(4) as f32;

                // Tô lớp nền mờ nhẹ để nổi bật mục tiêu
                let mut fill_paint = Paint::default();
                fill_paint.set_color(Color::from_rgba(c.red(), c.green(), c.blue(), 0.14).unwrap_or(c));
                if let Some(rect) = tiny_skia::Rect::from_xywh(x, y, bw, bh) {
                    pixmap.fill_rect(rect, &fill_paint, Transform::identity(), None);
                    let mut pb = PathBuilder::new();
                    pb.push_rect(rect);
                    if let Some(path) = pb.finish() {
                        paint.set_color(c);
                        pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
                    }
                }
            }
            OverlayShape::Circle { x, y, radius, color } => {
                let c = parse_hex_color(color.as_deref());
                paint.set_color(c);
                let cx = (*x - canvas.x) as f32;
                let cy = (*y - canvas.y) as f32;
                if let Some(path) = PathBuilder::from_circle(cx, cy, radius.clamp(4.0, 200.0)) {
                    pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
                }
            }
            OverlayShape::Crosshair { x, y, color } => {
                let c = parse_hex_color(color.as_deref());
                paint.set_color(c);
                let cx = (*x - canvas.x) as f32;
                let cy = (*y - canvas.y) as f32;
                let mut pb = PathBuilder::new();
                pb.move_to(cx - 10.0, cy);
                pb.line_to(cx + 10.0, cy);
                pb.move_to(cx, cy - 10.0);
                pb.line_to(cx, cy + 10.0);
                if let Some(path) = pb.finish() {
                    let thin = Stroke {
                        width: 2.0,
                        ..Stroke::default()
                    };
                    pixmap.stroke_path(&path, &paint, &thin, Transform::identity(), None);
                }
            }
        }
    }

    // Đẩy Pixmap premultiplied RGBA sang DIB BGRA để UpdateLayeredWindow hiển thị trong suốt mượt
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
        bmi.bmiHeader.biWidth = canvas.width;
        bmi.bmiHeader.biHeight = -canvas.height;
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB;

        let mut bits: *mut std::ffi::c_void = null_mut();
        let hbm = CreateDIBSection(hdc_mem, &bmi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if !hbm.is_null() && !bits.is_null() {
            let src = pixmap.data();
            let dst = std::slice::from_raw_parts_mut(bits as *mut u8, src.len());
            for (s, d) in src.chunks_exact(4).zip(dst.chunks_exact_mut(4)) {
                // RGBA premultiplied -> BGRA premultiplied
                d[0] = s[2];
                d[1] = s[1];
                d[2] = s[0];
                d[3] = s[3];
            }

            let old = SelectObject(hdc_mem, hbm);
            let dst_pt = POINT {
                x: canvas.x,
                y: canvas.y,
            };
            let src_pt = POINT { x: 0, y: 0 };
            let size = SIZE {
                cx: canvas.width,
                cy: canvas.height,
            };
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

fn overlay_thread_loop(rx: mpsc::Receiver<OverlayCmd>) {
    let Some(hwnd) = create_overlay_window() else {
        return;
    };

    let mut hide_at: Option<Instant> = None;

    loop {
        // Bơm thông điệp Win32 để cửa sổ không bị Windows đánh dấu treo
        unsafe {
            let mut msg: MSG = std::mem::zeroed();
            while PeekMessageW(&mut msg, hwnd, 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }

        if let Some(deadline) = hide_at {
            if Instant::now() >= deadline {
                unsafe {
                    ShowWindow(hwnd, SW_HIDE);
                }
                hide_at = None;
            }
        }

        match rx.recv_timeout(Duration::from_millis(40)) {
            Ok(OverlayCmd::Draw {
                canvas,
                shapes,
                ttl_ms,
            }) => {
                render_and_present(hwnd, canvas, &shapes);
                hide_at = if ttl_ms > 0 {
                    Some(Instant::now() + Duration::from_millis(ttl_ms))
                } else {
                    None
                };
            }
            Ok(OverlayCmd::Clear) => {
                unsafe {
                    ShowWindow(hwnd, SW_HIDE);
                }
                hide_at = None;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }

    unsafe {
        DestroyWindow(hwnd);
    }
}
