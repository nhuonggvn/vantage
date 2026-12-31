// Định nghĩa JSON Schema phẳng, cô đọng (<12KB) + MCP Tool Annotations cho 11 Tools của vantage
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
        "description": "Observe desktop: frame_id, active window, multi-monitor DPI, Pruned UIA Tree (diff/full), password redaction, and optional none/full/window/roi image with SoM (#node_id) & 0..1000 grid.",
        "annotations": {
            "title": "Observe Desktop & UIA",
            "readOnlyHint": true,
            "destructiveHint": false,
            "idempotentHint": true,
            "openWorldHint": false
        },
        "inputSchema": {
            "type": "object",
            "properties": {
                "monitor_index": { "type": "integer", "minimum": 0 },
                "image_mode": { "type": "string", "enum": ["none", "full", "window", "roi"], "default": "none" },
                "target_window": { "type": "string", "description": "Window selector for image_mode='window'." },
                "annotate": { "type": "string", "enum": ["none", "auto", "marks", "grid", "both"], "description": "Overlay: auto (marks+grid) for window/full, none for roi." },
                "include_windows": { "type": "boolean", "default": false, "description": "Include top visible windows." },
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
                "max_edge": { "type": "integer", "default": 1920 },
                "jpeg_quality": { "type": "integer", "default": 82, "minimum": 35, "maximum": 95 },
                "uia_mode": { "type": "string", "enum": ["diff", "full", "none"], "default": "diff" },
                "max_nodes": { "type": "integer", "default": 180, "minimum": 10, "maximum": 500 },
                "include_ocr": { "type": "boolean", "default": false },
                "compact": { "type": "boolean", "default": true, "description": "Compact #id|role|label|x,y,wxh lines and omit unchanged monitors." },
                "redact_passwords": { "type": "boolean", "default": true }
            }
        }
    })
}

fn tool_desktop_find() -> Value {
    json!({
        "name": "desktop_find",
        "description": "Hybrid UIA + WinRT OCR locator across active/window/all_visible scopes (1.5s budget, early-exit on exact UIA match >=95). Returns ref, node_id, hwnd, monitor_index, scanned_windows, truncated.",
        "annotations": {
            "title": "Find UI Element",
            "readOnlyHint": true,
            "destructiveHint": false,
            "idempotentHint": true,
            "openWorldHint": false
        },
        "inputSchema": {
            "type": "object",
            "properties": {
                "query": { "type": "string" },
                "role": { "type": "string" },
                "scope": { "type": "string", "enum": ["active", "window", "all_visible"], "default": "active" },
                "target_window": { "type": "string", "description": "Title/process/PID/hex HWND for scope='window'." },
                "max_windows": { "type": "integer", "default": 8, "minimum": 1, "maximum": 15 },
                "use_ocr": { "type": "boolean", "default": true },
                "monitor_index": { "type": "integer", "minimum": 0 },
                "highlight": { "type": "boolean", "default": true }
            },
            "required": ["query"]
        }
    })
}

