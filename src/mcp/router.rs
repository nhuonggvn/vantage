// Bộ định tuyến thực thi 11 MCP Tools và quản lý trạng thái phiên quan sát của Vantage
use crate::capture::annotate::{AnnotateMode, annotate_rgba, draw_click_crosshair};
use crate::capture::{CapturedFrame, capture_rect};
use crate::executor::batch::{
    BatchOptions, BatchStep, CoordSpace, FenceMode, FrameFence, ImageFrame, VerifyExpect,
    compute_clamped_click_roi, execute_batch,
};
use crate::executor::wait::{WaitCondition, WaitOptions, wait_for_condition_ext};
use crate::geometry::{Rect, enumerate_topology};
use crate::os::{clipboard, sys_ops, window};
use crate::overlay::{OverlayHandle, OverlayShape, PillHandle, PillMode};
use crate::perception::ocr::recognize_frame;
use crate::perception::uia::{UiNode, UiaWorker, compute_tree_diff};
use crate::perception::{FindScope, find_scoped};
use crate::safety::watchdog;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

struct SessionSnapshot {
    frame_id: u64,
    hwnd: Option<isize>,
    topology_hash: String,
    monitors_sent_hash: Option<String>,
    nodes: Vec<UiNode>,
    image_frame: Option<ImageFrame>,
}

pub struct AppState {
    uia: UiaWorker,
    overlay: OverlayHandle,
    pill: PillHandle,
    snapshot: Mutex<SessionSnapshot>,
}

impl AppState {
    pub fn new(status_pill: bool) -> Arc<Self> {
        watchdog::start_watchdog();
        let uia = UiaWorker::spawn();
        let overlay = OverlayHandle::spawn();
        let pill = PillHandle::new(status_pill);
        let topo = enumerate_topology();
        Arc::new(Self {
            uia,
            overlay,
            pill,
            snapshot: Mutex::new(SessionSnapshot {
                frame_id: 0,
                hwnd: None,
                topology_hash: topo.topology_hash,
                monitors_sent_hash: None,
                nodes: Vec::new(),
                image_frame: None,
            }),
        })
    }
}

fn text_result(payload: Value, is_error: bool) -> Value {
    let serialized = serde_json::to_string(&payload).unwrap_or_else(|_| "{}".to_string());
    json!({
        "content": [{ "type": "text", "text": serialized }],
        "isError": is_error
    })
}

fn text_and_image_result_with_err(payload: Value, base64_data: String, mime: &str, is_error: bool) -> Value {
    let serialized = serde_json::to_string(&payload).unwrap_or_else(|_| "{}".to_string());
    json!({
        "content": [
            { "type": "text", "text": serialized },
            { "type": "image", "data": base64_data, "mimeType": mime }
        ],
        "isError": is_error
    })
}

fn text_and_image_result(payload: Value, base64_data: String, mime: &str) -> Value {
    text_and_image_result_with_err(payload, base64_data, mime, false)
}

pub async fn dispatch_tool(state: Arc<AppState>, name: &str, args: Value) -> Value {
    match name {
        "sys_shell" => handle_sys_shell(args).await,
        other => {
            let tool_name = other.to_string();
            // Chạy tác vụ Win32/COM/GDI/OCR trên blocking pool để không bao giờ chặn Tokio runtime
            tokio::task::spawn_blocking(move || match tool_name.as_str() {
                "desktop_observe" => handle_observe(state, args),
                "desktop_find" => handle_find(state, args),
                "desktop_act_batch" => handle_act_batch(state, args),
                "window_manage" => handle_window_manage(state, args),
                "clipboard_io" => handle_clipboard(args),
                "desktop_wait_for" => handle_wait_for(state, args),
                "overlay_draw" => handle_overlay_draw(state, args),
                "safety_control" => handle_safety_control(state, args),
                "sys_process" => handle_sys_process(args),
                "sys_fs" => handle_sys_fs(args),
                unknown => text_result(json!({ "error": format!("Tool không tồn tại: {}", unknown) }), true),
            })
            .await
            .unwrap_or_else(|e| text_result(json!({ "error": format!("Lỗi nội bộ worker: {}", e) }), true))
        }
    }
}

