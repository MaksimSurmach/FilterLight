# AGENTS.md — черновик Астры (Codex gpt-6.3-astra), 2026-12-20, без правок

## A. Recommended file layout

Use **`AGENTS.md` as the single source of truth for engineering rules**, with `CLAUDE.md` importing it and adding reviewer-specific instructions.

```text
FilterLight/
├── AGENTS.md                  # Shared engineering rules
├── CLAUDE.md                  # Import + Claude review instructions
├── docs/
│   ├── spec/                  # Product requirements and behaviour
│   └── architecture/          # Design, contracts, decisions, ADRs
├── core/AGENTS.md             # Later, Rust-specific rules
├── host-windows/AGENTS.md     # Later, Windows-specific rules
└── ui/AGENTS.md               # Later, React-specific rules
```

Suggested `CLAUDE.md`:

```markdown
@AGENTS.md

## Claude Code — reviewer role

- Review changes against AGENTS.md and the referenced specifications.
- Check architectural boundaries, dependency choices and error coverage.
- Report findings by severity, with file and line references.
- Distinguish blocking defects from optional improvements.
- Do not modify implementation unless explicitly asked.
```

[Codex supports hierarchical AGENTS.md files](https://learn.chatgpt.com/docs/agent-configuration/agents-md). [Claude Code supports direct AGENTS.md loading and explicit imports](https://code.claude.com/docs/en/memory). I recommend explicit imports for predictable behaviour across versions and Windows environments. When nested instructions become necessary, add matching `CLAUDE.md` imports there too.

Keep **how we engineer** in agent instructions, **what the product does** in `docs/spec/`, and **how the system is structured and why** in `docs/architecture/`. Avoid duplicating detailed architectural decisions in agent files.

## B. Complete `AGENTS.md` draft

```markdown
# FilterLight — Engineering Instructions

These rules apply to all coding agents and all components of this repository.
Codex implements changes. Claude Code reviews them. The owner approves architectural decisions.

## 1. Project and authority

FilterLight detects Path of Exile 1 and 2 events through OS-level observation of
user-configured filter sounds and routes them through configurable pipelines to
smart-home integrations and other actions. The architecture uses a portable Rust
core library, a native C# Windows host and a React/TypeScript web UI.

Read the relevant documents before making changes:

- [README](README.md) — project overview and current status.
- [Specification](docs/spec/SPEC.md) — requirements, principles and scope.
- [Core architecture](docs/architecture/core.md) — boundaries, execution model and API.
- [Reliability](docs/architecture/reliability.md) — errors, health, recovery and tests.

Owner-approved decisions take precedence over earlier drafts and proposals.
In particular, consult reliability.md §9 for decisions affecting core.md and SPEC.md.
Never silently deviate from the specification or architecture.
If documents conflict or a change is needed, identify the affected sections,
propose a documentation change and obtain approval before implementing it.
Open questions, proposed solutions and TODOs are not approved requirements.

## 2. Current stage — SPECIFICATION ONLY

- Work on specifications, architecture, research and reviews only.
- Do not create implementation code, scaffolding, manifests, tests or build pipelines
  until the owner explicitly approves implementation.
- Do not restore the historical prototype into the working tree.
- The engineering rules below apply once implementation is authorized.

## 3. Safety boundaries — mandatory

- P1: Never access game memory, inject code, hook the game or intercept game traffic.
- Never inspect, modify, extract or unpack game binaries, assets or archives.
- Never capture the screen for event detection.
- Use only documented OS APIs and explicitly approved user-level data sources.
- Read the user's original filter without modifying it. Generate a separate copy.
- Observe sound files owned by FilterLight. Preserve playback when FilterLight exits.
- Never require administrator privileges, elevation or custom kernel drivers.
- Never commit secrets, credentials, private logs or real connection configurations.
- Store secrets in the OS credential store. Persist only references in configuration.

## 4. Dependency policy — glue, don't reinvent

Apply this rule to Rust, C#, TypeScript, integrations, testing and tooling.

- Check the standard library and existing dependencies first.
- Prefer a mature, maintained library over a custom implementation.
- Before adding a dependency, verify and document in the change description:
  - Functional fit, API stability, maintenance activity and release history.
  - Adoption, downloads, production usage and issue responsiveness.
  - License, transitive dependencies and distribution obligations.
  - Windows compatibility, supported platforms and unprivileged operation.
  - Known vulnerabilities, security response and dependency footprint.
- Default license allowlist: MIT, Apache-2.0, BSD-2-Clause and BSD-3-Clause.
- MPL-2.0 and other licenses require explicit owner review before adoption.
- Audit direct and transitive dependencies using cargo-deny and cargo-audit,
  NuGet Audit with transitive checks, and npm audit, as applicable.
- Resolve security findings or record an owner-approved exception.
- Commit applicable lockfiles. Review dependency updates independently.
- Isolate third-party APIs behind project-owned traits, interfaces or adapters
  at module boundaries. Keep vendor-specific types out of domain contracts.

Custom implementations are justified only when:
- No suitable maintained library satisfies the requirements.
- The operation is trivial and a dependency would add disproportionate complexity.
- A documented security constraint prevents using available libraries.
- Profiling demonstrates a material hot-path bottleneck.

Record each exception in docs/architecture/ADR.md as a single decision entry:
`Date | Component | Alternatives | Decision | Evidence and rationale`

## 5. Design and architecture

Prioritize correctness, maintainability and architectural consistency over speed.

- Apply SOLID and GRASP. Use OOP where ownership and polymorphism benefit from it.
- Give each module one cohesive responsibility and a small explicit public API.
- Keep business decisions with the component that owns the relevant information.
- Prefer composition and dependency injection. Avoid deep inheritance hierarchies.
- Implement only approved requirements (YAGNI). Choose the simplest correct design.
- Keep each business rule in one authoritative implementation (DRY).
- Follow established project patterns unless a documented reason warrants change.
- The Rust domain core must contain no OS-specific or UI-specific types or logic.
- The host supplies platform facts and performs OS operations. The core decides.
- Plugins depend on core-owned contracts. Core business logic never imports plugins.
- Register concrete implementations at the composition boundary.
- A plugin or optional feature must be removable by deleting its module and
  registration without rewriting unrelated business logic.
- The core loop exclusively owns mutable application state. No mutable globals.
- Perform blocking I/O outside the core loop. Return results through messages.
- Use bounded queues, explicit timeouts and documented cancellation semantics.
- Inject clocks and external services. Keep business logic deterministic.
- Never allow Rust panics or managed exceptions to cross FFI boundaries.

## 6. Errors, diagnostics and user-facing text

- Define typed errors per module. Map reportable failures to the shared Problem model.
- Use stable, lowercase dotted codes, e.g. `source.cloudfiles.root_missing`.
- Never reuse an existing code for a different meaning.
- Assign Warning, Error or Critical according to actual impact (reliability.md §2).
- Expected business outcomes belong in traces, not the Problem registry.
- Every failure path must have an explicit handling and reporting policy.
- Never silently swallow errors or expose raw exceptions as user-facing messages.
- The core emits codes, safe parameters, impact and available remedies.
- The presentation layer renders English default messages from a message catalog.
- Explain what failed, what is affected and what the user can do next.
- Use named parameters and translation keys. Never concatenate translated sentences.
- Provide an English fallback for missing translations and unknown error codes.
- Never expose secrets, authorization headers, token-bearing URLs or private chat
  in messages, logs, traces, diagnostics or test snapshots.
- Every user-visible error requires a test asserting its code, severity and exact
  rendered English message with representative parameters.
- Test notification routing, deduplication and recovery where applicable.

## 7. Testing and definition of done

- Test observable business behaviour, including negative and boundary cases.
- Replay deterministic core scenarios with virtual time. Never use real sleeps
  to synchronize business-logic tests.
- Cover coalescing, ordering, arbitration, cancellation and queue overflow.
- Inject failures such as timeouts, unavailable targets, invalid configuration,
  missing secrets, storage failures and interrupted shutdown.
- Verify that failures remain isolated and unaffected pipelines continue operating.
- Test integrations against controlled fakes or emulators.
- Never trigger real external actions during automated tests.
- Use shared JSON Schema definitions in schemas/ for Rust, C# and TypeScript.
- Run contract tests across FFI and WebSocket transports, including invalid input,
  error responses and backward compatibility within a major version.
- Follow the test catalogue and release gates in reliability.md §7.
- Every bug fix requires a regression test.

A change is done when acceptance criteria and relevant error paths are covered,
builds, tests, formatting, static analysis and dependency checks pass,
affected documentation is current and the diff contains no unrelated changes.
Report commands run, results, remaining risks and any unverified checks.
Never claim that an unexecuted test or hardware scenario passed.

## 8. Language and style

- Use English for code, identifiers, comments, logs, error codes, default UI text,
  test names, commit messages and engineering decision records.
- Russian and other UI languages are translations of the English source.
- Existing Russian specification and architecture documents remain in Russian,
  the owner's working language. Preserve their terminology and decision markers.
- Rust: rustfmt, cargo clippy --all-targets -- -D warnings, no unwrap() or expect()
  in non-test code. Justify and document every unsafe block.
- C#: enable nullable reference types and .NET analyzers. Address analyzer warnings.
- TypeScript: enable strict mode. Avoid any and unchecked type assertions.
- Comments explain intent, constraints and non-obvious decisions.
- Never disable checks globally to make a build pass.

## 9. Git and collaboration

- Work on focused branches such as feat/*, fix/*, docs/* or refactor/*.
- Keep commits small, coherent and independently reviewable.
- Conventional Commits are encouraged but optional.
- Never push or merge into master without explicit owner approval.
- Never force-push shared branches or overwrite another contributor's work.
- Read applicable nested AGENTS.md files before changing a component.
- Keep implementation and review independent. Report unresolved disagreements
  to the owner with evidence and references to the relevant specification.
```

**Three deliberate policy choices in this draft:**

- **MPL-2.0** requires individual review because of its file-level copyleft obligations. The default allowlist is conservative.
- **ADR.md** is a proposed lightweight decision log. It does not currently exist.
- **Administrator privileges** are prohibited unconditionally, following your instruction. This warrants reconciliation with `SPEC.md` §6.2–6.4, which currently proposes a one-time elevated operation to enable CldFlt. The same applies to clarifying permitted read-only access to `Client.txt` and user configuration files under P1.

No repository files were modified.