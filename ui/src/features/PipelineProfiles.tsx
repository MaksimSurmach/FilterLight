import { useRef, useState } from "react";
import { isRecord, RpcError } from "../api/contracts";
import type {
  ConfigDocument,
  Game,
  PipelineAction,
  PipelineConfig,
  PluginManifest,
} from "../generated/contracts";
import { useTranslate } from "../shared/language";
import {
  ErrorNotice,
  Field,
  gameNames,
  Panel,
  parseJson,
  pluginNames,
  textValue,
} from "../shared/ui";
import { useTask } from "../shared/useTask";
import {
  type ConfigActions,
  patchConfig,
  validateConfig,
} from "./configuration";
import {
  actionIds,
  actionLabel,
  eventsForGame,
  gameOptions,
  games,
} from "./pipeline-editor-model";
import {
  exportProfile,
  importedPipelines,
  lootColorProfile,
  type PipelineProfile,
  profileJsonLimit,
  profilePipelineLimit,
  readProfile,
} from "./pipeline-profile";

export type ProfileMode = "share" | "import" | "preset";

interface ProfileProps {
  config: ConfigDocument;
  manifests: PluginManifest[];
  actions: ConfigActions;
  selected: string;
  mode: ProfileMode;
  onImported(pipeline: PipelineConfig): void;
}

function ProfileCode({
  code,
  output,
}: {
  code: string;
  output?: React.Ref<HTMLTextAreaElement>;
}) {
  const tr = useTranslate();

  return (
    <Field label={tr("Shareable profile JSON")}>
      <textarea
        className="small-code profile-code"
        ref={output}
        value={code}
        readOnly
        spellCheck={false}
        onFocus={(event) => event.currentTarget.select()}
      />
    </Field>
  );
}

function ShareProfile({ config, selected }: ProfileProps) {
  const tr = useTranslate();

  const output = useRef<HTMLTextAreaElement>(null);
  const [name, setName] = useState(
    () => config.pipelines.find(({ id }) => id === selected)?.name ?? "",
  );
  const [ids, setIds] = useState<string[]>(selected ? [selected] : []);
  const [code, setCode] = useState("");
  const task = useTask();
  const chosen = config.pipelines.filter(({ id }) => ids.includes(id));

  return (
    <Panel title={tr("Share an automation profile")}>
      <div className="pipeline-section">
        <p>
          {tr(
            "Choose the saved pipelines to include and review their names and rules in the share code. Target settings, device IDs, and custom action payloads stay local.",
          )}
        </p>
        <Field label={tr("Profile name")}>
          <input
            value={name}
            maxLength={100}
            onChange={(event) => {
              setName(event.currentTarget.value);
              setCode("");
            }}
          />
        </Field>
        <fieldset className="pipeline-events">
          <legend>{tr("Pipelines to share")}</legend>
          <div className="pipeline-event-list">
            {config.pipelines.map(({ id, name }) => (
              <label className="check" key={id}>
                <input
                  type="checkbox"
                  checked={ids.includes(id)}
                  disabled={
                    !ids.includes(id) && chosen.length >= profilePipelineLimit
                  }
                  onChange={(event) => {
                    setIds(
                      event.currentTarget.checked
                        ? [...ids, id]
                        : ids.filter((entry) => entry !== id),
                    );
                    setCode("");
                  }}
                />
                {name}
              </label>
            ))}
          </div>
        </fieldset>
        <ErrorNotice error={task.error} />
        <div className="toolbar">
          <button
            type="button"
            className="primary"
            disabled={!name.trim() || !chosen.length || task.busy}
            onClick={() =>
              void task.run(async () => {
                setCode(exportProfile(name, chosen, config));
              })
            }
          >
            {tr("View share code")}
          </button>
          {code && (
            <>
              <button
                type="button"
                onClick={() => {
                  output.current?.focus();
                  output.current?.select();
                }}
              >
                {tr("Select JSON")}
              </button>
              <span>{tr("Press Ctrl+C to copy the selected profile.")}</span>
            </>
          )}
        </div>
        {code && <ProfileCode code={code} output={output} />}
      </div>
    </Panel>
  );
}

interface PreviewState {
  profile: PipelineProfile;
  base: ConfigDocument;
}

