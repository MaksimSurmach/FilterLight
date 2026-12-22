// @vitest-environment happy-dom

import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import rules from "../../tests/contracts/fixtures/rpc/filter-inspection/valid/example.json";
import discovered from "../../tests/contracts/fixtures/rpc/game-discovery/valid/example.json";
import { App } from "./App";
import { Targets } from "./features/Targets";
import { Trace } from "./features/Trace";
import { MemoryCore } from "./testing/memory-core";

afterEach(cleanup);

function click(name: string | RegExp) {
  fireEvent.click(screen.getByRole("button", { name }));
}

function enter(label: string | RegExp, value: string) {
  fireEvent.change(screen.getByLabelText(label), { target: { value } });
}

async function setup(core: MemoryCore) {
  render(<App client={core} />);
  await waitFor(() =>
    expect(
      screen.getByRole("button", {
        name: /^(Edit setup|Set up FilterLight)$/i,
      }),
    ).toHaveProperty("disabled", false),
  );
}

test("first_run_can_generate_filter_and_add_target", async () => {
  const core = new MemoryCore();
  await setup(core);
  click("Set up FilterLight");

  enter("Game installation folder", "C:\\Games\\Path of Exile");
  enter("My Games folder", "C:\\Test\\My Games\\Path of Exile");
  enter(
    "Original filter path",
    "C:\\Test\\My Games\\Path of Exile\\Original.filter",
  );
  click("Save paths and inspect filter");
  await screen.findByText("Filter inspected. Bind a rule to an event name.");
  expect(
    core.calls.findIndex(({ method }) => method === "config.patch"),
  ).toBeLessThan(
    core.calls.findIndex(({ method }) => method === "filters.inspect"),
  );
  click("Bind event");
  click("Generate filter copy");
  await screen.findByText(/Filter created/);
  expect(core.config.filters?.poe1?.bindings).toEqual([
    { blockId: "test-block", eventName: "drop-alert" },
  ]);

  click("Set up a target");
  enter("Name", "Hall doorway");
  enter("Target ID", "hallway");
  enter("Integration", "home-assistant");
  enter("Home Assistant endpoint", "https://home.example.test");
  enter("Access token", "mock-credential");
  click("Save target");
  await screen.findByRole("status");
  expect(core.config.targets[0]?.secrets?.token).toBe(
    "secret://targets/mock/v1",
  );
  expect(JSON.stringify(core.config)).not.toContain("mock-credential");

  click("Scenarios");
  click("Add pipeline");
  click("Save pipeline");
  await screen.findByText("Pipeline saved.");
  expect(core.config.pipelines[0]?.actions[0]?.target).toBe("hallway");
  expect(core.config.pipelines[0]?.trigger.name).toEqual(["drop-alert"]);
  click("Overview");
  click("Set up FilterLight");
  click("Finish setup");
  await waitFor(() => expect(core.config.ui?.wizardCompleted).toBe(true));
  expect(
    await screen.findByRole("heading", { name: "Overview" }),
  ).toBeDefined();
});

test("Home Assistant saves wait for the parent revision before showing target controls", async () => {
  const core = new MemoryCore();
  const page = () => (
    <Targets
      config={core.config}
      mode="LogOnly"
      targets={[]}
      manifests={[]}
      actions={{
        client: core,
        enabled: true,
        can: () => true,
        refresh: async () => core.config,
      }}
    />
  );
  const view = render(page());
  enter("Name", "Desk lights");
  enter("Target ID", "desk");
  enter("Integration", "home-assistant");
  enter("Home Assistant endpoint", "https://home.example.test");
  enter("Access token", "mock-credential");
  click("Save target");
  await screen.findByText("Target saved.");
  view.rerender(page());
  expect(screen.getByLabelText("Integration")).toHaveProperty(
    "value",
    "home-assistant",
  );
  expect(screen.getByLabelText("Target ID")).toHaveProperty("disabled", true);
  expect(screen.getByLabelText("Home Assistant endpoint")).toHaveProperty(
    "value",
    "https://home.example.test",
  );
  expect(screen.queryByText(/The saved revision changed/)).toBeNull();
  enter("Name", "New desk lights");
  click("Save target");
  await waitFor(() => expect(screen.queryByLabelText("Name")).toBeNull());
  expect(screen.queryByLabelText("Action")).toBeNull();
  view.rerender(page());
  expect(screen.getByText(/Send one action to New desk lights/)).toBeDefined();
});

