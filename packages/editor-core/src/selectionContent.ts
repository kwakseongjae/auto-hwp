// 고른 글 읽기 · 지우기 — 복사 · 오려 두기의 헤드리스 절반.
//
// 「고른 것」 은 하나로 정한다: 글자 캐럿이 살아 있으면 캐럿의 범위(범위가 없으면 고른 것이 없다), 없으면 블록 · 셀 선택 표시다.
// 읽기와 지우기가 같은 규칙을 쓴다 — 오려 두기가 복사한 것과 다른 것을 지우면 글을 잃는다.

import type { EngineAdapter } from "./adapter";
import type { CaretRouter } from "./caretRouter";
import { isNestedPath, runsText } from "./cellCaret";
import { EditVetoedError, type EditTarget } from "./editPolicy";
import type { SelectionMessages } from "./messages";
import type { DocSession } from "./session";
import type { SelectionModel } from "./selection";
import type { Anchor, CellAddr, GridCell, Intent, RunSpec, Selection } from "./types";

/** One selected table cell. `row`/`col` count from the selection's top-left; spans are cut at its edges. */
export interface SelectionCell {
  row: number;
  col: number;
  rowSpan: number;
  colSpan: number;
  runs: RunSpec[];
}

/** One selected piece: text (a paragraph break is a bare `"\n"` run), or a grid of table cells. */
export type SelectionPart =
  | { kind: "text"; runs: RunSpec[] }
  | { kind: "cells"; rows: number; cols: number; cells: SelectionCell[] };

export interface SelectionContent {
  /** Plain text. Table cells: a tab between columns, a line break between rows. */
  text: string;
  /** The same with its character formatting, as an HTML fragment for the clipboard (`text/html`). */
  html: string;
  parts: SelectionPart[];
}

/** Why nothing was deleted. `empty` — only empty cells are selected; `not-text` — a picture is selected; `busy` —
 *  an IME composition or the in-place editor owns the text; `locked` — the host's edit policy refused; `refused` —
 *  the engine or the host's adapter did (e.g. a picture stands inside the selected text). */
export type DeleteRefusal = "no-selection" | "empty" | "not-text" | "read-only" | "busy" | "locked" | "refused";

export type DeleteSelectionResult =
  | { ok: true }
  /** `target` comes with `locked` (what the policy refused), `error` with `refused` (what was thrown). */
  | { ok: false; code: DeleteRefusal; reason: string; target?: EditTarget | null; error?: unknown };

/** The parts of an `EditorCore` this reads. */
export interface SelectionHost {
  adapter: EngineAdapter;
  session: DocSession;
  selection: SelectionModel;
  caret: CaretRouter;
}

/** What is selected, or `null` for nothing. Changes nothing. */
export async function readSelection(host: SelectionHost): Promise<SelectionContent | null> {
  if (host.caret.get()) {
    const runs = await host.caret.readRange();
    return runs && contentOf([{ kind: "text", runs }]);
  }
  return readMarks(host.adapter, host.selection.getSelection());
}

/** The content of block/cell marks alone, or `null` when they hold no text. */
export async function readMarks(adapter: EngineAdapter, marks: Selection[]): Promise<SelectionContent | null> {
  const parts = await Promise.all(marks.map((mark) => readMark(adapter, mark)));
  return contentOf(parts.filter((part): part is SelectionPart => part !== null));
}

/** Delete what {@link readSelection} reads, as ONE undo step: the caret's range, the text of the selected cells, or
 *  whole selected paragraphs and tables. All of it goes or none. */
export async function deleteSelection(host: SelectionHost, messages: SelectionMessages): Promise<DeleteSelectionResult> {
  const { session, selection, caret } = host;
  const no = (code: Exclude<DeleteRefusal, "refused">): DeleteSelectionResult => ({ ok: false, code, reason: messages[code] });
  if (!session.editable) return no("read-only");
  try {
    if (caret.get()) return (await caret.deleteRange()) ? { ok: true } : no("no-selection");
    const marks = selection.getSelection();
    if (marks.length === 0) return no("no-selection");
    if (marks.some((s) => s.mark.kind === "image")) return no("not-text");
    const intents = await deletions(host.adapter, marks);
    if (intents.length === 0) return no("empty");
    await session.applyBatch(intents);
    selection.clear(); // the marks still carry the deleted text
    return { ok: true };
  } catch (error) {
    if (error instanceof EditVetoedError) return { ok: false, code: "locked", reason: messages.locked, target: error.target };
    return { ok: false, code: "refused", reason: messages.refused(error instanceof Error ? error.message : String(error)), error };
  }
}

