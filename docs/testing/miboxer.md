# MiBoxer LED strips

Use the route that matches your strip's controller and its configured Home Assistant or MQTT integration.

## Find Home Assistant and check lights

1. From **Status**, open setup and choose **Set up lights**. If an enabled Home Assistant target exists, the wizard opens it. To add another, use **Targets → Add target** and select **Home Assistant**.
2. Select **Scan network** or enter the server endpoint. The Windows scan looks for Home Assistant announcements on private IPv4 Wi-Fi and Ethernet networks. You may see a Windows firewall prompt. Manual setup remains available. Scans are limited to one every ten seconds.
3. Check any advertised address against your own server. **Use address** copies an unverified HTTP address into the form and clears any token you typed. HTTP sends data unencrypted. Prefer your known HTTPS address. Enter a Home Assistant access token and choose **Save target**.
4. Choose **Find lights** to read services, lights, switches and scenes from the saved server. Search by name or entity ID. MiBoxer, WLED, Hue and OpenRGB names appear first as a convenience. Renamed devices can still appear in the list. A name cannot establish a manufacturer, model or LAN control path.
5. **Edit LED** opens the effects editor for a compatible light or switch. **Short flash** selects a light with native flash support. **Use scene** selects a scene. None of these buttons sends a device command. Verify the selected entity before a physical test. For a saved rule, use **Pipelines → Add LED flash → Find lights** and apply your selection to the draft.

The list shows up to 100 entities. An unavailable light or group cannot be selected for LED effects. If restoration is unavailable, selecting an entity starts with restoration off. A light that starts off can only return to off. Use **Refresh lights** after changes. Compatibility reflects the server's reported state at the time of the check. **Healthy** alone only confirms that the server responded.

## Visual LED editor

Select a single `light.*` or `switch.*` entity in Home Assistant. The editor uses regular power, brightness and color commands, so it works without native flash. Confirm that the entity controls only the intended light. Bridges can expose a whole zone as one light, and switches can control other appliances.

For a MiBoxer strip, WLED segment, Hue lamp or OpenRGB device exposed through a bridge, choose an individual entity. The controls depend on what Home Assistant reports. For WLED, select the static **Solid** effect before testing. Stop animated effects first.

Open **Targets**, select a saved Home Assistant target and choose **LED flash** under **Test action**. To save an effect, open **Pipelines** and choose **Add LED flash** or **Edit LED flash**. Apply the effect to the draft, then save the pipeline. An untouched new pipeline replaces its example action. Existing pipelines retain their other actions.

| Preset | What it does | Required capability |
| --- | --- | --- |
| Flash | Hold the chosen brightness and optional color. Turn off between flashes. | Dimmable light |
| Breathe | Fade to the chosen brightness and optional color, then fade out. Each fade uses the selected duration. | Dimmable light with transition support |
| Steady | Hold the chosen brightness and optional color once. | Dimmable light |
| Pulse | Turn on, with an off interval between pulses. | On/off light or switch |
| Toggle | Reverse the initial power state once. | On/off light or switch |

Choose a duration of 250–3,000 ms per step. Flash, Breathe and Pulse support 1–5 repetitions. Two 500 ms flashes take 1,500 ms. Two breaths with 500 ms fades take 2,000 ms. Network delays can lengthen the sequence.

For a dimmable light, choose 1–100% brightness. Color lights also accept an RGB color. A pipeline can override its base color for up to 32 exact event names. Capitalization matters. Unmatched events and direct previews use the base color.

**Preview** runs the sequence on screen. Reduced motion keeps the sample steady. **Preview on light** requires Live mode and confirmation. Use **Refresh preview trace** to check the outcome. A successful response means Home Assistant accepted the command.

**Restore previous state** defaults to on for compatible entities. FilterLight reads the entity once before the first command. It rejects unavailable entities, exposed groups, active animations and unsupported settings. If restoration is enabled and an on-state cannot be captured, the sequence is skipped. When the light starts off, Home Assistant may hide its last color. Only the off state can be restored in that case. With restoration disabled, Steady and Toggle leave the new setting in place. Flash, Breathe and Pulse finish off.

A manual change during the sequence can be overwritten by the final command. Avoid other automations on the same light while testing. A timeout, power loss or disconnection can prevent restoration. Check the physical light and reset it manually if necessary.

The sequence occupies the Home Assistant target for up to 30 seconds plus network time. Other actions on that target can expire while waiting. Higher-priority work can interrupt the sequence. A shutdown may also interrupt restoration. Use one target per physical strip or configure a shared resource key across aliases. Leave the optional pipeline action `durationMs` unset so FilterLight computes the required budget. Shorter explicit budgets fail validation.

The following action produces two orange flashes and restores the reported state.

```json
{"target":"ha","action":"led_flash","params":{"entityId":"light.desk_strip","rgb":[255,120,0],"brightness":70,"flashMs":500,"repeatCount":2,"restore":true}}
```

