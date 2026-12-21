// @vitest-environment happy-dom
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { MemoryCore } from "../testing/memory-core";
import { Status } from "./Status";

afterEach(cleanup);

async function setup(core: MemoryCore) {
  const openScenarios = vi.fn();
  const openDevices = vi.fn();
  const view = await core.call("status.snapshot", {});
  render(
    <Status
      actions={{
        client: core,
        enabled: true,
        can: () => true,
        refresh: async () => core.config,
      }}
      config={core.config}
      view={view}
      openSetup={vi.fn()}
      openTargets={vi.fn()}
      openScenarios={openScenarios}
      openDevices={openDevices}
    />,
  );
  return { openScenarios, openDevices };
}

test("overview opens a specific scenario, the list or device inventory", async () => {
  const core = new MemoryCore(true);
  const { openScenarios, openDevices } = await setup(core);
  const plan = core.config.pipelines[0];
  fireEvent.click(screen.getByText(plan.name));
  expect(openScenarios).toHaveBeenCalledWith(plan.id);
  fireEvent.click(screen.getByRole("button", { name: "All scenarios" }));
  expect(openScenarios).toHaveBeenLastCalledWith();
  fireEvent.click(screen.getByRole("button", { name: "All devices" }));
  expect(openDevices).toHaveBeenCalledOnce();
});

test("overview switch only changes the selected scenario's enabled flag", async () => {
  const core = new MemoryCore(true);
  const before = structuredClone(core.config.pipelines);
  await setup(core);
  const [first, ...rest] = before;
  fireEvent.click(screen.getByRole("switch", { name: `Enable ${first.name}` }));
  await waitFor(() =>
    expect(core.config.pipelines).toEqual([
      { ...first, enabled: first.enabled === false },
      ...rest,
    ]),
  );
});

test("a stale scenario switch leaves configuration intact", async () => {
  const core = new MemoryCore(true);
  const before = structuredClone(core.config.pipelines);
  await setup(core);
  core.conflictOnce = true;
  fireEvent.click(screen.getAllByRole("switch")[0]);
  const warning = await screen.findByText(
    "The saved configuration changed. Refresh the revision and review your edits before saving again.",
  );
  expect(warning.closest('[role="alert"]')?.textContent).toContain("Warning");
  expect(core.config.pipelines).toEqual(before);
  expect(screen.getAllByRole("switch")[0].getAttribute("aria-checked")).toBe(
    String(before[0].enabled !== false),
  );
});

test("first run does not invent targets or scenarios", async () => {
  await setup(new MemoryCore());
  screen.getByText("No connections yet.");
  screen.getByText("No scenarios yet.");
  expect(screen.queryByRole("switch")).toBeNull();
});
test("health timestamps come from target checks, not the browser clock", async () => {
  const core = new MemoryCore(true);
  const { targets } = await core.call("status.snapshot", {});
  const checkedAt = "2026-03-01T10:11:12Z";
  const first = targets[0];
  core.setView({
    targets: [
      { ...first, health: { ...first.health, checkedAt, state: "Degraded" } },
    ],
  });
  await setup(core);
  const panel = screen.getByRole("region", { name: "Connection health" });
  expect(panel.querySelector("time")?.dateTime).toBe(checkedAt);
  expect(panel.textContent).toContain("Degraded");
  expect(panel.textContent).toContain("Not checked");
});