fn step_item_properties() -> Value {
    let mut map = serde_json::Map::new();
    let part1 = json!({
        "op": {
            "type": "string",
            "enum": [
                "click_point", "click_node", "read_node", "click_query", "set_node_value",
                "move", "drag", "scroll", "type_text", "press_key",
                "clipboard_paste", "focus_window", "wait", "wait_for"
            ]
        },
        "x": { "type": "number" },
        "y": { "type": "number" },
        "from_x": { "type": "number" },
        "from_y": { "type": "number" },
        "to_x": { "type": "number" },
        "to_y": { "type": "number" },
        "normalized": { "type": "boolean", "default": false },
        "monitor_index": { "type": "integer", "minimum": 0 },
        "button": { "type": "string", "enum": ["left", "right", "middle"], "default": "left" },
        "count": { "type": "integer", "minimum": 1, "maximum": 3, "default": 1 },
        "steps": { "type": "integer", "minimum": 6, "maximum": 40 },
        "delta": { "type": "integer" },
        "node_id": { "type": "integer" },
        "ref": { "type": "string", "description": "Stable pid+hwnd ref_xxx from desktop_find." },
        "target": { "description": "Window selector (focus_window/wait_for) or {role,name,index} (click_node/read_node/set_node_value/scroll)." },
        "uia_action": { "type": "string", "enum": ["auto", "invoke", "toggle", "select", "expand", "collapse", "scroll"], "default": "auto" },
        "anchor": { "type": "string", "enum": ["center", "left", "right", "top", "bottom"], "default": "center" }
    });
    let part2 = json!({
        "auto_rescan": { "type": "boolean", "default": true },
        "prefer_invoke": { "type": "boolean", "default": false },
        "fallback_to_input": { "type": "boolean", "default": false },
        "query": { "type": "string" },
        "role": { "type": "string" },
        "scope": { "type": "string", "enum": ["active", "window", "all_visible"], "default": "active" },
        "target_window": { "type": "string" },
        "auto_focus": { "type": "boolean", "default": false, "description": "Focus & re-ground background match before click (changes foreground)." },
        "use_ocr": { "type": "boolean", "default": true },
        "min_score": { "type": "integer", "default": 70, "minimum": 1, "maximum": 100 },
        "allow_ambiguous": { "type": "boolean", "default": false },
        "retries": { "type": "integer", "default": 0, "minimum": 0, "maximum": 3 },
        "check_occlusion": { "type": "boolean" },
        "target_label": { "type": "string" },
        "text": { "type": "string" },
        "chord": { "type": "array", "items": { "type": "string" }, "description": "Key array for press_key, e.g. [\"Ctrl\",\"v\"]." },
        "ms": { "type": "integer", "minimum": 1, "maximum": 5000 },
        "condition": { "type": "string", "enum": ["window_contains", "window_active", "window_exists", "uia_text", "uia_gone", "uia_stable", "ocr_text", "pixel_changed", "pixel_settled"] },
        "timeout_ms": { "type": "integer", "default": 3000 },
        "quiet_ms": { "type": "integer", "minimum": 60, "maximum": 5000 },
        "stable_ticks": { "type": "integer", "minimum": 2, "maximum": 10 }
    });
    if let Value::Object(m1) = part1 {
        map.extend(m1);
    }
    if let Value::Object(m2) = part2 {
        map.extend(m2);
    }
    Value::Object(map)
}

fn tool_desktop_act_batch() -> Value {
    json!({
        "name": "desktop_act_batch",
        "description": "Execute 1-25 desktop steps with FrameFence, WindowFromPoint occlusion guard, Act->Verify, dry_run, background UIA, Double-Esc & OWASP LLM06. Compact by default; set trace=true for full steps[].",
        "annotations": {
            "title": "Execute Desktop Batch",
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
                    "description": "Ops: click_point{x,y} | click_node{node_id?|ref?|target?,uia_action?,target_window?} | read_node{node_id?|ref?|target?,target_window?} | click_query{query,scope?,auto_focus?} | set_node_value{node_id?|ref?|target?,text} | move{x,y} | drag{from_x,from_y,to_x,to_y} | scroll{x?,y?,node_id?|ref?,delta} | type_text{text} | press_key{chord:string[]} | clipboard_paste{text} | focus_window{target} | wait{ms} | wait_for{condition,target?,quiet_ms?}.",
                    "items": {
                        "type": "object",
                        "required": ["op"],
                        "properties": step_item_properties()
                    }
                },
                "frame_id": { "type": "integer", "description": "Must match latest image frame if coord_space!='physical'." },
                "coord_space": { "type": "string", "enum": ["physical", "norm1000", "image_px"], "default": "physical", "description": "Coords: physical, 0..1000 on frame, or image px." },
                "fence_mode": { "type": "string", "enum": ["relaxed", "strict"], "default": "relaxed" },
                "verify": { "type": "boolean", "default": false, "description": "Enable post-action verification (returns verified: true/false)." },
                "require_verify": { "type": "boolean", "default": false, "description": "If true and verified!=true, return status='verify_failed'." },
                "auto_settle": { "type": "boolean", "default": false, "description": "Briefly wait for UIA/pixel settle after click/type/key (sets settled in trace, never fails on timeout)." },
                "trace": { "type": "boolean", "default": false, "description": "Include per-step steps[] & logs[] on success (always included on error)." },
                "expect": {
                    "type": "object",
                    "properties": {
                        "uia_changed": { "type": "boolean" },
                        "pixel_changed": { "type": "boolean" },
                        "text_appeared": { "type": "string" },
                        "window_title_contains": { "type": "string" }
                    }
                },
                "highlight": { "type": "boolean", "default": true },
                "dry_run": { "type": "boolean", "default": false },
                "background": { "type": "boolean", "default": false },
                "abort_on_mouse_move": { "type": "boolean", "default": false },
                "return_image": { "type": "boolean", "default": false },
                "return_click_roi": { "type": "boolean", "default": false, "description": "Return 160x160 PNG '+' at last click." },
                "monitor_index": { "type": "integer", "minimum": 0 },
                "confirm_token": { "type": "string", "description": "Pass \"ALLOW_RISKY\" after user confirmation." }
            },
            "required": ["steps"]
        }
    })
}

