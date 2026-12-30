// Lớp trí giác lai hợp nhất UIA Deep Tree + WinRT Native OCR (hỗ trợ tìm kiếm tiếng Việt bỏ dấu & dung sai OCR)
pub mod ocr;
pub mod uia;

use crate::capture::{CapturedFrame, capture_rect};
use crate::geometry::Rect;
use serde::{Deserialize, Serialize};
use uia::{UiNode, UiaWorker};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FoundMatch {
    pub source: String,
    pub node_id: Option<u32>,
    pub role: String,
    pub text: String,
    pub bounds: Rect,
    pub center: [i32; 2],
    pub score: u32,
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

    for n in nodes_slice {
        if let Some(ref rf) = role_lower {
            if n.role.to_lowercase() != *rf {
                continue;
            }
        }
        let s_name = score_text_match(&n.name, q_trimmed);
        let s_aid = score_text_match(&n.automation_id, q_trimmed);
        let score = s_name.max(s_aid);
        if score > 0 {
            let (cx, cy) = n.bounds.center();
            matches.push(FoundMatch {
                source: "uia".to_string(),
                node_id: Some(n.id),
                role: n.role.clone(),
                text: if n.name.is_empty() {
                    n.automation_id.clone()
                } else {
                    n.name.clone()
                },
                bounds: n.bounds,
                center: [cx, cy],
                score,
            });
        }
    }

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
                            role: "OcrText".to_string(),
                            text: line.text,
                            bounds: best_rect,
                            center: [cx, cy],
                            score,
                        });
                    }
                }
            }
            captured_frame = Some(frame);
        }
    }

    matches.sort_by(|a, b| b.score.cmp(&a.score));
    matches.truncate(20);
    Ok((matches, captured_frame))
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