// ── block/cell marks ─────────────────────────────────────────────────────────────────────────────────

/** The runs of a cell mark; `null` when the backend cannot read them. */
async function cellRuns(adapter: EngineAdapter, a: Anchor): Promise<RunSpec[] | null> {
  if (isNestedPath(a.path)) return adapter.blockRunsPath ? adapter.blockRunsPath(a.section, a.path) : null;
  return adapter.blockRuns ? adapter.blockRuns(a.section, a.block, a.rows?.[0] ?? 0, a.cols?.[0] ?? 0) : null;
}

/** The cells a `table`/`range` mark covers. `null` when the backend has no grid for it — a nested table included:
 *  the only grid there is would be the outer table's. */
async function coveredCells(
  adapter: EngineAdapter,
  a: Anchor,
): Promise<{ rows: [number, number]; cols: [number, number]; cells: GridCell[] } | null> {
  if (a.nestedBlock != null || isNestedPath(a.path)) return null;
  const grid = await adapter.tableGrid?.(a.section, a.block);
  if (!grid) return null;
  const clip = (span: [number, number] | undefined, n: number): [number, number] => [Math.max(0, span?.[0] ?? 0), Math.min(n - 1, span?.[1] ?? n - 1)];
  const [rows, cols] = [clip(a.rows, grid.rows), clip(a.cols, grid.cols)];
  const cells = grid.cells.filter((c) => c.row >= rows[0] && c.row <= rows[1] && c.col >= cols[0] && c.col <= cols[1]);
  return { rows, cols, cells };
}

async function readMark(adapter: EngineAdapter, { anchor: a, mark }: Selection): Promise<SelectionPart | null> {
  if (mark.kind === "image") return null;
  // A backend that cannot read runs still gave the mark its text.
  const text = (runs: RunSpec[] | null): SelectionPart => ({ kind: "text", runs: runs ?? [{ text: a.text ?? "" }] });
  if (a.kind === "cell") return text(await cellRuns(adapter, a));
  if (a.kind === "paragraph") return text(adapter.blockRuns ? await adapter.blockRuns(a.section, a.block) : null);
  const area = await coveredCells(adapter, a);
  if (!area) return text(null);
  const { rows, cols } = area;
  const cells = area.cells.map(async (c): Promise<SelectionCell> => ({
    row: c.row - rows[0],
    col: c.col - cols[0],
    rowSpan: Math.min(c.row_span ?? 1, rows[1] - c.row + 1),
    colSpan: Math.min(c.col_span ?? 1, cols[1] - c.col + 1),
    runs: c.text !== "" && adapter.blockRuns ? await adapter.blockRuns(a.section, a.block, c.row, c.col) : [{ text: c.text }],
  }));
  return { kind: "cells", rows: rows[1] - rows[0] + 1, cols: cols[1] - cols[0] + 1, cells: await Promise.all(cells) };
}

/** The Intents that delete the marks. Cells are emptied (what is typed next keeps their look); paragraphs and tables
 *  go whole, last first so that no index moves. */
async function deletions(adapter: EngineAdapter, marks: Selection[]): Promise<Intent[]> {
  const clears = new Map<string, Intent>();
  const blocks: Intent[] = [];
  const clear = (a: Anchor, row: number, col: number, path?: CellAddr[]) => {
    const intent = { intent: "SetTableCellRuns", section: a.section, index: a.block, row, col, ...(path ? { path } : {}), runs: [{ text: "" }] };
    clears.set(JSON.stringify(intent), intent); // a cell may be marked twice (alone and in a range)
  };
  for (const { anchor: a } of marks) {
    if (a.kind === "cell") {
      const runs = await cellRuns(adapter, a);
      const path = isNestedPath(a.path) ? a.path : undefined;
      const leaf = path?.[path.length - 1];
      if (!runs || runsText(runs) !== "") clear(a, leaf?.row ?? a.rows?.[0] ?? 0, leaf?.col ?? a.cols?.[0] ?? 0, path);
    } else if (a.kind === "range") {
      const area = await coveredCells(adapter, a);
      if (!area) throw new Error("the selected cells cannot be read");
      for (const c of area.cells) if (c.text !== "") clear(a, c.row, c.col);
    } else if (a.nestedBlock != null && a.path) {
      blocks.push({ intent: "DeleteNestedBlock", section: a.section, path: a.path, index: a.nestedBlock });
    } else {
      blocks.push({ intent: "DeleteBlock", section: a.section, index: a.block });
    }
  }
  const order = (i: Intent) => [i.intent === "DeleteNestedBlock" ? 1 : 0, i.section as number, i.index as number];
  blocks.sort((x, y) => {
    const [a, b] = [order(x), order(y)];
    return b[0] - a[0] || b[1] - a[1] || b[2] - a[2];
  });
  return [...clears.values(), ...blocks];
}

