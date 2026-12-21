import pipelineSchema from "../../../schemas/config/pipeline-config.schema.json";
import type { PipelineCondition, PipelineStage } from "../generated/contracts";
import { Field } from "../shared/ui";
import { eventOptions, gameOptions } from "./pipeline-editor-model";

const operators = [
  ["context.isTown", "In town", { "context.isTown": false }],
  ["context.isHideout", "In hideout", { "context.isHideout": false }],
  ["context.zone", "Zone name", { "context.zone": "" }],
  ["event.game", "Event game", { "event.game": "poe1" }],
  ["event.type", "Event type", { "event.type": "drop" }],
  ["event.name", "Event name", { "event.name": "" }],
  ["event.test", "Test event", { "event.test": false }],
  ["event.count", "Event count", { "event.count": { op: "gte", value: 3 } }],
  ["all", "All of these", { all: [{ "context.isTown": false }] }],
  ["any", "Any of these", { any: [{ "context.isTown": false }] }],
  ["not", "Negate", { not: { "context.isTown": true } }],
] as const satisfies readonly (readonly [
  keyof PipelineCondition,
  string,
  PipelineCondition,
])[];

const countLimits =
  pipelineSchema.definitions.condition.properties["event.count"].properties
    .value;
const countComparisons = [
  ["gte", "At least"],
  ["gt", "More than"],
  ["eq", "Exactly"],
  ["lt", "Less than"],
  ["lte", "At most"],
] as const;
const maxDepth = 8; // Mirrors the core's condition compiler.
type Operator = (typeof operators)[number][0];

function choicesFor(operator: Operator) {
  switch (operator) {
    case "event.game":
      return gameOptions();
    case "event.type":
      return eventOptions();
    case "context.isTown":
    case "context.isHideout":
    case "event.test":
      return [
        { value: true, label: "Yes" },
        { value: false, label: "No" },
      ];
    default:
      return [];
  }
}

function ConditionEditor({
  value,
  change,
  depth = 1,
}: {
  value: PipelineCondition;
  change(value: PipelineCondition): void;
  depth?: number;
}) {
  const operator =
    operators.find(([key]) => value[key] !== undefined)?.[0] ??
    "context.isTown";
  const choices = choicesFor(operator);
  const count = value["event.count"];
  const grouping = operator === "all" || operator === "any";
  const children = grouping ? (value[operator] ?? []) : [];
  return (
    <div className="pipeline-expression">
      <div className="pipeline-fields">
        <Field label="Condition">
          <select
            value={operator}
            onChange={(event) => {
              const entry = operators.find(
                ([key]) => key === event.currentTarget.value,
              );
              if (entry) change(entry[2]);
            }}
          >
            {operators.map(([key, label]) => (
              <option
                value={key}
                key={key}
                disabled={
                  depth >= maxDepth &&
                  (key === "all" || key === "any" || key === "not")
                }
              >
                {label}
              </option>
            ))}
          </select>
        </Field>
        {count && (
          <>
            <Field label="Comparison">
              <select
                value={count.op}
                onChange={(event) => {
                  const op = countComparisons.find(
                    ([key]) => key === event.currentTarget.value,
                  )?.[0];
                  if (op) change({ "event.count": { ...count, op } });
                }}
              >
                {countComparisons.map(([op, label]) => (
                  <option key={op} value={op}>
                    {label}
                  </option>
                ))}
              </select>
            </Field>
            <Field label="Count threshold">
              <input
                type="number"
                step={1}
                min={countLimits.minimum}
                max={countLimits.maximum}
                value={count.value || ""}
                required
                onChange={(event) =>
                  change({
                    "event.count": {
                      ...count,
                      value: event.currentTarget.valueAsNumber || 0,
                    },
                  })
                }
              />
            </Field>
            <p className="muted">
              Each event starts at 1. To count a group, place this IF after
              Group events and choose “At the end of the window”.
            </p>
          </>
        )}
        {choices.length > 0 && (
          <Field label="Equals">
            <select
              value={String(value[operator])}
              onChange={(event) => {
                const choice = choices.find(
                  ({ value }) => String(value) === event.currentTarget.value,
                );
                if (choice) change({ [operator]: choice.value });
              }}
            >
              {choices.map(({ value, label }) => (
                <option key={String(value)} value={String(value)}>
                  {label}
                </option>
              ))}
            </select>
          </Field>
        )}
        {(operator === "context.zone" || operator === "event.name") && (
          <Field label="Equals">
            <input
              value={value[operator] ?? ""}
              onChange={(event) =>
                change({ [operator]: event.currentTarget.value })
              }
            />
          </Field>
        )}
      </div>
      {grouping && (
        <div className="pipeline-subconditions">
          {children.map((child, index) => (
            // Conditions have no configured identity. Rows represent expression positions.
            // biome-ignore lint/suspicious/noArrayIndexKey: The rows have no local state.
            <div className="pipeline-condition-child" key={index}>
              <ConditionEditor
                value={child}
                change={(next) =>
                  change({
                    [operator]: children.map((item, current) =>
                      current === index ? next : item,
                    ),
                  })
                }
                depth={depth + 1}
              />
              {children.length > 1 && (
                <button
                  type="button"
                  className="text-button"
                  onClick={() =>
                    change({
                      [operator]: children.filter(
                        (_, current) => current !== index,
                      ),
                    })
                  }
                >
                  Remove condition
                </button>
              )}
            </div>
          ))}
          <button
            type="button"
            onClick={() =>
              change({
                [operator]: [...children, { "context.isTown": false }],
              })
            }
          >
            Add condition
          </button>
        </div>
      )}
      {operator === "not" && value.not && (
        <div className="pipeline-subconditions">
          <ConditionEditor
            value={value.not}
            change={(not) => change({ not })}
            depth={depth + 1}
          />
        </div>
      )}
    </div>
  );
}