## Wi-Fi with Smart Life or Tuya

1. In Smart Life create a Tap-to-Run scene for **only the strip**. Choose a brief effect supported by the controller and specify the desired final state. Check every action in the scene. FilterLight runs the whole scene and cannot restore the previous state.
2. Link the same account to [Home Assistant Tuya](https://www.home-assistant.io/integrations/tuya/#scenes). After the integration updates, copy the imported scene's entity ID. If it is missing, verify the home and account before continuing.
3. Open **Targets** in FilterLight, select your configured Home Assistant target and choose **MiBoxer · Smart Life scene**. Enter the actual scene ID. The placeholder is an example.
4. Expand **Pipeline action JSON** to copy the action into the intended pipeline. To check a physical effect when someone can observe it, use Live mode, **Test Action**, then **Confirm Test Action** once. Check the strip, other lights and final state before enabling repeated triggers.

```json
{"target":"ha","action":"miboxer_scene","params":{"entityId":"scene.desk_strip_flash"}}
```

Replace example target IDs throughout with your configured IDs. This sends one [scene.turn_on](https://www.home-assistant.io/integrations/scene/#list-of-actions) request. A successful response only establishes Home Assistant's acceptance. A misspelled ID, disabled scene or offline device can still produce no effect. Verify the scene in Home Assistant before retrying. The [Tuya scene integration](https://github.com/home-assistant/core/blob/dev/homeassistant/components/tuya/scene.py) may use cloud services even when FilterLight talks to a local server.

## Local Wi-Fi control

For a compatible Smart Life controller, use [Tuya Local](https://github.com/make-all/tuya-local) in Home Assistant. Check the [device list](https://github.com/make-all/tuya-local/blob/main/DEVICES.md) against the controller or gateway label. It includes the MiBoxer WL-Box2 zone gateway. Other models can expose different features. Keep the local key in the integration. FilterLight only needs access to Home Assistant.

Select one color-capable light in the LED editor. Verify the intended strip responds alone, especially when using a multi-zone bridge. To check LAN operation, repeat the test with internet access disconnected and the local network available. An imported Smart Life scene can still depend on the cloud.

The [direct Tuya LAN experiment](tuya-spike.md) tests power pulses separately from the desktop app. Its simulated device cannot establish compatibility with a particular controller.

## Automated checks

Run these commands from the repository root on Windows. Both use simulated devices.

```powershell
dotnet test host/FilterLight.Tests --filter FullyQualifiedName~MiBoxerThroughNativeDashboard
cargo test --locked --manifest-path spikes/tuya/Cargo.toml --target x86_64-pc-windows-msvc
```

The first command exercises the authenticated dashboard WebSocket, native host, Rust core and Home Assistant plugin against a loopback server. It checks one scene call, one short flash after a capability check, and zero service calls for a light without flash support. The second runs the separate Tuya tests, including a simulated LAN connection and a device identity mismatch.

## Other controllers

Choose **one** route per strip. There is no automatic fallback or power cycling.

| Action | Requirements | Behavior |
|---|---|---|
| Home Assistant → MiBoxer · Short flash | One available light advertising FLASH. The [standard Tuya light driver](https://github.com/home-assistant/core/blob/dev/homeassistant/components/tuya/light.py) does not advertise it. | Reads the selected light and requires matching ID, on/off state, FLASH bit and no exposed member list before requesting a short flash. A bridge zone may still control multiple lights. |
| MQTT → MiBoxer · Blink | A [Zigbee2MQTT device with blink](https://www.zigbee2mqtt.io/devices/FUT039Z.html) on the default base topic. Check that its friendly name identifies an individual device. | Sends `{"effect":"blink"}` once to `zigbee2mqtt/<device>/set`, QoS 0, retain off. No device acknowledgement. [Group aliases](https://www.zigbee2mqtt.io/guide/usage/mqtt_topics_and_messages.html) can look like device names. |

```json
{"target":"ha","action":"miboxer_flash","params":{"entityId":"light.desk_strip"}}
```

```json
{"target":"mqtt","action":"miboxer_blink","params":{"device":"desk_strip"}}
```

## Controller compatibility

For a MiLight or LimitlessLED bridge, select the bridge's Home Assistant light if that light advertises FLASH. A 2.4 GHz RF controller needs its own radio bridge, which uses different MQTT commands from Zigbee2MQTT. For a Zigbee controller, check the exact model's supported effects. [Home Assistant LimitlessLED](https://www.home-assistant.io/integrations/limitlessled/) · [ESP8266 MiLight Hub](https://github.com/sidoh/esp8266_milight_hub) · [Zigbee2MQTT supported devices](https://www.zigbee2mqtt.io/supported-devices/)

Automated checks use synthetic entities and loopback transports. Record hardware acceptance separately with the model, integration, observed effect, latency, affected lights and final state. Keep keys, tokens and real connection settings private. [Integration acceptance checklist](game-manual-checklist.md#c19--home-assistant-and-mqtt)
