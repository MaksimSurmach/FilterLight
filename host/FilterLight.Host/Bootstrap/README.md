# Windows bootstrap

The host starts the native core, reads both configuration slots, and reports Windows environment facts. The core chooses the sound detector. The host probes in a separate directory, then either verifies the published sound generation or asks the core for the initial publication plan. It arms only the owned WAV files listed in the verified generation. The original filter is read through the platform adapter. All generated files have a distinct destination.

Process enumeration is limited to the approved executable basenames. Only exact paths from the confirmed installations are included in process snapshots and lookup replies. Cloud Files observations retain the reported PID and image path so the core can reject conflicting attribution. The host stops and drains source producers before calling `core.stop` and releasing the native callback.

To run against a fresh isolated profile after building the combined native and host changes, build the Rust DLL first and then compile the host.

```powershell
cargo build --locked -p fl-ffi
dotnet build host/FilterLight.Host/FilterLight.Host.csproj -warnaserror
dotnet host/FilterLight.Host/bin/Debug/net10.0-windows/FilterLight.dll --headless --profile <absolute-profile-directory>
```

Headless mode prints `FilterLight ready.` after bootstrap. Closing redirected standard input initiates shutdown. The managed bootstrap tests use injected host facts and stores. The native bootstrap tests use an isolated profile, the actual DLL, and a controlled source for session attribution. Neither case opens game assets or triggers an outside action.
