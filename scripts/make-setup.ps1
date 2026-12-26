# Builds dist\OpenCode-SparkProxy-Setup.exe (single-file installer) and
# dist\OpenCode-SparkProxy-portable-win64.zip from the compiled release binaries.
#
#   powershell -ExecutionPolicy Bypass -File scripts\make-setup.ps1
#
# The SparkProxy installer is cached in payload\SparkProxy-Windows-x64-Setup.exe:
#   1. -SparkInstaller <path> if given
#   2. payload\SparkProxy-Windows-x64-Setup.exe if already present
#   3. %USERPROFILE%\Downloads\SparkProxy-Windows-x64-Setup.exe (copied to payload\)
#   4. downloaded from https://downloads.sparkproxy.io/SparkProxy-Windows-x64-Setup.exe
param(
    [string]$SparkInstaller = ""
)
$ErrorActionPreference = 'Stop'

$root = Split-Path -Parent $PSScriptRoot
$target = Join-Path $root 'target\release'
$appExe = Join-Path $target 'opencode-sparkproxy.exe'
$stubExe = Join-Path $target 'opencode-sparkproxy-setup.exe'
$payloadDir = Join-Path $root 'payload'
$dist = Join-Path $root 'dist'
$sparkUrl = 'https://downloads.sparkproxy.io/SparkProxy-Windows-x64-Setup.exe'

if (-not (Test-Path -LiteralPath $appExe)) { throw "Missing $appExe — run scripts\build-release.ps1 first." }
if (-not (Test-Path -LiteralPath $stubExe)) { throw "Missing $stubExe — run scripts\build-release.ps1 first." }

$version = '1.0.0'
$m = [regex]::Match((Get-Content -LiteralPath (Join-Path $root 'Cargo.toml') -Raw), '(?m)^version\s*=\s*"([^"]+)"')
if ($m.Success) { $version = $m.Groups[1].Value }

New-Item -ItemType Directory -Force -Path $payloadDir, $dist | Out-Null

# --- locate / cache the official SparkProxy installer -----------------------
$cached = Join-Path $payloadDir 'SparkProxy-Windows-x64-Setup.exe'
$sparkFile = $null
if ($SparkInstaller) {
    if (-not (Test-Path -LiteralPath $SparkInstaller)) { throw "SparkProxy installer not found: $SparkInstaller" }
    $sparkFile = (Resolve-Path -LiteralPath $SparkInstaller).Path
} elseif (Test-Path -LiteralPath $cached) {
    $sparkFile = $cached
} else {
    $dl = Join-Path $env:USERPROFILE 'Downloads\SparkProxy-Windows-x64-Setup.exe'
    if (Test-Path -LiteralPath $dl) {
        Copy-Item -LiteralPath $dl -Destination $cached -Force
        Write-Host "SparkProxy installer copied from Downloads to payload\"
        $sparkFile = $cached
    } else {
        Write-Host "Downloading SparkProxy installer from $sparkUrl ..."
        Invoke-WebRequest -Uri $sparkUrl -OutFile $cached -UseBasicParsing
        $sparkFile = $cached
    }
}
if (-not (Test-Path -LiteralPath $sparkFile)) { throw "SparkProxy installer missing: $sparkFile" }
if ((Get-Item -LiteralPath $sparkFile).Length -lt 1MB) { throw "SparkProxy installer looks too small: $sparkFile" }

$stubBytes = [System.IO.File]::ReadAllBytes($stubExe)
$appBytes = [System.IO.File]::ReadAllBytes($appExe)
$sparkBytes = [System.IO.File]::ReadAllBytes($sparkFile)

# --- 1) single-file installer ----------------------------------------------
# Layout: [stub][app][SparkProxy setup][manifest JSON][manifest_len u64 LE]["OCSP_SETUP_PAYLOAD_V1"]
$manifestJson = [ordered]@{
    version    = $version
    stub_size  = $stubBytes.Length
    app_file   = 'opencode-sparkproxy.exe'
    app_size   = $appBytes.Length
    spark_file = 'SparkProxy-Windows-x64-Setup.exe'
    spark_size = $sparkBytes.Length
} | ConvertTo-Json -Compress
$manifestBytes = [System.Text.Encoding]::UTF8.GetBytes($manifestJson)
$lenBytes = [System.BitConverter]::GetBytes([uint64]$manifestBytes.Length)
$magicBytes = [System.Text.Encoding]::ASCII.GetBytes('OCSP_SETUP_PAYLOAD_V1')

