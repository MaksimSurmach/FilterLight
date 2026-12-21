# Dashboard walkthrough for 0.4

Use the in-memory UI fixture with a configured PoE 1 filter, one named event and no saved pipeline. Real devices and game processes are unnecessary.

## First alert

Measure from the guided Home Assistant setup after saving the connection. Count button activations, accept the default event, name and effect, and stop at an enabled pipeline.

| Version | Actions | Count |
| --- | --- | --- |
| 0.3 | Pipelines → Add LED flash → Find lights → Edit LED → Apply to pipeline → Save pipeline | 6 |
| 0.4 | Find lights → Edit LED → Apply to pipeline → Save and enable | 4 |

The first route required leaving setup and searching again if a device was already selected. The new route keeps the device, allows a local preview and names the destination before saving. Choose **Create disabled pipeline** to defer activation. A real preview still needs explicit confirmation in Live mode. With no filter bindings, configure the game in Status first.

## Other paths

- **First run**. Status → Set up FilterLight → review discovered paths, inspect a local filter, bind a rule, generate a separate copy and select it in the game. Choose **Set up lights** for guided pairing.
- **Changing filters**. Open setup, review the saved game selection, inspect the replacement and check unresolved bindings before generating a copy. Reload it in the game.
- **Adding devices**. Settings → Devices → Search again reads enabled Home Assistant servers. **Search local network** looks for a selected service on private interfaces. Addresses remain unverified. Confirm them in the vendor app, then use **Manage targets**. Searches, ignored entries and missing-device comparisons last only for the current screen and configuration revision. Devices reported by different sources stay separate because matching names or addresses cannot prove identity. Physical network verification remains pending.
- **Missing alerts**. Check mode, game session, active detector and problems on Status. Check the pipeline list for disabled rules and recent outcomes. Settings → Activity shows event counts, decisions and command delivery. Acknowledgement does not prove a physical effect.
- **Changing destinations**. Turn off or duplicate a target, enter credentials for the disabled copy, and update the rules that use it. Delete the old target only when no saved pipeline references it. A failed credential cleanup has a separate retry action.

## Accessibility checks

Use Tab and Shift+Tab through search fields, the selected row, its actions and confirmation controls. Use the native select controls with arrow keys. Check that long device names wrap at narrow widths. Run the preview with reduced motion enabled. It should remain static. Check colors in high-contrast mode and verify action labels with the user's screen reader. These manual checks require a desktop observer.

Automated coverage includes the four-click guided setup, read-only local discovery, failed sources, duplicate names, moving addresses, ignored entries, credential cleanup and revision conflicts.
