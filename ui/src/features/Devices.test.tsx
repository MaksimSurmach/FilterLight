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
test("local announcements never change saved addresses or send credentials", async () => {
  const core = new MemoryCore(true);
  const saved = structuredClone(core.config.targets);
  show(core);
  click("Search local network");
  await screen.findByText(core.servers[0]);
  core.servers = ["http://192.168.10.11:8123"];
  click("Search local network");
  await screen.findByText(core.servers[0]);
  expect(screen.getByText(/No longer listed by this source/)).toBeTruthy();
  expect(core.config.targets).toEqual(saved);
  expect(core.calls.map((c) => c.method)).toEqual([
    "discovery.scan",
    "discovery.scan",
  ]);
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
