# FilterLight product specification

FilterLight turns observed Path of Exile 1 and 2 events into user-configured actions. Its
primary use is detecting a drop through the sound selected by an item filter and forwarding the
event to an integration. The desktop application runs on Windows. The portable Rust core owns
event processing and policy, a C# host supplies Windows services, and the React dashboard
configures and inspects the application. See [Core architecture](../architecture/core.md) for
runtime contracts.

## Safety and product boundaries

| Principle | Requirement |
| --- | --- |
| P1. Leave the game alone | Use documented OS APIs and approved user-level data sources. Never read game memory, inject code, hook the game, inspect or extract game assets, intercept game traffic, or capture the screen for event detection. |
| P2. Observe owned sounds | Observe only sound files owned by FilterLight. Use official item filter directives. Read the user-selected original filter and approved context files without changing them. |
| P3. Preserve the original | Generate a distinct filter copy and verify that the destination does not alias the original. |
| P4. Keep audio independent | The game must be able to read installed sounds when FilterLight is closed or has exited unexpectedly. Installed sound files contain the full audio data locally. Verify this in the game as part of release acceptance. |
| P5. Run unprivileged | Normal operation uses the current user, without elevation, administrator privileges or a custom kernel driver. |
| P6. Isolate integrations | The core emits intents through shared plugin contracts. Concrete action and platform adapters belong at composition. |

Keep secrets in the OS-protected store and persist only versioned references in configuration.
Exclude credentials, private chat, raw log and INI contents, and sensitive request or connection
details from diagnostics. User-visible errors require a stable code, severity, localized message
and a test of the default English rendering.

Prefer maintained libraries behind replaceable adapters and record justified exceptions. Keep
features removable through composition, and exercise both success and failure paths. English is
the source language for code, operating messages and the default UI.

The dashboard language selector persists app.language independently of the game client.
Automatic follows supported system locales. English remains the fallback for missing
keys. Dashboard labels, bundled problem messages and tray commands use local catalogs.
Never translate configuration identifiers, player-defined names, paths, filter syntax
or log parsing rules. Selecting a display language does not enable non-English game
event detection.
[Engineering instructions](../../AGENTS.md)

## Sources and event behavior

Enable each source independently for each game.

| Source | Evidence | Application events |
| --- | --- | --- |
| Filter sound | An open of an owned file in the active sound generation, attributed to a verified game session under the detector's rules | `drop` with the configured event name for the selected filter binding |
| Game context | Approved lines from the game's `Client.txt`, plus process snapshots | Game start and exit, zone change and death. Attach available zone, town and hideout context to later events. |
| Filter selection | Approved keys from the game's user INI | Saved filter selection and separately qualified load evidence for status and troubleshooting |

A game session requires a PID, process creation time, and full executable path verified against
a confirmed installation. Sounds are detected from opens. Observing an open does not establish
that the sound was audible. FilterLight does not read or change game volume, mute or audibility,
and does not provide a built-in silent mode. A user-supplied sound uses the normal custom-sound
path.

Treat saved selection, successful filter load, a verified game open, action delivery and the
physical effect as separate observations. Read `production_Config.ini` for PoE1 and
`poe2_production_Config.ini` for PoE2 in the game's Windows Documents folder. An absent,
unreadable or unfamiliar value is `Unknown`. An INI mismatch can produce guidance while verified
opens still drive drop events. For PoE2, coincident selection and last-success values alone do
not establish that the current copy loaded in game.
[In-game verification](../testing/game-manual-checklist.md)

Pipelines match event type and optionally game and event name, evaluate conditions and produce
one or more actions. A rule can combine supported event and context fields using `all`, `any`
and `not`. Unknown context propagates through conditions and skips by default. Coalescing uses a
fixed window per pipeline and game session, with optional separation by event name. A leading
window runs the first event immediately and suppresses its followers. A trailing window waits
until the end and runs with the batch count. A new event never extends the current window.

Use a trailing five-second group followed by `{"event.count":{"op":"gte","value":3}}`
to require at least three events. Available comparisons are `gte`, `gt`, `eq`, `lt` and `lte`
against a positive 32-bit integer. Each event begins with a count of one. A leading group
immediately passes its first input count unchanged. A trailing group adds incoming counts,
saturating at 4,294,967,295. An event at the deadline starts a new group. Session exit
discards pending groups before dispatching its own event. The trace shows up to eight
evaluated count comparisons per stage, including the input count and result.

A throttle admits the first run reaching it even if a later condition or action fails.
Choose an interval of up to 24 hours (long enough for daily play, bounded to avoid stale
multi-day timers), once per zone visit or once per game session. Zero disables an
interval. All cooldowns are scoped to a game and session and optionally an event name.
Sharing requires the same name, scope and grouping. Highest priority wins on a simultaneous
event, then lowest pipeline ID. The winner sets the interval. A confirmed zone change
resets visit cooldowns. Unknown or superseded zones skip by default, or pass without
claiming a cooldown. The trace identifies a blocked cooldown by shared name or stage ID.
Session exit clears active state before exit pipelines run.

