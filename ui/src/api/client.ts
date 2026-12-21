import type { AppView, StateDelta } from "../generated/contracts";
import {
  decodeResult,
  isRecord,
  RpcError,
  type RpcMethod,
  type RpcParams,
  type RpcResult,
  readOutput,
  responseError,
  schema,
  strictValidator,
} from "./contracts";
import { applyDelta } from "./state";

export interface Connection {
  status: "connecting" | "ready" | "disconnected";
  view?: AppView;
  error?: RpcError;
  needsLaunch?: boolean;
}

type Unsubscribe = () => void;

export interface Socket {
  send(text: string): void;
  close(code?: number): void;
  onOpen(handler: () => void): void;
  onMessage(handler: (data: unknown) => void): void;
  onClose(handler: (code: number) => void): void;
}

export interface CoreClient {
  call<M extends RpcMethod>(
    method: M,
    params: RpcParams<M>,
  ): Promise<RpcResult<M>>;
  subscribe(onDelta: (delta: StateDelta) => void): Unsubscribe;
  listen(callback: () => void): Unsubscribe;
  getConnection(): Connection;
  reconnect(): void;
}

interface Reply {
  resolve(value: unknown): void;
  reject(error: RpcError): void;
  timer: ReturnType<typeof setTimeout>;
}

function resolveReply(
  replies: Map<string, Reply>,
  id: string,
  value: Record<string, unknown>,
) {
  const reply = replies.get(id);
  if (!reply) return;
  replies.delete(id);
  clearTimeout(reply.timer);
  if (Object.hasOwn(value, "error")) reply.reject(responseError(value.error));
  else if (Object.hasOwn(value, "result")) reply.resolve(value.result);
  else reply.reject(new RpcError("rpc.invalid_response"));
}

const MAX_PENDING = 32;
const MAX_MESSAGE_BYTES = 64 * 1024;
// Slightly longer than the controller's operation timeout. A transport
// timeout also covers peers that stop responding or never complete a receipt.
const REQUEST_TIMEOUT = 70_000;

export class SocketClient implements CoreClient {
  private socket?: Socket;
  private token?: string;
  private retry?: ReturnType<typeof setTimeout>;
  private handshake?: ReturnType<typeof setTimeout>;
  private attempts = 0;
  private nextId = 0;
  private authenticated = false;
  private resyncing = false;
  private capabilities: string[] = [];
  private readonly requests = new Map<string, Reply>();
  private readonly operations = new Map<string, Reply>();
  private readonly listeners = new Set<() => void>();
  private readonly deltaListeners = new Set<(delta: StateDelta) => void>();
  private connection: Connection = { status: "connecting" };

  constructor(private readonly createSocket: () => Socket) {}

  getConnection = () => this.connection;

  listen = (callback: () => void) => {
    this.listeners.add(callback);
    return () => {
      this.listeners.delete(callback);
    };
  };

  subscribe(onDelta: (delta: StateDelta) => void) {
    this.deltaListeners.add(onDelta);
    return () => {
      this.deltaListeners.delete(onDelta);
    };
  }

  start(token: string | undefined) {
    this.token = token;
    if (token) this.reconnect();
    else this.update({ status: "disconnected", needsLaunch: true });
  }

  reconnect() {
    clearTimeout(this.retry);
    if (!this.token || this.socket) return;
    this.update({ status: "connecting", view: this.connection.view });
    let socket: Socket;
    try {
      socket = this.createSocket();
    } catch {
      this.disconnected();
      return;
    }
    this.socket = socket;
    this.handshake = setTimeout(() => socket.close(), 10_000);
    socket.onOpen(() => {
      if (this.socket !== socket || !this.token) return;
      this.send(socket, { type: "authenticate", sessionToken: this.token });
    });
    socket.onMessage((data) => {
      if (this.socket === socket) this.receive(socket, data);
    });
    socket.onClose((code) => {
      if (this.socket !== socket) return;
      if (code === 1008) this.token = undefined;
      this.socket = undefined;
      this.disconnected();
    });
  }

  dispose() {
    this.token = undefined;
    clearTimeout(this.retry);
    this.socket?.close();
  }

  async call<M extends RpcMethod>(method: M, params: RpcParams<M>) {
    if (this.connection.status !== "ready")
      throw new RpcError("ui.connection_lost");
    return this.invoke(method, params);
  }

  private update(connection: Connection) {
    this.connection = connection;
    for (const listener of this.listeners) listener();
  }

  private disconnected() {
    clearTimeout(this.handshake);
    this.authenticated = false;
    this.resyncing = false;
    const lost = new RpcError("ui.connection_lost");
    for (const inbox of [this.requests, this.operations]) {
      for (const reply of inbox.values()) {
        clearTimeout(reply.timer);
        reply.reject(lost);
      }
      inbox.clear();
    }
    this.update({
      status: "disconnected",
      view: this.connection.view,
      error: this.connection.error ?? lost,
      needsLaunch: !this.token,
    });
    if (this.token) {
      this.retry = setTimeout(
        () => this.reconnect(),
        Math.min(1_000 * 2 ** Math.min(this.attempts++, 4), 10_000),
      );
    }
  }

