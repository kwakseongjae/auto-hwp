// Cell-addressed glyph caret (issue 053 — CARET-GAP §5 P1, the 042 승계) — pure model helpers + the
// headless controller. DOM-free; the React layer draws the caret from `onChange` via a ref (render-0).
//
// ## Address space — the EDITOR ("\n"-split) space, end to end
// The engine's `HitTestCell`/`CaretRectCell` address a caret as `(section, block, row, col, para,
// offset)`, where `para` counts the cell text's "\n"-separated segments — the SAME space `blockRuns`
// reads (paragraphs joined by bare "\n" runs) and `SetTableCellRuns` writes (every "\n" splits a
// paragraph). So the joined-text global offset used to splice runs is EXACT:
//   global = Σ(paraLen_i + 1  for i < para) + offset
// with no ambiguity between paragraph separators and forced line breaks (the engine already reports
// forced breaks as segment boundaries).
//
// ## Contracts pinned here (mirroring caret.ts / 018)
//  1. null policy — a click off any cell text is `null`; an unresolvable address is `null`; neither
//     ever throws. `clear()` is the only other way the caret goes away.
//  2. paraLen clamp — the engine CLAMPS a past-end offset (returns a rect, never null for it); the
//     controller clamps its own moves to `[0, paraLen]` via `clampOffset`.
//  3. Commits go ONLY through `SetTableCellRuns` (§4.1-5 — the run-preserving variant), one intent
//     per keystroke = one undo unit, dispatched through `DocSession.applyBatch` so the layout
//     invalidation / undo bookkeeping stay coherent with every other edit lane.

import type { EngineAdapter } from "./adapter";
import { clampOffset } from "./caret";
import { breakRect, type RangeRect, rectsByProbe, selRange } from "./caretRange";
import { TypingCoalescer } from "./coalesce";
import { Emitter } from "./events";
import { validFocusCell, type FocusCellAddress, type FocusOffset, type PrepareFocus } from "./focus";
import type { RunStyle } from "./runs";
import type { EditTarget } from "./editPolicy";
import type { ApplyBatchOptions, DocSession } from "./session";
import type { CellAddr, CellCaretRect, CellTextHit, Intent, RunSpec } from "./types";

/** The MODEL half of a cell caret: the cell address + the editor-space (para, offset) within it. */
export interface CellCaretAnchor {
  section: number;
  block: number;
  row: number;
  col: number;
  /** Descending CellPath for a nested leaf (issue #48). Absent / length ≤ 1 = the flat 053 lane. */
  path?: CellAddr[];
  /** "\n"-segment ordinal within the cell (the editor paragraph — see the module header). */
  para: number;
  /** Char offset within that paragraph, `0..=paraLen` (never counts a "\n"). */
  offset: number;
  /** 선택 범위의 **고정단**(shift 를 누르기 시작한 자리 — DOM Selection 의 anchor). `offset` 이 이동단
   *  (focus)이라 캐럿 막대는 늘 `offset` 에 선다. 둘이 같으면 범위 없음 = 그냥 캐럿. 본문 캐럿과 **같은
   *  규약**(caretRange.ts). */
  selAnchor: number;
  /** 고정단이 선 문단(#703). `para` 와 같으면 적지 않는다 — 그때는 `selAnchor` 만으로 범위가 정해진다. */
  selPara?: number;
  /** The paragraph's char count — the clamp bound for caret moves. */
  paraLen: number;
}

/** 범위가 있는가. 문단이 다르면 두 오프셋이 같아도 범위다. */
const isRanged = (a: CellCaretAnchor): boolean => a.selPara !== undefined || a.selAnchor !== a.offset;

/** 셀 글 전체에서 고른 구간 `[start, end)`(범위가 없으면 둘 다 캐럿 자리). */
function globalRange(joined: string, a: CellCaretAnchor): { start: number; end: number } {
  return selRange(cellGlobalOffset(joined, a.selPara ?? a.para, a.selAnchor), cellGlobalOffset(joined, a.para, a.offset));
}

/** 범위가 갈 수 있는 구간 `[lo, hi]`(셀 글 전체의 자리)와, 캐럿이 줄에 묶여 있는지. */
interface Reach {
  lo: number;
  hi: number;
  held: boolean;
}

/** `a` 의 캐럿을 셀 글의 `focus` 자리로 옮긴 앵커 — 고정단은 `fixed` 자리(없으면 캐럿으로 접힌다). */
function anchorAt(a: CellCaretAnchor, joined: string, focus: number, fixed = focus): CellCaretAnchor {
  const { selPara: _, ...rest } = a;
  const to = cellParaOffsetAt(joined, focus);
  const from = cellParaOffsetAt(joined, fixed);
  return { ...rest, ...to, selAnchor: from.offset, ...(from.para !== to.para ? { selPara: from.para } : {}) };
}

/** True when `path` is a nested (≥2) CellPath that must use the path commit/read lane (A2). */
export function isNestedPath(path?: CellAddr[]): path is CellAddr[] {
  return !!path && path.length > 1;
}

function pathKey(path: CellAddr[]): string {
  return path.map((s) => `${s.block}.${s.row}.${s.col}`).join("/");
}

function samePath(a: CellAddr[], b: CellAddr[]): boolean {
  return a.length === b.length && a.every((s, i) => s.block === b[i].block && s.row === b[i].row && s.col === b[i].col);
}

function leafRowCol(hit: CellTextHit): { row: number; col: number } {
  if (isNestedPath(hit.path)) {
    const last = hit.path[hit.path.length - 1];
    return { row: last.row, col: last.col };
  }
  return { row: hit.row ?? 0, col: hit.col ?? 0 };
}

type CellAddress = Pick<CellCaretAnchor, "section" | "block" | "row" | "col" | "path">;

