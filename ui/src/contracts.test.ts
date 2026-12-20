import { readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "vitest";
import {
  createContractValidator,
  decode,
  InvalidContractParams,
} from "./contract-validation";

const prefix = "https://filterlight.local/schemas/";
const fixtureRoot = new URL("../../tests/contracts/fixtures/", import.meta.url);

const validator = createContractValidator();
const paths = import.meta.glob("../../schemas/**/*.schema.json");
const schemaIds = Object.keys(paths).map(
  (path) => prefix + path.slice("../../schemas/".length),
);

test.each(["valid", "invalid"])(
  "matches every %s contract fixture",
  (verdict) => {
    expect(schemaIds.length).toBeGreaterThan(0);
    for (const id of schemaIds) {
      const stem = id.slice(prefix.length, -".schema.json".length);
      const dir = new URL(`${stem}/${verdict}/`, fixtureRoot);
      const files = readdirSync(dir).filter((file) => file.endsWith(".json"));
      expect(files.length, stem).toBeGreaterThan(0);
      for (const file of files) {
        const fixture: unknown = JSON.parse(
          readFileSync(new URL(file, dir), "utf8"),
        );
        expect(
          validator.validate(id, fixture).isValid,
          join(stem, verdict, file),
        ).toBe(verdict === "valid");
      }
    }
  },
);

test("rejects malformed contract params and returns only safe instance paths", () => {
  const id = "https://filterlight.local/schemas/domain/session-id.schema.json";
  const value = { pid: "fixture" };
  expect(validator.validate(id, value).violations).toContainEqual({
    path: "/pid",
  });
  expect(() => decode(id, value, validator)).toThrow(InvalidContractParams);
});

test("preserves exact timestamp text and validates additive response fields", () => {
  const time = "2026-12-20T12:36:27.123456789Z";
  const sessionId =
    "https://filterlight.local/schemas/domain/session-id.schema.json";
  const session = decode(
    sessionId,
    { pid: 42, processStartTime: time },
    validator,
  );
  expect(session.processStartTime).toBe(time);
  const rpcId = "https://filterlight.local/schemas/rpc/response.schema.json";
  const result = decode(
    rpcId,
    { jsonrpc: "2.0", id: 42, result: null, newerField: "ignored" },
    validator,
  );
  expect(result.result).toBeNull();
});
