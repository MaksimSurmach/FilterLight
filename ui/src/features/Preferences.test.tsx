// @vitest-environment happy-dom
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, expect, test } from "vitest";
import { App } from "../App";
import { decodeResult } from "../api/contracts";
import { MemoryCore } from "../testing/memory-core";

afterEach(cleanup);
const click = (name: string) =>
  fireEvent.click(screen.getByRole("button", { name }));
const change = (label: string, value: string) =>
  fireEvent.change(screen.getByLabelText(label), { target: { value } });

test("preferences reject invalid health thresholds and preserve unrelated configuration", async () => {
  const core = new MemoryCore(true);
  const original = structuredClone(core.config);
  render(<App client={core} />);
  click("Settings");
  click("Notifications and timeouts");
  await screen.findByLabelText("Preferred dashboard port");
  change("Degraded after failures", "10");
  change("Unavailable after failures", "3");
  click("Save preferences");
  await screen.findByText(/Unavailable must be at least/);
  expect(core.config).toEqual(original);
  change("Unavailable after failures", "12");
  click("General and games");
  change("Preferred dashboard port", "55541");
  click("Diagnostics and activity");
  change("Detail level", "warn");
  click("Save preferences");
  await screen.findByText(/Preferences saved/);
  expect(core.config.app).toMatchObject({ uiPort: 55541, logLevel: "warn" });
  expect(core.config.health).toMatchObject({
    degradedAfter: 10,
    unavailableAfter: 12,
  });
  expect(core.config.pipelines).toEqual(original.pipelines);
  expect(core.config.targets[0].secrets).toEqual(original.targets[0].secrets);
  click("Reset to defaults");
  expect(
    screen.getByLabelText<HTMLInputElement>("Preferred dashboard port").value,
  ).toBe("55505");
  expect(core.config.app?.uiPort).toBe(55541);
});

test("status scopes detector commands to the game and requires confirmation for publication", async () => {
  const core = new MemoryCore(true);
  render(<App client={core} />);
  await screen.findByRole("button", { name: "Regenerate filter copy" });
  click("Restart detector");
  await screen.findByText("Detector restarted.");
  expect(core.calls).toContainEqual({
    method: "sources.restart",
    params: { game: "poe1" },
  });
  click("Regenerate filter copy");
  expect(core.calls.some((c) => c.method === "filters.regenerate")).toBe(false);
  click("Confirm regeneration");
  await screen.findByText(/Copy regenerated/);
  expect(core.calls).toContainEqual({
    method: "filters.regenerate",
    params: { game: "poe1" },
  });
  click("Export diagnostics");
  await waitFor(() =>
    expect(
      screen.getByLabelText<HTMLTextAreaElement>("Redacted diagnostics").value,
    ).not.toContain("private test chat"),
  );
});
test("diagnostics exclude unknown fields, event content, paths, usernames and credential-shaped codes", () => {
  const exported = decodeResult("diagnostics.export", {
    revision: 3,
    configRevision: 4,
    mode: "Live",
    metrics: { droppedSourceObservations: 7 },
    problems: [
      {
        code: "secret://targets/device",
        severity: "Error",
        occurrences: 2,
        details: {
          token: "fixture",
          name: "PrivateName",
          chat: "private message",
        },
      },
    ],
    path: "C:/Users/PrivateName",
  });
  expect(JSON.parse(exported)).toEqual({
    revision: 3,
    configRevision: 4,
    mode: "Live",
    droppedSourceObservations: 7,
    problems: [{ code: "Unknown", severity: "Error", occurrences: 2 }],
  });
});