function sameCell(a: CellAddress, hit: CellTextHit): boolean {
  if (a.section !== hit.section || a.block !== hit.block) return false;
  if (isNestedPath(a.path) || isNestedPath(hit.path)) {
    return isNestedPath(a.path) && isNestedPath(hit.path) && samePath(a.path, hit.path);
  }
  return a.row === (hit.row ?? 0) && a.col === (hit.col ?? 0);
}

/** A live cell caret: the model anchor + its geometry (own-render PAGE px + the owning page). */
export interface CellCaretState {
  anchor: CellCaretAnchor;
  rect: CellCaretRect;
  /** 선택 범위의 줄별 하이라이트(범위가 없으면 빈 배열) — 오버레이가 그대로 그린다. */
  rects: RangeRect[];
}

// ---- pure helpers (exported for node tests) ----------------------------------------------------

/** The joined editor text of a `blockRuns` result (paragraphs separated by the bare "\n" runs). */
export function runsText(runs: RunSpec[]): string {
  return runs.map((r) => r.text).join("");
}

/** Global (joined-text) char offset of the editor-space `(para, offset)` — clamped into the text. */
export function cellGlobalOffset(joined: string, para: number, offset: number): number {
  const paras = joined.split("\n");
  const p = Math.min(Math.max(0, para), paras.length - 1);
  let base = 0;
  for (let i = 0; i < p; i++) base += paras[i].length + 1;
  return base + clampOffset(offset, paras[p].length);
}

/** Inverse of `cellGlobalOffset`: the `(para, offset, paraLen)` at a global joined-text offset. */
export function cellParaOffsetAt(joined: string, global: number): { para: number; offset: number; paraLen: number } {
  const g = Math.min(Math.max(0, global), joined.length);
  let para = 0;
  let segStart = 0;
  for (let i = 0; i < g; i++) {
    if (joined[i] === "\n") {
      para++;
      segStart = i + 1;
    }
  }
  const segEnd = joined.indexOf("\n", segStart);
  const paraLen = (segEnd === -1 ? joined.length : segEnd) - segStart;
  return { para, offset: g - segStart, paraLen };
}

const STYLE_KEYS = ["bold", "italic", "underline", "strike", "size_pt", "color", "highlight", "font"] as const;

/** A run's style as the edit carries it. A KNOWN off (`false`, from `blockRuns`) is kept: on
 *  `SetParagraphRuns`/`SetTableCellRuns` an omitted field keeps the replaced text's value (#481), so dropping
 *  `bold: false` would turn "not bold" into "whatever the cell's first text is". An absent key stays absent
 *  — "unknown" (e.g. the first char typed into an empty cell), which the engine fills from the cell. */
function styleOf(r: RunSpec): RunStyle {
  const out: RunStyle = {};
  for (const k of STYLE_KEYS) {
    const v = r[k];
    if (v !== undefined) (out as Record<string, unknown>)[k] = v;
  }
  return out;
}

function sameStyle(a: RunStyle, b: RunStyle): boolean {
  return STYLE_KEYS.every((k) => (a[k] ?? undefined) === (b[k] ?? undefined));
}

/** The style inserted text INHERITS between char positions `start..end` of an exploded char array:
 *  nearest non-"\n" char before `start`, else the char at `end`, else scan back past separators, else
 *  unstyled. The single source of the "typing continues the style you're in" rule (spliceRuns + the 059
 *  IME preview both read it). */
function inheritFromChars(chars: { ch: string; style: RunStyle }[], start: number, end: number): RunStyle {
  const prev = chars[start - 1];
  if (prev && prev.ch !== "\n") return prev.style;
  const next = chars[end];
  if (next && next.ch !== "\n") return next.style;
  for (let i = start - 2; i >= 0; i--) if (chars[i].ch !== "\n") return chars[i].style;
  return {};
}

/** The run style text typed/composed at joined-text offset `at` will take — the SAME inherit rule
 *  `spliceRuns` applies (with del=0). Pure + read-only; exported so the 059 IME composition preview can
 *  style its overlay exactly like the coming text (styleOf 재사용) without a commit. */
export function inheritStyleAt(runs: RunSpec[], at: number): RunStyle {
  const chars = explodeRuns(runs);
  const end = Math.min(Math.max(0, at), chars.length);
  return inheritFromChars(chars, end, end);
}

/** Splice a cell's runs at the joined-text offset `at`: delete `del` chars ENDING at `at`, then
 *  insert `insert` there — preserving every untouched run's style and INHERITING the style of the
 *  nearest non-"\n" char before the caret for the inserted text (typing continues the style you are
 *  in; a fresh/empty cell types unstyled). "\n" chars re-emit as BARE separator runs (the exact shape
 *  `blockRuns` reads back and `SetTableCellRuns` splits on), so a typed "\n" splits the paragraph.
 *  Pure + total: offsets are clamped, and a fully-cleared cell yields one empty run (the documented
 *  "clear, don't no-op" shape from `inheritRuns`). */
export function spliceRuns(runs: RunSpec[], at: number, del: number, insert: string): RunSpec[] {
  const chars = explodeRuns(runs);
  const end = Math.min(Math.max(0, at), chars.length);
  const start = Math.max(0, end - Math.max(0, del));
  // Inherit for the insertion: nearest non-separator char before the caret; else the char after; else
  // scan back past separators; else unstyled (shared with the 059 IME preview via inheritFromChars).
  const insStyle = inheritFromChars(chars, start, end);
  return regroupRuns([...chars.slice(0, start), ...[...insert].map((ch) => ({ ch, style: insStyle })), ...chars.slice(end)]);
}

/** The runs of `[start, end)` with the style each char carries — what a selected range holds. */
export function sliceRuns(runs: RunSpec[], start: number, end: number): RunSpec[] {
  return regroupRuns(explodeRuns(runs).slice(Math.max(0, start), Math.max(0, end)));
}

