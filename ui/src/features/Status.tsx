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
import {
  type ConfigActions,
  patchConfig,
  validateConfig,
} from "./configuration";
import { scenarioSummary } from "./ScenarioFlow";
import "./Status.css";

type Props = {
  openScenarios?(id?: string): void;
  openDevices?(): void;
  openNewScenario?(): void;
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

function Inventory({
  config,
  actions,
  view,
  openScenarios,
  openDevices,
  openNewScenario,
  openTargets,
}: Props) {
  const tr = useTranslate();
  const task = useTask();
  const names = new Map(config?.targets.map((t) => [t.id, t.name]));
  const targets = view.targets.map((t) => ({
    id: t.targetId,
    health: t.health,
    name: names.get(t.targetId) ?? t.targetId,
  }));
  const seen = new Set(targets.map((t) => t.id));
  const missing =
    config?.targets
      .filter((t) => !seen.has(t.id))
      .map((t) => ({ id: t.id, name: t.name, health: undefined })) ?? [];
  const connections = [...targets, ...missing];
  const enabled = config?.pipelines.filter((p) => p.enabled !== false).length;
  const healthy = targets.filter((t) => t.health.state === "Healthy").length;
  const metrics = [
    [
      tr("Scenarios"),
      enabled,
      config
        ? tr("{ready} of {total} enabled")
            .replace("{ready}", String(enabled))
            .replace("{total}", String(config.pipelines.length))
        : tr("Waiting for configuration…"),
      "M3 3h7v7H3z M14 14h7v7h-7z M10 6h7v8 M6 10v7h8",
    ],
    [
      tr("Connections"),
      healthy,
      tr("{ready} of {total} healthy")
        .replace("{ready}", String(healthy))
        .replace("{total}", String(connections.length)),
      "M3 7h6m4 0h8M3 17h9m4 0h5M9 5h4v4H9zM12 15h4v4h-4z",
    ],
    [
      tr("Recent runs"),
      view.recentRuns.length,
      view.recentRuns[0]
        ? timeLabel(view.recentRuns[0].startedAt)
        : tr("No runs yet."),
      "M1 12h6l3-9 4 18 3-9h6",
    ],
    [
      tr("Active problems"),
      view.problems.filter((p) => p.lifecycle === "Active").length,
      tr(view.summary.state),
      "M12 3 2 21h20L12 3 M12 9v5m0 2v2",
    ],
  ] as const;
  return (
    <>
      <dl className="status-metrics">
        {metrics.map(([label, count, copy, path]) => (
          <div key={path}>
            <dt>
              {label}
              <svg
                width="20"
                height="20"
                viewBox="0 0 24 24"
                fill="none"
                stroke="currentColor"
                strokeWidth="1.7"
                strokeLinejoin="round"
                aria-hidden="true"
              >
                <path d={path} />
              </svg>
            </dt>
            <dd>
              {count ?? "—"}
              <small>{copy}</small>
            </dd>
          </div>
        ))}
      </dl>
      <div className="status-inventory">
        <Panel
          title={tr("Scenarios")}
          tools={
            openNewScenario && (
              <button
                type="button"
                className="text-button"
                onClick={openNewScenario}
                disabled={!config}
              >
                {tr("New scenario")}
              </button>
            )
          }
        >
          <ErrorNotice error={task.error} />
          {config && config.pipelines.length === 0 && (
            <p className="empty">{tr("No scenarios yet.")}</p>
          )}
          {config?.pipelines.slice(0, 5).map((plan) => {
            const { color, names, event, devices } = scenarioSummary(
              plan,
              config,
              tr,
            );
            return (
              <div className="status-line" key={plan.id}>
                <button
                  className="status-plan"
                  type="button"
                  disabled={!openScenarios}
                  onClick={() => openScenarios?.(plan.id)}
                >
                  <span
                    aria-hidden="true"
                    className="status-orb"
                    style={{ backgroundColor: color }}
                  />
                  <span>
                    <strong>{plan.name}</strong>
                    <small>
                      {names || event} → {devices}
                    </small>
                  </span>
                </button>
                <button
                  type="button"
                  className="status-toggle"
                  role="switch"
                  aria-label={tr("Enable {name}").replace(
                    "{name}",
                    () => plan.name,
                  )}
                  aria-checked={plan.enabled !== false}
                  disabled={
                    task.busy ||
                    !actions.can("config.patch") ||
                    !actions.can("config.validate") ||
                    view.configRevision !== config.revision
                  }
                  onClick={() =>
                    void task.run(async () => {
                      const pipelines = config.pipelines.map((p) =>
                        p.id === plan.id
                          ? { ...p, enabled: p.enabled === false }
                          : p,
                      );
                      await validateConfig(actions, { ...config, pipelines });
                      await patchConfig(actions, config.revision, [
                        { op: "replace", path: "/pipelines", value: pipelines },
                      ]);
                      return undefined;
                    })
                  }
                />
              </div>
            );
          })}
          {openScenarios && (
            <button
              type="button"
              className="text-button status-all"
              onClick={() => openScenarios()}
            >
              {tr("All scenarios")}
            </button>
          )}
        </Panel>
        <Panel
          title={tr("Connection health")}
          tools={
            <button
              type="button"
              className="text-button"
              onClick={openDevices ?? openTargets}
            >
              {tr("All devices")}
            </button>
          }
        >
          {connections.length === 0 && (
            <p className="empty">{tr("No connections yet.")}</p>
          )}
          {connections.map(({ id, name, health }) => (
            <div className="status-line" key={id}>
              <strong>{name}</strong>
              <Signal
                text={tr(health?.state ?? "Unknown")}
                tone={
                  health?.state === "Healthy"
                    ? "good"
                    : health &&
                        ["Blocked", "Degraded", "Unavailable"].includes(
                          health.state,
                        )
                      ? "warning"
                      : "muted"
                }
              />
              {health?.checkedAt ? (
                <time
                  title={new Date(health.checkedAt).toLocaleString()}
                  dateTime={health.checkedAt}
                >
                  {timeLabel(health.checkedAt)}
                </time>
              ) : (
                <small>{tr("Not checked")}</small>
              )}
            </div>
          ))}
          <button
            type="button"
            className="text-button status-all"
            onClick={openTargets}
          >
            {tr("View targets")}
          </button>
        </Panel>
      </div>
    </>
  );
}
export function Status(props: Props) {
  const { actions, config, view, openSetup, openTargets } = props;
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
      <div className="status-banner">
        <div>
          <Signal text={tr(modeName)} tone={live ? "good" : "warning"} />
          <small>
            {live
              ? tr("Actions are enabled")
              : tr("External actions are suppressed")}
          </small>
        </div>
        <div>
          <Signal
            text={
              detectorState === "Healthy" ? tr("Listening") : tr(detectorState)
            }
            tone={
              detectorState === "Healthy"
                ? "good"
                : detectorState === "Degraded"
                  ? "warning"
                  : "muted"
            }
          />
          <small>{tr(detectorName)}</small>
        </div>
        <div className="status-games">
          {view.games.map(({ game }) => (
            <div key={game}>
              <strong>{gameNames[game]}</strong>
              <small>{config?.filters?.[game]?.generatedName}</small>
            </div>
          ))}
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
        </div>
        <div className="toolbar">
          {(["Paused", "LogOnly", "Live"] as const).map((mode) => (
            <button
              key={mode}
              className={
                mode === (live ? "Paused" : "Live") ? "primary" : "outline"
              }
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
        </div>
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
      <Inventory {...props} />
      <Problems
        problems={view.problems}
        actions={actions}
        openSetup={openSetup}
        openTargets={openTargets}
      />
      <Panel title={tr("Game and filter")}>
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
      <Diagnostics actions={actions} />
    </>
  );
}
