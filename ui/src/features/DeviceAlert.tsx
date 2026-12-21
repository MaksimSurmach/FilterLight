import { useState } from "react";
import type {
  ConfigDocument,
  DiscoveredEntity,
  ModeEnum,
  PipelineAction,
  TargetConfig,
} from "../generated/contracts";
import { ErrorNotice, Field } from "../shared/ui";
import { useTask } from "../shared/useTask";
import {
  type ConfigActions,
  patchConfig,
  validateConfig,
} from "./configuration";
import { LedEditor } from "./LedEditor";
import { eventsForGame, starter } from "./pipeline-editor-model";
export function DeviceAlert({
  target,
  entity,
  actions,
  mode,
  config,
  close,
  open,
}: {
  target: TargetConfig;
  entity?: DiscoveredEntity;
  config: ConfigDocument;
  mode: ModeEnum | undefined;
  actions: ConfigActions;
  close(): void;
  open(): void;
}) {
  const task = useTask();
  const [chosen, setChosen] = useState<PipelineAction>();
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
        mode={mode}
        standalone
        actions={actions}
        onApply={setChosen}
        onCancel={close}
      />
    );
  return (
    <fieldset>
      <legend>New drop alert</legend>
      <Field label="Alert name">
        <input
          maxLength={100}
          value={name}
          onChange={(e) => setName(e.target.value)}
        />
      </Field>
      <Field label="Alert game">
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
      <Field label="Filter event">
        <select value={event} onChange={(e) => setEvent(e.target.value)}>
          {names.map((n) => (
            <option key={n}>{n}</option>
          ))}
        </select>
      </Field>
      {!names.length && <p>Set up a filter binding first in Status.</p>}
      <p>
        Enable only when ready. In Live mode a matching drop will control{" "}
        {typeof chosen.params.entityId === "string"
          ? chosen.params.entityId
          : target.name}
        .
      </p>
      <ErrorNotice error={task.error} />
      <div className="toolbar">
        {[false, true].map((enabled) => (
          <button
            type="button"
            key={String(enabled)}
            disabled={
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
            {enabled ? "Save and enable" : "Create disabled pipeline"}
          </button>
        ))}
        <button type="button" onClick={close}>
          Cancel
        </button>
      </div>
    </fieldset>
  );
}