/** One char of a paragraph/cell text with the run style it carries — the intermediate form every
 *  run-preserving edit works in (splice / range styling). */
type Ch = { ch: string; style: RunStyle };

/** Runs → per-char array (styles attached). The inverse of `regroupRuns`. */
function explodeRuns(runs: RunSpec[]): Ch[] {
  const chars: Ch[] = [];
  for (const r of runs) {
    const style = styleOf(r);
    for (const ch of r.text) chars.push({ ch, style });
  }
  return chars;
}

/** Per-char array → runs: consecutive same-style chars merge; every "\n" is its own BARE separator run
 *  (the exact shape `blockRuns` reads back and `SetTableCellRuns` splits on). A fully-cleared text
 *  yields one empty run ("clear, don't no-op"). */
function regroupRuns(chars: Ch[]): RunSpec[] {
  const out: RunSpec[] = [];
  for (const c of chars) {
    if (c.ch === "\n") {
      out.push({ text: "\n" });
      continue;
    }
    const last = out[out.length - 1];
    if (last && last.text !== "\n" && sameStyle(styleOf(last), c.style)) {
      last.text += c.ch;
    } else {
      out.push({ text: c.ch, ...c.style });
    }
  }
  if (out.length === 0) out.push({ text: "" });
  return out;
}

/** The character style attributes a range toggle can flip (booleans only — 크기/색/글꼴 은 리본의 몫). */
export type ToggleKey = "bold" | "italic" | "underline" | "strike";

/** True when EVERY char of `[start, end)` already carries `key` (the toggle's "켜져 있다" test — 부분만
 *  굵은 선택에 ⌘B 를 누르면 전체가 굵어지는 워드프로세서 관례). An empty range is `false`. */
export function rangeHasStyle(runs: RunSpec[], start: number, end: number, key: ToggleKey): boolean {
  const chars = explodeRuns(runs);
  const s = Math.max(0, Math.min(start, chars.length));
  const e = Math.max(0, Math.min(end, chars.length));
  if (e <= s) return false;
  for (let i = s; i < e; i++) if (chars[i].ch !== "\n" && chars[i].style[key] !== true) return false;
  return true;
}

/** Set/clear ONE boolean char attribute over `[start, end)`, preserving every other attribute of every
 *  run (색/크기/글꼴/이웃 런) — the run-preserving twin of `spliceRuns` for 부분 서식. Pure + total
 *  (offsets clamp); the text is untouched, so a commit through `SetParagraphRuns`/`SetTableCellRuns`
 *  changes formatting only. */
export function styleRunRange(runs: RunSpec[], start: number, end: number, key: ToggleKey, on: boolean): RunSpec[] {
  const chars = explodeRuns(runs);
  const s = Math.max(0, Math.min(start, chars.length));
  const e = Math.max(0, Math.min(end, chars.length));
  const next = chars.map((c, i) => {
    if (i < s || i >= e || c.ch === "\n") return c;
    const style: RunStyle = { ...c.style };
    // Off is said out loud (#481) — a dropped key would keep the replaced text's value.
    style[key] = on;
    return { ch: c.ch, style };
  });
  return regroupRuns(next);
}

// ---- controller ---------------------------------------------------------------------------------

/// CellCaretController — the headless cell caret: click → anchor+rect, arrow moves, per-keystroke
/// text commits. All async entry points are CHAINED (a fast key burst applies strictly in order —
/// each commit reads the runs the previous one wrote). Emits `onChange(state | null)`; the React
/// CaretLayer draws from that with zero workspace re-renders.
export class CellCaretController {
  private state: CellCaretState | null = null;
  private changed = new Emitter<CellCaretState | null>();
  private chain: Promise<unknown> = Promise.resolve();
  private focusVersion = 0;
  /** 마우스 글자 드래그가 셀 하나를 소유하는 동안의 고정 주소. */
  private dragging: CellAddress | null = null;
  /** 가장 새 `dragTo` — 밀린 포인터 자리는 건너뛰고 마지막 자리만 푼다. */
  private dragSeq = 0;
  /** 드래그가 시작 셀 밖(셀 고르기)에 나가 있는 동안 true. */
  private outside = false;
  /** #699 — 살아 있는 캐럿 밖에서 누른 드래그의 시작 자리. 끌리기 전에는 아무것도 바꾸지 않는다. */
  private pressed: CellCaretState["anchor"] | null = null;
  /** 포인터 종료 뒤 늦은 cell hit가 드래그 소유권을 되살리지 못하게 하는 취소 세대. */
  private dragGeneration = 0;
  /** (문단, 오프셋) → caret rect 메모(현재 셀 한정 — `memoKey` 가 바뀌면 버린다). 범위 하이라이트가 오프셋을
   *  훑어야 해서 생긴 캐시. */
  private rectMemo = new Map<string, CellCaretRect | null>();
  private memoKey = "";
  /** #369 — groups consecutive keystrokes into word-level undo steps. */
  private typing = new TypingCoalescer();
  /** #368 — the last `clickAt` landed on cell text the host's edit policy refuses. */
  lastClickVetoed = false;
  /** 제 편집을 보내는 동안 true — 끝나면 제가 다시 세우므로 따라가지 않는다. */
  private committing = false;
  /** 글이 줄어 끌려 온 캐럿의 원래 자리 — 다시 실행으로 글이 돌아오면 캐럿도 돌아간다. */
  private wish: { on: CellCaretAnchor; want: CellCaretAnchor } | null = null;
  /** 밖에서 온 편집을 따라 다시 세운 자리를 알리는 동안 true — 듣는 쪽이 입력 초점을 가져오지 않게(#715). */
  following = false;