test("invalid_pipeline_preserves_draft", async () => {
  const core = new MemoryCore(true);
  await setup(core);
  click("Scenarios");
  click(core.config.pipelines[0].name);
  click("Advanced JSON");
  enter("Pipeline JSON", '{"id":');
  click("Validate");
  const alert = await screen.findByRole("alert");
  expect(alert.textContent).toContain("The draft contains invalid JSON.");
  expect(screen.getByLabelText("Pipeline JSON")).toHaveProperty(
    "value",
    '{"id":',
  );
  expect(core.calls.some(({ method }) => method === "config.validate")).toBe(
    false,
  );

  enter(
    "Pipeline JSON",
    JSON.stringify({ ...core.config.pipelines[0], actions: "not-an-array" }),
  );
  click("Validate");
  expect(await screen.findByText("/actions")).toBeDefined();
});

test("revision_conflict_requires_refresh", async () => {
  const core = new MemoryCore(true);
  await setup(core);
  click("Scenarios");
  click(core.config.pipelines[0].name);
  click("Advanced JSON");
  const draft = JSON.stringify({
    ...core.config.pipelines[0],
    name: "Reviewed alert",
  });
  enter("Pipeline JSON", draft);
  core.conflictOnce = true;
  click("Save pipeline");
  await screen.findByText(/The saved configuration changed/);
  expect(screen.getByRole("button", { name: "Save pipeline" })).toHaveProperty(
    "disabled",
    true,
  );
  expect(screen.getByLabelText("Pipeline JSON")).toHaveProperty("value", draft);
  click("Refresh revision");
  await screen.findByText(/Your draft is still open/);
  expect(
    core.calls.filter(({ method }) => method === "config.patch"),
  ).toHaveLength(1);
  click("Save pipeline");
  await screen.findByText("Pipeline saved.");
  expect(core.config.pipelines[0]?.name).toBe("Reviewed alert");
});

test("refreshing a deleted target cannot turn an edit into a new target", async () => {
  const core = new MemoryCore(true);
  await setup(core);
  click("Devices");
  fireEvent.click(screen.getByRole("tab", { name: "Plugins" }));
  enter("Name", "Edited target");
  core.conflictOnce = true;
  click("Save target");
  await screen.findByText(/The saved configuration changed/);
  core.config = { ...core.config, targets: [], pipelines: [] };
  click("Refresh revision");
  await screen.findByText(
    "This target was removed. Select another target or choose Add target.",
  );
  expect(screen.getByRole("button", { name: "Save target" })).toHaveProperty(
    "disabled",
    true,
  );
  fireEvent.submit(screen.getByLabelText("Name"));
  expect(
    core.calls.filter(({ method }) => method === "config.patch"),
  ).toHaveLength(1);
  expect(core.config.targets).toEqual([]);
  expect(screen.getByLabelText("Name")).toHaveProperty(
    "value",
    "Edited target",
  );
});

test("secret_field_never_displays_saved_value", async () => {
  const core = new MemoryCore(true);
  await setup(core);
  click("Devices");
  fireEvent.click(screen.getByRole("tab", { name: "Plugins" }));
  const target = core.config.targets.find(
    ({ plugin }) => plugin === "home-assistant",
  );
  expect(target).toBeDefined();
  const list = screen.getByRole("region", { name: "Targets" });
  fireEvent.click(
    within(list).getByRole("button", {
      name: new RegExp(target?.name ?? "^missing$"),
    }),
  );
  expect(
    screen.getByLabelText("Replace access token (optional)"),
  ).toHaveProperty("value", "");
  expect(
    screen.getByText("Secret is stored in the credential store."),
  ).toBeDefined();
  expect(screen.getByRole("main").textContent).not.toContain("secret://");
});

test.each([
  {
    name: "Fixture Home Assistant",
    targetId: "ha-fixture",
    action: "miboxer_scene",
    label: "Smart Life scene entity",
    key: "entityId",
    value: "scene.desk_strip_flash",
  },
  {
    name: "Fixture Home Assistant",
    targetId: "ha-fixture",
    action: "miboxer_flash",
    label: "Home Assistant light entity",
    key: "entityId",
    value: "light.desk_strip",
  },
  {
    name: "Fixture MQTT",
    targetId: "mqtt-fixture",
    action: "miboxer_blink",
    label: "Zigbee2MQTT device name",
    key: "device",
    value: "desk_strip",
  },
])(
  "$action requires a destination and fresh confirmation",
  async ({ name, targetId, action, label, key, value }) => {
    const core = new MemoryCore(true);
    await setup(core);
    click("Devices");
    fireEvent.click(screen.getByRole("tab", { name: "Plugins" }));
    click(new RegExp(name));
    await screen.findAllByRole("option", { name: /MiBoxer/ });
    enter("Action", action);
    expect(screen.getByRole("button", { name: "Test Action" })).toHaveProperty(
      "disabled",
      true,
    );
    enter(label, `${value}_old`);
    click("Test Action");
    enter(label, value);
    expect(
      screen.queryByRole("button", { name: "Confirm Test Action" }),
    ).toBeNull();
    const sends = () =>
      core.calls.filter(({ method }) => method === "plugins.testAction");
    expect(sends()).toHaveLength(0);
    click("Test Action");
    click("Confirm Test Action");
    await waitFor(() =>
      expect(sends()).toEqual([
        {
          method: "plugins.testAction",
          params: {
            revision: core.config.revision,
            targetId,
            action,
            params: { [key]: value },
            confirmed: true,
          },
        },
      ]),
    );
  },
);

