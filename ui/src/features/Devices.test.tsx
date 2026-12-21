// @vitest-environment happy-dom
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import type { ComponentProps } from "react";
import { afterEach, expect, test, vi } from "vitest";
import { RpcError } from "../api/contracts";
import type { HealthState } from "../generated/contracts";
import { renderCode } from "../shared/messages/catalog";
import { MemoryCore } from "../testing/memory-core";
import { Devices } from "./Devices";
import { deviceHealth } from "./DevicesHealth";

afterEach(cleanup);
function show(
  core: MemoryCore,
  props: Partial<ComponentProps<typeof Devices>> = {},
) {
  const view = core.getConnection().view;
  if (!view) throw Error("Fixture not ready");
  const open = vi.fn();
  render(
    <Devices
      view={view}
      config={core.config}
      manifests={[]}
      openPipelines={open}
      connect={vi.fn()}
      openTargets={vi.fn()}
      actions={{
        client: core,
        can: () => true,
        enabled: true,
        refresh: async () => core.config,
      }}
      {...props}
    />,
  );
  return open;
}
function row(name: string) {
  return within(screen.getByRole("listitem", { name })).getByRole("button");
}
function inspector() {
  return within(screen.getByRole("region", { name: "Selected device" }));
}
function click(name: string, device?: string) {
  if (device) fireEvent.click(row(device));
  fireEvent.click(
    (device ? inspector() : screen).getByRole("button", { name }),
  );
}
function setHealth(
  core: MemoryCore,
  targetId: string,
  state: HealthState,
  checkedAt?: string,
) {
  core.setView({
    targets: [
      {
        targetId,
        pluginId: "home-assistant",
        health: {
          state,
          checkedAt,
          evidence: "ActiveProbe",
          subject: { kind: "Target", targetId },
          consecutiveFailures: 0,
          consecutiveSuccesses: 0,
          problems: [],
        },
      },
    ],
  });
}
test("explicit searches keep identical names separate by source and isolate a failed server", async () => {
  const core = new MemoryCore(true);
  core.config.targets.push({
    ...core.config.targets[0],
    id: "second",
    name: "Second server",
  });
  show(core);
  expect(core.calls).toHaveLength(0);
  click("Search again");
  await waitFor(() =>
    expect(screen.getAllByText("MiBoxer Desk")).toHaveLength(2),
  );
  const call = vi
    .spyOn(core, "call")
    .mockRejectedValueOnce(new RpcError("rpc.busy"));
  click("Search again");
  await screen.findByText(/Search failed/);
  expect(screen.getAllByText("MiBoxer Desk")).toHaveLength(1);
  click("Ignore", "MiBoxer Desk");
  expect(screen.queryByText("MiBoxer Desk")).toBeNull();
  fireEvent.click(screen.getByLabelText("Show ignored"));
  click("Undo ignore", "MiBoxer Desk");
  call.mockRestore();
  core.inventory = { entities: [], truncated: false };
  click("Search again");
  await screen.findByText(/No longer listed by this source/);
  expect(screen.queryByText("MiBoxer Desk")).toBeNull();
});
test("network scanning is available only through the connection wizard", () => {
  const core = new MemoryCore(true);
  show(core);
  expect(screen.queryByText("Search local network")).toBeNull();
  click("Connect devices");
  expect(core.calls).toEqual([]);
});
test("one device starts an editable disabled alert without live dispatch", async () => {
  const core = new MemoryCore(true);
  const open = show(core);
  click("Search again");
  await screen.findByText("MiBoxer Desk");
  click("Test or create alert", "MiBoxer Desk");
  click("Triple flash");
  click("Apply to pipeline");
  click("Create disabled pipeline");
  await waitFor(() => expect(open).toHaveBeenCalledOnce());
  expect(core.config.pipelines.at(-1)).toMatchObject({
    enabled: false,
    actions: [
      {
        target: "ha-fixture",
        params: { entityId: "light.desk_strip", repeatCount: 3 },
      },
    ],
  });
  expect(core.calls.some((c) => c.method === "plugins.testAction")).toBe(false);
});
test.each(["script", "scene", "automation", "input_boolean"])(
  "a discovered %s requires review to enable the entire automation",
  async (kind) => {
    const core = new MemoryCore(true);
    const entityId = `${kind}.desk_flash`;
    core.inventory = {
      truncated: false,
      entities: [
        {
          kind,
          entityId,
          reason: kind,
          available: true,
          name: "Desk flash",
          color: false,
          restore: false,
          flash: false,
        },
      ],
    };
    const open = show(core);
    click("Search again");
    await screen.findByText("Desk flash");
    click("Create alert", "Desk flash");
    expect(
      screen.getByRole("button", { name: "Save and enable" }),
    ).toHaveProperty("disabled", true);
    fireEvent.click(
      screen.getByLabelText("I reviewed the actions in Home Assistant"),
    );
    click("Save and enable");
    await waitFor(() => expect(open).toHaveBeenCalledOnce());
    expect(core.config.pipelines.at(-1)?.actions).toEqual([
      {
        target: "ha-fixture",
        action: kind === "scene" ? "miboxer_scene" : "call_service",
        params:
          kind === "scene"
            ? { entityId }
            : kind === "automation"
              ? {
                  domain: kind,
                  service: "trigger",
                  entityId,
                  data: { skip_condition: false },
                }
              : { domain: kind, service: "turn_on", entityId },
      },
    ]);
    expect(core.calls.some((c) => c.method === "plugins.testAction")).toBe(
      false,
    );
  },
);
test("WLED capabilities gate effects and refresh without dispatch", async () => {
  const core = new MemoryCore(true);
  core.config.targets = [
    {
      ...core.config.targets[0],
      plugin: "wled",
      id: "strip",
      name: "Strip",
      config: { address: "192.168.10.11" },
      secrets: {},
    },
  ];
  const wled = { segments: 2, restore: false, chase: false };
  core.inventory = { truncated: false, entities: [], wled };
  show(core);
  click("Search again");
  await screen.findByText(/Effects blocked/);
  expect(screen.queryByText("Test or create alert")).toBeNull();
  core.inventory = {
    truncated: false,
    entities: [],
    wled: { ...wled, segments: 1, restore: true },
  };
  click("Search again");
  await screen.findByText(/Restore available/);
  click("Test or create alert", "Strip");
  expect(screen.queryByText("Chase")).toBeNull();
  expect(core.calls.every((c) => c.method === "plugins.discover")).toBe(true);
});
test("native flash uses one light and never adds unsupported restore parameters", async () => {
  const core = new MemoryCore(true);
  const open = show(core);
  click("Search again");
  await screen.findByText("Table lamp");
  click("Create native flash alert", "Table lamp");
  click("Create disabled pipeline");
  await waitFor(() => expect(open).toHaveBeenCalledOnce());
  expect(core.config.pipelines.at(-1)?.actions).toEqual([
    {
      target: "ha-fixture",
      action: "miboxer_flash",
      params: { entityId: "light.lamp" },
    },
  ]);
});
test("a fade recipe requires color, transition and restoration support", async () => {
  const core = new MemoryCore(true);
  const open = show(core);
  click("Search again");
  await screen.findByText("Table lamp");
  click("Test or create alert", "Table lamp");
  expect(screen.queryByText("Violet fade")).toBeNull();
  click("Test or create alert", "MiBoxer Desk");
  click("Violet fade");
  click("Apply to pipeline");
  click("Create disabled pipeline");
  await waitFor(() => expect(open).toHaveBeenCalledOnce());
  expect(core.config.pipelines.at(-1)?.actions[0].params).toMatchObject({
    preset: "breathe",
    restore: true,
    repeatCount: 2,
    flashMs: 1000,
    rgb: [170, 103, 255],
  });
});

