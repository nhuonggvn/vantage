<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/vantage-logo-dark.svg">
    <source media="(prefers-color-scheme: light)" srcset="assets/vantage-logo-light.svg">
    <img src="assets/vantage-logo-dark.svg" alt="vantage" width="340">
  </picture>
</p>

<h3 align="center">The Windows-first, pure-Rust MCP alternative to OpenAI Skydive &amp; Freefall.</h3>

<p align="center">
  One <code>~2.4 MB</code> native binary (<code>gnullvm</code> release / <code>~2.8 MB</code> MSVC) · <code>~13 MB</code> idle RAM (<code>~37 MB</code> peak) · <b>99.4% UI token compression</b> · Sub-pixel multi-monitor accuracy.<br/>
  Built from day one for Windows 10 &amp; 11 so Antigravity, Claude, Cursor, and Windsurf can control your desktop at native speed.
</p>

<p align="center">
  <a href="https://github.com/nhuonggvn/vantage/actions/workflows/ci.yml"><img src="https://github.com/nhuonggvn/vantage/actions/workflows/ci.yml/badge.svg" alt="Windows CI"></a>
  <a href="https://github.com/nhuonggvn/vantage/releases/latest"><img src="https://img.shields.io/github/v/release/nhuonggvn/vantage?label=release&color=00b8d4" alt="Latest Release"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue.svg" alt="MIT License"></a>
  <img src="https://img.shields.io/badge/Windows-10%20%7C%2011-0078D4?logo=windows" alt="Windows 10/11">
  <img src="https://img.shields.io/badge/Rust-1.89%2B-orange?logo=rust" alt="Rust">
  <img src="https://img.shields.io/badge/binary-~2.4%20MB-10b981" alt="~2.4 MB gnullvm">
  <img src="https://img.shields.io/badge/RAM-13%20MB%20idle-10b981" alt="13 MB idle RAM">
</p>

<p align="center">
  <a href="#quickstart-windows-10--11"><b>Quickstart</b></a> ·
  <a href="#benchmarks--comparison"><b>Benchmarks</b></a> ·
  <a href="#11-mcp-tools"><b>11 Tools</b></a> ·
  <a href="#what-leaves-your-computer"><b>Privacy &amp; Safety</b></a> ·
  <a href="#how-we-test"><b>Testing</b></a> ·
  <a href="#faq"><b>FAQ</b></a>
</p>

<p align="center">
  <img src="assets/vantage-hero.svg" alt="vantage Windows desktop automation showcase" width="920">
</p>

---

## Why `vantage`?

- **OpenAI Skydive** is locked inside the ChatGPT app and burns **~60k–150k tokens/min** streaming continuous 5 FPS H.264 video.
- **Freefall** is great on macOS, but its Windows support is still a multi-process preview.
- **`windows-mcp`** requires a heavy Python runtime (`80–150 MB RAM`), dumps full UIA trees every turn, and struggles with mixed-DPI multi-monitor setups.

**`vantage`** brings the best ideas from all of them into a **single ~2.4 MB Rust MCP server** (`~2.8 MB` when compiled with MSVC) engineered specifically for Windows:

