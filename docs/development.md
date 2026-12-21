# Build and test FilterLight

Use Windows x64 for the full desktop app. The [README](../README.md) covers installation and the first alert.

## Prerequisites

Open Developer PowerShell for Visual Studio with the x64 C++ tools and Windows SDK on the path. Use PowerShell 7.3 or later and Git with SHA-256 repository support.

| Component | Toolchain |
| --- | --- |
| Native core | Rustup with the [pinned MSVC toolchain](../rust-toolchain.toml) and the `x86_64-pc-windows-msvc` target |
| Windows host | [.NET 10 SDK](../global.json) and WebView2 Runtime for the embedded dashboard |
| Dashboard and contracts | Node.js 24 or 26 and npm |

Run commands from the repository root. The examples use Visual Studio's NMAKE. GNU Make also works with the same targets.

## Run locally

```powershell
nmake build
.\host\FilterLight.Host\bin\Debug\net10.0-windows\FilterLight.exe
```

The build compiles the Rust workspace, installs locked UI dependencies, builds the dashboard, then builds the Windows host. Keep the executable with its DLLs and `ui` directory.

For UI work without a running game or smart-home connection, use the [dashboard preview](../ui/README.md). It uses synthetic data and a memory-only configuration.

## Windows preview packaging

The [0.2.0 preview](https://github.com/MaksimSurmach/FilterLight/releases/tag/v0.2.0-preview.1) is a self-contained, single-file Release build for `win-x64`. The executable extracts its bundled runtime, native core, dashboard and notices under the current user profile. The embedded dashboard uses the installed WebView2 Runtime.

Build the UI before publishing. Pass absolute paths to the optimized Rust DLL and the audited notices file for the locked dependencies. Use a disposable checkout for the runtime-specific restore. Never replace the committed platform-neutral locks with publish-only changes.

```powershell
dotnet publish host/FilterLight.Host -c Release -r win-x64 --self-contained true `
  -p:PublishSingleFile=true -p:IncludeAllContentForSelfExtract=true `
  -p:EnableCompressionInSingleFile=true -p:DebugType=None `
  -p:FilterLightCorePath=$nativeDll -p:FilterLightNotices=$notices `
  -p:RestoreLockedMode=false -o $output
```

Check the executable from an empty directory with a disposable profile and verify the extracted files against the build outputs. The portable check reads public GitHub release metadata on request and offers a browser link. Windows handles installed updates through the [signed App Installer channel](../tools/packaging/README.md).

## Verify changes

Install the two Rust audit tools once, then run all checks locally. Dependency restores and audits require network access.

```powershell
cargo install --locked cargo-deny@0.22.3 cargo-audit@0.23.0
nmake check
```

| Command | Coverage |
| --- | --- |
| `nmake check` | All checks below, including a deliberate test failure in a disposable directory to verify that failures propagate |
| `nmake verify` | Rust workspace, Windows x64 DLL, .NET solution and UI builds, tests, formatting, static checks and dependency audits |
| `nmake contracts` | Generated contract consistency, strict fixtures, reader compatibility and tooling audits |
| `nmake rust` | Portable Rust checks without the Windows host or UI |

Run `nmake build` after changing the dashboard so the host output contains the current assets. For intentional NuGet updates, regenerate locks with `dotnet restore FilterLight.slnx -p:RestoreLockedMode=false`, review the diff and rerun locked checks.

## Where to look

- [Product behavior](spec/SPEC.md) and [core architecture](architecture/core.md) describe the path from an observation to an action.
- [Engineering decisions](architecture/ADR.md) and [discovery boundaries](architecture/discovery.md) explain implementation constraints.
- [Shared schemas](../schemas/README.md) and [contract generation](../tools/contracts/README.md) define the Rust, C# and TypeScript interfaces.
- [Controlled smoke test](testing/m1-smoke.md) and [desktop smoke test](../tests/desktop/README.md) cover the assembled application.
- [Manual verification](testing/game-manual-checklist.md) and [release evidence](testing/release-evidence.md) cover behavior that automated tests cannot establish.
