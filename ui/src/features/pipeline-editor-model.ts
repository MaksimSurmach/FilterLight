import pipelineSchema from "../../../schemas/config/pipeline-config.schema.json";
import { isRecord, RpcError, schema, strictValidator } from "../api/contracts";
import type {
  ConfigDocument,
  EventType,
  Game,
  PipelineConfig,
  PipelineStage,
  PluginManifest,
  TargetConfig,
} from "../generated/contracts";
import { gameNames } from "../shared/ui";
import { defaultAction } from "./action-defaults";

export const identifier = new RegExp(
  pipelineSchema.definitions.identifier.pattern,
);

export function readPipeline(value: unknown): PipelineConfig {
  const validator = strictValidator();
  if (!validator.isValid(schema.pipeline, value)) {
    throw new RpcError(
      "rpc.invalid_params",
      validator
        .validate(schema.pipeline, value)
        .violations.map(({ path }) => path),
    );
  }
  return value;
}

export type Rgb = [number, number, number];

export function isRgb(value: unknown): value is Rgb {
  return (
    Array.isArray(value) &&
    value.length === 3 &&
    value.every(
      (part: unknown) =>
        typeof part === "number" &&
        Number.isInteger(part) &&
        part >= 0 &&
        part <= 255,
    )
  );
}

export function isEventColorMap(value: unknown): value is Record<string, Rgb> {
  return (
    isRecord(value) &&
    Object.keys(value).length <= 32 &&
    Object.entries(value).every(
      ([name, rgb]) => identifier.test(name) && isRgb(rgb),
    )
  );
}

const events = [
  ["drop", "Item drop"],
  ["death", "Death"],
  ["zone_changed", "Zone changed"],
  ["game_started", "Game started"],
  ["game_exited", "Game exited"],
] as const satisfies readonly (readonly [EventType, string])[];

export const games: readonly Game[] = ["poe1", "poe2"];

export function eventsForGame(config: ConfigDocument, game: Game) {
  return [
    ...new Set([
      ...(config.filters?.[game]?.bindings.map(({ eventName }) => eventName) ??
        []),
      ...Object.keys(config.sounds?.[game] ?? {}),
    ]),
  ];
}

const exampleId = "drop-alert";

export function starter(config: ConfigDocument): PipelineConfig {
  const game =
    config.games.poe2?.enabled && !config.games.poe1?.enabled ? "poe2" : "poe1";
  const event = eventsForGame(config, game)[0];
  const target = config.targets.find(({ enabled }) => enabled !== false);
  const action = target ? defaultAction(target.plugin) : undefined;
  let id = exampleId;
  for (
    let suffix = 2;
    config.pipelines.some((pipeline) => pipeline.id === id);
    suffix++
  ) {
    id = `${exampleId}-${suffix}`;
  }
  return {
    id,
    name: "Drop alert",
    enabled: true,
    trigger: { game, type: "drop", name: event ? [event] : undefined },
    stages: [],
    actions:
      target && action
        ? [{ target: target.id, action: action.id, params: action.params }]
        : [],
  };
}

export function gameOptions() {
  return games.map((game) => ({ value: game, label: gameNames[game] }));
}

export function eventOptions() {
  return events.map(([value, label]) => ({ value, label }));
}

export type VisualStage = Exclude<PipelineStage["use"], "require_game_session">;

export const stageLabels: Record<VisualStage, string> = {
  condition: "If",
  coalesce: "Group events",
  throttle: "Throttle",
};

export function newStage(
  stages: PipelineStage[],
  use: VisualStage,
): PipelineStage {
  let stageId: string = use;
  for (
    let suffix = 2;
    stages.some((stage) => stage.stageId === stageId);
    suffix++
  ) {
    stageId = `${use}-${suffix}`;
  }
  const stage = { stageId, use };
  switch (use) {
    case "condition":
      return { ...stage, if: { "context.isTown": false } };
    case "coalesce":
      return { ...stage, windowMs: 250, edge: "leading" };
    case "throttle":
      return { ...stage, throttleMs: 1000 };
  }
}

export function actionIds(target: TargetConfig, manifests: PluginManifest[]) {
  const manifest = manifests.find(({ id }) => id === target.plugin);
  // Keep the existing default available when the transport cannot list plugins.
  return manifest
    ? (manifest.actions ?? []).map(({ id }) => id)
    : [defaultAction(target.plugin).id];
}

const actionLabels: Record<string, string> = {
  save_replay: "Save replay",
  switch_scene: "Switch scene",
  source_visibility: "Show or hide source",
  call_service: "Call service",
  fire_event: "Fire event",
  led_flash: "LED flash",
  miboxer_blink: "MiBoxer blink",
  miboxer_flash: "MiBoxer short flash",
  miboxer_scene: "MiBoxer Smart Life scene",
  post: "Webhook POST",
  publish: "MQTT publish",
};

export function actionLabel(id: string) {
  return actionLabels[id] ?? id;
}

export function moveEntry<T>(entries: T[], from: number, to: number) {
  const next = [...entries];
  const item = next.splice(from, 1)[0];
  next.splice(to, 0, item);
  return next;
}
