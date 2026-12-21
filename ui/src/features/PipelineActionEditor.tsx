import { useState } from "react";
import { isRecord, RpcError } from "../api/contracts";
import type {
  LightInventory,
  ModeEnum,
  PipelineAction,
  Plugin,
  PluginManifest,
  TargetConfig,
} from "../generated/contracts";
import { useTranslate } from "../shared/language";
import {
  ErrorNotice,
  Field,
  parseJson,
  pluginNames,
  textValue,
} from "../shared/ui";
import { useTask } from "../shared/useTask";
import { defaultAction, defaultParams, miBoxerAction } from "./action-defaults";
import type { ConfigActions } from "./configuration";
import { serviceDefaults, serviceParams } from "./ha-actions";
import { LedEditor, ledAction } from "./LedEditor";
import { PipelineEventColors } from "./PipelineEventColors";
import {
  actionIds,
  actionLabel,
  isEventColorMap,
  type Rgb,
} from "./pipeline-editor-model";

type Params = PipelineAction["params"];

export function isLightingPlugin(plugin: Plugin | undefined) {
  return plugin === "home-assistant" || plugin === "wled";
}

const textFields: Record<string, readonly (readonly [string, string])[]> = {
  publish: [["topic", "Topic"]],
  fire_event: [["event", "Event name to fire"]],
  call_service: [
    ["domain", "Domain"],
    ["service", "Service"],
    ["entityId", "Entity ID (optional)"],
  ],
};

const jsonFields: Record<string, readonly (readonly [string, string])[]> = {
  post: [["template", "Custom payload template (optional JSON)"]],
  fire_event: [["data", "Event data (optional JSON object)"]],
  call_service: [["data", "Service data (optional JSON object)"]],
};

function initialJsonFields(action: string, params: Params) {
  return Object.fromEntries(
    (jsonFields[action] ?? []).map(([key]) => [
      key,
      params[key] === undefined ? "" : textValue(params[key]),
    ]),
  );
}

import { ObsAction, readyObs } from "./ObsAction";

function stringParam(value: unknown) {
  return typeof value === "string" ? value : "";
}

