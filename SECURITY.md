# Security Policy — vantage

**vantage** is built with safety-first runtime guardrails for autonomous desktop control on Windows.

## Built-in Protections

1. **Double-Esc Hardware Kill Switch (< 50 ms):** Pressing `Esc` twice within 800 ms during an active batch immediately aborts execution and locks subsequent batches until explicitly reset via `safety_control(action="reset")`.
2. **Physical Input Takeover:** Moving the physical mouse or pressing a physical key during an active batch immediately interrupts execution so the human always wins control.
3. **Password Field Redaction (`redact_passwords=true` by default):** UIA detects `IsPassword` and sensitive credential inputs and paints solid black (`#000000`) over those pixel regions *before* running OCR or encoding JPEG/PNG images.
4. **OWASP LLM06 Guardrails:**
   - Hard-blocks destructive commands (`format`, `diskpart`, `bcdedit`, `vssadmin delete shadows`, `reg delete hklm`, `-EncodedCommand`, `iex`, `Invoke-Expression`, and path-traversal writes/deletes targeting `C:\Windows\System32`, `SysWOW64`, `Program Files`).
   - Requires an explicit `confirm_token="ALLOW_RISKY"` for irreversible actions (file deletion, process termination, payment/permanent-delete UI buttons).
5. **Dry-Run Mode (`dry_run=true`):** Validates DisplayFrameFence + OWASP rules and previews target shapes in amber on the Win32 overlay without sending any OS input.
6. **Zero Telemetry & Local Execution:** `vantage-mcp.exe` makes zero outbound network calls.

## Reporting a Vulnerability

Please open a private Security Advisory on [GitHub](https://github.com/nhuonggvn/vantage/security/advisories) rather than posting exploits publicly.
