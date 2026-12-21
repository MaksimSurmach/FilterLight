// @vitest-environment happy-dom
import {
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { afterEach, expect, test } from "vitest";
import type { RunSummary } from "../generated/contracts";
import { MemoryCore } from "../testing/memory-core";
import { RunDiagnosis } from "./ActivitySummary";
import { Runs } from "./Runs";
import { Trace } from "./Trace";

afterEach(cleanup);

test("activity counts runs once, separates recorded-only outcomes and keeps selection in the filtered list", async () => {
  const client = new MemoryCore(true);
  const view = await client.call("status.snapshot", {});
  const base = (await client.call("runs.get", { runId: "example" })).summary;
  const recentRuns: RunSummary[] = [
    {
      ...base,
      mode: "Live",
      runId: "1",
      name: "divine",
      count: 7,
      outcome: "ok",
    },
    {
      ...base,
      mode: "TestEvent",
      runId: "2",
      name: "sample",
      outcome: "failed",
    },
    { ...base, mode: "Live", runId: "3", name: "divine", outcome: "failed" },
    { ...base, mode: "LogOnly", runId: "4", name: "logged", outcome: "failed" },
    {
      ...base,
      mode: "Live",
      runId: "5",
      name: "coin",
      state: "Dropped",
      outcome: undefined,
    },
  ];
  const actions = {
    client,
    enabled: true,
    can: () => false,
    refresh: async () => client.config,
  };
  const show = (recentRuns: RunSummary[]) => (
    <Runs view={{ ...view, recentRuns }} actions={actions} />
  );
  const ui = render(show(recentRuns));
  expect(screen.getByText("divine × 2")).toBeDefined();
  expect(
    screen.getByRole("button", { name: "Recorded only · 1" }),
  ).toBeDefined();
  fireEvent.click(screen.getByRole("button", { name: "Failures · 2" }));
  const list = within(screen.getByRole("region", { name: "Recent runs" }));
  expect(list.getByRole("button", { pressed: true })).toHaveProperty(
    "textContent",
    expect.stringContaining("sample"),
  );
  fireEvent.click(screen.getByLabelText("Include tests"));
  expect(list.getByRole("button", { pressed: true })).toHaveProperty(
    "textContent",
    expect.stringContaining("divine"),
  );
  expect(screen.getByRole("button", { name: "Failures · 1" })).toBeDefined();
  ui.rerender(show(recentRuns.slice(3)));
  expect(screen.getByText("No runs match these filters.")).toBeDefined();
  expect(
    client.calls.filter(({ method }) => method === "runs.get"),
  ).toHaveLength(1);
});

test("a skipped Log Only trace does not label a device as failed", async () => {
  const client = new MemoryCore(true);
  const trace = await client.call("runs.get", { runId: "example" });
  render(
    <Trace
      trace={{
        ...trace,
        summary: {
          ...trace.summary,
          state: "Scheduled",
          mode: "LogOnly",
          outcome: "failed",
        },
        steps: [],
        intents: [
          {
            intentId: "1",
            targetId: "desk",
            reason: "runtime.log_only",
            state: "Skipped",
          },
        ],
      }}
      actions={{
        client,
        enabled: true,
        can: () => false,
        refresh: async () => client.config,
      }}
    />,
  );
  expect(screen.queryByText(/^failed$/i)).toBeNull();
  expect(screen.getAllByText("Recorded only")).toHaveLength(2);
});

test("dropped runs show the specific blocking cooldown without inferring an unrelated failure", async () => {
  const client = new MemoryCore(true);
  const trace = await client.call("runs.get", { runId: "example" });
  render(
    <RunDiagnosis
      trace={{
        ...trace,
        steps: [
          {
            phase: "Stage",
            offsetMs: 0,
            decision: "Drop",
            reason: "pipeline.throttled",
            cooldown: "desk",
          },
        ],
      }}
    />,
  );
  expect(screen.getByText(/Check the cooldown/).textContent).toContain("desk");
});