  constructor(
    private adapter: EngineAdapter,
    private session: DocSession,
  ) {
    // 기하 캐시는 **레이아웃이 바뀌면 전부 거짓말**이 된다 — 우리 커밋뿐 아니라 바깥의 ⌘Z/AI 적용/문서
    // 교체도 마찬가지다. 세션의 무효화 신호 하나에 묶어 버린다(캐시가 캐럿을 엉뚱한 자리에 그리지 않게).
    this.session.onLayoutInvalidated(() => {
      this.rectMemo.clear();
      this.focusVersion++;
      if (!this.committing && this.state) this.follow();
    });
  }

  /** 밖에서 온 편집(제안 확정 · 실행취소 · 정렬 · 글자 크기) 뒤에 캐럿과 고른 범위를 글이 옮겨 간 자리에 다시 세운다(#715).
   *  글이 줄었으면 두 끝을 새 길이에 맞추고, 그 셀이 없어졌으면 캐럿도 사라진다. */
  private follow(): void {
    const version = this.focusVersion;
    // 기다리는 사이 캐럿이 풀렸거나(문서 교체 · Escape) 더 새 편집이 왔다 — 되살리지도 지우지도 않는다
    const stale = () => version !== this.focusVersion;
    void this.enqueue(async () => {
      const a = this.state?.anchor;
      if (!a || stale()) return;
      const runs = await this.readRuns(a).catch(() => null);
      if (!runs) {
        if (!stale()) this.clear(true);
        return;
      }
      const joined = runsText(runs);
      const at = (para: number, offset: number) => cellGlobalOffset(joined, para, offset);
      const want = this.wish?.on === a ? this.wish.want : a;
      const next = anchorAt(a, joined, at(want.para, want.offset), at(want.selPara ?? want.para, want.selAnchor));
      const bar = await this.probeRect(next, next.offset);
      if (bar && a.paraLen < next.paraLen) {
        // 글이 늘었거나, 호스트가 줄보다 짧게 캐럿을 묶어 둔 것이다 — 호스트에게 다시 묻는다
        const hit = await this.adapter.hitTestCellText!(bar.page, bar.x, bar.top + bar.height / 2);
        if (hit && hit.para === next.para && sameCell(next, hit)) next.paraLen = hit.para_len;
      }
      await this.publish(next, bar ?? undefined, stale);
      const now = this.state?.anchor;
      this.wish = now && !stale() ? { on: now, want } : null;
    });
  }

  private async commit(batch: Intent[], options?: ApplyBatchOptions): Promise<void> {
    this.committing = true;
    try {
      await this.session.applyBatch(batch, options);
    } finally {
      this.committing = false;
    }
  }

  /** Whether this backend can answer cell caret queries at all (018: absent methods = feature off). */
  get supported(): boolean {
    return !!(this.adapter.hitTestCellText && this.adapter.caretRectCell && this.adapter.blockRuns);
  }

  get(): CellCaretState | null {
    return this.state;
  }

  onChange(l: (s: CellCaretState | null) => void): () => void {
    return this.changed.on(l);
  }

  /** Drop the caret (Escape / focus loss / document swap). Emits only when something was cleared. */
  clear(following = false): void {
    this.focusVersion++;
    this.dragGeneration++;
    this.dragging = null;
    this.pressed = null;
    this.rectMemo.clear();
    if (this.state) {
      this.state = null;
      this.following = following;
      this.changed.emit(null);
      this.following = false;
    }
  }

  /** #368 — drop the caret when the host's edit policy no longer allows its cell. */
  revalidate(): void {
    const a = this.state?.anchor;
    if (a && !this.session.canEdit(cellTarget(a.section, a.block, { row: a.row, col: a.col }, a.path))) this.clear();
  }

  /** Queue `fn` after every previously queued operation (strict order under fast keystrokes). */
  private enqueue<T>(fn: () => Promise<T>): Promise<T> {
    const p = this.chain.then(fn);
    this.chain = p.catch(() => undefined);
    return p;
  }

  /** #507 — address-first entry. Resolve everything before publishing; a failed query/policy/page
   *  preparation never clears the current caret or changes the click-veto flag. */
  focusAt(addr: FocusCellAddress, offset: FocusOffset = 0, prepare?: PrepareFocus): Promise<CellCaretState | null> {
    if (!validFocusCell(addr) || !this.supported) return Promise.resolve(null);
    if (isNestedPath(addr.path) && !this.adapter.blockRunsPath) return Promise.resolve(null);
    return this.enqueue(async () => {
      const version = this.focusVersion;
      const target = cellTarget(addr.section, addr.block, addr, addr.path);
      if (!this.session.canEdit(target)) return null;
      const runs = isNestedPath(addr.path)
        ? await this.adapter.blockRunsPath!(addr.section, addr.path)
        : await this.adapter.blockRuns!(addr.section, addr.block, addr.row, addr.col);
      const paras = runsText(runs).split("\n");
      const para = addr.para ?? 0;
      if (para >= paras.length) return null;
      const paraLen = paras[para].length;
      const at = offset === "end" ? paraLen : clampOffset(offset, paraLen);
      const anchor: CellCaretAnchor = {
        section: addr.section, block: addr.block, row: addr.row, col: addr.col,
        ...(isNestedPath(addr.path) ? { path: addr.path.map((p) => ({ ...p })) } : {}),
        para, offset: at, selAnchor: at, paraLen,
      };
      const rect = await this.adapter.caretRectCell!(anchor.section, anchor.block, anchor.row, anchor.col, para, at, anchor.path);
      if (!rect || (prepare && !(await prepare(rect))) || version !== this.focusVersion || !this.session.canEdit(target)) return null;
      this.endDrag();
      this.typing.reset();
      return this.publish(anchor, rect);
    });
  }