test("temporary registry details are searchable and REST fallback clears stale metadata", async () => {
  const core = new MemoryCore(true);
  const saved = structuredClone(core.config);
  const initial = await core.call("plugins.discover", {
    targetId: "ha-fixture",
    revision: core.config.revision,
  });
  core.inventory = {
    ...initial,
    entities: initial.entities.map((item) => ({
      ...item,
      area: "Office",
      manufacturer: "Vendor",
      model: "RGB42",
      deviceName: "Backlight",
    })),
  };
  show(core);
  click("Search again");
  await screen.findByText("MiBoxer Desk");
  fireEvent.click(row("MiBoxer Desk"));
  inspector().getByText(/Office · Backlight · Vendor · RGB42/);
  fireEvent.change(screen.getByLabelText("Find a device"), {
    target: { value: "rgb42" },
  });
  expect(row("MiBoxer Desk")).toBeTruthy();
  core.inventory = { ...initial, registryUnavailable: true };
  click("Search again");
  await screen.findByText(/Device details unavailable/);
  expect(screen.queryByRole("listitem", { name: "MiBoxer Desk" })).toBeNull();
  expect(inspector().getByText("MiBoxer Desk")).toBeTruthy();
  expect(inspector().queryByText(/RGB42/)).toBeNull();
  expect(core.config).toEqual(saved);
});

