import { useEffect, useRef, useState } from "react";
import type { RpcResult } from "../api/contracts";
import type { ConfigDocument, TargetConfig } from "../generated/contracts";
import { useTranslate } from "../shared/language";
import { ErrorNotice, Field, Panel } from "../shared/ui";
import { useTask } from "../shared/useTask";
import {
  type ConfigActions,
  patchConfig,
  validateConfig,
} from "./configuration";
import "./ConnectionWizard.css";

export function LightSteps({ step }: { step: number }) {
  const tr = useTranslate();
  return (
    <ol className="light-steps" aria-label={tr("Lighting setup")}>
      {["Search", "Sign in", "Devices", "Preview"].map((label, index) => (
        <li key={label} aria-current={step === index ? "step" : undefined}>
          <span>{step > index ? "✓" : index + 1}</span> {tr(label)}
        </li>
      ))}
    </ol>
  );
}

export function targetCredentialId(id: string, key: string) {
  const logical = btoa(id)
    .replaceAll("+", "-")
    .replaceAll("/", "_")
    .replace(/=+$/, "");
  return `targets/id-${logical}/${key}`;
}

function nextId(config: ConfigDocument, prefix: string) {
  const ids = new Set(config.targets.map((t) => t.id));
  let id = prefix;
  for (let n = 2; ids.has(id); n++) id = `${prefix}-${n}`;
  return id;
}

export function validAddress(url: string) {
  if (
    !/^https?:\/\/([a-zA-Z0-9.-]+|\[[a-fA-F0-9:.]+\])(:[0-9]{1,5})?(\/[^\s?#\\]*)?$/.test(
      url,
    ) ||
    !URL.canParse(url)
  )
    return false;
  const parsed = new URL(url);
  return parsed.port !== "0" && parsed.hostname !== ".";
}

interface Props {
  config: ConfigDocument;
  actions: ConfigActions;
  advanced(target?: TargetConfig): void;
  saved(target: TargetConfig, revision: number): void;
}

export function SignIn({
  existing,
  config,
  actions,
  saved,
  name,
  url,
  back,
}: Omit<Props, "advanced"> & {
  existing?: TargetConfig;
  name: string;
  url: string;
  back(): void;
}) {
  const tr = useTranslate();
  const task = useTask();
  const token = useRef<HTMLInputElement>(null);
  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);
  const [failure, setFailure] = useState<string>();
  const [browser, setBrowser] = useState(false);
  const ready =
    actions.enabled &&
    actions.can("config.validate") &&
    actions.can("config.patch") &&
    !task.busy;
  const canLogin = actions.can("ha.login");
  function connect(manual: boolean) {
    if (!ready) return;
    setFailure(undefined);
    setBrowser(!manual);
    void task.run(async () => {
      const id = existing?.id ?? nextId(config, "ha");
      let reference: string;
      if (manual) {
        const input = token.current;
        if (!input?.value.trim()) return;
        const result = actions.client.call("secrets.set", {
          id: targetCredentialId(id, "token"),
          value: input.value.trim(),
        });
        input.value = "";
        reference = (await result).reference;
      } else {
        const result = await actions.client.call("ha.login", { url });
        if (!result.reference) {
          setFailure(result.error ?? "failed");
          return;
        }
        reference = result.reference;
      }
      if (!mounted.current) return;
      const target: TargetConfig = {
        ...existing,
        id,
        plugin: "home-assistant",
        name,
        config: { url },
        secrets: { token: reference },
      };
      const targets = existing
        ? config.targets.map((item) => (item.id === id ? target : item))
        : [...config.targets, target];
      await validateConfig(actions, { ...config, targets });
      if (!mounted.current) return;
      const updated = await patchConfig(actions, config.revision, [
        { op: "replace", path: "/targets", value: targets },
      ]);
      if (mounted.current) saved(target, updated.revision);
    });
  }
  return (
    <>
      <h3>{tr("Confirm your Home Assistant server")}</h3>
      <div className="connection-address">
        <strong dir="auto">{name}</strong>
        <code dir="ltr">{url}</code>
        <p>{tr("Check this address against your server before continuing.")}</p>
        {url.startsWith("http:") && (
          <p className="trust-note">
            {tr(
              "HTTP is unencrypted. Continue only on a trusted network or use an HTTPS address.",
            )}
          </p>
        )}
      </div>
      <p>
        {tr(
          "Sign in through your browser, then return to FilterLight. Your password stays with Home Assistant. FilterLight will save the connection and check available devices.",
        )}
      </p>
      <ErrorNotice error={task.error} />
      {(failure || !canLogin) && (
        <p role="alert" className="trust-note">
          {failure === "cancelled"
            ? tr("Sign-in cancelled. Try again with the same server.")
            : failure === "timeout"
              ? tr("Sign-in timed out. Start sign-in again.")
              : failure === "unsupported" || !canLogin
                ? tr(
                    "Browser sign-in is unsupported. Use an access token under Advanced.",
                  )
                : failure === "unavailable"
                  ? tr(
                      "Sign-in is unavailable. Check your server address and try again.",
                    )
                  : tr(
                      "Sign-in failed. Check your server address and try again.",
                    )}
        </p>
      )}
      <div className="toolbar">
        {canLogin && (
          <button
            type="button"
            className="primary"
            disabled={!ready}
            onClick={() => connect(false)}
          >
            {task.busy && browser
              ? tr("Waiting for browser…")
              : tr("Sign in with Home Assistant")}
          </button>
        )}
        <button type="button" disabled={task.busy} onClick={back}>
          {tr("Back")}
        </button>
      </div>
      {actions.can("secrets.set") && (
        <details open={!canLogin || undefined}>
          <summary>{tr("Advanced · Use an access token")}</summary>
          <form
            autoComplete="off"
            onSubmit={(e) => {
              e.preventDefault();
              connect(true);
            }}
          >
            <Field label={tr("Access token")}>
              <input
                type="password"
                autoComplete="new-password"
                spellCheck={false}
                ref={token}
                required
                disabled={!ready}
              />
            </Field>
            <small>
              {tr(
                "Use a long-lived access token from your Home Assistant profile. Only its credential store reference is saved in configuration.",
              )}
            </small>
            <button type="submit" disabled={!ready}>
              {tr("Save and find devices")}
            </button>
          </form>
        </details>
      )}
    </>
  );
}

