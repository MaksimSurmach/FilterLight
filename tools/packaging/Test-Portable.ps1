#requires -Version 7.3
[CmdletBinding()]
param([Parameter(Mandatory)][string]$Executable, [string]$Core, [string]$Dashboard)

$ErrorActionPreference = 'Stop'
$file = (Resolve-Path -LiteralPath $Executable).ProviderPath
$scratch = [IO.Directory]::CreateTempSubdirectory('FilterLight-Smoke-')
$root = $scratch.FullName
$binary = Join-Path $root 'FilterLight-renamed.exe'
Copy-Item -LiteralPath $file -Destination $binary
$profileDir = $scratch.CreateSubdirectory('profile').FullName
$install = $scratch.CreateSubdirectory('install').FullName
$games = $scratch.CreateSubdirectory('My Games').FullName
$extract = Join-Path $root 'extract'
$config = @{
    schemaVersion = 1
    revision = 0
    commitId = 'portable-test'
    games = @{ poe1 = @{ enabled = $true; installPath = $install; myGamesPath = $games } }
    sources = @{ poe1 = @{ filterSound = @{ mode = 'oplock' }; clientLog = @{ enabled = $false }; checkGameSettings = $false } }
    filters = @{ poe1 = @{
        source = @{ kind = 'template' }
        generatedName = 'Test.filter'
        bindings = @(@{ blockId = 'first'; eventName = 'currency' })
    } }
    targets = @()
    pipelines = @()
}
$config | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath (Join-Path $profileDir 'config.json') -Encoding utf8NoBOM

function Invoke-PortableCheck([string[]]$Arguments, [bool]$WaitReady) {
    $start = [Diagnostics.ProcessStartInfo]::new($binary)
    foreach ($argument in $Arguments) { $start.ArgumentList.Add($argument) }
    $start.WorkingDirectory = $root
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.RedirectStandardInput = $true
    $start.RedirectStandardOutput = $true
    $start.RedirectStandardError = $true
    $start.Environment['DOTNET_BUNDLE_EXTRACT_BASE_DIR'] = $extract
    $child = [Diagnostics.Process]::Start($start)
    try {
        if ($WaitReady) {
            $line = $child.StandardOutput.ReadLineAsync().WaitAsync([TimeSpan]::FromSeconds(35)).GetAwaiter().GetResult()
            if ($line -ne 'FilterLight ready.') { throw 'The packaged app did not announce readiness.' }
        }
        $child.StandardInput.Close()
        if (!$child.WaitForExit(15000) -or $child.ExitCode -ne 0) { throw 'Portable check did not exit successfully.' }
    }
    finally {
        if (!$child.HasExited) { $child.Kill($true) }
        $child.Dispose()
    }
}

Write-Output "Isolated run: $root"
Invoke-PortableCheck @('--headless', '--profile', $profileDir) $true
$probe = Get-ChildItem -LiteralPath $profileDir -Recurse -Filter '_probe.wav' -File | Where-Object { $_.Directory.Name -eq 'plain' }
if (@($probe).Count -ne 1) { throw 'Expected an owned oplock probe in the disposable profile.' }
Invoke-PortableCheck @('--probe', $probe.FullName) $false
# The host can reach the publisher lease only after an accepted detector probe.
if (!(Get-ChildItem -LiteralPath $profileDir -Recurse -Filter '*.publish.lock' -File)) {
    throw 'The running host did not qualify the oplock detector.'
}
if (Test-Path -LiteralPath (Join-Path $games 'Test.filter')) { throw 'Startup wrote a filter without confirmation.' }
$native = Get-ChildItem -LiteralPath $extract -Recurse -Filter 'filterlight_core.dll' -File
if (@($native).Count -ne 1) { throw 'Expected one extracted core.' }
$base = $native.Directory.FullName
foreach ($required in 'ui/index.html', 'licenses/NOTICES.txt') {
    if (!(Test-Path -LiteralPath (Join-Path $base $required) -PathType Leaf)) { throw "Missing $required" }
}
if ($Core -and (Get-FileHash -LiteralPath $native.FullName).Hash -ne (Get-FileHash -LiteralPath $Core).Hash) {
    throw 'Extracted native core differs from the release build.'
}
if ($Dashboard) {
    $dist = (Resolve-Path -LiteralPath $Dashboard).ProviderPath
    foreach ($asset in Get-ChildItem -LiteralPath $dist -Recurse -File) {
        $expected = Join-Path $base 'ui' ([IO.Path]::GetRelativePath($dist, $asset.FullName))
        if ((Get-FileHash -LiteralPath $asset.FullName).Hash -ne (Get-FileHash -LiteralPath $expected).Hash) {
            throw 'Extracted dashboard differs from the release build.'
        }
    }
}
Write-Output "Verified portable extraction, helper launch and detector qualification: $base"
