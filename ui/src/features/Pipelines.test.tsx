// @vitest-environment happy-dom
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { RpcError } from "../api/contracts";
import { MemoryCore } from "../testing/memory-core";
import { Pipelines } from "./Pipelines";

afterEach(cleanup);

async function setup(core: MemoryCore) {
  const manifests = await core.call("plugins.list", {});
  const view = () => (
    <Pipelines
      config={core.config}
      manifests={manifests}
      mode="LogOnly"
      actions={{
        client: core,
        enabled: true,
        can: () => true,
        refresh: async () => core.config,
      }}
    />
  );
  const rendered = render(view());
  return () => rendered.rerender(view());
}

function click(name: string) {
  fireEvent.click(screen.getByRole("button", { name }));
}

function openAdvanced() {
  const summary = screen.getByText(/Advanced rules/);
  if (!summary.closest("details")?.open) fireEvent.click(summary);
}

function enter(label: string, value: string) {
  fireEvent.change(screen.getByLabelText(label), { target: { value } });
}

test("changing a named drop to a game event clears the incompatible name filter", async () => {
  const core = new MemoryCore(true);
  await setup(core);
  click("Add pipeline");
  enter("Pipeline name", "Death alert");
  enter("Custom event name", "other-drop");
  click("Add name");
  enter("Event type", "death");
  expect(screen.queryByLabelText("Custom event name")).toBeNull();
  click("Action");
  click("Add action");
  enter("Target", "hook-fixture");
  click("Apply to pipeline");
  click("Save pipeline");
  await screen.findByText("Pipeline saved.");
  const trigger = core.config.pipelines.at(-1)?.trigger;
  expect(trigger?.type).toBe("death");
  expect(trigger?.name).toBeUndefined();
});

test("zone lists and overnight hours save together and can be previewed at a chosen local time", async () => {
  const core = new MemoryCore(true);
  const refresh = await setup(core);
  click("Add pipeline");
  enter("Pipeline name", "Night drops");
  openAdvanced();
  click("Add IF");
  enter("Condition", "context.zones");
  enter("Zone 1", "Highgate");
  click("Add zone");
  enter("Zone 2", "Kingsmarch");
  openAdvanced();
  click("Add IF");
  fireEvent.change(screen.getAllByLabelText("Condition")[1], {
    target: { value: "time.local" },
  });
  enter("Starts at", "22:00");
  enter("Ends at", "02:00");
  fireEvent.click(screen.getByLabelText("Friday"));
  click("Action");
  click("Add action");
  enter("Target", "hook-fixture");
  click("Apply to pipeline");
  click("Save pipeline");
  await screen.findByText("Pipeline saved.");
  expect(core.config.pipelines.at(-1)?.stages).toMatchObject([
    { if: { "context.zones": ["Highgate", "Kingsmarch"] } },
    {
      if: {
        "time.local": { startMinute: 1320, endMinute: 120, weekdays: [5] },
      },
    },
  ]);
  refresh();
  click("Dry Run");
  const dry = within(await screen.findByRole("region", { name: "Dry run" }));
  enter("Simulated local day", "6");
  enter("Simulated local time", "01:30");
  fireEvent.click(dry.getByRole("button", { name: "Dry Run" }));
  await waitFor(() =>
    expect(core.calls).toContainEqual({
      method: "pipeline.dryRun",
      params: expect.objectContaining({ localDay: 6, localMinute: 90 }),
    }),
  );
});

test("the simulator submits an unsaved grouped branch as a dry run and never invokes real actions", async () => {
  const core = new MemoryCore(true);
  await setup(core);
  click("Add pipeline");
  enter("Pipeline name", "Simulated choices");
  openAdvanced();
  click("Add IF / ELSE");
  enter("Condition", "all");
  click("Add OR group");
  expect(screen.getAllByLabelText("Condition").length).toBe(4);
  click("Action");
  click("Add action");
  enter("Target", "hook-fixture");
  click("Apply to pipeline");
  click("Action");
  click("Add action");
  enter("Target", "mqtt-fixture");
  click("Apply to pipeline");
  enter("Action 2 path", "else");
  click("Simulator");
  const simulator = within(
    await screen.findByRole("region", { name: "Draft simulator" }),
  );
  fireEvent.change(simulator.getByLabelText("Events in burst"), {
    target: { value: "3" },
  });
  fireEvent.change(simulator.getByLabelText("Spacing (ms)"), {
    target: { value: "100" },
  });
  fireEvent.change(simulator.getByLabelText("Zone"), {
    target: { value: "Highgate" },
  });
  fireEvent.change(simulator.getByLabelText("In town"), {
    target: { value: "yes" },
  });
  fireEvent.click(simulator.getByRole("button", { name: "Run simulation" }));
  await waitFor(() =>
    expect(core.calls).toContainEqual({
      method: "pipeline.dryRun",
      params: expect.objectContaining({
        burstCount: 3,
        spacingMs: 100,
        zone: "Highgate",
        town: true,
        draft: expect.objectContaining({
          name: "Simulated choices",
          branchIf: {
            all: [
              { "context.isTown": false },
              { any: [{ "context.isTown": false }] },
            ],
          },
          actions: [
            expect.objectContaining({ target: "hook-fixture" }),
            expect.objectContaining({ target: "mqtt-fixture", onElse: true }),
          ],
        }),
      }),
    }),
  );
  expect(
    core.calls.some(({ method }) =>
      ["pipeline.testEvent", "config.patch", "plugins.testAction"].includes(
        method,
      ),
    ),
  ).toBe(false);
});

