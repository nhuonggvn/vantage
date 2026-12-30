<h1 align="center">vantage</h1>

<p align="center">
  <b>The Windows-first, pure-Rust MCP alternative to OpenAI Skydive &amp; Freefall.</b><br/>
  A <code>2.2 MB</code> single binary (<code>13 MB RAM</code>) that gives any MCP-compatible AI agent ultra-fast, sub-pixel-accurate Windows desktop &amp; OS control — at <b>15x–35x lower token cost</b>.
</p>

<p align="center">
  <a href="https://github.com/nhuonggvn/vantage/actions/workflows/ci.yml"><img src="https://github.com/nhuonggvn/vantage/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="https://github.com/nhuonggvn/vantage/releases/latest"><img src="https://img.shields.io/github/v/release/nhuonggvn/vantage?label=release" alt="Latest Release"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue.svg" alt="MIT License"></a>
  <img src="https://img.shields.io/badge/Windows-10%20%7C%2011-0078D4?logo=windows" alt="Windows 10/11">
  <img src="https://img.shields.io/badge/Rust-1.89%2B-orange?logo=rust" alt="Rust">
  <img src="https://img.shields.io/badge/binary-2.2%20MB-brightgreen" alt="Binary 2.2 MB">
  <img src="https://img.shields.io/badge/RAM-13.1%20MB-brightgreen" alt="RAM 13.1 MB">
</p>

---

## Why `vantage`?

While **OpenAI Skydive** is closed inside the ChatGPT app (and streams continuous 5 FPS H.264 video) and **Freefall** is built macOS-first (with Windows in preview), **`vantage`** is engineered from day one for **Windows 10/11** in **100% pure Rust** as a drop-in **Model Context Protocol (MCP)** server for **Antigravity, Claude Desktop, Cursor, Windsurf**, or any MCP host.

Instead of burning 60k–150k vision tokens per minute or spawning slow Python runtimes, `vantage` combines:
- **Compact Schema + Pruned UIA Tree Diff** — cuts UI token payloads by **72.3%** on first scan and **99.4%** on subsequent diffs (`51 tokens` vs `9,058 tokens`).
- **Hybrid Perception (Deep BFS UIA + WinRT Native OCR)** — finds buttons, inputs, or canvas text in `~56 tokens` with **0 screenshots**, including diacritic-folded fuzzy OCR for multilingual/Vietnamese UIs.
- **Per-Monitor V2 Mixed-DPI Geometry** — sub-pixel accurate `MOUSEEVENTF_VIRTUALDESK` mapping across multi-monitor setups, including negative secondary coordinates (e.g., `2560x1440@125%` + portrait `1080x1920@100%` at `(-1080, -57)`).
- **High-Throughput Batch Executor (`1–25 steps`)** — runs multi-step clicks, drags, pastes, and conditional `wait_for` in a single MCP roundtrip with `DisplayFrameFence`.
- **Skydive & Freefall-Grade Safety** — **Password Field Redaction** (blacks out password boxes before OCR/image), **Dry-Run Mode** (amber overlay preview, zero OS input), **Background Mode** (`UIA InvokePattern` & `ValuePattern`, zero pointer hijack), **Double-Esc Kill Switch (< 50 ms)**, **Physical Mouse Takeover**, and **OWASP LLM06 Guardrails**.

---

## Benchmarks & Comparison

Measured live on Windows 10 Pro (Dual-monitor mixed-DPI: `2560x1440 @ 125%` + `1080x1920 @ 100%`), Release build (`v0.2.0`):

| Metric | **vantage** *(Windows-first Rust MCP)* | **OpenAI Skydive** | **Freefall** *(v0.5.0)* | **windows-mcp** *(Python)* |
| :--- | :---: | :---: | :---: | :---: |
| **Runtime & Footprint** | **1 `.exe` (`2.20 MB`), `13.1 MB RAM`** | ChatGPT Desktop + WebRTC H.264 | Swift + Python + Rust *(Windows preview)* | Python 3.12 (`80–150 MB RAM`) |
| **Primary OS** | **Windows 10 / 11 Native** | macOS & Windows | macOS-first *(Windows preview)* | Windows |
| **2K Screen Capture** | **`36 ms`** (GDI BitBlt + ROI PNG) | Live 5 FPS H.264 stream | Change-gated stream | ~200–400 ms |
| **Local OCR (2K)** | **`112 ms`** (WinRT Native OCR) | Cloud Vision | Cloud / Local Vision | Optional |
| **UIA Diff Cost (180 nodes)** | **`51 tokens`** (`195 bytes`, `-99.4%`) | Continuous video (~60k–150k tok/min) | Frame-gated | Full UIA dump every turn |
| **Password Redaction** | **Yes** (pixel blackout before OCR/encode) | Ephemeral media | Yes | No |
| **Dry-Run & Background Mode** | **Yes** (Amber Overlay + UIA Invoke/Value) | Guide / Overlay | Yes (Drive / Bg / Dry-run / Guide) | No |
| **OS Hybrid Tools** | **Window, Clipboard, Process, FS, Shell** | GUI only | GUI-focused | Yes |
| **Works with Any MCP Agent** | **Yes** (Antigravity, Claude, Cursor, etc.) | Closed (ChatGPT only) | Standalone App / CLI | Yes |

