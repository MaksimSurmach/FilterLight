import {
  type KeyboardEvent,
  type ReactNode,
  useId,
  useRef,
  useState,
} from "react";
import type {
  AppView,
  ConfigDocument,
  PluginManifest,
} from "../generated/contracts";
import { useTranslate } from "../shared/language";
import type { ConfigActions } from "./configuration";
import { DevicesInventory } from "./DevicesInventory";
import { DevicesPlugins } from "./DevicesPlugins";
import "./Devices.css";

type Tab = "Connected" | "Plugins" | "Presets";

interface Props {
  config: ConfigDocument;
  view: AppView;
  actions: ConfigActions;
  manifests: PluginManifest[];
  connect(id?: string): void;
  openTargets(): void;
  openPipelines(id?: string): void;
  /** Connection editor shown below the plugin guidance. */
  plugins?: ReactNode;
  /** Effect and color library. The tab is hidden without it. */
  presets?: ReactNode;
}

export function Devices({
  config,
  view,
  actions,
  manifests,
  connect,
  openTargets,
  openPipelines,
  plugins,
  presets,
}: Props) {
  const tr = useTranslate();
  const id = useId();
  const [tab, setTab] = useState<Tab>("Connected");
  const [visited, setVisited] = useState<Tab[]>(["Connected"]);
  const buttons = useRef(new Map<Tab, HTMLButtonElement>());

  const panels: { tab: Tab; content: ReactNode }[] = [
    {
      tab: "Connected",
      content: (
        <DevicesInventory
          key={config.revision}
          config={config}
          view={view}
          actions={actions}
          connect={connect}
          manage={plugins ? () => open("Plugins") : openTargets}
          openPipelines={openPipelines}
        />
      ),
    },
    {
      tab: "Plugins",
      content: (
        <DevicesPlugins
          manifests={manifests}
          targets={config.targets}
          openTargets={openTargets}
        >
          {plugins}
        </DevicesPlugins>
      ),
    },
  ];
  if (presets) panels.push({ tab: "Presets", content: presets });
  const selected = panels.some((panel) => panel.tab === tab)
    ? tab
    : "Connected";

  function open(next: Tab) {
    setTab(next);
    setVisited((old) => (old.includes(next) ? old : [...old, next]));
    buttons.current.get(next)?.focus();
  }
  function move(event: KeyboardEvent) {
    const index = panels.findIndex((panel) => panel.tab === selected);
    const last = panels.length - 1;
    let next: number;
    switch (event.key) {
      case "ArrowRight":
        next = index === last ? 0 : index + 1;
        break;
      case "ArrowLeft":
        next = index === 0 ? last : index - 1;
        break;
      case "Home":
        next = 0;
        break;
      case "End":
        next = last;
        break;
      default:
        return;
    }
    event.preventDefault();
    open(panels[next].tab);
  }

  return (
    <div className="devices">
      <div className="devices-head">
        <div role="tablist" aria-label={tr("Devices")}>
          {panels.map((panel) => (
            <button
              type="button"
              role="tab"
              key={panel.tab}
              id={`${id}-${panel.tab}`}
              ref={(element) => {
                if (element) buttons.current.set(panel.tab, element);
                else buttons.current.delete(panel.tab);
              }}
              aria-selected={panel.tab === selected}
              aria-controls={`${id}-${panel.tab}-panel`}
              tabIndex={panel.tab === selected ? 0 : -1}
              onKeyDown={move}
              onClick={() => open(panel.tab)}
            >
              {tr(panel.tab)}
            </button>
          ))}
        </div>
        <button type="button" className="primary" onClick={() => connect()}>
          {tr("Connect devices")}
        </button>
      </div>
      {panels.map((panel) => (
        // Visited panels stay mounted so switching tabs keeps drafts and searches.
        <div
          role="tabpanel"
          key={panel.tab}
          id={`${id}-${panel.tab}-panel`}
          aria-labelledby={`${id}-${panel.tab}`}
          className="devices-panel"
          hidden={panel.tab !== selected}
        >
          {visited.includes(panel.tab) && panel.content}
        </div>
      ))}
    </div>
  );
}
