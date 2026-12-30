// Giao thức MCP JSON-RPC 2.0 trên stdin/stdout (nhẹ, không xung đột stdout với log)
pub mod router;
pub mod schema;

use router::{AppState, dispatch_tool};
use serde_json::{Value, json};
use std::io::Write;
use tokio::io::{AsyncBufReadExt, BufReader};

const SERVER_INSTRUCTIONS: &str = "vantage MCP v0.3.0: Windows-native hybrid GUI & OS control server. \
Use desktop_find(scope='all_visible') to locate elements across ALL visible windows with stable `ref`, `hwnd`, and `monitor_index`. \
Use desktop_act_batch with op='click_query' (supports scope, auto_focus, ambiguity guard) or `ref` + `verify=true` for 1-turn verified actions with per-step reports and WindowFromPoint occlusion protection. \
desktop_observe defaults to compact=true (3-4x fewer tokens) and redact_passwords=true. \
Skydive-style safety: only Double-Esc locks the session (software/IME injected keys are filtered cleanly).";

pub async fn run_stdio_server() -> Result<(), Box<dyn std::error::Error>> {
    let state = AppState::new();
    let stdin = tokio::io::stdin();
    let mut lines = BufReader::new(stdin).lines();
    let stdout = std::io::stdout();

    while let Some(line) = lines.next_line().await? {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        let msg: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(e) => {
                let err_resp = json!({
                    "jsonrpc": "2.0",
                    "id": Value::Null,
                    "error": { "code": -32700, "message": format!("Parse error: {}", e) }
                });
                write_json_line(&stdout, &err_resp)?;
                continue;
            }
        };

        let method = msg.get("method").and_then(|m| m.as_str()).unwrap_or("");
        let id = msg.get("id").cloned();

        // Thông báo (notification) không có trường id thì không phản hồi
        if id.is_none() {
            continue;
        }
        let req_id = id.unwrap();

        let response = match method {
            "initialize" => {
                let client_proto = msg
                    .pointer("/params/protocolVersion")
                    .and_then(|v| v.as_str())
                    .unwrap_or("2024-11-05");
                json!({
                    "jsonrpc": "2.0",
                    "id": req_id,
                    "result": {
                        "protocolVersion": client_proto,
                        "capabilities": {
                            "tools": { "listChanged": false }
                        },
                        "serverInfo": {
                            "name": "vantage-mcp",
                            "version": env!("CARGO_PKG_VERSION")
                        },
                        "instructions": SERVER_INSTRUCTIONS
                    }
                })
            }
            "ping" => json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "result": {}
            }),
            "tools/list" => json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "result": schema::list_tools_payload()
            }),
            "tools/call" => {
                let tool_name = msg
                    .pointer("/params/name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let tool_args = msg
                    .pointer("/params/arguments")
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                let result = dispatch_tool(state.clone(), tool_name, tool_args).await;
                json!({
                    "jsonrpc": "2.0",
                    "id": req_id,
                    "result": result
                })
            }
            _ => json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "error": {
                    "code": -32601,
                    "message": format!("Method not found: {}", method)
                }
            }),
        };

        write_json_line(&stdout, &response)?;
    }

    Ok(())
}

fn write_json_line(stdout: &std::io::Stdout, value: &Value) -> std::io::Result<()> {
    let mut lock = stdout.lock();
    serde_json::to_writer(&mut lock, value)?;
    lock.write_all(b"\n")?;
    lock.flush()
}
