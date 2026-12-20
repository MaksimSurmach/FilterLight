import { globSync, readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import Ajv from "ajv";
import standaloneCode from "ajv/dist/standalone";
import addFormats from "ajv-formats";
import type { Plugin } from "vite";
import { outputReaderMetadata } from "../src/generated/output-readers";
import { readerSchemas } from "./reader-schemas";

const strict = "virtual:filterlight-strict-contracts";
const compatible = "virtual:filterlight-output-contracts";
const schemaFolder = fileURLToPath(new URL("../../schemas/", import.meta.url));

export function standaloneContracts(): Plugin {
  return {
    name: "filterlight-contracts",
    resolveId(id) {
      if (id === strict || id === compatible) return `\0${id}`;
    },
    load(id) {
      if (id !== `\0${strict}` && id !== `\0${compatible}`) return;
      const documents = new Map<string, object>();
      for (const relativePath of globSync("**/*.schema.json", {
        cwd: schemaFolder,
      }).sort()) {
        const path = relativePath.replaceAll("\\", "/");
        const filename = schemaFolder + path;
        this.addWatchFile(filename);
        const value: object = JSON.parse(readFileSync(filename, "utf8"));
        documents.set(`https://filterlight.local/schemas/${path}`, value);
      }
      const projected = id === `\0${compatible}`;
      const ajv = new Ajv({
        strict: true,
        allErrors: true,
        code: { esm: true, source: true },
      });
      addFormats(ajv);
      for (const [name, schema] of projected
        ? readerSchemas(documents)
        : documents) {
        ajv.addSchema(schema, name);
      }
      const roots = projected
        ? Object.keys(outputReaderMetadata.roots)
        : [...documents.keys()];
      const entries = roots.map(
        (name, index) => [`contract${index}`, name] as const,
      );
      const code = standaloneCode(ajv, Object.fromEntries(entries));
      return (
        esmRuntimeImports(code) +
        `\nexport default new Map([${entries.map(([key, name]) => `[${JSON.stringify(name)},${key}]`).join(",")}]);\n`
      );
    },
  };
}

function esmRuntimeImports(code: string) {
  // Ajv standalone's ESM option emits ESM exports but retains require calls
  // for its own primitive helpers and bundled formats. Expose those module
  // dependencies as static imports so the same output serves build and dev.
  const helpers = new Map<string, string>();
  const output = code.replace(
    /require\("((?:ajv|ajv-formats)\/[^"]+)"\)\.([A-Za-z]+)\b/g,
    (_, path: string, member: string) => {
      const name = helpers.get(path) ?? `runtimeHelper${helpers.size}`;
      helpers.set(path, name);
      return member === "default"
        ? `(${name}.default?.default ?? ${name}.default)`
        : `(${name}.${member} ?? ${name}.default?.${member})`;
    },
  );
  const imports = [...helpers].map(
    ([path, name]) =>
      `import * as ${name} from ${JSON.stringify(`${path}.js`)};`,
  );
  return `${imports.join("\n")}\n${output}`;
}
