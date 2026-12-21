import { useEffect, useState } from "react";
import { RpcError } from "../api/contracts";
import type { AppView, ConfigDocument, RunTrace } from "../generated/contracts";
import { useTranslate } from "../shared/language";
import { ErrorNotice, Panel, Signal, timeLabel } from "../shared/ui";
import {
  type ActivityFilter,
  ActivitySummary,
  activityWindow,
  outcome,
  RunDiagnosis,
} from "./ActivitySummary";
import type { ConfigActions } from "./configuration";
import { EventControls } from "./EventControls";
import { Trace } from "./Trace";

export function Runs({
  view,
  config,
  actions,
}: {
  view: AppView;
  config?: ConfigDocument;
  actions: ConfigActions;
}) {
  const tr = useTranslate();

  const [selection, setSelection] = useState<string>();
  const [detail, setDetail] = useState<{
    runId: string;
    trace?: RunTrace;
    error?: RpcError;
  }>();
  const [localTraces, setLocalTraces] = useState<RunTrace[]>([]);
  const [testing, setTesting] = useState(false);
  const [filter, setFilter] = useState<ActivityFilter>("all");
  const [includeTests, setIncludeTests] = useState(true);
  const recent = view.recentRuns;
  const summaries = [
    ...localTraces
      .filter(
        ({ summary }) => !recent.some((run) => run.runId === summary.runId),
      )
      .map(({ summary }) => summary),
    ...recent,
  ];
  const activity = activityWindow(summaries, filter, includeTests);
  const summary =
    activity.runs.find((entry) => entry.runId === selection) ??
    activity.runs[0];
  const runId = summary?.runId;
  const canRead = actions.can("runs.get");
  const { client } = actions;
  const [refresh, setRefresh] = useState(0);
  const local = localTraces.find((entry) => entry.summary.runId === runId);
  const trace = detail?.runId === runId ? (detail?.trace ?? local) : local;

  // State deltas can carry an updated summary for the selected run.
  const runVersion =
    summary === undefined ? undefined : JSON.stringify([summary, refresh]);
  useEffect(() => {
    if (!runId || !canRead || runVersion === undefined) return;
    let active = true;
    void client.call("runs.get", { runId }).then(
      (trace) => {
        if (active) setDetail({ runId, trace });
      },
      (error: unknown) => {
        if (active)
          setDetail({
            runId,
            error:
              error instanceof RpcError ? error : new RpcError("rpc.internal"),
          });
      },
    );
    return () => {
      active = false;
    };
  }, [client, runId, canRead, runVersion]);

  return (
    <>
      {testing && (
        <Panel
          title={tr("Test event")}
          tools={
            <button type="button" onClick={() => setTesting(false)}>
              {tr("Close")}
            </button>
          }
        >
          <EventControls
            actions={actions}
            mode={view.summary.mode}
            kind="test"
            initial={{
              game: config?.games.poe2 && !config.games.poe1 ? "poe2" : "poe1",
              type: "drop",
            }}
            onTraces={(traces) => {
              setLocalTraces((previous) =>
                [
                  ...traces,
                  ...previous.filter(
                    (saved) =>
                      !traces.some(
                        (run) => run.summary.runId === saved.summary.runId,
                      ),
                  ),
                ].slice(0, 20),
              );
              if (traces[0]) {
                setFilter("all");
                setIncludeTests(true);
                setSelection(traces[0].summary.runId);
                setTesting(false);
              }
            }}
          />
        </Panel>
      )}
      {summaries.length > 0 && (
        <ActivitySummary
          activity={activity}
          filter={filter}
          select={setFilter}
          includeTests={includeTests}
          toggleTests={setIncludeTests}
        />
      )}
      <div className="split runs-layout">
        <Panel
          title={tr("Recent runs")}
          tools={
            !testing && (
              <button
                type="button"
                className="outline"
                disabled={!actions.can("pipeline.testEvent")}
                onClick={() => setTesting(true)}
              >
                {tr("Test Event")}
              </button>
            )
          }
        >
          {summaries.length === 0 ? (
            <p className="empty">
              {tr(
                "No runs yet. Listen for a matching game event or send a test event.",
              )}
            </p>
          ) : activity.runs.length === 0 ? (
            <p className="empty">{tr("No runs match these filters.")}</p>
          ) : (
            <ul className="selection-list">
              {activity.runs.map((run) => (
                <li key={run.runId}>
                  <button
                    type="button"
                    aria-pressed={runId === run.runId}
                    onClick={() => setSelection(run.runId)}
                  >
                    <strong>{run.name ?? run.type}</strong>
                    <time dateTime={run.startedAt}>
                      {timeLabel(run.startedAt)}
                    </time>
                    <small>{run.pipelineId ?? "No pipeline"}</small>
                    <Signal
                      text={
                        outcome(run) === "recorded"
                          ? tr("Recorded only")
                          : (run.outcome ?? run.state)
                      }
                      tone={
                        outcome(run) === "recorded"
                          ? "muted"
                          : run.outcome === "failed"
                            ? "error"
                            : run.outcome === "ok"
                              ? "good"
                              : run.outcome === "partial"
                                ? "warning"
                                : "muted"
                      }
                    />
                  </button>
                </li>
              ))}
            </ul>
          )}
        </Panel>
        <Panel
          title={tr("Run details")}
          tools={
            runId && (
              <button
                type="button"
                disabled={!canRead}
                onClick={() => setRefresh(refresh + 1)}
              >
                {tr("Refresh trace")}
              </button>
            )
          }
        >
          <ErrorNotice
            error={detail?.runId === runId ? detail?.error : undefined}
          />
          {trace ? (
            <>
              <RunDiagnosis trace={trace} />
              <Trace
                key={trace.summary.runId}
                trace={trace}
                actions={actions}
              />
            </>
          ) : (
            <p className="empty">
              {runId && canRead
                ? tr("Loading run detail…")
                : tr(
                    "Select a run to inspect its decisions and action intents.",
                  )}
            </p>
          )}
        </Panel>
      </div>
    </>
  );
}
