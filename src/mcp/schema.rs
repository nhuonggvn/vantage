// Định nghĩa JSON Schema cho 11 MCP Tools tinh gọn của Vantage
use serde_json::{Value, json};

pub fn list_tools_payload() -> Value {
    json!({
        "tools": [
            {
                "name": "desktop_observe",
                "description": "Quan sát màn hình tốc độ cao: trả về frame_id, cửa sổ foreground, cấu trúc đa màn hình DPI, Pruned UIA Tree (chế độ diff tiết kiệm token hoặc full) và tùy chọn ảnh (none / roi / full).",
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
            },
            {
                "name": "desktop_find",
                "description": "Tìm nút, ô nhập liệu hoặc dòng chữ trên màn hình bằng bộ máy lai UIA + WinRT OCR, trả thẳng node_id và tọa độ tâm pixel vật lý chuẩn DPI mà không cần gửi ảnh.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "query": { "type": "string", "description": "Từ khóa văn bản, tên nút hoặc automation_id cần tìm." },
                        "role": { "type": "string", "description": "Lọc theo vai trò UIA (Button, Edit, TabItem, MenuItem, Link, Text...)." },
                        "use_ocr": { "type": "boolean", "default": true, "description": "Bật WinRT OCR dự phòng cho canvas, web app, Google Sheets." },
                        "monitor_index": { "type": "integer", "minimum": 0 },
                        "highlight": { "type": "boolean", "default": true, "description": "Tự khoanh khung phát sáng kết quả tìm thấy trên màn hình." }
                    },
                    "required": ["query"]
                }
            },
            {
                "name": "desktop_act_batch",
                "description": "Thực thi chuỗi 1 đến 25 thao tác liên tiếp tốc độ cao (click_point, click_node, move, drag, scroll, type_text, press_key, clipboard_paste, focus_window, wait, wait_for) với DisplayFrameFence, Visual Overlay, Double-Esc Kill Switch và OWASP LLM06.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "steps": {
                            "type": "array",
                            "minItems": 1,
                            "maxItems": 25,
                            "items": { "type": "object" },
                            "description": "Mảng bước hành động, mỗi phần tử có khóa `op`: click_query | click_point | click_node | set_node_value | move | drag | scroll | type_text | press_key | clipboard_paste | focus_window | wait | wait_for. Dùng `click_query` để tìm UIA/OCR và bấm trong đúng 1 lượt MCP."
                        },
                        "frame_id": { "type": "integer", "description": "frame_id gần nhất từ desktop_observe để kiểm tra DisplayFrameFence." },
                        "fence_mode": { "type": "string", "enum": ["relaxed", "strict"], "default": "relaxed", "description": "strict: chặn ngay nếu cửa sổ foreground đổi; relaxed: cho phép UI thay đổi trong lúc gõ/dán/bôi bảng." },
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
            },
            {
                "name": "window_manage",
                "description": "Quản lý cửa sổ Windows native siêu tốc: liệt kê, focus, khởi chạy app/URL, đóng, thu nhỏ, phóng to, di chuyển/đổi kích thước theo tọa độ vật lý.",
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
            },
            {
                "name": "clipboard_io",
                "description": "Đọc hoặc ghi văn bản Unicode/TSV trực tiếp vào Win32 Clipboard trong dưới 2ms (tối ưu cho tiếng Việt có dấu và dán bảng tính).",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "action": { "type": "string", "enum": ["read", "write"] },
                        "text": { "type": "string", "description": "Nội dung cần ghi khi action=write." }
                    },
                    "required": ["action"]
                }
            },
            {
                "name": "desktop_wait_for",
                "description": "Chờ có điều kiện thông minh thay vì sleep mù: chờ cửa sổ active, chữ UIA xuất hiện, chữ OCR xuất hiện, pixel thay đổi hoặc màn hình đã tải xong ổn định.",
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
            },
            {
                "name": "overlay_draw",
                "description": "Vẽ hoặc xóa khung highlight, vòng tròn, tâm ngắm trực tiếp lên màn hình qua Win32 Click-Through Overlay (ẩn khỏi ảnh chụp màn hình).",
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
            },
            {
                "name": "safety_control",
                "description": "Kiểm tra trạng thái Watchdog (Double-Esc Kill Switch + Physical Mouse Takeover) hoặc reset trạng thái khóa sau khi người dùng sẵn sàng tiếp tục.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "action": { "type": "string", "enum": ["status", "reset"] }
                    },
                    "required": ["action"]
                }
            },
            {
                "name": "sys_process",
                "description": "Liệt kê tiến trình Windows kèm RAM tiêu thụ (MB) hoặc dừng tiến trình theo PID (có khóa an toàn OWASP LLM06).",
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
            },
            {
                "name": "sys_fs",
                "description": "Đọc, liệt kê, ghi hoặc xóa tệp/thư mục cục bộ an toàn với kiểm duyệt thư mục hệ thống OWASP LLM06.",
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
            },
            {
                "name": "sys_shell",
                "description": "Chạy lệnh PowerShell có giới hạn thời gian timeout và lớp kiểm duyệt OWASP LLM06 chống lệnh phá hủy.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "command": { "type": "string" },
                        "timeout_ms": { "type": "integer", "default": 10000, "minimum": 500, "maximum": 30000 },
                        "confirm_token": { "type": "string" }
                    },
                    "required": ["command"]
                }
            }
        ]
    })
}
