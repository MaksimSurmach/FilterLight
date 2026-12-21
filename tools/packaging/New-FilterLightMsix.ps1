#requires -Version 7.3
[CmdletBinding(DefaultParameterSetName = 'Signed')]
param(
    [Parameter(Mandatory)] [string]$PayloadDirectory,
    [Parameter(Mandatory)] [string]$OutputDirectory,
    [Parameter(Mandatory)] [ValidatePattern('^[0-9]{1,5}(\.[0-9]{1,5}){3}$')] [string]$Version,
    [Parameter(Mandatory, ParameterSetName = 'Unsigned')] [switch]$Unsigned,
    [Parameter(Mandatory, ParameterSetName = 'Signed')] [ValidatePattern('^[0-9A-Fa-f]{40}$')] [string]$CertificateThumbprint,
    [Parameter(Mandatory, ParameterSetName = 'Signed')] [uri]$AppInstallerUri,
    [Parameter(Mandatory, ParameterSetName = 'Signed')] [uri]$PackageUri,
    [Parameter(ParameterSetName = 'Signed')] [uri]$TimestampUri,
    [string]$SdkBin = (Join-Path ${env:ProgramFiles(x86)} 'Windows Kits/10/bin/10.0.26100.0/x64')
)

$ErrorActionPreference = 'Stop'
if (!$IsWindows) { throw 'MSIX packaging requires Windows.' }
$packageVersion = [version]$Version
if ($packageVersion.Major -eq 0 -or ($Version.Split('.') | Where-Object { [int]$_ -gt 65535 })) {
    throw 'Use an MSIX version with a nonzero major number and four components in the range 0–65535.'
}
$Version = $packageVersion.ToString(4)
$packageName = "FilterLight-$Version-win-x64.msix"
$feedName = 'FilterLight.appinstaller'
$publisher = 'CN=FilterLight Packaging Test, OID.2.25.311729368913984317654407730594956997722=1'
$makeappx = (Get-Item -LiteralPath (Join-Path $SdkBin 'makeappx.exe')).FullName

if (!$Unsigned) {
    foreach ($asset in @(@{ Uri = $AppInstallerUri; Name = $feedName }, @{ Uri = $PackageUri; Name = $packageName })) {
        $uri = $asset.Uri
        if (!$uri.IsAbsoluteUri -or $uri.Scheme -cne 'https' -or $uri.UserInfo -or $uri.Fragment -or $uri.Query -or
            $uri.AbsoluteUri.Length -gt 2084 -or $uri.Segments[-1] -cne $asset.Name) {
            throw "Provide a direct HTTPS URL ending in $($asset.Name), with no credentials, query or fragment."
        }
    }
    if ($TimestampUri -and (!$TimestampUri.IsAbsoluteUri -or $TimestampUri.Scheme -notin @('http', 'https'))) {
        throw 'Use an absolute HTTP or HTTPS address for the timestamp service.'
    }
    $signtool = (Get-Item -LiteralPath (Join-Path $SdkBin 'signtool.exe')).FullName
    $certificate = Get-Item -LiteralPath "Cert:\CurrentUser\My\$CertificateThumbprint" -ErrorAction SilentlyContinue
    if (!$certificate -or !$certificate.HasPrivateKey) {
        throw 'The signing certificate and its private key must be available in the current user Personal store.'
    }
    $publisher = $certificate.Subject
}

$payload = (Resolve-Path -LiteralPath $PayloadDirectory).ProviderPath
if (!(Test-Path -LiteralPath (Join-Path $payload 'FilterLight.exe') -PathType Leaf)) {
    throw 'Use a clean win-x64 publish directory containing FilterLight.exe and its publish assets.'
}
$output = [IO.Path]::TrimEndingDirectorySeparator($ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutputDirectory))
if (Test-Path -LiteralPath $output) { throw 'Choose an output directory that does not exist.' }
$payloadPrefix = [IO.Path]::TrimEndingDirectorySeparator($payload) + [IO.Path]::DirectorySeparatorChar
if ($output.StartsWith($payloadPrefix, [StringComparison]::OrdinalIgnoreCase)) {
    throw 'Choose an output directory outside the publish directory.'
}
$outputParent = [IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($output)).FullName