fn handle_observe(state: Arc<AppState>, args: Value) -> Value {
    let topo = enumerate_topology();
    let monitor_index = args.get("monitor_index").and_then(|v| v.as_u64()).map(|v| v as usize);
    let image_mode = args.get("image_mode").and_then(|v| v.as_str()).unwrap_or("none");
    let uia_mode = args.get("uia_mode").and_then(|v| v.as_str()).unwrap_or("diff");
    let max_nodes = args.get("max_nodes").and_then(|v| v.as_u64()).unwrap_or(180) as usize;
    let max_edge = args.get("max_edge").and_then(|v| v.as_u64()).map(|v| v as u32).or(Some(1920));
    let quality = args.get("jpeg_quality").and_then(|v| v.as_u64()).unwrap_or(82) as u8;
    let include_ocr = args.get("include_ocr").and_then(|v| v.as_bool()).unwrap_or(false);
    let include_windows = args.get("include_windows").and_then(|v| v.as_bool()).unwrap_or(false);
    let target_window = args.get("target_window").and_then(|v| v.as_str());
    let annotate_mode: AnnotateMode = args
        .get("annotate")
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or(match image_mode {
            "window" | "full" => AnnotateMode::Auto,
            _ => AnnotateMode::None,
        });
    let compact = args.get("compact").and_then(|v| v.as_bool()).unwrap_or(true);
    let redact_passwords = args
        .get("redact_passwords")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);

    if let Some(idx) = monitor_index {
        if idx >= topo.monitors.len() {
            return text_result(
                json!({
                    "error": format!(
                        "monitor_index={} không tồn tại (hệ thống hiện có {} màn hình: 0..{})",
                        idx,
                        topo.monitors.len(),
                        topo.monitors.len().saturating_sub(1)
                    )
                }),
                true,
            );
        }
    }

    let active_win = window::get_active_window();
    let active_hwnd = active_win.as_ref().map(|w| w.hwnd);

    let mut win_capture_meta: Option<(isize, bool, bool)> = None;
    let target_bounds = match image_mode {
        "window" => {
            let resolved_win = match target_window.map(str::trim).filter(|s| !s.is_empty()) {
                Some(tw) => match window::resolve_hwnd(tw) {
                    Some(w) => w,
                    None => {
                        return text_result(
                            json!({ "error": format!("Không tìm thấy cửa sổ '{}' cho image_mode='window'", tw) }),
                            true,
                        );
                    }
                },
                None => match active_win.clone() {
                    Some(w) => w,
                    None => {
                        return text_result(
                            json!({ "error": "Không có cửa sổ foreground nào để chụp image_mode='window'" }),
                            true,
                        );
                    }
                },
            };
            if resolved_win.is_minimized
                || resolved_win.bounds.x <= -30_000
                || resolved_win.bounds.width < 10
                || resolved_win.bounds.height < 10
            {
                return text_result(
                    json!({
                        "error": format!(
                            "Cửa sổ '{}' ({}) đang bị thu nhỏ (minimized) hoặc không có vùng hiển thị hợp lệ",
                            resolved_win.title, resolved_win.hwnd_hex
                        )
                    }),
                    true,
                );
            }
            let Some(clamped) = topo.virtual_bounds.clamp_subrect(resolved_win.bounds) else {
                return text_result(
                    json!({ "error": "Khung cửa sổ nằm hoàn toàn ngoài vùng hiển thị vật lý" }),
                    true,
                );
            };
            let occ = window::is_window_occluded(&resolved_win);
            win_capture_meta = Some((resolved_win.hwnd, resolved_win.is_foreground, occ));
            clamped
        }
        "roi" => {
            if let Some(roi_val) = args.get("roi") {
                match serde_json::from_value::<Rect>(roi_val.clone()) {
                    Ok(r) => match topo.virtual_bounds.clamp_subrect(r) {
                        Some(clamped) => clamped,
                        None => {
                            return text_result(
                                json!({ "error": "ROI nằm hoàn toàn ngoài phạm vi màn hình vật lý" }),
                                true,
                            );
                        }
                    },
                    Err(e) => return text_result(json!({ "error": format!("ROI không hợp lệ: {}", e) }), true),
                }
            } else {
                topo.monitor_by_index(monitor_index)
                    .map(|m| m.bounds)
                    .unwrap_or(topo.virtual_bounds)
            }
        }
        _ => topo
            .monitor_by_index(monitor_index)
            .map(|m| m.bounds)
            .unwrap_or(topo.virtual_bounds),
    };

    let uia_target_hwnd = win_capture_meta.map(|(h, _, _)| h).or(active_hwnd);

    // Thu thập UIA Tree Diff trên luồng COM riêng
    let mut uia_report = Value::Null;
    let mut new_nodes: Option<Vec<UiNode>> = None;
    if uia_mode != "none" {
        if let Some(hwnd) = uia_target_hwnd {
            let t0 = Instant::now();
            match state.uia.snapshot(hwnd, max_nodes.clamp(10, 500), 16, 900) {
                Ok((nodes, truncated)) => {
                    let elapsed = t0.elapsed().as_millis() as u64;
                    let prev = state.snapshot.lock().unwrap_or_else(|e| e.into_inner());
                    let force_full = uia_mode == "full" || prev.hwnd != Some(hwnd);
                    let diff = compute_tree_diff(&prev.nodes, &nodes, force_full, truncated, elapsed);
                    if compact {
                        let lines: Vec<String> = diff
                            .added_or_changed
                            .iter()
                            .map(|n| n.to_compact_line())
                            .collect();
                        uia_report = json!({
                            "mode": diff.mode,
                            "total": diff.total_nodes,
                            "nodes": lines,
                            "removed": diff.removed_ids,
                            "truncated": diff.truncated,
                            "ms": diff.elapsed_ms,
                        });
                    } else {
                        uia_report = serde_json::to_value(&diff).unwrap_or(Value::Null);
                    }
                    new_nodes = Some(nodes);
                }
                Err(e) => {
                    uia_report = json!({ "error": e });
                }
            }
        }
    }

    // Cập nhật trạng thái FrameFence; chỉ dùng new_nodes của chính lần observe này cho SoM (tránh vẽ nhãn cửa sổ cũ)
    let mark_nodes: Vec<UiNode> = new_nodes.clone().unwrap_or_default();
    let (frame_id, should_include_monitors, password_rects) = {
        let mut snap = state.snapshot.lock().unwrap_or_else(|e| e.into_inner());
        snap.frame_id += 1;
        snap.hwnd = uia_target_hwnd;
        snap.topology_hash = topo.topology_hash.clone();
        if let Some(nodes) = new_nodes {
            snap.nodes = nodes;
        }
        // Vô hiệu hóa image_frame cũ ngay lập tức (chỉ cấp lại nếu lượt này thật sự trả ảnh)
        snap.image_frame = None;
        let need_monitors = !compact
            || snap.monitors_sent_hash.as_deref() != Some(topo.topology_hash.as_str());
        if need_monitors {
            snap.monitors_sent_hash = Some(topo.topology_hash.clone());
        }
        let pw_rects: Vec<Rect> = snap
            .nodes
            .iter()
            .filter(|n| n.is_password)
            .map(|n| n.bounds)
            .collect();
        (snap.frame_id, need_monitors, pw_rects)
    };

    // Chụp ảnh -> Redact mật khẩu -> OCR (ảnh sạch) -> Resize -> Annotate -> Encode
    let mut image_out: Option<(String, &str, u32, u32, u64, usize)> = None;
    let mut ocr_lines = Value::Null;
    let mut redacted_regions = 0usize;

    if image_mode != "none" || include_ocr {
        match capture_rect(target_bounds) {
            Ok(mut frame) => {
                if redact_passwords && !password_rects.is_empty() {
                    redacted_regions = frame.redact_rects(&password_rects);
                }
                // pixel_hash giữ nguyên trạng thái trước khi vẽ annotation
                let clean_hash = frame.pixel_hash;
                if include_ocr {
                    match recognize_frame(&frame) {
                        Ok(lines) => {
                            let compact_ocr: Vec<Value> = lines
                                .into_iter()
                                .take(80)
                                .map(|l| {
                                    if compact {
                                        json!(format!(
                                            "{}|{},{},{}x{}",
                                            l.text, l.bounds.x, l.bounds.y, l.bounds.width, l.bounds.height
                                        ))
                                    } else {
                                        json!({ "text": l.text, "bounds": l.bounds })
                                    }
                                })
                                .collect();
                            ocr_lines = Value::Array(compact_ocr);
                        }
                        Err(e) => ocr_lines = json!({ "error": e }),
                    }
                }
                if image_mode == "roi" {
                    let mut work = frame.rgba.clone();
                    let marks = annotate_rgba(
                        &mut work,
                        frame.width,
                        frame.height,
                        target_bounds,
                        &mark_nodes,
                        window::get_cursor_pos(),
                        annotate_mode,
                    );
                    match CapturedFrame::encode_rgba_png(&work, frame.width, frame.height) {
                        Ok(b64) => {
                            image_out = Some((b64, "image/png", frame.width, frame.height, clean_hash, marks));
                        }
                        Err(e) => return text_result(json!({ "error": e.to_string() }), true),
                    }
                } else if image_mode == "full" || image_mode == "window" {
                    match frame.resize_to_rgba(max_edge) {
                        Ok((mut work, ow, oh)) => {
                            let marks = annotate_rgba(
                                &mut work,
                                ow,
                                oh,
                                target_bounds,
                                &mark_nodes,
                                window::get_cursor_pos(),
                                annotate_mode,
                            );
                            match CapturedFrame::encode_rgba_jpeg(&work, ow, oh, quality) {
                                Ok(b64) => {
                                    image_out = Some((b64, "image/jpeg", ow, oh, clean_hash, marks));
                                }
                                Err(e) => return text_result(json!({ "error": e.to_string() }), true),
                            }
                        }
                        Err(e) => return text_result(json!({ "error": e.to_string() }), true),
                    }
                }
            }
            Err(e) => return text_result(json!({ "error": e.to_string() }), true),
        }
    }

    // Đăng ký ImageFrame gắn chặt frame_id nếu lượt observe này trả ảnh
    if let Some((_, _, ow, oh, _, _)) = image_out.as_ref() {
        let mut snap = state.snapshot.lock().unwrap_or_else(|e| e.into_inner());
        snap.image_frame = Some(ImageFrame {
            frame_id,
            capture: target_bounds,
            delivered: (*ow, *oh),
            hwnd: win_capture_meta.map(|(h, _, _)| h).or(active_hwnd),
            mode: image_mode.to_string(),
        });
    }

    let mut payload = if compact {
        let win_short = active_win.as_ref().map(|w| {
            json!({
                "hwnd": w.hwnd_hex,
                "app": w.process_name,
                "title": w.title,
            })
        });
        let mut obj = json!({
            "frame_id": frame_id,
            "topo": topo.topology_hash,
            "win": win_short,
        });
        if should_include_monitors {
            obj["monitors"] = serde_json::to_value(&topo.monitors).unwrap_or(Value::Null);
        }
        if !uia_report.is_null() {
            obj["uia"] = uia_report;
        }
        if redacted_regions > 0 {
            obj["redacted_passwords"] = json!(redacted_regions);
        }
        let wd = watchdog::status();
        if wd.killed_by_double_esc || wd.interrupted_by_user_input {
            obj["watchdog"] = serde_json::to_value(&wd).unwrap_or(Value::Null);
        }
        obj
    } else {
        json!({
            "frame_id": frame_id,
            "topology_hash": topo.topology_hash,
            "monitors": topo.monitors,
            "active_window": active_win,
            "capture_bounds": target_bounds,
            "uia": uia_report,
            "redacted_passwords": redacted_regions,
            "watchdog": watchdog::status(),
        })
    };

    if include_windows {
        let wins: Vec<String> = window::list_windows(None)
            .into_iter()
            .take(8)
            .map(|w| format!("{}|{}|{}", w.hwnd_hex, w.process_name, w.title))
            .collect();
        payload["windows"] = json!(wins);
    }

    if !ocr_lines.is_null() {
        payload["ocr"] = ocr_lines;
    }

    if let Some((b64, mime, ow, oh, hash, marks)) = image_out {
        let mut di = json!({
            "width": ow,
            "height": oh,
            "bounds": target_bounds,
            "mode": image_mode,
            "annotate": annotate_mode,
            "pixel_hash": format!("{:016x}", hash),
        });
        if marks > 0 {
            di["annotated_marks"] = json!(marks);
        }
        if let Some((_, fg, occ)) = win_capture_meta {
            di["foreground"] = json!(fg);
            di["occluded"] = json!(occ);
        }
        payload["delivered_image"] = di;
        text_and_image_result(payload, b64, mime)
    } else {
        text_result(payload, false)
    }
}

