import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { createContractReader } from "./contract-reader";
import { createContractValidator } from "./contract-validation";

interface ReaderCase {
  fixture: string;
  path: string;
  value: unknown;
  expected?: unknown;
  reject?: boolean;
}

const root = new URL("../../", import.meta.url);

function loadJson(path: string): unknown {
  return JSON.parse(readFileSync(new URL(path, root), "utf8"));
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function isReaderCase(value: unknown): value is ReaderCase {
  return (
    isRecord(value) &&
    typeof value.fixture === "string" &&
    typeof value.path === "string" &&
    Object.hasOwn(value, "value") &&
    (value.reject === true || Object.hasOwn(value, "expected"))
  );
}

const fixtureCases = loadJson("schemas/fixtures/output-cases.json");
if (
  !Array.isArray(fixtureCases) ||
  !fixtureCases.length ||
  !fixtureCases.every(isReaderCase)
) {
  throw new Error("Missing shared output reader cases.");
}

function pointerSegments(pointer: string) {
  return pointer
    .slice(1)
    .split("/")
    .map((part) => part.replaceAll("~1", "/").replaceAll("~0", "~"));
}

function replace(
  value: unknown,
  segments: readonly string[],
  replacement: unknown,
): unknown {
  const [key, ...rest] = segments;
  if (key === undefined) return replacement;
  if (Array.isArray(value) && Object.hasOwn(value, key)) {
    return value.map((child, index) =>
      String(index) === key ? replace(child, rest, replacement) : child,
    );
  }
  if (isRecord(value) && Object.hasOwn(value, key)) {
    return { ...value, [key]: replace(value[key], rest, replacement) };
  }
  throw new Error("Invalid output fixture replacement path.");
}

const schemaId = (name: string) =>
  `https://filterlight.local/schemas/${name}.schema.json`;
const loadFixture = (fixture: string) =>
  loadJson(`tests/contracts/fixtures/${fixture}`);

describe("contracts output reader", () => {
  const reader = createContractReader();
  const strict = createContractValidator();

  for (const [index, fixture] of fixtureCases.entries()) {
    it(`reads shared case ${index} ${fixture.fixture}${fixture.path}`, () => {
      const fixtureInput = loadFixture(fixture.fixture);
      const pointer = pointerSegments(fixture.path);
      const input = replace(fixtureInput, pointer, fixture.value);
      const unchanged = structuredClone(input);
      const family = fixture.fixture.split("/").slice(0, 2).join("/");
      const id = schemaId(family);

      expect(strict.validate(id, fixtureInput).isValid).toBe(true);
      expect(strict.validate(id, input).isValid).toBe(false);

      const result = reader.read(id, input);
      if (fixture.reject) {
        expect(result.isValid).toBe(false);
      } else {
        expect(result).toEqual({
          isValid: true,
          value: replace(fixtureInput, pointer, fixture.expected),
          requiresSnapshot: family === "domain/state-delta",
        });
      }
      expect(input).toEqual(unchanged);
    });
  }

  it("preserves additive properties on plugins while registration stays strict", () => {
    const original = loadFixture(
      "plugins/plugin-manifest/valid/home-assistant.json",
    );
    if (!isRecord(original)) throw new Error("Expected plugin fixture object.");
    const input = { ...original, futureField: { kind: "FutureKind" } };
    const id = schemaId("plugins/plugin-manifest");

    expect(strict.validate(id, input).isValid).toBe(false);
    expect(reader.read(id, input)).toEqual({
      isValid: true,
      value: input,
      requiresSnapshot: false,
    });
  });

  it("keeps checking known plugin kinds and accepts new kinds without old branch rules", () => {
    const original = loadFixture(
      "plugins/plugin-manifest/valid/home-assistant.json",
    );
    if (!isRecord(original)) throw new Error("Expected plugin fixture object.");
    const id = schemaId("plugins/plugin-manifest");
    const input = { ...original, kind: "FutureKind" };

    expect(reader.read(id, { ...original, kind: "source" }).isValid).toBe(
      false,
    );
    expect(reader.read(id, input)).toEqual({
      isValid: true,
      value: { ...original, kind: "Unknown" },
      requiresSnapshot: false,
    });
  });
});
