#requires -Version 7.3
[CmdletBinding()]
param([switch]$Check)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true

if (!(Test-Path -LiteralPath (Join-Path $PSScriptRoot 'node_modules/quicktype-core/package.json') -PathType Leaf)) {
    npm.cmd --prefix $PSScriptRoot ci --ignore-scripts
}

if ($Check) {
    npm.cmd --prefix $PSScriptRoot run generate -- --check
} else {
    npm.cmd --prefix $PSScriptRoot run generate
}
