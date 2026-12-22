import { useState } from "react";
import type { AppView, ConfigDocument } from "../generated/contracts";
import { useMessages, useTranslate } from "../shared/language";
import { renderProblem } from "../shared/messages/catalog";
import { ErrorNotice, Signal } from "../shared/ui";
import { useTask } from "../shared/useTask";
import type { ConfigActions } from "./configuration";
import { DeviceAlert } from "./DeviceAlert";
import {
  CheckTime,
  connectionHealth,
  type Device,
  deviceHealth,
  HealthSignal,
} from "./DevicesHealth";
import { routes } from "./LightDiscovery";

function pipelinesUsing(device: Device, config: ConfigDocument) {
  return config.pipelines.filter((pipeline) =>
    pipeline.actions.some(
      ({ target, params }) =>
        target === device.target.id &&
        (!device.scene || params.scene === device.scene) &&
        (!device.entity || params.entityId === device.entity.entityId),
    ),
  );
}

export function DevicesInspector({
  device,
  hidden,
  busy,
  config,
  view,
  actions,
  toggleIgnored,
  connect,
  manage,
  openPipelines,
}: {
  device: Device;
  hidden: boolean;
  busy: boolean;
  config: ConfigDocument;
  view: AppView;
  actions: ConfigActions;
  toggleIgnored(): void;
  connect(id?: string): void;
  manage(): void;
  openPipelines(id?: string): void;
}) {
  const tr = useTranslate();
  const translations = useMessages();
  const task = useTask();
  const [editor, setEditor] = useState<"effect" | "native">();

  const { target, entity, wled } = device;
  const health = deviceHealth(device, view.targets);
  const connection = connectionHealth(target, view.targets);
  const usage = pipelinesUsing(device, config);
  const problems = view.problems.filter(
    ({ lifecycle, subject }) =>
      lifecycle === "Active" && subject.targetId === target.id,
  );
  const available = entity ? routes(entity).map(([id]) => id) : [];
  const automation = available.some(
    (id) => id === "call_service" || id === "miboxer_scene",
  );
  const alert =
    !hidden &&
    !device.scene &&
    device.effects.length > 0 &&
    (!entity || available.some((id) => id !== "miboxer_flash"));
  const native = !hidden && available.includes("miboxer_flash");

  function toggle(next: "effect" | "native") {
    setEditor(editor === next ? undefined : next);
  }

  return (
    <>
      <div className="device-title">
        <h2>{device.name}</h2>
        <HealthSignal state={health.state} />
      </div>
      <p className="muted">
        {[tr(device.source), tr(device.type), device.details]
          .filter(Boolean)
          .join(" · ")}
      </p>
      {entity && <code>{entity.entityId}</code>}
      <dl className="facts">
        {device.listed && (
          <div>
            <dt>{tr("Connection")}</dt>
            <dd>
              <HealthSignal state={connection.state} />
            </dd>
          </div>
        )}
        <div>
          <dt>{tr("Last check")}</dt>
          <dd>
            {health.checkedAt ? (
              <CheckTime iso={health.checkedAt} />
            ) : (
              tr("Never")
            )}
          </dd>
        </div>
      </dl>
      {problems.map((problem) => (
        <p className="notice warning" key={problem.id}>
          {
            renderProblem(
              problem.code,
              problem.severity,
              problem.details,
              translations,
            ).text
          }
        </p>
      ))}
      <div className="toolbar">
        <button
          type="button"
          disabled={
            task.busy ||
            target.enabled === false ||
            !actions.can("health.check")
          }
          onClick={() =>
            void task.run(async () => {
              await actions.client.call("health.check", {
                subject: { kind: "Target", targetId: target.id },
              });
              return "Health check requested.";
            })
          }
        >
          {tr("Test connection")}
        </button>
        <button type="button" onClick={manage}>
          {tr("Manage targets")}
        </button>
        {target.plugin === "home-assistant" &&
          !entity &&
          !hidden &&
          actions.can("ha.login") && (
            <button
              type="button"
              disabled={busy}
              onClick={() => connect(target.id)}
            >
              {tr("Sign in with Home Assistant")}
            </button>
          )}
      </div>
      {task.message && <p role="status">{tr(task.message)}</p>}
      <ErrorNotice error={task.error} />

      <h3>{tr("Capabilities")}</h3>
      <p className="muted">
        {tr(device.status)}
        {device.effects.length > 0 &&
          ` · ${device.effects.map((effect) => tr(effect)).join(", ")}`}
      </p>
      {wled && (
        <p className="muted">
          {tr("Segments: {count}").replace("{count}", String(wled.segments))} ·{" "}
          {wled.restore
            ? tr("Restore available")
            : tr(
                "Effects blocked. Use one active RGB segment with ID 0. Stop streaming, presets, playlists and nightlight, then search again.",
              )}
        </p>
      )}

      <h3>{tr("Used in scenarios")}</h3>
      {usage.length > 0 ? (
        <ul className="device-usage">
          {usage.map((pipeline) => (
            <li key={pipeline.id}>
              <button type="button" onClick={() => openPipelines(pipeline.id)}>
                <span>{pipeline.name}</span>
                <Signal
                  text={
                    pipeline.enabled === false ? tr("Disabled") : tr("Enabled")
                  }
                  tone={pipeline.enabled === false ? "muted" : "good"}
                />
              </button>
            </li>
          ))}
        </ul>
      ) : (
        <p className="muted">{tr("No scenarios use this device.")}</p>
      )}

      <div className="toolbar">
        {alert && (
          <button
            type="button"
            className="primary"
            disabled={busy}
            aria-expanded={editor === "effect"}
            onClick={() => toggle("effect")}
          >
            {automation ? tr("Create alert") : tr("Test or create alert")}
          </button>
        )}
        {native && (
          <button
            type="button"
            className={alert ? undefined : "primary"}
            disabled={busy}
            aria-expanded={editor === "native"}
            onClick={() => toggle("native")}
          >
            {tr("Create native flash alert")}
          </button>
        )}
        <button type="button" onClick={toggleIgnored}>
          {hidden ? tr("Undo ignore") : tr("Ignore")}
        </button>
      </div>
      {editor && !hidden && (
        <DeviceAlert
          key={editor}
          native={editor === "native"}
          target={target}
          entity={entity}
          chaseAvailable={wled?.chase}
          config={config}
          mode={view.summary.mode}
          actions={actions}
          close={() => setEditor(undefined)}
          open={openPipelines}
        />
      )}
    </>
  );
}
