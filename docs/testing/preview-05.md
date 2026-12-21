# FilterLight 0.5 preview

Close any running copy of FilterLight. Start with an isolated Windows profile or back up %APPDATA%\FilterLight\config.json before opening this version. A profile containing new language codes or conditional branches can fail validation in older previews. Keep the original .filter file. The experimental app never downloads a replacement filter. Use **Status → Log only** before configuring hardware.

## Start with the dashboard

- **Language** is in the left rail and below navigation on narrow screens. Choose Automatic, English, Русский, 简体中文, 繁體中文, 日本語, 한국어, Español, Português (Brasil), Deutsch or Français. The setting is saved immediately. Finish other edits first to avoid a revision conflict. The dashboard and Windows tray use the same selection. Automatic uses browser language preferences in the dashboard and the Windows display culture in the host.
- **Filters** opens game setup directly. With existing local bindings, choose another local filter in the same confirmed folder. Select **Preview filter switch**, compare the rules and review unmatched bindings. A class-only condition can be selected manually even when automatic recovery cannot prove that the same items would still match. **Apply switch and generate copy** commits the new configuration before generating the copy. A failed publication preserves the previous file but may leave new settings requiring correction. Select or reload the generated copy inside the game.
- **Pipelines** supports grouped conditions and a final **Add IF / ELSE** decision. Place at least one action on each path. Unknown context skips both. Export and import preserve branches. Imported rules start disabled.
- **Devices** shows saved targets and discovery results. Select **Search again**. A Home Assistant scene, script without inputs or native short flash can be bound directly. Scripts and scenes can affect many entities and cannot be undone by FilterLight. A test on hardware requires explicit action.
- **Settings → Activity** shows a bounded list of recent runs, outcome filters, the most frequent names in the current view and reasons for skipped actions. Recorded-only previews are separated from delivery failures. This list will not survive a restart and does not measure total loot.

## Exercise a draft without operating hardware

1. Choose a saved destination and make a draft in **Pipelines**. Add a drop trigger and group matching events by name. Emit at the end of the window.
2. Add **IF / ELSE** and compare the grouped count with three. Set one action on each path.
3. Select **Simulator**. Run one event, then three events closer together than the grouping window. Confirm that the trace changes from ELSE to THEN.
4. Try an unknown zone against a zone condition. Verify that neither branch runs. Test an overnight schedule with simulated local time.
5. The simulator isolates one draft, starts with empty windows and accepts up to 16 events with 0–10,000 ms spacing. A 64 KiB response limit may require a smaller burst. No draft is saved and no command is sent. Use **Dry Run** for interactions among saved rules. **Test Event** and **Test Action** can operate actual devices.

## Known boundaries

- Home Assistant can sometimes report the exact context of a manual user change during the final hold. In that case FilterLight skips restoration. Missing context, earlier pulses and changes after the last read cannot be fully protected. A read and write are separate operations.
- WLED inventory checks the configured local endpoint for segment and effect support. Writing requires a single compatible segment. Multi-segment writes and active presets remain unsupported.
- The display languages do not change the recognized English game log patterns. Some dynamic status details, technical names and Windows dialogs remain in English. Translations are offline drafts. Native review is pending. The app does not download a translation model.
- Direct Hue, OpenRGB and Tuya LAN control remain separate work. Supported Home Assistant entities can still be used. No physical or live game acceptance is implied by the local tests.
