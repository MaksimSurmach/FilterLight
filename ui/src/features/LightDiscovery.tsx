import { useEffect, useState, useRef } from "react";
import type { DiscoveredEntity, LightInventory } from "../generated/contracts";
import { useTranslate } from "../shared/language";
import { ErrorNotice, Field } from "../shared/ui";
import { useTask } from "../shared/useTask";
import type { ConfigActions } from "./configuration";
import { effectSupport } from "./light-effects";

export function ServerSearch({
  actions,
  service = "home-assistant",
  choose,
}: {
  actions: ConfigActions;
  service?: "home-assistant" | "wled" | "hue";
  choose?(url: string): void;
}) {
  const tr = useTranslate();

  const [results, setResults] = useState<string[]>();
  const [cooling, setCooling] = useState(false);
  useEffect(() => {
    if (!cooling) return;
    const timer = window.setTimeout(() => setCooling(false), 10000);
    return () => window.clearTimeout(timer);
  }, [cooling]);
  const task = useTask();
  if (!actions.can("discovery.scan")) return null;
  const homeAssistant = service === "home-assistant";
  const wled = service === "wled";
  const label = homeAssistant
    ? "Home Assistant"
    : wled
      ? "WLED"
      : "Hue bridges";
  return (
    <section className="discovery" aria-label={`${label} discovery`}>
      <div className="discovery-head">
        <strong>
          {homeAssistant
            ? tr("Find Home Assistant")
            : `${label} on this network`}
        </strong>
        <button
          type="button"
          className="outline"
          disabled={task.busy || cooling}
          onClick={() =>
            void task.run(async () => {
              setCooling(true);
              setResults(undefined);
              const { urls } = await actions.client.call(
                "discovery.scan",
                homeAssistant ? {} : { service },
              );
              setResults(urls);
              return undefined;
            })
          }
        >
          {task.busy
            ? tr("Searching…")
            : results
              ? tr("Scan again")
              : homeAssistant
                ? tr("Scan network")
                : wled
                  ? tr("Find WLED")
                  : tr("Find Hue bridges")}
        </button>
      </div>
      <p className="muted">
        {tr(
          "Search private Wi-Fi and Ethernet for local announcements. Windows may ask for firewall access. Allow ten seconds between scans.",
        )}
      </p>
      <ErrorNotice error={task.error} />
      {results &&
        (results.length ? (
          <>
            <p className="trust-note">
              {homeAssistant
                ? tr(
                    "Unverified addresses. Check the address against your server before entering a token. HTTP is unencrypted. Enter your trusted HTTPS address manually if available.",
                  )
                : wled
                  ? tr(
                      "Check the address against your WLED controller before selecting it.",
                    )
                  : tr(
                      "Check the address against your Hue bridge. Add the bridge in Home Assistant and look for the exposed light under Find lights.",
                    )}
            </p>
            {results.map((url) => (
              <div key={url} className="discovery-head">
                <code>{url}</code>
                {choose && (
                  <button
                    type="button"
                    disabled={task.busy}
                    onClick={() => {
                      choose(url);
                      setResults(undefined);
                    }}
                  >
                    {tr("Use address")}
                  </button>
                )}
              </div>
            ))}
          </>
        ) : (
          <p role="status">
            {homeAssistant
              ? tr(
                  "No servers found. Enter your Home Assistant address manually or try again on its private network.",
                )
              : wled
                ? tr(
                    "No WLED controllers found. Enter the controller’s IPv4 address manually.",
                  )
                : tr(
                    "No Hue bridges found. Check discovery in Home Assistant for options to add your bridge.",
                  )}
          </p>
        ))}
    </section>
  );
}

const notes = new Map([
  ["unavailable", "Unavailable in Home Assistant"],
  ["group", "Group · select one light instead"],
  ["effect", "Active effect · stop it before using light effects"],
  ["color", ""],
  ["restore", "Previous state cannot be restored"],
  ["services", "Required Home Assistant services unavailable"],
  ["scene", "Runs the entire scene and may use the cloud"],
  [
    "script",
    "Starts the entire script without inputs. Check its actions in Home Assistant.",
  ],
  ["disabled", "Disabled in Home Assistant"],
  ["automation", "Runs the automation after checking its conditions."],
  ["input_boolean", "Turns on a helper. Check linked automations first."],
  ["ready", ""],
]);

export type LightRoute =
  "led_flash" | "miboxer_flash" | "miboxer_scene" | "call_service";

export function routes(item: DiscoveredEntity): [LightRoute, string][] {
  if (
    !item.available ||
    !notes.has(item.reason) ||
    item.reason === "group" ||
    item.reason === "unavailable"
  )
    return [];
  if (item.kind === "automation")
    return item.reason === "automation"
      ? [["call_service", "Trigger automation"]]
      : [];
  if (item.kind === "input_boolean")
    return item.reason === "input_boolean"
      ? [["call_service", "Turn on helper"]]
      : [];
  if (item.kind === "scene")
    return item.reason === "scene" ? [["miboxer_scene", "Use scene"]] : [];
  if (item.kind === "script")
    return item.reason === "script" ? [["call_service", "Use script"]] : [];
  const options: [LightRoute, string][] = [];
  if (effectSupport(item, "flash") || effectSupport(item, "pulse"))
    options.push(["led_flash", "Edit LED"]);
  if (item.flash) options.push(["miboxer_flash", "Short flash"]);
  return options;
}