fn tool_window_manage() -> Value {
    json!({
        "name": "window_manage",
        "description": "Manage Windows windows: list, active, focus (450ms), launch (Start Menu name/exe/URL), close (best-effort exit check), minimize, maximize, resize_move.",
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
                "target": { "type": "string", "description": "App name/path/URL (launch) or title/process/PID/HWND." },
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
        "description": "Read/write UTF-16 Unicode or TSV text directly via Win32 Clipboard (<2ms).",
        "annotations": {
            "title": "Clipboard I/O",
            "readOnlyHint": false,
            "destructiveHint": false,
            "idempotentHint": true,
            "openWorldHint": false
        },
        "inputSchema": {
            "type": "object",
            "properties": {
                "action": { "type": "string", "enum": ["read", "write"] },
                "text": { "type": "string" }
            },
            "required": ["action"]
        }
    })
}

fn tool_desktop_wait_for() -> Value {
    json!({
        "name": "desktop_wait_for",
        "description": "Poll until window_contains/active/exists, uia_text/gone/stable, ocr_text, or pixel_changed/settled.",
        "annotations": {
            "title": "Wait For Condition",
            "readOnlyHint": true,
            "destructiveHint": false,
            "idempotentHint": true,
            "openWorldHint": false
        },
        "inputSchema": {
            "type": "object",
            "properties": {
                "condition": { "type": "string", "enum": ["window_contains", "window_active", "window_exists", "uia_text", "uia_gone", "uia_stable", "ocr_text", "pixel_changed", "pixel_settled"] },
                "target": { "type": "string" },
                "timeout_ms": { "type": "integer", "default": 4000, "minimum": 100, "maximum": 15000 },
                "poll_ms": { "type": "integer", "default": 100, "minimum": 40, "maximum": 500 },
                "quiet_ms": { "type": "integer", "minimum": 60, "maximum": 5000 },
                "stable_ticks": { "type": "integer", "minimum": 2, "maximum": 10 },
                "monitor_index": { "type": "integer", "minimum": 0 }
            },
            "required": ["condition"]
        }
    })
}

fn tool_overlay_draw() -> Value {
    json!({
        "name": "overlay_draw",
        "description": "Draw or clear box/circle/crosshair annotations on click-through Win32 Overlay (capture-excluded).",
        "annotations": {
            "title": "Draw Overlay",
            "readOnlyHint": false,
            "destructiveHint": false,
            "idempotentHint": true,
            "openWorldHint": false
        },
        "inputSchema": {
            "type": "object",
            "properties": {
                "shapes": { "type": "array", "items": { "type": "object" } },
                "ttl_ms": { "type": "integer", "default": 2500 }
            },
            "required": ["shapes"]
        }
    })
}

fn tool_safety_control() -> Value {
    json!({
        "name": "safety_control",
        "description": "Inspect or reset Double-Esc Kill Switch and physical takeover watchdog.",
        "annotations": {
            "title": "Safety Watchdog",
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
        "description": "List Windows processes with RAM (MB) or kill by PID (OWASP LLM06 gated).",
        "annotations": {
            "title": "Manage Processes",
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
        "description": "Read, list, write, or delete local files with OWASP system-dir protection.",
        "annotations": {
            "title": "Filesystem Operations",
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
        "description": "Run timeout-bounded PowerShell command guarded by OWASP LLM06 rules.",
        "annotations": {
            "title": "Guarded PowerShell",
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
