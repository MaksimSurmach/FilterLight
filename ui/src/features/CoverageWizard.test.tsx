// @vitest-environment happy-dom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import type { CoverageBranch } from "../generated/contracts";
import { reviewBindings } from "./CoverageWizard";
import { PatchSuggestions } from "./PatchSuggestions";

afterEach(cleanup);

function branch(
  line: number,
  props: Partial<CoverageBranch> = {},
): CoverageBranch {
  return {
    line,
    blockId: `group-${line}`,
    kind: "Show",
    category: "currency",
    tier: "b",
    classes: ["Stackable Currency"],
    conditions: ["StackSize >= 6"],
    unique: false,
    earlier: [1],
    audio: "builtin",
    audioKey: "",
    memberCount: 2,
    members: ["Divine Orb", "Chaos Orb"].map((name) => ({
      name,
      blockId: `${line}-${name}`,
      range: "×6+",
      reason: "",
    })),
    reason: "",
    ...props,
  };
}

function mount(coverage: CoverageBranch[]) {
  const bind = vi.fn();
  const inspect = vi.fn();
  render(
    <PatchSuggestions
      page={{ coverage, blocks: [], importLines: [] }}
      disabled={false}
      bindings={[]}
      previousEvents={["mint"]}
      inspect={inspect}
      bind={bind}
    />,
  );
  return { bind, inspect };
}

function button(name: string | RegExp) {
  return screen.getByRole("button", { name });
}
function consent() {
  fireEvent.click(screen.getByLabelText(/I approve these/));
}

test("a group and its base exception require distinct names and explicit audio review", () => {
  const { bind } = mount([branch(10)]);
  fireEvent.click(screen.getByLabelText(/Whole rule/));
  fireEvent.click(screen.getByLabelText(/Divine Orb ×6/));
  fireEvent.click(button("mint"));
  expect(
    screen.getAllByText(/Replace the built-in alert/).length,
  ).toBeGreaterThan(0);
  const apply = button("Apply reviewed bindings");
  consent();
  expect(apply).toHaveProperty("disabled", true);
  fireEvent.change(screen.getByLabelText(/Event for line 10 Divine Orb/), {
    target: { value: "violet" },
  });
  expect(apply).toHaveProperty("disabled", true);
  consent();
  fireEvent.click(apply);
  expect(bind).toHaveBeenCalledWith([
    { blockId: "group-10", eventName: "mint" },
    { blockId: "10-Divine Orb", eventName: "violet" },
  ]);
});

test("hidden and unresolved members stay excluded, and original samples stay separate", () => {
  const { bind } = mount([
    branch(2, { kind: "Hide", reason: "hidden" }),
    branch(3, { audio: "custom", audioKey: "sample-A" }),
    branch(4, {
      audio: "custom",
      audioKey: "sample-B",
      members: [
        { name: "Chaos Orb", blockId: "chaos", reason: "", range: "×6+" },
        {
          name: "Divine Orb",
          blockId: "divine",
          reason: "uncertain",
          range: "",
        },
      ],
    }),
  ]);
  fireEvent.click(button(/Select eligible on page \(2\)/));
  expect(screen.getByText(/Different original samples/)).toBeDefined();
  consent();
  fireEvent.click(button("Apply reviewed bindings"));
  expect(bind).toHaveBeenCalledWith([
    { blockId: "group-3", eventName: "drop-alert-sample-A" },
    { blockId: "chaos", eventName: "drop-alert-sample-B" },
  ]);
});

test("group searches include the author category, and item shortcuts request coverage", () => {
  const { inspect } = mount([branch(9)]);
  fireEvent.click(button("Find this tier"));
  expect(inspect).toHaveBeenCalledWith(
    { coverage: true, query: "currency/b" },
    expect.any(Function),
  );
  fireEvent.click(button("Divine Orb"));
  expect(inspect).toHaveBeenCalledWith(
    { coverage: true, kind: "item", query: "Divine Orb" },
    expect.any(Function),
  );
});

test("Very Strict keeps unique rules and explains hidden, ambiguous and incompatible matches", () => {
  const prior = [
    { blockId: "10-Divine Orb", eventName: "gold" },
    { blockId: "20-Chaos Orb", eventName: "yellow" },
    { blockId: "group-30", eventName: "silver" },
    { blockId: "group-40", eventName: "original" },
  ];
  const former = [branch(10), branch(20), branch(30), branch(40)];
  const current = [
    branch(10),
    branch(21, { kind: "Hide", reason: "hidden" }),
    branch(30),
    branch(30),
    branch(40),
  ];
  const result = reviewBindings(prior, current, former, {
    original: { mode: "original" },
  });
  expect(result.filter((row) => !row.issue).map((row) => row.binding)).toEqual([
    prior[0],
  ]);
  expect(result[1].issue).toBe("A hidden rule mentions this item");
  expect(result[1].detail).toContain("Chaos Orb");
  expect(result[2].issue).toBe("Duplicate rule");
  expect(result[3].issue).toBe("Original audio unavailable");
});
