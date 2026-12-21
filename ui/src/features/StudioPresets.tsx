import { useState } from "react";
import type { ConfigDocument } from "../generated/contracts";
import { useTranslate } from "../shared/language";
import { ColorPalette } from "./ActionPreview";
import type { ConfigActions } from "./configuration";
import { LedEditor } from "./LedEditor";
import { effectDraft } from "./light-effects";
import { RecipeLibrary } from "./RecipeLibrary";

export function StudioPresets({
  config,
  actions,
}: {
  config: ConfigDocument;
  actions: ConfigActions;
}) {
  const tr = useTranslate();
  const [colors, setColors] = useState(false);
  const [color, setColor] = useState(() => effectDraft().color);
  return (
    <section className="panel">
      <div className="studio-presets">
        <div className="toolbar">
          <button
            type="button"
            className={colors ? "outline" : "primary"}
            aria-pressed={!colors}
            onClick={() => setColors(false)}
          >
            {tr("Effects")}
          </button>
          <button
            type="button"
            className={colors ? "primary" : "outline"}
            aria-pressed={colors}
            onClick={() => setColors(true)}
          >
            {tr("Colors")}
          </button>
        </div>
        {colors ? (
          <div className="led-controls">
            <ColorPalette color={color} choose={setColor} />
            <RecipeLibrary
              library={config}
              colorsOnly
              actions={actions}
              valid
              wled={false}
              chaseAvailable
              draft={{
                ...effectDraft(),
                preset: "steady",
                color,
                repeatCount: 1,
              }}
              change={(patch) => {
                if (patch.color) setColor(patch.color);
              }}
            />
          </div>
        ) : (
          <LedEditor
            library={config}
            actions={actions}
            targets={[]}
            revision={config.revision}
            mode={undefined}
          />
        )}
      </div>
    </section>
  );
}
