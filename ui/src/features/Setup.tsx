import { useState } from "react";
import type { FilterInspection } from "../api/contracts";
import type {
  ConfigDocument,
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
  const [resetApproved, setResetApproved] = useState(false);
  const savedFilter = base.filters?.[game];
  const resetting =
    !!savedFilter?.bindings.length &&
    (savedFilter.source.kind !== filter.source.kind ||
      savedFilter.source.path !== filter.source.path);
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
    const next = writeSetup(base, game, paths, nextFilter);
    await validateConfig(actions, next);
    const saved = await patchConfig(actions, base.revision, [
      { op: "add", path: "/games", value: next.games },
      { op: "add", path: "/filters", value: next.filters },
    ]);
    setBase(saved);
  }

  function addBinding(binding: FilterBinding) {
    editFilter({
      ...filter,
      bindings: [
        ...filter.bindings.filter((entry) => entry.blockId !== binding.blockId),
        binding,
      ],
    });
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
                setBase(await actions.refresh());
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
              Replace the saved bindings for this game when saving the new
              source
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
                await save(filter);
                const result = await actions.client.call("filters.inspect", {
                  game,
                  path,
                });
                setInspection(result);
                return result.nextBlockOffset ||
                  result.suggestions?.length ||
                  result.blocks.some((block) => block.bindable)
                  ? "Filter inspected. Bind a rule to an event name."
                  : "This filter has no rules that FilterLight can bind.";
              })
            }
          >
            Save paths and inspect filter
          </button>
        </div>
      </Panel>
      <Panel title="Event bindings">
        {inspection ? (
          <PatchSuggestions
            page={inspection}
            disabled={busy || stale}
            bind={addBinding}
            inspect={(options, done) =>
              void task.run(async () => {
                setInspection(
                  await actions.client.call("filters.inspect", {
                    game,
                    path,
                    ...options,
                  }),
                );
                done();
                return undefined;
              })
            }
          />
        ) : (
          <p className="empty">Inspect a filter to select rules.</p>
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
              needsApproval ||
              filter.bindings.length === 0 ||
              !path
            }
            onClick={() =>
              void task.run(async () => {
                await save(filter);
                await actions.client.call("filters.generate", { game });
                onGenerated(game, copy);
                return `Filter created. Select ${filter.generatedName} in the game's Item Filter settings.`;
              })
            }
          >
            Generate filter copy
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
