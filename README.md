# FilterLight

Turn a Path of Exile 1 or 2 loot alert into a smart-home action. Flash a light when a Divine Orb drops, publish a message to MQTT, or send a webhook to your own service.

**[Download the Windows x64 preview](https://github.com/MaksimSurmach/FilterLight/releases/download/v0.2.0-preview.1/FilterLight-0.2.0-preview.1-win-x64.exe)** · [Release notes and checksums](https://github.com/MaksimSurmach/FilterLight/releases/tag/v0.2.0-preview.1) · [Build from source](docs/development.md)

The unsigned preview runs as a standard Windows user. The EXE includes the .NET runtime, Rust core and dashboard. The dashboard opens in WebView2 or falls back to your default browser. Live game detection and physical device behavior still need verification on your setup.

**Development branch** — The lighting library, direct WLED support and shared profiles below are part of 0.3 in development. The download above remains the 0.2 preview.

## How it works

FilterLight reads a local item filter and creates a separate copy. You give a rule an event name, such as `currency`. When Windows reports that the game opened the sound file for that rule, FilterLight checks the game session and runs the matching pipelines.

A **pipeline** connects an event to one or more actions. A **target** holds the connection settings for the service that receives an action.

| Target | What you can do |
| --- | --- |
| [Home Assistant](plugins/home-assistant/README.md) | Fire an event, call a service, activate a Smart Life scene or run an effect on an individual light or switch. |
| [WLED](plugins/wled/README.md) | Find a controller on your LAN or enter its private IPv4 address. Run effects directly on one enabled RGB segment. |
| [MQTT](plugins/mqtt/README.md) | Publish text or JSON to a topic, or blink a compatible Zigbee2MQTT light. |
| [Webhook](plugins/webhook/README.md) | Send an HTTP POST to a configured endpoint. |

For a **MiBoxer Wi-Fi strip** paired with Smart Life, use the [LED editor](docs/testing/miboxer.md#visual-led-editor) if Home Assistant exposes an individual color light. A dedicated Smart Life scene is another option. Both routes can use the Tuya cloud. Direct Tuya LAN control is experimental and excluded from the desktop app.

## Design a light alert

Give a Divine Orb the event name `currency`, selected unique bases `unique` and your highest tier `valuable`. These names come from your filter bindings. FilterLight does not look up market prices.

**Pipelines → Loot color preset** creates one disabled pipeline for your selected game. Map the Home Assistant or WLED target, review the rule and import it. Currency flashes amber, uniques violet and valuables cyan. Use **Add event color** to customize exact names. Other matching drops use the base color. Test with a named drop before enabling the pipeline.

To build your own effect, follow these steps.

1. Choose **Status → Set up FilterLight → Set up lights**. Scan for Home Assistant or enter its address. Verify the server before entering a token, then save the target. Select **Find lights** to [check compatibility](docs/testing/miboxer.md#find-home-assistant-and-check-lights).
2. To create a saved alert, open **Pipelines → Add LED flash**. Choose a target and use **Find lights → Edit LED**, or enter a single light entity such as `light.desk_strip`. Choose Flash, Breathe or Steady for a compatible light. Pulse and Toggle also work on on/off switches. Choose a duration from 250 to 3000 ms and up to five repetitions where available. **Restore previous state** is on by default.
3. Use **Preview** to check the timing on screen. **Preview on light** requires Live mode and an explicit confirmation. It can change the physical light.
4. Choose **Apply to pipeline**, review the trigger and actions, then **Save pipeline**. To try the effect without editing a pipeline, choose **Settings → Targets → Home Assistant → LED flash**.

**Restore and synchronization.** Each effect reads the device once before the first change. With restoration off, Steady and Toggle keep the change. The repeating effects end off. An initially off Home Assistant light can only be returned to off. A timeout can leave the physical state uncertain. To coordinate multiple devices, add actions to the same pipeline. Network timing can vary. Use one target per device to avoid competing restores.

**Hue and OpenRGB.** Find a Hue bridge under Home Assistant setup, then pair it in [Home Assistant](https://www.home-assistant.io/integrations/hue/). For PC lighting enable the [OpenRGB integration](https://www.home-assistant.io/integrations/openrgb/) and its SDK server. Choose an exposed individual light in **Find lights**. Discovery suggestions do not prove compatibility.

## Share an automation profile

1. Open **Pipelines → Share profile**, name the profile and select saved pipelines.
2. Choose **View share code** and review the JSON. Names and conditions can reveal personal information. Target settings, secret references, device IDs and custom action payloads stay local. Select **Select JSON** and press **Ctrl+C**. You can paste the code into a message or save it as a JSON file.
3. On the other PC choose **Import profile**, paste or open the JSON and choose **Preview profile**. Map each target to a local destination and supply missing action parameters. Confirm **Import disabled**, check the filter bindings and test each pipeline before enabling it. Profiles accept up to 32 pipelines and 48 KiB of UTF-8 JSON. Large local configurations can still exceed the request limit.

## Your first alert

Before connecting a target, open **Status** and choose **Log only**. Use **Set up FilterLight** to return to setup. Keep this mode active while you check your configuration.

1. **Choose a game.** Open **Set up FilterLight**. Under **Games on this PC**, review the installation, My Games folder and saved item filter for PoE 1 or PoE 2. Click **Use paths** or enter the paths manually. The saved selection can differ from what the running game loaded. For an online filter or generated copy, choose a local original.
2. **Choose coverage.** Select **Save paths and inspect filter**. Try **Divine Orb** to isolate one base or **Possible unique bases** to explore groups. Check the stack, area, earlier rules and audio for each branch. **Find this tier** uses labels in the local filter. A tier is an author-defined group and does not guarantee a market price or unique identity.
3. **Name the event.** Enter `currency`, review the affected items and audio, then select **Apply reviewed bindings** and **Generate filter copy**. Choose the resulting copy in the game and reload it. Compatible custom WAVs keep their bytes and volume. A built-in game alert cannot be extracted. Exclude the branch if replacing that alert with an owned sound is unacceptable.
4. **Connect a target.** In **Settings → Targets**, add a Home Assistant server, MQTT broker or webhook. Enter credentials in the target's secret fields. Keep them out of pipeline JSON.
5. **Create a pipeline.** In **Pipelines**, select a game and event names. Optionally add an IF condition, grouping or throttle. Choose the actions in order. **Advanced JSON** remains available. Select **Validate**, then **Save pipeline**. On **Status**, select **Set up FilterLight** and then **Finish setup**.
6. **Check the match.** In **Pipelines**, use **Dry Run** with the same game, event type **Drop** and name `currency`. Inspect the trace. Dry Run sends no actions.
7. **Go live when ready.** On **Status**, choose **Resume live** and confirm. Real drops require a verified active session before a pipeline starts. **Test Action** sends to one target. **Test Event** can run every matching pipeline without a running game. Check **Settings → Activity** for the outcome.

## Changing filters and updating FilterLight

When switching from Strict to Very Strict, open setup and choose the new local original. Saving another source replaces the saved bindings for that game. Stay in the wizard and use **Compare with previous filter** to review identical rules. Re-select changed groups manually with the same event names to retain your pipelines. A hidden branch stays hidden. Review and generate a new copy yourself. FilterLight does not download loot filters or update them in the background.

For the portable preview, select **Check for updates** in the Windows tray menu. This makes a request to GitHub Releases. Download the new EXE from the release page, exit FilterLight and open the new file. The [Windows installed channel](tools/packaging/README.md) requires a separately signed MSIX and an App Installer feed. The portable EXE does not install updates automatically.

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
| An original sound fails to import | Keep the WAV or MP3 in the selected game's **My Games** folder or one of its subfolders. Both relative and absolute local paths work. For a virtual sound provider, choose the filter that points to ordinary local files. |
| An event appears without an action | Open **Settings → Activity** and check the trigger, pipeline stages and execution mode. **Log only** suppresses delivery. |
| A request was accepted but the light stayed off | Check the scene or device in the receiving service. Acceptance alone cannot confirm a physical effect. |

FilterLight leaves the original filter untouched. It observes file opens, so game caching and reloads can affect detection. It does not read game memory, inject code, intercept game traffic, capture the screen or listen to game audio.

## Roadmap

Checked items work in the current code. Items with a version number are approved and tracked in Linear. Items under **Ideas** still need the owner's approval.

### Working today

- [x] Drop detection for PoE 1 and 2 through owned filter sounds, with automatic fallback from Cloud Files to oplock
- [x] Setup wizard with game discovery, rule coverage review and a separate filter copy
- [x] Visual pipeline editor with nested conditions, grouping, throttle, Dry Run and Test Event
- [x] Home Assistant, MQTT and webhook targets, plus a Home Assistant network scan
- [x] LED flash editor with preview and state restoration
- [x] Tray, health checks, recovery and a portable Windows build with a manual update check

### 0.3: in progress

- [ ] Light effects: breathe, steady, pulse and toggle, including on/off switches
- [ ] A different color for each event name in one pipeline
- [ ] WLED as a direct target, without Home Assistant
- [ ] Import and export of pipeline profiles without addresses or secrets, plus a loot color preset

### 0.4: events, filter recovery and a complete dashboard

- [ ] **Game events:** run pipelines on death, game start, game exit and zone change. The editor already offers these events, but only drops trigger real pipelines.
- [ ] **Filter self-healing:** when the source filter changes or an owned file goes missing, rebuild the copy, keep the bindings that still match and ask only about the rest. The game still has to reload the filter.
- [ ] **Settings:** a dashboard screen for general, detector, health and log settings. Every accepted setting must have an effect.
- [ ] **Pipelines and targets:** show them as lists where each entry can be deleted, duplicated or turned on and off.
- [ ] **Status:** buttons to recheck or restart the detector, regenerate a filter copy and export diagnostics.
- [ ] **Preset library:** ready-made effects such as flash, triple flash, addressable and regular LED strip effects, and a timed switch. Each one can be customized and saved.
- [ ] **Devices:** a screen that lists the smart devices FilterLight can see, shows which are supported and lets you search again.
- [ ] **UX:** a full pass over setup, wording and navigation, so the first alert takes fewer steps.
- [ ] **Windows:** optional start with Windows, minimized to the tray.
- [ ] **Release:** a notice that FilterLight is not affiliated with Grinding Gear Games.

### 0.5: richer rules and more devices

- [ ] **Counts:** conditions such as "three or more currency drops in five seconds"
- [ ] **Cooldowns:** longer than 60 seconds, once per zone, once per session, or shared by several pipelines
- [ ] **Zones and hours:** match any zone from a list, and limit a pipeline to certain hours
- [ ] **Philips Hue** through the local bridge
- [ ] **OpenRGB** for keyboards, cases and other PC lighting
- [ ] **OBS:** save a replay or switch a scene on a valuable drop

### 0.6: macOS and Linux

- [ ] Find a reliable, unprivileged way to detect filter sounds on each system
- [ ] Linux host
- [ ] macOS host

### Before 1.0

- [ ] Complete the [manual checks](docs/testing/game-manual-checklist.md) in both games: filter reload, saved filter selection and real sound opens
- [ ] Verify Home Assistant, MQTT and a physical light, and record the [evidence](docs/testing/release-evidence.md)
- [ ] Pass the oplock safety gate and a 24-hour run
- [ ] Sign the Windows build and publish the installed update channel

### Ideas

- Area level and character level conditions, if both games log them reliably
- Delays between actions, an ELSE branch and a fallback target
- Drop history that survives a restart, and a session summary
- Zone and death detection for game clients in other languages
- More ready-made recipes: death turns the light red, hideout restores the scene
- Russian translation and a light theme
- Discord, Telegram and ntfy presets on top of the webhook target
- Direct Tuya LAN control, after the [experiment](docs/testing/tuya-spike.md) passes on real hardware
- Govee, Nanoleaf, LIFX and Yeelight, based on demand
- Trade whisper alerts. These require reading private chat lines, which FilterLight ignores today.
- Syncing online filters. This adds network access and possibly a game account sign-in.
- Running a local program as an action. This needs a security design.

### Not planned

A sound editor in the dashboard, reading game memory or traffic, screen capture, detection by listening to audio, a silent mode, volume checks, and dashboard access from other devices.

## Documentation

- [Supported filter rules and sounds](filters/README.md) · [MiBoxer setup](docs/testing/miboxer.md)
- [Development](docs/development.md) · [Architecture](docs/architecture/core.md) · [API contracts](schemas/README.md)
- [Reliability](docs/architecture/reliability.md) · [Manual verification](docs/testing/game-manual-checklist.md)

[MIT license](LICENSE) · [Sound credits](sounds/LICENSES.md)

## Next steps

- Verify recovery after a network interruption on physical WLED, Hue, OpenRGB and Smart Life devices. Record which models can restore color, brightness and active effects.
- Evaluate direct Hue Bridge v2 and OpenRGB SDK connections, plus local MiBoxer control for identified Wi-Fi controller models.
- Investigate Govee LAN, Nanoleaf, ESPHome, Matter and additional Zigbee2MQTT device profiles. Start with capability detection and a reversible test for each device type.
