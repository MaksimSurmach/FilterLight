import { useState } from "react";
import type {
  ConfigDocument,
  DiscoveredEntity,
  ModeEnum,
  PipelineAction,
  TargetConfig,
} from "../generated/contracts";
import { useTranslate } from "../shared/language";
import { ErrorNotice, Field } from "../shared/ui";
import { useTask } from "../shared/useTask";
import {
  type ConfigActions,
  patchConfig,
  validateConfig,
} from "./configuration";
import { LedEditor } from "./LedEditor";
import { serviceParams } from "./ha-actions";
import { eventsForGame, starter } from "./pipeline-editor-model";
export function DeviceAlert({
  target,
  entity,
  chaseAvailable,
  native,
  actions,
  mode,
  config,
  close,
  open,
}: {
  target: TargetConfig;
  entity?: DiscoveredEntity;
  chaseAvailable?: boolean;
  native?: boolean;
  config: ConfigDocument;
  mode: ModeEnum | undefined;
  actions: ConfigActions;
  close(): void;
  open(): void;
}) {
  const tr = useTranslate();

  const task = useTask();
  const [chosen, setChosen] = useState<PipelineAction | undefined>(() => {
    if (native && entity?.flash)
      return {
        target: target.id,
        action: "miboxer_flash",
        params: { entityId: entity.entityId },
      };
    if (
      entity &&
      ["automation", "script", "input_boolean"].includes(entity.kind)
    )
      return {
        target: target.id,
        action: "call_service",
        params: serviceParams(entity),
      };
    if (entity?.kind === "scene")
      return {
        target: target.id,
        action: "miboxer_scene",
        params: { entityId: entity.entityId },
      };
  });
  const automation =
    entity &&
    ["automation", "input_boolean", "scene", "script"].includes(entity.kind);
  const [reviewed, setReviewed] = useState(false);
  const base = starter(config);
  const [game, setGame] = useState(base.trigger.game ?? "poe1");
  const names = eventsForGame(config, game);
  const [event, setEvent] = useState(names[0] ?? "");
  const [name, setName] = useState("Drop alert");
  if (!chosen)
    return (
      <LedEditor
        targets={[target]}
        revision={config.revision}
        selectedLight={entity}
        chaseAvailable={chaseAvailable}
        mode={mode}
        standalone
        actions={actions}
        onApply={setChosen}
        onCancel={close}
      />
    );
  return (
    <fieldset>
      <legend>{tr("New drop alert")}</legend>
      <Field label={tr("Alert name")}>
        <input
          maxLength={100}
          value={name}
          onChange={(e) => setName(e.target.value)}
        />
      </Field>
      <Field label={tr("Alert game")}>
        <select
          value={game}
          onChange={(e) => {
            const g = e.target.value === "poe2" ? "poe2" : "poe1";
            setGame(g);
            setEvent(eventsForGame(config, g)[0] ?? "");
          }}
        >
          <option value="poe1">PoE 1</option>
          <option value="poe2">PoE 2</option>
        </select>
      </Field>
      <Field label={tr("Filter event")}>
        <select value={event} onChange={(e) => setEvent(e.target.value)}>
          {names.map((n) => (
            <option key={n}>{n}</option>
          ))}
        </select>
      </Field>
      {!names.length && (
        <p>{tr("Set up a filter binding first in Filters.")}</p>
      )}
      <p>
        {tr(
          "Enable only when ready. In Live mode a matching drop will control",
        )}{" "}
        {typeof chosen.params.entityId === "string"
          ? chosen.params.entityId
          : target.name}
        .
      </p>
      {automation && (
        <>
          <p className="notice warning">
            {entity.kind === "input_boolean" ? (
              tr(
                "The helper stays on until you turn it off. This can start other automations.",
              )
            ) : entity.kind === "automation" ? (
              tr(
                "Home Assistant checks the automation conditions before running its actions. FilterLight cannot restore the changes.",
              )
            ) : (
              <>
                {tr("Home Assistant runs the entire")} {entity.kind}
                {tr(". FilterLight cannot restore its changes.")}
              </>
            )}
            {entity.kind === "script" &&
              tr(
                " No inputs are sent. Acceptance does not confirm completion.",
              )}
          </p>
          <label className="check">
            <input
              type="checkbox"
              checked={reviewed}
              onChange={(e) => setReviewed(e.target.checked)}
            />
            {tr("I reviewed the actions in Home Assistant")}
          </label>
        </>
      )}
      {native && (
        <p>
          {tr(
            "The light controls its own short flash. FilterLight does not restore its previous state.",
          )}
        </p>
      )}
      <ErrorNotice error={task.error} />
      <div className="toolbar">
        {[false, true].map((enabled) => (
          <button
            type="button"
            key={String(enabled)}
            disabled={
              (enabled && automation && !reviewed) ||
              !name.trim() ||
              !event ||
              task.busy ||
              !actions.enabled ||
              !actions.can("config.patch") ||
              !actions.can("config.validate")
            }
            onClick={() =>
              void task.run(async () => {
                const pipeline = {
                  ...base,
                  name: name.trim(),
                  enabled,
                  trigger: { ...base.trigger, game, name: [event] },
                  actions: [chosen],
                };
                const pipelines = [...config.pipelines, pipeline];
                await validateConfig(actions, { ...config, pipelines });
                await patchConfig(actions, config.revision, [
                  { op: "replace", path: "/pipelines", value: pipelines },
                ]);
                open();
              })
            }
          >
            {enabled ? tr("Save and enable") : tr("Create disabled pipeline")}
          </button>
        ))}
        <button type="button" onClick={close}>
          {tr("Cancel")}
        </button>
      </div>
    </fieldset>
  );
}
