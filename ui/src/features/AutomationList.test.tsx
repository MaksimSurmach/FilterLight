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
import { MemoryCore } from "../testing/memory-core";
import { AutomationList } from "./AutomationList";

import { Pipelines } from "./Pipelines";

afterEach(cleanup);

test("button-only draft edits require confirmation before a list operation", () => {
  const core = new MemoryCore(true);
  render(
    <Pipelines
      config={core.config}
      manifests={[]}
      mode={undefined}
      actions={{
        client: core,
        can: () => true,
        enabled: true,
        refresh: async () => core.config,
      }}
    />,
  );
  click(core.config.pipelines[0].name);
  fireEvent.click(screen.getByText(/Advanced rules/));
  click("Add IF");
  const confirm = vi.fn().mockReturnValueOnce(false).mockReturnValueOnce(true);
  vi.stubGlobal("confirm", confirm);
  click("All scenarios");
  expect(confirm).toHaveBeenCalledWith("Discard unsaved scenario changes?");
  expect(screen.getAllByLabelText("Condition").length).toBeGreaterThan(0);
  click("All scenarios");
  vi.unstubAllGlobals();
  expect(screen.getByLabelText("Search pipelines")).toBeTruthy();
  expect(core.calls.some((c) => c.method === "config.patch")).toBe(false);
});
function show(core: MemoryCore, kind: "pipelines" | "targets") {
  const showList = () => (
    <AutomationList
      kind={kind}
      current=""
      dirty={false}
      config={core.config}
      actions={{
        client: core,
        can: () => true,
        enabled: true,
        refresh: async () => core.config,
      }}
      choose={() => {}}
    />
  );
  const rendered = render(showList());
  return () => rendered.rerender(showList());
}
function click(name: string, item?: string) {
  const el = item
    ? within(screen.getByRole("listitem", { name: item }))
    : screen;
  fireEvent.click(el.getByRole("button", { name }));
}
test("pipeline copies start disabled and can be found, enabled and removed independently", async () => {
  const core = new MemoryCore(true);
  const rerender = show(core, "pipelines");
  click("Duplicate pipeline");
  await screen.findByText("Disabled copy created.");
  rerender();
  const [, copy] = core.config.pipelines;
  expect(copy.enabled).toBe(false);
  fireEvent.change(screen.getByLabelText("Search pipelines"), {
    target: { value: "copy" },
  });
  expect(screen.getAllByRole("listitem")).toHaveLength(1);
  click("Enable pipeline");
  await screen.findByText("State updated.");
  rerender();
  expect(core.config.pipelines[1].enabled).toBe(true);
  click("Delete pipeline");
  click("Cancel");
  expect(core.config.pipelines).toHaveLength(2);
  click("Delete pipeline");
  click("Confirm delete");
  await screen.findByText("Deleted.");
  expect(core.config.pipelines.map((p) => p.id)).not.toContain(copy.id);
});
test("target removal explains usage and only deletes orphaned credentials after commit", async () => {
  const core = new MemoryCore(true);
  const rerender = show(core, "targets");
  click("Delete target", "Fixture Webhook");
  expect(screen.getByText(/Used by Report fixture drops/)).toBeTruthy();
  click("Cancel");
  core.config = { ...core.config, pipelines: [] };
  rerender();
  click("Delete target", "Fixture Webhook");
  core.config = { ...core.config, revision: core.config.revision + 1 };
  click("Confirm delete");
  await screen.findByText("Refresh list");
  expect(core.calls.some((c) => c.method === "secrets.delete")).toBe(false);
  click("Refresh list");
  await screen.findByText("List refreshed. Review the current entries.");
  rerender();
  click("Delete target", "Fixture Webhook");
  click("Confirm delete");
  await waitFor(() =>
    expect(
      core.calls
        .filter((c) => c.method === "secrets.delete")
        .map((c) => c.params),
    ).toEqual([
      { reference: "secret://targets/hook-fixture/url/v1" },
      { reference: "secret://targets/hook-fixture/authorization/v1" },
    ]),
  );
  expect(core.config.targets.some((t) => t.plugin === "webhook")).toBe(false);
});
