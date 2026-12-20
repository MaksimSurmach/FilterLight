# Pipeline replay and dependency evidence

`cargo test -p fl-engine --test pipeline_replay --locked` runs generated-DTO
compilation cases, deterministic timelines and seeded property replay.
The property oracle partitions virtual event times into fixed, half-open
windows. Tests cover leading and trailing behavior, continuation snapshots,
trigger order, case-specific notices, and bounded state. Runtime input,
target binding and execution remain injected. Tests use synthetic manifests,
data, and clocks.

## Proptest

[Proptest 1.12.0](https://crates.io/crates/proptest/1.12.0) is pinned as a Rust
development dependency. It provides reproducible generation and shrinking
through the public 1.x strategies and runner. Rust 1.88 is the published
minimum for this release. The roadmap specifies property-based temporal
tests. The deterministic unit scenarios and existing testkit clock still
cover named cases and virtual time.

As of 2026-12-20, crates.io reported approximately 296 million total and
105 million recent downloads. Versions 1.10, 1.11, and 1.12 shipped in
February, March, and October 2026. Zed lists the same release in its
workspace. Upstream describes a mature implementation under passive
maintenance, with issue triage and fixes documented in its changelog.
[Changelog](https://github.com/proptest-rs/proptest/blob/main/proptest/CHANGELOG.md) ·
[Issue example](https://github.com/proptest-rs/proptest/pull/657) ·
[Zed workspace](https://github.com/zed-industries/zed/blob/main/Cargo.toml)

The crate is MIT or Apache-2.0. This test dependency uses only its `std`
feature. The eight additions to the workspace lockfile are proptest,
chacha20, core_detect, cpufeatures, rand, rand_core, rand_xorshift and unarray.
The normal product dependency graph stays free of Proptest. Retain the
applicable upstream notices if redistributing the test tooling. The tests
run on Windows x64 MSVC with the standard toolchain and require no elevated
privileges. The locked graph passed `cargo deny --locked check` and
`cargo audit --deny warnings`. Upstream publishes fixes in its changelog and
provides a [security page](https://github.com/proptest-rs/proptest/security).
