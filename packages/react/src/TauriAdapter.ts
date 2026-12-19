import type { EngineAdapter } from "./EngineAdapter";
import type { BlockHit, CaretRect, CellAddr, CellCaretRect, CellHit, CellTextHit, DocProfile, FindMatch, FindOptions, FindReplaceOptions, HitResult, ImageBox, Intent, OpenResult, Outcome, OutlineItem, PageGeom, ProposalV1, ReplaceResult, RunSpec, TableBox, TableGrid } from "./types";

/** The desktop `hit_test` command's DTO (camelCase, crates/hwp-viewer/src/lib.rs `HitDto`). Remapped
 *  into editor-core's snake_case `HitResult` below so both adapters return ONE shape. */
type TauriHitDto = {
  node: number | null;
  block: number | null;
  offset: number;
  section: number;
  paraOrd: number;
  inCell: boolean;
  paraLen: number;
};

/** The `invoke` surface (matches `@tauri-apps/api/core`'s `invoke`). Injected so this package has NO
 *  hard @tauri-apps dependency — the host passes its own `invoke`. */
export type Invoke = <T>(cmd: string, args?: Record<string, unknown>) => Promise<T>;

export type DesktopSessionStatus = {
  documentId: string | null;
  revision: number;
  savedRevision: number;
  dirty: boolean;
  hasSource: boolean;
};

export interface TauriAdapterOptions {
  /** The Tauri `invoke`. */
  invoke: Invoke;
  /** The desktop app opens documents by PATH (a native file dialog), not by bytes. The host supplies
   *  this to bridge the web `open(bytes)` seam — e.g. write the bytes to a temp file and return the
   *  path. Reference impl: the real app migration (issue 044) wires this to a Tauri command. */
  resolveOpenPath?: (bytes: Uint8Array, name?: string) => Promise<string>;
  /** Optional host-owned open dispatcher. Desktop recovery uses this to open app-data HWPX bytes by
   *  opaque recovery id without manufacturing a source path or exposing it to the shared workspace. */
  openDocument?: (bytes: Uint8Array, name?: string) => Promise<OpenResult>;
}

/// TauriAdapter — the DESKTOP backend for the shared @auto-hwp/react workspace (issue 043 convergence
/// prerequisite). It maps the whole `EngineAdapter` surface onto the desktop app's Tauri commands
/// (crates/hwp-viewer/src/lib.rs), routing through the SAME op-bus / hwp-session facade the `WasmAdapter`
/// uses — so `HwpWorkspace` runs against either backend with identical semantics + null policy (018).
///
/// Coordinate contract (§4.5): the geometry commands (`own_hit_test`/`table_at`/`table_cell_at`/
/// `blocks_in_rect`/`table_col_boundaries`/`table_row_boundaries`/`page_geometry`/`caret_rect`) speak
/// own-render PAGE px (= HWPUNIT/75) IN AND OUT — the exact space the wasm backend + the UI overlays use
/// (verified against hwp-session's px↔HWPUNIT boundary), so NO unit conversion happens in the adapter.
/// Edit Intents carry MODEL indices / HWPUNIT and are forwarded verbatim to the op-bus (which converts).
///
/// Two seams are DESKTOP-SPECIFIC (host chrome), documented not hidden:
///   • `open(bytes)` vs. the app's path-based `open_doc` — bridged by `resolveOpenPath` (a native file
///     dialog wraps opening; the workspace's `<input type=file>` is a web convenience).
///   • `registerFont` forwards explicit bytes into the same bounded registry used by wasm; the native
///     bundled stack remains the zero-registration fallback. PDF export and own-render share the bytes.
export class TauriAdapter implements EngineAdapter {
  private invoke: Invoke;
  private resolveOpenPath?: (bytes: Uint8Array, name?: string) => Promise<string>;
  private openDocument?: (bytes: Uint8Array, name?: string) => Promise<OpenResult>;
  private lastRevision: number | null = null;
  /** Fires only when the authoritative Rust revision changed, never for read-only Intent queries. */
  onMutation: (() => void) | null = null;
  /** Host chrome observes open/save/dirty transitions without putting paths in React state. */
  onSessionStatus: ((status: DesktopSessionStatus) => void) | null = null;

