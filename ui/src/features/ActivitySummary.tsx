import type { RunSummary, RunTrace } from "../generated/contracts";
import { useTranslate } from "../shared/language";
import { Panel } from "../shared/ui";

export type ActivityFilter =
  "all" | "ok" | "partial" | "failed" | "dropped" | "recorded" | "other";

export function outcome(run: RunSummary): Exclude<ActivityFilter, "all"> {
  if (run.state === "Dropped") return "dropped";
  // Suppressed commands can have a failed aggregate even when no device was called.
  if (
    run.state === "Scheduled" &&
    (run.mode === "LogOnly" || run.mode === "DryRun")
  )
    return "recorded";
  switch (run.outcome) {
    case "ok":
    case "partial":
    case "failed":
      return run.outcome;
    default:
      return "other";
  }
}

// A grouped run still contributes one row. The same game event can have many runs.
export function activityWindow(
  summaries: RunSummary[],
  filter: ActivityFilter,
  includeTests: boolean,
) {
  const counts = {
    all: 0,
    ok: 0,
    partial: 0,
    failed: 0,
    dropped: 0,
    recorded: 0,
    other: 0,
  };
  const names = new Map<string, number>();
  const runs: RunSummary[] = [];
  for (const run of summaries) {
    if (!includeTests && (run.mode === "TestEvent" || run.mode === "DryRun"))
      continue;
    const result = outcome(run);
    counts.all++;
    counts[result]++;
    if (filter !== "all" && filter !== result) continue;
    runs.push(run);
    if (run.name) names.set(run.name, (names.get(run.name) ?? 0) + 1);
  }
  const top = [...names]
    .sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0]))
    .slice(0, 3);
  return { counts, runs, top };
}

export function ActivitySummary({
  activity,
  filter,
  select,
  includeTests,
  toggleTests,
}: {
  activity: ReturnType<typeof activityWindow>;
  filter: ActivityFilter;
  select(value: ActivityFilter): void;
  includeTests: boolean;
  toggleTests(value: boolean): void;
}) {
  const tr = useTranslate();
  const options = [
    ["all", tr("All runs")],
    ["ok", tr("Succeeded")],
    ["partial", tr("Partial")],
    ["failed", tr("Failures")],
    ["dropped", tr("Dropped")],
    ["recorded", tr("Recorded only")],
    ["other", tr("No outcome")],
  ] as const;
  return (
    <Panel
      title={tr("Activity snapshot")}
      tools={
        <label className="check">
          <input
            type="checkbox"
            checked={includeTests}
            onChange={(event) => toggleTests(event.currentTarget.checked)}
          />
          {tr("Include tests")}
        </label>
      }
    >
      <div className="panel-toolbar">
        {options.map(([value, label]) => (
          <button
            type="button"
            className={filter === value ? "primary" : "outline"}
            aria-pressed={filter === value}
            key={value}
            onClick={() => select(value)}
          >
            {label} · {activity.counts[value]}
          </button>
        ))}
      </div>
      <div className="panel-body">
        <small className="muted">
          {tr(
            "Counts cover recent pipeline runs. One game event can trigger several runs.",
          )}
        </small>
        {activity.top.length > 0 && (
          <div className="toolbar">
            <strong>{tr("Top names in this view")}</strong>
            {activity.top.map(([name, count]) => (
              <span key={name}>
                {name} × {count}
              </span>
            ))}
          </div>
        )}
      </div>
    </Panel>
  );
}

export function RunDiagnosis({ trace }: { trace: RunTrace }) {
  const tr = useTranslate();
  const step =
    trace.steps.find((item) => item.decision === "Drop") ??
    trace.steps.find((item) => item.phase === "Complete" && item.reason);
  let hint: string | undefined;
  switch (step?.reason) {
    case "pipeline.coalesced":
      hint = tr(
        "Look for the first run in the group. It carries the grouped decision.",
      );
      break;
    case "pipeline.throttled":
      hint = tr("Check the cooldown and other pipelines sharing its name.");
      break;
    case "pipeline.condition_false":
      hint = tr(
        "Compare the condition with the event and count in this trace.",
      );
      break;
    case "pipeline.unknown_context":
      hint = tr(
        "Check whether the required game context or local time was available.",
      );
      break;
    case "session.ended":
      hint = tr("The game exited before this run could finish.");
      break;
    case "session.ambiguous":
      hint = tr("More than one game session matched this event.");
      break;
    case "session.game_not_running":
      hint = tr("No verified game session matched this event.");
      break;
    case "event.too_old":
      hint = tr("This event exceeded the allowed age before dispatch.");
      break;
    case "pipeline.reconfigured":
      hint = tr("The pipeline changed while this run was waiting.");
      break;
  }
  if (!hint && trace.summary.mode === "LogOnly")
    hint = tr("Log Only records decisions without sending device commands.");
  if (!hint && trace.summary.state === "Held")
    hint = tr("This run is waiting for its grouping window to close.");
  if (
    !hint &&
    trace.intents.some((item) => item.reason === "target.unavailable")
  )
    hint = tr("Check the unavailable target in Devices before testing again.");
  return hint ? (
    <p className="notice">
      {hint}
      {step?.cooldown && <strong> · {step.cooldown}</strong>}
    </p>
  ) : null;
}
