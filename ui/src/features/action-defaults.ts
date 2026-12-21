import type { Plugin } from "../generated/contracts";

const pluginActions = {
  obs: { id: "save_replay", params: {} },
  webhook: { id: "post", params: {} },
  mqtt: {
    id: "publish",
    params: { topic: "filterlight/events", payload: "FilterLight test" },
  },
  "home-assistant": { id: "fire_event", params: { event: "filterlight_test" } },
  wled: {
    id: "led_flash",
    params: {
      rgb: [255, 181, 46],
      brightness: 70,
      flashMs: 500,
      repeatCount: 2,
      restore: true,
    },
  },
} satisfies Record<Plugin, { id: string; params: Record<string, unknown> }>;

export function defaultAction(plugin: Plugin) {
  return pluginActions[plugin];
}

export function miBoxerAction(plugin: Plugin, action: string) {
  if (plugin === "home-assistant" && action === "miboxer_scene")
    return {
      name: "MiBoxer · Smart Life scene",
      label: "Smart Life scene entity",
      example: "scene.desk_strip_flash",
      hint: "This runs the entire scene and may use the Tuya cloud. Choose a Tap-to-Run scene that controls only your strip and sets its final state.",
      key: "entityId",
    };
  if (plugin === "home-assistant" && action === "miboxer_flash")
    return {
      name: "MiBoxer · Short flash",
      label: "Home Assistant light entity",
      example: "light.desk_strip",
      hint: "Choose a single light that supports native flash.",
      key: "entityId",
    };
  if (plugin === "mqtt" && action === "miboxer_blink")
    return {
      name: "MiBoxer · Blink",
      label: "Zigbee2MQTT device name",
      example: "desk_strip",
      hint: "Requires the default zigbee2mqtt base topic and a device with blink. A custom topic can leave the light unchanged even if accepted. Group names can blink multiple lights.",
      key: "device",
    };
}

export function defaultParams(plugin: Plugin, action: string) {
  if (plugin === "obs" && action === "source_visibility")
    return { scene: "", source: "", visible: true, holdMs: 1500 };
  if (plugin === "home-assistant" && action === "call_service")
    return { domain: "light", service: "turn_on", entityId: "light.example" };
  const entry = defaultAction(plugin);
  return action === entry.id ? entry.params : {};
}
