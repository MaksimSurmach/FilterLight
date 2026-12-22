# Native application composition

Only native host requests may populate process, environment, settings and file evidence.
Use UTC RFC 3339 with a Z suffix and retain Windows creation-time precision.
The ABI keeps a single ordered actor. Plugin futures use a separate two-thread
executor. Reserve reply capacity before accepting host calls. Worker credential
replies bypass the actor and are never inserted into configuration or projections.
Call core.stop until the runtime drains before final ABI shutdown.

The host loads configuration, reports environment probes and registers sources
before calling `targets.start`. Until then the validated pipeline set is held
without scheduling plugin setup. A detector can be unavailable while a verified
process still supplies context. Session identity includes the process creation
instant. Log generation advances on rotation or truncation. Only parsed facts
are projected to actions. INI evidence is evaluated separately per game.

The production registry includes webhook, Home Assistant, WLED and MQTT. Integration
tests use loopback or controlled fakes. A confirmed game sound, a saved INI
selection and successful action delivery are separate observations.

## Dashboard commands

The loopback server and native host share one actor. The public controller
checks authorization, schema and execution mode before dispatch. Host-only
callbacks carry committed settings by transfer ID. The projection contains
only the revision, games, sources, filters and sounds. It excludes targets,
credentials and pipeline bodies. Plugin validation runs on the worker
executor with a five-second timeout.

An accepted editor patch receives a receipt. It becomes visible only after a
confirmed write or a matching read-back. The actor invalidates any affected
detector immediately on commit, so opens from its old generation cannot race
the Windows worker. Changing an unrelated setting preserves the active source
and the user's current pause or log-only mode. Restarting a detector preserves
other verified game sessions. Removing an executable ends its session.

The owner extended `filter.source_changed` on 2026-12-20 to cover an
installed generation whose sound IDs differ from the committed bindings.
The host receives `rpc.stale_generation` so it can retire only that detector.
The per-game warning directs the user to regenerate the copy and clears
when the core accepts a matching generation.

Dashboard subscriptions include the latest 50 summaries. Fetch a detailed
trace with `runs.get`. A status revision advances only when visible data
changes. UI credentials, request parameters and file contents are excluded
from local diagnostic history.

Sound uploads are scoped to one caller and expire after 60 seconds of
inactivity. At most four can be staged at once. The server requires contiguous
offsets, the declared byte count and a matching SHA-256 checksum. The host
still verifies and normalizes audio before accepting it as an owned asset.

## Storage recovery

The core initiates reconciliation when a storage reply misses its ten-second
deadline. The Windows worker serializes primary reads behind writes. Only
matching responses advance the transaction. Late completions return an ignored
receipt and increment a diagnostic counter. An unavailable read schedules a
new attempt ten seconds later while the previous revision stays active.

## Time adapter

[Jiff 1.1.1](https://crates.io/crates/jiff/1.1.1) supplies UTC parsing and
formatting through the runtime adapter. Rust std has no RFC 3339 parser and
the schema validator does not convert an instant. The previous option is
[unmaintained](https://rustsec.org/advisories/RUSTSEC-2026-0542.html).
Only the stable Timestamp API and std feature are used. Windows needs no
time zone database, system service, elevation or additional native library.

The registry reported over 382 million downloads across versions. Releases
1.0.3, 1.1.0 and 1.1.1 shipped between November 24 and December 9, 2026.
[Issue 807](https://github.com/BurntSushi/jiff/issues/807) closed within
three days. No security response SLA is assumed. The production tree adds
jiff and jiff-core. The lockfile also covers optional jiff-static and
portable-atomic packages. All offer MIT. Distribute their copyright and
license notices with included components. Check RustSec and cargo-deny
on every lockfile change.
