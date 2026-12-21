import type { DiscoveredEntity, PipelineAction } from "../generated/contracts";

export function serviceDefaults(domain: string, service: string) {
  return domain === "automation" && service === "trigger"
    ? { domain, service, data: { skip_condition: false } }
    : { domain, service };
}

export function serviceParams({
  kind,
  entityId,
}: DiscoveredEntity): PipelineAction["params"] {
  return {
    ...serviceDefaults(kind, kind === "automation" ? "trigger" : "turn_on"),
    entityId,
  };
}
