import "./Appearance.css";
import { useState } from "react";
import { useTranslate } from "./shared/language";
const key = "filterlight.theme";
type Theme = "amethyst" | "porcelain";

function initialTheme(): Theme {
  try {
    return localStorage.getItem(key) === "porcelain" ? "porcelain" : "amethyst";
  } catch {
    return "amethyst";
  }
}

export function useAppearance() {
  const [theme, setTheme] = useState(initialTheme);
  const [temporary, setTemporary] = useState(false);
  function choose(next: Theme) {
    setTheme(next);
    try {
      localStorage.setItem(key, next);
      setTemporary(false);
    } catch {
      setTemporary(true);
    }
  }
  return { theme, temporary, choose };
}

export function Appearance({
  value,
}: {
  value: ReturnType<typeof useAppearance>;
}) {
  const tr = useTranslate();
  return (
    <section className="panel appearance">
      <h2>{tr("Interface theme")}</h2>
      {(["amethyst", "porcelain"] as const).map((name) => (
        <button
          type="button"
          key={name}
          onClick={() => value.choose(name)}
          aria-pressed={name === value.theme}
        >
          <span aria-hidden="true" className={`swatch-${name}`} />
          <span>
            {name === "amethyst" ? tr("Amethyst") : tr("Porcelain")}
            <small>
              {name === "amethyst" ? tr("Dark") : tr("Light theme")}
            </small>
          </span>
          {value.theme === name && <span aria-hidden="true">✓</span>}
        </button>
      ))}
      {value.temporary && (
        <small role="status">
          {tr(
            "Browser storage is unavailable. This theme applies until you close the page.",
          )}
        </small>
      )}
    </section>
  );
}
