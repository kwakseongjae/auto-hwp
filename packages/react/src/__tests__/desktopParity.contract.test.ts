import { readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import {
  DESKTOP_DOCUMENTED_NOOPS,
  DESKTOP_EXPLICITLY_OFF,
  DESKTOP_IMPLEMENTED_EXTRA,
  DESKTOP_INTENT_ROUTED_METHODS,
  DESKTOP_REQUIRED_METHODS,
  DESKTOP_UNSUPPORTED,
  DESKTOP_UNSUPPORTED_OPTIONS,
} from "../../../editor-core/src/desktopRequired";

// Issue #64 D0 — CI contract for the shipping adapter pair. Presence / non-stub / Intent
// round-trip / generate_handler cross-check. Source-scan only: CI has no engine wasm pkg,
// so this file must not import WasmAdapter.

const here = dirname(fileURLToPath(import.meta.url));
const repoRoot = resolve(here, "../../../..");

function readRepo(rel: string): string {
  return readFileSync(resolve(repoRoot, rel), "utf8");
}

function rustIntentVariants(src: string): Set<string> {
  const start = src.indexOf("pub enum Intent {");
  expect(start).toBeGreaterThan(-1);
  const body = src.slice(start, src.indexOf("\npub const MAX_IMAGE_BYTES", start));
  const names = new Set<string>();
  for (const m of body.matchAll(/^\s{4}([A-Z][A-Za-z0-9]+)\s*[{,]/gm)) {
    names.add(m[1]);
  }
  return names;
}

function generateHandlerCommands(src: string): Set<string> {
  const start = src.indexOf("tauri::generate_handler![");
  expect(start).toBeGreaterThan(-1);
  const open = src.indexOf("[", start);
  const end = src.indexOf("]", open);
  const names = new Set<string>();
  for (const line of src.slice(open + 1, end).split("\n")) {
    const ident = line.replace(/\/\/.*$/, "").replace(/,/g, " ").trim();
    if (/^[a-z][a-z0-9_]*$/.test(ident)) names.add(ident);
  }
  return names;
}

function tauriDirectCommands(src: string): string[] {
  const names: string[] = [];
  for (const m of src.matchAll(/this\.invoke(?:<[^>]+>)?\(\s*"([a-z][a-z0-9_]*)"/g)) {
    names.push(m[1]);
  }
  return names;
}

/** Pull one class method body from a TypeScript source file (brace-matched). */
function extractMethod(src: string, className: string, name: string): string | null {
  const cls = src.indexOf(`export class ${className}`);
  const slice = cls >= 0 ? src.slice(cls) : src;
  const re = new RegExp(`\\n  (?:async\\s+)?${name}\\s*\\(`);
  const m = re.exec(slice);
  if (!m) return null;
  const start = slice.indexOf("{", m.index);
  if (start < 0) return null;
  let depth = 0;
  for (let i = start; i < slice.length; i++) {
    if (slice[i] === "{") depth++;
    else if (slice[i] === "}") {
      depth--;
      if (depth === 0) return slice.slice(start, i + 1);
    }
  }
  return slice.slice(start);
}

/** Pull one `export interface <Name> { ... }` body from a TypeScript source file (brace-matched,
 *  ignoring braces inside comments). */
function extractInterfaceBody(src: string, interfaceName: string): string {
  const start = src.indexOf(`export interface ${interfaceName}`);
  expect(start, `export interface ${interfaceName} not found`).toBeGreaterThan(-1);
  const open = src.indexOf("{", start);
  expect(open, `opening brace for ${interfaceName} not found`).toBeGreaterThan(-1);
  let depth = 0;
  let inBlockComment = false;
  let inLineComment = false;
  for (let i = open; i < src.length; i++) {
    const ch = src[i];
    const next = src[i + 1];
    if (inLineComment) {
      if (ch === "\n") inLineComment = false;
      continue;
    }
    if (inBlockComment) {
      if (ch === "*" && next === "/") {
        inBlockComment = false;
        i++;
      }
      continue;
    }
    if (ch === "/" && next === "/") {
      inLineComment = true;
      i++;
      continue;
    }
    if (ch === "/" && next === "*") {
      inBlockComment = true;
      i++;
      continue;
    }
    if (ch === "{") depth++;
    else if (ch === "}") {
      depth--;
      if (depth === 0) return src.slice(open + 1, i);
    }
  }
  throw new Error(`unclosed interface ${interfaceName}`);
}

/** Extract all method names declared on `export interface EngineAdapter { ... }` (2-space indented
 *  `name(` / `name?(` lines, skipping JSDoc / comments). */
function extractEngineAdapterMethods(src: string): string[] {
  const body = extractInterfaceBody(src, "EngineAdapter");
  const names: string[] = [];
  let inBlockComment = false;
  for (const line of body.split("\n")) {
    const trimmed = line.trimStart();
    if (inBlockComment) {
      if (trimmed.includes("*/")) inBlockComment = false;
      continue;
    }
    if (trimmed.startsWith("/*")) {
      if (!trimmed.includes("*/")) inBlockComment = true;
      continue;
    }
    if (trimmed.startsWith("*") || trimmed.startsWith("//")) continue;
    const m = /^  ([a-zA-Z_][a-zA-Z0-9_]*)\??\s*\(/.exec(line);
    if (m) names.push(m[1]);
  }
  return names;
}

/** Extract all property field names declared on an exported interface (2-space indented `field?:` /
 *  `field:` lines, skipping JSDoc / comments). */
function extractInterfaceFields(src: string, interfaceName: string): string[] {
  const body = extractInterfaceBody(src, interfaceName);
  const fields: string[] = [];
  let inBlockComment = false;
  for (const line of body.split("\n")) {
    const trimmed = line.trimStart();
    if (inBlockComment) {
      if (trimmed.includes("*/")) inBlockComment = false;
      continue;
    }
    if (trimmed.startsWith("/*")) {
      if (!trimmed.includes("*/")) inBlockComment = true;
      continue;
    }
    if (trimmed.startsWith("*") || trimmed.startsWith("//")) continue;
    const m = /^  ([a-zA-Z_][a-zA-Z0-9_]*)\??\s*:/.exec(line);
    if (m) fields.push(m[1]);
  }
  return fields;
}

const NOOP = new Set<string>(DESKTOP_DOCUMENTED_NOOPS);

describe("desktop adapter contract (issue #64 D0)", () => {
  const wasmSrc = readRepo("packages/react/src/WasmAdapter.ts");
  const tauriSrc = readRepo("packages/react/src/TauriAdapter.ts");

  it("required methods exist on both shipping adapters and are not no-op stubs", () => {
    for (const name of DESKTOP_REQUIRED_METHODS) {
      const wasmFn = extractMethod(wasmSrc, "WasmAdapter", name);
      const tauriFn = extractMethod(tauriSrc, "TauriAdapter", name);
      expect(wasmFn, `WasmAdapter.${name} missing`).toBeTruthy();
      expect(tauriFn, `TauriAdapter.${name} missing`).toBeTruthy();
      if (NOOP.has(name)) {
        expect(wasmFn, `WasmAdapter.${name} looks empty`).toMatch(/this\./);
        continue;
      }
      expect(wasmFn, `WasmAdapter.${name} looks empty`).toMatch(/this\./);
      const tauriLive = /this\.(invoke|applyIntent)/.test(tauriFn!) || /return true/.test(tauriFn!);
      expect(tauriLive, `TauriAdapter.${name} is a silent no-op stub:\n${tauriFn}`).toBe(true);
    }
  });

  it("normalize is explicitly off on TauriAdapter (capability-off, not a missing list entry)", () => {
    for (const name of DESKTOP_EXPLICITLY_OFF) {
      expect(DESKTOP_REQUIRED_METHODS).not.toContain(name);
      expect(extractMethod(tauriSrc, "TauriAdapter", name), `TauriAdapter must omit ${name}`).toBeNull();
      expect(extractMethod(wasmSrc, "WasmAdapter", name), `WasmAdapter still has ${name}`).toBeTruthy();
    }
  });

  it("Intent-routed methods name a real hwp_mcp::Intent variant", () => {
    const variants = rustIntentVariants(readRepo("crates/hwp-mcp/src/lib.rs"));
    for (const [method, intent] of Object.entries(DESKTOP_INTENT_ROUTED_METHODS)) {
      expect(variants.has(intent), `Intent::${intent} missing from hwp-mcp enum`).toBe(true);
      expect(tauriSrc).toContain(`intent: "${intent}"`);
      expect(tauriSrc).toContain(`${method}(`);
    }
  });

  it("the 26 direct TauriAdapter invoke commands are registered in generate_handler", () => {
    const handler = generateHandlerCommands(readRepo("crates/hwp-viewer/src/lib.rs"));
    const commands = tauriDirectCommands(tauriSrc);
    expect(commands).toHaveLength(26);
    const unique = new Set(commands);
    expect(unique.size).toBe(26);
    for (const cmd of unique) {
      expect(handler.has(cmd), `${cmd} is invoked by TauriAdapter but not in generate_handler![]`).toBe(true);
    }
  });

  it("every EngineAdapter method belongs to exactly one disjoint desktop classification list (#612)", () => {
    const adapterSrc = readRepo("packages/editor-core/src/adapter.ts");
    const adapterMethods = extractEngineAdapterMethods(adapterSrc);
    const adapterSet = new Set(adapterMethods);
    expect(adapterSet.size, "duplicate method declaration in EngineAdapter").toBe(adapterMethods.length);

    const buckets: Array<[string, readonly string[]]> = [
      ["DESKTOP_REQUIRED_METHODS", DESKTOP_REQUIRED_METHODS],
      ["DESKTOP_EXPLICITLY_OFF", DESKTOP_EXPLICITLY_OFF],
      ["DESKTOP_UNSUPPORTED", Object.keys(DESKTOP_UNSUPPORTED)],
      ["DESKTOP_IMPLEMENTED_EXTRA", DESKTOP_IMPLEMENTED_EXTRA],
    ];

    const owners = new Map<string, string[]>();
    for (const [bucketName, list] of buckets) {
      const seenInBucket = new Set<string>();
      for (const name of list) {
        expect(seenInBucket.has(name), `duplicate entry ${name} inside ${bucketName}`).toBe(false);
        seenInBucket.add(name);
        const existing = owners.get(name) ?? [];
        existing.push(bucketName);
        owners.set(name, existing);
      }
    }

    for (const [name, listNames] of owners) {
      expect(
        listNames,
        `${name} appears in multiple desktop classification lists: ${listNames.join(", ")}`,
      ).toHaveLength(1);
      expect(
        adapterSet.has(name),
        `${name} is listed in ${listNames[0]} but is not declared on EngineAdapter`,
      ).toBe(true);
    }

    for (const name of adapterMethods) {
      const listNames = owners.get(name) ?? [];
      expect(
        listNames,
        `새 메서드 ${name} 는 데스크톱 구현 또는 DESKTOP_UNSUPPORTED(까닭) 로 분류해야 해요`,
      ).toHaveLength(1);
    }
  });

  it("DESKTOP_UNSUPPORTED methods are absent from TauriAdapter with non-empty reasons, and DESKTOP_IMPLEMENTED_EXTRA are live on TauriAdapter (#612)", () => {
    for (const [name, reason] of Object.entries(DESKTOP_UNSUPPORTED)) {
      expect(
        extractMethod(tauriSrc, "TauriAdapter", name),
        `TauriAdapter already implements ${name} — move it out of DESKTOP_UNSUPPORTED`,
      ).toBeNull();
      expect(
        typeof reason === "string" && reason.trim().length > 0,
        `DESKTOP_UNSUPPORTED.${name} must explain why with a non-empty string`,
      ).toBe(true);
    }

    for (const name of DESKTOP_IMPLEMENTED_EXTRA) {
      const tauriFn = extractMethod(tauriSrc, "TauriAdapter", name);
      expect(tauriFn, `TauriAdapter.${name} missing`).toBeTruthy();
      expect(
        /this\.(invoke|applyIntent)/.test(tauriFn!),
        `TauriAdapter.${name} must delegate via this.invoke or this.applyIntent:\n${tauriFn}`,
      ).toBe(true);
    }
  });

  it("HwpxExportOptions fields are tracked in DESKTOP_UNSUPPORTED_OPTIONS.toHwpx and TauriAdapter.toHwpx takes no parameters (#612)", () => {
    const typesSrc = readRepo("packages/editor-core/src/types.ts");
    const optionFields = extractInterfaceFields(typesSrc, "HwpxExportOptions");
    expect(optionFields.length, "HwpxExportOptions must declare at least one field").toBeGreaterThan(0);

    const tracked: Record<string, string> = DESKTOP_UNSUPPORTED_OPTIONS.toHwpx;
    for (const field of optionFields) {
      expect(
        Object.prototype.hasOwnProperty.call(tracked, field),
        `HwpxExportOptions.${field} must be tracked in DESKTOP_UNSUPPORTED_OPTIONS.toHwpx (or implemented in TauriAdapter.toHwpx)`,
      ).toBe(true);
      expect(
        tracked[field].trim().length > 0,
        `DESKTOP_UNSUPPORTED_OPTIONS.toHwpx.${field} must have a non-empty reason`,
      ).toBe(true);
    }
    for (const field of Object.keys(tracked)) {
      expect(
        optionFields,
        `DESKTOP_UNSUPPORTED_OPTIONS.toHwpx.${field} is not a field of HwpxExportOptions`,
      ).toContain(field);
    }

    const cls = tauriSrc.indexOf("export class TauriAdapter");
    const slice = cls >= 0 ? tauriSrc.slice(cls) : tauriSrc;
    const toHwpxSig = /\n  (?:async\s+)?toHwpx\s*\(([^)]*)\)/.exec(slice);
    expect(toHwpxSig, "TauriAdapter.toHwpx declaration missing").toBeTruthy();
    expect(
      toHwpxSig![1].trim(),
      "TauriAdapter.toHwpx accepts parameters — update DESKTOP_UNSUPPORTED_OPTIONS.toHwpx",
    ).toBe("");
  });

  it("docs match the actual EngineAdapter method count (no doc drift, #612)", () => {
    const adapterSrc = readRepo("packages/editor-core/src/adapter.ts");
    const n = extractEngineAdapterMethods(adapterSrc).length;
    const expectedPhrase = `EngineAdapter ${n}메서드`;
    expect(readRepo("AGENTS.md")).toContain(expectedPhrase);
    expect(readRepo("docs/DESKTOP-ROADMAP.md")).toContain(expectedPhrase);
  });
});
