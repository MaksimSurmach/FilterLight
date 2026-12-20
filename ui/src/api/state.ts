import type { AppView, StateDelta } from "../generated/contracts";
import { readOutput, schema } from "./contracts";

const sectionKeys = {
  ConfigRevision: "configRevision",
  Summary: "summary",
  Games: "games",
  Sources: "sources",
  Targets: "targets",
  Problems: "problems",
  Metrics: "metrics",
  RecentRuns: "recentRuns",
  Capabilities: "capabilities",
} as const;

export function applyDelta(
  view: AppView,
  delta: StateDelta,
): AppView | undefined {
  if (delta.toRevision <= view.revision) return view;
  if (delta.fromRevision !== view.revision) return undefined;
  const next = { ...view, revision: delta.toRevision };
  for (const change of delta.changes) {
    if (!Object.hasOwn(sectionKeys, change.section)) return undefined;
    const key = sectionKeys[change.section];
    Object.defineProperty(next, key, {
      value: change.value,
      enumerable: true,
      writable: true,
      configurable: true,
    });
  }
  return readOutput(schema.view, next).value;
}
