import { useEffect, useRef, useState } from "react";
import type {
  DiscoveredGame,
  Game,
  GameDiscoveryResult,
} from "../generated/contracts";
import { ErrorNotice, Field, Panel, gameNames } from "../shared/ui";
import { useTask } from "../shared/useTask";
import type { ConfigActions } from "./configuration";

export interface GameChoice {
  game: Game;
  installPath: string;
  myGamesPath: string;
  filterPath: string;
}

const states = new Map([
  [
    "generated",
    "The saved selection is a generated copy. Choose the original source.",
  ],
  ["online", "The saved selection is online. Choose a local copy to patch."],
  ["missing", "The saved filter is missing. Choose another local file."],
  [
    "ambiguous",
    "The saved selection matches multiple files. Choose a local source.",
  ],
]);

function Candidate({
  row,
  disabled,
  applyPaths,
}: {
  row: DiscoveredGame;
  disabled: boolean;
  applyPaths(choice: GameChoice): void;
}) {
  const [install, setInstall] = useState(row.installPath ?? "");
  const [source, setSource] = useState(row.filterPath ?? "");
  const game = row.game;
  if (game !== "poe1" && game !== "poe2") return null;
  const title = gameNames[game];
  const options = Array.from(
    new Set([...(row.filterPath ? [row.filterPath] : []), ...row.filterPaths]),
  );
  return (
    <section className="game-candidate" aria-label={title}>
      <div className="discovery-head">
        <strong>{title}</strong>
        <button
          type="button"
          className="outline"
          aria-label={`Use paths for ${title}`}
          disabled={disabled || (!install && !row.myGamesPath)}
          onClick={() =>
            applyPaths({
              game,
              installPath: install,
              myGamesPath: row.myGamesPath ?? "",
              filterPath: source,
            })
          }
        >
          Use paths
        </button>
      </div>
      {row.installStatus === "ambiguous" ? (
        <Field label={`Installation for ${title}`}>
          <select
            value={install}
            disabled={disabled}
            onChange={(event) => setInstall(event.currentTarget.value)}
          >
            <option value="">Choose an installation</option>
            {row.installPaths.map((path) => (
              <option key={path}>{path}</option>
            ))}
          </select>
        </Field>
      ) : (
        <small>
          {install || "Installation not found. Enter the folder below."}
        </small>
      )}
      {row.myGamesPath && <small>{row.myGamesPath}</small>}
      {row.filterSelection === "local" && row.filterPath ? (
        <p>
          Saved item filter <strong>{row.filterPath.split("\\").pop()}</strong>
        </p>
      ) : (
        <p className="trust-note">
          {states.get(row.filterSelection) ??
            "No verified local selection. Choose a filter manually."}
        </p>
      )}
      {options.length > 0 && (
        <Field label={`Source filter for ${title}`}>
          <select
            value={source}
            disabled={disabled}
            onChange={(event) => setSource(event.currentTarget.value)}
          >
            <option value="">Choose a local filter</option>
            {options.map((path) => (
              <option key={path} value={path}>
                {path.split("\\").pop()}
              </option>
            ))}
          </select>
        </Field>
      )}
    </section>
  );
}

export function GameFinder({
  actions,
  disabled,
  applyPaths,
}: {
  actions: ConfigActions;
  disabled: boolean;
  applyPaths(choice: GameChoice): void;
}) {
  const [result, setResult] = useState<GameDiscoveryResult>();
  const task = useTask();
  const started = useRef(false);
  const supported = actions.can("games.discover");
  function scan() {
    void task.run(async () => {
      setResult(undefined);
      setResult(await actions.client.call("games.discover", {}));
      return undefined;
    });
  }
  useEffect(() => {
    if (!supported || started.current) return;
    started.current = true;
    scan();
  });
  if (!supported) return null;
  return (
    <Panel
      title="Games on this PC"
      tools={
        <button type="button" disabled={disabled || task.busy} onClick={scan}>
          {task.busy ? "Looking…" : "Find games"}
        </button>
      }
    >
      <div className="event-controls">
        <p className="muted">
          Windows installations and saved settings for PoE 1 and PoE 2. A saved
          selection does not confirm a successful load. Review the paths before
          saving.
        </p>
        <ErrorNotice error={task.error} />
        {result?.games.length === 0 && (
          <p role="status">
            No installations or game folders found. Enter your paths below.
          </p>
        )}
        {result?.games.map((row) => (
          <Candidate
            key={row.game}
            row={row}
            disabled={disabled}
            applyPaths={applyPaths}
          />
        ))}
      </div>
    </Panel>
  );
}
