# Changelog

All notable changes to `vantage` are documented in this file.

## [0.5.0] - 2026-12-31

### Added
- **Unified Image Coordinate Space (`coord_space: "norm1000" | "image_px"`):** Batch-level coordinate space bound strictly to the latest `ImageFrame` (`frame_id`). Automatically maps normalized `0..1000` (Gemini-native) or delivered image pixels back to exact physical multi-monitor coordinates with zero 2K/DPI resize drift, rejects out-of-bounds coordinates (no silent clamping), and returns `stale_frame` whenever invalidated by a newer image-less observe, `window_manage` state change, or in-batch `focus_window`/`wait_for` window switch.
- **Window-Only Capture (`image_mode: "window"`) & `include_windows`:** Crops strictly to the active or `target_window` DWM extended frame bounds (rejects minimized windows cleanly, reports `foreground` and `occluded` without stealing focus). Optional `include_windows: true` (`default: false`) includes top visible windows (`hwnd_hex|app|title`).
- **Post-Resize Set-of-Mark (`#node_id`) & `0..1000` Grid (`annotate`):** Pure-Rust RGBA annotation with an embedded 5×7 bitmap font (0 new crates) executed *after* password redaction, OCR, and resize (keeping `pixel_hash` clean and labels sharp at delivered resolution). Labels use real UIA `#node_id` values and skip password/tiny nodes; `auto` on `window`/`full` draws both marks and a sparse `0..1000` grid + current cursor dot, while `roi` defaults to `none`.
- **Closed-Loop Confirmation ROI (`return_click_roi`):** Optional `160×160` PNG around the last click point (clamped to screen bounds with `+` drawn at the exact relative click coordinate, password-redacted, tagged `coordinate_frame: false` + `observe_frame_id`, returned on `completed` and `verify_failed` without overwriting the active `ImageFrame`) — far cheaper than re-sending a full screenshot.
- **Smart Start Menu & AppsFolder Launch + Verified Close:** `window_manage(action="launch")` replaces `cmd /C start` with direct Win32 `ShellExecuteW` (for URLs, `.lnk`, and `shell:AppsFolder`), fast Start Menu `.lnk` scanning (ambiguous matches return candidates instead of guessing), cached AppsFolder fallback for Store/UWP apps, OWASP injection filtering, null stdio on direct spawn (prevents MCP pipe hangs), and brief post-launch window polling returning `pid` + `window`. `window_manage(action="close")` performs a best-effort ~350 ms check returning `window_closed` and `process_exited`.

## [0.4.0] - 2026-12-31

### Added
- **Opt-In Floating Status Pill (`--status-pill` / `VANTAGE_STATUS_PILL=1`):** Off by default (zero window/thread overhead when disabled). When enabled, displays a DPI-aware click-through Win32 status pill (`Acting...`, `Dry-Run`, `Locked (Double-Esc)`) rendered via `tiny-skia` + GDI premultiplied alpha text (0 new crates), excluded from capture (`WDA_EXCLUDEFROMCAPTURE`), never steals focus or cursor, and stays at ~0% idle CPU.
- **6 Background UIA Patterns & `read_node`:** Expanded background UIA worker beyond `Invoke`/`Value` to support `TogglePattern`, `SelectionItemPattern`, `ExpandCollapsePattern`, `ScrollPattern`, `RangeValuePattern`, and `TextPattern` directly on background windows (even when occluded, without moving the mouse or changing foreground):
  - `click_node` supports explicit `uia_action` (`auto` | `invoke` | `toggle` | `select` | `expand` | `collapse` | `scroll`) and `target_window`; explicit patterns never silently fall back to mouse clicks.
  - `set_node_value` tries `ValuePattern`, then `RangeValuePattern` (clamped to `[min, max]`), before optional input fallback.
  - `scroll` supports `node_id`/`ref`/`target` via `ScrollPattern` in background mode.
  - New `read_node` batch op returns text/value (`TextPattern` -> `ValuePattern` -> `RangeValuePattern` -> `Name`), `toggle_state`, `selected`, `expand_state`, `range`, and supported `patterns` (password fields are redacted to `[PASSWORD]`).