export { serviceParams } from "./ha-actions";

export function LightDiscovery({
  targetId,
  revision,
  actions,
  choose,
  autoDiscover = false,
  ledOnly = false,
  disabled = false,
}: {
  targetId: string;
  revision: number;
  actions: ConfigActions;
  choose(item: DiscoveredEntity, route: LightRoute): void;
  autoDiscover?: boolean;
  ledOnly?: boolean;
  disabled?: boolean;
}) {
  const tr = useTranslate();

  const [inventory, setInventory] = useState<LightInventory>();
  const [filter, setFilter] = useState("");
  const task = useTask();
  function refresh() {
    void task.run(async () => {
      setInventory(undefined);
      setFilter("");
      setInventory(
        await actions.client.call("plugins.discover", { targetId, revision }),
      );
      return undefined;
    });
  }
  const started = useRef(false);
  useEffect(() => {
    if (
      autoDiscover &&
      !started.current &&
      !disabled &&
      actions.can("plugins.discover")
    ) {
      started.current = true;
      refresh();
    }
  });
  if (!actions.can("plugins.discover")) return null;
  const items = inventory?.entities.filter(
    (item) =>
      (!ledOnly || item.kind === "light" || item.kind === "switch") &&
      `${item.name} ${item.entityId}`
        .toLowerCase()
        .includes(filter.trim().toLowerCase()),
  );
  return (
    <section className="discovery" aria-label={tr("Light compatibility")}>
      <div className="discovery-head">
        <strong>
          {ledOnly ? tr("Choose a light or switch") : tr("Devices and actions")}
        </strong>
        <button
          type="button"
          className="outline"
          disabled={disabled || task.busy}
          onClick={refresh}
        >
          {task.busy
            ? tr("Checking…")
            : inventory
              ? tr("Refresh lights")
              : tr("Find lights")}
        </button>
      </div>
      <p className="muted">
        {tr("Read-only check through the saved Home Assistant connection.")}
      </p>
      {!ledOnly && (
        <details className="light-setup">
          <summary>{tr("Find a missing device")}</summary>
          <ul>
            <li>
              {tr(
                "For MiBoxer paired with Smart Life, set up Tuya in Home Assistant. Look for an individual light or a Smart Life Tap-to-Run scene.",
              )}
            </li>
            <li>
              {tr(
                "For WLED or Philips Hue, add the controller or bridge in Home Assistant to use its exposed lights here.",
              )}
            </li>
            <li>
              {tr(
                "For OpenRGB, use a bridge that exposes an individual light in Home Assistant.",
              )}
            </li>
          </ul>
          <ServerSearch actions={actions} service="hue" />
        </details>
      )}
      <ErrorNotice error={task.error} />
      {inventory && items && (
        <>
          {inventory.entities.length > 0 && (
            <Field label={tr("Search by name or entity ID")}>
              <input
                type="search"
                value={filter}
                placeholder={tr("MiBoxer or light.desk_strip")}
                onChange={(event) => setFilter(event.currentTarget.value)}
              />
            </Field>
          )}
          {inventory.truncated && (
            <p className="trust-note">
              {tr(
                "Showing a limited list. You can still enter an entity ID manually.",
              )}
            </p>
          )}
          <small role="status">
            {items.length
              ? `${items.length} ${items.length === 1 ? "result" : "results"} · No commands sent`
              : filter
                ? tr("No matches. Try another name.")
                : tr(
                    "No matching entities. Check the integration and account access.",
                  )}
          </small>
          {items.length > 0 && (
            <ul className="light-list">
              {items.map((item) => {
                const options = routes(item).filter(
                  ([id]) => !ledOnly || id === "led_flash",
                );
                const note = notes.get(item.reason) ?? "Compatibility unknown";
                return (
                  <li key={item.entityId}>
                    <div className="light-detail">
                      <strong dir="auto">{item.name || item.entityId}</strong>
                      <code>{item.entityId}</code>
                      <div className="light-tags">
                        {item.color ? (
                          <span>{tr("Color & brightness")}</span>
                        ) : item.brightness ? (
                          <span>{tr("Dimmable")}</span>
                        ) : item.power ? (
                          <span>
                            {item.kind === "switch"
                              ? tr("Switch")
                              : tr("On / off")}
                          </span>
                        ) : null}
                        {item.transition && <span>{tr("Fade")}</span>}
                        {item.restore && <span>{tr("Restore")}</span>}
                        {item.flash && <span>{tr("Native flash")}</span>}
                        {note && <small>{tr(note)}</small>}
                      </div>
                    </div>
                    <div className="toolbar">
                      {options.map(([id, label]) => (
                        <button
                          type="button"
                          key={id}
                          disabled={disabled}
                          aria-label={`${label} · ${item.name || item.entityId}`}
                          onClick={() => {
                            choose(item, id);
                            setInventory(undefined);
                          }}
                        >
                          {tr(label)}
                        </button>
                      ))}
                    </div>
                  </li>
                );
              })}
            </ul>
          )}
        </>
      )}
    </section>
  );
}
