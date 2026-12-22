# FilterLight Studio III

This is the implementation record for the owner-approved dashboard. The embedded Windows window and browser fallback load the same React bundle. The local design prototype is not shipped with the app.

## Review the screens

[Overview](dashboard.jpg) · [Scenario library](list.png) · [Editor](editor.png) · [Lighting](actions.jpg) · [Devices](devices.jpg) · [Settings](settings.png)

The final list, editor and settings references supersede older details visible in the overview, lighting and device studies. There are four navigation entries, two themes, and two editor steps. An older image may show an extra theme or a condition tile. Neither belongs in the navigation or step sequence.

### Implemented React views

These screenshots use the development fixture, with no live credentials or devices. The first is a desktop viewport and the second is a narrow window.

![React scenario list](react-list.png)

![React two-step editor](react-editor.png)

## Work breakdown

### [MAX-1392](https://linear.app/maxsurm/issue/MAX-1392) · App shell, themes and game settings

[Design reference](settings.png) · [Related work](https://linear.app/maxsurm/issue/MAX-1374)

Four destinations in order Overview, Scenarios, Devices, Settings. Group settings into General & games, Notifications & timeouts, Diagnostics & activity. Put the filter source, copy, language and theme in General. Amethyst dark and Porcelain light only. Preserve revision checks, path discovery, copy verification, all preferences, update guidance and logs. Persist only the theme name per browser origin. Test reload, unavailable storage, navigation and both palettes.

### [MAX-1393](https://linear.app/maxsurm/issue/MAX-1393) · Scenario inventory and two-step editor

[Design reference](list.png) · [Related work](https://linear.app/maxsurm/issue/MAX-1375)

Open a searchable list first. Filter by enabled state, toggle a single pipeline, create explicitly, edit by stable identity. Render Event → Action graph (editor.png). Preserve existing advanced stages and other actions losslessly. Test conflicts, unsaved edits, disabled rows, empty search and narrow windows. Only expose events the core can process. Track level and area regex separately in MAX-1391.

### [MAX-1394](https://linear.app/maxsurm/issue/MAX-1394) · Connected devices and plugin inventory

[Design reference](devices.jpg) · [Related work](https://linear.app/maxsurm/issue/MAX-1389)

Flat inventory, connection state and actual check time when supplied. Select to inspect capabilities and scenario usage. Show plugin guidance and entry points for authenticated setup, discovery and presets. Never synthesize successful checks. Use existing target projections and plugin manifests. Verify disconnected, unsupported, empty and reconnect paths.

### [MAX-1395](https://linear.app/maxsurm/issue/MAX-1395) · Lighting controls and preset reuse

[Design reference](actions.jpg) · [Related work](https://linear.app/maxsurm/issue/MAX-1388)

Present effect-specific controls, color and timing in context. Derive a local timeline from the edited action. Separate preview from an explicit device test. Reuse existing preset storage under ui.lightPresets and the target capability matrix. Validate round trips, effect limits, offline previews and no implicit sends.

### [MAX-1396](https://linear.app/maxsurm/issue/MAX-1396) · Overview with live scenario and device health

[Design reference](dashboard.jpg) · [Related work](https://linear.app/maxsurm/issue/MAX-1375)

Render current game and detector state, scenario inventory and connection health from the existing snapshot and config. Link to the actual editors and device inventory. Preserve recovery controls, problems and first-run paths. Verify no-config, offline and partial-connection states. Do not invent telemetry.

### [MAX-1397](https://linear.app/maxsurm/issue/MAX-1397) · Filter rule selection in the event editor

[Design reference](editor.png) · [Related work](https://linear.app/maxsurm/issue/MAX-1375)

Inspect the existing filter coverage contract and support selecting already bound events from a scenario. For item, class or appearance selection, resolve against the active inspected snapshot, preview affected rules, disambiguate shared sounds and stale copies. Never mutate the original filter. Document any missing backend projection and keep unsupported operations out of the editor. Verify single and broad matches.

## Integration contract

- **Navigation.** App owns the selected section. An explicit create button opens a new draft. An overview or device shortcut passes a stable saved pipeline ID. The rail always returns to the list and asks before discarding a dirty scenario. The two editor steps are presentation state. Advanced stages remain available in a disclosure to preserve existing user automation.
- **State.** The current snapshot and revisioned configuration remain authoritative. Validate changes before patching. A conflict requires a refresh. The UI stores only the presentation preference under `filterlight.theme` in the current origin. A blocked storage write keeps the theme in memory. App language stays in the user profile. The settings tabs share a single preferences form and a single save operation.
- **Filter inspection.** The Windows host forwards `includeAppearance: true` only when requested. The RPC controller requires a boolean and `coverage: true`. Rust parses the explicit SetTextColor, SetBackgroundColor and SetBorderColor commands in a block. The optional `coverage[].appearance` contains text, background and border in that order. For example, `-/#FFFFFFFF/#FF0000FF` means unspecified text, opaque white background and opaque red border. A missing alpha defaults to FF. These are literal source values, with no inference about defaults or inherited styles. Old callers receive the prior shape. Older servers rejecting the option are retried without it.
- **Scope.** The UI intersects coverage with existing whole-rule and member bindings. Matching one name includes every binding with that event name. The editor previews the expansion and rechecks the digest before applying. Missing bindings, incomplete data, non-advancing cursors and changed snapshots block bulk application. A scan accepts up to 32 MiB of serialized coverage rows and paces page requests at 40 per rolling second. Large filters may require more than 64 pages. The host checks local file contents on each page. This operation edits scenario event names. Generating a copy remains a separate explicit operation in game settings. The original filter stays read-only.
- **Lights.** Timeline samples are visual estimates from the draft. An explicit test uses the existing confirmed device command. Preset colors are stored as steady effects and share the 32-entry effect budget. A color-only selection preserves the active effect parameters.
- **Diagnostics.** Overview reports target health and real run/problem counts. Discovery returns a dated inventory snapshot. A connected bridge alone cannot establish that every physical lamp is reachable. Diagnostics and activity contain run history, logging preferences and update guidance.

## Remaining backend decisions

[Area matching and level-up](https://linear.app/maxsurm/issue/MAX-1391) still need an approved event source and matching semantics. Keep these out of the editor until the event contracts and fixtures exist. The game selection projection can report a FilterLight copy but cannot prove that the loaded copy was generated from the currently inspected source. A future equality indicator needs a trustworthy generated-copy identity. Independent per-lamp history would require a separate entity-level health projection.

## Verification

Run `nmake check` from the repository root. For a safe walkthrough, use `npm.cmd --prefix ui run dev` and open `/preview.html` or `/preview.html?first-run` on the printed local origin. These pages use MemoryCore. The production dashboard requires a host launch.

1. Open a row, switch to Action and return through the rail. Confirm a dirty draft cannot be discarded silently. Search, disable one scenario and check the overview.
2. Inspect bound rules in a single-game drop scenario. Compare whole rules and shared names, test a stale snapshot and verify the source is unchanged.
3. Switch between device inventory, plugin instructions and presets. Apply only a saved color and compare the timeline. Do not send live actions during automated tests.
4. Switch themes in General and games, reopen the same origin, then check notifications, activity and diagnostics. Repeat at a narrow width, with keyboard navigation and reduced motion.
