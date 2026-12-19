import type { EngineAdapter } from "./adapter";
import { type EditPolicy, type EditTarget, EditVetoedError, intentTargets } from "./editPolicy";
import { Emitter } from "./events";
import type { Anchor, CellAddr, CellFit, DocContext, ImageBox, Intent, NormalizeReport, OpenResult, OutlineItem, PageGeom, PageUsage, ProposalV1, RunSpec } from "./types";

/** Options for `DocSession.applyBatch`. */
export interface ApplyBatchOptions {
  /** Typing-coalescing key (#369): a batch with the SAME key as the previous batch, arriving within the
   *  session's coalesce window with nothing else in between, EXTENDS the top undo step instead of
   *  pushing a new one. Caret controllers derive it with `TypingCoalescer`. */
  coalesceKey?: string;
}

/** `DocSession` construction options. */
export interface DocSessionOptions {
  /** A pause longer than this (ms) between two keyed batches starts a new undo step. Default 1000. */
  coalesceWindowMs?: number;
  /** Clock (tests inject a fake one). Default `Date.now`. */
  now?: () => number;
  /** Host-defined editable regions + intent veto (#368). See `EditPolicy`. */
  editPolicy?: EditPolicy;
}

/// DocSession — the document lifecycle facade over an EngineAdapter (SDK-LAYERS L2), DESCENDED from
/// HwpWorkspace's document/undo/font state. It owns: the open-document metadata (`OpenResult`), the
/// undo/redo BATCH stacks (one applied AI proposal = one batch of N ops = one user-facing undo), the
/// registered-font family, and re-querying the page count after edits/font swaps re-paginate.
///
/// It emits two signals the UI subscribes to:
///  - `onDocChange(meta)` — the OpenResult (pages/format/editable) changed (open/apply/undo/font).
///  - `onLayoutInvalidated()` — the rendered pages are stale; the UI should re-fetch page SVGs.
///
/// DOM concerns (blob URLs, @font-face injection, file download, toasts) stay in the UI layer — this
/// core only speaks to the adapter and holds document state.
export class DocSession {
  private meta: OpenResult | null = null;
  private undoBatches: number[] = []; // sizes (ops per applied proposal)
  private redoBatches: number[] = [];
  private fontFamily: string | null = null;
  /** #369 — the coalesce key of the TOP undo batch + when it was last extended (null = not keyed). */
  private topKey: string | null = null;
  private topKeyAt = 0;
  private readonly coalesceWindowMs: number;
  private readonly now: () => number;
  /** #368 — host edit policy (null = everything editable, the pre-#368 behavior). */
  private policy: EditPolicy | null = null;
  private editabilityChanged = new Emitter<void>();

  private docChanged = new Emitter<OpenResult | null>();
  private layoutInvalidated = new Emitter<void>();

  constructor(
    private adapter: EngineAdapter,
    opts: DocSessionOptions = {},
  ) {
    this.coalesceWindowMs = opts.coalesceWindowMs ?? 1000;
    this.now = opts.now ?? Date.now;
    this.policy = opts.editPolicy ?? null;
  }

