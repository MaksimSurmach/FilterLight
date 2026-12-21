import { useState } from "react";
import pipelineSchema from "../../../schemas/config/pipeline-config.schema.json";
import type { ConfigDocument, PipelineTrigger } from "../generated/contracts";
import { Field, gameNames } from "../shared/ui";
import {
  eventOptions,
  eventsForGame,
  gameOptions,
  games,
} from "./pipeline-editor-model";

const identifier = new RegExp(pipelineSchema.definitions.identifier.pattern);

export function PipelineTriggerEditor({
  value,
  config,
  onChange,
}: {
  value: PipelineTrigger;
  config: ConfigDocument;
  onChange(value: PipelineTrigger): void;
}) {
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
      <h3>When an event occurs</h3>
      <div className="pipeline-fields">
        <Field label="Game">
          <select
            value={value.game ?? ""}
            onChange={(event) => {
              const game = games.find((id) => id === event.currentTarget.value);
              onChange({ ...value, game });
            }}
          >
            <option value="">Both games</option>
            {gameOptions().map(({ value, label }) => (
              <option value={value} key={value}>
                {label}
              </option>
            ))}
          </select>
        </Field>
        <Field label="Event type">
          <select
            value={value.type}
            onChange={(event) => {
              const type = eventOptions().find(
                (option) => option.value === event.currentTarget.value,
              )?.value;
              if (type) onChange({ ...value, type });
            }}
          >
            {eventOptions().map(({ value, label }) => (
              <option value={value} key={value}>
                {label}
              </option>
            ))}
          </select>
        </Field>
      </div>
      {value.type !== "drop" && (
        <p className="muted">
          Only item drops are detected automatically. Use Dry Run to simulate
          this event type.
        </p>
      )}
      <fieldset className="pipeline-events">
        <legend>Event names</legend>
        <p className="muted">
          {names.length
            ? `${names.length} selected. Any selected name can trigger this pipeline.`
            : "Any event name matches."}
        </p>
        {value.type === "drop" && groups.length > 0 && (
          <div className="toolbar">
            {groups.map(({ game, names: groupNames }) => {
              const included = groupNames.every((name) => names.includes(name));
              return (
                <button
                  type="button"
                  key={game}
                  disabled={included}
                  onClick={() =>
                    setNames([...new Set([...names, ...groupNames])])
                  }
                >
                  Add all {gameNames[game]} names
                </button>
              );
            })}
          </div>
        )}
        {(value.type === "drop" ? choices : names).length > 0 && (
          <div className="pipeline-event-list">
            {(value.type === "drop" ? choices : names).map((name) => (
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
          <Field label="Custom event name">
            <input
              value={custom}
              placeholder="currency-drop"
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
            Add name
          </button>
          {names.length > 0 && (
            <button type="button" onClick={() => setNames([])}>
              Match any name
            </button>
          )}
        </div>
      </fieldset>
    </div>
  );
}