export function PipelineActionEditor({
  targets,
  manifests,
  revision,
  actions,
  mode,
  initial,
  led,
  eventNames,
  onApply,
  onCancel,
}: {
  targets: TargetConfig[];
  manifests: PluginManifest[];
  revision: number;
  actions: ConfigActions;
  mode: ModeEnum | undefined;
  initial?: PipelineAction;
  led?: boolean;
  eventNames: string[];
  onApply(value: PipelineAction): void;
  onCancel(): void;
}) {
  const tr = useTranslate();

  const available = targets.filter(({ enabled }) => enabled !== false);
  const first = available[0];
  const initialTarget =
    targets.find(({ id }) => id === initial?.target) ?? first;
  const [targetId, setTargetId] = useState(initial?.target ?? first?.id ?? "");
  const target = targets.find(({ id }) => id === targetId);
  const [action, setAction] = useState(
    initial?.action ??
      (initialTarget ? actionIds(initialTarget, manifests)[0] : undefined) ??
      "",
  );
  const [params, setParams] = useState<Params>(
    () =>
      initial?.params ??
      (initialTarget ? defaultParams(initialTarget.plugin, action) : {}),
  );
  const [json, setJson] = useState(() => initialJsonFields(action, params));
  const [raw, setRaw] = useState(() => textValue(params));
  const [payloadAsJson, setPayloadAsJson] = useState(
    () => typeof params.payload !== "string",
  );
  const [payload, setPayload] = useState(() => {
    return typeof params.payload === "string"
      ? params.payload
      : textValue(params.payload ?? null);
  });
  const [colors, setColors] = useState<Record<string, Rgb>>(() =>
    isEventColorMap(initial?.params.rgbByEvent)
      ? initial.params.rgbByEvent
      : {},
  );
  const task = useTask();
  const ids = target ? actionIds(target, manifests) : [];
  const strip = target ? miBoxerAction(target.plugin, action) : undefined;
  const fields = strip
    ? [[strip.key, strip.label] as const]
    : (textFields[action] ?? []);
  const obs = target?.plugin === "obs";
  const known =
    obs || action in textFields || action in jsonFields || Boolean(strip);

  function chooseAction(next: string, selected: TargetConfig) {
    const nextParams: Params = defaultParams(selected.plugin, next);
    setAction(next);
    setParams(nextParams);
    setRaw(textValue(nextParams));
    setJson(initialJsonFields(next, nextParams));
    setPayload(stringParam(nextParams.payload));
    setPayloadAsJson(false);
  }

  if (led || (action === ledAction && isLightingPlugin(target?.plugin))) {
    const lightingTargets = available.filter(
      (target) =>
        isLightingPlugin(target.plugin) &&
        actionIds(target, manifests).includes(ledAction),
    );
    const source =
      initial?.action === ledAction
        ? initial
        : {
            target: lightingTargets.some((entry) => entry.id === target?.id)
              ? targetId
              : (lightingTargets[0]?.id ?? ""),
            action: ledAction,
            params: {},
          };
    const params = { ...source.params };
    if (Object.keys(colors).length) params.rgbByEvent = colors;
    else delete params.rgbByEvent;
    return (
      <LedEditor
        targets={lightingTargets}
        revision={revision}
        initial={{ ...source, params }}
        colorOptions={
          <PipelineEventColors
            value={colors}
            names={eventNames}
            onChange={setColors}
          />
        }
        mode={mode}
        actions={actions}
        onCancel={onCancel}
        onApply={onApply}
      />
    );
  }

  function apply() {
    void task.run(async () => {
      let next = { ...params };
      if (known) {
        for (const [key] of jsonFields[action] ?? []) {
          const value = json[key]?.trim();
          if (!value) {
            delete next[key];
            continue;
          }
          const parsed = parseJson(value);
          if (key === "data" && !isRecord(parsed)) {
            throw new RpcError("rpc.invalid_params", [`/params/${key}`]);
          }
          next[key] = parsed;
        }
        if (action === "publish") {
          next.payload = payloadAsJson ? parseJson(payload) : payload;
        }
      } else {
        const parsed = parseJson(raw);
        if (!isRecord(parsed)) {
          throw new RpcError("rpc.invalid_params", ["/params"]);
        }
        next = parsed;
      }
      onApply({
        ...initial,
        target: targetId,
        action,
        params: next,
      });
    });
  }

  return (
    <div className="pipeline-action-form">
      <div className="pipeline-fields">
        <Field label={tr("Target")}>
          <select
            value={targetId}
            onChange={(event) => {
              const selected = available.find(
                ({ id }) => id === event.currentTarget.value,
              );
              if (!selected) return;
              setTargetId(selected.id);
              if (
                selected.plugin !== target?.plugin ||
                selected.plugin === "obs"
              ) {
                const choices = actionIds(selected, manifests);
                const preferred = defaultAction(selected.plugin).id;
                chooseAction(
                  choices.includes(preferred) ? preferred : (choices[0] ?? ""),
                  selected,
                );
              }
            }}
          >
            {!available.some(({ id }) => id === targetId) && (
              <option value={targetId}>
                {target
                  ? `${target.name} (disabled)`
                  : targetId || "Choose a target"}
              </option>
            )}
            {available.map(({ id, name, plugin }) => (
              <option value={id} key={id}>
                {name} · {pluginNames[plugin]}
              </option>
            ))}
          </select>
        </Field>
        <Field label={tr("Action")}>
          <select
            value={action}
            disabled={!target}
            onChange={(event) => {
              if (target) chooseAction(event.currentTarget.value, target);
            }}
          >
            {!ids.includes(action) && (
              <option value={action}>
                {actionLabel(action) || "Choose an action"}
              </option>
            )}
            {ids.map((id) => (
              <option key={id} value={id}>
                {actionLabel(id)}
              </option>
            ))}
          </select>
        </Field>
      </div>
      {target?.plugin === "home-assistant" && action === "fire_event" && (
        <p>
          {tr(
            "Enter the event name your Home Assistant automation or JavaScript listener handles. Send inputs as JSON.",
          )}
        </p>
      )}
      {target?.plugin === "home-assistant" && action === "call_service" && (
        <ServicePicker
          key={JSON.stringify([targetId, revision])}
          actions={actions}
          targetId={targetId}
          revision={revision}
          choose={(next) => {
            setParams(next);
            setJson(initialJsonFields(action, next));
          }}
        />
      )}
      {obs && (
        <ObsAction
          key={JSON.stringify([targetId, revision])}
          actions={actions}
          targetId={targetId}
          revision={revision}
          action={action}
          params={params}
          change={setParams}
        />
      )}
      {fields.map(([key, label]) => (
        <Field label={label} key={key}>
          <input
            value={stringParam(params[key])}
            spellCheck={false}
            placeholder={strip?.example}
            onChange={(event) => {
              const value = event.currentTarget.value;
              const next = { ...params, [key]: value };
              if (key === "entityId" && action === "call_service" && !value)
                delete next[key];
              setParams(next);
            }}
          />
        </Field>
      ))}
      {strip && <p className="muted">{strip.hint}</p>}
      {action === "post" && (
        <p className="muted">
          {tr("Leave the template empty to send the event data.")}
        </p>
      )}
      {(jsonFields[action] ?? []).map(([key, label]) => (
        <Field label={label} key={key}>
          <textarea
            className="small-code"
            value={json[key]}
            spellCheck={false}
            onChange={(event) =>
              setJson({ ...json, [key]: event.currentTarget.value })
            }
          />
        </Field>
      ))}
      {action === "publish" && (
        <>
          <div className="pipeline-fields">
            <Field label={tr("Payload format")}>
              <select
                value={payloadAsJson ? "json" : "text"}
                onChange={(event) =>
                  setPayloadAsJson(event.currentTarget.value === "json")
                }
              >
                <option value="text">{tr("Text")}</option>
                <option value="json">JSON</option>
              </select>
            </Field>
            <Field label={tr("Delivery")}>
              <select
                value={params.qos === 1 ? "1" : "0"}
                onChange={(event) =>
                  setParams({
                    ...params,
                    qos: Number(event.currentTarget.value),
                  })
                }
              >
                <option value="0">{tr("At most once (QoS 0)")}</option>
                <option value="1">{tr("At least once (QoS 1)")}</option>
              </select>
            </Field>
          </div>
          <Field label={tr("Payload")}>
            <textarea
              className="small-code"
              value={payload}
              spellCheck={false}
              onChange={(event) => setPayload(event.currentTarget.value)}
            />
          </Field>
          <label className="check">
            <input
              type="checkbox"
              checked={params.retain === true}
              onChange={(event) =>
                setParams({ ...params, retain: event.currentTarget.checked })
              }
            />
            {tr("Retain message on broker")}
          </label>
        </>
      )}
      {!known && action && (
        <Field label={tr("Action parameters (JSON)")}>
          <textarea
            className="small-code"
            value={raw}
            spellCheck={false}
            onChange={(event) => setRaw(event.currentTarget.value)}
          />
        </Field>
      )}
      <ErrorNotice error={task.error} />
      <div className="toolbar">
        <button
          type="button"
          className="primary"
          disabled={
            !target ||
            !action ||
            task.busy ||
            (obs && !readyObs(action, params))
          }
          onClick={apply}
        >
          {tr("Apply to pipeline")}
        </button>
        <button type="button" onClick={onCancel}>
          {tr("Discard changes")}
        </button>
      </div>
    </div>
  );
}

