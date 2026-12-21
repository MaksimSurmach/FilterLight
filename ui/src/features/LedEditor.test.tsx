// @vitest-environment happy-dom
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import type { DiscoveredEntity, TargetConfig } from "../generated/contracts";
import { MemoryCore } from "../testing/memory-core";
import { LedEditor } from "./LedEditor";

afterEach(cleanup);

const ha: TargetConfig = {
  id: "ha-fixture",
  name: "Home Assistant",
  plugin: "home-assistant",
  config: { url: "http://192.168.10.8:8123" },
};

const light: DiscoveredEntity = {
  entityId: "light.desk_lamp",
  name: "Desk lamp",
  kind: "light",
  available: true,
  power: true,
  brightness: true,
  transition: true,
  color: false,
  restore: true,
  flash: false,
  reason: "ready",
};

function actionsFor(core: MemoryCore) {
  return {
    client: core,
    can: () => true,
    enabled: true,
    refresh: () => core.call("config.get", {}),
  };
}

function click(name: string | RegExp) {
  fireEvent.click(screen.getByRole("button", { name }));
}

test("dimmable fades omit RGB and keep previews local until confirmed", async () => {
  const core = new MemoryCore(true);
  const actions = actionsFor(core);
  const onApply = vi.fn();
  render(
    <LedEditor
      targets={[ha]}
      revision={core.config.revision}
      mode="Live"
      selectedLight={light}
      actions={actions}
      onApply={onApply}
    />,
  );
  click(/Breathe/);
  expect(screen.queryByLabelText("Color")).toBeNull();
  expect(screen.getByLabelText("Restore previous state")).toHaveProperty(
    "checked",
    true,
  );
  expect(screen.getByText("2000 ms total")).toBeDefined();
  click("Preview");
  click("Preview on light");
  const sent = () =>
    core.calls.filter((call) => call.method === "plugins.testAction");
  expect(sent()).toHaveLength(0);
  click("Confirm preview");
  const params = {
    preset: "breathe",
    entityId: light.entityId,
    brightness: 70,
    flashMs: 500,
    repeatCount: 2,
    restore: true,
  };
  await waitFor(() =>
    expect(sent()).toEqual([
      {
        method: "plugins.testAction",
        params: {
          revision: core.config.revision,
          targetId: ha.id,
          action: "led_flash",
          confirmed: true,
          params,
        },
      },
    ]),
  );
  click("Apply to pipeline");
  expect(onApply).toHaveBeenCalledWith({
    target: ha.id,
    action: "led_flash",
    params,
  });
});

test("a switch offers power presets with a single-step toggle and default restoration", () => {
  const core = new MemoryCore(true, "LogOnly");
  const onApply = vi.fn();
  render(
    <LedEditor
      targets={[ha]}
      revision={core.config.revision}
      mode="LogOnly"
      actions={actionsFor(core)}
      selectedLight={{
        ...light,
        kind: "switch",
        entityId: "switch.desk",
        brightness: false,
        transition: false,
      }}
      onApply={onApply}
    />,
  );
  expect(screen.getByRole("button", { name: /Flash/ })).toHaveProperty(
    "disabled",
    true,
  );
  expect(
    screen.getByRole("button", { name: /Pulse/, pressed: true }),
  ).toBeDefined();
  click(/Toggle/);
  expect(screen.queryByLabelText("Brightness")).toBeNull();
  expect(screen.queryByLabelText("Repeat count")).toBeNull();
  expect(
    screen.getByRole("button", { name: "Preview on light" }),
  ).toHaveProperty("disabled", true);
  click("Apply to pipeline");
  expect(onApply).toHaveBeenCalledWith({
    target: ha.id,
    action: "led_flash",
    params: {
      entityId: "switch.desk",
      preset: "toggle",
      flashMs: 500,
      repeatCount: 1,
      restore: true,
    },
  });
});

test("WLED effects require no entity, preserve event colors, and invalidate stale confirmation", () => {
  const core = new MemoryCore(true);
  const target: TargetConfig = {
    id: "local-strip",
    name: "Desk strip",
    plugin: "wled",
    config: { address: "192.168.10.9" },
  };
  const revision = core.config.revision;
  const actions = actionsFor(core);
  const onApply = vi.fn();
  const rgbByEvent = { currency: [241, 161, 17] };
  const initial = {
    target: target.id,
    action: "led_flash",
    params: { rgbByEvent, rgb: [100, 150, 200], brightness: 70, flashMs: 500 },
  };
  const editor = (version: number) => (
    <LedEditor
      targets={[target]}
      revision={version}
      initial={initial}
      mode="Live"
      actions={actions}
      onApply={onApply}
    />
  );
  const view = render(editor(revision));
  expect(screen.queryByLabelText("Light entity")).toBeNull();
  click("Preview on light");
  expect(screen.getByRole("button", { name: "Confirm preview" })).toBeDefined();
  view.rerender(editor(revision + 1));
  expect(screen.queryByRole("button", { name: "Confirm preview" })).toBeNull();
  click("Apply to pipeline");
  expect(onApply).toHaveBeenCalledWith({
    ...initial,
    params: { ...initial.params, repeatCount: 1, restore: true },
  });
  expect(core.calls.some(({ method }) => method === "plugins.testAction")).toBe(
    false,
  );
});
