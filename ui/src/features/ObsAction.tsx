import { useId, useState } from "react";
import type { ObsScene, PipelineAction } from "../generated/contracts";
import { useTranslate } from "../shared/language";
import { ErrorNotice, Field } from "../shared/ui";
import { useTask } from "../shared/useTask";
import type { ConfigActions } from "./configuration";

type Params = PipelineAction["params"];
function validName(value: unknown) {
  return (
    typeof value === "string" &&
    value.trim().length > 0 &&
    Array.from(value).length <= 96 &&
    !Array.from(value).some(
      (c) => c.charCodeAt(0) < 32 || c.charCodeAt(0) === 127,
    )
  );
}
export function readyObs(action: string, params: Params) {
  if (action === "save_replay") return true;
  if (!validName(params.scene)) return false;
  if (action === "switch_scene") return true;
  return (
    action === "source_visibility" &&
    validName(params.source) &&
    typeof params.visible === "boolean" &&
    typeof params.holdMs === "number" &&
    Number.isInteger(params.holdMs) &&
    params.holdMs >= 250 &&
    params.holdMs <= 10000
  );
}
export function ObsAction({
  actions,
  targetId,
  revision,
  action,
  params,
  change,
}: {
  actions: ConfigActions;
  targetId: string;
  revision: number;
  action: string;
  params: Params;
  change: (p: Params) => void;
}) {
  const tr = useTranslate();

  const [scenes, setScenes] = useState<ObsScene[]>();
  const id = useId();
  const task = useTask();
  const scene = typeof params.scene === "string" ? params.scene : "";
  const sources = scenes?.find((item) => item.name === scene)?.sources ?? [];
  if (action === "save_replay")
    return (
      <p>
        {tr(
          "Enable Replay Buffer in OBS output settings, then start the buffer. This action saves the current replay to disk.",
        )}
      </p>
    );
  return (
    <div className="stack">
      <button
        type="button"
        disabled={task.busy || !actions.can("plugins.discover")}
        onClick={() =>
          void task.run(async () => {
            setScenes(undefined);
            const inventory = await actions.client.call("plugins.discover", {
              targetId,
              revision,
            });
            setScenes(inventory.obsScenes ?? []);
            if (inventory.truncated)
              return "Partial list. Enter the exact name if a scene or source is missing.";
            return inventory.obsScenes?.length
              ? "Choose a scene or type its exact name."
              : "No scenes returned. Check OBS and enter names manually.";
          })
        }
      >
        {task.busy ? tr("Reading scenes…") : tr("Find OBS scenes")}
      </button>
      <ErrorNotice error={task.error} />
      {task.message && <p role="status">{task.message}</p>}
      <Field label={tr("OBS scene")}>
        <input
          list={id}
          value={scene}
          spellCheck={false}
          onChange={(event) =>
            change({
              ...params,
              scene: event.currentTarget.value,
              ...(action === "source_visibility" && { source: "" }),
            })
          }
        />
      </Field>
      <datalist id={id}>
        {scenes?.map((item) => (
          <option key={item.name} value={item.name} />
        ))}
      </datalist>
      {action === "source_visibility" ? (
        <>
          <Field label={tr("OBS source")}>
            <input
              list={`${id}-sources`}
              value={typeof params.source === "string" ? params.source : ""}
              spellCheck={false}
              onChange={(event) =>
                change({ ...params, source: event.currentTarget.value })
              }
            />
          </Field>
          <datalist id={`${id}-sources`}>
            {sources.map((name) => (
              <option key={name} value={name} />
            ))}
          </datalist>
          <Field label={tr("Visibility change")}>
            <select
              value={params.visible === false ? "hide" : "show"}
              onChange={(event) =>
                change({
                  ...params,
                  visible: event.currentTarget.value === "show",
                })
              }
            >
              <option value="show">{tr("Show")}</option>
              <option value="hide">{tr("Hide")}</option>
            </select>
          </Field>
          <Field label={tr("Hold duration (ms)")}>
            <input
              type="number"
              min={250}
              max={10000}
              value={typeof params.holdMs === "number" ? params.holdMs : ""}
              onChange={(event) =>
                change({
                  ...params,
                  holdMs:
                    event.currentTarget.value === ""
                      ? undefined
                      : event.currentTarget.valueAsNumber,
                })
              }
            />
          </Field>
          <small>
            {tr(
              "Restore the previous visibility after 250–10,000 ms unless the source was changed manually.",
            )}
          </small>
        </>
      ) : (
        <p>{tr("The selected scene stays live until you change it in OBS.")}</p>
      )}
    </div>
  );
}