export function PipelineStageEditor({
  stage,
  onChange,
}: {
  stage: PipelineStage;
  onChange(stage: PipelineStage): void;
}) {
  const maxThrottle =
    pipelineSchema.definitions.throttleStage.properties.throttleMs.maximum;
  switch (stage.use) {
    case "condition":
      return (
        <>
          <ConditionEditor
            value={stage.if ?? { "context.isTown": false }}
            change={(condition) => onChange({ ...stage, if: condition })}
          />
          <Field label="When context is unknown">
            <select
              value={stage.unknownContext ?? "skip"}
              onChange={(event) =>
                onChange({
                  ...stage,
                  unknownContext:
                    event.currentTarget.value === "pass" ? "pass" : "skip",
                })
              }
            >
              <option value="skip">Skip this run</option>
              <option value="pass">Continue this run</option>
            </select>
          </Field>
        </>
      );
    case "coalesce":
      return (
        <>
          <div className="pipeline-fields">
            <Field label="Window (ms)">
              <input
                type="number"
                min={0}
                max={10000}
                step={1}
                value={stage.windowMs ?? ""}
                onChange={(event) =>
                  onChange({
                    ...stage,
                    windowMs: event.currentTarget.value
                      ? event.currentTarget.valueAsNumber
                      : undefined,
                  })
                }
              />
            </Field>
            <Field label="When to continue">
              <select
                value={stage.edge}
                onChange={(event) =>
                  onChange({
                    ...stage,
                    edge:
                      event.currentTarget.value === "trailing"
                        ? "trailing"
                        : "leading",
                  })
                }
              >
                <option value="leading">On the first event</option>
                <option value="trailing">At the end of the window</option>
              </select>
            </Field>
          </div>
          <label className="check">
            <input
              type="checkbox"
              checked={stage.groupBy === "name"}
              onChange={(event) =>
                onChange({
                  ...stage,
                  groupBy: event.currentTarget.checked ? "name" : undefined,
                })
              }
            />
            Group each event name separately
          </label>
          <p className="muted">Use 10–10,000 ms or 0 to turn grouping off.</p>
        </>
      );
    case "throttle":
      return (
        <>
          <Field label="Cooldown scope">
            <select
              value={stage.cooldownScope ?? "interval"}
              onChange={(event) => {
                const value = event.currentTarget.value;
                onChange({
                  ...stage,
                  cooldownScope:
                    value === "zone" || value === "session"
                      ? value
                      : "interval",
                  throttleMs: value === "interval" ? 1000 : 0,
                  unknownContext: undefined,
                });
              }}
            >
              <option value="interval">Time interval</option>
              <option value="zone">Once per zone visit</option>
              <option value="session">Once per game session</option>
            </select>
          </Field>
          {stage.cooldownScope === "zone" ? (
            <Field label="When zone is unknown">
              <select
                value={stage.unknownContext ?? "skip"}
                onChange={(event) =>
                  onChange({
                    ...stage,
                    unknownContext:
                      event.currentTarget.value === "pass" ? "pass" : "skip",
                  })
                }
              >
                <option value="skip">Skip this run</option>
                <option value="pass">Continue without a cooldown</option>
              </select>
            </Field>
          ) : (
            stage.cooldownScope !== "session" && (
              <Field label="Minimum interval between runs (ms)">
                <input
                  type="number"
                  min={0}
                  max={maxThrottle}
                  step={1}
                  value={stage.throttleMs ?? ""}
                  onChange={(event) =>
                    onChange({
                      ...stage,
                      throttleMs: event.currentTarget.value
                        ? event.currentTarget.valueAsNumber
                        : undefined,
                    })
                  }
                />
              </Field>
            )
          )}
          <Field label="Shared cooldown name (optional)">
            <input
              value={stage.sharedCooldown ?? ""}
              onChange={(e) =>
                onChange({
                  ...stage,
                  sharedCooldown: e.currentTarget.value || undefined,
                })
              }
            />
          </Field>
          <label className="check">
            <input
              type="checkbox"
              checked={stage.groupBy === "name"}
              onChange={(e) =>
                onChange({
                  ...stage,
                  groupBy: e.currentTarget.checked ? "name" : undefined,
                })
              }
            />
            Separate cooldown per event name
          </label>
          <p className="muted">
            Use the same name, scope and grouping across pipelines to share a
            cooldown. The first run claims it even if a later action fails.
            Intervals allow up to 24 hours. Zero disables the interval.
          </p>
        </>
      );
    case "require_game_session":
      return null;
  }
}
