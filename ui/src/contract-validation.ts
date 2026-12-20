import type { ValidateFunction } from "ajv";
import strictValidators from "virtual:filterlight-strict-contracts";
import type { SchemaTypes } from "./generated/contracts";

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

export function createContractValidator(): ContractValidator {
  return contractValidator(strictValidators);
}

export function contractValidator(
  validators: ReadonlyMap<string, ValidateFunction>,
): ContractValidator {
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
