# MiBoxer LED strips

Use the route that matches your strip's controller and its configured Home Assistant or MQTT integration.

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
