# Contract generation and conformance

Run these commands from the repository root in a Windows developer shell.

```powershell
pwsh -NoProfile -File tools/contracts/generate.ps1
pwsh -NoProfile -File tools/contracts/generate.ps1 -Check
cargo test -p fl-contracts --locked
dotnet test FilterLight.slnx --filter Contracts
npm.cmd --prefix ui test -- --run contracts
npm.cmd --prefix ui test -- --run contract-reader
nmake check
```

The generator reads the canonical Draft 7 schemas in ascending file order.
It verifies the dialect, registered identifiers and references with Ajv,
resolves references in memory, and emits Rust, C# and TypeScript DTOs and
the client-reader metadata. The Rust and TypeScript emitters use the locked
toolchain formatters. Check mode compares output in memory and leaves
tracked files untouched. An absent, changed or invalid generated artifact
fails the local `contracts` target.

## Validation and wire representations

Generated DTOs model wire representations. Each language validates against
the full canonical schemas before decoding input. The model projection
leaves constraints such as conditionals, regular expressions, string limits
and cross-property dependencies to those validators. It omits forbidden
properties and keeps date-time values as strings. Embedded plugin schemas
remain raw JSON objects so their keywords survive the DTO round trip.

The Rust and managed adapters preserve the difference between an omitted
RPC result and a result whose value is JSON null. Unknown response fields
can be ignored by older typed readers. The separate output readers apply
the owner-approved compatibility inventory and normalize unfamiliar output
tokens to `Unknown`. Producer and input validation use their original
enum and tag restrictions.

Rust and managed tests validate every positive and negative fixture, decode
each positive fixture into the corresponding generated DTO, and validate
the serialized document again. TypeScript tests validate the same corpus.
The tests also cover RPC rejection paths, exact timestamp text and
forward-compatible output reads. The Makefile runs the pinned standalone
fixture runner alongside the application tests.

## Dependency evaluation

- **Quicktype Core 26.0.0** uses the upstream `JSONSchemaInput` and
  `quicktype` APIs to emit all three representations in the locked Node
  tool project. It shipped 2026-07-20, had about 882,000 npm downloads for the
  week ending 2026-12-19, and serves the upstream web application and editor
  extension. Its raw schema reader rejects Boolean `false` property schemas.
  A structural projection removes those forbidden optional fields and
  keeps validation on the canonical schemas. The Cargo and C# outputs
  use Serde and System.Text.Json respectively. [Release](https://github.com/glideapps/quicktype/releases/tag/v26.0.0), [project and integrations](https://github.com/glideapps/quicktype), [maintenance activity](https://github.com/glideapps/quicktype/pulls), [security reporting](https://github.com/glideapps/quicktype/security)
- **jsonschema 0.33.0** implements the Rust Draft 7 validator with format
  assertions and a memory-only registry. The selected MIT release shipped
  2025-08-24 and had more than 6.2 million downloads. Its maintained
  upstream line participates in Bowtie conformance testing. The lock
  selects `borrow-or-share` 0.2.1 using its MIT license choice. Version
  0.67.0 requires `borrow-or-share` 0.2.4 under MIT-0 through its newer
  URI dependency. [Release and downloads](https://crates.io/crates/jsonschema/0.33.0), [maintenance](https://github.com/Stranger6667/jsonschema/releases), [conformance](https://bowtie.report/), [security reporting](https://github.com/Stranger6667/jsonschema/security)
- **Corvus.Text.Json.Validator 5.8.15** provides the managed Draft 7
  evaluator with ECMA-262 expressions and local documents. Endjin publishes
  the runtime validator and its Bowtie results. The pin shipped 2026-12-15
  and the NuGet package had about 235,000 cumulative downloads. The resolved
  packages are Corvus.Text.Json.Validator, Corvus.Text.Json,
  Corvus.Regex.Ecma262 and NodaTime, all Apache-2.0. Corvus also carries
  Unicode-3.0 and MIT notices. [Release](https://github.com/corvus-dotnet/Corvus.JsonSchema/releases/tag/5.8.15), [package](https://www.nuget.org/packages/Corvus.Text.Json.Validator/5.8.15), [adoption and conformance](https://endjin.com/blog/introducing-corvus-text-json-v5-schema-validation), [issue handling](https://github.com/corvus-dotnet/Corvus.JsonSchema/issues/819), [security reporting](https://github.com/corvus-dotnet/Corvus.JsonSchema/security)
- **Ajv 8.20.0 and ajv-formats 3.0.1** use the same pins as the reviewed
  standalone fixture runner. The browser-side adapter registers schemas
  without asynchronous or network resolution. The locked toolchain also
  reuses Biome 2.6.11 for deterministic TypeScript formatting. [Fixture dependency evidence](../../schemas/README.md#local-fixture-verification), [Biome dependency evidence](../../ui/README.md#dependency-review)

Typify 0.11.0 pulled MPL-2.0 and MIT-0 dependencies. Typify 0.8.0 failed at the
conditional sound schema. NJsonSchema 11.6.2 accepted invalid conditional
and dependency fixtures and failed to parse the Boolean property constraints
in the RPC response. The Corvus C# generator handled that response but
emitted 51 files and about 1.07 MB for that root alone. The 16.0.0
`json-schema-to-typescript` graph contained Python-2.0 and PSF-2.0
dependencies, and `json-schema-to-ts` 3.1.1 failed strict TypeScript
compilation on recursive conditions.

The selected tools and validators were verified on Windows x64 under a
regular development shell. The tools run only during generation and checks.
The 46 npm tool lock entries use MIT, Apache-2.0, BSD-3-Clause, ISC or an
allowed dual license. Retain the package and upstream data notices where
redistributing tool or runtime binaries. Cargo license and advisory checks,
npm audits for tooling and UI and NuGet transitive audit passed.
