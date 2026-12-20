# FilterLight v1 wire contracts

The Draft 7 documents in this directory are the contract source for the Rust, C# and TypeScript generators. Each file has an absolute $id rooted at `https://filterlight.local/schemas/`. Resolve those IDs from the checkout. Never fetch schemas from the network. The filename identifies the fixture family, the root title names the contract and the property names are the exact JSON keys. Use UTF-8, lower camel case for fields and case-sensitive string identifiers. Preserve enum spelling, including snake case stage IDs and PascalCase outcome tokens. The schemas define presence and nullability. An omitted setting takes its documented default during loading. Validation must leave the input unchanged.

## Ownership and versioning

| Directory | Producer and consumer | Compatibility |
|---|---|---|
| config | A user or the editor proposes settings. The core validates them and owns schemaVersion, revision, commitId and committed snapshots. The host persists bytes and resolves opaque secret references. | Version 1 accepts only declared settings. Reject future schema versions before loading or writing. |
| plugins | Plugins describe their actions and capabilities to the core. | Targets select webhook, home-assistant or mqtt. Direct Tuya is deferred. |
| domain | The host reports source observations and process identity. The core owns normalized events, session state, health, Problems, execution results, traces and projections. | Strict host input prevents assigning core fields. Clients ignore extra output fields within one API major. |
| rpc | The host and authenticated UI submit requests. The core returns responses and publishes notifications. | JSON-RPC 2.0 framing is independent of the FFI ABI, config schema and application API versions. |

A process lifetime is the pair `pid` and `processStartTime`. Keep date-time strings at their original precision. The core assigns `seq` on dequeue and `receivedAt` from its monotonic clock. A detector cannot provide either. Monotonic readings and trace offsets are milliseconds within a single core instance. Preserve `Unknown` when game facts are unavailable. A missing classification cannot be treated as false. Separate the delivery of a command from a user's confirmation of its physical effect.

Within API major 1, new response fields, capabilities, methods and dotted diagnostic codes are additive. Older clients ignore unknown fields and capabilities and render unknown Problem codes with their supplied severity. Configuration v1 stores `live` and `logOnly` while the runtime projects the five execution modes as `Live`, `LogOnly`, `DryRun`, `TestEvent` and `Paused`.

### Reading newer outputs

The owner selected `Unknown` fallback on 2026-12-20. The published schemas remain strict for producers, host input, configuration, plugin registration, method authorization and protocol constants. Clients reading API results and notifications use the [output reader inventory](fixtures/output-readers.json). Each root lists JSON Pointers to string enum schemas. Follow references to other listed schemas. An empty list can still inherit fields through references. Apply the manifest entry only when reading plugin listings.

Map an unfamiliar nonempty enum string at those locations to the client-only value `Unknown`. Preserve recognized values, arbitrary codes and the rest of the response. For a new tag in a listed union, retain just its discriminator set to `Unknown` and discard the unfamiliar payload. An unknown delta section requires snapshot resynchronization. Never execute an unknown action or remedy, grant access, or infer successful delivery from this fallback. Preserve the ordinary validation failures for missing fields, wrong types, empty tokens and malformed payloads of recognized variants. Read-only fallback values cannot be written back as configuration.

[Reader cases](fixtures/output-cases.json) identify a strict fixture, one replacement at a JSON Pointer and the expected reader value at that location. A case with `reject` must fail even in a reader. FL-03 exercises these separately from the canonical producer corpus.

Every stage has a persistent `stageId`. Coalescing defaults to pipeline and game within a session. Use `groupBy: "name"` for independent names. The compiler checks uniqueness, resource relationships, reference resolution, condition depth and plugin action semantics after structural validation. Safe endpoint paths and arbitrary payloads still require review for private values. Keep credential-bearing URLs and header values in the host store.

## RPC method inventory

