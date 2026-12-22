# FilterLight reliability

The Rust core loop owns mutable application state and decides what failures
mean. Windows supplies platform facts and performs OS operations. Workers
own I/O, native handles, sockets and secret leases. They return bounded,
typed results to the core. One failed source, target or UI component affects
only the automation that depends on it. The host can act independently when
the core cannot start or respond.

## Problems and impact

| Severity | Meaning | Example |
| --- | --- | --- |
| `Warning` | A feature works with reduced reliability or a related feature is missing. | Oplock fallback, recovery from last-good configuration, or missing game context while sound detection works. |
| `Error` | A specific function cannot operate until recovery or intervention. | A missing secret, unavailable target, failed configuration write or invalid pipeline. |
| `Critical` | The application cannot perform its essential work. | No usable sound detector, an incompatible core ABI or a faulted core loop. A separate aggregate problem can report that no configured automation can run. |

Failed conditions, coalescing, foreign processes, expired intents and expected
cancellation are execution outcomes recorded in traces. Informational events go
to logs. Individual action failures remain in their runs. Persistent or
actionable causes also enter the problem registry.

A `Problem` carries a stable dotted code, typed subject, severity, lifecycle,
safe message parameters and available remedies. Optional cause and impact
fields link related problems and identify affected pipelines. The placement
of a problem and its severity depend on actual impact. The presentation layer
renders English defaults and localizes the whole message by code. Unknown
codes retain their supplied severity and get a readable fallback. Use safe
parameters such as an OS error code, HTTP status or duration. Exclude secrets,
auth headers, token-bearing URLs and private chat.

Deduplicate active episodes by `(code, subject)`. Repeats update the count,
timestamps and evidence. Acknowledgement clears the new indicator and
suppresses a repeat modal. Severity, tray status and activity follow the
underlying condition. Escalation clears acknowledgement. Resolve an episode
on positive recovery evidence or removal of the subject. A recurrence
receives a new episode ID. Bound active records by known subjects and keep up
to 500 resolved episodes. Recheck actual component state on startup.

Use a typed component fault for failures. An expected stale result is scoped
to its operation or generation. Invalid user input returns an RPC fault with
safe field paths. Damaged persisted configuration raises a Problem. A
catchable plugin panic isolates the failed plugin. An invariant failure in
the core loop can move the core to `Faulted`. Native process crashes require
a separate process boundary for full isolation. Exceptions and panics must
stay inside their side of FFI.

## Delivery semantics

A run records action success or failure independently of component health.
`NotSent`, `Accepted`, `Confirmed` and `Unknown` describe delivery evidence.
A cancellation acknowledgement terminates the intent separately. Its trace
has `state: Cancelled` and `delivery`, without an `ActionResult`. If a
request might have left the process, an unconfirmed outcome uses `Unknown`.

| Integration | Evidence of delivery |
| --- | --- |
| Webhook | The configured endpoint returned an expected HTTP status. |
| MQTT QoS 0 | The transport accepted the publication for sending. |
| MQTT QoS 1 | The broker sent PUBACK. Protocol retries can produce duplicates. |
| Home Assistant | The API accepted the event or service call. |

A timeout after possible send leaves `delivery: Unknown`. Default to zero
automatic application retries. Permit a retry only for a safe, explicit
idempotency contract within the action's freshness deadline. An MQTT reconnect
must discard expired work. A broker acknowledgement or API reply does not
establish a downstream effect. Record subscriber, entity or physical
confirmation separately. For timed effects, distinguish start, completion and
restoration. Serialize actions and recovery through one executor per physical
resource and apply generation checks to late replies.

## Notifications and emergency operation

The application notification list reflects active Problems. Windows Event Log
receives Error and Critical episodes. The tray projects the worst active
severity, mode and active problem count. A Critical episode can open one
modal, with remedies drawn from the problem. Use the internal list for Warning
and Error and leave OS toast notifications disabled.

The host reports a foreground game and fullscreen geometry through documented
window APIs. While a game is foreground and fullscreen, update the list and
tray without stealing focus. By default, wait five seconds after it leaves
fullscreen, then show one summary of the Critical episodes still active.
Acknowledgement or resolution suppresses deferred episodes as applicable.

