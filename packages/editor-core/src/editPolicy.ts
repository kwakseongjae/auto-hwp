import type { CellAddr, Intent } from "./types";

/// Host-defined editable regions + intent veto (issue #368).
///
/// Form-filling hosts (application forms, HR forms, contracts) want users to type ONLY into value cells
/// or a few body paragraphs while labels, structure (column widths, row heights, row insert, block
/// delete, page margins, images) and the rest of the body stay untouched. An `EditPolicy` gives the
/// host two hooks:
///  - `editable(target)` — a synchronous predicate over a TYPED edit target. It gates caret placement
///    (a click on a non-editable target places no caret AND dismisses the current one), the inline
///    editors, the structural handles, and — as the last line — every Intent before it reaches the
///    engine (`DocSession` checks every target of every Intent).
///  - `beforeApply(intents)` — sees each batch after the predicate passed; return `false` to veto it,
///    `true` to let it through, or a replacement `Intent[]` (re-checked against `editable`).
/// A vetoed batch throws `EditVetoedError` (`code: "edit_vetoed"`) BEFORE any adapter call, so the
/// document and the undo stack are untouched.

/** What an edit touches. `intent` names the Intent (or gesture) asking. */
export type EditTarget =
  /** Text/format of ONE table cell (`SetTableCellRuns`, `SetTableCell`, `SetTableCellShade`), or the shape of a
   *  paragraph in it (`SetParagraphShape` with `path`). With `para` it asks about that one line of the cell (counted
   *  as in `blockRuns`): a text range stops before a line that is not editable, as it does before such a paragraph of
   *  the body. Only the caret asks so; an Intent always comes without it. `tick`: the Intent only turns a tick box
   *  (확인란 글머리표) on or off — a policy can allow that and nothing else of `SetParagraphShape`. */
  | { kind: "cell"; section: number; block: number; row: number; col: number; path?: CellAddr[]; para?: number; tick?: true; intent: string }
  /** Text/format of ONE body paragraph (`SetParagraphRuns`, `SplitParagraph`, `MergeParagraph`, …). `tick` as for a cell. */
  | { kind: "paragraph"; section: number; block: number; tick?: true; intent: string }
  /** Structure at/around a block: delete/move/insert blocks, table rows/columns/sizes, images,
   *  cell-range formatting. `block` is null for an append/insert without a position. For a block put into or
   *  taken out of a table cell, `block` is the top-level table and `path` the cell. */
  | { kind: "block"; section: number; block: number | null; path?: CellAddr[]; intent: string }
  /** Document-wide edits (page margins, replace-all, content/edit scripts) and unknown Intents. */
  | { kind: "document"; section: number | null; intent: string };

export interface EditPolicy {
  editable?: (target: EditTarget) => boolean;
  beforeApply?: (intents: Intent[]) => boolean | Intent[];
}

/** Thrown by `DocSession` when a policy refuses a batch. The document and undo stack are untouched. */
export class EditVetoedError extends Error {
  readonly code = "edit_vetoed";
  constructor(
    readonly intents: Intent[],
    readonly target: EditTarget | null,
  ) {
    super(target ? `edit vetoed: ${target.intent} on a non-editable ${target.kind}` : "edit vetoed by beforeApply");
    this.name = "EditVetoedError";
  }
}

/** Read-only Intents — no target, never vetoed. */
const READ_ONLY = new Set([
  "PageCount",
  "Render",
  "ExtractText",
  "Find",
  "HitTest",
  "CaretRect",
  "HitTestCell",
  "CaretRectCell",
  "HitTestBody",
  "CaretRectBody",
  "BlockRunsPath",
  "TableGrid",
  "DocProfile",
  "PageNumbers",
  "DiscardProposal",
]);

const CELL = new Set(["SetTableCell", "SetTableCellRuns", "SetTableCellShade"]);
const PARAGRAPH = new Set(["SetParagraphText", "SetParagraphRuns", "SetCharFmt", "SetRunCharFmt", "SplitParagraph", "MergeParagraph", "SetParagraphShape"]);
const BLOCK_AT_INDEX = new Set([
  "DeleteBlock",
  "SetImageSize",
  "TableInsertRows",
  "TableAppendRow",
  "TableDeleteRows",
  "TableInsertCols",
  "TableDeleteCols",
  "SetTableColWidths",
  "SetTableRowHeights",
  "SetCellRangeShade",
  "SetCellRangeFmt",
  "InsertTableAt",
  "InsertParagraphAt",
  "InsertChartAt",
]);
const BLOCK_IN_CELL = new Set(["InsertTableAt", "InsertImage", "DeleteNestedBlock"]);
const BLOCK_MOVE = new Set(["MoveBlock", "MoveImage"]);