  // ── edit policy (#368) ───────────────────────────────────────────────────
  /** Install (or clear with `null`) the host edit policy. Emits `onEditabilityChange` so carets and
   *  handles re-evaluate (`EditorCore.invalidateEditability` does the caret half). */
  setEditPolicy(policy: EditPolicy | null): void {
    this.policy = policy;
    this.editabilityChanged.emit();
  }
  getEditPolicy(): EditPolicy | null {
    return this.policy;
  }
  /** Fires when the policy is replaced or `invalidateEditability()` is called (dynamic predicates). */
  onEditabilityChange(l: () => void): () => void {
    return this.editabilityChanged.on(() => l());
  }
  /** Signal that the host's `editable` answers changed (e.g. a collaborator locked a cell). */
  invalidateEditability(): void {
    this.editabilityChanged.emit();
  }
  /** Whether the policy allows editing `target` (always true without a predicate). */
  canEdit(target: EditTarget): boolean {
    const pred = this.policy?.editable;
    if (!pred) return true;
    try {
      return pred(target) !== false;
    } catch {
      return false; // a throwing predicate fails closed
    }
  }
  /** Run the policy over a batch: every target of every Intent must be editable, then `beforeApply`
   *  may veto or rewrite (a rewrite is re-checked). Returns the Intents to apply; throws
   *  `EditVetoedError` BEFORE anything reaches the adapter. */
  checkIntents(intents: Intent[]): Intent[] {
    if (!this.policy) return intents;
    const assertEditable = (list: Intent[]) => {
      for (const intent of list) {
        for (const t of intentTargets(intent)) if (!this.canEdit(t)) throw new EditVetoedError(list, t);
      }
    };
    assertEditable(intents);
    const hook = this.policy.beforeApply;
    if (!hook) return intents;
    let verdict: boolean | Intent[];
    try {
      verdict = hook(intents);
    } catch {
      verdict = false; // fail closed
    }
    if (verdict === false) throw new EditVetoedError(intents, null);
    if (verdict === true) return intents;
    assertEditable(verdict);
    return verdict;
  }

  // ── getters ──────────────────────────────────────────────────────────────
  getMeta(): OpenResult | null {
    return this.meta;
  }
  get pages(): number {
    return this.meta?.pages ?? 0;
  }
  get editable(): boolean {
    return this.meta?.editable ?? false;
  }
  get format(): string {
    return this.meta?.format ?? "";
  }
  /** The currently registered font family (drives metrics + PDF), or null before any register. */
  getFontFamily(): string | null {
    return this.fontFamily;
  }
  canUndo(): boolean {
    return this.undoBatches.length > 0;
  }
  canRedo(): boolean {
    return this.redoBatches.length > 0;
  }
  supportsProposals(): boolean {
    return this.adapter.proposeIntents != null && this.adapter.commitProposal != null;
  }
  /** The current undo-stack DEPTH (count of applied batches). The chat's per-card 되돌리기 reads this to
   *  know whether a given applied turn's batch is STILL the top of the stack: `applyBatch` pushes a batch
   *  atomically, so a batch is top-of-stack ⇔ the depth recorded right after applying it still equals the
   *  live depth. Offering revert only for the top keeps it honest — a plain `undo()` then pops exactly it
   *  (never the wrong batch). Non-top edits are shown disabled until the batches above them are undone. */
  undoDepth(): number {
    return this.undoBatches.length;
  }

  /** Session batch counts and engine snapshot counts when available. */
  async historyDepths() {
    return {
      undoBatches: this.undoBatches.length,
      redoBatches: this.redoBatches.length,
      engine: (await this.adapter.historyDepths?.()) ?? null,
    };
  }

  /** Discard the engine redo snapshots and corresponding session batches. */
  async clearRedo(): Promise<boolean> {
    if (!this.adapter.clearRedo) return false;
    await this.adapter.clearRedo();
    this.redoBatches = [];
    return true;
  }

  // ── subscriptions ────────────────────────────────────────────────────────
  onDocChange(l: (meta: OpenResult | null) => void): () => void {
    return this.docChanged.on(l);
  }
  onLayoutInvalidated(l: () => void): () => void {
    return this.layoutInvalidated.on(() => l());
  }

  // ── commands ─────────────────────────────────────────────────────────────
  /** Open a document from bytes: opens via the adapter, resets undo/redo + font, and signals. */
  async open(bytes: Uint8Array, name?: string): Promise<OpenResult> {
    const r = await this.adapter.open(bytes, name);
    this.meta = r;
    this.undoBatches = [];
    this.redoBatches = [];
    this.topKey = null;
    this.fontFamily = null;
    this.docChanged.emit(r);
    this.layoutInvalidated.emit();
    return r;
  }

