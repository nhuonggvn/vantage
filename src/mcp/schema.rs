// Định nghĩa JSON Schema tự mô tả chi tiết + MCP Tool Annotations cho 11 Tools của vantage
use serde_json::{Value, json};

pub fn list_tools_payload() -> Value {
    json!({
        "tools": [
            tool_desktop_observe(),
            tool_desktop_find(),
            tool_desktop_act_batch(),
            tool_window_manage(),
            tool_clipboard_io(),
            tool_desktop_wait_for(),
            tool_overlay_draw(),
            tool_safety_control(),
            tool_sys_process(),
            tool_sys_fs(),
            tool_sys_shell(),
        ]
    })
}

fn tool_desktop_observe() -> Value {
    json!({
        "name": "desktop_observe",
        "description": "Quan sát màn hình tốc độ cao: trả về frame_id, cửa sổ foreground, cấu trúc đa màn hình DPI, Pruned UIA Tree (diff tiết kiệm token hoặc full) và tùy chọn ảnh (none / roi / full).",
        "annotations": {
            "title": "Observe Desktop & UIA Tree",
            "readOnlyHint": true,
            "destructiveHint": false,
            "idempotentHint": true,
            "openWorldHint": false
        },
        "inputSchema": {
            "type": "object",
            "properties": {
                "monitor_index": { "type": "integer", "minimum": 0, "description": "Chỉ số màn hình (0 = màn hình chính). Bỏ trống để chọn màn hình chính." },
                "image_mode": { "type": "string", "enum": ["none", "full", "roi"], "default": "none", "description": "none: chỉ lấy UIA/cửa sổ siêu nhẹ; full: chụp toàn màn hình; roi: cắt vùng nhỏ sắc nét." },
                "roi": {
                    "type": "object",
                    "properties": {
                        "x": { "type": "integer" },
                        "y": { "type": "integer" },
                        "width": { "type": "integer", "minimum": 10 },
                        "height": { "type": "integer", "minimum": 10 }
                    },
                    "required": ["x", "y", "width", "height"]
                },
                "max_edge": { "type": "integer", "default": 1920, "description": "Giới hạn cạnh dài ảnh JPEG (mặc định 1920 giữ chữ 2K sắc nét)." },
                "jpeg_quality": { "type": "integer", "default": 82, "minimum": 35, "maximum": 95 },
                "uia_mode": { "type": "string", "enum": ["diff", "full", "none"], "default": "diff", "description": "diff: chỉ trả phần tử UI thay đổi so với lượt trước; full: toàn bộ cây UIA; none: bỏ qua UIA." },
                "max_nodes": { "type": "integer", "default": 180, "minimum": 10, "maximum": 500 },
                "include_ocr": { "type": "boolean", "default": false, "description": "Chạy thêm WinRT OCR cục bộ trên vùng chụp." },
                "compact": { "type": "boolean", "default": true, "description": "Nén phản hồi (giảm 3-4x token): dùng dòng UIA ngắn `#id|role|label|x,y,wxh` và ẩn mảng monitors khi topology không đổi." },
                "redact_passwords": { "type": "boolean", "default": true, "description": "Tự động tô đen các ô mật khẩu (IsPassword) trên ảnh trước khi chạy OCR hoặc gửi ra ngoài." }
            }
        }
    })
}

