import { useEffect, useRef, useState } from "react";
import { RpcError } from "../api/contracts";
import type {
  AppView,
  ConfigDocument,
  DiscoveredEntity,
  TargetConfig,
  WledCapabilities,
} from "../generated/contracts";
import { useTranslate } from "../shared/language";
import { ErrorNotice, Field, Panel, pluginNames } from "../shared/ui";
import { useTask } from "../shared/useTask";
import type { ConfigActions } from "./configuration";
import {
  CheckTime,
  type Device,
  deviceHealth,
  HealthSignal,
  type Support,
} from "./DevicesHealth";
import { DevicesInspector } from "./DevicesInspector";
import { routes } from "./LightDiscovery";
import { effectPresets, effectSupport, isPreset } from "./light-effects";

interface Found {
  devices: Device[];
  truncated?: boolean;
  registryUnavailable?: boolean;
  wled?: WledCapabilities;
}
interface Result extends Found {
  checkedAt: string;
  missing: string[];
  error?: RpcError;
}

const supportOptions: Support[] = [
  "Supported",
  "Via Home Assistant",
  "Unknown",
  "Unsupported",
];

function entityDevice(
  target: TargetConfig,
  entity: DiscoveredEntity,
  checkedAt: string,
): Device {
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
    listed: { available: entity.available, checkedAt },
    effects,
  };
}

function savedDevice(target: TargetConfig, wled?: WledCapabilities): Device {
  return {
    key: `target/${target.id}`,
    target,
    name: target.name,
    source: "Saved target",
    type: pluginNames[target.plugin],
    status: wled ? (wled.restore ? "Supported" : "Unsupported") : "Unknown",
    wled,
    effects: wled?.restore
      ? Object.entries(effectPresets)
          .filter(([id]) => id !== "chase" || wled.chase)
          .map(([, effect]) => effect.name)
      : [],
  };
}

function DeviceIcon({ device }: { device: Device }) {
  const light =
    device.target.plugin === "wled" || device.entity?.kind === "light";
  return (
    <span className="device-icon" aria-hidden="true">
      <svg
        aria-hidden="true"
        focusable="false"
        width="18"
        height="18"
        viewBox="0 0 24 24"
        fill="none"
        stroke="currentColor"
        strokeWidth="1.7"
        strokeLinecap="round"
        strokeLinejoin="round"
      >
        <path
          d={
            light
              ? "M9 18h6m-5 3h4M8 14a6 6 0 1 1 8 0l-1 2H9z"
              : device.listed
                ? "M4 7h16M4 12h10M4 17h6"
                : "M3 12h4l3-8 4 16 3-8h4"
          }
        />
      </svg>
    </span>
  );
}

