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
import { Devices } from "./Devices";

afterEach(cleanup);
function show(core: MemoryCore) {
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
    />,
  );
  return open;
}
function click(name: string, item?: string) {
  const el = item
    ? within(screen.getByRole("listitem", { name: item }))
    : screen;
  fireEvent.click(el.getByRole("button", { name }));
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
  await screen.findAllByText("Office · Backlight · Vendor · RGB42");
  fireEvent.change(screen.getByLabelText("Find a device"), {
    target: { value: "rgb42" },
  });
  expect(screen.getByText("MiBoxer Desk")).toBeTruthy();
  core.inventory = { ...initial, registryUnavailable: true };
  click("Search again");
  await screen.findByText(/Device details unavailable/);
  expect(screen.queryByText("MiBoxer Desk")).toBeNull();
  expect(core.config).toEqual(saved);
});