$setupOut = Join-Path $dist 'OpenCode-SparkProxy-Setup.exe'
$fs = [System.IO.File]::Create($setupOut)
try {
    $fs.Write($stubBytes, 0, $stubBytes.Length)
    $fs.Write($appBytes, 0, $appBytes.Length)
    $fs.Write($sparkBytes, 0, $sparkBytes.Length)
    $fs.Write($manifestBytes, 0, $manifestBytes.Length)
    $fs.Write($lenBytes, 0, $lenBytes.Length)
    $fs.Write($magicBytes, 0, $magicBytes.Length)
} finally {
    $fs.Close()
}

# --- 2) portable ZIP ---------------------------------------------------------
Add-Type -AssemblyName System.IO.Compression.FileSystem
$portableDir = Join-Path $dist 'portable'
if (Test-Path -LiteralPath $portableDir) { Remove-Item -LiteralPath $portableDir -Recurse -Force }
New-Item -ItemType Directory -Force -Path $portableDir | Out-Null
Copy-Item -LiteralPath $appExe -Destination (Join-Path $portableDir 'opencode-sparkproxy.exe') -Force

$readmeTxt = @"
OpenCode-SparkProxy $version (portable) - M2026201206 · M656a2

1) Bu qovluqda "opencode-sparkproxy.exe" faylini işə salın. Tray ikonu və idarəetmə pəncərəsi (GUI) açılır.
2) Tray ikonuna sol klik / iki klik və ya sağ klik -> "Pəncərəni aç": canlı vəziyyət, bu gün istifadə olunan ölkələr, işləməyən ölkələr, log quyruğu və düymələr.
3) Düymələr: Avtomatikanı dayandır/başlat, VPN-i ayır, İşləməyən ölkələri təmizlə, Log faylını aç, Yeniləməni yoxla, Gizlət, Çıxış.
4) OpenCode-un pulsuz gündəlik limiti dolanda proqram bütün OpenCode pəncərələrini bağlayır, SparkProxy VPN-i birbaşa tunnel idarəetmə portu ilə növbəti istifadə olunmamış ölkəyə keçirir (siçan göstəricisi istifadə olunmur), OpenCode-u yenidən açır və cari söhbətə "continue" göndərir.
5) VPN SparkProxy-nin öz idarəetmə protokolu ilə idarə olunur; SparkProxy.exe / spark-agent.exe zərurət yarananda dayandırılır. VPN OpenCode işləyərkən qoşulu saxlanılır; "VPN-i ayır" seçsəniz əl ilə ayrılmış sayılır.
6) OpenCode-u əl ilə bağlasanız, izləmə dayanır, VPN ayrılır, SparkProxy VPN tapşırıqları sonlandırılır və tətbiq çıxır.
7) Yeniləmələr GitHub release-lərindən yoxlanılır ("Yeniləməni yoxla" və ya açılışda avtomatik).
8) Portable versiya autostart, Uninstall və qısayol yazmır. Onlar üçün OpenCode-SparkProxy-Setup.exe quraşdırıcısını işlədin.

Qeyd: SparkProxy VPN əvvəlcədən quraşdırılmalı və hesaba giriş edilməlidir.

Müəllif: Amin İsmayılov <a1000.ism@gmail.com> — MIT lisenziyası
"@
[System.IO.File]::WriteAllText((Join-Path $portableDir 'README.txt'), $readmeTxt, (New-Object System.Text.UTF8Encoding($true)))

$zipOut = Join-Path $dist 'OpenCode-SparkProxy-portable-win64.zip'
if (Test-Path -LiteralPath $zipOut) { Remove-Item -LiteralPath $zipOut -Force }
[System.IO.Compression.ZipFile]::CreateFromDirectory($portableDir, $zipOut, [System.IO.Compression.CompressionLevel]::Optimal, $false)
Remove-Item -LiteralPath $portableDir -Recurse -Force

$s1 = [math]::Round((Get-Item -LiteralPath $setupOut).Length / 1MB, 1)
$s2 = [math]::Round((Get-Item -LiteralPath $zipOut).Length / 1MB, 2)
Write-Host "Built dist\OpenCode-SparkProxy-Setup.exe ($s1 MB)"
Write-Host "Built dist\OpenCode-SparkProxy-portable-win64.zip ($s2 MB)"