const SHAPE_ADDRESS = new Set(["intent", "section", "block", "path", "para"]);

/** `tick` for a `SetParagraphShape` that sets `checked` and nothing beside it. */
const tickOnly = (intent: Intent): { tick?: true } => {
  const sets = Object.keys(intent).filter((k) => !SHAPE_ADDRESS.has(k) && intent[k] !== undefined);
  return sets.length === 1 && typeof intent.checked === "boolean" ? { tick: true } : {};
};

const num = (v: unknown): number | null => (typeof v === "number" && Number.isFinite(v) ? v : null);

/** The edit targets an Intent touches (`[]` for a read-only Intent). Unknown Intents map to a
 *  `document` target so a restrictive predicate refuses them by default. `ProposeIntents` maps to the
 *  targets of the Intents it carries. */
export function intentTargets(intent: Intent): EditTarget[] {
  const name = intent.intent;
  if (READ_ONLY.has(name)) return [];
  const section = num(intent.section) ?? 0;
  if (name === "ProposeIntents") {
    const inner = Array.isArray(intent.intents) ? (intent.intents as Intent[]) : [];
    return inner.flatMap(intentTargets);
  }
  if (CELL.has(name)) {
    const block = num(intent.index) ?? num(intent.block) ?? 0;
    const path = Array.isArray(intent.path) ? (intent.path as CellAddr[]) : undefined;
    const leaf = path && path.length > 0 ? path[path.length - 1] : null;
    return [
      {
        kind: "cell",
        section,
        block,
        row: leaf ? leaf.row : (num(intent.row) ?? 0),
        col: leaf ? leaf.col : (num(intent.col) ?? 0),
        ...(path && path.length > 1 ? { path } : {}),
        intent: name,
      },
    ];
  }
  // #695 — an edit INSIDE a table cell (`path` = the cell; the intent's own block number counts the cell's
  // blocks). Text format is the cell's; putting a block in or taking one out is structure, guarded at the
  // TOP-LEVEL table that holds the cell, so a policy protecting that table protects its cells.
  const path = Array.isArray(intent.path) ? (intent.path as CellAddr[]) : [];
  if (path.length > 0 && name === "SetParagraphShape") {
    const { row, col } = path[path.length - 1];
    return [{ kind: "cell", section, block: path[0].block, row, col, ...(path.length > 1 ? { path } : {}), ...tickOnly(intent), intent: name }];
  }
  if (path.length > 0 && BLOCK_IN_CELL.has(name)) return [{ kind: "block", section, block: path[0].block, path, intent: name }];
  if (PARAGRAPH.has(name)) {
    const tick = name === "SetParagraphShape" ? tickOnly(intent) : {};
    return [{ kind: "paragraph", section, block: num(intent.block) ?? 0, ...tick, intent: name }];
  }
  if (BLOCK_AT_INDEX.has(name)) return [{ kind: "block", section, block: num(intent.index) ?? num(intent.block), intent: name }];
  if (name === "SetTableProps") {
    // #483 — a nested table (`path` + `index` inside the parent cell) is guarded as the TOP-LEVEL table
    // that holds it, so a policy protecting that table also protects the tables inside it.
    const path = Array.isArray(intent.path) ? (intent.path as CellAddr[]) : [];
    return [{ kind: "block", section, block: path.length > 0 ? path[0].block : num(intent.index), intent: name }];
  }
  if (name === "InsertImage")
    return [{ kind: "block", section, block: num(intent.index) ?? num(intent.block), intent: name }];
  if (BLOCK_MOVE.has(name)) {
    return [
      { kind: "block", section, block: num(intent.from), intent: name },
      { kind: "block", section, block: num(intent.to), intent: name },
    ];
  }
  return [{ kind: "document", section: num(intent.section), intent: name }];
}
