# Starts sc-holo on the Looking Glass Go against the test game (the SDK mock
# server with sc-holo's scripted 4-minute Perseus fight). No Star Citizen needed.
# Reuses a mock this script started earlier if it's still running; restarts
# sc-holo if it's already open (only one copy can drive the Go).
#
#   powershell -ExecutionPolicy Bypass -File scripts\run-mock.ps1 [-Faces 4|2|1]
#   (-Faces: shield layout the test game reports; default 4)
#   (the desktop shortcut "SC-Holo (test game)" runs this)

param([ValidateSet(1, 2, 4)][int]$Faces = 4)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

$app  = Join-Path $root 'target\release\sc-holo.exe'
$mock = Join-Path $root 'target\release\examples\mock_game.exe'
foreach ($exe in $app, $mock) {
    if (-not (Test-Path $exe)) {
        throw "Missing $exe. Build it first: cargo build --release -p sc-holo --bin sc-holo --example mock_game"
    }
}

# The mock picks a free port each time; remember which one ours is on.
$state = Join-Path $env:TEMP 'sc-holo-mock.json'
$addr = $null
if (Test-Path $state) {
    $s = Get-Content $state -Raw | ConvertFrom-Json
    $p = Get-Process -Id $s.pid -ErrorAction SilentlyContinue
    $sameFaces = ($s.faces -as [int]) -eq $Faces -or (-not $s.faces -and $Faces -eq 4)
    if ($p -and $p.ProcessName -eq 'mock_game') {
        if ($sameFaces) { $addr = $s.addr } else { Stop-Process -Id $p.Id -Force }
    }
}
if (-not $addr) {
    $out = Join-Path $env:TEMP 'sc-holo-mock.txt'
    $m = Start-Process -FilePath $mock -ArgumentList '--faces', $Faces -RedirectStandardOutput $out -WindowStyle Hidden -PassThru
    for ($i = 0; $i -lt 50 -and -not $addr; $i++) {
        Start-Sleep -Milliseconds 200
        if (Test-Path $out) {
            $hit = Select-String -Path $out -Pattern 'listening on (\S+)' -ErrorAction SilentlyContinue
            if ($hit) { $addr = $hit.Matches[0].Groups[1].Value }
        }
    }
    if (-not $addr) { throw "The mock game didn't start (see $out)." }
    @{ pid = $m.Id; addr = $addr; faces = $Faces } | ConvertTo-Json | Set-Content $state -Encoding utf8
}

# Only one sc-holo can drive the Go.
Get-Process sc-holo -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep -Milliseconds 800

# The mock's passphrase (not a real one), for this process only.
$env:SC_HOLO_PASSPHRASE = 'mock-passphrase'
Start-Process -FilePath $app -ArgumentList '--telemetry-addr', $addr -WorkingDirectory $root
