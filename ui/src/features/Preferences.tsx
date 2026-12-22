import { useState } from "react";
import configSchema from "../../../schemas/config/config-document.schema.json";
import targetSchema from "../../../schemas/config/target-config.schema.json";
import { readOutput, schema } from "../api/contracts";
import type { ConfigDocument } from "../generated/contracts";
import { useTranslate } from "../shared/language";
import { ErrorNotice, Field, gameNames, Panel } from "../shared/ui";
import { useTask } from "../shared/useTask";
import {
  type ConfigActions,
  patchConfig,
  validateConfig,
} from "./configuration";
import { folderUnavailable, reloadFolder, SoundFolder } from "./SoundFolder";

const { app, health, sources } = configSchema.definitions;
const targetFields = targetSchema.properties;
const arbiter = targetSchema.definitions.arbiter.properties;
const interval = {
  minimum: 0,
  maximum: targetSchema.definitions.healthIntervalSec.anyOf[1].maximum ?? 3600,
  default: 60,
};
type Range = { minimum: number; maximum: number; default: number };
function Numeric({
  label,
  name,
  range,
  value,
}: {
  label: string;
  name: string;
  range: Range;
  value?: number;
}) {
  return (
    <Field label={label}>
      <input
        type="number"
        required
        name={name}
        defaultValue={value ?? range.default}
        min={range.minimum}
        max={range.maximum}
        step={1}
        title={`Default ${range.default} · ${range.minimum}–${range.maximum}`}
      />
    </Field>
  );
}

const supportsParallelism = (plugin: string) =>
  !["mqtt", "wled", "obs"].includes(plugin);