Try loopback port 55505, then 55506–55515, then a system-assigned port. Use
the system browser with a fresh one-time launch code when WebView2 is
unavailable. If binding fails, an already configured application can keep
working and offer a retry from the tray. The tray counts local history and
command failures and keeps their localized details available until recovery. A first run with no
available setup interface uses the native emergency dialog. The host also
handles missing or incompatible core binaries and unresponsive core shutdown.
An independent watchdog stops observation producers and offers recovery.
Keep bounded in-memory diagnostics when the log sink is unavailable.

## Health and recovery

Health distinguishes `Disabled`, `Starting`, `Waiting`, `Healthy`,
`Degraded`, `Unavailable`, `Blocked` and `Unknown`. Waiting for a game is
normal. A confirmed credential or configuration fault can block a dependent
feature immediately. Combine passive results with bounded, read-only probes
and track the source and freshness of evidence. A period without drops,
log lines or errors is insufficient to infer a change in health.

- With the default policy, three consecutive transient failures degrade a
  component and five mark it unavailable. Skip new intents for an unavailable
  target, using `target_unavailable`, and discard stale work.
- Schedule recovery after 5, 10, 20, 30, 60, 120 and 300 seconds by default.
  Add jitter to every probe and recovery delay, including the first probe.
  The default jitter is 20 percent. Inject the clock and randomness for tests.
- A half-open component admits one probe. Webhook without a safe health URL
  uses the next eligible live request after the cooldown. Normally require
  two successful checks to resolve a persistent problem. One successful live
  webhook request is sufficient when there is no separate probe.
- Recheck after network recovery, resume, game start, relevant config changes
  or a manual request. Expire stale work on resume and revalidate connections.
  Allow at most one probe per component, with real work taking precedence.
- Use passive webhook evidence or a GET to its separate health URL. Never
  send a test POST as a probe. Use MQTT connection and keepalive evidence from
  the existing session. Use an authenticated read-only Home Assistant check
  and distinguish 401/403, 429 with Retry-After, and transient 5xx.

### Game and saved filter evidence

Match the configured executable path and process lifetime `(pid,
processStartTime)`. The games can use the same executable name. A delayed
process lookup can enter the asynchronous verification queue for up to 200 ms,
with at most 32 pending observations. Missing process evidence remains
unknown. For Oplock without PID and multiple plausible sessions, record
`ambiguous_session` and skip the event.

Read only the approved keys from the game's user-owned INI under the Windows
Documents known folder, including redirected Documents. Open it read-only
with sharing enabled. The paths are relative to that folder.

| Game | Settings file |
| --- | --- |
| PoE1 | `My Games\Path of Exile\production_Config.ini` |
| PoE2 | `My Games\Path of Exile 2\poe2_production_Config.ini` |

The saved `item_filter` selection, `item_filter_loaded_successfully`,
an observed opening of the generated sound and in-game confirmation are
distinct evidence. Debounce saves for 500 ms and require two stable reads and
ten seconds after game start before reporting a selection mismatch. An unreadable,
missing, unsupported or transiently empty value remains `Unknown`. Report
conflicting evidence without suppressing a valid attributed drop.

PoE2 1.0.0c on Windows 11 saved a local filename with spaces and the
`.filter` extension after Save, and saved `None` when cleared. Selecting an
item without Save left the INI unchanged. Both keys could match even when a
test filter contained an unknown directive. Leave load status `Unknown` when
the only evidence is menu activity or matching saved keys. Apply PoE1 load-key
interpretation only to verified formats.

### Source readiness and native I/O

- Auto is the default for each game. During generation, try Cloud Files in
  the per-game local app data folder, then the user profile if on a different
  drive, then FilterLight/sounds/<game> under the confirmed My Games folder.
  A configured soundsDir pins the location. Check the actual volume even on
  NTFS. A sync-root query returning ERROR_INVALID_FUNCTION disqualifies that
  location for Cloud Files without changing drivers or requesting elevation.
  Probe Oplock only after all eligible Cloud Files locations fail. Explicit
  detector modes remain strict. Provisional checks do not change live health.
  On restart, follow the verified publication journal and generation marker.
  A change of directory or file layout requires a new filter generation.
  previousSoundsDir is a lookup hint only and never authorizes replacement.
- At startup, prefer Cloud Files after checking CldFlt, the platform API,
  NTFS, path ownership, registration and a separate known-PID open of the
  owned probe file. The probe has a two-second deadline and never enters a
  user pipeline. Run the environment and file checks again after relevant
  changes, a missing sync root or a user-requested recheck.