test("LED editor keeps local preview offline and confirms the current effect only", async () => {
  const core = new MemoryCore(true);
  await setup(core);
  click("Devices");
  fireEvent.click(screen.getByRole("tab", { name: "Plugins" }));
  click(/Fixture Home Assistant/);
  await screen.findByRole("option", { name: "LED flash" });
  enter("Action", "led_flash");
  const sent = () =>
    core.calls.filter((c) => c.method === "plugins.testAction");
  click("Preview");
  expect(sent()).toHaveLength(0);
  expect(
    screen.getByRole("button", { name: "Preview on light" }),
  ).toHaveProperty("disabled", true);
  enter("Light entity", "light.all");
  expect(
    screen.getByRole("button", { name: "Preview on light" }),
  ).toHaveProperty("disabled", true);
  enter("Light entity", "light.desk_strip");
  enter("Color", "#ff7800");
  enter("Brightness", "70");
  enter("Flash duration (ms)", "600");
  enter("Repeat count", "2");
  click("Preview on light");
  fireEvent.click(screen.getByLabelText("Restore previous state"));
  expect(screen.queryByRole("button", { name: "Confirm preview" })).toBeNull();
  expect(sent()).toHaveLength(0);
  click("Preview on light");
  click("Confirm preview");
  await waitFor(() =>
    expect(sent()).toEqual([
      {
        method: "plugins.testAction",
        params: {
          revision: core.config.revision,
          targetId: "ha-fixture",
          action: "led_flash",
          confirmed: true,
          params: {
            entityId: "light.desk_strip",
            rgb: [255, 120, 0],
            brightness: 70,
            flashMs: 600,
            repeatCount: 2,
            restore: false,
          },
        },
      },
    ]),
  );
});

test("a new LED pipeline replaces the example action and supports the longest sequence", async () => {
  const core = new MemoryCore(true);
  await setup(core);
  click("Scenarios");
  click("Add pipeline");
  click("Action");
  fireEvent.click(await screen.findByRole("button", { name: "Add LED flash" }));
  enter("Light entity", "light.desk_strip");
  click("Violet");
  enter("Flash duration (ms)", "3000");
  enter("Repeat count", "5");
  expect(screen.getByText(/27000 ms total/)).toBeDefined();
  click("Apply to pipeline");
  click("Save pipeline");
  await screen.findByText("Pipeline saved.");
  expect(core.config.pipelines.at(-1)?.actions).toEqual([
    {
      target: "ha-fixture",
      action: "led_flash",
      params: {
        entityId: "light.desk_strip",
        rgb: [170, 103, 255],
        brightness: 70,
        flashMs: 3000,
        repeatCount: 5,
        restore: true,
      },
    },
  ]);
});

test("LED pipeline edits round-trip with other actions intact in Log only", async () => {
  const core = new MemoryCore(true, "LogOnly");
  await setup(core);
  const before = core.config.pipelines[0].actions;
  click("Scenarios");
  click(core.config.pipelines[0].name);
  click("Action");
  fireEvent.click(await screen.findByRole("button", { name: "Add LED flash" }));
  enter("Light entity", "light.desk_strip");
  expect(
    screen.getByRole("button", { name: "Preview on light" }),
  ).toHaveProperty("disabled", true);
  enter("Color", "#00ff41");
  enter("Repeat count", "5");
  click("Apply to pipeline");
  click("Save pipeline");
  await screen.findByText("Pipeline saved.");
  const updated = core.config.pipelines[0].actions;
  expect(updated.slice(0, -1)).toEqual(before);
  expect(updated.at(-1)).toMatchObject({
    action: "led_flash",
    target: "ha-fixture",
    params: { rgb: [0, 255, 65], restore: true, repeatCount: 5 },
  });
  click(/Edit LED flash/);
  expect(screen.getByLabelText("Color")).toHaveProperty("value", "#00ff41");
  enter("Repeat count", "1");
  click("Apply to pipeline");
  click("Save pipeline");
  await waitFor(() =>
    expect(core.config.pipelines[0].actions.at(-1)?.params.repeatCount).toBe(1),
  );
  expect(core.config.pipelines[0].actions).toHaveLength(before.length + 1);
  expect(core.calls.some((c) => c.method === "plugins.testAction")).toBe(false);
});

