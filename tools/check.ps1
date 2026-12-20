#requires -Version 7.3
[CmdletBinding()]
param([switch]$RustOnly)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true

Push-Location (Split-Path $PSScriptRoot)
try {
    $required = @('git', 'cargo', 'cargo-fmt', 'cargo-clippy', 'cargo-deny', 'cargo-audit')
    if (!$RustOnly) {
        if (!$IsWindows) { throw 'Full verification requires Windows x64. Use -RustOnly for portable checks.' }
        $required += @('dotnet', 'node', 'npm.cmd')
    }
    foreach ($tool in $required) {
        if (!(Get-Command $tool -CommandType Application -ErrorAction SilentlyContinue)) {
            throw "Missing $tool on PATH. See docs/development.md for setup."
        }
    }

    cargo fmt --all -- --check
    cargo check --workspace --all-targets --locked
    cargo build --workspace --locked
    cargo test --workspace --all-targets --locked
    cargo clippy --workspace --all-targets --locked -- -D warnings
    cargo deny --locked check
    cargo audit --deny warnings
    git diff --check
    git diff --cached --check
    if ($RustOnly) { return }

    cargo build --locked -p fl-ffi --target x86_64-pc-windows-msvc
    $metadata = cargo metadata --format-version 1 --no-deps --locked | ConvertFrom-Json
    $dll = Join-Path $metadata.target_directory 'x86_64-pc-windows-msvc/debug/filterlight_core.dll'
    if (!(Test-Path -LiteralPath $dll -PathType Leaf)) { throw "Expected Windows x64 artifact at $dll" }

    dotnet restore FilterLight.slnx --locked-mode -warnaserror
    dotnet build FilterLight.slnx --no-restore -warnaserror
    dotnet test FilterLight.slnx --no-build
    dotnet format FilterLight.slnx --verify-no-changes --no-restore
    dotnet list FilterLight.slnx package --vulnerable --include-transitive --no-restore

    # esbuild's platform binary is already locked. Avoid postinstall network fallbacks.
    npm.cmd --prefix ui ci --ignore-scripts
    npm.cmd --prefix ui run typecheck
    npm.cmd --prefix ui run lint
    npm.cmd --prefix ui run format:check
    npm.cmd --prefix ui test -- --run
    npm.cmd --prefix ui run build
    npm.cmd --prefix ui audit --audit-level=low
}
finally {
    Pop-Location
}
