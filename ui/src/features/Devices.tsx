import { useEffect, useRef, useState } from "react";
import { RpcError } from "../api/contracts";
import type {
  AppView,
  ConfigDocument,
  DiscoveredEntity,
  PipelineAction,
  PluginManifest,
  TargetConfig,
} from "../generated/contracts";
import { ErrorNotice, Field, Panel, pluginNames } from "../shared/ui";
import { useTask } from "../shared/useTask";
import {
  type ConfigActions,
  patchConfig,
  validateConfig,
} from "./configuration";
import { LedEditor } from "./LedEditor";
import { routes } from "./LightDiscovery";
import { effectPresets, effectSupport, isPreset } from "./light-effects";
import { eventsForGame, starter } from "./pipeline-editor-model";

type Service = "home-assistant" | "hue" | "wled";
type Support = "Supported" | "Via Home Assistant" | "Unsupported" | "Unknown";
interface Device {
  key: string;
  name: string;
  source: string;
  type: string;
  status: Support;
  availability: string;
  effects: string[];
  target?: TargetConfig;
  entity?: DiscoveredEntity;
}
interface Result {
  devices: Device[];
  error?: RpcError;
  time: string;
  truncated?: boolean;
  missing: string[];
}
interface Props {
  config: ConfigDocument;
  view: AppView;
  actions: ConfigActions;
  manifests: PluginManifest[];
  openTargets(): void;
  openPipelines(): void;
}
function entityDevice(target: TargetConfig, entity: DiscoveredEntity): Device {
  const supported = routes(entity);
  const effects: string[] = Object.entries(effectPresets)
    .filter(([id]) => isPreset(id) && effectSupport(entity, id))
    .map(([, v]) => v.name);
  if (entity.flash && supported.some(([id]) => id === "miboxer_flash"))
    effects.push("Short flash");
  if (entity.kind === "scene" && supported.length) effects.push("Scene");
  return {
    target,
    entity,
    key: `${target.id}/${entity.entityId}`,
    name: entity.name,
    source: target.name,
    type: entity.kind,
    status: supported.length
      ? "Via Home Assistant"
      : entity.available
        ? "Unsupported"
        : "Unknown",
    availability: entity.available ? "Available" : "Unavailable",
    effects,
  };
}

