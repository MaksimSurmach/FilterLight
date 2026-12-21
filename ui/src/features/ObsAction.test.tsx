// @vitest-environment happy-dom
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import type { PluginManifest, TargetConfig } from "../generated/contracts";
import { MemoryCore } from "../testing/memory-core";
import { PipelineActionEditor } from "./PipelineActionEditor";
import { exportProfile } from "./pipeline-profile";
import { Targets } from "./Targets";

afterEach(cleanup);
const obs: PluginManifest = {
  id: "obs",
  kind: "action",
  name: "OBS",
  configSchema: {},
  version: "1",
  connection: "local_push",
  actions: ["save_replay", "switch_scene", "source_visibility"].map((id) => ({
    id,
    version: 1,
    execution: id === "source_visibility" ? "effect" : "instant",
    supportsRestore: false,
    supportsCancel: id === "source_visibility",
    paramsSchema: {},
  })),
};
const target: TargetConfig = {
  id: "stream",
  name: "Stream",
  plugin: "obs",
  config: { port: 4455 },
  secrets: { password: "secret://targets/stream/password/v1" },
};
function actions(core: MemoryCore) {
  return {
    client: core,
    can: () => true,
    enabled: true,
    refresh: async () => core.config,
  };
}
function click(name: string) {
  fireEvent.click(screen.getByRole("button", { name }));
}
function enter(label: string, value: string) {
  fireEvent.change(screen.getByLabelText(label), { target: { value } });
}
test("OBS setup stores a password separately and accepts only a local port", async () => {
  const core = new MemoryCore();
  render(
    <Targets
      config={core.config}
      mode="Live"
      targets={[]}
      manifests={[obs]}
      actions={actions(core)}
    />,
  );
  enter("Integration", "obs");
  enter("Target ID", "stream");
  enter("Name", "OBS");
  expect(screen.getByLabelText("OBS WebSocket port")).toHaveProperty(
    "value",
    "4455",
  );
  enter("OBS WebSocket password", "fake-value");
  enter("OBS WebSocket port", "80");
  click("Save target");
  expect(core.calls.some((c) => c.method === "secrets.set")).toBe(false);
  enter("OBS WebSocket port", "4455");
  click("Save target");
  await waitFor(() =>
    expect(core.config.targets[0]).toMatchObject({
      plugin: "obs",
      config: { port: 4455 },
      secrets: { password: "secret://targets/mock/v1" },
    }),
  );
  expect(JSON.stringify(core.config)).not.toContain("fake-value");
});
test("OBS sources are loaded on demand, scoped to scenes and excluded from shared profiles", async () => {
  const core = new MemoryCore();
  core.config.targets = [target];
  core.inventory = {
    entities: [],
    truncated: false,
    obsScenes: [
      { name: "Private Studio", sources: ["Camera"] },
      { name: "Away", sources: [] },
    ],
  };
  const onApply = vi.fn();
  render(
    <PipelineActionEditor
      actions={actions(core)}
      targets={[target]}
      manifests={[obs]}
      revision={core.config.revision}
      mode="Live"
      eventNames={[]}
      onApply={onApply}
      onCancel={() => {}}
    />,
  );
  expect(core.calls).toHaveLength(0);
  expect(screen.getByText(/start the buffer/)).toBeTruthy();
  enter("Action", "source_visibility");
  click("Find OBS scenes");
  await screen.findByText(/Choose a scene/);
  enter("OBS scene", "Private Studio");
  enter("OBS source", "Camera");
  enter("OBS scene", "Away");
  expect(screen.getByLabelText("OBS source")).toHaveProperty("value", "");
  enter("OBS scene", "Private Studio");
  enter("OBS source", "Camera");
  enter("Hold duration (ms)", "249");
  expect(
    screen.getByRole("button", { name: "Apply to pipeline" }),
  ).toHaveProperty("disabled", true);
  enter("Hold duration (ms)", "250");
  click("Apply to pipeline");
  const action = {
    target: "stream",
    action: "source_visibility",
    params: {
      scene: "Private Studio",
      source: "Camera",
      visible: true,
      holdMs: 250,
    },
  };
  expect(onApply).toHaveBeenCalledWith(action);
  expect(core.calls.map((c) => c.method)).toEqual(["plugins.discover"]);
  expect(
    exportProfile(
      "Stream alerts",
      [
        {
          id: "drops",
          name: "Disk",
          trigger: { type: "drop" },
          stages: [],
          actions: [action],
        },
      ],
      core.config,
    ),
  ).not.toMatch(/Private Studio|Camera/);
});
test("changing an OBS scene invalidates a prior test confirmation", async () => {
  const core = new MemoryCore();
  core.config.targets = [target];
  render(
    <Targets
      config={core.config}
      mode="Live"
      targets={[]}
      manifests={[obs]}
      actions={actions(core)}
    />,
  );
  enter("Action", "switch_scene");
  enter("OBS scene", "Intro");
  click("Test Action");
  expect(screen.getByText("Confirm Test Action")).toBeTruthy();
  enter("OBS scene", "Outro");
  expect(screen.queryByText("Confirm Test Action")).toBeNull();
  click("Test Action");
  click("Confirm Test Action");
  await waitFor(() =>
    expect(
      core.calls.find((c) => c.method === "plugins.testAction")?.params,
    ).toMatchObject({
      action: "switch_scene",
      params: { scene: "Outro" },
      confirmed: true,
    }),
  );
});
