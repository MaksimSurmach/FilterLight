import type { EffectDraft } from "./light-effects";
import { effectCounts, effectPresets, effectColors } from "./light-effects";
import { useTranslate } from "../shared/language";
import { useState } from "react";
import { Field } from "../shared/ui";
import "./ActionPreview.css";

export function Wave({
  draft,
  small = false,
}: {
  draft: EffectDraft;
  small?: boolean;
}) {
  const { totalMs } = effectCounts(draft);
  const { preset, flashMs } = draft;
  const { level } = effectPresets[preset];
  const count = small ? 20 : 80;
  const color = level && draft.useColor ? draft.color : "var(--mint)";
  return (
    <svg
      aria-hidden="true"
      className={small ? "led-icon" : "led-wave"}
      viewBox={`0 0 ${count * 4} 60`}
      preserveAspectRatio="none"
      style={{ color }}
    >
      {Array.from({ length: count }, (_, index) => {
        const phase = (((index + 0.5) / count) * totalMs) / flashMs;
        let amplitude = 1;
        if (preset === "flash" || preset === "pulse")
          amplitude = Math.floor(phase) % 2 === 0 ? 1 : 0;
        if (preset === "breathe")
          amplitude = (1 - Math.cos(phase * Math.PI)) / 2;
        if (preset === "chase") amplitude = (phase * 4) % 1;
        const height = Math.max(
          2,
          amplitude * 60 * (level ? draft.brightness / 100 : 1),
        );
        return (
          <rect
            key={phase}
            x={index * 4}
            y={60 - height}
            height={height}
            width="3"
            rx="1.5"
            fill="currentColor"
          />
        );
      })}
    </svg>
  );
}

export function ColorPalette({
  color,
  choose,
}: {
  color: string;
  choose: (hex: string) => void;
}) {
  const tr = useTranslate();
  const [input, setInput] = useState<string>();
  return (
    <div className="toolbar led-colors">
      <Field label={tr("Color")}>
        <input
          type="color"
          value={color}
          onChange={(event) => choose(event.currentTarget.value)}
        />
      </Field>
      <input
        className="led-hex"
        aria-label={tr("HEX color")}
        value={input ?? color.toUpperCase()}
        spellCheck={false}
        maxLength={7}
        onBlur={() => setInput(undefined)}
        onChange={(event) => {
          const raw = event.currentTarget.value;
          setInput(raw);
          if (/^#?[0-9a-f]{6}$/i.test(raw))
            choose(`#${raw.replace("#", "").toLowerCase()}`);
        }}
      />
      {Object.entries(effectColors).map(([name, value]) => (
        <button
          key={name}
          type="button"
          aria-label={tr(name)}
          title={tr(name)}
          aria-pressed={color.toLowerCase() === value}
          style={{ backgroundColor: value }}
          onClick={() => choose(value)}
        />
      ))}
    </div>
  );
}