fn tool_desktop_find() -> Value {
    json!({
        "name": "desktop_find",
        "description": "Tìm nút, ô nhập liệu, cửa sổ hoặc dòng chữ bằng bộ máy lai UIA + WinRT OCR (hỗ trợ tìm xuyên cửa sổ scope=all_visible/window), trả về stable ref, node_id, hwnd, monitor_index và tọa độ tâm pixel vật lý.",
        "annotations": {
            "title": "Find UI Element (Cross-Window UIA+OCR)",
            "readOnlyHint": true,
            "destructiveHint": false,
            "idempotentHint": true,
            "openWorldHint": false
        },
        "inputSchema": {
            "type": "object",
            "properties": {
                "query": { "type": "string", "description": "Từ khóa văn bản, tên nút, tiêu đề cửa sổ hoặc automation_id cần tìm." },
                "role": { "type": "string", "description": "Lọc theo vai trò UIA (Button, Edit, TabItem, MenuItem, Link, Text, Window...)." },
                "scope": { "type": "string", "enum": ["active", "window", "all_visible"], "default": "active", "description": "active: chỉ cửa sổ foreground; window: quét đúng cửa sổ target_window; all_visible: quét xuyên mọi cửa sổ đang hiển thị (bỏ qua minimized/cloaked)." },
                "target_window": { "type": "string", "description": "Tên tiêu đề, process, PID hoặc hex HWND khi scope='window'." },
                "max_windows": { "type": "integer", "default": 8, "minimum": 1, "maximum": 15, "description": "Số cửa sổ tối đa khi scope='all_visible'." },
                "use_ocr": { "type": "boolean", "default": true, "description": "Bật WinRT OCR dự phòng cho canvas, web app, Google Sheets." },
                "monitor_index": { "type": "integer", "minimum": 0 },
                "highlight": { "type": "boolean", "default": true, "description": "Tự khoanh khung phát sáng kết quả tìm thấy trên màn hình." }
            },
            "required": ["query"]
        }
    })
}

fn step_item_properties() -> Value {
    json!({
        "op": {
            "type": "string",
            "enum": [
                "click_point",
                "click_node",
                "click_query",
                "set_node_value",
                "move",
                "drag",
                "scroll",
                "type_text",
                "press_key",
                "clipboard_paste",
                "focus_window",
                "wait",
                "wait_for"
            ]
        },
        "x": { "type": "number", "description": "Tọa độ X (cho click_point, move, scroll)." },
        "y": { "type": "number", "description": "Tọa độ Y (cho click_point, move, scroll)." },
        "from_x": { "type": "number", "description": "Điểm đầu X (cho drag)." },
        "from_y": { "type": "number", "description": "Điểm đầu Y (cho drag)." },
        "to_x": { "type": "number", "description": "Điểm cuối X (cho drag)." },
        "to_y": { "type": "number", "description": "Điểm cuối Y (cho drag)." },
        "normalized": { "type": "boolean", "default": false },
        "monitor_index": { "type": "integer", "minimum": 0 },
        "button": { "type": "string", "enum": ["left", "right", "middle"], "default": "left" },
        "count": { "type": "integer", "minimum": 1, "maximum": 3, "default": 1 },
        "steps": { "type": "integer", "minimum": 6, "maximum": 40, "description": "Số nhịp nội suy (cho drag)." },
        "delta": { "type": "integer", "description": "Số khấc cuộn: dương=lên, âm=xuống (cho scroll)." },
        "node_id": { "type": "integer", "description": "ID tạm từ desktop_observe (cho click_node, set_node_value)." },
        "ref": { "type": "string", "description": "Mã tham chiếu ổn định ref_xxx từ desktop_find (chịu được UI đổi nhẹ)." },
        "target": { "description": "Chuỗi tên/process/HWND cho focus_window hoặc wait_for; hoặc object {role,name,index} cho click_node/set_node_value." },
        "anchor": { "type": "string", "enum": ["center", "left", "right", "top", "bottom"], "default": "center" },
        "auto_rescan": { "type": "boolean", "default": true },
        "prefer_invoke": { "type": "boolean", "default": false },
        "fallback_to_input": { "type": "boolean", "default": false },
        "query": { "type": "string", "description": "Từ khóa tìm kiếm (cho click_query)." },
        "role": { "type": "string", "description": "Vai trò UIA lọc thêm (cho click_query)." },
        "scope": { "type": "string", "enum": ["active", "window", "all_visible"], "default": "active" },
        "target_window": { "type": "string", "description": "Cửa sổ mục tiêu khi click_query dùng scope='window'." },
        "auto_focus": { "type": "boolean", "default": true },
        "use_ocr": { "type": "boolean", "default": true },
        "min_score": { "type": "integer", "default": 70, "minimum": 1, "maximum": 100 },
        "allow_ambiguous": { "type": "boolean", "default": false },
        "retries": { "type": "integer", "default": 0, "minimum": 0, "maximum": 3 },
        "check_occlusion": { "type": "boolean", "description": "Kiểm tra WindowFromPoint trước khi click_point." },
        "target_label": { "type": "string", "description": "Nhãn nút phục vụ kiểm duyệt OWASP LLM06." },
        "text": { "type": "string", "description": "Nội dung văn bản (cho type_text, clipboard_paste, set_node_value)." },
        "chord": { "type": "array", "items": { "type": "string" }, "description": "Mảng phím nhấn đồng thời cho press_key, ví dụ [\"Ctrl\", \"v\"] hoặc [\"Enter\"]." },
        "ms": { "type": "integer", "minimum": 1, "maximum": 5000, "description": "Thời gian chờ ms (cho wait)." },
        "condition": { "type": "string", "enum": ["window_contains", "uia_text", "ocr_text", "pixel_changed", "pixel_settled"] },
        "timeout_ms": { "type": "integer", "default": 3000 }
    })
}