- **Wait & Settle Upgrades:** Added `window_active`, `window_exists`, `uia_gone`, and `uia_stable` to `desktop_wait_for` + `quiet_ms`/`stable_ticks` support for `pixel_settled`/`uia_stable`, plus opt-in `auto_settle` (`default: false`) on `desktop_act_batch` (records `settled: true/false` in trace without failing on timeout).
- **In-Repo Hostile QA & WinForms Fixture Suite:** Added `scripts/qa_hostile.ps1` and WinForms background UIA + Status Pill integration tests in `tests/adversarial_qa.rs`.

### Changed
- Clarified README binary sizes (`~2.4 MB` gnullvm release / `~2.8 MB` MSVC) and RAM (`~13 MB` idle / `~37 MB` peak), plus CI vs. local live 5-gate QA scope.
- Kept `auto_focus=false`, `trace=false`, `require_verify=false`, and `auto_settle=false` defaults intact, with `tools/list` strictly `< 12,000 bytes`.

## [0.3.1] - 2026-12-31

### Added
- **Compact Batch Trace (`trace` opt-in):** `desktop_act_batch` omits `steps[]`, `logs[]`, and `null` error fields on success by default to maximize token savings; pass `trace: true` to inspect per-step timing and logs (errors, `dry_run`, `occluded`, `ambiguous`, `foreground_denied`, and `verify_failed` always include full details).
- **Strict Verification Toggle (`require_verify`):** `require_verify: false` (default) keeps `status: "completed"` with `verified: true/false/null`; set `require_verify: true` to auto-enable verification and return `status: "verify_failed"` whenever there is no positive verification proof (`verified != true`).
- **Cross-Window Deadline & Telemetry:** `desktop_find(scope="all_visible")` enforces a 1.5s budget before each window scan, skips OCR fallback when remaining budget is `<220ms`, excludes `vantage-mcp`'s own PID, stops early on exact UIA match (`score >= 95`), and returns `scanned_windows` and `truncated`.
- **PID-Bound Stable Refs:** `ref_<hash>` now hashes `pid + hwnd + role + name + automation_id + occurrence` to invalidate stale refs if Windows reuses an `HWND`.
- **Modal-Safe Hit-Test & `foreground_denied`:** `WindowFromPoint` allows non-modal owned popups/menus/tooltips (`#32768`, `ComboLBox`, `tooltips_class32`, borderless owned popups) while still blocking clicks through same-PID modal dialogs (`#32770` or captioned dialogs). `focus_window` retries up to 450ms and returns `foreground_denied` if Windows rejects activation.
- **IoU + Containment Dedupe:** Merges duplicate UIA/OCR matches using `IoU >= 0.70`, `containment >= 0.80` with text similarity, or close centers (`<=24x20px`) only when bounds overlap or text matches (`>=75`), preventing false merges of adjacent toolbar icons before ambiguity evaluation (margin `< 5` points).
- **Fixture-Based Adversarial QA & Size Budgets:** Local integration tests spawn and clean up real Notepad fixture windows (supporting both Win10 classic and Win11 packaged Notepad) to deterministically test cross-window find, occlusion, compact `trace`, `require_verify`, and `tools/list < 12 KB` budget; Windows CI runs release unit tests, compiles the QA suite, and enforces release binary size limits (warn `> 2.50 MiB`, fail `> 2.60 MiB`).

### Changed
- `click_query.auto_focus` now defaults to `false` in both schema and parser; when enabled, `click_query` focuses and **must** re-ground coordinates on the exact target `hwnd`/`pid` before clicking (aborts cleanly instead of clicking stale coordinates if re-grounding fails).
- Compacted `tools/list` schema descriptions to stay comfortably under 12 KB while keeping full flat `Step` properties and MCP tool annotations.

## [0.3.0] - 2026-12-30

### Added
- Cross-window `desktop_find` / `click_query` (`scope: active | window | all_visible`), stable element `ref` with `auto_rescan`, `WindowFromPoint` occlusion hit-test, `virtual_bounds` clamp, Act -> Verify loop, per-step reports, detailed `steps` schema, and MCP tool annotations.

## [0.2.1] - 2026-12-30

### Added
- Single-turn `click_query`, `LLKHF_INJECTED` / `LLMHF_INJECTED` IME filter, and Skydive-style Double-Esc default session lock.

## [0.2.0] - 2026-12-30

### Added
- Pixel-level password blackout, Dry-Run amber overlay preview, Background UIA mode (`InvokePattern` / `ValuePattern`), and Compact UIA schema (`-99.4%` diff tokens).