export function DevicesInventory({
  config,
  view,
  actions,
  connect,
  manage,
  openPipelines,
}: {
  config: ConfigDocument;
  view: AppView;
  actions: ConfigActions;
  connect(id?: string): void;
  manage(): void;
  openPipelines(id?: string): void;
}) {
  const tr = useTranslate();
  const [results, setResults] = useState<Record<string, Result>>({});
  const [ignored, setIgnored] = useState<string[]>([]);
  const [showIgnored, setShowIgnored] = useState(false);
  const [search, setSearch] = useState("");
  const [kind, setKind] = useState("");
  const [status, setStatus] = useState("");
  const [active, setActive] = useState<string>();
  const [searches, setSearches] = useState(0);
  const [progress, setProgress] = useState("");
  const task = useTask();
  const check = useTask();
  const inspector = useRef<HTMLElement>(null);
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
  const found = [
    ...config.targets.map((target) =>
      savedDevice(target, results[target.id]?.wled),
    ),
    ...Object.values(results).flatMap((r) => r.devices),
  ];
  const visible = found.filter((d) => showIgnored || !ignored.includes(d.key));
  const devices = visible.filter(
    (d) =>
      (!kind || d.type === kind) &&
      (!status || d.status === status) &&
      [d.name, d.type, d.source, d.details, d.entity?.entityId]
        .join(" ")
        .toLowerCase()
        .includes(search.toLowerCase()),
  );
  // Filtering the list must not close an editor opened for the chosen device.
  const current = visible.find((d) => d.key === active) ?? devices[0];

  async function discover(target: TargetConfig): Promise<Found> {
    const { entities, truncated, registryUnavailable, obsScenes, wled } =
      await actions.client.call("plugins.discover", {
        targetId: target.id,
        revision: config.revision,
      });
    if (target.plugin === "wled") return { devices: [], wled };
    const checkedAt = new Date().toISOString();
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
                listed: { available: true, checkedAt },
                effects: [
                  "Switch scene",
                  ...scene.sources.map((s) => `Source · ${s}`),
                ],
              }),
            )
          : entities.map((entity) => entityDevice(target, entity, checkedAt)),
      truncated,
      registryUnavailable,
    };
  }
  async function searchTarget(target: TargetConfig) {
    setProgress(target.name);
    let next: Found = { devices: [] };
    let error: RpcError | undefined;
    try {
      next = await discover(target);
    } catch (reason) {
      error =
        reason instanceof RpcError ? reason : new RpcError("rpc.internal");
    }
    const unique = [...new Map(next.devices.map((d) => [d.key, d])).values()];
    const missing =
      error || next.truncated
        ? []
        : (results[target.id]?.devices ?? [])
            .filter((old) => !unique.some((d) => d.key === old.key))
            .map((d) => d.name);
    const checkedAt = new Date().toISOString();
    setResults((old) => ({
      ...old,
      [target.id]: { ...next, devices: unique, missing, error, checkedAt },
    }));
  }
  async function refresh() {
    setSearches((count) => count + 1);
    for (const target of servers) {
      if (!live.current) break;
      await searchTarget(target);
    }
    return undefined;
  }
  function toggleIgnored(key: string) {
    setIgnored(
      ignored.includes(key)
        ? ignored.filter((item) => item !== key)
        : [...ignored, key],
    );
    // The pressed button can leave with its device, so keep keyboard focus here.
    inspector.current?.focus();
  }

  return (
    <div className="devices-layout">
      <Panel
        title={tr("Connected devices")}
        tools={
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
            <button
              type="button"
              disabled={
                !config.targets.length ||
                check.busy ||
                !actions.can("health.checkAll")
              }
              onClick={() =>
                void check.run(async () => {
                  await actions.client.call("health.checkAll", {});
                  return "Health check requested.";
                })
              }
            >
              {tr("Check health")}
            </button>
          </div>
        }
      >
        <div className="event-controls">
          <small>
            {tr(
              "Saved connections are shown below. Search reads device lists from your enabled Home Assistant, OBS and WLED targets. No effects are sent. Searches and ignored entries reset when you leave or save changes.",
            )}
          </small>
          {check.message && <p role="status">{tr(check.message)}</p>}
          <ErrorNotice error={check.error} />
          {task.busy && (
            <p role="status">
              {tr("Searching {name}…").replace("{name}", () => progress)}
            </p>
          )}
          {Object.entries(results).map(([id, r]) => (
            <div key={id} role="status" className="device-result">
              {servers.find((t) => t.id === id)?.name} ·{" "}
              <CheckTime iso={r.checkedAt} /> ·{" "}
              {r.error
                ? tr("Search failed")
                : r.wled
                  ? tr("Controller checked")
                  : tr("Found: {count}").replace(
                      "{count}",
                      String(r.devices.length),
                    )}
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
                  {tr(
                    "No longer listed by this source: {names}. Check the address and pipeline bindings.",
                  ).replace("{names}", () => r.missing.join(", "))}
                </p>
              )}
            </div>
          ))}
          <div className="device-filters">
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
                  <option key={t} value={t}>
                    {tr(t)}
                  </option>
                ))}
              </select>
            </Field>
            <Field label={tr("Support")}>
              <select
                value={status}
                onChange={(e) => setStatus(e.target.value)}
              >
                <option value="">{tr("All devices")}</option>
                {supportOptions.map((s) => (
                  <option key={s} value={s}>
                    {tr(s)}
                  </option>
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
        </div>
        <ul className="device-rows">
          {devices.map((d) => {
            const health = deviceHealth(d, view.targets);
            return (
              <li key={d.key} aria-label={d.name}>
                <button
                  type="button"
                  aria-pressed={d.key === current?.key}
                  onClick={() => setActive(d.key)}
                >
                  <DeviceIcon device={d} />
                  <span className="device-name">
                    <strong>{d.name}</strong>
                    <small>
                      {tr(d.source)} · {tr(d.type)}
                    </small>
                  </span>
                  <span className="device-state">
                    <HealthSignal state={health.state} />
                    {health.checkedAt && <CheckTime iso={health.checkedAt} />}
                  </span>
                </button>
              </li>
            );
          })}
        </ul>
      </Panel>
      <section
        ref={inspector}
        className="panel device-inspector"
        aria-label={tr("Selected device")}
        tabIndex={-1}
      >
        {current ? (
          <DevicesInspector
            // A new search closes the editor because capabilities can change.
            key={`${searches}/${current.key}`}
            device={current}
            hidden={ignored.includes(current.key)}
            busy={task.busy}
            config={config}
            view={view}
            actions={actions}
            toggleIgnored={() => toggleIgnored(current.key)}
            connect={connect}
            manage={manage}
            openPipelines={openPipelines}
          />
        ) : (
          <p className="muted">{tr("Choose a device")}</p>
        )}
      </section>
    </div>
  );
}
