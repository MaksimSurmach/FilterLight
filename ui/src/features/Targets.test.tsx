// @vitest-environment happy-dom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, test } from "vitest";
import { MemoryCore } from "../testing/memory-core";
import { Targets } from "./Targets";

afterEach(cleanup);

function setup(lighting = false) {
  const core = new MemoryCore();
  render(
    <Targets
      lighting={lighting}
      config={core.config}
      mode="LogOnly"
      targets={[]}
      manifests={[]}
      actions={{
        client: core,
        can: () => true,
        enabled: true,
        refresh: () => core.call("config.get", {}),
      }}
    />,
  );
  return core;
}

function click(name: string) {
  fireEvent.click(screen.getByRole("button", { name }));
}

test("WLED asks for a local address and saves only an explicitly selected controller", async () => {
  const core = setup();
  fireEvent.change(screen.getByLabelText("Integration"), {
    target: { value: "wled" },
  });
  fireEvent.change(screen.getByLabelText("Name"), {
    target: { value: "Desk strip" },
  });
  fireEvent.change(screen.getByLabelText("Target ID"), {
    target: { value: "desk-strip" },
  });
  click("Find WLED");
  await screen.findByText("http://192.168.10.9:80");
  expect(screen.getByLabelText("WLED IPv4 address")).toHaveProperty(
    "value",
    "",
  );
  expect(screen.queryByLabelText("Access token")).toBeNull();
  expect(core.calls).toEqual([
    { method: "discovery.scan", params: { service: "wled" } },
  ]);
  click("Use address");
  expect(screen.getByLabelText("WLED IPv4 address")).toHaveProperty(
    "value",
    "192.168.10.9",
  );
  click("Save target");
  await screen.findByText("Target saved.");
  expect(core.config.targets).toEqual([
    {
      id: "desk-strip",
      name: "Desk strip",
      plugin: "wled",
      config: { address: "192.168.10.9" },
    },
  ]);
  expect(
    core.calls.some(
      ({ method }) =>
        method === "secrets.set" || method === "plugins.testAction",
    ),
  ).toBe(false);
});

test("Hue discovery gives bridge setup guidance and leaves the Home Assistant endpoint alone", async () => {
  const core = setup(true);
  fireEvent.click(screen.getByText("Set up a Philips Hue bridge"));
  click("Find Hue bridges");
  await screen.findByText("http://192.168.10.10:80");
  expect(
    screen.getByText(/Add the bridge in Home Assistant and look/),
  ).toBeDefined();
  expect(screen.getByLabelText("Home Assistant endpoint")).toHaveProperty(
    "value",
    "",
  );
  expect(screen.queryByRole("button", { name: "Use address" })).toBeNull();
  expect(core.calls).toEqual([
    { method: "discovery.scan", params: { service: "hue" } },
  ]);
});

test("guided setup saves the first bound alert directly without a live command", async () => {
  const core = new MemoryCore(true);
  core.config.pipelines = [];
  render(
    <Targets
      lighting
      config={core.config}
      mode="Live"
      targets={[]}
      manifests={await core.call("plugins.list", {})}
      actions={{
        client: core,
        can: () => true,
        enabled: true,
        refresh: async () => core.config,
      }}
    />,
  );
  click("Find lights");
  await screen.findByText("MiBoxer Desk");
  click("Edit LED · MiBoxer Desk");
  click("Apply to pipeline");
  click("Save and enable");
  await screen.findByText(/Alert saved/);
  expect(core.config.pipelines).toMatchObject([
    {
      enabled: true,
      trigger: { game: "poe1", type: "drop", name: [expect.any(String)] },
      actions: [
        {
          target: "ha-fixture",
          action: "led_flash",
          params: { entityId: "light.desk_strip" },
        },
      ],
    },
  ]);
  expect(core.calls.some((c) => c.method === "plugins.testAction")).toBe(false);
});