test("paused_mode_cannot_silently_send_test", async () => {
  const core = new MemoryCore(true, "Paused");
  await setup(core);
  click("Settings");
  click("Diagnostics and activity");
  click("Test Event");
  click("Test Event");
  expect(
    await screen.findByText(
      "This test can send real actions. Switch to Live mode, then confirm the test.",
    ),
  ).toBeDefined();
  expect(core.calls.some(({ method }) => method === "pipeline.testEvent")).toBe(
    false,
  );
  expect(
    screen.queryByRole("button", { name: "Confirm Test Event" }),
  ).toBeNull();

  act(() => core.setView({ summary: { mode: "Live", state: "Healthy" } }));
  expect(core.calls.some(({ method }) => method === "pipeline.testEvent")).toBe(
    false,
  );
  click("Confirm Test Event");
  await screen.findAllByRole("button", { name: "Not observed" });
  const intent = screen.getByText("example-ha");
  const detail = intent.closest("details");
  if (!(detail instanceof HTMLElement)) throw new Error("Missing test intent");
  fireEvent.click(within(detail).getByRole("button", { name: "Not observed" }));
  await screen.findByText("Not observed feedback recorded.");
  expect(core.calls).toContainEqual({
    method: "tests.feedback",
    params: { runId: "run-test", intentId: "intent-2", observed: false },
  });
});

test("stored_feedback_follows_the_run_even_when_intent_ids_repeat", async () => {
  const client = new MemoryCore(true);
  const actions = {
    client,
    can: () => true,
    enabled: true,
    refresh: () => client.call("config.get", {}),
  };
  const trace = await client.call("runs.get", { runId: "example" });
  const saved = {
    ...trace,
    intents: trace.intents.map((intent) => ({ ...intent, observed: false })),
  };
  const view = render(<Trace trace={saved} actions={actions} test />);
  const button = () => screen.getAllByRole("button", { name: "Observed" })[0];
  expect(
    screen.getAllByRole("button", { name: "Not observed", pressed: true })[0],
  ).toBeDefined();
  fireEvent.click(button());
  await screen.findByText("Observed feedback recorded.");
  expect(button()?.getAttribute("aria-pressed")).toBe("true");
  const other = { ...trace, summary: { ...trace.summary, runId: "other" } };
  view.rerender(<Trace trace={other} actions={actions} test />);
  expect(button()?.getAttribute("aria-pressed")).toBe("false");
});

test("run_trace_explains_coalesced_and_failed_intents", async () => {
  const core = new MemoryCore(true);
  await setup(core);
  click("Settings");
  click("Diagnostics and activity");
  expect(
    await screen.findByText("7 events coalesced into one run."),
  ).toBeDefined();
  expect(screen.getByText("Failed")).toBeDefined();
  expect(
    screen.getByText(/This target repeatedly took too long to respond/),
  ).toBeDefined();
  expect(screen.getByText("Accepted")).toBeDefined();
  expect(screen.getByText("Cancelled")).toBeDefined();
});