// ── text and HTML ────────────────────────────────────────────────────────────────────────────────────

function contentOf(all: SelectionPart[]): SelectionContent | null {
  const parts = all.filter((p) => (p.kind === "text" ? runsText(p.runs) !== "" : p.cells.some((c) => runsText(c.runs) !== "")));
  if (parts.length === 0) return null;
  return { text: parts.map(partText).join("\n"), html: parts.map((p) => partHtml(p, parts.length === 1)).join(""), parts };
}

function partText(part: SelectionPart): string {
  if (part.kind === "text") return runsText(part.runs);
  // A cell's own line breaks and tabs would be read as rows and columns; a covered slot stays, empty.
  const at = new Map(part.cells.map((c) => [`${c.row}:${c.col}`, runsText(c.runs).replace(/[\t\r\n]+/g, " ")]));
  const line = (row: number) => Array.from({ length: part.cols }, (_, col) => at.get(`${row}:${col}`) ?? "").join("\t");
  return Array.from({ length: part.rows }, (_, row) => line(row)).join("\n");
}

function partHtml(part: SelectionPart, alone: boolean): string {
  if (part.kind === "text") {
    const lines = linesHtml(part.runs);
    // A piece of one paragraph stays inline — pasted into a line it must not break it.
    return alone && lines.length === 1 ? lines[0] : lines.map((l) => `<p>${l || "<br>"}</p>`).join("");
  }
  const cell = (c: SelectionCell) => {
    const spans = (c.rowSpan > 1 ? ` rowspan="${c.rowSpan}"` : "") + (c.colSpan > 1 ? ` colspan="${c.colSpan}"` : "");
    return `<td${spans}>${linesHtml(c.runs).join("<br>")}</td>`;
  };
  const row = (r: number) => part.cells.filter((c) => c.row === r).sort((a, b) => a.col - b.col).map(cell).join("");
  return `<table>${Array.from({ length: part.rows }, (_, r) => `<tr>${row(r)}</tr>`).join("")}</table>`;
}

/** One HTML string per paragraph. */
function linesHtml(runs: RunSpec[]): string[] {
  const lines = [""];
  for (const r of runs) {
    r.text.split("\n").forEach((text, i) => {
      if (i > 0) lines.push("");
      if (text) lines[lines.length - 1] += runHtml(r, text);
    });
  }
  return lines;
}

const escapeHtml = (s: string) => s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");

/** The document is untrusted: a color must look like one, and a font name may not end its declaration. */
function runHtml(r: RunSpec, text: string): string {
  const isColor = (c?: string | null) => !!c && /^#[0-9a-f]{6}$/i.test(c);
  const lines = [r.underline && "underline", r.strike && "line-through"].filter(Boolean).join(" ");
  const css = [
    r.bold && "font-weight:bold",
    r.italic && "font-style:italic",
    lines && `text-decoration:${lines}`,
    r.size_pt && `font-size:${Number(r.size_pt)}pt`,
    isColor(r.color) && `color:${r.color}`,
    isColor(r.highlight) && `background-color:${r.highlight}`,
    r.font && `font-family:'${r.font.replace(/['\\;{}]/g, "")}'`,
  ].filter(Boolean);
  const body = escapeHtml(text).replace(/ {2}/g, " \u00a0"); // HTML folds consecutive spaces
  return css.length > 0 ? `<span style="${escapeHtml(css.join(";"))}">${body}</span>` : body;
}
