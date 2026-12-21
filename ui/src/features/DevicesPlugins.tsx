import type { ReactNode } from "react";
import type {
  Plugin,
  PluginManifest,
  TargetConfig,
} from "../generated/contracts";
import { useTranslate } from "../shared/language";
import { Panel } from "../shared/ui";

const guidance: Record<Plugin, string> = {
  "home-assistant":
    "Sign in through your browser, then return to FilterLight. Your password stays with Home Assistant. FilterLight will save the connection and check available devices.",
  wled: "Use your controller’s private IPv4 address.",
  obs: "Enable the OBS WebSocket server with authentication on this PC. Only loopback connections are supported. FilterLight sends commands and reads scene names, never video.",
  mqtt: "Add a target with your broker host and sign-in details. FilterLight stores the password as a secret.",
  webhook:
    "Add a target with your webhook endpoint. Set a health endpoint to include it in periodic checks.",
};

function isGuided(id: string): id is Plugin {
  return Object.hasOwn(guidance, id);
}

export function DevicesPlugins({
  manifests,
  targets,
  openTargets,
  children,
}: {
  manifests: PluginManifest[];
  targets: TargetConfig[];
  openTargets(): void;
  children?: ReactNode;
}) {
  const tr = useTranslate();
  const plugins = manifests.filter(({ kind }) => kind === "action");
  return (
    <>
      <Panel
        title={tr("Available plugins")}
        tools={
          !children && (
            <button type="button" onClick={openTargets}>
              {tr("Manage targets")}
            </button>
          )
        }
      >
        {plugins.length > 0 ? (
          <ul className="device-plugins">
            {plugins.map(({ id, name }) => (
              <li key={id} aria-label={name}>
                <div className="device-title">
                  <h3>{name}</h3>
                  <span className="muted">
                    {tr("Saved connections: {count}").replace(
                      "{count}",
                      String(targets.filter((t) => t.plugin === id).length),
                    )}
                  </span>
                </div>
                {isGuided(id) && <p className="muted">{tr(guidance[id])}</p>}
              </li>
            ))}
          </ul>
        ) : (
          <p className="empty">{tr("The plugin list is not available.")}</p>
        )}
      </Panel>
      {children}
    </>
  );
}
