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
import { StudioPresets } from "./StudioPresets";

afterEach(cleanup);

test("the preset editor has its own full row on a clean profile", () => {
  const core = new MemoryCore();
  const { container } = render(
    <StudioPresets config={core.config} actions={actionsFor(core)} />,
  );
  const editor = container.querySelector(".studio-presets > .led-editor");
  expect(editor).toBeTruthy();
  expect(editor?.closest(".panel-body")).toBeNull();
  expect(core.calls).toHaveLength(0);
});

test("the device library saves a color without a target and can reuse only its RGB", async () => {
  const core = new MemoryCore(true);
  const actions = actionsFor(core);
  const { unmount } = render(
    <StudioPresets config={core.config} actions={actions} />,
  );
  expect(screen.queryByText("Preview on light")).toBeNull();
  fireEvent.click(screen.getByLabelText("Set color"));
  click(/Chase Moving/);
  expect(screen.getByLabelText("Color")).toBeDefined();
  expect(screen.queryByLabelText("Set color")).toBeNull();
  click("Colors");
  fireEvent.change(screen.getByLabelText("HEX color"), {
    target: { value: "146ADA" },
  });
  fireEvent.change(screen.getByLabelText("Preset name"), {
    target: { value: "Azure" },
  });
  click("Save preset");
  await screen.findByRole("option", { name: "Azure" });
  expect(core.config.ui?.lightPresets?.[0]).toMatchObject({
    name: "Azure",
    preset: "steady",
    color: "#146ada",
  });
  unmount();
  const onApply = vi.fn();
  render(
    <LedEditor
      targets={[ha]}
      revision={core.config.revision}
      mode="Live"
      actions={actions}
      selectedLight={{ ...light, color: true }}
      onApply={onApply}
    />,
  );
  click(/Breathe/);
  click("My presets");
  fireEvent.change(await screen.findByLabelText("Saved preset"), {
    target: { value: "Azure" },
  });
  click("Use color only");
  click("Apply to pipeline");
  expect(onApply).toHaveBeenCalledWith(
    expect.objectContaining({
      params: expect.objectContaining({
        preset: "breathe",
        rgb: [20, 106, 218],
      }),
    }),
  );
  expect(core.calls.some((c) => c.method === "plugins.testAction")).toBe(false);
});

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

test("user presets copy effect settings only and survive rename, duplication and removal", async () => {
  const core = new MemoryCore(true);
  const onApply = vi.fn();
  render(
    <LedEditor
      targets={[
        {
          id: "strip",
          name: "Strip",
          plugin: "wled",
          config: { address: "192.168.10.8" },
        },
      ]}
      mode="LogOnly"
      revision={core.config.revision}
      actions={actionsFor(core)}
      onApply={onApply}
    />,
  );
  click(/Chase Moving/);
  fireEvent.change(screen.getByLabelText("Chase speed"), {
    target: { value: "201" },
  });
  click("My presets");
  const name = await screen.findByLabelText("Preset name");
  const enter = (value: string) =>
    fireEvent.change(name, { target: { value } });
  const select = (value: string) =>
    fireEvent.change(screen.getByLabelText("Saved preset"), {
      target: { value },
    });
  enter("Rare");
  click("Save preset");
  await screen.findByRole("option", { name: "Rare" });
  expect(core.config.ui?.lightPresets?.[0]).toMatchObject({
    name: "Rare",
    preset: "chase",
    speed: 201,
  });
  expect(core.config.ui?.lightPresets?.[0]).not.toHaveProperty("entityId");
  select("Rare");
  enter("Second");
  click("Duplicate preset");
  await screen.findByRole("option", { name: "Second" });
  select("Second");
  enter("Third");
  click("Rename preset");
  await screen.findByRole("option", { name: "Third" });
  select("Third");
  vi.stubGlobal("confirm", () => true);
  click("Delete preset");
  await screen.findByText("Preset deleted.");
  vi.unstubAllGlobals();
  click("Triple flash");
  select("Rare");
  click("Apply preset");
  click("Apply to pipeline");
  expect(onApply).toHaveBeenCalledWith(
    expect.objectContaining({
      params: expect.objectContaining({
        preset: "chase",
        speed: 201,
        repeatCount: 1,
      }),
    }),
  );
  expect(core.calls.some((c) => c.method === "plugins.testAction")).toBe(false);
});
