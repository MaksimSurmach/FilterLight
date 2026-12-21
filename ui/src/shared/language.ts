import { createContext, useContext, useEffect, useMemo, useState } from "react";
import english from "../../../schemas/catalog/en.json";
import type { Language } from "../generated/contracts";
import type { MessageTranslations } from "./messages/catalog";

export const names = {
  auto: "Automatic",
  en: "English",
  ru: "Русский",
  "zh-CN": "简体中文",
  "zh-TW": "繁體中文",
  ja: "日本語",
  ko: "한국어",
  es: "Español",
  "pt-BR": "Português (Brasil)",
  de: "Deutsch",
  fr: "Français",
} satisfies Record<Language, string>;
export const choices = Object.keys(names).filter(isLanguage);
export function isLanguage(value: string): value is Language {
  return Object.hasOwn(names, value);
}

type Locale = Exclude<Language, "auto">;
export function resolveLanguage(
  language: Language,
  preferred: readonly string[],
): Locale {
  if (language !== "auto") return isLanguage(language) ? language : "en";
  for (const tag of preferred) {
    const [base] = tag.toLowerCase().split("-");
    if (base === "zh")
      return /-(hant|tw|hk|mo)(-|$)/i.test(tag) ? "zh-TW" : "zh-CN";
    if (base === "pt") return "pt-BR";
    if (isLanguage(base) && base !== "auto") return base;
  }
  return "en";
}

type Dictionary = Readonly<Record<string, string>>;
const defaults = {
  tr: (source: string) => source,
  messages: {} as MessageTranslations,
};
export const LanguageContext = createContext(defaults);
export function useTranslate() {
  return useContext(LanguageContext).tr;
}
export function useMessages() {
  return useContext(LanguageContext).messages;
}

export const loaders = {
  ru: () => import("../../../schemas/catalog/locales/ru.json"),
  "zh-CN": () => import("../../../schemas/catalog/locales/zh-CN.json"),
  "zh-TW": () => import("../../../schemas/catalog/locales/zh-TW.json"),
  ja: () => import("../../../schemas/catalog/locales/ja.json"),
  es: () => import("../../../schemas/catalog/locales/es.json"),
  "pt-BR": () => import("../../../schemas/catalog/locales/pt-BR.json"),
  fr: () => import("../../../schemas/catalog/locales/fr.json"),
  de: () => import("../../../schemas/catalog/locales/de.json"),
  ko: () => import("../../../schemas/catalog/locales/ko.json"),
} satisfies Record<
  Exclude<Locale, "en">,
  () => Promise<{ default: Dictionary }>
>;

export function useLanguage(choice: Language) {
  const language = resolveLanguage(choice, navigator.languages);
  const [pack, setPack] = useState<{ language: Locale; data: Dictionary }>();
  useEffect(() => {
    let current = true;
    if (language === "en") return;
    void loaders[language]().then(
      ({ default: data }) => {
        if (current) setPack({ language, data });
      },
      () => {
        if (current) setPack(undefined);
      },
    );
    return () => {
      current = false;
    };
  }, [language]);
  const data = language === pack?.language ? pack.data : undefined;
  useEffect(() => {
    document.documentElement.lang = data ? language : "en";
  }, [data, language]);
  return useMemo(() => {
    if (!data) return defaults;
    const tr = (source: string) =>
      (Object.hasOwn(data, source) && data[source]) || source;
    const messages = {
      ...data,
      ...Object.fromEntries(
        Object.entries(english.messages).map(([code, entry]) => [
          code,
          tr(entry.template),
        ]),
      ),
    };
    return { tr, messages };
  }, [data]);
}
