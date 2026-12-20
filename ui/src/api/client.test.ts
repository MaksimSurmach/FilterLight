import { afterEach, expect, test, vi } from "vitest";
import fixture from "../../../tests/contracts/fixtures/domain/app-view/valid/application-snapshot.json";
import { type Socket, SocketClient } from "./client";

class FakeSocket implements Socket {
  readonly sent: unknown[] = [];
  onOpen = (handler: () => void) => {
    this.open = handler;
  };
  onMessage = (handler: (data: unknown) => void) => {
    this.message = handler;
  };
  onClose = (handler: (code: number) => void) => {
    this.close = (code = 1000) => handler(code);
  };
  open: () => void = () => {
    throw new Error("Missing open handler");
  };
  close: (code?: number) => void = () => {
    throw new Error("Missing close handler");
  };
  message: (data: unknown) => void = () => {
    throw new Error("Missing message handler");
  };

  send(text: string) {
    this.sent.push(JSON.parse(text));
  }
  receive(packet: object) {
    this.message(JSON.stringify(packet));
  }
  answer(id: string, result: unknown) {
    this.receive({ jsonrpc: "2.0", id, result });
  }
  notify(method: string, params: object) {
    this.receive({ jsonrpc: "2.0", method, params });
  }
}

function connectedClient() {
  let socket = new FakeSocket();
  let first = true;
  const client = new SocketClient(() => {
    if (!first) socket = new FakeSocket();
    first = false;
    return socket;
  });
  client.start("mock-session");
  return { client, getSocket: () => socket };
}

async function handshake(
  socket: FakeSocket,
  firstId = 1,
  revision = fixture.revision,
) {
  socket.open();
  expect(socket.sent).toEqual([
    { type: "authenticate", sessionToken: "mock-session" },
  ]);
  socket.receive({ type: "authenticated" });
  expect(socket.sent.at(-1)).toMatchObject({ method: "core.hello" });
  socket.answer(String(firstId), {
    apiVersion: "1.0.0",
    capabilities: fixture.capabilities,
  });
  await vi.waitFor(() =>
    expect(socket.sent.at(-1)).toMatchObject({ method: "status.subscribe" }),
  );
  socket.answer(String(firstId + 1), { ...fixture, revision });
}

afterEach(() => vi.useRealTimers());

test("lagged_subscription_requests_snapshot", async () => {
  const { client, getSocket } = connectedClient();
  try {
    const socket = getSocket();
    await handshake(socket);
    await vi.waitFor(() => expect(client.getConnection().status).toBe("ready"));
    socket.notify("lagged", { missed: 2 });
    expect(socket.sent.at(-1)).toMatchObject({
      method: "status.snapshot",
      id: "3",
    });
    socket.notify("status.delta", {
      fromRevision: 43,
      toRevision: 44,
      changes: [],
    });
    expect(socket.sent).toHaveLength(4);
    socket.answer("3", { ...fixture, revision: 45, problems: [] });
    await vi.waitFor(() =>
      expect(client.getConnection().view).toMatchObject({
        revision: 45,
        problems: [],
      }),
    );
    const listener = vi.fn();
    client.subscribe(listener);
    socket.notify("status.delta", {
      fromRevision: 45,
      toRevision: 46,
      changes: [{ section: "ConfigRevision", value: 18 }],
    });
    expect(client.getConnection().view).toMatchObject({
      revision: 46,
      configRevision: 18,
    });
    expect(listener).toHaveBeenCalledOnce();
    socket.notify("status.delta", {
      fromRevision: 46,
      toRevision: 47,
      changes: [{ section: "FutureSection", value: [] }],
    });
    expect(socket.sent.at(-1)).toMatchObject({ method: "status.snapshot" });
  } finally {
    client.dispose();
  }
});

test("reconnect authenticates and subscribes again without replaying mutations", async () => {
  const { client, getSocket } = connectedClient();
  try {
    const socket = getSocket();
    await handshake(socket);
    await vi.waitFor(() => expect(client.getConnection().status).toBe("ready"));
    const pending = client.call("problems.ack", { problemId: "problem-17" });
    socket.close(1006);
    await expect(pending).rejects.toMatchObject({ code: "ui.connection_lost" });
    expect(client.getConnection().status).toBe("disconnected");
    client.reconnect();
    const reconnect = getSocket();
    expect(reconnect).not.toBe(socket);
    await handshake(reconnect, 4, 57);
    await vi.waitFor(() =>
      expect(client.getConnection().view?.revision).toBe(57),
    );
    expect(reconnect.sent).toHaveLength(3);
  } finally {
    client.dispose();
  }
});

test("waits for completed operations, and projects machine faults without server prose", async () => {
  const { client, getSocket } = connectedClient();
  try {
    const socket = getSocket();
    await handshake(socket);
    await vi.waitFor(() => expect(client.getConnection().status).toBe("ready"));
    const pending = client.call("filters.generate", { game: "poe1" });
    socket.answer("3", { operationId: "operation-1" });
    // The browser runs Promise continuations between socket message events.
    await Promise.resolve();
    socket.notify("operation.completed", {
      operationId: "operation-1",
      error: {
        code: -32006,
        message: "Internal server prose",
        data: { code: "rpc.timeout" },
      },
    });
    await expect(pending).rejects.toMatchObject({
      code: "rpc.timeout",
      message: "rpc.timeout",
    });
  } finally {
    client.dispose();
  }
});

test("reports a bounded timeout for an unresponsive request", async () => {
  const { client, getSocket } = connectedClient();
  try {
    await handshake(getSocket());
    await vi.waitFor(() => expect(client.getConnection().status).toBe("ready"));
    vi.useFakeTimers();
    const pending = client.call("config.get", {});
    const result = expect(pending).rejects.toMatchObject({
      code: "rpc.timeout",
    });
    await vi.runAllTimersAsync();
    await result;
  } finally {
    client.dispose();
  }
});