  /** Resolve a PAGE-LOCAL px click to a cell caret. `null` (and a cleared caret) off any cell text.
   *  `extend` (Shift+클릭) keeps the CURRENT 고정단 when the click lands in the SAME cell (any paragraph of
   *  it, #703) — otherwise it starts a fresh caret (다른 셀까지는 셀 고르기의 몫이다). */
  clickAt(page: number, x: number, y: number, extend = false): Promise<CellCaretState | null> {
    if (!this.supported) return Promise.resolve(null);
    return this.enqueue(async () => {
      this.lastClickVetoed = false;
      const hit = (await this.adapter.hitTestCellText!(page, x, y)) ?? null;
      if (!hit) {
        this.clear();
        return null;
      }
      if (!this.session.canEdit(cellTarget(hit.section, hit.block, leafRowCol(hit), hit.path))) {
        // #368 — a read-only cell: no caret there, and the old caret must not keep receiving keys.
        this.lastClickVetoed = true;
        this.clear();
        return null;
      }
      if (isNestedPath(hit.path) && !this.adapter.blockRunsPath) {
        // 중첩 leaf 는 읽기 경로(blockRunsPath)까지 있어야 심는다(018: 부재=기능 off) — 없으면
        // 입력이 조용히 무시되는 죽은 캐럿이 된다. 백엔드가 배선될 때까지(#51) 표 선택으로 강등.
        this.clear();
        return null;
      }
      const prev = extend ? this.state?.anchor : undefined;
      if (prev && sameCell(prev, hit)) return this.publishTo(prev, hit);
      const offset = clampOffset(hit.offset, hit.para_len);
      const { row, col } = leafRowCol(hit);
      const anchor: CellCaretAnchor = {
        section: hit.section,
        block: hit.block,
        row,
        col,
        para: hit.para,
        offset,
        selAnchor: offset,
        paraLen: hit.para_len,
      };
      if (isNestedPath(hit.path)) anchor.path = hit.path;
      return this.publish(anchor, hit.caret);
    });
  }

  /** 마우스 텍스트 드래그 시작. 셀 글 위에서 누르면 소유한다(#699 — 캐럿이 없거나 다른 곳에 있어도).
   *  캐럿과 같은 셀이면 범위를 그 자리로 접고, 아니면 누른 자리만 적어 둔다 — 캐럿은 첫 `dragTo` 에 옮긴다. */
  beginDragAt(page: number, x: number, y: number): Promise<boolean> {
    if (!this.supported) return Promise.resolve(false);
    const generation = ++this.dragGeneration;
    this.dragging = null;
    this.pressed = null;
    return this.enqueue(async () => {
      const hit = (await this.adapter.hitTestCellText!(page, x, y)) ?? null;
      if (generation !== this.dragGeneration || !hit) return false;
      const a = this.state?.anchor;
      const offset = clampOffset(hit.offset, hit.para_len);
      if (!a || !sameCell(a, hit)) {
        const { row, col } = leafRowCol(hit);
        if (!this.session.canEdit(cellTarget(hit.section, hit.block, { row, col }, hit.path))) return false;
        if (isNestedPath(hit.path) && !this.adapter.blockRunsPath) return false; // `clickAt` 과 같은 까닭
        const path = isNestedPath(hit.path) ? { path: hit.path } : {};
        this.dragging = { section: hit.section, block: hit.block, row, col, ...path };
        this.pressed = { ...this.dragging, para: hit.para, offset, selAnchor: offset, paraLen: hit.para_len };
        return true;
      }
      const { section, block, row, col, path } = a;
      this.dragging = { section, block, row, col, ...(path ? { path } : {}) };
      await this.publish({ ...this.dragging, para: hit.para, offset, selAnchor: offset, paraLen: hit.para_len }, hit.caret);
      return true;
    });
  }

  /** 소유한 드래그의 focus를 옮긴다. 시작 셀의 어느 문단이든 따라가고(#703), 글이 없는 곳에서는 마지막 유효
   *  focus를 유지한다 — 커밋 주소는 언제나 시작 셀 하나다. 같은 표의 **다른 셀**로 나가면 `"cells"` 를 주고
   *  글자 범위를 거둔다: 그때부터는 셀 고르기이고, 시작 셀로 돌아오면 누른 자리부터 다시 글자를 고른다. */
  dragTo(page: number, x: number, y: number): Promise<boolean | "cells"> {
    const seq = ++this.dragSeq;
    return this.enqueue(async () => {
      const a = this.pressed ?? this.state?.anchor;
      const d = this.dragging;
      if (!a || !d) return false;
      if (seq !== this.dragSeq) return true; // 더 새 자리가 줄에 있다
      const hit = (await this.adapter.hitTestCellText!(page, x, y)) ?? null;
      if (this.dragging !== d) return false; // 그 사이 끝난 드래그
      if (this.outside && !hit) return "cells";
      if (hit && leavesCell(d, hit)) {
        this.outside = true;
        this.pressed = this.pressed ?? pressedAt(a, await this.readRuns(a));
        if (this.state) {
          this.state = null;
          this.changed.emit(null);
        }
        return "cells";
      }
      if (this.pressed) this.typing.reset();
      this.pressed = null;
      this.outside = false;
      if (!hit || !sameCell(d, hit)) {
        if (a !== this.state?.anchor) await this.publish(a);
        return true;
      }
      await this.publishTo(a, hit);
      return true;
    });
  }

  /** 포인터 종료/취소. 범위는 남기고 드래그 주소만 놓는다. */
  endDrag(): void {
    this.dragGeneration++;
    this.dragging = null;
    this.pressed = null;
    this.outside = false;
  }

  /** Move the caret by `delta` chars within the current paragraph (arrow keys), clamped to
   *  `[0, paraLen]`. Crossing into the previous/next paragraph is v1-out-of-scope (clamp instead).
   *  A LIVE range COLLAPSES to its near edge instead of moving one char (워드프로세서 관례). */
  move(delta: number): Promise<CellCaretState | null> {
    return this.enqueue(async () => {
      const a = this.state?.anchor;
      if (!a || !this.adapter.caretRectCell) return null;
      if (delta !== 0 && isRanged(a)) {
        const joined = runsText((await this.readRuns(a)) ?? []);
        const { start, end } = globalRange(joined, a);
        return this.publish(anchorAt(a, joined, delta < 0 ? start : end));
      }
      const offset = clampOffset(a.offset + delta, a.paraLen);
      return this.publish({ ...a, offset, selAnchor: offset });
    });
  }

