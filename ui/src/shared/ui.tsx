import { cloneElement, type ReactElement, type ReactNode, useId } from "react";
import { RpcError } from "../api/contracts";
import { useMessages, useTranslate } from "./language";
import { renderCode, renderProblem } from "./messages/catalog";

export function Notice({
  code,
  severity,
  children,
}: {
  code: string;
  severity?: "Warning" | "Error" | "Critical";
  children?: ReactNode;
}) {
  const translations = useMessages();
  const tr = useTranslate();
  const message = severity
    ? renderProblem(code, severity, {}, translations)
    : renderCode(code, {}, translations);
  return (
    <div className={`notice ${message.severity.toLowerCase()}`} role="alert">
      <strong>{tr(message.severity)}</strong>
      <span>{message.text}</span>
      {children}
    </div>
  );
}

export function ErrorNotice({ error }: { error: RpcError | undefined }) {
  if (!error) return null;
  return (
    <Notice code={error.code}>
      {error.paths.length > 0 && (
        <ul className="violations">
          {error.paths.map((path) => (
            <li key={path}>
              <code>{path || "/"}</code>
            </li>
          ))}
        </ul>
      )}
    </Notice>
  );
}

export function Panel({
  title,
  tools,
  children,
}: {
  title: string;
  tools?: ReactNode;
  children: ReactNode;
}) {
  return (
    <section className="panel" aria-label={title}>
      <div className="panel-header">
        <h2>{title}</h2>
        {tools}
      </div>
      {children}
    </section>
  );
}

export function Signal({
  text,
  tone,
}: {
  text: string;
  tone: "good" | "warning" | "error" | "muted";
}) {
  return (
    <span className={`signal ${tone}`}>
      <i aria-hidden="true" />
      {text}
    </span>
  );
}

export function Field({
  label,
  children,
}: {
  label: string;
  children: ReactElement<{ id?: string }>;
}) {
  const id = useId();
  return (
    <div className="field">
      <label htmlFor={id}>{label}</label>
      {cloneElement(children, { id })}
    </div>
  );
}

export const gameNames = { poe1: "Path of Exile 1", poe2: "Path of Exile 2" };
export const pluginNames = {
  webhook: "Webhook",
  mqtt: "MQTT",
  "home-assistant": "Home Assistant",
  wled: "WLED",
  obs: "OBS Studio",
};

export function timeLabel(iso: string) {
  return new Date(iso).toLocaleTimeString(undefined, {
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
  });
}

export function textValue(json: unknown) {
  return JSON.stringify(json, null, 2);
}

export function parseJson(text: string): unknown {
  try {
    return JSON.parse(text);
  } catch {
    throw new RpcError("ui.invalid_json");
  }
}
