import { useEffect, useState } from "react";
import ledSchema from "../../../schemas/plugins/home-assistant/led-flash.json";
import type {
  ModeEnum,
  PipelineAction,
  RunTrace,
  TargetConfig,
} from "../generated/contracts";
import { ErrorNotice, Field } from "../shared/ui";
import { useTask } from "../shared/useTask";
import type { ConfigActions } from "./configuration";
import { Trace } from "./Trace";
import { LightDiscovery } from "./LightDiscovery";
import type { DiscoveredEntity } from "../generated/contracts";

export const ledAction = "led_flash";
const limits = ledSchema.properties;
const lightId = new RegExp(limits.entityId.pattern);
const presets = {
  Gold: "#ffb52e",
  Coral: "#ff5047",
  Violet: "#aa67ff",
  Blue: "#359cff",
  Mint: "#42efac",
  White: "#ffffff",
};

function toHex(value: unknown) {
  if (
    !Array.isArray(value) ||
    value.length !== 3 ||
    !value.every(
      (n: unknown) =>
        typeof n === "number" && Number.isInteger(n) && n >= 0 && n <= 255,
    )
  )
    return presets.Gold;
  return (
    "#" + value.map((n: number) => n.toString(16).padStart(2, "0")).join("")
  );
}

const sliders = [
  ["brightness", "Brightness", "%"],
  ["flashMs", "Flash duration (ms)", " ms"],
  ["repeatCount", "Repeat count", "×"],
] as const;

