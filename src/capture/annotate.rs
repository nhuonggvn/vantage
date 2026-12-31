// Bộ vẽ Set-of-Mark (#node_id), lưới tọa độ 0..1000 và dấu crosshair trực tiếp lên bộ đệm RGBA đã resize (0 crate mới)
use crate::geometry::Rect;
use crate::perception::uia::UiNode;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AnnotateMode {
    None,
    Auto,
    Marks,
    Grid,
    Both,
}

/// Bảng font bitmap 5x7 tối giản (chữ số 0-9 và '#') để vẽ nhãn #node_id và trục 0..1000 siêu nét (< 500 bytes)
fn glyph_5x7(ch: char) -> [u8; 7] {
    match ch {
        '0' => [0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110],
        '1' => [0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        '2' => [0b01110, 0b10001, 0b00001, 0b00110, 0b01000, 0b10000, 0b11111],
        '3' => [0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110],
        '4' => [0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010],
        '5' => [0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110],
        '6' => [0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110],
        '7' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000],
        '8' => [0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110],
        '9' => [0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100],
        '#' => [0b01010, 0b01010, 0b11111, 0b01010, 0b11111, 0b01010, 0b01010],
        _ => [0; 7],
    }
}

#[inline]
fn blend_px(rgba: &mut [u8], w: u32, h: u32, x: i32, y: i32, color: [u8; 4]) {
    if x < 0 || y < 0 || x >= w as i32 || y >= h as i32 {
        return;
    }
    let idx = ((y as u32 * w + x as u32) * 4) as usize;
    if idx + 3 >= rgba.len() {
        return;
    }
    let a = color[3] as u32;
    if a == 255 {
        rgba[idx] = color[0];
        rgba[idx + 1] = color[1];
        rgba[idx + 2] = color[2];
        rgba[idx + 3] = 255;
    } else if a > 0 {
        let inv = 255 - a;
        rgba[idx] = ((color[0] as u32 * a + rgba[idx] as u32 * inv) / 255) as u8;
        rgba[idx + 1] = ((color[1] as u32 * a + rgba[idx + 1] as u32 * inv) / 255) as u8;
        rgba[idx + 2] = ((color[2] as u32 * a + rgba[idx + 2] as u32 * inv) / 255) as u8;
        rgba[idx + 3] = 255;
    }
}

fn fill_rect(rgba: &mut [u8], w: u32, h: u32, x0: i32, y0: i32, rw: i32, rh: i32, color: [u8; 4]) {
    let sx = x0.max(0);
    let sy = y0.max(0);
    let ex = (x0 + rw).min(w as i32);
    let ey = (y0 + rh).min(h as i32);
    for y in sy..ey {
        for x in sx..ex {
            blend_px(rgba, w, h, x, y, color);
        }
    }
}

fn stroke_rect(rgba: &mut [u8], w: u32, h: u32, x0: i32, y0: i32, rw: i32, rh: i32, thick: i32, color: [u8; 4]) {
    if rw <= 1 || rh <= 1 {
        return;
    }
    fill_rect(rgba, w, h, x0, y0, rw, thick, color);
    fill_rect(rgba, w, h, x0, y0 + rh - thick, rw, thick, color);
    fill_rect(rgba, w, h, x0, y0, thick, rh, color);
    fill_rect(rgba, w, h, x0 + rw - thick, y0, thick, rh, color);
}

fn draw_text_badge(
    rgba: &mut [u8],
    w: u32,
    h: u32,
    x: i32,
    y: i32,
    text: &str,
    bg: [u8; 4],
    fg: [u8; 4],
    scale: i32,
) {
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() {
        return;
    }
    let sc = scale.clamp(1, 2);
    let pad = 2 * sc;
    let cw = 5 * sc;
    let gap = sc;
    let bw = (chars.len() as i32) * (cw + gap) - gap + pad * 2;
    let bh = 7 * sc + pad * 2;
    // Giữ badge nằm gọn bên trong khung ảnh delivered
    let bx = x.clamp(0, (w as i32 - bw).max(0));
    let by = y.clamp(0, (h as i32 - bh).max(0));
    fill_rect(rgba, w, h, bx, by, bw, bh, bg);

    for (ci, ch) in chars.iter().enumerate() {
        let rows = glyph_5x7(*ch);
        let gx = bx + pad + (ci as i32) * (cw + gap);
        let gy = by + pad;
        for (ry, row_bits) in rows.iter().enumerate() {
            for rx in 0..5 {
                if (row_bits >> (4 - rx)) & 1 == 1 {
                    fill_rect(
                        rgba,
                        w,
                        h,
                        gx + rx * sc,
                        gy + (ry as i32) * sc,
                        sc,
                        sc,
                        fg,
                    );
                }
            }
        }
    }
}

