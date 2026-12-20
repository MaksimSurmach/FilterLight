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
