import { useState } from "react";
import type { IntentTrace, RunTrace } from "../generated/contracts";
import { useMessages, useTranslate } from "../shared/language";
import { renderCode } from "../shared/messages/catalog";
import { ErrorNotice, Signal } from "../shared/ui";
import { useTask } from "../shared/useTask";
import { outcome } from "./ActivitySummary";
import type { ConfigActions } from "./configuration";

const countSymbols: Readonly<Record<string, string>> = {
  gte: "≥",
  gt: ">",
  eq: "=",
  lt: "<",
  lte: "≤",
};

const explanations: Readonly<Record<string, string>> = {
  log_only: "Recorded only",
  dry_run: "Preview only. No command was sent.",
  coalesced: "Combined with other matching events.",
  coalescing: "Waiting for the coalescing window to close.",
  throttled: "Skipped by the pipeline throttle.",
  invalidated: "The configuration or execution mode changed.",
  mode_suppressed: "Execution mode suppressed external actions.",
  cancelled: "The action was cancelled.",
  preempted: "A higher-priority action took precedence.",
  expired: "The action could not start before its deadline.",
  queue_full: "The target queue was full.",
  condition_false: "The pipeline condition evaluated to false.",
  unknown_context: "The condition needed game context that was unavailable.",
};

function reasonText(reason: string) {
  const name = reason.split(".").at(-1) ?? reason;
  return Object.hasOwn(explanations, name)
    ? explanations[name]
    : reason.replaceAll("_", " ");
}

function Intent({
  intent,
  runId,
  test,
  actions,
}: {
  intent: IntentTrace;
  runId: string;
  test: boolean;
  actions: ConfigActions;
}) {
  const tr = useTranslate();
  const translations = useMessages();

  const task = useTask();
  const [recorded, setObserved] = useState<boolean>();
  const observed =
    recorded ??
    (typeof intent.observed === "boolean" ? intent.observed : undefined);
  const result = intent.result;
  const fault = result?.outcome.fault;
  const delivery = result?.delivery ?? intent.delivery;
  return (
    <details className="intent" open>
      <summary>
        <strong>{intent.targetId}</strong>
        <Signal
          text={
            intent.reason === "runtime.dry_run" ? tr("Planned") : intent.state
          }
          tone={
            intent.state === "Failed"
              ? "error"
              : intent.state === "Done"
                ? "good"
                : "muted"
          }
        />
      </summary>
      <div className="intent-body">
        {intent.action && <strong>{intent.action}</strong>}
        {intent.reason && <p>{tr(reasonText(intent.reason))}</p>}
        {fault && (
          <p>{renderCode(fault.code, fault.details, translations).text}</p>
        )}
        <dl className="facts">
          {delivery && (
            <div>
              <dt>{tr("Delivery")}</dt>
              <dd>{delivery === "NotSent" ? tr("Not sent") : delivery}</dd>
            </div>
          )}
          {result && (
            <div>
              <dt>{tr("Latency")}</dt>
              <dd>
                {result.latencyMs} {tr("ms")}
              </dd>
            </div>
          )}
        </dl>
        {test && (
          <div className="observed">
            <p>{tr("Did you observe the action?")}</p>
            <div className="toolbar">
              {([true, false] as const).map((value) => (
                <button
                  key={String(value)}
                  type="button"
                  aria-pressed={observed === value}
                  disabled={!actions.can("tests.feedback") || task.busy}
                  onClick={() =>
                    void task.run(async () => {
                      await actions.client.call("tests.feedback", {
                        runId,
                        intentId: intent.intentId,
                        observed: value,
                      });
                      setObserved(value);
                      return value
                        ? "Observed feedback recorded."
                        : "Not observed feedback recorded.";
                    })
                  }
                >
                  {value ? tr("Observed") : tr("Not observed")}
                </button>
              ))}
            </div>
            <ErrorNotice error={task.error} />
            {task.message && (
              <p className="feedback" role="status">
                {task.message}
              </p>
            )}
          </div>
        )}
      </div>
    </details>
  );
}

export function Trace({
  trace,
  actions,
  test = false,
}: {
  trace: RunTrace;
  actions: ConfigActions;
  test?: boolean;
}) {
  const tr = useTranslate();

  const { summary, steps, intents } = trace;
  const count = summary.count;
  const occurrences = new Map<string, number>();
  const stepRows = steps.map((step) => {
    const identity = JSON.stringify(step);
    const count = occurrences.get(identity) ?? 0;
    occurrences.set(identity, count + 1);
    return { step, key: `${identity}/${count}` };
  });
  return (
    <div className="trace">
      <dl className="facts">
        <div>
          <dt>{tr("Event")}</dt>
          <dd>{summary.name ?? summary.type}</dd>
        </div>
        <div>
          <dt>{tr("Pipeline")}</dt>
          <dd>{summary.pipelineId ?? "None"}</dd>
        </div>
        <div>
          <dt>{tr("State")}</dt>
          <dd>
            {summary.mode === "DryRun" && intents.length
              ? tr("Planned")
              : outcome(summary) === "recorded"
                ? tr("Recorded only")
                : (summary.outcome ?? summary.state)}
          </dd>
        </div>
        <div>
          <dt>{tr("Mode")}</dt>
          <dd>
            {summary.mode === "DryRun"
              ? tr("Dry run")
              : summary.mode === "TestEvent"
                ? tr("Test event")
                : summary.mode}
          </dd>
        </div>
      </dl>
      {count > 1 && (
        <p className="trace-note">
          {count} {tr("events coalesced into one run.")}
        </p>
      )}
      {steps.length > 0 && (
        <details className="intent" open={summary.mode === "DryRun"}>
          <summary>
            <strong>{tr("Pipeline decisions")}</strong>
            <small>{steps.length}</small>
          </summary>
          <ol className="steps">
            {stepRows.map(({ step, key }) => (
              <li key={key}>
                <small>
                  +{step.offsetMs} {tr("ms")}
                </small>
                <span>
                  {step.branch
                    ? `IF → ${step.branch.toUpperCase()}`
                    : (step.stageId ?? step.phase)}
                  {step.decision && ` · ${step.decision}`}
                  {step.reason && ` · ${tr(reasonText(step.reason))}`}
                  {step.cooldown && (
                    <span>
                      {tr("Cooldown:")} {step.cooldown}
                    </span>
                  )}
                  {step.countChecks?.length ? (
                    <small>
                      {step.countChecks
                        .map(
                          (check) =>
                            `Count ${check.actual} ${countSymbols[check.op] ?? check.op} ${check.value} (${check.matched ? "true" : "false"})`,
                        )
                        .join(" · ")}
                    </small>
                  ) : null}
                </span>
              </li>
            ))}
          </ol>
        </details>
      )}
      <h3>{tr("Action intents")}</h3>
      {intents.length === 0 && (
        <p className="muted">{tr("No action intents were created.")}</p>
      )}
      {intents.map((intent) => (
        <Intent
          key={JSON.stringify([summary.runId, intent.intentId])}
          intent={intent}
          runId={summary.runId}
          test={test || summary.mode === "TestEvent"}
          actions={actions}
        />
      ))}
    </div>
  );
}
