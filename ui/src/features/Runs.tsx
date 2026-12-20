import { useEffect, useState } from "react";
import { RpcError } from "../api/contracts";
import type { AppView, ConfigDocument, RunTrace } from "../generated/contracts";
import { ErrorNotice, Panel, Signal, timeLabel } from "../shared/ui";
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
  const [selection, setSelection] = useState<string>();
  const [detail, setDetail] = useState<{
    runId: string;
    trace?: RunTrace;
    error?: RpcError;
  }>();
  const [localTraces, setLocalTraces] = useState<RunTrace[]>([]);
  const [testing, setTesting] = useState(false);
  const recent = view.recentRuns;
  const summaries = [
    ...localTraces
      .filter(
        ({ summary }) => !recent.some((run) => run.runId === summary.runId),
      )
      .map(({ summary }) => summary),
    ...recent,
  ];
  const runId = selection ?? summaries[0]?.runId;
  const summary = summaries.find((entry) => entry.runId === runId);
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
          title="Test event"
          tools={
            <button type="button" onClick={() => setTesting(false)}>
              Close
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
                setSelection(traces[0].summary.runId);
                setTesting(false);
              }
            }}
          />
        </Panel>
      )}
      <div className="split runs-layout">
        <Panel
          title="Recent runs"
          tools={
            !testing && (
              <button
                type="button"
                className="outline"
                disabled={!actions.can("pipeline.testEvent")}
                onClick={() => setTesting(true)}
              >
                Test Event
              </button>
            )
          }
        >
          {summaries.length === 0 ? (
            <p className="empty">
              No runs yet. Listen for a matching game event or send a test
              event.
            </p>
          ) : (
            <ul className="selection-list">
              {summaries.map((run) => (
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
                      text={run.outcome ?? run.state}
                      tone={
                        run.outcome === "failed"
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
          title="Run details"
          tools={
            runId && (
              <button
                type="button"
                disabled={!canRead}
                onClick={() => setRefresh(refresh + 1)}
              >
                Refresh trace
              </button>
            )
          }
        >
          <ErrorNotice
            error={detail?.runId === runId ? detail?.error : undefined}
          />
          {trace ? (
            <Trace key={trace.summary.runId} trace={trace} actions={actions} />
          ) : (
            <p className="empty">
              {runId && canRead
                ? "Loading run detail…"
                : "Select a run to inspect its decisions and action intents."}
            </p>
          )}
        </Panel>
      </div>
    </>
  );
}
