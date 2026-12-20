import { createContractReader } from "../contract-reader";
import { createContractValidator } from "../contract-validation";
import type {
  ConfigDocument,
  EventType,
  Game,
  PluginManifest,
  RunTrace,
  SchemaTypes,
  SecretRef,
  TargetConfig,
  UIMethod,
} from "../generated/contracts";

const base = "https://filterlight.local/schemas/";
export const schema = {
  action: `${base}domain/action-result.schema.json`,
  config: `${base}config/config-document.schema.json`,
  delta: `${base}domain/state-delta.schema.json`,
  hello: `${base}rpc/hello.schema.json`,
  lagged: `${base}rpc/lagged.schema.json`,
  manifest: `${base}plugins/plugin-manifest.schema.json`,
  notification: `${base}rpc/notification.schema.json`,
  operation: `${base}rpc/operation.schema.json`,
  pipeline: `${base}config/pipeline-config.schema.json`,
  request: `${base}rpc/request.schema.json`,
  response: `${base}rpc/response.schema.json`,
  run: `${base}domain/run-trace.schema.json`,
  secretRef: `${base}config/secret-ref.schema.json`,
  target: `${base}config/target-config.schema.json`,
  view: `${base}domain/app-view.schema.json`,
} as const;

let validator: ReturnType<typeof createContractValidator> | undefined;
let reader: ReturnType<typeof createContractReader> | undefined;

export function strictValidator() {
  validator ??= createContractValidator();
  return validator;
}

export function readOutput<K extends keyof SchemaTypes>(id: K, value: unknown) {
  reader ??= createContractReader();
  const result = reader.read(id, value);
  if (!result.isValid) throw new RpcError("rpc.invalid_response");
  // The reader validates known data and projects unknown enum/tag values to the
  // client-only Unknown sentinel. Its generic API returns an untyped value.
  return {
    value: result.value as SchemaTypes[K],
    requiresSnapshot: result.requiresSnapshot,
  };
}

export function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

export class RpcError extends Error {
  constructor(
    readonly code: string,
    readonly paths: readonly string[] = [],
  ) {
    super(code);
    this.name = "RpcError";
  }
}

export function responseError(error: unknown): RpcError {
  if (!isRecord(error) || !isRecord(error.data))
    return new RpcError("rpc.internal");
  const { code, paths } = error.data;
  return new RpcError(
    typeof code === "string" ? code : "rpc.internal",
    Array.isArray(paths)
      ? paths.filter((path): path is string => typeof path === "string")
      : [],
  );
}

export interface EventRequest {
  game: Game;
  type: EventType;
  name?: string;
}

export interface FilterBlock {
  blockId: string;
  line: number;
  kind: "Show" | "Hide" | "Minimal";
  bindable: boolean;
}

export interface FilterInspection {
  blocks: FilterBlock[];
  importLines: number[];
}

function decodeBlock(value: unknown): FilterBlock {
  if (!isRecord(value)) throw new RpcError("rpc.invalid_response");
  const { blockId, kind, line, bindable } = value;
  if (
    typeof blockId !== "string" ||
    (kind !== "Show" && kind !== "Hide" && kind !== "Minimal") ||
    typeof line !== "number" ||
    !Number.isSafeInteger(line) ||
    line < 1 ||
    typeof bindable !== "boolean"
  )
    throw new RpcError("rpc.invalid_response");
  return { blockId, kind, line, bindable };
}

function inspection(value: unknown): FilterInspection {
  if (
    !isRecord(value) ||
    !Array.isArray(value.blocks) ||
    !Array.isArray(value.importLines) ||
    !value.importLines.every(
      (line): line is number =>
        typeof line === "number" && Number.isSafeInteger(line) && line > 0,
    )
  )
    throw new RpcError("rpc.invalid_response");
  return {
    blocks: value.blocks.map(decodeBlock),
    importLines: value.importLines,
  };
}

function decodeSecret(value: unknown): { reference: SecretRef } {
  const reference = isRecord(value) ? value.reference : undefined;
  if (!strictValidator().isValid(schema.secretRef, reference))
    throw new RpcError("rpc.invalid_response");
  return { reference };
}

function read<K extends keyof SchemaTypes>(id: K) {
  return (value: unknown) => readOutput(id, value).value;
}

function readList<T>(decode: (value: unknown) => T) {
  return (value: unknown): T[] => {
    if (!Array.isArray(value)) throw new RpcError("rpc.invalid_response");
    return value.map(decode);
  };
}

function completed(_value: unknown): void {
  /* The controller confirmed the request. */
}

type Empty = Record<string, never>;
type Mode = "Live" | "Paused" | "LogOnly";

export interface ConfigOperation {
  op: "add" | "replace" | "test";
  path: string;
  value: unknown;
}

interface Params {
  "core.hello": Empty;
  "status.subscribe": Empty;
  "status.snapshot": Empty;
  "config.get": Empty;
  "config.validate": { document: ConfigDocument };
  "config.patch": { revision: number; patch: ConfigOperation[] };
  "filters.inspect": { game: Game; path: string };
  "filters.generate": { game: Game };
  "filters.regenerate": { game: Game };
  "app.setMode": { mode: Mode };
  "problems.ack": { problemId: string };
  "health.check": { subject: { kind: "Target"; targetId: string } };
  "health.checkAll": Empty;
  "pipeline.dryRun": EventRequest;
  "pipeline.testEvent": EventRequest & { confirmed: true };
  "plugins.list": Empty;
  "plugins.testAction": {
    targetId: string;
    action: string;
    params: Record<string, unknown>;
    confirmed: true;
  };
  "plugins.validate": { target: TargetConfig };
  "runs.get": { runId: string };
  "tests.feedback": { runId: string; intentId: string; observed: boolean };
  "secrets.set": { id: string; value: string };
}

export type RpcMethod = keyof Params & UIMethod;
export type RpcParams<M extends RpcMethod> = Params[M];

export const decoders = {
  "core.hello": read(schema.hello),
  "status.subscribe": read(schema.view),
  "status.snapshot": read(schema.view),
  "config.get": read(schema.config),
  "config.validate": completed,
  "config.patch": completed,
  "filters.inspect": inspection,
  "filters.generate": completed,
  "filters.regenerate": completed,
  "app.setMode": completed,
  "problems.ack": completed,
  "health.check": completed,
  "health.checkAll": completed,
  "pipeline.dryRun": readList<RunTrace>(read(schema.run)),
  "pipeline.testEvent": readList<RunTrace>(read(schema.run)),
  "plugins.list": readList<PluginManifest>(read(schema.manifest)),
  "plugins.testAction": read(schema.run),
  "plugins.validate": completed,
  "runs.get": read(schema.run),
  "tests.feedback": completed,
  "secrets.set": decodeSecret,
} satisfies Record<RpcMethod, (value: unknown) => unknown>;

export type RpcResult<M extends RpcMethod> = ReturnType<(typeof decoders)[M]>;
type Decoders = { [M in RpcMethod]: (value: unknown) => RpcResult<M> };

export function decodeResult<M extends RpcMethod>(
  method: M,
  value: unknown,
): RpcResult<M> {
  const methods: Decoders = decoders;
  return methods[method](value);
}
