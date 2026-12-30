param(
    [string]$ExePath = ''
)

$ErrorActionPreference = 'Stop'

if ([string]::IsNullOrWhiteSpace($ExePath)) {
    $repoBin = Join-Path $PSScriptRoot '..\target\release\vantage-mcp.exe'
    $installedBin = Join-Path $env:LOCALAPPDATA 'Programs\Vantage\vantage-mcp.exe'
    if (Test-Path $repoBin) {
        $ExePath = (Resolve-Path $repoBin).Path
    } elseif (Test-Path $installedBin) {
        $ExePath = $installedBin
    } else {
        throw "Could not locate vantage-mcp.exe. Pass -ExePath or run 'cargo build --release' first."
    }
}

$passed = 0
$failed = 0
$findings = New-Object System.Collections.Generic.List[string]

function Assert-True($cond, $name, $detail = '') {
    if ($cond) {
        $script:passed++
        Write-Host "[PASS] $name"
    } else {
        $script:failed++
        $msg = "[FAIL] $name :: $detail"
        Write-Host $msg
        $script:findings.Add($msg)
    }
}

$psi = New-Object System.Diagnostics.ProcessStartInfo
$psi.FileName = $ExePath
$psi.Arguments = 'serve'
$psi.RedirectStandardInput = $true
$psi.RedirectStandardOutput = $true
$psi.RedirectStandardError = $true
$psi.UseShellExecute = $false
$psi.StandardOutputEncoding = [System.Text.Encoding]::UTF8

$proc = [System.Diagnostics.Process]::Start($psi)
$reqId = 0
$np1 = $null
$np2 = $null
$origClip = ''

function Send-Rpc($method, $paramsObj) {
    $script:reqId++
    $payload = @{ jsonrpc = '2.0'; id = $script:reqId; method = $method; params = $paramsObj } | ConvertTo-Json -Depth 12 -Compress
    $proc.StandardInput.WriteLine($payload)
    $proc.StandardInput.Flush()
    $line = $proc.StandardOutput.ReadLine()
    if ($null -eq $line) { throw "MCP server exited unexpectedly on $method" }
    return ($line | ConvertFrom-Json)
}

function Call-Tool($name, $argsObj) {
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    $resp = Send-Rpc 'tools/call' @{ name = $name; arguments = $argsObj }
    $sw.Stop()
    $isErr = [bool]$resp.result.isError
    $rawText = $resp.result.content[0].text
    $parsed = $null
    try { $parsed = $rawText | ConvertFrom-Json } catch { $parsed = @{ raw = $rawText } }
    return @{ isErr = $isErr; data = $parsed; raw = $rawText; ms = $sw.ElapsedMilliseconds }
}

