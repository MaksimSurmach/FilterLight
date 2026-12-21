import { useEffect, useState } from "react";
import type { DiscoveredEntity, LightInventory } from "../generated/contracts";
import { ErrorNotice, Field } from "../shared/ui";
import { useTask } from "../shared/useTask";
import type { ConfigActions } from "./configuration";

export function ServerSearch({
  actions,
  choose,
}: {
  actions: ConfigActions;
  choose(url: string): void;
}) {
  const [results, setResults] = useState<string[]>();
  const [cooling, setCooling] = useState(false);
  useEffect(() => {
    if (!cooling) return;
    const timer = window.setTimeout(() => setCooling(false), 10000);
    return () => window.clearTimeout(timer);
  }, [cooling]);
  const task = useTask();
  if (!actions.can("discovery.scan")) return null;
  return (
    <section className="discovery" aria-label="Home Assistant discovery">
      <div className="discovery-head">
        <strong>Find Home Assistant</strong>
        <button
          type="button"
          className="outline"
          disabled={task.busy || cooling}
          onClick={() =>
            void task.run(async () => {
              setCooling(true);
              const { urls } = await actions.client.call("discovery.scan", {});
              setResults(urls);
              return undefined;
            })
          }
        >
          {task.busy ? "Searching…" : results ? "Scan again" : "Scan network"}
        </button>
      </div>
      <p className="muted">
        Search private Wi-Fi and Ethernet for local announcements. Windows may
        ask for firewall access. Allow ten seconds between scans or enter an
        endpoint below.
      </p>
      <ErrorNotice error={task.error} />
      {results &&
        (results.length ? (
          <>
            <p className="trust-note">
              Unverified addresses. Check the address against your server before
              entering a token. HTTP is unencrypted. Enter your trusted HTTPS
              address manually if available.
            </p>
            {results.map((url) => (
              <div key={url} className="discovery-head">
                <code>{url}</code>
                <button
                  type="button"
                  disabled={task.busy}
                  onClick={() => {
                    choose(url);
                    setResults(undefined);
                  }}
                >
                  Use address
                </button>
              </div>
            ))}
          </>
        ) : (
          <p role="status">
            No servers found. Enter your Home Assistant address manually or try
            again on its private network.
          </p>
        ))}
    </section>
  );
}

const notes = new Map([
  ["unavailable", "Unavailable in Home Assistant"],
  ["group", "Group · select one light instead"],
  ["effect", "Active effect · stop it before using the LED editor"],
  ["color", "Color control unavailable"],
  ["restore", "Previous state cannot be restored · ends off"],
  ["services", "Required Home Assistant services unavailable"],
  ["scene", "Runs the entire scene and may use the cloud"],
  ["ready", ""],
]);

export type LightRoute = "led_flash" | "miboxer_flash" | "miboxer_scene";

function routes(item: DiscoveredEntity): [LightRoute, string][] {
  if (
    !item.available ||
    !notes.has(item.reason) ||
    item.reason === "group" ||
    item.reason === "unavailable"
  )
    return [];
  if (item.kind === "scene")
    return item.reason === "scene" ? [["miboxer_scene", "Use scene"]] : [];
  const options: [LightRoute, string][] = [];
  if (item.color) options.push(["led_flash", "Edit LED"]);
  if (item.flash) options.push(["miboxer_flash", "Short flash"]);
  return options;
}

export function LightDiscovery({
  targetId,
  revision,
  actions,
  choose,
  ledOnly = false,
  disabled = false,
}: {
  targetId: string;
  revision: number;
  actions: ConfigActions;
  choose(item: DiscoveredEntity, route: LightRoute): void;
  ledOnly?: boolean;
  disabled?: boolean;
}) {
  const [inventory, setInventory] = useState<LightInventory>();
  const [filter, setFilter] = useState("");
  const task = useTask();
  if (!actions.can("plugins.discover")) return null;
  const items = inventory?.entities.filter(
    (item) =>
      (!ledOnly || item.kind === "light") &&
      `${item.name} ${item.entityId}`
        .toLowerCase()
        .includes(filter.trim().toLowerCase()),
  );
  return (
    <section className="discovery" aria-label="Light compatibility">
      <div className="discovery-head">
        <strong>{ledOnly ? "Choose a color light" : "Lights & scenes"}</strong>
        <button
          type="button"
          className="outline"
          disabled={disabled || task.busy}
          onClick={() =>
            void task.run(async () => {
              setInventory(undefined);
              setFilter("");
              setInventory(
                await actions.client.call("plugins.discover", {
                  targetId,
                  revision,
                }),
              );
              return undefined;
            })
          }
        >
          {task.busy
            ? "Checking…"
            : inventory
              ? "Refresh lights"
              : "Find lights"}
        </button>
      </div>
      <p className="muted">
        Read-only check through the saved Home Assistant connection. MiBoxer
        names are hints. Verify that only your strip responds.
      </p>
      <ErrorNotice error={task.error} />
      {inventory && items && (
        <>
          {inventory.entities.length > 0 && (
            <Field label="Search by name or entity ID">
              <input
                type="search"
                value={filter}
                placeholder="MiBoxer or light.desk_strip"
                onChange={(event) => setFilter(event.currentTarget.value)}
              />
            </Field>
          )}
          {inventory.truncated && (
            <p className="trust-note">
              Showing a limited list. You can still enter an entity ID manually.
            </p>
          )}
          <small role="status">
            {items.length
              ? `${items.length} ${items.length === 1 ? "result" : "results"} · No commands sent`
              : filter
                ? "No matches. Try another name."
                : "No matching entities. Check the integration and account access."}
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
                        {item.color && <span>Color & brightness</span>}
                        {item.restore && <span>Restore</span>}
                        {item.flash && <span>Native flash</span>}
                        {note && <small>{note}</small>}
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
                          {label}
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
