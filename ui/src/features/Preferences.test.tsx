// @vitest-environment happy-dom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, test } from "vitest";
import { App } from "../App";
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
  expect(
    screen.queryByRole("button", { name: "Export diagnostics" }),
  ).toBeNull();
});

test("sound folder can be pinned and reset to automatic without losing the published root", async () => {
  const core = new MemoryCore(true);
  render(<App client={core} />);
  click("Settings");
  await screen.findByLabelText("Sound folder");
  const previous = core.config.sources?.poe1?.soundsDir;
  change("Sound folder", "relative");
  click("Save preferences");
  await screen.findByText(/Choose a writable local folder/);
  expect(core.config.sources?.poe1?.soundsDir).toBe(previous);
  click("Find folders");
  fireEvent.click(await screen.findByText("D:\\Sounds"));
  click("Save preferences");
  await screen.findByText(/Regenerate the filter copy/);
  expect(core.config.sources?.poe1).toMatchObject({
    soundsDir: "D:\\Sounds",
    previousSoundsDir: "C:\\Old",
    filterSound: { mode: "auto" },
  });
  click("Automatic");
  click("Save preferences");
  await screen.findByText(/Regenerate the filter copy/);
  expect(core.config.sources?.poe1?.soundsDir).toBeUndefined();
  expect(core.config.sources?.poe1?.previousSoundsDir).toBe("C:\\Old");
});
