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

## After isolating provider connections

Each Cloud Files connection now lives in a supervised apphost. Focused native
tests verified that closing the parent channel disconnects the root and allows
another connection. They also terminated a provider and verified that the host
received its failure. The smoke scenario still completed attribution,
coalescing, endpoint failure and file-integrity checks in both modes. No smoke
profiles or provider processes remained after the runs.

A fixed eight-cycle warm-up precedes six measured restarts. Every cycle reports
its handle count. The eighth sample is the fixed baseline and the fourteenth
must be within three handles of it. An extended Oplock diagnostic showed that
runtime handle counts can rise in steps before plateauing, including a +3 change
when a new managed pool thread appeared. The allowed growth remains +3 over the
six measured restarts.

| Detector | Single request latency (includes 750 ms coalescing) | Warm-up handles | Measured handles | C03 |
| --- | ---: | --- | --- | --- |
| Oplock | 809 ms | 359, 361, 362, 362, 363, 365, 365, 365 | 365, 365, 365, 365, 365, 366 | Pass (+1) |
| Cloud Files, first run | 795 ms | 371, 371, 376, 376, 376, 376, 376, 376 | 376, 378, 378, 380, 380, 380 | Fail (+4) |
| Cloud Files, serial recheck | 806 ms | 366, 368, 370, 371, 371, 373, 373, 373 | 373, 373, 373, 375, 375, 375 | Pass (+2) |

Each run verified six accepted opens, four loopback requests, two `Done` and two
`Failed` terminal runs. The first Cloud Files handle assertion failed after the
business checks and all fourteen shutdowns. Two additional OS threads appeared
with the last +2 increase in each Cloud Files run. The first run overlapped a
.NET verification build. The serial recheck passed using the same fixed
baseline and allowance. The difference between the two runs remains unresolved.

## Reader isolation recheck

On 2026-12-20, commit `5e05958` moved the Windows provider's blocking pipe
read to a dedicated thread, removed unread error pipes and checked child exit
after draining the reader. The following four consecutive local runs used
the same warm-up, sample points and raw handle allowance as above.

| Detector | Single request latency | Warm-up handles | Measured handles | C03 |
| --- | ---: | --- | --- | --- |
| Oplock 1 | 941 ms | 360, 363, 363, 366, 368, 368, 368, 368 | 368, 369, 368, 369, 368, 368 | Pass (+0) |
| Cloud Files 1 | 785 ms | 366, 368, 369, 371, 371, 371, 371, 371 | 371, 373, 373, 373, 373, 373 | Pass (+2) |
| Oplock 2 | 883 ms | 360, 363, 363, 363, 364, 366, 366, 366 | 366, 366, 366, 366, 366, 366 | Pass (+0) |
| Cloud Files 2 | 770 ms | 364, 364, 365, 367, 369, 369, 372, 375 | 375, 377, 377, 377, 377, 377 | Pass (+2) |

All four verified six opens, four loopback deliveries, two successful and two
failed runs, unchanged input and intact audio. These results cover 56 clean
shutdowns. They do not prove the cause of the earlier variation or replace
the longer release soak.

## Merged desktop host and fixed worker demand

The integrated desktop build passed delivery, but a further Cloud Files run
exceeded the restart allowance (371 to 377). The managed pool shrank from
five to four workers just before the baseline and returned to five later.
An eight-worker rendezvous alone did not constrain the pool. At `cab09de`
the changes were +6 and +5 for Cloud Files and +4 and +7 for Oplock. An
isolated 32-cycle Cloud Files diagnostic showed steady file and process
handle counts after warm-up while thread and event handles changed. These
results prevent drawing a long-term resource conclusion from short runs.

At `82e2973` the disposable smoke host fixes both managed worker bounds
at six and rendezvous takes place before every measurement. The app, reader
processes and I/O completion settings retain their defaults. Failure to set
the bounds or meet the five-second rendezvous deadline fails the test.
No handle is subtracted. The eighth sample is still the baseline and the
fourteenth must be within +3. All four consecutive runs on 2026-12-20 passed
delivery, cleanup, file integrity and this restart check.

