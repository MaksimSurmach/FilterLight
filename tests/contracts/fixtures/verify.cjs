const fs = require("node:fs");
const path = require("node:path");
const assert = require("node:assert/strict");
const Ajv = require("ajv");
const addFormats = require("ajv-formats");

const ajv = new Ajv({ strict: true, allErrors: true });
addFormats(ajv);
const root = path.resolve(__dirname, "../../../schemas");
const read = file => JSON.parse(fs.readFileSync(file, "utf8"));
const files = (dir, suffix) => fs.readdirSync(dir, { recursive: true })
  .filter(name => name.endsWith(suffix)).sort();

const contracts = new Map();
for (const file of files(root, ".schema.json")) {
  const name = file.replaceAll(path.sep, "/").slice(0, -".schema.json".length);
  const schema = read(path.join(root, file));
  if (schema.$id !== `https://filterlight.local/schemas/${name}.schema.json`) {
    throw new Error(`Unexpected schema id in ${file}`);
  }
  ajv.addSchema(schema);
  contracts.set(name, schema.$id);
}
if (!contracts.size) throw new Error("Missing contract schemas");

const pending = new Set();
for (const entry of fs.readdirSync(__dirname, { withFileTypes: true })) {
  if (!entry.isDirectory() || entry.name === "node_modules") continue;
  for (const file of files(path.join(__dirname, entry.name), ".json")) {
    pending.add(path.join(entry.name, file));
  }
}
let count = 0;
for (const [name, id] of contracts) {
  const validate = ajv.getSchema(id);
  for (const kind of ["valid", "invalid"]) {
    const prefix = path.join(name, kind) + path.sep;
    const cases = [...pending].filter(file => file.startsWith(prefix));
    if (!cases.length) throw new Error(`Missing ${kind} fixtures for ${name}`);
    for (const file of cases) {
      const value = read(path.join(__dirname, file));
      if (validate(value) !== (kind === "valid")) {
        throw new Error(`${file}: expected ${kind}. ${ajv.errorsText(validate.errors)}`);
      }
      pending.delete(file);
      count++;
    }
  }
}
if (pending.size) throw new Error(`Orphan fixtures: ${[...pending]}`);

// Keep these semantic examples visible even if a fixture is moved or removed.
const context = read(path.join(__dirname, "domain/game-context/valid/unknown-flags.json"));
const roundTrip = JSON.parse(JSON.stringify(context));
assert.equal(roundTrip.isTown, "Unknown");
assert.equal(roundTrip.isHideout, "Unknown");
const trace = read(path.join(__dirname, "domain/run-trace/valid/mixed-delivery-results.json"));
const validateTrace = ajv.getSchema(contracts.get("domain/run-trace"));
trace.intents = Array.from({ length: 32 }, (_, i) => ({
  ...trace.intents[0], intentId: `intent-${i}`,
}));
assert.equal(validateTrace(trace), true);
trace.intents.push({ ...trace.intents[0], intentId: "intent-32" });
assert.equal(validateTrace(trace), false);
assert.ok(validateTrace.errors.some(error => error.keyword === "maxItems"));
const methods = read(path.join(root, "rpc/ui-method.schema.json")).enum;
const inventory = fs.readFileSync(path.join(root, "README.md"), "utf8")
  .split("| Area | Methods |")[1].split("FFI-only methods")[0];
const documented = [...inventory.matchAll(/\x60([^\x60]+)\x60/g)].map(match => match[1]);
assert.deepEqual(documented.sort(), [...methods].sort(), "RPC inventory drift");

// Keep the compatibility inventory tied to actual schema nodes. The generated
// client decoders separately exercise fallback behavior in the reader corpus.
const policy = read(path.join(root, "fixtures/output-readers.json"));
const readers = read(path.join(root, "fixtures/output-cases.json"));
assert.deepEqual([...policy.strict, ...Object.keys(policy.roots)].sort(),
  [...contracts.keys()].sort(), "Classify each schema exactly once as strict or reader root");
function pointerKeys(pointer) {
  assert.match(pointer, /^\/(?:[^~]|~[01])*$/u);
  return pointer.slice(1).split("/").map(key => key.replaceAll("~1", "/").replaceAll("~0", "~"));
}
assert.deepEqual(pointerKeys("/a~1b/~0/~01"), ["a/b", "~", "~1"]);
function enumLocations(value, pointer = "") {
  if (!value || typeof value !== "object") return [];
  if (Array.isArray(value.enum)) return [pointer];
  return Object.entries(value).flatMap(([key, child]) =>
    enumLocations(child, pointer + "/" + key.replaceAll("~", "~0").replaceAll("/", "~1")));
}
for (const [name, pointers] of Object.entries(policy.roots)) {
  const schema = ajv.getSchema(contracts.get(name)).schema;
  assert.deepEqual(enumLocations(schema).sort(), [...pointers].sort(), name);
}
for (const [ref, key] of Object.entries(policy.taggedUnions)) {
  const [name, pointer] = ref.split("#");
  assert.ok(Object.hasOwn(policy.roots, name));
  const base = contracts.get(name);
  const union = ajv.getSchema(base + "#" + pointer).schema;
  const tags = union.oneOf.map(branch =>
    ajv.getSchema(base + branch.$ref).schema.properties[key].const);
  assert.ok(tags.every(tag => typeof tag === "string"));
  assert.equal(new Set(tags).size, tags.length);
}
for (const test of readers) {
  const name = test.fixture.split("/").slice(0, 2).join("/");
  const canonical = ajv.getSchema(contracts.get(name));
  const value = read(path.join(__dirname, test.fixture));
  assert.ok(canonical(value), test.fixture);
  const keys = pointerKeys(test.path);
  const last = keys.pop();
  const parent = keys.reduce((obj, key) => {
    assert.ok(Object.hasOwn(obj, key), test.path);
    return obj[key];
  }, value);
  assert.ok(Object.hasOwn(parent, last), test.path);
  parent[last] = test.value;
  assert.equal(canonical(value), false, test.path);
  if (!test.reject) {
    assert.ok(Object.hasOwn(policy.roots, name), name);
    assert.ok(test.expected === policy.fallback ||
      Object.values(policy.taggedUnions).some(tag => test.expected[tag] === policy.fallback));
  }
}
console.log(`Checked strict producer rejection for ${readers.length} reader cases.`);
console.log(`Validated ${count} fixtures across ${contracts.size} contracts.`);