/// Chọn tối đa 40 phần tử hợp lệ trong khung chụp (bỏ password, node quá nhỏ, ưu tiên interactive)
pub fn select_markable_nodes<'a>(nodes: &'a [UiNode], capture_bounds: Rect) -> Vec<&'a UiNode> {
    let mut picked: Vec<&'a UiNode> = nodes
        .iter()
        .filter(|n| {
            if n.is_password || n.bounds.width < 8 || n.bounds.height < 8 {
                return false;
            }
            capture_bounds.clamp_subrect(n.bounds).is_some()
        })
        .collect();
    // Ưu tiên phần tử tương tác và kích thước vừa phải (tránh container khổng lồ che hết danh sách)
    picked.sort_by_key(|n| {
        let area = (n.bounds.width as i64).saturating_mul(n.bounds.height as i64);
        (!n.interactive, area)
    });
    picked.truncate(40);
    picked
}

/// Vẽ dấu '+' màu cyan có viền đen ngay tại tọa độ tương đối (rel_x, rel_y) trong ảnh ROI
pub fn draw_click_crosshair(rgba: &mut [u8], w: u32, h: u32, rel_x: i32, rel_y: i32) {
    let black = [10, 14, 22, 235];
    let cyan = [0, 235, 255, 255];
    let arm = 12;
    fill_rect(rgba, w, h, rel_x - arm - 1, rel_y - 2, (arm + 1) * 2 + 1, 5, black);
    fill_rect(rgba, w, h, rel_x - 2, rel_y - arm - 1, 5, (arm + 1) * 2 + 1, black);
    fill_rect(rgba, w, h, rel_x - arm, rel_y - 1, arm * 2 + 1, 3, cyan);
    fill_rect(rgba, w, h, rel_x - 1, rel_y - arm, 3, arm * 2 + 1, cyan);
    stroke_rect(rgba, w, h, rel_x - 5, rel_y - 5, 11, 11, 1, cyan);
}

