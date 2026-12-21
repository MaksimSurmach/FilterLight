# FilterLight core architecture

The portable Rust core owns application state and policy. The native Windows C# host supplies
platform facts and performs OS operations. The React dashboard reads projections and submits
commands. Webhook, MQTT and Home Assistant are registered at composition behind core-owned
action ports.

[Product specification](../spec/SPEC.md) · [Reliability](reliability.md) ·
[Wire contracts](../../schemas/README.md) ·
[Native composition](../../crates/fl-ffi/src/composition/README.md)

## Ownership and execution

| Boundary | Responsibilities |
| --- | --- |
| Windows host | Discover and confirm user-controlled paths, gather process and environment facts, observe owned files and approved context sources, publish filters and audio, persist configuration bytes, protect credentials, and own the native window and tray. |
| Core actor | Validate facts, own verified sessions and context, compile and evaluate pipelines, arbitrate actions, own configuration transactions, and derive health, problems, traces and views. |
| Workers | Perform plugin and host I/O outside the actor and return typed completions. A worker alone receives a credential lease. |
| UI and native presentation | Render application and tray views. Submit explicit commands through authorized interfaces. The native host has a minimal emergency policy when the core cannot run. |

The core is an in-process library. Native and browser callers use JSON-RPC 2.0 with shared
schemas, caller-specific authority and different transports. The C ABI submits native requests
and facts, and a dispatcher delivers callback replies independently of the actor. The UI uses
authenticated WebSocket connections. The controller does not own transport I/O. Shared Draft 7
schemas define exact names, allowed input and the compatible output surface.
[Domain ports](../../crates/fl-domain/README.md) ·
[Controller](../../crates/fl-rpc/src/controller/README.md)

```mermaid
flowchart LR
    H[Windows host] -->|Observations| D[Bounded data ingress]
    H -->|Native requests and replies| C[Reserved control ingress]
    U[Authenticated dashboard] -->|Commands| C
    D --> A[Core actor]
    C --> A
    A -->|Intents and probes| W[Plugin workers]
    W -->|Typed completions| C
    A -->|Host operations| H
    A -->|Snapshots and deltas| U
```

### Ingress, order and bounds

The actor is the sole writer of application state. It assigns `seq` and the monotonic
`receivedAt` on dequeue. Ordering follows `seq`, even when source timestamps or OS delivery
latencies differ. Only monotonic time drives deadlines. Wall time labels observations and
diagnostics, and tests inject a clock and deterministic identifiers.

- Source ingress holds up to 1024 observations. Upon data saturation it admits the newest and
  evicts the oldest data item, reports the eviction and counts sustained pressure. It never
  evicts control or config completions. The FFI submission reports the admission result without
  waiting for processing. The oplock producer acknowledges the break before posting the
  observation.
- Control input has reserved capacity. Reserve a completion slot before starting asynchronous
  work, and refuse new control work with a busy result if it cannot be reserved. Prioritize
  control messages. Correlate completions by operation, expected kind and generation. Ignore
  obsolete results.
- Timers participate in actor scheduling. Bounded message batches and deadline checks avoid
  extending a window or execution simply because ingress is busy. Session exit retires its
  dependent stage state and queued actions. The worker supervises active actions through their
  own lifecycle.
- Bound waiting intents per resource, held runs and stage keys, retained trace data,
  configuration transfers and UI subscriptions. Pipeline evaluation caps held runs at 256, stage
  keys at 1024 and steps per run trace at 32. Report observable overflow or `lagged`
  notifications and resynchronize without letting a slow reader stall the actor.

The driver checks the event ID expiry deadline before and after each batch. Pipeline,
arbiter and health deadlines remain with their owners. The application actor holds a
single bounded trace store for run history, summaries and intent feedback.

The host adapter decodes context commands and platform evidence. The detector policy
applies the configured mode to that evidence. Runtime reconciles typed storage, session
and host problems, retaining the original severity and subject. Target lifecycle and
execution feedback remain separate responsibilities on the same actor.

## From observation to event