fn handle_find(state: Arc<AppState>, args: Value) -> Value {
    let query = args.get("query").and_then(|v| v.as_str()).unwrap_or("");
    let role = args.get("role").and_then(|v| v.as_str());
    let scope: FindScope = args
        .get("scope")
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or(FindScope::Active);
    let target_window = args.get("target_window").and_then(|v| v.as_str());
    let max_windows = args.get("max_windows").and_then(|v| v.as_u64()).unwrap_or(8) as usize;
    let use_ocr = args.get("use_ocr").and_then(|v| v.as_bool()).unwrap_or(true);
    let monitor_index = args.get("monitor_index").and_then(|v| v.as_u64()).map(|v| v as usize);
    let highlight = args.get("highlight").and_then(|v| v.as_bool()).unwrap_or(true);

    let topo = enumerate_topology();
    let (cached_nodes, cached_hwnd) = {
        let snap = state.snapshot.lock().unwrap_or_else(|e| e.into_inner());
        (snap.nodes.clone(), snap.hwnd)
    };

    match find_scoped(
        &state.uia,
        &topo,
        &cached_nodes,
        cached_hwnd,
        scope,
        target_window,
        monitor_index,
        query,
        role,
        use_ocr,
        max_windows,
    ) {
        Ok(out) => {
            if highlight {
                if let Some(first) = out.matches.first() {
                    state.overlay.flash_box(topo.virtual_bounds, first.bounds);
                }
            }
            let mut payload = json!({
                "query": query,
                "scope": scope,
                "scanned_windows": out.scanned_windows,
                "truncated": out.truncated,
                "count": out.matches.len(),
                "matches": out.matches
            });
            if out.matches.is_empty() && scope == FindScope::Active {
                payload["hint"] = json!(
                    "Không thấy trong cửa sổ foreground. Thử lại với scope='all_visible' hoặc target_window để tìm xuyên cửa sổ."
                );
            }
            text_result(payload, false)
        }
        Err(e) => text_result(json!({ "error": e }), true),
    }
}

