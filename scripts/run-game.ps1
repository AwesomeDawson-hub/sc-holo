# Starts sc-holo on the Looking Glass Go for the real game (telemetry on
# 127.0.0.1:2942). The passphrase comes from sc-holo.local.toml (see
# sc-holo.local.toml.example) or the SC_HOLO_PASSPHRASE environment variable.
# Restarts sc-holo if it's already open (only one copy can drive the Go).
#
#   powershell -ExecutionPolicy Bypass -File scripts\run-game.ps1
#   (the desktop shortcut "SC-Holo (Star Citizen)" runs this)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

$app = Join-Path $root 'target\release\sc-holo.exe'
if (-not (Test-Path $app)) {
    throw "Missing $app. Build it first: cargo build --release -p sc-holo --bin sc-holo"
}

Get-Process sc-holo -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep -Milliseconds 800
Start-Process -FilePath $app -WorkingDirectory $root
