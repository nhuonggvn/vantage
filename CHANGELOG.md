# Changelog

All notable changes to `vantage` are documented in this file.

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
