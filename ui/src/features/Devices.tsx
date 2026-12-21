import { useEffect, useRef, useState } from "react";
import { RpcError } from "../api/contracts";
import type {
  AppView,
  ConfigDocument,
  DiscoveredEntity,
  PluginManifest,
  TargetConfig,
  WledCapabilities,
} from "../generated/contracts";
import { useTranslate } from "../shared/language";
import { ErrorNotice, Field, Panel, pluginNames } from "../shared/ui";
import { useTask } from "../shared/useTask";
import type { ConfigActions } from "./configuration";
import { DeviceAlert } from "./DeviceAlert";
import { routes } from "./LightDiscovery";
import { effectPresets, effectSupport, isPreset } from "./light-effects";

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
  details?: string;
  scene?: string;
  wled?: WledCapabilities;
}
interface Result {
  devices: Device[];
  error?: RpcError;
  time: string;
  truncated?: boolean;
  registryUnavailable?: boolean;
  missing: string[];
  wled?: WledCapabilities;
}
interface Props {
  config: ConfigDocument;
  view: AppView;
  actions: ConfigActions;
  manifests: PluginManifest[];
  connect(id?: string): void;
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
  if (entity.kind === "script" && supported.length)
    effects.push("Start script");
  if (entity.kind === "automation" && supported.length)
    effects.push("Trigger automation");
  if (entity.kind === "input_boolean" && supported.length)
    effects.push("Turn on helper");
  return {
    target,
    entity,
    key: `${target.id}/${entity.entityId}`,
    name: entity.name,
    source: target.name,
    type: entity.kind,
    details: [entity.area, entity.deviceName, entity.manufacturer, entity.model]
      .filter(Boolean)
      .join(" · "),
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
  openTargets,
  connect,
  openPipelines,
}: Props) {
  const tr = useTranslate();

  const [results, setResults] = useState<Record<string, Result>>({});
  const [ignored, setIgnored] = useState<string[]>([]);
  const [showIgnored, setShowIgnored] = useState(false);
  const [search, setSearch] = useState("");
  const [kind, setKind] = useState("");
  const [status, setStatus] = useState("");
  const [active, setActive] = useState<string>();
  const [native, setNative] = useState(false);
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
    (t) =>
      t.enabled !== false &&
      ["home-assistant", "obs", "wled"].includes(t.plugin),
  );
  const saved = config.targets.map((target): Device => {
    const health = view.targets.find((v) => v.targetId === target.id)?.health
      .state;
    const enabled = target.enabled !== false;
    const direct = target.plugin === "wled" && enabled;
    const wled = direct ? results[`saved/${target.id}`]?.wled : undefined;
    const effects = wled?.restore
      ? Object.entries(effectPresets)
          .filter(([id]) => id !== "chase" || wled.chase)
          .map(([, effect]) => effect.name)
      : [];
    return {
      key: `target/${target.id}`,
      target,
      name: target.name,
      source: "Saved target",
      type: pluginNames[target.plugin],
      status: wled ? (wled.restore ? "Supported" : "Unsupported") : "Unknown",
      wled,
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
      [d.name, d.type, d.source, d.details, d.entity?.entityId]
        .join(" ")
        .toLowerCase()
        .includes(search.toLowerCase()),
  );
  async function run(
    key: string,
    source: string,
    query: () => Promise<{
      devices: Device[];
      truncated?: boolean;
      registryUnavailable?: boolean;
      wled?: WledCapabilities;
    }>,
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
        const { entities, truncated, registryUnavailable, obsScenes, wled } =
          await actions.client.call("plugins.discover", {
            targetId: target.id,
            revision: config.revision,
          });
        if (target.plugin === "wled") return { devices: [], wled };
        return {
          devices:
            target.plugin === "obs"
              ? (obsScenes ?? []).map(
                  (scene): Device => ({
                    key: JSON.stringify([target.id, scene.name]),
                    target,
                    source: target.name,
                    name: scene.name,
                    type: "OBS scene",
                    scene: scene.name,
                    status: "Supported",
                    availability: "Available",
                    effects: [
                      "Switch scene",
                      ...scene.sources.map((s) => `Source · ${s}`),
                    ],
                  }),
                )
              : entities.map((entity) => entityDevice(target, entity)),
          truncated,
          registryUnavailable,
        };
      });
    }
    return undefined;
  }
  const current = devices.find((d) => d.key === active);
  return (
    <Panel
      title={tr("Devices")}
      tools={
        <button type="button" className="primary" onClick={() => connect()}>
          {tr("Connect devices")}
        </button>
      }
    >
      <div className="event-controls">
        <p>
          {tr(
            "Saved connections are shown below. Search reads device lists from your enabled Home Assistant, OBS and WLED targets. No effects are sent. Searches and ignored entries reset when you leave or save changes.",
          )}
        </p>
        <div className="toolbar">
          <button
            type="button"
            disabled={
              !servers.length || task.busy || !actions.can("plugins.discover")
            }
            onClick={() => void task.run(refresh)}
          >
            {tr("Search again")}
          </button>
          <button type="button" onClick={openTargets}>
            {tr("Manage targets")}
          </button>
        </div>
        {task.busy && (
          <p role="status">
            {tr("Searching")} {progress}…
          </p>
        )}
        {Object.entries(results).map(([key, r]) => (
          <div key={key} role="status">
            {servers.find((t) => `saved/${t.id}` === key)?.name} · {r.time} ·{" "}
            {r.error
              ? tr("Search failed")
              : r.wled
                ? tr("Controller checked")
                : `${r.devices.length} found`}
            {r.truncated && tr(" · Partial list")}
            {r.registryUnavailable && (
              <p>
                {tr(
                  "Device details unavailable. Showing Home Assistant entities only.",
                )}
              </p>
            )}
            <ErrorNotice error={r.error} />
            {r.missing.length > 0 && (
              <p className="notice warning">
                {tr("No longer listed by this source:")} {r.missing.join(", ")}
                {tr(". Check the address and pipeline bindings.")}
              </p>
            )}
          </div>
        ))}
        <div className="toolbar">
          <Field label={tr("Find a device")}>
            <input
              type="search"
              value={search}
              onChange={(e) => setSearch(e.target.value)}
            />
          </Field>
          <Field label={tr("Device type")}>
            <select value={kind} onChange={(e) => setKind(e.target.value)}>
              <option value="">{tr("All types")}</option>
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
          <Field label={tr("Support")}>
            <select value={status} onChange={(e) => setStatus(e.target.value)}>
              <option value="">{tr("All devices")}</option>
              {[
                "Supported",
                "Via Home Assistant",
                "Unknown",
                "Unsupported",
              ].map((s) => (
                <option key={s}>{s}</option>
              ))}
            </select>
          </Field>
          <label className="check">
            <input
              type="checkbox"
              checked={showIgnored}
              onChange={(e) => setShowIgnored(e.currentTarget.checked)}
            />
            {tr("Show ignored")}
          </label>
        </div>
        {!devices.length && (
          <p>{tr("No devices match. Check your targets or search again.")}</p>
        )}
        <ul className="device-list">
          {devices.map((d) => {
            const hidden = ignored.includes(d.key);
            const use = config.pipelines
              .filter((p) =>
                p.actions.some(
                  (a) =>
                    a.target === d.target?.id &&
                    (!d.scene || a.params.scene === d.scene) &&
                    (!d.entity || a.params.entityId === d.entity.entityId),
                ),
              )
              .map((p) => p.name);
            return (
              <li key={d.key} aria-label={d.name}>
                <strong>{d.name}</strong> · {d.type} · {d.source}
                <p>
                  {tr(d.status)} · {tr(d.availability)} {d.entity?.entityId}
                </p>
                {d.details && <p>{d.details}</p>}
                {d.wled && (
                  <p>
                    {tr("Segments:")} {d.wled.segments} ·{" "}
                    {d.wled.restore
                      ? tr("Restore available")
                      : tr(
                          "Effects blocked. Use one active RGB segment with ID 0. Stop streaming, presets, playlists and nightlight, then search again.",
                        )}
                  </p>
                )}
                {d.effects.length > 0 && <p>{d.effects.map(tr).join(", ")}</p>}
                {use.length > 0 && (
                  <p>
                    {tr("Used by")} {use.join(", ")}
                  </p>
                )}
                <div className="toolbar">
                  {d.target?.plugin === "home-assistant" &&
                    !d.entity &&
                    !hidden &&
                    actions.can("ha.login") && (
                      <button
                        type="button"
                        disabled={task.busy}
                        onClick={() => connect(d.target?.id)}
                      >
                        {tr("Sign in with Home Assistant")}
                      </button>
                    )}
                  {d.target &&
                    d.effects.length > 0 &&
                    !d.scene &&
                    (!d.entity ||
                      routes(d.entity).some(
                        ([id]) => id !== "miboxer_flash",
                      )) &&
                    !hidden && (
                      <button
                        type="button"
                        disabled={task.busy}
                        aria-expanded={active === d.key && !native}
                        onClick={() => {
                          setNative(false);
                          setActive(
                            active === d.key && !native ? undefined : d.key,
                          );
                        }}
                      >
                        {d.entity &&
                        routes(d.entity).some(
                          ([id]) =>
                            id === "call_service" || id === "miboxer_scene",
                        )
                          ? tr("Create alert")
                          : tr("Test or create alert")}
                      </button>
                    )}
                  {d.entity &&
                    !hidden &&
                    routes(d.entity).some(([id]) => id === "miboxer_flash") && (
                      <button
                        type="button"
                        disabled={task.busy}
                        aria-expanded={active === d.key && native}
                        onClick={() => {
                          setNative(true);
                          setActive(
                            active === d.key && native ? undefined : d.key,
                          );
                        }}
                      >
                        {tr("Create native flash alert")}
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
                    {hidden ? tr("Undo ignore") : tr("Ignore")}
                  </button>
                </div>
                {current === d && d.target && (
                  <DeviceAlert
                    key={native ? "native" : "editor"}
                    native={native}
                    target={d.target}
                    entity={d.entity}
                    chaseAvailable={d.wled?.chase}
                    config={config}
                    mode={view.summary.mode}
                    actions={actions}
                    close={() => setActive(undefined)}
                    open={openPipelines}
                  />
                )}
              </li>
            );
          })}
        </ul>
      </div>
    </Panel>
  );
}
