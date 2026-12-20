# M1 Windows file-open smoke evidence

Run each detector on Windows x64 with the repository's Rust and .NET tools.

```powershell
pwsh -NoProfile -File tools/smoke.ps1 -Detector CloudFiles
pwsh -NoProfile -File tools/smoke.ps1 -Detector Oplock
```

The runner builds the locked native library and managed smoke executable. Exit
code `0` indicates a pass, `1` indicates a failed assertion or operation, and
`3` indicates that the requested detector could not be armed. Output contains
assertion names, counts, timings and stable Problem codes.

The fixture runs the production host, native core, file detector and webhook
adapter. It creates a disposable local profile and runs two synthetic reader
processes from that profile. The test process adapter exposes Windows PID, start
time and full image path for the approved reader only. The client sends four
requests to a recorder on a reserved IPv4 loopback port. The recorder returns
two `204` responses, returns `503` once and closes one connection before sending
a response. The fixture compares the complete original filter bytes and
verifies that every restart preserves the active generation and playable WAV
bytes. Cleanup unregisters the fixture's verified Cloud Files registrations
before removing its temporary profile.

## Baseline on Windows 11 build 26200.6899

Both modes armed independently and passed event, request, attribution, restart
and file-integrity assertions. They both failed the C03 retained-handle assertion.
Each sample was taken in the same process after a complete host shutdown and
managed finalization. The second sample establishes the baseline and the sixth
must be within three handles of it.

| Detector | Single request latency (includes 750 ms coalescing) | Events | Requests | Terminal `Done` / `Failed` | Unregistered reader | Retained handles, cycles 1–6 |
| --- | ---: | ---: | ---: | ---: | --- | --- |
| Cloud Files | 771 ms | 6 | 4 | 2 / 2 | `foreign_process` with a verified session running | 397, 413, 431, 447, 466, 482 |
| Oplock | 785 ms | 6 | 4 | 2 / 2 | `game_not_running` with no verified session | 365, 371, 377, 383, 388, 393 |

Cloud Files attributed accepted opens with high confidence. Oplock attributed
accepted opens with low confidence. A single open and a three-open burst
produced payload counts `1` and `3`. Two more opens produced terminal failures
while detection remained active. Startup reported zero Problems in either mode.
The probe and unregistered-reader tests produced zero webhook requests.

Direct diagnostics on disposable directories isolated one retained handle per
unsuccessful `CfGetSyncRootInfoByPath` lookup. The ByHandle variant reproduced the
growth with a separately closed directory handle and either the Basic or
Standard information class. Repeated successful lookups stayed flat. Exiting a
dedicated query thread did not reclaim the handles. The test Cloud Files root
had no placeholder reparse attribute and was detected by the native lookup.

## After isolating root metadata queries

Both detectors passed attribution, event counts, endpoint failure, file integrity
and all six shutdowns again. Local Oplock runs measured 356 to 359 handles
(pass) and 363 to 369 (fail), from the second to the sixth cycle. The Cloud Files
script run measured 389 to 408 handles (fail). The handle gate remained at +3.

Eight isolated ancestor queries or repeated ownership checks produced flat host
handle counts after the runtime warmed up. A separate minimal Windows
`CfConnectSyncRoot` / `CfDisconnectSyncRoot` loop retained two handles per pair
with flags zero and an empty callback table. Eight cycles produced counts 299
through 313, and the final count stayed at 313 after ten more seconds and
managed finalization. Each normal Cloud Files host cycle connects a probe and
an active root. The query mitigation and the connection lifetime address
different Windows resource paths.

## Evidence limits

The controlled scenario covers one installed-game fixture alias, its local
generation, and one loopback webhook. In-game verification, live external
actions, the Windows 10 and standard-user release matrix, long-running resource
tests, and the shared `nmake check` gate require their own evidence. See the
[manual checklist](game-manual-checklist.md) for the in-game scenarios.
