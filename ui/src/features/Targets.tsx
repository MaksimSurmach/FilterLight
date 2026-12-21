import { useRef, useState } from "react";
import { isRecord, RpcError, schema, strictValidator } from "../api/contracts";
import type {
  ConfigDocument,
  DiscoveredEntity,
  ModeEnum,
  PluginManifest,
  RunTrace,
  TargetConfig,
  TargetView,
} from "../generated/contracts";
import { useTranslate } from "../shared/language";
import {
  ErrorNotice,
  Field,
  Notice,
  Panel,
  parseJson,
  pluginNames,
  Signal,
  textValue,
} from "../shared/ui";
import { useTask } from "../shared/useTask";
import { AutomationList } from "./AutomationList";
import { defaultAction, defaultParams, miBoxerAction } from "./action-defaults";
import {
  type ConfigActions,
  patchConfig,
  validateConfig,
} from "./configuration";
import {
  ConnectionWizard,
  LightSteps,
  targetCredentialId,
  SignIn,
  validAddress,
} from "./ConnectionWizard";
import { DeviceAlert } from "./DeviceAlert";
import { LedEditor, ledAction } from "./LedEditor";
import { LightDiscovery, ServerSearch, serviceParams } from "./LightDiscovery";
import { ObsAction, readyObs } from "./ObsAction";
import { actionLabel } from "./pipeline-editor-model";
import { Trace } from "./Trace";

const pluginKeys = [
  "webhook",
  "home-assistant",
  "mqtt",
  "wled",
  "obs",
] as const;
const credential = {
  obs: { key: "password", label: "OBS WebSocket password" },
  webhook: { key: "url", label: "Private webhook URL" },
  "home-assistant": { key: "token", label: "Access token" },
  mqtt: { key: "password", label: "Password" },
} as const;