test("fresh lighting setup selects a server explicitly and checks compatibility without sending commands", async () => {
  const core = new MemoryCore();
  await setup(core);
  click("Set up FilterLight");
  click("Set up lights");
  expect(core.calls.some((c) => c.method === "discovery.scan")).toBe(false);
  expect(screen.queryByLabelText("Access token")).toBeNull();
  click("Scan network");
  await screen.findByText("http://192.168.10.8:8123");
  expect(screen.queryByLabelText("Target ID")).toBeNull();
  expect(screen.getByRole("button", { name: "Scan again" })).toHaveProperty(
    "disabled",
    true,
  );
  click("Connect");
  expect(core.calls.some((c) => c.method === "ha.login")).toBe(false);
  click("Sign in with Home Assistant");
  await screen.findByText("Target saved.");
  expect(core.calls.find((c) => c.method === "ha.login")?.params).toEqual({
    url: "http://192.168.10.8:8123",
  });
  expect(core.calls.some((c) => c.method === "secrets.set")).toBe(false);
  expect(core.config.targets[0]?.secrets?.token).toBe(core.loginReference);
  await screen.findByText("MiBoxer Desk");
  expect(
    core.calls.find((c) => c.method === "plugins.discover")?.params,
  ).toEqual({ targetId: "ha", revision: core.config.revision });
  expect(
    screen.queryByRole("button", { name: /Edit LED · All rooms/ }),
  ).toBeNull();
  expect(screen.getByText(/Group · select/)).toBeDefined();
  click("Short flash · Table lamp");
  expect(screen.getByLabelText("Home Assistant light entity")).toHaveProperty(
    "value",
    "light.lamp",
  );
  click("Find lights");
  await screen.findByText("MiBoxer Desk");
  click("Use scene · Desk flash");
  expect(screen.getByLabelText("Smart Life scene entity")).toHaveProperty(
    "value",
    "scene.desk_flash",
  );
  click("Find lights");
  await screen.findByText("MiBoxer Desk");
  enter("Search by name or entity ID", "miboxer");
  expect(screen.queryByText("Table lamp")).toBeNull();
  click("Edit LED · MiBoxer Desk");
  enter("Light entity", "light.another");
  fireEvent.click(screen.getByLabelText("Restore previous state"));
  click("Find lights");
  await screen.findByText("MiBoxer Desk");
  click("Edit LED · MiBoxer Desk");
  expect(screen.getByLabelText("Light entity")).toHaveProperty(
    "value",
    "light.desk_strip",
  );
  expect(screen.getByLabelText("Restore previous state")).toHaveProperty(
    "checked",
    true,
  );
  expect(core.calls.some((c) => c.method === "plugins.testAction")).toBe(false);
});

test("discovery preserves manual setup when no server announces", async () => {
  const core = new MemoryCore();
  core.servers = [];
  await setup(core);
  click("Devices");
  fireEvent.click(screen.getByRole("tab", { name: "Plugins" }));
  enter("Integration", "home-assistant");
  enter("Home Assistant endpoint", "https://home.example.test");
  click("Scan network");
  await screen.findByText(/No servers found/);
  expect(screen.getByLabelText("Home Assistant endpoint")).toHaveProperty(
    "value",
    "https://home.example.test",
  );
});

test("pipeline picker handles unknown capabilities and unavailable restore without losing manual editing", async () => {
  const core = new MemoryCore(true);
  await setup(core);
  click("Scenarios");
  click("Add pipeline");
  click("Action");
  fireEvent.click(await screen.findByRole("button", { name: "Add LED flash" }));
  const row = {
    entityId: "light.desk_strip",
    name: "MiBoxer Desk",
    kind: "light",
    available: true,
    color: true,
    restore: false,
    flash: false,
  };
  core.inventory = {
    entities: [{ ...row, reason: "future" }],
    truncated: false,
  };
  click("Find lights");
  await screen.findByText("Compatibility unknown");
  expect(
    screen.queryByRole("button", { name: /Edit LED · MiBoxer/ }),
  ).toBeNull();
  core.inventory = {
    entities: [{ ...row, reason: "restore" }],
    truncated: true,
  };
  click("Refresh lights");
  await screen.findByText(/Previous state cannot be restored/);
  click("Edit LED · MiBoxer Desk");
  expect(screen.getByLabelText("Restore previous state")).toHaveProperty(
    "checked",
    false,
  );
  click("Apply to pipeline");
  click("Advanced JSON");
  expect(
    screen.getByLabelText<HTMLTextAreaElement>("Pipeline JSON").value,
  ).toContain("light.desk_strip");
  expect(core.calls.some((c) => c.method === "plugins.testAction")).toBe(false);
});
test("discovery is read only until confirmation and binds a single item in a shared rule", async () => {
  const core = new MemoryCore();
  core.gameDiscovery = discovered;
  await setup(core);
  click("Set up FilterLight");
  await screen.findByText("Loot.filter", { selector: "strong" });
  click("Use paths for Path of Exile 2");
  const game = discovered.games[0];
  expect(screen.getByLabelText("Original filter path")).toHaveProperty(
    "value",
    game?.filterPath,
  );
  expect(
    core.calls.some(
      ({ method }) => method === "config.patch" || method === "filters.inspect",
    ),
  ).toBe(false);
  click("Save paths and inspect filter");
  await screen.findByText("Divine Orb");
  enter("Match by", "item");
  enter("Item or class name", "Divine");
  expect(screen.getByRole("button", { name: "Bind event" })).toHaveProperty(
    "disabled",
    true,
  );
  click("Search rules");
  await screen.findByText("Divine Orb");
  expect(
    core.calls.filter(({ method }) => method === "filters.inspect").at(-1)
      ?.params,
  ).toEqual({
    game: "poe2",
    path: game?.filterPath,
    kind: "item",
    query: "Divine",
  });
  click(/Divine Orb/);
  click("Bind event");
  click("Generate filter copy");
  await screen.findByText(/Filter created/);
  expect(core.config.filters?.poe2?.bindings).toEqual([
    { blockId: "divine-only", eventName: "divine-orb" },
  ]);
  enter("Original filter path", "changed.filter");
  expect(
    screen.getByRole("button", { name: "Preview filter switch" }),
  ).toHaveProperty("disabled", true);
  enter("Original filter path", game?.filterPath ?? "");
  click("Save paths and inspect filter");
  await screen.findByText("Divine Orb");
  expect(core.config.filters?.poe2?.bindings[0]?.blockId).toBe("divine-only");
});