[UiMethod](rpc/ui-method.schema.json) is the exact list eligible for an authenticated WebSocket client. [Reliability §9.2 item 7](../docs/architecture/reliability.md#92-принято-пакетом) adopts the §8 correction to core §14, expanding the allowlist to reliability §5.4. The host may also call these over FFI. Reject unknown names by default. Namespaces never grant access. Check authorization and advertised capabilities before dispatch. A valid envelope alone grants no authority.

| Area | Methods |
|---|---|
| Version and subscriptions | `core.hello`, `status.snapshot`, `status.subscribe`, `status.unsubscribe` |
| Problems and health | `problems.list`, `problems.ack`, `health.check`, `health.checkAll` |
| Configuration and execution | `config.get`, `config.validate`, `config.patch`, `app.pause`, `app.resume`, `app.setMode` |
| Sources and filters | `sources.recheck`, `sources.restart`, `filters.inspect`, `filters.generate`, `filters.regenerate` |
| Sound assets | `sounds.import`, `sounds.preview`, `sounds.restore`, `sounds.upload.begin`, `sounds.upload.chunk`, `sounds.upload.finish`, `sounds.upload.cancel` |
| Actions and traces | `plugins.list`, `plugins.validate`, `plugins.testAction`, `pipeline.dryRun`, `pipeline.testEvent`, `runs.get`, `tests.feedback` |
| Credentials and troubleshooting | `secrets.set`, `secrets.delete`, `diagnostics.export` |

FFI-only methods include `core.init` (rpcVersion), `config.load`, `events.push`, `log.lines`, `game.started`, `game.exited`, `env.report`, `sources.status` and `system.resume`. Additional game lifecycle, host callback and storage methods are reserved to FFI, including `storage.write`. No client can read a stored secret. Split uploads into chunks of at most 32 KiB before encoding. Enforce the 64 KiB message limit in bytes at the transport boundary.

Requests carry a nonempty string or integer id. Notifications omit id. Use named parameter objects for FilterLight methods. The generic envelope also recognizes positional arrays. Validate method parameters separately. A response echoes the id and contains exactly one of result and error. Use a null id only for errors when the request cannot be identified. Long commands return [OperationReceipt](rpc/operation.schema.json) and correlate completion by operationId. Refresh the snapshot on `lagged`, a revision gap or reconnect. For `core.hello`, read [HelloResult](rpc/hello.schema.json), check the major and ignore unfamiliar capabilities.

Send request failures with a numeric JSON-RPC error code, safe message and a stable `error.data.code` where available. Examples include `rpc.invalid_params`, `rpc.forbidden`, `rpc.busy` and `config.revision_conflict`. Do not register these as persistent Problems. Reserve `config.invalid` and `config.unsupported_version` for configuration Problems at Error severity. Clients preserve unknown diagnostic codes for the presentation fallback.

## Local fixture verification

Run `nmake contracts` from the root with Node 26 and npm, or use the commands below. The full `nmake check` target includes these checks. Each family has positive and negative JSON under `tests/contracts/fixtures/<directory>/<schema stem>/{valid,invalid}/`. The test runner checks local references, compiles in strict mode and rejects missing and orphan fixture sets.

```powershell
npm.cmd --prefix tests/contracts/fixtures ci --ignore-scripts
npm.cmd --prefix tests/contracts/fixtures test
npm.cmd --prefix tests/contracts/fixtures audit
```

The test-only lock pins [Ajv 8.20.0](https://github.com/ajv-validator/ajv) for Draft 7 and [ajv-formats 3.0.1](https://github.com/ajv-validator/ajv-formats) for date-time validation. Both expose the Ajv 8 plugin API, work in a standard Windows shell and run without a service. npm recorded approximately 578 million and 235 million weekly downloads respectively on 2026-12-20. The releases date from April 2026 and March 2024. See [Ajv issue handling](https://github.com/ajv-validator/ajv/issues/2721), [formats issue handling](https://github.com/ajv-validator/ajv-formats/issues/111) and [security reporting](https://github.com/ajv-validator/ajv/security). The six locked packages use MIT or BSD-3-Clause. Retain their notices if redistributing the tools. They are excluded from application builds. The local npm audit reported no known vulnerabilities.
