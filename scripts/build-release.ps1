# Builds the release binaries and packages the installer + portable ZIP.
#
#   powershell -ExecutionPolicy Bypass -File scripts\build-release.ps1
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Push-Location $root
try {
    Write-Host "cargo build --release --workspace"
    cargo build --release --workspace
    if ($LASTEXITCODE -ne 0) { throw "cargo build failed ($LASTEXITCODE)" }
    & (Join-Path $PSScriptRoot 'make-setup.ps1')
    if ($LASTEXITCODE -ne 0) { throw "make-setup failed ($LASTEXITCODE)" }
} finally {
    Pop-Location
}
