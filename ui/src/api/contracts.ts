import english from "../../../schemas/catalog/en.json";
import { createContractReader } from "../contract-reader";
import { createContractValidator } from "../contract-validation";
import type {
  ConfigDocument,
  EventType,
  FilterRulePage,
  Game,
  PipelineConfig,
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
  games: `${base}rpc/game-discovery.schema.json`,
  rules: `${base}rpc/filter-inspection.schema.json`,
  hello: `${base}rpc/hello.schema.json`,
  login: `${base}rpc/ha-login.schema.json`,
  scan: `${base}rpc/ha-scan.schema.json`,
  inventory: `${base}rpc/light-inventory.schema.json`,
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

export type FilterInspection = FilterRulePage;
export interface InspectOptions {
  coverage?: boolean;
  coverageOffset?: number;
  includeAppearance?: boolean;
  kind?: "item" | "class";
  query?: string;
  blockOffset?: number;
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

// Project only structural facts, even if a future server sends private details.
function diagnostics(value: unknown) {
  if (
    !isRecord(value) ||
    !Array.isArray(value.problems) ||
    !isRecord(value.metrics)
  )
    throw new RpcError("rpc.invalid_response");
  const count = (n: unknown) => {
    if (typeof n !== "number" || !Number.isSafeInteger(n) || n < 0)
      throw new RpcError("rpc.invalid_response");
    return n;
  };
  return JSON.stringify(
    {
      revision: count(value.revision),
      configRevision: count(value.configRevision),
      mode:
        ["Live", "Paused", "LogOnly", "DryRun", "TestEvent"].find(
          (m) => m === value.mode,
        ) ?? "Unknown",
      droppedSourceObservations: count(value.metrics.droppedSourceObservations),
      problems: value.problems.map((p: unknown) => {
        if (!isRecord(p)) throw new RpcError("rpc.invalid_response");
        return {
          code:
            typeof p.code === "string" &&
            Object.hasOwn(english.messages, p.code)
              ? p.code
              : "Unknown",
          severity:
            ["Warning", "Error", "Critical"].find((s) => s === p.severity) ??
            "Unknown",
          occurrences: count(p.occurrences),
        };
      }),
    },
    null,
    2,
  );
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
  "games.discover": Empty;
  "filters.inspect": { game: Game; path: string } & InspectOptions;
  "filters.generate": { game: Game };
  "filters.regenerate": { game: Game };
  "sources.restart": { game: Game };
  "sources.recheck": { game: Game };
  "diagnostics.export": Empty;
  "app.setMode": { mode: Mode };
  "problems.ack": { problemId: string };
  "health.check": { subject: { kind: "Target"; targetId: string } };
  "health.checkAll": Empty;
  "pipeline.dryRun": EventRequest & {
    localDay?: number;
    localMinute?: number;
    draft?: PipelineConfig;
    burstCount?: number;
    spacingMs?: number;
    zone?: string;
    town?: boolean;
    hideout?: boolean;
  };
  "pipeline.testEvent": EventRequest & { confirmed: true };
  "plugins.list": Empty;
  "ha.login": { url: string };
  "discovery.scan": { service?: "wled" | "hue" | "all" };
  "plugins.discover": { targetId: string; revision: number };
  "plugins.testAction": {
    revision?: number;
    targetId: string;
    action: string;
    params: Record<string, unknown>;
    confirmed: true;
  };
  "plugins.validate": { target: TargetConfig };
  "runs.get": { runId: string };
  "tests.feedback": { runId: string; intentId: string; observed: boolean };
  "secrets.delete": { reference: string };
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
  "games.discover": read(schema.games),
  "filters.inspect": read(schema.rules),
  "filters.generate": completed,
  "filters.regenerate": completed,
  "sources.restart": completed,
  "sources.recheck": completed,
  "diagnostics.export": diagnostics,
  "app.setMode": completed,
  "problems.ack": completed,
  "health.check": completed,
  "health.checkAll": completed,
  "pipeline.dryRun": readList<RunTrace>(read(schema.run)),
  "pipeline.testEvent": readList<RunTrace>(read(schema.run)),
  "plugins.list": readList<PluginManifest>(read(schema.manifest)),
  "ha.login": read(schema.login),
  "discovery.scan": read(schema.scan),
  "plugins.discover": read(schema.inventory),
  "plugins.testAction": read(schema.run),
  "plugins.validate": completed,
  "runs.get": read(schema.run),
  "tests.feedback": completed,
  "secrets.delete": completed,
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
