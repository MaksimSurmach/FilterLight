# Settings and compatibility in 0.4

Open **Settings → Preferences**. Numeric inputs show limits and defaults in their tooltips. Reset changes the form only. Save validates the document and its revision first. If another editor saved changes, reload the form before trying again. Reopen FilterLight after changing the port or host polling settings. A busy custom port falls back to a free loopback port.

## Configuration audit

| Fields | Consumer and effect |
| --- | --- |
| schemaVersion, revision, commitId | Storage validates schema compatibility and uses revision and commit identity to guard updates and recovery. |
| app.executionMode, acceptMaxAgeMs | Initial delivery mode and maximum age of accepted events. A pause still prevents dispatch. |
| app.uiPort | Loopback listener at startup. The usual range starts at 55505. |
| app.logLevel, logRetentionDays, logMaxTotalMiB | Windows profile history. Error and warning levels restrict severity. Info records changes, debug adds game count and event time, trace adds periodic samples. Hourly rotation removes expired or excess owned files. No raw log lines, device labels or payloads. |
| games.enabled, installPath, myGamesPath, logPath, iniPath | Per-game setup, process matching and local file location. Confirm paths before using a new installation. |
| sources.filterSound, clientLog, checkGameSettings, soundsDir, logPollMs, processPollMs | Select detector, enable log and settings observation, locate managed sounds and control watch intervals. |
| filters.source, generatedName, regeneration, bindings.blockId/eventName | Select source and output, opt into stable-change recovery and map filter blocks to events. Originals stay untouched. Reload the selected copy in game. |
| sounds.mode, custom.source, restoreMissing | Select the generated sound source and opt into missing-file recovery. |
| pipelines, ui.wizardCompleted, ui.lightPresets | Rule evaluation, setup progress and saved effects. |
| health.sourceIntervalSec, gameSettingsIntervalSec | Host detector and settings checks. |
| health.targetIntervalSec, probeTimeoutMs, degradedAfter, unavailableAfter, backoffInitialSec, backoffMaxSec, jitterPct | Target probe scheduling, deadlines, status thresholds and retry timing. A probe retry never replays an action. |
| notifications.deferWhileFullscreen, windowsEventLog | Windows notification routing and event reporting. |
| targets.id, name, plugin, enabled, config, secrets | Destination identity, display, registration and plugin-specific settings. Secrets are references to OS credentials. |
| arbiter.onConflict, maxQueue, startDeadlineMs, restoreAfter, resourceKey | Conflict policy, pending work limit, latest start, restoration and shared device ownership. |
| parallelism, timeoutMs, healthIntervalSec | Worker concurrency where supported, overall action deadline and per-target probe override. WLED, OBS and MQTT stay serial in the editor. |

## Compatibility fields and proposed migration

Keep v1 documents readable. Preferences preserves the following legacy fields and offers no misleading controls. In the next schema migration, show a preview, retain the previous document for rollback and apply only after validation.

- Superseded in 0.5. The language selector now saves app.language and supports automatic selection and an English fallback.
- Remove connectTimeoutMs as a separate user setting. Today it constrains validation against timeoutMs but does not impose a separate connection deadline. Keep the existing overall timeout and warn when the two differ.
- Drop retryCount and retryDelayMs with a visible migration note if configured. Generic action retransmission is unsupported. Unknown delivery must never cause an automatic retry.

## Windows sign-in

Startup is off by default. For the portable EXE use the tray startup menu to register, repair or remove the current user's quoted path with `--tray`. A moved or deleted EXE cannot repair itself. Launch its replacement normally and select the repair action. For MSIX use the Windows Startup Apps entry. Registration alone does not override a Windows disable. Check effective permission in Windows Startup Apps. Neither package has been tested through a real sign-out and sign-in.