/// Vẽ Set-of-Mark (#node_id), lưới tọa độ 0..1000 và vị trí con trỏ lên ảnh ĐÃ RESIZE
pub fn annotate_rgba(
    rgba: &mut [u8],
    w: u32,
    h: u32,
    capture_bounds: Rect,
    nodes: &[UiNode],
    cursor_pos: Option<(i32, i32)>,
    mode: AnnotateMode,
) -> usize {
    if mode == AnnotateMode::None || w < 16 || h < 16 || capture_bounds.width <= 0 || capture_bounds.height <= 0 {
        return 0;
    }

    let draw_marks = matches!(mode, AnnotateMode::Auto | AnnotateMode::Marks | AnnotateMode::Both);
    let draw_grid = matches!(mode, AnnotateMode::Auto | AnnotateMode::Grid | AnnotateMode::Both);
    let grid_step: i32 = match mode {
        AnnotateMode::Auto => 200,
        AnnotateMode::Grid | AnnotateMode::Both => 100,
        _ => 200,
    };

    let sx = (w as f64) / (capture_bounds.width as f64);
    let sy = (h as f64) / (capture_bounds.height as f64);
    let badge_scale = if w >= 900 { 2 } else { 1 };

    // 1. Vẽ lưới tọa độ chuẩn hóa 0..1000 (vẽ trước marks để nhãn #id luôn nổi rõ phía trên)
    if draw_grid {
        let line_color = [255, 210, 60, 105];
        let axis_bg = [15, 23, 42, 215];
        let axis_fg = [255, 224, 102, 255];
        let mut v = grid_step;
        while v < 1000 {
            let px = ((v as f64 / 1000.0) * (w as f64)).round() as i32;
            let py = ((v as f64 / 1000.0) * (h as f64)).round() as i32;
            fill_rect(rgba, w, h, px, 0, 1, h as i32, line_color);
            fill_rect(rgba, w, h, 0, py, w as i32, 1, line_color);
            let label = v.to_string();
            draw_text_badge(rgba, w, h, px + 2, 2, &label, axis_bg, axis_fg, 1);
            draw_text_badge(rgba, w, h, 2, py + 2, &label, axis_bg, axis_fg, 1);
            v += grid_step;
        }
    }

    // 2. Vẽ Set-of-Mark dùng đúng #node_id thật của UIA snapshot
    let mut marked = 0usize;
    if draw_marks {
        let palette: [[u8; 4]; 4] = [
            [0, 210, 255, 235],
            [255, 165, 0, 235],
            [74, 222, 128, 235],
            [244, 114, 182, 235],
        ];
        let selected = select_markable_nodes(nodes, capture_bounds);
        for (i, node) in selected.iter().enumerate() {
            let Some(clamped) = capture_bounds.clamp_subrect(node.bounds) else {
                continue;
            };
            let rx = ((clamped.x - capture_bounds.x) as f64 * sx).round() as i32;
            let ry = ((clamped.y - capture_bounds.y) as f64 * sy).round() as i32;
            let rw = ((clamped.width as f64) * sx).round().max(4.0) as i32;
            let rh = ((clamped.height as f64) * sy).round().max(4.0) as i32;
            let col = palette[i % palette.len()];
            stroke_rect(rgba, w, h, rx, ry, rw, rh, 2, col);
            let tag = format!("#{}", node.id);
            draw_text_badge(
                rgba,
                w,
                h,
                rx,
                (ry - (7 * badge_scale + 4)).max(0),
                &tag,
                [10, 14, 22, 230],
                col,
                badge_scale,
            );
            marked += 1;
        }
    }

    // 3. Đánh dấu vị trí con trỏ chuột hiện tại nếu nằm trong vùng chụp (giúp định hướng closed-loop)
    if let Some((cx, cy)) = cursor_pos {
        if capture_bounds.contains(cx, cy) {
            let rx = ((cx - capture_bounds.x) as f64 * sx).round() as i32;
            let ry = ((cy - capture_bounds.y) as f64 * sy).round() as i32;
            let red = [255, 64, 64, 240];
            let white = [255, 255, 255, 245];
            fill_rect(rgba, w, h, rx - 4, ry - 4, 9, 9, white);
            fill_rect(rgba, w, h, rx - 2, ry - 2, 5, 5, red);
        }
    }

    marked
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_node(id: u32, bounds: Rect, interactive: bool, is_password: bool) -> UiNode {
        UiNode {
            id,
            stable_ref: format!("ref_{:012x}", id),
            pid: 100,
            hwnd: 200,
            role: "Button".into(),
            name: format!("Btn{}", id),
            automation_id: String::new(),
            bounds,
            interactive,
            enabled: true,
            is_password,
        }
    }

    #[test]
    fn annotate_skips_passwords_uses_real_node_ids_and_handles_small_images() {
        let cap = Rect { x: 0, y: 0, width: 2560, height: 1440 };
        let pw_node = mk_node(7, Rect { x: 100, y: 100, width: 200, height: 32 }, true, true);
        let ok_node = mk_node(42, Rect { x: 400, y: 300, width: 120, height: 40 }, true, false);
        let tiny_node = mk_node(99, Rect { x: 10, y: 10, width: 4, height: 4 }, true, false);
        let nodes = vec![pw_node, ok_node, tiny_node];

        let sel = select_markable_nodes(&nodes, cap);
        assert_eq!(sel.len(), 1);
        assert_eq!(sel[0].id, 42);

        // Vẽ lên ảnh ĐÃ RESIZE 1920x1080 để đảm bảo sắc nét và không chạm vùng mật khẩu
        let mut rgba = vec![240u8; 1920 * 1080 * 4];
        let marked = annotate_rgba(&mut rgba, 1920, 1080, cap, &nodes, Some((1280, 720)), AnnotateMode::Auto);
        assert_eq!(marked, 1);

        // Vị trí nút #42 sau tỷ lệ 1920/2560 = 0.75 là x=300, y=225 -> viền phải khác nền 240
        let idx = ((225 * 1920 + 300) * 4) as usize;
        assert_ne!(rgba[idx], 240);

        // Ảnh cực nhỏ 16x16 không được panic
        let mut small = vec![128u8; 16 * 16 * 4];
        let _ = annotate_rgba(&mut small, 16, 16, Rect { x: 0, y: 0, width: 16, height: 16 }, &nodes, None, AnnotateMode::Both);
    }

    #[test]
    fn click_crosshair_draws_at_exact_off_center_coordinate() {
        let mut rgba = vec![200u8; 160 * 160 * 4];
        // Click gần góc trên-trái (18, 22) sau khi ROI bị clamp vào biên màn hình
        draw_click_crosshair(&mut rgba, 160, 160, 18, 22);
        let hit_idx = ((22 * 160 + 18) * 4) as usize;
        assert_eq!(&rgba[hit_idx..hit_idx + 3], &[0, 235, 255]);
        // Tâm (80, 80) vẫn phải giữ nguyên nền 200 (không bị vẽ nhầm vào tâm)
        let center_idx = ((80 * 160 + 80) * 4) as usize;
        assert_eq!(rgba[center_idx], 200);
    }
}
