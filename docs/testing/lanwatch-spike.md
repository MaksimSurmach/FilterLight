# FL-35 — LANwatch Windows feasibility spike

**Recommendation for OWNER-8:** Decline LANwatch v0.21.1 for FilterLight.
Evaluate mdns-sd first for Home Assistant and MQTT. Keep manual target
configuration available. Decide any SSDP adoption separately after verifying
strict interface selection.

## Candidate and evidence

Tested [v0.21.1 at e640e0abd5ff29f24778dc693df534b42c9e11ff](https://github.com/rvido/LANwatch/commit/e640e0abd5ff29f24778dc693df534b42c9e11ff)
on Windows x64 using Rust 1.100.1, the x86_64-pc-windows-msvc target, and Visual
Studio 2022 Build Tools 14.44. The consumer build ran in a separate scratch Cargo
workspace. Network access was limited to retrieving public source, package
metadata, build dependencies and advisory data. Discovery evidence came from
in-memory synthetic fixtures.

| Criterion | Verdict | Evidence |
| --- | --- | --- |
| Pin upstream source | Pass | Cargo fetched the exact Git revision. The crates.io API returned 404 for LANwatch on 2026-12-20. [Crates API](https://crates.io/api/v1/crates/lanwatch) |
| Compile and link a Windows Rust consumer | Fail | Rust built the candidate rlib. MSVC could not link the consumer, returning `LNK1181` for `Packet.lib`. Both the mDNS/SSDP feature set and the build with every optional feature off failed. |
| Compile out passive capture and unrelated protocols | Fail | `pnet_datalink` and `pnet_packet` are mandatory dependencies. The library exports its capture and sniffer modules with no feature gate. The mDNS and SSDP features still leave the capture dependency in the Windows graph. The public sniffer constructors open datalink channels. [Manifest](https://github.com/rvido/LANwatch/blob/e640e0abd5ff29f24778dc693df534b42c9e11ff/Cargo.toml) · [Library](https://github.com/rvido/LANwatch/blob/e640e0abd5ff29f24778dc693df534b42c9e11ff/src/lib.rs) · [Sniffer source](https://github.com/rvido/LANwatch/blob/e640e0abd5ff29f24778dc693df534b42c9e11ff/src/sniffer.rs) |
| Windows operation without elevation or capture drivers | Fail on build prerequisites. Runtime unverified. | pnet documents a WinPcap or Npcap installation for its Windows backend and `Packet.lib` for linking. The spike did not install those prerequisites. LANwatch documents Unix-like support and uses Ubuntu in its upstream build and test workflow. [pnet Windows requirements](https://docs.rs/crate/pnet_datalink/0.35.0/source/README.md) · [LANwatch README](https://github.com/rvido/LANwatch/blob/e640e0abd5ff29f24778dc693df534b42c9e11ff/README.md) · [Upstream CI](https://github.com/rvido/LANwatch/blob/e640e0abd5ff29f24778dc693df534b42c9e11ff/.github/workflows/ci.yml) |
| HA, MQTT and SSDP evidence, interface isolation and cancellation | Unverified on LANwatch | The linker failure prevented a Windows runtime evaluation. The tests below demonstrate the FilterLight boundary with a synthetic provider only. |
| Rust dependency licenses | Pass for the resolved Cargo graph | LANwatch is dual MIT/Apache-2.0. FilterLight's `cargo deny` accepted Cargo package licenses in the isolated resolution. Native capture driver distribution terms were outside the audit. [Upstream license files](https://github.com/rvido/LANwatch/tree/e640e0abd5ff29f24778dc693df534b42c9e11ff) |
| Dependency source policy | Fail | `cargo deny` reported `source-not-allowed` for the pinned Git repository under FilterLight's [deny.toml](../../deny.toml). The resolution also included two versions of `syn`. |
| Published advisories and maintenance | Audit passed. Support evidence limited. | `cargo audit --deny warnings` scanned 46 lockfile entries with no findings. The changelog and successive Git tags show active development through November 2026. A 2026-12-20 GitHub snapshot showed 8 stars, 3 forks, no GitHub releases and no public issue history. API stability, production usage and security response history could not be established. [Changelog](https://github.com/rvido/LANwatch/blob/e640e0abd5ff29f24778dc693df534b42c9e11ff/CHANGELOG.md) · [Repository metadata](https://api.github.com/repos/rvido/LANwatch) · [Issue history](https://github.com/rvido/LANwatch/issues?q=is%3Aissue) |

### Reproduce the build evidence

Create a scratch Cargo package with edition 2024, license MIT and the following dependency.

```toml
[dependencies]
lanwatch = { git = "https://github.com/rvido/LANwatch.git", rev = "e640e0abd5ff29f24778dc693df534b42c9e11ff", default-features = false, features = ["mdns", "ssdp"] }
```

Use this consumer and compile it for x86_64-pc-windows-msvc. Its only reference
to LANwatch is a Rust type layout query.

```rust
fn main() {
    let _ = std::mem::size_of::<lanwatch::DhcpSniffer>();
}
```

```powershell
cargo build --target x86_64-pc-windows-msvc
cargo tree --locked -e features -i pnet_datalink --target x86_64-pc-windows-msvc
cargo audit --file Cargo.lock --deny warnings
cargo deny --config C:\path\to\FilterLight\deny.toml --locked check
```

Repeating with the `features` entry removed still produced `LNK1181` and retained
`pnet_datalink v0.35.0` in the dependency tree.

## Provider boundary and offline verification

[Discoverer](../../crates/fl-discovery/src/contracts.rs) receives a selected
interface set, monotonic deadline, scan ID, network generation, cancellation
signal and bounded observation sink. Provider results carry their interface and
scan provenance. The sink can drop late results and overflow without blocking.
HA identity attributes are optional and untrusted. Unmatched SSDP service types
are available as evidence for later classification.

The [replay crate](../../spikes/lanwatch/Cargo.toml) provides decoded fixtures for
HA and MQTT mDNS services and an unmatched SSDP service. Its only dependency is
the project contract crate.

| Scenario | Offline result | Remaining integration evidence |
| --- | --- | --- |
| Service normalization (D01) | HA address, port, UUID and version retained. MQTT and unmatched SSDP evidence distinguished. | Actual provider parsing and device responses. |
| Malformed input and capacity (D03, D04) | Invalid decoded address, port and oversized TXT fields dropped. Full sink retained its existing evidence. | Malformed wire records, compression loops and receive-side byte/queue limits. |
| Interface isolation (D09) | Identical addresses on two selected interfaces retained both interface IDs. An unselected interface was ignored. | Real Windows binding and receive-interface attribution. |
| Deadline, cancellation and staleness (D40, D42) | Injected clock stopped an expired scan. Cancellation and a changed network generation prevented late writes. | Windows socket teardown and recovery across route changes. |
| Firewall and manual setup (D37, D47) | Injected refusal returned typed permission denial and produced no observations. | Native firewall prompts, actual unprivileged mode and end-to-end availability of manual setup. |

Possible Problem mappings for a future integration are
`discovery.interface_unavailable` (Warning), `discovery.permission_denied`
(Warning) and `discovery.provider_failed` (Error). Manual target setup stays
available under the proposed discovery design. This spike exercises the provider
result only. Product code has no new Problem entries or discovery registrations.

## Fallback assessment for OWNER-8

| Candidate | Fit | Adoption check |
| --- | --- | --- |
| mdns-sd 0.23.1 | MIT/Apache-2.0. Maintained Windows-supported mDNS with browse, interface selection and shutdown APIs. On 2026-12-20 crates.io reported approximately 4.86 million recent downloads. | First candidate for HA and MQTT. Establish receive-interface attribution, safe coexistence on UDP 5353 and clean shutdown. [Project](https://github.com/keepsimple1/mdns-sd) · [Crate registry](https://crates.io/crates/mdns-sd) · [Daemon API](https://docs.rs/mdns-sd/latest/mdns_sd/struct.ServiceDaemon.html) |
| ssdp-client 2.1.0 | MIT/Apache-2.0. Async SSDP client, with approximately 153,000 recent downloads and a release dated 2025-04-25. | Its published `search` API accepts a target, timeout, response window and TTL. It lacks an explicit interface argument. Defer adoption unless the selected-interface requirement can be satisfied. [Crate metadata](https://docs.rs/crate/ssdp-client/2.1.0) · [Search API](https://docs.rs/ssdp-client/2.1.0/ssdp_client/fn.search.html) |
| netdev 0.48.1 | MIT. Enumerates network interfaces and brings platform-specific dependencies. On 2026-12-20 crates.io reported approximately 5.85 million recent downloads. | Keep interface facts with the Windows host. Consider netdev only if a later portable host needs an enumeration adapter. [Crate registry](https://crates.io/crates/netdev) · [Project](https://github.com/shellrow/netdev) |

Production versions and their transitive graphs require approval and audits in
the introducing task. No fallback package was added or tested here.

### Proposed ADR entry

| Date | Component | Alternatives | Proposed decision | Evidence and rationale |
| --- | --- | --- | --- | --- |
| 2026-12-20 | Discovery provider | LANwatch v0.21.1 or separate discovery adapters | Decline LANwatch. Evaluate mdns-sd for HA and MQTT under `Discoverer`. Defer SSDP selection and use host-provided interface facts. | The pinned LANwatch Git consumer failed to link without Packet.lib on MSVC. Its unconditional capture dependency conflicts with P5 and its Git source fails repository policy. |

## Local checks

```powershell
cargo build --manifest-path spikes/lanwatch/Cargo.toml --locked --target x86_64-pc-windows-msvc
cargo test --manifest-path spikes/lanwatch/Cargo.toml --locked
cargo clippy --manifest-path spikes/lanwatch/Cargo.toml --locked --all-targets -- -D warnings
cargo fmt --manifest-path spikes/lanwatch/Cargo.toml -- --check
cargo audit --file spikes/lanwatch/Cargo.lock --deny warnings
cargo deny --manifest-path spikes/lanwatch/Cargo.toml --config deny.toml --locked check
nmake check
git diff --check
```

The isolated MSVC build, replay tests, Clippy, formatting and lockfile checks
passed. The workspace Makefile checks and failure-propagation test passed.
Independent review and the OWNER-8 decision remain pending.
