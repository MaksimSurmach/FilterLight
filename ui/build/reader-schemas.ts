import { outputReaderMetadata } from "../src/generated/output-readers";

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function replaceAtPath(
  value: unknown,
  path: readonly string[],
  replacement: unknown,
): unknown {
  const [key, ...rest] = path;
  if (key === undefined) return replacement;
  if (Array.isArray(value) && Object.hasOwn(value, key)) {
    return value.map((child, index) =>
      String(index) === key ? replaceAtPath(child, rest, replacement) : child,
    );
  }
  if (isRecord(value) && Object.hasOwn(value, key)) {
    return { ...value, [key]: replaceAtPath(value[key], rest, replacement) };
  }
  throw new Error(
    "Output reader metadata does not match the canonical schemas.",
  );
}

export function readerSchemas(canonicalSchemas: ReadonlyMap<string, object>) {
  const documents = new Map(canonicalSchemas);
  for (const patch of outputReaderMetadata.patches) {
    const current = documents.get(patch.schemaId);
    const projection = replaceAtPath(current, patch.path, patch.value);
    if (!isRecord(projection)) {
      throw new Error("Output reader schema is missing.");
    }
    documents.set(patch.schemaId, projection);
  }
  return documents;
}
