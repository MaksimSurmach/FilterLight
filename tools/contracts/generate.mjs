import { spawnSync } from "node:child_process";
import { mkdirSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import path from "node:path";
import Ajv from "ajv";
import addFormats from "ajv-formats";
import { InputData, JSONSchemaInput, JSONSchemaStore, quicktype } from "quicktype-core";
import { generateOutputReaders } from "./output-readers.mjs";

const draft7 = "http://json-schema.org/draft-07/schema#";
const schemaBaseId = "https://filterlight.local/schemas/";
const repo = path.resolve(import.meta.dirname, "../..");
const schemaDir = path.join(repo, "schemas");
const args = process.argv.slice(2);
if (args.length > 1 || (args.length === 1 && args[0] !== "--check")) {
  throw new Error("Usage: generate.mjs [--check]");
}
const check = args[0] === "--check";

const schemas = readdirSync(schemaDir, { recursive: true })
  .filter((name) => name.endsWith(".schema.json"))
  .map((name) => name.split(path.sep).join("/"))
  .sort()
  .map((file) => readSchema(file));
if (schemas.length === 0) throw new Error("No contract schemas found.");

function readSchema(file) {
  const schema = JSON.parse(readFileSync(path.join(schemaDir, file), "utf8"));
  if (schema.$id !== schemaBaseId + file || schema.$schema !== draft7 ||
      !/^[A-Z][A-Za-z0-9]+$/.test(schema.title)) {
    throw new Error("Invalid schema ID, dialect or title in " + file);
  }
  return { file, schema };
}

const validator = new Ajv({ strict: true });
addFormats(validator);
for (const { schema } of schemas) validator.addSchema(schema);
for (const { schema } of schemas) validator.getSchema(schema.$id);

const supportedKeywords = new Set([
  "$id", "$schema", "$ref", "title", "description", "type", "default",
  "const", "enum", "required", "properties", "propertyNames", "additionalProperties",
  "definitions", "items", "minItems", "maxItems", "uniqueItems", "anyOf", "allOf",
  "oneOf", "minProperties", "maxProperties", "minimum", "maximum", "minLength",
  "maxLength", "pattern", "format", "if", "then", "else", "not", "dependencies",
]);
const validationOnly = new Set([
  "propertyNames", "minProperties", "maxProperties", "minItems", "maxItems",
  "uniqueItems", "minimum", "maximum", "minLength", "maxLength", "pattern",
  "format", "if", "then", "else", "not", "dependencies", "default",
]);

// DTOs describe representations. The unchanged canonical schemas enforce constraints.
function dtoSchema(schema) {
  if (typeof schema === "boolean") return schema;
  const dto = {};
  for (const [key, value] of Object.entries(schema)) {
    if (!supportedKeywords.has(key)) {
      throw new Error("Unsupported DTO projection keyword " + key);
    }
    if (validationOnly.has(key) || (key === "oneOf" && schema.title === "RpcResponse")) {
      continue;
    }
    switch (key) {
      case "properties":
      case "definitions":
        dto[key] = Object.fromEntries(
          Object.entries(value)
            .filter(([name, child]) => key !== "properties" || child !== false || schema.required?.includes(name))
            .map(([name, child]) => [name, dtoSchema(child)]),
        );
        break;
      case "allOf":
      case "anyOf":
      case "oneOf":
        dto[key] = value.map(dtoSchema);
        break;
      case "items":
      case "additionalProperties":
        dto[key] = dtoSchema(value);
        break;
      default:
        dto[key] = value;
    }
  }
  if (Number.isSafeInteger(dto.const) && dto.type === undefined) dto.type = "integer";
  return dto;
}

const projected = new Map(
  schemas.map(({ schema }) => [schema.$id, dtoSchema(schema)]),
);
// Manifest schemas describe opaque JSON Schema documents. Preserve all keywords for the
// plugin validator rather than constructing an incomplete typed copy of each schema.
const manifest = projected.get(schemaBaseId + "plugins/plugin-manifest.schema.json");
manifest.definitions.objectSchema = { type: "object", additionalProperties: true };

class LocalSchemaStore extends JSONSchemaStore {
  async fetch(uri) {
    if (!projected.has(uri)) throw new Error("Unresolved schema: " + uri);
    return projected.get(uri);
  }
}

async function generate(lang, rendererOptions) {
  const types = new JSONSchemaInput(new LocalSchemaStore());
  for (const { schema } of schemas) {
    await types.addSource({
      name: schema.title,
      schema: JSON.stringify(projected.get(schema.$id)),
      uris: [schema.$id],
    });
  }
  const inputData = new InputData();
  inputData.addInput(types);
  const output = await quicktype({ inputData, lang, rendererOptions });
  return output.lines.join("\n");
}

function format(command, args, input, cwd = repo) {
  const result = spawnSync(command, args, { input, encoding: "utf8", maxBuffer: 8 * 1024 * 1024, cwd });
  if (result.error) throw result.error;
  if (result.status !== 0) throw new Error(command + " failed to format generated code. " + result.stderr);
  return result.stdout.replaceAll("\r\n", "\n");
}

function write(relativeFile, contents) {
  const destination = path.join(repo, relativeFile);
  if (check) {
    let current;
    try {
      current = readFileSync(destination, "utf8").replaceAll("\r\n", "\n");
    } catch (error) {
      if (error.code !== "ENOENT") throw error;
    }
    if (current !== contents) throw new Error("Stale generated file: " + relativeFile);
  } else {
    mkdirSync(path.dirname(destination), { recursive: true });
    writeFileSync(destination, contents);
  }
}

const header = "// Generated by tools/contracts/generate.ps1. Do not edit.\n\n";
const rust = await generate("rust", {
  "skip-serializing-none": true,
  "leading-comments": false,
  "derive-debug": false,
});
// Serde's default Option deserialization collapses explicit JSON null into None.
const rustResult = "    pub result: Option<serde_json::Value>,";
if (!rust.includes(rustResult)) throw new Error("Unexpected Rust RPC result representation.");
const rustDto = rust.replaceAll("    pub params: Option<Params>,", '    #[serde(skip_serializing_if = "Option::is_none")]\n    pub params: Option<Params>,').replace(
  rustResult,
  '    #[serde(default, deserialize_with = "super::deserialize_present_value", skip_serializing_if = "Option::is_none")]\n' + rustResult,
);
const rustfmt = (source) => format("rustfmt", ["--emit", "stdout", "--edition", "2024"], source);
write("crates/fl-contracts/src/generated.rs", rustfmt(header + rustDto.replace("GameView(GameView),", "GameView(Box<GameView>),")));

const rustCatalog = schemas.map(({ file, schema }) =>
  '    ("' + schema.$id + '", include_str!("../../../schemas/' + file + '")),',
).join("\n");
write("crates/fl-contracts/src/generated_schemas.rs", rustfmt(
  header + "pub(super) const SCHEMAS: &[(&str, &str)] = &[\n" + rustCatalog + "\n];\n",
));

const csharp = await generate("cs", {
  framework: "SystemTextJson",
  namespace: "FilterLight.Contracts.Generated",
  "csharp-version": "8",
  features: "attributes-only",
  "check-required": true,
});
const csResult = '        [JsonPropertyName("result")]\n        public object? Result { get; set; }';
if (!csharp.includes(csResult)) throw new Error("Unexpected managed RPC result representation.");
const managedDto = csharp.replace(
  csResult,
  '        [JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingDefault)]\n' +
    '        [JsonPropertyName("result")]\n        public JsonElement Result { get; set; }',
).replace(/(\[JsonRequired\]\n(?: +\[[^\n]*\]\n)* +public )/g, "$1required ")
// A null token is handled according to the generated converter's union shape.
  .replace(/(var \w+ = reader\.GetString\(\));/g, '$1 ?? throw new JsonException();');
write("host/FilterLight.Contracts/Generated/Contracts.g.cs",
  "// <auto-generated />\n#nullable enable\n" + header + managedDto.replace(/[ \t]+(?=\n)/g, ""),
);

const typescript = await generate("typescript", {
  "just-types": true,
  "prefer-unions": true,
  "prefer-unknown": true,
});
const tsDto = typescript.replace(/^type SecretRef = /m, "export type SecretRef = ");
const tsContracts = new Map(
  [...tsDto.matchAll(/^export (?:interface|type) (\w+)/gm)].map(([, name]) => [name.toLowerCase(), name]),
);
const tsCatalog = schemas.map(({ schema }) => {
  const name = tsContracts.get(schema.title.toLowerCase());
  if (!name) throw new Error("Missing TypeScript DTO for " + schema.title);
  return '  "' + schema.$id + '": ' + name + ";";
}).join("\n");
const tsSource = header + tsDto + "\nexport interface SchemaTypes {\n" + tsCatalog + "\n}\n";
const biome = path.join(import.meta.dirname, "node_modules/@biomejs/biome/bin/biome");
function formatTypeScript(source, file) {
  const relativeFile = file.slice("ui/".length);
  return format(process.execPath, [biome, "format", "--stdin-file-path", relativeFile], source, path.join(repo, "ui"));
}
write("ui/src/generated/contracts.ts", formatTypeScript(tsSource, "ui/src/generated/contracts.ts"));

const readerPolicy = JSON.parse(readFileSync(path.join(schemaDir, "fixtures/output-readers.json"), "utf8"));
generateOutputReaders(schemaDir, readerPolicy, write, formatTypeScript);
console.log((check ? "Verified" : "Generated") + " DTOs for " + schemas.length + " contracts.");
