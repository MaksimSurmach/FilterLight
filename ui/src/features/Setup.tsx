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

type Props = {
  actions: ConfigActions;
  config: ConfigDocument;
  generatedCopies: Readonly<Partial<Record<Game, string>>>;
  onGenerated(game: Game, copy: string): void;
  openTargets(): void;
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
  const [blockId, setBlockId] = useState("");
  const [eventName, setEventName] = useState("drop-alert");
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
    setBlockId("");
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
                setBlockId("");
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
                editFilter({
                  ...filter,
                  source:
                    event.currentTarget.value === "template"
                      ? { kind: "template" }
                      : { kind: "local", path: "" },
                  bindings: [],
                });
                setInspection(undefined);
                setBlockId("");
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
                  editFilter({
                    ...filter,
                    source: { kind: "local", path: event.currentTarget.value },
                    bindings: [],
                  });
                  setInspection(undefined);
                  setBlockId("");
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
        <div className="panel-footer">
          <button
            className="outline"
            type="button"
            disabled={
              busy ||
              stale ||
              !canWrite ||
              !path ||
              !paths.myGamesPath ||
              !actions.can("filters.inspect")
            }
            onClick={() =>
              void task.run(async () => {
                await save(filter);
                const result = await actions.client.call("filters.inspect", {
                  game,
                  path,
                });
                setInspection(result);
                setBlockId(
                  result.blocks.find((block) => block.bindable)?.blockId ?? "",
                );
                return result.blocks.some((block) => block.bindable)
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
          <div className="form-grid">
            {inspection.importLines.length > 0 && (
              <p className="muted">Rules from imported files stay unchanged.</p>
            )}
            <Field label="Filter rule">
              <select
                value={blockId}
                disabled={
                  busy || !inspection.blocks.some((block) => block.bindable)
                }
                onChange={(event) => setBlockId(event.currentTarget.value)}
              >
                <option value="">Select a rule</option>
                {inspection.blocks.map((block) => (
                  <option
                    key={`${block.blockId}/${block.line}`}
                    value={block.blockId}
                    disabled={!block.bindable}
                  >
                    Line {block.line} · {block.kind}
                    {block.bindable ? "" : " · unavailable"}
                  </option>
                ))}
              </select>
            </Field>
            <Field label="Event name">
              <input
                value={eventName}
                disabled={busy}
                spellCheck={false}
                onChange={(event) => setEventName(event.currentTarget.value)}
              />
            </Field>
            <button
              type="button"
              disabled={
                busy || !blockId || !/^[A-Za-z0-9._-]{1,128}$/.test(eventName)
              }
              onClick={() => addBinding({ blockId, eventName })}
            >
              Bind event
            </button>
          </div>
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
