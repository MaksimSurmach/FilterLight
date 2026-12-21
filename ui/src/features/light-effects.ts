import ledSchema from "../../../schemas/plugins/home-assistant/led-flash.json";
import type { DiscoveredEntity, PipelineAction } from "../generated/contracts";

export const ledAction = "led_flash";
export const effectLimits = ledSchema.properties;

export const effectPresets = {
  chase: {
    name: "Chase",
    hint: "Moving WLED pair",
    level: true,
    repeat: false,
  },
  flash: { name: "Flash", hint: "Sharp flashes", level: true, repeat: true },
  breathe: { name: "Breathe", hint: "Smooth fades", level: true, repeat: true },
  steady: {
    name: "Steady",
    hint: "Hold a light level",
    level: true,
    repeat: false,
  },
  pulse: { name: "Pulse", hint: "On and off", level: false, repeat: true },
  toggle: {
    name: "Toggle",
    hint: "Reverse power",
    level: false,
    repeat: false,
  },
} as const;

export type EffectPreset = keyof typeof effectPresets;

export const effectColors = {
  Gold: "#ffb52e",
  Coral: "#ff5047",
  Violet: "#aa67ff",
  Blue: "#359cff",
  Mint: "#42efac",
  White: "#ffffff",
};

export function isPreset(value: unknown): value is EffectPreset {
  return typeof value === "string" && Object.hasOwn(effectPresets, value);
}

function toHex(value: unknown) {
  if (
    !Array.isArray(value) ||
    value.length !== 3 ||
    !value.every(
      (channel: unknown) =>
        typeof channel === "number" &&
        Number.isInteger(channel) &&
        channel >= 0 &&
        channel <= 255,
    )
  )
    return effectColors.Gold;
  return (
    "#" +
    value
      .map((channel: number) => channel.toString(16).padStart(2, "0"))
      .join("")
  );
}

export function effectSupport(item: DiscoveredEntity, preset: EffectPreset) {
  if (
    !item.available ||
    (item.kind !== "light" && item.kind !== "switch") ||
    !["ready", "color", "restore"].includes(item.reason)
  )
    return false;
  switch (preset) {
    case "chase":
      return false;
    case "pulse":
    case "toggle":
      return item.power === true;
    case "breathe":
      return item.transition === true && (item.brightness ?? item.color);
    case "flash":
    case "steady":
      return item.brightness ?? item.color;
  }
}

export function defaultEffect(item: DiscoveredEntity) {
  return effectSupport(item, "flash") ? "flash" : "pulse";
}

export function effectDraft(
  initial?: PipelineAction,
  selected?: DiscoveredEntity,
) {
  const params = initial?.params;
  const preset = isPreset(params?.preset)
    ? params.preset
    : selected
      ? defaultEffect(selected)
      : "flash";
  return {
    entityId:
      selected?.entityId ??
      (typeof params?.entityId === "string" ? params.entityId : ""),
    preset,
    speed: typeof params?.speed === "number" ? params.speed : 128,
    color: toHex(params?.rgb),
    useColor:
      selected?.color ??
      !(
        params &&
        typeof params.brightness === "number" &&
        params.rgb === undefined
      ),
    brightness: typeof params?.brightness === "number" ? params.brightness : 70,
    flashMs: typeof params?.flashMs === "number" ? params.flashMs : 500,
    repeatCount:
      typeof params?.repeatCount === "number"
        ? params.repeatCount
        : typeof params?.flashMs === "number"
          ? 1
          : 2,
    restore: selected?.restore ?? params?.restore !== false,
  };
}

export type EffectDraft = ReturnType<typeof effectDraft>;

export function effectCounts(draft: EffectDraft) {
  const { preset, flashMs } = draft;
  const repeatCount = effectPresets[preset].repeat ? draft.repeatCount : 1;
  const steps = preset === "breathe" ? 2 * repeatCount : 2 * repeatCount - 1;
  return { repeatCount, totalMs: steps * flashMs };
}

export function effectParams(
  draft: EffectDraft,
  wled: boolean,
  rgbByEvent?: unknown,
) {
  const { preset, entityId, color, useColor, brightness, flashMs, restore } =
    draft;
  const { repeatCount } = effectCounts(draft);
  const level = effectPresets[preset].level;
  const rgb =
    level && (useColor || wled)
      ? [1, 3, 5].map((offset) =>
          Number.parseInt(color.slice(offset, offset + 2), 16),
        )
      : undefined;
  return {
    ...(!wled && { entityId }),
    ...(preset !== "flash" && { preset }),
    ...(preset === "chase" && wled && { speed: draft.speed }),
    ...(rgb && { rgb }),
    ...(rgb && rgbByEvent !== undefined && { rgbByEvent }),
    ...(level && { brightness }),
    flashMs,
    repeatCount,
    restore,
  };
}

export function validEffect(
  draft: EffectDraft,
  wled: boolean,
  selected?: DiscoveredEntity,
) {
  const { entityId, preset, useColor, color } = draft;
  const level = effectPresets[preset].level;
  if (
    (preset === "chase" &&
      (!wled ||
        !Number.isInteger(draft.speed) ||
        draft.speed < 1 ||
        draft.speed > 255)) ||
    (!wled &&
      (!new RegExp(effectLimits.entityId.pattern).test(entityId) ||
        effectLimits.entityId.not.enum.includes(entityId) ||
        (level && entityId.startsWith("switch.")))) ||
    (level && (useColor || wled) && !/^#[0-9a-f]{6}$/i.test(color)) ||
    (selected && !effectSupport(selected, preset))
  )
    return false;
  const keys = [
    "flashMs",
    ...(level ? ["brightness" as const] : []),
    ...(effectPresets[preset].repeat ? ["repeatCount" as const] : []),
  ] as const;
  return keys.every(
    (key) =>
      Number.isInteger(draft[key]) &&
      draft[key] >= effectLimits[key].minimum &&
      draft[key] <= effectLimits[key].maximum,
  );
}