function ServicePicker({
  actions,
  targetId,
  revision,
  choose,
}: {
  actions: ConfigActions;
  targetId: string;
  revision: number;
  choose(params: Params): void;
}) {
  const tr = useTranslate();
  const task = useTask();
  const [inventory, setInventory] = useState<LightInventory>();
  if (!actions.can("plugins.discover")) return null;
  const entities =
    inventory?.entities.filter(
      (item) => item.available && (item.power || item.kind === item.reason),
    ) ?? [];
  return (
    <section className="discovery">
      <button
        type="button"
        disabled={task.busy}
        onClick={() =>
          void task.run(async () => {
            setInventory(undefined);
            setInventory(
              await actions.client.call("plugins.discover", {
                targetId,
                revision,
              }),
            );
          })
        }
      >
        {tr("Find entities and services")}
      </button>
      <ErrorNotice error={task.error} />
      {inventory && (
        <>
          <p>
            {tr(
              "Choosing an action replaces the fields below. Review the target and data before saving.",
            )}
          </p>
          <div className="pipeline-fields">
            <Field label={tr("Home Assistant entity")}>
              <select
                value=""
                onChange={(event) => {
                  const item = entities.find(
                    (e) => e.entityId === event.currentTarget.value,
                  );
                  if (item) choose(serviceParams(item));
                }}
              >
                <option value="">{tr("Choose an entity")}</option>
                {[
                  "script",
                  "automation",
                  "scene",
                  "input_boolean",
                  "light",
                  "switch",
                ].map((kind) => {
                  const matches = entities.filter((item) => item.kind === kind);
                  return (
                    matches.length > 0 && (
                      <optgroup key={kind} label={kind}>
                        {matches.map((item) => (
                          <option key={item.entityId} value={item.entityId}>
                            {item.name} · {item.entityId}
                          </option>
                        ))}
                      </optgroup>
                    )
                  );
                })}
              </select>
            </Field>
            <Field label={tr("Home Assistant service")}>
              <select
                value=""
                onChange={(event) => {
                  const [domain, service] =
                    event.currentTarget.value.split(".");
                  if (domain && service)
                    choose(serviceDefaults(domain, service));
                }}
              >
                <option value="">{tr("Choose a service")}</option>
                {inventory.services?.map((name) => (
                  <option key={name}>{name}</option>
                ))}
              </select>
            </Field>
          </div>
          {(inventory.truncated || inventory.servicesTruncated) && (
            <p>{tr("Partial list. Enter missing names manually.")}</p>
          )}
        </>
      )}
    </section>
  );
}
