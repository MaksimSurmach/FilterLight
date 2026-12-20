# FilterLight

Turn a Path of Exile 1 or 2 loot alert into a smart-home action. Flash a light when a Divine Orb drops, publish a message to MQTT, or send a webhook to your own service.

**[Download the Windows x64 preview](https://github.com/MaksimSurmach/FilterLight/releases/download/v0.1.0-preview.1/FilterLight-0.1.0-preview.1-win-x64.exe)** · [Release notes and checksums](https://github.com/MaksimSurmach/FilterLight/releases/tag/v0.1.0-preview.1) · [Build from source](docs/development.md)

The unsigned preview runs as a standard Windows user. The EXE includes the .NET runtime, Rust core and dashboard. The dashboard opens in WebView2 or falls back to your default browser. Live game detection and physical device behavior still need verification on your setup.

## How it works

FilterLight reads a local item filter and creates a separate copy. You give a rule an event name, such as `currency`. When Windows reports that the game opened the sound file for that rule, FilterLight checks the game session and runs the matching pipelines.

A **pipeline** connects an event to one or more actions. A **target** holds the connection settings for the service that receives an action.

| Target | What you can do |
| --- | --- |
| [Home Assistant](plugins/home-assistant/README.md) | Fire an event, call a service, activate a Smart Life scene or flash a compatible light. |
| [MQTT](plugins/mqtt/README.md) | Publish text or JSON to a topic, or blink a compatible Zigbee2MQTT light. |
| [Webhook](plugins/webhook/README.md) | Send an HTTP POST to a configured endpoint. |

For a **MiBoxer Wi-Fi strip** paired with Smart Life, use the [LED editor](docs/testing/miboxer.md#visual-led-editor) if Home Assistant exposes an individual color light. A dedicated Smart Life scene is another option. Both routes can use the Tuya cloud. Direct Tuya LAN control is experimental and excluded from the desktop app.

## Design a light alert

The LED editor is available in this branch's build. The linked 0.1.0 preview predates it.

1. Add a Home Assistant target, open **Pipelines** and select **Add LED flash**.
2. Select your connection and enter a single light entity, such as `light.desk_strip`. Choose a color, brightness, duration and repeat count. **Restore previous state** starts enabled.
3. Use **Preview** to check the timing on screen. **Preview on light** requires Live mode and an explicit confirmation. It can change the physical light.
4. Choose **Apply to pipeline**, review the trigger and actions, then **Save pipeline**. To try the effect without editing a pipeline, choose **Targets → Home Assistant → LED flash**.

## Your first alert

Before connecting a target, open **Status** and choose **Log only**. Use **Set up FilterLight** to return to setup. Keep this mode active while you check your configuration.

1. **Choose a game.** In setup, select PoE 1 or PoE 2 and enter its installation and My Games folders. The client log and settings INI paths are optional.
2. **Pick a rule.** Choose a local `.filter` file or the [starter template](filters/minimal.filter). Select **Save paths and inspect filter**. The first rule in the template matches both Divine Orbs and Mirrors of Kalandra. Use a separate rule in your own filter if you only want one of them.
3. **Name the event.** Select the rule, enter `currency`, click **Bind event**, then **Generate filter copy**. In the game's Item Filter settings, select the generated copy, named `FilterLight.filter` by default.
4. **Connect a target.** In **Targets**, add a Home Assistant server, MQTT broker or webhook. Enter credentials in the target's secret fields. Keep them out of pipeline JSON.
5. **Create a pipeline.** In **Pipelines**, use **New pipeline** or click **Add pipeline** if another one is open. Check the game, event name and target ID in the suggested JSON. Select **Validate**, then **Save pipeline**. On **Status**, select **Set up FilterLight** and then **Finish setup**.
6. **Check the match.** In **Pipelines**, use **Dry Run** with the same game, event type **Drop** and name `currency`. Inspect the trace. Dry Run sends no actions.
7. **Go live when ready.** On **Status**, choose **Resume live** and confirm. **Test Action** sends to one target. **Test Event** can run every matching pipeline. Check **Runs** for the outcome.

### Example pipeline

This example sends the text `Currency drop` to an MQTT broker. Replace `desk-broker` with your target ID and use `poe2` for Path of Exile 2.

```json
{
  "id": "currency-alert",
  "name": "Currency alert",
  "trigger": { "game": "poe1", "type": "drop", "name": ["currency"] },
  "stages": [],
  "actions": [
    {
      "target": "desk-broker",
      "action": "publish",
      "params": { "topic": "filterlight/events", "payload": "Currency drop" }
    }
  ]
}
```

## Troubleshooting

| Symptom | What to check |
| --- | --- |
| Dry Run works, but a drop produces no event | Check the game session and detector on **Status**. Confirm that the game loaded the generated copy. Regenerate it after changing the source filter or bindings. |
| An event appears without an action | Open **Runs** and check the trigger, pipeline stages and execution mode. **Log only** suppresses delivery. |
| A request was accepted but the light stayed off | Check the scene or device in the receiving service. Acceptance alone cannot confirm a physical effect. |

FilterLight leaves the original filter untouched. It observes file opens, so game caching and reloads can affect detection. It does not read game memory, inject code, intercept game traffic, capture the screen or listen to game audio.

## Documentation

- [Supported filter rules and sounds](filters/README.md) · [MiBoxer setup](docs/testing/miboxer.md)
- [Development](docs/development.md) · [Architecture](docs/architecture/core.md) · [API contracts](schemas/README.md)
- [Reliability](docs/architecture/reliability.md) · [Manual verification](docs/testing/game-manual-checklist.md)

[MIT license](LICENSE) · [Sound credits](sounds/LICENSES.md)
