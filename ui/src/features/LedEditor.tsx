import { type ReactNode, useEffect, useState } from "react";
import type {
  ConfigDocument,
  DiscoveredEntity,
  ModeEnum,
  PipelineAction,
  RunTrace,
  TargetConfig,
} from "../generated/contracts";
import { useTranslate } from "../shared/language";
import { ErrorNotice, Field } from "../shared/ui";
import { useTask } from "../shared/useTask";
import type { ConfigActions } from "./configuration";
import { Wave, ColorPalette } from "./ActionPreview";
import { LightDiscovery } from "./LightDiscovery";
import {
  defaultEffect,
  type EffectDraft,
  type EffectPreset,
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
  const tr = useTranslate();

  const { preset, brightness, flashMs, restore } = draft;
  const { repeatCount, totalMs } = effectCounts(draft);
  const { level, repeat } = effectPresets[preset];
  const alternating = preset === "flash" || preset === "pulse";
  const iterations = alternating ? repeatCount - 0.5 : repeatCount;
  const endOn = !restore && !repeat;
  return (
    <div className="led-sample">
      <div className="led-sample-info">
        <span>{tr("Timeline")}</span>
        <span>
          {totalMs} {tr("ms total")}
        </span>
      </div>
      <Wave draft={draft} />
      <div className="led-sample-info">
        <span>{tr("On-screen preview")}</span>
        <strong>{tr(effectPresets[preset].name)}</strong>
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
  library,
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
  library?: ConfigDocument;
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
  const tr = useTranslate();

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
  const valid = library
    ? validEffect(draft, true)
    : target && validEffect(draft, wled, selected);
  const live =
    !library &&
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
    const next = { ...draft, ...patch };
    // Chase is a direct WLED effect and always requires an RGB color.
    if (next.preset === "chase") next.useColor = true;
    setDraft(next);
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
        <legend>{tr("Light effects")}</legend>
        {!library && (
          <>
            <div className="led-destination">
              {onApply && !standalone && (
                <Field label={tr("Lighting target")}>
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
                    {!target && (
                      <option value={targetId}>{tr("Choose a target")}</option>
                    )}
                    {targets.map((entry) => (
                      <option key={entry.id} value={entry.id}>
                        {entry.name}
                      </option>
                    ))}
                  </select>
                </Field>
              )}
              {!wled && (
                <Field label={tr("Light entity")}>
                  <input
                    value={entityId}
                    placeholder={tr("light.desk_strip or switch.desk_lamp")}
                    spellCheck={false}
                    onChange={(event) =>
                      changeEntity(event.currentTarget.value)
                    }
                  />
                </Field>
              )}
            </div>
            {!wled && (
              <p className="muted">
                {tr("Choose one light or switch in Home Assistant.")}
              </p>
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
          </>
        )}
        <div className="led-workbench">
          <div className="led-controls">
            <fieldset className="led-presets" aria-label={tr("Effect preset")}>
              {presets.map((id) => {
                if (id === "chase" && !library && (!wled || !chaseAvailable))
                  return null;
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
                    <Wave
                      small
                      draft={{
                        ...draft,
                        preset: id,
                        brightness: 100,
                        repeatCount: 2,
                      }}
                    />
                    <strong>{tr(option.name)}</strong>
                    <small>{tr(option.hint)}</small>
                  </button>
                );
              })}
            </fieldset>
            {preset === "chase" && (
              <Field label={tr("Chase speed")}>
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

            {level &&
              preset !== "chase" &&
              !wled &&
              (!selected || selected.color) && (
                <label className="check">
                  <input
                    type="checkbox"
                    checked={draft.useColor}
                    onChange={(event) =>
                      change({ useColor: event.currentTarget.checked })
                    }
                  />
                  {tr("Set color")}
                </label>
              )}
            {colored && (
              <ColorPalette
                color={color}
                choose={(color) => change({ color })}
              />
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
                  <Field label={tr(label)}>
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
              {tr("Restore previous state")}
            </label>
          </div>
          <div className="led-monitor">
            <EffectSample draft={draft} colored={colored} preview={preview} />
            <p className="muted">
              {selected?.restore === false &&
                tr("Home Assistant could not verify restoration. ")}
              {(preset === "flash" || preset === "pulse") &&
                repeatCount > 1 &&
                tr("{duration} ms off between pulses.").replace(
                  "{duration}",
                  String(flashMs),
                ) + " "}
              {preset === "breathe" && tr("Fade in and out at this duration. ")}
              {preset === "toggle" &&
                tr("The on-screen preview starts from off. ")}
              {tr(finalState)}
            </p>
            <div className="toolbar">
              <button
                type="button"
                onClick={() => setPreview((count) => count + 1)}
              >
                {tr("Preview")}
              </button>
              {!library && (
                <button
                  type="button"
                  disabled={!live}
                  onClick={() => setConfirmationRevision(revision)}
                >
                  {tr("Preview on light")}
                </button>
              )}
            </div>
            {!library && (
              <p className="muted">
                {tr(
                  "Physical preview requires Live mode and confirmation. Device and network delays can affect timing.",
                )}
                {colored &&
                  rgbByEvent !== undefined &&
                  tr(" Preview uses the base color.")}
              </p>
            )}
            {confirm && target && (
              <div className="confirm">
                <p>
                  {tr("Run {effect} on {target}?")
                    .replace("{effect}", () => tr(effectPresets[preset].name))
                    .replace("{target}", () =>
                      wled
                        ? target.name
                        : tr("{entity} through {target}").replace(
                            /\{entity\}|\{target\}/g,
                            (token) =>
                              token === "{entity}" ? entityId : target.name,
                          ),
                    )}{" "}
                  {tr(finalState)}
                  {restore &&
                    tr(" A connection failure can leave the light changed.")}
                </p>
                <div className="toolbar">
                  <button
                    type="button"
                    onClick={() => setConfirmationRevision(undefined)}
                  >
                    {tr("Cancel")}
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
                    {tr("Confirm preview")}
                  </button>
                </div>
              </div>
            )}
            <RecipeLibrary
              draft={draft}
              library={library}
              valid={!!valid}
              actions={actions}
              selected={selected}
              wled={wled}
              chaseAvailable={chaseAvailable}
              change={change}
            />
          </div>
        </div>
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
              {tr("Apply to pipeline")}
            </button>
            <button type="button" onClick={onCancel}>
              {tr("Discard changes")}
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
            {tr("Refresh preview trace")}
          </button>
          <Trace trace={trace} test actions={actions} />
        </>
      )}
    </div>
  );
}