fn tool_desktop_act_batch() -> Value {
    json!({
        "name": "desktop_act_batch",
        "description": "Thực thi chuỗi 1 đến 25 thao tác liên tiếp tốc độ cao với DisplayFrameFence, Hit-Test WindowFromPoint, Act->Verify, Visual Overlay, Double-Esc Kill Switch và OWASP LLM06. Trả kết quả chi tiết từng bước trong mảng `steps`.",
        "annotations": {
            "title": "Execute Batched Desktop Actions",
            "readOnlyHint": false,
            "destructiveHint": false,
            "idempotentHint": false,
            "openWorldHint": false
        },
        "inputSchema": {
            "type": "object",
            "properties": {
                "steps": {
                    "type": "array",
                    "minItems": 1,
                    "maxItems": 25,
                    "description": "Danh sách bước hành động (bắt buộc khóa `op`): click_point{x,y,button?,count?,normalized?,monitor_index?,target_label?,check_occlusion?} | click_node{node_id?|ref?|target?:{role?,name?,index?},anchor?,auto_rescan?,button?,count?,prefer_invoke?} | click_query{query,role?,scope?,target_window?,auto_focus?,use_ocr?,anchor?,min_score?,allow_ambiguous?,retries?,button?,count?} | set_node_value{node_id?|ref?|target?,text,fallback_to_input?,auto_rescan?} | move{x,y,normalized?,monitor_index?} | drag{from_x,from_y,to_x,to_y,steps?,button?} | scroll{x,y,delta} | type_text{text} | press_key{chord:string[]} | clipboard_paste{text} | focus_window{target:string} | wait{ms:int} | wait_for{condition,target?,timeout_ms?}.",
                    "items": {
                        "type": "object",
                        "required": ["op"],
                        "properties": step_item_properties()
                    }
                },
                "frame_id": { "type": "integer", "description": "frame_id gần nhất từ desktop_observe để kiểm tra DisplayFrameFence." },
                "fence_mode": { "type": "string", "enum": ["relaxed", "strict"], "default": "relaxed", "description": "strict: chặn ngay nếu cửa sổ foreground đổi hoặc bị che; relaxed: cho phép UI thay đổi." },
                "verify": { "type": "boolean", "default": false, "description": "Bật vòng kiểm chứng Act->Verify sau từng bước tương tác (trả verified: true/false)." },
                "expect": {
                    "type": "object",
                    "description": "Điều kiện xác nhận kết quả sau chuỗi batch (nếu không thỏa, verified=false).",
                    "properties": {
                        "uia_changed": { "type": "boolean" },
                        "pixel_changed": { "type": "boolean" },
                        "text_appeared": { "type": "string" },
                        "window_title_contains": { "type": "string" }
                    }
                },
                "highlight": { "type": "boolean", "default": true, "description": "Nháy khung highlight mục tiêu trên Win32 Overlay trước khi bấm." },
                "dry_run": { "type": "boolean", "default": false, "description": "Chỉ kiểm tra OWASP và vẽ trước lộ trình màu hổ phách trên Overlay, không gửi input thật." },
                "background": { "type": "boolean", "default": false, "description": "Chế độ nền: chỉ dùng UIA InvokePattern / ValuePattern để tương tác mà không giật con trỏ chuột của người dùng." },
                "abort_on_mouse_move": { "type": "boolean", "default": false, "description": "Mặc định false (chuẩn Skydive chỉ bấm Double-Esc mới ngắt/khóa); đặt true nếu muốn di chuột/gõ phím cũng tạm dừng batch." },
                "return_image": { "type": "boolean", "default": false, "description": "Chụp ảnh xác nhận ngay sau khi hoàn tất chuỗi bước." },
                "monitor_index": { "type": "integer", "minimum": 0 },
                "confirm_token": { "type": "string", "description": "Truyền \"ALLOW_RISKY\" chỉ khi người dùng đã xác nhận thao tác có rủi ro OWASP LLM06." }
            },
            "required": ["steps"]
        }
    })
}

