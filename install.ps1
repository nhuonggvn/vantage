# Trình cài đặt 1 dòng cho vantage-mcp trên Windows x64 (có kiểm tra SHA-256)
$ErrorActionPreference = "Stop"

$repo = "nhuonggvn/vantage"
$assetName = "vantage-mcp-windows-x64.exe"
$checksumName = "SHA256SUMS.txt"
$installDir = Join-Path $env:LOCALAPPDATA "Programs\vantage"
$destExe = Join-Path $installDir "vantage-mcp.exe"

Write-Host "[vantage] Fetching latest release metadata from github.com/$repo ..." -ForegroundColor Cyan
$release = Invoke-RestMethod -Uri "https://api.github.com/repos/$repo/releases/latest" -Headers @{ "User-Agent" = "vantage-installer" }
$tag = $release.tag_name

$binAsset = $release.assets | Where-Object { $_.name -eq $assetName } | Select-Object -First 1
$sumAsset = $release.assets | Where-Object { $_.name -eq $checksumName } | Select-Object -First 1

if (-not $binAsset) {
    throw "Release $tag does not contain asset '$assetName'."
}

$tmpDir = Join-Path ([System.IO.Path]::GetTempPath()) ("vantage-install-" + [guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Force -Path $tmpDir | Out-Null

try {
    $tmpBin = Join-Path $tmpDir $assetName
    Write-Host "[vantage] Downloading $assetName ($tag)..." -ForegroundColor Cyan
    Invoke-WebRequest -Uri $binAsset.browser_download_url -OutFile $tmpBin

    if ($sumAsset) {
        $tmpSum = Join-Path $tmpDir $checksumName
        Invoke-WebRequest -Uri $sumAsset.browser_download_url -OutFile $tmpSum
        $actualHash = (Get-FileHash -Path $tmpBin -Algorithm SHA256).Hash.ToLower()
        $expectedLine = Get-Content $tmpSum | Where-Object { $_ -match [regex]::Escape($assetName) } | Select-Object -First 1
        if (-not $expectedLine) {
            throw "SHA256SUMS.txt does not list $assetName."
        }
        $expectedHash = ($expectedLine -split '\s+')[0].ToLower()
        if ($actualHash -ne $expectedHash) {
            throw "SHA-256 verification FAILED! Expected $expectedHash, got $actualHash"
        }
        Write-Host "[vantage] SHA-256 verified: $actualHash" -ForegroundColor Green
    }

    New-Item -ItemType Directory -Force -Path $installDir | Out-Null
    Get-Process -Name "vantage-mcp" -ErrorAction SilentlyContinue | Stop-Process -Force
    Start-Sleep -Milliseconds 250
    Copy-Item -Force $tmpBin $destExe

    # Thêm vào User PATH nếu chưa có
    $userPath = [Environment]::GetEnvironmentVariable("Path", "User")
    if ($userPath -notlike "*$installDir*") {
        [Environment]::SetEnvironmentVariable("Path", "$userPath;$installDir", "User")
        Write-Host "[vantage] Added $installDir to User PATH." -ForegroundColor Green
    }

    Write-Host "[vantage] Installed successfully to: $destExe" -ForegroundColor Green
    Write-Host "[vantage] Running doctor check..." -ForegroundColor Cyan
    & $destExe doctor
} finally {
    Remove-Item -Recurse -Force $tmpDir -ErrorAction SilentlyContinue
}
