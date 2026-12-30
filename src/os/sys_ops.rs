// Module thao tác hệ thống Hybrid OS: Process, FileSystem, Shell (tất cả qua khóa an toàn OWASP LLM06)
use crate::safety::guard::{
    RiskLevel, assess_fs_write, assess_shell_command, is_confirmed,
};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;
use tokio::process::Command;
use windows_sys::Win32::{
    Foundation::{CloseHandle, INVALID_HANDLE_VALUE},
    System::{
        Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
            TH32CS_SNAPPROCESS,
        },
        ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
        Threading::{
            OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
            PROCESS_VM_READ, TerminateProcess,
        },
    },
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProcessEntry {
    pub pid: u32,
    pub name: String,
    pub memory_mb: f64,
}

/// Liệt kê tiến trình Windows kèm bộ nhớ tiêu thụ (MB)
pub fn list_processes(filter: Option<&str>, limit: usize) -> Result<Vec<ProcessEntry>, String> {
    let filter_l = filter.map(|s| s.trim().to_lowercase()).filter(|s| !s.is_empty());
    let mut out = Vec::new();

    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE || snap.is_null() {
            return Err("CreateToolhelp32Snapshot thất bại".to_string());
        }

        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;

        if Process32FirstW(snap, &mut entry) != 0 {
            loop {
                let len = entry
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(entry.szExeFile.len());
                let name = String::from_utf16_lossy(&entry.szExeFile[..len]);

                let matched = match &filter_l {
                    Some(f) => name.to_lowercase().contains(f) || entry.th32ProcessID.to_string() == *f,
                    None => true,
                };

                if matched {
                    let mut mem_mb = 0.0;
                    let hproc = OpenProcess(
                        PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ,
                        0,
                        entry.th32ProcessID,
                    );
                    if !hproc.is_null() {
                        let mut pmc: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
                        if GetProcessMemoryInfo(
                            hproc,
                            &mut pmc,
                            std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
                        ) != 0
                        {
                            mem_mb = (pmc.WorkingSetSize as f64) / (1024.0 * 1024.0);
                        }
                        CloseHandle(hproc);
                    }

                    out.push(ProcessEntry {
                        pid: entry.th32ProcessID,
                        name,
                        memory_mb: (mem_mb * 10.0).round() / 10.0,
                    });
                }

                if Process32NextW(snap, &mut entry) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snap);
    }

    out.sort_by(|a, b| {
        b.memory_mb
            .partial_cmp(&a.memory_mb)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    out.truncate(limit.clamp(1, 200));
    Ok(out)
}

/// Dừng tiến trình theo PID (yêu cầu confirm_token qua OWASP LLM06)
pub fn kill_process(pid: u32, confirm_token: Option<&str>) -> Result<String, String> {
    if !is_confirmed(confirm_token) {
        return Err(format!(
            "OWASP LLM06: Dừng tiến trình PID {} yêu cầu confirm_token=\"ALLOW_RISKY\"",
            pid
        ));
    }
    unsafe {
        let hproc = OpenProcess(PROCESS_TERMINATE, 0, pid);
        if hproc.is_null() {
            return Err(format!("Không mở được tiến trình PID {} để dừng", pid));
        }
        let ok = TerminateProcess(hproc, 1);
        CloseHandle(hproc);
        if ok == 0 {
            return Err(format!("TerminateProcess thất bại cho PID {}", pid));
        }
    }
    Ok(format!("Đã dừng tiến trình PID {}", pid))
}

/// Đọc/ghi/liệt kê tệp an toàn
pub fn fs_operation(
    action: &str,
    path_str: &str,
    content: Option<&str>,
    confirm_token: Option<&str>,
) -> Result<serde_json::Value, String> {
    let path = Path::new(path_str);
    match action {
        "read" => {
            let text = fs::read_to_string(path)
                .map_err(|e| format!("Không đọc được tệp '{}': {}", path_str, e))?;
            let max_chars = 32_000usize;
            let truncated = text.chars().count() > max_chars;
            let body: String = text.chars().take(max_chars).collect();
            Ok(serde_json::json!({
                "path": path_str,
                "truncated": truncated,
                "content": body
            }))
        }
        "list" => {
            let entries = fs::read_dir(path)
                .map_err(|e| format!("Không liệt kê được thư mục '{}': {}", path_str, e))?;
            let mut items = Vec::new();
            for entry in entries.flatten().take(200) {
                let meta = entry.metadata().ok();
                items.push(serde_json::json!({
                    "name": entry.file_name().to_string_lossy(),
                    "is_dir": meta.as_ref().map(|m| m.is_dir()).unwrap_or(false),
                    "size_bytes": meta.as_ref().map(|m| m.len()).unwrap_or(0),
                }));
            }
            Ok(serde_json::json!({ "path": path_str, "items": items }))
        }
        "write" => {
            let verdict = assess_fs_write(path_str);
            if verdict.level == RiskLevel::Blocked {
                return Err(verdict.reason.unwrap_or_else(|| "Bị chặn bởi OWASP".to_string()));
            }
            if let Some(parent) = path.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let data = content.unwrap_or("");
            fs::write(path, data)
                .map_err(|e| format!("Không ghi được tệp '{}': {}", path_str, e))?;
            Ok(serde_json::json!({ "path": path_str, "written_bytes": data.len() }))
        }
        "delete" => {
            let verdict = assess_fs_write(path_str);
            if verdict.level == RiskLevel::Blocked {
                return Err(verdict.reason.unwrap_or_else(|| "Bị chặn bởi OWASP".to_string()));
            }
            if !is_confirmed(confirm_token) {
                return Err(format!(
                    "OWASP LLM06: Xóa '{}' yêu cầu confirm_token=\"ALLOW_RISKY\"",
                    path_str
                ));
            }
            if path.is_dir() {
                fs::remove_dir_all(path).map_err(|e| e.to_string())?;
            } else {
                fs::remove_file(path).map_err(|e| e.to_string())?;
            }
            Ok(serde_json::json!({ "deleted": path_str }))
        }
        _ => Err(format!("Hành động sys_fs không hỗ trợ: '{}'", action)),
    }
}

/// Chạy lệnh PowerShell có giới hạn timeout và kiểm duyệt OWASP LLM06
pub async fn run_shell(
    command: &str,
    timeout_ms: u64,
    confirm_token: Option<&str>,
) -> Result<serde_json::Value, String> {
    let verdict = assess_shell_command(command);
    match verdict.level {
        RiskLevel::Blocked => {
            return Err(verdict.reason.unwrap_or_else(|| "Lệnh bị chặn cứng".to_string()));
        }
        RiskLevel::ConfirmRequired if !is_confirmed(confirm_token) => {
            return Err(verdict
                .reason
                .unwrap_or_else(|| "Lệnh yêu cầu confirm_token".to_string()));
        }
        _ => {}
    }

    let mut cmd = Command::new("powershell");
    cmd.args(["-NoProfile", "-NonInteractive", "-Command", command])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let child = cmd
        .spawn()
        .map_err(|e| format!("Không khởi chạy được PowerShell: {}", e))?;

    let limit = Duration::from_millis(timeout_ms.clamp(500, 30_000));
    match tokio::time::timeout(limit, child.wait_with_output()).await {
        Ok(Ok(out)) => {
            let stdout = String::from_utf8_lossy(&out.stdout);
            let stderr = String::from_utf8_lossy(&out.stderr);
            Ok(serde_json::json!({
                "exit_code": out.status.code().unwrap_or(-1),
                "stdout": stdout.chars().take(16_000).collect::<String>(),
                "stderr": stderr.chars().take(8_000).collect::<String>(),
            }))
        }
        Ok(Err(e)) => Err(format!("Lỗi chạy lệnh: {}", e)),
        Err(_) => Err(format!("Lệnh PowerShell vượt quá giới hạn {}ms", limit.as_millis())),
    }
}
