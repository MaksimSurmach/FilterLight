import english from "../../../../schemas/catalog/en.json";

export type Severity = "Warning" | "Error" | "Critical" | "Unknown";
export type SafeParams = Readonly<Record<string, unknown>>;
export type MessageTranslations = Readonly<Record<string, string>>;

export interface RenderedMessage {
  code: string;
  severity: Severity;
  text: string;
}

type Parameter =
  | { values: Readonly<Record<string, string>> }
  | { minimum: number; maximum: number };

interface CatalogEntry {
  defaultSeverity: string;
  template: string;
  parameters: Readonly<Record<string, Parameter>>;
}

const messages: Readonly<Record<string, CatalogEntry>> = english.messages;
const problemCode = /^[a-z][a-z0-9_]*(\.[a-z][a-z0-9_]*)+(?![\s\S])/;
const placeholder = /\{([a-z][a-zA-Z0-9]*)\}|[{}]/g;

export function renderProblem(
  code: string,
  severity: Severity,
  params: SafeParams,
  translations?: MessageTranslations,
): RenderedMessage {
  const safeCode = problemCode.test(code) ? code : "unknown.error";
  const entry = Object.hasOwn(messages, code) ? messages[code] : undefined;

  if (!entry) {
    return {
      code: safeCode,
      severity,
      text: english.fallbacks.unknownCode.replace("{code}", safeCode),
    };
  }

  const values = resolveParameters(entry.parameters, params, translations);
  if (values) {
    const translation =
      translations && Object.hasOwn(translations, code)
        ? translations[code]
        : undefined;
    const localized = translation && interpolate(translation, values);
    const text = localized || interpolate(entry.template, values);
    if (text) {
      return { code: safeCode, severity, text };
    }
  }

  return {
    code: safeCode,
    severity,
    text: english.fallbacks.invalidParameters.replace("{code}", safeCode),
  };
}

export function renderCode(
  code: string,
  params: SafeParams = {},
  translations?: MessageTranslations,
): RenderedMessage {
  const severity = Object.hasOwn(messages, code)
    ? messages[code].defaultSeverity
    : "Error";
  const known =
    severity === "Warning" || severity === "Critical" ? severity : "Error";
  return renderProblem(code, known, params, translations);
}

function resolveParameters(
  specifications: Readonly<Record<string, Parameter>>,
  provided: SafeParams,
  translations?: MessageTranslations,
): ReadonlyMap<string, string> | undefined {
  const entries = Object.entries(specifications);
  if (entries.length !== Object.keys(provided).length) {
    return undefined;
  }

  const values = new Map<string, string>();
  for (const [name, specification] of entries) {
    const providedValue = Object.hasOwn(provided, name)
      ? provided[name]
      : undefined;
    if ("values" in specification) {
      if (
        typeof providedValue !== "string" ||
        !Object.hasOwn(specification.values, providedValue)
      ) {
        return undefined;
      }
      const label = specification.values[providedValue];
      values.set(
        name,
        translations && Object.hasOwn(translations, label)
          ? translations[label]
          : label,
      );
    } else {
      if (
        typeof providedValue !== "number" ||
        !Number.isSafeInteger(providedValue) ||
        providedValue < specification.minimum ||
        providedValue > specification.maximum
      ) {
        return undefined;
      }
      values.set(name, String(providedValue));
    }
  }
  return values;
}

function interpolate(
  template: string,
  values: ReadonlyMap<string, string>,
): string | undefined {
  const used = new Set<string>();
  let valid = true;
  const text = template.replace(placeholder, (_, name: string | undefined) => {
    const value = name === undefined ? undefined : values.get(name);
    if (name === undefined || value === undefined) {
      valid = false;
      return "";
    }
    used.add(name);
    return value;
  });
  return valid && used.size === values.size ? text : undefined;
}
