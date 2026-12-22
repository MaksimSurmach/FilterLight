// @vitest-environment happy-dom
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, expect, test } from "vitest";
import english from "../../../schemas/catalog/en.json";
import { App } from "../App";
import { MemoryCore } from "../testing/memory-core";
import { loaders, resolveLanguage } from "./language";

afterEach(cleanup);

test.each(Object.entries(loaders))(
  "%s preserves diagnostic and scenario parameters",
  async (locale, load) => {
    const pack: Readonly<Record<string, string>> = (await load()).default;
    const reference = (await loaders.ru()).default;
    expect(Object.keys(pack).sort()).toEqual(Object.keys(reference).sort());
    const parameters = (message: string) =>
      message.match(/\{[\w.-]+\}/g)?.sort() ?? [];
    for (const template of [
      ...Object.values(english.messages).map((entry) => entry.template),
      ...Object.keys(reference).filter((key) => key.includes("{")),
    ]) {
      const translated = pack[template];
      expect(translated, `${locale} ${template}`).toBeTruthy();
      expect(parameters(translated), template).toEqual(parameters(template));
    }
  },
);

test("recovery guidance describes the failure and restart", async () => {
  const ru: Readonly<Record<string, string>> = (await loaders.ru()).default;
  expect(ru[english.messages["core.invariant_failed"].template]).toBe(
    "FilterLight обнаружил ошибку внутреннего состояния и остановил обработку событий. Перезапустите FilterLight.",
  );
  const pack: Readonly<Record<string, string>> = (await loaders.es()).default;
  expect(pack[english.messages["core.invariant_failed"].template]).toBe(
    "FilterLight detectó un error de estado interno y dejó de procesar eventos. Reinicie FilterLight.",
  );
});

test("system preferences resolve by script, region and priority, with English as fallback", () => {
  expect(resolveLanguage("auto", ["it-IT", "zh-Hant-HK"])).toBe("zh-TW");
  expect(resolveLanguage("auto", ["zh-SG"])).toBe("zh-CN");
  expect(resolveLanguage("auto", ["pt-PT"])).toBe("pt-BR");
  expect(resolveLanguage("auto", ["it-IT"])).toBe("en");
  expect(resolveLanguage("es", ["ru-RU"])).toBe("es");
});

test("language changes on first run, survives reopening, and leaves user content intact", async () => {
  const core = new MemoryCore();
  const { unmount } = render(<App client={core} />);
  const choose = screen.getByRole("combobox", { name: "Language" });
  await waitFor(() => expect(choose).toHaveProperty("disabled", false));
  fireEvent.change(choose, { target: { value: "ru" } });
  await screen.findByRole("button", { name: "Настройки" });
  expect(core.config.app?.language).toBe("ru");
  expect(document.documentElement.lang).toBe("ru");
  unmount();
  render(<App client={core} />);
  await screen.findByRole("combobox", { name: "Язык" });
  expect(screen.getByRole("button", { name: "Сценарии" })).toBeDefined();
});

test("switches each bundled language without overwriting existing settings or a named target", async () => {
  const core = new MemoryCore(true);
  core.config.app = { ...core.config.app, language: "en", uiPort: 55640 };
  core.config.targets[0].name = "Settings";
  render(<App client={core} />);
  const picker = screen.getByRole("combobox", { name: "Language" });
  await waitFor(() => expect(picker).toHaveProperty("disabled", false));
  for (const [code, label] of Object.entries({
    "zh-CN": "设置",
    "zh-TW": "設定",
    ja: "設定",
    ko: "설정",
    es: "Ajustes",
    "pt-BR": "Configurações",
    fr: "Paramètres",
    de: "Einstellungen",
    en: "Settings",
  })) {
    fireEvent.change(picker, { target: { value: code } });
    await waitFor(() => expect(document.documentElement.lang).toBe(code));
    expect(screen.getByRole("button", { name: label })).toBeDefined();
    expect(core.config.app).toMatchObject({ uiPort: 55640, language: code });
    expect(core.config.targets[0].name).toBe("Settings");
  }
});

test("a conflicting language save keeps the previous locale", async () => {
  const core = new MemoryCore(true);
  core.conflictOnce = true;
  render(<App client={core} />);
  const picker = screen.getByRole("combobox", { name: "Language" });
  await waitFor(() => expect(picker).toHaveProperty("disabled", false));
  fireEvent.change(picker, { target: { value: "ja" } });
  await waitFor(() => expect(core.conflictOnce).toBe(false));
  await waitFor(() => expect(picker).toHaveProperty("disabled", false));
  expect(document.documentElement.lang).toBe("en");
  expect(core.config.app?.language).not.toBe("ja");
});