  constructor(opts: TauriAdapterOptions) {
    this.invoke = opts.invoke;
    this.resolveOpenPath = opts.resolveOpenPath;
    this.openDocument = opts.openDocument;
  }

  async open(bytes: Uint8Array, name?: string): Promise<OpenResult> {
    if (this.openDocument) {
      const opened = await this.openDocument(bytes, name);
      await this.syncRevision(false);
      return opened;
    }
    if (!this.resolveOpenPath) {
      throw new Error("TauriAdapter.open needs `resolveOpenPath` (the app opens by path, not bytes)");
    }
    const path = await this.resolveOpenPath(bytes, name);
    const r = await this.invoke<{ pages: number; editable: boolean; format: string }>("open_doc", { path });
    await this.syncRevision(false);
    return { format: r.format, editable: r.editable, sections: 1, pages: r.pages };
  }

  async sessionStatus(): Promise<DesktopSessionStatus> {
    return this.invoke<DesktopSessionStatus>("desktop_session_status");
  }

  /** Reconcile mutations performed outside this adapter (for example the embedded MCP control
   *  server's `doc-changed` event) through the same authoritative revision comparison. */
  refreshSessionStatus(): Promise<DesktopSessionStatus> {
    return this.syncRevision(true);
  }

  private async syncRevision(notify: boolean): Promise<DesktopSessionStatus> {
    const status = await this.sessionStatus();
    const changed = this.lastRevision != null && status.revision !== this.lastRevision;
    this.lastRevision = status.revision;
    try {
      this.onSessionStatus?.(status);
    } catch {
      /* host observer errors never turn a successful engine operation into a failure */
    }
    if (notify && changed) {
      try {
        this.onMutation?.();
      } catch {
        /* same observer isolation as WasmAdapter */
      }
    }
    return status;
  }

  pageCount(): Promise<number> {
    return this.invoke<number>("own_page_count");
  }

  pageSvg(page: number): Promise<string> {
    return this.invoke<string>("render_own_page", { page });
  }

  hitTest(page: number, x: number, y: number): Promise<BlockHit | null> {
    return this.invoke<BlockHit | null>("own_hit_test", { page, x, y });
  }

  tableAt(page: number, x: number, y: number): Promise<TableBox | null> {
    return this.invoke<TableBox | null>("table_at", { page, x, y });
  }

  /** Cell-level marking (issue 023) — the desktop `table_cell_at` (own-render px). Its `CellHitDto`
   *  matches `CellHit` verbatim (`row`/`col` MODEL-GLOBAL); `null` off any cell (table border / merged
   *  boundary → null, the caller falls back to whole-table). Same null policy as the wasm backend. */
  tableCellAt(page: number, x: number, y: number): Promise<CellHit | null> {
    return this.invoke<CellHit | null>("table_cell_at", { page, x, y });
  }

  /** Image click-select (issue 049) — the desktop `image_at` command (crates/hwp-viewer, delegates to
   *  `hwp_session::image_at`). Its `ImageBoxDto` (`{x,y,w,h,section,block}`) matches `ImageBox` verbatim;
   *  `null` off any image (018 null policy) — SAME shape + null policy as the wasm `imageAt` binding, so
   *  both backends drive the ImageOverlay identically (043 homomorphic parity). */
  imageAt(page: number, x: number, y: number): Promise<ImageBox | null> {
    return this.invoke<ImageBox | null>("image_at", { page, x, y });
  }

  /** Image box by anchor (issue 049) — the desktop `image_bbox` command (delegates to
   *  `hwp_session::image_bbox`). Re-queried after a move/resize commit to re-place the overlay +
   *  apply-verify; `null` when that image isn't on `page`. Matches the wasm `imageBbox` binding verbatim. */
  imageBbox(page: number, section: number, block: number): Promise<ImageBox | null> {
    return this.invoke<ImageBox | null>("image_bbox", { page, section, block });
  }

