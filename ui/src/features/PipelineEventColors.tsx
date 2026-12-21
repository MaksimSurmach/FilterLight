import { useId, useState } from "react";
import { useTranslate } from "../shared/language";
import { Field } from "../shared/ui";
import { identifier, type Rgb } from "./pipeline-editor-model";

export function PipelineEventColors({
  value,
  names,
  onChange,
}: {
  value: Record<string, Rgb>;
  names: string[];
  onChange(value: Record<string, Rgb>): void;
}) {
  const tr = useTranslate();

  const [name, setName] = useState("");
  const listId = useId();
  const entries = Object.entries(value);
  const choices = names.filter((name) => !Object.hasOwn(value, name));
  const next = name.trim();
  const canAdd =
    entries.length < 32 && identifier.test(next) && !Object.hasOwn(value, next);

  function add() {
    onChange({ ...value, [next]: [255, 181, 46] });
    setName("");
  }

  return (
    <div className="pipeline-event-colors">
      <h3>{tr("Colors by event name")}</h3>
      <p className="muted">
        {tr(
          "A matching name uses its assigned color. Other events use the base color.",
        )}
      </p>
      {entries.map(([eventName, rgb]) => (
        <div className="toolbar pipeline-color-row" key={eventName}>
          <label>
            <input
              type="color"
              value={`#${rgb.map((v) => v.toString(16).padStart(2, "0")).join("")}`}
              onChange={(event) => {
                const color = event.currentTarget.value;
                const red = Number.parseInt(color.slice(1, 3), 16);
                const green = Number.parseInt(color.slice(3, 5), 16);
                const blue = Number.parseInt(color.slice(5, 7), 16);
                onChange({ ...value, [eventName]: [red, green, blue] });
              }}
            />
            {tr("Color for")} {eventName}
          </label>
          <button
            type="button"
            aria-label={`Remove color for ${eventName}`}
            onClick={() => {
              const colors = { ...value };
              delete colors[eventName];
              onChange(colors);
            }}
          >
            {tr("Remove")}
          </button>
        </div>
      ))}
      <div className="toolbar pipeline-name-entry">
        <Field label={tr("Event name for color")}>
          <input
            list={listId}
            value={name}
            placeholder={tr("currency")}
            spellCheck={false}
            onChange={(event) => setName(event.currentTarget.value)}
            onKeyDown={(event) => {
              if (event.key === "Enter" && canAdd) {
                event.preventDefault();
                add();
              }
            }}
          />
        </Field>
        <datalist id={listId}>
          {choices.map((name) => (
            <option value={name} key={name} />
          ))}
        </datalist>
        <button type="button" disabled={!canAdd} onClick={add}>
          {tr("Add event color")}
        </button>
      </div>
    </div>
  );
}
