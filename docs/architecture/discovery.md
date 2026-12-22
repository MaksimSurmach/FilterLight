# FilterLight device discovery

## Current desktop behavior

The Windows wizard starts an explicit `discovery.scan` with `service: "all"`.
The host searches Home Assistant, WLED and Philips Hue concurrently. Individual
calls remain available for older clients. Search is limited to four private
physical Ethernet or Wi-Fi interfaces and twelve directly routed private IPv4
suggestions per service. Scans are spaced ten seconds apart. No port sweeps,
automatic connections, credential transfers or device writes occur during a scan.

Windows DNS-SD can fail before browsing starts (observed error 1222). The
alternative sends a service-specific multicast PTR question from an ephemeral
port on the eligible interface. Windows parses DNS records. Only correlated
PTR, SRV and IPv4 answers on the permitted network can provide a suggestion.
Split replies may require manual setup. Names, UUIDs and HTTPS hints are
untrusted metadata. An advertised URL never authorizes a credential transfer.
Use the known HTTPS hostname for certificates that do not cover numeric IPs.
Scan states distinguish no eligible link, provider failure, no responses and
results. A server may also be entered manually with its port or proxy path.

## Browser sign-in

After explicit address confirmation, `ha.login` opens Home Assistant in the
system browser. A short-lived loopback listener uses a random port, a matching
client origin, unpredictable state and PKCE S256. Only the host exchanges the
authorization code. It rejects redirects during token exchange, keeps normal
certificate validation and stores the refresh grant with Windows user protection.
The callback removes the query from browser history and asks the browser to
close the tab. When the browser blocks closing, the page shows a keyboard
shortcut. Only the dashboard reports the final token exchange result.
HTTP is unencrypted. Prefer HTTPS. A manual long-lived token is still supported.
Only a versioned reference returns to the initiating dashboard. The core checks
that the reference matches both the HA plugin and the exact confirmed URL.
The dedicated credential queue refreshes on demand, separate from process and
storage callbacks. On shutdown, pending refreshes are cancelled while accepted
storage operations drain. A revoked grant requires a new login. A transient failure
keeps the normal retry path. Revoke unused authorizations in Home Assistant.

## Inventory

The WinDNS adapter limits outstanding callback registrations to sixteen. Opaque
tokens are never reused. Late callbacks release native data without delivering
it to a later scan. If Windows cannot confirm cancellation, the adapter keeps
only the pinned cancellation word and retires its slot until process exit.
This protects callback memory at the cost of reduced scan capacity. Network
address changes cancel pending work. Mixed network profiles are excluded.

`plugins.discover` receives only a saved target ID and configuration revision.
The core resolves the enabled Home Assistant target, leases its credential through
the existing plugin and runs the service and state reads off the actor. The worker
deadline is five seconds. At most four lookups can run, one per target.
The result goes only to the requesting session. It contains at most 100 bounded
light, switch, scene, script, automation and input boolean summaries. The optional service picker is bounded to 256 names and 12 KiB. A short-lived authenticated WebSocket reads entity, device and area registries for labels. If unavailable, the REST entity list remains usable. Automation triggers retain conditions and helpers use input_boolean.turn_on. MiBoxer, Hue, WLED and OpenRGB name matches affect ordering only. Light
compatibility uses the execution checks for groups, availability, color, brightness, transition support, restore
and native flash. Scenes and scripts run as a whole, without a per-device restore guarantee. A script uses the existing call_service action with script.turn_on and no inputs. Direct WLED checks use the same bounded worker and return only the segment count, snapshot readiness and Chase readiness. Results remain
temporary. A changed revision invalidates the selection. Preview requests from
the editor include the configuration revision and require explicit confirmation.

The [setup guide](../testing/miboxer.md) describes the user flow. Direct Tuya is a
separate [experiment](../testing/tuya-spike.md). The desktop wizard finds MiBoxer
through Home Assistant. Tests exercise injected announcements, simulated server
responses and the authenticated dashboard. The Windows fallback was checked against a live HA announcement. A local Windows session also completed browser login and a timed switch action.
Home Assistant accepted the request. This does not verify physical behavior on other devices.

## Broader discovery design

The remaining sections describe the broader provider design and acceptance criteria
for continuous discovery, identity matching and other protocols. The
[offline provider experiment](../../spikes/lanwatch/) exercises synthetic observations.

## Provider boundary

The Windows host supplies interface, route, multicast and network-profile
facts and reports changes. The core decides where and when to search,
expires and merges observations, matches integrations, and owns confirmed
target bindings. Plugin adapters supply vendor-specific identification,
safe validation and capability evidence. The UI displays candidates and
collects user choices.

