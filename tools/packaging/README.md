# Windows installed channel

This optional package targets Windows 11 x64 (build 22000 or newer) with Microsoft App Installer. The package uses the same standard-user desktop host and stores data in `%LOCALAPPDATA%\FilterLight`. Windows 11's directory-specific virtualization exclusion keeps that profile visible to the portable app and preserves it when the MSIX is removed. Use one running instance per profile. [Microsoft's virtualization reference](https://learn.microsoft.com/en-us/windows/msix/desktop/flexible-virtualization)

## Package a publish output

Use PowerShell 7.3 or later and the Windows SDK `10.0.26100.0` x64 tools. `-SdkBin` overrides their directory. Prepare a clean, self-contained `win-x64` publish directory containing `FilterLight.exe`, its published native and UI files if separate, and the release notices. The script packages the entire directory. Choose a new output directory outside it. See the [build guide](../../docs/development.md) and [MakeAppx documentation](https://learn.microsoft.com/en-us/windows/desktop/appxpkg/make-appx-package--makeappx-exe-).

To check the package layout locally, use `-Unsigned` with an ignored output under `target`. This produces only an unsigned MSIX. `MakeAppx unpack` can inspect the resulting manifest and contents without installing it. [Microsoft's package identity reference](https://learn.microsoft.com/en-us/windows/apps/desktop/modernize/package-identity-overview)

```powershell
./tools/packaging/New-FilterLightMsix.ps1 -PayloadDirectory ./target/msix-payload `
  -OutputDirectory ./target/msix-local-check -Version 1.0.0.0 -Unsigned
```

For distribution, use a code-signing certificate whose chain is trusted by the intended devices. Its private key must already be available in the signing user's Personal certificate store (`Cert:\CurrentUser\My`). Give the script its thumbprint and both final asset URLs. `-TimestampUri` accepts your signing provider's RFC 3161 endpoint. The script publishes both local output files only after SignTool signs and verifies the MSIX. [Microsoft's package signing guide](https://learn.microsoft.com/en-us/windows/msix/package/sign-app-package-using-signtool)

```powershell
./tools/packaging/New-FilterLightMsix.ps1 -PayloadDirectory ./target/msix-payload `
  -OutputDirectory ./target/msix-release -Version 1.0.0.0 `
  -CertificateThumbprint $env:FILTERLIGHT_SIGNING_THUMBPRINT `
  -AppInstallerUri https://downloads.example.com/FilterLight.appinstaller `
  -PackageUri https://downloads.example.com/FilterLight-1.0.0.0-win-x64.msix
```

The MSIX and feed use a four-part numeric version with a nonzero major number. It is independent of the version displayed by the portable app. Increase it for each release. Keep the package name (`FilterLight`), certificate subject, architecture and feed URL stable so Windows recognizes subsequent packages as updates. Upload the signed MSIX to its versioned URL before replacing the feed content. [Microsoft's App Installer schema](https://learn.microsoft.com/en-us/uwp/schemas/appinstallerschema/element-s4-appinstaller)

## Host the signed feed

- Serve the files over HTTPS. On a server you control, use `application/appinstaller` for `.appinstaller` and `application/msix` for `.msix`, and support byte-range requests. Link to the `.appinstaller` download. Users open the downloaded file to enroll in the feed. Windows disables the browser `ms-appinstaller:` protocol by default. [Microsoft's hosting guidance](https://learn.microsoft.com/en-us/windows/msix/app-installer/installing-windows10-apps-web) · [Microsoft's App Installer overview](https://learn.microsoft.com/en-us/windows/msix/app-installer/app-installer-file-overview)
- GitHub release assets can host the files if App Installer can retrieve the actual downloads through the redirects. GitHub controls the asset response headers, so check both endpoints on the intended client. Use an asset URL tied to the release tag for each MSIX. GitHub's `/releases/latest/download/FilterLight.appinstaller` can serve as the stable feed for full releases with that asset. It skips prereleases and drafts. For a prerelease feed, host the stable `.appinstaller` separately and point it at the versioned signed MSIX asset. [Microsoft's GitHub guidance](https://learn.microsoft.com/en-us/windows/msix/app-installer/app-installer-file-overview#automatic-updates-for-packages-distributed-through-github) · [GitHub's asset URL formats](https://docs.github.com/en/repositories/releasing-projects-on-github/linking-to-releases) · [GitHub's latest release rules](https://docs.github.com/en/rest/releases/releases#get-the-latest-release)
- App Installer checks at launch after a minimum 24-hour interval. This feed does not prompt, block launch, force-close the tray app or allow downgrades. Windows stages or applies updates when suitable, so an open tray instance can delay activation of a new version. App Installer availability, policy, trust and feed access influence delivery. Installing the standalone MSIX does not enroll the user in the feed. [Microsoft's update settings](https://learn.microsoft.com/en-us/windows/msix/app-installer/update-settings)
