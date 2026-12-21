import { useState } from "react";
import type {
  AppView,
  ConfigDocument,
  Game,
  Problem,
} from "../generated/contracts";
import { renderProblem } from "../shared/messages/catalog";
import { ErrorNotice, gameNames, Panel, Signal, timeLabel } from "../shared/ui";
import { useTask } from "../shared/useTask";
import type { ConfigActions } from "./configuration";

type Props = {
  actions: ConfigActions;
  config?: ConfigDocument;
  view: AppView;
  openSetup(): void;
  openTargets(): void;
};

type Operation = "sources.recheck" | "sources.restart" | "filters.regenerate";
function GameControl({
  game,
  method,
  actions,
}: {
  game: Game;
  method: Operation;
  actions: ConfigActions;
}) {
  const task = useTask();
  const [confirm, setConfirm] = useState(false);
  const generate = method === "filters.regenerate";
  const label = generate
    ? "Regenerate filter copy"
    : method === "sources.restart"
      ? "Restart detector"
      : "Recheck detector";
  return (
    <div>
      <button
        type="button"
        disabled={!actions.can(method) || task.busy}
        onClick={() => {
          if (generate && !confirm) {
            setConfirm(true);
            return;
          }
          setConfirm(false);
          void task.run(async () => {
            await actions.client.call(method, { game });
            return generate
              ? "Copy regenerated. Reload it in the game."
              : method === "sources.restart"
                ? "Detector restarted."
                : "Detector rechecked.";
          });
        }}
      >
        {task.busy ? "Working…" : confirm ? "Confirm regeneration" : label}
      </button>
      {confirm && (
        <>
          <p>
            Replace the generated copy with the saved rules? Your source stays
            unchanged.
          </p>
          <button type="button" onClick={() => setConfirm(false)}>
            Cancel
          </button>
        </>
      )}
      <ErrorNotice error={task.error} />
      {task.message && <small role="status">{task.message}</small>}
    </div>
  );
}

function Diagnostics({ actions }: { actions: ConfigActions }) {
  const task = useTask();
  const [report, setReport] = useState("");
  return (
    <div>
      <button
        type="button"
        disabled={!actions.can("diagnostics.export") || task.busy}
        onClick={() => {
          setReport("");
          void task.run(async () => {
            setReport(await actions.client.call("diagnostics.export", {}));
            return "Redacted diagnostics ready. Select the report and press Ctrl+C.";
          });
        }}
      >
        {task.busy ? "Preparing…" : "Export diagnostics"}
      </button>
      <ErrorNotice error={task.error} />
      {task.message && <small role="status">{task.message}</small>}
      {report && (
        <textarea
          className="small-code"
          aria-label="Redacted diagnostics"
          value={report}
          readOnly
          onFocus={(event) => event.currentTarget.select()}
        />
      )}
    </div>
  );
}

