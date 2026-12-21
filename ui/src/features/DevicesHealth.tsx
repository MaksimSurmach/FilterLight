import type {
  AppView,
  DiscoveredEntity,
  TargetConfig,
  WledCapabilities,
} from "../generated/contracts";
import { useTranslate } from "../shared/language";
import { Signal, timeLabel } from "../shared/ui";

export type Support =
  "Supported" | "Via Home Assistant" | "Unsupported" | "Unknown";

export interface Device {
  key: string;
  name: string;
  source: string;
  type: string;
  status: Support;
  effects: string[];
  target: TargetConfig;
  // Present on devices listed by a search. Saved connections use target health.
  listed?: { available: boolean; checkedAt: string };
  entity?: DiscoveredEntity;
  details?: string;
  scene?: string;
  wled?: WledCapabilities;
}

export interface DeviceHealth {
  state: string;
  checkedAt?: string;
}

export function connectionHealth(
  target: TargetConfig,
  targets: AppView["targets"],
): DeviceHealth {
  if (target.enabled === false) return { state: "Disabled" };
  const health = targets.find((item) => item.targetId === target.id)?.health;
  return { state: health?.state ?? "Unchecked", checkedAt: health?.checkedAt };
}

export function deviceHealth(
  { target, listed }: Pick<Device, "target" | "listed">,
  targets: AppView["targets"],
): DeviceHealth {
  const connection = connectionHealth(target, targets);
  if (!listed) return connection;
  // A connection that failed after the search makes the listed availability stale.
  const olderFailure =
    Date.parse(connection.checkedAt ?? "") < Date.parse(listed.checkedAt);
  if (["Unavailable", "Blocked"].includes(connection.state) && !olderFailure)
    return connection;
  return {
    state: listed.available ? "Available" : "Unavailable",
    checkedAt: listed.checkedAt,
  };
}

function tone(state: string) {
  switch (state) {
    case "Healthy":
    case "Available":
      return "good";
    case "Degraded":
      return "warning";
    case "Unavailable":
    case "Blocked":
      return "error";
    default:
      return "muted";
  }
}

export function HealthSignal({ state }: { state: string }) {
  const tr = useTranslate();
  return <Signal text={tr(state)} tone={tone(state)} />;
}

export function CheckTime({ iso }: { iso: string }) {
  const date = new Date(iso);
  const today = date.toDateString() === new Date().toDateString();
  return (
    <time dateTime={iso} title={date.toLocaleString()}>
      {today
        ? timeLabel(iso)
        : date.toLocaleString(undefined, {
            dateStyle: "short",
            timeStyle: "short",
          })}
    </time>
  );
}
