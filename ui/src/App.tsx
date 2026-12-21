import {
  useCallback,
  useEffect,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";
import type { CoreClient } from "./api/client";
import { RpcError, type RpcMethod } from "./api/contracts";
import { type ConfigActions, patchConfig } from "./features/configuration";
import { Devices } from "./features/Devices";
import { Pipelines } from "./features/Pipelines";
import { Preferences } from "./features/Preferences";
import { Runs } from "./features/Runs";
import { Setup } from "./features/Setup";
import { Status } from "./features/Status";
import { Targets } from "./features/Targets";
import type {
  ConfigDocument,
  Game,
  PluginManifest,
} from "./generated/contracts";
import {
  choices,
  isLanguage,
  LanguageContext,
  names,
  useLanguage,
} from "./shared/language";
import { ErrorNotice, Notice, Signal } from "./shared/ui";
import { useTask } from "./shared/useTask";

const pages = ["Targets", "Preferences", "Activity", "Updates"] as const;
const sections = [
  "Status",
  "Filters",
  "Pipelines",
  "Devices",
  "Settings",
] as const;
type Section = (typeof sections)[number];

const icons: Record<Section, string> = {
  Filters: "M3 5h18l-7 8v6l-4 2v-8z",
  Devices: "M8 16h8m-7 4h6M8 13a6 6 0 1 1 8 0l-1 3H9z",
  Status: "M3 11l9-8 9 8M6 9v12h4v-6h4v6h4V9",
  Pipelines: "M3 8l9-5 9 5-9 5-9-5zm0 4 9 5 9-5M3 16l9 5 9-5",
  Settings: "M3 6h4m4 0h10M3 18h10m4 0h4M7 4h4v4H7zM13 16h4v4h-4z",
};

const descriptions: Record<Section, string> = {
  Filters: "Review filter rules and generate a separate copy for each game.",
  Devices: "Find devices and check which effects they support.",
  Status: "Game sessions, detector readiness, and integration health.",
  Pipelines: "Edit the rules that connect game events to target actions.",
  Settings:
    "Manage connections, review activity and check for software updates.",
};

function NavigationIcon({ section }: { section: Section }) {
  return (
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
      <path d={icons[section]} />
    </svg>
  );
}

export function App({ client }: { client: CoreClient }) {
  const languageTask = useTask();

  const connection = useSyncExternalStore(
    client.listen,
    client.getConnection,
    client.getConnection,
  );
  const { status, view } = connection;
  const [section, setSection] = useState<Section>("Status");
  const [settings, setSettings] = useState<(typeof pages)[number]>("Targets");

  const [reconnectId, setReconnectId] = useState<string>();
  const [lighting, setLighting] = useState(false);
  const [generatedCopies, setGeneratedCopies] = useState<
    Partial<Record<Game, string>>
  >({});
  const [config, setConfig] = useState<ConfigDocument>();
  const choice = config?.app?.language ?? "auto";
  const locale = useLanguage(choice);
  const { tr } = locale;
  const [configError, setConfigError] = useState<RpcError>();
  const [manifests, setManifests] = useState<PluginManifest[]>([]);
  const [manifestError, setManifestError] = useState<RpcError>();
  const refreshId = useRef(0);

  const refresh = useCallback(async () => {
    const id = ++refreshId.current;
    try {
      const current = await client.call("config.get", {});
      if (id === refreshId.current) {
        setConfig(current);
        setConfigError(undefined);
      }
      return current;
    } catch (error) {
      const safe =
        error instanceof RpcError ? error : new RpcError("rpc.internal");
      if (id === refreshId.current) setConfigError(safe);
      throw safe;
    }
  }, [client]);

  const capabilities = view?.capabilities ?? [];
  const ready = status === "ready";
  const canRead = capabilities.includes("config.get");
  const canList = capabilities.includes("plugins.list");
  const configRevision = view?.configRevision;

  useEffect(() => {
    if (!ready || !canRead || configRevision === undefined) return;
    void refresh().catch(() => {
      /* An inline error is set by refresh. */
    });
  }, [ready, canRead, configRevision, refresh]);

  useEffect(() => {
    if (!ready || !canList) return;
    let active = true;
    void client.call("plugins.list", {}).then(
      (plugins) => {
        if (active) {
          setManifests(plugins);
          setManifestError(undefined);
        }
      },
      (error: unknown) => {
        if (active)
          setManifestError(
            error instanceof RpcError ? error : new RpcError("rpc.internal"),
          );
      },
    );
    return () => {
      active = false;
    };
  }, [client, ready, canList]);

  const actions: ConfigActions = {
    client,
    refresh,
    enabled: ready,
    can: (method: RpcMethod) => ready && capabilities.includes(method),
  };

  function openLighting() {
    setLighting(true);
    setSection("Settings");
    setSettings("Targets");
  }
  function navigate(next: Section) {
    setReconnectId(undefined);
    if (
      next === "Devices" &&
      config &&
      !config.targets.some(
        (t) =>
          t.enabled !== false &&
          ["home-assistant", "wled", "obs"].includes(t.plugin),
      )
    ) {
      setSection(next);
      setLighting(true);
      return;
    }
    setLighting(false);
    if (next === "Settings") setSettings("Targets");
    setSection(next);
  }

  return (
    <LanguageContext.Provider value={locale}>
      <div className="shell">
        <a className="skip" href="#content">
          {tr("Skip to content")}
        </a>
        <aside className="rail" aria-label={tr("FilterLight application")}>
          <div className="brand">
            FilterLight <span aria-hidden="true">/</span>
          </div>
          <nav aria-label={tr("Main navigation")}>
            {sections.map((entry) => (
              <button
                type="button"
                key={entry}
                aria-current={section === entry ? "page" : undefined}
                onClick={() => navigate(entry)}
              >
                <NavigationIcon section={entry} />
                {tr(entry)}
              </button>
            ))}
          </nav>
          <label className="language-picker">
            <span>{tr("Language")}</span>
            <select
              aria-label={tr("Language")}
              value={choice}
              disabled={
                !config || !actions.can("config.patch") || languageTask.busy
              }
              onChange={(event) => {
                const language = event.currentTarget.value;
                if (!config || !isLanguage(language) || language === choice)
                  return;
                void languageTask.run(async () => {
                  await patchConfig(actions, config.revision, [
                    {
                      op: "add",
                      path: "/app",
                      value: { ...config.app, language },
                    },
                  ]);
                  return undefined;
                });
              }}
            >
              {choices.map((code) => (
                <option
                  key={code}
                  value={code}
                  lang={code === "auto" ? undefined : code}
                >
                  {code === "auto" ? tr("Automatic") : names[code]}
                </option>
              ))}
            </select>
          </label>
          <div className="rail-status" aria-live="polite">
            <Signal
              text={
                ready
                  ? tr("Connected")
                  : status === "connecting"
                    ? tr("Connecting")
                    : tr("Disconnected")
              }
              tone={
                ready ? "good" : status === "connecting" ? "muted" : "warning"
              }
            />
          </div>
        </aside>

        <main id="content" className="workspace">
          <header className="page-heading">
            <h1>{tr(section)}</h1>
            <p>{tr(descriptions[section])}</p>
          </header>
          {status === "disconnected" && (
            <>
              <Notice code="ui.connection_lost">
                {!connection.needsLaunch && (
                  <button type="button" onClick={() => client.reconnect()}>
                    {tr("Reconnect")}
                  </button>
                )}
              </Notice>
              {connection.error?.code !== "ui.connection_lost" && (
                <ErrorNotice error={connection.error} />
              )}
            </>
          )}
          <ErrorNotice error={languageTask.error} />
          <ErrorNotice error={configError} />
          {configError && ready && canRead && (
            <button
              type="button"
              className="outline"
              onClick={() =>
                void refresh().catch(() => {
                  /* Refresh displays its own error. */
                })
              }
            >
              {tr("Reload configuration")}
            </button>
          )}
          {!view ? (
            <section className="panel">
              <p className="empty">
                {connection.needsLaunch
                  ? tr(
                      "Open FilterLight from the Windows tray to start a new session.",
                    )
                  : tr("Waiting for FilterLight status…")}
              </p>
            </section>
          ) : (
            <>
              {section === "Filters" && config && (
                <Setup
                  openLighting={openLighting}
                  generatedCopies={generatedCopies}
                  onGenerated={(game, copy) =>
                    setGeneratedCopies((previous) => ({
                      ...previous,
                      [game]: copy,
                    }))
                  }
                  config={config}
                  actions={actions}
                  openTargets={() => navigate("Settings")}
                  openPipelines={() => navigate("Pipelines")}
                  close={() => navigate("Status")}
                />
              )}
              {section === "Status" && (
                <Status
                  config={config}
                  actions={actions}
                  view={view}
                  openSetup={() => navigate("Filters")}
                  openTargets={() => navigate("Settings")}
                />
              )}
              {section === "Pipelines" && config && (
                <Pipelines
                  view={view}
                  manifests={manifests}
                  config={config}
                  actions={actions}
                  mode={view.summary.mode}
                />
              )}
              {section === "Settings" && (
                <nav
                  className="event-controls"
                  aria-label={tr("Settings pages")}
                >
                  {pages.map((page) => (
                    <button
                      type="button"
                      className={settings === page ? "primary" : "outline"}
                      key={page}
                      aria-pressed={settings === page}
                      onClick={() => {
                        setLighting(false);
                        setSettings(page);
                      }}
                    >
                      {tr(page)}
                    </button>
                  ))}
                </nav>
              )}
              {section === "Devices" && !lighting && config && (
                <>
                  <ErrorNotice error={manifestError} />
                  <Devices
                    connect={(id) => {
                      setReconnectId(id);
                      setLighting(true);
                    }}
                    config={config}
                    view={view}
                    actions={actions}
                    manifests={manifests}
                    openTargets={() => navigate("Settings")}
                    openPipelines={() => navigate("Pipelines")}
                  />
                </>
              )}
              {section === "Settings" &&
                settings === "Preferences" &&
                config && <Preferences config={config} actions={actions} />}
              {section === "Settings" && settings === "Updates" && (
                <section className="panel">
                  <div className="panel-body">
                    <h2>{tr("Software updates")}</h2>
                    <p>
                      {tr(
                        "Portable edition · Use Check for updates in the Windows tray menu to compare this build with GitHub Releases.",
                      )}
                    </p>
                    <p>
                      {tr(
                        "When installed through an App Installer feed, Windows manages updates instead.",
                      )}
                    </p>
                    <p>
                      {tr(
                        "For a portable build, download the new EXE, exit FilterLight from the tray, then open the new file. Your profile stays on this PC.",
                      )}
                    </p>
                  </div>
                </section>
              )}
              {((section === "Settings" && settings === "Targets") ||
                (section === "Devices" && lighting)) &&
                config && (
                  <>
                    <ErrorNotice error={manifestError} />
                    <Targets
                      key={String(lighting)}
                      reconnectId={
                        section === "Devices" ? reconnectId : undefined
                      }
                      startNew={section === "Devices"}
                      lighting={lighting}
                      config={config}
                      actions={actions}
                      mode={view.summary.mode}
                      targets={view.targets}
                      manifests={manifests}
                    />
                  </>
                )}
              {section === "Settings" && settings === "Activity" && (
                <Runs view={view} config={config} actions={actions} />
              )}
              {(section === "Filters" ||
                section === "Devices" ||
                section === "Pipelines" ||
                (section === "Settings" &&
                  settings !== "Updates" &&
                  settings !== "Activity")) &&
                !config && (
                  <p className="empty">
                    {canRead
                      ? tr("Waiting for configuration…")
                      : tr(
                          "This connection does not provide configuration editing.",
                        )}
                  </p>
                )}
            </>
          )}
          <footer className="muted">
            This product isn't affiliated with or endorsed by Grinding Gear
            Games in any way.
          </footer>
        </main>
      </div>
    </LanguageContext.Provider>
  );
}