  /** Shift+방향키 — 고정단은 그대로 두고 이동단(focus)만 옮겨 범위를 넓히거나 줄인다. 문단 끝에서는 같은 셀의
   *  이웃 문단으로 넘어간다(문단 구분이 한 글자다). */
  extend(delta: number): Promise<CellCaretState | null> {
    return this.enqueue(async () => {
      const a = this.state?.anchor;
      if (!a || !this.adapter.caretRectCell) return null;
      const joined = runsText((await this.readRuns(a)) ?? []);
      const focus = cellGlobalOffset(joined, a.para, a.offset) + delta;
      return this.publish(this.rangeAt(a, joined, focus, cellGlobalOffset(joined, a.selPara ?? a.para, a.selAnchor)));
    });
  }

  /** Shift+↑/↓ — 화면의 윗줄 · 아랫줄 같은 x 까지 넓힌다. 셀의 첫 줄 · 끝 줄에서는 셀 글의 처음 · 끝까지. */
  extendLine(delta: number): Promise<CellCaretState | null> {
    return this.enqueue(async () => {
      const a = this.state?.anchor;
      const from = this.state?.rect;
      if (!a || !from || !this.supported) return null;
      const joined = runsText((await this.readRuns(a)) ?? []);
      const fixed = cellGlobalOffset(joined, a.selPara ?? a.para, a.selAnchor);
      // 줄 간격을 모르므로 조금씩 멀리 짚는다. 다른 줄에 닿은 첫 자리가 이웃 줄이다.
      for (const k of [0.8, 1.2, 1.7, 2.3, 3]) {
        const y = from.top + from.height * (delta < 0 ? 1 - k : k);
        const hit = (await this.adapter.hitTestCellText!(from.page, from.x, y)) ?? null;
        if (!hit || !sameCell(a, hit)) continue;
        if (hit.caret.page === from.page && Math.abs(hit.caret.top - from.top) < from.height / 2) continue;
        return this.publish(this.rangeAt(a, joined, cellGlobalOffset(joined, hit.para, hit.offset), fixed));
      }
      return this.publish(this.rangeAt(a, joined, delta < 0 ? 0 : joined.length, fixed));
    });
  }

  /** ⌘A — 이 셀의 글 전체(#703). 호스트가 막은 줄이 있으면 캐럿 둘레의 갈 수 있는 데까지이고 `"part"` 다. */
  selectAll(): Promise<"all" | "part" | null> {
    return this.enqueue(async () => {
      const a = this.state?.anchor;
      if (!a || !this.supported) return null;
      const joined = runsText((await this.readRuns(a)) ?? []);
      const { lo, hi, held } = this.reach(joined, a);
      if (!(await this.publish(this.rangeAt(a, joined, joined.length, 0)))) return null;
      return held || (lo === 0 && hi === joined.length) ? "all" : "part";
    });
  }

  /** Home/End — move to the first/last offset of the CURRENT visual line (leaf line info, issue #48).
   *  Uses the same `caretRectCell` probe as range highlights so a nested path walks the leaf, not
   *  the outer table. */
  moveToLineEnd(which: "start" | "end"): Promise<CellCaretState | null> {
    return this.enqueue(async () => {
      const a = this.state?.anchor;
      if (!a || !this.adapter.caretRectCell) return null;
      const here = await this.probeRect(a, a.offset);
      if (!here) return null;
      let target = a.offset;
      for (let o = 0; o <= a.paraLen; o++) {
        const r = await this.probeRect(a, o);
        if (!r || r.page !== here.page || Math.abs(r.top - here.top) > 0.05) continue;
        if (which === "start") {
          target = o;
          break;
        }
        target = o;
      }
      const { selPara: _, ...rest } = a;
      return this.publish({ ...rest, offset: target, selAnchor: target });
    });
  }

  /** Insert `text` at the caret as ONE `SetTableCellRuns` undo unit (per-keystroke commit lane).
   *  A "\n" in `text` splits the paragraph (Enter). 범위가 살아 있으면 그 범위를 **대체**한다.
   *  Resolves false when no caret is active. */
  insertText(text: string): Promise<boolean> {
    return this.enqueue(() => this.splice(text, 0, true));
  }

  /** Backspace: 범위가 있으면 그 범위를 지우고, 없으면 캐럿 **앞** 한 글자(또는 문단 구분자 — 문단 병합)를
   *  지운다. A caret at the very start of the cell with no range is a graceful no-op (resolves false). */
  deleteBack(): Promise<boolean> {
    return this.enqueue(() => this.splice("", 1));
  }

  /** 고른 범위의 런(서식 포함). 범위가 없으면 null. 읽기 전용. */
  readRange(): Promise<RunSpec[] | null> {
    return this.enqueue(async () => {
      const a = this.state?.anchor;
      if (!a || !this.supported) return null;
      const runs = isRanged(a) ? await this.readRuns(a) : null;
      if (!runs) return null;
      const { start, end } = globalRange(runsText(runs), a);
      return sliceRuns(runs, start, end);
    });
  }

  /** 고른 범위를 지운다(undo 하나). 범위가 없으면 아무것도 지우지 않고 false — Backspace 와 다른 점이다. */
  deleteRange(): Promise<boolean> {
    return this.enqueue(async () => {
      const a = this.state?.anchor;
      return !!a && isRanged(a) && this.splice("", 0);
    });
  }

