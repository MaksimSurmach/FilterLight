/// <reference types="vite/client" />

import Ajv, { type ValidateFunction } from "ajv";
import addFormats from "ajv-formats";
import type { SchemaTypes } from "./generated/contracts";

const schemaPrefix = "https://filterlight.local/schemas/";
const schemaFiles = import.meta.glob<object>("../../schemas/**/*.schema.json", {
  eager: true,
  import: "default",
});

export const canonicalSchemas: ReadonlyMap<string, object> = new Map(
  Object.entries(schemaFiles).map(([file, schema]) => [
    schemaPrefix + file.slice("../../schemas/".length),
    schema,
  ]),
);

export interface FieldViolation {
  readonly path: string;
}

export interface ValidationResult {
  readonly isValid: boolean;
  readonly violations: readonly FieldViolation[];
}

export interface ContractValidator {
  validate(schemaId: string, value: unknown): ValidationResult;
  isValid<K extends keyof SchemaTypes>(
    schemaId: K,
    value: unknown,
  ): value is SchemaTypes[K];
}

export class InvalidContractParams extends Error {
  readonly code = "rpc.invalid_params";

  constructor(readonly violations: readonly FieldViolation[]) {
    super("The contract input is invalid.");
  }
}

export function createContractValidator(
  documents: ReadonlyMap<string, object> = canonicalSchemas,
): ContractValidator {
  const ajv = new Ajv({ strict: true, allErrors: true });
  addFormats(ajv);
  for (const [id, schema] of documents) ajv.addSchema(schema, id);

  const validators = new Map<string, ValidateFunction>();
  for (const id of documents.keys()) {
    const validate = ajv.getSchema(id);
    if (!validate) throw new Error("Unregistered contract schema.");
    validators.set(id, validate);
  }

  function resolve(id: string): ValidateFunction {
    const validate = validators.get(id);
    if (!validate) throw new Error("Unregistered contract schema.");
    return validate;
  }

  return {
    validate(id, value) {
      const validator = resolve(id);
      const isValid = validator(value);
      const paths = new Set(
        validator.errors?.map((error) => error.instancePath),
      );
      return {
        isValid,
        violations: [...paths].sort().map((path) => ({ path })),
      };
    },
    isValid<K extends keyof SchemaTypes>(
      id: K,
      value: unknown,
    ): value is SchemaTypes[K] {
      return resolve(id)(value);
    },
  };
}

export function decode<K extends keyof SchemaTypes>(
  schemaId: K,
  value: unknown,
  validator: ContractValidator,
): SchemaTypes[K] {
  if (validator.isValid(schemaId, value)) return value;
  throw new InvalidContractParams(
    validator.validate(schemaId, value).violations,
  );
}