function fieldFor(plugin: string, action: string) {
  if (plugin === "home-assistant") {
    if (action === "led_flash")
      return {
        key: "entityId",
        label: "Light or switch entity",
        placeholder: "light.desk_strip",
      };
    if (action === "miboxer_flash")
      return {
        key: "entityId",
        label: "Light entity",
        placeholder: "light.desk_strip",
      };
    if (action === "miboxer_scene")
      return {
        key: "entityId",
        label: "Scene entity",
        placeholder: "scene.desk_strip_flash",
      };
  }
  if (plugin === "mqtt" && action === "miboxer_blink")
    return { key: "device", label: "Device name", placeholder: "desk_strip" };
}

import { defaultParams } from "./action-defaults";
import { ObsAction, readyObs } from "./ObsAction";

function needsLocalJson(plugin: string, action: string) {
  return (
    !(plugin === "wled" && action === "led_flash") && !fieldFor(plugin, action)
  );
}

const localExamples: Record<string, string> = {
  call_service:
    '{"domain":"light","service":"turn_on","entityId":"light.desk_strip"}',
  fire_event: '{"event":"loot_alert"}',
  publish: '{"topic":"filterlight/events","payload":"Loot alert"}',
};

function ImportReview({
  config,
  manifests,
  actions,
  preview,
  onImported,
}: Pick<ProfileProps, "config" | "manifests" | "actions" | "onImported"> & {
  preview: PreviewState;
}) {
  const tr = useTranslate();

  const { profile, base } = preview;
  const [targets, setTargets] = useState<Record<string, string>>({});
  const [local, setLocal] = useState<Record<string, string>>({});
  const [obs, setObs] = useState<Record<string, PipelineAction["params"]>>({});
  const [confirmed, setConfirmed] = useState(false);
  const task = useTask();
  const conflict =
    config.revision > base.revision ||
    task.error?.code === "config.revision_conflict";
  const candidates = profile.targets.map(({ slot, plugin }) => ({
    slot,
    plugin,
    targets: base.targets.filter(
      (target) =>
        target.plugin === plugin &&
        target.enabled !== false &&
        profile.pipelines.every((pipeline) =>
          pipeline.actions.every(
            (action) =>
              action.target !== slot ||
              actionIds(target, manifests).includes(action.action),
          ),
        ),
    ),
  }));
  const entries = profile.pipelines.flatMap((pipeline, index) =>
    pipeline.actions.map((action, actionIndex) => ({
      action,
      id: `${index}-${actionIndex}`,
      name: pipeline.name,
      position: actionIndex + 1,
      plugin:
        profile.targets.find(({ slot }) => slot === action.target)?.plugin ??
        "",
    })),
  );
  const complete =
    candidates.every(({ slot, targets: choices }) =>
      choices.some(({ id }) => id === targets[slot]),
    ) &&
    entries.every(({ plugin, action, id }) =>
      plugin === "obs"
        ? readyObs(action.action, obs[id] ?? {})
        : !fieldFor(plugin, action.action) || local[id]?.trim(),
    );

  function localize(action: PipelineAction, id: string): PipelineAction {
    const plugin =
      profile.targets.find(({ slot }) => slot === action.target)?.plugin ?? "";
    const field = fieldFor(plugin, action.action);
    const input = local[id]?.trim();
    const optional =
      input && needsLocalJson(plugin, action.action) ? parseJson(input) : {};
    if (!isRecord(optional))
      throw new RpcError("rpc.invalid_params", ["/params"]);
    return {
      ...action,
      target: targets[action.target],
      params: {
        ...action.params,
        ...(plugin === "obs" && obs[id]),
        ...optional,
        ...(field ? { [field.key]: input } : {}),
      },
    };
  }

  return (
    <div className="pipeline-section">
      <h3>{profile.name}</h3>
      <ul className="profile-pipeline-list">
        {profile.pipelines.map(({ id, name, trigger, actions }) => {
          const known = (trigger.game ? [trigger.game] : games).flatMap(
            (game) => eventsForGame(base, game),
          );
          const unbound =
            trigger.type === "drop"
              ? trigger.name?.filter((name) => !known.includes(name))
              : undefined;
          return (
            <li key={id}>
              <strong>{name}</strong>
              <span>
                {trigger.game ? gameNames[trigger.game] : tr("Both games")} ·{" "}
                {trigger.type} · {trigger.name?.join(", ") ?? "Any event name"}
              </span>
              <span>
                {actions.map((action) => actionLabel(action.action)).join(", ")}
              </span>
              {!!unbound?.length && (
                <span className="muted">
                  {tr("Set up bindings for")} {unbound.join(", ")}{" "}
                  {tr("before enabling this pipeline.")}
                </span>
              )}
            </li>
          );
        })}
      </ul>
      <details>
        <summary>{tr("Review profile JSON")}</summary>
        <ProfileCode code={textValue(profile)} />
      </details>
      <fieldset
        className="pipeline-form profile-mapping"
        disabled={task.busy || conflict}
      >
        <legend>{tr("Map the imported actions")}</legend>
        {candidates.map(({ slot, plugin, targets: choices }) => {
          const displayName =
            manifests.find(({ id }) => id === plugin)?.name ??
            Object.entries(pluginNames).find(([id]) => id === plugin)?.[1] ??
            plugin;
          return (
            <div key={slot}>
              <Field label={`Local target for ${slot}`}>
                <select
                  value={targets[slot] ?? ""}
                  onChange={(event) => {
                    setObs({});
                    setTargets({
                      ...targets,
                      [slot]: event.currentTarget.value,
                    });
                    setConfirmed(false);
                  }}
                >
                  <option value="">
                    {tr("Choose a target (")}
                    {displayName})
                  </option>
                  {choices.map(({ id, name }) => (
                    <option key={id} value={id}>
                      {name}
                    </option>
                  ))}
                </select>
              </Field>
              {!choices.length && (
                <p className="muted">
                  {tr("Add an enabled")} {displayName}{" "}
                  {tr("target that supports the listed actions.")}
                </p>
              )}
            </div>
          );
        })}
        {entries.map(({ action, id, plugin, name, position }) => {
          const field = fieldFor(plugin, action.action);
          const label = `${name} · action ${position}`;
          function change(value: string) {
            setLocal({ ...local, [id]: value });
            setConfirmed(false);
          }
          if (plugin === "obs") {
            const targetId = targets[action.target];
            if (!targetId) return null;
            return (
              <fieldset key={id}>
                <legend>{label}</legend>
                <ObsAction
                  key={targetId}
                  targetId={targetId}
                  actions={actions}
                  revision={base.revision}
                  action={action.action}
                  params={obs[id] ?? defaultParams("obs", action.action)}
                  change={(next) => {
                    setObs({ ...obs, [id]: next });
                    setConfirmed(false);
                  }}
                />
              </fieldset>
            );
          }
          if (field)
            return (
              <Field key={id} label={`${field.label} for ${label}`}>
                <input
                  placeholder={field.placeholder}
                  spellCheck={false}
                  value={local[id] ?? ""}
                  onChange={(event) => change(event.currentTarget.value)}
                />
              </Field>
            );
          if (!needsLocalJson(plugin, action.action)) return null;
          return (
            <Field key={id} label={`Local parameters (JSON) for ${label}`}>
              <textarea
                className="small-code"
                placeholder={localExamples[action.action] ?? "{}"}
                spellCheck={false}
                value={local[id] ?? ""}
                onChange={(event) => change(event.currentTarget.value)}
              />
            </Field>
          );
        })}
        <label className="check">
          <input
            type="checkbox"
            checked={confirmed}
            disabled={!complete}
            onChange={(event) => setConfirmed(event.currentTarget.checked)}
          />
          {tr("I reviewed the rules and destinations.")}
        </label>
      </fieldset>
      <p className="muted">
        {tr(
          "Imported pipelines are saved disabled. Enable each one in its pipeline editor when ready.",
        )}
      </p>
      {conflict && (
        <p className="notice warning" role="alert">
          {tr(
            "The saved revision changed. Preview the profile again to review the current targets.",
          )}
        </p>
      )}
      <ErrorNotice error={task.error} />
      <button
        type="button"
        className="primary"
        disabled={
          !actions.enabled ||
          !actions.can("config.validate") ||
          !actions.can("config.patch") ||
          !complete ||
          !confirmed ||
          task.busy ||
          conflict
        }
        onClick={() =>
          void task.run(async () => {
            const imported = importedPipelines(
              profile,
              base.pipelines,
              localize,
            );
            const pipelines = [...base.pipelines, ...imported];
            await validateConfig(actions, { ...base, pipelines });
            await patchConfig(actions, base.revision, [
              { op: "replace", path: "/pipelines", value: pipelines },
            ]);
            onImported(imported[0]);
          })
        }
      >
        {tr("Import disabled")}
      </button>
    </div>
  );
}