An observation is an immutable host fact. `EventEnvelope` is the normalized core-owned record
with identity, ordering, receipt time, game, source, type, origin and test flag. A drop carries
the configured sound-event name. A run snapshots the game context used for conditions and
records its own coalesced count.

The first verified observation of a process lifetime counts as `game_started`, including
attachment to an already running game. A watcher poll for the same lifetime does not repeat
it. A confirmed exit cancels older work before dispatching `game_exited` with that lifetime's
last context. Exit actions and trailing windows can finish after the process is gone.
Shutdown and removal of a configured executable retire sessions without emitting exits.

Only new supported log lines produce `death` or `zone_changed`. The first recognized zone
establishes a zone change. A repeated zone or log reset does not trigger a pipeline.
The core processes a batch in line order and freezes the context after each update.
These four `game-context` events carry no drop name. They use the high half of the event ID
space and share a monotonic routing sequence with verified drops. Their receipt time comes
from the log packet or the process transition. They never qualify a filter sound.
Log only records matching runs without sending actions. Manual death and zone-change
verification remains pending in both games.
[Observation](../../schemas/domain/source-observation.schema.json) ·
[Event](../../schemas/domain/event-envelope.schema.json) ·
[Game context](../../schemas/domain/game-context.schema.json)

1. **Verify the source generation and file identity.** An open must refer to an armed owned
   sound in the active generation for the game. Reject stale generations when settings,
   published bindings or detector registrations change.
2. **Verify a game lifetime.** `SessionId` is `(pid, processStartTime)`. Match the full
   executable path against a confirmed installation. For Cloud Files, validate the reported
   reader against that lifetime. Unresolved attribution can await an asynchronous host lookup
   for up to 200 ms, with at most 32 pending candidates. Unknown or conflicting identity cannot
   establish a session. Preserve RFC 3339 UTC start-time precision across the ABI.
3. **Qualify oplock evidence.** Oplock carries no process identity. Require exactly one verified
   live lifetime for that game. Use native access and sharing facts when available.
   Metadata-only access is rejected. Without flags, suppress a probe only when the entire set of
   at least two distinct armed sound IDs opens within 50 ms and no file ID repeats. Release
   incomplete scans at the window boundary and admit a one-sound set without a hold. Oplock
   origin confidence is low. Cloud Files accepts verified opens without this hold.
4. **Enrich and route.** Recheck that the attributed lifetime is still verified before routing
   a drop. A Cloud Files lookup can establish that lifetime and route the first drop before the
   first process poll. Normalize supported lifecycle and context events with their verified
   lifetime. A known exit retains the verified identity of the lifetime that ended. The host
   tails approved `Client.txt` lines from the end of the file for a confirmed lifetime, with
   bounded byte offsets and line buffers. Rotation, truncation or session change
   resets context independently of detector generation. The parser extracts only approved facts,
   such as a zone change or death. The dashboard, traces and action payloads do not get raw logs
   or private chat.

Read only the approved user INI keys for filter selection and load evidence. Use separate facts
for saved selection, successful load and observed owned-file opens. Treat unknown or conflicting
evidence as such, and continue routing valid opens. Source and target readiness are distinct. An
idle game or quiet log alone says nothing about failure.

During setup the host reports bounded installation candidates, local filter filenames,
ownership evidence and approved settings through `games.discover`. The core resolves
the current saved selection against local files. It excludes generated copies, preserves
ambiguity and returns paths and statuses without raw INI values. The user confirms a
source before the host uploads its bytes for inspection. The core owns rule search,
selection identities and [copy generation](../../filters/README.md).

[Windows bootstrap](../../host/FilterLight.Host/Bootstrap/README.md) ·
[Reliability](reliability.md)

## Pipeline compilation and runs

The [pipeline schema](../../schemas/config/pipeline-config.schema.json) defines a trigger,
ordered stages and ordered actions. After structural validation, check identifiers and
references, condition depth, target resource relationships and each action's declared parameter
schema. Compile the result to an immutable revisioned pipeline set indexed by trigger. All
matching pipelines can contribute intents. Within an event, process pipelines by descending
priority and then stable ID, and preserve action order within a pipeline.

