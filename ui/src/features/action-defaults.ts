import type { Plugin } from "../generated/contracts";

const pluginActions = {
  webhook: { id: "post", params: {} },
  mqtt: {
    id: "publish",
    params: { topic: "filterlight/events", payload: "FilterLight test" },
  },
  "home-assistant": { id: "fire_event", params: { event: "filterlight_test" } },
} satisfies Record<Plugin, { id: string; params: Record<string, unknown> }>;

export function defaultAction(plugin: Plugin) {
  return pluginActions[plugin];
}

export function defaultParams(plugin: Plugin, action: string) {
  if (plugin === "home-assistant" && action === "call_service")
    return { domain: "light", service: "turn_on", entityId: "light.example" };
  const entry = defaultAction(plugin);
  return action === entry.id ? entry.params : {};
}
