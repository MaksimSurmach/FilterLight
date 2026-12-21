import { useState } from "react";
import type { IntentTrace, RunTrace } from "../generated/contracts";
import { renderCode } from "../shared/messages/catalog";
import { ErrorNotice, Signal } from "../shared/ui";
import { useTask } from "../shared/useTask";
import type { ConfigActions } from "./configuration";

const countSymbols: Readonly<Record<string, string>> = {
  gte: "≥",
  gt: ">",
  eq: "=",
  lt: "<",
  lte: "≤",
};

const explanations: Readonly<Record<string, string>> = {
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
          text={intent.state}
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
        {intent.reason && <p>{reasonText(intent.reason)}</p>}
        {fault && <p>{renderCode(fault.code, fault.details).text}</p>}
        <dl className="facts">
          {delivery && (
            <div>
              <dt>Delivery</dt>
              <dd>{delivery === "NotSent" ? "Not sent" : delivery}</dd>
            </div>
          )}
          {result && (
            <div>
              <dt>Latency</dt>
              <dd>{result.latencyMs} ms</dd>
            </div>
          )}
        </dl>
        {test && (
          <div className="observed">
            <p>Did you observe the action?</p>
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
                  {value ? "Observed" : "Not observed"}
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
          <dt>Event</dt>
          <dd>{summary.name ?? summary.type}</dd>
        </div>
        <div>
          <dt>Pipeline</dt>
          <dd>{summary.pipelineId ?? "None"}</dd>
        </div>
        <div>
          <dt>State</dt>
          <dd>{summary.outcome ?? summary.state}</dd>
        </div>
        <div>
          <dt>Mode</dt>
          <dd>
            {summary.mode === "DryRun"
              ? "Dry run"
              : summary.mode === "TestEvent"
                ? "Test event"
                : summary.mode}
          </dd>
        </div>
      </dl>
      {count > 1 && (
        <p className="trace-note">{count} events coalesced into one run.</p>
      )}
      {steps.length > 0 && (
        <details className="intent">
          <summary>
            <strong>Pipeline decisions</strong>
            <small>{steps.length}</small>
          </summary>
          <ol className="steps">
            {stepRows.map(({ step, key }) => (
              <li key={key}>
                <small>+{step.offsetMs} ms</small>
                <span>
                  {step.stageId ?? step.phase}
                  {step.decision && ` · ${step.decision}`}
                  {step.reason && ` · ${reasonText(step.reason)}`}
                  {step.cooldown && <span>Cooldown: {step.cooldown}</span>}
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
      <h3>Action intents</h3>
      {intents.length === 0 && (
        <p className="muted">No action intents were created.</p>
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