  /** Mark the session as having no open document (the host cleared the document). */
  close(): void {
    this.meta = null;
    this.undoBatches = [];
    this.redoBatches = [];
    this.topKey = null;
    this.docChanged.emit(null);
  }

  /** Apply a batch of Intents as ONE undo unit. Applies each in order, records the batch size, clears
   *  the redo stack, re-queries the page count (edits re-paginate), and signals. Rethrows on failure so
   *  the UI can surface the error / trap-recovery message. Resolves to how many ops were applied.
   *
   *  ⚠️ ATOMIC (이슈 caret-undo 증상 4 실측): a batch that fails PART WAY THROUGH used to leave the ops
   *  that already succeeded committed in the ENGINE while pushing NO batch here — orphan engine undo
   *  units the bookkeeping knew nothing about. Consequences measured live (sample-8p, 표 채우기 2건 중
   *  2번째가 병합 셀에 걸려 `no active cell` 로 거절):
   *   · the chat says "적용 실패" while the document IS changed (거짓 안내 + 승인 없는 콘텐츠 변경),
   *   · the applied turn never becomes "applied", so no per-card 되돌리기 exists,
   *   · a later ⌘Z pops the PREVIOUS batch's N units, which now peel off the orphans instead — the
   *     document walks backwards through edits the user never asked to undo.
   *  So a failing batch now ROLLS ITSELF BACK (one `adapter.undo()` per already-applied op) before
   *  rethrowing: "적용 실패" once again means "문서는 그대로다". If the rollback itself can't complete
   *  (an adapter that refuses/returns false), whatever survived is RECORDED as a batch so it stays
   *  reachable by a single undo — we never leave a mutation outside the undo bookkeeping (규율 6).
   *  ⚠️ WASM TRAP 케이스: the adapter has ALREADY reset+reopened the document by the time it rethrows,
   *  so the engine's undo stack is empty and the rollback records a batch that undoes nothing. That is
   *  deliberately the safe side of the trade (a no-op undo entry vs. an untracked mutation); the UI's
   *  trap lane (`onTrap`) is what tells the user their last edit was rolled back. */
  async applyBatch(intents: Intent[], opts: ApplyBatchOptions = {}): Promise<number> {
    intents = this.checkIntents(intents); // #368 — vetoed before any adapter call
    const key = opts.coalesceKey ?? null;
    // #369 — may this batch EXTEND the top undo step? Same key, nothing in between (any other batch,
    // undo, redo or external edit clears `topKey`), no redo branch, and within the pause window.
    const join =
      key !== null &&
      key === this.topKey &&
      this.undoBatches.length > 0 &&
      this.redoBatches.length === 0 &&
      this.now() - this.topKeyAt <= this.coalesceWindowMs;

    // #371 — ATOMIC lane: one engine call, one reflow, one engine undo unit. The engine itself
    // guarantees "failure = no change", so there is nothing to roll back here.
    if (this.adapter.applyIntents) {
      if (intents.length === 0) return 0;
      const r = await this.adapter.applyIntents(intents, key !== null ? { coalesceKey: key, coalesce: join } : undefined);
      if (r.changed) {
        // An engine-joined batch extends the top unit, which is already ONE engine undo → nothing to push.
        if (!r.joined) this.undoBatches.push(1);
        this.redoBatches = [];
        this.topKey = key;
        this.topKeyAt = this.now();
        await this.refreshPages();
        this.layoutInvalidated.emit();
      }
      return r.applied;
    }

    let applied = 0;
    try {
      for (const intent of intents) {
        await this.adapter.applyIntent(intent);
        applied++;
      }
    } catch (e) {
      if (applied > 0) {
        let rolledBack = 0;
        for (let i = 0; i < applied; i++) {
          const ok = await this.adapter.undo().catch(() => false);
          if (!ok) break; // the engine stopped undoing — stop asking and record the remainder
          rolledBack++;
        }
        const survived = applied - rolledBack;
        if (survived > 0) {
          this.undoBatches.push(survived); // still one-click undoable
          this.topKey = null;
        }
        this.redoBatches = [];
        await this.refreshPages();
        this.layoutInvalidated.emit();
      }
      throw e;
    }
    // An EMPTY proposal changed nothing — pushing a size-0 batch would leave a phantom the next `undo()`
    // pops and reports as "아무것도 되돌리지 않음"(⌘Z 무반응의 한 갈래). Record only real work.
    if (applied > 0) {
      // #369 fallback lane (adapters without `applyIntents`): a coalesced batch grows the top batch's
      // engine-unit count, so ONE `undo()` still replays exactly the units it covers.
      if (join) this.undoBatches[this.undoBatches.length - 1] += applied;
      else this.undoBatches.push(applied);
      this.redoBatches = [];
      this.topKey = key;
      this.topKeyAt = this.now();
      await this.refreshPages();
      this.layoutInvalidated.emit();
    }
    return applied;
  }