fn handle_act_batch(state: Arc<AppState>, args: Value) -> Value {
    let steps_val = match args.get("steps") {
        Some(v) => v.clone(),
        None => return text_result(json!({ "error": "Thiếu tham số steps" }), true),
    };
    let steps: Vec<BatchStep> = match serde_json::from_value(steps_val) {
        Ok(s) => s,
        Err(e) => return text_result(json!({ "error": format!("Sai định dạng steps: {}", e) }), true),
    };

    let fence_mode: FenceMode = args
        .get("fence_mode")
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or(FenceMode::Relaxed);
    let coord_space: CoordSpace = args
        .get("coord_space")
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or(CoordSpace::Physical);
    let highlight = args.get("highlight").and_then(|v| v.as_bool()).unwrap_or(true);
    let dry_run = args.get("dry_run").and_then(|v| v.as_bool()).unwrap_or(false);
    let background = args.get("background").and_then(|v| v.as_bool()).unwrap_or(false);
    let abort_on_mouse_move = args
        .get("abort_on_mouse_move")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let verify = args.get("verify").and_then(|v| v.as_bool()).unwrap_or(false);
    let require_verify = args
        .get("require_verify")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let auto_settle = args
        .get("auto_settle")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let trace = args.get("trace").and_then(|v| v.as_bool()).unwrap_or(false);
    let expect: Option<VerifyExpect> = args
        .get("expect")
        .and_then(|v| serde_json::from_value(v.clone()).ok());
    let return_image = args.get("return_image").and_then(|v| v.as_bool()).unwrap_or(false);
    let return_click_roi = args
        .get("return_click_roi")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let monitor_index = args.get("monitor_index").and_then(|v| v.as_u64()).map(|v| v as usize);
    let confirm_token = args.get("confirm_token").and_then(|v| v.as_str());
    let req_frame_id = args.get("frame_id").and_then(|v| v.as_u64());

    let topo = enumerate_topology();
    let (cached_nodes, fence, current_frame_id, active_image_frame, password_rects) = {
        let snap = state.snapshot.lock().unwrap_or_else(|e| e.into_inner());
        let f = req_frame_id.map(|fid| FrameFence {
            frame_id: fid,
            expected_hwnd: snap.hwnd,
            expected_topology_hash: Some(snap.topology_hash.clone()),
        });
        let pw: Vec<Rect> = snap
            .nodes
            .iter()
            .filter(|n| n.is_password)
            .map(|n| n.bounds)
            .collect();
        (
            snap.nodes.clone(),
            f,
            snap.frame_id,
            snap.image_frame.clone(),
            pw,
        )
    };

    // Khi dùng tọa độ theo ảnh (norm1000 / image_px), bắt buộc frame_id phải khớp chính xác ImageFrame gần nhất
    if coord_space != CoordSpace::Physical {
        let valid_img_frame = match (req_frame_id, active_image_frame.as_ref()) {
            (Some(fid), Some(img)) if fid == img.frame_id => {
                // Nếu là frame chụp riêng cửa sổ (mode='window'), xác nhận cửa sổ chưa bị đóng/thu nhỏ/dịch chuyển
                if img.mode == "window" {
                    if let Some(ih) = img.hwnd {
                        match window::inspect_window(ih as _) {
                            Some(cur) if !cur.is_minimized => {
                                let clamped = topo.virtual_bounds.clamp_subrect(cur.bounds);
                                clamped
                                    .map(|cb| {
                                        (cb.x - img.capture.x).abs() <= 4
                                            && (cb.y - img.capture.y).abs() <= 4
                                            && (cb.width - img.capture.width).abs() <= 4
                                            && (cb.height - img.capture.height).abs() <= 4
                                    })
                                    .unwrap_or(false)
                            }
                            _ => false,
                        }
                    } else {
                        true
                    }
                } else {
                    true
                }
            }
            _ => false,
        };
        if !valid_img_frame {
            return text_result(
                json!({
                    "status": "stale_frame",
                    "completed_steps": 0,
                    "total_steps": steps.len(),
                    "elapsed_ms": 0,
                    "error": format!(
                        "stale_frame: coord_space={:?} yêu cầu frame_id khớp frame ảnh gần nhất và cửa sổ không đổi vị trí (nhận {:?}, hiện có {:?}). Hãy gọi desktop_observe(image_mode='window'|'full'|'roi') lại.",
                        coord_space,
                        req_frame_id,
                        active_image_frame.as_ref().map(|i| i.frame_id)
                    ),
                    "next_actions": ["desktop_observe(image_mode='window')"]
                }),
                true,
            );
        }
    }

    // Chặn frame_id đã lạc hậu khi dùng strict mode hoặc bấm theo node_id để tránh bấm nhầm phần tử cũ
    let uses_node_op = steps
        .iter()
        .any(|s| matches!(s, BatchStep::ClickNode { .. } | BatchStep::SetNodeValue { .. }));
    if let Some(fid) = req_frame_id {
        if (fence_mode == FenceMode::Strict || uses_node_op) && fid != current_frame_id {
            return text_result(
                json!({
                    "status": "stale_fence",
                    "completed_steps": 0,
                    "total_steps": steps.len(),
                    "elapsed_ms": 0,
                    "error": format!(
                        "DisplayFrameFence: frame_id={} đã cũ (hiện tại là {}). Hãy gọi desktop_observe lại.",
                        fid, current_frame_id
                    )
                }),
                true,
            );
        }
    }

    let opts = BatchOptions {
        fence_mode,
        coord_space,
        image_frame: active_image_frame,
        highlight,
        dry_run,
        background,
        abort_on_mouse_move,
        verify,
        require_verify,
        auto_settle,
        trace,
        expect,
        confirm_token,
    };

    // Hiển thị Floating Status Pill trên màn hình đang thao tác nếu người dùng bật opt-in (--status-pill)
    if let Some(mon) = topo.monitor_by_index(monitor_index) {
        let mode = if watchdog::check_session_killed().is_some() {
            PillMode::Locked
        } else if dry_run {
            PillMode::DryRun
        } else {
            PillMode::Acting
        };
        state.pill.show(mon.bounds, mon.scale_factor, mode);
    }

    let report = execute_batch(
        &steps,
        &topo,
        &cached_nodes,
        &state.uia,
        &state.overlay,
        fence.as_ref(),
        &opts,
    );

    if report.status == "interrupted" || report.status == "blocked_by_kill_switch" {
        if let Some(mon) = topo.monitor_by_index(monitor_index) {
            state.pill.show(mon.bounds, mon.scale_factor, PillMode::Locked);
        }
    } else {
        state.pill.hide_after(280);
    }

    let is_err = !matches!(report.status.as_str(), "completed" | "dry_run_preview");
    let mut payload = serde_json::to_value(&report).unwrap_or_else(|_| json!({}));

    // Closed-loop siêu nhẹ: trả mảnh ROI 160x160 có dấu '+' tại điểm click cuối (không ghi đè snap.image_frame)
    if return_click_roi
        && !dry_run
        && matches!(report.status.as_str(), "completed" | "verify_failed")
    {
        if let Some((cx, cy)) = report.last_click_point {
            thread::sleep(Duration::from_millis(80));
            if let Some((roi_rect, rel_x, rel_y)) =
                compute_clamped_click_roi(topo.virtual_bounds, cx, cy, 160)
            {
                if let Ok(mut roi_frame) = capture_rect(roi_rect) {
                    if !password_rects.is_empty() {
                        let _ = roi_frame.redact_rects(&password_rects);
                    }
                    draw_click_crosshair(
                        &mut roi_frame.rgba,
                        roi_frame.width,
                        roi_frame.height,
                        rel_x,
                        rel_y,
                    );
                    if let Ok(b64) =
                        CapturedFrame::encode_rgba_png(&roi_frame.rgba, roi_frame.width, roi_frame.height)
                    {
                        payload["click_roi"] = json!({
                            "roi": roi_rect,
                            "click_point": [cx, cy],
                            "observe_frame_id": current_frame_id,
                            "coordinate_frame": false,
                        });
                        return text_and_image_result_with_err(payload, b64, "image/png", is_err);
                    }
                }
            }
        }
    }

    if return_image && !is_err && !dry_run {
        let bounds = topo
            .monitor_by_index(monitor_index)
            .map(|m| m.bounds)
            .unwrap_or(topo.virtual_bounds);
        if let Ok(frame) = capture_rect(bounds) {
            if let Ok((b64, _, _)) = frame.to_jpeg_base64(Some(1920), 82) {
                return text_and_image_result(payload, b64, "image/jpeg");
            }
        }
    }

    text_result(payload, is_err)
}

