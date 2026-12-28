// @auto-hwp/engine — browser loader + safety wrapper around the wasm-bindgen bindings (issue 015).
//
// This wrapper adds THREE things the raw wasm-bindgen output lacks, per the issue's design:
//   1. wasm PANIC RECOVERY (R4 web variant): a Rust panic on wasm is a TRAP that poisons the whole
//      instance. Every call is try/caught; a WebAssembly.RuntimeError marks all live handles dead and
//      surfaces a `{code:"wasm_trap"}` error. The host recovers by `resetEngine()` + re-`open()`ing
//      the document (the page never dies — only the document state is lost).
//   2. LIFETIME SAFETY NET (R13): a FinalizationRegistry frees the wasm allocation if the host forgets
//      `.free()`. Explicit `free()` on document swap is still the contract.
//   3. SANITIZE (R7): `renderPageSvg` is UNTRUSTED, document-derived output — `sanitizeSvg()` (and the
//      convenience `renderPageSvgSanitized`) strip <script>/on*/<foreignObject> before you ever put it
//      in the DOM. Full hardening is issue 016; this is the minimum "never innerHTML raw" guard.

import init, { initSync, HwpDoc as RawHwpDoc } from './pkg/hwp_wasm.js';
import { resolveWasmInput } from './cdn.js';

// W6.1 — the wasm location is now a DEFAULT, not a requirement: with no explicit URL the loader pulls
// this package's OWN version from jsDelivr (see cdn.js). Self-hosting the four static files is still
// fully supported — it just became the override.
export { ENGINE_VERSION, WASM_BYTES, cdnBase, defaultWasmUrl, defaultWorkerUrl, fetchWasmResponse } from './cdn.js';

let _initPromise = null;
// Bumped on every (re)instantiation. Handles capture the generation they were born in; a call from a
// stale generation (i.e. after a trap + resetEngine) is refused instead of touching freed memory.
let _generation = 0;

// Instantiate once and UNCACHE ON REJECTION (issue 055 사후): a transient failure (wasm fetch hiccup)
// must not be cached forever — the next initEngine() retries. Only clear OUR OWN promise: a stale
// rejection racing a newer init/reset must not null the newer one (worker-client와 같은 규칙).
function instantiate(input, options) {
  const p = Promise.resolve()
    // The OBJECT form (`{module_or_path}`) is wasm-bindgen 0.2.12x's non-deprecated call shape — the
    // bare-argument form logs "using deprecated parameters…" into every consumer's console.
    .then(() => init({ module_or_path: resolveWasmInput(input, options) }))
    .then((m) => {
      _generation++;
      return m;
    });
  p.catch(() => {
    if (_initPromise === p) _initPromise = null;
  });
  return p;
}

/** Instantiate the wasm module once. `input` is an optional wasm URL/Response/bytes — OMIT IT to load
 *  this package's own version from jsDelivr (W6.1: `npm i` and you are done; pass a URL to self-host).
 *  `options.onProgress` receives download ticks (W6.2). Idempotent while pending/fulfilled; a REJECTED
 *  init is not cached — the next call retries. */
export function initEngine(input, options) {
  if (!_initPromise) {
    _initPromise = instantiate(input, options);
  }
  return _initPromise;
}

/** Re-instantiate the module AFTER a wasm trap (panic). Every previously-opened HwpDoc becomes dead;
 *  the host must re-`open()` its documents. Returns the init promise for the fresh instance. A
 *  REJECTED reset is not cached either (initEngine afterwards retries instead of replaying it). */
export function resetEngine(input, options) {
  _initPromise = instantiate(input, options);
  return _initPromise;
}

/** Synchronous init from an already-fetched WebAssembly.Module or bytes (advanced/bundler use). */
export function initEngineSync(moduleOrBytes) {
  const m = initSync(moduleOrBytes);
  _generation++;
  return m;
}

const FINALIZER =
  typeof FinalizationRegistry !== 'undefined'
    ? new FinalizationRegistry((raw) => {
        try {
          raw.free();
        } catch {
          /* already freed or instance gone */
        }
      })
    : null;

