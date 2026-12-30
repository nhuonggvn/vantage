# Vantage (`vantage-mcp`)

> **Góc nhìn & điều khiển Windows từ trên cao** — MCP Server viết 100% bằng Rust native, hợp nhất tinh hoa kiến trúc từ **OpenAI Skydive**, **DeskDive**, **windows-mcp** và **OpenUltron**.

## Thông số thực đo (Windows 10/11 Release v0.2.0)
- **Kích thước binary:** ~2.20 MB (`LTO fat`, `opt-level="s"`, `strip`)
- **RAM tiêu thụ khi chạy:** ~13.1 MB (không cần Python/Node runtime)
- **Chụp màn hình 2K (GDI BitBlt):** ~36 ms
- **WinRT Native OCR toàn màn hình 2K:** ~112 ms (hỗ trợ tiếng Việt bỏ dấu + Levenshtein chịu nhiễu)
- **Compact Schema + Pruned UIA Diff (180 nodes):**
  - `uia="full", compact=false` (v0.1): `34.420 bytes` (~9.058 tokens)
  - `uia="full", compact=true` (v0.2 mặc định): `9.547 bytes` (~2.512 tokens — **giảm 72.3%**)
  - `uia="diff", compact=true` (lượt kế tiếp): **`195 bytes` (~51 tokens — giảm 99.4%)**
- **Tính năng v0.2 (học từ Freefall + Skydive):**
  - **Password Redaction (`redact_passwords=true`):** Tự tô đen ô `IsPassword` trên ảnh trước khi OCR/gửi LLM.
  - **Dry-Run (`dry_run=true`):** Kiểm tra OWASP + vẽ trước lộ trình màu hổ phách trên Overlay, không gửi input thật.
  - **Background Mode (`background=true` + `set_node_value`):** Tương tác UIA `InvokePattern` / `ValuePattern` không giật chuột người dùng.

## 11 MCP Tools
1. `desktop_observe` — Multi-monitor DPI + Pruned UIA Tree Diff + tùy chọn ảnh `none` / `roi` / `full` + `frame_id`.
2. `desktop_find` — Tìm phần tử lai UIA + WinRT OCR trả thẳng `node_id` & tọa độ tâm pixel vật lý.
3. `desktop_act_batch` — Thực thi chuỗi 1–25 bước liên tiếp (`click_point`, `click_node`, `drag`, `move`, `scroll`, `type_text`, `press_key`, `clipboard_paste`, `focus_window`, `wait`, `wait_for`) với `DisplayFrameFence` (`strict`/`relaxed`).
4. `window_manage` — `list`, `active`, `focus`, `launch`, `close`, `minimize`, `maximize`, `resize_move`.
5. `clipboard_io` — Đọc/ghi Win32 Clipboard UTF-16 chuẩn tiếng Việt & TSV trong `< 2 ms`.
6. `desktop_wait_for` — Chờ có điều kiện (`window_contains`, `uia_text`, `ocr_text`, `pixel_changed`, `pixel_settled`).
7. `overlay_draw` — Vẽ/xóa highlight trên Win32 Click-Through Overlay (`WDA_EXCLUDEFROMCAPTURE` ẩn khỏi ảnh chụp).
8. `safety_control` — Kiểm tra / reset trạng thái **Double-Esc Kill Switch** & **Physical Mouse Takeover**.
9. `sys_process` — Liệt kê tiến trình + RAM (MB) / dừng PID qua OWASP LLM06.
10. `sys_fs` — Đọc/ghi/liệt kê/xóa file an toàn qua OWASP LLM06.
11. `sys_shell` — Chạy PowerShell có timeout & kiểm duyệt OWASP LLM06.

## Build & Cài đặt
```powershell
cargo test
cargo build --release
Copy-Item -Force .\target\release\vantage-mcp.exe "$env:LOCALAPPDATA\Programs\Vantage\vantage-mcp.exe"
& "$env:LOCALAPPDATA\Programs\Vantage\vantage-mcp.exe" doctor
```