Only the core loop mutates state. Workers own sockets and perform I/O.
Keep observations in a separate bounded queue so discovery traffic cannot
displace game events. Limit processing per turn, coalesce duplicate
observations, and count overflow. Reserve control-queue capacity for
operation completions. A `Discoverer` receives the selected interfaces,
scan ID, network generation, monotonic deadline, cancellation signal and
bounded observation sink. Results carry their scan and interface
provenance. Ignore results from cancelled scans or superseded networks.

LANwatch was rejected. Its Windows build retains mandatory packet-capture
dependencies with optional features disabled and failed to link without
`Packet.lib`. Capture drivers and elevation are outside the product
boundary. For portable multicast discovery, evaluate `mdns-sd` first behind
`Discoverer`. Verify selected-interface isolation, receive attribution,
UDP 5353 coexistence and cancellation on Windows before adoption. Consider
`ssdp-client` separately only with reliable interface binding. Prefer host
interface facts and evaluate `netdev` only if a portable host needs it.
All candidates require dependency review and audits. Windows Home Assistant discovery uses WinDNS. [Decision record](ADR.md)

## Network and privacy boundaries

- Limit discovery to directly attached subnets on selected interfaces.
  Check the actual route. Default to active private Ethernet and Wi-Fi.
  Keep public, enterprise domain, VPN, tunnel and virtual interfaces out of
  automatic selection. Require explicit selection for an eligible exception.
  Always exclude loopback and down interfaces from discovery.
- Join and attribute multicast on each selected interface. Store the
  interface and scope ID with IPv6 endpoints. Identical address ranges on
  different interfaces remain distinct.
- Use passive service announcements and normal protocol queries only.
  Exclude port or address sweeps, raw sockets, traffic capture, elevation and
  firewall changes. Validate operation as a standard user on Windows. Explain
  a possible firewall prompt before the first scan and keep manual setup
  available if discovery is unavailable. A scan with zero results gives no
  proof of a firewall or multicast failure.
- Treat every advertised endpoint, mDNS TXT field and SSDP location as
  untrusted. Recheck the resolved endpoint before connecting and reject
  redirects outside the allowed destination scope. Bound packet and
  attribute sizes and parser work. Disable external XML entities if an
  adapter supports XML.
- Verify trust before sending credentials or commands. Persist only approved
  target bindings, deliberate ignores and versioned secret references.
  Keep transient observations in memory and discard raw packets after
  normalization. Exclude credentials, private advertisements and full
  network identifiers from local diagnostic history.
- Keep the dashboard loopback-only and separate from discovery. Explicitly
  configured cloud connections follow their own endpoint and trust policy.
  A cloud-only plugin must not start LAN discovery.

A user-started scan returns results incrementally. Background discovery
requires opt-in. A network change or resume cancels existing scans, invalidates
stale interface evidence and triggers bounded checks of known targets. Allow
only one active scan and bound parallel verification, temporary records,
pending observations and scan frequency. Observe protocol TTLs and use
monotonic time for expiry and deadlines. Numeric limits need validation on
the actual provider.

## Identity and matching

An observation is a normalized fact with source, interface and network
generation, endpoint, TTL, timestamp and bounded attributes. A device
record has a stable local ID, identity and endpoint evidence, and known
vendor, model and protocol facts. Keep advertised, inferred and verified
facts distinct, with their provenance and age. An announced identity can
help match a record and still require an independent trust check.

| Evidence | Use |
| --- | --- |
| Home Assistant UUID, UPnP UDN, or a protocol-specific Tuya device ID | Identity candidate scoped to its protocol. |
| mDNS instance | Service identity scoped to service type and network. |
| MAC and vendor prefix | Supporting clues about a network interface. |
| IP address, hostname and advertised URL | Current endpoint candidates. |

Merge repeat observations of a strong identity within the relevant scope.
Keep separate services on the same host separate. Matching address, vendor
or model is insufficient to merge devices. Conflicting claimed identities
require verification. Preserve gateway and child identities independently.
Approved bindings take precedence over future announcements. Expired
evidence can remove a transient candidate while leaving configured targets
intact.

Match against declarative plugin rules using AND for fields in one matcher
and OR across alternatives. Prefer more specific evidence. Show each
matching integration once and let the user choose among alternatives.
Connection class and discoverability are separate. Early mDNS evaluation
should cover advertised Home Assistant and MQTT service types. Later
providers can classify additional ordinary service announcements under the
same network limits.

The owner-approved identification rule is to recognize devices even if no
integration can control them. Use a separate declarative identification
catalog with compatible reference data. Confine identification-only results
to display and keep their counts local.

