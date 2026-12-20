# FilterLight development

## Windows x64 setup

Use Git with SHA-256 repository support, PowerShell 7.3 or later, Rust 1.100.1 via rustup with the x86_64-pc-windows-msvc target, Visual Studio C++ x64 build tools and Windows SDK, .NET 10 SDK, Node 26 and npm. Restart the shell after installing tools so it sees the new PATH.

Run from the checkout root in Developer PowerShell for Visual Studio. GNU Make users can substitute `make` for `nmake`. Use `nmake build` for builds only.

```powershell
rustup show active-toolchain
cargo install --locked cargo-deny@0.22.3 cargo-audit@0.23.0
nmake check
```

`nmake check` runs `tools/check.ps1` and `tools/test-check.ps1` locally. The first script builds and checks the Rust workspace, verifies the x64 DLL, restores the locked Windows solution, runs analyzers and formatting, and installs, tests and builds the UI. Audits need network access. The second runs a deliberately failing Rust test in a disposable directory and requires the check runner to exit unsuccessfully for that specific reason.

For portable Rust, use `make rust` or `pwsh -File tools/check.ps1 -RustOnly` with the pinned toolchain. Verify from a clean local Windows checkout before closing FL-01. Hosted workflows are excluded by owner decision.

## Outputs and dependency changes

- Windows native library at `target/x86_64-pc-windows-msvc/debug/filterlight_core.dll` with the default Cargo target directory.
- Empty WinForms entry point at `host/FilterLight.Host/bin/Debug/net10.0-windows/FilterLight.Host.exe`. The process exits immediately. The test project is reserved for the first managed tests.
- React build at `ui/dist/`. See the [UI package notes](../ui/README.md#dependency-review) for dependency evidence.
- Rust and .NET currently use only workspace code and SDK components. After an approved package change, regenerate NuGet locks with `dotnet restore FilterLight.slnx -p:RestoreLockedMode=false`. Review the lockfile diff, then run locked verification again.

## Local build tools for FL-01

The roadmap requires two command-line checks. [cargo-deny 0.22.3](https://crates.io/crates/cargo-deny/0.22.3) enforces source, ban, advisory and license policy. [cargo-audit 0.23.0](https://crates.io/crates/cargo-audit/0.23.0) checks the lock against RustSec. Both are MIT or Apache-2.0. Their crates.io totals exceeded 9 million and 17 million downloads respectively, with releases in December and November. See [cargo-deny #945](https://github.com/EmbarkStudios/cargo-deny/issues/945) and [RustSec #1807](https://github.com/rustsec/rustsec/issues/1807) for recent issue handling. Both ran locally as ordinary Windows tools. Cargo installs their locked dependency graphs separately from the product. Application audits do not cover the tools' own complete dependency trees. Neither tool ships in FilterLight.
