#requires -Version 7.1
[CmdletBinding()]
param([switch]$Flash)

$ErrorActionPreference = 'Stop'
$exe = Join-Path $PSScriptRoot 'target/debug/fl-tuya-spike.exe'
if (!(Test-Path -LiteralPath $exe -PathType Leaf)) { throw 'Build the isolated Tuya probe first.' }
$mode = '--inspect'
if ($Flash) {
    $answer = Read-Host 'Verified Type B only. Invert power once, hold 300 ms after readback and try to restore? Network delays can extend the pulse. Type FLASH to authorize'
    if ($answer -cne 'FLASH') { return }
    $mode = '--flash-type-b'
}
# The anonymous input pipe keeps the key out of arguments, files and shell history.
$address = Read-Host 'Private IPv4 address'
$protocol = Read-Host 'Protocol (3.3, 3.4 or 3.5)'
$id = Read-Host 'Device ID' -MaskInput
$key = Read-Host 'Local key' -MaskInput
try {
    foreach ($field in @($address,$protocol,$id,$key)) {
        if (!$field -or $field -match '[\r\n]') { throw 'Each field must be a single nonempty line.' }
    }
    $owner = [Threading.Mutex]::new($false, 'Local\FilterLight.Tuya.CompatibilityProbe')
    try {
        try { $locked = $owner.WaitOne(0) }
        catch [Threading.AbandonedMutexException] { $locked = $true }
        if (!$locked) { throw 'Another strip probe is running. Wait for it to finish.' }
        @($address,$protocol,$id,$key) | & $exe $mode
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    } finally {
        if ($locked) { $owner.ReleaseMutex() }
        $owner.Dispose()
    }
} finally {
    $key = $null
    $id = $null
}