test("a large draft response suggests a smaller burst and the same draft can be retried", async () => {
  const core = new MemoryCore(true);
  await setup(core);
  click("Add pipeline");
  click("Simulator");
  const simulator = within(
    await screen.findByRole("region", { name: "Draft simulator" }),
  );
  const count = simulator.getByLabelText("Events in burst");
  fireEvent.change(count, { target: { value: "16" } });
  vi.spyOn(core, "call").mockRejectedValueOnce(
    new RpcError("rpc.response_too_large"),
  );
  click("Run simulation");
  await simulator.findByText(
    "Reduce the number of events in the burst and run the simulation again.",
  );
  fireEvent.change(count, { target: { value: "1" } });
  click("Run simulation");
  await waitFor(() =>
    expect(core.calls).toContainEqual({
      method: "pipeline.dryRun",
      params: expect.objectContaining({ burstCount: 1 }),
    }),
  );
  expect(simulator.queryByText(/Reduce the number of events/)).toBeNull();
});

test("a shared zone cooldown keeps its grouping and unknown-zone policy", async () => {
  const core = new MemoryCore(true);
  await setup(core);
  click("Add pipeline");
  enter("Pipeline name", "One alert per zone");
  openAdvanced();
  click("Add throttle");
  enter("Cooldown scope", "session");
  expect(
    screen.queryByLabelText("Minimum interval between runs (ms)"),
  ).toBeNull();
  enter("Cooldown scope", "zone");
  enter("When zone is unknown", "pass");
  enter("Shared cooldown name (optional)", "room");
  fireEvent.click(screen.getByLabelText("Separate cooldown per event name"));
  click("Action");
  click("Add action");
  enter("Target", "hook-fixture");
  click("Apply to pipeline");
  click("Save pipeline");
  await screen.findByText("Pipeline saved.");
  expect(core.config.pipelines.at(-1)?.stages).toMatchObject([
    {
      use: "throttle",
      cooldownScope: "zone",
      throttleMs: 0,
      unknownContext: "pass",
      sharedCooldown: "room",
      groupBy: "name",
    },
  ]);
});

test("a count comparison can follow a fixed trailing group", async () => {
  const core = new MemoryCore(true);
  await setup(core);
  click("Add pipeline");
  enter("Pipeline name", "Currency streak");
  openAdvanced();
  click("Group events");
  enter("Window (ms)", "5000");
  enter("When to continue", "trailing");
  openAdvanced();
  click("Add IF");
  enter("Condition", "event.count");
  enter("Comparison", "gte");
  enter("Count threshold", "4");
  click("Action");
  click("Add action");
  enter("Target", "hook-fixture");
  click("Apply to pipeline");
  click("Save pipeline");
  await screen.findByText("Pipeline saved.");
  expect(core.config.pipelines.at(-1)?.stages).toMatchObject([
    { use: "coalesce", windowMs: 5000, edge: "trailing" },
    { use: "condition", if: { "event.count": { op: "gte", value: 4 } } },
  ]);
});

