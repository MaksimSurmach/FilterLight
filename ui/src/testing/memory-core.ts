import ledSchema from "../../../schemas/plugins/home-assistant/led-flash.json";
import flashSchema from "../../../schemas/plugins/home-assistant/miboxer-flash.json";
import sceneSchema from "../../../schemas/plugins/home-assistant/miboxer-scene.json";
import mqttSchema from "../../../schemas/plugins/mqtt/config.json";
import blinkSchema from "../../../schemas/plugins/mqtt/miboxer-blink.json";
import publishSchema from "../../../schemas/plugins/mqtt/publish-params.json";
import wledSchema from "../../../schemas/plugins/wled/config.json";
import wledLedSchema from "../../../schemas/plugins/wled/led-flash.json";
import complete from "../../../tests/contracts/fixtures/config/config-document/valid/complete-v1.json";
import firstRun from "../../../tests/contracts/fixtures/config/config-document/valid/first-run.json";
import appSnapshot from "../../../tests/contracts/fixtures/domain/app-view/valid/application-snapshot.json";
import runTrace from "../../../tests/contracts/fixtures/domain/run-trace/valid/mixed-delivery-results.json";
import haManifest from "../../../tests/contracts/fixtures/plugins/plugin-manifest/valid/home-assistant.json";
import rulesExample from "../../../tests/contracts/fixtures/rpc/filter-inspection/valid/example.json";
import type { Connection, CoreClient } from "../api/client";
import {
  decodeResult,
  decoders,
  isRecord,
  RpcError,
  type RpcMethod,
  type RpcParams,
  readOutput,
  schema,
} from "../api/contracts";
import type {
  AppView,
  ConfigDocument,
  ModeEnum,
  RunTrace,
} from "../generated/contracts";

const baseView = readOutput(schema.view, appSnapshot).value;
const baseTrace = readOutput(schema.run, runTrace).value;

export class MemoryCore implements CoreClient {
  private connection: Connection;
  private readonly listeners = new Set<() => void>();
  readonly calls: { method: RpcMethod; params: unknown }[] = [];
  config: ConfigDocument;
  gameDiscovery: unknown = { games: [] };
  rules: unknown = rulesExample;
  conflictOnce = false;
  loginReference = `secret://targets/ha-oauth/${"a".repeat(64)}/${"b".repeat(32)}`;
  loginError?: string;
  scanStatus?: string;
  servers = ["http://192.168.10.8:8123"];
  wledServers = ["http://192.168.10.9:80"];
  hueServers = ["http://192.168.10.10:80"];
  inventory: unknown = {
    entities: [
      {
        entityId: "light.desk_strip",
        name: "MiBoxer Desk",
        kind: "light",
        available: true,
        color: true,
        power: true,
        brightness: true,
        transition: true,
        restore: true,
        flash: false,
        reason: "ready",
      },
      {
        entityId: "light.lamp",
        name: "Table lamp",
        kind: "light",
        available: true,
        color: false,
        power: true,
        brightness: false,
        transition: false,
        restore: false,
        flash: true,
        reason: "color",
      },
      {
        entityId: "light.group",
        name: "All rooms",
        kind: "light",
        available: true,
        color: false,
        restore: false,
        flash: false,
        reason: "group",
      },
      {
        entityId: "scene.desk_flash",
        name: "Desk flash",
        kind: "scene",
        available: true,
        color: false,
        restore: false,
        flash: false,
        reason: "scene",
      },
    ],
    truncated: false,
  };
  private trace: RunTrace = baseTrace;

  constructor(sample = false, mode: ModeEnum = "Live") {
    this.config = readOutput(
      schema.config,
      sample ? structuredClone(complete) : structuredClone(firstRun),
    ).value;
    this.connection = {
      status: "ready",
      view: {
        ...baseView,
        configRevision: this.config.revision,
        capabilities: Object.keys(decoders),
        problems: baseView.problems.map((problem) => ({
          ...problem,
          details: { ...problem.details, remedy: "recheck" },
        })),
        ...(!sample && {
          games: [],
          targets: [],
          sources: [],
          recentRuns: [],
          problems: [],
        }),
        summary: { ...baseView.summary, mode },
      },
    };
  }

