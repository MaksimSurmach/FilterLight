import { useState } from "react";
import type {
  AppView,
  ConfigDocument,
  PipelineTrigger,
} from "../generated/contracts";
import { useTranslate } from "../shared/language";
import { Field, gameNames } from "../shared/ui";
import type { ConfigActions } from "./configuration";
import {
  eventOptions,
  eventsForGame,
  gameOptions,
  games,
  identifier,
} from "./pipeline-editor-model";
import { ScenarioRules } from "./ScenarioRules";

export function PipelineTriggerEditor({
  value,
  actions,
  view,
  stale,
  config,
  onChange,
}: {
  value: PipelineTrigger;
  actions: ConfigActions;
  view?: AppView;
  stale: boolean;
  config: ConfigDocument;
  onChange(value: PipelineTrigger): void;
}) {
  const tr = useTranslate();

  const [custom, setCustom] = useState("");
  const names = value.name ?? [];
  const selectedGames = value.game ? [value.game] : games;
  const groups = selectedGames
    .map((game) => ({ game, names: eventsForGame(config, game) }))
    .filter((group) => group.names.length);
  const choices = [
    ...new Set([...groups.flatMap((group) => group.names), ...names]),
  ].sort();
  const customName = custom.trim();
  const canAdd = identifier.test(customName) && !names.includes(customName);

  function setNames(next: string[]) {
    onChange({ ...value, name: next.length ? next : undefined });
  }

  return (
    <div className="pipeline-section">
      <h3>{tr("When an event occurs")}</h3>
      <div className="pipeline-fields">
        <Field label={tr("Game")}>
          <select
            value={value.game ?? ""}
            onChange={(event) => {
              const game = games.find((id) => id === event.currentTarget.value);
              onChange({ ...value, game });
            }}
          >
            <option value="">{tr("Both games")}</option>
            {gameOptions().map(({ value, label }) => (
              <option value={value} key={value}>
                {tr(label)}
              </option>
            ))}
          </select>
        </Field>
        <Field label={tr("Event type")}>
          <select
            value={value.type}
            onChange={(event) => {
              const type = eventOptions().find(
                (option) => option.value === event.currentTarget.value,
              )?.value;
              if (type) onChange({ ...value, type, name: undefined });
            }}
          >
            {eventOptions().map(({ value, label }) => (
              <option value={value} key={value}>
                {tr(label)}
              </option>
            ))}
          </select>
        </Field>
      </div>
      {value.type !== "drop" && (
        <p className="muted">
          {value.type === "game_started" || value.type === "game_exited"
            ? tr(
                "Each verified game session triggers once. Attaching to a running game counts as a start.",
              )
            : tr(
                "Requires a connected Client.txt log. Only new supported game lines trigger this event.",
              )}
        </p>
      )}
      {value.type !== "drop" && names.length > 0 && (
        <div className="toolbar">
          <span>
            {tr(
              "Automatic game events have no drop name. Remove the name filter to match them.",
            )}
          </span>
          <button type="button" onClick={() => setNames([])}>
            {tr("Remove name filter")}
          </button>
        </div>
      )}
      {value.type === "drop" && (
        <div className="scenario-split">
          <ScenarioRules
            key={[config.revision, value.game].join(":")}
            stale={stale}
            actions={actions}
            config={config}
            game={value.game}
            view={view}
            select={setNames}
          />
          <fieldset className="pipeline-events">
            <legend>
              {tr("Event names")} · {names.length}
            </legend>
            {names.length > 0 ? (
              <div className="toolbar selected-events">
                {names.map((name) => (
                  <button
                    type="button"
                    key={name}
                    onClick={() =>
                      setNames(names.filter((selected) => selected !== name))
                    }
                  >
                    {name} ×
                  </button>
                ))}
              </div>
            ) : (
              <p className="muted">{tr("Any event name matches.")}</p>
            )}
            {groups.length > 0 && (
              <div className="toolbar">
                {groups.map(({ game, names: groupNames }) => {
                  const included = groupNames.every((name) =>
                    names.includes(name),
                  );
                  return (
                    <button
                      type="button"
                      key={game}
                      disabled={included}
                      onClick={() =>
                        setNames([...new Set([...names, ...groupNames])])
                      }
                    >
                      {tr("Add all")} {gameNames[game]} {tr("names")}
                    </button>
                  );
                })}
              </div>
            )}
            {choices.length > 0 && (
              <div className="pipeline-event-list">
                {choices.map((name) => (
                  <label className="check" key={name}>
                    <input
                      type="checkbox"
                      checked={names.includes(name)}
                      onChange={(event) =>
                        setNames(
                          event.currentTarget.checked
                            ? [...names, name]
                            : names.filter((selected) => selected !== name),
                        )
                      }
                    />
                    {name}
                  </label>
                ))}
              </div>
            )}
            <div className="toolbar pipeline-name-entry">
              <Field label={tr("Custom event name")}>
                <input
                  value={custom}
                  placeholder={tr("currency-drop")}
                  spellCheck={false}
                  onChange={(event) => setCustom(event.currentTarget.value)}
                  onKeyDown={(event) => {
                    if (event.key === "Enter" && canAdd) {
                      setNames([...names, customName]);
                      setCustom("");
                    }
                  }}
                />
              </Field>
              <button
                type="button"
                disabled={!canAdd}
                onClick={() => {
                  setNames([...names, customName]);
                  setCustom("");
                }}
              >
                {tr("Add name")}
              </button>
              {names.length > 0 && (
                <button type="button" onClick={() => setNames([])}>
                  {tr("Match any name")}
                </button>
              )}
            </div>
          </fieldset>
        </div>
      )}
    </div>
  );
}