fn invalidate_image_frame(state: &Arc<AppState>) {
    let mut snap = state.snapshot.lock().unwrap_or_else(|e| e.into_inner());
    snap.image_frame = None;
}

fn handle_window_manage(state: Arc<AppState>, args: Value) -> Value {
    let action = args.get("action").and_then(|v| v.as_str()).unwrap_or("");
    let target = args.get("target").and_then(|v| v.as_str());

    match action {
        "list" => text_result(json!({ "windows": window::list_windows(target) }), false),
        "active" => text_result(json!({ "active_window": window::get_active_window() }), false),
        "launch" => {
            let Some(t) = target else {
                return text_result(json!({ "error": "Thiếu target cho launch" }), true);
            };
            let arg_list: Option<Vec<String>> = args
                .get("args")
                .and_then(|v| serde_json::from_value(v.clone()).ok());
            match window::launch_app_or_url(t, arg_list.as_deref()) {
                Ok(res) => {
                    invalidate_image_frame(&state);
                    text_result(serde_json::to_value(&res).unwrap_or_else(|_| json!({})), false)
                }
                Err(e) => text_result(json!({ "error": e }), true),
            }
        }
        "focus" | "close" | "minimize" | "maximize" | "resize_move" => {
            let Some(t) = target else {
                return text_result(json!({ "error": format!("Thiếu target cho {}", action) }), true);
            };
            let Some(win) = window::resolve_hwnd(t) else {
                return text_result(json!({ "error": format!("Không tìm thấy cửa sổ '{}'", t) }), true);
            };
            match action {
                "focus" => match window::focus_window(win.hwnd) {
                    Ok(w) => {
                        invalidate_image_frame(&state);
                        text_result(json!({ "focused": w }), false)
                    }
                    Err(e) => text_result(json!({ "error": e }), true),
                },
                "close" => match window::close_window_verified(win.hwnd) {
                    Ok(res) => {
                        invalidate_image_frame(&state);
                        text_result(serde_json::to_value(&res).unwrap_or_else(|_| json!({})), false)
                    }
                    Err(e) => text_result(json!({ "error": e }), true),
                },
                "minimize" => match window::minimize_window(win.hwnd) {
                    Ok(_) => {
                        invalidate_image_frame(&state);
                        text_result(json!({ "minimized": win.title }), false)
                    }
                    Err(e) => text_result(json!({ "error": e }), true),
                },
                "maximize" => match window::maximize_window(win.hwnd) {
                    Ok(_) => {
                        invalidate_image_frame(&state);
                        text_result(json!({ "maximized": win.title }), false)
                    }
                    Err(e) => text_result(json!({ "error": e }), true),
                },
                "resize_move" => {
                    let x = args.get("x").and_then(|v| v.as_i64()).unwrap_or(win.bounds.x as i64) as i32;
                    let y = args.get("y").and_then(|v| v.as_i64()).unwrap_or(win.bounds.y as i64) as i32;
                    let w = args.get("width").and_then(|v| v.as_i64()).unwrap_or(win.bounds.width as i64) as i32;
                    let h = args.get("height").and_then(|v| v.as_i64()).unwrap_or(win.bounds.height as i64) as i32;
                    match window::resize_move_window(win.hwnd, x, y, w, h) {
                        Ok(updated) => {
                            invalidate_image_frame(&state);
                            text_result(json!({ "window": updated }), false)
                        }
                        Err(e) => text_result(json!({ "error": e }), true),
                    }
                }
                _ => unreachable!(),
            }
        }
        other => text_result(json!({ "error": format!("Hành động window_manage không hợp lệ: {}", other) }), true),
    }
}