  /** Scratch-preview a strictly decoded canonical transaction. The engine's live revision, document,
   *  and undo depth are unchanged; the returned identity is valid only for its `base_revision`. */
  async propose(intents: Intent[]): Promise<ProposalV1> {
    if (!this.adapter.proposeIntents) throw new Error("canonical Proposal v1 is unsupported by this adapter");
    return this.adapter.proposeIntents(this.checkIntents(intents));
  }

  /** Commit one revision-bound proposal as exactly ONE engine/user undo unit. */
  async commitProposal(proposal: ProposalV1): Promise<number> {
    if (!this.adapter.commitProposal) throw new Error("canonical Proposal v1 is unsupported by this adapter");
    // #368 — the policy may have tightened since the preview; a rewrite can't apply to a sealed proposal.
    if (this.checkIntents(proposal.intents) !== proposal.intents) throw new EditVetoedError(proposal.intents, null);
    const applied = await this.adapter.commitProposal(proposal.proposal_id, proposal.base_revision);
    this.undoBatches.push(1);
    this.topKey = null;
    this.redoBatches = [];
    await this.refreshPages();
    this.layoutInvalidated.emit();
    return applied;
  }

  /** Record that ONE engine undo unit was applied OUTSIDE `applyBatch` — used by `FindController` when it
   *  mutates through the adapter's NATIVE replace command (`TauriAdapter` → `replace_text`) instead of the
   *  generic `applyIntent` lane, so the undo bookkeeping stays coherent (issue 045 undo 실측). The engine's
   *  replace-all is ONE `do_ops` = ONE undo unit, so this pushes a batch of size 1; a later `undo()` then
   *  reverts the whole replace with one `adapter.undo()`. Also re-queries the page count + signals a layout
   *  invalidation, exactly like `applyBatch`, so the view re-paginates/repaints and any open find bar knows
   *  its matches went stale (refreshToken bump). */
  async recordExternalEdit(): Promise<void> {
    this.undoBatches.push(1);
    this.topKey = null;
    this.redoBatches = [];
    await this.refreshPages();
    this.layoutInvalidated.emit();
  }

  /** Undo the last applied batch (N adapter.undo() calls). Resolves `false` (no-op) when the stack is
   *  empty, `true` when a batch was undone. */
  async undo(): Promise<boolean> {
    const n = this.undoBatches[this.undoBatches.length - 1];
    if (!n) return false;
    let done = 0;
    while (done < n && await this.adapter.undo().catch(() => false)) done++;
    if (!done) return false;
    this.topKey = null;
    this.undoBatches.pop();
    if (done < n) this.undoBatches.push(n - done);
    this.redoBatches.push(done);
    await this.refreshPages();
    this.layoutInvalidated.emit();
    return true;
  }