  private waitFor(
    inbox: Map<string, Reply>,
    id: string,
    send?: () => void,
    timeout = REQUEST_TIMEOUT,
  ) {
    return new Promise<unknown>((resolve, reject) => {
      if (this.requests.size + this.operations.size >= MAX_PENDING) {
        reject(new RpcError("rpc.busy"));
        return;
      }
      const timer = setTimeout(() => {
        inbox.delete(id);
        reject(new RpcError("rpc.timeout"));
      }, timeout);
      inbox.set(id, { resolve, reject, timer });
      send?.();
    });
  }

  private send(socket: Socket, message: object) {
    try {
      socket.send(JSON.stringify(message));
    } catch {
      socket.close();
    }
  }

  private async invoke<M extends RpcMethod>(method: M, params: RpcParams<M>) {
    const socket = this.socket;
    if (!socket || !this.authenticated)
      throw new RpcError("ui.connection_lost");
    const id = String(++this.nextId);
    const packet = { jsonrpc: "2.0", id, method, params };
    const body = JSON.stringify(packet);
    if (new TextEncoder().encode(body).length > MAX_MESSAGE_BYTES)
      throw new RpcError("rpc.request_too_large");
    const immediate = await this.waitFor(this.requests, id, () =>
      this.send(socket, packet),
    );
    if (this.socket !== socket) throw new RpcError("ui.connection_lost");
    const result = strictValidator().isValid(schema.operation, immediate)
      ? await this.waitFor(
          this.operations,
          immediate.operationId,
          undefined,
          method === "ha.login" ? 145_000 : REQUEST_TIMEOUT,
        )
      : immediate;
    return decodeResult(method, result);
  }

  private async initialize(socket: Socket) {
    try {
      const hello = await this.invoke("core.hello", {});
      this.capabilities = hello.capabilities;
      const view = await this.invoke("status.subscribe", {});
      if (this.socket !== socket) return;
      this.attempts = 0;
      this.acceptSnapshot(view);
    } catch (error) {
      this.failConnection(socket, error);
    }
  }

  private acceptSnapshot(view: AppView) {
    this.update({
      status: "ready",
      view: { ...view, capabilities: this.capabilities },
    });
  }

  private async resynchronize(socket: Socket) {
    if (this.resyncing) return;
    this.resyncing = true;
    try {
      const view = await this.invoke("status.snapshot", {});
      if (this.socket === socket) this.acceptSnapshot(view);
    } catch (error) {
      this.failConnection(socket, error);
    } finally {
      if (this.socket === socket) this.resyncing = false;
    }
  }

  private failConnection(socket: Socket, error: unknown) {
    if (this.socket !== socket) return;
    this.update({
      ...this.connection,
      status: "disconnected",
      error:
        error instanceof RpcError
          ? error
          : new RpcError("rpc.invalid_response"),
    });
    socket.close(4000);
  }

  private receive(socket: Socket, data: unknown) {
    try {
      if (typeof data !== "string") throw new RpcError("rpc.invalid_response");
      if (new TextEncoder().encode(data).length > MAX_MESSAGE_BYTES)
        throw new RpcError("rpc.response_too_large");
      const packet: unknown = JSON.parse(data);
      if (!this.authenticated) {
        if (!isRecord(packet) || packet.type !== "authenticated")
          throw new RpcError("rpc.invalid_response");
        clearTimeout(this.handshake);
        this.authenticated = true;
        void this.initialize(socket);
        return;
      }
      const validator = strictValidator();
      if (validator.isValid(schema.response, packet)) {
        if (typeof packet.id === "string")
          resolveReply(this.requests, packet.id, packet);
      } else if (validator.isValid(schema.notification, packet)) {
        this.notification(socket, packet.method, packet.params);
      } else {
        throw new RpcError("rpc.invalid_response");
      }
    } catch (error) {
      this.failConnection(socket, error);
    }
  }

  private notification(socket: Socket, method: string, params: unknown) {
    if (method === "operation.completed") {
      if (!strictValidator().isValid(schema.operation, params))
        throw new RpcError("rpc.invalid_response");
      resolveReply(this.operations, params.operationId, params);
      return;
    }
    const view = this.connection.view;
    if (this.connection.status !== "ready" || !view || this.resyncing) return;
    if (method === "lagged") {
      if (!strictValidator().isValid(schema.lagged, params))
        throw new RpcError("rpc.invalid_response");
      void this.resynchronize(socket);
    } else if (method === "status.delta") {
      const { value, requiresSnapshot } = readOutput(schema.delta, params);
      const next = requiresSnapshot ? undefined : applyDelta(view, value);
      if (next === undefined) void this.resynchronize(socket);
      else if (next !== view) {
        this.update({
          status: "ready",
          view: { ...next, capabilities: this.capabilities },
        });
        for (const listener of this.deltaListeners) listener(value);
      }
    }
  }
}