try {
    # Lưu clipboard gốc để khôi phục nguyên trạng ở cuối
    $c0 = Call-Tool 'clipboard_io' @{ action = 'read' }
    if (-not $c0.isErr) { $origClip = [string]$c0.data.text }

    # --- GATE 1: State Transition Round-Trips (A -> B -> A) ---
    $init = Send-Rpc 'initialize' @{ protocolVersion = '2024-11-05'; capabilities = @{}; clientInfo = @{ name = 'hostile-qa'; version = '1.0' } }
    Assert-True ($init.result.serverInfo.name -eq 'vantage-mcp') 'G1.0 MCP initialize returns vantage-mcp' "got $($init.result.serverInfo.name)"

    $listResp = Send-Rpc 'tools/list' @{}
    $listBytes = ($listResp.result | ConvertTo-Json -Depth 16 -Compress).Length
    Assert-True ($listBytes -lt 12000) "G1.0b tools/list schema within 12 KB budget ($listBytes bytes)"

    # Compact -> Diff -> Non-Compact -> Compact round-trip
    $o1 = Call-Tool 'desktop_observe' @{ image_mode = 'none'; uia_mode = 'full'; compact = $true }
    $o2 = Call-Tool 'desktop_observe' @{ image_mode = 'none'; uia_mode = 'diff'; compact = $true }
    $o3 = Call-Tool 'desktop_observe' @{ image_mode = 'none'; uia_mode = 'full'; compact = $false }
    $o4 = Call-Tool 'desktop_observe' @{ image_mode = 'none'; uia_mode = 'diff'; compact = $true }
    Assert-True ((-not $o1.isErr) -and ($null -ne $o1.data.monitors)) 'G1.1 First compact observe includes monitors'
    Assert-True ((-not $o2.isErr) -and ($null -eq $o2.data.monitors)) 'G1.2 Second compact observe omits unchanged monitors'
    Assert-True ((-not $o3.isErr) -and ($null -ne $o3.data.monitors) -and ($null -ne $o3.data.active_window)) 'G1.3 Non-compact observe returns full schema'
    Assert-True ((-not $o4.isErr) -and ($null -eq $o4.data.monitors) -and ($o4.data.uia.mode -eq 'diff')) 'G1.4 Return to compact diff omits monitors cleanly'

    # Trace toggle round-trip: false -> true -> false
    $t1 = Call-Tool 'desktop_act_batch' @{ highlight = $false; trace = $false; steps = @(@{ op = 'wait'; ms = 5 }) }
    $t2 = Call-Tool 'desktop_act_batch' @{ highlight = $false; trace = $true; steps = @(@{ op = 'wait'; ms = 5 }) }
    $t3 = Call-Tool 'desktop_act_batch' @{ highlight = $false; trace = $false; steps = @(@{ op = 'wait'; ms = 5 }) }
    Assert-True (($null -eq $t1.data.steps) -and ($null -eq $t1.data.logs)) 'G1.5 trace=false omits steps & logs' $t1.raw
    Assert-True (($null -ne $t2.data.steps) -and ($null -ne $t2.data.logs)) 'G1.6 trace=true includes steps & logs' $t2.raw
    Assert-True (($null -eq $t3.data.steps) -and ($null -eq $t3.data.logs)) 'G1.7 trace=false after true still omits steps & logs' $t3.raw

    # --- GATE 2: Cross-Feature & Sibling Regressions ---
    $np1 = Start-Process -FilePath 'notepad.exe' -PassThru
    Start-Sleep -Milliseconds 650
    $w1List = Call-Tool 'window_manage' @{ action = 'list'; target = 'notepad' }
    $w1 = $w1List.data.windows | Where-Object { $_.pid -eq $np1.Id } | Select-Object -First 1
    if ($null -eq $w1) { $w1 = $w1List.data.windows | Select-Object -First 1 }
    Assert-True ($null -ne $w1) 'G2.1 Fixture Notepad #1 appeared'

    $null = Call-Tool 'window_manage' @{ action = 'resize_move'; target = $w1.hwnd_hex; x = 160; y = 160; width = 440; height = 320 }
    $null = Call-Tool 'window_manage' @{ action = 'focus'; target = $w1.hwnd_hex }
    $obsBase = Call-Tool 'desktop_observe' @{ image_mode = 'none'; uia_mode = 'full'; compact = $true }
    $baseFrameId = $obsBase.data.frame_id

    # all_visible không được làm hỏng SessionSnapshot / frame_id của active window
    $findAll = Call-Tool 'desktop_find' @{ query = 'Notepad'; scope = 'all_visible'; use_ocr = $false; highlight = $false }
    Assert-True ((-not $findAll.isErr) -and ($findAll.data.count -ge 1) -and ($findAll.data.scanned_windows -ge 1)) 'G2.2 all_visible finds Notepad and reports scanned_windows' $findAll.raw
    $strictAfterFind = Call-Tool 'desktop_act_batch' @{ frame_id = $baseFrameId; fence_mode = 'strict'; highlight = $false; steps = @(@{ op = 'wait'; ms = 5 }) }
    Assert-True ((-not $strictAfterFind.isErr) -and ($strictAfterFind.data.status -eq 'completed')) 'G2.3 all_visible did not corrupt active frame_id / DisplayFrameFence' $strictAfterFind.raw

    # Spawn Notepad #2 chồng đúng tọa độ Notepad #1 để kiểm chứng occlusion
    $np2 = Start-Process -FilePath 'notepad.exe' -PassThru
    Start-Sleep -Milliseconds 650
    $w2List = Call-Tool 'window_manage' @{ action = 'list'; target = 'notepad' }
    $w2 = $w2List.data.windows | Where-Object { $_.pid -eq $np2.Id } | Select-Object -First 1
    if ($null -eq $w2) { $w2 = $w2List.data.windows | Where-Object { $_.hwnd_hex -ne $w1.hwnd_hex } | Select-Object -First 1 }
    Assert-True ($null -ne $w2) 'G2.4 Fixture Notepad #2 appeared'

    $null = Call-Tool 'window_manage' @{ action = 'resize_move'; target = $w2.hwnd_hex; x = 160; y = 160; width = 440; height = 320 }
    $null = Call-Tool 'window_manage' @{ action = 'focus'; target = $w2.hwnd_hex }

    $occ = Call-Tool 'desktop_act_batch' @{
        frame_id = $baseFrameId
        fence_mode = 'relaxed'
        highlight = $false
        steps = @(@{ op = 'click_point'; x = 350; y = 300; check_occlusion = $true })
    }
    Assert-True ($occ.isErr -and ($occ.data.status -eq 'occluded') -and ($occ.data.occluded_by.hwnd_hex -eq $w2.hwnd_hex)) 'G2.5 WindowFromPoint blocks click through occluding Notepad #2' $occ.raw

    $rvSilent = Call-Tool 'desktop_act_batch' @{ require_verify = $true; highlight = $false; steps = @(@{ op = 'wait'; ms = 5 }) }
    Assert-True ($rvSilent.isErr -and ($rvSilent.data.status -eq 'verify_failed') -and ($rvSilent.data.verified -eq $false)) 'G2.6 require_verify=true without expect returns verify_failed' $rvSilent.raw

    $rvPass = Call-Tool 'desktop_act_batch' @{
        require_verify = $true
        highlight = $false
        expect = @{ window_title_contains = 'Notepad' }
        steps = @(@{ op = 'wait'; ms = 5 })
    }
    Assert-True ((-not $rvPass.isErr) -and ($rvPass.data.status -eq 'completed') -and ($rvPass.data.verified -eq $true)) 'G2.7 require_verify=true with satisfied expect passes' $rvPass.raw

    # --- GATE 3: Hostile Failure Injection & Deadline Stress ---
    $e1 = Call-Tool 'desktop_find' @{ query = 'Save'; scope = 'window'; target_window = '' }
    Assert-True $e1.isErr 'G3.1 scope=window with empty target_window fails cleanly' $e1.raw

    $e2 = Call-Tool 'desktop_act_batch' @{ highlight = $false; steps = @(@{ op = 'click_node' }) }
    Assert-True ($e2.isErr -and ($e2.data.status -eq 'failed') -and ($null -ne $e2.data.next_actions)) 'G3.2 click_node with no node_id/ref/target fails with next_actions' $e2.raw

    $e3 = Call-Tool 'desktop_act_batch' @{ highlight = $false; steps = @(@{ op = 'press_key'; chord = @() }) }
    Assert-True $e3.isErr 'G3.3 press_key with empty chord fails cleanly' $e3.raw

    $e4 = Call-Tool 'desktop_act_batch' @{ highlight = $false; steps = @(@{ op = 'press_key'; chord = @('NON_EXISTENT_KEY_XYZ') }) }
    Assert-True $e4.isErr 'G3.4 press_key with invalid key fails cleanly' $e4.raw

    $e5 = Call-Tool 'desktop_act_batch' @{ highlight = $false; steps = @(@{ op = 'unknown_op_xyz' }) }
    Assert-True $e5.isErr 'G3.5 Unknown batch op fails cleanly' $e5.raw

    $miss = Call-Tool 'desktop_find' @{ query = '__ZZZ_NO_MATCH_HOSTILE_QA_999__'; scope = 'all_visible'; use_ocr = $true; highlight = $false }
    Assert-True ((-not $miss.isErr) -and ($miss.data.count -eq 0) -and ($miss.ms -lt 2500)) "G3.6 all_visible miss+OCR bounded latency ($($miss.ms) ms < 2500 ms)" "ms=$($miss.ms) raw=$($miss.raw)"

    $ping = Send-Rpc 'ping' @{}
    Assert-True ($null -ne $ping.result) 'G3.7 Server responsive to ping after hostile injections'

    # --- GATE 4: Real Multi-Step User Flow on Fixture Notepad ---
    $flow = Call-Tool 'desktop_act_batch' @{
        highlight = $false
        verify = $true
        trace = $true
        steps = @(
            @{ op = 'focus_window'; target = $w2.hwnd_hex },
            @{ op = 'click_point'; x = 350; y = 300; check_occlusion = $true },
            @{ op = 'clipboard_paste'; text = 'Vantage QA Tiếng Việt OK' },
            @{ op = 'wait'; ms = 60 }
        )
    }
    Assert-True ((-not $flow.isErr) -and ($flow.data.status -eq 'completed') -and ($flow.data.completed_steps -eq 4)) 'G4.1 Multi-step focus -> click -> Vietnamese paste on Notepad succeeded' $flow.raw

    # --- GATE 5: RAM & Cleanup Verification ---
    $procInfo = Call-Tool 'sys_process' @{ action = 'list'; filter = 'vantage-mcp' }
    $myProc = $procInfo.data.processes | Where-Object { $_.pid -eq $proc.Id } | Select-Object -First 1
    $ramMb = if ($myProc) { [double]$myProc.memory_mb } else { 999.0 }
    Assert-True ($ramMb -lt 60.0) "G5.1 Live peak RAM healthy ($ramMb MB < 60 MB)"
}
finally {
    try { $null = Call-Tool 'clipboard_io' @{ action = 'write'; text = $origClip } } catch {}
    if ($null -ne $np1) { try { $np1.Kill(); $np1.WaitForExit(2000) | Out-Null } catch {} }
    if ($null -ne $np2) { try { $np2.Kill(); $np2.WaitForExit(2000) | Out-Null } catch {} }
    if ($null -ne $proc -and -not $proc.HasExited) { try { $proc.Kill(); $proc.WaitForExit(2000) | Out-Null } catch {} }
}

$leftoverNp = @(Get-Process -Name 'notepad' -ErrorAction SilentlyContinue | Where-Object { ($np1 -and $_.Id -eq $np1.Id) -or ($np2 -and $_.Id -eq $np2.Id) }).Count
Assert-True ($leftoverNp -eq 0) 'G5.2 Zero leftover fixture Notepad processes'

Write-Host "=== HOSTILE QA SUMMARY ($ExePath): PASSED=$passed FAILED=$failed ==="
if ($failed -gt 0) { exit 1 }
