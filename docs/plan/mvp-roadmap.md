# FilterLight MVP — roadmap and agent tasks

Status: **approved to start 2026-12-20** (owner). Decomposition by Astra (Codex gpt-6.3-astra), reviewed by Claude Code. Mirrored in Linear project **FilterLight MVP** (team MAX); the Linear issue for each task carries the same text. Agent-facing, therefore English (P10).

OWNER-2 approved 2026-12-20: MVP cut (§1), crate boundaries (§2), schema-first contracts, deferred features (§1.2) and default coalesce grouping `(pipeline, game)` per session with opt-in `groupBy: "name"`.

Owner adjustments applied by Claude: P4 release gate removed (owner: audibility/sound-after-crash is not our concern; we only react to the game opening our file).

Linear: [FilterLight MVP](https://linear.app/maxsurm/project/filterlight-mvp-dca25d24320d). Agent labels `fl:astra`, `fl:sol`, `fl:haiku`, `fl:owner`. Blockers are Linear "blocked by" relations matching §7. Linear milestone names differ from the long names in the task bodies: M1 "Detection → core → webhook", M2 "Plugins + reliability", M3 "UI + host", M4 "Discovery spike".

| Task | Linear | Task | Linear | Task | Linear | Task | Linear |
|---|---|---|---|---|---|---|---|
| OWNER-1 | MAX-1327 | FL-01 | MAX-1337 | FL-12 | MAX-1367 | FL-24 | MAX-1368 |
| OWNER-2 | MAX-1328 | FL-02 | MAX-1338 | FL-13 | MAX-1351 | FL-25 | MAX-1334 |
| OWNER-3 | MAX-1329 | FL-03 | MAX-1339 | FL-14 | MAX-1352 | FL-26 | MAX-1335 |
| OWNER-4 | MAX-1330 | FL-04 | MAX-1340 | FL-15 | MAX-1353 | FL-27 | MAX-1336 |
| OWNER-5 | MAX-1331 | FL-05 | MAX-1344 | FL-16 | MAX-1354 | FL-28 | MAX-1341 |
| OWNER-6 | MAX-1332 | FL-06 | MAX-1345 | FL-17 | MAX-1355 | FL-29 | MAX-1342 |
| OWNER-7 | MAX-1333 | FL-07 | MAX-1346 | FL-18 | MAX-1356 | FL-30 | MAX-1343 |
| OWNER-8 | MAX-1369 | FL-08 | MAX-1347 | FL-19 | MAX-1357 | FL-31 | MAX-1348 |
| OWNER-9 | MAX-1370 | FL-09 | MAX-1360 | FL-20 | MAX-1358 | FL-32 | MAX-1349 |
| | | FL-10 | MAX-1363 | FL-21 | MAX-1362 | FL-33 | MAX-1350 |
| | | FL-11 | MAX-1365 | FL-22 | MAX-1364 | FL-34 | MAX-1359 |
| | | | | FL-23 | MAX-1366 | FL-35 | MAX-1361 |

# FilterLight MVP — Implementation roadmap

**Planning date:** 2026-12-20  
**Target:** Windows 10/11, Path of Exile 1 and 2  
**Implementation agents:** Astra, Sol, Haiku  
**Independent reviewer:** Claude Code, for every task  
**Architecture authority:** Owner

## 1. MVP cut

### 1.1. Delivery boundary

The MVP should deliver one complete, usable workflow:

> Install FilterLight → select a local filter → generate a monitored copy → configure a target → validate a pipeline → detect a real drop → execute an action → explain the result through a run trace.

Use the proposed baseline with the following scope adjustments.

| Component | MVP decision |
|---|---|
| Platforms | Windows 10 1709+ and Windows 11, x64 initially. Portable Rust core. |
| Games | PoE1 and PoE2, independently configurable. Identical processing contracts. |
| Detection | Cloud Files primary, automatic oplock fallback with explicit degradation reporting. |
| Context | Process sessions, `Client.txt` zone/town/hideout/death, selected-filter evidence from user INI. |
| Filter generation | Local source filter, minimal bundled template, selected block bindings, original/default/custom sounds. |
| Pipelines | Immutable compiled snapshots, hot swap, `require_game_session`, fixed-window `coalesce`, `condition`, `throttle`. |
| Arbitration | `priority` policy, shared `resourceKey`, bounded Q2, cancellation-capable preemption, restoration. |
| Reliability | ProblemRegistry, HealthManager, notification policy, bounded memory, recovery, diagnostics. |
| Actions | Webhook, Home Assistant REST, MQTT, direct Tuya conditional on hardware spike. |
| Configuration | Versioned JSON, migration infrastructure, transactional persistence, last-good recovery, DPAPI secret references. |
| API | JSON-RPC 2.0 over FFI and authenticated loopback WebSocket. |
| Host | .NET 10 Windows application, native tray, WebView2, emergency dialogs, Event Log integration. |
| UI | Minimal React application with setup, status, problems, target configuration, JSON pipeline editor, test actions and traces. |
| Discovery | Manual connections plus LANwatch feasibility spike. Production discovery deferred pending evidence. |

### 1.2. Explicitly deferred

- Linux, macOS and Tauri hosts.
- Automatic filter downloads and updates.
- Full graphical pipeline designer.
- `correlate`, `exclusive`, `delay`, composite-event processing.
- Alternative arbitration policies `queue`, `latest`, `drop`.
- General-purpose effect library.
- Production LAN discovery, device fingerprint catalogue and automatic address migration.
- Generic dynamic capability-based action editor.
- Tuya Cloud onboarding.
- LAN-accessible UI.
- Automatic startup, installer polish, code signing and localization beyond English fallback.
- Original game sound acquisition.

These are proposed MVP exclusions requiring OWNER-2 approval wherever they narrow the documented v1 scope. Preserve the relevant extension points in contracts.

### 1.3. Discovery decision

**Include manual target configuration and the LANwatch spike only.**

[Discovery §8](../architecture/discovery.md) explicitly establishes LANwatch as the first candidate to evaluate. Implementing a separate HA-only mDNS production path immediately would risk duplicating transport, interface selection, lifecycle, deduplication and permission handling.

Production discovery also carries requirements beyond returning an IP address:

- Network-interface isolation.
- Device identity and trust.
- Protection against unverified endpoint changes.
- Bounded observation processing.
- Firewall behaviour without elevation.
- Identification of unsupported devices, as requested by the owner.

Manual configuration provides immediate access to all four integrations. The spike determines the reusable discovery implementation for the next increment.

### 1.4. Delivery expectations

The complete baseline represents approximately **50–65 agent-hours of implementation**, before independent review, hardware experiments and release testing. This is a planning estimate.

A one-day implementation target is credible for a thin M1 demonstration with multiple independent workers and an already prepared toolchain. Completing the entire baseline in one day with exactly one Astra, one Sol and one Haiku worker would be an aggressive and unreliable commitment.

| Milestone | Deliverable | Priority |
|---|---|---|
| M0 | Buildable workspace, schemas, generated contracts, ports, catalog | Immediate |
| M1 | Real Windows detection through Rust pipelines to a controlled webhook | Day-one target |
| M2 | Remaining integrations, game context, recovery and health | MVP completion |
| M3 | Usable Windows application and React UI | MVP completion |
| M4 | LANwatch feasibility verdict | Parallel research |

Start independent M2–M4 tasks as soon as their own blockers clear. Milestones describe deliverables, not mandatory synchronization barriers.

### 1.5. Authoritative decisions

Apply [reliability.md §9](../architecture/reliability.md) over conflicting earlier examples.

| Subject | Implementation rule |
|---|---|
| Q1-data overflow | Evict oldest source data, retain newest, count losses. |
| Q1-ctl | Reserve completion capacity before accepting asynchronous work. |
| Sequence | Assign `seq` inside the core loop on dequeue. |
| Coalescing | Fixed half-open windows. Default grouping by pipeline and game, isolated by session. Optional `groupBy: "name"`. |
| Oplock | Automatic fallback after Cloud Files failure. |
| Ambiguous oplock | Drop with `ambiguous_session`. |
| Target unavailable | `Skipped(target_unavailable)`. Never accumulate delayed actions. |
| Instant execution | Default parallelism 1 per target. |
| Health | Seedable jitter on every scheduled probe and recovery delay. |
| Delivery | Timeout after dispatch means `Unknown`. No automatic unsafe replay. |
| Notifications | Internal active-problem list. Critical-only modal. No toast. |
| Windows Event Log | Error and Critical only. |
| Game settings | Read approved user INI keys only. Never inspect audibility or game volume. |
| UI authentication | One-time launch code exchanged for an in-memory session token. Loopback only. |

Keep the explicit A09c grouping behaviour unless OWNER-2 resolves the remaining discussion in discovery §10 differently.

---

## 2. Repository layout

```text
FilterLight/
├── Cargo.toml
├── Cargo.lock
├── rust-toolchain.toml
├── deny.toml
├── global.json
├── Directory.Build.props
├── Directory.Packages.props
├── FilterLight.slnx
├── crates/
│   ├── fl-contracts/
│   ├── fl-domain/
│   ├── fl-engine/
│   ├── fl-runtime/
│   ├── fl-rpc/
│   ├── fl-web/
│   ├── fl-ffi/
│   ├── fl-testkit/
│   └── fl-discovery/
├── plugins/
│   ├── webhook/
│   ├── home-assistant/
│   ├── mqtt/
│   └── tuya/
├── host/
│   ├── FilterLight.Host/
│   ├── FilterLight.Contracts/
│   ├── FilterLight.Interop/
│   ├── FilterLight.Platform/
│   └── FilterLight.Tests/
├── ui/
│   ├── package.json
│   ├── package-lock.json
│   └── src/
│       ├── generated/
│       ├── api/
│       ├── features/
│       └── shared/
├── schemas/
│   ├── rpc/
│   ├── config/
│   ├── domain/
│   ├── plugins/
│   ├── fixtures/
│   └── catalog/
├── sounds/
│   └── LICENSES.md
├── filters/
├── tests/
│   ├── contracts/
│   ├── scenarios/
│   ├── fixtures/
│   └── smoke/
├── tools/
│   ├── contracts/
│   ├── check.ps1
│   └── smoke.ps1
├── spikes/
│   ├── tuya/
│   └── lanwatch/
├── docs/
│   ├── architecture/
│   │   └── ADR.md
│   ├── plan/
│   │   └── mvp-roadmap.md
│   └── testing/
└── .github/workflows/
    └── ci.yml
```

### 2.1. Crate ownership

| Package | Responsibility | Allowed dependencies |
|---|---|---|
| `fl-contracts` | Generated wire DTOs and schema access | Serialization and schema infrastructure |
| `fl-domain` | Domain types, core-owned ports, typed faults | Standard library, approved domain utilities |
| `fl-engine` | Deterministic business rules and mutable AppState | Domain, contracts, pure validation utilities |
| `fl-runtime` | Actor driver, workers, timers, bounded channels, plugin execution | Engine, domain, async infrastructure |
| `fl-rpc` | Transport-independent RPC controller | Contracts, domain, runtime interfaces |
| `fl-web` | Loopback HTTP, WebSocket, authentication | RPC and transport libraries |
| `fl-ffi` | C ABI, native composition root, plugin registration | Runtime, RPC, web and concrete plugins |
| `fl-testkit` | Virtual clock, seeded randomness, fake ports, replay helpers | Domain and test utilities |
| `fl-discovery` | Future discovery contracts and approved adapters | Domain, discovery libraries |
| `fl-plugin-*` | Individual action adapters | Domain contracts and vendor libraries |

`fl-ffi` produces `filterlight_core.dll` using `crate-type = ["cdylib", "rlib"]`.

No dependency from `fl-domain` or `fl-engine` to concrete plugins, Windows APIs, HTTP servers or UI frameworks.

### 2.2. C# ownership

| Project | Responsibility |
|---|---|
| `FilterLight.Contracts` | Generated DTOs, shared platform interfaces |
| `FilterLight.Interop` | Native DLL bindings, callback ownership and ABI lifecycle |
| `FilterLight.Platform` | Windows detectors, storage, process facts, file operations and probes |
| `FilterLight.Host` | Composition, application lifecycle, tray, WebView2 and emergency UI |
| `FilterLight.Tests` | Unit, integration, interop and Windows-specific tests |

### 2.3. Dependency shortlist

All entries are candidates subject to AGENTS.md §4 approval checks in the introducing task.

| Area | Preferred candidate | Project-owned boundary |
|---|---|---|
| Rust serialization | `serde`, `serde_json` | Wire DTOs and codecs |
| Schema validation | `jsonschema` | `SchemaValidator` |
| Rust code generation | `typify` or compatible generator | Contract build tool |
| C# code generation | NJsonSchema | Contract build tool |
| TypeScript generation | `json-schema-to-typescript` | Contract build tool |
| Runtime | `tokio`, `tokio-util` | `Runtime`, `Cancellation`, `Clock` |
| Bounded ingress | Tokio channels, `crossbeam-queue` where justified | `Ingress` |
| Errors | `thiserror` | Module-specific faults |
| Identifier generation | `uuid` | `IdSource` |
| Property testing | `proptest` | Testkit |
| JSON patch | `json-patch` | `ConfigEditor` |
| HTTP/WS | `axum`, `tower`, `tower-http` | `UiServer` |
| HTTP integrations | `reqwest` with verified TLS | `HttpTransport` |
| MQTT | `rumqttc` | `MqttTransport` |
| Tuya | `rustuya`, `rustuya-tokio` after spike | `TuyaTransport` |
| Windows bindings | `Microsoft.Windows.CsWin32`, BCL `LibraryImport` where necessary | `ICloudFilesApi`, `IOplockApi` |
| Secret storage | `System.Security.Cryptography.ProtectedData` | `ISecretStore` |
| Audio import | NAudio | `IAudioImporter` |
| Windows UI | WinForms NotifyIcon, Microsoft.Web.WebView2 | `ITray`, `IWindowHost` |
| Windows diagnostics | `System.Diagnostics.EventLog` | `IEventSink` |
| C# testing | xUnit, Microsoft.NET.Test.Sdk | Test project |
| Frontend | React, TypeScript, Vite | UI application |
| UI validation | Ajv | `ContractValidator` |
| Frontend testing | Vitest, Testing Library | UI tests |
| Discovery | LANwatch first, then `mdns-sd`, `ssdp-client`, `netdev` if rejected | `Discoverer` |

Relevant upstream references include [Typify](https://github.com/oxidecomputer/typify), [NJsonSchema](https://github.com/RicoSuter/NJsonSchema), [rumqttc](https://docs.rs/rumqttc/latest/rumqttc/), [rustuya](https://docs.rs/rustuya/latest/rustuya/) and [LANwatch](https://github.com/rvido/LANwatch).

Do not introduce `windows-rs` into the portable Rust engine. Windows-specific operations already belong to the C# host. Reconsider only if an approved native Rust adapter requires it.

Do not adopt a dependency merely because it appears in this table. Transitive licenses, including licenses introduced through TLS and certificate packages, require explicit checking.

---

## 3. Execution rules shared by every task

### 3.1. Required reading

Every implementing agent reads the following files from the repository before starting:

- [AGENTS.md](../../AGENTS.md)
- [README.md](../../README.md)
- [SPEC.md](../spec/SPEC.md)
- [core.md](../architecture/core.md)
- [reliability.md](../architecture/reliability.md), especially §§7–9
- [discovery.md](../architecture/discovery.md) when working on integrations, trust or discovery
- Applicable nested `AGENTS.md` files

The task-specific context below identifies the most relevant sections.

### 3.2. Branch and review protocol

- One agent works on one unblocked task at a time.
- Use `feat/fl-XX-description`, `test/fl-XX-description` or `docs/fl-XX-description`.
- Work against the approved contract revision.
- Changes to shared schemas require contract-owner review.
- Keep generated files under generator ownership.
- Each task introduces only its own dependencies.
- For shared manifests and lockfiles, serialize integration and regenerate lockfiles after rebasing.
- Every task receives independent Claude Code review.
- A task becomes an available dependency only after checks pass and review findings are resolved.
- Architectural disagreements go to the owner.

### 3.3. Mandatory verification

FL-01 creates `tools/check.ps1`. Every task runs it in addition to the focused commands listed in its Verify field.

The script executes the following applicable checks from the repository root:

```powershell
cargo fmt --all -- --check
cargo check --workspace --all-targets
cargo test --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
cargo deny check
cargo audit

dotnet restore FilterLight.slnx --locked-mode
dotnet build FilterLight.slnx --no-restore -warnaserror
dotnet test FilterLight.slnx --no-build
dotnet format FilterLight.slnx --verify-no-changes
dotnet list FilterLight.slnx package --vulnerable --include-transitive

npm --prefix ui ci
npm --prefix ui run typecheck
npm --prefix ui run lint
npm --prefix ui run format:check
npm --prefix ui test -- --run
npm --prefix ui run build
npm --prefix ui audit

git diff --check
```

After FL-03, also execute:

```powershell
pwsh -File tools/contracts/generate.ps1 -Check
```

**Common definition of done for every task**

- [ ] Acceptance tests and negative cases pass.
- [ ] `pwsh -File tools/check.ps1` passes.
- [ ] Dependencies satisfy AGENTS.md §4, with supporting evidence in the change description.
- [ ] Applicable lockfiles are committed.
- [ ] Every new user-visible error has a stable code, severity and exact English rendering test.
- [ ] No secrets, private logs, real credentials or unrelated changes appear in the diff.
- [ ] Claude Code independently reviews the change.
- [ ] Unexecuted manual and hardware checks are explicitly reported.

Code snippets below describe proposed project-owned interfaces. FL-02 through FL-04 establish their authoritative spelling.

### 3.4. Verification terminology

Test references `Axx`, `Bxx` and `Cxx` refer to [reliability.md §7](../architecture/reliability.md). References `Dxx` refer to [discovery.md §9](../architecture/discovery.md).

Tests use virtual time and controlled fakes unless explicitly identified as manual.

The proposed severity of a code describes its normal impact. Aggregate failure evaluation remains the responsibility of the ProblemRegistry and HealthManager.

---

## 4. Owner dependencies

These are owner-controlled prerequisites and acceptance activities, separate from coding assignments.

| ID | Owner item | Required outcome | Blocks |
|---|---|---|---|
| OWNER-1 | Prepare development toolchain | Install Rust stable MSVC through rustup, rustfmt, Clippy, cargo-deny, cargo-audit, MSVC build tools, Windows SDK, .NET 10 SDK, Node.js/npm, Git with SHA-256 repository support and PowerShell 7. Make them available to agents. | FL-01 |
| OWNER-2 | Approve roadmap and MVP scope | Approve this cut, crate boundaries, schema-first approach, grouping rule, deferred features and corresponding documentation changes. Publish the approved roadmap in the repository and Linear. | All implementation through FL-01 |
| OWNER-3 | Approve distributable default sound | Supply or approve an original or freely licensed whistle, with provenance and redistribution terms. No extracted game audio. | FL-18 |
| OWNER-4 | Provide Tuya test environment | Make a test lamp available, confirm IP, device ID, protocol version if known, and provide `localKey` through a secure local mechanism. Authorize a controlled read, command and restore experiment. | FL-28 |
| OWNER-5 | Provide Home Assistant test environment | Supply trusted HA URL, long-lived token through secure storage, and a safe test entity or event. | Manual C19 |
| OWNER-6 | Provide MQTT test environment | Supply broker address, port, TLS requirements, credentials if needed and a dedicated safe test topic. | Manual C19 |
| OWNER-7 | Confirm PoE2 saved-filter representation | Select a local filter in PoE2, observe when the approved user INI keys are saved, and provide sanitized examples for selected, successful and failed states. | Final PoE2 INI acceptance |
| OWNER-8 | Decide discovery implementation | Review FL-35 evidence. Approve LANwatch or the documented fallback library set and subsequent production discovery scope. | Future production discovery |
| OWNER-9 | Execute game and hardware acceptance | Run FL-34 checklist, including C11, C14, C16, C20 and the oplock hang test. Record evidence and release decision. | MVP release |

**Environment observations from this read-only session:** the repository contains the architecture documents and AGENTS.md, but `docs/plan/mvp-roadmap.md` is absent. Linear returned no matching `FilterLight MVP` project. Rust, Node.js and Git were unavailable on the current shell PATH, and no .NET SDK was listed. The historical detector sources were read directly from commit `93b4646` without restoring them.

---

# 5. Agent tasks

## M0 — Foundation

### FL-01 — Bootstrap workspace, Windows solution and CI

- Agent: Sol
- Size: M
- Milestone: M0 Foundation
- Blocked by: OWNER-1, OWNER-2
- Context: [AGENTS §§2,4,7–9](../../AGENTS.md), [core §§1,11,13](../architecture/core.md). All subsequent work needs a reproducible build and stable project layout.
- Goal: Create the proposed Cargo workspace, .NET solution and React/TypeScript application skeleton with working local and CI verification. Every package must build independently before feature implementation begins.
- Scope: Root build files, empty package/project scaffolding, `.github/workflows/ci.yml`, `tools/check.ps1`, `.gitignore`, `docs/architecture/ADR.md` and development setup documentation. Exclude business logic, actual detectors and integration implementations.
- Design: Use Cargo workspaces, the .NET SDK, WinForms targeting `net10.0-windows`, npm, Vite and GitHub Actions. Establish a Windows CI runner and separate portable Rust checks.

  ```rust
  // crates/fl-ffi/src/lib.rs
  pub const ABI_MAJOR: u32 = 1;

  // crates/fl-domain/src/lib.rs
  pub const API_MAJOR: u32 = 1;
  ```

  ```csharp
  internal static class Program
  {
      [STAThread]
      private static void Main() { }
  }
  ```

  Package names must match the layout and verification commands in this roadmap. Enable nullable references, analyzers, locked restores and strict TypeScript.
- Behaviour & edge cases:
  - Missing SDK or build tool produces an actionable build failure.
  - CI must fail on formatting, type errors, analyzer warnings or unresolved dependency audit findings.
  - No application Problem codes are introduced.
  - Do not scaffold fake production behaviour or globally suppress warnings.
- Tests:
  - `workspace_packages_build` — given a clean checkout, when CI restores and builds, then every project succeeds.
  - `check_script_propagates_failure` — given a deliberately failing temporary test, when the script runs, then it exits nonzero.
  - `native_artifact_name_is_stable` — given the FFI crate, when built for Windows x64, then `filterlight_core.dll` exists.
- Verify: `cargo build --workspace`, `dotnet build FilterLight.slnx -warnaserror`, `npm --prefix ui ci`, `npm --prefix ui run build`, `pwsh -File tools/check.ps1`. Inspect the clean-checkout Windows CI result.
- Done when:
  - [ ] All workspace members and solution projects build.
  - [ ] All three ecosystems have committed lockfiles.
  - [ ] CI and local verification run the same substantive checks.
  - [ ] Shared verification and independent review pass.

### FL-02 — Define versioned JSON schemas and contract fixtures

- Agent: Haiku
- Size: M
- Milestone: M0 Foundation
- Blocked by: FL-01
- Context: [SPEC §§3–4](../spec/SPEC.md), [core §§1.1,4,7,13–14](../architecture/core.md), [reliability §§2,5–6,9](../architecture/reliability.md). The three languages share one durable wire contract.
- Goal: Define JSON Schema documents for RPC envelopes, configuration, source observations, sessions, events, pipelines, manifests, Problems, health, views, traces and results. Provide representative positive and negative fixtures for each family.
- Scope: `schemas/rpc/`, `schemas/config/`, `schemas/domain/`, `schemas/plugins/`, `schemas/fixtures/`, `tests/contracts/fixtures/` and schema documentation. Exclude generators, runtime validation and implementation logic.
- Design: Use a common JSON Schema dialect supported by the selected generators and validators. Prefer Draft 7-compatible constructs for the initial contract. Define lower-camel-case wire fields and stable string identifiers.

  ```ts
  interface SessionId {
    pid: number;
    processStartTime: string;
  }

  interface EventEnvelope {
    id: string;
    game: "poe1" | "poe2";
    source: string;
    type: string;
    origin: Origin;
    test: boolean;
  }

  interface ConfigDocument {
    schemaVersion: number;
    revision: number;
    commitId: string;
    games: Record<string, GameConfig>;
    targets: TargetConfig[];
    pipelines: PipelineConfig[];
  }
  ```

  Distinguish source facts from core-assigned event sequence and timestamps. Define `secret://` references, stable `stageId`, `context.isTown`, `context.isHideout` and explicit unknown values.
- Behaviour & edge cases:
  - Reject invalid enum values, missing identifiers and malformed secret references.
  - Reject plaintext credentials in target configuration.
  - Preserve additive response compatibility within one API major.
  - Distinguish invalid RPC input from a persistent application Problem.
  - Reserve `config.invalid` — Error and `config.unsupported_version` — Error.
- Tests:
  - `valid_v1_config_matches_schema` — complete representative document → valid.
  - `plaintext_token_rejected` — target containing inline credentials → invalid.
  - `unknown_context_round_trips` — unknown town and hideout values → preserved.
  - `invalid_session_missing_start_time` — PID-only session → invalid.
  - `older_client_accepts_added_response_field` — additive wire field → compatible. C01.
- Verify: `npm --prefix ui test -- --run`, `pwsh -File tools/check.ps1`. Validate all fixtures with a pinned schema validator and review the published method inventory.
- Done when:
  - [ ] Every required contract family has positive and negative fixtures.
  - [ ] Core-owned and host-owned fields are distinguishable.
  - [ ] All wire names and versioning rules are documented.
  - [ ] Shared verification and independent review pass.

### FL-03 — Generate Rust, C# and TypeScript contracts

- Agent: Sol
- Size: M
- Milestone: M0 Foundation
- Blocked by: FL-02
- Context: [core §1.1](../architecture/core.md), [reliability §§5.5,7 C01](../architecture/reliability.md). Hand-maintained DTOs would allow silent contract drift.
- Goal: Generate compile-ready DTOs for all three languages and establish cross-language schema conformance tests with deterministic regeneration.
- Scope: `tools/contracts/`, `crates/fl-contracts/`, `host/FilterLight.Contracts/Generated/`, `ui/src/generated/`, `tests/contracts/`, generator-specific dependencies and CI contract checks. Exclude business models and validation policy.
- Design: Evaluate Typify for Rust, NJsonSchema for C# and `json-schema-to-typescript` for TypeScript. Use `jsonschema`, NJsonSchema and Ajv for fixture validation behind project adapters.

  ```rust
  pub trait SchemaValidator {
      fn validate(&self, schema: SchemaId, value: &JsonValue)
          -> Result<(), Vec<FieldViolation>>;
  }
  ```

  ```csharp
  public interface IContractValidator
  {
      ValidationResult Validate(string schemaId, JsonElement value);
  }
  ```

  ```ts
  export function decode<T>(
    schemaId: string,
    value: unknown,
    validator: Validator<T>
  ): T;
  ```

  CI regenerates into temporary output and compares against committed artifacts.
- Behaviour & edge cases:
  - Fail generation on unsupported schema constructs or unresolved references.
  - Wire representations must agree on nullable values, enum strings and timestamp formats.
  - Malformed inbound data returns `rpc.invalid_params` as an RPC rejection.
  - Detect generation drift without rewriting files in check mode.
- Tests:
  - `all_languages_accept_positive_fixtures` — same fixture corpus → identical acceptance. C01.
  - `all_languages_reject_negative_fixtures` — invalid values → matching rejection paths.
  - `unknown_response_properties_are_ignored` — older DTO → compatible response.
  - `generation_is_deterministic` — two runs → identical output.
- Verify: `pwsh -File tools/contracts/generate.ps1`, `pwsh -File tools/contracts/generate.ps1 -Check`, `cargo test -p fl-contracts`, `dotnet test FilterLight.slnx --filter Contracts`, `npm --prefix ui test -- --run contracts`, `pwsh -File tools/check.ps1`.
- Done when:
  - [ ] All generated packages compile.
  - [ ] C01 runs in all three languages.
  - [ ] CI detects stale generated artifacts.
  - [ ] Shared verification and independent review pass.

### FL-04 — Establish domain contracts, plugin ports and deterministic testkit

- Agent: Astra
- Size: M
- Milestone: M0 Foundation
- Blocked by: FL-02
- Context: [core §§1–5,11](../architecture/core.md), [reliability §§2.4,5](../architecture/reliability.md), [discovery §3](../architecture/discovery.md). This is the main parallelization boundary.
- Goal: Define portable domain types and small project-owned interfaces that allow the runtime, plugins, pipeline engine, configuration and reliability components to develop against fakes.
- Scope: `crates/fl-domain/`, `crates/fl-testkit/`, public interface modules in `fl-engine` and `fl-runtime`, approved dependencies and contract documentation. Exclude concrete I/O, actor execution and production plugin implementations.
- Design: Use Rust value types, typed IDs, `thiserror`, standard futures or an approved object-safe async adapter. Supply virtual clock, deterministic ID source, seeded jitter and recording host/plugin fakes.

  ```rust
  pub trait Clock {
      fn now(&self) -> MonoTime;
      fn utc_now(&self) -> Timestamp;
  }

  pub trait HostPort {
      fn submit(&self, request: HostRequest)
          -> Result<OperationId, SubmitFault>;
  }

  pub trait ActionPlugin: Send + Sync {
      fn manifest(&self) -> PluginManifest;
      fn validate(&self, ctx: ValidateContext) -> PluginFuture<Validation>;
      fn setup(&self, ctx: SetupContext) -> PluginFuture<TargetHandle>;
      fn execute(&self, request: Execution) -> PluginFuture<ActionResult>;
      fn probe(&self, request: Probe) -> PluginFuture<ProbeResult>;
      fn teardown(&self, target: TargetHandle) -> PluginFuture<()>;
  }

  pub trait Stage {
      fn process(&self, run: &mut RunCtx, state: &mut StageState)
          -> Result<StageDecision, StageFault>;
  }
  ```

  Define `Delivery`, `ExecutionId`, `Generation`, `ResourceKey`, `SecretRef`, `Health`, `Problem`, `Intent`, `Cancellation` and versioned capability descriptors.
- Behaviour & edge cases:
  - No Windows, UI or vendor-specific public types.
  - Secret values must be excluded from `Debug`, serialization and snapshots.
  - Distinguish `NotSent`, `Accepted`, `Confirmed` and `Unknown`.
  - Reserve `core.invariant_failed` — Critical and `plugin.execution_failed` — Error.
  - Expected business outcomes remain typed outcomes.
- Tests:
  - `virtual_clock_advances_without_sleep` — injected advance → deterministic deadlines.
  - `same_seed_produces_same_sequence` — repeated inputs → identical IDs and jitter. A38.
  - `secret_debug_is_redacted` — secret wrapper → no value in debug output.
  - `fake_plugin_records_cancellation` — cancelled execution → observable terminal response.
- Verify: `cargo test -p fl-domain -p fl-testkit`, `cargo clippy -p fl-domain -p fl-testkit --all-targets -- -D warnings`, `pwsh -File tools/check.ps1`. Inspect dependency direction using `cargo tree -p fl-domain`.
- Done when:
  - [ ] Consumers can implement every port using controlled fakes.
  - [ ] Common faults and execution contracts are stable.
  - [ ] Domain types contain no platform dependencies.
  - [ ] Shared verification and independent review pass.

### FL-05 — Create English message catalog and rendering tests

- Agent: Haiku
- Size: M
- Milestone: M0 Foundation
- Blocked by: FL-02
- Context: [AGENTS §§6,8](../../AGENTS.md), [reliability §§2–3,5.5,9](../architecture/reliability.md). Every visible failure needs consistent, testable English text.
- Goal: Establish a shared English catalog, named-parameter rendering, unknown-code fallback and reusable golden-test infrastructure for the React UI and native emergency host.
- Scope: `schemas/catalog/`, `ui/src/shared/messages/`, `host/FilterLight.Host/Messages/`, `tests/contracts/messages/`. Exclude problem registration, notification scheduling and translated catalogs.
- Design: Use versioned declarative JSON, generated or embedded native resources, and project-owned renderers. Prefer existing framework formatting facilities.

  ```ts
  export function renderProblem(
    code: string,
    severity: Severity,
    params: SafeParams
  ): RenderedMessage;
  ```

  ```csharp
  public interface IMessageCatalog
  {
      RenderedMessage Render(
          string code, Severity severity, SafeParams parameters);
  }
  ```

  Example approved-English candidate:

  ```text
  source.fallback_oplock
  Warning
  Cloud Files is unavailable because {reason}. FilterLight is using
  oplock, which may miss repeated drops. {remedy}
  ```

  Include a machine-readable list of permitted parameters for every message.
- Behaviour & edge cases:
  - Missing translation falls back to English.
  - Unknown code renders `Unknown error ({code}).` with the supplied severity.
  - Reject unsafe interpolation parameters.
  - Include `source.no_detector` — Critical, `target.unavailable` — Error, `config.recovered` — Warning and `core.abi_mismatch` — Critical.
  - Feature owners extend the catalog and golden fixtures when introducing codes.
- Tests:
  - `fallback_oplock_renders_exact_english` — representative reason/remedy → exact expected text.
  - `unknown_code_has_english_fallback` — unknown code → safe English response.
  - `native_and_web_messages_match` — same fixture → identical text and severity.
  - `secret_parameter_is_rejected` — forbidden parameter → no exposed value.
- Verify: `npm --prefix ui test -- --run messages`, `dotnet test FilterLight.slnx --filter MessageCatalog`, `pwsh -File tools/check.ps1`. Inspect all emergency messages without WebView2.
- Done when:
  - [ ] Shared English catalog is consumable by both presentation layers.
  - [ ] Golden tests assert code, severity and exact text.
  - [ ] Adding a new visible Problem without a corresponding fixture fails CI.
  - [ ] Shared verification and independent review pass.

---

## M1 — Detection→core→one action end-to-end

### FL-06 — Implement bounded ingress, single-owner core loop and virtual-time replay

- Agent: Astra
- Size: L
- Milestone: M1 Detection→core→one action end-to-end
- Blocked by: FL-04
- Context: [core §§3,11,15](../architecture/core.md), [reliability §§5,7–9](../architecture/reliability.md). Mutable application state must have exactly one owner.
- Goal: Implement the deterministic actor driver, priority control queue, bounded data queue, timer servicing, deduplication and observable resource budgets.
- Scope: `crates/fl-engine/src/{state,loop,timers,metrics}/`, `crates/fl-runtime/src/{ingress,driver}/`, `tests/scenarios/loop/`. Exclude pipeline rules, plugin execution and FFI exports.
- Design: Use Tokio for asynchronous orchestration and a bounded queue implementation capable of atomic oldest-data eviction. Hide queue primitives behind `Ingress`. The core step function remains directly replayable.

  ```rust
  pub struct CoreLoop {
      state: AppState,
      timers: TimerQueue,
  }

  impl CoreLoop {
      pub fn step(&mut self, now: MonoTime, message: Message)
          -> Vec<Effect>;
      pub fn advance(&mut self, now: MonoTime) -> Vec<Effect>;
  }

  pub trait Ingress {
      fn try_push_data(&self, data: SourceFact) -> PushResult;
      fn reserve_control(&self) -> Result<ControlPermit, Busy>;
  }
  ```

  Use the approved 1024-entry Q1-data baseline. Derive and document Q1-ctl capacity from permitted outstanding operations. Service due timers between batches of at most 64 messages.
- Behaviour & edge cases:
  - Prioritize Q1-ctl and reserve space for completions before launching operations.
  - Assign `seq` only at dequeue. Capture monotonic receipt time separately.
  - Evict oldest source event on overflow and retain the newest.
  - Deduplicate up to 4096 IDs with a 10-second TTL.
  - Bound recent runs to 1000 and trace entries to 32 per run.
  - `core.ingress_overflow` — Warning. `core.control_saturated` — Error for persistent inability to accept control operations.
  - Reject new work after shutdown begins.
- Tests:
  - `duplicate_id_is_accepted_once` — duplicate within TTL → one accepted event. A06.
  - `data_overflow_evicts_oldest` — queue at capacity → newest retained, loss counted. B49.
  - `control_reservation_precedes_effect` — exhausted reserve → operation never starts. B50.
  - `timer_runs_during_continuous_ingress` — sustained events → expired timer serviced.
  - `wall_clock_change_does_not_move_deadlines` — backward clock adjustment → unchanged monotonic behaviour. B32.
  - `bounded_random_replay_is_deterministic` — identical seed/messages → identical bounded state. A36, A38.
- Verify: `cargo test -p fl-engine loop`, `cargo test -p fl-runtime ingress`, `cargo clippy -p fl-engine -p fl-runtime --all-targets -- -D warnings`, `pwsh -File tools/check.ps1`. Run a controlled flood test and record queue-depth metrics.
- Done when:
  - [ ] Exactly one owner mutates AppState.
  - [ ] Q1-data and Q1-ctl overflow semantics are proven.
  - [ ] Timers cannot starve under sustained source traffic.
  - [ ] Shared verification and independent review pass.

### FL-07 — Implement C ABI and managed interop lifecycle

- Agent: Astra
- Size: L
- Milestone: M1 Detection→core→one action end-to-end
- Blocked by: FL-03, FL-06
- Context: [core §§1.1,3.1,13–14](../architecture/core.md), [reliability §§2.4,3.3,7–9](../architecture/reliability.md). Native callbacks and shutdown are high-risk ownership boundaries.
- Goal: Provide a safe, nonblocking C ABI and a .NET wrapper that transport RPC requests and host callbacks without exposing native allocation details to application code.
- Scope: `crates/fl-ffi/src/abi/`, `crates/fl-runtime/src/host_dispatch/`, `host/FilterLight.Interop/`, `host/FilterLight.Tests/Interop/`, `tests/contracts/ffi/`. Exclude application composition, business decisions and actual detector code.
- Design: Use Rust C ABI, panic containment, documented unsafe contracts, BCL `LibraryImport`, `SafeHandle`, pinned delegates and a dedicated callback dispatcher.

  ```rust
  extern "C" fn fl_abi_version() -> u32;
  extern "C" fn fl_core_create(
      callbacks: HostVTable, user_data: *mut c_void
  ) -> CreateResult;
  extern "C" fn fl_core_try_push(
      handle: CoreHandle, ptr: *const u8, len: usize
  ) -> PushResult;
  extern "C" fn fl_core_call(
      handle: CoreHandle, ptr: *const u8, len: usize
  ) -> SubmitResult;
  extern "C" fn fl_core_shutdown(
      handle: CoreHandle, timeout_ms: u32
  ) -> ShutdownResult;
  extern "C" fn fl_free(ptr: *mut u8);
  ```

  ```csharp
  public interface ICoreClient : IAsyncDisposable
  {
      PushResult TryPush(ReadOnlySpan<byte> message);
      Task<RpcResponse> CallAsync(RpcRequest request, CancellationToken ct);
  }
  ```

  Use request IDs for asynchronous completion. Establish explicit handle destruction semantics after successful shutdown.
- Behaviour & edge cases:
  - Copy input before return. Reject oversized messages above 64 KiB.
  - Never release core-owned memory through the C# allocator.
  - Q4 bounded to 256 ordinary callbacks, coalescing replaceable notifications and reserving critical/storage delivery.
  - Fail ABI mismatch before calling incompatible exports.
  - Catch Rust panics and managed callback exceptions.
  - Shutdown timeout leaves in-use handles and callback delegates alive.
  - `core.abi_mismatch` — Critical. `core.faulted` — Critical. `host.protocol_errors` — Error after the documented recurrent malformed-message threshold.
- Tests:
  - `invalid_utf8_and_oversize_are_rejected` — malformed packets → controlled error. B53.
  - `delegate_survives_forced_gc` — thousands of callbacks during forced GC → valid memory. C02.
  - `shutdown_prevents_late_callbacks` — concurrent shutdown and pending callbacks → no access after release. C03.
  - `hung_host_callback_does_not_block_core` — blocked dispatcher → core continues. B48.
  - `q4_preserves_storage_commit` — notification flood → commit delivered. B52.
  - `incompatible_abi_fails_before_init` — wrong version → native diagnostic. B58.
- Verify: `cargo test -p fl-ffi`, `cargo build -p fl-ffi`, `dotnet test FilterLight.slnx --filter Interop`, `pwsh -File tools/check.ps1`. Run repeated create/shutdown cycles with forced GC.
- Done when:
  - [ ] Memory ownership and thread rules are documented and exercised.
  - [ ] Native and managed exceptions cannot cross the ABI.
  - [ ] Shutdown retains all resources still in use.
  - [ ] Shared verification and independent review pass.

### FL-08 — Implement ProblemRegistry, impact projection and notification policy

- Agent: Sol
- Size: M
- Milestone: M1 Detection→core→one action end-to-end
- Blocked by: FL-04, FL-05
- Context: [reliability §§2–3,5,9](../architecture/reliability.md). Every component needs a consistent failure-reporting path before integration.
- Goal: Implement deterministic Problem episodes, acknowledgement, recovery, impact computation and presentation-independent notification decisions.
- Scope: `crates/fl-engine/src/{problems,notifications,projection}/`, corresponding scenario tests and catalog fixtures. Exclude Windows dialogs, Event Log writes, network probes and UI rendering.
- Design: Use standard collections and bounded history. Keep state owned by the core loop.

  ```rust
  pub struct ProblemRegistry {
      active: BTreeMap<ProblemKey, Problem>,
      history: VecDeque<Problem>,
  }

  impl ProblemRegistry {
      pub fn raise(&mut self, observation: Observation) -> ProblemId;
      pub fn acknowledge(&mut self, id: ProblemId) -> AckResult;
      pub fn resolve(&mut self, key: ProblemKey, evidence: Evidence);
  }

  pub fn project(state: &AppState) -> AppView;
  pub fn notifications(state: &AppState) -> Vec<NotificationEffect>;
  ```

  Use canonical `(code, subject)` keys. Represent distinct files through typed subjects. Calculate dependent pipeline impact from a dependency index.
- Behaviour & edge cases:
  - Repetition updates occurrences and timestamps.
  - Recovery requires positive evidence or component removal.
  - Acknowledgement does not change severity, health or tray status.
  - Preserve at most 500 historical episodes.
  - Critical modal deferred while fullscreen, then a single active summary after five seconds.
  - Event Log effects only for Error and Critical, once per episode.
  - `network.offline` — Error with dependent causes. `core.no_working_chains` — Critical when all applicable configured chains are down.
- Tests:
  - `hundred_failures_create_one_problem` — repeated same issue → one episode, count 100. A31.
  - `ack_preserves_active_severity` — acknowledged problem → unchanged tray. A32.
  - `resolved_problem_returns_as_new_episode` — recurrence → fresh unacknowledged ID. A33.
  - `network_outage_groups_impacts` — five affected targets → common cause. A34.
  - `fullscreen_summary_omits_recovered_problems` — two Critical episodes, one resolved → one summary. A35.
  - `partial_target_failure_is_not_global_critical` — two affected pipelines of five → Error. A40.
  - `warning_never_reaches_event_log` — Warning → no native write. A48.
- Verify: `cargo test -p fl-engine problems`, `cargo test -p fl-engine notifications`, `cargo test -p fl-engine projection`, `pwsh -File tools/check.ps1`. Inspect representative AppView and TrayView snapshots.
- Done when:
  - [ ] Problem, resolution and acknowledgement behaviour follows §9.
  - [ ] Impact and aggregate health are computed independently from presentation.
  - [ ] No expected business outcome becomes a Problem.
  - [ ] Shared verification and independent review pass.

### FL-09 — Compile PipelineSet and implement deterministic pipeline stages

- Agent: Astra
- Size: L
- Milestone: M1 Detection→core→one action end-to-end
- Blocked by: FL-03, FL-04
- Context: [core §§4,9 D2,15](../architecture/core.md), [reliability §§5.2,6.3,7,9](../architecture/reliability.md). Pipeline behaviour is the primary business logic.
- Goal: Compile declarative pipelines into immutable indexed snapshots, execute the four MVP stages and preserve compatible state across configuration revisions.
- Scope: `crates/fl-engine/src/pipeline/`, `tests/scenarios/pipeline/`, related fixtures and required message entries. Exclude persistence, target execution, transport and deferred stages.
- Design: Use generated configuration DTOs, the `Stage` port, indexed trigger lookup and pure state transition functions. Use `proptest` for temporal invariants.

  ```rust
  pub fn compile(
      config: &Config,
      manifests: &ManifestRegistry,
      mode: CompileMode,
  ) -> Result<PipelineSet, CompileFaults>;

  pub fn process_event(
      set: &PipelineSet,
      event: Arc<Event>,
      context: SessionSnapshot,
      state: &mut StageStates,
      now: MonoTime,
  ) -> Vec<RunOutput>;

  pub fn transfer_state(
      old: &PipelineSet, new: &PipelineSet, state: &mut StageStates
  );
  ```

  Key stage state by pipeline, stable stage ID, session and grouping value. Define `Unknown` propagation for typed conditions.
- Behaviour & edge cases:
  - Support `require_game_session`, `coalesce`, `condition` and `throttle`.
  - Fixed `[start, start + window)` intervals, leading and trailing edges, zero disables coalescing.
  - Default grouping merges matching names within the same pipeline/game/session.
  - Leading produces immediate output and one final `batch_end` count.
  - `not Unknown` remains Unknown. Default condition result skips.
  - Preserve stage state only if stage identity, settings, trigger and preceding stages remain compatible.
  - Bound active window keys to 1024, Held runs to 256 and configuration snapshots to two.
  - `pipeline.invalid` — Error for persisted invalid pipelines. `pipeline.window_limit` — Warning. `pipeline.stage_fault` — Error.
- Tests:
  - `leading_eight_events_emit_once` — eight events in 400 ms → one action and count eight. A07.
  - `trailing_emits_final_count` — same input → one delayed emission. A08.
  - `boundary_belongs_to_next_window` — 499/500 ms → two windows. A09.
  - `seven_then_three_produces_two_flashes` — owner example → two emissions. A09a.
  - `continuous_stream_does_not_extend_window` — ten events → emissions at 0, 3, 6, 9. A09b.
  - `group_by_name_is_opt_in` — divine and chaos → one default emission or two grouped emissions. A09c.
  - `two_games_have_independent_windows` — identical drops → independent state. A10.
  - `unknown_town_does_not_pass_negation` — missing context → skip. A11.
  - `compatible_swap_preserves_windows` and `changed_prefix_resets_windows` — A25–A26.
- Verify: `cargo test -p fl-engine pipeline`, `cargo clippy -p fl-engine --all-targets -- -D warnings`, `pwsh -File tools/check.ps1`. Replay the owner’s fixed-window scenarios and inspect trace output.
- Done when:
  - [ ] Trigger indexing, all four stages and snapshot transfer work.
  - [ ] Boundary behaviour is proven using virtual time.
  - [ ] Invalid persisted pipelines are isolated.
  - [ ] Shared verification and independent review pass.

### FL-10 — Implement priority arbiter and per-intent lifecycle

- Agent: Astra
- Size: L
- Milestone: M1 Detection→core→one action end-to-end
- Blocked by: FL-04
- Context: [core §§4.3,5,9,12 D4/D9/D10](../architecture/core.md), [reliability §§2.4–2.5,4.6,6.3,9](../architecture/reliability.md). Multiple pipelines can compete for the same physical resource.
- Goal: Implement deterministic scheduling, cancellation, generation protection, completion aggregation and restoration decisions without performing any external I/O.
- Scope: `crates/fl-engine/src/{arbiter,intents,runs}/`, `tests/scenarios/arbiter/`. Exclude concrete transports and alternative conflict policies.
- Design: One arbiter per `ResourceKey`, with a bounded priority queue and explicit execution state.

  ```rust
  pub enum ResourceState {
      Idle,
      Running(ActiveExecution),
      Cancelling(ActiveExecution),
      Restoring(RestoreOperation),
  }

  pub fn submit(
      arbiter: &mut ArbiterState,
      intent: Intent,
      now: MonoTime,
  ) -> Vec<ExecutionEffect>;

  pub fn complete(
      arbiter: &mut ArbiterState,
      result: ActionResult,
      now: MonoTime,
  ) -> Vec<ExecutionEffect>;
  ```

  Order waiting intents by descending priority and ascending sequence. Resolve equal-sequence ordering by pipeline priority, pipeline ID and action index.
- Behaviour & edge cases:
  - Default Q2 capacity four. Include the incoming intent when selecting the worst waiting item.
  - Separate admission age, start deadline and execution timeout.
  - Instant actions preserve order with parallelism one by default.
  - Higher priority preempts active work only when `supportsCancel`.
  - Await cancellation acknowledgement before replacing the physical executor.
  - Ignore obsolete execution IDs, generations and restore results.
  - Capture original state once per effect chain and restore once at chain end.
  - Unavailable targets immediately skip new work and clear stale waiting work.
  - `target.cancel_timeout` — Error. `target.restore_failed` — Error.
- Tests:
  - `higher_priority_preempts_cancellable_effect` — priority 80 then 90 → controlled preemption. A14.
  - `noncancellable_target_finishes_first` — unsupported cancellation → queued execution. A17.
  - `queue_overflow_preserves_best_waiters` — full Q2 → worst waiting item removed. A18.
  - `expired_high_priority_cannot_preempt` — expired intent → no interruption. A19.
  - `aliases_share_one_physical_executor` — common resource → serialized execution. A20.
  - `effect_chain_restores_once` — three effects → one restore. A21.
  - `late_completion_cannot_override_successor` — obsolete result → ignored. A22.
  - `mixed_results_produce_partial_run` — success and skipped target → partial. A23.
  - `unavailable_target_has_empty_queue` — sustained input during outage → zero backlog.
- Verify: `cargo test -p fl-engine arbiter`, `cargo test -p fl-engine intents`, `cargo clippy -p fl-engine --all-targets -- -D warnings`, `pwsh -File tools/check.ps1`. Inspect the logical execution timeline for core §5.3.
- Done when:
  - [ ] One executor owns each physical resource.
  - [ ] All intent paths terminate or have an explicit deadline.
  - [ ] Cancellation, recovery and stale completion invariants are tested.
  - [ ] Shared verification and independent review pass.

### FL-11 — Implement configuration loading, migration and transactional snapshot changes

- Agent: Sol
- Size: L
- Milestone: M1 Detection→core→one action end-to-end
- Blocked by: FL-03, FL-04, FL-09
- Context: [core §§4.1,7,15](../architecture/core.md), [reliability §§6,7 B01–B12,8–9](../architecture/reliability.md). Persisted configuration and running behaviour must remain consistent.
- Goal: Implement schema-aware configuration loading, migration, semantic validation, optimistic concurrency and asynchronous transactional commit coordination.
- Scope: `crates/fl-engine/src/config/`, `tests/scenarios/config/`, migration fixtures and configuration message entries. Exclude actual disk writes, DPAPI, Windows paths and UI forms.
- Design: Wrap `serde_json`, `jsonschema` and `json-patch` behind a configuration service. Use explicit commands and results for host persistence.

  ```rust
  pub fn load(
      input: Option<&[u8]>, manifests: &ManifestRegistry
  ) -> LoadDecision;

  pub fn prepare_patch(
      current: &ConfigSnapshot,
      revision: u64,
      patch: ConfigPatch,
  ) -> Result<PendingCommit, ConfigFault>;

  pub fn finish_commit(
      state: &mut ConfigState, result: StorageResult
  ) -> CommitDecision;
  ```

  Use sequential version migrations and an explicit earliest supported schema. Include a test-only migration fixture if no production predecessor exists.
- Behaviour & edge cases:
  - Missing file means first run.
  - Corrupt configuration falls back to a validated last-good copy.
  - Both invalid files enter safe setup with external execution disabled.
  - Reject future schemas without overwriting them.
  - Isolate invalid pipelines loaded from disk. Reject invalid patches in full.
  - Serialize writes. On timeout, reconcile `commitId` before accepting another write.
  - Apply `PipelineSet` only after successful storage acknowledgement.
  - `config.recovered` — Warning. `config.invalid` — Error. `config.unsupported_version` — Error. `storage.commit_unknown` — Error.
- Tests:
  - `missing_config_is_first_run` — missing input → safe defaults. B01.
  - `corrupt_config_restores_last_good` — valid backup → recovered state. B02.
  - `both_configs_invalid_disable_execution` — invalid pair → setup mode. B03.
  - `future_version_is_never_overwritten` — unsupported version → refusal. B04.
  - `migration_preserves_previous_document` — old supported schema → valid migration. B05.
  - `invalid_file_pipeline_is_isolated` — one invalid pipeline → others work. B06.
  - `invalid_patch_is_atomic` — invalid field → no revision change. B07.
  - `concurrent_revision_allows_one_commit` — same revision → one conflict. B08.
  - `late_rename_requires_reconciliation` — timed-out write → read-back before next commit. B11.
- Verify: `cargo test -p fl-engine config`, `cargo clippy -p fl-engine --all-targets -- -D warnings`, `pwsh -File tools/check.ps1`. Inspect migration and last-good fixtures for accidental plaintext secrets.
- Done when:
  - [ ] Storage failure cannot activate an uncommitted snapshot.
  - [ ] Recovery and revision conflicts are deterministic.
  - [ ] Configuration contains secret references exclusively.
  - [ ] Shared verification and independent review pass.

### FL-12 — Implement Windows atomic storage and DPAPI secret adapter

- Agent: Sol
- Size: M
- Milestone: M1 Detection→core→one action end-to-end
- Blocked by: FL-03, FL-04
- Context: [SPEC §4](../spec/SPEC.md), [core §7](../architecture/core.md), [reliability §§2.4,6,7 B09–B12/B64](../architecture/reliability.md). The host owns OS storage and secret handling.
- Goal: Provide asynchronous, recoverable configuration storage, last-good handling and current-user DPAPI-backed secret storage.
- Scope: `host/FilterLight.Platform/Storage/`, `host/FilterLight.Tests/Storage/`, storage DTO adapters and required dependencies. Exclude config semantics, plugin connections and RPC authorization.
- Design: Use `System.IO`, Known Folders, `File.Replace` where supported, same-directory temporary files and `ProtectedData` with current-user scope.

  ```csharp
  public interface IConfigStore
  {
      Task<ReadResult> ReadAsync(ConfigSlot slot, CancellationToken ct);
      Task<WriteResult> WriteAsync(
          CommitRequest request, CancellationToken ct);
  }

  public interface ISecretStore
  {
      Task<SecretRef> SetAsync(
          SecretId id, ReadOnlyMemory<byte> value, CancellationToken ct);
      Task<SecretLease> GetAsync(SecretRef reference, CancellationToken ct);
      Task DeleteAsync(SecretRef reference, CancellationToken ct);
  }
  ```

  Restrict storage requests to known slots. Store protected secret blobs in the user-specific application data directory.
- Behaviour & edge cases:
  - `%APPDATA%\FilterLight\config.json` remains readable or recoverable across interrupted commits.
  - Preserve the previous validated document and migration backup.
  - Return explicit access-denied, disk-full and indeterminate-write outcomes.
  - A missing secret blocks only dependent targets.
  - Read failures support in-memory configuration with persistence disabled.
  - `storage.read_failed`, `storage.write_failed`, `storage.disk_full`, `storage.secret_unavailable` — Error.
- Tests:
  - `access_denied_preserves_prior_config` — write denied → old configuration unchanged. B09.
  - `disk_full_leaves_recoverable_copy` — interrupted write → valid prior copy. B10.
  - `indeterminate_commit_can_be_read_back` — late rename → commit ID recoverable. B11.
  - `missing_secret_only_blocks_its_target` — unavailable DPAPI blob → typed fault. B12.
  - `unreadable_config_returns_read_only_mode` — no read access → safe in-memory mode. B64.
  - `secret_never_appears_in_config_or_diagnostics` — set/get → redacted output. C24.
- Verify: `dotnet build FilterLight.slnx -warnaserror`, `dotnet test FilterLight.slnx --filter Storage`, `pwsh -File tools/check.ps1`. Manually verify current-user DPAPI round-trip using synthetic credentials in an isolated test directory.
- Done when:
  - [ ] Storage operations preserve the previous valid document on failure.
  - [ ] Secrets are protected at rest and absent from ordinary DTOs.
  - [ ] Host operations are asynchronous and bounded.
  - [ ] Shared verification and independent review pass.

### FL-13 — Implement process watcher and asynchronous game-session verification

- Agent: Sol
- Size: M
- Milestone: M1 Detection→core→one action end-to-end
- Blocked by: FL-03, FL-04
- Context: [core §6](../architecture/core.md), [reliability §§4.2–4.4,7 A01–A05/B19–B20](../architecture/reliability.md). Both games can use overlapping executable names and Windows can reuse process IDs.
- Goal: Observe process lifecycle and verify source attribution using PID, process creation time and confirmed installation paths without blocking the actor.
- Scope: `host/FilterLight.Platform/Processes/`, `host/FilterLight.Tests/Processes/`, `crates/fl-engine/src/sessions/`, `tests/scenarios/sessions/`. Exclude detector implementation, binary inspection and Client.txt parsing.
- Design: Use documented process enumeration and limited-information process APIs through `IProcessFacts`. Compare normalized paths inside the core.

  ```csharp
  public interface IProcessFacts
  {
      Task<IReadOnlyList<ProcessFact>> SnapshotAsync(CancellationToken ct);
      Task<ProcessFact?> LookupAsync(uint pid, CancellationToken ct);
  }
  ```

  ```rust
  pub fn verify_origin(
      sessions: &Sessions,
      fact: &SourceFact,
      now: MonoTime,
  ) -> VerifyDecision;

  pub enum VerifyDecision {
      Accepted(SessionId),
      Pending(PendingVerify),
      Dropped(DropReason),
  }
  ```

  Poll once per second by default. Allow up to 32 pending verifications with 200 ms deadlines.
- Behaviour & edge cases:
  - Check full `(pid, processStartTime)` and confirmed executable path.
  - Handle game-start observation preceding the process watcher.
  - Ignore stale exit messages for a reused PID.
  - Reject foreign processes, absent sessions and ambiguous PID-less events.
  - Session exit cleans only the corresponding windows, pending verification and queued intents.
  - `source.process_watcher_failed` — Error. `source.process_info_unavailable` — Warning when persistent.
  - `foreign_process`, `game_not_running` and `ambiguous_session` remain trace outcomes.
- Tests:
  - `verified_poe_open_creates_event` — known process → accepted. A01.
  - `explorer_open_is_rejected` — foreign executable → no action. A02.
  - `oplock_without_session_is_rejected` — no game → dropped. A03.
  - `oplock_with_two_sessions_is_ambiguous` — two matching sessions → dropped. A04.
  - `stale_exit_cannot_remove_reused_pid` — reused PID → new session preserved. A05.
  - `pending_lookup_does_not_block_loop` — delayed watcher → asynchronous resolution. B19.
  - `late_lookup_is_ignored` — 200 ms timeout → terminal verification. B20.
- Verify: `cargo test -p fl-engine sessions`, `dotnet test FilterLight.slnx --filter Processes`, `pwsh -File tools/check.ps1`. Manually exercise the process adapter against a controlled test executable.
- Done when:
  - [ ] PID reuse and dual-session cases are safe.
  - [ ] No game binary contents or memory are accessed.
  - [ ] Pending verification is bounded and replayable.
  - [ ] Shared verification and independent review pass.

### FL-14 — Port hydrated Cloud Files open detection

- Agent: Astra
- Size: L
- Milestone: M1 Detection→core→one action end-to-end
- Blocked by: FL-03, FL-04
- Context: [SPEC §§2,6.2–6.3](../spec/SPEC.md), [reliability §4.4](../architecture/reliability.md), historical `93b4646:prototype/LedDrop/Detectors/CloudFilesDetector.cs`. The prototype establishes feasibility but contains experimental hydration behaviour outside the approved product design.
- Goal: Implement per-game Cloud Files registration, connection, hydrated placeholder preparation and open-completion observation using documented Windows APIs.
- Scope: `host/FilterLight.Platform/Detectors/CloudFiles/`, `host/FilterLight.Tests/CloudFiles/`, necessary native binding definitions. Exclude oplock, source selection, business classification, experimental dehydration and prototype restoration.
- Design: Prefer CsWin32-generated bindings behind a narrow adapter. Inspect the historical file using `git show 93b4646:prototype/LedDrop/Detectors/CloudFilesDetector.cs`. Follow [CfConnectSyncRoot](https://learn.microsoft.com/en-us/windows/win32/api/cfapi/nf-cfapi-cfconnectsyncroot) callback registration and lifetime requirements.

  ```csharp
  public interface ICloudFilesApi
  {
      RootRegistration Register(OwnedRoot root);
      RootConnection Connect(OwnedRoot root, CloudCallbacks callbacks);
      PlaceholderResult EnsureHydratedPlaceholder(OwnedSound sound);
      void Disconnect(RootConnection connection);
  }

  public interface IFileOpenSource
  {
      Task<SourceStartResult> StartAsync(
          SourceConfiguration configuration, CancellationToken ct);
      Task StopAsync(CancellationToken ct);
  }
  ```

  Request process information and full paths. Forward immutable source facts with source generation and observed file identity.
- Behaviour & edge cases:
  - Register only verified FilterLight-owned directories.
  - Never adopt or overwrite an unrelated sync root.
  - Keep actual sound bytes fully available after disconnect or crash.
  - Keep delegates and callback tables alive until callbacks have drained.
  - Forward open completion only as a candidate event. Exclude provider-self operations.
  - Catch every callback exception locally.
  - `source.cloudfiles.root_missing` — Error before successful fallback. `source.cloudfiles.callback_failed` — Error. Successful fallback produces the aggregate Warning policy.
- Tests:
  - `open_callback_copies_process_information` — valid callback → immutable source fact.
  - `managed_exception_stays_inside_callback` — injected failure → fault report. B22.
  - `external_root_removal_triggers_recheck` — missing registration → degraded status. B23.
  - `one_game_root_failure_is_isolated` — PoE2 failure → PoE1 continues. B24.
  - `provider_self_open_never_dispatches_drop` — provider operation → ignored.
  - `disconnect_preserves_readable_bytes` — disconnect → independently readable WAV.
- Verify: `dotnet build FilterLight.slnx -warnaserror`, `dotnet test FilterLight.slnx --filter CloudFiles`, `pwsh -File tools/check.ps1`. On an isolated NTFS directory, use a separate helper process to verify opens and readable bytes after shutdown.
- Done when:
  - [ ] Per-game registrations and callbacks operate without elevation.
  - [ ] No dehydration or experimental fetch-data behaviour is carried forward.
  - [ ] Partial startup and callback failure paths are tested.
  - [ ] Shared verification and independent review pass.

### FL-15 — Port oplock fallback with safe cancellation and watchdog

- Agent: Astra
- Size: L
- Milestone: M1 Detection→core→one action end-to-end
- Blocked by: FL-03, FL-04
- Context: [SPEC §§2,8](../spec/SPEC.md), [core §§3.1,6,15](../architecture/core.md), [reliability §§4.4,7 B25–B26/B62](../architecture/reliability.md), historical `93b4646:prototype/LedDrop/Detectors/OplockDetector.cs`.
- Goal: Implement an unprivileged oplock detector whose hot path acknowledges the break immediately and whose shutdown never frees outstanding native I/O resources.
- Scope: `host/FilterLight.Platform/Detectors/Oplock/`, `host/FilterLight.Tests/Oplock/`, native binding definitions and controlled helper-process tests. Exclude Cloud Files, mode selection and event classification.
- Design: Wrap documented `CreateFileW`, `DeviceIoControl`, `FSCTL_REQUEST_OPLOCK`, `CancelIoEx` and `GetOverlappedResult` behind an owned operation object.

  ```csharp
  public interface IOplockApi
  {
      PendingOplock Request(OwnedSound sound);
      CancelResult RequestCancellation(PendingOplock operation);
      CompletionResult ObserveCompletion(PendingOplock operation);
  }

  internal sealed class PendingOplock : IAsyncDisposable
  {
      public Task<CompletionResult> Completion { get; }
      public ValueTask DisposeAsync();
  }
  ```

  The historical path calls `CancelIoEx`, waits up to one second and then frees native buffers unconditionally. Replace this with completion-derived lifetime management. Microsoft explicitly requires outstanding `OVERLAPPED` memory to remain valid until completion in the [CancelIoEx documentation](https://learn.microsoft.com/en-us/windows/win32/api/ioapiset/nf-ioapiset-cancelioex).
- Behaviour & edge cases:
  - Acknowledge the break before logging, allocation-heavy work, process lookup or FFI.
  - Forward available raw access/share flags. Never invent a PID.
  - Handle asynchronous completion, cancellation, synchronous failure and cancellation/completion races.
  - `ERROR_NOT_FOUND` during cancellation requires observing final completion.
  - Retain the handle, event, buffers and `OVERLAPPED` until completion is proven.
  - Bound rearm retries and record gaps.
  - Independent watchdog detects stalled operation handling and initiates safe shutdown.
  - `source.oplock.rearm_delayed` — Warning. `source.oplock.worker_stalled` — Error. `source.oplock.cancel_pending` — Error.
- Tests:
  - `break_is_acknowledged_before_sink` — blocked event sink → opener already released.
  - `delayed_cancel_keeps_native_buffers_alive` — completion after one second → no early free. B26.
  - `cancel_racing_normal_completion_is_safe` — completion wins → exactly one disposal.
  - `failed_rearm_is_bounded_and_reported` — 400 ms contention → visible degraded health. B25.
  - `shutdown_timeout_retains_pending_operation` — stalled completion → resources remain owned. B62.
  - `watchdog_detects_stalled_worker` — injected blocked worker → controlled recovery.
- Verify: `dotnet test FilterLight.slnx --filter Oplock`, `dotnet build FilterLight.slnx -warnaserror`, `pwsh -File tools/check.ps1`. Run a controlled separate-process open/cancel stress harness on temporary owned files. Record opener delay and handle counts.
- Done when:
  - [ ] The historical cancellation defect has a dedicated regression test.
  - [ ] ACK precedes every downstream operation.
  - [ ] Pending native memory cannot be disposed by elapsed timeout alone.
  - [ ] The manual oplock hang release gate remains tracked.
  - [ ] Shared verification and independent review pass.

### FL-16 — Implement environment probes and automatic detector selection

- Agent: Astra
- Size: M
- Milestone: M1 Detection→core→one action end-to-end
- Blocked by: FL-08, FL-13, FL-14, FL-15
- Context: [SPEC §§6.2–6.4](../spec/SPEC.md), [core §6](../architecture/core.md), [reliability §§4.2–4.4,9 R2/R6](../architecture/reliability.md). Detector availability is established through OS evidence and a real subprocess probe.
- Goal: Implement Windows environment facts, independent-process self-tests, core-owned detector selection and conservative probe suppression.
- Scope: `host/FilterLight.Platform/Environment/`, `host/FilterLight.Host/Probe/`, `crates/fl-engine/src/sources/detector_policy/`, corresponding tests. Exclude filter generation, UI rendering and service administration.
- Design: Use CsWin32/BCL APIs for Windows version, DLL availability, service status, volume type, root ownership and directory permissions. Delegate E8–E9 to the filter/sound adapters when available.

  ```csharp
  public interface IEnvironmentProbe
  {
      Task<EnvironmentFacts> InspectAsync(GamePaths paths, CancellationToken ct);
      Task<ProbeResult> ProbeOpenAsync(
          DetectorKind detector, OwnedSound probe, CancellationToken ct);
  }
  ```

  ```rust
  pub fn select_detector(facts: &EnvironmentFacts) -> DetectorDecision;
  pub fn classify_open(
      fact: &OpenFact, state: &mut ProbeClassifier
  ) -> OpenDecision;
  ```

  `FilterLight.exe --probe <owned-path>` opens `_probe.wav` with read sharing, reads up to 64 KiB and exits. Enforce a two-second timeout.
- Behaviour & edge cases:
  - Probe Cloud Files first and match the helper PID.
  - On failure, automatically probe oplock.
  - Oplock flags take precedence over timing heuristics.
  - Without flags, use a 50 ms full-filter-set observation window. Never treat three arbitrary names as sufficient.
  - A probe must never enter a user pipeline.
  - `source.fallback_oplock` — Warning with cause and remedy.
  - `source.no_detector` — Critical for loss of the applicable detection function, following impact rules for unaffected games.
  - Recheck can return to Cloud Files and resolve fallback warnings.
- Tests:
  - `cloudfiles_success_avoids_fallback` — valid helper open → Cloud Files selected. C07.
  - `failed_cloudfiles_selects_oplock` — CldFlt unavailable → automatic fallback. A44, B21.
  - `both_detectors_failed_raise_critical` — failed probe pair → Critical. A45.
  - `cloudfiles_recovery_resolves_warning` — recheck succeeds → primary restored. A46.
  - `partial_filter_burst_is_not_full_probe` — incomplete set → preserved candidate drops.
  - `one_drive_parent_is_detected` — redirected Documents → independent safe sound root. C06.
- Verify: `cargo test -p fl-engine detector_policy`, `dotnet test FilterLight.slnx --filter Environment`, `pwsh -File tools/check.ps1`. Run `FilterLight.exe --probe <isolated-owned-probe-path>` through the integration harness and inspect PID attribution.
- Done when:
  - [ ] E1–E7 and the subprocess decision matrix are implemented.
  - [ ] Automatic fallback and preferred-mode recovery are tested.
  - [ ] No normal path requires service modification or elevation.
  - [ ] Shared verification and independent review pass.

### FL-17 — Parse local filters and produce non-destructive generation plans

- Agent: Sol
- Size: M
- Milestone: M1 Detection→core→one action end-to-end
- Blocked by: FL-03, FL-04
- Context: [SPEC §§5–7](../spec/SPEC.md), [reliability §6.2](../architecture/reliability.md). User filter structure and sound choices must survive generation.
- Goal: Parse the supported local filter subset, identify selectable blocks and produce deterministic edits for a separate FilterLight-owned copy.
- Scope: `crates/fl-engine/src/filters/`, `filters/`, `tests/fixtures/filters/`, parser ADR entry and related messages. Exclude real filesystem I/O, audio decoding, downloading filters and game installation access.
- Design: Check for a maintained compatible parser first. If none meets source-preservation requirements, document the P7 exception for a small lossless directive parser. Use original byte spans and explicit edits.

  ```rust
  pub fn inspect_filter(input: &[u8])
      -> Result<FilterDocument, FilterFault>;

  pub fn plan_generation(
      document: &FilterDocument,
      bindings: &[FilterBinding],
      sounds: &SoundManifest,
  ) -> Result<GenerationPlan, FilterFault>;
  ```

  Include a minimal reviewed Show-based template and stable block binding identifiers.
- Behaviour & edge cases:
  - Preserve comments, Show/Hide, ordering, conditions, formatting and unrelated directives.
  - Replace selected sound directives only.
  - Preserve the source directive's volume argument without interpreting game audibility.
  - Produce absolute paths to owned WAV files.
  - Reject unsafe names, original/output collisions and ambiguous bindings.
  - Unsupported combinations report explicit limitations.
  - `filter.invalid` — Error. `filter.binding_ambiguous` — Error. `filter.source_changed` — Warning.
- Tests:
  - `selected_block_only_changes_sound_directive` — complex filter → expected byte-level edits. C22.
  - `comments_and_line_endings_survive_generation` — mixed formatting → preserved.
  - `original_custom_sound_is_referenced_for_import` — existing sound → original import plan.
  - `builtin_sound_uses_default_mapping` — built-in alert → approved default plan.
  - `ambiguous_updated_block_requires_confirmation` — modified source → no unsafe automatic rewrite.
  - `output_cannot_equal_input` — collision → generation refused.
- Verify: `cargo test -p fl-engine filters`, `cargo clippy -p fl-engine --all-targets -- -D warnings`, `pwsh -File tools/check.ps1`. Inspect golden diffs for representative PoE1 and PoE2 filters.
- Done when:
  - [ ] Generation is deterministic and original input remains immutable.
  - [ ] Complex filter fixtures preserve unrelated content.
  - [ ] Any custom parsing exception has an ADR entry.
  - [ ] Shared verification and independent review pass.

### FL-18 — Import sounds and publish recoverable filter copies

- Agent: Sol
- Size: L
- Milestone: M1 Detection→core→one action end-to-end
- Blocked by: FL-03, FL-17, OWNER-3
- Context: [SPEC §§4–7](../spec/SPEC.md), [reliability §§4.4,6.2,7 B27–B29/B60/B63,9 R7](../architecture/reliability.md). Sound availability must survive ordinary failures and application shutdown.
- Goal: Import and normalize approved audio, stage per-event owned files, publish generated filters safely and implement E8–E9 validation and repair.
- Scope: `host/FilterLight.Platform/{Audio,Filters}/`, `host/FilterLight.Tests/{Audio,Filters}/`, `sounds/`, approved audio dependencies and fixtures. Exclude detector selection, game file access and downloads.
- Design: Wrap NAudio behind an importer. Use system filesystem APIs for constrained source reads, temporary staging, verified copies and atomic publication.

  ```csharp
  public interface IAudioImporter
  {
      Task<ImportedSound> ImportAsync(
          ApprovedAudioInput input, CancellationToken ct);
  }

  public interface IFilterPublisher
  {
      Task<PublishResult> PublishAsync(
          GenerationPlan plan, CancellationToken ct);
      Task<IntegrityReport> CheckAsync(GameId game, CancellationToken ct);
  }
  ```

  Validate by decoding. Produce PCM WAV 16-bit, 44.1 or 48 kHz. Keep separate owned files even when content is identical.
- Behaviour & edge cases:
  - Support original user files, approved default whistle and explicit custom WAV PCM/MP3.
  - Enforce 5 MiB, 50 ms–10 s, one or two channels and 8–48 kHz input.
  - Warn above three seconds.
  - Keep the current sound set intact until its replacement is complete.
  - Publish the generated filter after staging and validating all referenced sounds.
  - Restore missing sounds from verified owned copies. Defer replacement of in-use files.
  - `sound.too_long_for_reliable_detection` — Warning. `sound.invalid_audio` — Error. `sound.restore_failed` — Error. `filter.publish_failed` — Error.
- Tests:
  - `valid_pcm_and_mp3_normalize_to_wav` — valid inputs → accepted owned WAV.
  - `fake_wav_is_rejected_without_replacement` — text renamed WAV → previous sound intact. B63.
  - `duration_and_size_boundaries_are_enforced` — boundary and out-of-range values → correct results.
  - `missing_sound_is_restored` — removed working asset → verified repair. B27.
  - `busy_sound_is_not_overwritten` — active reader → deferred retry. B28.
  - `missing_backup_is_isolated` — damaged sound and backup → event-specific Problem. B29.
  - `interrupted_publish_preserves_previous_set` — interruption before replacement → coherent old generation. B60.
- Verify: `dotnet test FilterLight.slnx --filter "Audio|Filters"`, `dotnet build FilterLight.slnx -warnaserror`, `pwsh -File tools/check.ps1`. Inspect staged and published files in an isolated directory and verify unchanged source hashes.
- Done when:
  - [ ] A generated copy references a complete owned sound set.
  - [ ] Sound provenance is recorded in `sounds/LICENSES.md`.
  - [ ] Import limits and crash-recovery paths are covered.
  - [ ] Shared verification and independent review pass.

### FL-19 — Implement asynchronous plugin execution and lifecycle isolation

- Agent: Astra
- Size: L
- Milestone: M1 Detection→core→one action end-to-end
- Blocked by: FL-04, FL-06, FL-10
- Context: [SPEC §3.5](../spec/SPEC.md), [core §§3,5,13,15](../architecture/core.md), [reliability §§2.4–2.5,4.5–4.6](../architecture/reliability.md). Device and network work must never block the actor.
- Goal: Implement bounded plugin workers, lifecycle coordination, execution timeouts, result reporting and generation-safe replacement independently from concrete integrations.
- Scope: `crates/fl-runtime/src/plugins/`, `crates/fl-engine/src/targets/`, `tests/scenarios/execution/`. Exclude plugin-specific transport code and UI.
- Design: Use Tokio tasks, cancellation primitives and project-owned plugin ports. Maintain one physical worker per resource where serialization is required.

  ```rust
  pub struct PluginRegistry {
      factories: BTreeMap<PluginId, Arc<dyn ActionPlugin>>,
  }

  pub enum WorkerCommand {
      Setup(SetupRequest),
      Execute(Execution),
      Probe(Probe),
      Cancel(ExecutionId),
      Restore(RestoreRequest),
      Teardown(Generation),
  }

  pub fn apply_result(
      state: &mut TargetState, result: WorkerResult
  ) -> Vec<Effect>;
  ```

  Reserve control completion capacity before starting work. Keep sockets, clients and secret leases outside serializable state.
- Behaviour & edge cases:
  - Default I/O timeout three seconds, configurable through approved settings.
  - A catching boundary isolates recoverable plugin panics.
  - An unresponsive cancellation quarantines the resource.
  - Replacement configuration creates a new generation and drains the old one.
  - Obsolete results never activate or restore a replacement target.
  - Shutdown allows at most two seconds for ordinary active-effect cancellation before escalation to bounded teardown.
  - `plugin.panicked` — Error. `target.timeout` — Error when persistent. `target.cancel_timeout` — Error.
- Tests:
  - `plugin_panic_isolated_from_other_targets` — one panic → unaffected workers continue. B46.
  - `ignored_cancel_quarantines_resource` — unresponsive plugin → no duplicate executor. B47.
  - `changed_target_never_receives_old_intent` — generation change → no cross-device dispatch. A27.
  - `timeout_after_send_is_unknown` — missing reply → Unknown delivery.
  - `shutdown_finishes_or_retains_owned_resources` — blocked worker → bounded shutdown outcome. B62.
  - `random_execution_sequences_terminate` — virtual deadlines advanced → all runs terminal. A37.
- Verify: `cargo test -p fl-runtime plugins`, `cargo test -p fl-engine targets`, `cargo clippy -p fl-runtime --all-targets -- -D warnings`, `pwsh -File tools/check.ps1`. Stress fake blocked workers while observing actor progress.
- Done when:
  - [ ] Plugin work never executes on the core loop.
  - [ ] All teardown, cancellation and timeout outcomes are explicit.
  - [ ] Generation changes cannot redirect old actions.
  - [ ] Shared verification and independent review pass.

### FL-20 — Implement webhook action plugin

- Agent: Sol
- Size: M
- Milestone: M1 Detection→core→one action end-to-end
- Blocked by: FL-03, FL-04, FL-05
- Context: [SPEC §§3.5–3.6](../spec/SPEC.md), [reliability §§2.5,4.5,6.4](../architecture/reliability.md). Webhook is the simplest fully testable first external action.
- Goal: Implement configurable JSON POST delivery, secret-backed headers and URL components, declarative body templates and safe optional health checks.
- Scope: `plugins/webhook/`, `schemas/plugins/webhook/`, plugin fixtures and catalog entries. Exclude registration, host secret storage, UI and generic health scheduling.
- Design: Wrap `reqwest` behind `HttpTransport`. Use serialized JSON values or a reviewed restricted template library. No executable expressions.

  ```rust
  pub trait HttpTransport: Send + Sync {
      fn send(&self, request: HttpRequest)
          -> PluginFuture<HttpResponse>;
  }

  pub struct WebhookPlugin<T: HttpTransport> {
      transport: T,
  }

  pub fn build_payload(
      template: &PayloadTemplate, event: &ActionEvent
  ) -> Result<JsonValue, WebhookFault>;
  ```

  Validate TLS, bound response sizes and document the expected status range.
- Behaviour & edge cases:
  - Default success range 2xx.
  - Resolve secrets only immediately before request construction.
  - Never log authorization headers or token-bearing URLs.
  - No background POST. Optional dedicated health URL uses GET.
  - Timeout after attempted dispatch returns `delivery: Unknown`.
  - No automatic retry unless a separately approved idempotency policy applies.
  - `webhook.invalid_config` — Error. `webhook.auth_failed` — Error. `webhook.unavailable` — Error after health policy confirms unavailability.
- Tests:
  - `webhook_posts_expected_event_json` — sample event → exact captured request.
  - `template_preserves_json_escaping` — special characters → valid JSON.
  - `no_health_url_never_sends_background_post` — scheduled probe → zero POSTs. B39.
  - `timeout_after_dispatch_does_not_retry` — lost response → one request, Unknown.
  - `secret_headers_are_redacted` — failed authenticated request → no leaked values. C24.
- Verify: `cargo test -p fl-plugin-webhook`, `cargo clippy -p fl-plugin-webhook --all-targets -- -D warnings`, `pwsh -File tools/check.ps1`. Inspect a captured request from a loopback-only fake HTTP server.
- Done when:
  - [ ] Manifest, validation, execution, health and teardown implement the common plugin contract.
  - [ ] Tests never contact a real webhook.
  - [ ] Unknown delivery and redaction are proven.
  - [ ] Shared verification and independent review pass.

### FL-21 — Compose the Windows host, core business flow and webhook runtime

- Agent: Astra
- Size: L
- Milestone: M1 Detection→core→one action end-to-end
- Blocked by: FL-07, FL-08, FL-09, FL-10, FL-11, FL-12, FL-13, FL-16, FL-18, FL-19, FL-20
- Context: [core §§1,3,7–9,13](../architecture/core.md), [reliability §§5,9](../architecture/reliability.md). Independently tested components must now form a real detection-to-action path.
- Goal: Wire the native composition root, platform services, bootstrap RPC handlers, event verification, pipeline execution, arbitration and webhook worker into one operational headless Windows application.
- Scope: `crates/fl-ffi/src/composition/`, `crates/fl-runtime/src/application/`, `crates/fl-rpc/src/bootstrap/`, `host/FilterLight.Host/Bootstrap/`, `host/FilterLight.Host/Program.cs`, composition tests. Exclude React UI, tray polish and new business rules.
- Design: Use explicit dependency injection and registration. Register the webhook plugin at the outermost boundary. Adapt generated DTOs to domain commands.

  ```rust
  pub fn build_application(
      host: Arc<dyn HostPort>,
      services: RuntimeServices,
      plugins: PluginRegistry,
  ) -> Result<Application, StartupFault>;

  pub fn handle_source(
      state: &mut AppState, fact: SourceFact
  ) -> Vec<Effect>;
  ```

  ```csharp
  public interface IHostApplication
  {
      Task StartAsync(CancellationToken ct);
      Task StopAsync(TimeSpan timeout);
  }
  ```

  Implement `core.init`, `config.load`, environment, source, process, storage and secret callback routing. Route all mutable transitions through AppState.
- Behaviour & edge cases:
  - Start with platform capabilities, then configuration, environment, source setup and targets.
  - Observe sound opens only after ownership and session verification.
  - Optional plugin failure cannot prevent source startup.
  - Snapshot and trace output must expose the full event-to-intent decision.
  - Host shutdown stops producers before disposing callback ownership.
  - `core.startup_failed` — Critical. `host.capability_missing` — Error when an optional function is affected.
- Tests:
  - `startup_loads_config_before_sources` — valid configuration → ordered bootstrap.
  - `verified_open_reaches_webhook` — trusted source fact → one fake HTTP delivery.
  - `foreign_open_never_reaches_plugin` — foreign process → no delivery.
  - `storage_failure_preserves_previous_pipeline` — failed save → old revision remains active.
  - `shutdown_stops_sources_before_release` — active host → deterministic teardown.
- Verify: `cargo test -p fl-ffi composition`, `cargo build -p fl-ffi`, `dotnet build FilterLight.slnx -warnaserror`, `dotnet test FilterLight.slnx --filter Bootstrap`, `pwsh -File tools/check.ps1`. Run headless startup against an isolated profile and loopback fake endpoint.
- Done when:
  - [ ] A Windows host can bootstrap the actual Rust DLL.
  - [ ] The production composition path reaches a registered webhook.
  - [ ] Component failures are visible through shared Problems and traces.
  - [ ] Shared verification and independent review pass.

### FL-22 — End-to-end smoke from Windows file open to webhook

- Agent: Astra
- Size: M
- Milestone: M1 Detection→core→one action end-to-end
- Blocked by: FL-21
- Context: [core §§8–9,11](../architecture/core.md), [reliability §7 C01–C12/C22](../architecture/reliability.md). This is the M1 acceptance gate.
- Goal: Demonstrate and automate a complete Windows file-open → native source → FFI → verified Rust event → pipeline → arbitration → local webhook → trace round trip.
- Scope: `tests/smoke/`, `tools/smoke.ps1`, `docs/testing/m1-smoke.md`, dedicated test composition and synthetic fixtures. Exclude production bypasses, real game actions and external automation.
- Design: Use a controlled helper executable registered through an isolated test-only session adapter, an owned temporary sound directory and a loopback HTTP recorder. Reuse production detector, FFI and business components.

  ```csharp
  public sealed record SmokeScenario(
      DetectorKind Detector,
      int OpenCount,
      TimeSpan CoalesceWindow,
      ExpectedTrace Expected);
  ```

  ```rust
  pub struct SmokeEvidence {
      pub accepted_events: usize,
      pub webhook_requests: usize,
      pub terminal_runs: usize,
      pub active_problems: Vec<ProblemCode>,
  }
  ```

  Keep probe events separate from synthetic session events. Production process verification must remain unchanged.
- Behaviour & edge cases:
  - Verify Cloud Files and oplock independently where supported.
  - Validate process attribution and low-confidence oplock handling.
  - Verify coalesced burst counts and permanent source-filter immutability.
  - Simulate endpoint loss and ensure the actor continues processing.
  - Report unsupported environment cases as explicitly unverified.
  - `source.no_detector` — Critical. `target.unavailable` — Error. `core.ingress_overflow` — Warning.
- Tests:
  - `single_open_produces_one_webhook` — one helper open → one HTTP request and terminal run.
  - `burst_produces_expected_batch` — controlled burst → fixed-window result. A07, A09a.
  - `probe_never_executes_action` — subprocess environment test → zero invocations. C07.
  - `foreign_process_cannot_trigger_action` — unrelated helper → rejected.
  - `endpoint_failure_does_not_stop_detection` — unavailable server → additional events continue.
  - `restart_preserves_readable_owned_audio` — stop and restart → verified readable bytes.
  - `repeated_start_stop_does_not_leak_handles` — repeated lifecycle → stable handles. C03.
- Verify: `pwsh -File tools/smoke.ps1 -Detector CloudFiles`, `pwsh -File tools/smoke.ps1 -Detector Oplock`, `pwsh -File tools/check.ps1`. Inspect sanitized evidence, measured latency and terminal trace counts.
- Done when:
  - [ ] The actual host and DLL complete the controlled end-to-end workflow.
  - [ ] Smoke failures identify the failed component.
  - [ ] Smoke tests cannot trigger real external actions.
  - [ ] M1 evidence clearly distinguishes controlled tests from in-game verification.
  - [ ] Shared verification and independent review pass.

---

## M2 — All v1 plugins + reliability

### FL-23 — Implement bounded Client.txt tailing and approved INI observation

- Agent: Sol
- Size: M
- Milestone: M2 All v1 plugins + reliability
- Blocked by: FL-03, FL-04
- Context: [SPEC §3.1](../spec/SPEC.md), [reliability §§4.2–4.4,7 B13–B18/B30](../architecture/reliability.md). The host supplies raw user-level file facts with bounded memory and trusted paths.
- Goal: Read new complete Client.txt lines and approved user INI keys, detect file replacement and truncation, and report source resets safely to the core.
- Scope: `host/FilterLight.Platform/Context/`, `host/FilterLight.Tests/Context/`, relevant source fixtures. Exclude semantic zone classification, game-file inspection and unrestricted log retention.
- Design: Use `FileStream`, Known Folders and Windows file identity through a narrow adapter. Read byte-oriented bounded chunks.

  ```csharp
  public sealed record TailCursor(
      FileIdentity Identity,
      long ByteOffset,
      ReadOnlyMemory<byte> PartialBytes);

  public interface IClientLogTail
  {
      Task<TailBatch> PollAsync(TailCursor cursor, CancellationToken ct);
  }

  public interface IUserIniReader
  {
      Task<IniObservation> ReadApprovedKeysAsync(
          GameId game, CancellationToken ct);
  }
  ```

  Default poll 250 ms, missing-file retry 10 seconds. Limit each logical line to 64 KiB and keep RPC frames within their separate 64 KiB limit.
- Behaviour & edge cases:
  - Start at the current end to avoid historical deaths.
  - Preserve partially received multibyte characters.
  - Detect same-length replacement through file identity.
  - On rotation, truncation or session change, send context-reset evidence.
  - Read only `item_filter` and `item_filter_loaded_successfully` from approved user INI locations.
  - Never log or persist raw chat lines.
  - `source.clientlog.missing` — Warning. `source.clientlog.invalid_line` — Warning when recurrent. `source.clientlog.line_too_long` — Warning.
- Tests:
  - `missing_log_recovers_when_created` — absent file → automatic attachment. B13.
  - `truncation_resets_cursor` — shorter file → reset. B14.
  - `same_length_replacement_changes_identity` — replacement → new cursor. B15.
  - `invalid_utf8_skips_only_damaged_line` — corrupt middle line → later valid line processed. B16.
  - `split_utf8_character_is_preserved` — split character → valid complete line. B17.
  - `twenty_megabyte_line_has_bounded_memory` — oversize input → skipped safely. B18.
  - `empty_ini_is_unknown` — file temporarily empty → no false mismatch. B30.
- Verify: `dotnet test FilterLight.slnx --filter Context`, `dotnet build FilterLight.slnx -warnaserror`, `pwsh -File tools/check.ps1`. Exercise rotation and truncation with synthetic temporary files.
- Done when:
  - [ ] File cursors are byte-accurate and memory-bounded.
  - [ ] Private log contents never reach diagnostics or snapshots.
  - [ ] INI access is restricted to approved settings.
  - [ ] Shared verification and independent review pass.

### FL-24 — Parse game context and evaluate selected-filter evidence

- Agent: Haiku
- Size: M
- Milestone: M2 All v1 plugins + reliability
- Blocked by: FL-04, FL-05
- Context: [SPEC §3.1](../spec/SPEC.md), [reliability §§4.3–4.4,5.2,7 A11/A39,9.3](../architecture/reliability.md), [research §6](../research/research.md). Game context enriches events independently from the sound detector.
- Goal: Parse supported, sanitized Client.txt system-message patterns into typed zone, town, hideout and death facts, and evaluate saved filter selection using verified per-game INI formats.
- Scope: `crates/fl-engine/src/context/`, `tests/fixtures/context/`, `tests/scenarios/context/`, context-related catalog entries. Exclude file I/O, speculative unverified PoE2 formats and chat-derived events.
- Design: Use Rust string operations or the `regex` crate behind a pure game-profile parser. Use declarative verified zone classification fixtures.

  ```rust
  pub fn parse_line(
      profile: &GameProfile, line: &str
  ) -> Option<ContextFact>;

  pub fn evaluate_filter(
      profile: &GameProfile,
      observation: &IniObservation,
      expected: &GeneratedFilterId,
  ) -> FilterEvidence;

  pub fn apply_context(
      session: &mut GameSession, fact: ContextFact
  );
  ```

  Use `Unknown` for unverified formats and unrecognized classifications. Bind facts to a specific game session.
- Behaviour & edge cases:
  - Recognize only verified system-line structures.
  - Ignore chat, whispers and unsupported localization patterns.
  - Reset context on file/session discontinuity.
  - Debounce INI changes for 500 ms. Require two stable reads and a ten-second post-start grace period before reporting a mismatch.
  - Real verified sound opens remain valid even if INI evidence disagrees.
  - PoE2 remains Unknown until OWNER-7 supplies verified evidence.
  - `filter.not_selected` — Error. `filter.load_failed` — Error. `source.context_unknown` — Warning only for persistent loss of an enabled context source.
- Tests:
  - `zone_change_updates_session_snapshot` — verified zone line → expected context.
  - `town_and_hideout_are_distinct` — verified fixtures → correct independent flags.
  - `chat_containing_death_text_is_ignored` — chat-like line → no death event.
  - `unknown_zone_does_not_imply_not_town` — unknown classification → Unknown. A11.
  - `empty_ini_does_not_raise_mismatch` — transient rewrite → Unknown. B30.
  - `selected_and_loaded_keys_agree` — known PoE1 pair → Ours. A39.
  - `failed_load_resolves_after_correct_keys` — corrected evidence → Resolved. A39.
- Verify: `cargo test -p fl-engine context`, `cargo clippy -p fl-engine --all-targets -- -D warnings`, `pwsh -File tools/check.ps1`. Review sanitized fixtures against documented observations. Record PoE2 C14 as pending until confirmed.
- Done when:
  - [ ] Supported context facts are deterministic.
  - [ ] Unknown values never silently become false.
  - [ ] No parser infers unsupported game formats.
  - [ ] Shared verification and independent review pass.

### FL-25 — Implement HealthManager, circuit breakers and recovery scheduling

- Agent: Astra
- Size: L
- Milestone: M2 All v1 plugins + reliability
- Blocked by: FL-06, FL-08, FL-10, FL-19
- Context: [reliability §§4,5,6.5,7,9](../architecture/reliability.md). Connectivity, component readiness and individual action results are distinct state dimensions.
- Goal: Implement health evidence evaluation, passive and active checking, jittered recovery, outage grouping, source monitoring and safe resume behaviour.
- Scope: `crates/fl-engine/src/health/`, `crates/fl-runtime/src/health/`, `host/FilterLight.Platform/SystemEvents/`, associated tests and composition registration. Exclude individual vendor authentication and frontend rendering.
- Design: Inject clock and seeded random source. Use typed probe schedules and completion messages. Receive system network, sleep and resume facts from the host.

  ```rust
  pub struct HealthManager {
      components: BTreeMap<Subject, Health>,
      schedules: ProbeSchedule,
  }

  pub fn observe(
      health: &mut HealthManager,
      observation: HealthObservation,
      now: MonoTime,
  ) -> Vec<HealthEffect>;

  pub fn next_probe(
      failures: u32, jitter_pct: u8, rng: &mut dyn RandomSource
  ) -> Duration;
  ```

  Initialize default recovery intervals from reliability §4.6.
- Behaviour & edge cases:
  - Three consecutive transient failures → Degraded. Five → Open/Unavailable.
  - Confirmed authentication/configuration fault → Blocked immediately.
  - Backoff 5, 10, 20, 30, 60, 120, 300 seconds with default ±20% jitter.
  - Jitter all scheduled probes, including initial periodic checks.
  - Permit one HalfOpen probe per component.
  - Two successful confirmations restore ordinary components. One successful real request suffices for passive-only webhook recovery.
  - Initiate controlled checks after game start, network changes and resume.
  - Never treat lack of drops as evidence of detector failure.
  - `target.degraded` — Warning. `target.unavailable` — Error. `network.offline` — Error. `core.no_working_chains` — Critical.
- Tests:
  - `three_then_five_failures_change_health` — transient failures → documented transitions.
  - `seeded_jitter_spreads_probes` — ten targets → bounded reproducible schedule. A47.
  - `game_start_checks_targets_before_first_drop` — start event → safe proactive checks. A43.
  - `internet_loss_preserves_lan_targets` — LAN remains reachable → local plugins active. B33.
  - `outage_does_not_accumulate_intents` — disconnected target → zero stale queue. B34.
  - `network_recovery_limits_probe_concurrency` — reconnect → bounded probes. B35.
  - `resume_expires_stale_work` — one-hour sleep → no late effects. B31.
- Verify: `cargo test -p fl-engine health`, `cargo test -p fl-runtime health`, `dotnet test FilterLight.slnx --filter SystemEvents`, `pwsh -File tools/check.ps1`. Inspect a virtual-time recovery timeline.
- Done when:
  - [ ] All scheduled probes and recovery delays use injected jitter.
  - [ ] Circuit breakers prevent stale target queues.
  - [ ] Local functionality survives unrelated network failures.
  - [ ] Shared verification and independent review pass.

### FL-26 — Implement Home Assistant REST plugin

- Agent: Sol
- Size: M
- Milestone: M2 All v1 plugins + reliability
- Blocked by: FL-03, FL-04, FL-05
- Context: [SPEC §3.5](../spec/SPEC.md), [reliability §§2.5,4.5,6.4](../architecture/reliability.md), [discovery §§2.5,3,5](../architecture/discovery.md). HA provides the broadest immediate smart-home integration.
- Goal: Implement manual HA connection configuration, authenticated validation, `fire_event`, `call_service`, safe health checks and basic capability evidence.
- Scope: `plugins/home-assistant/`, `schemas/plugins/home-assistant/`, plugin tests, catalog entries and a dedicated composition registration module. Exclude mDNS, HA WebSocket API, cloud onboarding and generic device discovery.
- Design: Use `reqwest` through a project-owned HTTP adapter. Reuse an approved shared transport seam when available.

  ```rust
  pub trait HaTransport {
      fn api_status(&self) -> PluginFuture<HaStatus>;
      fn fire_event(&self, event: HaEvent) -> PluginFuture<HaResponse>;
      fn call_service(&self, call: HaServiceCall)
          -> PluginFuture<HaResponse>;
  }

  pub struct HomeAssistantPlugin<T: HaTransport> {
      client: T,
  }
  ```

  Use authenticated GET `/api/` for health, POST `/api/events/<type>` and POST `/api/services/<domain>/<service>` for actions.
- Behaviour & edge cases:
  - Require confirmed endpoint and secret reference before authentication.
  - Validate TLS when HTTPS is configured and restrict credential forwarding across redirects.
  - API acceptance does not prove a physical lamp changed state.
  - 401/403 → Blocked. 429 honours `Retry-After`. 5xx follows health backoff.
  - Timeout after dispatch → Unknown without replay.
  - `ha.auth_failed` — Error. `ha.rate_limited` — Warning. `ha.unavailable` — Error. `ha.capability_missing` — Error for a confirmed missing capability.
- Tests:
  - `validate_uses_authenticated_get` — configured fake → expected request.
  - `service_and_event_payloads_match_contract` — sample actions → exact paths and JSON.
  - `unauthorized_blocks_target` — 401 → no retry loop. B36, D18.
  - `retry_after_controls_recovery` — 429 → correct next eligible probe. B37.
  - `lost_response_is_not_replayed` — accepted request, missing reply → Unknown. B38.
  - `unsupported_flash_is_not_advertised` — missing feature evidence → unavailable native flash. D19.
- Verify: `cargo test -p fl-plugin-home-assistant`, `cargo clippy -p fl-plugin-home-assistant --all-targets -- -D warnings`, `pwsh -File tools/check.ps1`. Manual C19 requires OWNER-5 and explicit test-action authorization.
- Done when:
  - [ ] Both required REST actions work against a controlled HA fake.
  - [ ] Authentication and delivery failures are correctly classified.
  - [ ] Live HA acceptance is tracked independently.
  - [ ] Shared verification and independent review pass.

### FL-27 — Implement MQTT publishing with bounded reconnect semantics

- Agent: Sol
- Size: L
- Milestone: M2 All v1 plugins + reliability
- Blocked by: FL-03, FL-04, FL-05
- Context: [SPEC §3.5](../spec/SPEC.md), [reliability §§2.5,4.5,6.4](../architecture/reliability.md), [discovery §§3.2,8](../architecture/discovery.md). MQTT reconnection must not replay old drop actions.
- Goal: Implement MQTT QoS 0/1 publishing, authentication, TLS configuration, health observation and a connection lifecycle that discards expired work.
- Scope: `plugins/mqtt/`, `schemas/plugins/mqtt/`, controlled broker fixtures, catalog entries and a dedicated registration module. Exclude MQTT discovery topics and background test publications.
- Design: Wrap `rumqttc::AsyncClient` and its externally polled `EventLoop` behind one project-owned connection adapter. Follow the [rumqttc event-loop contract](https://docs.rs/rumqttc/latest/rumqttc/).

  ```rust
  pub trait MqttTransport {
      fn connect(&mut self, settings: BrokerSettings)
          -> PluginFuture<ConnectionEvidence>;
      fn publish(&mut self, request: PublishRequest)
          -> PluginFuture<PublishReceipt>;
      fn disconnect(&mut self) -> PluginFuture<()>;
  }

  pub struct PublishRequest {
      pub event_id: EventId,
      pub deadline: MonoTime,
      pub qos: DeliveryQos,
      pub retain: bool,
  }
  ```

  Document client queue limits, packet-ID correlation and the reconnect strategy for outstanding QoS 1 messages.
- Behaviour & edge cases:
  - Defaults QoS 0, retain false, keepalive 30 seconds.
  - Validate topic, client ID, TLS settings and credential references.
  - QoS 0 success means accepted for sending. QoS 1 requires PUBACK for broker confirmation.
  - Preserve event identity when permitted protocol retransmission produces a duplicate.
  - Prevent offline-buffer replay across disconnection or expired deadlines.
  - Use the existing connection for health checking.
  - `mqtt.auth_failed` — Error. `mqtt.disconnected` — Error when unavailable. `mqtt.publish_timeout` — Error when persistent.
- Tests:
  - `qos_zero_reports_transport_acceptance` — publication → Accepted.
  - `qos_one_requires_puback` — response received → Confirmed.
  - `disconnect_discards_expired_publications` — reconnect after one minute → no obsolete drops. B40, D46.
  - `lost_puback_preserves_event_identity` — QoS 1 retry → same event ID. B41.
  - `health_does_not_publish_messages` — scheduled health check → no application payload.
  - `invalid_server_certificate_is_rejected` — untrusted TLS endpoint → controlled failure.
- Verify: `cargo test -p fl-plugin-mqtt`, `cargo clippy -p fl-plugin-mqtt --all-targets -- -D warnings`, `pwsh -File tools/check.ps1`. Exercise a controlled broker disconnect/reconnect scenario. Manual C19 requires OWNER-6.
- Done when:
  - [ ] QoS 0/1 delivery semantics are documented and tested.
  - [ ] Reconnection cannot replay expired drop actions.
  - [ ] Health monitoring does not require a second MQTT client.
  - [ ] Shared verification and independent review pass.

### FL-28 — Validate rustuya on the owner's lamp

- Agent: Astra
- Size: M
- Milestone: M2 All v1 plugins + reliability
- Blocked by: FL-01, OWNER-4
- Context: [SPEC §3.5](../spec/SPEC.md), [reliability §4.5](../architecture/reliability.md), [discovery §§3.2,4.1,8](../architecture/discovery.md). Direct Tuya compatibility is the highest hardware uncertainty.
- Goal: Establish whether the selected `rustuya` libraries support the owner's actual device, Windows toolchain, protocol, DPS representation and controlled restoration workflow.
- Scope: `spikes/tuya/`, isolated dependency lockfile, `docs/testing/tuya-spike.md` and a proposed decision entry. Exclude production plugin registration, credential acquisition, library forks and implementation of custom Tuya cryptography.
- Design: Use an isolated harness with `rustuya` and `rustuya-tokio`. Test the library through a small adapter representing the eventual plugin boundary.

  ```rust
  pub trait TuyaProbe {
      fn identify(&mut self) -> ProbeFuture<DeviceIdentity>;
      fn read_state(&mut self) -> ProbeFuture<DpsSnapshot>;
      fn set_verified_state(&mut self, change: SafeChange)
          -> ProbeFuture<CommandEvidence>;
      fn restore(&mut self, snapshot: DpsSnapshot)
          -> ProbeFuture<CommandEvidence>;
  }
  ```

  Use the supplied protocol and credentials locally. Record sanitized protocol, capability and result data only.
- Behaviour & edge cases:
  - Begin with a read-only identity and DPS check.
  - Require explicit authorization before changing hardware state.
  - Preserve original power, mode, brightness and colour where supported.
  - Test one physical connection, timeout, competing-client behaviour and restoration.
  - Record untested protocol versions as unverified.
  - Candidate results include `tuya.protocol_unsupported` — Error, `tuya.auth_failed` — Error and `tuya.connection_busy` — Warning or Error according to persistence.
  - A failed spike remains valid evidence. Do not silently substitute another protocol implementation.
- Tests:
  - `library_builds_on_windows_msvc` — clean build → compatible harness.
  - `verified_identity_returns_dps` — supported device → normalized state. D22–D23.
  - `unknown_dps_never_receives_write` — missing profile → read-only result. D25.
  - `authorized_change_restores_original_state` — controlled change → observed restoration.
  - `connection_contention_is_bounded` — competing client → no connection storm. B42.
- Verify: `cargo test --manifest-path spikes/tuya/Cargo.toml`, `cargo clippy --manifest-path spikes/tuya/Cargo.toml --all-targets -- -D warnings`, `cargo audit --file spikes/tuya/Cargo.lock`, `pwsh -File tools/check.ps1`. Run the separately authorized manual hardware scenario with sensitive output disabled.
- Done when:
  - [ ] Exact tested device profile and protocol support are recorded safely.
  - [ ] Dependency suitability and security evidence are documented.
  - [ ] A clear supported/unsupported verdict exists.
  - [ ] No real credentials or device identifiers are committed.
  - [ ] Shared verification and independent review pass.

### FL-29 — Implement Tuya LAN actions, cancellation and restoration

- Agent: Astra
- Size: L
- Milestone: M2 All v1 plugins + reliability
- Blocked by: FL-10, FL-19, FL-28
- Context: [SPEC §3.5](../spec/SPEC.md), [core §5.2](../architecture/core.md), [reliability §§4.5,7 B42–B45](../architecture/reliability.md), [discovery §§3,5](../architecture/discovery.md). Start only after FL-28 produces a positive compatibility verdict.
- Goal: Implement direct LAN control for verified Tuya profiles, including power, colour, brightness and a cancellable flash sequence with original-state restoration.
- Scope: `plugins/tuya/`, `schemas/plugins/tuya/`, Tuya emulator fixtures, catalog entries and dedicated registration module. Exclude cloud onboarding, unsupported DPS mappings, network discovery and custom protocol implementation.
- Design: Use the FL-28-approved libraries behind `TuyaTransport`. Integrate commands with the resource arbiter.

  ```rust
  pub trait TuyaTransport {
      fn verify_identity(&mut self) -> PluginFuture<DeviceIdentity>;
      fn read_dps(&mut self) -> PluginFuture<DpsSnapshot>;
      fn set_dps(&mut self, patch: VerifiedDpsPatch)
          -> PluginFuture<DeviceAck>;
  }

  pub struct EffectChain {
      pub generation: Generation,
      pub execution_id: ExecutionId,
      pub original: RestorableState,
  }
  ```

  Derive resource ownership from verified device identity. Publish supported capability descriptors for confirmed mappings.
- Behaviour & edge cases:
  - One connection and one physical executor per device.
  - No write to an unverified replacement device at the prior address.
  - Verify DPS meaning and ranges before exposing commands.
  - Serialize setup, state reads, commands, cancellation and restore.
  - Suppress intermediate restoration during preemption chains.
  - Restore exactly once after the final compatible effect.
  - Missing capabilities block only dependent actions.
  - `tuya.identity_conflict`, `tuya.auth_failed`, `tuya.restore_failed`, `tuya.capability_missing` — Error.
- Tests:
  - `single_device_uses_one_connection` — concurrent probe/action → serialized requests. B42, D27.
  - `reused_ip_is_not_trusted` — changed device identity → zero commands. B43, D35.
  - `confirmed_key_failure_blocks_target` — authentication failure → corrective action. B44, D26.
  - `preemption_chain_restores_original_once` — three effects → exact restoration. A21.
  - `old_generation_cannot_restore` — obsolete completion → no write. A22.
  - `restore_failure_creates_distinct_problem` — disconnect during restoration → explicit Problem. B45.
  - `capability_loss_blocks_only_affected_action` — changed DPS → isolated impact. D28–D31.
- Verify: `cargo test -p fl-plugin-tuya`, `cargo clippy -p fl-plugin-tuya --all-targets -- -D warnings`, `pwsh -File tools/check.ps1`. Run emulator tests first. Reserve real flash/cancel/restore acceptance for C20 with owner authorization.
- Done when:
  - [ ] Supported device mappings are explicit and evidence-based.
  - [ ] Physical execution, cancellation and restoration are serialized.
  - [ ] Unsupported hardware remains safely blocked.
  - [ ] Shared verification and independent review pass.

---

## M3 — UI + host polish

### FL-30 — Complete JSON-RPC controller, execution modes and state subscriptions

- Agent: Astra
- Size: L
- Milestone: M3 UI + host polish
- Blocked by: FL-06, FL-08, FL-09, FL-10, FL-11, FL-19
- Context: [core §§1.1,10,14](../architecture/core.md), [reliability §§5–6,9](../architecture/reliability.md). All clients must use the same domain controller and observe authoritative state.
- Goal: Implement transport-independent JSON-RPC dispatch, capability negotiation, safe execution modes, command authorization, operation tracking and bounded snapshot/delta subscriptions.
- Scope: `crates/fl-rpc/src/{controller,authorization,subscriptions}/`, `crates/fl-engine/src/modes/`, `tests/contracts/rpc/`, `tests/scenarios/modes/`. Exclude HTTP/WS transport code, React components and native DLL binding implementation.
- Design: Use generated DTOs and a project-owned controller. Represent transport permissions as an explicit allowlist.

  ```rust
  pub enum Caller {
      Host,
      AuthenticatedUi(SessionId),
  }

  pub fn dispatch(
      caller: Caller,
      request: RpcRequest,
      app: &dyn ApplicationPort,
  ) -> Result<RpcResponse, RpcFault>;

  pub enum ExecutionMode {
      Live,
      LogOnly,
      DryRun,
      TestEvent,
      Paused,
  }
  ```

  Implement MVP methods from reliability §5.4, `core.hello`, status, problems, config, plugins, filters, source rechecks, secret writes, testing, traces and sanitized diagnostics. Advertise only implemented capabilities.
- Behaviour & edge cases:
  - FFI-only lifecycle, event injection, process and storage response methods remain inaccessible to WS.
  - `DryRun` clones working state and performs zero external I/O.
  - `LogOnly` processes real events with separate stage state.
  - `TestEvent` uses isolated windows, real arbiters and explicit confirmation.
  - `Paused` cancels waiting intents and preserves health observation.
  - Maximum eight subscribers, Q3 capacity 256 per subscriber.
  - Send `lagged` and require snapshot resynchronization after overflow.
  - Request faults `rpc.invalid_params`, `rpc.forbidden`, `rpc.busy`, `config.revision_conflict` remain RPC errors.
- Tests:
  - `dry_run_preserves_working_state` — simulation → no I/O or live mutations. A28.
  - `log_only_never_executes_actions` — real drop → trace only. A29.
  - `explicit_test_uses_real_arbiter` — no live game → allowed test path. A30.
  - `pause_cancels_waiters_and_keeps_health` — pause → no new runs. A41.
  - `slow_subscriber_receives_lagged` — overflow → recovery snapshot. B51.
  - `ui_cannot_inject_source_events` — forbidden method → denial. B54.
  - `diagnostic_export_removes_sensitive_values` — private fixture → safe output. C24.
- Verify: `cargo test -p fl-rpc`, `cargo test -p fl-engine modes`, `cargo clippy -p fl-rpc --all-targets -- -D warnings`, `pwsh -File tools/check.ps1`. Replay identical allowed commands through the FFI and simulated WS caller.
- Done when:
  - [ ] Controller authority is independent of transport implementation.
  - [ ] All five execution modes have observable tested semantics.
  - [ ] Subscriptions and long-running commands remain bounded.
  - [ ] Shared verification and independent review pass.

### FL-31 — Serve and secure the loopback React application

- Agent: Astra
- Size: L
- Milestone: M3 UI + host polish
- Blocked by: FL-03, FL-30
- Context: [core §§10,14](../architecture/core.md), [reliability §§3.3,5.4,7 B54–B56,8–9](../architecture/reliability.md). A local web application can issue real automation commands and requires a strict authentication boundary.
- Goal: Serve static frontend assets and authenticated JSON-RPC WebSocket connections on loopback with one-time launch codes and safe port fallback.
- Scope: `crates/fl-web/`, server composition adapter, `tests/contracts/ws/`, frontend build asset integration and associated message entries. Exclude React features, LAN binding and remote access.
- Design: Use Axum, Tokio, Tower middleware and approved secure randomness behind `UiServer` and `SessionIssuer`.

  ```rust
  pub trait UiServer {
      fn start(&self, request: BindRequest)
          -> ServerFuture<UiEndpoint>;
      fn stop(&self) -> ServerFuture<()>;
  }

  pub trait SessionIssuer {
      fn issue_launch_code(&mut self) -> LaunchCode;
      fn exchange(&mut self, code: LaunchCode)
          -> Result<UiSession, AuthFault>;
  }
  ```

  Serve the compiled Vite application. Exchange a short-lived single-use code for an in-memory session. Authenticate the WebSocket before RPC access.
- Behaviour & edge cases:
  - Bind `127.0.0.1:55505`, then 55506–55515, then port zero.
  - Validate Host and applicable Origin against the actual endpoint. Reject foreign and malformed origins, including `null` on protected requests.
  - No persistent session token in URLs, cookies, logs or localStorage.
  - No state-changing GET requests.
  - Limit messages to 64 KiB and requests to 50 per second per connection.
  - Failed authentication returns a controlled authorization failure.
  - `ui.bind_failed` — Error when configured automation can continue. `ui.setup_unavailable` — Critical when first-run setup cannot proceed.
- Tests:
  - `launch_code_can_be_consumed_once` — repeated exchange → second rejected. B55.
  - `foreign_origin_and_host_are_rejected` — mismatched headers → access denied. B55.
  - `websocket_cannot_call_host_methods` — authenticated UI → forbidden operation. B54.
  - `occupied_default_port_uses_next_candidate` — occupied port → actual endpoint reported. B56.
  - `all_bind_failures_preserve_automation` — no endpoint → configured execution continues.
  - `oversize_and_rate_limit_are_enforced` — excess input → controlled rejection.
  - `ffi_and_websocket_share_response_contract` — equivalent requests → matching DTOs. C01.
- Verify: `npm --prefix ui run build`, `cargo test -p fl-web`, `cargo clippy -p fl-web --all-targets -- -D warnings`, `pwsh -File tools/check.ps1`. Open the test application in a browser and confirm replaying a consumed launch URL does not authenticate.
- Done when:
  - [ ] The production server listens exclusively on loopback.
  - [ ] Authentication, method permissions and request limits are tested.
  - [ ] The host receives the actual bound endpoint.
  - [ ] Shared verification and independent review pass.

### FL-32 — Build minimal React setup, status, pipeline and target UI

- Agent: Sol
- Size: L
- Milestone: M3 UI + host polish
- Blocked by: FL-03, FL-05, FL-30
- Context: [SPEC §§3.6,6.1](../spec/SPEC.md), [core §10](../architecture/core.md), [reliability §§3,5–6](../architecture/reliability.md). The owner needs to configure and diagnose a complete workflow without manually editing configuration files.
- Goal: Implement a compact functional React UI covering first-run setup, application status, active Problems, pipeline JSON editing, manual targets, explicit testing and recent run traces.
- Scope: `ui/src/api/`, `ui/src/features/`, `ui/src/shared/`, `ui/src/App.tsx`, frontend tests and applicable UI assets. Exclude native tray logic, visual node editors, automatic discovery and core business rules.
- Design: Use React, strict TypeScript, generated contracts, Ajv, browser WebSocket APIs, Vitest and Testing Library. Present a single compact application shell with four main sections: Status, Pipelines, Targets and Runs.

  ```ts
  interface CoreClient {
    call<M extends RpcMethod>(
      method: M,
      params: RpcParams<M>
    ): Promise<RpcResult<M>>;

    subscribe(onDelta: (delta: StateDelta) => void): Unsubscribe;
  }

  interface PipelineEditorState {
    baseRevision: number;
    draft: string;
    violations: FieldViolation[];
  }
  ```

  First-run flow uses approved game paths, filter inspection, event bindings, generation and manual target setup. Reuse the same configuration components during subsequent edits.
- Behaviour & edge cases:
  - Fetch initial snapshot and resynchronize after reconnect or `lagged`.
  - Show current detector, game session, selected-filter evidence, target health and relevant Problems.
  - Provide JSON form validation with field paths and revision-conflict recovery.
  - Never read an existing secret back into a form.
  - Clearly distinguish Validate, Dry Run, Test Action and Test Event.
  - Record `tests.feedback` independently of transport success.
  - Provide Problem acknowledgement, Critical summary and per-intent trace details.
  - `ui.connection_lost` — Warning while disconnected. Render core-provided Error/Critical codes through the shared catalog.
- Tests:
  - `first_run_can_generate_filter_and_add_target` — mocked RPC → complete configuration workflow.
  - `invalid_pipeline_preserves_draft` — invalid JSON → explanation without losing edits.
  - `revision_conflict_requires_refresh` — conflict → no silent overwrite.
  - `secret_field_never_displays_saved_value` — existing target → reference status only.
  - `lagged_subscription_requests_snapshot` — missed revisions → fresh view.
  - `paused_mode_cannot_silently_send_test` — real action attempt → explicit confirmation requirement.
  - `run_trace_explains_coalesced_and_failed_intents` — mixed outcomes → readable explanations.
- Verify: `npm --prefix ui run typecheck`, `npm --prefix ui run lint`, `npm --prefix ui test -- --run`, `npm --prefix ui run build`, `pwsh -File tools/check.ps1`. Manually exercise the four sections with mocked contracts and, when available, FL-31.
- Done when:
  - [ ] A user can configure one game, one filter, one target and one pipeline.
  - [ ] Problems and execution traces explain observable outcomes.
  - [ ] All real-action controls require explicit user intent.
  - [ ] Shared verification and independent review pass.

### FL-33 — Complete tray, WebView2, emergency handling and Windows notifications

- Agent: Sol
- Size: L
- Milestone: M3 UI + host polish
- Blocked by: FL-21, FL-23, FL-24, FL-25, FL-26, FL-27, FL-30, FL-31, FL-32
- Context: [core §§8,10,13](../architecture/core.md), [reliability §§3–5,7,9](../architecture/reliability.md). The Windows application must remain manageable during UI failures and fullscreen gameplay.
- Goal: Finish the desktop application lifecycle, integrate context and health services, expose installed plugins, present the web application and implement reliable native fallback behaviour.
- Scope: `host/FilterLight.Host/{Tray,Windows,Notifications,Lifecycle,Composition}/`, `host/FilterLight.Platform/{Foreground,Diagnostics}/`, `crates/fl-ffi/src/composition/` registration updates, host integration tests and deployment notes. Exclude new business rules, installer development and automatic elevation.
- Design: Use WinForms NotifyIcon, Microsoft.Web.WebView2, documented foreground-window geometry APIs, a current-user mutex/activation mechanism and `System.Diagnostics.EventLog`.

  ```csharp
  public interface ITray
  {
      void Apply(TrayView view);
  }

  public interface IWindowHost
  {
      Task OpenAsync(LaunchTicket ticket, CancellationToken ct);
  }

  public interface IEventSink
  {
      Task<EventWriteResult> WriteAsync(
          ProblemEpisode episode, CancellationToken ct);
  }
  ```

  Integrate optional Tuya registration when FL-29 is available. Register completed context, process, recovery and action services at composition boundaries.
- Behaviour & edge cases:
  - Second instance activates the first instance and exits.
  - Tray supports Open, Open in browser, Pause/Resume, Test Drop and Exit.
  - WebView2 absence opens the system browser with a fresh one-time code.
  - Use UI modal when available and native emergency fallback when unavailable.
  - Forward foreground/fullscreen facts without screen capture.
  - Event Log receives Error/Critical once per episode. Warning never generates an entry.
  - Never attempt runtime Event Log source creation requiring elevation. Document deployment provisioning and visible fallback if the sink is unavailable. Microsoft documents the privilege requirement for [EventLog.CreateEventSource](https://learn.microsoft.com/en-us/dotnet/api/system.diagnostics.eventlog.createeventsource).
  - Monitor heartbeat every two seconds and treat six seconds without progress as suspected failure.
  - `host.webview_unavailable` — Warning. `host.event_log_unavailable` — Warning. `core.unresponsive` — Critical.
- Tests:
  - `second_instance_activates_first` — duplicate startup → one active host. C04.
  - `missing_webview_opens_browser` — unavailable runtime → browser fallback. B57.
  - `missing_core_shows_native_emergency_dialog` — unavailable DLL → safe startup refusal. B58.
  - `fullscreen_never_steals_focus` — active fullscreen game → deferred Critical summary. C21.
  - `event_log_receives_only_error_and_critical` — all severities → expected routing. A48.
  - `event_sink_failure_does_not_recurse` — unavailable Event Log → bounded internal warning.
  - `watchdog_stops_sources_before_restart_offer` — stalled core → controlled emergency state.
- Verify: `dotnet build FilterLight.slnx -warnaserror`, `dotnet test FilterLight.slnx --filter "Tray|Window|Notification|Lifecycle"`, `cargo build -p fl-ffi`, `npm --prefix ui run build`, `pwsh -File tools/check.ps1`, `pwsh -File tools/smoke.ps1 -Detector CloudFiles`. Manually validate tray operation, browser fallback and single-instance behaviour under a standard Windows user.
- Done when:
  - [ ] Windows startup, normal operation and controlled shutdown work through the actual UI.
  - [ ] Context, health and available plugin registrations are composed.
  - [ ] Critical handling, fullscreen deferral and Event Log routing follow owner decisions.
  - [ ] Any outstanding hardware-specific integration remains explicitly capability-gated.
  - [ ] Shared verification and independent review pass.

### FL-34 — Prepare game manual test checklist and release evidence template

- Agent: Haiku
- Size: S
- Milestone: M3 UI + host polish
- Blocked by: FL-02
- Context: [SPEC §§2,9](../spec/SPEC.md), [reliability §§7,9](../architecture/reliability.md), [discovery §9](../architecture/discovery.md). Hardware and in-game behaviour cannot be established by automated fake tests alone.
- Goal: Produce a reproducible owner-facing manual checklist, sanitized evidence template and explicit MVP release-gate table. This task prepares testing instructions. OWNER-9 performs the actual acceptance.
- Scope: `docs/testing/game-manual-checklist.md`, `docs/testing/release-evidence.md`, `tests/fixtures/manual/` containing blank or synthetic templates only. Exclude application changes, real credentials, game modification and fabricated test results.
- Design: Use Markdown tables and an optional schema-validated evidence record. Each scenario must contain prerequisites, setup, operation, expected evidence, cleanup and result.

  ```ts
  interface ManualEvidence {
    testId: string;
    osBuild: string;
    game: "poe1" | "poe2" | "none";
    detector: "cloudfiles" | "oplock" | "none";
    result: "pass" | "fail" | "blocked" | "unverified";
    observedOpens?: number;
    expectedActions?: number;
    observedActions?: number;
    sanitizedNotes: string;
  }
  ```

  Include an explicit distinction between OS open evidence, API acknowledgement and hardware observation.
- Behaviour & edge cases:
  - Cover Windows 10 22H2 and Windows 11 without elevation.
  - Cover PoE1 and PoE2, selected currencies, unique items, white items and generic Show blocks.
  - Cover map combat, 10+ drops, loading a zone with existing items and repeated opens at 50–500 ms intervals.
  - Cover filter reload, selected/loaded INI evidence, OneDrive Documents, source immutability and recovery after shutdown.
  - Cover original/default/custom WAV and MP3 import.
  - Cover oplock acknowledgement and hang safety using an isolated helper before any game acceptance.
  - Include C19 HA/MQTT, C20 Tuya, C21 fullscreen, C23 soak and C24 diagnostics.
  - Explicitly prohibit volume, mute and audibility testing.
  - Record expected `source.fallback_oplock` — Warning and `source.no_detector` — Critical cases.
- Tests:
  - `all_release_gates_have_manual_steps` — checklist audit → C11, C14, C16, C20 and oplock hang covered.
  - `both_games_and_detectors_have_rows` — matrix review → no omitted combination.
  - `evidence_template_defaults_to_unverified` — blank record → no implied pass.
  - `manual_procedure_preserves_safety_boundaries` — document review → no prohibited game access.
- Verify: `git diff --check`, `pwsh -File tools/check.ps1`. Manually cross-reference reliability §7 C01–C24 and discovery §9 D37–D47, marking deferred discovery cases explicitly.
- Done when:
  - [ ] Every release-blocking manual test has executable instructions.
  - [ ] Expected evidence is measurable and sanitized.
  - [ ] Hardware-dependent results are blank or explicitly unverified.
  - [ ] The owner can run acceptance without additional chat context.
  - [ ] Shared verification and independent review pass.

---

## M4 — Discovery

### FL-35 — Evaluate LANwatch on unprivileged Windows and document discovery verdict

- Agent: Astra
- Size: M
- Milestone: M4 Discovery
- Blocked by: FL-01
- Context: [SPEC §3.7](../spec/SPEC.md), [discovery §§1,2.6,4–9](../architecture/discovery.md). The owner selected LANwatch as the first dependency to evaluate. A production adoption decision requires Windows evidence.
- Goal: Determine whether LANwatch can provide the required identification and discovery capabilities as a maintained, safely constrained, unprivileged Windows library.
- Scope: `spikes/lanwatch/`, isolated manifest and lockfile, `crates/fl-discovery/src/contracts.rs`, `docs/testing/lanwatch-spike.md` and proposed ADR evidence. Exclude production discovery registration, broad network inventory, packet capture, automatic pairing and action execution.
- Design: Inspect the [LANwatch upstream project](https://github.com/rvido/LANwatch), pin an exact candidate revision and evaluate it through a project-owned transport interface. Use isolated synthetic advertisements and owner-authorized controlled local test services.

  ```rust
  pub trait Discoverer: Send + Sync {
      fn capabilities(&self) -> DiscoveryCapabilities;

      fn start(
          &self,
          request: DiscoveryRequest,
          sink: ObservationSink,
          cancel: Cancellation,
      ) -> DiscoveryFuture<DiscoveryResult>;
  }

  pub struct DiscoveryRequest {
      pub scan_id: ScanId,
      pub network_generation: u64,
      pub interfaces: Vec<InterfaceId>,
      pub deadline: MonoTime,
  }
  ```

  Evaluate whether passive packet capture and unrelated protocols can be completely disabled. Compare the documented fallback candidates only if LANwatch fails a required criterion.
- Behaviour & edge cases:
  - Establish MSVC build and library-import viability.
  - Verify operation without administrator privileges, drivers or automatic firewall changes.
  - Restrict experiments to controlled local services on authorized interfaces.
  - Reject any required raw capture, indiscriminate address probing or privileged dependency.
  - Check whether observations support interface identity, bounded processing, cancellation and network-generation tagging.
  - Test mDNS HA, MQTT and SSDP fixtures, including recognizable unsupported devices.
  - Never send credentials or control commands.
  - Candidate reporting codes include `discovery.interface_unavailable` — Warning, `discovery.provider_failed` — Error and `discovery.permission_denied` — Warning.
  - Discovery failure must leave manual target setup available.
- Tests:
  - `candidate_builds_as_msvc_library` — pinned dependency → reproducible build verdict.
  - `capture_can_be_disabled_completely` — dependency feature inspection → no prohibited runtime requirement.
  - `controlled_ha_advertisement_is_identified` — synthetic HA advertisement → normalized evidence. D01.
  - `malformed_advertisement_is_bounded` — malformed fixture → safe rejection. D03–D04.
  - `interfaces_remain_distinct` — identical synthetic addresses on separate interfaces → distinct observations. D09.
  - `cancel_discards_late_observations` — stopped discovery → no accepted late result. D40, D42.
  - `unprivileged_firewall_failure_preserves_manual_add` — controlled refusal → safe degradation. D37, D47.
- Verify: `cargo build --manifest-path spikes/lanwatch/Cargo.toml --target x86_64-pc-windows-msvc`, `cargo test --manifest-path spikes/lanwatch/Cargo.toml`, `cargo clippy --manifest-path spikes/lanwatch/Cargo.toml --all-targets -- -D warnings`, `cargo audit --file spikes/lanwatch/Cargo.lock`, `pwsh -File tools/check.ps1`. Record any upstream build failure in the isolated spike report while keeping the main workspace green.
- Done when:
  - [ ] A pass/fail matrix identifies build, privileges, capture, network isolation, cancellation, licensing and maintenance constraints.
  - [ ] The same `Discoverer` boundary can support fallback libraries.
  - [ ] Unsupported capabilities are documented without speculative claims.
  - [ ] OWNER-8 receives a concrete adoption recommendation.
  - [ ] Shared verification and independent review pass.

---

## 6. Parallel execution plan

### 6.1. Recommended first assignments

| Order | Astra | Sol | Haiku |
|---|---|---|---|
| Bootstrap | Review foundational interfaces with Claude Code | FL-01 | Prepare schema inventory from approved documents |
| Contracts | FL-04 after FL-02 | FL-03 after FL-02 | FL-02 |
| First independent work | FL-06 | FL-12 | FL-05 |
| Next independent work | FL-14 | FL-13 | FL-34 |
| Detection chain | FL-15 | FL-17 | FL-24 |
| Business chain | FL-09, FL-10 | FL-08, FL-20 | Contract fixtures and review corrections within assigned tasks |
| Integration | FL-07, FL-16, FL-19 | FL-11, FL-18 | Approved review corrections |
| M1 gate | FL-21, FL-22 | Assist through fixes within owned tasks | Checklist consistency review |

Additional independent workers of the same model class can execute ready tasks concurrently without sharing mutable implementation files.

### 6.2. High-value parallel branches

```text
OWNER-1 + OWNER-2
        │
      FL-01
        ├── FL-02 ──┬── FL-03 ── Generated contracts
        │           ├── FL-04 ── Domain ports and testkit
        │           ├── FL-05 ── Message catalog
        │           └── FL-34 ── Manual acceptance checklist
        │
        ├── FL-28 ── Tuya hardware evidence, with OWNER-4
        └── FL-35 ── LANwatch evidence

After contracts
        ├── FL-06 → FL-07                   Actor and ABI
        ├── FL-08                           Problems
        ├── FL-09 → FL-11                   Pipeline and config
        ├── FL-10 → FL-19                   Arbiter and execution
        ├── FL-12                           Windows storage
        ├── FL-13 + FL-14 + FL-15 → FL-16  Detection
        ├── FL-17 → FL-18                   Filters and sounds
        ├── FL-20                           Webhook
        ├── FL-23 + FL-24                   Game context
        ├── FL-26 + FL-27                   HA and MQTT
        └── FL-30 → FL-31 + FL-32           RPC and UI

M1 acceptance
        FL-21 → FL-22

MVP acceptance
        FL-22 + FL-29 + FL-33 + FL-34
                    ↓
                 OWNER-9
```

The JSON dependency list below is authoritative wherever this simplified diagram omits secondary blockers.

### 6.3. Scope isolation for parallel agents

- FL-02 owns canonical schemas.
- FL-03 owns generated artifacts.
- FL-04 owns common domain interfaces.
- FL-05 establishes catalog conventions. Subsequent tasks add their own code-specific entries and fixtures.
- FL-06 owns actor and queue infrastructure.
- FL-21 owns initial application composition.
- Each integration owns its dedicated registration module.
- FL-33 owns final application registration and Windows composition.
- FL-28 and FL-35 remain isolated experiments. Their candidate dependencies must not enter the main production dependency graph before approval.

### 6.4. Release gates

| Gate | Required evidence | Blocking |
|---|---|---|
| Automated quality | Workspace build, formatting, static analysis, tests and dependency checks | Yes |
| M1 controlled smoke | FL-22 | Yes |
| Detector safety | Oplock cancellation regression, delayed completion and hang test | Yes |
| C11 | Actual filter reload behaviour for both detector modes | Yes |
| C14 | Verified saved and loaded filter representation for both games | Yes |
| C16 | Real opens of original/default/imported owned sounds | Yes |
| C20 | Real Tuya execution, cancellation and restoration | Yes for direct Tuya release |
| C19 | Controlled real HA and MQTT integration evidence | Required for claiming validated integrations |
| C23 | 24-hour soak with bounded memory and handles | Required before production-readiness claim |
| C24 | Sanitized diagnostics and secret-handling evidence | Yes |
| Discovery | FL-35 verdict and OWNER-8 decision | Blocks production discovery only |

If FL-28 fails, direct Tuya remains unavailable until the owner approves an alternative or explicitly changes the MVP release scope. HA-mediated Tuya control can still be tested through FL-26.



## 7. Machine-readable task index

```json
[
  {
    "id": "OWNER-1",
    "title": "Prepare development toolchain",
    "agent": "Owner",
    "size": "S",
    "milestone": "M0",
    "blockedBy": []
  },
  {
    "id": "OWNER-2",
    "title": "Approve roadmap and MVP scope",
    "agent": "Owner",
    "size": "S",
    "milestone": "M0",
    "blockedBy": []
  },
  {
    "id": "OWNER-3",
    "title": "Approve distributable default sound",
    "agent": "Owner",
    "size": "S",
    "milestone": "M1",
    "blockedBy": []
  },
  {
    "id": "OWNER-4",
    "title": "Provide Tuya test environment",
    "agent": "Owner",
    "size": "S",
    "milestone": "M2",
    "blockedBy": []
  },
  {
    "id": "OWNER-5",
    "title": "Provide Home Assistant test environment",
    "agent": "Owner",
    "size": "S",
    "milestone": "M2",
    "blockedBy": []
  },
  {
    "id": "OWNER-6",
    "title": "Provide MQTT test environment",
    "agent": "Owner",
    "size": "S",
    "milestone": "M2",
    "blockedBy": []
  },
  {
    "id": "OWNER-7",
    "title": "Confirm PoE2 saved-filter representation",
    "agent": "Owner",
    "size": "S",
    "milestone": "M2",
    "blockedBy": []
  },
  {
    "id": "OWNER-8",
    "title": "Decide discovery implementation",
    "agent": "Owner",
    "size": "S",
    "milestone": "M4",
    "blockedBy": ["FL-35"]
  },
  {
    "id": "OWNER-9",
    "title": "Execute game and hardware acceptance",
    "agent": "Owner",
    "size": "L",
    "milestone": "M3",
    "blockedBy": [
      "OWNER-5",
      "OWNER-6",
      "OWNER-7",
      "FL-22",
      "FL-29",
      "FL-33",
      "FL-34"
    ]
  },
  {
    "id": "FL-01",
    "title": "Bootstrap workspace, Windows solution and CI",
    "agent": "Sol",
    "size": "M",
    "milestone": "M0",
    "blockedBy": ["OWNER-1", "OWNER-2"]
  },
  {
    "id": "FL-02",
    "title": "Define versioned JSON schemas and contract fixtures",
    "agent": "Haiku",
    "size": "M",
    "milestone": "M0",
    "blockedBy": ["FL-01"]
  },
  {
    "id": "FL-03",
    "title": "Generate Rust, C# and TypeScript contracts",
    "agent": "Sol",
    "size": "M",
    "milestone": "M0",
    "blockedBy": ["FL-02"]
  },
  {
    "id": "FL-04",
    "title": "Establish domain contracts, plugin ports and deterministic testkit",
    "agent": "Astra",
    "size": "M",
    "milestone": "M0",
    "blockedBy": ["FL-02"]
  },
  {
    "id": "FL-05",
    "title": "Create English message catalog and rendering tests",
    "agent": "Haiku",
    "size": "M",
    "milestone": "M0",
    "blockedBy": ["FL-02"]
  },
  {
    "id": "FL-06",
    "title": "Implement bounded ingress, single-owner core loop and virtual-time replay",
    "agent": "Astra",
    "size": "L",
    "milestone": "M1",
    "blockedBy": ["FL-04"]
  },
  {
    "id": "FL-07",
    "title": "Implement C ABI and managed interop lifecycle",
    "agent": "Astra",
    "size": "L",
    "milestone": "M1",
    "blockedBy": ["FL-03", "FL-06"]
  },
  {
    "id": "FL-08",
    "title": "Implement ProblemRegistry, impact projection and notification policy",
    "agent": "Sol",
    "size": "M",
    "milestone": "M1",
    "blockedBy": ["FL-04", "FL-05"]
  },
  {
    "id": "FL-09",
    "title": "Compile PipelineSet and implement deterministic pipeline stages",
    "agent": "Astra",
    "size": "L",
    "milestone": "M1",
    "blockedBy": ["FL-03", "FL-04"]
  },
  {
    "id": "FL-10",
    "title": "Implement priority arbiter and per-intent lifecycle",
    "agent": "Astra",
    "size": "L",
    "milestone": "M1",
    "blockedBy": ["FL-04"]
  },
  {
    "id": "FL-11",
    "title": "Implement configuration loading, migration and transactional snapshot changes",
    "agent": "Sol",
    "size": "L",
    "milestone": "M1",
    "blockedBy": ["FL-03", "FL-04", "FL-09"]
  },
  {
    "id": "FL-12",
    "title": "Implement Windows atomic storage and DPAPI secret adapter",
    "agent": "Sol",
    "size": "M",
    "milestone": "M1",
    "blockedBy": ["FL-03", "FL-04"]
  },
  {
    "id": "FL-13",
    "title": "Implement process watcher and asynchronous game-session verification",
    "agent": "Sol",
    "size": "M",
    "milestone": "M1",
    "blockedBy": ["FL-03", "FL-04"]
  },
  {
    "id": "FL-14",
    "title": "Port hydrated Cloud Files open detection",
    "agent": "Astra",
    "size": "L",
    "milestone": "M1",
    "blockedBy": ["FL-03", "FL-04"]
  },
  {
    "id": "FL-15",
    "title": "Port oplock fallback with safe cancellation and watchdog",
    "agent": "Astra",
    "size": "L",
    "milestone": "M1",
    "blockedBy": ["FL-03", "FL-04"]
  },
  {
    "id": "FL-16",
    "title": "Implement environment probes and automatic detector selection",
    "agent": "Astra",
    "size": "M",
    "milestone": "M1",
    "blockedBy": ["FL-08", "FL-13", "FL-14", "FL-15"]
  },
  {
    "id": "FL-17",
    "title": "Parse local filters and produce non-destructive generation plans",
    "agent": "Sol",
    "size": "M",
    "milestone": "M1",
    "blockedBy": ["FL-03", "FL-04"]
  },
  {
    "id": "FL-18",
    "title": "Import sounds and publish recoverable filter copies",
    "agent": "Sol",
    "size": "L",
    "milestone": "M1",
    "blockedBy": ["FL-03", "FL-17", "OWNER-3"]
  },
  {
    "id": "FL-19",
    "title": "Implement asynchronous plugin execution and lifecycle isolation",
    "agent": "Astra",
    "size": "L",
    "milestone": "M1",
    "blockedBy": ["FL-04", "FL-06", "FL-10"]
  },
  {
    "id": "FL-20",
    "title": "Implement webhook action plugin",
    "agent": "Sol",
    "size": "M",
    "milestone": "M1",
    "blockedBy": ["FL-03", "FL-04", "FL-05"]
  },
  {
    "id": "FL-21",
    "title": "Compose the Windows host, core business flow and webhook runtime",
    "agent": "Astra",
    "size": "L",
    "milestone": "M1",
    "blockedBy": [
      "FL-07",
      "FL-08",
      "FL-09",
      "FL-10",
      "FL-11",
      "FL-12",
      "FL-13",
      "FL-16",
      "FL-18",
      "FL-19",
      "FL-20"
    ]
  },
  {
    "id": "FL-22",
    "title": "End-to-end smoke from Windows file open to webhook",
    "agent": "Astra",
    "size": "M",
    "milestone": "M1",
    "blockedBy": ["FL-21"]
  },
  {
    "id": "FL-23",
    "title": "Implement bounded Client.txt tailing and approved INI observation",
    "agent": "Sol",
    "size": "M",
    "milestone": "M2",
    "blockedBy": ["FL-03", "FL-04"]
  },
  {
    "id": "FL-24",
    "title": "Parse game context and evaluate selected-filter evidence",
    "agent": "Haiku",
    "size": "M",
    "milestone": "M2",
    "blockedBy": ["FL-04", "FL-05"]
  },
  {
    "id": "FL-25",
    "title": "Implement HealthManager, circuit breakers and recovery scheduling",
    "agent": "Astra",
    "size": "L",
    "milestone": "M2",
    "blockedBy": ["FL-06", "FL-08", "FL-10", "FL-19"]
  },
  {
    "id": "FL-26",
    "title": "Implement Home Assistant REST plugin",
    "agent": "Sol",
    "size": "M",
    "milestone": "M2",
    "blockedBy": ["FL-03", "FL-04", "FL-05"]
  },
  {
    "id": "FL-27",
    "title": "Implement MQTT publishing with bounded reconnect semantics",
    "agent": "Sol",
    "size": "L",
    "milestone": "M2",
    "blockedBy": ["FL-03", "FL-04", "FL-05"]
  },
  {
    "id": "FL-28",
    "title": "Validate rustuya on the owner's lamp",
    "agent": "Astra",
    "size": "M",
    "milestone": "M2",
    "blockedBy": ["FL-01", "OWNER-4"]
  },
  {
    "id": "FL-29",
    "title": "Implement Tuya LAN actions, cancellation and restoration",
    "agent": "Astra",
    "size": "L",
    "milestone": "M2",
    "blockedBy": ["FL-10", "FL-19", "FL-28"]
  },
  {
    "id": "FL-30",
    "title": "Complete JSON-RPC controller, execution modes and state subscriptions",
    "agent": "Astra",
    "size": "L",
    "milestone": "M3",
    "blockedBy": ["FL-06", "FL-08", "FL-09", "FL-10", "FL-11", "FL-19"]
  },
  {
    "id": "FL-31",
    "title": "Serve and secure the loopback React application",
    "agent": "Astra",
    "size": "L",
    "milestone": "M3",
    "blockedBy": ["FL-03", "FL-30"]
  },
  {
    "id": "FL-32",
    "title": "Build minimal React setup, status, pipeline and target UI",
    "agent": "Sol",
    "size": "L",
    "milestone": "M3",
    "blockedBy": ["FL-03", "FL-05", "FL-30"]
  },
  {
    "id": "FL-33",
    "title": "Complete tray, WebView2, emergency handling and Windows notifications",
    "agent": "Sol",
    "size": "L",
    "milestone": "M3",
    "blockedBy": [
      "FL-21",
      "FL-23",
      "FL-24",
      "FL-25",
      "FL-26",
      "FL-27",
      "FL-30",
      "FL-31",
      "FL-32"
    ]
  },
  {
    "id": "FL-34",
    "title": "Prepare game manual test checklist and release evidence template",
    "agent": "Haiku",
    "size": "S",
    "milestone": "M3",
    "blockedBy": ["FL-02"]
  },
  {
    "id": "FL-35",
    "title": "Evaluate LANwatch on unprivileged Windows and document discovery verdict",
    "agent": "Astra",
    "size": "M",
    "milestone": "M4",
    "blockedBy": ["FL-01"]
  }
]
```