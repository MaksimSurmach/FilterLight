import { useRef, useState } from "react";
import { parseJson, ErrorNotice, Field, Panel, textValue } from "../shared/ui";
import { useTask } from "../shared/useTask";
import { RpcError, schema, strictValidator } from "../api/contracts";
import type {
  ConfigDocument,
  ModeEnum,
  PipelineConfig,
} from "../generated/contracts";
import { defaultAction } from "./action-defaults";
import {
  type ConfigActions,
  patchConfig,
  validateConfig,
} from "./configuration";
import { EventControls } from "./EventControls";

function starter(config: ConfigDocument): PipelineConfig {
  const game = config.games.poe2 && !config.games.poe1 ? "poe2" : "poe1";
  const event = config.filters?.[game]?.bindings[0]?.eventName ?? "drop-alert";
  const target = config.targets.find(
    (candidate) => candidate.enabled !== false,
  );
  const action = target
    ? defaultAction(target.plugin)
    : { id: "post", params: {} };
  let id = "drop-alert";
  for (
    let suffix = 2;
    config.pipelines.some((pipeline) => pipeline.id === id);
    suffix++
  ) {
    id = `drop-alert-${suffix}`;
  }
  return {
    id,
    name: "Drop alert",
    enabled: true,
    trigger: { game, type: "drop", name: [event] },
    stages: [],
    actions: [
      {
        target: target?.id ?? "target-id",
        action: action.id,
        params: action.params,
      },
    ],
  };
}

function PipelineEditor({
  config,
  pipeline,
  actions,
  mode,
  onSave,
}: {
  config: ConfigDocument;
  pipeline?: PipelineConfig;
  actions: ConfigActions;
  mode: ModeEnum | undefined;
  onSave(pipeline: PipelineConfig): void;
}) {
  const [base, setBase] = useState(config);
  const gutter = useRef<HTMLDivElement>(null);
  const [draft, setDraft] = useState(() =>
    textValue(pipeline ?? starter(config)),
  );
  const [dry, setDry] = useState(false);
  const task = useTask();
  const conflict =
    task.error?.code === "config.revision_conflict" ||
    base.revision !== config.revision;
  const busy = task.busy || !actions.enabled;
  const valid = actions.can("config.validate") && !busy;
  const event = pipeline?.trigger ?? starter(config).trigger;

  function candidate() {
    const value = parseJson(draft);
    const validator = strictValidator();
    if (!validator.isValid(schema.pipeline, value)) {
      throw new RpcError(
        "rpc.invalid_params",
        validator
          .validate(schema.pipeline, value)
          .violations.map(({ path }) => path),
      );
    }
    const pipelines = [...base.pipelines];
    if (pipeline) {
      const index = pipelines.findIndex(({ id }) => id === pipeline.id);
      if (index < 0) throw new RpcError("ui.pipeline_missing");
      pipelines[index] = value;
    } else {
      pipelines.push(value);
    }
    return { document: { ...base, pipelines }, pipeline: value };
  }

  return (
    <>
      {conflict && (
        <div className="notice warning" role="alert">
          <span>
            The saved revision changed. Refresh and review your draft before
            saving.
          </span>
          <button
            type="button"
            disabled={busy}
            onClick={() =>
              void task.run(async () => {
                const latest = await actions.refresh();
                setBase(latest);
                return `Revision ${latest.revision} loaded. Your draft is still open.`;
              })
            }
          >
            Refresh revision
          </button>
        </div>
      )}
      <ErrorNotice error={task.error} />
      {task.message && (
        <p className="feedback" role="status">
          {task.message}
        </p>
      )}
      <Panel
        title={pipeline ? pipeline.name : "New pipeline"}
        tools={<span className="muted">Revision {base.revision}</span>}
      >
        <div className="panel-toolbar">
          <button
            type="button"
            disabled={!valid}
            onClick={() =>
              void task.run(async () => {
                await validateConfig(actions, candidate().document);
                return "Pipeline validation passed.";
              })
            }
          >
            Validate
          </button>
          <button
            type="button"
            disabled={!actions.can("pipeline.dryRun")}
            aria-expanded={dry}
            onClick={() => setDry(!dry)}
          >
            Dry Run
          </button>
          <button
            type="button"
            className="primary"
            disabled={!valid || conflict || !actions.can("config.patch")}
            onClick={() =>
              void task.run(async () => {
                const next = candidate();
                await validateConfig(actions, next.document);
                const saved = await patchConfig(actions, base.revision, [
                  {
                    op: "replace",
                    path: "/pipelines",
                    value: next.document.pipelines,
                  },
                ]);
                setBase(saved);
                onSave(next.pipeline);
                return undefined;
              })
            }
          >
            Save pipeline
          </button>
        </div>
        <div className="editor">
          <label htmlFor="pipeline-json" className="visually-hidden">
            Pipeline JSON
          </label>
          <div className="line-numbers" ref={gutter} aria-hidden="true">
            {Array.from(
              { length: draft.split("\n").length },
              (_, index) => index + 1,
            ).join("\n")}
          </div>
          <textarea
            id="pipeline-json"
            wrap="off"
            onScroll={(event) => {
              if (gutter.current)
                gutter.current.scrollTop = event.currentTarget.scrollTop;
            }}
            disabled={task.busy}
            spellCheck={false}
            value={draft}
            onChange={(event) => setDraft(event.currentTarget.value)}
          />
        </div>
      </Panel>
      {dry && (
        <Panel title="Dry run">
          <EventControls
            actions={actions}
            kind="dry"
            mode={mode}
            initial={{
              game: event.game ?? "poe1",
              type: event.type,
              name: event.name?.[0],
            }}
          />
        </Panel>
      )}
    </>
  );
}

export function Pipelines({
  config,
  actions,
  mode,
}: {
  config: ConfigDocument;
  actions: ConfigActions;
  mode: ModeEnum | undefined;
}) {
  const [id, setId] = useState(() => config.pipelines[0]?.id ?? "");
  // Retain the editor's original identity if another session removes the pipeline
  // while it is being edited, so a save cannot silently become an insertion.
  const [original, setOriginal] = useState(() =>
    config.pipelines.find((pipeline) => pipeline.id === id),
  );
  const [saved, setSaved] = useState(false);
  return (
    <>
      <div className="toolbar picker">
        <Field label="Pipeline">
          <select
            value={id}
            onChange={(event) => {
              const chosen = event.currentTarget.value;
              setId(chosen);
              setOriginal(
                config.pipelines.find((pipeline) => pipeline.id === chosen),
              );
              setSaved(false);
            }}
          >
            <option value="">New pipeline</option>
            {config.pipelines.map((pipeline) => (
              <option key={pipeline.id} value={pipeline.id}>
                {pipeline.name}
              </option>
            ))}
            {id && !config.pipelines.some((entry) => entry.id === id) && (
              <option value={id}>{original?.name ?? id} (removed)</option>
            )}
          </select>
        </Field>
        {id && (
          <button
            type="button"
            onClick={() => {
              setId("");
              setOriginal(undefined);
              setSaved(false);
            }}
          >
            Add pipeline
          </button>
        )}
      </div>
      {saved && (
        <p className="feedback" role="status">
          Pipeline saved.
        </p>
      )}
      <PipelineEditor
        key={id}
        config={config}
        pipeline={original}
        actions={actions}
        mode={mode}
        onSave={(next) => {
          setOriginal(next);
          setId(next.id);
          setSaved(true);
        }}
      />
    </>
  );
}