A condition can match a single exact `context.zone` or any of up to 32 exact
`context.zones`. Both respect the unknown-context policy. `time.local` compares the
local wall clock at event admission with an inclusive start minute and exclusive
end minute. Earlier ends cross midnight, equal times span 24 hours. Optional weekdays
refer to the start day (Monday = 1). The Windows host reports its current UTC offset
with network facts and checks it every minute, including after resume. Changes apply
to new events. A missing offset yields unknown. On a daylight saving transition a
skipped time never matches and a repeated time matches on both visits once the offset
is refreshed. Dry Run can substitute a local weekday and minute without changing the
host clock, cooldowns or live actions.

### Conditional actions and draft simulation

After all stages pass, an optional `branchIf` chooses between two sets of actions.
The condition supports the same nested AND, OR and NOT expressions as stage conditions
and sees the count after grouping. True selects ordinary actions. False selects actions
marked `onElse: true`. Unknown skips both paths and appears in the trace. Each path
must have at least one action, with up to 32 actions total. Each path keeps declaration
order. Pipelines without a branch retain their existing behavior.

**Simulator** validates the current draft against saved targets, then starts with
empty windows and cooldowns. Choose a game, an event and optionally a name, zone,
town and hideout flags, local weekday and time. Replay 1–16 identical test events
spaced 0–10,000 ms apart. Virtual time closes trailing groups immediately for the
viewer. Expand an event to inspect its decisions, selected path and planned actions.
No changes are saved or sent to devices. The simulator tests one draft, so a shared
cooldown cannot be claimed by another pipeline. **Dry Run** uses the saved pipelines
and a private copy of current windows. **Test Event** requires separate confirmation
and can reach real targets.

## Windows detection and setup

Opening setup requests local game discovery. Show detected installations, the My Games
folder and a verified local match for the saved filter selection when available. Allow
manual correction and require confirmation before saving or inspecting the source.
Offer item and class suggestions from the selected filter. Show the affected line and
whether the change affects one value or the whole rule. Only publish a separate copy.

The user confirms the game locations and selects a local item filter or the
[bundled starter template](../../filters/minimal.filter). Inspect a local copy of any online
filter the user wants to instrument. The setup flow covers source checks, event and sound
bindings, publication, target connection validation and the user's selection of the generated
filter in the game. Checking a connection and testing a real action are separate operations.

Cloud Files is the preferred Windows detector. In automatic mode the core selects it when
the Cloud Files APIs available since Windows 10 version 1709, running `CldFlt`, an NTFS sound
directory, sync-root ownership checks, directory access and the detector probe all pass.
Check the directory and its ancestors for another sync root, including OneDrive. Store sounds
outside those roots. Obtain Windows Documents and application-data locations through Known
Folders, including redirected Documents.
[Windows bootstrap](../../host/FilterLight.Host/Bootstrap/README.md)

Run the operational detector probe against a disposable owned file in a separate probe
directory. A short-lived child opens and reads the file within a two-second observation window.
Cloud Files attribution must agree with the known child identity. The probe creates no user
event. A bounded, unelevated helper performs sync-root metadata checks, and a supervised
per-connection helper owns the Cloud Files provider connection.
[Engineering decisions](../architecture/ADR.md)

In automatic mode a failed Cloud Files check triggers the oplock probe. If it passes, select
oplock and surface `source.fallback_oplock` with the failure reason and recovery steps. Oplock
lacks process attribution. It is less reliable for frequent drops and can delay a game open
until the break is acknowledged. Acknowledge the break before forwarding facts or doing
diagnostic work. The core accepts oplock candidates only with an unambiguous live session for
that game and suppresses recognized filter probes. If neither detector qualifies, disable sound
detection for that game and report `source.no_detector` with its impact. Context and other
unaffected automation can continue. Recheck on startup, material environment or source changes,
or an explicit user request.

## Filters and sound assets

- Preview a local filter switch only on explicit request. When bindings exist, a second local .filter in the same confirmed directory can be inspected before saving it. The generated copy is never a candidate. Keep the saved source until confirmation. During automatic recovery check ordered rule coverage as well as block identity. Decline ambiguous or shadowed bindings.

- Read the original filter as a snapshot. Replace the selected block's supported alert directive
  with `CustomAlertSound` and an absolute path to the owned event WAV. Preserve the original
  volume token and other block content. The planner documents handling for omitted built-in
  volume, unsupported alert variants, imports and duplicate or stale blocks.
  [Local filter plans](../../filters/README.md)
- Publish a separate copy in the game's local filter directory. The dashboard suggests
  `FilterLight.filter` and allows another name. Publish or verify the required sound generation before arming observation.
  The user selects the generated filter in the game.
- Reuse the user's readable custom audio through a local owned copy. Use the original bundled
  two-note whistle when a selected source uses a built-in alert or lacks reusable audio and the
  user has chosen no replacement. Built-in audio stays inside the game. Keep asset provenance
  and distribution terms with bundled files. [Sound provenance](../../sounds/LICENSES.md)
