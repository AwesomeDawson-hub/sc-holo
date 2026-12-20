# Builds the download others get: dist\SC-Holo-windows.zip, holding
# sc-holo.exe, README.txt, NOTICE.txt, the Star Citizen SDK licence and
# notices (the licence must travel with every copy) and THIRD-PARTY-LICENSES.txt.
#
# Never packaged: ship models (CIG property; the app downloads them on each
# user's PC), sc-holo.local.toml (the passphrase) and sc-holo.log.
#
#   powershell -ExecutionPolicy Bypass -File scripts\package.ps1
#   gh release create v<version> dist\SC-Holo-windows.zip   (to publish)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root
$env:Path = "$env:USERPROFILE\.cargo\bin;$env:LOCALAPPDATA\Microsoft\WinGet\Packages\Google.Protobuf_Microsoft.Winget.Source_8wekyb3d8bbwe\bin;$env:Path"

$version = (Select-String -Path crates\sc-holo\Cargo.toml -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value
$name = "SC-Holo-$version-windows"

cargo build --release -p sc-holo --bin sc-holo
if ($LASTEXITCODE -ne 0) { throw 'build failed' }

# The SDK's licence files, from the exact release cargo built against.
$sdk = Get-ChildItem "$env:USERPROFILE\.cargo\git\checkouts\starcitizen-sdk-*\*\LICENSE" |
    Sort-Object LastWriteTime -Descending | Select-Object -First 1 | ForEach-Object { $_.Directory.FullName }
if (-not $sdk) { throw 'Star Citizen SDK checkout not found (run a cargo build first)' }

$out = Join-Path $root "dist\$name"
if (Test-Path $out) { Remove-Item -Recurse -Force $out }
New-Item -ItemType Directory -Force $out | Out-Null
Copy-Item target\release\sc-holo.exe $out
Copy-Item packaging\README.txt, packaging\NOTICE.txt $out
Copy-Item "$sdk\LICENSE" "$out\StarCitizen-SDK-LICENSE.txt"
Copy-Item "$sdk\NOTICE" "$out\StarCitizen-SDK-NOTICE.txt"
Copy-Item "$sdk\THIRD_PARTY_NOTICES.txt" "$out\StarCitizen-SDK-THIRD_PARTY_NOTICES.txt"

# Licence notices for the open-source crates compiled into the exe
# (cargo-about, configured in about.toml; install: cargo install --locked cargo-about --features cli).
cargo about generate -m crates\sc-holo\Cargo.toml packaging\about.hbs -o "$out\THIRD-PARTY-LICENSES.txt"
if ($LASTEXITCODE -ne 0) { throw 'cargo about failed (a dependency may use a licence not yet accepted in about.toml)' }

# Fixed file name, so the README's link (releases/latest/download/SC-Holo-windows.zip)
# always fetches the newest version. The folder inside carries the version.
$zip = Join-Path $root "dist\SC-Holo-windows.zip"
if (Test-Path $zip) { Remove-Item -Force $zip }
Compress-Archive -Path $out -DestinationPath $zip

if (Select-String -Path "$out\README.txt" -Pattern 'CONTACT-TODO' -Quiet) {
    Write-Warning 'README.txt still has no support/privacy contact (CONTACT-TODO). The licence requires one before sharing.'
}
Get-ChildItem $out | Format-Table Name, Length -AutoSize
"Package: $zip ($([math]::Round((Get-Item $zip).Length / 1MB, 1)) MB)"
