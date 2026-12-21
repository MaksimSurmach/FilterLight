import { useState } from "react";
import { RpcError } from "../api/contracts";
import type {
  AppView,
  ConfigDocument,
  PipelineConfig,
  TargetConfig,
} from "../generated/contracts";
import { useTranslate } from "../shared/language";
import { ErrorNotice, Field, pluginNames } from "../shared/ui";
import { useTask } from "../shared/useTask";
import {
  type ConfigActions,
  patchConfig,
  validateConfig,
} from "./configuration";

type Entry = PipelineConfig | TargetConfig;
export function copyOf<T extends Entry>(entry: T, entries: T[]): T {
  let n = 2;
  while (entries.some((item) => item.id === `${entry.id}-${n}`)) n++;
  return {
    ...entry,
    id: `${entry.id}-${n}`,
    name: `${entry.name.slice(0, 85)} copy ${n}`,
    enabled: false,
  };
}
function references(target: TargetConfig) {
  return [
    ...new Set(
      Object.values(target.secrets ?? {})
        .flatMap((value) =>
          typeof value === "string" ? [value] : Object.values(value ?? {}),
        )
        .filter((v): v is string => typeof v === "string"),
    ),
  ];
}
export function AutomationList({
  config,
  actions,
  kind,
  current,
  dirty,
  choose,
  duplicateTarget,
  view,
}: {
  config: ConfigDocument;
  actions: ConfigActions;
  kind: "targets" | "pipelines";
  current: string;
  dirty: boolean;
  choose: (id: string, config: ConfigDocument) => void;
  duplicateTarget?: (draft: TargetConfig) => void;
  view?: AppView;
}) {
  const tr = useTranslate();

  const task = useTask();
  const [query, setQuery] = useState("");
  const [pending, setPending] = useState<{
    entry: Entry;
    revision: number;
    operation: "Delete" | "Enable" | "Disable" | "Duplicate";
  }>();
  const [remaining, setRemaining] = useState<string[]>([]);
  const [failedRevision, setFailedRevision] = useState(false);
  const label = kind === "targets" ? "targets" : "pipelines";
  const items: Entry[] = config[kind];
  const busy =
    task.busy ||
    !actions.enabled ||
    !actions.can("config.patch") ||
    !actions.can("config.validate");
  const usage = (id: string) =>
    config.pipelines
      .filter((p) => p.actions.some((a) => a.target === id))
      .map((p) => p.name);
  const removeSecrets = async (refs: string[], latest: ConfigDocument) => {
    const kept = new Set(latest.targets.flatMap(references));
    const unused = refs.filter((ref) => !kept.has(ref));
    setRemaining(unused);
    for (const reference of unused) {
      await actions.client.call("secrets.delete", { reference });
      setRemaining((old) => old.filter((other) => other !== reference));
    }
  };
  async function commit(change: NonNullable<typeof pending>) {
    const { entry, revision, operation } = change;
    const deleting = operation === "Delete";
    const duplicate = operation === "Duplicate";
    if (revision !== config.revision)
      throw new RpcError("config.revision_conflict");
    if (duplicate && "plugin" in entry) {
      const target = copyOf(entry, config.targets);
      delete target.secrets;
      duplicateTarget?.(target);
      return;
    }
    const copy = copyOf(entry, items);
    const updated = duplicate
      ? [...items, copy]
      : deleting
        ? items.filter((item) => item.id !== entry.id)
        : items.map((item) =>
            item.id === entry.id
              ? { ...item, enabled: operation === "Enable" }
              : item,
          );
    await validateConfig(actions, { ...config, [kind]: updated });
    const latest = await patchConfig(actions, revision, [
      { op: "replace", path: `/${kind}`, value: updated },
    ]);
    choose(
      duplicate ? copy.id : deleting ? (latest[kind][0]?.id ?? "") : entry.id,
      latest,
    );
    if (deleting && "plugin" in entry)
      await removeSecrets(references(entry), latest);
    return deleting
      ? "Deleted."
      : duplicate
        ? "Disabled copy created."
        : "State updated.";
  }
  function apply(change: NonNullable<typeof pending>) {
    setPending(undefined);
    void task.run(async () => {
      try {
        return await commit(change);
      } catch (error) {
        if (
          error instanceof RpcError &&
          error.code === "config.revision_conflict"
        )
          setFailedRevision(true);
        throw error;
      }
    });
  }
  const rows = items
    .map((entry) => {
      if ("plugin" in entry)
        return { entry, summary: pluginNames[entry.plugin], result: "" };
      const run = view?.recentRuns
        .filter((r) => r.pipelineId === entry.id)
        .sort((a, b) => b.startedAt.localeCompare(a.startedAt))[0];
      return {
        entry,
        summary: [
          entry.trigger.game ?? "Both games",
          entry.trigger.type,
          ...(entry.trigger.name ?? []),
          ...entry.actions.map((a) => a.action),
        ].join(" · "),
        result: run?.outcome ?? run?.state ?? "No recent run",
      };
    })
    .filter((row) =>
      `${row.entry.name} ${row.summary}`
        .toLowerCase()
        .includes(query.trim().toLowerCase()),
    );
  const inUse =
    pending?.operation === "Delete" && kind === "targets"
      ? usage(pending.entry.id)
      : [];
  return (
    <div className="automation-list">
      <Field label={tr(`Search ${label}`)}>
        <input
          type="search"
          value={query}
          placeholder={
            kind === "targets"
              ? tr("Name or integration")
              : tr("Name, game, event or action")
          }
          onChange={(e) => setQuery(e.currentTarget.value)}
        />
      </Field>
      {rows.length === 0 && (
        <p>
          {tr("No matching")} {label}.
        </p>
      )}
      <ul>
        {rows.map(({ entry, summary, result }) => (
          <li key={entry.id} aria-label={entry.name}>
            <button
              type="button"
              aria-pressed={current === entry.id}
              disabled={task.busy}
              onClick={() => {
                setPending(undefined);
                choose(entry.id, config);
              }}
            >
              <strong>{entry.name}</strong>
              <small>{summary}</small>
              <small>
                {entry.enabled === false ? tr("Disabled") : tr("Enabled")}
                {result && ` · ${result}`}
              </small>
            </button>
            <div className="toolbar">
              {(
                [
                  entry.enabled === false ? "Enable" : "Disable",
                  "Duplicate",
                  "Delete",
                ] as const
              ).map((operation) => (
                <button
                  type="button"
                  key={operation}
                  disabled={
                    busy ||
                    failedRevision ||
                    remaining.length > 0 ||
                    (operation === "Delete" &&
                      "plugin" in entry &&
                      references(entry).length > 0 &&
                      !actions.can("secrets.delete"))
                  }
                  aria-label={tr(
                    `${operation} ${kind === "targets" ? "target" : "pipeline"}`,
                  )}
                  aria-description={entry.name}
                  onClick={() => {
                    const change = {
                      entry,
                      operation,
                      revision: config.revision,
                    };
                    if (operation === "Delete" || dirty) setPending(change);
                    else apply(change);
                  }}
                >
                  {tr(operation)}
                </button>
              ))}
            </div>
          </li>
        ))}
      </ul>
      {pending && (
        <fieldset aria-label={tr("Confirm change")} className="notice warning">
          <strong>
            {tr(pending.operation)} {pending.entry.name}?
          </strong>
          {dirty && <p>{tr("Unsaved edits will be discarded.")}</p>}
          {inUse.length ? (
            <p>
              {tr("Used by")} {inUse.join(", ")}
              {tr(
                ". Reassign or remove those actions before deleting this target.",
              )}
            </p>
          ) : (
            <button
              type="button"
              disabled={busy}
              onClick={() => apply(pending)}
            >
              {tr("Confirm")} {tr(pending.operation).toLocaleLowerCase()}
            </button>
          )}
          <button type="button" onClick={() => setPending(undefined)}>
            {tr("Cancel")}
          </button>
        </fieldset>
      )}
      <ErrorNotice error={task.error} />
      {failedRevision && (
        <button
          type="button"
          onClick={() =>
            void task.run(async () => {
              await actions.refresh();
              setFailedRevision(false);
              return "List refreshed. Review the current entries.";
            })
          }
        >
          {tr("Refresh list")}
        </button>
      )}
      {remaining.length > 0 && !task.busy && (
        <button
          type="button"
          onClick={() =>
            void task.run(async () => {
              await removeSecrets(remaining, await actions.refresh());
              return "Credential cleanup complete.";
            })
          }
        >
          {tr("Retry credential cleanup")}
        </button>
      )}
      {task.message && <p role="status">{task.message}</p>}
    </div>
  );
}