fn handle_clipboard(args: Value) -> Value {
    let action = args.get("action").and_then(|v| v.as_str()).unwrap_or("");
    match action {
        "read" => match clipboard::read_text() {
            Ok(text) => text_result(json!({ "text": text, "chars": text.chars().count() }), false),
            Err(e) => text_result(json!({ "error": e }), true),
        },
        "write" => {
            let text = args.get("text").and_then(|v| v.as_str()).unwrap_or("");
            match clipboard::write_text(text) {
                Ok(n) => text_result(json!({ "written_chars": n }), false),
                Err(e) => text_result(json!({ "error": e }), true),
            }
        }
        other => text_result(json!({ "error": format!("action không hợp lệ: {}", other) }), true),
    }
}

fn handle_wait_for(state: Arc<AppState>, args: Value) -> Value {
    let cond: WaitCondition = match args
        .get("condition")
        .and_then(|v| serde_json::from_value(v.clone()).ok())
    {
        Some(c) => c,
        None => return text_result(json!({ "error": "condition không hợp lệ" }), true),
    };
    let target = args.get("target").and_then(|v| v.as_str());
    let timeout_ms = args.get("timeout_ms").and_then(|v| v.as_u64()).unwrap_or(4000);
    let poll_ms = args.get("poll_ms").and_then(|v| v.as_u64()).unwrap_or(100);
    let quiet_ms = args.get("quiet_ms").and_then(|v| v.as_u64());
    let stable_ticks = args
        .get("stable_ticks")
        .and_then(|v| v.as_u64())
        .map(|v| v as u32);
    let monitor_index = args.get("monitor_index").and_then(|v| v.as_u64()).map(|v| v as usize);

    let topo = enumerate_topology();
    let bounds = topo
        .monitor_by_index(monitor_index)
        .map(|m| m.bounds)
        .unwrap_or(topo.virtual_bounds);

    let out = wait_for_condition_ext(
        &state.uia,
        cond,
        target,
        bounds,
        WaitOptions {
            timeout_ms,
            poll_ms,
            quiet_ms,
            stable_ticks,
            target_hwnd: None,
        },
    );
    let ok = out.satisfied;
    text_result(serde_json::to_value(&out).unwrap_or_else(|_| json!({})), !ok)
}