  /** Redo the last undone batch. Resolves `false` (no-op) when the stack is empty, `true` otherwise. */
  async redo(): Promise<boolean> {
    const n = this.redoBatches[this.redoBatches.length - 1];
    if (!n) return false;
    let done = 0;
    while (done < n && await this.adapter.redo().catch(() => false)) done++;
    if (!done) return false;
    this.topKey = null;
    this.redoBatches.pop();
    if (done < n) this.redoBatches.push(n - done);
    this.undoBatches.push(done);
    await this.refreshPages();
    this.layoutInvalidated.emit();
    return true;
  }

  /** Register a font into the engine (metrics + PDF). Registering re-layouts (issue 022): re-query the
   *  page count + signal a layout invalidation. The UI additionally builds the screen @font-face. */
  async registerFont(family: string, bytes: Uint8Array): Promise<void> {
    await this.adapter.registerFont(family, bytes);
    this.fontFamily = family;
    await this.refreshPages();
    this.layoutInvalidated.emit();
  }

  /** Toggle "레이아웃 정리" (layout normalization) — recovers a lossy hwp→hwpx conversion's inflated
   *  line-spacing (default OFF = faithful). Like `registerFont`, it re-paginates and re-renders. Returns
   *  the engine report (whether the document actually looked degraded), or `null` when the backend
   *  can't answer (the UI then hides the toggle). */
  async setNormalize(on: boolean): Promise<NormalizeReport | null> {
    if (!this.adapter.setNormalize) return null;
    const report = await this.adapter.setNormalize(on);
    await this.refreshPages();
    this.layoutInvalidated.emit();
    return report;
  }

  /** End the current typing run (#369): the next keyed batch starts a new undo step even if its key
   *  matches. Call on caret moves / blur when the controller cannot express it through the key. */
  breakCoalescing(): void {
    this.topKey = null;
  }

  /** Engine undo depth + byte budget (#372; `0` = unbounded). The engine evicts its OLDEST snapshots;
   *  this session drops the matching oldest batches so the two stacks stay aligned (a dropped batch
   *  could no longer be undone anyway). Resolves `false` when the backend can't set limits. */
  async setUndoLimits(depth: number, budgetBytes = 0): Promise<boolean> {
    if (!this.adapter.setUndoLimits) return false;
    await this.adapter.setUndoLimits(depth, budgetBytes);
    const stats = await this.adapter.undoStats?.();
    // Each batch costs ≥1 engine unit; keep the newest batches whose units the engine still holds.
    let units = stats ? stats.snapshots : depth > 0 ? depth : Infinity;
    let keep = 0;
    for (let i = this.undoBatches.length - 1; i >= 0 && units >= this.undoBatches[i]; i--) {
      units -= this.undoBatches[i];
      keep++;
    }
    if (keep < this.undoBatches.length) this.undoBatches = this.undoBatches.slice(this.undoBatches.length - keep);
    return true;
  }

  /** Per-cell fit / overflow of the placed table at `(section, block)` (#347 via #371 parity), or
   *  `null` (not a placed table / backend can't answer). Read-only — no undo unit. */
  async cellFits(section: number, block: number): Promise<CellFit[] | null> {
    return (await this.adapter.tableCellFits?.(section, block)) ?? null;
  }

  /** How full each page's body is (#347), or `[]` when the backend can't answer. Read-only. */
  async pageUsage(): Promise<PageUsage[]> {
    return (await this.adapter.pageUsage?.()) ?? [];
  }

  // ── read-only geometry / runs (issue 027 — optional adapter methods) ──────────────────────────────
  /** Column-boundary x's (own-render px) of the table at `(section, block)` on `page` for the resize
   *  handles, or `null` (table off-page / backend can't answer). Read-only — no undo unit. */
  async colBoundaries(page: number, section: number, block: number): Promise<number[] | null> {
    return (await this.adapter.tableColBoundaries?.(page, section, block)) ?? null;
  }

