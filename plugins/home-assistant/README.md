# Home Assistant REST action plugin

`registration` constructs the manifest and worker for the composition registry. Composition provides the connect timeout, clock, and worker `SecretPort`. Supply a manually confirmed base URL and one `token` secret reference. An optional reverse-proxy prefix is preserved. The configuration rejects URL credentials, queries and fragments. The token goes into a sensitive bearer header when building a request and stays out of diagnostic formatting.

The common `validate` port checks configuration locally. After the user confirms the URL and credential reference, the setup flow can call `validate_connection` for the authenticated `GET /api/` check. Runtime setup uses the same check with the setup lease before retaining a target generation. Action dispatch and health checks obtain fresh leases through `SecretPort`. A successful status check requires the Home Assistant status document. [Home Assistant REST API](https://contributors.home-assistant.io/core/internals/rest-api/)

| Action | Request | Parameters |
| --- | --- | --- |
| `fire_event` | `POST /api/events/<event>` | `event` and optional JSON object `data` |
| `call_service` | `POST /api/services/<domain>/<service>` | `domain`, `service`, optional `entityId` and JSON object `data` |
| `led_flash` | Read one light or switch and run a timed effect with optional restoration | [LED parameters](../../schemas/plugins/home-assistant/led-flash.json) and [editor guide](../../docs/testing/miboxer.md#visual-led-editor) |
| `miboxer_scene` | `POST /api/services/scene/turn_on` | One `scene.*` entity in `entityId`. Runs the entire scene. |
| `miboxer_flash` | `GET /api/states/<entityId>` then `POST /api/services/light/turn_on` | One available `light.*` entity advertising native flash. Requests a short flash. |

See the [MiBoxer guide](../../docs/testing/miboxer.md) for controller compatibility and examples.

`entityId` becomes `entity_id` in the service data. Supply the entity through one field only. A 2xx response indicates `Accepted`, so the physical result remains unverified. A response timeout or lost connection after dispatch leaves delivery `Unknown`. The plugin drops action response bodies and disables replay, redirects and automatic proxies. HTTPS uses standard platform verification. Explicit HTTP endpoints send the bearer token in cleartext. Keep transport wire logging disabled.

The worker's read-only health probe uses `GET /api/`. A 401 or 403 blocks subsequent requests for the target generation. Reconfiguring the target with a new generation permits a fresh authentication check. A 429 defers further requests until the returned `Retry-After`, using the injected wall clock to interpret HTTP dates and the monotonic clock to hold the interval. Missing or invalid values use a 60-second default. The shared health controller can apply its usual 5xx backoff to the typed transport fault. [Retry-After semantics](https://www.rfc-editor.org/rfc/rfc9110.html#name-retry-after)

**Settings → Devices → Search again** lists available scenes and scripts alongside lights. Choose **Create alert** to bind a single scene or script to a drop. Review all affected devices and actions in Home Assistant before enabling it. Both run as a whole and FilterLight cannot restore their changes. A scene uses the existing scene action. A script uses [script.turn_on](https://www.home-assistant.io/integrations/script/) with no input variables. The service response confirms acceptance only. Check the script trace in Home Assistant for completion. Scripts that need inputs require manual service configuration.

Capability discovery reads bounded `/api/services` and `/api/states` responses, returns observed light bindings, and expires the snapshot after 60 seconds. A native `flash` constraint requires both `light.turn_on` and the entity's `FLASH` feature flag. It offers Home Assistant's `short` and `long` variants. The setup inventory checks `turn_on` and `turn_off` in the matching domain and projects power, brightness, color, transition and restoration support for the editor. A rejected service POST is classified as a missing capability only when a read-only inventory confirms the service is absent. [Light entity feature flags](https://contributors.home-assistant.io/core/entities/light/) · [Home Assistant REST implementation](https://github.com/home-assistant/core/blob/dev/homeassistant/components/api/__init__.py)

Each action request is bounded to 64 KiB. Status response bodies are bounded to 1 KiB, discovery documents to 1 MiB each, and response headers to 32 entries. Plugin schemas reside in `schemas/plugins/home-assistant` and are embedded as opaque Draft 7 object documents in the common manifest.

## Timed effects

The `led_flash` action accepts `flash` (default), `breathe`, `steady`, `pulse` and `toggle`. See the [editor guide](../../docs/testing/miboxer.md#visual-led-editor) for timings and final states. Composition resolves an optional `rgbByEvent` map against the exact drop name before dispatch. Direct tests use the base `rgb`. The plugin only sends the selected color.

The worker confirms the entity ID, checks current capabilities and captures any requested restoration from one state read. It restores native brightness, white, color temperature, HS, XY, RGB, RGBW or RGBWW values when reported. On/off lights and switches only need power state. Toggle uses an explicit power command based on the initial state. Breathe requires [Home Assistant's transition flag](https://github.com/home-assistant/core/blob/dev/homeassistant/components/light/const.py) and passes the fade duration in seconds to both [light services](https://www.home-assistant.io/integrations/light/). A [switch](https://www.home-assistant.io/integrations/switch/) only receives power commands. The [WLED Solid effect](https://kno.wled.ge/features/effects/) represents a static primary color. Device names influence list ordering only.

The worker reserves half of the remaining I/O budget, capped at one second, for a final command. Cancellation stops scheduling steps, waits for the bounded in-flight write and attempts any required cleanup before acknowledging. A completed fade-out needs no additional off command. A cancelled fade uses zero transition time for cleanup. If a write was ambiguous, successful cleanup leaves delivery unknown. Authentication, rate limits, lost connectivity or shutdown can prevent cleanup.

## Dependency review

- Reqwest 0.13.5 uses the same pinned `native-tls-no-alpn` feature graph as the webhook plugin. It is an asynchronous, maintained MIT-or-Apache-2.0 HTTP client with a stable 0.13 API, a published release history, and a private vulnerability reporting channel. The registry reported roughly 1.07 billion total downloads and 80 million for 0.13.5 at review time. On Windows the locked graph uses Schannel and ordinary system trust APIs without elevation. [Registry metadata](https://crates.io/api/v1/crates/reqwest) · [Reqwest releases](https://github.com/seanmonstar/reqwest/releases) · [Security reporting](https://github.com/seanmonstar/reqwest/security)
- `httpdate` 1.0.4 supports standardized HTTP dates using Rust's `SystemTime` on Windows and other Rust targets. It was released December 14, 2026 after 1.0.3 in August 2023. It has a stable 1.x API, no runtime dependencies, and MIT or Apache-2.0 licensing. The registry reported roughly 850 million cumulative downloads and 2.6 million for the selected release during review. Upstream tracks feedback in GitHub Issues. [Registry metadata](https://crates.io/api/v1/crates/httpdate) · [Source and issue tracker](https://github.com/pyfisch/httpdate)

Preserve applicable package and platform notices when distributing the binary. The controlled fakes and loopback tests use synthetic setup data. Live Home Assistant and the Windows TLS handshake require separate acceptance testing.