test("rows show connection health with its latest check and never invent one", () => {
  const core = new MemoryCore(true);
  core.config.targets[2].enabled = false;
  setHealth(core, "ha-fixture", "Healthy", "2026-12-20T12:36:27.381Z");
  show(core);
  const checked = row("Fixture Home Assistant");
  expect(checked.textContent).toContain("Healthy");
  expect(checked.querySelector("time")?.dateTime).toBe(
    "2026-12-20T12:36:27.381Z",
  );
  expect(row("Fixture Webhook").textContent).toContain("Unchecked");
  expect(row("Fixture Webhook").querySelector("time")).toBeNull();
  expect(row("Fixture MQTT").textContent).toContain("Disabled");
  fireEvent.click(row("Fixture Webhook"));
  expect(inspector().getByText("Never")).toBeTruthy();
});
test("a connection that fails after a search overrides the listed availability", () => {
  const target = new MemoryCore(true).config.targets[0];
  const listed = { available: true, checkedAt: "2026-12-20T12:00:00Z" };
  const core = new MemoryCore(true);
  const health = (state: HealthState, checkedAt?: string) => {
    setHealth(core, target.id, state, checkedAt);
    return deviceHealth(
      { target, listed },
      core.getConnection().view?.targets ?? [],
    );
  };
  const available = { state: "Available", checkedAt: listed.checkedAt };
  expect(health("Healthy", "2026-12-20T12:01:00Z")).toEqual(available);
  expect(health("Unavailable", "2026-12-20T11:59:00Z")).toEqual(available);
  expect(health("Unavailable", "2026-12-20T12:01:00Z")).toEqual({
    state: "Unavailable",
    checkedAt: "2026-12-20T12:01:00Z",
  });
  expect(health("Blocked").state).toBe("Blocked");
  expect(deviceHealth({ target: { ...target, enabled: false } }, [])).toEqual({
    state: "Disabled",
  });
});
test("health checks request one or all targets and report failures without dispatching actions", async () => {
  const core = new MemoryCore(true);
  show(core);
  click("Test connection", "Fixture Webhook");
  await inspector().findByText("Health check requested.");
  click("Check health");
  await waitFor(() => expect(core.calls).toHaveLength(2));
  expect(core.calls).toEqual([
    {
      method: "health.check",
      params: { subject: { kind: "Target", targetId: "hook-fixture" } },
    },
    { method: "health.checkAll", params: {} },
  ]);
  vi.spyOn(core, "call").mockRejectedValueOnce(new RpcError("rpc.busy"));
  await waitFor(() =>
    expect(
      inspector().getByRole("button", { name: "Test connection" }),
    ).toHaveProperty("disabled", false),
  );
  click("Test connection");
  const alert = await inspector().findByRole("alert");
  expect(alert.textContent).toBe(`Warning${renderCode("rpc.busy", {}).text}`);
});
test("the inspector lists only pipelines using the selected device and opens the chosen one", async () => {
  const core = new MemoryCore(true);
  core.config.pipelines.push({
    ...core.config.pipelines[0],
    id: "desk",
    name: "Desk glow",
    enabled: false,
    actions: [
      {
        target: "ha-fixture",
        action: "led_flash",
        params: { entityId: "light.desk_strip" },
      },
    ],
  });
  const open = show(core);
  click("Search again");
  await screen.findByText("Table lamp");
  fireEvent.click(row("Table lamp"));
  expect(inspector().getByText("No scenarios use this device.")).toBeTruthy();
  fireEvent.click(row("Fixture Home Assistant"));
  expect(inspector().getByText("Report fixture drops")).toBeTruthy();
  fireEvent.click(row("MiBoxer Desk"));
  expect(inspector().queryByText("Report fixture drops")).toBeNull();
  fireEvent.click(inspector().getByRole("button", { name: /Desk glow/ }));
  expect(open).toHaveBeenCalledExactlyOnceWith("desk");
});
test("filtering the list keeps the selected device and its open editor", async () => {
  const core = new MemoryCore(true);
  show(core);
  click("Search again");
  await screen.findByText("MiBoxer Desk");
  click("Test or create alert", "MiBoxer Desk");
  fireEvent.change(screen.getByLabelText("Find a device"), {
    target: { value: "webhook" },
  });
  expect(screen.queryByRole("listitem", { name: "MiBoxer Desk" })).toBeNull();
  expect(
    inspector().getByRole("button", { name: "Apply to pipeline" }),
  ).toBeTruthy();
});
test("tabs follow the keyboard, guide plugin setup and keep drafts mounted", async () => {
  const core = new MemoryCore(true);
  const manifests = await core.call("plugins.list", {});
  show(core, {
    manifests,
    plugins: <input aria-label="Target draft" />,
    presets: <p>Preset library</p>,
  });
  const tab = (name: string) => screen.getByRole("tab", { name });
  click("Manage targets");
  expect(tab("Plugins").getAttribute("aria-selected")).toBe("true");
  expect(document.activeElement).toBe(tab("Plugins"));
  expect(
    screen.getByRole("listitem", { name: "Home Assistant" }).textContent,
  ).toMatch(/Saved connections: 1.*Your password stays with Home Assistant/);
  fireEvent.change(screen.getByLabelText("Target draft"), {
    target: { value: "draft" },
  });
  fireEvent.keyDown(tab("Plugins"), { key: "ArrowRight" });
  expect(document.activeElement).toBe(tab("Presets"));
  expect(screen.getByText("Preset library")).toBeTruthy();
  fireEvent.keyDown(tab("Presets"), { key: "ArrowRight" });
  expect(tab("Connected").getAttribute("aria-selected")).toBe("true");
  fireEvent.click(tab("Plugins"));
  expect(screen.getByLabelText("Target draft")).toHaveProperty(
    "value",
    "draft",
  );
});
test("without optional content the presets tab is absent and targets open in Settings", () => {
  const core = new MemoryCore(true);
  const openTargets = vi.fn();
  show(core, { openTargets });
  expect(screen.queryByRole("tab", { name: "Presets" })).toBeNull();
  click("Manage targets");
  fireEvent.click(screen.getByRole("tab", { name: "Plugins" }));
  expect(screen.getByText("The plugin list is not available.")).toBeTruthy();
  click("Manage targets");
  expect(openTargets).toHaveBeenCalledTimes(2);
});
