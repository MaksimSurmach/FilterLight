import type { ConfigDocument, PipelineConfig } from "../generated/contracts";
import { useTranslate } from "../shared/language";
import { gameNames } from "../shared/ui";
import {
  effectCounts,
  effectDraft,
  effectPresets,
  ledAction,
} from "./light-effects";
import { actionLabel, eventOptions, isRgb } from "./pipeline-editor-model";

export function scenarioSummary(
  plan: PipelineConfig,
  config: ConfigDocument,
  tr: ReturnType<typeof useTranslate>,
) {
  const { trigger, actions } = plan;
  const game = trigger.game ? gameNames[trigger.game] : tr("Both games");
  const event = tr(
    eventOptions().find((option) => option.value === trigger.type)?.label ??
      trigger.type,
  );
  const names = trigger.name?.join(", ");
  const devices = [
    ...new Set(
      actions.map((a) => {
        const target =
          config.targets.find((t) => t.id === a.target)?.name ?? a.target;
        return a.action === ledAction && typeof a.params.entityId === "string"
          ? [target, a.params.entityId].join(" · ")
          : target;
      }),
    ),
  ].join(", ");
  const effects = actions
    .map((a) => {
      if (a.action !== ledAction) return tr(actionLabel(a.action));
      const draft = effectDraft(a);
      return [
        tr(effectPresets[draft.preset].name),
        tr("{duration} ms").replace(
          "{duration}",
          String(effectCounts(draft).totalMs),
        ),
      ].join(" · ");
    })
    .join(", ");
  const rgb = actions.find((a) => isRgb(a.params.rgb))?.params.rgb;
  return {
    game,
    event,
    names,
    devices,
    effects,
    color: isRgb(rgb) ? `rgb(${rgb.join(",")})` : undefined,
  };
}

type Step = "event" | "action";

export function ScenarioFlow({
  plan,
  config,
  step,
  onStep,
}: {
  plan: PipelineConfig;
  config: ConfigDocument;
  step: Step;
  onStep(step: Step): void;
}) {
  const tr = useTranslate();
  const { game, event, names, devices, effects } = scenarioSummary(
    plan,
    config,
    tr,
  );
  return (
    <div className="scenario-flow">
      {(["event", "action"] as const).map((id, i) => {
        const first = id === "event";
        const title = first ? tr("Event") : tr("Action");
        return (
          <button
            key={id}
            type="button"
            aria-pressed={id === step}
            onClick={() => onStep(id)}
          >
            <svg
              aria-hidden="true"
              width="36"
              height="36"
              viewBox="0 0 24 24"
              fill="none"
              stroke="currentColor"
              strokeWidth="1.7"
              strokeLinejoin="round"
            >
              <path
                d={
                  first
                    ? "M3 3h7v7H3z M14 14h7v7h-7z M10 6h7v8 M6 10v7h8"
                    : "M9 17c0-4-4-4-4-9a7 7 0 0 1 14 0c0 5-4 5-4 9z M10 21h4"
                }
              />
            </svg>
            <small>
              <span aria-hidden="true">0{i + 1} / </span>
              {title}
            </small>
            <strong aria-hidden="true">
              {first ? names || event : devices || tr("Add action")}
            </strong>
            <span aria-hidden="true">
              {first
                ? [game, names && event].filter(Boolean).join(" · ")
                : effects}
            </span>
          </button>
        );
      })}
    </div>
  );
}