function TargetTest({
  config,
  onAlert,
  target,
  guided,
  autoDiscover,
  revision,
  mode,
  manifest,
  actions,
}: {
  target: TargetConfig;
  guided: boolean;
  autoDiscover: boolean;
  config: ConfigDocument;
  onAlert(): void;
  revision: number;
  mode: ModeEnum | undefined;
  manifest?: PluginManifest;
  actions: ConfigActions;
}) {
  const tr = useTranslate();

  const suggested = defaultAction(target.plugin);
  const choices = manifest?.actions ?? [{ id: suggested.id }];
  const initial =
    choices.find(({ id }) => id === suggested.id)?.id ?? choices[0]?.id ?? "";
  const [action, setAction] = useState(initial);
  const [manual, setManual] = useState(!guided);
  const [selection, setSelection] = useState(0);
  const [light, setLight] = useState<DiscoveredEntity>();
  const strip = miBoxerAction(target.plugin, action);
  function initialParams(id: string) {
    return miBoxerAction(target.plugin, id)
      ? ""
      : textValue(defaultParams(target.plugin, id));
  }
  const [params, setParams] = useState(() => initialParams(initial));
  const stripParams = strip ? { [strip.key]: params } : undefined;
  const obs = target.plugin === "obs";
  const obsParams = obs ? parseJson(params) : undefined;
  const [confirm, setConfirm] = useState(false);
  const [trace, setTrace] = useState<RunTrace>();
  const task = useTask();
  const available =
    actions.can("plugins.testAction") &&
    !task.busy &&
    !!action &&
    (!strip || !!params.trim()) &&
    (!obs || (isRecord(obsParams) && readyObs(action, obsParams)));

  function edit(value: string) {
    setParams(value);
    setConfirm(false);
    setTrace(undefined);
  }

  const discover =
    target.plugin === "home-assistant" && actions.can("plugins.discover");
  if (target.plugin === "wled")
    return (
      <Panel title={tr("WLED effects")}>
        <div className="event-controls">
          <LedEditor
            revision={revision}
            targets={[target]}
            mode={mode}
            actions={actions}
          />
        </div>
      </Panel>
    );
  return (
    <Panel title={discover ? tr("Home Assistant lighting") : tr("Test action")}>
      {discover && <LightSteps step={manual ? 3 : 2} />}
      <div className="event-controls">
        {target.plugin === "home-assistant" && (
          <LightDiscovery
            autoDiscover={autoDiscover}
            targetId={target.id}
            revision={revision}
            actions={actions}
            disabled={task.busy || !!confirm}
            choose={(item, route) => {
              setSelection((value) => value + 1);
              setManual(true);
              setAction(route);
              setLight(route === ledAction ? item : undefined);
              edit(
                route === "call_service"
                  ? textValue(serviceParams(item))
                  : item.entityId,
              );
            }}
          />
        )}
        {discover && !manual ? (
          <button
            type="button"
            className="text-button"
            onClick={() => setManual(true)}
          >
            {tr("Choose an action manually")}
          </button>
        ) : (
          <>
            <p className="muted">
              {tr("Send one action to")} {target.name}{" "}
              {tr("using its saved connection settings.")}
            </p>
            <Field label={tr("Action")}>
              <select
                value={action}
                disabled={task.busy}
                onChange={(event) => {
                  const id = event.currentTarget.value;
                  setLight(undefined);
                  setAction(id);
                  edit(initialParams(id));
                }}
              >
                {choices.map(({ id }) => (
                  <option key={`form-${id}`} value={id}>
                    {id === ledAction
                      ? tr("LED flash")
                      : (miBoxerAction(target.plugin, id)?.name ??
                        (obs ? actionLabel(id) : id))}
                  </option>
                ))}
              </select>
            </Field>
            {action === ledAction && target.plugin === "home-assistant" ? (
              guided && light ? (
                <DeviceAlert
                  key={selection}
                  config={config}
                  mode={mode}
                  entity={light}
                  target={target}
                  actions={actions}
                  open={onAlert}
                  close={() => setManual(false)}
                />
              ) : (
                <LedEditor
                  key={selection}
                  revision={revision}
                  selectedLight={light}
                  targets={[target]}
                  mode={mode}
                  actions={actions}
                />
              )
            ) : (
              <>
                {obs && isRecord(obsParams) ? (
                  <ObsAction
                    actions={actions}
                    targetId={target.id}
                    revision={revision}
                    action={action}
                    params={obsParams}
                    change={(p) => edit(textValue(p))}
                  />
                ) : strip ? (
                  <>
                    <Field label={strip.label}>
                      <input
                        value={params}
                        placeholder={strip.example}
                        spellCheck={false}
                        disabled={task.busy}
                        onChange={(event) => edit(event.currentTarget.value)}
                      />
                    </Field>
                    <p className="muted">{strip.hint}</p>
                    {params && (
                      <details>
                        <summary>{tr("Pipeline action JSON")}</summary>
                        <pre>
                          {textValue({
                            target: target.id,
                            action,
                            params: stripParams,
                          })}
                        </pre>
                      </details>
                    )}
                  </>
                ) : (
                  <Field label={tr("Action parameters (JSON)")}>
                    <textarea
                      className="small-code"
                      value={params}
                      disabled={task.busy}
                      spellCheck={false}
                      onChange={(event) => edit(event.currentTarget.value)}
                    />
                  </Field>
                )}
                <div className="toolbar">
                  <button
                    type="button"
                    disabled={!available}
                    onClick={() => setConfirm(true)}
                  >
                    {tr("Test Action")}
                  </button>
                </div>
                {confirm &&
                  (mode !== "Live" ? (
                    <Notice code="app.execution_suppressed" />
                  ) : (
                    <div className="confirm">
                      <p>
                        {strip
                          ? `Run ${strip.name} for ${params} through ${target.name}?`
                          : `Send this action to ${target.name}?`}
                      </p>
                      <div className="toolbar">
                        <button type="button" onClick={() => setConfirm(false)}>
                          {tr("Cancel")}
                        </button>
                        <button
                          type="button"
                          className="primary"
                          disabled={!available}
                          onClick={() =>
                            void task.run(async () => {
                              const value = stripParams ?? parseJson(params);
                              if (!isRecord(value))
                                throw new RpcError("rpc.invalid_params", [
                                  "/params",
                                ]);
                              setConfirm(false);
                              setTrace(
                                await actions.client.call(
                                  "plugins.testAction",
                                  {
                                    targetId: target.id,
                                    action,
                                    params: value,
                                    confirmed: true,
                                    revision,
                                  },
                                ),
                              );
                              return undefined;
                            })
                          }
                        >
                          {tr("Confirm Test Action")}
                        </button>
                      </div>
                    </div>
                  ))}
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
                      {tr("Refresh test trace")}
                    </button>
                    <Trace trace={trace} test actions={actions} />
                  </>
                )}
              </>
            )}
          </>
        )}
      </div>
    </Panel>
  );
}