| Candidate status | Meaning |
| --- | --- |
| `Supported` | A registered integration can be configured. |
| `SupportedVia` | A configured intermediary, such as Home Assistant, supplies a supported route. |
| `Unsupported` | The device is identified and no integration can control it. |
| `Unknown` | There is an announcement without sufficient evidence to classify it. Hide by default and offer an explicit filter. |

For example, recognition of a TP-Link or Yandex device can yield
`Unsupported`. Unsupported and unknown entries receive no commands or
credentials. Discovery itself never triggers an automation.

## Setup and endpoint changes

Show the candidate endpoint, proposed integration and evidence. Ask the user
to approve the binding and establish trust before collecting credentials.
Validate without control commands. Create a unique target and set it up
through the plugin. Offer a separate test action with explicit confirmation.
Persist a user's ignore decision by stable identity and allow it to be undone.

Treat a changed address as an unverified candidate. Stop new commands to an
old endpoint when its identity is in doubt. Verify the new endpoint's
identity, switch the confirmed binding atomically to a new generation and
retire the previous connection. Block commands during an identity conflict.
Recheck trust on any new connection, including a reconnect to the same IP.

Plain HTTP, unencrypted MQTT, a MAC, IP address or advertised UUID cannot
authenticate a recipient alone. A trusted TLS server identity can be
combined with a service ID when available. Require renewed approval or
block control when identity cannot be verified. For a future direct Tuya
integration, match the declared device ID and validate the device key with
the selected protocol. Discovery does not supply the per-device key.
Treat each supported protocol and device profile as separate evidence.

## Capabilities

A manifest describes the maximum action surface and the schema, version and
execution semantics of each action. A future target-specific capability
snapshot could narrow this by entity, parameters, generation and evidence.
Use a stable target and entity identity in a pipeline, plus an action ID and
version. Connection address and capability revision remain runtime facts.

- Home Assistant's authorized service and entity data can inform
  capabilities. A general light service is insufficient evidence of flash
  support for a particular entity.
- A discovered MQTT broker can offer publishing. It cannot provide an
  inventory of downstream devices without an explicit, authorized adapter.
  Webhook has no generic remote capability introspection.
- A future direct Tuya implementation requires known, verified data-point
  mappings. Reading a value alone gives no proof of its meaning, supported
  range or writability. Restore effects only when the plugin can read and
  restore the original state through a single resource executor.

Use saved capability evidence for DryRun. Refresh after setup, reconnect,
an applicable device update or manual refresh. Distinguish stale evidence
from unsupported actions. Revalidate only dependent actions after a
capability change, and check generation and capability again before execution.
Preserve existing pipeline settings and block only affected actions if a
required capability disappears. Resolve the problem when support returns.

## Failure behavior and acceptance

Apply the established [reliability policy](reliability.md). Discovery
contention and failure must be isolated from configured automation. A scan
with no results or an expired transient candidate is a normal outcome.
Unavailable interfaces or confirmed permission failures can raise Warning.
Failure of all discovery providers can raise Error while manual setup stays
available. A confirmed identity conflict blocks the affected target. Report
loss of a required capability with impacted pipelines. Discovery failure
alone must never produce a Critical modal when configured automation
continues to work.

Any future discovery commands require explicit authorization. Route network
facts through host-only FFI and use the existing subscription and correlated
completion mechanisms. Keep snapshot size and diagnostic fields bounded.

| Evidence ID | Acceptance subject |
| --- | --- |
| D01–D04 | Normalize desired service attributes and reject malformed, oversized or cyclic input within bounds. |
| D05–D15 | Deduplicate replayed announcements, track moves or conflicts, separate services and interfaces, expire evidence without removing configured targets, and match integrations deterministically. Keep cloud-only integrations silent on LAN. |
| D16–D27 | Enforce user trust and authorization, validate Home Assistant and MQTT capabilities, retain manual setup, and require separate evidence and one connection for each future direct Tuya profile. |
| D28–D36 | Revalidate only affected actions, distinguish stale capability snapshots, reject untrusted endpoints and identities, and switch generations only after verification. |
| D37–D42 | Exercise restricted interfaces, firewall and no-response scenarios, network changes, sustained traffic and cancellation. Verify bounded memory, isolated game handling and socket cleanup. |
| D43–D47 | Confirm local targets survive internet loss, discovery errors remain isolated, diagnostics redact secrets, MQTT reconnect discards stale work, and standard users retain manual setup on Windows 10 and 11. |

Use synthetic replay and controlled peers first. Before shipping any
provider, verify actual Windows interface selection, firewall refusal,
cancellation and route changes under a standard user account. Measure
resource use and game-event latency under discovery load. Preserve the
manual setup path in every failure case.
