# Oplock lifetime regression

## Repeated breaks during a single open

On Windows 11 build 26200, a separate reader made 112 opens of a single
owned WAV at nominal intervals from 50 to 500 ms. Immediate rearming gave
154 callbacks. All 42 extras arrived before the corresponding open returned.
Access and share flags were absent. With a cancellable 1 ms or 2 ms pause
after forwarding the break, the same controlled sequence gave 112 callbacks
and no missed matches in each run. The opener is released before this pause.
Use the shorter pause on the affected file only. A second opener inside the
gap may be missed, and scheduler granularity can extend the gap. This does
not identify a process or guarantee one event per drop in a game.

## Native request ownership

The worker uses a dedicated overlapped CreateFileW handle and private event per request. File.OpenHandle with FileOptions.Asynchronous caused a test-host access violation when the CLR completion port interpreted the manually allocated OVERLAPPED as a CLR record. The separate-process test reproduces this failure on the old path. Never hand a CLR-bound handle a manually owned completion record.

[FSCTL_REQUEST_OPLOCK](https://learn.microsoft.com/en-us/windows/win32/api/winioctl/ni-winioctl-fsctl_request_oplock) requests read, write and handle caching. Closing the handle acknowledges a break. [CancelIoEx](https://learn.microsoft.com/en-us/windows/win32/api/ioapiset/nf-ioapiset-cancelioex) initiates cancellation only. Even ERROR_NOT_FOUND requires a terminal result from [GetOverlappedResult](https://learn.microsoft.com/en-us/windows/win32/api/ioapiset/nf-ioapiset-getoverlappedresult). A shutdown timeout never frees pending resources. The worker retains the event and native allocation until disposal. If a signalled break stalls before the worker observes it, the watchdog cancels delivery and tries a nonblocking completion read. Only a terminal result allows the handle to close. The worker and watchdog serialize cancellation and completion, share the cached result and retry incomplete reads without reusing a closed handle. The watchdog cannot recover a suspended process or a blocked OS call. Call StopAsync with the host's deadline and defer disposal until Completion if it returns false. Never block the UI while draining. One independent timer checks for a stalled worker every second. A healthy unsignalled operation can wait indefinitely. Failed rearming retries at 20 ms intervals for 400 ms, reports degradation once and continues with jittered 100 to 1000 ms backoff (±20%). The supervisor samples RearmRecoveries and RearmDelayed for positive evidence. A slow cancellation may report both a pending cancellation and a stalled worker. The event sink must be nonblocking.

Run `dotnet test FilterLight.slnx --filter NativeOplock --logger "console;verbosity=detailed"`. The isolated local run on 2026-12-20 opened an owned temporary file 136 times from a separate Node process, racing cancellation on 68 iterations. Maximum observed open time was 2.794 ms. The host process had 281, 281, 281, 282 and 282 handles after collection at cycles 8, 40, 72, 104 and 136. These measurements describe this run only. The real game hang and reload gates in the [manual checklist](../../../docs/testing/game-manual-checklist.md) remain unverified.
