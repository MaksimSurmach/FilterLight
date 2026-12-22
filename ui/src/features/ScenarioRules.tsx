import { useEffect, useRef, useState } from "react";
import type { AppView, ConfigDocument, Game } from "../generated/contracts";
import { useTranslate } from "../shared/language";
import { ErrorNotice, Field } from "../shared/ui";
import { useTask } from "../shared/useTask";
import type { ConfigActions } from "./configuration";
import { projectBindings, readCoverage } from "./scenario-coverage";

type Mode = "Item" | "Class" | "Appearance";
type Snapshot = {
  rules: ReturnType<typeof projectBindings>;
  digest: string;
  appearance: boolean;
};

export function ScenarioRules({
  config,
  game,
  view,
  actions,
  stale,
  select,
}: {
  config: ConfigDocument;
  game?: Game;
  view?: AppView;
  actions: ConfigActions;
  stale: boolean;
  select(names: string[]): void;
}) {
  const tr = useTranslate();
  const [snapshot, setSnapshot] = useState<Snapshot>();
  const [mode, setMode] = useState<Mode>("Item");
  const [query, setQuery] = useState("");
  const [excluded, setExcluded] = useState<string[]>([]);
  const task = useTask();
  const active = useRef(true);
  useEffect(() => {
    active.current = true;
    return () => {
      active.current = false;
    };
  }, []);
  if (!game)
    return (
      <p className="muted">{tr("Choose a game to inspect bound rules.")}</p>
    );
  const filter = config.filters?.[game];
  const path =
    filter?.source.kind === "template" ? "template" : filter?.source.path;
  if (!filter?.bindings.length || !path)
    return (
      <p className="muted">
        {tr(
          "Bind rules in game settings to select items, classes or appearances.",
        )}
      </p>
    );
  const observed = view?.games.find((v) => v.game === game)?.filter;
  const confirmed =
    observed?.selection === "Ours" && observed.loaded === "Ours";
  const rules = snapshot?.rules ?? [];
  const missing =
    filter.bindings.length !== new Set(rules.map((r) => r.id)).size;
  const truncated = rules.some(
    (r) => r.whole && r.branch.memberCount > r.branch.members.length,
  );
  const classes = [...new Set(rules.flatMap((r) => r.branch.classes))].sort();
  const looks = [
    ...new Set(
      rules.flatMap((r) => (r.branch.appearance ? [r.branch.appearance] : [])),
    ),
  ].sort();
  const options = mode === "Class" ? classes : looks;
  const matches = rules.filter(
    (r) =>
      !query ||
      (mode === "Class"
        ? r.branch.classes.includes(query)
        : mode === "Appearance"
          ? r.branch.appearance === query
          : [r.event, ...r.names].some((label) =>
              label.toLowerCase().includes(query.trim().toLowerCase()),
            )),
  );
  const matched = new Set(matches.map((r) => r.event));
  const selected = [...matched].filter((event) => !excluded.includes(event));
  // The core triggers by event name. Include every linked rule, even when only one matched the search.
  const affected = rules.filter((r) => matched.has(r.event));
  const disabled = stale || task.busy || !actions.can("filters.inspect");
  const inspect = (apply: boolean) =>
    void task.run(async () => {
      // The digest covers the complete source, even on a single page.
      if (apply && snapshot) {
        const check = await actions.client.call("filters.inspect", {
          game,
          path,
          coverage: true,
          coverageOffset: 0,
          ...(snapshot.appearance ? { includeAppearance: true } : {}),
        });
        if (!active.current) return;
        setSnapshot(undefined);
        if (check.sourceSha256 !== snapshot.digest)
          return tr(
            "The source changed or coverage is incomplete. Inspect again.",
          );
        select(selected);
        return;
      }
      const result = await readCoverage(
        actions.client,
        game,
        path,
        undefined,
        true,
        () => active.current,
      );
      if (!active.current) return;
      if (!result) {
        setSnapshot(undefined);
        return tr(
          "The source changed or coverage is incomplete. Inspect again.",
        );
      }
      setExcluded([]);
      setQuery("");
      setMode("Item");
      setSnapshot({
        rules: projectBindings(result.rows, filter.bindings),
        digest: result.digest,
        appearance: result.appearance,
      });
    });
  return (
    <div className="scenario-rules">
      <div className="toolbar">
        <strong>{filter.generatedName}</strong>
        <button
          type="button"
          disabled={disabled}
          onClick={() => inspect(false)}
        >
          {tr("Inspect bound rules")}
        </button>
      </div>
      <p className="muted">
        {tr(
          confirmed
            ? "Source preview only. Check the generated copy before enabling the scenario."
            : "FilterLight copy not confirmed. Check the game filter in Settings.",
        )}
      </p>
      <ErrorNotice error={task.error} />
      {task.message && <p role="status">{task.message}</p>}
      {snapshot && (
        <fieldset disabled={disabled} className="scenario-choices">
          <div className="toolbar">
            {(["Item", "Class", "Appearance"] as const).map((item) =>
              (item === "Class" && !classes.length) ||
              (item === "Appearance" && !looks.length) ? null : (
                <button
                  type="button"
                  key={item}
                  aria-pressed={mode === item}
                  onClick={() => {
                    setMode(item);
                    setExcluded([]);
                    setQuery("");
                  }}
                >
                  {tr(item)}
                </button>
              ),
            )}
          </div>
          {mode === "Item" ? (
            <Field label={tr("Search items")}>
              <input
                type="search"
                value={query}
                onChange={(e) => {
                  setExcluded([]);
                  setQuery(e.currentTarget.value);
                }}
              />
            </Field>
          ) : (
            <div className="toolbar">
              {options.map((option) => (
                <button
                  type="button"
                  key={option}
                  aria-pressed={option === query}
                  onClick={() => {
                    setExcluded([]);
                    setQuery(option === query ? "" : option);
                  }}
                >
                  {mode === "Class" ? option : <Appearance value={option} />}
                </button>
              ))}
            </div>
          )}
          {truncated && (
            <p role="status">
              {tr(
                "The source changed or coverage is incomplete. Inspect again.",
              )}
            </p>
          )}
          {missing && (
            <p role="status">
              {tr("Some bindings are missing. Review the filter in Settings.")}
            </p>
          )}
          {affected.length > 0 ? (
            <>
              <div className="scenario-preview">
                {affected.map(({ id, event, branch, names, whole }) => (
                  <label key={id}>
                    <input
                      type="checkbox"
                      checked={!excluded.includes(event)}
                      onChange={(e) =>
                        setExcluded(
                          e.currentTarget.checked
                            ? excluded.filter((x) => x !== event)
                            : [...excluded, event],
                        )
                      }
                    />
                    <span>
                      {whole && <small>{tr("Whole rule")} · </small>}
                      {names.join(", ") || branch.classes.join(", ")}{" "}
                      <small>
                        {" "}
                        ·{" "}
                        {tr("Line {line}").replace(
                          "{line}",
                          String(branch.line),
                        )}
                      </small>
                    </span>
                    <strong>{event}</strong>
                  </label>
                ))}
              </div>
              <p>
                {tr(
                  "Selection replaces the current event names. Shared names trigger for every linked rule.",
                )}
              </p>
              <div className="toolbar">
                <strong>
                  {tr("Matching events · {count}").replace(
                    "{count}",
                    String(selected.length),
                  )}
                </strong>
                <button
                  type="button"
                  disabled={missing || truncated || !selected.length}
                  onClick={() => inspect(true)}
                >
                  {tr("Use these events")}
                </button>
              </div>
            </>
          ) : (
            <p>{tr("No matching rules.")}</p>
          )}
        </fieldset>
      )}
    </div>
  );
}

function Appearance({ value }: { value: string }) {
  const tr = useTranslate();
  const [color, backgroundColor, borderColor] = value
    .split("/")
    .map((v) => (/^#[0-9a-f]{8}$/i.test(v) ? v : undefined));
  return (
    <>
      <span
        aria-hidden="true"
        className="scenario-swatch"
        style={{
          color,
          backgroundColor,
          borderColor: borderColor ?? "transparent",
        }}
      >
        Aa
      </span>
      <small>
        {[
          color && tr("Text {color}").replace("{color}", color),
          backgroundColor &&
            tr("Background {color}").replace("{color}", backgroundColor),
          borderColor && tr("Border {color}").replace("{color}", borderColor),
        ]
          .filter(Boolean)
          .join(" · ")}
      </small>
    </>
  );
}
