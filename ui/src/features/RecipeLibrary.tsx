import { useState } from "react";
import type {
  ConfigDocument,
  DiscoveredEntity,
  LightRecipe,
} from "../generated/contracts";
import { useTranslate } from "../shared/language";
import { ErrorNotice, Field } from "../shared/ui";
import { useTask } from "../shared/useTask";
import {
  type ConfigActions,
  patchConfig,
  validateConfig,
} from "./configuration";
import {
  type EffectDraft,
  effectPresets,
  effectSupport,
} from "./light-effects";

const quickEffects = [
  {
    name: "Golden double",
    preset: "flash",
    color: "#ffb52e",
    brightness: 85,
    flashMs: 350,
    repeatCount: 2,
  },
  {
    name: "Violet fade",
    preset: "breathe",
    color: "#aa67ff",
    brightness: 60,
    flashMs: 1000,
    repeatCount: 2,
  },
  {
    name: "Mint glow",
    preset: "steady",
    color: "#42efac",
    brightness: 45,
    flashMs: 2000,
    repeatCount: 1,
  },
] as const;

export function RecipeLibrary({
  draft,
  selected,
  wled,
  chaseAvailable,
  change,
  valid,
  actions,
}: {
  draft: EffectDraft;
  selected?: DiscoveredEntity;
  wled: boolean;
  chaseAvailable: boolean;
  change(patch: Partial<EffectDraft>): void;
  valid: boolean;
  actions: ConfigActions;
}) {
  const tr = useTranslate();

  const [base, setBase] = useState<ConfigDocument>();
  const [name, setName] = useState("");
  const [chosen, setChosen] = useState("");
  const task = useTask();
  const items = base?.ui?.lightPresets ?? [];
  const saved = items.find((r) => r.name === chosen);
  const canEdit =
    base &&
    !task.busy &&
    actions.enabled &&
    actions.can("config.patch") &&
    actions.can("config.validate");
  const unique = name.trim() && !items.some((r) => r.name === name.trim());
  const light =
    !wled && draft.entityId.startsWith("switch.")
      ? false
      : selected
        ? effectSupport(selected, "flash")
        : true;
  const timed = selected ? effectSupport(selected, "pulse") : true;
  function compatible(recipe: LightRecipe) {
    if (recipe.preset === "chase" && (!wled || !chaseAvailable)) return false;
    if (!light && effectPresets[recipe.preset].level) return false;
    if (
      selected &&
      (!effectSupport(selected, recipe.preset) ||
        (recipe.restore && !selected.restore) ||
        (effectPresets[recipe.preset].level &&
          recipe.useColor &&
          !selected.color))
    )
      return false;
    return !(wled && effectPresets[recipe.preset].level && !recipe.useColor);
  }
  function load() {
    void task.run(async () => {
      setBase(await actions.client.call("config.get", {}));
      setChosen("");
      setName("");
    });
  }
  function save(
    operation: "create" | "replace" | "rename" | "duplicate" | "delete",
  ) {
    if (!base || !canEdit) return;
    const { entityId: _, ...settings } = draft;
    const recipe = { ...settings, name: name.trim() };
    let lightPresets: LightRecipe[];
    if (operation === "create") lightPresets = [...items, recipe];
    else if (!saved) return;
    else if (operation === "duplicate")
      lightPresets = [...items, { ...saved, name: recipe.name }];
    else if (operation === "delete")
      lightPresets = items.filter((r) => r !== saved);
    else
      lightPresets = items.map((r) =>
        r !== saved
          ? r
          : operation === "rename"
            ? { ...saved, name: recipe.name }
            : { ...recipe, name: saved.name },
      );
    void task.run(async () => {
      const ui = { ...base.ui, lightPresets };
      await validateConfig(actions, { ...base, ui });
      const updated = await patchConfig(actions, base.revision, [
        { op: "add", path: "/ui", value: ui },
      ]);
      setBase(updated);
      setChosen("");
      setName("");
      return operation === "delete"
        ? "Preset deleted."
        : "Preset saved. Existing pipelines keep their own settings.";
    });
  }
  return (
    <div className="recipe-library">
      <div className="toolbar">
        {light && (
          <button
            type="button"
            onClick={() =>
              change({ preset: "flash", repeatCount: 3, flashMs: 300 })
            }
          >
            {tr("Triple flash")}
          </button>
        )}
        {quickEffects.map(({ name, ...settings }) => {
          const values = {
            ...settings,
            restore: true,
            useColor: true,
            speed: 128,
          };
          return (
            compatible({ ...values, name }) && (
              <button key={name} type="button" onClick={() => change(values)}>
                {tr(name)}
              </button>
            )
          );
        })}
        {timed && selected?.restore !== false && (
          <button
            type="button"
            onClick={() =>
              change({
                preset: "pulse",
                restore: true,
                repeatCount: 1,
                flashMs: 2000,
              })
            }
          >
            {tr("Timed switch")}
          </button>
        )}
        <button
          type="button"
          aria-expanded={!!base}
          disabled={task.busy || !actions.can("config.get")}
          onClick={() => (base ? setBase(undefined) : load())}
        >
          {tr("My presets")}
        </button>
      </div>
      <small>
        {wled
          ? tr("Chase requires at least three LEDs and WLED effect 28.")
          : tr(
              "Chase requires direct WLED. Fades need transition support. Switches use power only.",
            )}
      </small>
      <ErrorNotice error={task.error} />
      {task.message && <p role="status">{task.message}</p>}
      {base && (
        <fieldset>
          <legend>{tr("Saved effects")}</legend>
          <p>
            {tr(
              "Presets save effect settings only. Applying a preset copies its values into the pipeline.",
            )}
          </p>
          <Field label={tr("Saved preset")}>
            <select
              value={chosen}
              onChange={(event) => {
                setChosen(event.target.value);
                setName(event.target.value);
              }}
            >
              <option value="">{tr("New preset")}</option>
              {items.map((r) => (
                <option key={r.name} value={r.name}>
                  {r.name}
                </option>
              ))}
            </select>
          </Field>
          {saved && !compatible(saved) && (
            <p>
              {tr(
                "This effect needs a different device, color mode or restoration support.",
              )}
            </p>
          )}
          <Field label={tr("Preset name")}>
            <input
              maxLength={48}
              value={name}
              onChange={(event) => setName(event.target.value)}
            />
          </Field>
          <div className="toolbar">
            {!saved ? (
              <button
                type="button"
                disabled={!valid || !canEdit || !unique || items.length >= 32}
                onClick={() => save("create")}
              >
                {tr("Save preset")}
              </button>
            ) : (
              <>
                <button
                  type="button"
                  disabled={!compatible(saved)}
                  onClick={() => {
                    const { name: _, ...settings } = saved;
                    change(settings);
                  }}
                >
                  {tr("Apply preset")}
                </button>
                <button
                  type="button"
                  disabled={!canEdit || !valid || name !== saved.name}
                  onClick={() => save("replace")}
                >
                  {tr("Update preset")}
                </button>
                <button
                  type="button"
                  disabled={!canEdit || !unique}
                  onClick={() => save("rename")}
                >
                  {tr("Rename preset")}
                </button>
                <button
                  type="button"
                  disabled={!canEdit || !unique || items.length >= 32}
                  onClick={() => save("duplicate")}
                >
                  {tr("Duplicate preset")}
                </button>
                <button
                  type="button"
                  disabled={!canEdit}
                  onClick={() => {
                    if (window.confirm(tr("Delete this saved preset?")))
                      save("delete");
                  }}
                >
                  {tr("Delete preset")}
                </button>
              </>
            )}
            {task.error && (
              <button type="button" onClick={load}>
                {tr("Reload presets")}
              </button>
            )}
          </div>
        </fieldset>
      )}
    </div>
  );
}