| Detector | Single request latency | Warm-up handles | Measured handles | C03 |
| --- | ---: | --- | --- | --- |
| Cloud Files 1 | 770 ms | 373, 376, 379, 380, 380, 383, 385, 385 | 385, 385, 385, 387, 387, 387 | Pass (+2) |
| Oplock 1 | 763 ms | 364, 367, 369, 370, 372, 374, 375, 376 | 376, 376, 377, 376, 376, 376 | Pass (+0) |
| Cloud Files 2 | 770 ms | 371, 373, 375, 380, 380, 380, 382, 382 | 382, 382, 382, 384, 384, 384 | Pass (+2) |
| Oplock 2 | 781 ms | 369, 371, 373, 374, 377, 377, 377, 379 | 379, 379, 380, 380, 380, 382 | Pass (+3) |

## Longer restart sample after OWNER-9 preflight

On Windows 11 build 26200.6899 at `e246e40`, the eight-cycle baseline
was still sensitive to late allocations with the managed pool fixed at six.
Cloud Files measured 382 to 388, 381 to 387 and 385 to 387. The first two
failed the +3 limit. Oplock measured 376 to 377. All delivered four expected
webhook requests and preserved both source and audio.

An isolated 32-cycle Cloud Files diagnostic recorded 386 handles at cycle 8,
390 at cycles 14 through 22 and 391 at cycles 23 through 32. In a separate
20-cycle diagnostic, Windows Process Snapshotting of the fixture itself
showed two more thread handles and two more events from cycle 8 to 14.
File and process handle counts stayed at 80 and 4. These counts do not
establish ownership or long-term stability.

With 16 warm-up and 16 measured cycles, Cloud Files passed twice (389 to
390 both times). Oplock failed twice (377 to 381 and 378 to 382). The faster
Oplock cycle reached its baseline before a thread-count change around 30 s.
A control that stopped restarting the host after eight cycles and continued
sampling the idle fixture also saw two more threads and a thread/event pair
near that time. The later idle handle count fell below its initial value.

The runner now completes at least 16 full cycles and at least 45 seconds
of warm-up, without sleeping or choosing a baseline by handle count.
It logs the first qualifying shutdown and compares it with the shutdown
exactly 16 restarts later. Every shutdown still produces a raw sample.
Four additional handles still fail. There is no adaptive baseline, retry or
discount for thread handles. The outer fixture deadline is four minutes
for the longer run. Per-operation timeouts are unchanged.
Keep the independent 24-hour soak as a release check.

## Burst cadence

The [Oplock rearm check](../../host/FilterLight.Tests/Oplock/README.md)
found repeated breaks during a single open. After adding a cancellable
1 ms rearm pause, the unpaced smoke burst missed an open after two accepted
observations. Acceptance of an event does not imply the next watch is armed.
Both smoke modes now request a 50 ms delay between consecutive burst
inputs, the shortest nominal C12 interval. The 750 ms window must still produce exactly
one batch of three. All six accepted opens, four requests, two successes
and two failures are required. The fixture cannot establish loss-free
detection of back-to-back opens inside the rearm gap.

## Final controlled repeats on Windows 11 build 26200.6899

The four consecutive runs below used the production rearm change at
`b5f7e45` and the paced reader. Each fresh process recorded six accepted
events, two successful runs, two intentionally failed runs, no skipped
runs and four loopback requests. Original and generated audio checks passed.

| Detector | Baseline cycle | Elapsed at baseline | Raw handles at baseline and after 16 stops | Verdict |
| --- | ---: | ---: | ---: | --- |
| Oplock 1 | 28 | 45.552 s | 383 → 384 | Pass (+1) |
| Cloud Files 1 | 18 | 46.522 s | 386 → 389 | Pass (+3) |
| Oplock 2 | 32 | 46.202 s | 384 → 385 | Pass (+1) |
| Cloud Files 2 | 18 | 45.786 s | 387 → 390 | Pass (+3) |

## Evidence limits

The controlled scenario covers one installed-game fixture alias, its local
generation, and one loopback webhook. In-game verification, live external
actions, the Windows 10 and standard-user release matrix, long-running resource
tests, and the shared `nmake check` gate require their own evidence. See the
[manual checklist](game-manual-checklist.md) for the in-game scenarios.