A real game event must carry a verified session snapshot for its game before pipeline matching.
This applies in Live and Log only even if the pipeline has no `require_game_session` stage.
Dry Run, confirmed Test Event and Test Action use their explicit test paths.

| Stage | Semantics |
| --- | --- |
| `require_game_session` | Require a valid game lifetime for the event. |
| `coalesce` | Fixed half-open window `[start, end)`. A zero duration disables it. Leading emits the first run immediately and suppresses further matching runs in the window. Trailing holds one run to the boundary and passes its accumulated count. Keys use pipeline, stage and session or game, with optional grouping by name. |
| `condition` | Evaluate typed event or context predicates with `all`, `any` and `not`. Unknown context propagates through the expression and skips by default. An explicit stage option can allow it. |
| `throttle` | Limit passes by interval, zone visit or session. A shared name binds stages with the same scope and grouping to one key. |

A continued or held run retains the context and compiled snapshot on which it began. Stable
`stageId` values allow unchanged stage state to survive a revision only when the trigger and
relevant stage prefix also match. Reset changed state and cancel its timers. In a three-second
leading window, seven events in the first three seconds and three around second six yield two
actions. An event precisely at the end belongs to the next window.

A stage can continue, drop, hold or return a typed failure. The run emits intents only after its
stages permit dispatch. An intent names a target, action, safe parameters, priority, resource,
timing and originating run/session. Track each intent independently from enqueue to terminal
outcome. One succeeded action and one expired or failed action can produce a partial run. Traces
record reasons such as coalescing, unavailable target, cancellation or failure without treating
every ordinary outcome as a Problem. [Run trace](../../schemas/domain/run-trace.schema.json) ·
[Action result](../../schemas/domain/action-result.schema.json)

### Time budgets

| Setting | Meaning |
| --- | --- |
| `acceptMaxAgeMs`, default 1500 | Bounds how long a received event remains eligible at admission. |
| `startDeadlineMs`, default 3000 | Bounds how long an intent may wait to start, measured from event receipt and adjusted for intentional pipeline hold. |
| `timeoutMs`, default 3000 | Bounds action I/O. The execution deadline also accounts for the intended effect duration. |

Expired work must not start. Elapsed sleep does not renew a deadline. An explicit test event
uses isolated stage state and the configured arbiters when real dispatch is permitted. A dry run
uses isolated state and does not dispatch. Completing a real test requires Live mode and
explicit confirmation. [Execution modes](reliability.md)

## Resource arbitration and plugin lifecycle

An arbiter owns each resource lane. Targets that refer to the same physical resource use a
shared `resourceKey`. Different resources can proceed independently. The default instant-action
parallelism is one, with explicit opt-in for higher parallelism when the resource allows it. An
effect that occupies the lane excludes concurrent writes to the resource.

The target configuration supports priority arbitration. Among waiting intents, dispatch higher
priority first and preserve earlier sequence at equal priority. When the per-resource queue
overflows, evict the lowest-priority waiting work, favoring fresh work if priorities tie. Expire
jobs that miss their start deadline. An unavailable target skips new work until recovery and
does not accumulate a backlog. A half-open recovery action starts immediately or is skipped.

A higher-priority intent can preempt an active effect only when the action supports
cancellation. Signal cancellation and wait for acknowledgement before dispatching a replacement.
Match lifecycle updates to `executionId` and target generation. An ignored late result cannot
undo a write already sent to a device. Isolate the resource if an old executor or teardown
cannot be confirmed stopped.

For actions that advertise restoration, capture state before the first effect. The worker keeps
the snapshot, and the arbiter retains a token scoped to the owning generation. Capture failure
prevents dispatch. A compatible chain reuses its snapshot and restores after the final effect
when configured. Wait for restoration to complete before handing off the resource. These are
framework capabilities. A registered action supports only the cancellation and restoration it
explicitly declares.

