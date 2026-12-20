import fs from "node:fs";
import path from "node:path";

function files(directory) {
  return fs.readdirSync(directory, { recursive: true })
    .filter((name) => name.endsWith(".schema.json")).sort();
}

const escape = (segment) => segment.replaceAll("~", "~0").replaceAll("/", "~1");
const unescape = (segment) => segment.replaceAll("~1", "/").replaceAll("~0", "~");
const pointer = (segments) => segments.map((segment) => "/" + escape(segment)).join("");
const segments = (location) => location ? location.slice(1).split("/").map(unescape) : [];

export function buildOutputReaders(documents, policy) {
  const inventory = [...policy.strict, ...Object.keys(policy.roots)];
  if (new Set(inventory).size !== inventory.length || inventory.length !== documents.size ||
      inventory.some((name) => !documents.has(name))) {
    throw new Error("Classify each schema exactly once as a strict or reader root.");
  }
  if (typeof policy.fallback !== "string" || !policy.fallback) {
    throw new Error("The output reader fallback must be a nonempty string.");
  }

  const documentsById = new Map(
    Array.from(documents, ([name, schema]) => [schema.$id, { name, schema }]),
  );
  const enumLocations = new Map();
  const unionLocations = new Map();
  const patches = [];
  const normalizers = {};
  const reached = new Set();

  function locate(ref, schemaId) {
    const url = new URL(ref, schemaId);
    const location = segments(decodeURIComponent(url.hash.slice(1)));
    url.hash = "";
    const document = documentsById.get(url.href);
    if (!document) throw new Error("Unresolved reader schema " + url.href);

    const node = location.reduce((parent, key) => parent?.[key], document.schema);
    if (node === undefined) throw new Error("Unresolved reader pointer " + ref);
    return { schemaId: url.href, id: document.name + "#" + pointer(location), node, location };
  }

  for (const [name, locations] of Object.entries(policy.roots)) {
    const document = documents.get(name);
    if (!document) throw new Error("Unknown output root " + name);

    for (const location of locations) {
      const field = locate("#" + location, document.$id);
      const { enum: values, ...other } = field.node;
      if (other.type !== "string" || !values?.length ||
          !values.every((value) => typeof value === "string" && value.length)) {
        throw new Error("Expected string enum at " + field.id);
      }
      enumLocations.set(field.id, values);
      patches.push({
        schemaId: field.schemaId,
        path: field.location,
        value: { ...other, minLength: Math.max(other.minLength ?? 0, 1) },
      });
    }
  }

  for (const [address, tag] of Object.entries(policy.taggedUnions)) {
    const [name, location] = address.split("#");
    const document = documents.get(name);
    if (!document || !Object.hasOwn(policy.roots, name)) {
      throw new Error("Unknown output union root " + name);
    }
    const union = locate("#" + location, document.$id);
    const branches = new Map();
    for (const variant of union.node.oneOf) {
      const branch = locate(variant.$ref, union.schemaId);
      const token = branch.node.properties[tag].const;
      if (typeof token !== "string" || !token || branches.has(token)) {
        throw new Error("Expected unique string discriminator at " + branch.id);
      }
      branches.set(token, branch);
    }
    unionLocations.set(union.id, { tag, branches });
    patches.push({
      schemaId: union.schemaId,
      path: [...union.location, "oneOf"],
      value: [...union.node.oneOf, {
        type: "object",
        required: [tag],
        properties: { [tag]: { type: "string", minLength: 1, not: { enum: [...branches.keys()] } } },
      }],
    });
  }

  // An existing else branch remains authoritative for all recognized values.
  // An unfamiliar value cannot be assumed to belong to that older variant.
  function guardEnumElse(field, rule) {
    const condition = rule.node.if?.properties;
    if (!condition || !Object.hasOwn(rule.node, "else")) return;
    const keys = Object.keys(condition);
    if (keys.length !== 1) return;
    const [key] = keys;
    if (!field.node.properties?.[key] || typeof condition[key]?.const !== "string") return;
    const enumField = locate("#" + pointer([...field.location, "properties", key]), field.schemaId);
    const values = enumLocations.get(enumField.id);
    if (!values) return;
    patches.push({
      schemaId: field.schemaId,
      path: [...rule.location, "else"],
      value: { anyOf: [
        { not: { properties: { [key]: { enum: values } }, required: [key] } },
        rule.node.else,
      ] },
    });
  }

  // The present conditional enums are identical to the declared enum on the
  // same property. Verify that property normalization also covers these cases.
  function checkConditionalEnums(field, rule, index) {
    for (const key of Object.keys(rule.then?.properties ?? {})) {
      const conditional = locate("#" + pointer([
        ...field.location, "allOf", String(index), "then", "properties", key,
      ]), field.schemaId);
      const values = enumLocations.get(conditional.id);
      if (!values) continue;
      const base = locate("#" + pointer([...field.location, "properties", key]), field.schemaId);
      if (JSON.stringify(values) !== JSON.stringify(enumLocations.get(base.id))) {
        throw new Error("Conditional reader enum differs from its property at " + conditional.id);
      }
      reached.add(conditional.id);
    }
  }

  function build(field) {
    if (Object.hasOwn(normalizers, field.id)) return normalizers[field.id] === null ? null : field.id;
    if (!field.node || typeof field.node !== "object") return null;
    if (field.node.$ref) return build(locate(field.node.$ref, field.schemaId));

    const values = enumLocations.get(field.id);
    if (values) {
      reached.add(field.id);
      normalizers[field.id] = { values };
      return field.id;
    }

    normalizers[field.id] = null;
    const union = unionLocations.get(field.id);
    if (union) {
      const variants = Object.fromEntries([...union.branches].map(([token, branch]) => [token, build(branch)]));
      normalizers[field.id] = {
        tag: union.tag, variants,
        requiresSnapshot: field.id === "domain/state-delta#/definitions/change",
      };
      return field.id;
    }

    if (field.node.additionalProperties === false) {
      patches.push({ schemaId: field.schemaId, path: [...field.location, "additionalProperties"], value: true });
    }

    const child = (suffix) => locate("#" + pointer([...field.location, ...suffix]), field.schemaId);
    if (field.node.items && !Array.isArray(field.node.items)) {
      const items = build(child(["items"]));
      if (items) normalizers[field.id] = { items };
    }
    if (field.node.properties) {
      const entries = Object.keys(field.node.properties)
        .map((key) => [key, build(child(["properties", key]))])
        .filter(([, route]) => route);
      if (entries.length) normalizers[field.id] = { fields: Object.fromEntries(entries) };
    }
    guardEnumElse(field, field);
    field.node.allOf?.forEach((rule, index) => {
      guardEnumElse(field, child(["allOf", String(index)]));
      checkConditionalEnums(field, rule, index);
    });
    return normalizers[field.id] === null ? null : field.id;
  }

  const roots = {};
  for (const name of Object.keys(policy.roots)) {
    const { $id } = documents.get(name);
    roots[$id] = build(locate("", $id));
  }
  for (const id of enumLocations.keys()) {
    if (!reached.has(id)) throw new Error("Reader enum lacks a normalization route at " + id);
  }
  return {
    fallback: policy.fallback,
    roots,
    normalizers: Object.fromEntries(Object.entries(normalizers).filter(([, node]) => node !== null)),
    patches,
  };
}

export function generateOutputReaders(schemaDir, policy, output, formatTypeScript) {
  const documents = new Map(files(schemaDir).map((file) => [
    file.split(path.sep).join("/").slice(0, -".schema.json".length),
    JSON.parse(fs.readFileSync(path.join(schemaDir, file), "utf8")),
  ]));
  const metadata = buildOutputReaders(documents, policy);
  const tsFile = "ui/src/generated/output-readers.ts";
  const ts = "// Generated by tools/contracts/output-readers.mjs.\n" +
    'import type { OutputReaderMetadata } from "../contract-reader";\n\n' +
    "export const outputReaderMetadata: OutputReaderMetadata = " + JSON.stringify(metadata, null, 2) + ";\n";
  output(tsFile, formatTypeScript(ts, tsFile));

  const cs = "// Generated by tools/contracts/output-readers.mjs.\n" +
    "namespace FilterLight.Contracts;\n\n" +
    "internal static class OutputReaderData\n{\n" +
    "    internal const string Json = \"\"\"\n" +
    JSON.stringify(metadata, null, 2).split("\n").map((line) => "        " + line).join("\n") +
    "\n        \"\"\";\n}\n";
  output("host/FilterLight.Contracts/Generated/OutputReaders.g.cs", cs);
}