fn tool_window_manage() -> Value {
    json!({
        "name": "window_manage",
        "description": "Quản lý cửa sổ Windows native siêu tốc: liệt kê, focus (có xác thực foreground), khởi chạy app/URL, đóng, thu nhỏ, phóng to, di chuyển/đổi kích thước theo tọa độ vật lý.",
        "annotations": {
            "title": "Manage Windows",
            "readOnlyHint": false,
            "destructiveHint": false,
            "idempotentHint": false,
            "openWorldHint": false
        },
        "inputSchema": {
            "type": "object",
            "properties": {
                "action": { "type": "string", "enum": ["list", "active", "focus", "launch", "close", "minimize", "maximize", "resize_move"] },
                "target": { "type": "string", "description": "Tên tiêu đề, tên process (brave.exe), PID, hex HWND (0x...) hoặc đường dẫn/URL cho launch." },
                "args": { "type": "array", "items": { "type": "string" } },
                "x": { "type": "integer" },
                "y": { "type": "integer" },
                "width": { "type": "integer" },
                "height": { "type": "integer" }
            },
            "required": ["action"]
        }
    })
}

fn tool_clipboard_io() -> Value {
    json!({
        "name": "clipboard_io",
        "description": "Đọc hoặc ghi văn bản Unicode/TSV trực tiếp vào Win32 Clipboard trong dưới 2ms (tối ưu cho tiếng Việt có dấu và dán bảng tính).",
        "annotations": {
            "title": "Read/Write Clipboard",
            "readOnlyHint": false,
            "destructiveHint": false,
            "idempotentHint": true,
            "openWorldHint": false
        },
        "inputSchema": {
            "type": "object",
            "properties": {
                "action": { "type": "string", "enum": ["read", "write"] },
                "text": { "type": "string", "description": "Nội dung cần ghi khi action=write." }
            },
            "required": ["action"]
        }
    })
}

fn tool_desktop_wait_for() -> Value {
    json!({
        "name": "desktop_wait_for",
        "description": "Chờ có điều kiện thông minh thay vì sleep mù: chờ cửa sổ active, chữ UIA xuất hiện, chữ OCR xuất hiện, pixel thay đổi hoặc màn hình đã tải xong ổn định.",
        "annotations": {
            "title": "Wait For UI Condition",
            "readOnlyHint": true,
            "destructiveHint": false,
            "idempotentHint": true,
            "openWorldHint": false
        },
        "inputSchema": {
            "type": "object",
            "properties": {
                "condition": { "type": "string", "enum": ["window_contains", "uia_text", "ocr_text", "pixel_changed", "pixel_settled"] },
                "target": { "type": "string", "description": "Từ khóa cho window_contains / uia_text / ocr_text." },
                "timeout_ms": { "type": "integer", "default": 4000, "minimum": 100, "maximum": 15000 },
                "poll_ms": { "type": "integer", "default": 100, "minimum": 40, "maximum": 500 },
                "monitor_index": { "type": "integer", "minimum": 0 }
            },
            "required": ["condition"]
        }
    })
}