test("online selection requires a local choice and class suggestions explain broad matches", async () => {
  const core = new MemoryCore();
  core.gameDiscovery = {
    games: [
      { ...discovered.games[0], filterSelection: "online", filterPath: null },
    ],
  };
  core.rules = {
    ...rules,
    suggestions: [
      {
        ...rules.suggestions[0],
        kind: "class",
        value: "Currency",
        match: "contains",
        specificBlockId: undefined,
        suggestedEvent: "currency",
      },
    ],
  };
  await setup(core);
  click("Set up FilterLight");
  await screen.findByText(/saved selection is online/);
  enter(
    "Source filter for Path of Exile 2",
    discovered.games[0]?.filterPath ?? "",
  );
  click("Use paths for Path of Exile 2");
  click("Save paths and inspect filter");
  await screen.findByText("Currency");
  enter("Match by", "class");
  click("Search rules");
  await screen.findByText("Currency");
  click(/Currency/);
  expect(screen.getByText(/entire rule/)).toBeDefined();
  click("Bind event");
  click("Generate filter copy");
  await screen.findByText(/Filter created/);
  expect(core.config.filters?.poe2?.bindings).toEqual([
    { blockId: "test-block", eventName: "currency" },
  ]);
});

test("switching filters reuses reviewed exact matches and rejects changed snapshots", async () => {
  const core = new MemoryCore();
  const folder = "C:\\Test\\My Games\\Path of Exile";
  core.config.games = {
    poe1: { enabled: true, installPath: "C:\\Games\\PoE", myGamesPath: folder },
  };
  core.config.filters = {
    poe1: {
      source: { kind: "local", path: `${folder}\\Strict.filter` },
      generatedName: "FilterLight.filter",
      bindings: [
        { blockId: "divine", eventName: "gold" },
        { blockId: "alchemy", eventName: "green" },
      ],
    },
  };
  core.config.sounds = { poe1: { gold: { mode: "default" } } };
  const page = {
    blocks: [],
    importLines: [],
    sourceSha256: "A".repeat(64),
    coverage: ["divine", "alchemy"].map((id, i) => ({
      line: i + 1,
      blockId: id,
      kind: i ? "Hide" : "Show",
      category: "currency",
      tier: "s",
      classes: [],
      unique: false,
      conditions: [],
      memberCount: 1,
      audio: "builtin",
      audioKey: "builtin",
      reason: i ? "hidden" : "",
      earlier: [],
      members: [{ name: id, blockId: id, range: "1+", reason: "" }],
    })),
  };
  core.rules = page;
  await setup(core);
  click("Set up FilterLight");
  fireEvent.click(screen.getByLabelText("Automatically rebuild this copy"));
  fireEvent.click(
    screen.getByLabelText(/Repair missing or damaged gold audio/),
  );
  enter("Original filter path", `${folder}\\VeryStrict.filter`);
  fireEvent.click(
    screen.getByLabelText(/Inspect this local filter before replacing/),
  );
  click("Preview filter switch");
  await screen.findByText("Compare with previous filter");
  expect(core.config.filters?.poe1?.source.path).toBe(
    `${folder}\\Strict.filter`,
  );
  expect(core.calls.some((c) => c.method === "config.patch")).toBe(false);
  expect(core.config.filters?.poe1?.bindings).toHaveLength(2);
  click("Compare with previous filter");
  await screen.findByText(/1 of 2 exact rule matches/);
  expect(screen.getByText("Needs review: green")).toBeDefined();
  fireEvent.click(screen.getByLabelText(/Reuse these exact bindings/));
  click("Add matching bindings");
  expect(screen.getByLabelText("Remove gold binding")).toBeDefined();
  expect(screen.queryByLabelText("Remove green binding")).toBeNull();
  core.rules = { ...page, sourceSha256: "B".repeat(64) };
  click("Apply switch and generate copy");
  await screen.findByText(/This filter changed/);
  expect(core.calls.some((c) => c.method === "filters.generate")).toBe(false);
  expect(core.calls.some((c) => c.method === "config.patch")).toBe(false);
  expect(screen.getByText("Apply switch and generate copy")).toHaveProperty(
    "disabled",
    true,
  );
  click("Preview filter switch");
  await screen.findByText("Compare with previous filter");
  expect(screen.queryByLabelText("Remove gold binding")).toBeNull();
  click("Compare with previous filter");
  await screen.findByText(/1 of 2 exact rule matches/);
  fireEvent.click(screen.getByLabelText(/Reuse these exact bindings/));
  click("Add matching bindings");
  click("Apply switch and generate copy");
  await screen.findByText(/Filter created/);
  expect(core.config.filters?.poe1?.source.path).toBe(
    `${folder}\\VeryStrict.filter`,
  );
  expect(core.config.filters?.poe1?.regeneration).toBe("automatic");
  expect(core.config.sounds?.poe1?.gold.restoreMissing).toBe(false);
  expect(core.config.filters?.poe1?.bindings).toEqual([
    { blockId: "divine", eventName: "gold" },
  ]);
});