  /** Marquee select (issue 021) — the desktop `blocks_in_rect` (own-render px rect). Returns a
   *  `BlockHit[]`; the command yields an EMPTY array on a miss / out-of-range page (never null), matching
   *  the wasm backend's "[]"-on-miss policy — so the workspace enables marquee for this backend too. */
  blocksInRect(page: number, x0: number, y0: number, x1: number, y1: number): Promise<BlockHit[]> {
    return this.invoke<BlockHit[]>("blocks_in_rect", { page, x0, y0, x1, y1 });
  }

  /** Column-resize geometry (issue 027) — the desktop `table_col_boundaries`: `cols + 1` absolute px
   *  x's (own-render px), or `null` when the table isn't on `page`. */
  tableColBoundaries(page: number, section: number, block: number): Promise<number[] | null> {
    return this.invoke<number[] | null>("table_col_boundaries", { page, section, block });
  }

  /** Row-resize geometry (issue 031) — the desktop `table_row_boundaries`: `rows + 1` absolute px y's
   *  (own-render px), the per-page FRAGMENT's boundaries for a split table, or `null` when off `page`. */
  tableRowBoundaries(page: number, section: number, block: number): Promise<number[] | null> {
    return this.invoke<number[] | null>("table_row_boundaries", { page, section, block });
  }

  /** Ruler geometry (issue 027) — the desktop `page_geometry`: the page box + printable-area margins
   *  (own-render px), or `null` when `page` is out of range. Its `PageGeom` matches verbatim. */
  pageGeometry(page: number): Promise<PageGeom | null> {
    return this.invoke<PageGeom | null>("page_geometry", { page });
  }

  /** Run-style read for run-preserving edits (issue 027 §함정) — the desktop `get_block_runs`: the
   *  CURRENT styled runs of the `(row, col)` cell of the table at `(section, block)`, or of the paragraph
   *  when `row`/`col` are omitted. `RunDto` matches `RunSpec`. `row`/`col` are passed as `null` (→ the
   *  op-bus's paragraph target) when absent, mirroring the wasm binding's `row ?? null`. */
  blockRuns(section: number, block: number, row?: number, col?: number): Promise<RunSpec[]> {
    return this.invoke<RunSpec[]>("get_block_runs", { section, block, row: row ?? null, col: col ?? null });
  }

  /** Nested-cell styled-run read (issue #64 D0) — the `BlockRunsPath` Intent through the GENERAL
   *  `apply_intent_json` command (same op-bus the wasm `blockRunsPath` binding calls). Empty array
   *  when the path does not resolve. No new Tauri command. */
  async blockRunsPath(section: number, path: CellAddr[]): Promise<RunSpec[]> {
    const out = (await this.applyIntent({ intent: "BlockRunsPath", section, path })) as { runs?: RunSpec[] };
    return out.runs ?? [];
  }

  /** Table cell GRID (issue #64 D0) — the `TableGrid` Intent via the same general command.
   *  `{kind:"tableGrid", grid}` matches `TableGrid` verbatim; `null` when the block is not a table
   *  (018). Same `hwp_session::table_grid` the wasm binding uses. */
  async tableGrid(section: number, block: number): Promise<TableGrid | null> {
    const out = (await this.applyIntent({ intent: "TableGrid", section, block })) as { grid?: TableGrid | null };
    return out.grid ?? null;
  }

  /** Document profile (issue #64 D0) — the `DocProfile` Intent via the same general command.
   *  `{kind:"docProfile", profile}` matches `DocProfile` verbatim (pure model read, no typeset). */
  async docProfile(): Promise<DocProfile> {
    const out = (await this.applyIntent({ intent: "DocProfile" })) as { profile?: DocProfile };
    if (!out.profile) throw new Error("docProfile: missing profile in Outcome");
    return out.profile;
  }