- If Cloud Files fails, automatically try Oplock. An available fallback raises
  `source.fallback_oplock` at Warning with the cause, lower reliability and
  the concrete repair action. Resolve it when Cloud Files is restored.
  Raise `source.no_detector` at Critical if both methods fail.
- Query Cloud Files root metadata through a short-lived unelevated apphost.
  Check the full ancestor chain and use only a bounded status reply with a
  two-second deadline. A failed or partial reply establishes no ownership.
  Use a separate unelevated apphost to own each Cloud Files connection.
  Recheck the root marker and registered owner before connecting, preserve
  native callback times, ignore host and provider opens, and stop on input
  EOF. Bound startup, shutdown and the observation pipe. Report provider
  failure or overflow in source health.
- Acknowledge an Oplock break before diagnostics, FFI or sink work.
  Yield briefly after successful delivery before rearming. Use an
  independent watchdog and retain the pending native operation's buffers and
  handles until terminal completion. Cancellation and shutdown have bounded
  waits. Leave resources owned by in-flight native work when a deadline runs
  out. Controlled process termination is the host's last resort.
- Tail only the approved user log and preserve file identity, byte offset
  and partial bytes. Read bounded chunks, publish complete UTF-8 lines,
  and skip malformed or oversized lines with diagnostics. Cap a line at
  64 KiB. Detect rotation, truncation and session changes. Start from the
  current tail to avoid replaying historic deaths. Missing context produces
  `Unknown`, including for a negated condition such as `not isTown`.

## State, configuration and modes

The core owns revisions, session and pipeline state, target generations and
the meaning of each notification. It exposes `AppView`, a tray projection
and bounded traces as data. Use snapshots and ordered deltas. Refresh after
`lagged`, a revision gap or reconnect. Presentation preferences stay with the
UI. `core.hello` advertises the API major and capabilities. Within a major,
keep existing field semantics and make compatible additions.

The shared [wire contracts](../../schemas/README.md) define the current
settings, capabilities and JSON-RPC methods. Use the explicit authenticated
WebSocket method allowlist and keep host operations private to FFI.
Long operations return an ID and publish correlated completion. Use a
one-time launch code on loopback. Keep authentication, authorization and
transport limits in effect regardless of which client renders the view.

Apply configuration patches atomically against a committed revision. Pass
typed field violations back to the editor. On write failure retain the last
committed settings. Reconcile an indeterminate write by rereading its commit
identity before a subsequent write. A damaged file can recover from a valid
last-good copy while preserving evidence. Preserve unsupported future schemas
without automatic downgrade. Persist only versioned secret references, with
credential bytes in the OS store and worker leases.

The modes define which inputs can cause external effects.

| Mode | Behavior |
| --- | --- |
| `Live` | Process real events and execute authorized actions. |
| `LogOnly` | Observe real events and produce traces without sending actions. |
| `DryRun` | Replay a synthetic event in isolated pipeline state without external I/O. |
| `TestEvent` | Use a marked synthetic event and isolated stage state. Any real action requires separate explicit confirmation and normal arbitration. |
| `Paused` | Continue observation and health, cancel waiting intents and suppress new actions. |

Real test actions cannot bypass Paused or LogOnly. Keep event-time context
stable for a run. Revalidate session, target generation and freshness before
execution. Assign event sequence at dequeue. Drop the oldest item on data
queue overflow and count the loss. Reserve a control completion slot before
launching asynchronous work. Keep accept age, start deadline and I/O timeout
separate. Use fixed coalescing windows, keyed by pipeline and game within a
session, with optional grouping by name. Coalescing takes place after ingress.

### Owned filters and sounds

Treat the original filter and its sound assets as read-only. Work from a
separate generated copy and files owned by FilterLight. Report
`filter.source_changed` when an original changes or existing generated
bindings no longer match. Stale bindings disable sound detection for the
affected game until regeneration. Other automation remains available.

`original` copies an approved user sound, `default` uses the bundled
licensed sound, and `custom` imports a user-selected file. Validate content by
decoding, with a 5 MiB limit, WAV PCM or MP3, mono or stereo, 8–48 kHz and
50 ms–10 s. Normalize output to 16-bit PCM WAV at 44.1 or 48 kHz.
Warn when the sound exceeds three seconds because an open file can hide
repeat detections. Stage uploads as
bounded 32 KiB chunks within the 64 KiB message limit. Clean up abandoned
uploads. Store imported sounds separately from their source.

