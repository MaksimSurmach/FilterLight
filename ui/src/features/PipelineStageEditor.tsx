import { useId } from "react";
import pipelineSchema from "../../../schemas/config/pipeline-config.schema.json";
import type { PipelineCondition, PipelineStage } from "../generated/contracts";
import { useTranslate } from "../shared/language";
import { Field } from "../shared/ui";
import { LocalClock, weekdays } from "./LocalClock";
import { eventOptions, gameOptions } from "./pipeline-editor-model";

const knownZones = [
  "Lioneye's Watch",
  "The Forest Encampment",
  "The Sarn Encampment",
  "Highgate",
  "Oriath",
  "Karui Shores",
  "Clearfell Encampment",
  "Kingsmarch",
  "Hideout",
  "Celestial Hideout",
  "Shoreline Hideout",
  "Canal Hideout",
  "Felled Hideout",
  "Limestone Hideout",
  "Shrine Hideout",
];
const operators = [
  ["context.isTown", "In town", { "context.isTown": false }],
  ["context.isHideout", "In hideout", { "context.isHideout": false }],
  ["context.zone", "Zone name", { "context.zone": "" }],
  ["context.zones", "Any of these zones", { "context.zones": [""] }],
  [
    "time.local",
    "Active hours (local)",
    { "time.local": { startMinute: 1080, endMinute: 1380 } },
  ],
  ["event.game", "Event game", { "event.game": "poe1" }],
  ["event.type", "Event type", { "event.type": "drop" }],
  ["event.name", "Event name", { "event.name": "" }],
  ["event.test", "Test event", { "event.test": false }],
  ["event.count", "Event count", { "event.count": { op: "gte", value: 3 } }],
  ["all", "AND · All of these", { all: [{ "context.isTown": false }] }],
  ["any", "OR · Any of these", { any: [{ "context.isTown": false }] }],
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

export function ConditionEditor({
  value,
  change,
  depth = 1,
}: {
  value: PipelineCondition;
  change(value: PipelineCondition): void;
  depth?: number;
}) {
  const tr = useTranslate();

  const suggestions = useId();
  const zones = value["context.zones"];
  const hours = value["time.local"];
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
        <Field label={tr("Condition")}>
          <select
            value={operator}
            onChange={(event) => {
              const entry = operators.find(
                ([key]) => key === event.currentTarget.value,
              );
              if (!entry) return;
              const selected = entry[0];
              if (selected === "all" || selected === "any") {
                change({ [selected]: grouping ? children : [value] });
              } else if (selected === "not") {
                change({ not: value });
              } else change(entry[2]);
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
                {tr(label)}
              </option>
            ))}
          </select>
        </Field>
        {(zones || operator === "context.zone") && (
          <datalist id={suggestions}>
            {knownZones.map((zone) => (
              <option key={zone} value={zone} />
            ))}
          </datalist>
        )}
        {zones && (
          <div>
            {zones.map((zone, index) => (
              // biome-ignore lint/suspicious/noArrayIndexKey: Controlled inputs retain focus as zone text changes.
              <div className="toolbar" key={index}>
                <Field label={`Zone ${index + 1}`}>
                  <input
                    list={suggestions}
                    value={zone}
                    required
                    onChange={(event) =>
                      change({
                        "context.zones": zones.map((current, i) =>
                          i === index ? event.currentTarget.value : current,
                        ),
                      })
                    }
                  />
                </Field>
                {zones.length > 1 && (
                  <button
                    type="button"
                    onClick={() =>
                      change({
                        "context.zones": zones.filter((_, i) => i !== index),
                      })
                    }
                  >
                    {tr("Remove zone")}
                  </button>
                )}
              </div>
            ))}
            <button
              type="button"
              disabled={zones.length >= 32}
              onClick={() => change({ "context.zones": [...zones, ""] })}
            >
              {tr("Add zone")}
            </button>
          </div>
        )}
        {hours && (
          <div>
            <div className="toolbar">
              <LocalClock
                label={tr("Starts at")}
                minute={hours.startMinute}
                change={(startMinute) =>
                  change({ "time.local": { ...hours, startMinute } })
                }
              />
              <LocalClock
                label={tr("Ends at")}
                minute={hours.endMinute}
                change={(endMinute) =>
                  change({ "time.local": { ...hours, endMinute } })
                }
              />
            </div>
            <p className="muted">
              {tr(
                "Select start days or leave blank for every day. Earlier end times cross midnight. Equal times span 24 hours.",
              )}
            </p>
            <div className="toolbar">
              {weekdays.map((day, i) => (
                <label className="check" key={day}>
                  <input
                    type="checkbox"
                    checked={hours.weekdays?.includes(i + 1) ?? false}
                    onChange={(event) => {
                      const days = hours.weekdays ?? [];
                      const picked = event.currentTarget.checked
                        ? [...days, i + 1]
                        : days.filter((d) => d !== i + 1);
                      change({
                        "time.local": {
                          ...hours,
                          weekdays: picked.length ? picked : undefined,
                        },
                      });
                    }}
                  />
                  {day}
                </label>
              ))}
            </div>
          </div>
        )}
        {count && (
          <>
            <Field label={tr("Comparison")}>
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
                    {tr(label)}
                  </option>
                ))}
              </select>
            </Field>
            <Field label={tr("Count threshold")}>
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
              {tr(
                "Each event starts at 1. To count a group, place this IF after Group events and choose “At the end of the window”.",
              )}
            </p>
          </>
        )}
        {choices.length > 0 && (
          <Field label={tr("Equals")}>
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
                  {tr(label)}
                </option>
              ))}
            </select>
          </Field>
        )}
        {(operator === "context.zone" || operator === "event.name") && (
          <Field label={tr("Equals")}>
            <input
              list={operator === "context.zone" ? suggestions : undefined}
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
              {index > 0 && (
                <strong>{operator === "all" ? tr("AND") : tr("OR")}</strong>
              )}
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
                  {tr("Remove condition")}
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
            {tr("Add condition")}
          </button>
          {depth + 1 < maxDepth && (
            <button
              type="button"
              onClick={() =>
                change({
                  [operator]: [
                    ...children,
                    {
                      [operator === "all" ? "any" : "all"]: [
                        { "context.isTown": false },
                      ],
                    },
                  ],
                })
              }
            >
              {operator === "all" ? tr("Add OR group") : tr("Add AND group")}
            </button>
          )}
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
  const tr = useTranslate();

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
          <Field label={tr("When context is unknown")}>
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
              <option value="skip">{tr("Skip this run")}</option>
              <option value="pass">{tr("Continue this run")}</option>
            </select>
          </Field>
        </>
      );
    case "coalesce":
      return (
        <>
          <div className="pipeline-fields">
            <Field label={tr("Window (ms)")}>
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
            <Field label={tr("When to continue")}>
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
                <option value="leading">{tr("On the first event")}</option>
                <option value="trailing">
                  {tr("At the end of the window")}
                </option>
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
            {tr("Group each event name separately")}
          </label>
          <p className="muted">
            {tr("Use 10–10,000 ms or 0 to turn grouping off.")}
          </p>
        </>
      );
    case "throttle":
      return (
        <>
          <Field label={tr("Cooldown scope")}>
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
              <option value="interval">{tr("Time interval")}</option>
              <option value="zone">{tr("Once per zone visit")}</option>
              <option value="session">{tr("Once per game session")}</option>
            </select>
          </Field>
          {stage.cooldownScope === "zone" ? (
            <Field label={tr("When zone is unknown")}>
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
                <option value="skip">{tr("Skip this run")}</option>
                <option value="pass">
                  {tr("Continue without a cooldown")}
                </option>
              </select>
            </Field>
          ) : (
            stage.cooldownScope !== "session" && (
              <Field label={tr("Minimum interval between runs (ms)")}>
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
          <Field label={tr("Shared cooldown name (optional)")}>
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
            {tr("Separate cooldown per event name")}
          </label>
          <p className="muted">
            {tr(
              "Use the same name, scope and grouping across pipelines to share a cooldown. The first run claims it even if a later action fails. Intervals allow up to 24 hours. Zero disables the interval.",
            )}
          </p>
        </>
      );
    case "require_game_session":
      return null;
  }
}
