import { type ReactNode, useEffect, useState } from "react";
import type {
  DiscoveredEntity,
  ModeEnum,
  PipelineAction,
  RunTrace,
  TargetConfig,
} from "../generated/contracts";
import { ErrorNotice, Field } from "../shared/ui";
import { useTask } from "../shared/useTask";
import type { ConfigActions } from "./configuration";
import { LightDiscovery } from "./LightDiscovery";
import {
  defaultEffect,
  type EffectDraft,
  type EffectPreset,
  effectColors,
  effectCounts,
  effectDraft,
  effectLimits,
  effectParams,
  effectPresets,
  effectSupport,
  ledAction,
  validEffect,
} from "./light-effects";
import { RecipeLibrary } from "./RecipeLibrary";
import { Trace } from "./Trace";

export { ledAction } from "./light-effects";

const presets = Object.keys(effectPresets).filter((key): key is EffectPreset =>
  Object.hasOwn(effectPresets, key),
);
const sliders = [
  ["brightness", "Brightness", "%"],
  ["flashMs", "Flash duration (ms)", " ms"],
  ["repeatCount", "Repeat count", "×"],
] as const;

function EffectSample({
  draft,
  colored,
  preview,
}: {
  draft: EffectDraft;
  colored: boolean;
  preview: number;
}) {
  const { preset, brightness, flashMs, restore } = draft;
  const { repeatCount, totalMs } = effectCounts(draft);
  const { level, repeat } = effectPresets[preset];
  const alternating = preset === "flash" || preset === "pulse";
  const iterations = alternating ? repeatCount - 0.5 : repeatCount;
  const endOn = !restore && !repeat;
  return (
    <div className="led-sample">
      <div className="led-sample-info">
        <span>On-screen preview</span>
        <span>{totalMs} ms total</span>
      </div>
      <div
        className="led-sample-strip"
        data-idle-off={!preview && preset === "toggle" ? true : undefined}
        style={{
          color: colored ? draft.color : "#fff3d4",
          opacity: level ? brightness / 100 : 1,
        }}
        aria-hidden="true"
      >
        <span
          key={preview}
          data-effect={preview ? preset : undefined}
          data-end-on={endOn || undefined}
          style={{
            animationDuration: `${preset === "chase" ? Math.max(100, 1100 - draft.speed * 4) : flashMs * (repeat ? 2 : 1)}ms`,
            animationIterationCount:
              preset === "chase"
                ? flashMs / Math.max(100, 1100 - draft.speed * 4)
                : iterations,
          }}
        />
      </div>
    </div>
  );
}