fn handle_overlay_draw(state: Arc<AppState>, args: Value) -> Value {
    let shapes_val = args.get("shapes").cloned().unwrap_or_else(|| json!([]));
    let shapes: Vec<OverlayShape> = match serde_json::from_value(shapes_val) {
        Ok(s) => s,
        Err(e) => return text_result(json!({ "error": format!("Sai định dạng shapes: {}", e) }), true),
    };
    let ttl_ms = args.get("ttl_ms").and_then(|v| v.as_u64()).unwrap_or(2500);
    if shapes.is_empty() {
        state.overlay.clear();
        return text_result(json!({ "cleared": true }), false);
    }
    let topo = enumerate_topology();
    let count = shapes.len();
    state.overlay.draw(topo.virtual_bounds, shapes, ttl_ms);
    text_result(json!({ "drawn": count, "ttl_ms": ttl_ms }), false)
}

fn handle_safety_control(state: Arc<AppState>, args: Value) -> Value {
    let action = args.get("action").and_then(|v| v.as_str()).unwrap_or("status");
    match action {
        "status" => text_result(json!({ "watchdog": watchdog::status() }), false),
        "reset" => {
            watchdog::reset_interrupts();
            state.pill.hide_now();
            text_result(json!({ "reset": true, "watchdog": watchdog::status() }), false)
        }
        other => text_result(json!({ "error": format!("action không hợp lệ: {}", other) }), true),
    }
}