test("manual rule pages stay reachable when item search has no suggestions", async () => {
  const core = new MemoryCore();
  core.gameDiscovery = discovered;
  core.rules = { ...rules, suggestions: [], nextBlockOffset: 128 };
  await setup(core);
  click("Set up FilterLight");
  await screen.findByText("Loot.filter", { selector: "strong" });
  click("Use paths for Path of Exile 2");
  click("Save paths and inspect filter");
  await screen.findByText(/No matching suggestions/);
  expect(screen.getByRole("button", { name: "Bind event" })).toHaveProperty(
    "disabled",
    true,
  );
  core.rules = {
    ...rules,
    blocks: [{ line: 390, kind: "Show", blockId: "manual", bindable: true }],
    suggestions: [],
  };
  click("Next rules");
  await screen.findByText(/Line 390/);
  expect(
    core.calls.filter(({ method }) => method === "filters.inspect").at(-1)
      ?.params,
  ).toMatchObject({ blockOffset: 128 });
  core.rules = rules;
  click("Previous rules");
  await screen.findByText("Divine Orb");
  expect(
    core.calls.filter(({ method }) => method === "filters.inspect").at(-1)
      ?.params,
  ).toMatchObject({ blockOffset: 0 });
});

test("Devices opens scan-first setup and adds a second server with a distinct ID", async () => {
  const core = new MemoryCore();
  await setup(core);
  click("Devices");
  click("Connect devices");
  expect(screen.queryByLabelText("Target ID")).toBeNull();
  click("Enter address manually");
  enter("Address", "192.168.10.25");
  click("Review address");
  click("Sign in with Home Assistant");
  await screen.findByText("MiBoxer Desk");
  click("Add target");
  click("Enter address manually");
  enter("Address", "192.168.10.26");
  click("Review address");
  click("Sign in with Home Assistant");
  await screen.findByText("MiBoxer Desk");
  expect(core.config.targets.map((t) => t.id)).toEqual(["ha", "ha-2"]);
  expect(
    core.calls.filter((c) => c.method === "plugins.discover"),
  ).toHaveLength(2);
  expect(core.calls.some((c) => c.method === "plugins.testAction")).toBe(false);
});
test("Devices offers one network search and keeps saved connections untouched when returning from a scan", async () => {
  const core = new MemoryCore(true);
  await setup(core);
  const targets = structuredClone(core.config.targets);
  click("Devices");
  expect(screen.queryByText("Local service")).toBeNull();
  click("Connect devices");
  click("Scan network");
  await screen.findByText(core.servers[0]);
  click("Devices");
  expect(core.config.targets).toEqual(targets);
  expect(core.calls.filter((c) => c.method === "discovery.scan")).toEqual([
    { method: "discovery.scan", params: { service: "all" } },
  ]);
  expect(
    core.calls.some(
      (c) => c.method === "secrets.set" || c.method === "ha.login",
    ),
  ).toBe(false);
});

