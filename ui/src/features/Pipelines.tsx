import { useEffect, useId, useRef, useState } from "react";
import { type EventRequest, RpcError } from "../api/contracts";
import type {
  AppView,
  ConfigDocument,
  ModeEnum,
  PipelineAction,
  PipelineConfig,
  PluginManifest,
} from "../generated/contracts";
import { useTranslate } from "../shared/language";
import { ErrorNotice, Field, Panel, parseJson, textValue } from "../shared/ui";
import { useTask } from "../shared/useTask";
import {
  type ConfigActions,
  patchConfig,
  validateConfig,
} from "./configuration";
import { EventControls } from "./EventControls";
import { ledAction } from "./LedEditor";
import { isLightingPlugin, PipelineActionEditor } from "./PipelineActionEditor";
import { PipelineProfiles, type ProfileMode } from "./PipelineProfiles";
import { ConditionEditor, PipelineStageEditor } from "./PipelineStageEditor";
import { PipelineTriggerEditor } from "./PipelineTriggerEditor";
import {
  actionIds,
  actionLabel,
  eventsForGame,
  games,
  moveEntry,
  newStage,
  readPipeline,
  stageLabels,
  starter,
} from "./pipeline-editor-model";
import "./pipelines.css";
import { AutomationList } from "./AutomationList";
import { ScenarioFlow } from "./ScenarioFlow";

function PipelineJson({
  value,
  onChange,
}: {
  value: string;
  onChange(value: string): void;
}) {
  const tr = useTranslate();

  const gutter = useRef<HTMLDivElement>(null);
  const id = useId();
  return (
    <div className="editor">
      <label htmlFor={id} className="visually-hidden">
        {tr("Pipeline JSON")}
      </label>
      <div className="line-numbers" ref={gutter} aria-hidden="true">
        {Array.from(
          { length: value.split("\n").length },
          (_, index) => index + 1,
        ).join("\n")}
      </div>
      <textarea
        id={id}
        wrap="off"
        onScroll={(event) => {
          if (gutter.current)
            gutter.current.scrollTop = event.currentTarget.scrollTop;
        }}
        spellCheck={false}
        value={value}
        onChange={(event) => onChange(event.currentTarget.value)}
      />
    </div>
  );
}

function EntryButtons({
  label,
  up,
  down,
  remove,
}: {
  label: string;
  up?: () => void;
  down?: () => void;
  remove(): void;
}) {
  const tr = useTranslate();

  return (
    <div className="toolbar">
      {up && (
        <button type="button" aria-label={`Move ${label} up`} onClick={up}>
          {tr("Move up")}
        </button>
      )}
      {down && (
        <button type="button" aria-label={`Move ${label} down`} onClick={down}>
          {tr("Move down")}
        </button>
      )}
      <button type="button" aria-label={`Remove ${label}`} onClick={remove}>
        {tr("Remove")}
      </button>
    </div>
  );
}

interface EditingAction {
  index: number;
  add: boolean;
  led?: boolean;
}