<table>
  <tr>
    <td width="33%" valign="top">
      <b>⚡ 99.4% Token Compression</b><br/>
      Compact pipe-delimited UIA lines (<code>#42|Button|Save|180,240,80x32</code>) + <b>Pruned Tree Diff</b> cut 180 nodes from <code>9,058</code> → <code>51 tokens</code>.
    </td>
    <td width="33%" valign="top">
      <b>🎯 Sub-Pixel Mixed-DPI</b><br/>
      Per-Monitor V2 DPI + <code>MOUSEEVENTF_VIRTUALDESK</code> mapping handles 2K@125% + portrait 1080p@100% negative coordinates (<code>-1080,-57</code>) with zero drift.
    </td>
    <td width="33%" valign="top">
      <b>👁️ 0-Screenshot Hybrid Find</b><br/>
      <code>desktop_find</code> fuses 16-level BFS UIA + WinRT Native OCR (with diacritic-folded fuzzy matching) to locate elements in <code>~56 tokens</code>.
    </td>
  </tr>
  <tr>
    <td width="33%" valign="top">
      <b>🔒 Pixel-Level Password Blackout</b><br/>
      Detects <code>IsPassword</code> &amp; credential fields via UIA and paints solid black <code>#000000</code> over them <i>before</i> OCR or JPEG/PNG encoding.
    </td>
    <td width="33%" valign="top">
      <b>🧭 Dry-Run &amp; Background Mode</b><br/>
      Preview batches in amber on a click-through Win32 overlay (<code>dry_run=true</code>), or invoke/type via UIA without moving the user's cursor (<code>background=true</code>).
    </td>
    <td width="33%" valign="top">
      <b>🛑 Hardware Kill Switch &amp; OWASP</b><br/>
      <b>Double-Esc (&lt;50 ms)</b>, physical mouse takeover, <code>DisplayFrameFence</code>, and OWASP LLM06 blocking destructive shell/path-traversal attacks.
    </td>
  </tr>
</table>

---

## Benchmarks & Comparison

<p align="center">
  <img src="assets/vantage-benchmark.svg" alt="vantage real-world benchmark chart" width="880">
</p>

| Capability | **vantage v0.5** *(Windows Rust MCP)* | **OpenAI Skydive** | **Freefall** *(v0.5.0)* | **windows-mcp** *(Python)* |
| :--- | :---: | :---: | :---: | :---: |
| **Footprint** | **1 `.exe` (`~2.3 MB` gnullvm / `~2.8 MB` MSVC), `~13 MB` idle RAM (`~37 MB` peak)** | ChatGPT app + H.264 | Swift + Python + Rust | Python (`80–150 MB RAM`) |
| **Windows Native Readiness** | **Windows-first (Production)** | Windows 10/11 | macOS-first *(Win preview)* | Windows |
| **Token Cost / 1-min Task** | **`~2.5k – 4.5k tokens`** *(15x–35x lower)* | `~60k – 150k tokens` | Stream-gated | `~15k – 25k tokens` |
| **2K Screen Capture / Local OCR** | **`36 ms`** / **`112 ms`** (WinRT) | 5 FPS live video | Frame-gated | ~250–400 ms |
| **UIA Diff (180 nodes)** | **`51 tokens`** (`195 bytes`, `-99.4%`) | Video + AX diff | Frame-gated | Full dump every turn |
| **Password Redaction** | **Yes** (pixel blackout) | Ephemeral stream | Yes | No |
| **Dry-Run &amp; Background UIA** | **Yes** (Amber overlay + Invoke/Value) | Guide overlay | Yes | No |
| **Hybrid OS Tools** | **Window, Clipboard, Process, FS, Shell** | GUI only | GUI-focused | Yes |
| **Any MCP Agent Compatible** | **Yes** (Antigravity, Claude, Cursor, Windsurf) | Closed | Standalone app / CLI | Yes |

---

## Quickstart (Windows 10 / 11)

### 1. One-Line Install *(auto-verifies `SHA256SUMS.txt`)*

```powershell
irm https://raw.githubusercontent.com/nhuonggvn/vantage/main/install.ps1 | iex
```

> **Windows SmartScreen note:** Release binaries are currently unsigned (just like other early open-source desktop tools). Every release ships with `SHA256SUMS.txt` built directly from this repo. If Windows SmartScreen prompts on a manual download, verify the checksum below, then click **More info → Run anyway**.

### 2. Install with an AI Agent

Already using **Antigravity, Claude Code, Cursor, or Windsurf**? Paste this prompt and let your agent install and wire `vantage` for you:

```text
Install vantage MCP from https://github.com/nhuonggvn/vantage:
1. Run `irm https://raw.githubusercontent.com/nhuonggvn/vantage/main/install.ps1 | iex` (verifies SHA-256 automatically).
2. Run `vantage-mcp.exe self-check` and confirm `"ready": true`.
3. Register `"vantage"` in my MCP config pointing to `%LOCALAPPDATA%\Programs\vantage\vantage-mcp.exe` with args `["serve"]`.
```

### 3. Check a Download Manually

If you download `vantage-mcp-windows-x64.exe` and `SHA256SUMS.txt` from [Releases](https://github.com/nhuonggvn/vantage/releases/latest), confirm the hashes match before running:

```powershell
(Get-FileHash .\vantage-mcp-windows-x64.exe -Algorithm SHA256).Hash.ToLower()
Get-Content .\SHA256SUMS.txt
```

### 4. Plug Into Your MCP Host

<details open>
<summary><b>Antigravity / Claude Desktop / Cursor / Windsurf (<code>mcp_config.json</code>)</b></summary>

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

</details>

<details>
<summary><b>Verify Installation &amp; Multi-Monitor DPI (<code>doctor</code> / <code>self-check</code>)</b></summary>

```powershell
vantage-mcp.exe doctor
vantage-mcp.exe self-check
```

Sample output on a dual-monitor mixed-DPI Windows 10 machine:

```text
=== VANTAGE MCP DOCTOR ===
Version        : 0.2.0
Topology Hash  : e1139df61163ffc6
Virtual Screen : (-1080, -57) 3640x1920
  Monitor [0]  : \\.\DISPLAY1 | 2560x1440 @ (0,0) | scale 1.25x | primary=true
  Monitor [1]  : \\.\DISPLAY2 | 1080x1920 @ (-1080,-57) | scale 1.00x | primary=false
GDI Capture    : OK (36 ms)
WinRT OCR      : OK (150 lines, 112 ms)
UIA Deep Tree  : OK (116 nodes, 231 ms)
Clipboard I/O  : OK
```

</details>

---

## 11 MCP Tools

| # | Tool | Description |
| :-: | :--- | :--- |
| 1 | `desktop_observe` | Multi-monitor DPI state, **Compact UIA Tree Diff** (`#id\|role\|label\|x,y,wxh`), automatic **Password Redaction**, optional `include_windows`, and `none` / `roi` PNG / `window` (DWM bounds + `foreground`/`occluded`) / `full` JPEG capture with post-resize **Set-of-Mark (`#node_id`) &amp; `0..1000` grid** (`annotate`). |
| 2 | `desktop_find` | Cross-window hybrid **UIA + WinRT OCR** locator (`scope=active \| window \| all_visible`, `1.5s` total budget, `DWMWA_CLOAKED` filter, IoU+containment dedupe) returning pid+hwnd stable `ref`, `hwnd`, `monitor_index`, `scanned_windows`, `truncated`, and exact physical coordinates in `~56 tokens`. |
| 3 | `desktop_act_batch` | Chains **1–25 steps** (`click_query`, `click_point`, `click_node`, `read_node`, `set_node_value`, `drag`, `move`, `scroll`, `type_text`, `press_key`, `clipboard_paste`, `focus_window`, `wait`, `wait_for`) with `DisplayFrameFence`, batch-level **`coord_space`** (`physical` \| `norm1000` \| `image_px`, strictly bound to latest `ImageFrame` with `stale_frame` guard), modal-safe `WindowFromPoint` hit-test, **6 Background UIA patterns** (`Invoke`, `Toggle`, `SelectionItem`, `ExpandCollapse`, `Scroll`, `RangeValue` + `Text` via `read_node`), **Act → Verify** (`verify`/`expect`/`require_verify`), `auto_settle`, optional **`return_click_roi`** (`160×160` confirmation PNG with `+` at last click), compact default output (`trace=true` for `steps[]`/`logs[]`), and `dry_run`. |
| 4 | `window_manage` | Instant `list`, `active`, `focus` (`AttachThreadInput`), **`launch`** (direct spawn / Start Menu `.lnk` via Win32 `ShellExecuteW` / cached AppsFolder fallback, returning `pid` + `window`), **`close`** (best-effort ~350 ms `window_closed` / `process_exited` check), `minimize`, `maximize`, and cross-monitor `resize_move`. |
| 5 | `clipboard_io` | Direct Win32 UTF-16 clipboard `read` / `write` (full Unicode &amp; TSV spreadsheet pasting in `< 2 ms`). |
| 6 | `desktop_wait_for` | Condition-based polling (`window_contains`, `window_active`, `window_exists`, `uia_text`, `uia_gone`, `uia_stable`, `ocr_text`, `pixel_changed`, `pixel_settled` with `quiet_ms`/`stable_ticks`). |
| 7 | `overlay_draw` | Draws/clears boxes, circles, and crosshairs on a tight-bounded Win32 click-through overlay excluded from capture (`WDA_EXCLUDEFROMCAPTURE`). |
| 8 | `safety_control` | Inspects or resets the **Double-Esc Kill Switch** &amp; **Physical Mouse Takeover** watchdog state. |
| 9 | `sys_process` | Lists Windows processes with live WorkingSet RAM (MB) or terminates a PID (OWASP LLM06 gated). |
| 10 | `sys_fs` | Safe `read`, `list`, `write`, and `delete` with path-traversal protection against system directories. |
| 11 | `sys_shell` | Bounded-timeout PowerShell execution protected by OWASP LLM06 command guardrails. |

<details>
<summary><b>Example Tool Calls (Dry-Run Preview, Background UIA, 0-Screenshot Window Move)</b></summary>

```json
// 1. Preview a multi-step batch safely in amber on screen (zero OS input)
{
  "name": "desktop_act_batch",
  "arguments": {
    "dry_run": true,
    "steps": [
      { "op": "click_point", "x": 237, "y": 300 },
      { "op": "clipboard_paste", "text": "CPU\tCost\r\nR5 5600X\t2770" }
    ]
  }
}

// 2. Interact with a background control without moving the user's mouse
{
  "name": "desktop_act_batch",
  "arguments": {
    "background": true,
    "steps": [
      { "op": "set_node_value", "node_id": 14, "text": "Hello from vantage" },
      { "op": "click_node", "node_id": 15 }
    ]
  }
}

// 3. Move an app from a portrait secondary monitor to the primary 2K display (~300 tokens, 0 screenshots)
{
  "name": "window_manage",
  "arguments": { "action": "resize_move", "target": "0x4024a", "x": 0, "y": 0, "width": 2560, "height": 1390 }
}
```

</details>

---

## What Leaves Your Computer

**`vantage-mcp.exe` makes zero outbound network connections.** It is a pure local stdio MCP server — it only responds to the AI host running on your machine.

| Data Category | Stays 100% Local on Your PC | Returned to Your Chosen MCP Host |
| :--- | :---: | :---: |
| **Raw GDI screen buffers &amp; WinRT OCR processing** | Yes | Never (unless `image_mode` is explicitly `"roi"`, `"window"`, or `"full"`, or `return_click_roi` / `return_image` is enabled) |
| **Password fields (`IsPassword` / credential boxes)** | Blacked out (`#000000`) in RAM | Never — pixels are overwritten before OCR or JPEG/PNG encoding |
| **UIA Accessibility Tree** | Scanned &amp; diffed locally | Compact diff lines only (`~51 tokens` on unchanged/minor-change turns) |
| **Outbound telemetry / crash reports / cloud calls** | **0 bytes** | **0 bytes** |

### Runtime Guardrails ([SECURITY.md](SECURITY.md))
- **Double-Esc Kill Switch (`< 50 ms`) &amp; Physical Input Takeover:** Moving your mouse or tapping `Esc` twice during an active batch immediately halts execution and locks further batches until `safety_control(action="reset")`.
- **Dry-Run Preview (`dry_run=true`):** Validates `DisplayFrameFence` + OWASP rules and paints amber preview boxes on the Win32 overlay without sending any input.
- **OWASP LLM06 Guardrails:** Hard-blocks destructive commands (`format`, `diskpart`, `bcdedit`, `-EncodedCommand`, `iex`) and path-traversal writes/deletes targeting `System32` / `SysWOW64` / `Program Files`; requires `confirm_token="ALLOW_RISKY"` for irreversible operations.

---

## Architecture

```mermaid
flowchart LR
    Host["MCP Host\n(Antigravity / Claude / Cursor)"] <-->|"JSON-RPC 2.0 (stdio)"| MCP["1. MCP Gateway\n(11 Compact Tools)"]
    MCP --> Guard["2. Safety & Takeover\n• OWASP LLM06\n• Double-Esc (<50ms)\n• Physical Watchdog\n• Password Redaction"]
    Guard --> Exec["3. Batch Executor (1–25 steps)\n• DisplayFrameFence\n• Dry-Run & Background UIA\n• Conditional WaitFor"]
    Exec --> Win["4. Windows Native Core\n• Per-Monitor V2 Mixed-DPI\n• GDI Capture + ROI\n• Deep BFS UIA + WinRT OCR\n• Window / Clipboard / SysOps"]
    Guard --> Hud["5. Tight Win32 Overlay\n• Click-Through tiny-skia\n• WDA_EXCLUDEFROMCAPTURE"]
```

---

## How We Test

Every release must pass strict zero-warning compilation (`RUSTFLAGS="-D warnings"`) plus both unit tests and a live **5-Gate Adversarial QA Integration Suite** ([tests/adversarial_qa.rs](tests/adversarial_qa.rs)) executed against the real `vantage-mcp.exe` binary over JSON-RPC stdio:

1. **Gate 1 — State Transitions (`A → B → A`):** Full Unicode/TSV clipboard round-trip &amp; restore, Overlay draw → clear (zero ghosting), Watchdog lock → reset, Compact UIA `full → diff` (`monitors` auto-omitted).
2. **Gate 2 — Multi-Monitor Mixed-DPI:** Live captures across every attached monitor (including negative secondary coordinates) + pixel-exact ROI PNG crops.
3. **Gate 3 — Failure Injection &amp; OWASP Bypass:** Malformed JSON (`-32700` recovery), unknown methods/tools, out-of-bounds `monitor_index`/`roi`, 0-step &amp; 26-step batches, stale `frame_id` strict fence, obfuscated shell aliases (`-EncodedCommand`, `iex`, `rm -r`), and `..\\System32` path traversal.
4. **Gate 4 — Multi-Step Real Lifecycle:** End-to-end file `write → read → blocked delete → confirmed delete → verify gone`, `dry_run` preview &amp; OWASP dry-run block, and pointer-free `background` mode.
5. **Gate 5 — Memory Leak Stress Guard:** 12 consecutive full-screen captures + overlay renders verifying live process RAM stays tightly bounded.

```powershell
# Run full strict test suite on an interactive Windows desktop (unit tests + 5-gate live Adversarial QA)
$env:RUSTFLAGS = "-D warnings"
cargo test --release --all-targets

# Run standalone hostile QA audit script against the built/installed binary
powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\qa_hostile.ps1

# Build optimized single-file release binary (~2.4 MB gnullvm / ~2.8 MB MSVC, LTO fat, stripped)
cargo build --release
```

> **CI vs. Local Live QA:** GitHub Actions (`windows-latest` headless) runs release unit tests, compiles the `adversarial_qa` suite with `-D warnings`, and checks the MSVC binary size ceiling. Full live 5-gate GUI QA (`cargo test --release --all-targets` and `scripts/qa_hostile.ps1`) runs locally on an interactive Windows desktop session before every release.

---

## FAQ

<details>
<summary><b>How is vantage different from OpenAI Skydive and Freefall?</b></summary>

- **OpenAI Skydive** is closed inside the ChatGPT desktop app and streams continuous 5 FPS video (~60k–150k tokens/min).
- **Freefall** is an open-source standalone voice+screen app focused primarily on macOS (Windows is in preview).
- **`vantage`** is a **Windows-first, pure-Rust MCP server** (`2.2 MB`, `13.1 MB RAM`) so *any* AI agent you already use (Antigravity, Claude, Cursor, Windsurf) gets fast, low-token (`-99.4%` UIA diff) GUI + native Windows OS control.

</details>

<details>
<summary><b>Does it work on dual monitors with different DPI scaling (e.g., 2K 125% + vertical 1080p 100%)?</b></summary>

Yes. `vantage` enables `DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2` at process start and maps physical coordinates into Win32 `MOUSEEVENTF_VIRTUALDESK` space, handling negative secondary monitor origins (e.g., `(-1080, -57)`) without cursor drift.

</details>

<details>
<summary><b>How do I immediately stop vantage if an agent makes a mistake?</b></summary>

Press **`Esc` twice within 800 ms** (Double-Esc Kill Switch) or simply **move your mouse / press a key**. Low-level Win32 hooks interrupt the running batch in `< 50 ms` and lock further batches until reset.

</details>

<details>
<summary><b>Can vantage interact with elevated (Run as Administrator) windows?</b></summary>

Windows UIPI blocks non-elevated `SendInput` to elevated windows. If you need to control an Administrator window, launch your MCP host (or `vantage-mcp.exe`) with matching privilege — otherwise `vantage` returns a clear diagnostic error instead of silently failing.

</details>

<details>
<summary><b>Why doesn't vantage capture its own cyan/amber overlay boxes?</b></summary>

The Win32 click-through overlay sets `SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)` so screenshots and OCR never see `vantage`'s own highlight annotations.

</details>

---

## Contributing

Issues and PRs focused on Windows performance, DXGI/WGC capture, accessibility edge cases, and adversarial QA tests are very welcome! Before opening a PR, please verify:

```powershell
$env:RUSTFLAGS = "-D warnings"
cargo test --all-targets
```

---

## Roadmap

- [x] **v0.1** — Pure-Rust MCP server, Per-Monitor V2 Mixed-DPI, BFS 16-level UIA Diff, WinRT OCR, 25-step Batch, OWASP LLM06, Double-Esc Watchdog
- [x] **v0.2.1** — Single-turn `click_query` (2x faster end-to-end), `LLKHF_INJECTED`/`LLMHF_INJECTED` IME filter (fixes Vietnamese IME false interrupts), Skydive-style Double-Esc default session lock
- [x] **v0.3.1** — Truly compact batch default (omits `steps[]`/`logs[]` unless `trace=true` or error), `require_verify` strict toggle, `1.5s` `all_visible` budget with `scanned_windows`/`truncated`, modal-safe popup hit-test, 450ms focus verify (`foreground_denied`), `pid`-bound `ref`, overlap-safe IoU+containment dedupe, `auto_focus=false` default with mandatory re-grounding, fixture-based QA &amp; CI size budget ([CHANGELOG.md](CHANGELOG.md))
- [x] **v0.4.0** — Opt-in **Floating Status Pill** (`--status-pill` / `VANTAGE_STATUS_PILL=1`, GDI + `tiny-skia`, off by default), **6 Background UIA patterns** (`Toggle`, `SelectionItem`, `ExpandCollapse`, `Scroll`, `RangeValue`, `Text` + `read_node`), **Wait/Settle** upgrades (`window_active`, `window_exists`, `uia_gone`, `uia_stable`, `quiet_ms`, `auto_settle`), and in-repo `scripts/qa_hostile.ps1`
- [x] **v0.5.0** — Unified `ImageFrame` coordinate space (`coord_space: norm1000 | image_px` with `stale_frame` guard &amp; out-of-bounds reject), DWM `image_mode="window"` capture (`foreground`/`occluded`), post-resize Set-of-Mark (`#node_id`) &amp; `0..1000` grid (`annotate`, 0 new crates), `include_windows`, closed-loop `return_click_roi` (`160×160` confirmation PNG, cheaper than full screenshots), Start Menu `.lnk` + `ShellExecuteW` + AppsFolder `launch`, and best-effort `close` exit verification
- [ ] **v0.6+** — Packaging (`winget`/`scoop`) &amp; enhanced `doctor`, opt-in Browser CDP module, hardware-accelerated capture spike (`PrintWindow` / WGC)

---

<p align="center">
  MIT License · Built with 🦀 Rust for Windows power users &amp; AI agents.<br/>
  If <code>vantage</code> saves you tokens or beats slow Python desktop MCPs, consider giving it a ⭐!
</p>
