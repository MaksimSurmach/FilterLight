# Tuya LED strip LAN experiment

**Hardware verdict pending.** This is an isolated post-MVP experiment for
[OWNER-4](https://linear.app/maxsurm/issue/MAX-1330) and
[FL-28](https://linear.app/maxsurm/issue/MAX-1341). The owner requested
the LED strip prototype after MVP implementation. It does not enable
[FL-29](https://linear.app/maxsurm/issue/MAX-1342) in the desktop app.
No live device, credentials, account, broadcast discovery or cloud action
was used in the automated checks.

## Operator procedure

Use a spare Wi-Fi strip on a trusted private network. Confirm the device ID,
private IPv4 address, protocol and local key through your own authorized
device setup. Keep them out of source, chat and issue reports. Close other
local controllers first. Do not use this experiment for a gateway, a
shared lamp or a light needed for safety. Have manual control available.

From the repository root in PowerShell 7.1 or later on Windows x64, run
the read-only check first.

```powershell
cargo build --locked --manifest-path spikes/tuya/Cargo.toml
pwsh -NoProfile -File spikes/tuya/strip.ps1
```

The launcher prompts locally. The ID and key are masked. Each invocation
uses an anonymous pipe and retains no settings. The input is still present
in process memory. Do not use shell tracing, transcripts or credential
files. A future registered target must use the host secret store.

If inspection passes, independently check the strip's product mapping,
including that DP 20 controls power. Only then authorize one physical
change in a safe setting.

```powershell
pwsh -NoProfile -File spikes/tuya/strip.ps1 -Flash
```

Type `FLASH` when prompted. The command rechecks identity and state. An
off strip turns on briefly. An on strip goes dark briefly. The hold lasts
300 ms **after** confirming the inverted state. Network and device latency
can extend the pulse. Only the power flag is written. Mode, colour,
brightness and temperature are compared on readback where available.
This is a power pulse, with no arbitrary colour or scene programming.
There is no physical guarantee of a visible flash.

Avoid other controllers during the test. The worker skips a restore write
if it observes an unrelated state change, but another change can race the
write. Loss of connectivity, interruption, a late device change or process
termination can leave the power inverted. Check the strip and restore it
manually if the result is uncertain. Do not repeatedly retry a timeout.
Record only protocol, DP numbers and types, elapsed time, success or
failure and whether manual restoration was necessary.

## Supported candidate profile

- One direct RFC 1918 IPv4 address on TCP 6668 with explicit protocol
  3.3, 3.4 or 3.5. Addresses ending in 0 or 255 are excluded. No discovery,
  DNS, Internet fallback, key retrieval, version guessing or reconnect.
- Each query must return matching `devId` or `gwId` and no child ID.
  Devices that omit identity or answer only via unsolicited pushes are
  deliberately unsupported. An address or a queued command cannot confirm
  delivery.
- Candidate Type B profile requires boolean 20, static mode 21
  (`white` or `colour`) and a 12-digit HSV colour string at 24.
  Brightness 22 is required in white mode. Optional temperature 23 and
  brightness must be in range when present. Unknown or invalid mappings
  are read-only. Scene and music effects are excluded.
- The [experimental ActionPlugin](../../spikes/tuya/src/plugin.rs) binds
  one worker to one preconfigured target generation. Action `flash` takes
  an empty object. Concurrent use is rejected. A read or send has a
  two-second bound. Cancellation may interrupt enqueue, then restoration
  runs separately. A queued write cannot be recalled. A dropped or failed
  query invalidates the connection to prevent stale replies authorizing
  a write. Recreate the worker after a failed recovery.
- The CLI and plugin use the same Rust effect implementation. No UI
  registration, product settings, background service or cross-action
  effect-chain restoration is included. Production integration requires
  hardware evidence, identity-based arbitration and host-managed secrets.

## SDK evaluation and dependency decision

| Candidate | Finding | Decision |
| --- | --- | --- |
| [Tuya Device Sharing SDK](https://github.com/tuya/tuya-device-sharing-sdk/blob/main/tuya_sharing/device.py) | The device repository posts commands through the customer API. | Do not put that cloud route on the LAN command path. |
| [TinyTuya](https://github.com/jasonacox/tinytuya) | Direct Python LAN support. The [bulb mappings](https://github.com/jasonacox/tinytuya/blob/master/tinytuya/BulbDevice.py) distinguish multiple DP layouts. | Good reference and comparison client. No Python runtime or second client connection introduced. |
| [rustuya 0.4.7](https://crates.io/crates/rustuya/0.4.7) | Native Tokio LAN driver with typed commands, separate reply subscription and configurable reconnect. No device type abstraction. | Pin in an isolated workspace. Keep library types in the LAN adapter and use the same pinned core as a development-only loopback peer. |

Registry review on 2026-12-20 found 3,889 total and 2,044 recent facade
downloads. Versions 0.4.3 through 0.4.7 shipped in October and November.
The [upstream repository](https://github.com/3735943886/rustuya) had seven
stars and no open issues at inspection. Recent closed activity is visible,
but broad production adoption and a security response SLA are unproven.
The 0.4 API broke compatibility with 0.3. Reassess before any upgrade.
The lock contains 70 packages including the two project crates. The
MIT-licensed driver brings async networking, interface enumeration,
serialization and protocol dependencies. Existing Tokio, serde_json and
zeroize are reused. The app workspace and its distribution are unchanged.
Preserve applicable licenses and notices before redistribution. The
repository cargo-deny policy passed with duplicate windows-link versions
and unused license allowances as warnings. RustSec audit passed.

## Reproduce the controlled checks

```powershell
Push-Location spikes/tuya
cargo fmt --all -- --check
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
cargo deny --locked check
cargo audit --deny warnings
Pop-Location
nmake check
```

Windows 11 x64 MSVC, standard user. All 19 tests passed. A synthetic
protocol 3.3 peer on loopback exercised the real driver and verified
only DP 20 changed, then returned to its original value. A different
identity received no write. A late reply after an abandoned query could
not permit another read or write. The peer shares the library's frame
implementation, so interoperability with an independent device is unproven.
Virtual-time tests cover both starting states, unsupported fields, busy
workers, generation mismatch, timeout, cancellation, ambiguous send,
manual change and failed restoration. Protocols 3.4 and 3.5, real hardware
and console interruption during a live pulse remain unverified.
