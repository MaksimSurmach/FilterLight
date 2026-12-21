import { useState } from "react";
import type { EventRequest, RpcMethod } from "../api/contracts";
import type {
  EventType,
  Game,
  ModeEnum,
  PipelineConfig,
  RunTrace,
} from "../generated/contracts";
import { useTranslate } from "../shared/language";
import { ErrorNotice, Field, gameNames, Notice } from "../shared/ui";
import { useTask } from "../shared/useTask";
import type { ConfigActions } from "./configuration";
import { LocalClock, weekdays } from "./LocalClock";
import { Trace } from "./Trace";

const eventTypes = [
  ["drop", "Drop"],
  ["death", "Death"],
  ["zone_changed", "Zone changed"],
  ["game_started", "Game started"],
  ["game_exited", "Game exited"],
] as const satisfies readonly (readonly [EventType, string])[];

export function EventControls({
  actions,
  mode,
  kind,
  initial,
  draft,
  onTraces,
}: {
  actions: ConfigActions;
  mode: ModeEnum | undefined;
  kind: "dry" | "test";
  initial: EventRequest;
  draft?(): PipelineConfig;
  onTraces?(traces: RunTrace[]): void;
}) {
  const tr = useTranslate();

  const [game, setGame] = useState<Game>(initial.game);
  const [type, setType] = useState<EventType>(initial.type);
  const [name, setName] = useState(initial.name ?? "");
  const [localDay, setDay] = useState(0);
  const [localMinute, setMinute] = useState(720);
  const [burstCount, setBurstCount] = useState(1);
  const [spacingMs, setSpacing] = useState(100);
  const [zone, setZone] = useState("");
  const [town, setTown] = useState("");
  const [hideout, setHideout] = useState("");
  const [confirm, setConfirm] = useState(false);
  const [traces, setTraces] = useState<RunTrace[]>();
  const task = useTask();
  const dry = kind === "dry";
  const method: RpcMethod = dry ? "pipeline.dryRun" : "pipeline.testEvent";
  const validBurst =
    Number.isInteger(burstCount) &&
    burstCount >= 1 &&
    burstCount <= 16 &&
    Number.isInteger(spacingMs) &&
    spacingMs >= 0 &&
    spacingMs <= 10000;
  const available = actions.can(method) && !task.busy && (!draft || validBurst);
  const title = draft ? "Run simulation" : dry ? "Dry Run" : "Test Event";

  function request(send: boolean) {
    if (!available || (send && (mode !== "Live" || draft))) return;
    setTraces(undefined);
    void task.run(async () => {
      const event = { game, type, name: name.trim() || undefined };
      setConfirm(false);
      const result = send
        ? await actions.client.call("pipeline.testEvent", {
            ...event,
            confirmed: true,
          })
        : await actions.client.call("pipeline.dryRun", {
            ...event,
            ...(localDay ? { localDay, localMinute } : {}),
            ...(draft
              ? {
                  draft: draft(),
                  burstCount,
                  spacingMs,
                  zone: zone.trim() || undefined,
                  town: town === "" ? undefined : town === "yes",
                  hideout: hideout === "" ? undefined : hideout === "yes",
                }
              : {}),
          });
      setTraces(result);
      onTraces?.(result);
      return result.length ? undefined : "No pipelines matched the event.";
    });
  }

  return (
    <div className="event-controls">
      <p className="muted">
        {draft
          ? tr(
              "Replay this draft in isolation. Groups close in virtual time. Nothing is saved or sent. The event is marked as a test.",
            )
          : dry
            ? tr(
                "Simulate the event using saved pipelines. No actions are sent.",
              )
            : tr(
                "Send a synthetic event through the saved pipelines. Matching actions may reach your targets.",
              )}
      </p>
      {draft && (
        <div className="toolbar event-fields">
          <Field label={tr("Events in burst")}>
            <input
              type="number"
              min={1}
              max={16}
              value={Number.isFinite(burstCount) ? burstCount : ""}
              onChange={(event) =>
                setBurstCount(event.currentTarget.valueAsNumber)
              }
            />
          </Field>
          <Field label={tr("Spacing (ms)")}>
            <input
              type="number"
              min={0}
              max={10000}
              value={Number.isFinite(spacingMs) ? spacingMs : ""}
              onChange={(event) =>
                setSpacing(event.currentTarget.valueAsNumber)
              }
            />
          </Field>
          <Field label={tr("Zone")}>
            <input
              value={zone}
              maxLength={128}
              placeholder={tr("Unknown")}
              onChange={(event) => setZone(event.currentTarget.value)}
            />
          </Field>
          <Field label={tr("In town")}>
            <select
              value={town}
              onChange={(event) => setTown(event.currentTarget.value)}
            >
              <option value="">{tr("Unknown")}</option>
              <option value="yes">{tr("Yes")}</option>
              <option value="no">{tr("No")}</option>
            </select>
          </Field>
          <Field label={tr("In hideout")}>
            <select
              value={hideout}
              onChange={(event) => setHideout(event.currentTarget.value)}
            >
              <option value="">{tr("Unknown")}</option>
              <option value="yes">{tr("Yes")}</option>
              <option value="no">{tr("No")}</option>
            </select>
          </Field>
        </div>
      )}
      <div className="toolbar event-fields">
        <Field label={tr("Game")}>
          <select
            value={game}
            disabled={task.busy}
            onChange={(event) => {
              setGame(event.currentTarget.value === "poe2" ? "poe2" : "poe1");
              setConfirm(false);
            }}
          >
            {Object.entries(gameNames).map(([id, label]) => (
              <option key={id} value={id}>
                {label}
              </option>
            ))}
          </select>
        </Field>
        <Field label={tr("Event type")}>
          <select
            value={type}
            disabled={task.busy}
            onChange={(event) => {
              const option = eventTypes.find(
                ([value]) => value === event.currentTarget.value,
              );
              if (option) setType(option[0]);
              setConfirm(false);
            }}
          >
            {eventTypes.map(([id, label]) => (
              <option key={id} value={id}>
                {label}
              </option>
            ))}
          </select>
        </Field>
        <Field label={tr("Event name")}>
          <input
            value={name}
            disabled={task.busy}
            onChange={(event) => {
              setName(event.currentTarget.value);
              setConfirm(false);
            }}
          />
        </Field>
        {dry && (
          <>
            <Field label={tr("Simulated local day")}>
              <select
                value={localDay}
                onChange={(e) => setDay(Number(e.currentTarget.value))}
              >
                <option value={0}>{tr("Use current host time")}</option>
                {weekdays.map((day, i) => (
                  <option key={day} value={i + 1}>
                    {day}
                  </option>
                ))}
              </select>
            </Field>
            {localDay !== 0 && (
              <LocalClock
                label={tr("Simulated local time")}
                minute={localMinute}
                change={setMinute}
              />
            )}
          </>
        )}
        <button
          type="button"
          disabled={!available}
          onClick={() => {
            if (dry) request(false);
            else setConfirm(true);
          }}
        >
          {title}
        </button>
      </div>
      {confirm &&
        (mode !== "Live" ? (
          <Notice code="app.execution_suppressed" />
        ) : (
          <div className="confirm">
            <p>
              {tr(
                "Send this test event and allow its matching actions to run?",
              )}
            </p>
            <div className="toolbar">
              <button type="button" onClick={() => setConfirm(false)}>
                {tr("Cancel")}
              </button>
              <button
                type="button"
                className="primary"
                disabled={!available}
                onClick={() => request(true)}
              >
                {tr("Confirm Test Event")}
              </button>
            </div>
          </div>
        ))}
      <ErrorNotice error={task.error} />
      {draft && task.error?.code === "rpc.response_too_large" && (
        <p className="feedback" role="status">
          {tr(
            "Reduce the number of events in the burst and run the simulation again.",
          )}
        </p>
      )}
      {task.message && (
        <p className="feedback" role="status">
          {task.message}
        </p>
      )}
      {dry &&
        traces?.map((trace) => {
          if (!draft)
            return (
              <Trace
                key={trace.summary.runId}
                trace={trace}
                actions={actions}
              />
            );
          const branch = trace.steps.find((step) => step.branch)?.branch;
          return (
            <details
              key={trace.summary.runId}
              open={traces.length === 1 || trace.intents.length > 0}
              className="intent"
            >
              <summary>
                <strong>
                  {tr("Event")} {trace.summary.eventSeq}
                </strong>
                <span>
                  {branch && `${branch.toUpperCase()} · `}
                  {trace.intents.length
                    ? `${trace.intents.length} planned`
                    : trace.summary.state}
                </span>
              </summary>
              <Trace trace={trace} actions={actions} />
            </details>
          );
        })}
    </div>
  );
}