  /** ⌘B/⌘I 등 — 선택 **범위에만** 굵게/기울임/밑줄/취소선을 토글한다(범위 전체가 이미 켜져 있으면 끈다).
   *  같은 `SetTableCellRuns` 커밋 레인이라 undo 하나. 범위가 없으면 조용한 false. */
  toggleStyle(key: ToggleKey): Promise<boolean> {
    return this.enqueue(async () => {
      const a = this.state?.anchor;
      if (!a || !this.supported) return false;
      if (!isRanged(a)) return false;
      const runs = await this.readRuns(a);
      if (!runs) return false;
      const { start: g0, end: g1 } = globalRange(runsText(runs), a);
      const on = !rangeHasStyle(runs, g0, g1, key);
      const nextRuns = styleRunRange(runs, g0, g1, key, on);
      this.typing.reset();
      await this.commit([this.commitIntent(a, nextRuns)]);
      this.rectMemo.clear(); // 서식은 글자 폭을 바꾼다 — 캐시된 기하는 버린다
      await this.publish({ ...a });
      return true;
    });
  }

  /** The run style the composing/typed text will take at the current caret (059 — IME preview 스타일
   *  소스). Read-only (no intent, no undo unit); `null` when no caret is live or the backend can't answer.
   *  NOT enqueued — it's a pure read that never mutates the caret, so it can run alongside a key burst. */
  async styleAtCaret(): Promise<RunStyle | null> {
    const a = this.state?.anchor;
    if (!a || !this.supported) return null;
    const runs = await this.readRuns(a);
    if (!runs) return null;
    const joined = runsText(runs);
    const global = cellGlobalOffset(joined, a.para, a.offset);
    return inheritStyleAt(runs, global);
  }

  /** One `caretRectCell` probe, MEMOIZED per address — a Shift+방향키 하나가 범위 전체의 줄 하이라이트를
   *  다시 물어보므로(엔진엔 "구간 기하" 표면이 없다) 같은 오프셋을 반복해서 왕복하지 않게 한다. 커밋/주소
   *  변경/해제 때 버린다(기하가 달라지므로). */
  private async probeRect(a: CellCaretAnchor, offset: number, para = a.para): Promise<CellCaretRect | null> {
    const key = isNestedPath(a.path) ? `${a.section}/${pathKey(a.path)}` : `${a.section}/${a.block}/${a.row}/${a.col}`;
    if (this.memoKey !== key) {
      this.memoKey = key;
      this.rectMemo.clear();
    }
    const at = `${para}:${offset}`;
    if (this.rectMemo.has(at)) return this.rectMemo.get(at)!;
    const r =
      (await this.adapter.caretRectCell!(
        a.section,
        a.block,
        a.row,
        a.col,
        para,
        offset,
        isNestedPath(a.path) ? a.path : undefined,
      )) ?? null;
    this.rectMemo.set(at, r);
    return r;
  }

  /** 범위가 갈 수 있는 데. 보통은 셀 전체이고, 편집 정책이 막은 줄은 넘지 않는다. 호스트가 클릭의 `para_len` 을 줄의
   *  길이보다 짧게 돌려줬으면 그 줄에 캐럿을 묶어 둔 것이라(안내 글만 든 셀의 맨 앞) 화살표처럼 거기까지다. */
  private reach(joined: string, a: CellCaretAnchor): Reach {
    const lines = joined.split("\n");
    const start = cellGlobalOffset(joined, a.para, 0);
    if (a.paraLen < (lines[a.para] ?? "").length) return { lo: start, hi: start + a.paraLen, held: true };
    const target = cellTarget(a.section, a.block, a, a.path);
    const open = (para: number) => para >= 0 && para < lines.length && this.session.canEdit({ ...target, para } as EditTarget);
    let first = a.selPara ?? a.para;
    let last = first;
    while (open(first - 1)) first--;
    while (open(last + 1)) last++;
    return { lo: cellGlobalOffset(joined, first, 0), hi: cellGlobalOffset(joined, last, Infinity), held: false };
  }

  /** 고정단 `fixed` 에서 `focus` 까지 — 갈 수 있는 데까지만 — 고른 앵커. */
  private rangeAt(a: CellCaretAnchor, joined: string, focus: number, fixed: number): CellCaretAnchor {
    const { lo, hi, held } = this.reach(joined, a);
    const within = (at: number) => Math.min(hi, Math.max(lo, at));
    return { ...anchorAt(a, joined, within(focus), within(fixed)), ...(held ? { paraLen: a.paraLen } : {}) };
  }

  /** `a` 의 고정단에서 누르거나 끌고 간 자리까지 고른다. */
  private async publishTo(a: CellCaretAnchor, hit: CellTextHit): Promise<CellCaretState | null> {
    const fixedPara = a.selPara ?? a.para;
    if (hit.para !== fixedPara) {
      const joined = runsText((await this.readRuns(a)) ?? []);
      const focus = cellGlobalOffset(joined, hit.para, hit.offset);
      const { lo, hi } = this.reach(joined, a);
      if (focus < lo || focus > hi) return this.publish(this.rangeAt(a, joined, focus, cellGlobalOffset(joined, fixedPara, a.selAnchor)));
    }
    const { selPara: _, ...rest } = a;
    const ends = { para: hit.para, offset: clampOffset(hit.offset, hit.para_len), selAnchor: a.selAnchor };
    return this.publish({ ...rest, ...ends, ...(fixedPara !== hit.para ? { selPara: fixedPara } : {}), paraLen: hit.para_len }, hit.caret);
  }

  private async readRuns(a: CellCaretAnchor): Promise<RunSpec[] | null> {
    if (isNestedPath(a.path)) {
      if (!this.adapter.blockRunsPath) return null;
      return (await this.adapter.blockRunsPath(a.section, a.path)) ?? [];
    }
    return (await this.adapter.blockRuns!(a.section, a.block, a.row, a.col)) ?? [];
  }