/** issue 055 사후 — THE single trap classifier. worker.js and hosts (e.g. hwp-lab의 메인스레드 폴백)
 *  consume THIS export; keeping private copies made the pattern lists diverge (one copy was missing
 *  'table index is out of bounds' → a trap went unrecognized → resetEngine skipped → 다음 업로드도
 *  실패). Classification: a structured error carrying `code` is judged by that code ALONE (structured
 *  engine errors are never traps unless coded `wasm_trap`); otherwise a WebAssembly.RuntimeError
 *  instance or a trap-shaped message means the instance is poisoned. */
export function isTrapError(e) {
  const code = e && typeof e === 'object' && typeof e.code === 'string' ? e.code : null;
  if (code) return code === 'wasm_trap';
  if (typeof WebAssembly !== 'undefined' && e instanceof WebAssembly.RuntimeError) return true;
  return /unreachable|RuntimeError|table index is out of bounds|memory access out of bounds/i.test(
    String((e && e.message) || e)
  );
}

/** Strip active content from an untrusted SVG string (R7). Uses DOMParser in the browser; falls back
 *  to a conservative regex strip off-DOM (e.g. Node). NOT a full sanitizer — see issue 016. */
export function sanitizeSvg(svg) {
  if (typeof DOMParser !== 'undefined') {
    const doc = new DOMParser().parseFromString(svg, 'image/svg+xml');
    if (doc.querySelector('parsererror')) return ''; // refuse malformed markup rather than inject it
    doc.querySelectorAll('script, foreignObject').forEach((n) => n.remove());
    doc.querySelectorAll('*').forEach((el) => {
      for (const attr of Array.from(el.attributes)) {
        const name = attr.name.toLowerCase();
        const val = String(attr.value);
        // Drop event handlers and any javascript: URL sinks (href/xlink:href).
        if (name.startsWith('on') || /^\s*javascript:/i.test(val)) el.removeAttribute(attr.name);
      }
    });
    return new XMLSerializer().serializeToString(doc.documentElement);
  }
  // Off-DOM fallback (best-effort): remove <script>…</script>, on*="…" handlers, and javascript: URLs.
  return String(svg)
    .replace(/<script[\s\S]*?<\/script>/gi, '')
    .replace(/<foreignObject[\s\S]*?<\/foreignObject>/gi, '')
    .replace(/\son\w+\s*=\s*("[^"]*"|'[^']*'|[^\s>]+)/gi, '')
    .replace(/(href|xlink:href)\s*=\s*("javascript:[^"]*"|'javascript:[^']*')/gi, '');
}

/** A safe handle to one open document. All methods are trap-guarded; geometry/intent methods return
 *  parsed objects (the wasm layer returns JSON strings). */
export class HwpDoc {
  #raw;
  #gen;
  #dead = false;

  constructor(raw) {
    this.#raw = raw;
    this.#gen = _generation;
    if (FINALIZER) FINALIZER.register(this, raw, this);
  }

  /** Open a `.hwp` or `.hwpx` from bytes. Requires `await initEngine()` first. `name` seeds the title. */
  static open(bytes, name) {
    const raw = RawHwpDoc.open(bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes), name ?? null);
    return new HwpDoc(raw);
  }

  #call(fn) {
    if (this.#dead) throw deadError();
    if (this.#gen !== _generation) {
      this.#dead = true;
      throw deadError();
    }
    try {
      return fn(this.#raw);
    } catch (e) {
      if (isTrapError(e)) {
        this.#dead = true;
        const err = new Error(
          'wasm trap — the engine instance is poisoned. Call resetEngine() then re-open your document.'
        );
        err.code = 'wasm_trap';
        err.cause = e;
        throw err;
      }
      throw e; // structured {code, message} engine errors pass through untouched
    }
  }

  pageCount() {
    return this.#call((r) => r.pageCount());
  }
  /** Layout-cache diagnostics (issue 025): `{placeBuilds, placeHits, revision, fonts}`. `placeBuilds`
   *  is the number of real re-typesets — after opening + N geometry queries with no edit it reads 1. */
  placedStats() {
    return this.#call((r) => JSON.parse(r.placedStats()));
  }
  /** UNTRUSTED SVG string — do NOT innerHTML raw; prefer renderPageSvgSanitized or sanitizeSvg. */
  renderPageSvg(n) {
    return this.#call((r) => r.renderPageSvg(n));
  }
  renderPageSvgSanitized(n) {
    return sanitizeSvg(this.renderPageSvg(n));
  }
  /** Toggle "레이아웃 정리" (layout normalization). Default OFF = FAITHFUL. ON recovers a lossy hwp→hwpx
   *  conversion's inflated line-spacing. Re-paginates — re-query pageCount()/re-render after. Returns the
   *  raw JSON report string (the caller parses it). */
  setNormalize(on) {
    return this.#call((r) => r.setNormalize(on));
  }
  /** Whether "레이아웃 정리" is currently ON. */
  normalizeActive() {
    return this.#call((r) => r.normalizeActive());
  }
  /** Structural block under (x,y) in own-render px, or `null` on a miss. */
  hitTest(page, x, y) {
    return this.#call((r) => {
      const s = r.hitTest(page, x, y); // Option<String> → JS string | null/undefined on a miss
      return s == null ? null : JSON.parse(s);
    });
  }
  /** Placed table box under (x,y) in own-render px, or `null` on a miss. */
  tableAt(page, x, y) {
    return this.#call((r) => {
      const s = r.tableAt(page, x, y); // Option<String> → JS string | null/undefined on a miss
      return s == null ? null : JSON.parse(s);
    });
  }
  /** ANCHORED IMAGE under (x,y) in own-render px (issue 049) — the topmost image's own box + `(section,
   *  block)` anchor for the 8-handle move/resize overlay, or `null` on a miss. Distinct from `hitTest`
   *  (which returns the paragraph band that holds the image). */
  imageAt(page, x, y) {
    return this.#call((r) => {
      const s = r.imageAt(page, x, y); // Option<String> → JS string | null/undefined on a miss
      return s == null ? null : JSON.parse(s);
    });
  }
  /** Placed box of the image anchored at `(section, block)` on `page` (issue 049), or `null` when that
   *  image isn't on the page — re-queried to re-place the overlay + apply-verify a move/resize commit. */
  imageBbox(page, section, block) {
    return this.#call((r) => {
      const s = r.imageBbox(page, section, block); // Option<String> → string | null/undefined on a miss
      return s == null ? null : JSON.parse(s);
    });
  }
  /** Table CELL under (x,y) in own-render px for cell-level marking (issue 023), or `null` on a miss.
   *  `row`/`col` are MODEL-GLOBAL (already global on a split-table fragment — no first_row re-add). */
  tableCellAt(page, x, y) {
    return this.#call((r) => {
      const s = r.tableCellAt(page, x, y); // Option<String> → JS string | null/undefined on a miss
      return s == null ? null : JSON.parse(s);
    });
  }
  /** Every table CELL placed on `page` (nested tables included) with its address, plain text and own-render
   *  px box — `CellBoxItem[]` (#511), `[]` when the page has no tables. Read-only (cached placement). */
  cellBoxes(page) {
    return this.#call((r) => JSON.parse(r.cellBoxes(page))); // wasm returns "[]" on a miss
  }
  /** Per-cell FIT / overflow report (#347 / #613) of the table at `(section, block)` — `CellFit[]` in
   *  own-render px, or `null` when the block is not a placed table. On an exact-height (`fixed: true`)
   *  table (`.hwp` stored-line tables, explicit row-height edits) `overflow` = the content needs more
   *  height than the cell gives it and that text is clipped, so re-write the cell to at most
   *  `line_capacity` lines × `chars_per_line` 한글. HWPX `noAdjust="1"` tables without stored lines grow
   *  where ink would be hidden (`fixed: false`, `overflow` normally `false` after layout). */
  tableCellFits(section, block) {
    return this.#call((r) => {
      const s = r.tableCellFits(section, block); // Option<String> → JSON string | null/undefined
      return s == null ? null : JSON.parse(s);
    });
  }
  /** Per-page body usage (#347) — `{page, body_height, used_height}[]` in own-render px. */
  pageUsage() {
    return this.#call((r) => JSON.parse(r.pageUsage()));
  }
  /** Cell-addressed caret, hit half (issue 053): the TABLE-CELL text caret target under (x,y) in
   *  own-render px — `{section, block, row, col, para, offset, para_len, caret:{page,x,top,height}}`
   *  (`para`/`offset` in the editor "\n"-split space), or `null` off any cell text (018). Served from
   *  the cached placement with the registered fonts, so it agrees with the visible SVG exactly. */
  cellTextHit(page, x, y) {
    return this.#call((r) => {
      const s = r.cellTextHit(page, x, y); // Option<String> → JS string | null/undefined on a miss
      return s == null ? null : JSON.parse(s);
    });
  }
  /** The tick box (확인란 글머리표) under (x,y) in own-render px — `{section, block, path, para, checked, x, y, w,
   *  h}` with the address `SetParagraphShape` takes — or `null` (018). */
  tickBoxAt(page, x, y) {
    return this.#call((r) => {
      const s = r.tickBoxAt(page, x, y);
      return s == null ? null : JSON.parse(s);
    });
  }
  /** Cell-addressed caret, geometry half (issue 053): the caret rect `{page, x, top, height}` (own-render
   *  px + the owning page) at char `offset` of the `para`-th editor paragraph of cell `(row, col)` of the
   *  table block at `(section, block)`, or `null` when the address doesn't resolve (018). A PAST-END
   *  `offset` CLAMPS to the paragraph end (a rect, never null). */
  cellCaretRect(section, block, row, col, para, offset) {
    return this.#call((r) => {
      const s = r.cellCaretRect(section, block, row, col, para, offset); // Option<String> → string | null/undefined
      return s == null ? null : JSON.parse(s);
    });
  }
  /** Path-addressed twin of `cellCaretRect` (issue #48). Length-1 is the flat 053 lane. */
  cellCaretRectPath(section, path, para, offset) {
    return this.#call((r) => {
      const s = r.cellCaretRectPath(section, JSON.stringify(path ?? []), para, offset);
      return s == null ? null : JSON.parse(s);
    });
  }
  /** Body-paragraph caret, hit half: the editable `(section, block, offset)` target under own-render
   *  px `(x,y)`, plus `para_len` and its zero-width caret rect, or `null` outside a body paragraph
   *  (018). The embedded caret stays on the queried page at a wrapped line end (visual affinity).
   *  Served from the cached PlacedGlyph stream — independent of SVG markup/rhwp coordinates. */
  bodyTextHit(page, x, y) {
    return this.#call((r) => {
      const s = r.bodyTextHit(page, x, y); // Option<String> → JS string | null/undefined
      return s == null ? null : JSON.parse(s);
    });
  }
  /** Body-paragraph caret, geometry half: `{page,x,y,w:0,h}` in own-render px for `offset` of
   *  `(section,block)` on `page`, or `null` when unresolved / owned by another split page (018).
   *  A past-end offset clamps to the paragraph end. */
  bodyCaretRect(page, section, block, offset) {
    return this.#call((r) => {
      const s = r.bodyCaretRect(page, section, block, offset); // Option<String> → string | null/undefined
      return s == null ? null : JSON.parse(s);
    });
  }
  /** Marquee select: every top-level block whose band intersects the own-render px rect
   *  `(x0,y0)-(x1,y1)` (corners in any order). Returns a `BlockHit[]` — an EMPTY ARRAY on a miss. */
  blocksInRect(page, x0, y0, x1, y1) {
    return this.#call((r) => JSON.parse(r.blocksInRect(page, x0, y0, x1, y1))); // wasm returns "[]" on a miss
  }
  /** Column-boundary x-positions (own-render px) of the table at `(section, block)` on `page` — a
   *  `number[]` of `cols + 1` absolute px for the column-resize handles (issue 027), or `null` when the
   *  table isn't on the page. */
  tableColBoundaries(page, section, block) {
    return this.#call((r) => {
      const s = r.tableColBoundaries(page, section, block); // Option<String> → string | null/undefined on a miss
      return s == null ? null : JSON.parse(s);
    });
  }
  /** Row-boundary y-positions (own-render px) of the table at `(section, block)` on `page` — a
   *  `number[]` of `rows + 1` absolute px for the ROW-height resize handles (issue 031), or `null` when
   *  the table isn't on the page. A SPLIT table returns the per-page FRAGMENT's boundaries (023 규칙). */
  tableRowBoundaries(page, section, block) {
    return this.#call((r) => {
      const s = r.tableRowBoundaries(page, section, block); // Option<String> → string | null/undefined on a miss
      return s == null ? null : JSON.parse(s);
    });
  }
  /** Page geometry (own-render px) `{w,h,ml,mt,mr,mb}` of `page` for the ruler (issue 027), or `null`
   *  when the page is out of range. */
  pageGeometry(page) {
    return this.#call((r) => {
      const s = r.pageGeometry(page); // Option<String> → string | null/undefined on a miss
      return s == null ? null : JSON.parse(s);
    });
  }
  /** The CURRENT styled runs of the `(row, col)` cell of the table at `(section, block)`, or of the
   *  paragraph at `(section, block)` when `row`/`col` are omitted — a `RunSpec[]` the text-edit popover
   *  reads to PRESERVE run styling on a plain-text edit (issue 027). Multi-paragraph cells join with a
   *  `{ text:"\n" }` run. Empty array when the target has no runs. */
  blockRuns(section, block, row, col) {
    return this.#call((r) => JSON.parse(r.blockRuns(section, block, row ?? null, col ?? null)));
  }
  /** The CURRENT styled runs of a (possibly NESTED) cell addressed by its descending `CellPath` (issue
   *  064 Tier-2) — the nested-cell twin of `blockRuns`, so the inline editor prefills a nested LEAF cell.
   *  `path` is the `CellHit.path` array (`[{block,row,col}]`); a length-1 path is the flat cell. */
  blockRunsPath(section, path) {
    return this.#call((r) => JSON.parse(r.blockRunsPath(section, JSON.stringify(path ?? []))));
  }
  /** Alignment and line spacing of the paragraph at `(section, block)`, or of every paragraph of the `(row, col)` cell
   *  in the order `blockRuns` joins them — the words `SetParagraphShape` takes (#715). */
  paragraphShapes(section, block, row, col) {
    return this.#call((r) => JSON.parse(r.paragraphShapes(section, block, row ?? null, col ?? null)));
  }
  /** `paragraphShapes` for the cell a `CellHit.path` reaches, tables inside cells included. */
  paragraphShapesPath(section, path) {
    return this.#call((r) => JSON.parse(r.paragraphShapesPath(section, JSON.stringify(path ?? []))));
  }
  /** Read-only HwpFormIR v1. Paths include frame wrappers and are snapshot-relative. */
  formIR(view = 'full') {
    return this.#call((r) => {
      const result = r.formIR(view);
      return view === 'html' ? result : JSON.parse(result);
    });
  }
  /** The cell GRID of the table block at `(section, block)` — `{section, block, rows, cols, cells:[{row,
   *  col, text}]}` (ACTIVE cells only), or `null` when the block isn't a table. The vibe-editing
   *  doc-context source (issue 066): the AI reads each cell's MODEL address + current text so table
   *  fill / label-based targeting is accurate. Coordinates are the SAME `(row, col)` `SetTableCell`
   *  writes. */
  tableGrid(section, block) {
    return this.#call((r) => {
      const s = r.tableGrid(section, block); // Option<String> → JSON string | null on a non-table block
      return s == null ? null : JSON.parse(s);
    });
  }
  /** Document outline (issue 046) — the top-level headings each with `{section, block, level, text,
   *  page}` (0-based `page`), as an `OutlineItem[]`. Returns an EMPTY ARRAY when the document has no
   *  detected heading (the caller then falls back to a plain page list). The SAME heading source the
   *  desktop `doc_outline` command uses, so both shells agree. */
  outline() {
    return this.#call((r) => JSON.parse(r.outline())); // wasm returns "[]" when there is no heading
  }
  /** The deterministic DOCUMENT PROFILE (issue 067) — `{title, sections, paragraph_count, table_count,
   *  image_count, chart_count, equation_count, headings, tables, excerpt}` as a `DocProfile`. The chat
   *  doc-context's "what IS this document" grounding: title candidate + structure counts + heading list
   *  + table inventory (SAME `(section, block)` addresses `tableGrid`/`SetTableCell` target) + a
   *  structure-preserving body excerpt. Pure model walks — no typeset, no LLM; cheap per request. */
  docProfile() {
    return this.#call((r) => JSON.parse(r.docProfile()));
  }
  /** #441 — EVERY top-level table block `[{section, block, rows, cols}]` in document order (no cap —
   *  `docProfile().tables` stops at 20 and sets `tables_truncated`). Same addresses as `tableGrid`. */
  tableBlocks() {
    return this.#call((r) => JSON.parse(r.tableBlocks()));
  }
  /** Apply an Intent (schema v0). Accepts an object or a JSON string; returns the parsed Outcome. */
  applyIntent(intent) {
    const s = typeof intent === 'string' ? intent : JSON.stringify(intent);
    return this.#call((r) => JSON.parse(r.applyIntent(s)));
  }
  /** Apply MANY intents with ONE reflow (#350) — `intents` is an array of the envelopes `applyIntent`
   *  takes (objects or JSON strings). Same op-bus and one undo unit per intent, but the whole-document
   *  re-typeset `applyIntent` runs per edit happens once. Returns `{kind:"Batch", applied, pages}`.
   *  Not atomic: throws `{code:"batch_failed", message:"intent[i]: …"}` at the first failure and the
   *  earlier edits stay applied.
   *  `options.atomic: true` (#371): all-or-nothing and ONE undo unit — on failure the document and the
   *  undo/redo stacks are exactly as before. `options.coalesceKey` (atomic only, #369): a later
   *  atomic batch with the same key EXTENDS this batch's undo unit (word-level typing undo) unless
   *  `options.coalesce === false`. The result then also carries `changed` and `joined`. */
  applyIntents(intents, options) {
    const arr = (intents ?? []).map((i) => (typeof i === 'string' ? JSON.parse(i) : i));
    const s = JSON.stringify(arr);
    if (options == null) return this.#call((r) => JSON.parse(r.applyIntents(s)));
    const o = JSON.stringify(options);
    return this.#call((r) => JSON.parse(r.applyIntentsWith(s, o)));
  }
  /** Set the undo depth (snapshots) and byte budget of this document (#372). `0` = unbounded.
   *  Defaults: 50 snapshots · 128 MiB. Tightening evicts the oldest snapshots immediately. */
  setUndoLimits(depth, budgetBytes) {
    return this.#call((r) => r.setUndoLimits(depth, budgetBytes ?? 0));
  }
  /** What the undo stack holds now: `{snapshots, bytes}` (`bytes` is an estimate) (#372). */
  undoStats() {
    return this.#call((r) => JSON.parse(r.undoStats()));
  }
  undo() {
    return this.#call((r) => r.undo());
  }
  redo() {
    return this.#call((r) => r.redo());
  }
  /** Inject a single-face TTF/OTF font used for BOTH layout metrics AND the PDF embed (issue 022).
   *  ⚠️ RE-LAYOUTS the document: `renderPageSvg` and `pageCount()` can change — re-query + re-render
   *  after calling. Throws `{code:"ttc_unsupported"}` for a TTC collection. */
  registerFont(family, bytes) {
    return this.#call((r) => r.registerFont(family, bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes)));
  }
  exportPdf() {
    return this.#call((r) => r.exportPdf());
  }
  exportHtml() {
    return this.#call((r) => r.exportHtml());
  }
  /** HWPX bytes of the current document. `options.hwpRowHeights` (`"exact"` default | `"auto"`) only
   *  affects tables that came from a binary `.hwp`: `"exact"` writes `noAdjust="1"` (rows keep the
   *  saved heights — page-count faithful in this engine, which does not draw filled overflow), `"auto"` writes
   *  `noAdjust="0"` (rows grow with content — the pre-0.0.6 behaviour). HWPX-input tables keep their
   *  own `noAdjust`. */
  toHwpx(options) {
    if (options == null) return this.#call((r) => r.toHwpx());
    const s = JSON.stringify(options);
    return this.#call((r) => r.toHwpxWith(s));
  }
  /** Free the wasm allocation. Call on document swap (R13). Idempotent. */
  free() {
    if (this.#dead) return;
    if (FINALIZER) FINALIZER.unregister(this);
    try {
      this.#raw.free();
    } catch {
      /* instance gone */
    }
    this.#dead = true;
  }
}

function deadError() {
  const err = new Error(
    'HwpDoc is dead (freed or invalidated by a wasm trap). Call resetEngine() + HwpDoc.open() again.'
  );
  err.code = 'dead_handle';
  return err;
}

export default { initEngine, resetEngine, initEngineSync, HwpDoc, sanitizeSvg, isTrapError };