fn tool_overlay_draw() -> Value {
    json!({
        "name": "overlay_draw",
        "description": "Vẽ hoặc xóa khung highlight, vòng tròn, tâm ngắm trực tiếp lên màn hình qua Win32 Click-Through Overlay (ẩn khỏi ảnh chụp màn hình).",
        "annotations": {
            "title": "Draw Visual Overlay",
            "readOnlyHint": false,
            "destructiveHint": false,
            "idempotentHint": true,
            "openWorldHint": false
        },
        "inputSchema": {
            "type": "object",
            "properties": {
                "shapes": {
                    "type": "array",
                    "items": { "type": "object" },
                    "description": "Danh sách hình (kind: box | circle | crosshair). Truyền mảng rỗng để xóa overlay."
                },
                "ttl_ms": { "type": "integer", "default": 2500, "description": "Thời gian tự ẩn (ms). Đặt 0 để giữ nguyên cho tới khi xóa." }
            },
            "required": ["shapes"]
        }
    })
}

fn tool_safety_control() -> Value {
    json!({
        "name": "safety_control",
        "description": "Kiểm tra trạng thái Watchdog (Double-Esc Kill Switch + Physical Mouse Takeover) hoặc reset trạng thái khóa sau khi người dùng sẵn sàng tiếp tục.",
        "annotations": {
            "title": "Safety Watchdog Control",
            "readOnlyHint": false,
            "destructiveHint": false,
            "idempotentHint": true,
            "openWorldHint": false
        },
        "inputSchema": {
            "type": "object",
            "properties": {
                "action": { "type": "string", "enum": ["status", "reset"] }
            },
            "required": ["action"]
        }
    })
}

fn tool_sys_process() -> Value {
    json!({
        "name": "sys_process",
        "description": "Liệt kê tiến trình Windows kèm RAM tiêu thụ (MB) hoặc dừng tiến trình theo PID (có khóa an toàn OWASP LLM06).",
        "annotations": {
            "title": "Inspect or Terminate Processes",
            "readOnlyHint": false,
            "destructiveHint": true,
            "idempotentHint": false,
            "openWorldHint": false
        },
        "inputSchema": {
            "type": "object",
            "properties": {
                "action": { "type": "string", "enum": ["list", "kill"] },
                "filter": { "type": "string" },
                "limit": { "type": "integer", "default": 30, "minimum": 1, "maximum": 200 },
                "pid": { "type": "integer" },
                "confirm_token": { "type": "string" }
            },
            "required": ["action"]
        }
    })
}

fn tool_sys_fs() -> Value {
    json!({
        "name": "sys_fs",
        "description": "Đọc, liệt kê, ghi hoặc xóa tệp/thư mục cục bộ an toàn với kiểm duyệt thư mục hệ thống OWASP LLM06.",
        "annotations": {
            "title": "Local Filesystem Operations",
            "readOnlyHint": false,
            "destructiveHint": true,
            "idempotentHint": false,
            "openWorldHint": false
        },
        "inputSchema": {
            "type": "object",
            "properties": {
                "action": { "type": "string", "enum": ["read", "list", "write", "delete"] },
                "path": { "type": "string" },
                "content": { "type": "string" },
                "confirm_token": { "type": "string" }
            },
            "required": ["action", "path"]
        }
    })
}

fn tool_sys_shell() -> Value {
    json!({
        "name": "sys_shell",
        "description": "Chạy lệnh PowerShell có giới hạn thời gian timeout và lớp kiểm duyệt OWASP LLM06 chống lệnh phá hủy.",
        "annotations": {
            "title": "Guarded PowerShell Execution",
            "readOnlyHint": false,
            "destructiveHint": true,
            "idempotentHint": false,
            "openWorldHint": true
        },
        "inputSchema": {
            "type": "object",
            "properties": {
                "command": { "type": "string" },
                "timeout_ms": { "type": "integer", "default": 10000, "minimum": 500, "maximum": 30000 },
                "confirm_token": { "type": "string" }
            },
            "required": ["command"]
        }
    })
}