  /** Row-boundary y's (own-render px) of the table at `(section, block)` on `page` for the row-height
   *  drag handles (issue 031), or `null` (table off-page / backend can't answer). A SPLIT table returns
   *  the per-page FRAGMENT's boundaries (023). Read-only — no undo unit. */
  async rowBoundaries(page: number, section: number, block: number): Promise<number[] | null> {
    return (await this.adapter.tableRowBoundaries?.(page, section, block)) ?? null;
  }

  /** Page geometry (own-render px) for the ruler, or `null` (out of range / backend can't answer). */
  async pageGeom(page: number): Promise<PageGeom | null> {
    return (await this.adapter.pageGeometry?.(page)) ?? null;
  }

  /** The anchored IMAGE under a page-local px point (issue 049) — the topmost image's own box + anchor, or
   *  `null` (no image there / backend can't answer). Read-only — no undo unit. Drives image click-select. */
  async imageAt(page: number, x: number, y: number): Promise<ImageBox | null> {
    return (await this.adapter.imageAt?.(page, x, y)) ?? null;
  }

  /** The placed box of the image anchored at `(section, block)` on `page` (issue 049), or `null` (not on
   *  the page / backend can't answer). Re-queried after a move/resize commit to re-place the overlay +
   *  apply-verify the edit (적용-확인). Read-only — no undo unit. */
  async imageBbox(page: number, section: number, block: number): Promise<ImageBox | null> {
    return (await this.adapter.imageBbox?.(page, section, block)) ?? null;
  }

  /** The CURRENT styled runs of the `(row, col)` cell of the table at `(section, block)`, or of the
   *  paragraph at `(section, block)` when `row`/`col` are omitted — read by the text-edit popover to
   *  PRESERVE run styling (issue 027 §함정). `[]` when the backend can't answer / the target is empty. */
  async runsAt(section: number, block: number, row?: number, col?: number): Promise<RunSpec[]> {
    return (await this.adapter.blockRuns?.(section, block, row, col)) ?? [];
  }

  /** The CURRENT styled runs of a (possibly NESTED) cell addressed by its descending CellPath (issue 064
   *  Tier-2) — the nested-cell twin of {@link runsAt}. The inline editor prefills a nested LEAF cell from
   *  this. Falls back to the flat `blockRuns(section, path[0])` when the backend lacks `blockRunsPath`
   *  (so a length-1 path still prefills on older adapters); `[]` when nothing answers. */
  async runsAtPath(section: number, path: CellAddr[]): Promise<RunSpec[]> {
    if (path.length === 0) return [];
    if (this.adapter.blockRunsPath) return (await this.adapter.blockRunsPath(section, path)) ?? [];
    // Fallback: only a length-1 (non-nested) path can be served by the flat reader.
    const a = path[path.length - 1];
    return (await this.adapter.blockRuns?.(section, a.block, a.row, a.col)) ?? [];
  }

  /** The document outline (issue 046) — the top-level headings for the left nav panel, or `[]` when the
   *  document has no detected heading / the backend can't answer (the UI then falls back to a page list).
   *  Read-only — no undo unit. */
  async outline(): Promise<OutlineItem[]> {
    return (await this.adapter.outline?.()) ?? [];
  }

  /** Build the read-only DocContext handed to the host AI callback (meta + the marked anchors). */
  docContext(anchors: Anchor[]): DocContext {
    return {
      format: this.meta?.format ?? "",
      editable: this.meta?.editable ?? false,
      sections: this.meta?.sections ?? 0,
      pages: this.meta?.pages ?? 0,
      anchors,
    };
  }

  // Re-query the live page count and fold it into `meta` (keeps a transient error from wiping the count).
  private async refreshPages(): Promise<void> {
    try {
      const pages = await this.adapter.pageCount();
      if (this.meta) {
        this.meta = { ...this.meta, pages };
        this.docChanged.emit(this.meta);
      }
    } catch {
      /* keep the previous count on a transient error */
    }
  }
}