type Props = {
  group?: "general" | "health" | "diagnostics";
  config: ConfigDocument;
  actions: ConfigActions;
};
export function Preferences({ config, actions, group }: Props) {
  const tr = useTranslate();

  const [base, setBase] = useState(config);
  const [defaults, setDefaults] = useState(false);
  const [epoch, setEpoch] = useState(0);
  const task = useTask();
  const stale = base.revision !== config.revision;
  const [invalid, setInvalid] = useState("");
  const current = defaults ? undefined : base;
  function reset(clear: boolean) {
    setDefaults(clear);
    setBase(config);
    setEpoch(epoch + 1);
    setInvalid("");
  }
  return (
    <Panel title={tr("Preferences")}>
      <form
        key={epoch}
        onSubmit={(event) => {
          event.preventDefault();
          const data = new FormData(event.currentTarget);
          const number = (name: string) => Number(data.get(name));
          const checked = (name: string) => data.has(name);
          const sourceSettings = { ...base.sources };
          for (const game of ["poe1", "poe2"] as const) {
            if (!base.games[game]?.enabled) continue;
            const mode = data.get(`${game}.mode`);
            if (
              mode !== "auto" &&
              mode !== "off" &&
              mode !== "oplock" &&
              mode !== "cloudfiles"
            )
              return;
            sourceSettings[game] = {
              ...sourceSettings[game],
              filterSound: { mode },
              clientLog: { enabled: checked(`${game}.log`) },
              checkGameSettings: checked(`${game}.ini`),
              processPollMs: number(`${game}.process`),
              logPollMs: number(`${game}.poll`),
            };
          }
          const healthSettings = {
            ...base.health,
            sourceIntervalSec: number("sourceInterval"),
            gameSettingsIntervalSec: number("iniInterval"),
            targetIntervalSec: number("interval"),
            probeTimeoutMs: number("probe"),
            degradedAfter: number("degraded"),
            unavailableAfter: number("unavailable"),
            backoffInitialSec: number("initial"),
            backoffMaxSec: number("maximum"),
            jitterPct: number("jitter"),
          };
          if (healthSettings.degradedAfter > healthSettings.unavailableAfter) {
            setInvalid(
              tr("Unavailable must be at least the degraded threshold."),
            );
            return;
          }
          if (healthSettings.backoffInitialSec > healthSettings.backoffMaxSec) {
            setInvalid(tr("Maximum retry time must cover the initial wait."));
            return;
          }
          const validInterval = (n: number) => n === 0 || n >= 10;
          if (
            !validInterval(healthSettings.targetIntervalSec) ||
            base.targets.some(
              (_, i) =>
                data.get(`health${i}`) !== "" &&
                !validInterval(number(`health${i}`)),
            )
          ) {
            setInvalid(tr("Use 0 or at least 10 seconds for health checks."));
            return;
          }
          const targets = base.targets.map((t, i) => {
            const settings = {
              ...t.arbiter,
              maxQueue: number(`queue${i}`),
              startDeadlineMs: number(`deadline${i}`),
            };
            const resource = String(data.get(`resource${i}`) ?? "").trim();
            if (resource) settings.resourceKey = resource;
            else delete settings.resourceKey;
            const next = {
              ...t,
              timeoutMs: number(`timeout${i}`),
              arbiter: settings,
            };
            if (supportsParallelism(t.plugin))
              next.parallelism = number(`parallel${i}`);
            if (data.get(`health${i}`) === "") delete next.healthIntervalSec;
            else next.healthIntervalSec = number(`health${i}`);
            return next;
          });
          setInvalid("");
          void task.run(async () => {
            let moved = false;
            for (const game of ["poe1", "poe2"] as const) {
              const source = sourceSettings[game];
              if (!source || !base.games[game]?.enabled) continue;
              const path = String(data.get(`${game}.folder`) ?? "").trim();
              if (path === (source.soundsDir ?? "")) continue;
              const result = await actions.client.call("sounds.folders", {
                game,
                ...(path ? { path } : {}),
              });
              if (path) {
                const option = result.folders.find((f) => f.path === path);
                if (!option || option.status === "unavailable") {
                  setInvalid(tr(folderUnavailable));
                  return undefined;
                }
                source.soundsDir = path;
              } else delete source.soundsDir;
              if (result.active) source.previousSoundsDir = result.active;
              moved = true;
            }
            const candidate = {
              ...base,
              app: {
                ...base.app,
                acceptMaxAgeMs: number("age"),
                uiPort: number("port"),
                executionMode: data.get("mode"),
                logLevel: data.get("level"),
                logRetentionDays: number("days"),
                logMaxTotalMiB: number("size"),
              },
              health: healthSettings,
              notifications: {
                ...base.notifications,
                deferWhileFullscreen: checked("defer"),
                windowsEventLog: checked("events"),
              },
              sources: sourceSettings,
              targets,
            };
            const document = readOutput(schema.config, candidate).value;
            await validateConfig(actions, document);
            const patch = (
              ["app", "health", "notifications", "sources", "targets"] as const
            )
              .filter(
                (key) =>
                  JSON.stringify(base[key]) !== JSON.stringify(document[key]),
              )
              .map((key) => ({
                op: "add" as const,
                path: `/${key}`,
                value: document[key],
              }));
            if (!patch.length) return tr("No changes to save.");
            const saved = await patchConfig(actions, base.revision, patch);
            setBase(saved);
            setDefaults(false);
            setEpoch(epoch + 1);
            if (moved) return tr(reloadFolder);
            return tr(
              "Preferences saved. Restart FilterLight for port changes.",
            );
          });
        }}
      >
        <fieldset
          hidden={group !== undefined && group !== "general"}
          disabled={task.busy || !actions.enabled}
        >
          <legend>{tr("General")}</legend>
          <p>
            {tr(
              "To launch in the tray at sign-in, choose Start with Windows from the FilterLight tray menu. Windows Startup apps shows whether sign-in is enabled.",
            )}
          </p>
          <div className="form-grid">
            <Field label={tr("Execution mode")}>
              <select
                name="mode"
                defaultValue={
                  current?.app?.executionMode ??
                  app.properties.executionMode.default
                }
              >
                <option value="live">{tr("Live")}</option>
                <option value="logOnly">{tr("Log only")}</option>
              </select>
            </Field>
            <Numeric
              label={tr("Maximum event age (ms)")}
              name="age"
              range={app.properties.acceptMaxAgeMs}
              value={current?.app?.acceptMaxAgeMs}
            />
            <Numeric
              label={tr("Preferred dashboard port")}
              name="port"
              range={app.properties.uiPort}
              value={current?.app?.uiPort}
            />
          </div>
          <p>
            {tr(
              "Mode changes apply immediately unless paused. The port applies at next start. If the port is busy, FilterLight uses another loopback port.",
            )}
          </p>
        </fieldset>
        {(["poe1", "poe2"] as const).map(
          (game) =>
            base.games[game]?.enabled && (
              <fieldset
                hidden={group !== undefined && group !== "general"}
                key={game}
                disabled={task.busy || !actions.enabled}
              >
                <legend>{gameNames[game]}</legend>
                <SoundFolder
                  game={game}
                  actions={actions}
                  initial={current?.sources?.[game]?.soundsDir}
                />
                <div className="form-grid">
                  <Field label={tr("Sound detector")}>
                    <select
                      name={`${game}.mode`}
                      defaultValue={
                        current?.sources?.[game]?.filterSound?.mode ?? "auto"
                      }
                    >
                      <option value="auto">{tr("Automatic")}</option>
                      <option value="cloudfiles">{tr("Cloud Files")}</option>
                      <option value="oplock">{tr("Oplock")}</option>
                      <option value="off">{tr("Off")}</option>
                    </select>
                  </Field>
                  <Numeric
                    label={tr("Process poll (ms, fastest enabled game wins)")}
                    name={`${game}.process`}
                    range={sources.properties.processPollMs}
                    value={current?.sources?.[game]?.processPollMs}
                  />
                  <Numeric
                    label={tr("Client log poll (ms)")}
                    name={`${game}.poll`}
                    range={sources.properties.logPollMs}
                    value={current?.sources?.[game]?.logPollMs}
                  />
                  <label className="check">
                    <input
                      type="checkbox"
                      name={`${game}.log`}
                      defaultChecked={
                        current?.sources?.[game]?.clientLog?.enabled ?? true
                      }
                    />
                    {tr("Read game events from Client.txt")}
                  </label>
                  <label className="check">
                    <input
                      type="checkbox"
                      name={`${game}.ini`}
                      defaultChecked={
                        current?.sources?.[game]?.checkGameSettings ?? true
                      }
                    />
                    {tr("Check saved filter selection")}
                  </label>
                </div>
              </fieldset>
            ),
        )}
        <fieldset hidden={group !== undefined && group !== "health"}>
          <legend>{tr("Health and notifications")}</legend>
          <div className="form-grid">
            <Numeric
              name="sourceInterval"
              label={tr("Detector check interval (seconds)")}
              range={health.properties.sourceIntervalSec}
              value={current?.health?.sourceIntervalSec}
            />
            <Numeric
              name="iniInterval"
              label={tr("Saved selection check interval (seconds)")}
              range={health.properties.gameSettingsIntervalSec}
              value={current?.health?.gameSettingsIntervalSec}
            />
            <Numeric
              name="interval"
              label={tr("Target check interval (seconds)")}
              range={interval}
              value={current?.health?.targetIntervalSec}
            />
            <Numeric
              name="probe"
              label={tr("Probe timeout (ms)")}
              range={health.properties.probeTimeoutMs}
              value={current?.health?.probeTimeoutMs}
            />
            <Numeric
              name="degraded"
              label={tr("Degraded after failures")}
              range={health.properties.degradedAfter}
              value={current?.health?.degradedAfter}
            />
            <Numeric
              name="unavailable"
              label={tr("Unavailable after failures")}
              range={health.properties.unavailableAfter}
              value={current?.health?.unavailableAfter}
            />
            <Numeric
              name="initial"
              label={tr("First health retry (seconds)")}
              range={health.properties.backoffInitialSec}
              value={current?.health?.backoffInitialSec}
            />
            <Numeric
              name="maximum"
              label={tr("Maximum health retry (seconds)")}
              range={health.properties.backoffMaxSec}
              value={current?.health?.backoffMaxSec}
            />
            <Numeric
              name="jitter"
              label={tr("Retry jitter (%)")}
              range={health.properties.jitterPct}
              value={current?.health?.jitterPct}
            />
            <label className="check">
              <input
                type="checkbox"
                name="defer"
                defaultChecked={
                  current?.notifications?.deferWhileFullscreen ?? true
                }
              />
              {tr("Defer notifications in fullscreen")}
            </label>
            <label className="check">
              <input
                type="checkbox"
                name="events"
                defaultChecked={current?.notifications?.windowsEventLog ?? true}
              />
              {tr("Use Windows Event Log")}
            </label>
          </div>
          <p>
            {tr(
              "Set the check interval to 0 to disable periodic probes. Webhooks need a health endpoint.",
            )}
          </p>
        </fieldset>
        <fieldset hidden={group !== undefined && group !== "diagnostics"}>
          <legend>{tr("Local diagnostic history")}</legend>
          <div className="form-grid">
            <Field label={tr("Detail level")}>
              <select
                name="level"
                defaultValue={current?.app?.logLevel ?? "info"}
              >
                {app.properties.logLevel.enum.map((level) => (
                  <option key={level}>{level}</option>
                ))}
              </select>
            </Field>
            <Numeric
              label={tr("Keep logs (days)")}
              name="days"
              range={app.properties.logRetentionDays}
              value={current?.app?.logRetentionDays}
            />
            <Numeric
              label={tr("Total limit (MiB)")}
              name="size"
              range={app.properties.logMaxTotalMiB}
              value={current?.app?.logMaxTotalMiB}
            />
          </div>
        </fieldset>
        {base.targets.map((target, i) => {
          const saved = current?.targets[i];
          return (
            <fieldset
              hidden={group !== undefined && group !== "health"}
              key={target.id}
            >
              <legend>{target.name}</legend>
              <div className="form-grid">
                <Numeric
                  label={tr("Action timeout (ms)")}
                  name={`timeout${i}`}
                  range={{
                    ...targetFields.timeoutMs,
                    minimum:
                      target.connectTimeoutMs ??
                      targetFields.connectTimeoutMs.default,
                  }}
                  value={saved?.timeoutMs}
                />
                <Numeric
                  label={tr("Queue limit")}
                  name={`queue${i}`}
                  range={arbiter.maxQueue}
                  value={saved?.arbiter?.maxQueue}
                />
                <Numeric
                  label={tr("Start deadline (ms)")}
                  name={`deadline${i}`}
                  range={arbiter.startDeadlineMs}
                  value={saved?.arbiter?.startDeadlineMs}
                />
                {supportsParallelism(target.plugin) && (
                  <Numeric
                    label={tr("Parallel actions")}
                    name={`parallel${i}`}
                    range={targetFields.parallelism}
                    value={saved?.parallelism}
                  />
                )}
                <Field label={tr("Shared resource key")}>
                  <input
                    name={`resource${i}`}
                    defaultValue={saved?.arbiter?.resourceKey ?? ""}
                    placeholder={tr("Separate resource")}
                  />
                </Field>
                <Field label={tr("Check interval override (seconds)")}>
                  <input
                    type="number"
                    name={`health${i}`}
                    min={0}
                    max={interval.maximum}
                    defaultValue={saved?.healthIntervalSec}
                    placeholder={tr("Use global interval")}
                  />
                </Field>
              </div>
            </fieldset>
          );
        })}
        {stale && (
          <p role="alert">
            {tr("Preferences changed elsewhere. Reload before editing.")}
          </p>
        )}
        {invalid && <p role="alert">{invalid}</p>}
        <ErrorNotice error={task.error} />
        {task.message && <p role="status">{task.message}</p>}
        <div className="toolbar">
          <button
            className="primary"
            type="submit"
            disabled={
              stale ||
              task.busy ||
              !actions.can("config.patch") ||
              !actions.can("config.validate")
            }
          >
            {task.busy ? tr("Saving…") : tr("Save preferences")}
          </button>
          <button
            type="button"
            disabled={task.busy}
            onClick={() => reset(false)}
          >
            {tr("Reload saved")}
          </button>
          <button
            type="button"
            disabled={task.busy || stale}
            onClick={() => reset(true)}
          >
            {tr("Reset to defaults")}
          </button>
        </div>
      </form>
    </Panel>
  );
}