During setup, `discovery.scan` delegates a bounded Home Assistant, Hue or WLED DNS-SD query to the Windows host. `plugins.discover` runs the Home Assistant inventory reader on a worker against a saved target at the requested configuration revision. Both operations return only to the requesting session. [Discovery boundaries](discovery.md)

The `led_flash` effect owns one Home Assistant entity or one direct WLED controller for one sequence. Its per-action
`restore` option controls the final light command inside the worker. Generic chain capture
has no light entity ID, so this action advertises cancellation and leaves `supportsRestore`
false. Composition supplies the same duration calculation for previews and saved actions.
Flashes and pulses take `(2 × N − 1) × flashMs`, breathing takes `2 × N × flashMs`, and steady or toggle takes one hold. These times exclude transport overhead.
Composition substitutes one RGB value for a matching drop name on each invocation and removes the event map. Unmatched events and direct tests use the base color. The worker
reserves time for a final command and stops scheduling pulses on cancellation. See the
[LED editor](../testing/miboxer.md#visual-led-editor) for restoration limits.

Plugins supply a manifest with typed connection settings and action descriptors. Their lifecycle
includes validation, setup, execution and teardown, with optional read-only probes, capability
queries and state capture. The manifest is an upper bound on support. Capability evidence can
narrow an action to an observed entity and resource and has explicit freshness. Only registered,
supported actions with validated parameters reach workers. Resolve versioned secret references
on the worker, clear the lease when finished, and keep credential bytes out of intents and
diagnostics. [Plugin workers](../../crates/fl-runtime/src/plugins/README.md) ·
[Target schema](../../schemas/config/target-config.schema.json)

Track delivery separately from outcome. `NotSent` means dispatch did not occur. `Accepted` means
the transport or API accepted the request. `Confirmed` needs the defined stronger protocol
evidence. `Unknown` covers ambiguous dispatch, including timeout after send. User-reported
physical effect is separate. Preserve ambiguous delivery and retry only under an explicitly
supported policy with safe semantics. A recoverable plugin failure or panic stays on the worker
boundary. Native process faults need process isolation.

## Configuration and startup

The core owns schema version, defaults, migrations, revision, commit ID and the committed
snapshot. Game paths and source settings, filter bindings and sound choices are per game.
Targets declare resource and timing policy. Persist nonsecret settings and opaque versioned
credential references. [Configuration](../../schemas/config/config-document.schema.json)

A Windows desktop launch takes the per-user single-instance lock. A second launch signals the
existing instance to open its dashboard. If WebView2 is unavailable, the host can use the same
dashboard in the system browser. When no dashboard can start, a valid configuration can continue
running, and the host supplies native diagnosis and recovery.

1. The host checks ABI compatibility and sends OS capabilities. It reads primary and last-good
   slots separately. The core validates and migrates supported configuration, starts initial
   setup from defaults when appropriate and can recover a validated last-good snapshot.
   Unsupported future data stays intact in read-only recovery. A broken pipeline in a
   recoverable on-disk configuration can be disabled while unaffected pipelines run.
2. The host reports environment and detector-probe facts for enabled games. The core selects the
   source mode. The host verifies or publishes the owned filter and sound generation and reports
   per-game sources. Target setup begins after source reporting, including degraded or empty
   configurations.
3. A client submits a revisioned patch. Apply it to a copy, validate and compile before storage,
   reject the complete patch on a conflict or invalid candidate, and serialize accepted writes.
   The host checks the expected primary, stages and flushes data before atomic publication.
   Activate the new snapshot and publish revised status only after confirmed storage or matching
   read-back. If publication is indeterminate, read the primary and reconcile the commit ID
   before accepting another write.
4. When affected settings change, retire outdated source bindings promptly. Preserve unaffected
   sessions, actions and stage state. Prevent old target generations from accepting new actions.
   Let them settle and confirm teardown before replacement setup for the same resource. Host
   platform commands bind to the core's committed settings projection. The host checks paths and
   ownership before opening files or publishing assets.

[Windows storage](../../host/FilterLight.Platform/Storage/README.md) ·
[Windows bootstrap](../../host/FilterLight.Host/Bootstrap/README.md)

## Projections, diagnostics and UI

`AppState` belongs to the core. `AppView`, `TrayView` and status deltas are derived views.
Health combines passive observations and safe active probes with bounded recovery and jitter. An
operating system network fact is evidence about connectivity, separate from a specific plugin's
readiness. Network change, resume and game lifecycle can trigger rechecks. A health probe does
not perform an action. [Health composition](../../crates/fl-runtime/src/health/README.md)

The Problem registry deduplicates active episodes by code and subject and resolves them when the
cause clears. Severity reflects actual impact. Acknowledgement clears the new indication without
clearing the Problem. Escalation can permit a new modal for the same episode. Render English
messages from the shared catalog and supply fallbacks for unfamiliar codes. Report `Critical`
through a modal, with fullscreen deferral and a native emergency fallback. Report only `Error`
and `Critical` to the Windows Event Log. The tray reflects projection state independently of the
notification list. Keep sanitized diagnostic facts local. There is no dashboard or clipboard export.
[Reliability and notification policy](reliability.md) ·
[Message catalog](../../schemas/catalog/README.md)

The loopback server binds to IPv4 loopback and reports its actual port. For the default port it
tries 55505 through 55515, then requests a free port from the OS. The host opens WebView2 or a
system browser using a short-lived single-use launch code in the URL fragment. The page clears
the fragment and exchanges the code for an in-memory session token. The upgrade and exchange
require an exact matching `Host` and `Origin`. Static navigation without Origin is permitted.
There are no state-changing GET routes, persistent auth cookies or LAN dashboard binding.

Authenticate before accepting JSON-RPC on the socket. Enforce the UI method allowlist, actual
capabilities, per-method schemas, caller identity, the 64 KiB message limit and the 50 requests
per second limit per socket. Source injection, host completions and bootstrap operations require
native authority. No UI method can read a stored secret. Long commands return an operation
receipt and notify the initiating caller on completion. Subscribe atomically to get an initial
snapshot and deltas. Refresh on lag, unknown delta section, revision gap or reconnect. Additive
outputs retain backward compatibility within an API major. At documented output locations older
readers map new enum values to `Unknown` without gaining authority or interpreting success.
[Loopback transport](../../crates/fl-web/README.md) ·
[RPC schemas and methods](../../schemas/README.md)

The actor builds the initial UI snapshot on demand and skips background dashboard
projection without subscribers. Each refresh reuses unchanged device rows and run
summaries. The controller tracks changed sections across intermediate reads until
publication succeeds. The RPC layer retains the published revision and emits those
sections together. Native health and notification processing continues independently.

## Native ABI and shutdown

Check the C ABI major via `fl_abi_version` and negotiate the RPC version separately. Pass UTF-8
bytes as pointer and length. Inputs are copied before submission returns. Free native-owned
callback buffers through `fl_free`. Keep the registered callback and context alive until
shutdown and destruction complete. The dispatcher calls the host outside the actor. Contain Rust
panics and managed exceptions at the boundary, and distinguish malformed, busy, stopping,
faulted and timeout results.

Stop the host source producers and close external admission. Poll `core.stop` while the actor
still accepts needed completions. Cancel or drain effects within the shutdown budget, reconcile
pending storage and tear down targets after their executors stop. The native shutdown call joins
the actor and dispatcher before exclusive `fl_core_destroy`. If a callback or worker is stalled,
retain the state it may still access. The host can terminate the process as the last recovery
step. [ABI conformance tests](../../tests/contracts/ffi/README.md) ·
[Plugin shutdown](../../crates/fl-runtime/src/plugins/README.md)

## Verification

Replay core behavior with virtual time and check deterministic ordering, fixed windows,
generation changes, cancellation and terminal outcomes. Exercise queue saturation and injected
faults, including writes that complete after their deadline. Validate shared contracts through
native and WebSocket boundaries, including negative requests and additive output readers. Use
controlled fakes or loopback endpoints for automated integration tests. Record observed game and
hardware behavior separately. [Build and checks](../development.md) ·
[Acceptance evidence](../testing/release-evidence.md)
