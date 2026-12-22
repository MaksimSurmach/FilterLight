// @vitest-environment happy-dom
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { RpcError } from "../api/contracts";
import { MemoryCore } from "../testing/memory-core";
import { ScenarioRules } from "./ScenarioRules";
import { readCoverage } from "./scenario-coverage";

afterEach(cleanup);

function fixture(appearance = false) {
  const core = new MemoryCore(true);
  const entries = [
    ["Divine Orb", "Currency", "divine"],
    ["Chaos Orb", "Currency", "chaos"],
    ["Strand Map", "Maps", "chaos"],
    ["Jade Amulet", "Amulets", "jade"],
  ];
  core.config.filters = {
    poe1: {
      generatedName: "FilterLight.filter",
      source: { kind: "template" },
      bindings: entries.map(([blockId, , eventName]) => ({
        blockId,
        eventName,
      })),
    },
  };
  const rules = {
    blocks: [],
    importLines: [],
    sourceSha256: "A".repeat(64),
    coverage: entries.map(([name, group], i) => ({
      line: i + 1,
      blockId: `rule${i}`,
      kind: "Show",
      category: "",
      tier: "",
      classes: [group],
      conditions: [],
      unique: false,
      earlier: [],
      audio: "builtin",
      audioKey: "",
      memberCount: 1,
      members: [{ name, blockId: name, range: "", reason: "" }],
      reason: "",
      ...(appearance && i < 2 ? { appearance: "-/#FFFFFFFF/#FF0000FF" } : {}),
    })),
  };
  core.rules = rules;
  return { core, rules };
}

async function mount(appearance = false) {
  const { core, rules } = fixture(appearance);
  const select = vi.fn();
  render(
    <ScenarioRules
      config={core.config}
      game="poe1"
      actions={{
        client: core,
        can: () => true,
        enabled: true,
        refresh: async () => core.config,
      }}
      stale={false}
      select={select}
    />,
  );
  click("Inspect bound rules");
  await screen.findByText("Use these events");
  return { core, rules, select };
}

function click(name: string | RegExp) {
  fireEvent.click(screen.getByRole("button", { name }));
}

test("item selection expands shared names and checks the source again without writes", async () => {
  const { core, select } = await mount();
  fireEvent.change(screen.getByLabelText("Search items"), {
    target: { value: "Chaos" },
  });
  expect(screen.getAllByRole("checkbox")).toHaveLength(2);
  expect(screen.getByText("Strand Map")).toBeTruthy();
  click("Use these events");
  await waitFor(() => expect(select).toHaveBeenCalledWith(["chaos"]));
  expect(core.calls.map((c) => c.method)).toEqual([
    "filters.inspect",
    "filters.inspect",
  ]);
});

test("class selection previews all linked rules and rejects a changed source", async () => {
  const { core, rules, select } = await mount();
  click("Class");
  click("Currency");
  expect(screen.getAllByRole("checkbox")).toHaveLength(3);
  core.rules = { ...rules, sourceSha256: "B".repeat(64) };
  click("Use these events");
  await screen.findByText(/source changed/);
  expect(select).not.toHaveBeenCalled();
});

test("appearance groups bound events by exact presentation and supports exclusion", async () => {
  const { select } = await mount(true);
  click("Appearance");
  click(/Background #FFFFFFFF · Border #FF0000FF/);
  expect(screen.getByText("Matching events · 2")).toBeTruthy();
  expect(screen.getByText(/Line 1$/)).toBeTruthy();
  expect(screen.getAllByRole("checkbox")).toHaveLength(3);
  fireEvent.click(screen.getByRole("checkbox", { name: /Strand Map/ }));
  expect(screen.getByRole("checkbox", { name: /Chaos Orb/ })).toHaveProperty(
    "checked",
    false,
  );
  click("Use these events");
  await waitFor(() => expect(select).toHaveBeenCalledWith(["divine"]));
});

test("an older core retries without appearance and a stalled cursor never publishes partial coverage", async () => {
  const { core, rules } = fixture();
  const spy = vi
    .spyOn(core, "call")
    .mockRejectedValueOnce(new RpcError("rpc.invalid_params"));
  const result = await readCoverage(core, "poe1", "template", undefined, true);
  expect(result?.rows).toHaveLength(4);
  expect(spy.mock.calls[0][1]).toHaveProperty("includeAppearance", true);
  expect(spy.mock.calls[1][1]).not.toHaveProperty("includeAppearance");
  core.rules = { ...rules, nextCoverageOffset: 1 };
  expect(await readCoverage(core, "poe1", "template")).toBeUndefined();
});
test("large inspections can advance past 64 pages without returning a partial snapshot", async () => {
  const { core, rules } = fixture();
  const calls = vi.spyOn(core, "call");
  for (let page = 1; page <= 65; page++) {
    calls.mockResolvedValueOnce({
      ...rules,
      nextCoverageOffset: page * rules.coverage.length,
    });
  }
  vi.useFakeTimers();
  try {
    const loading = readCoverage(core, "poe1", "template");
    await vi.advanceTimersByTimeAsync(0);
    expect(calls).toHaveBeenCalledTimes(40);
    await vi.advanceTimersByTimeAsync(1001);
    expect((await loading)?.rows).toHaveLength(66 * rules.coverage.length);
  } finally {
    vi.useRealTimers();
  }
  calls.mockResolvedValueOnce({ ...rules, nextCoverageOffset: 8 });
  expect(await readCoverage(core, "poe1", "template")).toBeUndefined();
});

test("a whole-rule binding with an incomplete member list cannot be mistaken for an individual item", async () => {
  const { core, rules } = fixture();
  const filter = core.config.filters?.poe1;
  if (!filter) throw Error("Missing test fixture");
  filter.bindings = [{ blockId: "rule0", eventName: "divine" }];
  rules.coverage[0].memberCount = 200;
  const select = vi.fn();
  render(
    <ScenarioRules
      config={core.config}
      game="poe1"
      actions={{
        client: core,
        can: () => true,
        enabled: true,
        refresh: async () => core.config,
      }}
      stale={false}
      select={select}
    />,
  );
  click("Inspect bound rules");
  await screen.findByText(/coverage is incomplete/);
  expect(
    screen.getByRole("button", { name: "Use these events" }),
  ).toHaveProperty("disabled", true);
  expect(select).not.toHaveBeenCalled();
});