function Problems({
  problems,
  actions,
  openSetup,
  openTargets,
}: {
  openSetup(): void;
  openTargets(): void;
  problems: Problem[];
  actions: ConfigActions;
}) {
  const task = useTask();
  const active = problems.filter(({ lifecycle }) => lifecycle === "Active");
  return (
    <Panel
      title="Problems"
      tools={<span className="muted">{active.length} active</span>}
    >
      <ErrorNotice error={task.error} />
      {task.message && <small role="status">{task.message}</small>}
      {active.length === 0 ? (
        <p className="empty">No active problems.</p>
      ) : (
        <ul className="problem-list">
          {active.map((problem) => {
            const game = problem.subject.game;
            const targetId = problem.subject.targetId;
            const remedies = new Set(
              problem.actions.map((action) => action.kind),
            );
            if (problem.code === "filter.source_changed")
              remedies.add("RegenerateFilter");
            const message = renderProblem(
              problem.code,
              problem.severity,
              problem.details,
            );
            return (
              <li key={problem.id}>
                <Signal
                  text={message.severity}
                  tone={problem.severity === "Warning" ? "warning" : "error"}
                />
                <div>
                  <span>{message.text}</span>
                  <small>
                    {timeLabel(problem.lastSeen)}
                    {problem.occurrences > 1 &&
                      ` · ${problem.occurrences} occurrences`}
                  </small>
                  <div className="toolbar">
                    {Array.from(remedies, (kind) => {
                      switch (kind) {
                        case "CopyDiagnostics":
                          return <Diagnostics key={kind} actions={actions} />;
                        case "RegenerateFilter":
                          return game ? (
                            <GameControl
                              key={kind}
                              actions={actions}
                              game={game}
                              method="filters.regenerate"
                            />
                          ) : (
                            <button
                              key={kind}
                              type="button"
                              onClick={openSetup}
                            >
                              Review filters
                            </button>
                          );
                        case "SelectFolder":
                          return (
                            <button
                              key={kind}
                              type="button"
                              onClick={openSetup}
                            >
                              Choose folder
                            </button>
                          );
                        case "ReplaceSecret":
                          return (
                            <button
                              key={kind}
                              type="button"
                              onClick={openTargets}
                            >
                              Edit credentials
                            </button>
                          );
                        case "OpenSettings":
                          return (
                            <button
                              key={kind}
                              type="button"
                              onClick={game ? openSetup : openTargets}
                            >
                              {game ? "Review game settings" : "Open settings"}
                            </button>
                          );
                        case "Retry":
                        case "Restart":
                          if (game)
                            return (
                              <GameControl
                                key={kind}
                                actions={actions}
                                game={game}
                                method={
                                  kind === "Retry"
                                    ? "sources.recheck"
                                    : "sources.restart"
                                }
                              />
                            );
                          if (targetId && kind === "Retry")
                            return (
                              <button
                                key={kind}
                                type="button"
                                disabled={
                                  !actions.can("health.check") || task.busy
                                }
                                onClick={() =>
                                  void task.run(async () => {
                                    await actions.client.call("health.check", {
                                      subject: { kind: "Target", targetId },
                                    });
                                    return "Target check requested.";
                                  })
                                }
                              >
                                {task.busy ? "Checking…" : "Check target"}
                              </button>
                            );
                          return (
                            <details key={kind}>
                              <summary>Restart instructions</summary>Exit
                              FilterLight from the tray, then reopen the
                              application.
                            </details>
                          );
                        default:
                          return null;
                      }
                    })}
                  </div>
                </div>
                {problem.acknowledgedAt ? (
                  <small>Acknowledged</small>
                ) : (
                  <button
                    disabled={!actions.can("problems.ack") || task.busy}
                    type="button"
                    onClick={() =>
                      void task.run(async () => {
                        await actions.client.call("problems.ack", {
                          problemId: problem.id,
                        });
                        return undefined;
                      })
                    }
                  >
                    Acknowledge
                  </button>
                )}
              </li>
            );
          })}
        </ul>
      )}
    </Panel>
  );
}

