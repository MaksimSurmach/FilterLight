# MiBoxer LED strips

Use the route that matches your strip's controller and its configured Home Assistant or MQTT integration.

## Visual LED editor

Use the editor when Home Assistant exposes a single color-capable `light.*` entity. It works through ordinary color and power commands even if the light lacks native flash. Check that the selected entity controls just your strip. Some bridges expose a zone as a single light.

Open **Targets**, select a saved Home Assistant target and choose **LED flash** under **Test action**. To save an effect, open **Pipelines** and choose **Add LED flash** or **Edit LED flash**. Apply the effect to the draft, then save the pipeline. An untouched new pipeline replaces its example action. Existing pipelines retain their other actions.

| Control | Behavior |
| --- | --- |
| Color and brightness | Choose a preset or a custom RGB color and 1–100% brightness. The strip on screen approximates the result. |
| Flash duration | Each flash holds for 250–3,000 ms. Between flashes the light turns off for the same interval. |
| Repeat count | 1–5 flashes. Two 500 ms flashes take 1,500 ms plus network delays. |
| Restore previous state | When enabled, reapply the initial reported color mode and brightness, or turn the light back off if it started off. When disabled, finish off. |
| Preview | Show the sequence on screen without sending anything. Reduced motion keeps the sample steady. |
| Preview on light | In Live mode, confirm one real sequence on the selected entity. Use **Refresh preview trace** to check the outcome. |

FilterLight reads the state once before sending a command. It rejects unavailable lights, exposed groups, active effects and unsupported colors. If restoration is enabled and an on-state cannot be captured, the flash is skipped. When the light starts off, Home Assistant may hide its last color. Only the off state can be restored in that case.

Network delays can lengthen the sequence. A manual change during the sequence can be overwritten by the final command. Avoid other automations on the same light while testing. A timeout, power loss or disconnection can prevent restoration. Check the physical light and reset it manually if necessary. A successful response means Home Assistant accepted the command.

The sequence occupies the Home Assistant target for up to 27 seconds plus network time. Other actions on that target can expire while waiting. Higher-priority work can interrupt the sequence. A shutdown may also interrupt restoration. Use one target per physical strip or configure a shared resource key across aliases. Leave the optional pipeline action `durationMs` unset so FilterLight computes the required budget. Shorter explicit budgets fail validation.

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