$scratch = [IO.Directory]::CreateDirectory((Join-Path $outputParent ('.filterlight-msix-' + [guid]::NewGuid().ToString('N')))).FullName
try {
    $layout = Join-Path $scratch 'layout'
    Copy-Item -LiteralPath $payload -Destination $layout -Recurse
    $artifacts = [IO.Directory]::CreateDirectory((Join-Path $scratch 'artifacts')).FullName
    $images = [IO.Directory]::CreateDirectory((Join-Path $layout 'PackageImages')).FullName

    Add-Type -AssemblyName System.Drawing.Common
    $icon = [Drawing.Icon]::new((Join-Path $PSScriptRoot '../../host/FilterLight.Host/Tray/Ready.ico'))
    try {
        $source = $icon.ToBitmap()
        try {
            foreach ($image in @(@{ Name = 'StoreLogo'; Size = 50 }, @{ Name = 'Square44x44Logo'; Size = 44 }, @{ Name = 'Square150x150Logo'; Size = 150 })) {
                $bitmap = [Drawing.Bitmap]::new($source, $image.Size, $image.Size)
                try { $bitmap.Save((Join-Path $images ($image.Name + '.png')), [Drawing.Imaging.ImageFormat]::Png) }
                finally { $bitmap.Dispose() }
            }
        }
        finally { $source.Dispose() }
    }
    finally { $icon.Dispose() }

    $manifest = [xml](Get-Content -LiteralPath (Join-Path $PSScriptRoot 'AppxManifest.xml') -Raw)
    $identity = $manifest.Package.Identity
    $identity.Version = $Version
    $identity.Publisher = $publisher
    $manifest.Save((Join-Path $layout 'AppxManifest.xml'))
    $package = Join-Path $artifacts $packageName
    & $makeappx pack /d $layout /p $package /h SHA256 /no
    if ($LASTEXITCODE -ne 0) { throw "MakeAppx failed with exit code $LASTEXITCODE." }

    if (!$Unsigned) {
        $timestamp = @()
        if ($TimestampUri) { $timestamp = @('/tr', $TimestampUri.AbsoluteUri, '/td', 'SHA256') }
        & $signtool sign /fd SHA256 /sha1 $CertificateThumbprint @timestamp $package
        if ($LASTEXITCODE -ne 0) { throw "SignTool signing failed with exit code $LASTEXITCODE." }
        & $signtool verify /pa $package
        if ($LASTEXITCODE -ne 0) { throw "SignTool verification failed with exit code $LASTEXITCODE." }

        $feed = [xml](Get-Content -LiteralPath (Join-Path $PSScriptRoot 'FilterLight.appinstaller.xml') -Raw)
        $feed.AppInstaller.Version = $identity.Version
        $feed.AppInstaller.Uri = $AppInstallerUri.AbsoluteUri
        $feed.AppInstaller.MainPackage.Name = $identity.Name
        $feed.AppInstaller.MainPackage.Publisher = $identity.Publisher
        $feed.AppInstaller.MainPackage.Version = $identity.Version
        $feed.AppInstaller.MainPackage.ProcessorArchitecture = $identity.ProcessorArchitecture
        $feed.AppInstaller.MainPackage.Uri = $PackageUri.AbsoluteUri
        $feed.Save((Join-Path $artifacts $feedName))
    }
    [IO.Directory]::Move($artifacts, $output)
    Get-ChildItem -LiteralPath $output -File
}
finally {
    $resolvedScratch = (Resolve-Path -LiteralPath $scratch).ProviderPath
    if ([IO.Path]::GetDirectoryName($resolvedScratch) -ieq $outputParent -and $resolvedScratch -ieq $scratch) {
        Remove-Item -LiteralPath $resolvedScratch -Recurse -Force
    }
}
