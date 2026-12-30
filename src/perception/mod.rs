// Lớp trí giác lai hợp nhất UIA Deep Tree + WinRT Native OCR (hỗ trợ tìm kiếm tiếng Việt bỏ dấu & dung sai OCR)
pub mod ocr;
pub mod uia;

use crate::capture::{CapturedFrame, capture_rect};
use crate::geometry::{DisplayTopology, Rect};
use crate::os::window::{self, WindowInfo};
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};
use uia::{UiNode, UiaWorker};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FindScope {
    #[default]
    Active,
    Window,
    AllVisible,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FoundMatch {
    pub source: String,
    pub node_id: Option<u32>,
    #[serde(rename = "ref", skip_serializing_if = "Option::is_none")]
    pub element_ref: Option<String>,
    pub role: String,
    pub text: String,
    pub bounds: Rect,
    pub center: [i32; 2],
    pub score: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hwnd: Option<isize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hwnd_hex: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub window_title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub monitor_index: Option<usize>,
    #[serde(skip_serializing)]
    pub interactive: bool,
}

pub struct FindScopedOutcome {
    pub matches: Vec<FoundMatch>,
    pub scanned_windows: usize,
    pub truncated: bool,
}

/// Bỏ dấu tiếng Việt và Latin mở rộng, đưa về chữ thường để khớp tốt kể cả khi WinRT OCR dùng gói en-US
pub fn fold_diacritics(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.to_lowercase().chars() {
        let mapped = match ch {
            'à' | 'á' | 'ả' | 'ã' | 'ạ' | 'ă' | 'ằ' | 'ắ' | 'ẳ' | 'ẵ' | 'ặ' | 'â' | 'ầ' | 'ấ'
            | 'ẩ' | 'ẫ' | 'ậ' | 'ä' | 'å' => 'a',
            'è' | 'é' | 'ẻ' | 'ẽ' | 'ẹ' | 'ê' | 'ề' | 'ế' | 'ể' | 'ễ' | 'ệ' | 'ë' => 'e',
            'ì' | 'í' | 'ỉ' | 'ĩ' | 'ị' | 'ï' => 'i',
            'ò' | 'ó' | 'ỏ' | 'õ' | 'ọ' | 'ô' | 'ồ' | 'ố' | 'ổ' | 'ỗ' | 'ộ' | 'ơ' | 'ờ' | 'ớ'
            | 'ở' | 'ỡ' | 'ợ' | 'ö' | 'ø' => 'o',
            'ù' | 'ú' | 'ủ' | 'ũ' | 'ụ' | 'ư' | 'ừ' | 'ứ' | 'ử' | 'ữ' | 'ự' | 'ü' => 'u',
            'ỳ' | 'ý' | 'ỷ' | 'ỹ' | 'ỵ' | 'ÿ' => 'y',
            'đ' | 'ð' => 'd',
            c if c.is_alphanumeric() || c == '/' || c == '-' || c == '.' || c == ':' => c,
            _ => ' ',
        };
        out.push(mapped);
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Khoảng cách chỉnh sửa Levenshtein cho từ ngắn (dùng để chịu nhiễu 1-2 ký tự từ OCR)
fn edit_distance(a: &str, b: &str) -> usize {
    let ac: Vec<char> = a.chars().collect();
    let bc: Vec<char> = b.chars().collect();
    if ac.is_empty() {
        return bc.len();
    }
    if bc.is_empty() {
        return ac.len();
    }
    let mut prev: Vec<usize> = (0..=bc.len()).collect();
    let mut curr = vec![0usize; bc.len() + 1];
    for (i, &ca) in ac.iter().enumerate() {
        curr[0] = i + 1;
        for (j, &cb) in bc.iter().enumerate() {
            let cost = usize::from(ca != cb);
            curr[j + 1] = (prev[j + 1] + 1).min(curr[j] + 1).min(prev[j] + cost);
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    prev[bc.len()]
}

/// Chấm điểm độ khớp giữa chuỗi ứng viên (UIA/OCR) và truy vấn người dùng
pub fn score_text_match(candidate: &str, query: &str) -> u32 {
    let q_raw = query.trim().to_lowercase();
    if q_raw.is_empty() {
        return 50;
    }
    let c_raw = candidate.trim().to_lowercase();
    if c_raw == q_raw {
        return 100;
    }
    if c_raw.contains(&q_raw) {
        return 92;
    }

    let q_fold = fold_diacritics(query);
    let c_fold = fold_diacritics(candidate);
    if q_fold.is_empty() || c_fold.is_empty() {
        return 0;
    }
    if c_fold == q_fold {
        return 90;
    }
    if c_fold.contains(&q_fold) {
        return 84;
    }

    // So khớp mờ theo từng từ (chịu nhiễu OCR tiếng Việt như "Cäu hint, pc 4/2026" vs "Cấu hình PC 4/2026")
    let q_tokens: Vec<&str> = q_fold.split_whitespace().collect();
    let c_tokens: Vec<&str> = c_fold.split_whitespace().collect();
    if q_tokens.is_empty() || c_tokens.is_empty() {
        return 0;
    }

    let mut matched = 0usize;
    for qt in &q_tokens {
        let max_dist = if qt.chars().count() >= 4 { 1 } else { 0 };
        let ok = c_tokens.iter().any(|ct| {
            *ct == *qt
                || (qt.len() >= 3 && ct.contains(qt))
                || (max_dist > 0 && edit_distance(ct, qt) <= max_dist)
        });
        if ok {
            matched += 1;
        }
    }

    let ratio = (matched as f64) / (q_tokens.len() as f64);
    if ratio >= 0.75 {
        (65.0 + ratio * 15.0).round() as u32
    } else {
        0
    }
}

fn collect_uia_matches(
    nodes: &[UiNode],
    win: Option<&WindowInfo>,
    topo: Option<&DisplayTopology>,
    q_trimmed: &str,
    role_lower: Option<&str>,
    out: &mut Vec<FoundMatch>,
) {
    let pid = win.map(|w| w.pid);
    let hwnd = win.map(|w| w.hwnd);
    let hwnd_hex = win.map(|w| w.hwnd_hex.clone());
    let window_title = win.map(|w| w.title.clone());

    for n in nodes {
        if let Some(rf) = role_lower {
            if n.role.to_lowercase() != rf {
                continue;
            }
        }
        let s_name = score_text_match(&n.name, q_trimmed);
        let s_aid = score_text_match(&n.automation_id, q_trimmed);
        let score = s_name.max(s_aid);
        if score > 0 {
            let (cx, cy) = n.bounds.center();
            let mon_idx = topo.and_then(|t| t.monitor_for_point(cx, cy).map(|m| m.index));
            out.push(FoundMatch {
                source: "uia".to_string(),
                node_id: Some(n.id),
                element_ref: if n.stable_ref.is_empty() {
                    None
                } else {
                    Some(n.stable_ref.clone())
                },
                role: n.role.clone(),
                text: if n.name.is_empty() {
                    n.automation_id.clone()
                } else {
                    n.name.clone()
                },
                bounds: n.bounds,
                center: [cx, cy],
                score,
                pid: pid.or(if n.pid != 0 { Some(n.pid) } else { None }),
                hwnd: hwnd.or(if n.hwnd != 0 { Some(n.hwnd) } else { None }),
                hwnd_hex: hwnd_hex.clone().or_else(|| {
                    if n.hwnd != 0 {
                        Some(format!("0x{:x}", n.hwnd as usize))
                    } else {
                        None
                    }
                }),
                window_title: window_title.clone(),
                monitor_index: mon_idx,
                interactive: n.interactive,
            });
        }
    }
}

/// Kiểm tra 2 vùng có trùng lặp (IoU >= 0.70) hoặc nằm lọt trong nhau (>= 0.80 diện tích nhỏ hơn)
pub fn rects_overlap_or_contain(a: Rect, b: Rect) -> (bool, bool) {
    let left = a.x.max(b.x);
    let top = a.y.max(b.y);
    let right = (a.x + a.width).min(b.x + b.width);
    let bottom = (a.y + a.height).min(b.y + b.height);
    if right <= left || bottom <= top {
        return (false, false);
    }
    let inter = (right - left) as f64 * (bottom - top) as f64;
    let area_a = (a.width.max(1) as f64) * (a.height.max(1) as f64);
    let area_b = (b.width.max(1) as f64) * (b.height.max(1) as f64);
    let union = (area_a + area_b - inter).max(1.0);
    let iou = inter / union;
    let containment = inter / area_a.min(area_b).max(1.0);
    (iou >= 0.70, containment >= 0.80)
}

/// Xác định 2 kết quả tìm kiếm (ví dụ UIA button và chữ OCR bên trong nút đó) có cùng 1 phần tử không
/// Tránh gộp oan 2 icon nhỏ cạnh nhau trên toolbar khi không chồng lấn và khác văn bản
pub fn is_same_visual_element(a: &FoundMatch, b: &FoundMatch) -> bool {
    if a.hwnd != b.hwnd {
        return false;
    }
    let has_overlap = a.bounds.x.max(b.bounds.x) < (a.bounds.x + a.bounds.width).min(b.bounds.x + b.bounds.width)
        && a.bounds.y.max(b.bounds.y) < (a.bounds.y + a.bounds.height).min(b.bounds.y + b.bounds.height);
    let text_sim = score_text_match(&a.text, &b.text).max(score_text_match(&b.text, &a.text));

    let close_center = (a.center[0] - b.center[0]).abs() <= 24
        && (a.center[1] - b.center[1]).abs() <= 20;
    if close_center && (has_overlap || text_sim >= 75) {
        return true;
    }
    let (high_iou, contained) = rects_overlap_or_contain(a.bounds, b.bounds);
    if high_iou {
        return true;
    }
    contained && text_sim >= 75
}

/// Khử trùng lặp giữa các kết quả UIA và OCR trỏ cùng 1 phần tử (ưu tiên UIA có điểm cao hơn)
pub fn dedupe_and_sort_matches(matches: &mut Vec<FoundMatch>, active_hwnd: Option<isize>) {
    matches.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| b.interactive.cmp(&a.interactive))
            .then_with(|| (a.source != "uia").cmp(&(b.source != "uia")))
            .then_with(|| (b.hwnd == active_hwnd).cmp(&(a.hwnd == active_hwnd)))
            .then_with(|| {
                let area_a = (a.bounds.width as i64) * (a.bounds.height as i64);
                let area_b = (b.bounds.width as i64) * (b.bounds.height as i64);
                area_a.cmp(&area_b)
            })
    });

    let mut deduped: Vec<FoundMatch> = Vec::with_capacity(matches.len());
    for m in matches.drain(..) {
        let duplicate = deduped.iter().any(|k| is_same_visual_element(k, &m));
        if !duplicate {
            deduped.push(m);
        }
    }
    deduped.truncate(20);
    *matches = deduped;
}

/// Tìm kiếm phần tử trên màn hình: ưu tiên UIA (nhanh & chuẩn ngữ nghĩa), bổ sung WinRT OCR cho canvas/web
pub fn find_hybrid(
    uia_worker: &UiaWorker,
    cached_nodes: &[UiNode],
    hwnd: Option<isize>,
    capture_bounds: Rect,
    query: &str,
    role_filter: Option<&str>,
    use_ocr: bool,
) -> Result<(Vec<FoundMatch>, Option<CapturedFrame>), String> {
    let q_trimmed = query.trim();
    let role_lower = role_filter.map(|r| r.trim().to_lowercase());
    let mut matches: Vec<FoundMatch> = Vec::new();
    let win_info = hwnd.and_then(|h| window::inspect_window(h as _));

    // 1. Tìm trong cây UIA hiện có hoặc quét nhanh nếu chưa có cache
    let owned_nodes;
    let nodes_slice: &[UiNode] = if !cached_nodes.is_empty() {
        cached_nodes
    } else if let Some(h) = hwnd {
        owned_nodes = uia_worker.snapshot(h, 250, 16, 900).map(|(n, _)| n).unwrap_or_default();
        &owned_nodes
    } else {
        &[]
    };

    collect_uia_matches(
        nodes_slice,
        win_info.as_ref(),
        None,
        q_trimmed,
        role_lower.as_deref(),
        &mut matches,
    );

    // 2. Nếu bật OCR và chưa có khớp tuyệt đối từ UIA, chạy WinRT OCR kèm so khớp tiếng Việt dung sai
    let mut captured_frame = None;
    let has_exact_uia = matches.iter().any(|m| m.score >= 95);
    if use_ocr && !q_trimmed.is_empty() && !has_exact_uia {
        if let Ok(frame) = capture_rect(capture_bounds) {
            if let Ok(lines) = ocr::recognize_frame(&frame) {
                let single_word = !q_trimmed.contains(' ');
                for line in lines {
                    let score = score_text_match(&line.text, q_trimmed);
                    if score > 0 {
                        let best_rect = if single_word {
                            line.words
                                .iter()
                                .max_by_key(|w| score_text_match(&w.text, q_trimmed))
                                .filter(|w| score_text_match(&w.text, q_trimmed) > 0)
                                .map(|w| w.bounds)
                                .unwrap_or(line.bounds)
                        } else {
                            line.bounds
                        };
                        let (cx, cy) = best_rect.center();
                        matches.push(FoundMatch {
                            source: "ocr".to_string(),
                            node_id: None,
                            element_ref: None,
                            role: "OcrText".to_string(),
                            text: line.text,
                            bounds: best_rect,
                            center: [cx, cy],
                            score,
                            pid: win_info.as_ref().map(|w| w.pid),
                            hwnd,
                            hwnd_hex: win_info.as_ref().map(|w| w.hwnd_hex.clone()),
                            window_title: win_info.as_ref().map(|w| w.title.clone()),
                            monitor_index: None,
                            interactive: false,
                        });
                    }
                }
            }
            captured_frame = Some(frame);
        }
    }

    dedupe_and_sort_matches(&mut matches, hwnd);
    Ok((matches, captured_frame))
}

/// Tìm kiếm xuyên cửa sổ (Active | Window | AllVisible) có tổng ngân sách thời gian 1500ms (bao cả OCR)
#[allow(clippy::too_many_arguments)]
pub fn find_scoped(
    uia_worker: &UiaWorker,
    topo: &DisplayTopology,
    cached_nodes: &[UiNode],
    cached_hwnd: Option<isize>,
    scope: FindScope,
    target_window: Option<&str>,
    monitor_index: Option<usize>,
    query: &str,
    role_filter: Option<&str>,
    use_ocr: bool,
    max_windows: usize,
) -> Result<FindScopedOutcome, String> {
    find_scoped_with_budget(
        uia_worker,
        topo,
        cached_nodes,
        cached_hwnd,
        scope,
        target_window,
        monitor_index,
        query,
        role_filter,
        use_ocr,
        max_windows,
        1500,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn find_scoped_with_budget(
    uia_worker: &UiaWorker,
    topo: &DisplayTopology,
    cached_nodes: &[UiNode],
    cached_hwnd: Option<isize>,
    scope: FindScope,
    target_window: Option<&str>,
    monitor_index: Option<usize>,
    query: &str,
    role_filter: Option<&str>,
    use_ocr: bool,
    max_windows: usize,
    budget_ms: u64,
) -> Result<FindScopedOutcome, String> {
    let q_trimmed = query.trim();
    let role_lower = role_filter.map(|r| r.trim().to_lowercase());
    let active_win = window::get_active_window();
    let active_hwnd = active_win.as_ref().map(|w| w.hwnd);

    let capture_bounds = topo
        .monitor_by_index(monitor_index)
        .map(|m| m.bounds)
        .unwrap_or(topo.virtual_bounds);

    match scope {
        FindScope::Active => {
            let nodes_slice = if cached_hwnd == active_hwnd {
                cached_nodes
            } else {
                &[]
            };
            let (mut matches, _) = find_hybrid(
                uia_worker,
                nodes_slice,
                active_hwnd,
                capture_bounds,
                q_trimmed,
                role_filter,
                use_ocr,
            )?;
            for m in &mut matches {
                if m.monitor_index.is_none() {
                    m.monitor_index = topo
                        .monitor_for_point(m.center[0], m.center[1])
                        .map(|mon| mon.index);
                }
            }
            Ok(FindScopedOutcome {
                matches,
                scanned_windows: usize::from(active_hwnd.is_some()),
                truncated: false,
            })
        }
        FindScope::Window => {
            let target = target_window
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "scope='window' yêu cầu truyền thêm target_window".to_string())?;
            let win = window::resolve_hwnd(target)
                .ok_or_else(|| format!("Không tìm thấy cửa sổ khớp '{}'", target))?;
            let nodes_slice = if cached_hwnd == Some(win.hwnd) {
                cached_nodes
            } else {
                &[]
            };
            let ocr_bounds = topo
                .virtual_bounds
                .clamp_subrect(win.bounds)
                .unwrap_or(capture_bounds);
            let (mut matches, _) = find_hybrid(
                uia_worker,
                nodes_slice,
                Some(win.hwnd),
                ocr_bounds,
                q_trimmed,
                role_filter,
                use_ocr && !win.is_minimized,
            )?;
            // Kiểm tra luôn chính tiêu đề cửa sổ đích nếu role cho phép
            if role_lower.is_none() || role_lower.as_deref() == Some("window") {
                let title_score = score_text_match(&win.title, q_trimmed)
                    .max(score_text_match(&win.process_name, q_trimmed));
                if title_score > 0 {
                    let (cx, cy) = win.bounds.center();
                    matches.push(FoundMatch {
                        source: "window".to_string(),
                        node_id: None,
                        element_ref: Some(uia::compute_stable_ref(
                            win.pid,
                            win.hwnd,
                            "Window",
                            &win.title,
                            &win.process_name,
                            0,
                        )),
                        role: "Window".to_string(),
                        text: win.title.clone(),
                        bounds: win.bounds,
                        center: [cx, cy],
                        score: title_score.min(94),
                        pid: Some(win.pid),
                        hwnd: Some(win.hwnd),
                        hwnd_hex: Some(win.hwnd_hex.clone()),
                        window_title: Some(win.title.clone()),
                        monitor_index: topo.monitor_for_point(cx, cy).map(|m| m.index),
                        interactive: true,
                    });
                }
            }
            for m in &mut matches {
                if m.monitor_index.is_none() {
                    m.monitor_index = topo
                        .monitor_for_point(m.center[0], m.center[1])
                        .map(|mon| mon.index);
                }
            }
            dedupe_and_sort_matches(&mut matches, active_hwnd);
            Ok(FindScopedOutcome {
                matches,
                scanned_windows: 1,
                truncated: false,
            })
        }
        FindScope::AllVisible => {
            let deadline = Instant::now() + Duration::from_millis(budget_ms.clamp(50, 5000));
            let self_pid = std::process::id();
            let mut wins: Vec<WindowInfo> = window::list_windows(None)
                .into_iter()
                .filter(|w| {
                    !w.is_minimized
                        && w.pid != self_pid
                        && w.bounds.width >= 30
                        && w.bounds.height >= 30
                })
                .collect();

            // Ưu tiên cửa sổ có tiêu đề/process khớp truy vấn và cửa sổ foreground lên trước
            wins.sort_by(|a, b| {
                let sa = score_text_match(&a.title, q_trimmed)
                    .max(score_text_match(&a.process_name, q_trimmed));
                let sb = score_text_match(&b.title, q_trimmed)
                    .max(score_text_match(&b.process_name, q_trimmed));
                sb.cmp(&sa).then_with(|| b.is_foreground.cmp(&a.is_foreground))
            });

            let limit = max_windows.clamp(1, 15);
            let total_candidates = wins.len();
            let mut matches: Vec<FoundMatch> = Vec::new();
            let mut scanned_windows = 0usize;
            let mut truncated = total_candidates > limit;
            let total_node_budget: usize = 420;
            let per_win_nodes = (total_node_budget / limit.max(1)).clamp(40, 150);

            for win in wins.into_iter().take(limit) {
                let now = Instant::now();
                if now >= deadline {
                    truncated = true;
                    break;
                }
                scanned_windows += 1;

                // 1. Khớp theo tiêu đề / tên tiến trình cửa sổ
                if role_lower.is_none() || role_lower.as_deref() == Some("window") {
                    let s_title = score_text_match(&win.title, q_trimmed);
                    let s_proc = score_text_match(&win.process_name, q_trimmed);
                    let w_score = s_title.max(s_proc);
                    if w_score > 0 {
                        let (cx, cy) = win.bounds.center();
                        matches.push(FoundMatch {
                            source: "window".to_string(),
                            node_id: None,
                            element_ref: Some(uia::compute_stable_ref(
                                win.pid,
                                win.hwnd,
                                "Window",
                                &win.title,
                                &win.process_name,
                                0,
                            )),
                            role: "Window".to_string(),
                            text: win.title.clone(),
                            bounds: win.bounds,
                            center: [cx, cy],
                            score: w_score.min(94),
                            pid: Some(win.pid),
                            hwnd: Some(win.hwnd),
                            hwnd_hex: Some(win.hwnd_hex.clone()),
                            window_title: Some(win.title.clone()),
                            monitor_index: topo.monitor_for_point(cx, cy).map(|m| m.index),
                            interactive: true,
                        });
                    }
                }

                // 2. Quét UIA từng cửa sổ visible bám chặt thời gian còn lại
                let remaining_ms = deadline.saturating_duration_since(Instant::now()).as_millis() as u64;
                if remaining_ms < 40 {
                    truncated = true;
                    break;
                }
                let owned;
                let slice: &[UiNode] = if cached_hwnd == Some(win.hwnd) && !cached_nodes.is_empty() {
                    cached_nodes
                } else {
                    owned = uia_worker
                        .snapshot(win.hwnd, per_win_nodes, 12, remaining_ms.min(260))
                        .map(|(n, _)| n)
                        .unwrap_or_default();
                    &owned
                };

                collect_uia_matches(
                    slice,
                    Some(&win),
                    Some(topo),
                    q_trimmed,
                    role_lower.as_deref(),
                    &mut matches,
                );

                // Dừng sớm khi đã gặp exact UIA match (score >= 95) để giữ tốc độ tối ưu
                if matches.iter().any(|m| m.source == "uia" && m.score >= 95) {
                    break;
                }
            }

            // 3. Nếu chưa có khớp mạnh và bật OCR, chỉ chạy OCR khi còn đủ ngân sách deadline (>= 220ms)
            let has_strong = matches.iter().any(|m| m.score >= 92);
            if use_ocr && !q_trimmed.is_empty() && !has_strong {
                let remaining_ms = deadline.saturating_duration_since(Instant::now()).as_millis() as u64;
                if remaining_ms < 220 {
                    truncated = true;
                } else if let Ok(frame) = capture_rect(capture_bounds) {
                    if let Ok(lines) = ocr::recognize_frame(&frame) {
                        let single_word = !q_trimmed.contains(' ');
                        for line in lines {
                            let score = score_text_match(&line.text, q_trimmed);
                            if score > 0 {
                                let best_rect = if single_word {
                                    line.words
                                        .iter()
                                        .max_by_key(|w| score_text_match(&w.text, q_trimmed))
                                        .filter(|w| score_text_match(&w.text, q_trimmed) > 0)
                                        .map(|w| w.bounds)
                                        .unwrap_or(line.bounds)
                                } else {
                                    line.bounds
                                };
                                let (cx, cy) = best_rect.center();
                                let win_at = window::window_at_point(cx, cy);
                                matches.push(FoundMatch {
                                    source: "ocr".to_string(),
                                    node_id: None,
                                    element_ref: None,
                                    role: "OcrText".to_string(),
                                    text: line.text,
                                    bounds: best_rect,
                                    center: [cx, cy],
                                    score,
                                    pid: win_at.as_ref().map(|w| w.pid),
                                    hwnd: win_at.as_ref().map(|w| w.hwnd),
                                    hwnd_hex: win_at.as_ref().map(|w| w.hwnd_hex.clone()),
                                    window_title: win_at.as_ref().map(|w| w.title.clone()),
                                    monitor_index: topo.monitor_for_point(cx, cy).map(|m| m.index),
                                    interactive: false,
                                });
                            }
                        }
                    }
                }
            }

            dedupe_and_sort_matches(&mut matches, active_hwnd);
            Ok(FindScopedOutcome {
                matches,
                scanned_windows,
                truncated,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ocr_vietnamese_diacritic_and_noise_tolerance() {
        // Trường hợp thực tế bắt được từ WinRT OCR en-US trên Google Trang tính tiếng Việt
        assert!(score_text_match("Cäu hint, pc 4/2026", "Cấu hình PC 4/2026") >= 75);
        assert!(score_text_match("Bång tinh khöng c6 tiéu dé", "Bảng tính không có tiêu đề") >= 75);
        assert_eq!(score_text_match("Hoàn toàn khác", "Cấu hình PC 4/2026"), 0);
    }
}