---

## Architecture

```mermaid
flowchart LR
    Host["MCP Host\n(Antigravity / Claude / Cursor)"] <-->|"JSON-RPC 2.0 (stdio)"| MCP["1. MCP Gateway\n(11 Compact Tools)"]
    MCP --> Guard["2. Safety & Takeover\n• OWASP LLM06\n• Double-Esc (<50ms)\n• Physical Mouse Watchdog\n• Password Redaction"]
    Guard --> Exec["3. Batch Executor (1–25 steps)\n• DisplayFrameFence\n• Dry-Run & Background UIA\n• Conditional WaitFor"]
    Exec --> Win["4. Windows Native Core\n• Per-Monitor V2 Mixed-DPI\n• GDI Capture + ROI\n• Deep BFS UIA + WinRT OCR\n• Window / Clipboard / SysOps"]
    Guard --> Hud["5. Tight Win32 Overlay\n• Click-Through tiny-skia\n• WDA_EXCLUDEFROMCAPTURE"]
```

---

## Quickstart (Windows 10 / 11)

### 1. One-Line Install (verifies SHA-256 automatically)

```powershell
irm https://raw.githubusercontent.com/nhuonggvn/vantage/main/install.ps1 | iex
```

Or download `vantage-mcp-windows-x64.exe` and `SHA256SUMS.txt` directly from [Releases](https://github.com/nhuonggvn/vantage/releases/latest).

### 2. Connect to Your MCP Host

Add `vantage` to your `mcp_config.json` (Antigravity, Claude Desktop, Cursor, Windsurf):

```json
{
  "mcpServers": {
    "vantage": {
      "command": "C:\\Users\\<YOUR_USER>\\AppData\\Local\\Programs\\vantage\\vantage-mcp.exe",
      "args": ["serve"]
    }
  }
}
```

### 3. Verify Your Environment

```powershell
vantage-mcp.exe doctor
vantage-mcp.exe self-check
```

---

## 11 MCP Tools

| # | Tool | Purpose |
| :-: | :--- | :--- |
| 1 | `desktop_observe` | Multi-monitor DPI state, **Compact UIA Tree Diff** (`#id\|role\|label\|x,y,wxh`), automatic **Password Redaction**, and optional `none` / `roi` PNG / `full` JPEG capture. |
| 2 | `desktop_find` | Hybrid **UIA + WinRT OCR** element locator (diacritic-folded + fuzzy Levenshtein) returning exact physical coordinates in `~56 tokens` with zero image upload. |
| 3 | `desktop_act_batch` | Executes **1–25 chained steps** (`click_point`, `click_node`, `set_node_value`, `drag`, `move`, `scroll`, `type_text`, `press_key`, `clipboard_paste`, `focus_window`, `wait`, `wait_for`) with `DisplayFrameFence`, `dry_run`, and `background` mode. |
| 4 | `window_manage` | Native `list`, `active`, `focus` (`AttachThreadInput`), `launch`, `close`, `minimize`, `maximize`, and cross-monitor `resize_move` in `< 5 ms`. |
| 5 | `clipboard_io` | Direct Win32 UTF-16 clipboard `read` / `write` (full Unicode & TSV spreadsheet pasting in `< 2 ms`). |
| 6 | `desktop_wait_for` | Conditional polling for `window_contains`, `uia_text`, `ocr_text`, `pixel_changed`, or `pixel_settled`. |
| 7 | `overlay_draw` | Draws/clears boxes, circles, and crosshairs on a tight-bounded Win32 click-through overlay excluded from screen capture (`WDA_EXCLUDEFROMCAPTURE`). |
| 8 | `safety_control` | Inspects or resets the **Double-Esc Kill Switch** & **Physical Input Takeover** watchdog state. |
| 9 | `sys_process` | Lists running Windows processes with WorkingSet RAM (MB) or terminates a PID (OWASP LLM06 gated). |
| 10 | `sys_fs` | Safe `read`, `list`, `write`, and `delete` with path-traversal protection against system directories. |
| 11 | `sys_shell` | Bounded-timeout PowerShell execution protected by OWASP LLM06 command guardrails. |

---

## Build from Source & Adversarial QA Suite

Requires Rust `1.89+` on Windows 10/11:

```powershell
# Run strict warning check + 8 unit tests + 5-gate live Adversarial QA integration suite
$env:RUSTFLAGS = "-D warnings"
cargo test --all-targets

# Build optimized single-file release binary (~2.2 MB, LTO fat, stripped)
cargo build --release
```

---

## License

[MIT](LICENSE)
