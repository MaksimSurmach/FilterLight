# Home Assistant connections and existing automations

## Connect a server

1. Open **Devices**, then **Connect devices** if the inventory is already visible. Choose **Scan network**. This only reads announcements on eligible private networks.
2. Select your server and check the address. Use **Enter address manually** when discovery is unavailable or your HTTPS certificate requires a hostname. Enter a host and port (usually 8123) or paste a complete URL including the reverse proxy path. HTTP traffic is unencrypted.
3. Choose **Sign in with Home Assistant**. Complete login and any MFA in your browser, then return to FilterLight. If the browser tab is closed without a callback, the login expires after two minutes. A long-lived token is available under Advanced.
4. Check the inventory. FilterLight reads REST services and states and optionally uses the Home Assistant WebSocket registries to label devices by room, manufacturer and model. This is a snapshot. Refresh after changing the setup. A missing registry permission does not prevent basic discovery.
5. Keep Log only enabled while editing. A confirmed live test can affect physical devices. Verify the entity, effect and restoration settings before testing. A successful service call means Home Assistant accepted the command. Confirm the result on the device or in the HA trace.

## Run existing logic

- Select a scene or script for an existing HA action. For an automation trigger the default includes `skip_condition: false`, so Home Assistant evaluates its conditions. Review helper changes because they can trigger other automations.
- For script inputs, add **Call service** to a pipeline. Use domain `script`, service `turn_on`, entity `script.loot_flash` and the following example data. Adapt the variable names to the existing HA script.

```json
{"variables":{"effect":"gold","repeat":2}}
```

- For an existing Node-RED flow or other JavaScript consumer subscribed to Home Assistant events, choose **Fire event**. Set the event name to the name used by the listener, for example `filterlight_drop`. Example event data follows.

```json
{"item":"Divine Orb","game":"poe2"}
```

The example values are static. A listener must already be configured on the HA side. FilterLight never accepts executable JavaScript in the data field. If the integration exposes a custom service, choose it from the server list or enter the domain and service directly. Some actions affect more than one device and may not support restoration. Do not put credentials in service data or event payloads.

## Connection recovery

A new login for the same target preserves its ID and pipeline references. A changed endpoint requires fresh credentials. A temporary token exchange failure can recover without a new login. To invalidate a grant on the server, revoke the corresponding refresh token from your Home Assistant security profile. The Windows credential store is separate from the configuration file.
