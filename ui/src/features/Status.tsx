import { useState } from "react";
import type {
  AppView,
  ConfigDocument,
  Game,
  Problem,
} from "../generated/contracts";
import { useMessages, useTranslate } from "../shared/language";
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
  const tr = useTranslate();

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
        {task.busy
          ? tr("Working…")
          : confirm
            ? tr("Confirm regeneration")
            : tr(label)}
      </button>
      {confirm && (
        <>
          <p>
            {tr(
              "Replace the generated copy with the saved rules? Your source stays unchanged.",
            )}
          </p>
          <button type="button" onClick={() => setConfirm(false)}>
            {tr("Cancel")}
          </button>
        </>
      )}
      <ErrorNotice error={task.error} />
      {task.message && <small role="status">{task.message}</small>}
    </div>
  );
}

function Diagnostics({ actions }: { actions: ConfigActions }) {
  const tr = useTranslate();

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
        {task.busy ? tr("Preparing…") : tr("Export diagnostics")}
      </button>
      <ErrorNotice error={task.error} />
      {task.message && <small role="status">{task.message}</small>}
      {report && (
        <textarea
          className="small-code"
          aria-label={tr("Redacted diagnostics")}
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
  const tr = useTranslate();

  const task = useTask();
  const translations = useMessages();
  const active = problems.filter(({ lifecycle }) => lifecycle === "Active");
  return (
    <Panel
      title={tr("Problems")}
      tools={
        <span className="muted">
          {active.length} {tr("active")}
        </span>
      }
    >
      <ErrorNotice error={task.error} />
      {task.message && <small role="status">{task.message}</small>}
      {active.length === 0 ? (
        <p className="empty">{tr("No active problems.")}</p>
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
              translations,
            );
            return (
              <li key={problem.id}>
                <Signal
                  text={tr(message.severity)}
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
                              {tr("Review filters")}
                            </button>
                          );
                        case "SelectFolder":
                          return (
                            <button
                              key={kind}
                              type="button"
                              onClick={openSetup}
                            >
                              {tr("Choose folder")}
                            </button>
                          );
                        case "ReplaceSecret":
                          return (
                            <button
                              key={kind}
                              type="button"
                              onClick={openTargets}
                            >
                              {tr("Edit credentials")}
                            </button>
                          );
                        case "OpenSettings":
                          return (
                            <button
                              key={kind}
                              type="button"
                              onClick={game ? openSetup : openTargets}
                            >
                              {game
                                ? tr("Review game settings")
                                : tr("Open settings")}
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
                                {task.busy
                                  ? tr("Checking…")
                                  : tr("Check target")}
                              </button>
                            );
                          return (
                            <details key={kind}>
                              <summary>{tr("Restart instructions")}</summary>
                              {tr(
                                "Exit FilterLight from the tray, then reopen the application.",
                              )}
                            </details>
                          );
                        default:
                          return null;
                      }
                    })}
                  </div>
                </div>
                {problem.acknowledgedAt ? (
                  <small>{tr("Acknowledged")}</small>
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
                    {tr("Acknowledge")}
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
  const tr = useTranslate();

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
          <strong>{tr("Critical")}</strong>
          <span>
            {critical === 1
              ? tr("One critical problem needs attention.")
              : `${critical} critical problems need attention.`}
          </span>
        </div>
      )}
      <ErrorNotice error={task.error} />
      <dl className="readouts">
        <div>
          <dt>{tr("Execution")}</dt>
          <dd>
            <Signal text={tr(modeName)} tone={live ? "good" : "warning"} />
          </dd>
          <small>
            {live
              ? tr("Actions are enabled")
              : tr("External actions are suppressed")}
          </small>
        </div>
        <div>
          <dt>{tr("Detector")}</dt>
          <dd>
            <Signal
              text={
                detectorState === "Healthy"
                  ? tr("Listening")
                  : tr(detectorState)
              }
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
          <dt>{tr("Targets")}</dt>
          <dd>
            <Signal
              text={tr("{ready} of {total} healthy")
                .replace("{ready}", String(readyTargets.length))
                .replace("{total}", String(view.targets.length))}
              tone={readyTargets.length ? "good" : "muted"}
            />
          </dd>
          <button type="button" className="text-button" onClick={openTargets}>
            {tr("View targets")}
          </button>
        </div>
      </dl>
      <Panel
        title={tr("Game and filter")}
        tools={
          <button
            type="button"
            className="outline"
            disabled={!config}
            onClick={openSetup}
          >
            {config?.ui?.wizardCompleted
              ? tr("Edit setup")
              : tr("Set up FilterLight")}
          </button>
        }
      >
        {view.games.length === 0 ? (
          <p className="empty">
            {tr(
              "No game configured. Add a game and an item filter to get started.",
            )}
          </p>
        ) : (
          <ul className="game-list">
            {view.games.map(({ game, filter, sessions }) => (
              <li key={game}>
                <div>
                  <strong>{gameNames[game] ?? tr("Unknown game")}</strong>
                  {sessions.length ? (
                    sessions.map((session) => (
                      <small
                        key={`${session.sessionId.pid}/${session.sessionId.processStartTime}`}
                      >
                        {tr("Running · PID")} {session.sessionId.pid} ·{" "}
                        {session.context.zone === "Unknown"
                          ? tr("Zone unknown")
                          : session.context.zone}
                      </small>
                    ))
                  ) : (
                    <small>{tr("No active session")}</small>
                  )}
                </div>
                <div>
                  <strong>
                    {config?.filters?.[game]?.generatedName ??
                      tr("Item filter")}
                  </strong>
                  {filter.selection === "Other" && (
                    <small>
                      {tr(
                        "Another filter is selected. Open setup to review the source and transfer matching lighting rules.",
                      )}
                    </small>
                  )}
                  {filter.selection === "Ours" && filter.loaded !== "Ours" && (
                    <small>
                      {tr(
                        "Generated copy selected. Reload in game to confirm loading.",
                      )}
                    </small>
                  )}
                  {filter.selection === "None" && (
                    <small>
                      {tr(
                        "No filter selected. Choose the generated copy in game.",
                      )}
                    </small>
                  )}
                  {config?.filters?.[game]?.source.path && (
                    <small>
                      {tr("Tracked original:")}{" "}
                      {config.filters[game]?.source.path?.split("\\").pop()}
                    </small>
                  )}
                  <small>
                    {tr("Saved selection:")} {tr(filter.selection)}{" "}
                    {tr("· Loaded:")} {tr(filter.loaded)}
                  </small>
                  <small>
                    {tr("FilterLight sound:")}{" "}
                    {filter.observedOurSound === true
                      ? tr("Observed")
                      : filter.observedOurSound === false
                        ? tr("Not observed")
                        : tr("Unknown")}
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
                  text={tr(health.state)}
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
              ? tr("Pause")
              : mode === "LogOnly"
                ? tr("Log only")
                : tr("Resume live")}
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
          {tr("Check health")}
        </button>
        <Diagnostics actions={actions} />
      </div>
      {confirmLive && (
        <div className="confirm">
          <p>
            {tr(
              "Resume live execution? Matching events can send actions to your targets.",
            )}
          </p>
          <div className="toolbar">
            <button type="button" onClick={() => setConfirmLive(false)}>
              {tr("Cancel")}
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
              {tr("Confirm live execution")}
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
