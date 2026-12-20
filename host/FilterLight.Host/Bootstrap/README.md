# Windows bootstrap

The host starts the native core, reads both configuration slots, and reports Windows environment facts. The core chooses the sound detector. The host probes in a separate directory, then either verifies the published sound generation or asks the core for the initial publication plan. It arms only the owned WAV files listed in the verified generation. After reporting each enabled source's status, the host releases target startup. The original filter is read through the platform adapter. All generated files have a distinct destination.

Process enumeration is limited to the approved executable basenames. Only exact paths from the confirmed installations are included in process snapshots and lookup replies. Cloud Files observations retain the reported PID and image path so the core can reject conflicting attribution. The log reader attaches at the end of `Client.txt` once the core confirms a single running lifetime for that game. Cursor resets advance context generation independently of sound detection. The INI reader reports the two approved filter keys. Host log frames contain complete bounded lines and raw contents stay within the host-to-core observation path.

A dedicated Windows message pump receives power transitions. The system watcher forwards suspend, resume and local OS network assessments through `system.report`. The host drains process, context, system and sound producers before calling `core.stop` and releasing the native callback.

To run against a fresh isolated profile after building the combined native and host changes, build the Rust DLL first and then compile the host.

```powershell
cargo build --locked -p fl-ffi
dotnet build host/FilterLight.Host/FilterLight.Host.csproj -warnaserror
dotnet host/FilterLight.Host/bin/Debug/net10.0-windows/FilterLight.dll --headless --profile <absolute-profile-directory>
```

Headless mode prints `FilterLight ready.` after bootstrap. Closing redirected standard input initiates shutdown. The managed bootstrap tests use injected host facts and stores. The native bootstrap tests use an isolated profile, the actual DLL, and a controlled source for session attribution. Neither case opens game assets or triggers an outside action.

## Authenticated platform actions

The actor submits authorized operations through `platform.request`. Game operations use a bounded transfer containing the actor's committed revision, game paths, source settings, filter bindings, and sound configuration. The host checks any requested filter or import path against that revision before opening a file. Accepted revisions retire changed observation bindings until the actor requests a restart or publication. Storage, process lookup, and credential reads continue on the separate host callback worker while a platform operation awaits a nested actor call.

Filter inspection streams only the confirmed source to the Rust parser. Generation and approved sound import use the same staged publication as bootstrap. A replacement closes admission on the old sound source before staging and rearms from a verified published generation. Explicit restore selects one owned sound. Preview reads the digest-verified backup outside the detector root and plays it through the Windows desktop sound player. [SoundPlayer documentation](https://learn.microsoft.com/en-us/dotnet/api/system.media.soundplayer.playsync?view=windowsdesktop-10.0)

Completed uploads are normalized under the owned profile before publishing an opaque asset ID. Credential writes and deletions accept only target references, and a write returns the new reference. The worker clears its temporary credential buffer when storage finishes or cancels.
