import { useState } from "react";
import type { FilterInspection } from "../api/contracts";
import type {
  ConfigDocument,
  CoverageBranch,
  FilterBinding,
  FilterConfig,
  Game,
  GameConfig,
} from "../generated/contracts";
import { ErrorNotice, Field, gameNames, Panel } from "../shared/ui";
import { useTask } from "../shared/useTask";
import {
  type ConfigActions,
  patchConfig,
  validateConfig,
} from "./configuration";

import { reviewBindings, type BindingReview } from "./CoverageWizard";
import { GameFinder, type GameChoice } from "./GameFinder";
import { PatchSuggestions } from "./PatchSuggestions";

type Props = {
  actions: ConfigActions;
  config: ConfigDocument;
  generatedCopies: Readonly<Partial<Record<Game, string>>>;
  onGenerated(game: Game, copy: string): void;
  openTargets(): void;
  openLighting(): void;
  openPipelines(): void;
  close(): void;
};

const defaultCopy = "FilterLight.filter";
const defaultFilter: FilterConfig = {
  source: { kind: "local", path: "" },
  generatedName: defaultCopy,
  bindings: [],
};

function writeSetup(
  base: ConfigDocument,
  game: Game,
  settings: GameConfig,
  filter: FilterConfig,
) {
  return {
    ...base,
    games: { ...base.games, [game]: settings },
    filters: { ...base.filters, [game]: filter },
  };
}

