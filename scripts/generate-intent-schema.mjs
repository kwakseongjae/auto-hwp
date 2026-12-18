// node scripts/generate-intent-schema.mjs [--check]
// Compile only the JSON Schema subset emitted by our Rust types. A new construct must
// be handled explicitly. No eval, schema compiler or Node dependency in the browser.
import { execFileSync } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import assert from "node:assert/strict";

const root = fileURLToPath(new URL("../", import.meta.url));
const raw = execFileSync("cargo", [
  "run", "--locked", "--quiet", "-p", "hwp-mcp", "--features", "intent-schema", "--example", "intent_schema",
], { cwd: root, encoding: "utf8", stdio: ["ignore", "pipe", "inherit"] });
const schema = JSON.parse(raw);
const policies = schema["x-ai"];
const variants = new Map(schema.oneOf.map(v => [v.properties.intent.enum[0], v]));
const preset = [...policies.default, ...policies.structural];
const commands = [...preset, ...policies.host_only];
const names = commands.map(([name]) => name);
assert.equal(new Set(names).size, names.length);
assert.deepEqual(new Set(names), new Set([...variants].filter(([, v]) => v.properties.precondition).map(([name]) => name)));
const definitions = new Map();
const compiling = new Set();
const fieldOrder = ["intent", "section", "block", "index", "path", "row", "col", "r0", "c0", "r1", "c1"];
const rank = key => fieldOrder.includes(key) ? fieldOrder.indexOf(key) : fieldOrder.length;
const quote = JSON.stringify;

// One walk emits the human-readable signature and validator expression together.
function compile(node) {
  const { title, description, default: fallback, format, examples, ...s } = node;
  const unsupported = () => { throw new Error("Unhandled schema: " + quote(node)); };
  const only = (...keys) => {
    if (Object.keys(s).some(k => !keys.includes(k))) unsupported();
  };
  if (s.$ref) {
    only("$ref");
    const name = s.$ref.split("/").at(-1);
    assert.match(name, /^[A-Za-z][A-Za-z0-9_]*$/);
    if (!definitions.has(name)) {
      // Eager validator constants must be emitted dependency first. Reject cycles explicitly.
      assert(!compiling.has(name), "Recursive schema reference: " + [...compiling, name].join(" -> "));
      compiling.add(name);
      definitions.set(name, compile(schema.definitions[name]));
      compiling.delete(name);
    }
    return [name, "check" + name];
  }
  if (s.allOf?.length === 1) {
    only("allOf");
    return compile(s.allOf[0]);
  }
  if ((s.anyOf && !s.type) || Array.isArray(s.type)) {
    if (s.anyOf) only("anyOf");
    const parts = s.anyOf ?? s.type.map(type => ({ ...node, type }));
    if (parts.length !== 2 || !parts.some(v => v.type === "null")) unsupported();
    const [type, code] = compile(parts.find(v => v.type !== "null"));
    return [type + "|null", "c.nullable(" + code + ")"];
  }
  if (s.enum) {
    only("type", "enum");
    assert(s.enum.every(v => typeof v === s.type));
    return [s.enum.map(v => quote(v)).join("|"), "c.oneOf(" + quote(s.enum) + ")"];
  }
  if (s.type === "object") {
    only("type", "properties", "required", "additionalProperties", "anyOf");
    const patch = (s.anyOf ?? []).map(rule => {
      const key = rule.required[0];
      assert.deepEqual(rule, { required: [key], properties: { [key]: { not: { type: "null" } } } });
      return key;
    });
    assert.equal(s.additionalProperties, false);
    const required = s.required ?? [];
    const fields = Object.entries(s.properties).sort(([a], [b]) => rank(a) - rank(b)).map(([key, value]) => {
      const [type, code] = compile(value);
      const hidden = s.properties.intent && (key === "intent_version" || key === "precondition");
      const label = quote(key) + (required.includes(key) ? "" : "?") + ": " + type;
      return [hidden ? null : label, quote(key) + ": " + code];
    });
    return ["{ " + fields.map(f => f[0]).filter(Boolean).join(", ") + " }",
      "c.object({\n    " + fields.map(f => f[1]).join(",\n    ") + "\n  }, " + quote(required) + (patch.length ? ", " + quote(patch) : "") + ")"];
  }
  if (s.type === "array") {
    if (Array.isArray(s.items)) {
      only("type", "items", "minItems", "maxItems");
      assert(s.minItems === s.items.length && s.maxItems === s.items.length);
      const items = s.items.map(compile);
      return ["[" + items.map(i => i[0]).join(", ") + "]", "c.array([" + items.map(i => i[1]).join(", ") + "])"];
    }
    only("type", "items");
    const [type, code] = compile(s.items);
    return [type + "[]", "c.array(" + code + ")"];
  }
  if (s.type === "integer") {
    only("type", "minimum", "maximum");
    assert(Number.isSafeInteger(s.minimum) && Number.isSafeInteger(s.maximum));
    const type = s.minimum === s.maximum ? String(s.minimum) :
      s.minimum === 0 ? "uint" : s.minimum === 1 ? "positive int" : "int";
    return [type, "c.integer(" + s.minimum + ", " + s.maximum + ")"];
  }
  only("type");
  if (s.type === "number" && format === "float") return ["number", "c.float"];
  if (s.type === "string" && examples) return [examples.map(v => quote(v)).join("|"), "c.string"];
  if (["string", "boolean", "number"].includes(s.type)) return [s.type, "c." + s.type];
  return unsupported();
}

const descriptions = {};
const validators = [];
for (const [name, usage] of commands) {
  const variant = variants.get(name);
  assert(variant?.properties.precondition, "Missing edit variant " + name);
  const [signature, code] = compile(variant);
  descriptions[name] = "# " + name + " — " + usage + "\n  " + signature;
  validators.push("  " + name + ": " + code + ",");
}
const lines = [
  "// Generated by node scripts/generate-intent-schema.mjs. Do not edit.",
  'import * as c from "./checks.js";', "",
  "export const DEFAULT_ALLOWED_INTENTS: readonly string[] = Object.freeze(" + quote(names.slice(0, policies.default.length)) + ");",
  "export const STRUCTURAL_ALLOWED_INTENTS: readonly string[] = Object.freeze(" + quote(names.slice(0, preset.length)) + ");", "",
  "export const descriptions: Record<string, string> = " + quote(descriptions, null, 2) + ";",
  "export const shapes: Record<string, string> = " + quote(Object.fromEntries([...definitions].map(([n, [type]]) => [n, type])), null, 2) + ";", "",
  ...[...definitions].map(([name, [, code]]) => "const check" + name + " = " + code + ";"), "",
  "export const validators: Record<string, c.Check> = {", ...validators, "};", "",
];

for (const [path, output] of [
  ["docs/intent-v0.schema.json", raw],
  ["packages/ai-protocol/src/intent.generated.ts", lines.join("\n")],
]) {
  if (process.argv.includes("--check")) {
    if (readFileSync(root + path, "utf8") !== output) {
      console.error(path + " is stale. Run node scripts/generate-intent-schema.mjs");
      process.exitCode = 1;
    }
  } else writeFileSync(root + path, output);
}
