// @vitest-environment happy-dom
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, expect, test } from "vitest";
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

function enter(label: string, value: string) {
  fireEvent.change(screen.getByLabelText(label), { target: { value } });
}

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

  click("Add IF");
  enter("Condition", "any");
  click("Add condition");
  const conditions = screen.getAllByLabelText("Condition");
  fireEvent.change(conditions[2], { target: { value: "context.isHideout" } });
  enter("When context is unknown", "pass");
  click("Group events");
  enter("When to continue", "trailing");
  fireEvent.click(screen.getByLabelText("Group each event name separately"));

  click("Add action");
  enter("Target", "mqtt-fixture");
  enter("Topic", "filterlight/loot");
  enter("Payload format", "json");
  enter("Payload", '{"source":"filterlight"}');
  click("Apply to pipeline");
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
