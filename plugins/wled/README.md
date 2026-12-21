# WLED on the local network

Use **Settings → Targets → WLED**. Choose **Find WLED** on a private Windows network or enter the controller's private IPv4 address. Confirm it against the WLED app. The address must be reachable over HTTP on port 80. Use a trusted network and reserve the address in your router. A discovery result does not authenticate a device.

The adapter uses the [WLED JSON API](https://kno.wled.ge/interfaces/json-api/) over the existing HTTP client. It disables proxies, redirects and automatic retries. Setup, health checks and each new effect read `GET /json/si`. Only effects use `POST /json/state`. Setup and health checks verify the WLED brand and power state. Immediately before a write sequence the plugin checks RGB capability and one enabled, unfrozen segment with ID 0. Stop realtime streaming, playlists, active presets and nightlights first. Firmware that omits required state fields fails this check.

In **Settings → Devices**, choose **Search again** to inspect saved WLED targets. FilterLight displays the reported segment count and checks whether it can capture a safe snapshot. Chase also requires speed and background information. This read-only check never selects a segment, changes a preset or sends an effect. The editor opened from the result offers only supported effects. The plugin checks again before every run.

- **Flash** alternates a solid color with off. **Breathe** fades using WLED's one-request transition, rounded down to 100 ms units. **Steady** holds a color.
- **Pulse** switches power on and off. **Toggle** reverses the initial power state.
- The hold is 250–3000 ms. Flash, Breathe and Pulse support 1–5 repetitions. A breathing cycle has two holds.
- **Restore previous state** defaults to on. The worker snapshots power, brightness, primary color and the effect ID once. It attempts cleanup even after a failed write or cancellation. The firmware may restart the previous animation at a different point. With restore off, Steady and Toggle keep the change. Flash, Pulse and Breathe end off.

Use one target per controller. If an alias also addresses it through Home Assistant, set the same `arbiter.resourceKey` on both targets. A pipeline can drive multiple devices, but independent network calls have no frame synchronization guarantee. Each direct write suppresses WLED UDP notification forwarding. Network loss or a controller reset can prevent restoration. Check the strip before retrying an unconfirmed action.

[Loopback tests](src/tests.rs) use a synthetic controller. They do not prove physical light output.

## Chase and saved presets

**Chase** uses [WLED effect 28](https://kno.wled.ge/features/effects/). The controller must report the effect count, at least three LEDs in the segment, current speed and a secondary color. FilterLight sets a black background and speed from 1 to 255. Cleanup also restores the captured speed and background. The strip preview illustrates movement. Native timing depends on the controller. Physical acceptance is pending.

In any LED editor, **My presets** stores up to 32 named effect recipes under the local configuration's UI settings, without entity IDs or credentials. Choosing a preset copies its values into an action. Updating or deleting it leaves existing pipelines unchanged. A shared profile carries the applied effect values, including Chase speed, without copying the user's preset library. Saving changes the configuration revision. Refresh a stale pipeline draft before saving it.