Prepare and verify the owned sound set before atomically replacing the
generated filter. Keep the active and previous generation per game. Remove
older sets only after ownership is verified and the watcher confirms neither
game is running. Keep them if ownership or session state is unknown. Use
fully available files and an owned sound per event. Preserve filter semantics
and the selected block's volume. Detection records whether the game opened a
sound. Reading or modifying volume, mute or audibility is out of scope.
A user can import their own silent file with `custom`.

Read user settings, watch owned sound files and use documented OS APIs only.
Leave game memory, binaries, assets, archives and network traffic untouched.
Do not inject, hook or use screen capture. Run without elevation or a custom
driver.

## Test catalogue and release gates

Run the repository Makefile checks locally. Use deterministic replay with
virtual time, dependency and fault injection, common JSON Schema fixtures
across Rust, C# and TypeScript, and controlled integration peers. Automated
tests must avoid real external actions. For user-visible failures, assert the
code, severity and rendered English text, plus deduplication and recovery when
applicable.

| Suite | Coverage |
| --- | --- |
| Core behavior | Process attribution and PID reuse, bounded verification, deduplication, fixed leading and trailing windows, exact window boundaries, session and optional name grouping, unknown context, ordering and delayed runs, arbitration and expiry, cancellation and restoration, compatible state reuse on config changes, mode isolation, and deterministic seeded replay. |
| Fault isolation | Missing and corrupt config, stale revision, failed and indeterminate commits, inaccessible secrets, malformed or rotating logs, detector or sync-root loss, cancellation of native requests, interrupted asset publication, resume and stale effects, target recovery without replay, plugin panic or stall, and shutdown with in-flight callbacks. |
| Transport and security | Independent control-queue capacity, bounded data loss, lagged subscribers, malformed FFI requests, delegated host operation lifetime, rejected unauthorized WebSocket methods, one-time code and origin checks, loopback and browser fallback, and redacted diagnostics. |

| Evidence ID | Acceptance subject |
| --- | --- |
| C01–C04 | Cross-language contracts, callback lifetimes during GC, repeated shutdown during I/O and single-instance activation. |
| C05–C08 | Standard-user Windows 10 22H2 and Windows 11 environment checks, redirected Documents and sync-root ownership, independent native probe and recorded observation replay. |
| C09–C10 | Both games and selected drop classes, attributed opens, and measured loss, coalescing and latency in a natural burst. |
| C11 | Filter reload with both detectors and a genuine drop as positive control. Record false drops and available native flags. |
| C12–C13 | Observe repeat opens across 50–500 ms intervals and zone entry with existing items. Report evidence for the tested conditions. |
| C14 | Saved filter representation and Save timing in both games. Record load evidence independently. |
| C16 | A real attributable open for original, bundled default, custom WAV and custom MP3 modes. Preserve the source. |
| C19 | Authorized Home Assistant and MQTT trials that document API response, delivery and separate downstream observation. |
| C20 | Hardware validation for a future direct Tuya release, covering each claimed protocol, a single connection, cancellation and verified restoration. |
| C21–C22 | Fullscreen focus and deferred summary, and preservation of original filter semantics in a generated copy. |
| C23–C24 | 24-hour resource and recovery evidence, and redaction of secrets, user identifiers and private chat. |

Release acceptance requires local checks, controlled smoke, diagnostics
redaction, C11, C14, C16 and the independent Oplock safety gate. For the gate,
exercise an independent opener while the sink is stalled, delayed native
completion, cancellation races and a hung worker. Verify the opener is
released on time and pending native memory is retained until safe cleanup.
Use the known detector deadlines and record measured latency and losses
without assuming a universal threshold. C19 supports separate integration
validation claims. C23 is required for a production-readiness claim, and
C20 applies to direct Tuya only.

Record the candidate, environment, applicable variants, redacted evidence and
a verdict of pass, fail, blocked or unverified. A required blocked or
unverified result leaves its gate pending. [Manual checklist](../testing/game-manual-checklist.md) · [Release evidence template](../testing/release-evidence.md)