function TargetForm({
  config,
  lighting,
  original,
  duplicate,
  health,
  actions,
  onSaved,
  reconnect,
}: {
  config: ConfigDocument;
  original?: TargetConfig;
  duplicate?: TargetConfig;
  lighting: boolean;
  health?: TargetView["health"];
  actions: ConfigActions;
  onSaved(target: TargetConfig, revision: number): void;
  reconnect(target: TargetConfig): void;
}) {
  const tr = useTranslate();

  const [base, setBase] = useState(config);
  // The form is keyed by selection. Refreshing must never turn an edit into an insert.
  const [editing] = useState(!!original);
  const [draft, setDraft] = useState<TargetConfig>(
    duplicate ??
      original ??
      (lighting
        ? {
            id: config.targets.some((t) => t.id === "ha") ? "" : "ha",
            name: "Home Assistant",
            plugin: "home-assistant",
            config: {},
          }
        : { id: "", name: "", plugin: "webhook", config: {} }),
  );
  const [privateUrl, setPrivateUrl] = useState(!!original?.secrets?.url);
  const secretInput = useRef<HTMLInputElement>(null);
  const secret = draft.plugin === "wled" ? undefined : credential[draft.plugin];
  const stored = secret && draft.secrets?.[secret.key];
  const wantsSecret = secret && (draft.plugin !== "webhook" || privateUrl);
  const task = useTask();
  const busy = task.busy || !actions.enabled;
  const conflict =
    task.error?.code === "config.revision_conflict" ||
    config.revision !== base.revision;
  const removed = editing && !original;
  const canSave =
    !busy &&
    !conflict &&
    !removed &&
    actions.can("config.patch") &&
    actions.can("config.validate");

  function candidate(reference: string | undefined) {
    const target: TargetConfig = {
      ...draft,
      config: { ...draft.config },
      secrets: { ...draft.secrets },
    };
    if (secret) {
      if (wantsSecret && reference)
        target.secrets = { ...target.secrets, [secret.key]: reference };
      else if (target.secrets) delete target.secrets[secret.key];
    }
    if (draft.plugin === "webhook" && privateUrl) delete target.config.url;
    if (target.secrets && Object.keys(target.secrets).length === 0)
      delete target.secrets;
    const result = strictValidator().validate(schema.target, target);
    if (!result.isValid)
      throw new RpcError(
        "rpc.invalid_params",
        result.violations.map(({ path }) => path),
      );
    return target;
  }

  return (
    <Panel
      title={
        !editing &&
        (draft.plugin === "home-assistant" || draft.plugin === "wled")
          ? `Connect ${pluginNames[draft.plugin]}`
          : tr("Target details")
      }
      tools={
        health && (
          <Signal
            text={health.state}
            tone={health.state === "Healthy" ? "good" : "muted"}
          />
        )
      }
    >
      {!editing &&
        draft.plugin === "home-assistant" &&
        actions.can("plugins.discover") && <LightSteps step={0} />}
      {removed && (
        <p className="notice warning" role="alert">
          {tr(
            "This target was removed. Select another target or choose Add target.",
          )}
        </p>
      )}
      {!removed && conflict && (
        <div className="notice warning" role="alert">
          <span>
            {tr(
              "The saved revision changed. Refresh and review your settings before saving.",
            )}
          </span>
          <button
            type="button"
            disabled={busy}
            onClick={() =>
              void task.run(async () => {
                setBase(await actions.refresh());
                return "Revision refreshed. Review the target settings before saving.";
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
      <form
        className="target-form"
        autoComplete="off"
        onSubmit={(event) => {
          event.preventDefault();
          if (!canSave) return;
          void task.run(async () => {
            const index = base.targets.findIndex(({ id }) => id === draft.id);
            if (!editing && index >= 0)
              throw new RpcError("ui.target_id_in_use");
            if (editing && index < 0)
              throw new RpcError("config.revision_conflict");
            const input = secretInput.current;
            const replacement = wantsSecret && !!input?.value;
            // Validate the full shape before asking the credential store to create a
            // version. Actual credential bytes only go to secrets.set.
            candidate(replacement ? "secret://targets/provisional/v1" : stored);
            let reference = stored;
            if (replacement && input && secret) {
              if (!actions.can("secrets.set"))
                throw new RpcError("rpc.forbidden");
              const response = actions.client.call("secrets.set", {
                id: targetCredentialId(draft.id, secret.key),
                value: input.value,
              });
              input.value = "";
              reference = (await response).reference;
              setDraft({
                ...draft,
                secrets: { ...draft.secrets, [secret.key]: reference },
              });
            }
            const target = candidate(reference);
            const targets = [...base.targets];
            if (index >= 0) targets[index] = target;
            else targets.push(target);
            await validateConfig(actions, { ...base, targets });
            const updated = await patchConfig(actions, base.revision, [
              { op: "replace", path: "/targets", value: targets },
            ]);
            setBase(updated);
            onSaved(target, updated.revision);
            return undefined;
          });
        }}
      >
        <div className="form-grid">
          {!editing && draft.plugin === "home-assistant" && !busy && (
            <>
              <ServerSearch
                actions={actions}
                choose={(url) => {
                  if (secretInput.current) secretInput.current.value = "";
                  setDraft({ ...draft, config: { url }, secrets: undefined });
                }}
              />
              <details className="light-setup">
                <summary>{tr("Set up a Philips Hue bridge")}</summary>
                <p className="muted">
                  {tr(
                    "Add the bridge in Home Assistant and connect to Home Assistant here.",
                  )}
                </p>
                <ServerSearch actions={actions} service="hue" />
              </details>
            </>
          )}
          {draft.plugin === "wled" && !busy && (
            <ServerSearch
              actions={actions}
              service="wled"
              choose={(url) => {
                if (!URL.canParse(url)) return;
                setDraft({
                  ...draft,
                  config: { address: new URL(url).hostname },
                });
              }}
            />
          )}
          <Field label={tr("Name")}>
            <input
              required
              value={draft.name}
              disabled={busy}
              onChange={(event) =>
                setDraft({ ...draft, name: event.currentTarget.value })
              }
              maxLength={100}
            />
          </Field>
          <Field label={tr("Target ID")}>
            <input
              required
              value={draft.id}
              disabled={busy || editing}
              spellCheck={false}
              pattern="[a-zA-Z0-9._\-]+"
              onChange={(event) =>
                setDraft({ ...draft, id: event.currentTarget.value })
              }
            />
          </Field>
          <Field label={tr("Integration")}>
            <select
              value={draft.plugin}
              disabled={busy || editing}
              onChange={(event) => {
                const plugin = pluginKeys.find(
                  (key) => key === event.currentTarget.value,
                );
                if (plugin) {
                  setDraft({
                    ...draft,
                    plugin,
                    config: plugin === "obs" ? { port: 4455 } : {},
                    secrets: undefined,
                  });
                  setPrivateUrl(false);
                }
              }}
            >
              {pluginKeys.map((plugin) => (
                <option key={plugin} value={plugin}>
                  {pluginNames[plugin]}
                </option>
              ))}
            </select>
          </Field>
          {draft.plugin === "webhook" && (
            <label className="check">
              <input
                type="checkbox"
                checked={privateUrl}
                disabled={busy}
                onChange={(event) => setPrivateUrl(event.currentTarget.checked)}
              />{" "}
              {tr("Store webhook URL as a secret")}
            </label>
          )}
          {draft.plugin === "obs" ? (
            <div>
              <Field label={tr("OBS WebSocket port")}>
                <input
                  type="number"
                  required
                  min={1024}
                  max={65535}
                  value={draft.config.port ?? ""}
                  disabled={busy}
                  onChange={(event) =>
                    setDraft({
                      ...draft,
                      config: {
                        port: event.currentTarget.value
                          ? event.currentTarget.valueAsNumber
                          : undefined,
                      },
                    })
                  }
                />
              </Field>
              <small>
                {tr(
                  "Enable the OBS WebSocket server with authentication on this PC. Only loopback connections are supported. FilterLight sends commands and reads scene names, never video.",
                )}
              </small>
            </div>
          ) : draft.plugin === "mqtt" ? (
            <>
              <Field label={tr("Broker host")}>
                <input
                  required
                  value={draft.config.broker ?? ""}
                  disabled={busy}
                  spellCheck={false}
                  onChange={(event) =>
                    setDraft({
                      ...draft,
                      config: {
                        ...draft.config,
                        broker: event.currentTarget.value,
                      },
                    })
                  }
                />
              </Field>
              <Field label={tr("Port (optional)")}>
                <input
                  type="number"
                  min={1}
                  max={65535}
                  value={draft.config.port ?? ""}
                  disabled={busy}
                  onChange={(event) =>
                    setDraft({
                      ...draft,
                      config: {
                        ...draft.config,
                        port: event.currentTarget.value
                          ? event.currentTarget.valueAsNumber
                          : undefined,
                      },
                    })
                  }
                />
              </Field>
              <Field label={tr("Username (optional)")}>
                <input
                  value={draft.config.username ?? ""}
                  disabled={busy}
                  onChange={(event) =>
                    setDraft({
                      ...draft,
                      config: {
                        ...draft.config,
                        username: event.currentTarget.value || undefined,
                      },
                    })
                  }
                />
              </Field>
              <label className="check">
                <input
                  type="checkbox"
                  checked={!!draft.config.tls}
                  disabled={busy}
                  onChange={(event) =>
                    setDraft({
                      ...draft,
                      config: {
                        ...draft.config,
                        tls: event.currentTarget.checked,
                      },
                    })
                  }
                />{" "}
                {tr("Use TLS")}
              </label>
            </>
          ) : draft.plugin === "wled" ? (
            <div>
              <Field label={tr("WLED IPv4 address")}>
                <input
                  required
                  value={draft.config.address ?? ""}
                  disabled={busy}
                  placeholder="192.168.1.50"
                  spellCheck={false}
                  onChange={(event) =>
                    setDraft({
                      ...draft,
                      config: { address: event.currentTarget.value },
                    })
                  }
                />
              </Field>
              <small className="muted">
                {tr("Use your controller’s private IPv4 address.")}
              </small>
            </div>
          ) : (
            !privateUrl && (
              <Field
                label={
                  draft.plugin === "webhook"
                    ? tr("Public webhook endpoint")
                    : tr("Home Assistant endpoint")
                }
              >
                <input
                  required
                  type="url"
                  spellCheck={false}
                  value={draft.config.url ?? ""}
                  disabled={busy}
                  onChange={(event) => {
                    const ha = draft.plugin === "home-assistant";
                    if (ha && secretInput.current)
                      secretInput.current.value = "";
                    setDraft({
                      ...draft,
                      secrets: ha ? undefined : draft.secrets,
                      config: {
                        ...draft.config,
                        url: event.currentTarget.value,
                      },
                    });
                  }}
                />
              </Field>
            )
          )}
          {wantsSecret && secret && (
            <div className="secret-field">
              <Field
                label={
                  stored
                    ? `Replace ${secret.label.toLowerCase()} (optional)`
                    : secret.label
                }
              >
                <input
                  key={draft.plugin}
                  type="password"
                  autoComplete="new-password"
                  spellCheck={false}
                  ref={secretInput}
                  disabled={busy || !actions.can("secrets.set")}
                  required={!stored && draft.plugin !== "mqtt"}
                />
              </Field>
              <small>
                {stored
                  ? tr("Secret is stored in the credential store.")
                  : tr(
                      "A new value is stored as a credential. Configuration keeps its reference.",
                    )}
              </small>
            </div>
          )}
          <label className="check">
            <input
              type="checkbox"
              checked={draft.enabled !== false}
              disabled={busy}
              onChange={(event) =>
                setDraft({ ...draft, enabled: event.currentTarget.checked })
              }
            />{" "}
            {tr("Target enabled")}
          </label>
        </div>
        <div className="panel-footer">
          {editing &&
            draft.plugin === "home-assistant" &&
            actions.can("ha.login") && (
              <button
                type="button"
                disabled={
                  !canSave ||
                  !draft.name.trim() ||
                  !validAddress(draft.config.url?.trim() ?? "")
                }
                onClick={() => reconnect(draft)}
              >
                {tr("Sign in with Home Assistant")}
              </button>
            )}
          <button type="submit" className="primary" disabled={!canSave}>
            {tr("Save target")}
          </button>
          <button
            type="button"
            disabled={busy || !actions.can("plugins.validate")}
            onClick={() =>
              void task.run(async () => {
                await actions.client.call("plugins.validate", {
                  target: candidate(stored),
                });
                return "Target validation passed. Save any changes to use them.";
              })
            }
          >
            {tr("Validate target")}
          </button>
          {original && (
            <button
              type="button"
              disabled={busy || !actions.can("health.check")}
              onClick={() =>
                void task.run(async () => {
                  await actions.client.call("health.check", {
                    subject: { kind: "Target", targetId: original.id },
                  });
                  return "Health check requested.";
                })
              }
            >
              {tr("Check health")}
            </button>
          )}
        </div>
      </form>
    </Panel>
  );
}

export function Targets({
  config,
  lighting = false,
  startNew = false,
  reconnectId,
  mode,
  targets,
  manifests,
  actions,
}: {
  config: ConfigDocument;
  mode: ModeEnum | undefined;
  targets: TargetView[];
  lighting?: boolean;
  startNew?: boolean;
  reconnectId?: string;
  manifests: PluginManifest[];
  actions: ConfigActions;
}) {
  const tr = useTranslate();

  const [id, setId] = useState(
    reconnectId ??
      (startNew
        ? ""
        : ((lighting
            ? config.targets.find(
                (t) =>
                  (t.plugin === "home-assistant" || t.plugin === "wled") &&
                  t.enabled !== false,
              )
            : config.targets[0]
          )?.id ?? "")),
  );
  const [relogin, setRelogin] = useState(() => {
    const target = config.targets.find(
      (t) => t.id === reconnectId && t.plugin === "home-assistant",
    );
    return target ? { target, base: config } : undefined;
  });
  const [dirty, setDirty] = useState(false);
  const [version, setVersion] = useState(0);
  const [duplicate, setDuplicate] = useState<TargetConfig>();
  const [prefill, setPrefill] = useState<TargetConfig>();
  const [alertSaved, setAlertSaved] = useState(false);
  const [newLighting, setNewLighting] = useState(lighting);
  const [savedRevision, setSavedRevision] = useState<number>();
  // A concurrent refresh can delay the saved target's arrival in props.
  const current =
    savedRevision === undefined || config.revision >= savedRevision;
  function select(next: string, base?: ConfigDocument, copy?: TargetConfig) {
    if (
      dirty &&
      base === config &&
      !window.confirm(tr("Discard unsaved target edits?"))
    )
      return;
    setId(next);
    setDirty(false);
    setVersion((old) => old + 1);
    setPrefill(undefined);
    setDuplicate(copy);
    setSavedRevision(undefined);
  }

  function saved(target: TargetConfig, revision: number) {
    setDirty(false);
    setDuplicate(undefined);
    setPrefill(undefined);
    setId(target.id);
    setSavedRevision(revision);
  }
  if (relogin?.target.config.url)
    return (
      <Panel title={tr("Connect devices")}>
        <LightSteps step={1} />
        <div className="connection-wizard">
          <SignIn
            existing={relogin.target}
            config={relogin.base}
            actions={actions}
            url={relogin.target.config.url.trim()}
            name={relogin.target.name}
            back={() => {
              if (config.revision === relogin.base.revision)
                setPrefill(relogin.target);
              setRelogin(undefined);
            }}
            saved={(target, revision) => {
              setRelogin(undefined);
              setNewLighting(true);
              setVersion((old) => old + 1);
              saved(target, revision);
            }}
          />
        </div>
      </Panel>
    );
  if (newLighting && !id && !duplicate)
    return (
      <ConnectionWizard
        config={config}
        actions={actions}
        saved={saved}
        advanced={(target) => {
          setPrefill(target);
          setNewLighting(false);
        }}
      />
    );
  const selected = config.targets.find((target) => target.id === id);
  const health = targets.find(
    (target) => target.targetId === selected?.id,
  )?.health;
  const details = (
    <TargetForm
      duplicate={duplicate ?? prefill}
      key={`form-${newLighting}-${id}-${version}`}
      lighting={newLighting}
      config={config}
      original={selected}
      health={health}
      actions={actions}
      reconnect={(target) => setRelogin({ target, base: config })}
      onSaved={saved}
    />
  );
  return (
    <div className="split targets-layout">
      <Panel
        title={tr("Targets")}
        tools={
          <button
            type="button"
            onClick={() => {
              select("", config);
              setNewLighting(lighting);
            }}
          >
            {tr("Add target")}
          </button>
        }
      >
        {!config.targets.length && (
          <p className="empty">{tr("No manual targets configured.")}</p>
        )}
        <AutomationList
          kind="targets"
          config={config}
          actions={actions}
          current={id}
          dirty={dirty}
          choose={select}
          duplicateTarget={(draft) => select("", undefined, draft)}
        />
      </Panel>
      <div className="stack">
        {alertSaved && (
          <p role="status" className="feedback">
            {tr("Alert saved. Open Pipelines to review or edit the rule.")}
          </p>
        )}
        {savedRevision !== undefined && (
          <p role="status" className="feedback">
            {tr("Target saved.")}
          </p>
        )}
        {current && selected && selected.enabled !== false && (
          <TargetTest
            key={`test-${selected.id}-${config.revision}`}
            revision={config.revision}
            guided={newLighting}
            autoDiscover={newLighting && savedRevision === config.revision}
            config={config}
            onAlert={() => setAlertSaved(true)}
            target={selected}
            mode={mode}
            actions={actions}
            manifest={manifests.find(
              (manifest) => manifest.id === selected.plugin,
            )}
          />
        )}
        {current && (
          <div onChangeCapture={() => setDirty(true)}>
            {duplicate && (
              <p>
                {tr(
                  "New disabled copy. Enter any required credentials before saving.",
                )}
              </p>
            )}
            {newLighting && selected ? (
              <details className="light-setup">
                <summary>{tr("Target details")}</summary>
                {details}
              </details>
            ) : (
              details
            )}
          </div>
        )}
      </div>
    </div>
  );
}