export function LedEditor({
  standalone = false,
  targets,
  revision,
  selectedLight,
  chaseAvailable = true,
  initial,
  actions,
  mode,
  colorOptions,
  onApply,
  onCancel,
}: {
  standalone?: boolean;
  targets: TargetConfig[];
  revision: number;
  selectedLight?: DiscoveredEntity;
  chaseAvailable?: boolean;
  initial?: PipelineAction;
  actions: ConfigActions;
  mode: ModeEnum | undefined;
  colorOptions?: ReactNode;
  onApply?(value: PipelineAction): void;
  onCancel?(): void;
}) {
  const [targetId, setTargetId] = useState(
    initial?.target ?? targets[0]?.id ?? "",
  );
  const [draft, setDraft] = useState(() => effectDraft(initial, selectedLight));
  const [picked, setPicked] = useState(
    selectedLight ? { item: selectedLight, revision } : undefined,
  );
  const [preview, setPreview] = useState(0);
  const [confirmationRevision, setConfirmationRevision] = useState<number>();
  const [trace, setTrace] = useState<RunTrace>();
  const task = useTask();
  const target = targets.find((entry) => entry.id === targetId);
  const wled = target?.plugin === "wled";
  const selected = picked?.revision === revision ? picked.item : undefined;
  const { entityId, preset, color, flashMs, restore } = draft;
  const { level, repeat } = effectPresets[preset];
  const { repeatCount } = effectCounts(draft);
  const colored = level && (wled || draft.useColor);
  const rgbByEvent = initial?.params.rgbByEvent;
  const finalState = restore
    ? "Restores the reported previous state."
    : repeat
      ? "Ends off."
      : preset === "toggle"
        ? "Leaves power reversed."
        : "Leaves the light at this setting.";
  const valid = target && validEffect(draft, wled, selected);
  const live =
    !!valid &&
    actions.can("plugins.testAction") &&
    mode === "Live" &&
    !task.busy;
  const confirm = live && confirmationRevision === revision;

  useEffect(() => {
    if (!live) setConfirmationRevision(undefined);
  }, [live]);

  function reset() {
    setTrace(undefined);
    setConfirmationRevision(undefined);
    setPreview(0);
  }

  function change(patch: Partial<EffectDraft>) {
    reset();
    setDraft({ ...draft, ...patch });
  }

  function changeEntity(value: string) {
    setPicked(undefined);
    change({
      entityId: value,
      ...(selected && { restore: true, useColor: true }),
      ...(value.startsWith("switch.") && level && { preset: "pulse" }),
    });
  }

  return (
    <div className="led-editor">
      <fieldset disabled={task.busy}>
        <legend>Light effects</legend>
        <div className="led-destination">
          {onApply && !standalone && (
            <Field label="Lighting target">
              <select
                value={targetId}
                onChange={(event) => {
                  setTargetId(event.currentTarget.value);
                  setPicked(undefined);
                  change({
                    entityId: "",
                    restore: true,
                    useColor: true,
                    ...(preset === "chase" && { preset: "flash" }),
                  });
                }}
              >
                {!target && <option value={targetId}>Choose a target</option>}
                {targets.map((entry) => (
                  <option key={entry.id} value={entry.id}>
                    {entry.name}
                  </option>
                ))}
              </select>
            </Field>
          )}
          {!wled && (
            <Field label="Light entity">
              <input
                value={entityId}
                placeholder="light.desk_strip or switch.desk_lamp"
                spellCheck={false}
                onChange={(event) => changeEntity(event.currentTarget.value)}
              />
            </Field>
          )}
        </div>
        {!wled && (
          <p className="muted">Choose one light or switch in Home Assistant.</p>
        )}
        {target && !wled && onApply && !standalone && (
          <LightDiscovery
            key={`${target.id}-${revision}`}
            ledOnly
            targetId={target.id}
            revision={revision}
            actions={actions}
            choose={(item) => {
              setPicked({ item, revision });
              change({
                entityId: item.entityId,
                preset: effectSupport(item, preset)
                  ? preset
                  : defaultEffect(item),
                useColor: item.color,
                restore: item.restore,
              });
            }}
          />
        )}
        <fieldset className="led-presets" aria-label="Effect preset">
          {presets.map((id) => {
            if (id === "chase" && (!wled || !chaseAvailable)) return null;
            const option = effectPresets[id];
            const disabled = selected
              ? !effectSupport(selected, id)
              : !wled && entityId.startsWith("switch.") && option.level;
            return (
              <button
                key={id}
                type="button"
                disabled={disabled}
                aria-pressed={preset === id}
                onClick={() => change({ preset: id })}
              >
                <strong>{option.name}</strong>
                <small>{option.hint}</small>
              </button>
            );
          })}
        </fieldset>
        <RecipeLibrary
          draft={draft}
          valid={!!valid}
          actions={actions}
          selected={selected}
          wled={wled}
          chaseAvailable={chaseAvailable}
          change={change}
        />
        {preset === "chase" && (
          <Field label="Chase speed">
            <input
              type="range"
              min={1}
              max={255}
              aria-valuetext={String(draft.speed)}
              value={draft.speed}
              onChange={(event) =>
                change({ speed: Number(event.currentTarget.value) })
              }
            />
          </Field>
        )}
        <EffectSample draft={draft} colored={colored} preview={preview} />
        {level && !wled && (!selected || selected.color) && (
          <label className="check">
            <input
              type="checkbox"
              checked={draft.useColor}
              onChange={(event) =>
                change({ useColor: event.currentTarget.checked })
              }
            />
            Set color
          </label>
        )}
        {colored && (
          <div className="toolbar led-colors">
            <Field label="Color">
              <input
                type="color"
                value={color}
                onChange={(event) =>
                  change({ color: event.currentTarget.value })
                }
              />
            </Field>
            <code>{color.toUpperCase()}</code>
            {Object.entries(effectColors).map(([name, value]) => (
              <button
                type="button"
                aria-label={name}
                title={name}
                aria-pressed={color === value}
                key={name}
                style={{ backgroundColor: value }}
                onClick={() => change({ color: value })}
              />
            ))}
          </div>
        )}
        {colored && colorOptions}
        {sliders.map(([key, defaultLabel, unit]) => {
          if (
            (key === "brightness" && !level) ||
            (key === "repeatCount" && !repeat)
          )
            return null;
          const label =
            key !== "flashMs" || preset === "flash"
              ? defaultLabel
              : preset === "breathe"
                ? "Fade duration (ms)"
                : preset === "pulse"
                  ? "Pulse duration (ms)"
                  : "Hold duration (ms)";
          return (
            <div className="led-slider" key={key}>
              <Field label={label}>
                <input
                  type="range"
                  min={effectLimits[key].minimum}
                  max={effectLimits[key].maximum}
                  value={draft[key]}
                  aria-valuetext={draft[key] + unit}
                  onChange={(event) =>
                    change({ [key]: Number(event.currentTarget.value) })
                  }
                />
              </Field>
              <strong>
                {draft[key]}
                {unit}
              </strong>
            </div>
          );
        })}
        <label className="check">
          <input
            type="checkbox"
            checked={restore}
            disabled={selected?.restore === false}
            onChange={(event) =>
              change({ restore: event.currentTarget.checked })
            }
          />
          Restore previous state
        </label>
        <p className="muted">
          {selected?.restore === false &&
            "Home Assistant could not verify restoration. "}
          {(preset === "flash" || preset === "pulse") &&
            repeatCount > 1 &&
            `${flashMs} ms off between pulses. `}
          {preset === "breathe" && "Fade in and out at this duration. "}
          {preset === "toggle" && "The on-screen preview starts from off. "}
          {finalState}
        </p>
        <div className="toolbar">
          <button
            type="button"
            onClick={() => setPreview((count) => count + 1)}
          >
            Preview
          </button>
          <button
            type="button"
            disabled={!live}
            onClick={() => setConfirmationRevision(revision)}
          >
            Preview on light
          </button>
        </div>
        <p className="muted">
          Physical preview requires Live mode and confirmation. Device and
          network delays can affect timing.
          {colored &&
            rgbByEvent !== undefined &&
            " Preview uses the base color."}
        </p>
        {confirm && target && (
          <div className="confirm">
            <p>
              Run {effectPresets[preset].name} on{" "}
              {wled ? target.name : `${entityId} through ${target.name}`}?{" "}
              {finalState}
              {restore && " A connection failure can leave the light changed."}
            </p>
            <div className="toolbar">
              <button
                type="button"
                onClick={() => setConfirmationRevision(undefined)}
              >
                Cancel
              </button>
              <button
                type="button"
                className="primary"
                onClick={() =>
                  void task.run(async () => {
                    setConfirmationRevision(undefined);
                    setTrace(
                      await actions.client.call("plugins.testAction", {
                        targetId,
                        action: ledAction,
                        params: effectParams(draft, wled),
                        confirmed: true,
                        revision,
                      }),
                    );
                    return undefined;
                  })
                }
              >
                Confirm preview
              </button>
            </div>
          </div>
        )}
        {onApply && (
          <div className="toolbar">
            <button
              type="button"
              disabled={!valid}
              className="primary"
              onClick={() =>
                onApply({
                  ...initial,
                  target: targetId,
                  action: ledAction,
                  params: effectParams(draft, wled, rgbByEvent),
                })
              }
            >
              Apply to pipeline
            </button>
            <button type="button" onClick={onCancel}>
              Discard changes
            </button>
          </div>
        )}
      </fieldset>
      <ErrorNotice error={task.error} />
      {trace && (
        <>
          <button
            type="button"
            disabled={task.busy || !actions.can("runs.get")}
            onClick={() =>
              void task.run(async () => {
                setTrace(
                  await actions.client.call("runs.get", {
                    runId: trace.summary.runId,
                  }),
                );
                return undefined;
              })
            }
          >
            Refresh preview trace
          </button>
          <Trace trace={trace} test actions={actions} />
        </>
      )}
    </div>
  );
}
