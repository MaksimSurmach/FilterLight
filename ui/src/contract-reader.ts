import {
  contractValidator,
  createContractValidator,
  type FieldViolation,
} from "./contract-validation";
import outputValidators from "virtual:filterlight-output-contracts";
import { outputReaderMetadata } from "./generated/output-readers";

type Normalizer =
  | { readonly values: readonly string[] }
  | { readonly fields: Readonly<Record<string, string>> }
  | { readonly items: string }
  | {
      readonly tag: string;
      readonly variants: Readonly<Record<string, string | null>>;
      readonly requiresSnapshot: boolean;
    };

export interface OutputReaderMetadata {
  readonly fallback: string;
  readonly roots: Readonly<Record<string, string | null>>;
  readonly normalizers: Readonly<Record<string, Normalizer>>;
  readonly patches: readonly {
    readonly schemaId: string;
    readonly path: readonly string[];
    readonly value: unknown;
  }[];
}

export type OutputReadResult =
  | {
      readonly isValid: true;
      readonly value: unknown;
      readonly requiresSnapshot: boolean;
    }
  | { readonly isValid: false; readonly violations: readonly FieldViolation[] };

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function normalize(
  route: string | null,
  value: unknown,
  status: { requiresSnapshot: boolean },
): unknown {
  if (route === null) return value;
  const instruction = outputReaderMetadata.normalizers[route];
  if ("values" in instruction) {
    return typeof value === "string" && !instruction.values.includes(value)
      ? outputReaderMetadata.fallback
      : value;
  }
  if ("items" in instruction && Array.isArray(value)) {
    return value.map((child) => normalize(instruction.items, child, status));
  }
  if (!isRecord(value)) return value;

  if ("tag" in instruction) {
    const token = value[instruction.tag];
    if (
      typeof token === "string" &&
      Object.hasOwn(instruction.variants, token)
    ) {
      return normalize(instruction.variants[token], value, status);
    }
    status.requiresSnapshot ||= instruction.requiresSnapshot;
    return { [instruction.tag]: outputReaderMetadata.fallback };
  }
  if ("fields" in instruction) {
    const result = { ...value };
    for (const [field, next] of Object.entries(instruction.fields)) {
      if (Object.hasOwn(value, field))
        result[field] = normalize(next, value[field], status);
    }
    return result;
  }
  return value;
}

/** Reads an API output without passing client-only fallback values to writers. */
export function createContractReader() {
  const strict = createContractValidator();
  const compatible = contractValidator(outputValidators);

  return {
    read(schemaId: string, value: unknown): OutputReadResult {
      const isReaderRoot = Object.hasOwn(outputReaderMetadata.roots, schemaId);
      const validation = (isReaderRoot ? compatible : strict).validate(
        schemaId,
        value,
      );
      if (!validation.isValid) {
        return { isValid: false, violations: validation.violations };
      }

      const status = { requiresSnapshot: false };
      return {
        isValid: true,
        value: isReaderRoot
          ? normalize(outputReaderMetadata.roots[schemaId], value, status)
          : value,
        requiresSnapshot: status.requiresSnapshot,
      };
    },
  };
}