test("visual editor saves multiple configured names, nested conditions and ordered actions", async () => {
  const core = new MemoryCore(true);
  core.config.sounds = {
    ...core.config.sounds,
    poe2: { exalted: { mode: "default" } },
  };
  await setup(core);
  click("Add pipeline");
  enter("Pipeline name", "Loot alerts");
  enter("Game", "");
  click("Add all Path of Exile 1 names");
  click("Add all Path of Exile 2 names");

  openAdvanced();
  click("Add IF");
  enter("Condition", "any");
  click("Add condition");
  const conditions = screen.getAllByLabelText("Condition");
  fireEvent.change(conditions[2], { target: { value: "context.isHideout" } });
  enter("When context is unknown", "pass");
  openAdvanced();
  click("Group events");
  enter("When to continue", "trailing");
  fireEvent.click(screen.getByLabelText("Group each event name separately"));

  click("Action");
  click("Add action");
  enter("Target", "mqtt-fixture");
  enter("Topic", "filterlight/loot");
  enter("Payload format", "json");
  enter("Payload", '{"source":"filterlight"}');
  click("Apply to pipeline");
  click("Action");
  click("Add action");
  enter("Target", "hook-fixture");
  click("Apply to pipeline");
  click("Move Webhook POST up");

  click("Save pipeline");
  await screen.findByText("Pipeline saved.");
  const saved = core.config.pipelines.at(-1);
  expect(saved).toMatchObject({
    name: "Loot alerts",
    trigger: { type: "drop", name: ["divine", "chaos", "exalted"] },
    stages: [
      {
        use: "condition",
        if: {
          any: [{ "context.isTown": false }, { "context.isHideout": false }],
        },
        unknownContext: "pass",
      },
      { use: "coalesce", edge: "trailing", groupBy: "name" },
    ],
    actions: [
      { target: "hook-fixture", action: "post", params: {} },
      {
        target: "mqtt-fixture",
        action: "publish",
        params: {
          topic: "filterlight/loot",
          payload: { source: "filterlight" },
        },
      },
    ],
  });
  expect(saved?.trigger.game).toBeUndefined();
  click("Dry Run");
  const dryRun = await screen.findByRole("region", { name: "Dry run" });
  fireEvent.click(within(dryRun).getByRole("button", { name: "Dry Run" }));
  await waitFor(() =>
    expect(core.calls).toContainEqual({
      method: "pipeline.dryRun",
      params: { game: "poe1", type: "drop", name: "divine" },
    }),
  );
  expect(core.calls.some(({ method }) => method === "plugins.testAction")).toBe(
    false,
  );
});

test("visual edits preserve hidden legacy stages, priorities and advanced action fields", async () => {
  const core = new MemoryCore(true);
  const original = core.config.pipelines[0];
  original.priority = 91;
  original.actions[0].durationMs = 4321;
  await setup(core);
  expect(screen.queryByText("Require game session")).toBeNull();
  click(original.name);
  click("Action");
  click("Edit Fire event");
  enter("Event name to fire", "updated_alert");
  click("Apply to pipeline");
  click("Advanced JSON");
  expect(screen.getByLabelText("Pipeline JSON")).toHaveProperty(
    "value",
    expect.stringContaining('"require_game_session"'),
  );
  click("Visual editor");
  await screen.findByLabelText("Pipeline name");
  click("Save pipeline");
  await screen.findByText("Pipeline saved.");

  expect(core.config.pipelines[0]).toEqual({
    ...original,
    actions: [
      { ...original.actions[0], params: { event: "updated_alert" } },
      ...original.actions.slice(1),
    ],
  });
});

test("an LED action keeps its base color and adds distinct colors by event name", async () => {
  const core = new MemoryCore(true);
  await setup(core);
  click(core.config.pipelines[0].name);
  click("Action");
  click("Add LED flash");
  enter("Light entity", "light.fixture_strip");
  enter("Event name for color", "divine");
  click("Add event color");
  enter("Color for divine", "#0a141e");
  enter("Event name for color", "chaos");
  click("Add event color");
  enter("Color for chaos", "#102030");
  click("Apply to pipeline");
  click("Edit LED flash");
  expect(screen.getByLabelText("Color for divine")).toHaveProperty(
    "value",
    "#0a141e",
  );
  expect(screen.getByLabelText("Color for chaos")).toHaveProperty(
    "value",
    "#102030",
  );
  click("Remove color for chaos");
  click("Apply to pipeline");
  click("Save pipeline");
  await screen.findByText("Pipeline saved.");
  expect(core.config.pipelines[0].actions.at(-1)).toMatchObject({
    target: "ha-fixture",
    action: "led_flash",
    params: {
      entityId: "light.fixture_strip",
      rgb: [255, 181, 46],
      rgbByEvent: { divine: [10, 20, 30] },
    },
  });
  expect(core.calls.some(({ method }) => method === "plugins.testAction")).toBe(
    false,
  );
});