export function Devices(props: Props) {
  return <Inventory key={props.config.revision} {...props} />;
}
function Inventory({
  config,
  view,
  actions,
  manifests,
  openTargets,
  openPipelines,
}: Props) {
  const [results, setResults] = useState<Record<string, Result>>({});
  const [service, setService] = useState<Service>("home-assistant");
  const [ignored, setIgnored] = useState<string[]>([]);
  const [showIgnored, setShowIgnored] = useState(false);
  const [search, setSearch] = useState("");
  const [kind, setKind] = useState("");
  const [status, setStatus] = useState("");
  const [active, setActive] = useState<string>();
  const [progress, setProgress] = useState("");
  const task = useTask();
  const live = useRef(true);
  useEffect(() => {
    live.current = true;
    return () => {
      live.current = false;
    };
  }, []);
  const servers = config.targets.filter(
    (t) => t.enabled !== false && t.plugin === "home-assistant",
  );
  const saved = config.targets.map((target): Device => {
    const health = view.targets.find((v) => v.targetId === target.id)?.health
      .state;
    const enabled = target.enabled !== false;
    const direct =
      target.plugin === "wled" &&
      enabled &&
      manifests.some((m) => m.id === target.plugin);
    const effects = direct
      ? Object.values(effectPresets).map((effect) => effect.name)
      : [];
    return {
      key: `target/${target.id}`,
      target,
      name: target.name,
      source: "Saved target",
      type: pluginNames[target.plugin],
      status: direct && health === "Healthy" ? "Supported" : "Unknown",
      availability: enabled ? (health ?? "Unchecked") : "Disabled",
      effects,
    };
  });
  const found = [...saved, ...Object.values(results).flatMap((r) => r.devices)];
  const devices = found.filter(
    (d) =>
      (showIgnored || !ignored.includes(d.key)) &&
      (!kind || d.type === kind) &&
      (!status || d.status === status) &&
      [d.name, d.type, d.source, d.entity?.entityId]
        .join(" ")
        .toLowerCase()
        .includes(search.toLowerCase()),
  );
  async function run(
    key: string,
    source: string,
    query: () => Promise<{ devices: Device[]; truncated?: boolean }>,
  ) {
    setProgress(source);
    try {
      const result = await query();
      const devices = [
        ...new Map(result.devices.map((d) => [d.key, d])).values(),
      ];
      const missing = result.truncated
        ? []
        : (results[key]?.devices ?? [])
            .filter((old) => !devices.some((d) => d.key === old.key))
            .map((d) => d.name);
      const time = new Date().toLocaleTimeString();
      setResults((old) => ({
        ...old,
        [key]: { ...result, time, devices, missing },
      }));
    } catch (error) {
      const time = new Date().toLocaleTimeString();
      setResults((old) => ({
        ...old,
        [key]: {
          time,
          devices: [],
          missing: [],
          error:
            error instanceof RpcError ? error : new RpcError("rpc.internal"),
        },
      }));
    }
  }
  async function refresh() {
    setActive(undefined);
    for (const target of servers) {
      if (!live.current) break;
      await run(`saved/${target.id}`, target.name, async () => {
        const { entities, truncated } = await actions.client.call(
          "plugins.discover",
          { targetId: target.id, revision: config.revision },
        );
        return {
          devices: entities.map((entity) => entityDevice(target, entity)),
          truncated,
        };
      });
    }
    return undefined;
  }
  async function local() {
    setActive(undefined);
    const label = service === "hue" ? "Hue bridge" : pluginNames[service];
    await run(service, label, async () => {
      const { urls } = await actions.client.call(
        "discovery.scan",
        service === "home-assistant" ? {} : { service },
      );
      return {
        devices: urls.map(
          (url): Device => ({
            key: `${service}/${url}`,
            name: url,
            type: label,
            source: "Local search",
            availability: "Unverified",
            status: service === "hue" ? "Via Home Assistant" : "Unknown",
            effects: [],
          }),
        ),
      };
    });
    return undefined;
  }
  const current = devices.find((d) => d.key === active);
  return (
    <Panel title="Devices">
      <p>
        Saved connections are shown below. Search reads device lists from your
        enabled Home Assistant servers. No light commands are sent. Searches and
        ignored entries reset when you leave or save changes.
      </p>
      <div className="toolbar">
        <button
          type="button"
          className="primary"
          disabled={
            !servers.length || task.busy || !actions.can("plugins.discover")
          }
          onClick={() => void task.run(refresh)}
        >
          Search again
        </button>
        <button type="button" onClick={openTargets}>
          Manage targets
        </button>
      </div>
      <div className="toolbar">
        <Field label="Local service">
          <select
            value={service}
            onChange={(e) => {
              const s = e.target.value;
              if (s === "hue" || s === "home-assistant" || s === "wled")
                setService(s);
            }}
          >
            <option value="home-assistant">Home Assistant</option>
            <option value="wled">WLED</option>
            <option value="hue">Hue bridge</option>
          </select>
        </Field>
        <button
          type="button"
          disabled={task.busy || !actions.can("discovery.scan")}
          onClick={() => void task.run(local)}
        >
          Search local network
        </button>
      </div>
      <small>
        Allow ten seconds between local searches. Verify addresses before adding
        targets. A device can appear through more than one connection.
      </small>
      {task.busy && <p role="status">Searching {progress}…</p>}
      {Object.entries(results).map(([key, r]) => (
        <div key={key} role="status">
          {key.startsWith("saved/")
            ? servers.find((t) => `saved/${t.id}` === key)?.name
            : key}{" "}
          · {r.time} · {r.error ? "Search failed" : `${r.devices.length} found`}
          {r.truncated && " · Partial list"}
          <ErrorNotice error={r.error} />
          {r.missing.length > 0 && (
            <p className="notice warning">
              No longer listed by this source: {r.missing.join(", ")}. Check the
              address and pipeline bindings.
            </p>
          )}
        </div>
      ))}
      <div className="toolbar">
        <Field label="Find a device">
          <input
            type="search"
            value={search}
            onChange={(e) => setSearch(e.target.value)}
          />
        </Field>
        <Field label="Device type">
          <select value={kind} onChange={(e) => setKind(e.target.value)}>
            <option value="">All types</option>
            {[
              ...new Set(
                found
                  .map((d) => d.type)
                  .concat(kind)
                  .filter(Boolean),
              ),
            ].map((t) => (
              <option key={t}>{t}</option>
            ))}
          </select>
        </Field>
        <Field label="Support">
          <select value={status} onChange={(e) => setStatus(e.target.value)}>
            <option value="">All devices</option>
            {["Supported", "Via Home Assistant", "Unknown", "Unsupported"].map(
              (s) => (
                <option key={s}>{s}</option>
              ),
            )}
          </select>
        </Field>
        <label className="check">
          <input
            type="checkbox"
            checked={showIgnored}
            onChange={(e) => setShowIgnored(e.currentTarget.checked)}
          />
          Show ignored
        </label>
      </div>
      {!devices.length && (
        <p>No devices match. Check your targets or search again.</p>
      )}
      <ul className="device-list">
        {devices.map((d) => {
          const hidden = ignored.includes(d.key);
          const use = config.pipelines
            .filter((p) =>
              p.actions.some(
                (a) =>
                  a.target === d.target?.id &&
                  (!d.entity || a.params.entityId === d.entity.entityId),
              ),
            )
            .map((p) => p.name);
          return (
            <li key={d.key} aria-label={d.name}>
              <strong>{d.name}</strong> · {d.type} · {d.source}
              <p>
                {d.status} · {d.availability} {d.entity?.entityId}
              </p>
              {d.effects.length > 0 && <p>{d.effects.join(", ")}</p>}
              {use.length > 0 && <p>Used by {use.join(", ")}</p>}
              <div className="toolbar">
                {d.target &&
                  d.effects.length > 0 &&
                  (!d.entity ||
                    routes(d.entity).some(([id]) => id === "led_flash")) &&
                  !hidden && (
                    <button
                      type="button"
                      disabled={task.busy}
                      aria-expanded={active === d.key}
                      onClick={() =>
                        setActive(active === d.key ? undefined : d.key)
                      }
                    >
                      Test or create alert
                    </button>
                  )}
                <button
                  type="button"
                  onClick={() => {
                    setActive(undefined);
                    setIgnored(
                      hidden
                        ? ignored.filter((key) => key !== d.key)
                        : [...ignored, d.key],
                    );
                  }}
                >
                  {hidden ? "Undo ignore" : "Ignore"}
                </button>
              </div>
              {current === d && d.target && (
                <Alert
                  target={d.target}
                  entity={d.entity}
                  config={config}
                  view={view}
                  actions={actions}
                  close={() => setActive(undefined)}
                  open={openPipelines}
                />
              )}
            </li>
          );
        })}
      </ul>
    </Panel>
  );
}

function Alert({
  target,
  entity,
  actions,
  view,
  config,
  close,
  open,
}: {
  target: TargetConfig;
  entity?: DiscoveredEntity;
  config: ConfigDocument;
  view: AppView;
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
        mode={view.summary.mode}
        actions={actions}
        onApply={setChosen}
        onCancel={close}
      />
    );
  return (
    <fieldset>
      <legend>New disabled pipeline</legend>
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
      <ErrorNotice error={task.error} />
      <div className="toolbar">
        <button
          type="button"
          disabled={!name.trim() || !event || task.busy || !actions.enabled}
          onClick={() =>
            void task.run(async () => {
              const pipeline = {
                ...base,
                name: name.trim(),
                enabled: false,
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
          Create disabled pipeline
        </button>
        <button type="button" onClick={close}>
          Cancel
        </button>
      </div>
    </fieldset>
  );
}
