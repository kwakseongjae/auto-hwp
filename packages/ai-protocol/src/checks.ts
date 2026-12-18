// Primitives for the generated validators. Never coerce, fill defaults or strip unknown fields.
export type Check = (value: unknown, path: string) => string | undefined;
const own = (object: object, key: string) => Object.prototype.hasOwnProperty.call(object, key);

export const string: Check = (v, p) => typeof v === "string" ? undefined : p;
export const boolean: Check = (v, p) => typeof v === "boolean" ? undefined : p;
export const number: Check = (v, p) => Number.isFinite(v) ? undefined : p;
export const float: Check = (v, p) => typeof v === "number" && Number.isFinite(Math.fround(v)) ? undefined : p;
export const integer = (min: number, max: number): Check => (v, p) =>
  typeof v === "number" && Number.isSafeInteger(v) && v >= min && v <= max ? undefined : p;
export const nullable = (check: Check): Check => (v, p) => v === null ? undefined : check(v, p);
export const oneOf = (choices: readonly unknown[]): Check => (v, p) => choices.includes(v) ? undefined : p;

export const array = (item: Check | Check[]): Check => (v, p) => {
  if (!Array.isArray(v) || (Array.isArray(item) && v.length !== item.length)) return p;
  for (let i = 0; i < v.length; i++) {
    const error = (Array.isArray(item) ? item[i] : item)(v[i], p + "[" + i + "]");
    if (error) return error;
  }
};

export const object = (fields: Record<string, Check>, required: string[], patch?: string[]): Check => (v, p) => {
  if (!v || typeof v !== "object" || Array.isArray(v)) return p;
  for (const key of required) if (!own(v, key)) return p + "." + key + " (missing)";
  if (patch && !patch.some(k => own(v, k) && (v as Record<string, unknown>)[k] != null)) {
    return p + " (empty patch)";
  }
  for (const [key, value] of Object.entries(v)) {
    const path = p + "." + key;
    if (!own(fields, key)) return path + " (unknown)";
    if (value === undefined && !required.includes(key)) continue;
    const error = fields[key](value, path);
    if (error) return error;
  }
};
