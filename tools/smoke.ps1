param([Parameter(Mandatory)][ValidateSet("CloudFiles","Oplock")][string]$Detector,
      [ValidateSet("poe1","poe2")][string]$Game = "poe1")
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
Push-Location (Split-Path -Parent $PSScriptRoot)
try {
    cargo build --locked -p fl-ffi --target x86_64-pc-windows-msvc
    dotnet build tests/smoke/Smoke.csproj -p:RestoreLockedMode=true -warnaserror
    $target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { 'target' }
    $bin = 'tests/smoke/bin/Debug/net10.0-windows'
    Copy-Item -LiteralPath (Join-Path $target 'x86_64-pc-windows-msvc/debug/filterlight_core.dll') -Destination $bin
    $PSNativeCommandUseErrorActionPreference = $false
    & (Join-Path $bin 'FilterLight.Tests.exe') $Detector.ToLowerInvariant() $Game.ToLowerInvariant()
    exit $LASTEXITCODE
} finally {
    Pop-Location
}