export function Status({
  actions,
  config,
  view,
  openSetup,
  openTargets,
}: Props) {
  const task = useTask();
  const [confirmLive, setConfirmLive] = useState(false);
  const live = view.summary.mode === "Live";
  const detectors = view.sources.filter(
    (source) => source.detector && source.detector !== "none",
  );
  const detector =
    detectors.find((source) => source.health.state === "Healthy") ??
    detectors.find((source) => source.health.state === "Degraded") ??
    detectors[0];
  const detectorName =
    detector?.detector === "cloudfiles"
      ? "Cloud Files"
      : detector?.detector === "oplock"
        ? "Oplock"
        : "No active detector";
  const detectorState = detector?.health.state ?? "Waiting";
  const readyTargets = view.targets.filter(
    (target) => target.health.state === "Healthy",
  );
  const critical = view.problems.filter(
    (problem) =>
      problem.lifecycle === "Active" && problem.severity === "Critical",
  ).length;
  const modeName =
    view.summary.mode === "LogOnly" ? "Log only" : view.summary.mode;
  return (
    <>
      {critical > 0 && (
        <div className="notice critical" role="alert">
          <strong>Critical</strong>
          <span>
            {critical === 1
              ? "One critical problem needs attention."
              : `${critical} critical problems need attention.`}
          </span>
        </div>
      )}
      <ErrorNotice error={task.error} />
      <dl className="readouts">
        <div>
          <dt>Execution</dt>
          <dd>
            <Signal text={modeName} tone={live ? "good" : "warning"} />
          </dd>
          <small>
            {live ? "Actions are enabled" : "External actions are suppressed"}
          </small>
        </div>
        <div>
          <dt>Detector</dt>
          <dd>
            <Signal
              text={detectorState === "Healthy" ? "Listening" : detectorState}
              tone={
                detectorState === "Healthy"
                  ? "good"
                  : detectorState === "Degraded"
                    ? "warning"
                    : "muted"
              }
            />
          </dd>
          <small>{detectorName}</small>
        </div>
        <div>
          <dt>Targets</dt>
          <dd>
            <Signal
              text={`${readyTargets.length} of ${view.targets.length} healthy`}
              tone={readyTargets.length ? "good" : "muted"}
            />
          </dd>
          <button type="button" className="text-button" onClick={openTargets}>
            View targets
          </button>
        </div>
      </dl>
      <Panel
        title="Game and filter"
        tools={
          <button
            type="button"
            className="outline"
            disabled={!config}
            onClick={openSetup}
          >
            {config?.ui?.wizardCompleted ? "Edit setup" : "Set up FilterLight"}
          </button>
        }
      >
        {view.games.length === 0 ? (
          <p className="empty">
            No game configured. Add a game and an item filter to get started.
          </p>
        ) : (
          <ul className="game-list">
            {view.games.map(({ game, filter, sessions }) => (
              <li key={game}>
                <div>
                  <strong>{gameNames[game] ?? "Unknown game"}</strong>
                  {sessions.length ? (
                    sessions.map((session) => (
                      <small
                        key={`${session.sessionId.pid}/${session.sessionId.processStartTime}`}
                      >
                        Running · PID {session.sessionId.pid} ·{" "}
                        {session.context.zone === "Unknown"
                          ? "Zone unknown"
                          : session.context.zone}
                      </small>
                    ))
                  ) : (
                    <small>No active session</small>
                  )}
                </div>
                <div>
                  <strong>
                    {config?.filters?.[game]?.generatedName ?? "Item filter"}
                  </strong>
                  {filter.selection === "Other" && (
                    <small>
                      Another filter is selected. Open setup to review the
                      source and transfer matching lighting rules.
                    </small>
                  )}
                  {filter.selection === "Ours" && filter.loaded !== "Ours" && (
                    <small>
                      Generated copy selected. Reload in game to confirm
                      loading.
                    </small>
                  )}
                  {filter.selection === "None" && (
                    <small>
                      No filter selected. Choose the generated copy in game.
                    </small>
                  )}
                  {config?.filters?.[game]?.source.path && (
                    <small>
                      Tracked original:{" "}
                      {config.filters[game]?.source.path?.split("\\").pop()}
                    </small>
                  )}
                  <small>
                    Saved selection: {filter.selection} · Loaded:{" "}
                    {filter.loaded}
                  </small>
                  <small>
                    FilterLight sound:{" "}
                    {filter.observedOurSound === true
                      ? "Observed"
                      : filter.observedOurSound === false
                        ? "Not observed"
                        : "Unknown"}
                  </small>
                </div>
                <div className="toolbar">
                  <GameControl
                    actions={actions}
                    game={game}
                    method="sources.recheck"
                  />
                  <GameControl
                    actions={actions}
                    game={game}
                    method="sources.restart"
                  />
                  {config?.filters?.[game] && (
                    <GameControl
                      actions={actions}
                      game={game}
                      method="filters.regenerate"
                    />
                  )}
                </div>
              </li>
            ))}
          </ul>
        )}
        {view.sources.length > 0 && (
          <ul className="sub-list">
            {view.sources.map(({ game, source, health, detector }) => (
              <li key={`${game}/${source}`}>
                <span>
                  {gameNames[game]} · {source}
                  {detector ? ` · ${detector}` : ""}
                </span>
                <Signal
                  text={health.state}
                  tone={health.state === "Healthy" ? "good" : "muted"}
                />
              </li>
            ))}
          </ul>
        )}
      </Panel>
      <Problems
        problems={view.problems}
        actions={actions}
        openSetup={openSetup}
        openTargets={openTargets}
      />
      <div className="toolbar">
        {(["Paused", "LogOnly", "Live"] as const).map((mode) => (
          <button
            key={mode}
            type="button"
            disabled={
              !actions.can("app.setMode") ||
              task.busy ||
              view.summary.mode === mode
            }
            onClick={() => {
              setConfirmLive(mode === "Live");
              if (mode !== "Live")
                void task.run(async () => {
                  await actions.client.call("app.setMode", { mode });
                  return undefined;
                });
            }}
          >
            {mode === "Paused"
              ? "Pause"
              : mode === "LogOnly"
                ? "Log only"
                : "Resume live"}
          </button>
        ))}
        <button
          type="button"
          disabled={!actions.can("health.checkAll") || task.busy}
          onClick={() =>
            void task.run(async () => {
              await actions.client.call("health.checkAll", {});
              return "Health check requested.";
            })
          }
        >
          Check health
        </button>
        <Diagnostics actions={actions} />
      </div>
      {confirmLive && (
        <div className="confirm">
          <p>
            Resume live execution? Matching events can send actions to your
            targets.
          </p>
          <div className="toolbar">
            <button type="button" onClick={() => setConfirmLive(false)}>
              Cancel
            </button>
            <button
              type="button"
              className="primary"
              disabled={!actions.can("app.setMode") || task.busy}
              onClick={() =>
                void task.run(async () => {
                  await actions.client.call("app.setMode", { mode: "Live" });
                  setConfirmLive(false);
                  return undefined;
                })
              }
            >
              Confirm live execution
            </button>
          </div>
        </div>
      )}
      {task.message && (
        <p className="feedback" role="status">
          {task.message}
        </p>
      )}
    </>
  );
}
