import ledSchema from "../../../schemas/plugins/home-assistant/led-flash.json";
import { isRecord, RpcError } from "../api/contracts";
import type {
  ConfigDocument,
  Game,
  PipelineAction,
  PipelineConfig,
} from "../generated/contracts";
import { parseJson, textValue } from "../shared/ui";
import {
  identifier,
  isEventColorMap,
  isRgb,
  readPipeline,
} from "./pipeline-editor-model";

const profileFormat = "filterlight-profile";
export const profilePipelineLimit = 32;
const targetLimit = 128;
// Leave room in a 64 KiB RPC for the envelope and local mappings.
export const profileJsonLimit = 48 * 1024;
const depthLimit = 32;

export interface TargetSlot {
  slot: string;
  plugin: string;
}

export interface PipelineProfile {
  format: typeof profileFormat;
  version: 1;
  name: string;
  targets: TargetSlot[];
  pipelines: PipelineConfig[];
}

function invalid(path: string): never {
  throw new RpcError("rpc.invalid_params", [path]);
}

const privateText = [
  /@[^\s@.]+\.[^\s@]+/,
  /(?:^|[\s[])(?:[\da-f]{0,4}:){2,}[\da-f:]{0,39}(?=$|[\s\]])/i,
  /\b[a-z0-9-]+\.(?:local|lan|home|internal|com|net|org|io|site)\b/i,
  /\b[a-z][a-z0-9+.-]*:\/\//i,
  /(?:^|\s)[a-z]:[\\/]|\\\\/i,
  /\b(?:\d{1,3}\.){3}\d{1,3}\b/,
  /\b(?:authorization\s*:|(?:password|api[-_ ]?key|token)\s*=|bearer\s+\S+)/i,
  /\beyJ[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+\b/,
  /\b(?:gh[pousr]_|github_pat_|sk-|xox[baprs]-)[A-Za-z0-9_-]{16,}/,
];

function checkProfileText(value: unknown, depth: number) {
  if (depth > depthLimit) invalid("/");
  if (
    typeof value === "string" &&
    privateText.some((pattern) => pattern.test(value))
  ) {
    throw new RpcError("ui.profile_private_text");
  }
  if (Array.isArray(value)) {
    for (const child of value) checkProfileText(child, depth + 1);
  } else if (isRecord(value)) {
    for (const [key, child] of Object.entries(value)) {
      checkProfileText(key, depth + 1);
      checkProfileText(child, depth + 1);
    }
  }
}

function validName(value: unknown): value is string {
  return (
    typeof value === "string" && value.trim().length > 0 && value.length <= 100
  );
}

const ledLimits = ledSchema.properties;
const ledNumbers = ["brightness", "flashMs", "repeatCount"] as const;
const ledPresets: readonly unknown[] = ledLimits.preset.enum;

// Only effect settings with closed value shapes are portable. Other action fields
// can contain device identifiers, custom payloads, endpoints or embedded secrets.
function portableParams(plugin: string, action: PipelineAction) {
  const { params } = action;
  const portable: PipelineAction["params"] = {};
  if (
    (plugin === "home-assistant" || plugin === "wled") &&
    action.action === "led_flash"
  ) {
    if (plugin === "wled" && params.preset === "chase") {
      portable.preset = "chase";
      if (
        typeof params.speed === "number" &&
        Number.isInteger(params.speed) &&
        params.speed >= 1 &&
        params.speed <= 255
      )
        portable.speed = params.speed;
    }
    if (ledPresets.includes(params.preset)) portable.preset = params.preset;
    if (isRgb(params.rgb)) portable.rgb = params.rgb;
    if (isEventColorMap(params.rgbByEvent))
      portable.rgbByEvent = params.rgbByEvent;
    if (typeof params.restore === "boolean") portable.restore = params.restore;
    for (const key of ledNumbers) {
      const { minimum, maximum } = ledLimits[key];
      const value = params[key];
      if (
        typeof value === "number" &&
        Number.isInteger(value) &&
        value >= minimum &&
        value <= maximum
      )
        portable[key] = value;
    }
  }
  if (plugin === "mqtt" && action.action === "publish") {
    if (params.qos === 0 || params.qos === 1) portable.qos = params.qos;
    if (typeof params.retain === "boolean") portable.retain = params.retain;
  }
  return portable;
}

export function readProfile(text: string): PipelineProfile {
  if (
    text.length > profileJsonLimit ||
    new TextEncoder().encode(text).length > profileJsonLimit
  )
    throw new RpcError("rpc.request_too_large");
  const value = parseJson(text);
  checkProfileText(value, 0);
  if (
    !isRecord(value) ||
    Object.keys(value).length !== 5 ||
    value.format !== profileFormat ||
    value.version !== 1
  )
    invalid("/");
  if (!validName(value.name)) invalid("/name");
  if (
    !Array.isArray(value.targets) ||
    !value.targets.length ||
    value.targets.length > targetLimit
  )
    invalid("/targets");
  if (
    !Array.isArray(value.pipelines) ||
    !value.pipelines.length ||
    value.pipelines.length > profilePipelineLimit
  )
    invalid("/pipelines");
  const targets = new Map<string, TargetSlot>();
  value.targets.forEach((value: unknown, index) => {
    if (
      !isRecord(value) ||
      Object.keys(value).length !== 2 ||
      typeof value.slot !== "string" ||
      !/^target-[1-9]\d{0,2}$/.test(value.slot) ||
      typeof value.plugin !== "string" ||
      !identifier.test(value.plugin) ||
      targets.has(value.slot)
    )
      invalid(`/targets/${index}`);
    targets.set(value.slot, { slot: value.slot, plugin: value.plugin });
  });
  const ids = new Set<string>();
  const used = new Set<string>();
  const pipelines = value.pipelines.map((raw: unknown, index) => {
    const pipeline = readPipeline(raw);
    if (ids.has(pipeline.id)) invalid(`/pipelines/${index}/id`);
    ids.add(pipeline.id);
    pipeline.actions.forEach((action, actionIndex) => {
      const target = targets.get(action.target);
      if (!target) invalid(`/pipelines/${index}/actions/${actionIndex}/target`);
      if (
        Object.keys(portableParams(target.plugin, action)).length !==
        Object.keys(action.params).length
      ) {
        invalid(`/pipelines/${index}/actions/${actionIndex}/params`);
      }
      used.add(target.slot);
    });
    return pipeline;
  });
  if (used.size !== targets.size) invalid("/targets");
  return {
    format: profileFormat,
    version: 1,
    name: value.name,
    targets: [...targets.values()],
    pipelines,
  };
}

export function exportProfile(
  name: string,
  pipelines: PipelineConfig[],
  config: ConfigDocument,
) {
  const slots = new Map<string, TargetSlot>();
  const profile: PipelineProfile = {
    format: profileFormat,
    version: 1,
    name: name.trim(),
    targets: [],
    pipelines: pipelines.map((pipeline, index) => ({
      id: `pipeline-${index + 1}`,
      name: pipeline.name,
      priority: pipeline.priority,
      trigger: pipeline.trigger,
      branchIf: pipeline.branchIf,
      stages: pipeline.stages.map((stage, index) => ({
        ...stage,
        stageId: `stage-${index + 1}`,
      })),
      actions: pipeline.actions.map((action) => {
        let slot = slots.get(action.target);
        if (!slot) {
          const target = config.targets.find(({ id }) => id === action.target);
          if (!target)
            throw new RpcError("rpc.invalid_params", [
              `/pipelines/${index}/actions`,
            ]);
          slot = { slot: `target-${slots.size + 1}`, plugin: target.plugin };
          slots.set(action.target, slot);
        }
        return {
          target: slot.slot,
          action: action.action,
          onElse: action.onElse,
          durationMs: action.durationMs,
          params: portableParams(slot.plugin, action),
        };
      }),
    })),
  };
  profile.targets = [...slots.values()];
  const code = textValue(profile);
  readProfile(code);
  return code;
}

export function lootColorProfile(game: Game, plugin: string): PipelineProfile {
  const rgbByEvent = {
    currency: [255, 181, 46],
    unique: [170, 103, 255],
    valuable: [53, 206, 255],
  };
  return {
    format: profileFormat,
    version: 1,
    name: "Loot light colors",
    targets: [{ slot: "target-1", plugin }],
    pipelines: [
      {
        id: "loot-light-colors",
        name: "Loot light colors",
        trigger: { game, type: "drop", name: Object.keys(rgbByEvent) },
        stages: [],
        actions: [
          {
            target: "target-1",
            action: "led_flash",
            params: {
              rgbByEvent,
              rgb: rgbByEvent.currency,
              brightness: 70,
              flashMs: 500,
              repeatCount: 2,
              restore: true,
            },
          },
        ],
      },
    ],
  };
}

export function importedPipelines(
  profile: PipelineProfile,
  current: PipelineConfig[],
  mapAction: (action: PipelineAction, index: string) => PipelineAction,
) {
  const used = new Set(current.map(({ id }) => id));
  return profile.pipelines.map((pipeline, index): PipelineConfig => {
    let id = pipeline.id;
    for (let suffix = 2; used.has(id); suffix++)
      id = `${pipeline.id}-${suffix}`;
    used.add(id);
    return {
      ...pipeline,
      id,
      enabled: false,
      actions: pipeline.actions.map((action, actionIndex) =>
        mapAction(action, `${index}-${actionIndex}`),
      ),
    };
  });
}
