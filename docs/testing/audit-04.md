# 0.4 preview review

The independent review compared the Windows host, dashboard, engine and adapters with 5890442. These are the failures worth reproducing before changing the implementation again.

| Risk | Observable regression test | Change |
| --- | --- | --- |
| OBS changes a source and loses its acknowledgement. Cancellation can hide the failure. | Disconnect the fake server after the setter with and without cancellation. Expect unknown delivery and a restoration warning. | [OBS adapter](../../plugins/obs/src/actions.rs) |
| The exit cooldown expires after 1 ms. A second rule can repeat an action 100 ms later. | Share one cooldown between immediate and trailing exit pipelines. Check exactly one action and subsequent cleanup. | [Pipeline replay](../../tests/scenarios/pipeline/replay.rs) |
| Delayed timer ticks count as stable filter snapshots. | Advance monotonic time through 2,999 and 3,000 ms on an unchanged digest. Only the latter may publish. | [Recovery](../../host/FilterLight.Host/Bootstrap/FilterRecovery.cs) |

## Test simplification

- Replaced four single-pixel RGB expectations with one check that all four rendered tray states are distinct. A small visual adjustment should not break the suite.
- Removed a hand-constructed port range compared with its own expansion. Keep the actual listener collision, fallback and shutdown checks.
- Retained message fixtures across languages and transport tests. The same payload passes through different readers. A successful Rust parse cannot detect a C# or dashboard rendering regression.
- Retained both lifecycle matching and end-to-end execution checks. The matching test isolates the stage contract while the runtime case checks real dispatch and session teardown.

## Remaining evidence

The [dashboard walkthrough](dashboard-04.md) measures the first-alert path. Screen-reader and narrow-window testing remain manual. The [settings audit](settings-04.md) lists compatibility fields and sign-in limitations. Run the [game checklist](game-manual-checklist.md) before relying on physical events. A fake device acknowledgement cannot prove restoration on hardware. See [platform trials](platforms-04.md) before attempting another desktop host.