- Custom audio input is limited to 5 MiB and 50 ms through 10 s of audio. Report a warning above
  3 s. Prepare and validate the owned WAV outside the observation root before publishing it.
  Preview reads an owned copy outside the detector root. A verified backup can restore a damaged
  owned sound. [Audio preparation](../../host/FilterLight.Platform/Audio/README.md)
- Report `filter.source_changed` when the original changes or when the published sound
  generation disagrees with current bindings. Offer regeneration by default. In opt-in automatic
  mode a previously published local copy can be rebuilt after two matching snapshots three
  seconds apart. Require a final newline on a local source and an exact, unambiguous match
  for every saved binding. Never overwrite an unrecognized file. Recheck the source hash at
  publication. The player still needs to reload the copy in the game. Repair missing or damaged
  owned sounds only from their verified backup, respecting each event's `restoreMissing`
  preference. A binding mismatch disables
  only that game's sound source until a matching generation is accepted. Keep other sources and
  games operating.

## Targets, delivery and tests

| Registered target | Supported action family | Delivery evidence |
| --- | --- | --- |
| Webhook | HTTP POST with configured JSON and safe event-value substitution | Expected HTTP response |
| MQTT | Publish to a configured broker and topic | Client acceptance for QoS 0 or broker acknowledgement for QoS 1, with possible duplicates |
| Home Assistant | REST events, service calls, light and switch effects, MiBoxer actions | Home Assistant API acceptance |
| WLED | Local JSON API effects for [one RGB segment](../../plugins/wled/README.md) | Controller acknowledgement |

Targets are configured explicitly and validated against each plugin's manifest. Windows
can suggest Home Assistant endpoints, Hue bridges and WLED controllers from local announcements. Home Assistant supports explicit browser sign-in with PKCE or manual token entry. The wizard reads services, entity states and optional device registry metadata from a saved, enabled Home Assistant target on request.
Select the integration that matches the actual MiBoxer controller. Smart Life Wi-Fi can use
a Home Assistant color light or an imported scene. Other options include native flash or a
Zigbee2MQTT blink. The selected route performs one configured action without switching
protocols. Direct Tuya is outside the desktop registry. [MiBoxer setup](../testing/miboxer.md) ·
[Discovery boundaries](../architecture/discovery.md)

Lighting actions default to restoring the reported pre-effect state. Color, brightness and
fade controls depend on the target capabilities. Pulse and toggle support on/off switches.
One drop pipeline can assign a color to each named filter binding within its game scope.
Automation profiles share selected pipelines as inspectable JSON. Recipients map local targets,
review action parameters and import disabled pipelines before enabling them individually.

A timeout after dispatch can leave delivery `Unknown`. Retry unconfirmed work only under an
explicitly supported policy with safe semantics. A successful response or acknowledgement does
not verify a light flashed or a subscriber ran an automation. A user can record the observed
result separately. Unavailable targets cannot accumulate a backlog; other targets continue.

Use `DryRun` to inspect pipeline behavior without dispatch. `LogOnly` evaluates real
observations without dispatch. `Paused` continues health and observation while preventing new
actions. A synthetic test event or direct test action can dispatch only under the live-mode and
explicit confirmation rules. An integration probe must not fire real actions as a side effect.
Verify game-to-action behavior with a controlled in-game test and separately record hardware
observations. [Reliability](../architecture/reliability.md) ·
[Acceptance evidence](../testing/release-evidence.md)

## Storage and recovery

| Data | Windows location or owner |
| --- | --- |
| Configuration, last-good copy and migration backup | `%APPDATA%\FilterLight` |
| Versioned encrypted secret blobs | `%LOCALAPPDATA%\FilterLight\secrets`, Windows DPAPI for the current user |
| Owned sounds, staged uploads and diagnostics | Local FilterLight profile with owned subdirectories |
| Generated filter | Confirmed local game filter directory in Documents |

The core owns configuration semantics, validation, migration, revision and activation. The host
writes bytes atomically under an expected-primary check. Recover from a validated last-good
snapshot when policy permits. Treat an unsupported newer schema as read-only and preserve the
original file. Reconcile a timed-out commit with a serialized read-back before accepting another
write. [Configuration schema](../../schemas/config/config-document.schema.json) ·
[Windows storage](../../host/FilterLight.Platform/Storage/README.md)

Show active `Warning`, `Error` and `Critical` Problems in the dashboard. Use an application or
native fallback modal only for `Critical`, defer it during fullscreen game play, and route only
`Error` and `Critical` to the Windows Event Log. The tray reflects application state and active
impact. Acknowledgement clears the new indication while the underlying problem remains active.
Never claim completed game or hardware verification based on a controlled fixture.
[Reliability and notification policy](../architecture/reliability.md) ·
[Game and hardware checks](../testing/game-manual-checklist.md)
