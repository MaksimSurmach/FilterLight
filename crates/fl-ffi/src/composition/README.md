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

The production registry includes webhook, Home Assistant and MQTT. Integration
tests use loopback or controlled fakes. A confirmed game sound, a saved INI
selection and successful action delivery are separate observations.

## Time adapter

[humantime 2.4.0](https://crates.io/crates/humantime) parses UTC with fractional
seconds into SystemTime. Rust std has no RFC 3339 parser and the existing schema
validator does not convert an instant. Its default graph adds one pure Rust package
with no transitive dependency, native library, machine installation or privilege.
The public 2.x API covers both parse and format. The registry reported over
530 million downloads across versions. Releases 2.2, 2.3 and 2.4 shipped in
March 2025, September 2025 and July 2026 respectively. The
[maintainer tracker](https://github.com/chronotope/humantime/issues?q=is%3Aclosed)
shows closed contributions through #81. No response SLA is assumed. Use MIT or
Apache-2.0 and distribute the corresponding license and notices. Recheck locked
RustSec and cargo-deny results on every dependency change.
