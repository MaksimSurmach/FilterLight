# Loopback UI transport

`LoopbackServer` binds to IPv4 loopback. It tries ports 55505 through 55515,
then asks the OS for a free port. `UiServer::start` returns the actual endpoint.
If binding fails, the startup caller supplies the impact used for
`ui.bind_failed` (Error) or `ui.setup_unavailable` (Critical).

`nmake build` builds the Vite distribution before building the Windows host.
The host project copies the distribution and its third-party notices to
`ui/` beside the executable and in published output. Native composition loads
that directory with `StaticAssets::from_vite_directory` on a worker before
starting the server. Static paths resolve against preloaded assets.

## Launch and WebSocket

- Each host launch calls `UiServer::issue_launch` and passes the redacted
  `LaunchUrl` directly to navigation. The URL uses
  `http://127.0.0.1:<port>/#launch=<code>`. The code expires after 60 seconds
  and can be exchanged once. Open in Browser requires a fresh launch code.
- The page clears its fragment and sends `POST /api/session` with
  `{"launchCode":"<code>"}`. Success is `200` with
  `{"sessionToken":"<token>"}`. Invalid or consumed codes receive `401`.
  Responses use `Cache-Control: no-store`. Keep the token in page memory.
- Open `ws://<host>:<port>/ws` and send
  `{"type":"authenticate","sessionToken":"<token>"}` as the first text
  message. Start JSON-RPC after `{"type":"authenticated"}`. Invalid or
  missing authentication closes the socket with code 1008.
- The allowed Host values are exactly `127.0.0.1:<port>` and
  `localhost:<port>`. Exchange and upgrade require a matching HTTP Origin.
  Static requests without Origin are allowed. A session is scoped to the
  origin at exchange. One socket per token can be active. A reconnect uses
  a fresh controller session and subscribes again. Inactive tokens expire
  after 30 minutes and can be evicted to make room for a new session.
- The transport accepts messages up to 64 KiB and at most 50 requests per
  sliding second per socket. Rate-limited sockets close with 1013 and may
  reconnect using the existing token. Each authenticated socket uses the UI
  caller on the shared controller. Notification capacity is one handoff.
  The actor retains its existing Q3 budget and drains only after reserving
  space in the handoff. WebSocket disconnect and server stop close the
  actor session and its subscription.

## Native host calls

The C ABI uses the existing JSON-RPC submission and callback. After host
bootstrap, send `ui.start` with an absolute `assetsDir` for the installed
`ui/` directory and an `impact` of `automationContinues` or
`setupUnavailable`. Its result contains the actual `origin` and numeric
`port`. A bundle load or bind failure returns the selected UI Problem code
and severity in `error.data`. This leaves the native caller able to retry
after fixing the bundle or wait for a port to become available.

Send `ui.launch` with empty named parameters when opening a fresh window or
browser. Its result has a `launchUrl` for direct navigation. This response
contains a short-lived secret. Handle it in memory without logging the
callback or the URI. These two methods and native platform replies are
restricted to the private FFI bootstrap transport.

Socket requests enter the actor's bounded control queue and use the shared
RPC controller with their authenticated identity. Native source, storage,
platform and startup calls keep their existing bootstrap route. Native
`config.patch` keeps its storage receipt and native reads retain the
chunked transfer fallback. Browser config edits receive controller operation
receipts and an `operation.completed` notification on the submitting
connection. Status deltas carry changed sections of the same view that
`status.subscribe` returns. Core shutdown closes the listener and sessions.

## Dependencies

Axum 0.8.9 supplies HTTP/1 routing, JSON extractors and WebSocket upgrades using
Tokio and the workspace's existing Tower stack. This keeps the transport behind
`UiServer` and `UiActor` and uses maintained frame parsing and backpressure
controls. Using Hyper directly would require separate routing, extraction and
upgrades. Axum 0.8.9 was released 2026-04-14 and its repository received updates
in December 2026. Crates.io showed approximately 693 million downloads and
over 12,000 dependent crates on 2026-12-20. Tonic integrates Axum as a server
dependency. The implementation uses normal Windows x64 loopback sockets under
a standard user account. [Axum release](https://github.com/tokio-rs/axum/releases/tag/axum-v0.8.9),
[Axum issues](https://github.com/tokio-rs/axum/issues),
[Axum security](https://github.com/tokio-rs/axum/security),
[WebSocket API](https://docs.rs/axum/0.8.9/axum/extract/ws/struct.WebSocketUpgrade.html),
[Crates.io](https://crates.io/crates/axum)

Axum enables tokio-tungstenite and tungstenite 0.29.0, both released
2026-03-17. The loopback tests reuse that same version for the client and the
workspace's Reqwest client for HTTP. The lock includes Axum's supported
WebSocket version and its dependencies. Both WebSocket packages exceeded
400 million downloads on 2026-12-20. [Tokio-tungstenite](https://crates.io/crates/tokio-tungstenite),
[Tungstenite releases](https://github.com/snapview/tungstenite-rs/releases),
[Tungstenite issues](https://github.com/snapview/tungstenite-rs/issues),
[Tungstenite security](https://github.com/snapview/tungstenite-rs/security)

Credentials use the already approved getrandom 0.4.4 API and Windows OS
entropy. Subtle 2.6.1 supplies the fixed-length equality comparison and has
no runtime dependencies. The release was published 2024-06-24 and the crate
has exceeded one billion downloads. The transport also reuses base64 and
zeroize for encoding and owned credential buffers. [Getrandom platforms](https://docs.rs/getrandom/0.4.4/getrandom/),
[Subtle](https://crates.io/crates/subtle/2.6.1),
[Subtle issues and releases](https://github.com/dalek-cryptography/subtle)

Axum and tokio-tungstenite are MIT. Tungstenite and getrandom offer MIT or
Apache-2.0. Subtle is BSD-3-Clause. Include the applicable copyright and
license notices when distributing these components. The checked lock has
24 new package entries, including the test-only process signal dependency
from Tokio. Checks on Windows with `cargo deny check licenses bans sources`
and `cargo audit` passed. Cargo-deny reported duplicated versions in
Axum's WebSocket dependencies and workspace dependencies. Entries stayed
within the repository allowlist. No audit exception was used.

## Local verification

```powershell
cargo test -p fl-web --locked
cargo clippy -p fl-web --all-targets --locked -- -D warnings
npm.cmd --prefix ui run build
$env:FILTERLIGHT_TEST_CHROME = 'C:\Program Files\Google\Chrome\Application\chrome.exe'
cargo test -p fl-web --test websocket_contract --locked browser_replays_consumed_launch_fragment -- --ignored
```

The optional Chromium check uses two temporary browser profiles and a fake
actor on loopback. It proves an authenticated browser round trip and rejection
when a fresh browser opens the consumed launch URL.
