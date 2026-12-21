// @vitest-environment happy-dom
import {
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { afterEach, expect, test } from "vitest";
import { RpcError } from "../api/contracts";
import { MemoryCore } from "../testing/memory-core";
import { Pipelines } from "./Pipelines";
import {
  exportProfile,
  lootColorProfile,
  readProfile,
} from "./pipeline-profile";

afterEach(cleanup);

async function setup(core: MemoryCore) {
  const manifests = await core.call("plugins.list", {});
  render(
    <Pipelines
      config={core.config}
      manifests={manifests}
      mode="Live"
      actions={{
        client: core,
        enabled: true,
        can: () => true,
        refresh: async () => core.config,
      }}
    />,
  );
  fireEvent.click(screen.getByText("Profiles"));
}

function button(name: string) {
  return screen.getByRole<HTMLButtonElement>("button", { name });
}

function enter(label: string, value: string) {
  fireEvent.change(screen.getByLabelText(label), { target: { value } });
}

test("sharing multiple pipelines keeps portable rules and excludes connection and action-local data", async () => {
  const core = new MemoryCore(true);
  const original = core.config.pipelines[0];
  original.branchIf = { "context.isHideout": true };
  original.actions[1].onElse = true;
  original.actions[0].params.data = {
    nested: { authorization: "private-token-value" },
  };
  const [loot] = lootColorProfile("poe2", "home-assistant").pipelines;
  loot.actions[0].target = "ha-fixture";
  loot.actions[0].params.entityId = "light.private_room";
  core.config.pipelines.push(loot);

  await setup(core);
  fireEvent.click(button("Share profile"));
  const share = within(
    screen.getByRole("region", { name: "Share an automation profile" }),
  );
  fireEvent.click(share.getByRole("checkbox", { name: "Loot light colors" }));
  enter("Profile name", "Game room alerts");
  fireEvent.click(button("View share code"));
  const code = (
    await share.findByLabelText<HTMLTextAreaElement>("Shareable profile JSON")
  ).value;
  fireEvent.click(button("Select JSON"));
  const output = share.getByLabelText<HTMLTextAreaElement>(
    "Shareable profile JSON",
  );
  expect(document.activeElement).toBe(output);
  expect([output.selectionStart, output.selectionEnd]).toEqual([
    0,
    code.length,
  ]);
  expect(code).not.toMatch(
    /secret:\/\/|authorization|private|ha-fixture|fixture-pipeline|fixture\/drop|example\.invalid|Fixture\\\\/i,
  );
  expect(readProfile(code)).toMatchObject({
    name: "Game room alerts",
    targets: [
      { slot: "target-1", plugin: "home-assistant" },
      { slot: "target-2", plugin: "webhook" },
      { slot: "target-3", plugin: "mqtt" },
    ],
    pipelines: [
      {
        id: "pipeline-1",
        trigger: original.trigger,
        branchIf: original.branchIf,
        actions: [
          { target: "target-1", params: {} },
          { target: "target-2", onElse: true },
          { target: "target-3", params: {} },
        ],
      },
      {
        id: "pipeline-2",
        trigger: loot.trigger,
        actions: [
          {
            target: "target-1",
            params: { rgbByEvent: loot.actions[0].params.rgbByEvent },
          },
        ],
      },
    ],
  });
});

test("import reviews and remaps a profile, resolves IDs, and saves disabled without dispatch", async () => {
  const core = new MemoryCore(true);
  const original = core.config.pipelines[0];
  original.id = "pipeline-1";
  const profile = exportProfile(
    "Copy",
    [{ ...original, actions: [original.actions[0]] }],
    core.config,
  );
  await setup(core);
  fireEvent.click(button("Import profile"));
  enter("Profile JSON to import", profile);
  fireEvent.click(button("Preview profile"));
  await screen.findByRole("heading", { name: "Copy" });
  expect(button("Import disabled").disabled).toBe(true);
  expect(core.calls.some(({ method }) => method === "config.patch")).toBe(
    false,
  );
  enter("Local target for target-1", "ha-fixture");
  enter(
    "Local parameters (JSON) for Report fixture drops · action 1",
    '{"event":"local_loot"}',
  );
  expect(button("Import disabled").disabled).toBe(true);
  fireEvent.click(
    screen.getByRole("checkbox", {
      name: "I reviewed the rules and destinations.",
    }),
  );
  fireEvent.click(button("Import disabled"));
  await screen.findByText("Profile imported. Its pipelines are disabled.");

  expect(core.config.pipelines).toHaveLength(2);
  expect(core.config.pipelines[0]).toEqual(original);
  expect(core.config.pipelines[1]).toMatchObject({
    id: "pipeline-1-2",
    enabled: false,
    actions: [{ target: "ha-fixture", params: { event: "local_loot" } }],
  });
  expect(
    core.calls.filter(({ method }) => method === "config.patch"),
  ).toHaveLength(1);
  expect(
    core.calls.some(
      ({ method }) =>
        method === "plugins.testAction" || method === "pipeline.testEvent",
    ),
  ).toBe(false);
});

test("import rejects embedded local action settings and clears the previous preview", async () => {
  const core = new MemoryCore(true);
  const profile = lootColorProfile("poe1", "home-assistant");
  const code = JSON.stringify(profile);
  await setup(core);
  fireEvent.click(button("Import profile"));
  enter("Profile JSON to import", code);
  fireEvent.click(button("Preview profile"));
  await screen.findByRole("heading", { name: profile.name });
  profile.pipelines[0].actions[0].params.entityId = "light.unreviewed";
  const invalid = JSON.stringify(profile);
  expect(() => readProfile(invalid)).toThrow(
    new RpcError("rpc.invalid_params", ["/pipelines/0/actions/0/params"]),
  );
  enter("Profile JSON to import", invalid);
  expect(screen.queryByRole("button", { name: "Import disabled" })).toBeNull();
  fireEvent.click(button("Preview profile"));
  const alert = await screen.findByRole("alert");
  expect(alert.textContent).toBe(
    "ErrorFilterLight could not use these settings. Correct the listed fields and try again./pipelines/0/actions/0/params",
  );
  expect(core.calls.some(({ method }) => method === "config.patch")).toBe(
    false,
  );
});

test("loot preset saves one disabled rule with three event colors and a local light", async () => {
  const core = new MemoryCore(true);
  await setup(core);
  fireEvent.click(button("Loot color preset"));
  enter("Preset game", "poe2");
  fireEvent.click(button("Preview profile"));
  await screen.findByRole("heading", { name: "Loot light colors" });
  enter("Local target for target-1", "ha-fixture");
  expect(
    screen.getByRole<HTMLInputElement>("checkbox", {
      name: "I reviewed the rules and destinations.",
    }).disabled,
  ).toBe(true);
  enter(
    "Light or switch entity for Loot light colors · action 1",
    "light.local_strip",
  );
  fireEvent.click(
    screen.getByRole("checkbox", {
      name: "I reviewed the rules and destinations.",
    }),
  );
  fireEvent.click(button("Import disabled"));
  await screen.findByText("Profile imported. Its pipelines are disabled.");
  expect(core.config.pipelines).toHaveLength(2);
  expect(core.config.pipelines[1]).toMatchObject({
    enabled: false,
    trigger: {
      game: "poe2",
      type: "drop",
      name: ["currency", "unique", "valuable"],
    },
    actions: [
      {
        target: "ha-fixture",
        action: "led_flash",
        params: {
          entityId: "light.local_strip",
          rgbByEvent: {
            currency: [255, 181, 46],
            unique: [170, 103, 255],
            valuable: [53, 206, 255],
          },
        },
      },
    ],
  });
});

test("profile limits use UTF-8 bytes and reject recognizable private addresses", () => {
  expect(() => readProfile("色".repeat(17000))).toThrow(
    new RpcError("rpc.request_too_large"),
  );
  const profile = lootColorProfile("poe1", "wled");
  for (const name of ["me@example.test", "lamp.local", "[fd00::7]"]) {
    expect(() => readProfile(JSON.stringify({ ...profile, name }))).toThrow(
      new RpcError("ui.profile_private_text"),
    );
  }
});

test("sharing rejects credential-shaped event names without echoing them", async () => {
  const core = new MemoryCore(true);
  const tokenShape = "eyJfixture.fixture_payload.fixture_signature";
  core.config.pipelines[0].trigger.name = [tokenShape];
  expect(() =>
    exportProfile("Private", core.config.pipelines, core.config),
  ).toThrow(new RpcError("ui.profile_private_text"));
  await setup(core);
  fireEvent.click(button("Share profile"));
  fireEvent.click(button("View share code"));
  const alert = await screen.findByRole("alert");
  expect(alert.textContent).toBe(
    "ErrorThe profile contains text that looks like a credential, address, or local path. Remove it before sharing or importing the profile.",
  );
  expect(alert.textContent).not.toContain(tokenShape);
  expect(screen.queryByLabelText("Shareable profile JSON")).toBeNull();
});

test("WLED preset maps an entire strip directly through its local target", async () => {
  const core = new MemoryCore(true);
  core.config.targets.push({
    id: "local-wled",
    name: "Fixture WLED",
    plugin: "wled",
    config: { address: "192.168.10.9" },
  });
  await setup(core);
  fireEvent.click(button("Loot color preset"));
  enter("Lighting integration", "wled");
  fireEvent.click(button("Preview profile"));
  await screen.findByRole("heading", { name: "Loot light colors" });
  enter("Local target for target-1", "local-wled");
  expect(
    screen.queryByLabelText(
      "Light or switch entity for Loot light colors · action 1",
    ),
  ).toBeNull();
  fireEvent.click(
    screen.getByRole("checkbox", {
      name: "I reviewed the rules and destinations.",
    }),
  );
  fireEvent.click(button("Import disabled"));
  await screen.findByText("Profile imported. Its pipelines are disabled.");
  const imported = core.config.pipelines.at(-1);
  expect(imported?.enabled).toBe(false);
  expect(imported?.actions[0].target).toBe("local-wled");
  expect(imported?.actions[0].params).not.toHaveProperty("entityId");
});

test("a stale import requires a fresh preview and confirmation", async () => {
  const core = new MemoryCore(true);
  const count = core.config.pipelines.length;
  core.conflictOnce = true;
  await setup(core);
  fireEvent.click(button("Loot color preset"));

  async function review() {
    fireEvent.click(button("Preview profile"));
    await screen.findByRole("heading", { name: "Loot light colors" });
    expect(button("Import disabled").disabled).toBe(true);
    enter("Local target for target-1", "ha-fixture");
    enter(
      "Light or switch entity for Loot light colors · action 1",
      "light.local_strip",
    );
    fireEvent.click(
      screen.getByRole("checkbox", {
        name: "I reviewed the rules and destinations.",
      }),
    );
    fireEvent.click(button("Import disabled"));
  }

  await review();
  await screen.findByText(
    "The saved configuration changed. Refresh the revision and review your edits before saving again.",
  );
  expect(core.config.pipelines).toHaveLength(count);
  expect(button("Import disabled").disabled).toBe(true);
  await review();
  await screen.findByText("Profile imported. Its pipelines are disabled.");
  expect(core.config.pipelines).toHaveLength(count + 1);
});
