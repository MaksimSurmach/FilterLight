# Desktop smoke fixture

Run this opt-in check from an interactive Windows x64 desktop after merging the
FL-33 host composition. It runs the production WinForms tray, native core,
loopback server and built React dashboard. Its single-instance identity is
`FilterLight.DesktopSmoke`. Start with the installed FilterLight closed so the
notification icons are easy to distinguish.

The fixture uses a fresh temporary profile, a read-only in-memory configuration
with no games, targets or pipelines, an unavailable secret store and inert game
and process adapters. The dashboard starts in Log only mode. Configuration
writes fail, so this fixture can exercise UI and navigation without accessing
game data, changing installed settings or delivering actions.

## Build and launch

From the repository root in an x64 Visual Studio developer PowerShell with
the repository's Node.js, Rust and .NET SDKs available:

```powershell
npm.cmd --prefix ui ci --ignore-scripts
npm.cmd --prefix ui run build
cargo build --locked -p fl-ffi --target x86_64-pc-windows-msvc
$cargoMetadata = cargo metadata --format-version 1 --no-deps | ConvertFrom-Json
$core = Join-Path $cargoMetadata.target_directory 'x86_64-pc-windows-msvc/debug/filterlight_core.dll'
$stage = [IO.Directory]::CreateTempSubdirectory('FilterLight-DesktopDeploy-').FullName
dotnet publish host/FilterLight.Host/FilterLight.Host.csproj -c Debug -o $stage -p:FilterLightCorePath="$core" -warnaserror
if ($LASTEXITCODE -ne 0) { throw 'Desktop publish failed.' }
if ((Get-FileHash -LiteralPath $core).Hash -ne (Get-FileHash -LiteralPath "$stage/filterlight_core.dll" -ErrorAction Stop).Hash) {
    throw 'Published native core differs from the selected build.'
}
dotnet build tests/desktop/FilterLight.DesktopSmoke.csproj -c Debug -p:FilterLightDesktopHostDir="$stage" -warnaserror
Copy-Item -LiteralPath 'tests/desktop/bin/Debug/net10.0-windows/FilterLight.Tests.dll' -Destination $stage
dotnet exec --depsfile "$stage/FilterLight.deps.json" --runtimeconfig "$stage/FilterLight.runtimeconfig.json" "$stage/FilterLight.Tests.dll"
```

The smoke assembly uses the existing internal test boundary. Launch it with the
staged host manifests so .NET loads the production dependencies from the same
directory as the native core and `ui/` assets.

## What to check

The fixture controls window also opens the actual tray menu with **Show tray menu**.
Use this when the notification area is hidden. Exit through the menu to exercise
normal cleanup. Closing the dashboard alone keeps the tray running.

1. Confirm the notification area shows FilterLight and an embedded dashboard
   opens with the live status from the fixture core. Check the tray tooltip and
   menu. Exercise Pause and Resume and verify the status updates.
2. Minimize the dashboard. Repeat the `dotnet exec` command with the same stage
   path in a second PowerShell. Expect the original dashboard to come forward,
   the second process to exit and one tray icon to remain.
3. Choose **Open in browser** from the tray. Check the dashboard loads in the
   default browser and the address bar loses the launch fragment after sign-in.
   Close the dashboard window and use **Open** to verify the tray can reopen it.
4. Choose **Exit** from the tray. Confirm the window and tray icon close and the
   first process exits. Close any browser tabs opened during the check.
5. Repeat the launch command with `--force-browser` after the first process
   exits. This places a file at the fixture profile's WebView2 directory path
   and exercises the normal embedded-initialization failure path without changing
   the installed runtime. Check that the dashboard opens in the default browser
   and the tray remains usable. Exit through the tray again.

Use the default launch command for the next embedded check. The fixture removes
its temporary profile on exit. If WebView2 still holds files and profile cleanup
reports a failure, close the smoke windows and remove only that run's
`FilterLight-DesktopSmoke-*` profile from the temporary directory after it has
been released. Remove the temporary deployment at `$stage` when done.