function PipelineEditor({
  view,
  manifests,
  config,
  pipeline,
  actions,
  mode,
  onDirty,
  saved,
  onSave,
  onBack,
}: {
  config: ConfigDocument;
  pipeline?: PipelineConfig;
  view?: AppView;
  actions: ConfigActions;
  mode: ModeEnum | undefined;
  onDirty(value: boolean): void;
  saved: boolean;
  onBack(): void;
  onSave(pipeline: PipelineConfig, updated: ConfigDocument): void;
  manifests: PluginManifest[];
}) {
  const tr = useTranslate();

  const [step, setStep] = useState<"event" | "action">("event");
  const [base, setBase] = useState(config);
  const [plan, setPlan] = useState(() => pipeline ?? starter(config));
  const [json, setJson] = useState<string>();
  const [dry, setDry] = useState<EventRequest>();
  const [simulate, setSimulate] = useState(false);
  const [editing, setEditing] = useState<EditingAction>();
  const [suggested, setSuggested] = useState(
    !pipeline && plan.actions.length > 0,
  );
  const [initial] = useState(plan);
  const baseline = pipeline ?? initial;
  const dirty =
    editing !== undefined ||
    (json === undefined ? plan !== baseline : json !== textValue(baseline));
  useEffect(() => onDirty(dirty), [dirty, onDirty]);
  const task = useTask();
  const conflict =
    task.error?.code === "config.revision_conflict" ||
    base.revision !== config.revision;
  const busy = task.busy || !actions.enabled;
  const valid =
    actions.can("config.validate") && !busy && editing === undefined;
  const hasActions = base.targets.some(
    (target) =>
      target.enabled !== false && actionIds(target, manifests).length > 0,
  );
  const canAddLed = base.targets.some(
    (target) =>
      target.enabled !== false &&
      isLightingPlugin(target.plugin) &&
      actionIds(target, manifests).includes(ledAction),
  );
  const canAddAction = plan.actions.length < 32 || suggested;
  const visibleStages = plan.stages.flatMap((stage, index) =>
    stage.use === "require_game_session"
      ? []
      : [{ stage, index, use: stage.use }],
  );
  const setStages = (stages: PipelineConfig["stages"]) =>
    setPlan({ ...plan, stages });

  function setActions(next: PipelineAction[]) {
    setSuggested(false);
    setPlan({ ...plan, actions: next });
  }

  function candidate() {
    const value = readPipeline(json === undefined ? plan : parseJson(json));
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

  function toggleEditor() {
    if (json === undefined) {
      setJson(textValue(plan));
    } else {
      void task.run(async () => {
        setPlan(readPipeline(parseJson(json)));
        setJson(undefined);
        setSuggested(false);
      });
    }
  }

  function toggleDry(draft: boolean) {
    if (dry && draft === simulate) {
      setDry(undefined);
      return;
    }
    void task.run(async () => {
      const trigger =
        json === undefined
          ? plan.trigger
          : readPipeline(parseJson(json)).trigger;
      setSimulate(draft);
      setDry({
        game: trigger.game ?? "poe1",
        type: trigger.type,
        name: trigger.name?.[0],
      });
    });
  }

  return (
    <>
      {saved && !dirty && !conflict && !task.error && !task.busy && (
        <p className="feedback" role="status">
          {tr("Pipeline saved.")}
        </p>
      )}
      {conflict && (
        <div className="notice warning" role="alert">
          <span>
            {tr(
              "The saved revision changed. Refresh and review your draft before saving.",
            )}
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
            {tr("Refresh revision")}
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
        title={pipeline ? pipeline.name : tr("New pipeline")}
        tools={
          <div className="toolbar pipeline-panel-tools">
            <button type="button" disabled={task.busy} onClick={onBack}>
              {tr("All scenarios")}
            </button>
            <button
              type="button"
              disabled={busy || !!editing}
              onClick={toggleEditor}
            >
              {json === undefined ? tr("Advanced JSON") : tr("Visual editor")}
            </button>
          </div>
        }
      >
        <fieldset className="pipeline-form" disabled={busy}>
          {json !== undefined ? (
            <PipelineJson value={json} onChange={setJson} />
          ) : (
            <>
              <div className="pipeline-section pipeline-metadata">
                <Field label={tr("Pipeline name")}>
                  <input
                    value={plan.name}
                    maxLength={100}
                    onChange={(event) =>
                      setPlan({ ...plan, name: event.currentTarget.value })
                    }
                  />
                </Field>
                <label className="check">
                  <input
                    type="checkbox"
                    checked={plan.enabled !== false}
                    onChange={(event) =>
                      setPlan({ ...plan, enabled: event.currentTarget.checked })
                    }
                  />
                  {tr("Enabled")}
                </label>
              </div>
              <ScenarioFlow
                plan={plan}
                config={base}
                step={step}
                onStep={setStep}
              />
              {step === "event" && (
                <>
                  <PipelineTriggerEditor
                    actions={actions}
                    view={view}
                    stale={conflict}
                    value={plan.trigger}
                    config={base}
                    onChange={(trigger) =>
                      setPlan((current) =>
                        current.trigger === plan.trigger
                          ? { ...current, trigger }
                          : current,
                      )
                    }
                  />
                  <details className="scenario-advanced">
                    <summary>
                      {tr("Advanced rules")}{" "}
                      {visibleStages.length || plan.branchIf
                        ? "· " +
                          (visibleStages.length + Number(!!plan.branchIf))
                        : ""}
                    </summary>
                    <div className="pipeline-stages">
                      {visibleStages.map(({ stage, index, use }, position) => {
                        const before = visibleStages[position - 1];
                        const after = visibleStages[position + 1];
                        const label = stageLabels[use];
                        return (
                          <div className="pipeline-section" key={stage.stageId}>
                            <div className="pipeline-section-head">
                              <h3>{label}</h3>
                              <EntryButtons
                                label={label}
                                up={
                                  before
                                    ? () =>
                                        setStages(
                                          moveEntry(
                                            plan.stages,
                                            index,
                                            before.index,
                                          ),
                                        )
                                    : undefined
                                }
                                down={
                                  after
                                    ? () =>
                                        setStages(
                                          moveEntry(
                                            plan.stages,
                                            index,
                                            after.index,
                                          ),
                                        )
                                    : undefined
                                }
                                remove={() =>
                                  setStages(
                                    plan.stages.filter((_, i) => i !== index),
                                  )
                                }
                              />
                            </div>
                            <PipelineStageEditor
                              stage={stage}
                              onChange={(next) =>
                                setStages(
                                  plan.stages.map((item, i) =>
                                    i === index ? next : item,
                                  ),
                                )
                              }
                            />
                          </div>
                        );
                      })}
                      <div className="pipeline-add-stage toolbar">
                        <span className="muted">{tr("Optional stages")}</span>
                        <button
                          type="button"
                          onClick={() =>
                            setStages([
                              ...plan.stages,
                              newStage(plan.stages, "condition"),
                            ])
                          }
                        >
                          {tr("Add IF")}
                        </button>
                        <button
                          type="button"
                          onClick={() =>
                            setStages([
                              ...plan.stages,
                              newStage(plan.stages, "coalesce"),
                            ])
                          }
                        >
                          {tr("Group events")}
                        </button>
                        <button
                          type="button"
                          onClick={() =>
                            setStages([
                              ...plan.stages,
                              newStage(plan.stages, "throttle"),
                            ])
                          }
                        >
                          {tr("Add throttle")}
                        </button>
                      </div>
                    </div>
                    <div className="pipeline-section">
                      {plan.branchIf ? (
                        <>
                          <div className="pipeline-section-head">
                            <h3>{tr("IF / ELSE")}</h3>
                            <button
                              type="button"
                              disabled={plan.actions.some(
                                (action) => action.onElse,
                              )}
                              onClick={() =>
                                setPlan({ ...plan, branchIf: undefined })
                              }
                            >
                              {tr("Remove IF / ELSE")}
                            </button>
                          </div>
                          <ConditionEditor
                            value={plan.branchIf}
                            change={(branchIf) =>
                              setPlan({ ...plan, branchIf })
                            }
                          />
                          <p className="muted">
                            {tr(
                              "Assign at least one action to each path. Unknown context skips both. To remove the branch, first move or remove its ELSE actions.",
                            )}
                          </p>
                        </>
                      ) : (
                        <button
                          type="button"
                          onClick={() =>
                            setPlan({
                              ...plan,
                              branchIf: { "context.isTown": false },
                            })
                          }
                        >
                          {tr("Add IF / ELSE")}
                        </button>
                      )}
                    </div>
                  </details>
                  <div className="scenario-next">
                    <button
                      type="button"
                      className="primary"
                      onClick={() => setStep("action")}
                    >
                      {tr("Continue to action")} →
                    </button>
                  </div>
                </>
              )}
              <div
                className="pipeline-section pipeline-actions"
                hidden={step !== "action"}
              >
                <div className="pipeline-section-head">
                  <h3>
                    {plan.branchIf
                      ? tr("Actions by path")
                      : tr("Then run these actions")}
                  </h3>
                  {!editing && (
                    <div className="toolbar">
                      <button
                        type="button"
                        className="outline"
                        disabled={!canAddAction || !hasActions}
                        onClick={() =>
                          setEditing({
                            index: suggested ? 0 : plan.actions.length,
                            add: true,
                          })
                        }
                      >
                        {tr("Add action")}
                      </button>
                      {canAddLed && (
                        <button
                          type="button"
                          disabled={!canAddAction}
                          onClick={() =>
                            setEditing({
                              index: suggested ? 0 : plan.actions.length,
                              add: true,
                              led: true,
                            })
                          }
                        >
                          {tr("Add LED flash")}
                        </button>
                      )}
                    </div>
                  )}
                </div>
                {!hasActions && (
                  <p className="muted">
                    {tr(
                      "Add an enabled target in Targets to configure an action.",
                    )}
                  </p>
                )}
                {hasActions && !plan.actions.length && !editing && (
                  <p className="muted">
                    {tr("Add an action to finish the pipeline.")}
                  </p>
                )}
                {suggested && !editing && (
                  <p className="muted">
                    {tr(
                      "Adding an action replaces the suggested action below.",
                    )}
                  </p>
                )}
                {plan.actions.length > 0 && (
                  <ol className="pipeline-action-list">
                    {plan.actions.map((action, index) => {
                      const label = actionLabel(action.action);
                      const target = base.targets.find(
                        ({ id }) => id === action.target,
                      );
                      return (
                        // Actions have no identity in the contract. Rows represent execution positions.
                        // biome-ignore lint/suspicious/noArrayIndexKey: The rows have no local state.
                        <li key={index}>
                          <div>
                            <strong>{label}</strong>
                            <small>{target?.name ?? action.target}</small>
                          </div>
                          {plan.branchIf && !editing && (
                            <Field label={`Action ${index + 1} path`}>
                              <select
                                value={action.onElse ? "else" : "then"}
                                onChange={(event) =>
                                  setActions(
                                    plan.actions.map((item, i) =>
                                      index === i
                                        ? {
                                            ...item,
                                            onElse:
                                              event.currentTarget.value ===
                                                "else" || undefined,
                                          }
                                        : item,
                                    ),
                                  )
                                }
                              >
                                <option value="then">
                                  {tr("THEN · Condition true")}
                                </option>
                                <option value="else">
                                  {tr("ELSE · Condition false")}
                                </option>
                              </select>
                            </Field>
                          )}
                          {!editing && (
                            <div className="toolbar">
                              <button
                                type="button"
                                onClick={() =>
                                  setEditing({ index, add: false })
                                }
                              >
                                {tr("Edit")} {label}
                              </button>
                              <EntryButtons
                                label={label}
                                up={
                                  index > 0
                                    ? () =>
                                        setActions(
                                          moveEntry(
                                            plan.actions,
                                            index,
                                            index - 1,
                                          ),
                                        )
                                    : undefined
                                }
                                down={
                                  index + 1 < plan.actions.length
                                    ? () =>
                                        setActions(
                                          moveEntry(
                                            plan.actions,
                                            index,
                                            index + 1,
                                          ),
                                        )
                                    : undefined
                                }
                                remove={() =>
                                  setActions(
                                    plan.actions.filter((_, i) => i !== index),
                                  )
                                }
                              />
                            </div>
                          )}
                        </li>
                      );
                    })}
                  </ol>
                )}
                {editing && (
                  <PipelineActionEditor
                    targets={base.targets}
                    manifests={manifests}
                    revision={base.revision}
                    initial={
                      editing.add ? undefined : plan.actions[editing.index]
                    }
                    led={editing.led}
                    eventNames={
                      plan.trigger.name ?? [
                        ...new Set(
                          (plan.trigger.game
                            ? [plan.trigger.game]
                            : games
                          ).flatMap((game) => eventsForGame(base, game)),
                        ),
                      ]
                    }
                    mode={mode}
                    actions={actions}
                    onCancel={() => setEditing(undefined)}
                    onApply={(action) => {
                      const next = [...plan.actions];
                      next[editing.index] = next[editing.index]?.onElse
                        ? { ...action, onElse: true }
                        : action;
                      setActions(next);
                      setEditing(undefined);
                    }}
                  />
                )}
              </div>
            </>
          )}
        </fieldset>
        <div className="panel-footer">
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
                setPlan(next.pipeline);
                setSuggested(false);
                if (json !== undefined) setJson(textValue(next.pipeline));
                onSave(next.pipeline, saved);
              })
            }
          >
            {tr("Save pipeline")}
          </button>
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
            {tr("Validate")}
          </button>
          <button
            type="button"
            disabled={busy || !!editing || !actions.can("pipeline.dryRun")}
            aria-expanded={!!dry && simulate}
            onClick={() => toggleDry(true)}
          >
            {tr("Simulator")}
          </button>
          <button
            type="button"
            disabled={busy || !!editing || !actions.can("pipeline.dryRun")}
            aria-expanded={!!dry && !simulate}
            onClick={() => toggleDry(false)}
          >
            {tr("Dry Run")}
          </button>
        </div>
      </Panel>
      {dry && !editing && (
        <Panel title={simulate ? tr("Draft simulator") : tr("Dry run")}>
          <EventControls
            key={simulate ? "simulator" : "saved"}
            draft={simulate ? () => candidate().pipeline : undefined}
            actions={actions}
            kind="dry"
            mode={mode}
            initial={dry}
          />
        </Panel>
      )}
    </>
  );
}

