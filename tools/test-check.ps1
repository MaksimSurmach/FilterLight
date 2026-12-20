#requires -Version 7.3
# Exercise the real check runner without changing any source files in the checkout.
$ErrorActionPreference = 'Stop'
$fixture = New-Item -ItemType Directory -Path (Join-Path ([IO.Path]::GetTempPath()) ([guid]::NewGuid()))
try {
    New-Item -ItemType Directory -Path "$fixture/tools", "$fixture/src" | Out-Null
    Copy-Item "$PSScriptRoot/check.ps1" "$fixture/tools/"
    @"
[package]
name = "failure-probe"
version = "0.1.0"
edition = "2024"
"@ | Set-Content "$fixture/Cargo.toml"
    @"
#[test]
fn deliberately_fails() {
    panic!("expected verification test failure");
}
"@ | Set-Content "$fixture/src/lib.rs"
    cargo generate-lockfile --manifest-path "$fixture/Cargo.toml"
    if ($LASTEXITCODE) { throw 'Failed to prepare the temporary Cargo fixture.' }
    # The child process is expected to fail. Verify both its exit code and its cause.
    $PSNativeCommandUseErrorActionPreference = $false
    $log = pwsh -NoProfile -File "$fixture/tools/check.ps1" -RustOnly 2>&1
    if ($LASTEXITCODE -eq 0 -or "$log" -notmatch 'expected verification test failure') {
        throw "Failure propagation check failed. Output was $log"
    }
    Write-Output 'Verified that a failing test stops check.ps1 with a nonzero exit.'
}
finally {
    if ($fixture.Parent.FullName -eq [IO.Path]::TrimEndingDirectorySeparator([IO.Path]::GetTempPath())) {
        Remove-Item -LiteralPath $fixture.FullName -Recurse -Force
    }
}
