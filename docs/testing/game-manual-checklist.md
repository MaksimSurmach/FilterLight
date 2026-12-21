# FilterLight manual acceptance checklist

Run acceptance against one candidate revision and record the results in the
[release evidence template](release-evidence.md). Find the release gates and
scenario IDs in the [reliability test catalogue](../architecture/reliability.md#test-catalogue-and-release-gates).

## Setup and order

1. Record the candidate commit, FilterLight version, Windows edition and full
   build, game version, and detector shown by FilterLight. Use a standard
   Windows user on Windows 10 22H2 and Windows 11. Keep separate evidence for
   each environment. Use the candidate's Windows build and approved fixtures.
2. Use an isolated FilterLight test profile with production targets and pipelines
   disabled. Use a disposable user filter and named test copies. Save the game’s
   original UI selection so you can restore it. Prepare owner-approved original
   audio, the approved bundled default, and one valid custom WAV and MP3. Use
   only user-owned or approved redistributable audio.
3. Put the owned sound directory on NTFS outside OneDrive and other sync roots.
   Resolve the actual Windows Documents known folder, including redirection,
   for game settings and generated filter copies. Before generation, record a
   local checksum of the source filter, for example with `Get-FileHash`. Confirm
   that the generated file is distinct and record the checksum comparison after
   testing. Keep paths and raw checksums out of shared evidence.
4. From the candidate checkout run `nmake check` in Developer PowerShell for
   Visual Studio. Run both [Windows file-open smoke modes](m1-smoke.md) for each game with
   the owned test inputs and loopback recorder.

   ```powershell
   foreach ($game in 'poe1', 'poe2') {
       pwsh -File tools/smoke.ps1 -Detector CloudFiles -Game $game
       pwsh -File tools/smoke.ps1 -Detector Oplock -Game $game
   }
   ```

   Record one helper-to-webhook result per mode, including counts and terminal
   traces. Run the [oplock safety gate](#oplock-safety-gate) before attaching a
   detector to an actual game. Stop game acceptance if the controlled oplock
   gate fails or the prerequisite fixture is unavailable. Use the documented
   candidate control to select each detector. Record the effective mode and
   mark the row blocked if the required mode cannot be obtained.
5. Use `LogOnly` for observation and pipeline-trace work. For a required
   end-to-end action, use an isolated loopback recorder or the explicitly
   authorized C19 target. Use the separate real-action control for C19 and
   return to `LogOnly` afterwards. Disable or remove all test actions before
   restoring the original profile.

Read the approved user filter and selected user INI keys only. Use the game’s
normal UI to select and reload filters. Never access game memory, inject or
hook the process, inspect or modify game binaries or assets, capture game
traffic, or capture the screen for event detection. Keep the original filter
read-only and write only the generated copy and FilterLight-owned files. Do
not test or change volume, mute or audibility, including after shutdown.
[Engineering boundaries](../../AGENTS.md#3-safety-boundaries--mandatory)

Use separate evidence for OS file opens, pipeline decisions, API acknowledgement
and downstream results. Cloud Files can report process attribution. Oplock has
no PID attribution. Distinguish an observed open from what the detector
inferred about it. Mark absent evidence explicitly and use the verdict rules in
the [evidence template](release-evidence.md#recording-a-verdict).

## Game and detector matrix

Run C09, C10, C11, C13 and C16 in each available row. Record separate C14 rows
for both games on each OS, since INI behavior does not depend on the detector.
Use the isolated helper for C12. Record the exact case details under each ID,
including a result for each C16 sound mode. Every row starts as `unverified`.

| Windows | Game | Effective detector | C09 | C10 | C11 | C13 | C16 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 10 22H2 | PoE1 | Cloud Files | unverified | unverified | unverified | unverified | unverified |
| 10 22H2 | PoE1 | Oplock | unverified | unverified | unverified | unverified | unverified |
| 10 22H2 | PoE2 | Cloud Files | unverified | unverified | unverified | unverified | unverified |
| 10 22H2 | PoE2 | Oplock | unverified | unverified | unverified | unverified | unverified |
| 11 | PoE1 | Cloud Files | unverified | unverified | unverified | unverified | unverified |
| 11 | PoE1 | Oplock | unverified | unverified | unverified | unverified | unverified |
| 11 | PoE2 | Cloud Files | unverified | unverified | unverified | unverified | unverified |
| 11 | PoE2 | Oplock | unverified | unverified | unverified | unverified | unverified |

| Windows | Game | C14 saved selection | C14 successful load | C14 failed load |
| --- | --- | --- | --- | --- |
| 10 22H2 | PoE1 | unverified | unverified | unverified |
| 10 22H2 | PoE2 | unverified | unverified | unverified |
| 11 | PoE1 | unverified | unverified | unverified |
| 11 | PoE2 | unverified | unverified | unverified |

## Oplock safety gate

**Prerequisites and setup.** Close both games. On each Windows environment,
use the [controlled helper-process harness](../../host/FilterLight.Tests/Oplock/README.md) with a temporary
FilterLight-owned NTFS directory and one readable test sound. The harness must
allow an independent process to open that file and simulate a blocked event
sink, delayed I/O completion and a stalled worker. Record the harness
revision, bounded watchdog and shutdown deadlines it applies, and the handle
baseline. From the candidate checkout run
`dotnet test FilterLight.slnx --filter Oplock`. Verify that the relevant
regression tests were discovered and ran. The unit test run supplements the
separate-process run.

| Case | Operation | Evidence and verdict |
| --- | --- | --- |
| Break acknowledgement | In the harness, stall the downstream event sink, then start a separate helper open on the watched sound. Keep the sink stalled until the helper reports whether it opened the file. | Pass when the trace shows acknowledgement before downstream work and the helper completes the open while the sink is still stalled. An opener waiting on the sink, a hung helper, or an acknowledgement after downstream work fails the gate. |
| Cancel and completion ordering | Stop the detector with a request outstanding. Use the harness to delay completion past the cancellation request, then release the completion. Repeat with normal completion racing cancellation. Repeat the open and stop lifecycle to observe resource usage. | Pass when I/O completion precedes disposal, the operation disposes once, and repeated start/stop returns to a stable handle baseline. The cancellation call alone is insufficient. Report opener delay, handle counts and the completion/disposal ordering. |
| Watchdog and hang | Use the harness stall mode on the detector worker while the helper attempts an open. Let the independent watchdog act. Observe the helper result and process/operation state at the recorded deadline. | Pass when the watchdog initiates controlled shutdown or recovery and the opener is released. Pending native resources remain owned until completion or controlled process termination. A stuck opener, early free or missed watchdog deadline fails the gate. Record `source.oplock.worker_stalled` (Error) or `source.oplock.cancel_pending` (Error) when the corresponding fault occurs. |

**Cleanup and result.** Stop at the harness deadline if the opener remains
blocked and end only the isolated test processes. Release any remaining
fixture fault and confirm the test sound can be opened independently with the
detector detached. Remove only the test directories. Record one verdict per
subcase and the final gate verdict. Do not reproduce a deliberate hang while
a game has a watched file open.
[Oplock recovery and release criteria](../architecture/reliability.md#test-catalogue-and-release-gates)

## In-game release gates

### C09 — Currency, item scope and negative controls

Repeat each case for each game. Record the game, filter revision, effective
detector, observation time, owned file opens, verified events and trace outcome.
Keep the other game closed. Use a disposable profile and a game-specific
`LogOnly` pipeline with no external actions. Only a human player operates the
game. Never risk valuable currency or use a public zone for an inventory test.

1. **Discovery.** With both clients closed, open setup and record the games,
   folders and saved selections. Repeat with one client running. A secondary
   Steam library should be found even when the registry location is blank.
   If the saved setting is `None`, require an explicit local choice. Check
   the original checksum and record the previous selection before proceeding.
2. **Class rule.** Inspect the local source and search for the Currency class.
   Check its other conditions and rule order. Bind a distinct event, generate
   a separate copy and compare the files. A class-only edit should change
   just its sound. For unsupported original audio, record the failure, then
   repeat with the bundled sound. Confirm the original remains byte-identical.
3. **Load control.** The player selects the generated copy and confirms a
   successful load in the game. Reload twice without any new items. Expect
   zero actionable drops. Record probe opens separately as in C11.
4. **Positive control.** In a safe private area where the game permits it,
   the player drops one common, expendable currency item and recovers it.
   If manual drops are disallowed or suppressed, record that and use a
   natural matching drop separately. Expect one verified event for the
   correct game and binding, one matching trace and no external action.
   Repeat with an unrelated non-currency item. Expect zero currency events.
5. **Single item.** Use a disposable exact two-value `BaseType` rule for
   two inexpensive currency types supported by that game. Isolate one
   value, leaving the other unbound, and generate a fresh copy. The player
   repeats the load control and tests both types in separate windows.
   Expect one event only for the isolated value. A class-only source does
   not provide an item-specific rule. Record fixture results separately.
6. **Recovery.** Restore the previous game selection through the game UI,
   close the client, stop the test profile and verify the source checksum.
   Mark any case lacking a witnessed drop or matching trace unverified.

### C11 — Filter reload without false drops

- **Prerequisites and setup.** Use a passing oplock safety gate and a real
  game/detector row. Prepare a generated filter with distinguishable owned
  sounds for several selected blocks. Select it in a safe area with no active
  drops. Enable a matching `LogOnly` trace.
- **Operation.** Reload the same filter through the game UI while no items
  drop. Record a trace window around each reload. Repeat, then obtain a known
  matching real drop in a separate observation window as a positive control.
- **Evidence and verdict.** Count raw reload opens, classified probes,
  reload-only opens treated as drop events, and positive-control opens and
  runs. Preserve safe flag names/values or their absence and note the detector.
  For oplock, record when the candidate used raw flags and when it used the
  full-set timing fallback. A reload-only probe must not become an actionable
  drop. The real drop must have corresponding open and trace evidence. Record
  measured flag differences and counts without assuming the two detectors
  expose the same flags or probe callbacks.
- **Cleanup.** End the trace window, and restore the preceding filter
  selection when leaving this test or changing detector.

### C14 — Saved and loaded filter selection

- **Prerequisites and setup.** Prepare one valid generated filter A and a
  different valid filter B. Use only disposable filters. Find the following
  files relative to the effective Documents known folder.

  | Game | User INI under Documents |
  | --- | --- |
  | PoE1 | `My Games\Path of Exile\production_Config.ini` |
  | PoE2 | `My Games\Path of Exile 2\poe2_production_Config.ini` |

- **Operation.** Read `item_filter` and `item_filter_loaded_successfully` only,
  before changing selection. In local PowerShell use the corresponding relative
  path from the table. Copy only sanitized key evidence to the report.

  ```powershell
  $documentsPath = [Environment]::GetFolderPath('MyDocuments')
  $settingsPath = Join-Path $documentsPath 'My Games\Path of Exile\production_Config.ini'
  Select-String -LiteralPath $settingsPath -Pattern '^\s*(item_filter|item_filter_loaded_successfully)\s*=' |
      ForEach-Object { $_.Line }
  ```

  For PoE2 substitute the second relative path from the table. If the INI or
  key is absent, record that observation. In the game UI select A, apply or reload it,
  switch to B, switch back to A, then exit normally. At each step record when
  the two keys changed relative to the UI operation, including delayed saves on
  exit. For load-failure evidence, use a disposable invalid filter through the
  official filter UI if the game exposes a recoverable rejection. Restore A
  immediately after observing the result. Never write to the INI or insert a
  simulated line into an actual game file.
- **Evidence and verdict.** Record the sanitized key names, whether each was
  missing, and each value's preserved format with the real filter label
  replaced by A/B aliases. Compare selection and successful-load signals with
  FilterLight's status after it settles. A matching selected and loaded
  generated filter should show as ours, a known other selection should show
  as other, and a verified load mismatch should report the failed load and
  resolve after restoring A. The UI must treat missing or unrecognized evidence
  as unknown. PoE2 1.0.0c saved local filenames on Save before login, even
  for an invalid test file. Verify rejection during a game session before
  treating the second key as independent evidence of a successful load.
  An unknown or missing field is valid diagnostic behavior but leaves this
  acceptance gate unverified until the saved and loaded representation is
  established. An open of A’s sound remains separate from the INI result.
- **Cleanup.** Restore the original selection through the game UI. Keep only
  the redacted key evidence and timing. [INI evidence policy](../architecture/reliability.md#game-and-saved-filter-evidence)

### C16 — Real opens for original, default and custom sounds

- **Prerequisites and setup.** Use a passing oplock safety gate, the real
  game/detector row, one selected item rule and the approved sound inputs.
  Prepare four separate generated filter revisions for original user audio,
  bundled default, custom WAV and custom MP3. Preserve the same matching rule
  when changing sound modes.
- **Operation.** Generate each copy. Verify it refers to a distinct
  FilterLight-owned working file for the event. In the game UI select the copy
  and obtain a real matching drop. Repeat for all four modes. If the matching
  item does not drop, keep that row unverified.
- **Evidence and verdict.** For each mode record the game, effective detector,
  filter revision alias, selected rule, owned file alias, observed OS open
  and matching trace. Pass only with evidence for all four modes and the
  unchanged source checksum. For oplock, use the controlled single-game
  window and record fallback attribution confidence. A test-action result or
  helper open cannot satisfy C16.
- **Cleanup.** Restore the original selection before removing any generated
  copies. Exit FilterLight normally. Verify an independent helper can still
  read the owned bytes after shutdown, restart the candidate and recheck
  owned file availability. Record the shutdown/readability check separately
  from the real-drop verdict.

## Other Windows and gameplay checks

Use the common setup. Record a verdict and evidence for each scenario and
complete its cleanup before the next test.

| ID | Prerequisite and setup | Operation | Evidence and verdict | Cleanup |
| --- | --- | --- | --- | --- |
| C04 | Candidate host and one disposable profile. | Launch a second instance while the first is running. | First instance activates. Only one host owns the sources and trace stream. | Exit the first host normally. |
| C05, A44–A46 | Standard user on each OS and the candidate's controlled environment-fault fixture. Leave system services and firewall settings intact. | Run the normal environment self-test. Separately inject primary failure with oplock available, then both detector failures. Restore the primary and use recheck. | Record E1–E9 as supported by the complete candidate. Successful fallback selects oplock and shows `source.fallback_oplock` (Warning) with cause and remedy. Loss of both shows `source.no_detector` (Critical), with UI impact limited to affected functions. Successful recheck selects Cloud Files and resolves the fallback warning. | Restore fixture health and verify normal startup without elevation. |
| C06 | A standard-user test profile where Documents already redirects to OneDrive, and disposable filter and sound files. | Generate and select a copy from redirected Documents through the game UI. Check the effective sound directory. | The game can select the generated filter. Sounds are outside OneDrive and other sync roots. Record only path categories. | Restore the previous game selection and remove test copies only. |
| C07 | Cloud Files on owned NTFS and the candidate probe harness. | Run the normal subprocess self-test on the owned probe. Compare the observed process with the helper. | Helper can open the file within the approved two-second probe timeout, the Cloud Files PID matches the helper, and the probe produces zero pipeline actions. Record PID match as a boolean. | Stop the helper and clear the test trace. |
| C09 | A generated filter with separately identified currency, unique and white-item blocks, plus a generic `Show` block. | Obtain a known item matching each block. Test the generic block in a separate filter variant where an earlier block cannot mask it. | For each rule record the real match, open evidence and expected trace. Distinguish a missing sample from a matching item whose open or trace was missed. | Restore the original selection and test filter variant. |
| C10 | A known mapping, visible item labels during play, a fixed-window coalescing rule, and a game area that supports a burst. | Observe a map combat sample with at least 10 visible matching drops in a burst. Record the window and any uncertainty in the manual count. | Record manually counted drops, attributable opens, accepted events, coalesced runs, misses and available timing. Check run counts against accepted events and the configured windows. Treat natural timing and missed-open rate as measurements, with no invented acceptance threshold. | Stop the trace and remove the temporary coalescing rule. |
| C12 | Controlled separate-process opener and one owned file. Run on both modes where supported. | Repeat opens at controlled intervals spanning 50–500 ms and record actual intervals and completed attempts. Use the same input sequence for each mode and distinguish detector losses from pipeline coalescing. | Record attempted opens, receipts, detector opens, accepted events and observed loss boundary. Check the fixture actually issued the requested sequence. No minimum loss-free rate is approved. | Stop the helper and drop temporary files after the detector shuts down. |
| C13 | A normal game zone with previously dropped items still on the ground, generated filter active, and no new drops at entry. | Leave and re-enter under normal play. Mark the entry window separately from new drops. | Record which opens and decisions occur at zone entry. Record any actionable drop without corresponding fresh drop evidence as a discrepancy. Treat game reopen behavior on entry as empirical. | Stop the observation and restore the test profile. |
| C22 | A disposable complex user filter with `Show`/`Hide`, real conditions, precedence and styling. | Record the source checksum. Generate the selected-block copy, then compare structure and content using a local text diff. | Original remains byte-identical. Copy preserves Show/Hide, order, conditions and presentation. Changes are confined to intended sound mappings and generated markers. | Discard the generated copy after exiting any game that selected it. |

## Integration, fullscreen, soak and diagnostics

### C19 — Home Assistant and MQTT

- **Prerequisites and setup.** Use a trusted Home Assistant endpoint with
  a safe test entity or event, and an authorized MQTT broker with a
  dedicated test topic and separate subscriber. Use isolated
  targets and the OS credential store. Agree on the expected state change or
  subscriber result before authorizing each real test action.
- **Operation.** Use the candidate's explicit test-action control for one HA
  action and observe the expected result independently of the HTTP response.
  For MQTT, publish a test marker with retain off in QoS 0 and QoS 1, and
  verify delivery in the independent subscriber. In the isolated broker
  fixture, disconnect, let a test action expire, then reconnect and send a
  new marker. Where local-only connectivity is being claimed, repeat the HA
  action in an authorized fixture without internet access while the test
  endpoint stays reachable.
- **Evidence and verdict.** Use separate records for the two integrations and
  record accepted outcomes, response/PUBACK and downstream observations
  independently. For MQTT, QoS 0 is `Accepted` for sending and QoS 1 is
  `Confirmed` after PUBACK. Expired publications must not be replayed after
  reconnect. A wrapper response cannot establish the expected state or
  subscriber result. An explicit test action does not provide in-game
  detection evidence. Mark only exercised integrations as validated.
- **Cleanup.** Restore the test entity if changed, stop the test subscriber,
  and remove the disposable profiles, topics or credentials through their
  normal test-environment controls. Return FilterLight to `LogOnly`.

### C21 — Fullscreen notification behavior

- **Prerequisites and setup.** Open a real game in fullscreen with a disposable
  filter copy and a loopback test target. Use two safe, reversible failures.
- **Operation.** While focused on the game, stop the loopback target and change
  the selected filter through the game UI to trigger a filter error. Observe
  whether focus changes. Then leave fullscreen and check the notification
  summary. Exercise Critical modal deferral as a separate case using only a
  safe host test fixture for a detector failure.
- **Evidence and verdict.** The active game keeps focus. Record the error codes
  and severities, any deferred modal, and the summary after leaving fullscreen.
  Expected warning/error updates remain visible through the relevant
  notification channels, with a Critical modal deferred under fullscreen
  policy. [Notification policy](../architecture/reliability.md#notifications-and-emergency-operation)
- **Cleanup.** Restore the loopback recorder and correct filter, clear the
  fixture fault, and record resolution of affected problems.

### C23 — 24-hour soak

- **Prerequisites and setup.** Use a stable Windows test environment, owned
  files, the controlled smoke helper and isolated loopback or fixture targets.
  Choose a repeatable load, including the detector and event rate, and record
  the warmed-up private memory and handle baseline.
- **Operation.** Run the workload for a 24-hour measured interval. Exercise
  configuration changes, sleep/resume and target reconnect during that
  interval. On a regular schedule, sample memory, handles, queue depth,
  observed losses and completed runs when the candidate exposes those data.
  Record interruption time, load rate and peak and settled counts.
- **Evidence and verdict.** Show recovery and completed runs after changes,
  resume and reconnect. Record baseline, high-water mark, settled counts and
  trend across comparable cycles. Sustained growth without recovery or a
  locked-up detector fails the soak. A short run or missing trend evidence
  remains unverified. Use the duration and resource bounds criterion in
  the [reliability test catalogue](../architecture/reliability.md#test-catalogue-and-release-gates).
- **Cleanup.** Stop the workload and exit the test host normally. Record final
  settled counts or cleanup status before removing the temporary fixture.

### C24 — Diagnostics and secret-handling evidence

- **Prerequisites and setup.** Use an isolated profile and unique synthetic
  markers for a secret in the credential store, an authorization value used
  only with an authorized local fixture, a token-bearing test URL and a chat
  marker in a synthetic log fixture. Use placeholders in the report. Include
  an ordinary harmless marker in one expected public field as a positive
  control.
- **Operation.** Exercise validation, normal diagnostics and a controlled
  request failure using the local fixture. If the application rejects an
  unsafe input, record that rejection. Export diagnostics. Inspect the
  generated bundle and working configuration locally for each sensitive
  marker and inspect stored references. Verify chat content is absent even
  when context diagnostics are present.
- **Evidence and verdict.** Record only category, present/absent result and
  any safe problem code. Pass when applicable diagnostics are present, none
  of the sensitive markers appears, and configuration stores secret
  references only. If any sensitive value appears, fail the gate and keep
  the bundle private.
- **Cleanup.** Remove synthetic secrets through the test profile, stop the
  local fixture and delete disposable exports. Preserve only sanitized
  findings. [Safety and diagnostics rules](../../AGENTS.md#6-errors-diagnostics-and-user-facing-text)

## Controlled evidence and deferred coverage

| Catalogue entries | Evidence disposition |
| --- | --- |
| C01 | Link cross-language contract results for the candidate. C01 remains unverified until the applicable Rust, C# and TypeScript checks have run. |
| C02, C03 | Link the FFI callback lifetime/GC tests and interrupted-I/O shutdown tests from the candidate. Review pending I/O ordering with the oplock safety gate. |
| C08 | Link the controlled classification replay of authorized, sanitized LedDrop samples. Mark missing or unusable replay input blocked. |
| C20 | Record hardware acceptance for a direct Tuya release. Record Home Assistant-mediated validation under C19. |
| D37–D42, D44 | Record separate results for a production discovery release. |
| D43 | The local HA case may be exercised as part of C19. Direct Tuya is deferred. |
| D45 | Cover secret redaction for manual target setup in C24. Discovery wizard coverage is deferred. |
| D46 | Cover expired MQTT actions on reconnect in C19. |
| D47 | C05 covers unprivileged manual configuration and detector probes. Discovery firewall prompt/refusal remains deferred. |

[Reliability catalogue C01–C24](../architecture/reliability.md#test-catalogue-and-release-gates) ·
[Discovery catalogue D37–D47](../architecture/discovery.md#failure-behavior-and-acceptance)
