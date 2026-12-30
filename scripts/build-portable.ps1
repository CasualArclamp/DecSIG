# made by CasualArclamp
# Build the portable Windows programs and put them in exe\.
# .cargo\config.toml links the C runtime in, so they need no other files.
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
Push-Location $root
try {
    cargo build --release
    if ($LASTEXITCODE) { throw 'The build failed.' }
    $from = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { 'target' }
    New-Item -ItemType Directory -Force exe | Out-Null
    Copy-Item "$from\release\decsig-gui.exe", "$from\release\decsig.exe" exe -Force
    Get-ChildItem exe\*.exe | Select-Object Name, Length
} finally {
    Pop-Location
}
