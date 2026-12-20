import type { Socket } from "./client";
import { isRecord, RpcError } from "./contracts";

export function consumeLaunchCode(
  location: Location,
  history: History,
): string | undefined {
  const launch = new URLSearchParams(location.hash.slice(1));
  if (!launch.has("launch")) return undefined;
  const code = launch.get("launch");
  history.replaceState(null, "", location.pathname + location.search);
  return code && /^[A-Za-z0-9_-]+$/.test(code) ? code : undefined;
}

export async function exchangeLaunchCode(launchCode: string): Promise<string> {
  try {
    const response = await fetch("/api/session", {
      method: "POST",
      mode: "same-origin",
      credentials: "omit",
      cache: "no-store",
      redirect: "error",
      signal: AbortSignal.timeout(10_000),
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ launchCode }),
    });
    if (response.ok) {
      const session: unknown = await response.json();
      if (
        isRecord(session) &&
        typeof session.sessionToken === "string" &&
        /^[A-Za-z0-9_-]+$/.test(session.sessionToken)
      )
        return session.sessionToken;
    }
  } catch {
    // Network and parsing details are not user-facing or logged.
  }
  throw new RpcError("ui.connection_lost");
}

export function openSocket(): Socket {
  const url = new URL("/ws", window.location.href);
  url.protocol = url.protocol === "https:" ? "wss:" : "ws:";
  const socket = new WebSocket(url);
  return {
    send: (text) => socket.send(text),
    close: (code) => socket.close(code),
    onOpen: (handler) => socket.addEventListener("open", handler),
    onMessage: (handler) =>
      socket.addEventListener("message", (event: MessageEvent<unknown>) =>
        handler(event.data),
      ),
    onClose: (handler) =>
      socket.addEventListener("close", (event) => handler(event.code)),
  };
}
