# Portable domain ports

The engine holds typed values from this crate. Wire conversion, OS adapters, concrete plugins and task scheduling live outside it. All exported traits are object-safe. Domain IDs and values are internal types. Validate wire constraints at the boundary before constructing them.

The shared engine and runtime ports live together in fl-domain so each consumer depends on the same definitions without importing the other. The host returns a typed HostCompletion for each submitted operation. Check both the operation ID and the response variant before applying a result. Drop late responses. A worker calls SecretPort directly and drops the future on cancellation or deadline. Only that worker receives the lease. Unsupported optional plugin operations are expected outcomes recorded in the trace.

- `HostPort::submit` is a nonblocking handoff. Reserve a completion slot first. Rejecting a request leaves no outstanding operation. Match asynchronous completions by operation ID. A process lookup obtains a lifetime, never a PID-only session.
- A `Clock` returns both wall time and monotonic elapsed time. Only monotonic values participate in deadlines. Replay uses independent sequential IDs and seeded jitter. A stage receives a separate state slot per compiled stage and grouping key. Dropping, holding and skipping work are ordinary outcomes.
- The runtime validates plugin settings and resolves secret references into worker-only leases before setup. A handle binds target identity and generation. Pass only validated, non-secret parameters in an intent. Keep lease bytes out of config, traces and diagnostics. The core retains neither connections nor leases.
- Treat the manifest as an upper bound. An optional capability query can narrow actions by entity and attach freshness, evidence and resource identity. The runtime applies deadlines and waits for cancellation acknowledgement before replacing an executor. A cancellation is a terminal intent outcome. It does not create a third success/failure variant in the wire ActionResult. Preserve the observed delivery separately and never retry on an ambiguous dispatch.
- The engine decides whether to restore after a chain of effects. Teardown must finish or the resource stays isolated. The recording fake never performs external actions. Its pending request storage is bounded and its observation log is scoped to one finite test scenario.

## Dependency evidence

Checked against crates.io on 2026-12-20. Download figures are approximate cumulative package fetches. Linked issues illustrate maintenance and response history.

| Package | Fit, release history and adoption | License and footprint |
|---|---|---|
| [thiserror 2.0.21](https://crates.io/crates/thiserror/2.0.21) | Stable 2.x derives implement standard errors for typed module failures. September 2026 release after 2.0.20 in August, 2.17B downloads. [Issue handling](https://github.com/dtolnay/thiserror/issues/461) | MIT or Apache-2.0. The derive uses the syn, quote and proc-macro2 toolchain at build time. |
| [secrecy 0.10.3](https://crates.io/crates/secrecy/0.10.3) | Explicit exposure and clearing on drop. October 2024 patch after 0.10.2. About 239M downloads. [Maintainer issue tracker](https://github.com/iqlusioninc/crates/issues/1406) | MIT or Apache-2.0. Private SecretBox backed by zeroize without serialization features. |
| [fastrand 2.5.0](https://crates.io/crates/fastrand/2.5.0) | Test-only deterministic bounded sampling. July 2026 release after April's 2.4.1. About 1.3B downloads. [Issue handling](https://github.com/smol-rs/fastrand/issues/128) | MIT or Apache-2.0. Default features off, no transitive dependencies. Never used for security tokens. |
| [tokio-util 0.7.20](https://crates.io/crates/tokio-util/0.7.20) | Awaitable cancellation in test fakes. October 2026 patch after July's 0.7.19. About 1.1B downloads. [Maintainer issue tracker](https://github.com/tokio-rs/tokio/issues/8936) | MIT. Testkit only, with Tokio, bytes, futures-core, futures-sink and pin-project-lite. No network features requested. |

The locked graph passed cargo-deny and cargo-audit on Windows x64 without elevation. Preserve applicable copyright, license and attribution notices in distribution. The domain only exposes project-owned types and standard library traits. Consult RustSec and upstream security reports again when updating.
