# Windows file-open smoke

Run these commands from the candidate checkout on Windows x64.

```powershell
pwsh -NoProfile -File tools/smoke.ps1 -Game poe1 -Detector CloudFiles
pwsh -NoProfile -File tools/smoke.ps1 -Game poe1 -Detector Oplock
pwsh -NoProfile -File tools/smoke.ps1 -Game poe2 -Detector CloudFiles
pwsh -NoProfile -File tools/smoke.ps1 -Game poe2 -Detector Oplock
```

The game defaults to `poe1`. Each run checks the requested game's session,
active detector, sound directory and game-specific pipeline. The fixture
uses a controlled reader. A passing run cannot establish in-game drop behavior.

Each cycle logs the environment checks separately from the detector probe.
If activation fails, compare the environment flags, probe outcome and elapsed
time with the startup problems for that cycle. The probe duration includes
cleanup and can exceed the two-second observation deadline.
The runner builds the locked native library and managed smoke executable.
Exit code `0` indicates a pass, `1` indicates a failed assertion or operation,
and `3` indicates that the requested detector could not be armed. Record the
exit code, effective detector, counts, timings and stable Problem codes.

## Fixture and pass criteria

The fixture uses the production host, native core, file detector and webhook
adapter with a disposable profile. The first cycle explicitly publishes the
fixture filter through the Windows adapter. Subsequent cycles use ordinary
startup to reopen the same generation. A separate reader opens owned WAVs, and
the process adapter supplies Windows PID, start time and image path for the
approved reader. An IPv4 loopback recorder returns two `204` responses, returns
`503` once and closes one connection before sending a response.

- Six accepted opens produce four requests, two `Done` runs and two `Failed`
  runs. The probe and unregistered reader produce zero requests. Cloud Files
  reports high-confidence attribution for accepted opens and
  `foreign_process` for the unregistered reader. Oplock reports low-confidence
  attribution for accepted opens and `game_not_running` for the unregistered
  reader when no verified session is running.
- A single open produces a payload count of one. A three-open burst with a
  50 ms delay between consecutive reader requests produces one batch of three
  in the 750 ms coalescing window. Treat opens inside the nominal 1 ms oplock
  rearm gap as a separate measurement. [Oplock rearm evidence](../../host/FilterLight.Tests/Oplock/README.md)
- Each restart preserves the active generation, the original filter bytes and
  the playable owned WAV. Cleanup unregisters verified Cloud Files roots before
  removing the temporary profile.
- For the restart handle check, use the first shutdown after both 16 full
  warm-up cycles and 45 seconds. Take the final sample after 16 more restarts.
  At every shutdown, sample raw handles after managed finalization and a
  six-worker rendezvous in the fixture process. The final count can exceed the
  baseline by at most three handles. The outer deadline is four minutes.

The elapsed warm-up accounts for late thread and event allocations observed
during an idle control without host restarts. Handle counts include all types.
Keep the baseline cycle, elapsed time and both raw samples in the evidence.

Use the [manual checklist](game-manual-checklist.md) for in-game verification,
the Windows and standard-user matrix, external integrations and the separate
24-hour soak. Record the candidate's `nmake check` result alongside the smoke
evidence. [Reliability test catalogue](../architecture/reliability.md#test-catalogue-and-release-gates)