  /** Document outline (issue 046) — the desktop `doc_outline` command (crates/hwp-viewer, delegates to
   *  `hwp_session::outline`). Its `OutlineItem` DTO (`{section, block, level, text, page}`) matches the
   *  wasm binding verbatim, and the command returns a `Vec` (an EMPTY ARRAY on an empty doc, never null —
   *  018), so both backends hand `HwpWorkspace` the SAME shape (043 homomorphic parity). */
  outline(): Promise<OutlineItem[]> {
    return this.invoke<OutlineItem[]>("doc_outline");
  }

  /** WYSIWYG GLYPH caret (engine half) — the desktop `hit_test` command (crates/hwp-viewer, same rhwp
   *  glyph-box `Intent::HitTest` the wasm path uses). Returns `null` off any glyph (018 null policy).
   *  The command answers in camelCase; remap it to editor-core's snake_case `HitResult` so both
   *  backends return ONE shape. `node`/`block` are null for cell text / an unanchored .hwp paragraph. */
  async hitTestText(page: number, x: number, y: number): Promise<HitResult | null> {
    const r = await this.invoke<TauriHitDto | null>("hit_test", { page, x, y });
    if (!r) return null;
    return {
      node: r.node,
      block: r.block,
      offset: r.offset,
      section: r.section,
      para_ord: r.paraOrd,
      in_cell: r.inCell,
      para_len: r.paraLen,
    };
  }

  /** WYSIWYG GLYPH caret (geometry half) — the desktop `caret_rect` command. Its DTO already matches
   *  `CaretRect` ({x, top, height}); `null` when the paragraph isn't on `page` (a past-end offset is
   *  clamped by the engine, never null). */
  caretRect(page: number, node: number, offset: number): Promise<CaretRect | null> {
    return this.invoke<CaretRect | null>("caret_rect", { page, node, offset });
  }

  /** Cell-addressed caret, hit half (issue 053) — the `HitTestCell` Intent through the GENERAL
   *  `apply_intent_json` command (the same op-bus dispatch the wasm applyIntent lane runs). The
   *  `{kind:"hitCell", hit}` outcome carries hwp-session's `CellTextHitDto` verbatim (snake_case —
   *  no remap; 043 homomorphic parity with the wasm binding). `null` off any cell text (018). */
  async hitTestCellText(page: number, x: number, y: number): Promise<CellTextHit | null> {
    const out = (await this.applyIntent({ intent: "HitTestCell", page, x, y })) as { hit?: CellTextHit | null };
    return out.hit ?? null;
  }

  /** Cell-addressed caret, geometry half (issue 053) — the `CaretRectCell` Intent via the same general
   *  command; `{kind:"caretCell", caret}` matches `CellCaretRect` verbatim. `null` on an unresolvable
   *  address; a PAST-END offset CLAMPS (a rect, never null). */
  async caretRectCell(
    section: number,
    block: number,
    row: number,
    col: number,
    para: number,
    offset: number,
    path?: CellAddr[],
  ): Promise<CellCaretRect | null> {
    const out = (await this.applyIntent({
      intent: "CaretRectCell",
      section,
      block,
      row,
      col,
      para,
      offset,
      ...(path && path.length > 1 ? { path } : {}),
    })) as {
      caret?: CellCaretRect | null;
    };
    return out.caret ?? null;
  }

  /** Find (issue 045) — the desktop `find_text` command (same op-bus `do_find` the wasm `Find` Intent
   *  uses, so identical matches). Its `FindMatchDto` (node/start/len/section/block) matches `FindMatch`
   *  verbatim — no remap. `caseSensitive`/`wholeWord` are the command's camelCase param keys. Read-only,
   *  no undo unit. */
  find(query: string, opts: FindOptions): Promise<FindMatch[]> {
    return this.invoke<FindMatch[]>("find_text", { query, caseSensitive: !!opts.caseSensitive, wholeWord: !!opts.wholeWord });
  }