  private commitIntent(a: CellCaretAnchor, runs: RunSpec[]) {
    return isNestedPath(a.path)
      ? { intent: "SetTableCellRuns", section: a.section, index: a.block, row: a.row, col: a.col, path: a.path, runs }
      : { intent: "SetTableCellRuns", section: a.section, index: a.block, row: a.row, col: a.col, runs };
  }

  /** Resolve `anchor` to geometry (caret bar + 범위 하이라이트) and emit. Geometry 가 사라지면 018 대로
   *  캐럿을 지운다. `rect` 를 넘기면 그 값을 쓴다(클릭이 이미 받아온 히트). */
  private async publish(anchor: CellCaretAnchor, rect?: CellCaretRect, stale?: () => boolean): Promise<CellCaretState | null> {
    const bar = rect ?? (await this.probeRect(anchor, anchor.offset));
    const rects = bar ? await this.rangeRects(anchor) : [];
    if (stale?.()) return this.state;
    if (!bar) {
      this.clear(true);
      return null;
    }
    this.state = { anchor, rect: bar, rects };
    this.following = stale !== undefined;
    this.changed.emit(this.state);
    this.following = false;
    return this.state;
  }

  /** 고른 구간의 줄별 하이라이트. 끝까지 고른 문단에는 줄바꿈 표시를 덧붙인다(빈 줄도 골라진 것이 보이게). */
  private async rangeRects(a: CellCaretAnchor): Promise<RangeRect[]> {
    if (!isRanged(a)) return [];
    if (a.selPara === undefined) {
      const { start, end } = selRange(a.selAnchor, a.offset);
      return rectsByProbe((o) => this.probeRect(a, o), start, end);
    }
    const joined = runsText((await this.readRuns(a)) ?? []);
    const { start, end } = globalRange(joined, a);
    const first = cellParaOffsetAt(joined, start);
    const last = cellParaOffsetAt(joined, end);
    const paras = joined.split("\n");
    const out: RangeRect[] = [];
    for (let para = first.para; para <= last.para; para++) {
      const to = para === last.para ? last.offset : paras[para].length;
      out.push(...(await rectsByProbe((o) => this.probeRect(a, o, para), para === first.para ? first.offset : 0, to)));
      const tail = para < last.para ? await this.probeRect(a, to, para) : null;
      if (tail) out.push(breakRect(tail));
    }
    return out;
  }

  /** The shared read → splice → commit → re-anchor lane behind insertText/deleteBack. 범위가 살아 있으면
   *  `del` 은 그 범위 길이로 갈음된다(범위 위 타이핑 = 대체 · Backspace = 범위 삭제). */
  private async splice(insert: string, del: number, typing = false): Promise<boolean> {
    const a = this.state?.anchor;
    if (!a || !this.supported) return false;
    const runs = await this.readRuns(a);
    if (!runs) return false;
    const joined = runsText(runs);
    // 범위가 있으면 그 범위를 지운다(캐럿 앞 한 글자가 아니라). 커밋 좌표는 셀 전체 텍스트의 global 오프셋.
    const { start, end: global } = globalRange(joined, a);
    const ranged = global > start;
    const delChars = ranged ? global - start : del;
    if (delChars > 0 && global === 0) return false; // Backspace at the cell start — graceful no-op
    if (!ranged && delChars === 0 && insert.length === 0) return false;
    const nextRuns = spliceRuns(runs, global, delChars, insert);
    // #369 — plain typing (no range, no delete) coalesces into word-level undo steps; anything else
    // ends the typing run.
    const target = isNestedPath(a.path) ? `cell:${a.section}/${pathKey(a.path)}` : `cell:${a.section}/${a.block}/${a.row}/${a.col}`;
    const coalesceKey = typing && !ranged && delChars === 0 ? this.typing.keyFor(target, global, insert) : (this.typing.reset(), undefined);
    await this.commit([this.commitIntent(a, nextRuns)], { coalesceKey });
    // Re-anchor in the NEW text (the splice math is pure, so this needs no second read), then
    // re-resolve the rect against the post-edit geometry (the row may have grown/wrapped).
    const nextJoined = joined.slice(0, Math.max(0, global - delChars)) + insert + joined.slice(global);
    this.rectMemo.clear(); // 편집으로 기하가 바뀌었다
    const anchor = anchorAt(a, nextJoined, Math.max(0, global - delChars) + insert.length);
    // Geometry vanished (e.g. the cell left the page) → the edit stands; the caret goes away (018).
    await this.publish(anchor);
    return true;
  }
}

/** 표 안의 드래그가 시작 셀을 떠나 **같은 표의 다른 셀**에 닿았는가. 중첩 표에서 시작했으면 늘 아니다(셀 고르기는
 *  바깥 표만 안다). 시작 셀 안의 중첩 표에 닿은 것은 떠난 것이 아니다. */
function leavesCell(d: CellAddress, hit: CellTextHit): boolean {
  if (isNestedPath(d.path) || hit.section !== d.section || hit.block !== d.block) return false;
  const top = isNestedPath(hit.path) ? hit.path[0] : leafRowCol(hit);
  return top.row !== d.row || top.col !== d.col;
}

/** 고정단에 선 캐럿 — 셀 밖으로 나간 드래그가 돌아올 때 다시 시작할 자리. */
function pressedAt(a: CellCaretAnchor, runs: RunSpec[] | null): CellCaretAnchor {
  const joined = runsText(runs ?? []);
  return anchorAt(a, joined, cellGlobalOffset(joined, a.selPara ?? a.para, a.selAnchor));
}

/** The #368 edit target of a caret in cell `(row, col)` (a nested leaf carries its descending path). */
function cellTarget(section: number, block: number, rc: { row: number; col: number }, path?: CellAddr[]): EditTarget {
  return {
    kind: "cell",
    section,
    block,
    row: rc.row,
    col: rc.col,
    ...(path && path.length > 1 ? { path } : {}),
    intent: "SetTableCellRuns",
  };
}