fn handle_sys_process(args: Value) -> Value {
    let action = args.get("action").and_then(|v| v.as_str()).unwrap_or("list");
    match action {
        "list" => {
            let filter = args.get("filter").and_then(|v| v.as_str());
            let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(30) as usize;
            match sys_ops::list_processes(filter, limit) {
                Ok(list) => text_result(json!({ "processes": list }), false),
                Err(e) => text_result(json!({ "error": e }), true),
            }
        }
        "kill" => {
            let Some(pid) = args.get("pid").and_then(|v| v.as_u64()).map(|v| v as u32) else {
                return text_result(json!({ "error": "Thiếu pid cần dừng" }), true);
            };
            let confirm = args.get("confirm_token").and_then(|v| v.as_str());
            match sys_ops::kill_process(pid, confirm) {
                Ok(msg) => text_result(json!({ "message": msg }), false),
                Err(e) => text_result(json!({ "error": e }), true),
            }
        }
        other => text_result(json!({ "error": format!("action không hợp lệ: {}", other) }), true),
    }
}

fn handle_sys_fs(args: Value) -> Value {
    let action = args.get("action").and_then(|v| v.as_str()).unwrap_or("");
    let path = args.get("path").and_then(|v| v.as_str()).unwrap_or("");
    let content = args.get("content").and_then(|v| v.as_str());
    let confirm = args.get("confirm_token").and_then(|v| v.as_str());

    match sys_ops::fs_operation(action, path, content, confirm) {
        Ok(v) => text_result(v, false),
        Err(e) => text_result(json!({ "error": e }), true),
    }
}

async fn handle_sys_shell(args: Value) -> Value {
    let command = args.get("command").and_then(|v| v.as_str()).unwrap_or("");
    let timeout_ms = args.get("timeout_ms").and_then(|v| v.as_u64()).unwrap_or(10_000);
    let confirm = args.get("confirm_token").and_then(|v| v.as_str());

    match sys_ops::run_shell(command, timeout_ms, confirm).await {
        Ok(v) => text_result(v, false),
        Err(e) => text_result(json!({ "error": e }), true),
    }
}