test("service discovery fills an editable action without dispatching it", async () => {
  const core = new MemoryCore(true);
  core.inventory = {
    services: ["custom.run", "automation.trigger"],
    servicesTruncated: true,
    truncated: false,
    entities: ["script", "automation"].map((kind) => ({
      kind,
      entityId: `${kind}.desk`,
      name: "Desk",
      reason: kind,
      available: true,
      color: false,
      flash: false,
      restore: false,
    })),
  };
  await setup(core);
  click("Add pipeline");
  enter("Pipeline name", "Desk");
  click("Action");
  click("Add action");
  enter("Target", "ha-fixture");
  enter("Action", "call_service");
  click("Find entities and services");
  await screen.findByText("Partial list. Enter missing names manually.");
  enter("Home Assistant entity", "automation.desk");
  expect(screen.getByLabelText("Service")).toHaveProperty("value", "trigger");
  const data = "Service data (optional JSON object)";
  expect(screen.getByLabelText(data)).toHaveProperty(
    "value",
    JSON.stringify({ skip_condition: false }, null, 2),
  );
  enter("Home Assistant service", "custom.run");
  expect(screen.getByLabelText("Entity ID (optional)")).toHaveProperty(
    "value",
    "",
  );
  expect(screen.getByLabelText(data)).toHaveProperty("value", "");
  enter("Home Assistant entity", "script.desk");
  enter(data, '{"variables":{"loot":"orb"}}');
  click("Apply to pipeline");
  click("Save pipeline");
  await screen.findByText("Pipeline saved.");
  expect(core.config.pipelines.at(-1)?.actions[0]?.params).toEqual({
    domain: "script",
    service: "turn_on",
    entityId: "script.desk",
    data: { variables: { loot: "orb" } },
  });
  expect(core.calls.some((c) => c.method === "plugins.testAction")).toBe(false);
});
test("new JSON pipeline stays editable while the parent catches up to the saved revision", async () => {
  const core = new MemoryCore(true);
  const refresh = await setup(core);
  click("Add pipeline");
  click("Advanced JSON");
  const pipeline = {
    ...core.config.pipelines[0],
    id: "json-pipeline",
    name: "JSON pipeline",
  };
  enter("Pipeline JSON", JSON.stringify(pipeline));
  click("Save pipeline");
  await screen.findByText("Pipeline saved.");
  expect(screen.queryByText(/removed\)/)).toBeNull();
  expect(screen.queryByText(/The saved revision changed/)).toBeNull();
  refresh();
  expect(screen.queryByText(/The saved revision changed/)).toBeNull();
  enter("Pipeline name", "Next edit");
  expect(screen.queryByText("Pipeline saved.")).toBeNull();
  click("Save pipeline");
  await screen.findByText("Pipeline saved.");
  expect(core.config.pipelines.filter((p) => p.id === pipeline.id)).toEqual([
    { ...pipeline, name: "Next edit" },
  ]);
  refresh();
  core.config = { ...core.config, revision: core.config.revision + 1 };
  refresh();
  expect(screen.getByText(/The saved revision changed/)).toBeDefined();
  expect(screen.queryByText("Pipeline saved.")).toBeNull();
  expect(screen.getByRole("button", { name: "Save pipeline" })).toHaveProperty(
    "disabled",
    true,
  );
});
test("a rejected repeat save cannot show a previous success alongside a conflict", async () => {
  const core = new MemoryCore(true);
  const refresh = await setup(core);
  click(core.config.pipelines[0].name);
  click("Save pipeline");
  await screen.findByText("Pipeline saved.");
  refresh();
  core.conflictOnce = true;
  click("Save pipeline");
  await screen.findByText(/The saved configuration changed/);
  expect(screen.queryByText("Pipeline saved.")).toBeNull();
  expect(screen.getByRole("button", { name: "Save pipeline" })).toHaveProperty(
    "disabled",
    true,
  );
});

test("the list opens first, filters by target and state, and never opens an editor for a toggle", async () => {
  const core = new MemoryCore(true);
  const plan = core.config.pipelines[0];
  const target = core.config.targets.find(
    (t) => t.id === plan.actions[0].target,
  );
  await setup(core);
  expect(screen.queryByLabelText("Pipeline name")).toBeNull();
  click("Disabled · 0");
  expect(screen.getByText("No matching scenarios.")).toBeTruthy();
  click("All · 1");
  enter("Search pipelines", "nonexistent");
  expect(screen.queryByRole("listitem")).toBeNull();
  enter("Search pipelines", target?.name ?? "unknown");
  click("Disable pipeline");
  await screen.findByText("State updated.");
  expect(screen.queryByLabelText("Pipeline name")).toBeNull();
  click("Disabled · 1");
  click(plan.name);
  expect(screen.getByLabelText("Enabled")).toHaveProperty("checked", false);
  expect(
    screen.getByRole("button", { name: "Event", pressed: true }),
  ).toBeTruthy();
  click("Action");
  expect(screen.queryByLabelText("Event type")).toBeNull();
  click("All scenarios");
  expect(screen.getByLabelText("Search pipelines")).toBeTruthy();
});
test("empty lists only create a draft after explicit selection", async () => {
  const core = new MemoryCore(true);
  core.config.pipelines = [];
  await setup(core);
  expect(screen.getByText("No scenarios yet.")).toBeTruthy();
  click("Add pipeline");
  expect(screen.getByLabelText("Event type")).toBeTruthy();
  click("All scenarios");
  expect(core.config.pipelines).toHaveLength(0);
});