export function ConnectionWizard({ config, actions, advanced, saved }: Props) {
  const tr = useTranslate();
  const task = useTask();
  const [scan, setScan] = useState<RpcResult<"discovery.scan">>();
  const [cooling, setCooling] = useState(false);
  const [manual, setManual] = useState(!actions.can("discovery.scan"));
  const [host, setHost] = useState("");
  const [port, setPort] = useState("8123");
  const [https, setHttps] = useState(false);
  const [server, setServer] = useState<{ url: string; name: string }>();
  const address = host.trim();
  const full = address.includes("://");
  const hasPort = /:\d+$/.test(address);
  const authority = hasPort ? address : `${address}:${port}`;
  const url = full ? address : `${https ? "https" : "http"}://${authority}`;
  const valid = validAddress(url) && (full || !address.includes("/"));
  useEffect(() => {
    if (!cooling) return;
    const timer = window.setTimeout(() => setCooling(false), 10000);
    return () => window.clearTimeout(timer);
  }, [cooling]);
  const servers = scan?.servers ?? [];
  const labels = { ha: "Home Assistant", wled: "WLED", hue: "Philips Hue" };
  return (
    <Panel title={tr("Connect devices")}>
      <LightSteps step={server ? 1 : 0} />
      <div className="connection-wizard">
        {server ? (
          <SignIn
            {...server}
            config={config}
            actions={actions}
            saved={saved}
            back={() => setServer(undefined)}
          />
        ) : manual ? (
          <form
            onSubmit={(event) => {
              event.preventDefault();
              if (valid) setServer({ url, name: "Home Assistant" });
            }}
          >
            <h3>{tr("Where is Home Assistant?")}</h3>
            <p>
              {tr(
                "Enter an IP address or hostname, or paste the full server URL from your browser.",
              )}
            </p>
            <Field label={tr("Address")}>
              <input
                placeholder="homeassistant.local"
                spellCheck={false}
                autoComplete="off"
                value={host}
                onChange={(event) => setHost(event.currentTarget.value)}
                required
              />
            </Field>
            {!full && (
              <>
                {!hasPort && (
                  <Field label={tr("Port")}>
                    <input
                      type="number"
                      min={1}
                      max={65535}
                      value={port}
                      required
                      onChange={(event) => setPort(event.currentTarget.value)}
                    />
                  </Field>
                )}
                <label className="check">
                  <input
                    type="checkbox"
                    checked={https}
                    onChange={(event) => setHttps(event.currentTarget.checked)}
                  />
                  {tr("Use HTTPS")}
                </label>
              </>
            )}
            {address && !valid && (
              <p className="trust-note">
                {tr(
                  "Check the address and port. Use HTTP or HTTPS without credentials, a query or a fragment.",
                )}
              </p>
            )}
            <div className="toolbar">
              <button type="submit" disabled={!valid} className="primary">
                {tr("Review address")}
              </button>
              <button type="button" onClick={() => setManual(false)}>
                {tr("Back")}
              </button>
            </div>
          </form>
        ) : (
          <>
            <h3>
              {task.busy
                ? tr("Searching your network…")
                : servers.length
                  ? tr("Choose a device")
                  : scan?.status === "noNetwork"
                    ? tr("No private network available")
                    : task.error || scan?.status === "unavailable"
                      ? tr("Network search unavailable")
                      : scan
                        ? tr("No devices found")
                        : tr("Find Home Assistant and local controllers")}
            </h3>
            <p>
              {servers.length
                ? tr(
                    "These addresses are unverified. Choose your server to review its address before signing in.",
                  )
                : task.error || scan
                  ? tr(
                      "Make sure this PC and your devices are on the same private network, or enter your server address manually.",
                    )
                  : tr(
                      "Search private Wi-Fi and Ethernet for device announcements. Windows may ask for firewall access. Your lights will stay as they are.",
                    )}
            </p>
            <ErrorNotice error={task.error} />
            {task.busy && <progress aria-label={tr("Scanning network")} />}
            {servers.map((item) => {
              const name = item.name.trim() || labels[item.service];
              return (
                <div className="connection-row" key={item.service + item.url}>
                  <div>
                    <strong dir="auto">{name}</strong>
                    <small>{labels[item.service]}</small>
                    <code dir="ltr">{item.url}</code>
                  </div>
                  {item.service === "hue" ? (
                    <small>
                      {tr("Add this bridge in Home Assistant first.")}
                    </small>
                  ) : (
                    <button
                      type="button"
                      disabled={!validAddress(item.url)}
                      onClick={() =>
                        item.service === "ha"
                          ? setServer({ url: item.url, name })
                          : advanced({
                              id: nextId(config, "wled"),
                              plugin: "wled",
                              name,
                              config: { address: new URL(item.url).hostname },
                            })
                      }
                    >
                      {item.service === "ha"
                        ? tr("Connect")
                        : tr("Set up WLED")}
                    </button>
                  )}
                </div>
              );
            })}
            <div className="toolbar">
              {actions.can("discovery.scan") && (
                <button
                  className={scan || task.error ? "outline" : "primary"}
                  type="button"
                  disabled={!actions.enabled || task.busy || cooling}
                  onClick={() =>
                    void task.run(async () => {
                      setCooling(true);
                      setScan(undefined);
                      setScan(
                        await actions.client.call("discovery.scan", {
                          service: "all",
                        }),
                      );
                      return undefined;
                    })
                  }
                >
                  {scan || task.error ? tr("Scan again") : tr("Scan network")}
                </button>
              )}
              <button
                type="button"
                className={
                  (scan && !servers.length) || task.error
                    ? "primary"
                    : "text-button"
                }
                onClick={() => setManual(true)}
              >
                {tr("Enter address manually")}
              </button>
            </div>
            {cooling && !task.busy && (
              <small>{tr("Allow ten seconds between scans.")}</small>
            )}
            <button
              type="button"
              className="text-button"
              onClick={() => advanced()}
            >
              {tr("Advanced · WLED and other integrations")}
            </button>
          </>
        )}
      </div>
    </Panel>
  );
}