  getConnection = () => this.connection;

  listen = (listener: () => void) => {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  };

  subscribe() {
    return () => {
      /* The preview emits full views. */
    };
  }
  reconnect() {
    /* The preview stays connected in memory. */
  }

  setView(patch: Partial<AppView>) {
    if (!this.connection.view) return;
    this.connection = {
      status: "ready",
      view: { ...this.connection.view, ...patch },
    };
    for (const listener of this.listeners) listener();
  }

  async call<M extends RpcMethod>(method: M, params: RpcParams<M>) {
    this.calls.push({ method, params });
    return decodeResult(method, this.handle(method, params));
  }

  private handle(method: RpcMethod, params: unknown): unknown {
    if (!isRecord(params)) throw new RpcError("rpc.invalid_params");
    switch (method) {
      case "core.hello":
        return { apiVersion: "1.0.0", capabilities: Object.keys(decoders) };
      case "status.subscribe":
      case "status.snapshot":
        return this.connection.view;
      case "config.get":
        return this.config;
      case "config.validate":
        readOutput(schema.config, params.document);
        return null;
      case "config.patch": {
        if (this.conflictOnce) {
          this.conflictOnce = false;
          this.config = { ...this.config, revision: this.config.revision + 1 };
          throw new RpcError("config.revision_conflict");
        }
        if (
          params.revision !== this.config.revision ||
          !Array.isArray(params.patch)
        )
          throw new RpcError("config.revision_conflict");
        const next = { ...this.config, revision: this.config.revision + 1 };
        for (const operation of params.patch) {
          if (
            !isRecord(operation) ||
            typeof operation.path !== "string" ||
            ![
              "/app",
              "/notifications",
              "/health",
              "/sources",
              "/games",
              "/filters",
              "/sounds",
              "/targets",
              "/pipelines",
              "/ui",
            ].includes(operation.path)
          )
            throw new RpcError("rpc.invalid_params");
          Object.defineProperty(next, operation.path.slice(1), {
            value: operation.value,
            writable: true,
            enumerable: true,
            configurable: true,
          });
        }
        this.config = readOutput(schema.config, next).value;
        const previous = this.connection.view?.games ?? [];
        this.setView({
          configRevision: next.revision,
          games: Object.keys(next.games).map((id) => {
            const game = id === "poe2" ? "poe2" : "poe1";
            return (
              previous.find((entry) => entry.game === game) ?? {
                game,
                sessions: [],
                filter: {
                  selection: "Unknown",
                  loaded: "Unknown",
                  observedOurSound: "Unknown",
                },
              }
            );
          }),
        });
        return null;
      }
      case "games.discover":
        return this.gameDiscovery;
      case "sounds.folders":
        return {
          active: "C:\\Old",
          folders: [
            {
              path: params.path ?? "D:\\Sounds",
              status: params.path === "relative" ? "unavailable" : "candidate",
            },
          ],
        };
      case "filters.inspect":
        if (params.game !== "poe1" && params.game !== "poe2")
          throw new RpcError("rpc.invalid_params", ["/game"]);
        {
          const filter = this.config.filters?.[params.game];
          const source = filter?.source;
          const path = String(params.path);
          const split = path.lastIndexOf("\\");
          const preview =
            params.coverage === true &&
            source?.kind === "local" &&
            filter?.bindings.length &&
            path.slice(0, split) ===
              this.config.games[params.game]?.myGamesPath &&
            /^[^/:\\]+\.filter$/i.test(path.slice(split + 1)) &&
            path.slice(split + 1).toLowerCase() !==
              filter.generatedName.toLowerCase();
          if (
            !source ||
            (!preview &&
              (source.kind === "template" ? "template" : source.path) !==
                params.path)
          )
            throw new RpcError("rpc.invalid_params", ["/path"]);
          return this.rules;
        }
      case "filters.generate":
        if (
          (params.game !== "poe1" && params.game !== "poe2") ||
          !this.config.filters?.[params.game]?.bindings.length
        )
          throw new RpcError("rpc.invalid_params", ["/filters"]);
        return null;
      case "ha.login":
        return this.loginError
          ? { error: this.loginError }
          : { reference: this.loginReference };
      case "discovery.scan":
        if (params.service === "all") {
          const servers = [
            ...this.servers.map((url) => ({
              service: "ha",
              name: "My home",
              url,
            })),
            ...this.wledServers.map((url) => ({
              service: "wled",
              name: "Desk controller",
              url,
            })),
            ...this.hueServers.map((url) => ({
              service: "hue",
              name: "Hue bridge",
              url,
            })),
          ];
          return {
            servers,
            urls: servers.map((item) => item.url),
            status: this.scanStatus ?? (servers.length ? "ok" : "empty"),
          };
        }
        return {
          urls:
            params.service === "wled"
              ? this.wledServers
              : params.service === "hue"
                ? this.hueServers
                : this.servers,
        };
      case "plugins.discover":
        return this.inventory;
      case "plugins.list": {
        const instant = (id: string, paramsSchema: object) => ({
          id,
          version: 1,
          paramsSchema,
          execution: "instant",
          supportsCancel: false,
          supportsRestore: false,
        });
        return [
          {
            ...haManifest,
            actions: [
              ...haManifest.actions,
              {
                ...instant("led_flash", ledSchema),
                execution: "effect",
                supportsCancel: true,
              },
              instant("miboxer_scene", sceneSchema),
              instant("miboxer_flash", flashSchema),
            ],
          },
          {
            id: "mqtt",
            name: "MQTT",
            version: "1.0.0",
            kind: "action",
            connection: "local_push",
            configSchema: mqttSchema,
            actions: [
              instant("publish", publishSchema),
              instant("miboxer_blink", blinkSchema),
            ],
          },
          {
            id: "wled",
            name: "WLED",
            version: "1.0.0",
            kind: "action",
            connection: "local_push",
            configSchema: wledSchema,
            actions: [
              {
                ...instant("led_flash", wledLedSchema),
                execution: "effect",
                supportsCancel: true,
              },
            ],
          },
        ];
      }
      case "runs.get":
        return this.trace.summary.runId === params.runId
          ? this.trace
          : baseTrace;
      case "pipeline.dryRun":
        return [
          { ...baseTrace, summary: { ...baseTrace.summary, mode: "DryRun" } },
        ];
      case "pipeline.testEvent":
      case "plugins.testAction": {
        if (
          this.connection.view?.summary.mode !== "Live" ||
          params.confirmed !== true
        )
          throw new RpcError("app.execution_suppressed");
        this.trace = {
          ...baseTrace,
          summary: {
            ...baseTrace.summary,
            mode: "TestEvent",
            runId: "run-test",
          },
        };
        return method === "pipeline.testEvent" ? [this.trace] : this.trace;
      }
      case "app.setMode":
        if (
          params.mode !== "Live" &&
          params.mode !== "Paused" &&
          params.mode !== "LogOnly"
        )
          throw new RpcError("rpc.invalid_params");
        this.setView({ summary: { state: "Healthy", mode: params.mode } });
        return null;
      case "problems.ack":
        this.setView({
          problems:
            this.connection.view?.problems.map((problem) =>
              problem.id === params.problemId
                ? { ...problem, acknowledgedAt: problem.lastSeen }
                : problem,
            ) ?? [],
        });
        return null;
      case "secrets.set":
        return { reference: "secret://targets/mock/v1" };
      default:
        return null;
    }
  }
}