  /** Replace (issue 045) — the desktop `replace_text` command, ONE undo unit (all=false → the first match
   *  in the doc). Its `ReplaceResult` ({replaced, pages}) matches editor-core's `ReplaceResult` verbatim.
   *  Same run-preserving op-bus core as the wasm `Replace` Intent (040 교훈: no plain-text collapse). */
  async replace(query: string, replacement: string, opts: FindReplaceOptions): Promise<ReplaceResult> {
    const result = await this.invoke<ReplaceResult>("replace_text", {
      query,
      replacement,
      caseSensitive: !!opts.caseSensitive,
      wholeWord: !!opts.wholeWord,
      all: !!opts.all,
    });
    await this.syncRevision(true);
    return result;
  }

  /** Apply one schema-v0 Intent through the desktop's GENERAL `apply_intent_json` command (issue 043) —
   *  the SAME op-bus (`hwp_mcp::apply_intent_json`) the wasm backend dispatches. The whole schema is
   *  covered (SetTableCellRuns / SetCellRangeFmt / ApplyContent / TableInsertRows / …), so no Intent
   *  silently no-ops; the command returns the `{kind, …}` Outcome (wasm-identical) and rejects with the
   *  typed op-bus error verbatim on a refused edit. */
  async applyIntent(intent: Intent): Promise<Outcome> {
    const outcome = await this.invoke<Outcome>("apply_intent_json", { intent });
    await this.syncRevision(true);
    return outcome;
  }

  async proposeIntents(intents: Intent[]): Promise<ProposalV1> {
    const out = await this.applyIntent({ intent: "ProposeIntents", intents });
    if (out.kind !== "proposalV1") throw new Error(`engine returned ${out.kind}, expected proposalV1`);
    return out as unknown as ProposalV1;
  }

  async commitProposal(proposalId: string, expectedRevision: number): Promise<number> {
    const out = await this.applyIntent({
      intent: "CommitProposal",
      proposal_id: proposalId,
      expected_revision: expectedRevision,
    });
    if (out.kind !== "committed" || typeof out.ops !== "number") {
      throw new Error(`engine returned ${out.kind}, expected committed`);
    }
    return out.ops;
  }

  async undo(): Promise<boolean> {
    const changed = await this.invoke<boolean>("history_step", { redo: false });
    if (changed) await this.syncRevision(true);
    return changed;
  }

  async redo(): Promise<boolean> {
    const changed = await this.invoke<boolean>("history_step", { redo: true });
    if (changed) await this.syncRevision(true);
    return changed;
  }

  async clearRedo(): Promise<void> {
    await this.invoke<void>("clear_redo");
  }

  async historyDepths(): Promise<import("@auto-hwp/editor-core").HistoryDepths> {
    const [undo, redo] = await this.invoke<[number, number]>("history_depths");
    return { undo, redo };
  }

  async registerFont(family: string, bytes: Uint8Array): Promise<void> {
    await this.invoke<void>("register_font", { family, bytes: Array.from(bytes) });
  }

  hasFont(): boolean {
    return true; // native font stack is always available in the desktop shell
  }

  /** PDF export as BYTES via the desktop `export_pdf_bytes` (issue 043 — the byte twin of the app's
   *  path-based save). Tauri serializes the `Vec<u8>` as a number array; wrap it back into a Uint8Array
   *  so the workspace's `download()` gets the SAME shape the wasm backend returns. On a build without
   *  `--features pdf` the command rejects with an actionable message (the workspace toasts it). */
  async exportPdf(): Promise<Uint8Array> {
    return new Uint8Array(await this.invoke<number[]>("export_pdf_bytes"));
  }

  exportHtml(): Promise<string> {
    return this.invoke<string>("render_doc_html");
  }

  /** Round-trip-safe HWPX as BYTES via the desktop `export_hwpx_bytes` (issue 043 — the byte twin of
   *  the app's path save; reuses `hwp_mcp::export_bytes`). Same Uint8Array shape as the wasm backend. */
  async toHwpx(): Promise<Uint8Array> {
    return new Uint8Array(await this.invoke<number[]>("export_hwpx_bytes"));
  }

  dispose(): void {
    /* the desktop session outlives the component; nothing to free here */
  }
}