export function Pipelines({
  view,
  manifests,
  config: incoming,
  initialId,
  onDirtyChange,
  actions,
  mode,
}: {
  config: ConfigDocument;
  manifests: PluginManifest[];
  actions: ConfigActions;
  mode: ModeEnum | undefined;
  view?: AppView;
  initialId?: string;
  onDirtyChange?(dirty: boolean): void;
}) {
  const tr = useTranslate();

  // A new ID remounts the editor. Its initial revision must include the patch
  // even when a concurrent status refresh delays the parent update.
  const [committed, setCommitted] = useState<ConfigDocument>();
  const config =
    committed && committed.revision > incoming.revision ? committed : incoming;
  const [dirty, setDirty] = useState(false);
  useEffect(() => onDirtyChange?.(dirty), [dirty, onDirtyChange]);
  const [version, setVersion] = useState(0);
  const [id, setId] = useState<string | undefined>(() =>
    initialId === "" || config.pipelines.some((p) => p.id === initialId)
      ? initialId
      : undefined,
  );
  // Retain the original identity if another session removes the open pipeline.
  const [original, setOriginal] = useState(() =>
    config.pipelines.find((pipeline) => pipeline.id === id),
  );
  const [saved, setSaved] = useState(false);
  const [profileMode, setProfileMode] = useState<ProfileMode>();
  const [imported, setImported] = useState(false);

  function choosePipeline(next: string | undefined, base = config) {
    if (
      dirty &&
      base === config &&
      !window.confirm(tr("Discard unsaved scenario changes?"))
    )
      return;
    setProfileMode(undefined);
    setDirty(false);
    setVersion((old) => old + 1);
    setId(next);
    setOriginal(base.pipelines.find((pipeline) => pipeline.id === next));
    setSaved(false);
    setImported(false);
  }

  function showProfile(mode: ProfileMode) {
    setProfileMode(profileMode === mode ? undefined : mode);
    setImported(false);
  }

  return (
    <>
      {id === undefined ? (
        <>
          <div className="toolbar picker scenario-create">
            <button
              type="button"
              className="primary"
              onClick={() => choosePipeline("")}
            >
              <span aria-hidden="true">+</span>{" "}
              <span>{tr("Add pipeline")}</span>
            </button>
            <details className="scenario-profile">
              <summary>{tr("Profiles")}</summary>
              <div className="toolbar">
                <button
                  type="button"
                  disabled={!config.pipelines.length}
                  aria-expanded={profileMode === "share"}
                  onClick={() => showProfile("share")}
                >
                  {tr("Share profile")}
                </button>
                <button
                  type="button"
                  aria-expanded={profileMode === "import"}
                  onClick={() => showProfile("import")}
                >
                  {tr("Import profile")}
                </button>
                <button
                  type="button"
                  aria-expanded={profileMode === "preset"}
                  onClick={() => showProfile("preset")}
                >
                  {tr("Loot color preset")}
                </button>
              </div>
            </details>
          </div>
          {profileMode && (
            <PipelineProfiles
              key={profileMode}
              mode={profileMode}
              config={config}
              selected={config.pipelines[0]?.id ?? ""}
              manifests={manifests}
              actions={actions}
              onImported={(pipeline) => {
                setOriginal(pipeline);
                setId(pipeline.id);
                setProfileMode(undefined);
                setSaved(false);
                setImported(true);
              }}
            />
          )}
          <AutomationList
            kind="pipelines"
            config={config}
            view={view}
            actions={actions}
            current=""
            dirty={false}
            choose={choosePipeline}
            onCommitted={setCommitted}
          />
        </>
      ) : (
        <>
          {id && !config.pipelines.some((entry) => entry.id === id) && (
            <span>
              {original?.name ?? id} {tr("(removed)")}
            </span>
          )}
          {imported && (
            <p className="feedback" role="status">
              {tr("Profile imported. Its pipelines are disabled.")}
            </p>
          )}
          <PipelineEditor
            view={view}
            onBack={() => choosePipeline(undefined)}
            saved={saved && committed?.revision === config.revision}
            onDirty={setDirty}
            manifests={manifests}
            key={`${id}:${version}`}
            config={config}
            pipeline={original}
            actions={actions}
            mode={mode}
            onSave={(next, updated) => {
              setCommitted(updated);
              setDirty(false);
              setOriginal(next);
              setId(next.id);
              setSaved(true);
              setImported(false);
            }}
          />
        </>
      )}
    </>
  );
}