export function LedEditor({
  targets,
  revision,
  selectedLight,
  initial,
  actions,
  mode,
  onApply,
  onCancel,
}: {
  targets: TargetConfig[];
  revision: number;
  selectedLight?: DiscoveredEntity;
  initial?: PipelineAction;
  actions: ConfigActions;
  mode: ModeEnum | undefined;
  onApply?(value: PipelineAction): void;
  onCancel?(): void;
}) {
  const p = initial?.params;
  const [targetId, setTargetId] = useState(
    initial?.target ?? targets[0]?.id ?? "",
  );
  const target = targets.find((t) => t.id === targetId);
  const [entityId, setEntity] = useState(
    selectedLight?.entityId ??
      (typeof p?.entityId === "string" ? p.entityId : ""),
  );
  const [color, setColor] = useState(toHex(p?.rgb));
  const [values, setValues] = useState({
    brightness: typeof p?.brightness === "number" ? p.brightness : 70,
    flashMs: typeof p?.flashMs === "number" ? p.flashMs : 500,
    repeatCount: typeof p?.repeatCount === "number" ? p.repeatCount : 2,
  });
  const [restore, setRestore] = useState(
    selectedLight?.restore ?? p?.restore !== false,
  );
  const [preview, setPreview] = useState(0);
  const [confirm, setConfirm] = useState(false);
  const [trace, setTrace] = useState<RunTrace>();
  const task = useTask();
  const { brightness, flashMs, repeatCount } = values;
  const valid =
    target &&
    lightId.test(entityId) &&
    entityId !== limits.entityId.not.const &&
    sliders.every(
      ([key]) =>
        Number.isInteger(values[key]) &&
        values[key] >= limits[key].minimum &&
        values[key] <= limits[key].maximum,
    );
  const live =
    valid && actions.can("plugins.testAction") && mode === "Live" && !task.busy;
  useEffect(() => {
    if (!live) setConfirm(false);
  }, [live]);
  const rgb = [1, 3, 5].map((i) => Number.parseInt(color.slice(i, i + 2), 16));
  const params = { entityId, rgb, ...values, restore };
  function reset() {
    setTrace(undefined);
    setConfirm(false);
    setPreview(0);
  }

  return (
    <div className="led-editor">
      <fieldset disabled={task.busy}>
        <legend>LED flash</legend>
        <div className="led-destination">
          {onApply && (
            <Field label="Home Assistant target">
              <select
                value={targetId}
                onChange={(e) => {
                  reset();
                  setTargetId(e.currentTarget.value);
                  setEntity("");
                }}
              >
                {!target && <option value={targetId}>Choose a target</option>}
                {targets.map((t) => (
                  <option key={t.id} value={t.id}>
                    {t.name}
                  </option>
                ))}
              </select>
            </Field>
          )}
          <Field label="Light entity">
            <input
              value={entityId}
              placeholder="light.desk_strip"
              spellCheck={false}
              onChange={(e) => {
                reset();
                setEntity(e.currentTarget.value);
              }}
            />
          </Field>
        </div>
        <p className="muted">
          Choose a single color light in Home Assistant. Groups and scenes are
          unsupported.
        </p>
        {target && onApply && (
          <LightDiscovery
            key={`${target.id}-${revision}`}
            ledOnly
            targetId={target.id}
            revision={revision}
            actions={actions}
            choose={(item) => {
              reset();
              setEntity(item.entityId);
              setRestore(item.restore);
            }}
          />
        )}
        <div className="led-sample" aria-hidden="true">
          <span
            key={preview}
            className={preview ? "pulsing" : ""}
            style={{
              color,
              opacity: brightness / 100,
              animationDuration: `${flashMs * 2}ms`,
              animationIterationCount: repeatCount - 0.5,
            }}
          />
        </div>
        <div className="toolbar led-colors">
          <Field label="Color">
            <input
              type="color"
              value={color}
              onChange={(e) => {
                reset();
                setColor(e.currentTarget.value);
              }}
            />
          </Field>
          <code>{color.toUpperCase()}</code>
          {Object.entries(presets).map(([name, value]) => (
            <button
              type="button"
              aria-label={name}
              title={name}
              aria-pressed={color === value}
              key={name}
              style={{ backgroundColor: value }}
              onClick={() => {
                reset();
                setColor(value);
              }}
            />
          ))}
        </div>
        {sliders.map(([key, label, unit]) => (
          <div className="led-slider" key={key}>
            <Field label={label}>
              <input
                type="range"
                min={limits[key].minimum}
                max={limits[key].maximum}
                value={values[key]}
                aria-valuetext={values[key] + unit}
                onChange={(e) => {
                  reset();
                  setValues({
                    ...values,
                    [key]: Number(e.currentTarget.value),
                  });
                }}
              />
            </Field>
            <strong>
              {values[key]}
              {unit}
            </strong>
          </div>
        ))}
        <label className="check">
          <input
            type="checkbox"
            checked={restore}
            onChange={(e) => {
              reset();
              setRestore(e.currentTarget.checked);
            }}
          />
          Restore previous state
        </label>
        <p className="muted">
          {repeatCount > 1 && `${flashMs} ms off between flashes. `}
          {(2 * repeatCount - 1) * flashMs} ms total before network delays.{" "}
          {restore
            ? "Returns to the reported color and brightness, or off if it started off."
            : "Turns the light off after the last flash."}
        </p>
        <div className="toolbar">
          <button type="button" onClick={() => setPreview((n) => n + 1)}>
            Preview
          </button>
          <button
            type="button"
            disabled={!live}
            onClick={() => setConfirm(true)}
          >
            Preview on light
          </button>
        </div>
        <p className="muted">
          Preview runs on screen only. Physical preview requires Live mode and
          confirmation.
        </p>
        {confirm && live && (
          <div className="confirm">
            <p>
              Flash {entityId} through {target.name}{" "}
              {repeatCount === 1 ? "once" : `${repeatCount} times`} at{" "}
              {brightness}%?{" "}
              {restore
                ? "If the connection fails, you may need to restore it manually."
                : "The light will turn off after the last flash."}
            </p>
            <div className="toolbar">
              <button type="button" onClick={() => setConfirm(false)}>
                Cancel
              </button>
              <button
                type="button"
                className="primary"
                onClick={() =>
                  void task.run(async () => {
                    setConfirm(false);
                    setTrace(
                      await actions.client.call("plugins.testAction", {
                        targetId,
                        action: ledAction,
                        params,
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
                  params,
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