function ImportProfile(props: ProfileProps) {
  const tr = useTranslate();

  const { actions, config, mode } = props;
  const [code, setCode] = useState("");
  const [game, setGame] = useState<Game>(
    config.games.poe2?.enabled && !config.games.poe1?.enabled ? "poe2" : "poe1",
  );
  const [plugin, setPlugin] = useState("home-assistant");
  const [preview, setPreview] = useState<PreviewState>();
  const [review, setReview] = useState(0);
  const task = useTask();
  const preset = mode === "preset";

  return (
    <Panel
      title={
        preset
          ? tr("Loot light colors preset")
          : tr("Import an automation profile")
      }
    >
      <div className="pipeline-section">
        {preset ? (
          <>
            <p>
              {tr("Create one pipeline that flashes amber for")}{" "}
              <code>{tr("currency")}</code>
              {tr(", violet for")} <code>{tr("unique")}</code>
              {tr(", and cyan for")} <code>{tr("valuable")}</code>
              {tr(
                ". Use those event names when setting up your filter bindings.",
              )}
            </p>
            <div className="pipeline-fields">
              <Field label={tr("Preset game")}>
                <select
                  value={game}
                  onChange={(event) => {
                    setGame(
                      event.currentTarget.value === "poe2" ? "poe2" : "poe1",
                    );
                    setPreview(undefined);
                  }}
                >
                  {gameOptions().map(({ value, label }) => (
                    <option key={value} value={value}>
                      {label}
                    </option>
                  ))}
                </select>
              </Field>
              <Field label={tr("Lighting integration")}>
                <select
                  value={plugin}
                  onChange={(event) => {
                    setPlugin(event.currentTarget.value);
                    setPreview(undefined);
                  }}
                >
                  <option value="home-assistant">Home Assistant</option>
                  <option value="wled">WLED</option>
                </select>
              </Field>
            </div>
          </>
        ) : (
          <>
            <Field label={tr("Open a profile JSON file")}>
              <input
                type="file"
                accept=".json,application/json"
                disabled={task.busy}
                onChange={(event) => {
                  const file = event.currentTarget.files?.[0];
                  event.currentTarget.value = "";
                  if (!file) return;
                  setPreview(undefined);
                  setCode("");
                  void task.run(async () => {
                    if (file.size > profileJsonLimit)
                      throw new RpcError("rpc.request_too_large");
                    setCode(await file.text());
                  });
                }}
              />
            </Field>
            <Field label={tr("Profile JSON to import")}>
              <textarea
                className="small-code profile-code"
                value={code}
                spellCheck={false}
                disabled={task.busy}
                onChange={(event) => {
                  setCode(event.currentTarget.value);
                  setPreview(undefined);
                }}
              />
            </Field>
          </>
        )}
        <ErrorNotice error={task.error} />
        <div className="toolbar">
          <button
            type="button"
            className="primary"
            disabled={task.busy || (!preset && !code.trim())}
            onClick={() =>
              void task.run(async () => {
                setPreview(undefined);
                const profile = preset
                  ? lootColorProfile(game, plugin)
                  : readProfile(code);
                const base = actions.can("config.get")
                  ? await actions.refresh()
                  : config;
                setPreview({ profile, base });
                setReview(review + 1);
              })
            }
          >
            {tr("Preview profile")}
          </button>
        </div>
      </div>
      {preview && <ImportReview key={review} {...props} preview={preview} />}
    </Panel>
  );
}

export function PipelineProfiles(props: ProfileProps) {
  return props.mode === "share" ? (
    <ShareProfile {...props} />
  ) : (
    <ImportProfile {...props} />
  );
}
