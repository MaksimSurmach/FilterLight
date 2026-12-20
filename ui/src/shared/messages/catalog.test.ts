import { readFileSync } from "node:fs";
import { expect, test } from "vitest";
import english from "../../../../schemas/catalog/en.json";
import golden from "../../../../tests/contracts/messages/golden.json";
import {
  type MessageTranslations,
  renderProblem,
  type SafeParams,
} from "./catalog";

interface GoldenCase {
  code: string;
  severity: string;
  parameters: SafeParams;
  expected: { code: string; severity: string; text: string };
  translations?: MessageTranslations;
}

const cases: Readonly<Record<string, GoldenCase>> = golden;

test.each(Object.entries(cases))(
  "renders shared golden message %s",
  (_, fixture) => {
    const { code, severity, parameters, expected, translations } = fixture;
    if (
      severity !== "Warning" &&
      severity !== "Error" &&
      severity !== "Critical" &&
      severity !== "Unknown"
    ) {
      throw new Error("Golden message uses an invalid severity");
    }
    expect(renderProblem(code, severity, parameters, translations)).toEqual(
      expected,
    );
  },
);

test("each catalog entry has an English golden message at its default severity", () => {
  expect(english.schemaVersion).toBe(1);
  expect(english.language).toBe("en");

  for (const [code, entry] of Object.entries(english.messages)) {
    expect(
      Object.hasOwn(cases, code),
      `Missing golden message for ${code}`,
    ).toBe(true);
    const fixture = cases[code];
    expect(fixture.code).toBe(code);
    expect(fixture.severity).toBe(entry.defaultSeverity);
    expect(fixture.translations).toBeUndefined();
    expect(fixture.expected.text).not.toBe(
      english.fallbacks.invalidParameters.replace("{code}", code),
    );
  }
});

test("declared problem codes have golden messages at their Rust default severity", () => {
  const declarations = [
    "crates/fl-domain/src/diagnostics.rs",
    "crates/fl-engine/src/problems/mod.rs",
    "plugins/webhook/src/lib.rs",
    "plugins/home-assistant/src/lib.rs",
  ];
  const definition =
    /pub const [A-Z0-9_]+:\s*\(ProblemCode,\s*Severity\)\s*=\s*\(\s*ProblemCode\("([a-z0-9_.]+)"\),\s*Severity::([A-Za-z]+),?\s*\)/gu;

  for (const file of declarations) {
    const source = readFileSync(
      new URL(`../../../../${file}`, import.meta.url),
      "utf8",
    );
    const registered = [...source.matchAll(definition)];
    expect(
      registered.length,
      `Missing ProblemCode declarations in ${file}`,
    ).toBeGreaterThan(0);
    for (const [, code, severity] of registered) {
      expect(
        Object.hasOwn(english.messages, code),
        `Missing catalog entry for ${code}`,
      ).toBe(true);
      expect(
        cases[code]?.severity,
        `Missing golden message or severity mismatch for ${code}`,
      ).toBe(severity);
    }
  }
});