test("saved Home Assistant sign-in preserves identity, ordering, settings and pipeline bindings", async () => {
  const core = new MemoryCore(true);
  const targets = structuredClone(core.config.targets);
  const pipelines = structuredClone(core.config.pipelines);
  await setup(core);
  click("Devices");
  click("Sign in with Home Assistant");
  expect(core.calls.some((c) => c.method === "ha.login")).toBe(false);
  core.loginError = "cancelled";
  click("Sign in with Home Assistant");
  await screen.findByText("Sign-in cancelled. Try again with the same server.");
  expect(core.config.targets).toEqual(targets);
  core.loginError = undefined;
  click("Sign in with Home Assistant");
  await screen.findByText("MiBoxer Desk");
  expect(
    core.calls.filter((c) => c.method === "ha.login").map((c) => c.params),
  ).toEqual([{ url: targets[0].config.url }, { url: targets[0].config.url }]);
  targets[0].secrets = { token: core.loginReference };
  expect(core.config.targets).toEqual(targets);
  expect(core.config.pipelines).toEqual(pipelines);
  expect(
    core.calls.some(
      (c) => c.method === "secrets.set" || c.method === "plugins.testAction",
    ),
  ).toBe(false);
});

test("editing a saved server clears the token and signs in only at the confirmed new address", async () => {
  const core = new MemoryCore(true);
  await setup(core);
  click("Devices");
  fireEvent.click(screen.getByRole("tab", { name: "Plugins" }));
  enter("Replace access token (optional)", "discarded-value");
  enter("Home Assistant endpoint", "https://new.example.test/");
  expect(screen.getByLabelText("Access token")).toHaveProperty("value", "");
  click("Sign in with Home Assistant");
  expect(screen.getByText("https://new.example.test/")).toBeDefined();
  click("Back");
  expect(screen.getByLabelText("Home Assistant endpoint")).toHaveProperty(
    "value",
    "https://new.example.test/",
  );
  expect(screen.getByLabelText("Access token")).toHaveProperty("value", "");
  click("Sign in with Home Assistant");
  click("Sign in with Home Assistant");
  await screen.findByText("MiBoxer Desk");
  expect(core.calls.find((c) => c.method === "ha.login")?.params).toEqual({
    url: "https://new.example.test/",
  });
  expect(core.calls.some((c) => c.method === "secrets.set")).toBe(false);
  expect(core.config.targets[0]).toMatchObject({
    id: "ha-fixture",
    config: { url: "https://new.example.test/" },
    secrets: { token: core.loginReference },
  });
});

test("Studio shows four destinations, persists only the appearance locally and keeps game settings together", async () => {
  const core = new MemoryCore(true);
  const first = render(<App client={core} />);
  await screen.findByRole("button", { name: "All scenarios" });
  const navigation = screen.getByRole("navigation", {
    name: "Main navigation",
  });
  expect(
    within(navigation)
      .getAllByRole("button")
      .map((b) => b.textContent),
  ).toEqual(["Overview", "Scenarios", "Devices", "Settings"]);
  click("Settings");
  expect(
    await screen.findByLabelText("Game installation folder"),
  ).toBeDefined();
  click(/Porcelain/);
  expect(
    first.container.querySelector(".shell")?.getAttribute("data-theme"),
  ).toBe("porcelain");
  expect(core.calls.some((c) => c.method === "config.patch")).toBe(false);
  first.unmount();
  const second = render(<App client={core} />);
  expect(
    second.container.querySelector(".shell")?.getAttribute("data-theme"),
  ).toBe("porcelain");
  click("Settings");
  click(/Amethyst/);
  click("Notifications and timeouts");
  expect(await screen.findByText("Health and notifications")).toBeDefined();
  click("Diagnostics and activity");
  expect(await screen.findByText("Software updates")).toBeDefined();
  expect(screen.queryByRole("button", { name: /Porcelain/ })).toBeNull();
});

test("a scenario shortcut opens its editor and the rail returns to the list", async () => {
  const core = new MemoryCore(true);
  await setup(core);
  click(new RegExp(core.config.pipelines[0].name));
  expect(
    screen.getByRole("button", { name: /Continue to action/ }),
  ).toBeDefined();
  click("Scenarios");
  expect(screen.getByLabelText("Search pipelines")).toBeDefined();
  expect(screen.queryByLabelText("Pipeline name")).toBeNull();
});

test("a temporary theme reports unavailable browser storage and recovers on save", async () => {
  await setup(new MemoryCore(true));
  click("Settings");
  await screen.findByLabelText("Game installation folder");
  vi.stubGlobal("localStorage", {
    setItem() {
      throw new DOMException("Storage blocked");
    },
  });
  const warning =
    "Browser storage is unavailable. This theme applies until you close the page.";
  try {
    click(/Porcelain/);
    expect(screen.getByText(warning)).toBeDefined();
  } finally {
    vi.unstubAllGlobals();
  }
  click(/Amethyst/);
  expect(screen.queryByText(warning)).toBeNull();
});