export function Setup({
  actions,
  config,
  generatedCopies,
  onGenerated,
  openTargets,
  openLighting,
  openPipelines,
  close,
}: Props) {
  const [base, setBase] = useState(config);
  const [game, setGame] = useState<Game>(
    config.games.poe1 || !config.games.poe2 ? "poe1" : "poe2",
  );
  const [paths, setPaths] = useState<GameConfig>(
    config.games[game] ?? { enabled: true },
  );
  const [filter, setFilter] = useState<FilterConfig>(
    config.filters?.[game] ?? defaultFilter,
  );
  const [inspection, setInspection] = useState<FilterInspection>();
  const [previous, setPrevious] = useState<
    Partial<Record<Game, FilterBinding[]>>
  >({});
  const [review, setReview] = useState<BindingReview[]>();
  const matches = review?.filter((row) => !row.issue).map((row) => row.binding);
  const [reuse, setReuse] = useState(false);
  const prior = previous[game] ?? base.filters?.[game]?.bindings ?? [];
  const [soundOptions, setSoundOptions] = useState(config.sounds);
  const previousEvents = [
    ...new Set(prior.map((binding) => binding.eventName)),
  ];
  const [resetApproved, setResetApproved] = useState(false);
  const savedFilter = base.filters?.[game];
  const resetting =
    !!savedFilter?.bindings.length &&
    (savedFilter.source.kind !== filter.source.kind ||
      savedFilter.source.path !== filter.source.path);
  const preview =
    resetting &&
    savedFilter?.source.kind === "local" &&
    filter.source.kind === "local" &&
    paths.myGamesPath === base.games[game]?.myGamesPath;
  const needsApproval = resetting && !resetApproved;
  const task = useTask();
  const canWrite =
    actions.can("config.patch") && actions.can("config.validate");
  const stale = base.revision !== config.revision;
  const busy = task.busy || !actions.enabled;
  const copy = JSON.stringify([
    paths.myGamesPath,
    filter.source.kind,
    filter.source.path,
    filter.generatedName,
    filter.bindings.map(({ blockId, eventName }) => [blockId, eventName]),
  ]);
  const generated = generatedCopies[game] === copy;
  const ready = !stale && filter.bindings.length > 0 && generated;
  const path =
    filter.source.kind === "template" ? "template" : (filter.source.path ?? "");

  function selectGame(selected: Game) {
    setReview(undefined);
    setReuse(false);
    setGame(selected);
    setPaths(base.games[selected] ?? { enabled: true });
    setFilter(base.filters?.[selected] ?? defaultFilter);
    setInspection(undefined);
    setResetApproved(false);
  }

  function changeSource(
    selected: Game,
    current: FilterConfig,
    source: FilterConfig["source"],
  ) {
    setReview(undefined);
    setReuse(false);
    const original = base.filters?.[selected];
    const bindings =
      original?.source.kind === source.kind &&
      original.source.path === source.path
        ? original.bindings
        : [];
    setFilter({ ...current, source, bindings });
    setInspection(undefined);
    setResetApproved(false);
  }

  function applyPaths(choice: GameChoice) {
    setReview(undefined);
    setReuse(false);
    const previous = choice.game === game ? paths : base.games[choice.game];
    const current =
      choice.game === game
        ? filter
        : (base.filters?.[choice.game] ?? defaultFilter);
    setGame(choice.game);
    setPaths({
      enabled: previous?.enabled ?? true,
      installPath: choice.installPath || previous?.installPath,
      myGamesPath: choice.myGamesPath || previous?.myGamesPath,
      logPath:
        choice.installPath && choice.installPath !== previous?.installPath
          ? undefined
          : previous?.logPath,
      iniPath:
        choice.myGamesPath && choice.myGamesPath !== previous?.myGamesPath
          ? undefined
          : previous?.iniPath,
    });
    if (choice.filterPath === current.source.path || !choice.myGamesPath)
      setFilter(current);
    else
      changeSource(choice.game, current, {
        kind: "local",
        path: choice.filterPath,
      });
    setInspection(undefined);
    setResetApproved(false);
  }

  function editFilter(next: FilterConfig) {
    setFilter(next);
  }

  async function save(nextFilter: FilterConfig) {
    const next = {
      ...writeSetup(base, game, paths, nextFilter),
      ...(soundOptions && { sounds: soundOptions }),
    };
    await validateConfig(actions, next);
    const saved = await patchConfig(actions, base.revision, [
      { op: "add", path: "/games", value: next.games },
      { op: "add", path: "/filters", value: next.filters },
      ...(soundOptions
        ? [{ op: "add" as const, path: "/sounds", value: soundOptions }]
        : []),
    ]);
    setBase(saved);
  }

  function addBindings(bindings: FilterBinding[]) {
    const changed = new Set(bindings.map((item) => item.blockId));
    editFilter({
      ...filter,
      bindings: [
        ...filter.bindings.filter((entry) => !changed.has(entry.blockId)),
        ...bindings,
      ],
    });
  }

  async function compareBindings() {
    setReuse(false);
    async function read(selected: string, expected?: string) {
      const rows: CoverageBranch[] = [];
      let offset = 0;
      let digest = expected;
      for (let count = 0; count < 64; count++) {
        const current = await actions.client.call("filters.inspect", {
          game,
          path: selected,
          coverage: true,
          coverageOffset: offset,
        });
        digest ??= current.sourceSha256;
        if (!digest || current.sourceSha256 !== digest || !current.coverage)
          return undefined;
        rows.push(...current.coverage);
        if (current.nextCoverageOffset === undefined) return rows;
        if (current.nextCoverageOffset <= offset) break;
        offset = current.nextCoverageOffset;
      }
      return undefined;
    }
    const rows = await read(path, inspection?.sourceSha256);
    if (!rows)
      return "The source changed or the comparison limit was reached. Inspect again or select rules manually.";
    let original: CoverageBranch[] = [];
    if (preview && savedFilter.source.path) {
      // The former file supplies display hints only. It may have been removed.
      const previousRows = await read(savedFilter.source.path).catch(
        () => undefined,
      );
      if (!previousRows) {
        setReview(reviewBindings(prior, rows, [], soundOptions?.[game]));
        return "The previous filter could not be read. Review the saved identifiers against the new source.";
      }
      original = previousRows;
    }
    setReview(reviewBindings(prior, rows, original, soundOptions?.[game]));
    return "Comparison complete. Review the matching rules before reusing them.";
  }

  return (
    <>
      <ErrorNotice error={task.error} />
      <GameFinder
        actions={actions}
        disabled={busy || stale}
        applyPaths={applyPaths}
      />
      {actions.can("plugins.discover") && (
        <Panel title="Home Assistant & MiBoxer">
          <div className="event-controls">
            <p>
              Find Home Assistant, connect your account and check which lights
              support color, flash and restoration. You can do this before
              choosing a game.
            </p>
            <button type="button" className="outline" onClick={openLighting}>
              Set up lights
            </button>
          </div>
        </Panel>
      )}
      {task.message && (
        <p className="feedback" role="status">
          {task.message}
        </p>
      )}
      {(stale || task.error?.code === "config.revision_conflict") && (
        <div className="notice warning" role="alert">
          <span>
            Setup changed in another session. Refresh, then review the paths and
            bindings before saving.
          </span>
          <button
            type="button"
            disabled={busy}
            onClick={() =>
              void task.run(async () => {
                const refreshed = await actions.refresh();
                setBase(refreshed);
                setSoundOptions(refreshed.sounds);
                setInspection(undefined);
                setResetApproved(false);
                return "Revision refreshed. Review your edits before continuing.";
              })
            }
          >
            Refresh revision
          </button>
        </div>
      )}
      <Panel
        title="Game paths"
        tools={
          <button type="button" onClick={close}>
            Back to status
          </button>
        }
      >
        <div className="form-grid">
          <Field label="Game">
            <select
              value={game}
              disabled={busy}
              onChange={(event) =>
                selectGame(
                  event.currentTarget.value === "poe2" ? "poe2" : "poe1",
                )
              }
            >
              {Object.entries(gameNames).map(([id, name]) => (
                <option key={id} value={id}>
                  {name}
                </option>
              ))}
            </select>
          </Field>
          <Field label="Game installation folder">
            <input
              spellCheck={false}
              value={paths.installPath ?? ""}
              placeholder="C:\Games\Path of Exile"
              disabled={busy}
              onChange={(event) =>
                setPaths({
                  ...paths,
                  installPath: event.currentTarget.value || undefined,
                })
              }
            />
          </Field>
          <Field label="My Games folder">
            <input
              spellCheck={false}
              value={paths.myGamesPath ?? ""}
              placeholder="C:\Users\…\Documents\My Games\Path of Exile"
              disabled={busy}
              onChange={(event) =>
                setPaths({
                  ...paths,
                  myGamesPath: event.currentTarget.value || undefined,
                })
              }
            />
          </Field>
          <Field label="Client log path (optional)">
            <input
              spellCheck={false}
              value={paths.logPath ?? ""}
              disabled={busy}
              onChange={(event) =>
                setPaths({
                  ...paths,
                  logPath: event.currentTarget.value || undefined,
                })
              }
            />
          </Field>
          <Field label="Game settings INI path (optional)">
            <input
              spellCheck={false}
              value={paths.iniPath ?? ""}
              disabled={busy}
              onChange={(event) =>
                setPaths({
                  ...paths,
                  iniPath: event.currentTarget.value || undefined,
                })
              }
            />
          </Field>
        </div>
      </Panel>
      <Panel title="Item filter">
        <div className="form-grid">
          <Field label="Source">
            <select
              value={filter.source.kind}
              disabled={busy}
              onChange={(event) => {
                changeSource(
                  game,
                  filter,
                  event.currentTarget.value === "template"
                    ? { kind: "template" }
                    : { kind: "local", path: "" },
                );
              }}
            >
              <option value="local">Use a local filter</option>
              <option value="template">Use the FilterLight template</option>
            </select>
          </Field>
          {filter.source.kind === "local" && (
            <Field label="Original filter path">
              <input
                spellCheck={false}
                value={filter.source.path ?? ""}
                placeholder="C:\Users\…\My Games\Path of Exile\MyFilter.filter"
                disabled={busy}
                onChange={(event) => {
                  changeSource(game, filter, {
                    kind: "local",
                    path: event.currentTarget.value,
                  });
                }}
              />
            </Field>
          )}
          <Field label="Generated file name">
            <input
              spellCheck={false}
              value={filter.generatedName}
              disabled={busy}
              onChange={(event) =>
                editFilter({
                  ...filter,
                  generatedName: event.currentTarget.value,
                })
              }
            />
          </Field>
        </div>
        <div className="event-controls">
          <label>
            <input
              type="checkbox"
              checked={filter.regeneration === "automatic"}
              disabled={busy}
              onChange={(event) =>
                editFilter({
                  ...filter,
                  regeneration: event.currentTarget.checked
                    ? "automatic"
                    : "notify",
                })
              }
            />{" "}
            Automatically rebuild this copy
          </label>
          <p>
            After the first publication, rebuild only when every rule matches
            exactly. Reload the filter in the game after recovery. An edited
            copy needs a new output name.
          </p>
          {Object.entries(soundOptions?.[game] ?? {}).map(([name, option]) => (
            <label key={name}>
              <input
                type="checkbox"
                checked={option.restoreMissing !== false}
                disabled={busy}
                onChange={(event) =>
                  setSoundOptions({
                    ...soundOptions,
                    [game]: {
                      ...soundOptions?.[game],
                      [name]: {
                        ...option,
                        restoreMissing: event.currentTarget.checked,
                      },
                    },
                  })
                }
              />{" "}
              Repair missing or damaged {name} audio from its verified backup
            </label>
          ))}
        </div>
        {resetting && (
          <label className="event-controls">
            <span>
              <input
                type="checkbox"
                checked={resetApproved}
                disabled={busy}
                onChange={(event) =>
                  setResetApproved(event.currentTarget.checked)
                }
              />{" "}
              {preview
                ? "Inspect this local filter before replacing the saved bindings. Your settings stay unchanged until you generate the copy."
                : "Replace the saved bindings only after reviewing the new source. Automatic recovery can reuse exact matches."}
            </span>
          </label>
        )}
        <div className="panel-footer">
          <button
            className="outline"
            type="button"
            disabled={
              busy ||
              stale ||
              !canWrite ||
              !path ||
              needsApproval ||
              !paths.installPath ||
              !paths.myGamesPath ||
              !actions.can("filters.inspect")
            }
            onClick={() =>
              void task.run(async () => {
                setInspection(undefined);
                setReview(undefined);
                setReuse(false);
                if (resetting && savedFilter)
                  setPrevious((old) => ({
                    ...old,
                    [game]: savedFilter.bindings,
                  }));
                if (preview) setFilter({ ...filter, bindings: [] });
                else
                  await save(
                    resetting && savedFilter
                      ? { ...filter, bindings: savedFilter.bindings }
                      : filter,
                  );
                const result = await actions.client.call("filters.inspect", {
                  game,
                  path,
                  coverage: true,
                });
                setInspection(result);
                return result.coverage?.length ||
                  result.nextBlockOffset ||
                  result.suggestions?.length ||
                  result.blocks.some((block) => block.bindable)
                  ? "Filter inspected. Bind a rule to an event name."
                  : "This filter has no rules that FilterLight can bind.";
              })
            }
          >
            {preview
              ? "Preview filter switch"
              : "Save paths and inspect filter"}
          </button>
        </div>
      </Panel>
      <Panel title="Event bindings">
        {inspection?.coverage && prior.length > 0 && (
          <div className="panel-body">
            <h3>Previous lighting rules</h3>
            <p>{previousEvents.join(", ")}</p>
            {matches === undefined ? (
              <button
                type="button"
                className="outline"
                disabled={busy || stale}
                onClick={() => void task.run(compareBindings)}
              >
                Compare with previous filter
              </button>
            ) : (
              <>
                <p>
                  {matches.length} of {prior.length} exact rule matches. Select
                  changed or hidden branches manually where available.
                </p>
                <ul className="sub-list">
                  {review?.map(({ binding, detail, issue }) => (
                    <li key={binding.blockId}>
                      <span>
                        <strong>{binding.eventName}</strong> · {detail}
                      </span>
                      <span className={issue ? "coverage-risk" : "muted"}>
                        {issue ?? "Exact match"}
                      </span>
                    </li>
                  ))}
                </ul>
                {matches.length < prior.length && (
                  <p>
                    Needs review:{" "}
                    {prior
                      .filter((binding) => !matches.includes(binding))
                      .map(({ eventName }) => eventName)
                      .join(", ")}
                  </p>
                )}
                {matches.length > 0 && (
                  <>
                    <label>
                      <input
                        type="checkbox"
                        checked={reuse}
                        disabled={busy}
                        onChange={(event) =>
                          setReuse(event.currentTarget.checked)
                        }
                      />{" "}
                      Reuse these exact bindings. Built-in or missing alerts may
                      use the whistle. Earlier rules can still affect delivery.
                    </label>
                    <button
                      type="button"
                      className="outline"
                      disabled={!reuse || busy || stale}
                      onClick={() => {
                        addBindings(matches);
                        setReuse(false);
                      }}
                    >
                      Add matching bindings
                    </button>
                  </>
                )}
              </>
            )}
          </div>
        )}
        {inspection ? (
          <PatchSuggestions
            page={inspection}
            disabled={busy || stale}
            bind={addBindings}
            bindings={filter.bindings}
            previousEvents={previousEvents}
            sounds={config.sounds?.[game]}
            inspect={(options, done) =>
              void task.run(async () => {
                const next = await actions.client.call("filters.inspect", {
                  game,
                  path,
                  ...options,
                });
                if (
                  inspection.sourceSha256 &&
                  next.sourceSha256 !== inspection.sourceSha256
                ) {
                  setInspection(undefined);
                  setReview(undefined);
                  if (preview) setFilter({ ...filter, bindings: [] });
                  return "This filter changed. Inspect it again before choosing rules.";
                }
                setInspection(next);
                done();
                return undefined;
              })
            }
          />
        ) : (
          <p className="empty">Inspect a filter to select rules.</p>
        )}
        {filter.bindings.length > 0 && (
          <p className="trust-note">
            Only the generated copy changes. Readable custom WAV files keep
            their audio. A built-in game alert cannot be copied and uses the
            bundled whistle unless replaced.
          </p>
        )}
        {filter.bindings.length > 0 && (
          <ul className="sub-list">
            {filter.bindings.map((binding) => (
              <li key={binding.blockId}>
                <span>{binding.eventName}</span>
                <button
                  type="button"
                  disabled={busy}
                  aria-label={`Remove ${binding.eventName} binding`}
                  onClick={() =>
                    editFilter({
                      ...filter,
                      bindings: filter.bindings.filter(
                        (item) => item.blockId !== binding.blockId,
                      ),
                    })
                  }
                >
                  Remove
                </button>
              </li>
            ))}
          </ul>
        )}
        <div className="panel-footer">
          <button
            className="primary"
            type="button"
            disabled={
              busy ||
              stale ||
              !canWrite ||
              !actions.can("filters.generate") ||
              !inspection ||
              needsApproval ||
              filter.bindings.length === 0 ||
              !path
            }
            onClick={() =>
              void task.run(async () => {
                if (inspection?.sourceSha256) {
                  const check = await actions.client.call("filters.inspect", {
                    game,
                    path,
                    coverage: true,
                  });
                  if (check.sourceSha256 !== inspection.sourceSha256) {
                    setInspection(undefined);
                    setReview(undefined);
                    if (preview) setFilter({ ...filter, bindings: [] });
                    return "This filter changed. Inspect it again before generating a copy.";
                  }
                }
                await save(filter);
                await actions.client.call("filters.generate", { game });
                setPrevious((old) => ({ ...old, [game]: filter.bindings }));
                setReview(undefined);
                onGenerated(game, copy);
                return `Filter created. Select ${filter.generatedName} in the game's Item Filter settings.`;
              })
            }
          >
            {preview
              ? "Apply switch and generate copy"
              : "Generate filter copy"}
          </button>
          {generated && (
            <small className="muted">
              Select {filter.generatedName} in the game’s Item Filter settings.
            </small>
          )}
        </div>
      </Panel>
      <Panel title="Complete setup">
        <div className="panel-body setup-next">
          <button type="button" onClick={openTargets}>
            Set up a target
          </button>
          <button type="button" onClick={openPipelines}>
            Set up a pipeline
          </button>
          {!config.ui?.wizardCompleted && (
            <button
              className="primary"
              type="button"
              disabled={
                busy ||
                !canWrite ||
                !config.targets.length ||
                !config.pipelines.length ||
                !ready
              }
              onClick={() =>
                void task.run(async () => {
                  await patchConfig(actions, config.revision, [
                    {
                      op: "add",
                      path: "/ui",
                      value: { ...config.ui, wizardCompleted: true },
                    },
                  ]);
                  close();
                  return undefined;
                })
              }
            >
              Finish setup
            </button>
          )}
        </div>
      </Panel>
    </>
  );
}
