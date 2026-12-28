//! The typed edit-op/command bus — the **single mutation surface** for both the UI
//! and the AI (no raw-XML path anywhere). Modeled on rhwp's hwpctl Action/ParameterSet
//! shape but as our own versioned ops. See PLAN §3.2–3.3 and the ribbon→op map.
//!
//! Phase 0: op vocabulary + an undo/redo journal skeleton. Op *application* against
//! `SemanticDoc` and serialization land with the editor (Phase 3).

use hwp_model::prelude::*;

mod cell_text;
/// FIND / REPLACE engine: pure `find_matches` over the doc model + replace-op builders that the
/// caller hands to [`EditSession::do_ops`] (replace-all = one undo unit). See [`find`].
pub mod find;
mod spans;

/// AI-generated data charts (issue 062-follow): a PURE-Rust SVG builder for bar/pie/line charts.
/// It emits the SAME `<g>`-embeddable fragment shape (own-render px scale) that rhwp's OOXML chart
/// renderer produces, so an inserted chart rides the existing `ChartRef`/`PaintOp::Image.svg` render
/// channel with no new render/PDF plumbing. Consumed by `Op::InsertChartAt`. See [`chart_gen`].
pub mod chart_gen;

/// Schema version of the op vocabulary (UI and AI/MCP must agree).
pub const OP_SCHEMA_VERSION: u32 = 1;

/// A range addressed by node ids (selection / target of an op).
#[derive(Clone, Debug)]
pub struct Range {
    pub start: NodeId,
    pub end: NodeId,
}

/// A caret position inside one paragraph: `offset` is a Unicode-scalar (char) index over the
/// paragraph's concatenated run text. Paragraph-scoped — never clamps into another paragraph.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Caret {
    pub node: NodeId,
    pub offset: usize,
}

/// Wave-1 (MVP) edit operations. Formatting ops are *property-set* ops; the HWPX
/// serializer interns them into the `header.xml` charPr/paraPr/style pools.
#[derive(Clone, Debug)]
pub enum Op {
    // text (in-place, sub-paragraph): char-offset Caret addressing within a simple paragraph
    InsertText {
        at: Caret,
        text: String,
    },
    DeleteRange {
        start: Caret,
        end: Caret,
    },
    // formatting (property-set; serializer interns into header.xml pools)
    SetCharPr {
        range: Range,
        shape: CharShape,
    },
    /// Run-level (sub-paragraph) char formatting: apply `shape` to the half-open CHARACTER range
    /// `start..end` over paragraph `para`'s concatenated run text, splitting runs at those exact
    /// (UTF-8-safe) boundaries so only the selection is re-formatted.
    SetRunCharPr {
        para: NodeId,
        start: usize,
        end: usize,
        shape: CharShape,
    },
    SetParaPr {
        range: Range,
        shape: ParaShape,
    },
    /// Apply a named paragraph style (e.g. "개요 1", "본문") to the addressed paragraphs — the
    /// serializer resolves the name to a `styleIDRef` (+ the style's `paraPrIDRef`) via the pool.
    ApplyStyle {
        range: Range,
        style: String,
    },
    // structure
    InsertSectionBreak {
        at: NodeId,
    },
    InsertTable {
        at: NodeId,
        rows: usize,
        cols: usize,
    },
    InsertImage {
        at: NodeId,
        bin_ref: String,
        width: HwpUnit,
        height: HwpUnit,
    },
    // table edits
    TableInsertRow {
        table: NodeId,
        at: usize,
    },
    TableInsertCol {
        table: NodeId,
        at: usize,
    },
    TableMergeCells {
        section: usize,
        index: usize,
        r0: usize,
        c0: usize,
        r1: usize,
        c1: usize,
    },
    TableSplitCell {
        section: usize,
        index: usize,
        row: usize,
        col: usize,
    },
    MergeCells {
        table: NodeId,
        top: usize,
        left: usize,
        bottom: usize,
        right: usize,
    },
    // section-addressed convenience op (MVP edit→export path)
    AppendParagraph {
        section: usize,
        text: String,
    },
    /// Append a paragraph with per-run formatting + paragraph shape (the preprocessor target
    /// for AI content). Both synthesize header.xml charPr/paraPr entries on export.
    AppendRichParagraph {
        section: usize,
        runs: Vec<RunSpec>,
        para: ParaSpec,
    },
    /// Append a simple grid table (header row + body rows) — the AI-content preprocessor
    /// target for native `<hp:tbl>` emission. Header cells render bold.
    AppendTable {
        section: usize,
        header: Vec<String>,
        rows: Vec<Vec<String>>,
    },
    /// Append a table with per-cell merge spans, bold, and background shade. Each logical row
    /// lists only the *uncovered* cells (HTML-table semantics); covered positions are omitted.
    AppendRichTable {
        section: usize,
        rows: Vec<Vec<CellSpec>>,
    },
    /// Set a section's page orientation and/or margins (patches the existing `secPr` on export).
    SetPageLayout {
        section: usize,
        orientation: Option<String>,
        margins_mm: Option<PageMargins>,
    },

    // ---- vibe-docs: anchored, positional edits (anchor = (section, block index) == `[s/b]`) ----
    /// Insert a rich paragraph at block `index` (shifting later blocks down). `index == len` appends.
    InsertParagraphAt {
        section: usize,
        index: usize,
        runs: Vec<RunSpec>,
        para: ParaSpec,
        /// #483 — reuse this top-level paragraph's shape reference EXACTLY (the HWPX writer then emits
        /// its `paraPrIDRef`, no new paraPr). Resolved against the document BEFORE the insert;
        /// exclusive with a non-empty `para`.
        para_like: Option<BlockRef>,
    },
    /// #483 — patch the paragraph shape of the top-level paragraph `(section, block)`; only the `Some`
    /// fields of `patch` change. Paragraphs sharing its shape keep theirs: this one moves to a DERIVED
    /// shape ([`SemanticDoc::para_shape_derived`]) the HWPX writer clones from the original paraPr.
    SetParagraphShape {
        section: usize,
        block: usize,
        patch: ParaShapePatch,
    },
    /// #483 — set placement attributes (`treatAsChar` · `pageBreak` · `repeatHeader`) of the table at
    /// `index`: top-level when `path` is `None`/empty, else the `index`-th block of the parent cell
    /// `path` reaches (the `DeleteNestedBlock` address). The ADDRESSED table — a 1×1 frame wrapper keeps
    /// the attributes on itself (its inner table is addressed with `path`).
    SetTableProps {
        section: usize,
        index: usize,
        path: Option<Vec<CellStep>>,
        props: TablePropsPatch,
    },
    /// Insert a rich table at block `index` (same coverage semantics as `AppendRichTable`).
    ///
    /// 서식 (A-3): cell text inherits the font/size of the nearest text-bearing body paragraph (the
    /// `InsertParagraphAt` 서식 상속 rule, minus emphasis — bold comes only from `CellSpec.bold` — and
    /// minus its color: cell text is the document's default body color, #431).
    /// `opts` adds an explicit border, column-width ratios and the repeated header row.
    InsertTableAt {
        section: usize,
        index: usize,
        rows: Vec<Vec<CellSpec>>,
        opts: TableInsertOpts,
    },
    /// Insert an embedded image at block `index`: `bytes`/`kind` (e.g. "png") become a `BinData`,
    /// referenced by a fresh paragraph holding an `Inline::Image`. `width`/`height` in HWPUNIT.
    InsertImageAt {
        section: usize,
        index: usize,
        bytes: Vec<u8>,
        kind: String,
        width: HwpUnit,
        height: HwpUnit,
    },
    /// [`Op::InsertTableAt`] inside a table cell: `path` reaches the cell (as in [`Op::DeleteNestedBlock`]),
    /// `index` is a block index in it (`== len` appends). The table takes the cell's inner width and the
    /// char shape of the cell's own text; everything already in the cell stays as it is (#695).
    InsertTableInCell {
        section: usize,
        path: Vec<CellStep>,
        index: usize,
        rows: Vec<Vec<CellSpec>>,
        opts: TableInsertOpts,
    },
    /// [`Op::InsertImageAt`] inside a table cell — addressed like [`Op::InsertTableInCell`].
    InsertImageInCell {
        section: usize,
        path: Vec<CellStep>,
        index: usize,
        bytes: Vec<u8>,
        kind: String,
        width: HwpUnit,
        height: HwpUnit,
    },
    /// [`Op::SetParagraphShape`] for block `para` of the cell `path` reaches (#490).
    SetCellParagraphShape {
        section: usize,
        path: Vec<CellStep>,
        para: usize,
        patch: ParaShapePatch,
    },
    /// Insert an AI-GENERATED data chart (bar/pie/line) at block `index` (issue 062-follow). The
    /// [`ChartSpec`] (type + categories + series, optional title/size) is drawn to a `<g>`-embeddable
    /// SVG fragment ([`chart_gen`]) and stored as a fresh paragraph holding an `Inline::Chart` — the
    /// SAME `ChartRef`/`PaintOp::Image.svg` channel a parsed OOXML chart uses (issue 062-7), so
    /// place_doc/NaiveLayout reserve the fixed box in lockstep and the own-render/HTML surfaces draw it
    /// with no new plumbing. `index == len` appends (past-end is an honest error).
    InsertChartAt {
        section: usize,
        index: usize,
        chart: ChartSpec,
    },
    /// Delete the block at `index` in `section`.
    DeleteBlock {
        section: usize,
        index: usize,
    },
    /// Move the picture that block `from` holds to block `to` (a slot over the current list, as in
    /// [`Op::MoveBlock`]) at the given size. The picture keeps its original markup — crop, effects, placement —
    /// and its paragraph's shape (#697). Refused when the paragraph holds anything else.
    MoveImage {
        section: usize,
        from: usize,
        to: usize,
        width: HwpUnit,
        height: HwpUnit,
    },
    /// Give a section one page number — in place of the one it has — or take it away (`number: None`) (#701).
    SetPageNumber {
        section: usize,
        number: Option<PageNumberSpec>,
    },
    /// Give a section a header or footer, in place of the same one it has, or take it away (`runs` empty)
    /// (#701). `apply: None` (only when taking away) = every one of that kind.
    SetHeaderFooter {
        section: usize,
        kind: DecoKind,
        apply: Option<ApplyPage>,
        runs: Vec<RunSpec>,
        align: HorizontalAlign,
    },
    /// Delete one block inside a nested table's PARENT CELL, addressed by its descending CellPath.
    /// This is the nested structural twin of `DeleteBlock`: the outer section/table remains intact and
    /// one undo snapshot restores the removed child block (issue #19).
    DeleteNestedBlock {
        section: usize,
        path: Vec<CellStep>,
        index: usize,
    },
    /// Move the block at index `from` to index `to` within `section` (removing it, then reinserting at
    /// the post-removal index). Generalizes M4's "move = DeleteBlock + InsertImageAt" to ANY block
    /// (tables, paragraphs) in ONE op so a single undo restores the original order. `to == len` (the
    /// block-count BEFORE removal) moves it to the end; `from == to` is a no-op.
    MoveBlock {
        section: usize,
        from: usize,
        to: usize,
    },
    /// Resize the anchored image of the `index`-th block: set the `ImageRef`'s `width`/`height` (in
    /// HWPUNIT) on the first image inline of that paragraph. The direct-manipulation resize handle
    /// commits exactly this on pointerup (one undoable op); "move" is `DeleteBlock` + `InsertImageAt`.
    SetImageSize {
        section: usize,
        index: usize,
        width: HwpUnit,
        height: HwpUnit,
    },
    /// Recolor cells of an EXISTING table (the `index`-th block): set/clear background shade for the
    /// cells the selector picks (a whole column, a whole row, one cell, or all). `shade=None` clears.
    SetTableCellShade {
        section: usize,
        index: usize,
        sel: CellSel,
        shade: Option<String>,
    },
    /// Replace the text of one EXISTING cell of the `index`-th table (the active cell anchored at
    /// `(row, col)` — same addressing as `SetTableCellShade`'s `CellSel::Cell`). The cell's blocks
    /// are rebuilt from `runs` (one paragraph), so this *fills* an existing cell rather than insert.
    SetTableCell {
        section: usize,
        index: usize,
        row: usize,
        col: usize,
        runs: Vec<RunSpec>,
    },
    /// Replace the text of a (possibly NESTED) cell addressed by a DESCENDING `CellPath` (issue 064
    /// Tier-2) — the nested-table twin of [`Op::SetTableCell`]. `path` walks from `section`'s blocks to
    /// the LEAF cell (level 0 = the top-level table cell via `edit_target`; each deeper step indexes the
    /// nested `Block::Table` inside the previous cell). The LEAF cell's paragraphs are rebuilt from `runs`
    /// NON-DESTRUCTIVELY (nested tables / non-paragraph blocks preserved), sharing the SAME rebuild as
    /// `SetTableCell` — so a length-1 `path` is byte-identical to it. ONE undo unit.
    SetTableCellPath {
        section: usize,
        path: Vec<CellStep>,
        runs: Vec<RunSpec>,
    },
    /// #690 — take the markers of the fields in `kinds` out of the cell at `path`; the text inside them stays,
    /// as plain text. Text boxes in the cell are left alone. Nothing of that kind there = no change.
    UnwrapCellFields {
        section: usize,
        path: Vec<CellStep>,
        kinds: Vec<CellField>,
    },
    /// #692 — replace `len` characters at `start` of line `para` of the cell at `path` with `text`, in the
    /// format of the first replaced character. Lines count as the cell caret counts them: a paragraph end
    /// and a forced line break both end one. Every other run and every element of the paragraph stays;
    /// refused (`invalid target: …`) when something visible sits between the replaced characters. ONE undo
    /// unit. Emitted by [`find::replace_all_ops`].
    ReplaceCellText {
        section: usize,
        path: Vec<CellStep>,
        para: usize,
        start: usize,
        len: usize,
        text: String,
    },
    /// Insert one or more BODY rows into the EXISTING `index`-th table at logical row `at`
    /// (`at == t.rows` appends). Existing cells at row >= `at` shift down by `rows.len()`; the new
    /// cells take `col_span`/`shade`/`bold`/text from each `CellSpec` (HTML-table coverage per row).
    /// #457: the new cells borrow the look of the template row's cell above them (the row `at − 1`,
    /// row 0 when `at == 0`) and its height slot; a vertical merge CROSSING the insertion row extends
    /// over the new rows, and a spec cell that would land under it is dropped (it used to overlap the
    /// merge). A merge that merely ENDS on the template row is not extended (the spec row is a full
    /// row of its own) — [`Op::TableAppendEmptyRow`] is the verb that replicates the template row.
    TableInsertRows {
        section: usize,
        index: usize,
        at: usize,
        rows: Vec<Vec<CellSpec>>,
    },
    /// Append ONE empty BODY row to the `index`-th table that REPLICATES the table's last row — the
    /// template row (same per-cell `col`/`col_span` + borders/shade/cell shape, empty text). The
    /// interactive "+행" verb: a naive `cols`-single-cell row breaks tables with merged columns (the
    /// 보유역량-spans-3 case → a misaligned grid), so we clone the existing column structure instead.
    /// #457: a vertical merge covering the last row (ending on it) EXTENDS over the new row instead
    /// of getting a blank cell under it — the default, so a group label merged down the left of a
    /// repeat-row group keeps covering the rows added to it. The new row takes the last row's height
    /// slot, and the HWPX structural re-emit clones each template cell's `<hp:tc>` (height, borders,
    /// cell shape) while every original cell and the table caption stay byte-verbatim.
    TableAppendEmptyRow {
        section: usize,
        index: usize,
    },
    /// #442 (R-04) — delete rows `[at, at+count)` of an EXISTING table. `path` empty = the `index`-th
    /// top-level block; otherwise `path` walks to the PARENT cell and `index` is the table's block
    /// index inside it (the `DeleteNestedBlock` address). A merge crossing the range SHRINKS
    /// (`row_span` − overlap); a merge whose origin lies in the range but extends past it keeps its
    /// content and moves its origin to `at`; a cell wholly inside the range is removed. Row-height slots
    /// go with their rows. Refuses an out-of-range span or deleting every row.
    TableDeleteRows {
        section: usize,
        index: usize,
        path: Vec<CellStep>,
        at: usize,
        count: usize,
    },
    /// #442 (R-04) — insert `count` empty columns BEFORE column `at` (`at == cols` appends). A merge
    /// straddling the insertion boundary WIDENS (`col_span` + count) instead of getting new cells in
    /// its rows; every other row gets `count` empty 1×1 cells styled like their left (else right)
    /// neighbour. The table keeps its total width: the new columns take the neighbour column's width
    /// and every column is rescaled proportionally. Same `path` addressing as `TableDeleteRows`.
    TableInsertCols {
        section: usize,
        index: usize,
        path: Vec<CellStep>,
        at: usize,
        count: usize,
    },
    /// #442 (R-04) — delete columns `[at, at+count)`; the column twin of `TableDeleteRows` (merges
    /// shrink, origins move to `at`, wholly-covered cells go). The table keeps its total width: the
    /// remaining columns are rescaled proportionally. Refuses deleting every column.
    TableDeleteCols {
        section: usize,
        index: usize,
        path: Vec<CellStep>,
        at: usize,
        count: usize,
    },
    /// Replace the text of a SIMPLE top-level paragraph (the `block`-th block of `section`) with one run
    /// of `text`, PRESERVING the paragraph's existing first-run char shape + para shape (so inline
    /// editing keeps the cell/paragraph's color/italic/alignment). Refuses a structural paragraph
    /// (image/field/multiple-inline) so we never silently flatten rich content — the UI falls back to chat.
    SetParagraphText {
        section: usize,
        block: usize,
        text: String,
    },
    /// Replace a SIMPLE top-level paragraph's content with STYLED runs (the WYSIWYG in-place editor's
    /// commit — preserves per-run bold/italic/size/color/font instead of collapsing to one plain run like
    /// `SetParagraphText`). Each `RunSpec` interns its char shape; a default (unstyled) run keeps the
    /// paragraph's existing first-run shape; the para shape (alignment) is preserved. Refuses a structural
    /// paragraph. ONE undo unit.
    SetParagraphRuns {
        section: usize,
        block: usize,
        runs: Vec<RunSpec>,
    },
    /// SPLIT the `block`-th SIMPLE paragraph of `section` at char offset `at` — the caret's Enter. The
    /// head keeps `[0, at)` **and its identity** (NodeId / source span / para_shape / style); a NEW
    /// paragraph holding `[at, len)` is inserted at `block + 1` INHERITING the head's `para_shape` /
    /// `para_ref` / `style_name` (정렬·들여쓰기·줄간격이 유지된다 — `InsertParagraphAt` 의 `ParaSpec`
    /// 경로는 기본 ParaShape 를 합성하므로 분리에는 쓸 수 없다) but NOT its `id` (NodeId 는 문서 내
    /// 유일해야 한다) nor its `source` span (합성 문단 = `InsertParagraphAt` 와 같은 취급). Per-run char
    /// shapes are preserved across the cut; the run holding the cut is split in two (both halves kept
    /// even when empty, so typing at either side continues that run's style). `at == 0` / `at == len`
    /// are legal (앞/뒤에 빈 문단이 생긴다). Refuses a structural paragraph (image/field/복합) — the
    /// SAME guard as [`Op::SetParagraphRuns`]. ONE undo unit.
    SplitParagraph {
        section: usize,
        block: usize,
        at: usize,
    },
    /// MERGE the `block`-th SIMPLE paragraph into the PREVIOUS one (`block - 1`) and delete it — the
    /// caret's Backspace at a paragraph start, the exact inverse of [`Op::SplitParagraph`]. The
    /// surviving paragraph keeps ITS OWN identity and shape (한글 규약: 뒤 문단이 앞 문단의 서식에
    /// 흡수된다); the moved runs keep their per-run char shapes. Refuses `block == 0`, a non-paragraph
    /// on either side, a structural paragraph, or a 표 앵커 문단 (그 문단은 표 컨트롤의 host 라 본문
    /// 텍스트를 흡수하면 안 된다). ONE undo unit.
    MergeParagraph {
        section: usize,
        block: usize,
    },
    /// Set the COLUMN WIDTH proportions of the `index`-th table (the column-resize drag commit). `widths`
    /// must have exactly `t.cols` positive entries, of which only the ratios matter: the table keeps its own
    /// width ([`Table::own_width`]), or takes the text width when it has none. ONE undo unit.
    SetTableColWidths {
        section: usize,
        index: usize,
        widths: Vec<i32>,
    },
    /// Set the per-row MINIMUM HEIGHT override (HWPUNIT) of the `index`-th table (the row-resize drag
    /// commit). `heights` must have exactly `t.rows` entries, each `>= 0` (`0` = that row stays
    /// content-sized; `> 0` = a floor so text never clips). The typesetter honors these as
    /// `max(content, override)`. ONE undo unit. See [`hwp_model::prelude::Table::row_heights`].
    SetTableRowHeights {
        section: usize,
        index: usize,
        heights: Vec<i32>,
    },
    /// Patch the CHARACTER FORMAT of a target's runs (볼드/이태릭/크기/글꼴) PRESERVING every other
    /// attribute (color, underline, spacing, per-run variation). Target = the `block`-th block's
    /// paragraph when `cell` is `None`, else the `(row, col)` cell of that table. Each `Some` field is
    /// applied to every run; `size_pt` is points (CharShape.height = round(pt*100)); `font` sets
    /// `font_family` (empty string clears it). At least one field must be `Some`. ONE undo unit.
    SetCharFmt {
        section: usize,
        block: usize,
        cell: Option<(usize, usize)>,
        bold: Option<bool>,
        italic: Option<bool>,
        size_pt: Option<f32>,
        font: Option<String>,
    },
    /// The RANGE twin of [`Op::SetCharFmt`] — patch 볼드/이태릭 on only the CHAR RANGE `[start, end)` of
    /// the target paragraph/cell (the dragged selection in the inline editor), splitting runs at the
    /// boundaries and preserving every other attribute of the spanned runs. Targets the block paragraph
    /// (`cell` = None) or the `(row, col)` cell — reaching cell paragraphs that [`Op::SetRunCharPr`]
    /// can't (cell paragraphs have no `NodeId`). Char offsets (not bytes). At least one of bold/italic
    /// must be `Some`. ONE undo unit.
    SetRunCharFmt {
        section: usize,
        block: usize,
        cell: Option<(usize, usize)>,
        start: usize,
        end: usize,
        bold: Option<bool>,
        italic: Option<bool>,
    },
    /// The RANGE twin of [`Op::SetCharFmt`] for a TABLE: patch the character format (볼드/이태릭/크기/
    /// 글꼴/글자색) and/or paragraph alignment of EVERY active cell whose span overlaps the inclusive
    /// rectangle `[r0..=r1] × [c0..=c1]` of the `index`-th table — the 표 블록 선택 → 일괄 서식. Each
    /// `Some` field applies (preserving every other attribute); `font`/`align` empty-string semantics
    /// mirror [`Op::SetCharFmt`] / the paraPr parser. At least one field must be `Some`. ONE undo unit.
    SetCellRangeFmt {
        section: usize,
        index: usize,
        r0: usize,
        c0: usize,
        r1: usize,
        c1: usize,
        bold: Option<bool>,
        italic: Option<bool>,
        size_pt: Option<f32>,
        font: Option<String>,
        /// Text color `#RRGGBB` (None = leave each run's color).
        color: Option<String>,
        /// "left"|"center"|"right"|"justify"|"distribute" (None = leave each paragraph's alignment).
        align: Option<String>,
    },
}

/// One step of a DESCENDING `CellPath` (issue 064 Tier-2) — which cell of which table for
/// [`Op::SetTableCellPath`]. `block` is a block index: at level 0 the top-level table's `(section, block)`
/// block index; at each deeper level the index of the `Block::Table` INSIDE the previous cell. `(row,
/// col)` is that table's `edit_target` cell address. The wire twins are `hwp_typeset::CellAddr` /
/// `hwp_session::CellAddrDto`.
#[cfg_attr(feature = "intent-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub struct CellStep {
    pub block: usize,
    pub row: usize,
    pub col: usize,
}

/// A kind of field a cell write can take apart ([`Op::UnwrapCellFields`]).
#[cfg_attr(feature = "intent-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CellField {
    // (Plain comments: a doc comment per variant turns the JSON schema's `enum` into a `oneOf`.)
    // A link: new text written into it would lead to the old address.
    Hyperlink,
    // A table formula: a value written into it is a result 한/글 may compute again.
    Formula,
}

impl CellField {
    /// OWPML `<hp:fieldBegin type>`.
    fn token(self) -> &'static str {
        match self {
            CellField::Hyperlink => "HYPERLINK",
            CellField::Formula => "FORMULA",
        }
    }
}

/// #483 — a top-level block address `(section, block)` on the wire (`InsertParagraphAt.para_like`).
/// `deny_unknown_fields` like every other nested wire spec.
#[cfg_attr(feature = "intent-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct BlockRef {
    pub section: usize,
    pub block: usize,
}

/// Which cells of an existing table a [`Op::SetTableCellShade`] targets.
#[derive(Clone, Debug)]
pub enum CellSel {
    /// Every cell whose logical column-span covers column `0`-based index.
    Col(usize),
    /// Every cell whose logical row-span covers row `0`-based index.
    Row(usize),
    /// The single cell anchored at (row, col).
    Cell(usize, usize),
    /// Every cell whose span overlaps the inclusive rectangle `[r0..=r1] × [c0..=c1]` — the
    /// multi-cell drag-selection (표 블록 선택). Bounds are normalized by the caller (r0≤r1, c0≤c1).
    Rect {
        r0: usize,
        c0: usize,
        r1: usize,
        c1: usize,
    },
    /// Every cell in the table.
    All,
}

/// Page margins in millimeters for `SetPageLayout`.
#[derive(Clone, Debug)]
pub struct PageMargins {
    pub left: f32,
    pub right: f32,
    pub top: f32,
    pub bottom: f32,
}

/// One cell of an `AppendRichTable`. `col_span`/`row_span` default to 1.
///
/// `Deserialize` (issue 051): the wire shape carried inside the `InsertTableAt` Intent's `rows`
/// grid. `#[serde(default)]` lets a cell omit any field (`{}` = an empty plain cell);
/// `deny_unknown_fields` rejects a misspelled cell key (e.g. `colspan`) instead of silently
/// dropping a span — mirroring `RunSpec`'s contract.
#[cfg_attr(feature = "intent-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct CellSpec {
    pub text: String,
    pub col_span: usize,
    pub row_span: usize,
    pub bold: bool,
    /// Background shade `#RRGGBB` (synthesized into a borderFill fillBrush).
    pub shade: Option<String>,
}

impl Default for CellSpec {
    fn default() -> Self {
        CellSpec {
            text: String::new(),
            col_span: 1,
            row_span: 1,
            bold: false,
            shade: None,
        }
    }
}

/// The page number [`Op::SetPageNumber`] puts on a section's pages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PageNumberSpec {
    pub position: PageNumberPosition,
    pub format: PageNumberFormat,
    /// The character on both sides of the number (「- 1 -」).
    pub dash: Option<char>,
    /// The number of the section's first page; `None` keeps counting as the section does now.
    pub start: Option<std::num::NonZeroU16>,
}

/// Optional presentation of an `InsertTableAt` table (A-3). Every field is optional; `{}` keeps the
/// defaults (the document's table border, equal columns over the text width, header row on).
#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct TableInsertOpts {
    /// One border for every cell edge and the table outline. Absent = the document's table border.
    pub border: Option<TableBorderSpec>,
    /// Relative column widths (any positive numbers, one per column), scaled to the section's text
    /// width. Absent = equal columns.
    pub col_widths: Option<Vec<f64>>,
    /// Repeat the first row as a header on every page the table continues to (HWPX `repeatHeader`).
    /// Absent = on (what the HWPX export has always written); `false` turns it off in the render
    /// and the export.
    pub header_row: Option<bool>,
    /// #441 — HWPX `<hp:pos treatAsChar>`. Absent/`true` = the table sits in its paragraph like one
    /// character (the legacy export; Hancom then never splits it across pages). `false` = a normal
    /// paragraph-anchored table that Hancom splits between pages at row (`pageBreak="CELL"`) bounds.
    pub treat_as_char: Option<bool>,
}

/// A uniform table border (A-3): `type` = `solid` | `dash` | `dot` | `double` | `none` (default
/// `solid`), `width_mm` snapped to the nearest HWP line width 0.1–5.0 (default 0.12), `color`
/// `#RRGGBB` (default black).
#[cfg_attr(feature = "intent-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct TableBorderSpec {
    #[serde(rename = "type")]
    pub kind: Option<String>,
    pub width_mm: Option<f64>,
    pub color: Option<String>,
}

impl TableBorderSpec {
    /// Validate and resolve to a cell edge. Unknown type / bad color / non-positive width → error.
    pub fn to_edge(&self) -> Result<CellEdge> {
        let style = match self
            .kind
            .as_deref()
            .unwrap_or("solid")
            .trim()
            .to_ascii_lowercase()
            .as_str()
        {
            "solid" => LineStyle::Solid,
            "dash" | "dashed" => LineStyle::Dashed,
            "dot" | "dotted" => LineStyle::Dotted,
            "double" => LineStyle::Double,
            "none" => LineStyle::None,
            other => {
                return Err(Error::Other(format!(
                    "border.type {other:?}: expected solid | dash | dot | double | none"
                )))
            }
        };
        let color = match self.color.as_deref() {
            None => Color {
                r: 0,
                g: 0,
                b: 0,
                a: 255,
            },
            Some(c) => Color::from_hex(c)
                .ok_or_else(|| Error::Other(format!("border.color {c:?}: expected #RRGGBB")))?,
        };
        let mm = self.width_mm.unwrap_or(0.12);
        if !(mm.is_finite() && mm > 0.0) {
            return Err(Error::Other(format!("border.width_mm {mm}: must be > 0")));
        }
        // The 16 HWP line widths (mm) and the device-px stroke the lift/serializer pair with them
        // (`hwp-hwpx::synth::border_width_token` is the inverse).
        const WIDTHS: [(f64, f64); 16] = [
            (0.1, 0.4),
            (0.12, 0.5),
            (0.15, 0.6),
            (0.2, 0.75),
            (0.25, 1.0),
            (0.3, 1.1),
            (0.4, 1.5),
            (0.5, 1.9),
            (0.6, 2.3),
            (0.7, 2.6),
            (1.0, 3.8),
            (1.5, 5.7),
            (2.0, 7.6),
            (3.0, 11.3),
            (4.0, 15.1),
            (5.0, 18.9),
        ];
        let width_px = WIDTHS
            .iter()
            .min_by(|a, b| (a.0 - mm).abs().total_cmp(&(b.0 - mm).abs()))
            .map(|w| w.1)
            .unwrap_or(0.5);
        Ok(CellEdge {
            color,
            style,
            width_px,
        })
    }
}

/// The data + presentation spec carried inside the `InsertChartAt` Intent/Op (AI-generated data chart,
/// issue 062-follow). The engine draws it to a `<g>` SVG fragment ([`chart_gen`]) reserved in a fixed
/// box, riding the issue-062 `ChartRef`/`PaintOp::Image.svg` render channel.
///
/// `Deserialize`: mirrors `CellSpec`/`RunSpec` — the wire field is `type` (renamed to `kind`, a Rust
/// keyword); `deny_unknown_fields` rejects a misspelled key (invariant 7 — additive + explicit unknown
/// rejection). `title`/`width`/`height` are optional (`#[serde(default)]`); `categories`/`series` are
/// required. `width`/`height` are OWN-RENDER PX (px = HWPUNIT/75); absent → a sensible default box.
#[cfg_attr(feature = "intent-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct ChartSpec {
    /// Chart type: `"bar"` | `"pie"` | `"line"` (validated on apply — anything else is an honest error).
    #[serde(rename = "type")]
    pub kind: String,
    /// Optional chart title drawn across the top.
    #[serde(default)]
    pub title: Option<String>,
    /// Category (x-axis / pie-slice) labels — one per data point.
    pub categories: Vec<String>,
    /// One or more data series (bar/line are multi-series; pie uses the FIRST series over `categories`).
    pub series: Vec<ChartSeries>,
    /// Box width in own-render px (default 400). Converted to HWPUNIT (×75) for the reserved box.
    #[serde(default)]
    pub width: Option<f64>,
    /// Box height in own-render px (default 260).
    #[serde(default)]
    pub height: Option<f64>,
}

/// One named data series of an [`ChartSpec`] — `values` align 1:1 with `ChartSpec::categories`.
#[cfg_attr(feature = "intent-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct ChartSeries {
    pub name: String,
    pub values: Vec<f64>,
}

/// A formatted text run — the wire shape carried inside the `SetTableCellRuns` / `SetParagraphRuns`
/// Intents (issue 008) and the portable representation the AI content preprocessor emits for
/// `AppendRichParagraph`.
///
/// #481 — every field but `text` is OPTIONAL and an omitted field means "not named": the replace
/// Intents give it the value of the run being replaced ([`RunSpec::derive_char_shape`] — so "크기만"
/// keeps bold, "굵게만" keeps the size and font), while the insert paths ([`RunSpec::to_char_shape`])
/// keep their default (off / none). `null` is the same as omitted, except `highlight: null`, which
/// CLEARS the shade (the only way to drop an inherited one). Text color is the one field that is never
/// inherited: omitted or `null` is black. `deny_unknown_fields` rejects a misspelled run key rather
/// than silently dropping formatting.
#[cfg_attr(feature = "intent-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Default, serde::Deserialize, serde::Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct RunSpec {
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bold: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub italic: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub underline: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub strike: Option<bool>,
    /// Font size in points (e.g. 14.0).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size_pt: Option<f32>,
    /// Text color `#RRGGBB`; omitted/`null` = black (never inherited — a form's blue/red 안내 글자
    /// must not leak into the text that replaces it).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// Highlight/shade color: omitted = not named (`None`), `null` = no highlight (`Some(None)`),
    /// `"#RRGGBB"` = that color (`Some(Some(..))`).
    #[serde(
        deserialize_with = "present_or_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub highlight: Option<Option<String>>,
    /// Font family name (e.g. "맑은 고딕"), applied to every script.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font: Option<String>,
}

/// Deserialize a field that is PRESENT (a value or `null`) as `Some(..)` — with the struct's
/// `#[serde(default)]` an ABSENT field stays `None`, so the two are told apart (#481 `highlight`).
fn present_or_null<'de, D, T>(d: D) -> std::result::Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::Deserialize<'de>,
{
    serde::Deserialize::deserialize(d).map(Some)
}

/// #481 — black as a FILE gives it back (`textColor="#000000"` parses opaque), the text color a
/// replacing run gets when it names none — so the memory value reads what the reopened file reads
/// (`Color::default()` is the transparent "unset" black, which `blockRuns` reports as `null`).
const OPAQUE_BLACK: Color = Color {
    r: 0,
    g: 0,
    b: 0,
    a: 255,
};

impl RunSpec {
    /// The typography `CharShape` this run requests on its own (insert paths: an unnamed field is
    /// the default — off / no size / no font / black / no highlight).
    pub fn to_char_shape(&self) -> CharShape {
        CharShape {
            bold: self.bold.unwrap_or(false),
            italic: self.italic.unwrap_or(false),
            underline: self.underline.unwrap_or(false),
            strikeout: self.strike.unwrap_or(false),
            height: self
                .size_pt
                .map(|p| (p * 100.0).round() as i32)
                .unwrap_or(0),
            text_color: self
                .color
                .as_deref()
                .and_then(Color::from_hex)
                .unwrap_or_default(),
            shade_color: self
                .highlight
                .as_ref()
                .and_then(|h| h.as_deref())
                .and_then(Color::from_hex)
                .unwrap_or_default(),
            font_family: self.font.clone().filter(|s| !s.trim().is_empty()),
            ..Default::default()
        }
    }

    /// #481 — the shape this run gets when it REPLACES text whose shape is `base` (the replace
    /// Intents): `base` cloned, then every field this spec names applied. An unnamed field keeps
    /// `base`'s value — except the text color, black unless given (the rule a run that names no
    /// formatting always had). `highlight: null` clears the shade. A named `font` that differs from
    /// `base`'s becomes the one family for every script (as [`Self::to_char_shape`] spells it); naming
    /// the font `base` already uses everywhere changes nothing.
    pub fn derive_char_shape(&self, base: &CharShape) -> CharShape {
        let mut s = base.clone();
        if let Some(v) = self.bold {
            s.bold = v;
        }
        if let Some(v) = self.italic {
            s.italic = v;
        }
        if let Some(v) = self.underline {
            s.underline = v;
        }
        if let Some(v) = self.strike {
            s.strikeout = v;
        }
        if let Some(p) = self.size_pt {
            s.height = (p * 100.0).round() as i32;
        }
        s.text_color = self
            .color
            .as_deref()
            .and_then(Color::from_hex)
            .unwrap_or(OPAQUE_BLACK);
        if let Some(h) = &self.highlight {
            s.shade_color = h.as_deref().and_then(Color::from_hex).unwrap_or_default();
        }
        if let Some(f) = self
            .font
            .as_deref()
            .map(str::trim)
            .filter(|f| !f.is_empty())
        {
            let already = s.font_family.as_deref() == Some(f)
                && s.fonts.iter().all(|x| x.as_deref() == Some(f));
            if !already {
                s.font_family = Some(f.to_string());
                s.fonts = Vec::new();
                s.font_panose = Vec::new();
                s.face_id = Default::default();
            }
        }
        s
    }
}

/// Paragraph-shape overrides the AI content preprocessor emits. Maps to a synthesized
/// `<hh:paraPr>` on export (alignment, line spacing, indents, spacing). Unset = inherit.
///
/// `Deserialize` (issue 051): the wire shape carried inside the `InsertParagraphAt` Intent's
/// `para` field. Every field is `Option` (omit = inherit); `deny_unknown_fields` rejects a
/// misspelled key instead of silently dropping the override — mirroring `RunSpec`'s contract.
#[cfg_attr(feature = "intent-schema", derive(schemars::JsonSchema))]
#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct ParaSpec {
    /// Named paragraph style to apply (e.g. "개요 1", "본문"); resolved to a styleIDRef on export.
    pub style: Option<String>,
    /// "left" | "center" | "right" | "justify" | "distribute" | "distribute_space".
    pub align: Option<String>,
    /// Line spacing percent (e.g. 160 for 160%).
    pub line_spacing_pct: Option<u32>,
    /// First-line indent in points; negative = hanging (내어쓰기).
    pub indent_pt: Option<f32>,
    pub margin_left_pt: Option<f32>,
    pub margin_right_pt: Option<f32>,
    pub space_before_pt: Option<f32>,
    pub space_after_pt: Option<f32>,
}

impl ParaSpec {
    /// True when no overrides are set (paragraph keeps the document's existing paraPr).
    pub fn is_empty(&self) -> bool {
        *self == ParaSpec::default()
    }

    /// Build the `ParaShape` this spec requests. Unset fields stay at `ParaShape::default()`
    /// (the serializer treats default-valued fields as "inherit from the base paraPr").
    pub fn to_para_shape(&self) -> ParaShape {
        let pt = |v: f32| (v * 100.0).round() as i32;
        let mut p = ParaShape::default();
        if let Some(a) = &self.align {
            p.align = match a.to_ascii_lowercase().as_str() {
                "left" => HorizontalAlign::Left,
                "right" => HorizontalAlign::Right,
                "center" => HorizontalAlign::Center,
                "distribute" => HorizontalAlign::Distribute,
                "distribute_space" | "divide" => HorizontalAlign::DistributeSpace,
                _ => HorizontalAlign::Justify,
            };
        }
        if let Some(ls) = self.line_spacing_pct {
            p.line_spacing_type = LineSpacingType::Percent;
            p.line_spacing_value = ls as i32;
        }
        if let Some(v) = self.indent_pt {
            p.indent = pt(v);
        }
        if let Some(v) = self.margin_left_pt {
            p.left_margin = pt(v);
        }
        if let Some(v) = self.margin_right_pt {
            p.right_margin = pt(v);
        }
        if let Some(v) = self.space_before_pt {
            p.space_before = pt(v);
        }
        if let Some(v) = self.space_after_pt {
            p.space_after = pt(v);
        }
        p
    }
}

/// Intern a `CharShape` into the doc's pool (dedup by value), returning its index. The HWPX
/// serializer turns each distinct non-default shape into a synthesized `<hh:charPr>`.
///
/// An EDIT must NOT reuse a POOL-resolved index (one the HWPX parser interned from the original
/// header pool): the serializer re-emits those as their original IDRef for UNEDITED content, so an
/// edited run pointed there would silently re-emit its pre-edit formatting. Skipping them makes the
/// edit intern a fresh, synthesizable entry — a harmless value-duplicate of the pool entry.
fn intern_char_shape(doc: &mut SemanticDoc, shape: CharShape) -> usize {
    if let Some(i) = doc
        .char_shapes
        .iter()
        .enumerate()
        .find(|(i, s)| {
            **s == shape
                && !doc.hwpx_pool_char_shapes.contains(i)
                && !doc.char_shape_derived.contains_key(i)
        })
        .map(|(i, _)| i)
    {
        return i;
    }
    doc.char_shapes.push(shape);
    doc.char_shapes.len() - 1
}

/// Intern a `ParaShape` (dedup by value) → index. Synthesized into `<hh:paraPr>` on export.
fn intern_para_shape(doc: &mut SemanticDoc, shape: ParaShape) -> usize {
    if let Some(i) = doc
        .para_shapes
        .iter()
        .enumerate()
        .find(|(i, s)| {
            **s == shape
                && !doc.hwpx_pool_para_shapes.contains(i)
                // #483: a derived shape is "base + patch" on export, not this value — never share it.
                && !doc.para_shape_derived.contains_key(i)
        })
        .map(|(i, _)| i)
    {
        return i;
    }
    doc.para_shapes.push(shape);
    doc.para_shapes.len() - 1
}

/// #642 — a shape BUILT from a spec (not cloned from a real shape) takes the line-break units it does
/// not name (`break_latin` · `break_non_latin`) from the document's base paragraph shape: the original
/// header's `<hh:paraPr>` with the SMALLEST id (`header_pools.para` is keyed by id). In a Hancom file that
/// is the first element, `id="0"` — the element the HWPX writer clones for every synthesized paraPr
/// (`synth::default_para_pr` takes the first element). A file whose first `<hh:paraPr>` is not the
/// smallest id would read a different base than the writer clones (not seen in the corpus). Since #610 the writer stamps the shape's own break units onto that
/// clone, so a spec shape left at the model default (어절) wrote `breakNonLatinWord="BREAK_WORD"` into a
/// `KEEP_WORD` (글자) form: a new paraPr that differs from the original in that one attribute, and
/// Hancom breaks the inserted paragraph by 어절 where the form breaks by 글자. Taking the base value keeps
/// the IR (what the typesetter reads) and the exported paraPr in agreement, and a spec equal to the base
/// dedups back onto the original id again.
///
/// A default shape stays default: the writer maps it to an existing `paraPrIDRef` instead of
/// synthesizing one, and a document without a header pool (lifted `.hwp` with no shapes, built from
/// scratch) keeps the model default.
fn with_base_breaks(doc: &SemanticDoc, mut shape: ParaShape) -> ParaShape {
    if shape.is_default() {
        return shape;
    }
    if let Some(base) = doc.header_pools.para.values().next() {
        shape.break_latin = base.break_latin;
        shape.break_non_latin = base.break_non_latin;
    }
    shape
}

/// #483 — the `para_shapes` index for `base` + `patch`, reused when the same derivation exists so
/// paragraphs that got the same change from the same original share ONE paraPr on export.
fn intern_derived_para_shape(doc: &mut SemanticDoc, base: usize, patch: ParaShapePatch) -> usize {
    if let Some((&i, _)) = doc
        .para_shape_derived
        .iter()
        .find(|(_, d)| d.base == base && d.patch == patch)
    {
        return i;
    }
    let value = patch.apply(&doc.para_shapes.get(base).cloned().unwrap_or_default());
    doc.para_shapes.push(value);
    let i = doc.para_shapes.len() - 1;
    doc.para_shape_derived
        .insert(i, ParaShapeDerivation { base, patch });
    i
}

/// Validate a paragraph-shape patch BEFORE touching the doc (an empty/zero patch is an honest refusal).
fn check_shape_patch(patch: &ParaShapePatch) -> Result<()> {
    if patch.is_empty() {
        return Err(Error::Other(
            "invalid intent: SetParagraphShape needs at least one field to change".into(),
        ));
    }
    if patch.line_spacing_pct == Some(0) {
        return Err(Error::Other(
            "invalid intent: SetParagraphShape line_spacing_pct must be ≥ 1".into(),
        ));
    }
    Ok(())
}

/// `checked` needs a tick box to turn on or off (확인란 글머리표).
fn check_tick_box(doc: &SemanticDoc, shape: usize, patch: &ParaShapePatch) -> Result<()> {
    let has_box = doc
        .para_shapes
        .get(shape)
        .and_then(|s| s.bullet.as_deref())
        .is_some_and(ParaBullet::is_tick_box);
    if patch.checked.is_some() && !has_box {
        return Err(Error::Other(
            "invalid target: SetParagraphShape checked: the paragraph has no tick box".into(),
        ));
    }
    Ok(())
}

/// Paragraph shape `cur` with `patch` on it. A second edit of an already-derived shape overlays onto the
/// SAME original base.
fn patched_para_shape(doc: &mut SemanticDoc, cur: usize, patch: &ParaShapePatch) -> usize {
    let (base, patch) = match doc.para_shape_derived.get(&cur) {
        Some(d) => (d.base, d.patch.overlay(patch)),
        None => (cur, patch.clone()),
    };
    intern_derived_para_shape(doc, base, patch)
}

/// #483 — the `para_shapes` index of the top-level paragraph `(section, block)`. A block that is not
/// a paragraph is an `invalid target` (the wasm lane maps the prefix to its error code).
fn para_shape_of(doc: &SemanticDoc, section: usize, block: usize, verb: &str) -> Result<usize> {
    let sec = section_ref(doc, section)?;
    match sec.blocks.get(block) {
        Some(Block::Paragraph(p)) => Ok(p.para_shape),
        Some(_) => Err(Error::Other(format!(
            "invalid target: {verb}: block {block} of section {section} is not a paragraph"
        ))),
        None => Err(Error::Other(format!(
            "{verb}: block {block} out of range (section {section} has {} blocks)",
            sec.blocks.len()
        ))),
    }
}

/// #483 — the table at `index` (top-level when `path` is empty, else the `index`-th block of the
/// parent cell `path` reaches) WITHOUT frame-wrapper resolution: placement attributes belong to the
/// object anchored at that address.
fn table_at_mut<'a>(
    doc: &'a mut SemanticDoc,
    section: usize,
    path: &[CellStep],
    index: usize,
    verb: &str,
) -> Result<&'a mut Table> {
    let blocks = if path.is_empty() {
        &mut section_mut(doc, section)?.blocks
    } else {
        &mut resolve_cell_mut(doc, section, path)
            .ok_or_else(|| Error::Other(format!("{verb}: parent cell path out of range")))?
            .blocks
    };
    let len = blocks.len();
    match blocks.get_mut(index) {
        Some(Block::Table(t)) => Ok(t),
        Some(_) => Err(Error::Other(format!(
            "invalid target: {verb}: block {index} is not a table"
        ))),
        None => Err(Error::Other(format!(
            "{verb}: block {index} out of range ({len} blocks)"
        ))),
    }
}

fn section_mut(doc: &mut SemanticDoc, section: usize) -> Result<&mut Section> {
    doc.sections
        .get_mut(section)
        .ok_or_else(|| Error::Other(format!("section {section} out of range")))
}

/// The `(char_shape, para_shape)` a paragraph SYNTHESIZED at block `at` should inherit when its spec
/// names no formatting — the "(b) 이웃 문단" rung of the 빈 문단 서식 상속 규칙.
///
/// Why not "the document default": `CharShape::default()` has `height == 0`, which the typesetter
/// renders through its 10pt fallback (`hwp-typeset` place.rs / lib.rs `unwrap_or(1000)`), and
/// `ParaShape::default()` has no indent. In a Korean form's 개요/불릿 list — 12–14pt runs on a −6014
/// hanging indent — that lands as a smaller, unindented line that visibly does not belong.
///
/// Search order: BACKWARD from `at - 1` (the paragraph you inserted *after* — same list level in the
/// bullet case), then FORWARD from `at`, preferring a paragraph that actually carries TEXT at a real
/// size. Blank SPACER paragraphs (a form's 6–8pt gap lines) and 표 앵커 문단 are skipped precisely
/// because inheriting their 6pt shape is the failure we are fixing. Falls back to the nearest
/// paragraph of any kind, and finally to `(None, None)` = the pre-existing default-shape behaviour.
fn neighbour_shapes(
    doc: &SemanticDoc,
    section: usize,
    at: usize,
) -> (Option<usize>, Option<usize>) {
    match doc.sections.get(section) {
        Some(sec) => neighbour_shapes_in(doc, &sec.blocks, at),
        None => (None, None),
    }
}

/// [`neighbour_shapes`] over any block list — a section's or a cell's.
fn neighbour_shapes_in(
    doc: &SemanticDoc,
    blocks: &[Block],
    at: usize,
) -> (Option<usize>, Option<usize>) {
    let text_bearing = |p: &Paragraph| -> bool {
        !p.is_table_anchor
            && p.runs.iter().any(|r| {
                !run_text(r).trim().is_empty()
                    && doc
                        .char_shapes
                        .get(r.char_shape)
                        .is_some_and(|s| s.height > 0)
            })
    };
    // The candidate blocks, nearest-first: backward from `at - 1`, then forward from `at`.
    let order = (0..at.min(blocks.len()))
        .rev()
        .chain(at.min(blocks.len())..blocks.len());
    let mut fallback: Option<&Paragraph> = None;
    for bi in order {
        let Block::Paragraph(p) = &blocks[bi] else {
            continue;
        };
        if text_bearing(p) {
            let cs = p
                .runs
                .iter()
                .find(|r| {
                    !run_text(r).trim().is_empty()
                        && doc
                            .char_shapes
                            .get(r.char_shape)
                            .is_some_and(|s| s.height > 0)
                })
                .map(|r| r.char_shape);
            return (cs, Some(p.para_shape));
        }
        if fallback.is_none() && !p.is_table_anchor {
            fallback = Some(p);
        }
    }
    match fallback {
        Some(p) => (
            p.runs
                .iter()
                .find(|r| {
                    doc.char_shapes
                        .get(r.char_shape)
                        .is_some_and(|s| s.height > 0)
                })
                .map(|r| r.char_shape),
            Some(p.para_shape),
        ),
        None => (None, None),
    }
}

/// #481 — the pool shape a derivation from char shape `idx` hangs off: `idx` itself when it came from
/// the original header pool, the root it was derived from when it is a derivation, else `None` (a doc
/// from another source, or a shape an insert synthesized).
fn char_shape_root(doc: &SemanticDoc, idx: usize) -> Option<usize> {
    if doc.hwpx_pool_char_shapes.contains(&idx) {
        Some(idx)
    } else {
        doc.char_shape_derived.get(&idx).copied()
    }
}

/// #481 — the shape a replacing run derives from (its value, cloned) and that shape's pool root; the
/// plain default when the target has no base run at all (the pre-#481 default-shape behaviour).
fn derivation_base(doc: &SemanticDoc, base_idx: Option<usize>) -> (CharShape, Option<usize>) {
    match base_idx {
        Some(i) => (
            doc.char_shapes.get(i).cloned().unwrap_or_default(),
            char_shape_root(doc, i),
        ),
        None => (CharShape::default(), None),
    }
}

/// #481 — intern a shape an edit DERIVED from the run it replaces. With a pool `root` the entry is
/// recorded in [`SemanticDoc::char_shape_derived`] (the serializer clones the root's own charPr and
/// patches what differs) and only an entry with the same value AND the same root is reused — never a
/// pool index (an edited run pointed at one does not re-emit its original id). Without a root this is
/// [`intern_char_shape`].
fn intern_derived_char_shape(
    doc: &mut SemanticDoc,
    shape: CharShape,
    root: Option<usize>,
) -> usize {
    let Some(root) = root else {
        return intern_char_shape(doc, shape);
    };
    if let Some(i) = doc
        .char_shape_derived
        .iter()
        .find(|(i, r)| **r == root && doc.char_shapes.get(**i) == Some(&shape))
        .map(|(i, _)| *i)
    {
        return i;
    }
    doc.char_shapes.push(shape);
    let i = doc.char_shapes.len() - 1;
    doc.char_shape_derived.insert(i, root);
    i
}

/// #481 — the shape a replacing `RunSpec` inherits from `runs`: the first run that shows TEXT (not just
/// blanks) at a real size. `None` when no run does (an empty or blank target — callers fall back).
fn first_text_run_shape(doc: &SemanticDoc, runs: &[Run]) -> Option<usize> {
    runs.iter()
        .find(|r| {
            !run_text(r).trim().is_empty()
                && doc
                    .char_shapes
                    .get(r.char_shape)
                    .is_some_and(|s| s.height > 0)
        })
        .map(|r| r.char_shape)
}

/// Walk a descending `CellPath` (issue 064 Tier-2) to the LEAF cell (immutable). Level 0 unwraps a 1×1
/// frame wrapper via `edit_target`; each deeper level indexes the RAW `Block::Table` inside the previous
/// cell (mirrors `place_nested_table` / `hwp_session::resolve_cell_path`). `None` if any step fails.
pub fn resolve_cell<'a>(
    doc: &'a SemanticDoc,
    section: usize,
    path: &[CellStep],
) -> Option<&'a Cell> {
    let sec = doc.sections.get(section)?;
    let (first, rest) = path.split_first()?;
    let Block::Table(t) = sec.blocks.get(first.block)? else {
        return None;
    };
    let t = t.edit_target();
    let mut cell = t
        .cells
        .iter()
        .find(|c| cell_covers(c, first.row, first.col))?;
    for step in rest {
        let Block::Table(nt) = cell.blocks.get(step.block)? else {
            return None;
        };
        cell = nt
            .cells
            .iter()
            .find(|c| cell_covers(c, step.row, step.col))?;
    }
    Some(cell)
}

/// Resolve any logical grid coordinate inside an ACTIVE cell, including a slot covered by a
/// row/column span. AI proposals describe the visible table grid and can legitimately point at a
/// covered coordinate; the edit target is the unique active origin cell that owns that coordinate.
/// Out-of-range coordinates still match nothing and remain a hard error.
fn cell_covers(cell: &Cell, row: usize, col: usize) -> bool {
    cell.active
        && cell.row <= row
        && row < cell.row.saturating_add(cell.row_span.max(1))
        && cell.col <= col
        && col < cell.col.saturating_add(cell.col_span.max(1))
}

/// Mutable twin of [`resolve_cell`] — walks the same descending `CellPath` to the LEAF cell for editing.
fn resolve_cell_mut<'a>(
    doc: &'a mut SemanticDoc,
    section: usize,
    path: &[CellStep],
) -> Option<&'a mut Cell> {
    let sec = doc.sections.get_mut(section)?;
    let (first, rest) = path.split_first()?;
    let Block::Table(t) = sec.blocks.get_mut(first.block)? else {
        return None;
    };
    let t = t.edit_target_mut();
    let mut cell = t
        .cells
        .iter_mut()
        .find(|c| cell_covers(c, first.row, first.col))?;
    for step in rest {
        let Block::Table(nt) = cell.blocks.get_mut(step.block)? else {
            return None;
        };
        cell = nt
            .cells
            .iter_mut()
            .find(|c| cell_covers(c, step.row, step.col))?;
    }
    Some(cell)
}

/// Remove one block from the parent cell reached by `path`. The path must be non-empty: top-level
/// deletion stays on `DeleteBlock`, which keeps the two address spaces impossible to confuse.
fn delete_nested_block(
    doc: &mut SemanticDoc,
    section: usize,
    path: &[CellStep],
    index: usize,
) -> Result<()> {
    if path.is_empty() {
        return Err(Error::Other(
            "DeleteNestedBlock: empty parent cell path".into(),
        ));
    }
    let cell = resolve_cell_mut(doc, section, path)
        .ok_or_else(|| Error::Other("DeleteNestedBlock: parent cell path not found".into()))?;
    if index >= cell.blocks.len() {
        return Err(Error::Other(format!(
            "DeleteNestedBlock: block index {index} out of range (cell has {} blocks)",
            cell.blocks.len()
        )));
    }
    let removed = cell.blocks.remove(index);
    // A new table's holder is not a line of its own ([`new_table_host`]): it goes with the table.
    if matches!(&removed, Block::Table(t) if t.src_span.is_none())
        && matches!(cell.blocks.get(index), Some(Block::Paragraph(p))
            if p.is_table_anchor && p.cell_source.is_none())
    {
        cell.blocks.remove(index);
    }
    // Without the table it was left for, the holder is a blank line like any other (#709).
    let holds_table = matches!(
        index.checked_sub(1).and_then(|i| cell.blocks.get(i)),
        Some(Block::Table(_))
    );
    if let Some(Block::Paragraph(p)) = cell.blocks.get_mut(index) {
        if matches!(removed, Block::Table(_)) && !holds_table && cell_text::is_table_host(p) {
            p.not_a_line = false;
        }
    }
    // Mark only `content_edited` (not `cell.dirty`) so `patch_cell_xml` rebuilds the subList
    // without repointing a shaded host cell's original `borderFillIDRef` to a synthesized fill.
    cell.content_edited = true;
    if let Some(sec) = doc.sections.get_mut(section) {
        sec.dirty.mark();
        if let Some(Block::Table(t)) = sec.blocks.get_mut(path[0].block) {
            t.dirty.mark();
        }
    }
    Ok(())
}

/// #442 — run a structural table edit on the table at `index` (top-level when `path` is empty, else
/// the `index`-th block of the parent cell `path` reaches). Resolves a 1×1 frame wrapper to its inner
/// table (the SAME `edit_target` every table edit uses) and marks the section (and the parent cell)
/// dirty so the serializer re-emits the change.
fn with_table_at(
    doc: &mut SemanticDoc,
    section: usize,
    path: &[CellStep],
    index: usize,
    verb: &str,
    f: impl FnOnce(&mut Table) -> Result<()>,
) -> Result<()> {
    if path.is_empty() {
        let sec = section_mut(doc, section)?;
        let block = sec
            .blocks
            .get_mut(index)
            .ok_or_else(|| Error::Other(format!("{verb}: block index {index} out of range")))?;
        let Block::Table(t) = block else {
            return Err(Error::Other(format!(
                "{verb}: block {index} is not a table"
            )));
        };
        f(t.edit_target_mut())?;
        sec.dirty.mark();
        return Ok(());
    }
    let cell = resolve_cell_mut(doc, section, path)
        .ok_or_else(|| Error::Other(format!("{verb}: parent cell path not found")))?;
    let Some(Block::Table(t)) = cell.blocks.get_mut(index) else {
        return Err(Error::Other(format!(
            "{verb}: block {index} of the parent cell is not a table"
        )));
    };
    f(t.edit_target_mut())?;
    cell.dirty.mark();
    if let Some(sec) = doc.sections.get_mut(section) {
        sec.dirty.mark();
    }
    Ok(())
}

/// The span `[at, at+count)` a row/column delete removes, validated against `n` lines (`what` =
/// "row"/"column" for the message). At least one line must remain.
fn delete_range(verb: &str, what: &str, n: usize, at: usize, count: usize) -> Result<usize> {
    if count == 0 {
        return Err(Error::Other(format!("{verb}: count must be ≥ 1")));
    }
    let end = at.checked_add(count).filter(|&e| e <= n).ok_or_else(|| {
        Error::Other(format!(
            "{verb}: {what}s {at}..{} out of range (table has {n} {what}s)",
            at.saturating_add(count)
        ))
    })?;
    if count >= n {
        return Err(Error::Other(format!(
            "{verb}: cannot delete every {what} (table has {n})"
        )));
    }
    Ok(end)
}

/// Re-address one cell's `(origin, span)` along an axis after deleting lines `[at, end)`. `None` =
/// the cell lies wholly inside the range (remove it). A span crossing the range shrinks by the
/// overlap; an origin inside the range (span extending past it) moves to `at`; an origin after the
/// range shifts back by the deleted count.
fn shrink_axis(origin: usize, span: usize, at: usize, end: usize) -> Option<(usize, usize)> {
    let span = span.max(1);
    let last = origin + span;
    let overlap = last.min(end).saturating_sub(origin.max(at));
    if overlap >= span {
        return None;
    }
    let count = end - at;
    let new_origin = if origin < at {
        origin
    } else if origin >= end {
        origin - count
    } else {
        at
    };
    Some((new_origin, span - overlap))
}

/// Column boundaries `[0, w0, w0+w1, …]` of a width vector.
fn boundaries(widths: &[HwpUnit]) -> Vec<i64> {
    let mut b = Vec::with_capacity(widths.len() + 1);
    let mut acc = 0i64;
    b.push(0);
    for &w in widths {
        acc += i64::from(w.max(0));
        b.push(acc);
    }
    b
}

/// Rescale `widths` so they sum to `total`, rounding the CUMULATIVE boundaries (so the sum is exact
/// and shared column edges stay shared). Returns the rescaled boundaries.
fn rescale_boundaries(widths: &[HwpUnit], total: i64) -> Vec<i64> {
    let b = boundaries(widths);
    let raw = *b.last().unwrap_or(&0);
    if raw <= 0 {
        return b;
    }
    b.iter().map(|&x| (x * total + raw / 2) / raw).collect()
}

/// A cell's stored width matches its grid span (within rounding) — i.e. it is NOT a ragged-row cell
/// (issue 074) whose real width differs from the column grid.
fn width_on_grid(w: HwpUnit, b: &[i64], col: usize, span: usize) -> bool {
    let (s, e) = (col.min(b.len() - 1), (col + span).min(b.len() - 1));
    (i64::from(w) - (b[e] - b[s])).abs() <= 2
}

/// #457 — row `r`'s height slot as the HWPX structural re-emit reads it (fixed floors, else the
/// stored auto-fit floors, else the override floors); 0 when the table tracks no per-row heights.
fn row_slot(t: &Table, r: usize) -> i64 {
    let v = if t.fixed_row_heights && t.row_heights.len() == t.rows {
        &t.row_heights
    } else if t.stored_row_heights.len() == t.rows {
        &t.stored_row_heights
    } else if t.row_heights.len() == t.rows {
        &t.row_heights
    } else {
        return 0;
    };
    v.get(r).map(|&h| i64::from(h.max(0))).unwrap_or(0)
}

/// #457 — insert `n` height slots copying row `tpl`'s at `at` in every per-row vector that tracks
/// the rows (call BEFORE `t.rows` grows; mirrors `table_delete_rows`' drain).
fn insert_height_slots(t: &mut Table, at: usize, tpl: usize, n: usize) {
    let rows = t.rows;
    for v in [&mut t.row_heights, &mut t.stored_row_heights] {
        if v.len() == rows {
            let h = v.get(tpl).copied().unwrap_or(0);
            v.splice(at..at, std::iter::repeat_n(h, n));
        }
    }
}

/// #457 — the original `<hp:tc>` a fresh cell clones: the cell's own span, else the span it was
/// itself cloned from (a row appended twice copies the same original).
fn template_of_cell(c: &Cell) -> Option<(usize, usize)> {
    c.src_span.or(c.template_span)
}

/// Give fresh cells the look of the row they are made from: each takes the margins, lines, fill, 제목 셀 flag
/// and text shapes of the cell covering its column on row `tpl` of table `index`; what the spec itself says
/// (text, shade, bold) stays. The saved file copies that cell too (`Cell::template_span`), so what is drawn now
/// is what reopens (#696).
fn borrow_row_look(
    doc: &mut SemanticDoc,
    section: usize,
    index: usize,
    tpl: usize,
    cells: &mut [Cell],
) {
    let Some(Block::Table(t)) = doc.sections.get(section).and_then(|s| s.blocks.get(index)) else {
        return;
    };
    let looks: Vec<Option<Cell>> = cells
        .iter()
        .map(|c| {
            let t = t.edit_target();
            t.cells.iter().find(|l| cell_covers(l, tpl, c.col)).cloned()
        })
        .collect();
    for (c, look) in cells.iter_mut().zip(looks) {
        let Some(look) = look else { continue };
        let (plain, para_shape) = first_cell_shapes(&look);
        for b in &mut c.blocks {
            let Block::Paragraph(p) = b else { continue };
            p.para_shape = para_shape;
            for r in &mut p.runs {
                let bold = doc.char_shapes.get(r.char_shape).is_some_and(|s| s.bold);
                r.char_shape = match doc.char_shapes.get(plain) {
                    Some(s) if bold && !s.bold => {
                        let shape = CharShape {
                            bold: true,
                            ..s.clone()
                        };
                        let root = char_shape_root(doc, plain);
                        intern_derived_char_shape(doc, shape, root)
                    }
                    _ => plain,
                };
            }
        }
        *c = Cell {
            row: c.row,
            col: c.col,
            row_span: c.row_span,
            col_span: c.col_span,
            blocks: std::mem::take(&mut c.blocks),
            shade_color: c.shade_color.or(look.shade_color),
            template_span: template_of_cell(&look),
            src_span: None,
            width: None,
            source_page_segments: 0,
            stored_line_extent: None,
            height_delta: 0,
            content_edited: false,
            dirty: Dirty(true),
            ..look
        };
    }
}

/// The char and paragraph shape a cell's text starts with.
fn first_cell_shapes(cell: &Cell) -> (usize, usize) {
    cell.blocks
        .iter()
        .find_map(|b| match b {
            Block::Paragraph(p) => Some((
                p.runs.first().map(|r| r.char_shape).unwrap_or(0),
                p.para_shape,
            )),
            _ => None,
        })
        .unwrap_or((0, 0))
}

/// An empty body paragraph carrying a template cell's first char/para shape (typing inherits the look).
fn empty_cell_body(template: &Cell) -> Vec<Block> {
    let (cs, ps) = first_cell_shapes(template);
    vec![Block::Paragraph(Paragraph {
        runs: vec![Run {
            char_shape: cs,
            content: vec![Inline::Text(String::new())],
            ..Default::default()
        }],
        para_shape: ps,
        dirty: Dirty(true),
        ..Default::default()
    })]
}

/// #457 — insert `count` empty rows at `at` that each REPLICATE the template row — the row just above
/// (`at − 1`; row 0 when `at == 0`): every cell anchored on it is cloned (column layout, borders/shade,
/// cell shape, height slot) with empty text, and a vertical merge covering it (ending on it, or
/// crossing into row `at`) extends its `row_span` instead (see [`Op::TableAppendEmptyRow`]).
fn table_insert_empty_rows(t: &mut Table, at: usize, count: usize, verb: &str) -> Result<()> {
    if count == 0 {
        return Err(Error::Other(format!("{verb}: count must be ≥ 1")));
    }
    if t.rows == 0 || t.cols == 0 {
        return Err(Error::Other(format!("{verb}: empty table")));
    }
    if at > t.rows {
        return Err(Error::Other(format!(
            "{verb}: row {at} out of range (table has {} rows)",
            t.rows
        )));
    }
    let ncols = t.cols;
    let tpl = at.saturating_sub(1); // the row being duplicated (row 0 for an insert at the top)
    let row_h = row_slot(t, tpl);
    let grow = row_h * count as i64;
    let mut covered = vec![false; ncols];
    let mut clones: Vec<Cell> = Vec::new();
    for c in t.cells.iter_mut().filter(|c| c.active && c.col < ncols) {
        let span = c.row_span.max(1);
        let cspan = c.col_span.max(1).min(ncols - c.col);
        if !(c.row <= tpl && tpl < c.row + span) {
            continue;
        }
        for slot in covered.iter_mut().skip(c.col).take(cspan) {
            *slot = true;
        }
        if at > 0 && span > 1 {
            // A vertical merge over the template row (ending on it, or crossing into row `at`):
            // extend it over the new rows instead of giving them cells under it. (Not a content
            // edit — the structural re-emit re-addresses it; no dirty mark.)
            c.row_span = span + count;
            c.height_delta += grow;
        } else {
            clones.push(Cell {
                col_span: cspan,
                row_span: 1,
                blocks: empty_cell_body(c),
                src_span: None, // fresh — never claim the template's own XML span as ours (057)
                template_span: template_of_cell(c),
                height_delta: 0,
                dirty: Dirty(true),
                ..c.clone()
            });
        }
    }
    for c in &mut t.cells {
        if c.row >= at {
            c.row += count; // a move — re-addressed on export, not a content edit (no dirty mark)
        }
    }
    for k in 0..count {
        for tc in &clones {
            t.cells.push(Cell {
                row: at + k,
                ..tc.clone()
            });
        }
        // A column the template row leaves uncovered (a hole in the source grid) still gets a cell,
        // so the new row has no hole.
        for (col, _) in covered.iter().enumerate().filter(|(_, &c)| !c) {
            t.cells.push(Cell {
                row: at + k,
                col,
                blocks: empty_cell_body(&Cell::default()),
                dirty: Dirty(true),
                ..Default::default()
            });
        }
    }
    insert_height_slots(t, at, tpl, count);
    t.rows += count;
    t.height_delta += grow;
    t.structure_edited = true;
    t.dirty.mark();
    Ok(())
}

/// #442 — delete rows `[at, at+count)` (see [`Op::TableDeleteRows`]).
fn table_delete_rows(t: &mut Table, at: usize, count: usize) -> Result<()> {
    let end = delete_range("TableDeleteRows", "row", t.rows, at, count)?;
    // #457: the removed rows' height slots — a shrunk merge and the table lose exactly these.
    let removed_h: Vec<i64> = (at..end).map(|r| row_slot(t, r)).collect();
    let cells = std::mem::take(&mut t.cells);
    for mut c in cells {
        match shrink_axis(c.row, c.row_span, at, end) {
            None => {}
            Some((row, span)) => {
                if (row, span) != (c.row, c.row_span.max(1)) {
                    let lost: i64 = (c.row.max(at)..(c.row + c.row_span.max(1)).min(end))
                        .map(|r| removed_h[r - at])
                        .sum();
                    c.height_delta -= lost;
                    // A move/shrink is re-addressed by the structural re-emit; NOT a content/shade
                    // edit — a dirty mark would make the export rebuild the cell (#457).
                    c.row = row;
                    c.row_span = span;
                }
                t.cells.push(c);
            }
        }
    }
    t.height_delta -= removed_h.iter().sum::<i64>();
    if t.row_heights.len() == t.rows {
        t.row_heights.drain(at..end);
    }
    if t.stored_row_heights.len() == t.rows {
        t.stored_row_heights.drain(at..end);
    }
    t.rows -= count;
    t.structure_edited = true;
    t.dirty.mark();
    Ok(())
}

/// #442 — delete columns `[at, at+count)` (see [`Op::TableDeleteCols`]).
fn table_delete_cols(t: &mut Table, at: usize, count: usize) -> Result<()> {
    let end = delete_range("TableDeleteCols", "column", t.cols, at, count)?;
    // #645 — the remaining columns change width (or are re-split evenly when widths are unknown).
    t.lines_reflowed = true;
    // Width plan: the table keeps its total width; the remaining columns grow proportionally.
    let widths_ok = t.col_widths.len() == t.cols && t.col_widths.iter().all(|&w| w > 0);
    let old_b = boundaries(&t.col_widths);
    let total = *old_b.last().unwrap_or(&0);
    let mut kept = t.col_widths.clone();
    if widths_ok {
        kept.drain(at..end);
    }
    let new_b = rescale_boundaries(&kept, total);
    let kept_raw = boundaries(&kept).last().copied().unwrap_or(0);
    let cells = std::mem::take(&mut t.cells);
    for mut c in cells {
        let old = (c.col, c.col_span.max(1));
        let Some((col, span)) = shrink_axis(c.col, c.col_span, at, end) else {
            continue;
        };
        if widths_ok {
            if let Some(w) = c.width {
                c.width = Some(if width_on_grid(w, &old_b, old.0, old.1) {
                    (new_b[col + span] - new_b[col]) as HwpUnit
                } else {
                    // Ragged-row cell (074): drop the removed columns' grid share, then rescale.
                    let removed: i64 = (old.0..old.0 + old.1)
                        .filter(|&k| k >= at && k < end)
                        .map(|k| i64::from(t.col_widths[k]))
                        .sum();
                    let base = (i64::from(w) - removed).max(1);
                    ((base * total + kept_raw / 2) / kept_raw.max(1)) as HwpUnit
                });
            }
        }
        if (col, span) != old || widths_ok {
            c.col = col;
            c.col_span = span;
            c.dirty.mark();
        }
        t.cells.push(c);
    }
    if widths_ok {
        t.col_widths = new_b.windows(2).map(|w| (w[1] - w[0]) as HwpUnit).collect();
    } else if t.col_widths.len() == t.cols {
        t.col_widths.drain(at..end);
    }
    t.cols -= count;
    t.structure_edited = true;
    t.dirty.mark();
    Ok(())
}

/// Upper bound on a table's column count after [`Op::TableInsertCols`] (HWP's own table limit is
/// far above any readable table; this only stops a runaway count from allocating millions of cells).
const MAX_TABLE_COLS: usize = 256;

/// #442 — insert `count` empty columns before column `at` (see [`Op::TableInsertCols`]).
fn table_insert_cols(t: &mut Table, at: usize, count: usize) -> Result<()> {
    if count == 0 {
        return Err(Error::Other("TableInsertCols: count must be ≥ 1".into()));
    }
    if at > t.cols {
        return Err(Error::Other(format!(
            "TableInsertCols: column {at} out of range (table has {} columns)",
            t.cols
        )));
    }
    if t.cols.saturating_add(count) > MAX_TABLE_COLS {
        return Err(Error::Other(format!(
            "TableInsertCols: at most {MAX_TABLE_COLS} columns"
        )));
    }
    // #645 — the other columns change width (or are re-split evenly when widths are unknown).
    t.lines_reflowed = true;
    // Width plan: the new columns copy the neighbour column's width, then every column is rescaled
    // so the table keeps its total width.
    let widths_ok =
        t.cols > 0 && t.col_widths.len() == t.cols && t.col_widths.iter().all(|&w| w > 0);
    let old_b = boundaries(&t.col_widths);
    let total = *old_b.last().unwrap_or(&0);
    let mut grown = t.col_widths.clone();
    if widths_ok {
        let ref_w = t.col_widths[if at == t.cols { at - 1 } else { at }];
        for _ in 0..count {
            grown.insert(at, ref_w);
        }
    }
    let grown_raw = boundaries(&grown).last().copied().unwrap_or(0);
    let new_b = rescale_boundaries(&grown, total);
    let scale = |w: i64| ((w * total + grown_raw / 2) / grown_raw.max(1)) as HwpUnit;

    // Rows whose insertion boundary is covered by a straddling merge — those rows get no new cells.
    let mut absorbed = vec![false; t.rows];
    let template_of = |cells: &[Cell], r: usize, col: usize| -> Option<Cell> {
        cells.iter().find(|c| cell_covers(c, r, col)).cloned()
    };
    // Templates are read on the PRE-edit grid: left neighbour (col at-1), else right (col at).
    let templates: Vec<Option<Cell>> = (0..t.rows)
        .map(|r| {
            (at > 0)
                .then(|| template_of(&t.cells, r, at - 1))
                .flatten()
                .or_else(|| template_of(&t.cells, r, at))
        })
        .collect();
    for c in &mut t.cells {
        let old = (c.col, c.col_span.max(1));
        if c.col >= at {
            c.col += count;
        } else if at < c.col + c.col_span.max(1) {
            c.col_span = c.col_span.max(1) + count;
            let end = (c.row + c.row_span.max(1)).min(t.rows);
            for slot in absorbed.iter_mut().take(end).skip(c.row) {
                *slot = true;
            }
        }
        if widths_ok {
            if let Some(w) = c.width {
                let grid = width_on_grid(w, &old_b, old.0, old.1);
                c.width = Some(if grid {
                    (new_b[c.col + c.col_span.max(1)] - new_b[c.col]) as HwpUnit
                } else {
                    let added = if c.col_span.max(1) != old.1 {
                        i64::from(grown[at]) * count as i64
                    } else {
                        0
                    };
                    scale(i64::from(w) + added)
                });
            }
        }
        if (c.col, c.col_span.max(1)) != old || widths_ok {
            c.dirty.mark();
        }
    }
    let empty_para = |cs: usize, ps: usize| {
        vec![Block::Paragraph(Paragraph {
            runs: vec![Run {
                char_shape: cs,
                content: vec![Inline::Text(String::new())],
                ..Default::default()
            }],
            para_shape: ps,
            dirty: Dirty(true),
            ..Default::default()
        })]
    };
    for (r, tpl) in templates.into_iter().enumerate() {
        if absorbed[r] {
            continue;
        }
        let (cs, ps) = tpl
            .as_ref()
            .and_then(|tc| {
                tc.blocks.iter().find_map(|b| match b {
                    Block::Paragraph(p) => Some((
                        p.runs.first().map(|r| r.char_shape).unwrap_or(0),
                        p.para_shape,
                    )),
                    _ => None,
                })
            })
            .unwrap_or((0, 0));
        for k in 0..count {
            let col = at + k;
            let width = widths_ok.then(|| (new_b[col + 1] - new_b[col]) as HwpUnit);
            let base = tpl.clone().unwrap_or_else(|| Cell {
                row: r,
                col,
                ..Default::default()
            });
            t.cells.push(Cell {
                row: r,
                col,
                row_span: 1,
                col_span: 1,
                blocks: empty_para(cs, ps),
                active: true,
                shade_color: None, // a fresh column — no header tint / banner fill copied
                fill_image: None,
                diagonal: None,
                src_span: None, // never inherit the neighbour's original XML span (057)
                template_span: None, // the serializer borrows the nearest same-row cell (#442)
                height_delta: 0,
                width,
                source_page_segments: 0,
                dirty: Dirty(true),
                ..base
            });
        }
    }
    t.cells.sort_by_key(|c| (c.row, c.col));
    if widths_ok {
        t.col_widths = new_b.windows(2).map(|w| (w[1] - w[0]) as HwpUnit).collect();
    } else if t.col_widths.len() == t.cols {
        // Partly-unknown widths (a 0 slot = auto): keep them, the new columns are auto too.
        for _ in 0..count {
            t.col_widths.insert(at, 0);
        }
    } else {
        t.col_widths.clear();
    }
    t.cols += count;
    t.structure_edited = true;
    t.dirty.mark();
    Ok(())
}

/// Rebuild the (possibly NESTED) LEAF cell reached by `path` from `runs`, NON-DESTRUCTIVELY (issue 064
/// Tier-2). Shared by [`Op::SetTableCell`] (length-1 path) and [`Op::SetTableCellPath`]. Preserves the
/// cell's per-paragraph alignment (para_shape), its neutral first-run style (a plain edit keeps the
/// template's font/size but drops the example text_color), and every nested `Block::Table` / non-paragraph
/// block in place — so a length-1 path is byte-for-byte the Tier-1 flat SetTableCell (gate cells untouched).
fn set_cell_runs_by_path(
    doc: &mut SemanticDoc,
    section: usize,
    path: &[CellStep],
    runs: &[RunSpec],
) -> Result<()> {
    if path.is_empty() {
        return Err(Error::Other("SetTableCell: empty cell path".into()));
    }
    // #481 — every run DERIVES its shape from the text it replaces (`RunSpec::derive_char_shape`): the
    // cell's first run that shows text at a real size, else its first paragraph's first run. A field
    // the spec leaves out keeps that run's value (a plain edit keeps the template's font/size); text
    // color is black unless given (gov-doc placeholders ship blue/red; an AI fill must not inherit
    // that). Immutable pre-read of the LEAF cell (base + per-paragraph shapes), then intern (mut doc).
    let (base_idx, orig_para_shapes): (Option<usize>, Vec<usize>) =
        match resolve_cell(doc, section, path) {
            Some(cell) => {
                let paras = || cell.lines().map(|(_, p)| p);
                let first = paras().find_map(|p| p.runs.first().map(|r| r.char_shape));
                let text = paras().find_map(|p| first_text_run_shape(doc, &p.runs));
                (text.or(first), paras().map(|p| p.para_shape).collect())
            }
            None => (None, Vec::new()),
        };
    let (base, root) = derivation_base(doc, base_idx);
    let interned: Vec<(usize, String)> = runs
        .iter()
        .map(|r| {
            let shape = r.derive_char_shape(&base);
            (intern_derived_char_shape(doc, shape, root), r.text.clone())
        })
        .collect();
    // An empty line (or an empty `runs`) is ONE empty run in the base's neutral shape.
    let empty_shape =
        intern_derived_char_shape(doc, RunSpec::default().derive_char_shape(&base), root);
    let para_shape_for = |i: usize| {
        orig_para_shapes
            .get(i)
            .copied()
            .or_else(|| orig_para_shapes.first().copied())
            .unwrap_or(0)
    };
    // Split the interned runs at "\n" into one group per paragraph (a "\n" inside a run's text is a
    // paragraph boundary, not a literal newline — HWP paragraphs are line-blocks).
    let mut paras: Vec<Vec<(usize, String)>> = vec![Vec::new()];
    for (cs, text) in interned {
        let mut segs = text.split('\n');
        if let Some(first) = segs.next() {
            if !first.is_empty() {
                paras.last_mut().unwrap().push((cs, first.to_string()));
            }
        }
        for seg in segs {
            paras.push(Vec::new());
            if !seg.is_empty() {
                paras.last_mut().unwrap().push((cs, seg.to_string()));
            }
        }
    }
    // #690 — a cell that holds more than lines of text (a picture, a field, a forced line break, …): line
    // the new text up with the old so that everything beside it stays, or refuse.
    let rewritten = match resolve_cell(doc, section, path) {
        Some(cell) => cell_text::rewrite_cell(cell, &paras, empty_shape, para_shape_for)?,
        None => None,
    };
    // Mutable walk to the LEAF cell → NON-DESTRUCTIVE splice: replace only the PARAGRAPH slots (in order)
    // with the rebuilt paragraphs, leaving any `Block::Table` (a nested table) + every other non-paragraph
    // block intact and in place. For a paragraph-only cell this is the byte-identical block list the
    // wholesale replace produced (before == after — gate/pagination unaffected).
    let cell = resolve_cell_mut(doc, section, path)
        .ok_or_else(|| Error::Other(format!("SetTableCell: no active cell at path {path:?}")))?;
    cell.blocks = match rewritten {
        Some(blocks) => blocks,
        None => cell_text::replace_lines(
            std::mem::take(&mut cell.blocks),
            &paras,
            empty_shape,
            para_shape_for,
        ),
    };
    host_new_tables(&mut cell.blocks);
    cell.dirty.mark();
    // Mark the section + top-level table dirty (layout/cache invalidation) — the leaf walk consumed the
    // intermediate handles.
    if let Some(sec) = doc.sections.get_mut(section) {
        sec.dirty.mark();
        if let Some(Block::Table(t)) = sec.blocks.get_mut(path[0].block) {
            t.dirty.mark();
        }
    }
    Ok(())
}

/// Whether a paragraph's runs can be RE-FORMATTED in place. A per-run char_shape change only takes
/// effect via the run-body re-emit path; a structural (`!simple`) paragraph or one carrying a non-text
/// inline (image/field/bookmark/note/raw) is kept VERBATIM on export, so its charPr change would be
/// SILENTLY DROPPED on save (own-render would show it but the file wouldn't). Mirrors the
/// `SetParagraphText` guard — such paragraphs are skipped (and the op errors if NONE are formattable).
fn is_formattable_para(p: &Paragraph) -> bool {
    let simple = p.source.as_ref().map(|s| s.simple).unwrap_or(true);
    let has_nontext = p
        .runs
        .iter()
        .any(|r| r.content.iter().any(|i| !matches!(i, Inline::Text(_))));
    // #690 — text of a text box (or caption) inside a cell rides in its element's own bytes.
    let nested = p.cell_source.as_ref().is_some_and(|s| s.nested);
    simple && !has_nontext && !nested
}

/// Resolve the FORMATTABLE paragraphs an [`Op::SetCharFmt`] targets: the block's own paragraph
/// (`cell == None`), or the top-level paragraphs of the `(row, col)` cell of that table — filtered to
/// the ones [`is_formattable_para`] accepts (so a format edit never silently vanishes on export).
fn char_fmt_target_paras(block: &Block, cell: Option<(usize, usize)>) -> Result<Vec<&Paragraph>> {
    let paras: Vec<&Paragraph> = match (block, cell) {
        (Block::Paragraph(p), None) => vec![p],
        (Block::Table(t), Some((row, col))) => {
            let c = t
                .edit_target()
                .cells
                .iter()
                .find(|c| c.active && c.row == row && c.col == col)
                .ok_or_else(|| {
                    Error::Other(format!(
                        "SetCharFmt: no active cell at (row {row}, col {col})"
                    ))
                })?;
            c.blocks
                .iter()
                .filter_map(|b| {
                    if let Block::Paragraph(p) = b {
                        Some(p)
                    } else {
                        None
                    }
                })
                .collect()
        }
        (Block::Table(_), None) => {
            return Err(Error::Other(
                "SetCharFmt: target is a table — a cell (row, col) is required".into(),
            ))
        }
        (Block::Paragraph(_), Some(_)) => {
            return Err(Error::Other(
                "SetCharFmt: target is a paragraph — no cell expected".into(),
            ))
        }
    };
    Ok(paras
        .into_iter()
        .filter(|p| is_formattable_para(p))
        .collect())
}

/// `&mut` twin of [`char_fmt_target_paras`] (same formattable filter).
fn char_fmt_target_paras_mut(
    block: &mut Block,
    cell: Option<(usize, usize)>,
) -> Result<Vec<&mut Paragraph>> {
    let paras: Vec<&mut Paragraph> = match (block, cell) {
        (Block::Paragraph(p), None) => vec![p],
        (Block::Table(t), Some((row, col))) => {
            let c = t
                .edit_target_mut()
                .cells
                .iter_mut()
                .find(|c| c.active && c.row == row && c.col == col)
                .ok_or_else(|| {
                    Error::Other(format!(
                        "SetCharFmt: no active cell at (row {row}, col {col})"
                    ))
                })?;
            c.blocks
                .iter_mut()
                .filter_map(|b| {
                    if let Block::Paragraph(p) = b {
                        Some(p)
                    } else {
                        None
                    }
                })
                .collect()
        }
        (Block::Table(_), None) => {
            return Err(Error::Other(
                "SetCharFmt: target is a table — a cell (row, col) is required".into(),
            ))
        }
        (Block::Paragraph(_), Some(_)) => {
            return Err(Error::Other(
                "SetCharFmt: target is a paragraph — no cell expected".into(),
            ))
        }
    };
    Ok(paras
        .into_iter()
        .filter(|p| is_formattable_para(p))
        .collect())
}

/// Run `edit` on every addressed top-level paragraph whose `NodeId` is in `lo..=hi`, marking it
/// (and its owning section) dirty; errors if no paragraph matched.
///
/// `body_edit` controls structural-paragraph handling. `true` for ops that rebuild the run body
/// (SetCharPr) — those REFUSE a non-`simple` paragraph so structural content is never dropped.
/// `false` for ops that only patch the paragraph's open tag (SetParaPr/ApplyStyle), which are
/// byte-safe on a non-simple paragraph because the serializer keeps its body verbatim.
fn edit_paras_in_range(
    doc: &mut SemanticDoc,
    lo: u64,
    hi: u64,
    body_edit: bool,
    mut edit: impl FnMut(&mut Paragraph),
) -> Result<()> {
    let mut edited = 0usize;
    for sec in &mut doc.sections {
        let mut sec_touched = false;
        for b in &mut sec.blocks {
            let Block::Paragraph(p) = b else { continue };
            let Some(NodeId(id)) = p.id else { continue };
            if !(lo..=hi).contains(&id) {
                continue;
            }
            if body_edit && p.source.as_ref().is_some_and(|s| !s.simple) {
                return Err(Error::Other(format!(
                    "paragraph {id} has structural content and cannot be edited in place"
                )));
            }
            edit(p);
            p.dirty.mark();
            sec_touched = true;
            edited += 1;
        }
        if sec_touched {
            sec.dirty.mark();
        }
    }
    if edited == 0 {
        return Err(Error::Other(format!(
            "no editable paragraph in node range {lo}..={hi}"
        )));
    }
    Ok(())
}

/// Find the single top-level paragraph addressed by `node`, run `edit` on it, and (if the edit
/// reports a real change) mark it + its owning section dirty. Refuses a non-`simple` paragraph
/// (structural content) and errors if no paragraph carries that `NodeId`.
fn with_simple_para(
    doc: &mut SemanticDoc,
    node: NodeId,
    edit: impl FnOnce(&mut Paragraph) -> Result<bool>,
) -> Result<()> {
    // Locate the owning section first (immutable scan) so the mutable edit touches one section and
    // the `FnOnce` is provably called at most once.
    let mut sec_idx = None;
    'scan: for (si, sec) in doc.sections.iter().enumerate() {
        for b in &sec.blocks {
            if let Block::Paragraph(p) = b {
                if p.id == Some(node) {
                    if p.source.as_ref().is_some_and(|s| !s.simple) {
                        return Err(Error::Other(format!(
                            "paragraph {} has structural content and cannot be edited in place",
                            node.0
                        )));
                    }
                    sec_idx = Some(si);
                    break 'scan;
                }
            }
        }
    }
    let si = sec_idx
        .ok_or_else(|| Error::Other(format!("no editable paragraph with node id {}", node.0)))?;
    let sec = &mut doc.sections[si];
    let mut changed = false;
    for b in &mut sec.blocks {
        if let Block::Paragraph(p) = b {
            if p.id == Some(node) {
                changed = edit(p)?;
                if changed {
                    p.dirty.mark();
                }
                break;
            }
        }
    }
    if changed {
        sec.dirty.mark();
    }
    Ok(())
}

/// Char (Unicode-scalar) length of a run's text content (bytes would split multibyte Korean).
fn run_char_len(r: &Run) -> usize {
    r.content
        .iter()
        .map(|i| match i {
            Inline::Text(t) => t.chars().count(),
            _ => 0,
        })
        .sum()
}

/// A run's concatenated text (parsed simple runs hold exactly one `Inline::Text`).
fn run_text(r: &Run) -> String {
    r.content
        .iter()
        .filter_map(|i| match i {
            Inline::Text(t) => Some(t.as_str()),
            _ => None,
        })
        .collect()
}

/// Split `run` at char offset `rel` into (left, right); both inherit char_shape + char_ref so
/// unselected formatting survives. `rel→byte` via `char_indices` keeps the cut on a codepoint.
fn split_run_at(run: &Run, rel: usize) -> (Run, Run) {
    let t = run_text(run);
    let byte = t.char_indices().nth(rel).map(|(b, _)| b).unwrap_or(t.len());
    let mk = |s: &str| Run {
        char_shape: run.char_shape,
        char_ref: run.char_ref.clone(),
        content: vec![Inline::Text(s.to_string())],
    };
    (mk(&t[..byte]), mk(&t[byte..]))
}

/// If absolute char offset `off` falls STRICTLY inside a run, return `(run_idx, rel_char)` to split
/// there; `None` if `off` already coincides with a run edge (or the paragraph end) — no split.
fn locate_split(runs: &[Run], off: usize) -> Option<(usize, usize)> {
    let mut cs = 0;
    for (i, r) in runs.iter().enumerate() {
        let len = run_char_len(r);
        if len > 0 && off > cs && off < cs + len {
            return Some((i, off - cs));
        }
        cs += len;
    }
    None
}

/// Split `runs` so the half-open char range `[start, end)` is covered by whole runs, returning the
/// `[lo, hi)` run-index window to re-format. Splits at `end` first then `start` (descending offset
/// keeps the start index valid). Boundary-adjacent EMPTY runs are left outside `[lo, hi)` so their
/// `charPrIDRef` never churns. Errors only if a boundary falls inside a non-text run (unreachable
/// for parsed simple paragraphs; guards op-built multi-inline runs).
fn split_runs_for_range(runs: &mut Vec<Run>, start: usize, end: usize) -> Result<(usize, usize)> {
    let boundary_in_nontext = |off: usize| -> bool {
        let mut cs = 0;
        for r in runs.iter() {
            let len = run_char_len(r);
            if off > cs && off < cs + len {
                return r.content.iter().any(|i| !matches!(i, Inline::Text(_)));
            }
            cs += len;
        }
        false
    };
    if boundary_in_nontext(start) || boundary_in_nontext(end) {
        return Err(Error::Other(
            "selection boundary falls inside a non-text run".into(),
        ));
    }

    if let Some((i, rel)) = locate_split(runs, end) {
        let (l, r) = split_run_at(&runs[i], rel);
        runs[i] = l;
        runs.insert(i + 1, r);
    }
    if let Some((i, rel)) = locate_split(runs, start) {
        let (l, r) = split_run_at(&runs[i], rel);
        runs[i] = l;
        runs.insert(i + 1, r);
    }

    let mut cs = 0;
    let mut lo: Option<usize> = None;
    let mut hi = 0;
    for (i, r) in runs.iter().enumerate() {
        let len = run_char_len(r);
        let ce = cs + len;
        if cs >= start && ce <= end && len > 0 {
            lo.get_or_insert(i);
            hi = i + 1;
        }
        cs = ce;
    }
    Ok(match lo {
        Some(l) => (l, hi),
        None => (0, 0),
    })
}

/// The "이 문단은 STRUCTURE 까지 다시 쓸 수 있는가" guard used by `SplitParagraph`/`MergeParagraph`:
/// a paragraph the parser marked non-simple (raw/complex source) or carrying any non-text inline
/// (image/field/marker) is REFUSED so we never silently flatten rich content. A paragraph with no
/// source (freshly inserted) counts as simple.
///
/// W4.2 staged opening: the pure TEXT commits (`SetParagraphText`/`SetParagraphRuns`) no longer use
/// this — they take [`editable_run_window`], which also admits a structural paragraph's text zone.
/// Split and the paragraph a Merge REMOVES stay here on purpose: their structural runs would have to be
/// re-homed. The paragraph a Merge keeps takes the text into its zone (#703).
fn ensure_simple_para(p: &Paragraph) -> Result<()> {
    if is_simple_para(p) {
        return Ok(());
    }
    Err(Error::Other(
        "이 문단은 인라인 편집 대상이 아닙니다 (이미지/필드/복합 구조) — 채팅으로 편집하세요"
            .into(),
    ))
}

/// A paragraph whose ENTIRE run list can be rebuilt from the AST (parser said `simple` and no
/// non-text inline snuck in). The serializer's `reemit_paragraph` lane.
fn is_simple_para(p: &Paragraph) -> bool {
    let simple = p.source.as_ref().map(|s| s.simple).unwrap_or(true);
    let has_nontext = p
        .runs
        .iter()
        .any(|r| r.content.iter().any(|i| !matches!(i, Inline::Text(_))));
    simple && !has_nontext
}

/// W4.2 — the half-open run window `[lo, hi)` a TEXT edit is allowed to replace.
///
/// A `simple` paragraph opens its whole run list (legacy behaviour). A STRUCTURAL paragraph — the
/// section's first one hosting `<hp:secPr>`, or one carrying an object — used to be refused
/// wholesale; it is now editable inside its parser-computed [`TextZone`], the run window whose
/// bytes the serializer can splice while every structural/object run around it stays byte-verbatim
/// (the same discipline as `SetTableCell` splicing one `<hp:tc>` inside an otherwise verbatim table).
/// Anything else still errors, so rich content is never silently flattened.
fn editable_run_window(p: &Paragraph) -> Result<(usize, usize)> {
    if is_simple_para(p) {
        return Ok((0, p.runs.len()));
    }
    if let Some(z) = p.source.as_ref().and_then(|s| s.text_zone) {
        let (lo, hi) = z.runs;
        if lo < hi && hi <= p.runs.len() {
            return Ok((lo, hi));
        }
    }
    Err(Error::Other(
        "이 문단은 인라인 편집 대상이 아닙니다 (이미지/필드/복합 구조) — 채팅으로 편집하세요"
            .into(),
    ))
}

/// A body paragraph read with elements the writer can put back ([`ParaSource::elements`]).
fn holds_elements(p: &Paragraph) -> bool {
    p.source.as_ref().is_some_and(|s| !s.elements.is_empty())
}

/// The refusal of a body edit that replaces the text on both sides of `element` at once (#712).
fn beside_element(op: &str, element: &str) -> Error {
    Error::Other(format!(
        "invalid target: {op}: <{element}> sits inside the text being replaced — change the text on one side of it at a time"
    ))
}

/// Replace `runs[lo..hi]` and keep the paragraph's [`TextZone`] pointing at the NEW window, so a
/// second edit (and the serializer) still address the same byte range.
fn splice_text_window(p: &mut Paragraph, lo: usize, hi: usize, new_runs: Vec<Run>) {
    let n = new_runs.len();
    p.runs.splice(lo..hi, new_runs);
    if let Some(z) = p.source.as_mut().and_then(|s| s.text_zone.as_mut()) {
        z.runs = (lo, lo + n);
        // Tell the serializer the body may no longer be re-emitted verbatim (an open-tag-only edit
        // on the same paragraph must still ride the verbatim lane).
        z.text_edited = true;
    }
}

/// Resolve a paragraph-scoped char offset to `(run_idx, byte_offset_within_run)`. A boundary
/// attaches LEFT (to the run it ends). Errors if `char_off` is past the paragraph's text (never
/// clamps into another paragraph). Assumes ≥1 run (callers ensure it for an empty paragraph).
fn resolve_caret(p: &Paragraph, char_off: usize) -> Result<(usize, usize)> {
    let total: usize = p.runs.iter().map(run_char_len).sum();
    if char_off > total {
        return Err(Error::Other(format!(
            "caret offset {char_off} past paragraph end {total}"
        )));
    }
    let mut cs = 0;
    for (i, r) in p.runs.iter().enumerate() {
        let len = run_char_len(r);
        if char_off <= cs + len {
            let delta = char_off - cs;
            let t = run_text(r);
            let byte = t
                .char_indices()
                .nth(delta)
                .map(|(b, _)| b)
                .unwrap_or(t.len());
            return Ok((i, byte));
        }
        cs += len;
    }
    // char_off == total with trailing empty runs (or an empty run list) → end of the last run.
    let last = p.runs.len().saturating_sub(1);
    let byte = p.runs.get(last).map(run_text).map(|t| t.len()).unwrap_or(0);
    Ok((last, byte))
}

/// Strip characters illegal in XML 1.0 text — NUL and C0 controls except tab/newline/CR — so a
/// user-supplied `InsertText` string can never produce malformed OWPML.
fn sanitize_text(s: &str) -> String {
    s.chars()
        .filter(|&c| c == '\t' || c == '\n' || c == '\r' || c >= ' ')
        .collect()
}

/// Delete the half-open char span between two resolved carets, rebuilding the affected runs (each
/// re-normalized to a single `Inline::Text`). Truncated boundary runs are KEPT even if now empty
/// (preserves distinct per-run formatting context); fully-covered middle runs are removed.
fn delete_run_range(runs: &mut Vec<Run>, ri0: usize, b0: usize, ri1: usize, b1: usize) {
    if ri0 == ri1 {
        let t = run_text(&runs[ri0]);
        runs[ri0].content = vec![Inline::Text(format!("{}{}", &t[..b0], &t[b1..]))];
        return;
    }
    let head = run_text(&runs[ri0])[..b0].to_string();
    runs[ri0].content = vec![Inline::Text(head)];
    let tail = run_text(&runs[ri1])[b1..].to_string();
    runs[ri1].content = vec![Inline::Text(tail)];
    runs.drain(ri0 + 1..ri1); // drop the fully-covered middle runs
}

/// Whether the writer can give the first picture of body block `index` another size. A picture of a grouped object
/// (`<hp:container>`) states none of its own — it is drawn by the group's matrix — so the edit would show on
/// screen and be gone from the file (#706). A picture an edit put there is always written whole.
fn picture_size_is_saved(sec: &Section, index: usize) -> bool {
    let Some(Block::Paragraph(p)) = sec.blocks.get(index) else {
        return true; // refused as what it is
    };
    let images: Vec<&ImageRef> = (p.runs.iter().flat_map(|r| &r.content))
        .filter_map(|i| match i {
            Inline::Image(im) => Some(im),
            _ => None,
        })
        .collect();
    let source = p.source.as_ref().map(|s| s.span);
    let xml = source
        .and_then(|(a, b)| std::str::from_utf8(sec.provenance.raw.as_deref()?.get(a..b)?).ok());
    let (Some(first), Some(xml)) = (images.first(), xml) else {
        return true;
    };
    let pics: Vec<&str> = (xml.split("<hp:pic ").skip(1))
        .filter_map(|rest| rest.split_once("</hp:pic>").map(|(pic, _)| pic))
        .collect();
    let name = format!("binaryItemIDRef=\"{}\"", first.bin_ref);
    let own = if pics.len() == images.len() {
        pics.first().copied()
    } else {
        pics.into_iter().find(|pic| pic.contains(&name))
    };
    own.is_none_or(|pic| pic.contains("<hp:sz "))
}

/// The body paragraph `at` was given other text or another shape. When a table hangs in its line, the line 한/글
/// stored for it goes from the file with the edit, and the reader then works the gap under the table out from
/// the paragraph — so does the document in memory (#705). With text in it the paragraph is no bare holder.
fn host_line_edited(blocks: &mut [Block], at: usize) {
    let (before, rest) = blocks.split_at_mut(at.min(blocks.len()));
    let Some(Block::Paragraph(p)) = rest.first_mut() else {
        return;
    };
    // A holder that also has text keeps a stored line only when its table stands on a line of its own.
    let holds_text =
        !p.is_table_anchor && matches!(before.last(), Some(Block::Table(t)) if t.host_line_stored);
    if !p.is_table_anchor && !holds_text {
        return;
    }
    p.is_table_anchor = !holds_text && p.runs.iter().all(|r| run_text(r).trim().is_empty());
    for block in before.iter_mut().rev() {
        let Block::Table(t) = block else { break };
        if t.src_span.is_some() && t.in_host_line {
            t.forget_host_line();
        }
    }
}

/// Apply an op to the document, marking touched nodes dirty (drives dirty-only export).
/// MVP: `AppendParagraph` (round-trip-safe append). Other ops land as the editor grows.
///
/// #645 — after an op, the stored line breaks ([`Paragraph::stored_lines`]) that no longer hold are cleared
/// by [`hwp_model::document::drop_stale_stored_lines`] — the same rule the HWPX writer follows when it
/// decides which cell bodies keep their `<hp:linesegarray>`, so a saved and reopened document lays out as
/// it did before saving.
pub fn apply(doc: &mut SemanticDoc, op: &Op) -> Result<()> {
    settle_frames(doc);
    let applied = apply_op(doc, op);
    if applied.is_ok() {
        for section in &mut doc.sections {
            hwp_model::document::drop_stale_stored_lines(&mut section.blocks);
        }
        hwp_model::document::settle_unstored_host_text(doc);
    }
    applied
}

/// Settle which 1×1 tables are frames before the edit can change what their content says ([`Table::frame`]).
fn settle_frames(doc: &mut SemanticDoc) {
    for block in doc.sections.iter_mut().flat_map(|s| &mut s.blocks) {
        if let Block::Table(t) = block {
            if t.rows == 1 && t.cols == 1 && t.frame.is_none() {
                t.frame = Some(t.frame_inner().is_some());
            }
        }
    }
}

/// #645 — flag every table in `blocks` (nested ones too) as reflowed ([`Table::lines_reflowed`]).
fn flag_tables_reflowed(blocks: &mut [Block]) {
    for block in blocks {
        if let Block::Table(t) = block {
            t.lines_reflowed = true;
            for cell in &mut t.cells {
                flag_tables_reflowed(&mut cell.blocks);
            }
        }
    }
}

/// Predict the `Table::para_anchor_vert_offset` that `hwp-hwpx` will parse after `toHwpx` saves
/// this table with `treatAsChar="0"`.
///
/// Matches `hwp-hwpx::serialize::apply_table_props` (parsed tables keep their original `textWrap`,
/// `vertRelTo`, and `vertOffset` attributes verbatim), `emit_table` (synthesized non-floating
/// tables emit `textWrap="TOP_AND_BOTTOM" vertRelTo="PARA" vertOffset="0"`), and
/// `hwp-hwpx::parse` (`para_anchor_vert_offset` is captured iff `treatAsChar="0"` +
/// `textWrap="TOP_AND_BOTTOM"` + `vertRelTo="PARA"` and not an overlay float).
fn saved_para_anchor_vert_offset(
    raw: Option<&[u8]>,
    src_span: Option<(usize, usize)>,
    has_float_placement: bool,
) -> Option<HwpUnit> {
    if has_float_placement {
        return None;
    }
    let Some((s0, e0)) = src_span else {
        return Some(0);
    };
    let original = raw.and_then(|b| std::str::from_utf8(b).ok())?;
    if e0 > original.len()
        || s0 >= e0
        || !original.is_char_boundary(s0)
        || !original.is_char_boundary(e0)
        || !original[s0..].starts_with("<hp:tbl")
    {
        return None;
    }
    let open_end = original[s0..e0].find('>').map(|i| s0 + i + 1)?;
    let open_tag = &original[s0..open_end];
    if xml_attr(open_tag, "textWrap") != Some("TOP_AND_BOTTOM") {
        return None;
    }
    let first_tr = original[open_end..e0]
        .find("<hp:tr")
        .map_or(e0, |i| open_end + i);
    let between = &original[open_end..first_tr];
    let pos_start = find_xml_tag(between, "<hp:pos")?;
    let pos_end = pos_start + between[pos_start..].find('>')? + 1;
    let pos_tag = &between[pos_start..pos_end];
    if xml_attr(pos_tag, "vertRelTo") != Some("PARA") {
        return None;
    }
    let voff = xml_attr(pos_tag, "vertOffset")
        .and_then(|v| v.trim().parse::<i64>().ok())
        .map(|v| v as i32)
        .unwrap_or(0);
    Some(voff)
}

fn find_xml_tag(haystack: &str, prefix: &str) -> Option<usize> {
    let bytes = haystack.as_bytes();
    let mut pos = 0;
    while pos + prefix.len() <= bytes.len() {
        let rel = haystack[pos..].find(prefix)?;
        let start = pos + rel;
        let next = bytes.get(start + prefix.len()).copied();
        if matches!(next, Some(b' ' | b'\t' | b'\n' | b'\r' | b'/' | b'>')) {
            return Some(start);
        }
        pos = start + prefix.len();
    }
    None
}

fn xml_attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let bytes = tag.as_bytes();
    let name_b = name.as_bytes();
    let mut pos = 0;
    while pos + name_b.len() + 2 < bytes.len() {
        let rel = tag[pos..].find(name)?;
        let start = pos + rel;
        let after = start + name_b.len();
        if start > 0 && bytes[start - 1].is_ascii_whitespace() && bytes.get(after) == Some(&b'=') {
            let quote = *bytes.get(after + 1)?;
            if quote == b'"' || quote == b'\'' {
                let val_start = after + 2;
                let val_end = val_start + tag[val_start..].find(quote as char)?;
                return Some(&tag[val_start..val_end]);
            }
        }
        pos = after;
    }
    None
}

fn apply_op(doc: &mut SemanticDoc, op: &Op) -> Result<()> {
    match op {
        Op::AppendParagraph { section, text } => {
            let plain = intern_char_shape(doc, CharShape::default());
            let sec = section_mut(doc, *section)?;
            sec.blocks.push(Block::Paragraph(Paragraph {
                runs: vec![Run { char_shape: plain, content: vec![Inline::Text(text.clone())], ..Default::default() }],
                dirty: Dirty(true),
                ..Default::default()
            }));
            sec.dirty.mark();
            Ok(())
        }
        Op::AppendRichParagraph { section, runs, para } => {
            // Intern each run's CharShape + the paragraph's ParaShape first (mutable borrow), then build.
            let interned: Vec<(usize, String)> = runs
                .iter()
                .map(|r| (intern_char_shape(doc, r.to_char_shape()), r.text.clone()))
                .collect();
            let para_shape = intern_para_shape(doc, with_base_breaks(doc, para.to_para_shape()));
            let style_name = para.style.clone().filter(|s| !s.trim().is_empty());
            let sec = section_mut(doc, *section)?;
            let para_runs = interned
                .into_iter()
                .map(|(char_shape, text)| Run { char_shape, content: vec![Inline::Text(text)], ..Default::default() })
                .collect();
            sec.blocks.push(Block::Paragraph(Paragraph {
                runs: para_runs,
                para_shape,
                style_name,
                dirty: Dirty(true),
                ..Default::default()
            }));
            sec.dirty.mark();
            Ok(())
        }
        Op::AppendTable { section, header, rows } => {
            let cols = header.len().max(rows.iter().map(Vec::len).max().unwrap_or(0));
            if cols == 0 {
                return Err(Error::Other("AppendTable needs at least one column".into()));
            }
            // Row 0 = header (bold cells); subsequent rows = body (default).
            let mut grid: Vec<Vec<String>> = Vec::new();
            if !header.is_empty() {
                grid.push(header.clone());
            }
            grid.extend(rows.iter().cloned());
            let header_rows = if header.is_empty() { 0 } else { 1 };
            let bold_shape = intern_char_shape(doc, CharShape { bold: true, ..Default::default() });
            let plain_shape = intern_char_shape(doc, CharShape::default());

            let mut cells = Vec::new();
            for (r, row) in grid.iter().enumerate() {
                for c in 0..cols {
                    let text = row.get(c).cloned().unwrap_or_default();
                    let char_shape = if r < header_rows { bold_shape } else { plain_shape };
                    cells.push(Cell {
                        row: r,
                        col: c,
                        blocks: vec![Block::Paragraph(Paragraph {
                            runs: vec![Run { char_shape, content: vec![Inline::Text(text)], ..Default::default() }],
                            dirty: Dirty(true),
                            ..Default::default()
                        })],
                        dirty: Dirty(true),
                        ..Default::default()
                    });
                }
            }
            // A new table names its own holder paragraph shape, so the saver never lends it a neighbour's.
            let holder = holder_para_shape(doc);
            let sec = section_mut(doc, *section)?;
            sec.blocks.push(Block::Table(Table {
                rows: grid.len(),
                cols,
                cells,
                holder_para_shape: Some(holder),
                in_host_line: true,
                dirty: Dirty(true),
                ..Default::default()
            }));
            sec.dirty.mark();
            Ok(())
        }
        Op::AppendRichTable { section, rows } => {
            let text_w = section_text_width(doc, *section)?;
            let mut table = build_rich_table(doc, rows, None, text_w)?;
            table.holder_para_shape = Some(holder_para_shape(doc));
            table.in_host_line = true;
            let sec = section_mut(doc, *section)?;
            sec.blocks.push(Block::Table(table));
            sec.dirty.mark();
            Ok(())
        }
        Op::SetPageLayout { section, orientation, margins_mm } => {
            let sec = section_mut(doc, *section)?;
            let mut page = sec.page;
            if let Some(o) = orientation {
                // A4: portrait 210×297mm, landscape swaps width/height (the real page-shape driver).
                const A4_W: i32 = 59528;
                const A4_H: i32 = 84188;
                if o.eq_ignore_ascii_case("landscape") {
                    page.landscape = true;
                    page.width = A4_H;
                    page.height = A4_W;
                } else {
                    page.landscape = false;
                    page.width = A4_W;
                    page.height = A4_H;
                }
            }
            if let Some(m) = margins_mm {
                let mm = |v: f32| (v * 7200.0 / 25.4).round() as i32; // mm → HWPUNIT
                page.margin_left = mm(m.left);
                page.margin_right = mm(m.right);
                page.margin_top = mm(m.top);
                page.margin_bottom = mm(m.bottom);
            }
            // #645 — the body width may have changed, and with it every table's cell widths.
            if page.width != sec.page.width
                || page.margin_left != sec.page.margin_left
                || page.margin_right != sec.page.margin_right
            {
                flag_tables_reflowed(&mut sec.blocks);
            }
            sec.page = page;
            sec.page_edited = true;
            sec.dirty.mark();
            Ok(())
        }
        Op::SetCharPr { range, shape } => {
            // IN-PLACE edit (#003-full): apply `shape` to every run of each addressed top-level
            // paragraph (paragraph-granular), re-formatting EXISTING content. Refuses paragraphs
            // that aren't re-emittable (structural children) so no edit is silently lost.
            let idx = intern_char_shape(doc, shape.clone());
            edit_paras_in_range(doc, range.start.0, range.end.0, true, |p| {
                for run in &mut p.runs {
                    run.char_shape = idx;
                }
            })
        }
        Op::InsertText { at, text } => {
            // IN-PLACE text insert (#003-full) at a char-offset Caret inside one simple paragraph.
            let clean = sanitize_text(text);
            with_simple_para(doc, at.node, |p| {
                if p.runs.is_empty() {
                    p.runs.push(Run { content: vec![Inline::Text(String::new())], ..Default::default() });
                }
                let (ri, boff) = resolve_caret(p, at.offset)?;
                if clean.is_empty() {
                    return Ok(false); // nothing to insert (empty or fully-sanitized) → no dirty
                }
                let s = run_text(&p.runs[ri]);
                p.runs[ri].content = vec![Inline::Text(format!("{}{clean}{}", &s[..boff], &s[boff..]))];
                Ok(true)
            })
        }
        Op::DeleteRange { start, end } => {
            // IN-PLACE delete (#003-full) of a char span within one simple paragraph.
            if start.node != end.node {
                return Err(Error::Other("DeleteRange must stay within one paragraph".into()));
            }
            if start.offset > end.offset {
                return Err(Error::Other(format!(
                    "DeleteRange: start {} after end {}",
                    start.offset, end.offset
                )));
            }
            if start.offset == end.offset {
                return Ok(()); // empty range, no-op
            }
            let (s_off, e_off) = (start.offset, end.offset);
            with_simple_para(doc, start.node, |p| {
                let (ri0, b0) = resolve_caret(p, s_off)?;
                let (ri1, b1) = resolve_caret(p, e_off)?;
                delete_run_range(&mut p.runs, ri0, b0, ri1, b1);
                Ok(true)
            })
        }
        Op::SetRunCharPr { para, start, end, shape } => {
            // RUN-LEVEL edit (#003-full): re-format only chars [start, end) of one paragraph by
            // splitting runs at those boundaries. Char offsets (not bytes) keep Korean intact.
            if start > end {
                return Err(Error::Other(format!("SetRunCharPr: start {start} > end {end}")));
            }
            if start == end {
                return Ok(()); // empty selection: no-op, no dirty
            }
            let idx = intern_char_shape(doc, shape.clone());
            let (start, end) = (*start, *end);
            with_simple_para(doc, *para, |p| {
                let total: usize = p.runs.iter().map(run_char_len).sum();
                let end = end.min(total);
                if start >= end {
                    return Ok(false); // selection past text end → nothing to format
                }
                let (lo, hi) = split_runs_for_range(&mut p.runs, start, end)?;
                for r in &mut p.runs[lo..hi] {
                    r.char_shape = idx;
                }
                Ok(lo < hi)
            })
        }
        Op::SetParaPr { range, shape } => {
            // IN-PLACE paragraph-shape edit (#003-full): re-point each addressed paragraph at a
            // synthesized paraPr (alignment/spacing/indent). The serializer patches paraPrIDRef in
            // the kept-verbatim `<hp:p …>` open tag.
            let idx = intern_para_shape(doc, shape.clone());
            // Open-tag-only edit (paraPrIDRef): byte-safe on structural paragraphs too.
            edit_paras_in_range(doc, range.start.0, range.end.0, false, |p| p.para_shape = idx)
        }
        Op::ApplyStyle { range, style } => {
            // IN-PLACE named-style application (#003-full): set the paragraph's requested style
            // name; the serializer resolves it to a styleIDRef (+ the style's paraPr) on export.
            let name = style.trim();
            if name.is_empty() {
                return Err(Error::Other("ApplyStyle needs a non-empty style name".into()));
            }
            let name = name.to_string();
            // Open-tag-only edit (styleIDRef + the style's paraPrIDRef): byte-safe on structural paras.
            edit_paras_in_range(doc, range.start.0, range.end.0, false, |p| {
                p.style_name = Some(name.clone());
            })
        }
        Op::SetParagraphShape { section, block, patch } => {
            check_shape_patch(patch)?;
            let cur = para_shape_of(doc, *section, *block, "SetParagraphShape")?;
            check_tick_box(doc, cur, patch)?;
            let idx = patched_para_shape(doc, cur, patch);
            let sec = section_mut(doc, *section)?;
            if let Some(Block::Paragraph(p)) = sec.blocks.get_mut(*block) {
                // An untouched paragraph: record that only its open tag changes, so export keeps the
                // body byte-verbatim. Already dirty: keep whatever an earlier edit recorded (a body
                // edit leaves `None` → rebuild; an earlier shape edit keeps its fingerprint).
                if !p.dirty.is_dirty() {
                    let fp = p.runs_fingerprint();
                    if let Some(src) = p.source.as_mut() {
                        src.shape_edit_runs = Some(fp);
                    }
                }
                p.para_shape = idx;
                p.dirty.mark();
            }
            if patch.align.is_some() || patch.line_spacing_pct.is_some() {
                host_line_edited(&mut sec.blocks, *block);
            }
            sec.dirty.mark();
            Ok(())
        }
        Op::SetTableProps { section, index, path, props } => {
            if props.is_empty() {
                return Err(Error::Other(
                    "invalid intent: SetTableProps needs at least one field to change".into(),
                ));
            }
            let path = path.as_deref().unwrap_or(&[]);
            let table_meta = {
                let t = table_at_mut(doc, *section, path, *index, "SetTableProps")?;
                t.props_override = t.props_override.overlay(props);
                // #643 — the host-line gap is Hangul's for a table in its line; reopened as a floating
                // table it is gone (the parser keeps it only for `treatAsChar="1"`).
                if props.treat_as_char == Some(false) {
                    t.source_anchor_spacing_after = 0;
                    // #647 — 다시 열면 파서가 이 표를 호스트 줄 밖으로 읽는다: 줄 간격 셈 · 나란히 놓기도 같이 끈다.
                    t.in_host_line = false;
                    t.host_line_stored = false;
                    t.shares_host_line = false;
                    t.host_line_lead.clear();
                } else if props.treat_as_char == Some(true) {
                    // 글자처럼 취급(`treatAsChar="1"`)으로 바꾸면 다시 열 때 `para_anchor_vert_offset`이
                    // 비므로 메모리에서도 즉시 비운다(본문 · 중첩 표 공통).
                    t.para_anchor_vert_offset = None;
                }
                (t.src_span, t.float_placement.is_some())
            };
            // `treatAsChar="0"`으로 바꾸면 저장될 HWPX를 다시 열었을 때의 `para_anchor_vert_offset` 규칙과
            // 같은 값으로 맞춘다(원본 XML이 `TOP_AND_BOTTOM` + `vertRelTo="PARA"`이면 원래 `vertOffset`,
            // 합성 표는 writer 기본값 `0`, 떠 있는 표나 다른 wrap/relTo이면 `None`).
            if props.treat_as_char == Some(false) {
                let restored = saved_para_anchor_vert_offset(
                    doc.sections
                        .get(*section)
                        .and_then(|s| s.provenance.raw.as_deref()),
                    table_meta.0,
                    table_meta.1,
                );
                let t = table_at_mut(doc, *section, path, *index, "SetTableProps")?;
                t.para_anchor_vert_offset = restored;
            }
            // 글자처럼 취급을 켜면 다시 열 때 파서가 이 표를 호스트 줄에 실린 표(저장 줄 없음)로 읽는다 — 메모리도 같게.
            if props.treat_as_char == Some(true) && path.is_empty() {
                if let Some(Block::Table(t)) = section_mut(doc, *section)?.blocks.get_mut(*index) {
                    // 이미 호스트 줄에 실린 표(저장 줄 · 저장 간격이 있는)는 그대로 둔다.
                    t.in_host_line = true;
                }
            }
            // #647 — 줄에서 빠진 표 바로 뒤 표는 더 이상 그 줄을 함께 쓰지 않는다(파서와 같은 판정).
            if props.treat_as_char == Some(false) && path.is_empty() {
                if let Some(Block::Table(next)) = section_mut(doc, *section)?.blocks.get_mut(*index + 1) {
                    next.shares_host_line = false;
                    next.host_line_lead.clear();
                }
            }
            // Export-only: the cells stay byte-verbatim; the writer patches the table's own attributes.
            section_mut(doc, *section)?.dirty.mark();
            Ok(())
        }
        Op::InsertParagraphAt { section, index, runs, para, para_like } => {
            if para_like.is_some() && !para.is_empty() {
                return Err(Error::Other(
                    "invalid intent: InsertParagraphAt takes `para` or `para_like`, not both".into(),
                ));
            }
            // #483 — resolve the reference against the PRE-insert document, before any mutation.
            let like = match para_like {
                Some(r) => Some(para_shape_of(doc, r.section, r.block, "InsertParagraphAt.para_like")?),
                None => None,
            };
            // 서식 상속 규칙 (빈 문단/합성 문단 채움): a `RunSpec`/`ParaSpec` that names NO formatting
            // used to synthesize `CharShape::default()` (height 0 → the typesetter's 10pt fallback) and
            // `ParaShape::default()` (indent 0). Inserted into a bulleted 개요 list — where the form's
            // own paragraphs are 12–14pt with a −6014 hanging indent — that renders as a SEPARATE,
            // VISIBLY SMALLER line hanging at the margin (the "불릿 채움이 이상한 크기·위치" report).
            // So an UNSTYLED insert now inherits the neighbouring body paragraph's char/para shape
            // ([`neighbour_shapes`]); an insert that DOES name formatting is untouched (explicit wins).
            let (nb_char, nb_para) = neighbour_shapes(doc, *section, *index);
            let interned: Vec<(usize, String)> = runs
                .iter()
                .map(|r| {
                    let spec = r.to_char_shape();
                    let cs = match nb_char {
                        Some(prev) if spec == CharShape::default() => prev,
                        _ => intern_char_shape(doc, spec),
                    };
                    (cs, r.text.clone())
                })
                .collect();
            let para_spec = para.to_para_shape();
            let para_shape = match (like, nb_para) {
                (Some(idx), _) => idx,
                (None, Some(prev)) if para_spec == ParaShape::default() && para.style.is_none() => prev,
                _ => intern_para_shape(doc, with_base_breaks(doc, para_spec)),
            };
            let style_name = para.style.clone().filter(|s| !s.trim().is_empty());
            let sec = section_mut(doc, *section)?;
            let at = block_insert_index(sec, *index)?;
            let para_runs = interned
                .into_iter()
                .map(|(char_shape, text)| Run { char_shape, content: vec![Inline::Text(text)], ..Default::default() })
                .collect();
            sec.blocks.insert(at, Block::Paragraph(Paragraph {
                runs: para_runs,
                para_shape,
                style_name,
                dirty: Dirty(true),
                ..Default::default()
            }));
            sec.dirty.mark();
            Ok(())
        }
        Op::InsertTableAt { section, index, rows, opts } => {
            let text_w = section_text_width(doc, *section)?;
            let at = block_insert_index(section_ref(doc, *section)?, *index)?;
            let body = body_cell_shapes(doc, *section, at);
            let table = inserted_table(doc, *section, at, rows, opts, body, text_w)?;
            let sec = section_mut(doc, *section)?;
            sec.blocks.insert(at, Block::Table(table));
            sec.dirty.mark();
            Ok(())
        }
        Op::InsertImageAt { section, index, bytes, kind, width, height } => {
            let at = block_insert_index(section_ref(doc, *section)?, *index)?;
            let body = body_cell_shapes(doc, *section, at);
            let picture = inserted_picture(doc, bytes, kind, *width, *height, body)?;
            let sec = section_mut(doc, *section)?;
            sec.blocks.insert(at, picture);
            sec.dirty.mark();
            Ok(())
        }
        Op::InsertTableInCell { section, path, index, rows, opts } => {
            const VERB: &str = "InsertTableInCell";
            let at = cell_insert_index(doc, *section, path, *index, VERB)?;
            let width = cell_inner_width(doc, *section, path)?;
            let body = cell_insert_shapes(doc, *section, path, at);
            let mut table = inserted_table(doc, *section, path[0].block, rows, opts, body, width)?;
            table.in_host_line = false; // a mark of top-level tables only
            let host = new_table_host(&table);
            insert_in_cell(doc, *section, path, at, vec![Block::Table(table), host], VERB)
        }
        Op::InsertImageInCell { section, path, index, bytes, kind, width, height } => {
            const VERB: &str = "InsertImageInCell";
            let at = cell_insert_index(doc, *section, path, *index, VERB)?;
            let body = cell_insert_shapes(doc, *section, path, at);
            let picture = inserted_picture(doc, bytes, kind, *width, *height, body)?;
            insert_in_cell(doc, *section, path, at, vec![picture], VERB)
        }
        Op::SetCellParagraphShape { section, path, para, patch } => {
            const VERB: &str = "SetParagraphShape";
            check_shape_patch(patch)?;
            let cell = resolve_cell(doc, *section, path)
                .ok_or_else(|| Error::Other(format!("{VERB}: cell path out of range")))?;
            let cur = match cell.blocks.get(*para) {
                Some(Block::Paragraph(p)) if p.cell_source.as_ref().is_some_and(|s| s.nested) => {
                    return Err(Error::Other(format!(
                        "invalid target: {VERB}: block {para} of the cell is text inside a text box or a caption"
                    )))
                }
                Some(Block::Paragraph(p)) => p.para_shape,
                Some(Block::Table(_)) => {
                    return Err(Error::Other(format!(
                        "invalid target: {VERB}: block {para} of the cell is not a paragraph"
                    )))
                }
                None => {
                    return Err(Error::Other(format!(
                        "{VERB}: block {para} out of range (cell has {} blocks)",
                        cell.blocks.len()
                    )))
                }
            };
            check_tick_box(doc, cur, patch)?;
            let idx = patched_para_shape(doc, cur, patch);
            let cell = resolve_cell_mut(doc, *section, path)
                .ok_or_else(|| Error::Other(format!("{VERB}: cell path out of range")))?;
            if let Some(Block::Paragraph(p)) = cell.blocks.get_mut(*para) {
                p.para_shape = idx;
                p.dirty.mark();
            }
            insert_in_cell(doc, *section, path, 0, Vec::new(), VERB)
        }
        Op::InsertChartAt { section, index, chart } => {
            // Validate + draw the chart to a ChartRef (empty bin_ref + precomputed SVG) BEFORE touching
            // the doc, so a bad spec (unknown type / empty data / ragged series) is an honest no-op error.
            let chart_ref = build_chart_ref(chart)?;
            let plain = intern_char_shape(doc, CharShape::default());
            let sec = section_mut(doc, *section)?;
            let at = block_insert_index(sec, *index)?;
            // A fresh paragraph anchoring the chart — the SAME object-paragraph shape a lifted
            // `Inline::Chart` uses (issue 062-7), so place_doc/NaiveLayout reserve its box in lockstep.
            sec.blocks.insert(at, Block::Paragraph(Paragraph {
                runs: vec![Run {
                    char_shape: plain,
                    content: vec![Inline::Chart(chart_ref)],
                    ..Default::default()
                }],
                dirty: Dirty(true),
                ..Default::default()
            }));
            sec.dirty.mark();
            Ok(())
        }
        Op::DeleteBlock { section, index } => {
            let sec = section_mut(doc, *section)?;
            if *index >= sec.blocks.len() {
                return Err(Error::Other(format!(
                    "DeleteBlock: block index {index} out of range (section has {} blocks)",
                    sec.blocks.len()
                )));
            }
            let removed = sec.blocks.remove(*index);
            // #342: the HWPX serializer patches the ORIGINAL section XML, so a removed source-backed
            // block must leave a tombstone or its bytes ride along verbatim (it came back on reopen).
            match &removed {
                Block::Paragraph(p) => {
                    if let Some(src) = &p.source {
                        sec.removed_spans.push(src.span);
                    }
                }
                Block::Table(t) => {
                    if let Some(span) = t.src_span {
                        // The host `<hp:p>` stays in the model as a zero-line anchor; the serializer
                        // drops it from the file too once it hosts nothing else (#342).
                        sec.removed_spans.push(span);
                    }
                }
            }
            sec.dirty.mark();
            Ok(())
        }
        Op::MoveImage { section, from, to, width, height } => {
            move_image(doc, *section, *from, *to, (*width, *height))
        }
        Op::SetPageNumber { section, number } => set_page_number(doc, *section, *number),
        Op::SetHeaderFooter { section, kind, apply, runs, align } => {
            set_header_footer(doc, *section, *kind, *apply, runs, *align)
        }
        Op::DeleteNestedBlock { section, path, index } => {
            delete_nested_block(doc, *section, path, *index)
        }
        Op::MoveBlock { section, from, to } => {
            let sec = section_mut(doc, *section)?;
            let len = sec.blocks.len();
            if *from >= len {
                return Err(Error::Other(format!(
                    "MoveBlock: from index {from} out of range (section has {len} blocks)"
                )));
            }
            // `to` addresses an insertion slot over the ORIGINAL list (0..=len): `to == len` appends.
            if *to > len {
                return Err(Error::Other(format!(
                    "MoveBlock: to index {to} out of range (section has {len} blocks)"
                )));
            }
            if from == to {
                return Ok(()); // no-op: don't churn dirty flags
            }
            let block = sec.blocks.remove(*from);
            // Removing `from` shifts every later block left by one, so a target past it rebases down.
            let dest = if *to > *from { *to - 1 } else { *to };
            sec.blocks.insert(dest, block);
            sec.dirty.mark();
            Ok(())
        }
        Op::SetImageSize { section, index, width, height } => {
            if *width <= 0 || *height <= 0 {
                return Err(Error::Other(format!(
                    "SetImageSize: width/height must be positive (got {width}×{height})"
                )));
            }
            let sec = section_mut(doc, *section)?;
            if !picture_size_is_saved(sec, *index) {
                return Err(Error::Other(format!(
                    "invalid target: SetImageSize: the picture of block {index} is part of a grouped object, whose \
                     size cannot be changed picture by picture"
                )));
            }
            let block = sec.blocks.get_mut(*index).ok_or_else(|| {
                Error::Other(format!("SetImageSize: block index {index} out of range"))
            })?;
            let Block::Paragraph(p) = block else {
                return Err(Error::Other(format!("SetImageSize: block {index} is not a paragraph")));
            };
            // Resize the FIRST image inline of the paragraph (matches place_doc, which anchors the
            // paragraph's image as the PlacedImage the overlay was drawn over).
            let img = p
                .runs
                .iter_mut()
                .flat_map(|r| r.content.iter_mut())
                .find_map(|i| if let Inline::Image(img) = i { Some(img) } else { None })
                .ok_or_else(|| Error::Other(format!("SetImageSize: block {index} has no image")))?;
            img.width = *width;
            img.height = *height;
            p.dirty.mark();
            sec.dirty.mark();
            Ok(())
        }
        Op::SetTableCellShade { section, index, sel, shade } => {
            let color = match shade {
                Some(s) => Some(Color::from_hex(s).ok_or_else(|| {
                    Error::Other(format!("SetTableCellShade: bad shade color {s:?} (want #RRGGBB)"))
                })?),
                None => None,
            };
            let sec = section_mut(doc, *section)?;
            let block = sec.blocks.get_mut(*index).ok_or_else(|| {
                Error::Other(format!("SetTableCellShade: block index {index} out of range"))
            })?;
            let Block::Table(t) = block else {
                return Err(Error::Other(format!("SetTableCellShade: block {index} is not a table")));
            };
            let t = t.edit_target_mut(); // a 1×1 frame wrapper (자가진단표) → edit the inner table
            let mut hit = 0usize;
            for cell in &mut t.cells {
                if !cell.active {
                    continue;
                }
                let (r0, c0) = (cell.row, cell.col);
                let (r1, c1) = (r0 + cell.row_span.max(1), c0 + cell.col_span.max(1));
                let pick = match *sel {
                    CellSel::Col(c) => c0 <= c && c < c1,
                    CellSel::Row(r) => r0 <= r && r < r1,
                    CellSel::Cell(r, c) => r0 == r && c0 == c,
                    // Span-overlap test against the (normalized) selection rectangle.
                    CellSel::Rect { r0: rr0, c0: cc0, r1: rr1, c1: cc1 } => {
                        r0 <= rr1 && rr0 < r1 && c0 <= cc1 && cc0 < c1
                    }
                    CellSel::All => true,
                };
                if pick {
                    cell.shade_color = color;
                    cell.dirty.mark();
                    hit += 1;
                }
            }
            if hit == 0 {
                return Err(Error::Other("SetTableCellShade: selector matched no cells".into()));
            }
            t.dirty.mark();
            sec.dirty.mark();
            Ok(())
        }
        Op::SetTableCell { section, index, row, col, runs } => {
            // The flat quad is the LENGTH-1 fast case of the descending CellPath (issue 064 Tier-2):
            // top-level table block `index`, leaf cell `(row, col)`. Delegates to the shared rebuild so
            // a non-nested edit is byte-identical to before (gate cells untouched).
            set_cell_runs_by_path(
                doc,
                *section,
                &[CellStep { block: *index, row: *row, col: *col }],
                runs,
            )
        }
        Op::SetTableCellPath { section, path, runs } => {
            // The nested-table twin (issue 064 Tier-2): walk `path` to the LEAF cell and rebuild it with
            // the SAME non-destructive logic as SetTableCell (a length-1 path is identical to it).
            set_cell_runs_by_path(doc, *section, path, runs)
        }
        Op::UnwrapCellFields { section, path, kinds } => {
            let cell = resolve_cell_mut(doc, *section, path).ok_or_else(|| {
                Error::Other(format!(
                    "invalid target: UnwrapCellFields: no active cell at path {path:?}"
                ))
            })?;
            if cell_text::unwrap_fields(cell, kinds) {
                section_mut(doc, *section)?.dirty.mark();
            }
            Ok(())
        }
        Op::ReplaceCellText { section, path, para, start, len, text } => {
            let (p, from) = resolve_cell_mut(doc, *section, path)
                .and_then(|cell| cell_text::line_in_mut(cell, *para))
                .ok_or_else(|| {
                    Error::Other(format!(
                        "invalid target: ReplaceCellText: no line {para} in a cell at path {path:?}"
                    ))
                })?;
            cell_text::replace_text(p, from + start, *len, &sanitize_text(text))?;
            section_mut(doc, *section)?.dirty.mark();
            Ok(())
        }
        Op::TableInsertRows { section, index, at, rows } => {
            if rows.is_empty() {
                return Err(Error::Other("TableInsertRows: no rows to insert".into()));
            }
            // Build the new cells (interning shades/shapes) BEFORE the mutable table borrow.
            let text_w = section_text_width(doc, *section)?;
            let mut new_cells = build_rich_table(doc, rows, None, text_w)?.cells;
            borrow_row_look(doc, *section, *index, at.saturating_sub(1), &mut new_cells);
            let n = rows.len();
            let at = *at;
            let sec = section_mut(doc, *section)?;
            let block = sec.blocks.get_mut(*index).ok_or_else(|| {
                Error::Other(format!("TableInsertRows: block index {index} out of range"))
            })?;
            let Block::Table(t) = block else {
                return Err(Error::Other(format!("TableInsertRows: block {index} is not a table")));
            };
            let t = t.edit_target_mut(); // a 1×1 frame wrapper (자가진단표) → edit the inner table
            if at > t.rows {
                return Err(Error::Other(format!(
                    "TableInsertRows: row {at} out of range (table has {} rows)",
                    t.rows
                )));
            }
            // #457 — the template row (the row above; row 0 at the top) lends each new cell the look
            // of the cell over it ([`borrow_row_look`]) and its height slot. Read on the PRE-edit grid.
            let tpl = at.saturating_sub(1);
            let row_h = row_slot(t, tpl);
            let grow = row_h * n as i64;
            // Shift every existing cell at or below the insertion row down by N; a vertical merge
            // CROSSING the insertion row extends over the new rows (it used to keep its span and
            // overlap them).
            let mut under_merge = vec![false; t.cols];
            for c in &mut t.cells {
                if c.row >= at {
                    c.row += n; // a move — re-addressed on export (no dirty mark, #457)
                } else if c.active && at < c.row + c.row_span.max(1) {
                    c.row_span = c.row_span.max(1) + n;
                    c.height_delta += grow;
                    for slot in under_merge.iter_mut().skip(c.col).take(c.col_span.max(1)) {
                        *slot = true;
                    }
                }
            }
            // Rebase the freshly-built rows (which start at row 0) to begin at `at`, then add them —
            // except a spec cell that would sit under an extended merge.
            for mut c in new_cells {
                let cols = c.col..c.col + c.col_span.max(1);
                if cols.clone().any(|k| under_merge.get(k).copied().unwrap_or(false)) {
                    continue;
                }
                c.row += at;
                t.cells.push(c);
            }
            // In grid order, as the file lists them (and a reopened document draws them).
            t.cells.sort_by_key(|c| (c.row, c.col));
            insert_height_slots(t, at, tpl, n);
            t.rows += n;
            t.height_delta += grow;
            t.structure_edited = true;
            t.dirty.mark();
            sec.dirty.mark();
            Ok(())
        }
        Op::TableAppendEmptyRow { section, index } => {
            let sec = section_mut(doc, *section)?;
            let block = sec.blocks.get_mut(*index).ok_or_else(|| {
                Error::Other(format!("TableAppendEmptyRow: block index {index} out of range"))
            })?;
            let Block::Table(t) = block else {
                return Err(Error::Other(format!("TableAppendEmptyRow: block {index} is not a table")));
            };
            let t = t.edit_target_mut(); // a 1×1 frame wrapper (자가진단표) → edit the inner table
            let at = t.rows;
            table_insert_empty_rows(t, at, 1, "TableAppendEmptyRow")?;
            sec.dirty.mark();
            Ok(())
        }
        Op::TableDeleteRows { section, index, path, at, count } => {
            with_table_at(doc, *section, path, *index, "TableDeleteRows", |t| {
                table_delete_rows(t, *at, *count)
            })
        }
        Op::TableInsertCols { section, index, path, at, count } => {
            with_table_at(doc, *section, path, *index, "TableInsertCols", |t| {
                table_insert_cols(t, *at, *count)
            })
        }
        Op::TableMergeCells {section,index,r0,c0,r1,c1} => {
            with_table_at(doc,*section,&[],*index,"TableMergeCells",|t| {
                spans::merge(t,*r0,*c0,*r1,*c1)
            })
        }
        Op::TableSplitCell {section,index,row,col} => {
            with_table_at(doc,*section,&[],*index,"TableSplitCell",|t| {
                spans::split(t,*row,*col)
            })
        }
        Op::TableDeleteCols { section, index, path, at, count } => {
            with_table_at(doc, *section, path, *index, "TableDeleteCols", |t| {
                table_delete_cols(t, *at, *count)
            })
        }
        Op::SetParagraphText { section, block, text } => {
            // (b) 이웃 문단 rung of the 서식 상속 규칙 — used ONLY when the paragraph itself carries no
            // usable size (a SYNTHESIZED paragraph whose runs are the height-0 default). A paragraph
            // that has its own char shape keeps it: that is what Hancom does when you type into an
            // existing (even empty) line, and it is what the 원 양식's 불릿 문단 needs. Resolved on an
            // IMMUTABLE read, before the `section_mut` borrow below.
            let inherited: Option<usize> = {
                let own = doc
                    .sections
                    .get(*section)
                    .and_then(|s| s.blocks.get(*block))
                    .and_then(|b| match b {
                        Block::Paragraph(p) => editable_run_window(p)
                            .ok()
                            .and_then(|(lo, _)| p.runs.get(lo))
                            .map(|r| r.char_shape),
                        _ => None,
                    });
                let usable = own.is_some_and(|i| {
                    doc.char_shapes.get(i).is_some_and(|s| s.height > 0)
                });
                if usable {
                    None
                } else {
                    neighbour_shapes(doc, *section, *block).0
                }
            };
            let sec = section_mut(doc, *section)?;
            let blk = sec.blocks.get_mut(*block).ok_or_else(|| {
                Error::Other(format!("SetParagraphText: block {block} out of range"))
            })?;
            let Block::Paragraph(p) = blk else {
                return Err(Error::Other(format!("SetParagraphText: block {block} is not a paragraph")));
            };
            // Refuse a paragraph we could not splice back without flattening rich content — the UI
            // surfaces this and falls back to chat (공용 가드: `editable_run_window`). A structural
            // paragraph (섹션 첫 문단의 secPr 호스트 등) edits only inside its text zone (W4.2).
            if p.source.as_ref().is_some_and(ParaSource::edits_around_elements) {
                let own = p.runs.iter().find(|r| run_char_len(r) > 0).map_or(0, |r| r.char_shape);
                let shape = inherited.unwrap_or(own);
                cell_text::rewrite_body(p, vec![(shape, text.clone())], shape)
                    .map_err(|e| beside_element("SetParagraphText", &e))?;
                sec.dirty.mark();
                return Ok(());
            }
            let (lo, hi) = editable_run_window(p)?;
            // Preserve the window's first run char shape + the paragraph's para shape (color/italic/alignment).
            let cs = inherited.unwrap_or_else(|| p.runs.get(lo).map(|r| r.char_shape).unwrap_or(0));
            let new = vec![Run { char_shape: cs, content: vec![Inline::Text(text.clone())], ..Default::default() }];
            splice_text_window(p, lo, hi, new);
            p.dirty.mark();
            host_line_edited(&mut sec.blocks, *block);
            sec.dirty.mark();
            Ok(())
        }
        Op::SetParagraphRuns { section, block, runs } => {
            // The WYSIWYG commit: replace a paragraph's TEXT with STYLED runs (per-run shapes), keeping
            // its source/para_shape/id. A simple paragraph replaces every run; a structural one replaces
            // only its text zone (W4.2). Intern shapes first (mutable doc), then rebuild.
            //
            // #481 — every run DERIVES its shape from the text it replaces (`RunSpec::derive_char_shape`):
            // a field the spec leaves out keeps the base run's value, so "크기만" / "굵게만" no longer
            // resets bold / size / font to the document default — and the value is concrete in memory,
            // the same one the file gets (the serializer clones the base's own charPr). Base: the text
            // zone's first run that shows text at a real size; else the 서식 상속 규칙 — (a) the zone's
            // first run when it carries a real size, else (b) the nearest text-bearing neighbour (a
            // SYNTHESIZED paragraph's height-0 default would otherwise commit at the typesetter's 10pt
            // fallback amid 12–14pt body text). Text color is black unless given, so an AI paragraph
            // fill doesn't inherit blue/red example-text color.
            let base_idx: Option<usize> = doc
                .sections
                .get(*section)
                .and_then(|s| s.blocks.get(*block))
                .and_then(|b| match b {
                    Block::Paragraph(p) => {
                        // The text zone (W4.2) — for a structural paragraph run 0 is the secPr/object
                        // host, whose charPr says nothing about the visible text.
                        let (lo, hi) = editable_run_window(p).unwrap_or((0, p.runs.len()));
                        let own_idx = p.runs.get(lo).map(|r| r.char_shape);
                        let sized = |i: &usize| doc.char_shapes.get(*i).is_some_and(|s| s.height > 0);
                        first_text_run_shape(doc, p.runs.get(lo..hi).unwrap_or(&[]))
                            .or_else(|| own_idx.filter(sized))
                            .or_else(|| neighbour_shapes(doc, *section, *block).0)
                            .or(own_idx)
                    }
                    _ => None,
                });
            let (base, root) = derivation_base(doc, base_idx);
            let interned: Vec<(usize, String)> = runs
                .iter()
                .map(|r| {
                    let shape = r.derive_char_shape(&base);
                    (intern_derived_char_shape(doc, shape, root), r.text.clone())
                })
                .collect();
            // An empty `runs` clears the zone to ONE empty run in the base's neutral shape.
            let empty_shape = interned.is_empty().then(|| {
                intern_derived_char_shape(doc, RunSpec::default().derive_char_shape(&base), root)
            });
            let sec = section_mut(doc, *section)?;
            let blk = sec.blocks.get_mut(*block).ok_or_else(|| {
                Error::Other(format!("SetParagraphRuns: block {block} out of range"))
            })?;
            let Block::Paragraph(p) = blk else {
                return Err(Error::Other(format!("SetParagraphRuns: block {block} is not a paragraph")));
            };
            if p.source.as_ref().is_some_and(ParaSource::edits_around_elements) {
                let blank = empty_shape.or(interned.first().map(|(cs, _)| *cs)).unwrap_or(0);
                cell_text::rewrite_body(p, interned, blank)
                    .map_err(|e| beside_element("SetParagraphRuns", &e))?;
                sec.dirty.mark();
                return Ok(());
            }
            let (lo, hi) = editable_run_window(p)?;
            let new = match empty_shape {
                Some(cs) => vec![Run { char_shape: cs, content: vec![Inline::Text(String::new())], ..Default::default() }],
                None => interned
                    .into_iter()
                    .map(|(cs, text)| Run { char_shape: cs, content: vec![Inline::Text(text)], ..Default::default() })
                    .collect(),
            };
            splice_text_window(p, lo, hi, new);
            p.dirty.mark();
            host_line_edited(&mut sec.blocks, *block);
            sec.dirty.mark();
            Ok(())
        }
        Op::SplitParagraph { section, block, at } => {
            // 캐럿의 Enter. 머리 문단은 **자기 정체성을 그대로** 두고(NodeId·source 스팬·para_shape),
            // 꼬리만 떼어 새 문단으로 만든다 — 그래야 편집되지 않은 앞부분이 바이트 보존 경로를 유지한다.
            let sec = section_mut(doc, *section)?;
            let blk = sec.blocks.get_mut(*block).ok_or_else(|| {
                Error::Other(format!("SplitParagraph: block {block} out of range"))
            })?;
            let Block::Paragraph(p) = blk else {
                return Err(Error::Other(format!(
                    "SplitParagraph: block {block} is not a paragraph"
                )));
            };
            if p.is_table_anchor {
                return Err(Error::Other(
                    "SplitParagraph: 표 앵커 문단은 나눌 수 없습니다".into(),
                ));
            }
            let around = !is_simple_para(p) && holds_elements(p);
            if !around {
                ensure_simple_para(p)?;
            }
            let (ri, byte) = resolve_caret(p, *at)?;
            // 자른 자리의 런을 두 쪽으로: 양쪽 모두(빈 쪽이라도) 남겨 두면 각 문단 끝/시작에서 이어 치는
            // 글자가 그 런의 스타일을 그대로 물려받는다(delete_run_range 의 경계런 보존과 같은 규율).
            let mut tail: Vec<Run> = Vec::new();
            if around {
                tail = cell_text::split_body(p, *at).map_err(|e| {
                    Error::Other(format!("invalid target: SplitParagraph: <{e}> stands after the split"))
                })?;
            } else {
                if p.runs.is_empty() {
                    p.runs.push(Run::default());
                }
                let full = run_text(&p.runs[ri]);
                let mut tail_first = p.runs[ri].clone();
                p.runs[ri].content = vec![Inline::Text(full[..byte].to_string())];
                tail_first.content = vec![Inline::Text(full[byte..].to_string())];
                tail.push(tail_first);
                tail.extend(p.runs.drain(ri + 1..));
            }
            let new_para = Paragraph {
                id: None, // NodeId 복제 금지 — 문서 내 유일해야 한다(find/앵커가 깨진다)
                para_shape: p.para_shape,
                para_ref: p.para_ref.clone(),
                page_break_before: false, // 쪽나눔은 원 문단 **시작**의 속성 — 꼬리는 이어서 흐른다
                is_table_anchor: false,
                style_name: p.style_name.clone(),
                runs: tail,
                source: None, // 합성 문단(바이트 스팬 없음) — InsertParagraphAt 와 같은 취급
                dirty: Dirty(true),
                ..Default::default()
            };
            p.dirty.mark();
            sec.blocks.insert(*block + 1, Block::Paragraph(new_para));
            sec.dirty.mark();
            Ok(())
        }
        Op::MergeParagraph { section, block } => {
            // 캐럿의 문단-첫머리 Backspace. SplitParagraph 의 역연산이라 split→merge 는 텍스트가 원상복구된다.
            if *block == 0 {
                return Err(Error::Other(
                    "MergeParagraph: block 0 has no previous paragraph".into(),
                ));
            }
            let sec = section_mut(doc, *section)?;
            if *block >= sec.blocks.len() {
                return Err(Error::Other(format!(
                    "MergeParagraph: block {block} out of range (section has {} blocks)",
                    sec.blocks.len()
                )));
            }
            // 없어지는 문단은 "단순 본문 문단"이어야 한다. 남는 문단은 글 구간만 열려 있어도 된다(#703 — 구역의 첫
            // 문단은 `<hp:secPr>` 를 품어 단순 문단이 아니다): 글을 그 구간 끝에 붙이고 구조 런은 그대로 둔다.
            // 표/그림 블록이나 표 앵커와의 병합은 의미가 없다.
            if let [Block::Paragraph(prev), Block::Paragraph(next)] = &sec.blocks[*block - 1..=*block] {
                let anchor = prev.is_table_anchor || next.is_table_anchor;
                let open = |p: &Paragraph| is_simple_para(p) || holds_elements(p);
                let carried = holds_elements(next) || prev.source.as_ref().is_some_and(ParaSource::edits_around_elements);
                // A new paragraph has no bytes of its own to write `next`'s elements among.
                if !anchor && carried && open(prev) && open(next) && prev.source.is_some() {
                    let Block::Paragraph(next) = sec.blocks.remove(*block) else { unreachable!("검사됨") };
                    let Block::Paragraph(prev) = &mut sec.blocks[*block - 1] else { unreachable!("검사됨") };
                    cell_text::join_body(prev, &next);
                    prev.page_number_marks.extend(next.page_number_marks);
                    sec.removed_spans.extend(next.source.map(|s| s.span));
                    sec.dirty.mark();
                    return Ok(());
                }
            }
            for idx in [*block - 1, *block] {
                let Block::Paragraph(p) = &sec.blocks[idx] else {
                    return Err(Error::Other(format!(
                        "MergeParagraph: block {idx} is not a paragraph"
                    )));
                };
                if idx == *block {
                    ensure_simple_para(p)?;
                } else {
                    let (_, hi) = editable_run_window(p)?;
                    if p.runs[hi..].iter().any(|r| !r.content.is_empty()) {
                        return Err(Error::Other(
                            "MergeParagraph: 앞 문단의 글 뒤에 그림 · 필드가 있어 합칠 수 없습니다".into(),
                        ));
                    }
                }
                if p.is_table_anchor {
                    return Err(Error::Other(
                        "MergeParagraph: 표 앵커 문단과는 병합할 수 없습니다".into(),
                    ));
                }
            }
            // 쪽 번호 표지도 글과 함께 옮긴다 — 병합으로 제어가 사라지지 않게.
            let (moved, moved_marks) = match &mut sec.blocks[*block] {
                Block::Paragraph(p) => (
                    std::mem::take(&mut p.runs),
                    std::mem::take(&mut p.page_number_marks),
                ),
                _ => unreachable!("검사됨"),
            };
            // The HWPX serializer patches the ORIGINAL section XML: the merged-away paragraph must leave
            // a tombstone exactly like `DeleteBlock` (#342), or its source bytes ride along verbatim —
            // on reopen it came back as a duplicate and every later paragraph shifted by one.
            if let Block::Paragraph(p) = sec.blocks.remove(*block) {
                if let Some(src) = &p.source {
                    sec.removed_spans.push(src.span);
                }
            }
            let Block::Paragraph(prev) = &mut sec.blocks[*block - 1] else {
                unreachable!("검사됨")
            };
            let (lo, hi) = editable_run_window(prev)?;
            let mut text = prev.runs[lo..hi].to_vec();
            text.extend(moved);
            prev.page_number_marks.extend(moved_marks);
            // 빈 런은 내용이 없으니 정리한다(앞 문단이 빈 문단이었던 흔한 경우) — 단, 전부 비면 한 개는 남겨
            // 문단이 런 0개가 되지 않게 한다(직렬화/조판이 첫 런의 char_shape 을 읽는다).
            if text.iter().any(|r| run_char_len(r) > 0) {
                text.retain(|r| run_char_len(r) > 0);
            } else {
                text.truncate(1);
            }
            splice_text_window(prev, lo, hi, text);
            prev.dirty.mark();
            sec.dirty.mark();
            Ok(())
        }
        Op::SetTableColWidths { section, index, widths } => {
            let text_width = section_text_width(doc, *section)?;
            let sec = section_mut(doc, *section)?;
            let block = sec.blocks.get_mut(*index).ok_or_else(|| {
                Error::Other(format!("SetTableColWidths: block index {index} out of range"))
            })?;
            let Block::Table(t) = block else {
                return Err(Error::Other(format!("SetTableColWidths: block {index} is not a table")));
            };
            let t = t.edit_target_mut(); // a 1×1 frame wrapper (자가진단표) → edit the inner table
            if widths.len() != t.cols {
                return Err(Error::Other(format!(
                    "SetTableColWidths: expected {} widths, got {}", t.cols, widths.len()
                )));
            }
            if widths.iter().any(|&w| w <= 0) {
                return Err(Error::Other("SetTableColWidths: widths must be positive".into()));
            }
            // The numbers are proportions: the table keeps the width it has. Stored as they came, they were saved as the
            // widths themselves — 3.5 mm for a whole table.
            let ratios: Vec<f64> = widths.iter().map(|&w| f64::from(w)).collect();
            t.col_widths =
                scale_col_widths(&ratios, t.cols, t.own_width().unwrap_or(text_width))?;
            t.geometry_edited = true;
            t.col_widths_edited = true; // #537: lines wrap at the column width — stored lines go stale
            t.dirty.mark();
            sec.dirty.mark();
            Ok(())
        }
        Op::SetTableRowHeights { section, index, heights } => {
            let sec = section_mut(doc, *section)?;
            let block = sec.blocks.get_mut(*index).ok_or_else(|| {
                Error::Other(format!("SetTableRowHeights: block index {index} out of range"))
            })?;
            let Block::Table(t) = block else {
                return Err(Error::Other(format!("SetTableRowHeights: block {index} is not a table")));
            };
            let t = t.edit_target_mut(); // a 1×1 frame wrapper (자가진단표) → edit the inner table
            if heights.len() != t.rows {
                return Err(Error::Other(format!(
                    "SetTableRowHeights: expected {} heights, got {}", t.rows, heights.len()
                )));
            }
            if heights.iter().any(|&h| h < 0) {
                return Err(Error::Other("SetTableRowHeights: heights must be non-negative".into()));
            }
            t.row_heights = heights.clone();
            t.geometry_edited = true;
            t.row_heights_edited = true; // #613: pins a fixed-height table even after a width edit
            t.dirty.mark();
            sec.dirty.mark();
            Ok(())
        }
        Op::SetCharFmt { section, block, cell, bold, italic, size_pt, font } => {
            if bold.is_none() && italic.is_none() && size_pt.is_none() && font.is_none() {
                return Err(Error::Other("SetCharFmt: no attribute specified (bold/italic/size_pt/font)".into()));
            }
            if let Some(s) = size_pt {
                // NOT `*s <= 0.0`: NaN must also be rejected (partial_cmp returns None for it).
                if s.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater) {
                    return Err(Error::Other("SetCharFmt: size_pt must be > 0".into()));
                }
            }
            // 1) Collect the DISTINCT current char-shape indices of every run of the target paragraph(s)
            //    (immutable scan) — so we patch each distinct shape once and remap.
            let mut distinct: Vec<usize> = Vec::new();
            {
                let sec = doc.sections.get(*section).ok_or_else(|| Error::Other(format!("SetCharFmt: section {section} out of range")))?;
                let blk = sec.blocks.get(*block).ok_or_else(|| Error::Other(format!("SetCharFmt: block {block} out of range")))?;
                let paras = char_fmt_target_paras(blk, *cell)?;
                if paras.is_empty() {
                    return Err(Error::Other(
                        "이 대상은 서식 변경 대상이 아닙니다 (이미지/필드/복합 구조) — 채팅으로 편집하세요".into(),
                    ));
                }
                for p in paras {
                    for r in &p.runs {
                        if !distinct.contains(&r.char_shape) {
                            distinct.push(r.char_shape);
                        }
                    }
                }
            }
            // 2) Patch each distinct shape → a freshly interned index (mutates the shape pool),
            //    preserving every field this op doesn't touch.
            let mut remap: Vec<(usize, usize)> = Vec::with_capacity(distinct.len());
            for &old in &distinct {
                let mut sh = doc.char_shapes.get(old).cloned().unwrap_or_default();
                if let Some(b) = bold { sh.bold = *b; }
                if let Some(i) = italic { sh.italic = *i; }
                if let Some(s) = size_pt { sh.height = (*s * 100.0).round() as HwpUnit; }
                if let Some(f) = font {
                    let f = f.trim();
                    if f.is_empty() {
                        // "기본 글꼴로" — clear BOTH font_family AND the per-script `fonts` (which take
                        // precedence on export); leaving `fonts` would silently keep the old faces.
                        sh.font_family = None;
                        sh.fonts = Vec::new();
                    } else {
                        sh.font_family = Some(f.to_string());
                        sh.fonts = Vec::new(); // let font_family apply to all scripts (it loses to per-script `fonts`)
                    }
                }
                let root = char_shape_root(doc, old);
                let new = intern_derived_char_shape(doc, sh, root);
                remap.push((old, new));
            }
            // 3) Reassign the target runs (mutable scan).
            let sec = section_mut(doc, *section)?;
            let blk = sec.blocks.get_mut(*block).ok_or_else(|| Error::Other(format!("SetCharFmt: block {block} out of range")))?;
            for p in char_fmt_target_paras_mut(blk, *cell)? {
                for r in &mut p.runs {
                    if let Some(&(_, new)) = remap.iter().find(|(old, _)| *old == r.char_shape) {
                        r.char_shape = new;
                    }
                }
                p.dirty.mark();
            }
            sec.dirty.mark();
            Ok(())
        }
        Op::SetRunCharFmt { section, block, cell, start, end, bold, italic } => {
            if bold.is_none() && italic.is_none() {
                return Err(Error::Other("SetRunCharFmt: no attribute specified (bold/italic)".into()));
            }
            if start > end {
                return Err(Error::Other(format!("SetRunCharFmt: start {start} > end {end}")));
            }
            if start == end {
                return Ok(()); // empty selection — no-op
            }
            // Pass A (scoped &mut): resolve the FIRST formattable target paragraph (the inline editor edits
            // one paragraph's text), split its runs at [start, end), and collect the spanned runs' OLD
            // shape indices. The borrow is dropped before interning (which needs &mut doc).
            let (lo, hi, old_indices) = {
                let sec = section_mut(doc, *section)?;
                let blk = sec.blocks.get_mut(*block).ok_or_else(|| Error::Other(format!("SetRunCharFmt: block {block} out of range")))?;
                let Some(p) = char_fmt_target_paras_mut(blk, *cell)?.into_iter().next() else {
                    return Err(Error::Other(
                        "이 대상은 서식 변경 대상이 아닙니다 (이미지/필드/복합 구조) — 채팅으로 편집하세요".into(),
                    ));
                };
                let total: usize = p.runs.iter().map(run_char_len).sum();
                let end_c = (*end).min(total);
                if *start >= end_c {
                    return Ok(()); // selection past text end → nothing to format
                }
                let (lo, hi) = split_runs_for_range(&mut p.runs, *start, end_c)?;
                let mut idx: Vec<usize> = Vec::new();
                for r in &p.runs[lo..hi] {
                    if !idx.contains(&r.char_shape) {
                        idx.push(r.char_shape);
                    }
                }
                (lo, hi, idx)
            };
            // Pass B: patch each spanned shape (preserving every other attr) → interned remap.
            let mut remap: Vec<(usize, usize)> = Vec::with_capacity(old_indices.len());
            for old in old_indices {
                let mut sh = doc.char_shapes.get(old).cloned().unwrap_or_default();
                if let Some(b) = bold { sh.bold = *b; }
                if let Some(i) = italic { sh.italic = *i; }
                let root = char_shape_root(doc, old);
                let new = intern_derived_char_shape(doc, sh, root);
                remap.push((old, new));
            }
            // Pass C: reassign the spanned runs [lo, hi) (the split persisted, so indices still hold).
            let sec = section_mut(doc, *section)?;
            let blk = sec.blocks.get_mut(*block).ok_or_else(|| Error::Other(format!("SetRunCharFmt: block {block} out of range")))?;
            if let Some(p) = char_fmt_target_paras_mut(blk, *cell)?.into_iter().next() {
                let hi = hi.min(p.runs.len());
                for r in &mut p.runs[lo.min(hi)..hi] {
                    if let Some(&(_, new)) = remap.iter().find(|(old, _)| *old == r.char_shape) {
                        r.char_shape = new;
                    }
                }
                p.dirty.mark();
            }
            sec.dirty.mark();
            Ok(())
        }
        Op::SetCellRangeFmt { section, index, r0, c0, r1, c1, bold, italic, size_pt, font, color, align } => {
            if bold.is_none() && italic.is_none() && size_pt.is_none() && font.is_none() && color.is_none() && align.is_none() {
                return Err(Error::Other("SetCellRangeFmt: no attribute specified".into()));
            }
            if let Some(s) = size_pt {
                // NOT `*s <= 0.0`: NaN must also be rejected (partial_cmp returns None for it).
                if s.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater) {
                    return Err(Error::Other("SetCellRangeFmt: size_pt must be > 0".into()));
                }
            }
            let text_color = match color {
                Some(s) => Some(Color::from_hex(s).ok_or_else(|| {
                    Error::Other(format!("SetCellRangeFmt: bad color {s:?} (want #RRGGBB)"))
                })?),
                None => None,
            };
            let new_align = align.as_deref().map(|a| match a.to_ascii_lowercase().as_str() {
                "left" => HorizontalAlign::Left,
                "right" => HorizontalAlign::Right,
                "center" => HorizontalAlign::Center,
                "distribute" => HorizontalAlign::Distribute,
                "distribute_space" | "divide" => HorizontalAlign::DistributeSpace,
                _ => HorizontalAlign::Justify,
            });
            // Normalize the rectangle (caller should pass normalized, but be defensive).
            let (rlo, rhi) = (*r0.min(r1), *r0.max(r1));
            let (clo, chi) = (*c0.min(c1), *c0.max(c1));
            let has_char = bold.is_some() || italic.is_some() || size_pt.is_some() || font.is_some() || text_color.is_some();
            // A cell's span overlaps the (inclusive) selection rectangle.
            let in_range = |cell: &Cell| -> bool {
                let (cr0, cc0) = (cell.row, cell.col);
                let (cr1, cc1) = (cr0 + cell.row_span.max(1), cc0 + cell.col_span.max(1));
                cr0 <= rhi && rlo < cr1 && cc0 <= chi && clo < cc1
            };
            // Pass 1: collect the DISTINCT char-shape + para-shape indices across the targeted cells'
            // formattable paragraphs (immutable scan) — patch each distinct shape once, then remap.
            let mut distinct_cs: Vec<usize> = Vec::new();
            let mut distinct_ps: Vec<usize> = Vec::new();
            {
                let sec = doc.sections.get(*section).ok_or_else(|| Error::Other(format!("SetCellRangeFmt: section {section} out of range")))?;
                let blk = sec.blocks.get(*index).ok_or_else(|| Error::Other(format!("SetCellRangeFmt: block {index} out of range")))?;
                let Block::Table(t) = blk else {
                    return Err(Error::Other(format!("SetCellRangeFmt: block {index} is not a table")));
                };
                let t = t.edit_target();
                for cell in t.cells.iter().filter(|c| c.active && in_range(c)) {
                    for b in &cell.blocks {
                        if let Block::Paragraph(p) = b {
                            if !is_formattable_para(p) { continue; }
                            if new_align.is_some() && !distinct_ps.contains(&p.para_shape) {
                                distinct_ps.push(p.para_shape);
                            }
                            if has_char {
                                for run in &p.runs {
                                    if !distinct_cs.contains(&run.char_shape) {
                                        distinct_cs.push(run.char_shape);
                                    }
                                }
                            }
                        }
                    }
                }
            }
            // Pass 2: intern patched shapes (mutates the shape pools) → remap tables.
            let mut cs_remap: Vec<(usize, usize)> = Vec::with_capacity(distinct_cs.len());
            for &old in &distinct_cs {
                let mut sh = doc.char_shapes.get(old).cloned().unwrap_or_default();
                if let Some(b) = bold { sh.bold = *b; }
                if let Some(i) = italic { sh.italic = *i; }
                if let Some(s) = size_pt { sh.height = (*s * 100.0).round() as HwpUnit; }
                if let Some(c) = text_color { sh.text_color = c; }
                if let Some(f) = font {
                    let f = f.trim();
                    if f.is_empty() {
                        sh.font_family = None;
                    } else {
                        sh.font_family = Some(f.to_string());
                        sh.fonts = Vec::new();
                    }
                }
                let root = char_shape_root(doc, old);
                cs_remap.push((old, intern_derived_char_shape(doc, sh, root)));
            }
            let mut ps_remap: Vec<(usize, usize)> = Vec::with_capacity(distinct_ps.len());
            for &old in &distinct_ps {
                let mut sh = doc.para_shapes.get(old).cloned().unwrap_or_default();
                if let Some(a) = new_align { sh.align = a; }
                ps_remap.push((old, intern_para_shape(doc, sh)));
            }
            // Pass 3: reassign the targeted cells' paragraphs (mutable scan).
            let sec = section_mut(doc, *section)?;
            let blk = sec.blocks.get_mut(*index).ok_or_else(|| Error::Other(format!("SetCellRangeFmt: block {index} out of range")))?;
            let Block::Table(t) = blk else {
                return Err(Error::Other(format!("SetCellRangeFmt: block {index} is not a table")));
            };
            let t = t.edit_target_mut();
            let mut hit = 0usize;
            for cell in t.cells.iter_mut().filter(|c| c.active && in_range(c)) {
                let mut touched = false;
                for b in &mut cell.blocks {
                    if let Block::Paragraph(p) = b {
                        if !is_formattable_para(p) { continue; }
                        if let Some(&(_, new)) = ps_remap.iter().find(|(o, _)| *o == p.para_shape) {
                            p.para_shape = new;
                        }
                        for run in &mut p.runs {
                            if let Some(&(_, new)) = cs_remap.iter().find(|(o, _)| *o == run.char_shape) {
                                run.char_shape = new;
                            }
                        }
                        p.dirty.mark();
                        touched = true;
                    }
                }
                if touched {
                    cell.dirty.mark();
                    hit += 1;
                }
            }
            if hit == 0 {
                return Err(Error::Other("SetCellRangeFmt: 선택 영역에 서식을 적용할 칸이 없습니다".into()));
            }
            t.dirty.mark();
            sec.dirty.mark();
            Ok(())
        }
        _ => Err(Error::NotImplemented(
            "op apply (MVP: Append*/SetPageLayout/Set{Char,Run,Para}Pr/ApplyStyle/Insert-Delete text/anchored Insert*At/DeleteBlock/MoveBlock/SetImageSize/SetTableCellShade/SetTableCell/TableInsertRows)",
        )),
    }
}

/// Own-render px scale (1in = 7200 HWPUNIT = 96px ⇒ px = HWPUNIT/75) — the SAME constant
/// `hwp_rhwp::chart_render` uses so a generated chart's box matches a lifted OOXML chart's.
const HWPUNIT_PER_PX: f64 = 7200.0 / 96.0;
/// Default chart box (own-render px) when the spec omits `width`/`height` (issue 062-follow).
const DEFAULT_CHART_W_PX: f64 = 400.0;
const DEFAULT_CHART_H_PX: f64 = 260.0;

/// Validate a [`ChartSpec`] and draw it to an `Inline::Chart`-ready [`ChartRef`] (`InsertChartAt`).
/// Rejects (honest op error — never a silent no-op or wrong render): an unknown chart type, no
/// categories, no series, or a series whose value count doesn't match the categories. The box is sized
/// from `width`/`height` (own-render px → HWPUNIT ×75; default 400×260), and the SVG is the precomputed
/// fragment that rides the issue-062 `PaintOp::Image.svg` channel.
fn build_chart_ref(spec: &ChartSpec) -> Result<ChartRef> {
    let kind = spec.kind.trim().to_ascii_lowercase();
    if !matches!(kind.as_str(), "bar" | "pie" | "line") {
        return Err(Error::Other(format!(
            "InsertChartAt: 알 수 없는 차트 종류 {:?} (bar|pie|line 만)",
            spec.kind
        )));
    }
    if spec.categories.is_empty() {
        return Err(Error::Other(
            "InsertChartAt: categories 가 비어 있습니다".into(),
        ));
    }
    if spec.series.is_empty() {
        return Err(Error::Other(
            "InsertChartAt: series 가 비어 있습니다".into(),
        ));
    }
    for s in &spec.series {
        if s.values.len() != spec.categories.len() {
            return Err(Error::Other(format!(
                "InsertChartAt: series {:?} 의 값 개수({})가 categories 개수({})와 다릅니다",
                s.name,
                s.values.len(),
                spec.categories.len()
            )));
        }
    }
    let w_px = spec
        .width
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or(DEFAULT_CHART_W_PX);
    let h_px = spec
        .height
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or(DEFAULT_CHART_H_PX);
    let svg = chart_gen::render_chart_svg(
        &kind,
        spec.title.as_deref(),
        &spec.categories,
        &spec.series,
        w_px,
        h_px,
    );
    Ok(ChartRef {
        width: (w_px * HWPUNIT_PER_PX).round() as HwpUnit,
        height: (h_px * HWPUNIT_PER_PX).round() as HwpUnit,
        treat_as_char: true,
        rendered_svg: Some(svg),
    })
}

/// The section's text width (page width minus left/right/gutter margins), HWPUNIT — what a new
/// table spans. Falls back to A4 with 1-inch margins for a degenerate page.
fn section_text_width(doc: &SemanticDoc, section: usize) -> Result<i32> {
    let page = section_ref(doc, section)?.page;
    let w = page.width - page.margin_left - page.margin_right - page.margin_gutter;
    Ok(if w > 0 { w } else { 59528 - 2 * 7200 })
}

fn section_ref(doc: &SemanticDoc, section: usize) -> Result<&Section> {
    doc.sections
        .get(section)
        .ok_or_else(|| Error::Other(format!("section {section} out of range")))
}

/// Column-width ratios → HWPUNIT widths summing to `text_w` (A-3). One positive finite ratio per
/// column, else an honest error.
fn scale_col_widths(ratios: &[f64], cols: usize, text_w: i32) -> Result<Vec<HwpUnit>> {
    if ratios.len() != cols || !ratios.iter().all(|r| r.is_finite() && *r > 0.0) {
        return Err(Error::Other(format!(
            "col_widths: expected {cols} positive numbers, got {ratios:?}"
        )));
    }
    let total: f64 = ratios.iter().sum();
    let mut out: Vec<HwpUnit> = ratios
        .iter()
        .map(|r| ((r / total) * text_w as f64).round().max(1.0) as HwpUnit)
        .collect();
    // Rounding remainder goes to the last column so the table spans exactly the text width.
    let sum: HwpUnit = out.iter().sum();
    if let Some(last) = out.last_mut() {
        *last = (*last + text_w - sum).max(1);
    }
    Ok(out)
}

/// Cell char shapes for a table inserted at `(section, at)` (A-3): the nearest text-bearing body
/// paragraph's face/size ([`neighbour_shapes`]) WITHOUT its emphasis or its color — a table after a
/// bold, highlighted or coloured line must not turn every cell bold / coloured (#431: the color is the
/// default body color, black). `(plain, bold)`, or `None` when the section has no
/// text to inherit from (then the engine default shape, as before).
fn body_cell_shapes(doc: &mut SemanticDoc, section: usize, at: usize) -> Option<(usize, usize)> {
    let (nb_char, _) = neighbour_shapes(doc, section, at);
    // A document that is all tables has no text beside the insert — its cells' text is what there is.
    let idx = nb_char.or_else(|| first_cell_text_shape(doc))?;
    plain_and_bold(doc, idx)
}

/// Char shape `idx` without its emphasis or its color, and the same in bold.
fn plain_and_bold(doc: &mut SemanticDoc, idx: usize) -> Option<(usize, usize)> {
    let shape = doc.char_shapes.get(idx)?.clone();
    let plain_shape = CharShape {
        bold: false,
        italic: false,
        underline: false,
        strikeout: false,
        shade_color: Color::default(),
        text_color: Color::default(),
        ..shape.clone()
    };
    // Unchanged → keep the pool index itself (the export then references the original charPr id).
    // Otherwise derived from it, so the file keeps what the model does not name (자간 · 장평 of the original).
    let root = char_shape_root(doc, idx);
    let plain = if plain_shape == shape {
        idx
    } else {
        intern_derived_char_shape(doc, plain_shape.clone(), root)
    };
    let bold = intern_derived_char_shape(
        doc,
        CharShape {
            bold: true,
            ..plain_shape
        },
        root,
    );
    Some((plain, bold))
}

/// The paragraph shape for the cells of a table inserted at `(section, at)` (#430). A new table's cell
/// paragraph must NOT take the neighbouring body paragraph's shape: a body/list paragraph's 위 · 아래
/// 간격 (e.g. 12pt above / 3pt below) inside a cell makes Hancom grow the row and sit the text on the
/// bottom border. Before this the cell paragraph carried the engine-default index 0, which the HWPX
/// export resolves to the section's last `paraPrIDRef` — i.e. exactly such a body shape.
///
/// 1. **Reuse** the document's own table-cell paragraph shape: the most frequent shape among existing
///    table cells (every section, nested tables included) that is a plain cell shape — no 위 · 아래
///    간격, no indent / left / right margin, no numbering, no page break, and
///    left / justified alignment (a centred header-cell shape would centre every new cell).
/// 2. Else **synthesize** one: 0 spacing above / below, the nearest body paragraph's PERCENT line
///    spacing (160% when it has none), nothing else — a list's hanging indent does not belong in a
///    cell either. Never the default shape, which the export would map back to a body `paraPrIDRef`.
fn cell_para_shape(doc: &mut SemanticDoc, section: usize, at: usize) -> usize {
    fn walk(blocks: &[Block], out: &mut Vec<usize>, in_cell: bool) {
        for b in blocks {
            match b {
                Block::Paragraph(p) if in_cell => out.push(p.para_shape),
                Block::Paragraph(_) => {}
                Block::Table(t) => {
                    for c in &t.cells {
                        walk(&c.blocks, out, true);
                    }
                }
            }
        }
    }
    let mut seen = Vec::new();
    for sec in &doc.sections {
        walk(&sec.blocks, &mut seen, false);
    }
    let plain_cell = |s: &ParaShape| {
        s.space_before == 0
            && s.space_after == 0
            && s.indent == 0
            && s.left_margin == 0
            && s.right_margin == 0
            && s.numbering_id == 0
            && !s.page_break_before
            && matches!(s.align, HorizontalAlign::Justify | HorizontalAlign::Left)
    };
    // Most frequent qualifying shape; ties go to the one seen first (document order).
    let mut best: Option<(usize, usize)> = None; // (count, index)
    for (i, &idx) in seen.iter().enumerate() {
        if seen[..i].contains(&idx) || !doc.para_shapes.get(idx).is_some_and(plain_cell) {
            continue;
        }
        let n = seen.iter().filter(|&&x| x == idx).count();
        if best.is_none_or(|(bn, _)| n > bn) {
            best = Some((n, idx));
        }
    }
    if let Some((_, idx)) = best {
        return idx;
    }
    let (_, nb_para) = neighbour_shapes(doc, section, at);
    let body = nb_para.and_then(|i| doc.para_shapes.get(i));
    let line_spacing_value = match body {
        Some(b) if b.line_spacing_type == LineSpacingType::Percent && b.line_spacing_value > 0 => {
            b.line_spacing_value
        }
        _ => 160,
    };
    let shape = with_base_breaks(
        doc,
        ParaShape {
            line_spacing_type: LineSpacingType::Percent,
            line_spacing_value,
            ..Default::default()
        },
    );
    intern_para_shape(doc, shape)
}

/// The paragraph shape of the `<hp:p>` holding a table inserted by `InsertTableAt` (#440). Before this
/// the holder had no shape of its own: the HWPX export wrote the section's LAST `paraPrIDRef`, which
/// changed with unrelated edits (editing a table further down re-serialized the section and the holder
/// picked up the previous paragraph's shape — e.g. one with 「다음 문단과 함께」, pushing the table onto
/// the next page in Hancom).
///
/// 1. The document's **default paragraph shape** — HWPX `paraPr id="0"` (the 바탕글 shape every
///    Hancom document has), referenced by its original id.
/// 2. If that shape keeps with the next paragraph or breaks the page before, a copy without those two
///    flags — a table's holder must not glue the table to its neighbour.
/// 3. A document without an HWPX shape pool (lifted from `.hwp` / built from scratch) gets a plain
///    synthesized shape: 160% line spacing, nothing else.
fn holder_para_shape(doc: &mut SemanticDoc) -> usize {
    let pooled = doc
        .hwpx_pool_para_ids
        .iter()
        .find(|(_, &id)| id == 0)
        .map(|(&idx, _)| idx);
    let idx = match pooled {
        Some(idx) => Some(idx),
        None => doc.header_pools.para.get(&0).cloned().map(|shape| {
            // Register paraPr 0 as a POOL shape (as the parser does for every referenced id), so the
            // export references the original id instead of synthesizing a copy.
            doc.para_shapes.push(shape);
            let idx = doc.para_shapes.len() - 1;
            doc.hwpx_pool_para_shapes.insert(idx);
            doc.hwpx_pool_para_ids.insert(idx, 0);
            idx
        }),
    };
    match idx.and_then(|i| doc.para_shapes.get(i).cloned().map(|s| (i, s))) {
        Some((i, s)) if !s.keep_with_next && !s.page_break_before => i,
        Some((_, s)) => intern_para_shape(
            doc,
            ParaShape {
                keep_with_next: false,
                page_break_before: false,
                ..s
            },
        ),
        None => {
            let shape = with_base_breaks(
                doc,
                ParaShape {
                    line_spacing_type: LineSpacingType::Percent,
                    line_spacing_value: 160,
                    ..Default::default()
                },
            );
            intern_para_shape(doc, shape)
        }
    }
}

/// Point every cell paragraph of a freshly built table at `para_shape` (#430).
fn set_cell_para_shape(cells: &mut [Cell], para_shape: usize) {
    for c in cells {
        for b in &mut c.blocks {
            if let Block::Paragraph(p) = b {
                p.para_shape = para_shape;
            }
        }
    }
}

/// The line a new table is drawn with when the insert names none: the document's own first table's (its
/// outline), as the HWPX writer has always given new tables — or a thin solid one when there is no table
/// to follow or that one shows no line at all.
fn new_table_edges(doc: &SemanticDoc) -> [Option<CellEdge>; 4] {
    fn first(blocks: &[Block]) -> Option<&Table> {
        blocks.iter().find_map(|b| match b {
            Block::Table(t) => Some(t),
            Block::Paragraph(_) => None,
        })
    }
    let visible = |e: &Option<CellEdge>| e.is_some_and(|e| e.style != LineStyle::None);
    doc.sections
        .iter()
        .find_map(|s| first(&s.blocks))
        .map(|t| t.borders)
        .filter(|b| b.iter().any(visible))
        .unwrap_or_else(|| {
            let thin = TableBorderSpec::default().to_edge().ok();
            [thin; 4]
        })
}

/// A new table for `at` (section, block) — the body and the cell insert share it. Everything the saved file
/// will say about the table is decided HERE (#696): rows' height, cell margins, lines, the paragraph shapes.
/// A value left open would be drawn one way now and another way once the writer's default is read back.
fn inserted_table(
    doc: &mut SemanticDoc,
    section: usize,
    at: usize,
    rows: &[Vec<CellSpec>],
    opts: &TableInsertOpts,
    body: Option<(usize, usize)>,
    text_w: i32,
) -> Result<Table> {
    // Validate everything BEFORE touching the doc — a bad option is an honest no-op error.
    let edge = opts
        .border
        .as_ref()
        .map(TableBorderSpec::to_edge)
        .transpose()?;
    let edges = edge.map_or_else(|| new_table_edges(doc), |e| [Some(e); 4]);
    let cell_para = cell_para_shape(doc, section, at);
    let mut table = build_rich_table(doc, rows, body, text_w)?;
    set_cell_para_shape(&mut table.cells, cell_para);
    table.holder_para_shape = Some(holder_para_shape(doc));
    table.treat_as_char = opts.treat_as_char;
    // 글자처럼 취급 표는 다시 열면 호스트 줄에 실린 표(저장 줄 없음)로 읽힌다 — 메모리도 같게.
    if opts.treat_as_char != Some(false) {
        table.in_host_line = true;
    } else {
        table.para_anchor_vert_offset = saved_para_anchor_vert_offset(None, None, false);
    }
    table.holder_char_shape = body.map(|(plain, _)| plain);
    // The writer says `pageBreak="CELL"` for a new table: a row taller than a page splits.
    table.split_over_tall_cells = true;
    if let Some(ratios) = &opts.col_widths {
        table.col_widths = scale_col_widths(ratios, table.cols, text_w)?;
    }
    table.stored_row_heights = vec![NEW_TABLE_ROW_HEIGHT; table.rows];
    table.padding = Some(NEW_TABLE_PADDING);
    table.borders = edges;
    for c in &mut table.cells {
        c.borders = edges;
    }
    match opts.header_row {
        Some(false) => table.repeat_header_off = true,
        // The export has always written `repeatHeader="1"` + a header first row for a new
        // table; the render now agrees (the row repeats on continuation pages).
        _ => table.repeat_first_row = true,
    }
    Ok(table)
}

/// A new picture in a paragraph of its own — shared like [`inserted_table`], and decided here for the same
/// reason: its line takes the holder's paragraph shape (the one a new table's host has) and the size of the
/// text around it.
fn inserted_picture(
    doc: &mut SemanticDoc,
    bytes: &[u8],
    kind: &str,
    width: HwpUnit,
    height: HwpUnit,
    body: Option<(usize, usize)>,
) -> Result<Block> {
    if bytes.is_empty() {
        return Err(Error::Other("InsertImageAt: image bytes are empty".into()));
    }
    // A stable, collision-free bin_ref: the next free "imgN" not already in the store.
    let bin_ref = {
        let mut n = doc.bin_data.len() + 1;
        while doc.bin_data.iter().any(|b| b.bin_ref == format!("img{n}")) {
            n += 1;
        }
        format!("img{n}")
    };
    doc.bin_data.push(BinData {
        bin_ref: bin_ref.clone(),
        bytes: bytes.to_vec(),
        kind: kind.to_string(),
    });
    let char_shape = match body {
        Some((plain, _)) => plain,
        None => intern_char_shape(doc, CharShape::default()),
    };
    let para_shape = holder_para_shape(doc);
    Ok(Block::Paragraph(Paragraph {
        runs: vec![Run {
            char_shape,
            content: vec![Inline::Image(ImageRef {
                bin_ref,
                width,
                height,
                ..Default::default()
            })],
            ..Default::default()
        }],
        para_shape,
        dirty: Dirty(true),
        ..Default::default()
    }))
}

/// Build a rich table node from per-row cell specs (shared by `AppendRichTable`/`InsertTableAt`).
/// Cells use HTML-table coverage: each logical row lists only the *uncovered* cells. `body` =
/// the `(plain, bold)` cell char shapes (else the engine default); `text_w` = the width the equal
/// default columns split (HWPUNIT).
fn build_rich_table(
    doc: &mut SemanticDoc,
    rows: &[Vec<CellSpec>],
    body: Option<(usize, usize)>,
    text_w: i32,
) -> Result<Table> {
    if rows.is_empty() {
        return Err(Error::Other("rich table needs at least one row".into()));
    }
    let (plain, bold) = match body {
        Some(shapes) => shapes,
        None => {
            let bold = intern_char_shape(
                doc,
                CharShape {
                    bold: true,
                    ..Default::default()
                },
            );
            (intern_char_shape(doc, CharShape::default()), bold)
        }
    };
    let mut covered: std::collections::BTreeSet<(usize, usize)> = Default::default();
    let mut cells = Vec::new();
    let mut ncols = 0usize;
    for (r, row) in rows.iter().enumerate() {
        let mut c = 0usize;
        for spec in row {
            while covered.contains(&(r, c)) {
                c += 1;
            }
            let cs = spec.col_span.max(1);
            let rs = spec.row_span.max(1);
            for dr in 0..rs {
                for dc in 0..cs {
                    if dr != 0 || dc != 0 {
                        covered.insert((r + dr, c + dc));
                    }
                }
            }
            ncols = ncols.max(c + cs);
            cells.push(Cell {
                row: r,
                col: c,
                row_span: rs,
                col_span: cs,
                shade_color: spec.shade.as_deref().and_then(Color::from_hex),
                // #441: a line break in the cell text starts a new cell PARAGRAPH (a literal "\n"
                // inside one <hp:t> is not a line break in Hancom).
                blocks: spec
                    .text
                    .split('\n')
                    .map(|line| {
                        Block::Paragraph(Paragraph {
                            runs: vec![Run {
                                char_shape: if spec.bold { bold } else { plain },
                                content: vec![Inline::Text(
                                    line.trim_end_matches('\r').to_string(),
                                )],
                                ..Default::default()
                            }],
                            dirty: Dirty(true),
                            ..Default::default()
                        })
                    })
                    .collect(),
                dirty: Dirty(true),
                ..Default::default()
            });
            c += cs;
        }
    }
    let cols = ncols.max(1);
    Ok(Table {
        rows: rows.len(),
        cols,
        // Explicit equal columns over the text width (HWPUNIT) so the renderer doesn't fall back to
        // auto-layout. The renderer scales these to the body width (same picture as the old `[1; n]`
        // proportions), and the HWPX export writes them as the real `<hp:sz>`/`<hp:cellSz>` widths
        // — `[1; n]` exported a table n HWPUNIT wide (A-3).
        col_widths: scale_col_widths(&vec![1.0; cols], cols, text_w)?,
        // A small outer gap so a chat-inserted table doesn't abut the block above/below it (the
        // "tables stuck together" artifact). ~1mm; parsed tables carry their real 바깥 여백 instead.
        outer_margin_top: 280,
        outer_margin_bottom: 280,
        cells,
        dirty: Dirty(true),
        ..Default::default()
    })
}

/// The char shape of the first text (with a real size) in any table cell, in document order.
fn first_cell_text_shape(doc: &SemanticDoc) -> Option<usize> {
    fn walk(doc: &SemanticDoc, blocks: &[Block]) -> Option<usize> {
        blocks.iter().find_map(|b| match b {
            Block::Paragraph(p) => p
                .runs
                .iter()
                .find(|r| {
                    !run_text(r).trim().is_empty()
                        && doc
                            .char_shapes
                            .get(r.char_shape)
                            .is_some_and(|s| s.height > 0)
                })
                .map(|r| r.char_shape),
            Block::Table(t) => t.cells.iter().find_map(|c| walk(doc, &c.blocks)),
        })
    }
    doc.sections.iter().find_map(|s| walk(doc, &s.blocks))
}

/// [`Op::MoveImage`].
fn move_image(
    doc: &mut SemanticDoc,
    section: usize,
    from: usize,
    to: usize,
    (width, height): (HwpUnit, HwpUnit),
) -> Result<()> {
    let bad = |what: String| Error::Other(format!("MoveImage: {what}"));
    if width <= 0 || height <= 0 {
        return Err(bad(format!(
            "width/height must be positive (got {width}×{height})"
        )));
    }
    let sec = section_ref(doc, section)?;
    let len = sec.blocks.len();
    if from >= len || to > len {
        return Err(bad(format!(
            "block {} out of range (section has {len} blocks)",
            from.max(to)
        )));
    }
    let Block::Paragraph(p) = &sec.blocks[from] else {
        return Err(Error::Other(format!(
            "invalid target: MoveImage: block {from} is not a paragraph"
        )));
    };
    let mut images = p.runs.iter().flat_map(|r| {
        r.content.iter().filter_map(|i| match i {
            Inline::Image(im) => Some((im, r.char_shape)),
            _ => None,
        })
    });
    let Some((image, char_shape)) = images.next() else {
        return Err(Error::Other(format!(
            "invalid target: MoveImage: block {from} has no image"
        )));
    };
    let alone = images.next().is_none()
        && p.runs.iter().flat_map(|r| &r.content).all(|i| match i {
            Inline::Image(_) => true,
            Inline::Text(t) => t.chars().all(|c| c == '\u{FFFC}' || c.is_whitespace()),
            _ => false,
        });
    // A table in the same paragraph is listed before it.
    let holds_table = p.source.as_ref().is_some_and(|src| {
        sec.blocks[..from]
            .iter()
            .rev()
            .map_while(|b| match b {
                Block::Table(t) => Some(t.src_span),
                Block::Paragraph(_) => None,
            })
            .flatten()
            .any(|(a, b)| src.span.0 < a && b < src.span.1)
    });
    if !alone || holds_table {
        return Err(Error::Other(format!(
            "invalid target: MoveImage: block {from} holds more than the picture"
        )));
    }
    // The picture's own bytes, from the paragraph it is leaving.
    let source_xml = image.source_xml.clone().or_else(|| {
        const CLOSE: &str = "</hp:pic>";
        let (a, b) = p.source.as_ref()?.span;
        let xml = std::str::from_utf8(sec.provenance.raw.as_deref()?.get(a..b)?).ok()?;
        let start = xml.find("<hp:pic ")?;
        let end = start + xml[start..].find(CLOSE)? + CLOSE.len();
        Some(xml[start..end].to_string())
    });
    let moved = Block::Paragraph(Paragraph {
        runs: vec![Run {
            char_shape,
            content: vec![Inline::Image(ImageRef {
                width,
                height,
                source_xml,
                ..image.clone()
            })],
            ..Default::default()
        }],
        para_shape: p.para_shape,
        dirty: Dirty(true),
        ..Default::default()
    });
    apply_op(
        doc,
        &Op::DeleteBlock {
            section,
            index: from,
        },
    )?;
    let to = if to > from { to - 1 } else { to };
    let at = block_insert_index(section_ref(doc, section)?, to)?;
    let sec = section_mut(doc, section)?;
    sec.blocks.insert(at, moved);
    sec.dirty.mark();
    Ok(())
}

/// [`Op::SetPageNumber`]. The writer puts one position control at the section's start, so in the model every
/// other one goes; a restart further on stays.
fn set_page_number(
    doc: &mut SemanticDoc,
    section: usize,
    number: Option<PageNumberSpec>,
) -> Result<()> {
    fn drop_marks(blocks: &mut [Block], gone: fn(&PageNumberMark) -> bool) {
        for b in blocks {
            match b {
                Block::Paragraph(p) => p.page_number_marks.retain(|m| !gone(m)),
                Block::Table(t) => {
                    for c in &mut t.cells {
                        drop_marks(&mut c.blocks, gone);
                    }
                }
            }
        }
    }
    let sec = section_mut(doc, section)?;
    let Some(spec) = number else {
        drop_marks(&mut sec.blocks, |m| *m == PageNumberMark::Show);
        sec.page_number = None;
        sec.page_number_off = None;
        sec.page_number_edit = Some(PageNumberEdit::Remove);
        sec.dirty.mark();
        return Ok(());
    };
    if spec.position == PageNumberPosition::None || spec.format == PageNumberFormat::CircledDigit {
        return Err(Error::Other(
            "invalid intent: SetPageNumber: this position or format cannot be written".into(),
        ));
    }
    // Where the section's count comes from when the edit does not say: not something we can draw or redo.
    let own_start = sec.page_number_off == Some(PageNumberOff::NonzeroSectionStart);
    if own_start && spec.start.is_none() {
        return Err(Error::Other(
            "invalid target: SetPageNumber: this section has its own first page number — pass start".into(),
        ));
    }
    drop_marks(&mut sec.blocks, |m| *m == PageNumberMark::Show);
    let restarts = |p: &Paragraph| {
        p.page_number_marks
            .iter()
            .any(|m| matches!(m, PageNumberMark::Restart(_)))
    };
    let first = sec.blocks.iter_mut().find_map(|b| match b {
        Block::Paragraph(p) => Some(p),
        Block::Table(_) => None,
    });
    let mut restarted = false;
    if let Some(p) = first {
        if spec.start.is_some() {
            p.page_number_marks
                .retain(|m| !matches!(m, PageNumberMark::Restart(_)));
        }
        restarted = restarts(p);
    }
    let kept = match sec.page_number_edit {
        Some(PageNumberEdit::Set { start, .. }) => start,
        _ => None,
    };
    let start = spec.start.or(kept.filter(|_| !restarted));
    let look = PageNumberDecoration {
        start: start.unwrap_or(std::num::NonZeroU16::MIN),
        format: spec.format,
        position: spec.position,
        prefix: None,
        suffix: None,
        dash: spec.dash,
    };
    // A later section that counts on from the one before it is not numbered on screen yet; the file is right.
    let drawn = section == 0 || start.is_some() || restarted;
    sec.page_number = drawn.then_some(look);
    sec.page_number_off = (!drawn).then_some(PageNumberOff::ContinuesPreviousSection);
    sec.page_number_edit = Some(PageNumberEdit::Set { look, start });
    sec.dirty.mark();
    Ok(())
}

/// [`Op::SetHeaderFooter`].
fn set_header_footer(
    doc: &mut SemanticDoc,
    section: usize,
    kind: DecoKind,
    apply: Option<ApplyPage>,
    runs: &[RunSpec],
    align: HorizontalAlign,
) -> Result<()> {
    let sec = section_ref(doc, section)?;
    let replaced = |d: &PageDecoration| {
        d.kind == kind && (apply.is_none_or(|a| a == ApplyPage::Both || a == d.apply))
    };
    let runs: &[RunSpec] = if runs.iter().all(|r| r.text.is_empty()) {
        &[]
    } else {
        runs
    };
    if !runs.is_empty() {
        let Some(apply) = apply else {
            return Err(Error::Other(
                "invalid intent: SetHeaderFooter needs the pages it applies to".into(),
            ));
        };
        let both = sec
            .decorations
            .iter()
            .any(|d| d.kind == kind && d.apply == ApplyPage::Both);
        if both && apply != ApplyPage::Both {
            return Err(Error::Other(
                "invalid target: SetHeaderFooter: this section has one for both pages — remove it first".into(),
            ));
        }
    }
    let blocks = header_footer_blocks(doc, section, runs, align);
    let sec = section_mut(doc, section)?;
    let mut gone: Vec<(DecoKind, ApplyPage)> = Vec::new();
    sec.decorations.retain(|d| {
        let out = replaced(d);
        if out && d.from_source {
            gone.push((d.kind, d.apply));
        }
        !out
    });
    sec.removed_decorations.extend(gone);
    if let (Some(apply), false) = (apply, blocks.is_empty()) {
        // Before the file's own: the writer puts it at the section's start.
        let at = sec
            .decorations
            .iter()
            .take_while(|d| !d.from_source)
            .count();
        sec.decorations.insert(
            at,
            PageDecoration {
                kind,
                apply,
                blocks,
                from_source: false,
            },
        );
    }
    sec.dirty.mark();
    Ok(())
}

/// One paragraph per line of `runs`, in the size of the section's text and the document's plain paragraph
/// shape, aligned as asked.
fn header_footer_blocks(
    doc: &mut SemanticDoc,
    section: usize,
    runs: &[RunSpec],
    align: HorizontalAlign,
) -> Vec<Block> {
    if runs.is_empty() {
        return Vec::new();
    }
    let base = body_cell_shapes(doc, section, 0).map(|(plain, _)| plain);
    let (look, root) = derivation_base(doc, base);
    let holder = holder_para_shape(doc);
    let patch = ParaShapePatch {
        align: Some(align),
        ..Default::default()
    };
    let para_shape = patched_para_shape(doc, holder, &patch);
    let mut lines: Vec<Vec<Run>> = vec![Vec::new()];
    for spec in runs {
        let char_shape = intern_derived_char_shape(doc, spec.derive_char_shape(&look), root);
        for (i, text) in sanitize_text(&spec.text).split('\n').enumerate() {
            if i > 0 {
                lines.push(Vec::new());
            }
            lines.last_mut().expect("a line").push(Run {
                char_shape,
                content: vec![Inline::Text(text.to_string())],
                ..Default::default()
            });
        }
    }
    lines
        .into_iter()
        .map(|runs| {
            Block::Paragraph(Paragraph {
                runs,
                para_shape,
                dirty: Dirty(true),
                ..Default::default()
            })
        })
        .collect()
}

/// Resolve a positional block-insert index, allowing `index == len` (append). Errors past the end.
///
/// A table comes right before the paragraph that holds it, and a new block cannot be saved inside that
/// paragraph: an index between the two means "after the table", so it lands after the holder — where the file
/// puts it (#696).
fn block_insert_index(sec: &Section, index: usize) -> Result<usize> {
    if index > sec.blocks.len() {
        return Err(Error::Other(format!(
            "insert index {index} out of range (section has {} blocks)",
            sec.blocks.len()
        )));
    }
    Ok(past_table_holder(&sec.blocks, index))
}

/// [`block_insert_index`] inside the cell `path` reaches.
fn cell_insert_index(
    doc: &SemanticDoc,
    section: usize,
    path: &[CellStep],
    index: usize,
    verb: &str,
) -> Result<usize> {
    let cell = resolve_cell(doc, section, path)
        .ok_or_else(|| Error::Other(format!("{verb}: cell path out of range")))?;
    if index > cell.blocks.len() {
        return Err(Error::Other(format!(
            "{verb}: insert index {index} out of range (cell has {} blocks)",
            cell.blocks.len()
        )));
    }
    Ok(past_table_holder(&cell.blocks, index))
}

/// The width a cell gives its content (HWPUNIT): its columns less its left and right margins.
fn cell_inner_width(doc: &SemanticDoc, section: usize, path: &[CellStep]) -> Result<i32> {
    let mut width = section_text_width(doc, section)?;
    let mut blocks = &section_ref(doc, section)?.blocks;
    for (depth, step) in path.iter().enumerate() {
        let Some(Block::Table(t)) = blocks.get(step.block) else {
            break;
        };
        let t = if depth == 0 { t.edit_target() } else { t };
        let Some(c) = t.cells.iter().find(|c| cell_covers(c, step.row, step.col)) else {
            break;
        };
        let cols = c.col..(c.col + c.col_span.max(1)).min(t.cols);
        let known = t.col_widths.len() == t.cols && t.col_widths.iter().all(|&w| w > 0);
        let outer = match c.width.filter(|&w| w > 0) {
            Some(w) => w,
            None if known => t.col_widths[cols].iter().sum(),
            None => width / t.cols.max(1) as i32 * cols.len() as i32,
        };
        let [left, right, ..] = c.padding.or(t.padding).unwrap_or(NEW_TABLE_PADDING);
        width = outer - left.max(0) - right.max(0);
        blocks = &c.blocks;
    }
    Ok(width.max(1))
}

/// The char shapes for what is inserted into a cell: the cell's own text beside it, else the body's.
fn cell_insert_shapes(
    doc: &mut SemanticDoc,
    section: usize,
    path: &[CellStep],
    at: usize,
) -> Option<(usize, usize)> {
    let own =
        resolve_cell(doc, section, path).and_then(|c| neighbour_shapes_in(doc, &c.blocks, at).0);
    match own {
        Some(idx) => plain_and_bold(doc, idx),
        None => body_cell_shapes(doc, section, path.first().map_or(0, |s| s.block)),
    }
}

/// Put `new` at `at` in the cell `path` reaches. Only the cell's content is marked: its fill and lines, and
/// everything already in it, stay as the file has them.
fn insert_in_cell(
    doc: &mut SemanticDoc,
    section: usize,
    path: &[CellStep],
    at: usize,
    new: Vec<Block>,
    verb: &str,
) -> Result<()> {
    let cell = resolve_cell_mut(doc, section, path)
        .ok_or_else(|| Error::Other(format!("{verb}: cell path out of range")))?;
    cell.blocks.splice(at..at, new);
    cell.content_edited = true;
    if let Some(sec) = doc.sections.get_mut(section) {
        sec.dirty.mark();
        if let Some(Block::Table(t)) = sec.blocks.get_mut(path[0].block) {
            t.dirty.mark();
        }
    }
    Ok(())
}

/// Give back the holder of every new table in a cell that a rewrite of the cell's lines passed over.
fn host_new_tables(blocks: &mut Vec<Block>) {
    for i in (0..blocks.len()).rev() {
        let Block::Table(t) = &blocks[i] else {
            continue;
        };
        let held =
            matches!(blocks.get(i + 1), Some(Block::Paragraph(p)) if cell_text::is_table_host(p));
        if t.src_span.is_none() && t.holder_para_shape.is_some() && !held {
            let host = new_table_host(t);
            blocks.insert(i + 1, host);
        }
    }
}

/// The empty paragraph that holds a new table inside a cell, listed after the table as in a reopened file —
/// the line it stands in takes its spacing. The writer makes it from the table's own `holder_*` shapes.
fn new_table_host(table: &Table) -> Block {
    let mut host = Paragraph {
        runs: vec![Run {
            char_shape: table.holder_char_shape.unwrap_or(0),
            ..Default::default()
        }],
        para_shape: table.holder_para_shape.unwrap_or(0),
        is_table_anchor: true,
        dirty: Dirty(true),
        ..Default::default()
    };
    host.provenance.source = Some(SourceFormat::Hwpx);
    Block::Paragraph(host)
}

/// `index`, or the place after the paragraph that holds the table right before it: nothing can be saved
/// between the two.
fn past_table_holder(blocks: &[Block], index: usize) -> usize {
    // A new table in a cell and its holder have no place in the source yet ([`new_table_host`]).
    if let Some([Block::Table(t), Block::Paragraph(p)]) =
        index.checked_sub(1).and_then(|i| blocks.get(i..i + 2))
    {
        if t.src_span.is_none() && cell_text::is_table_host(p) {
            return index + 1;
        }
    }
    let span = |b: &Block| match b {
        Block::Table(t) => t.src_span,
        Block::Paragraph(p) => p
            .cell_source
            .as_ref()
            .map(|s| s.span)
            .or_else(|| p.source.as_ref().map(|s| s.span)),
    };
    let Some((s, e)) = index
        .checked_sub(1)
        .and_then(|i| blocks.get(i))
        .and_then(span)
    else {
        return index;
    };
    blocks[index..]
        .iter()
        .position(|b| {
            matches!(b, Block::Paragraph(_)) && span(b).is_some_and(|(hs, he)| hs < s && e < he)
        })
        .map_or(index, |k| index + k + 1)
}

/// A document plus its undo/redo history — the **stateful** edit surface the UI/AI drive.
///
/// Undo is **snapshot-based**, not an inverse-op journal: each committed op clones the
/// PRE-mutation [`SemanticDoc`] onto the undo stack. `SemanticDoc: Clone` is a verified deep
/// copy (no `Rc`/`RefCell`/`Cow` anywhere in the model) that captures every node's dirty flag,
/// the interned `char_shapes`/`para_shapes` pools, and the verbatim `Provenance.raw` +
/// `Passthrough` byte buffers. Undoing back to the parsed state therefore restores the doc
/// bit-for-bit, so `serialize()` is byte-identical to no-edit (the round-trip invariant).
///
/// An inverse-op journal was rejected: `apply` grows the shape pools and overwrites per-run
/// `char_shape` without recording the prior values, and any node left `dirty=true` re-routes
/// through `reemit_paragraph` (which drops `linesegarray` and re-escapes text) — *not*
/// guaranteed byte-identical. Only a snapshot restores the clean node's verbatim ride.
pub struct EditSession {
    doc: SemanticDoc,
    undo: Vec<SemanticDoc>,
    redo: Vec<SemanticDoc>,
    /// Max retained undo snapshots (`0` = unbounded). Bounds memory: a snapshot deep-copies the
    /// whole package incl. the original `.hwpx` bytes held under `SOURCE_PART_TAG`.
    limit: usize,
    /// Approximate heap bytes of each `undo` snapshot, PARALLEL to `undo` (issue 071). Cached at
    /// push time so budget trimming never re-walks the whole stack per edit.
    undo_est: Vec<usize>,
    /// Total estimated undo-stack byte BUDGET (`0` = unbounded — the library default, so plain
    /// `new`/`with_limit` callers are unchanged). When exceeded, the OLDEST snapshots are evicted
    /// (never below [`MIN_UNDO_KEPT`]) — 070 실측: 대형 문서(130p)에서 스냅샷당 ~8MB 딥카피 ×50 이
    /// 브라우저 탭 OOM 경로였다. Depth degrades HONESTLY on huge docs instead of memory blowing up.
    /// The `redo` stack is intentionally uncounted: it only ever holds docs the user just walked
    /// back through (≤ undo depth, cleared on the next edit) — worst case a transient 2× budget.
    mem_budget: usize,
    /// Monotonic mutation counter — bumped on every successful `do_op`/`do_ops`/`undo`/`redo`.
    /// Authoritative version signal for downstream caches (render/serialize): if `revision()` is
    /// unchanged, the document bytes are unchanged. Lives here because every mutation funnels
    /// through this type, so no caller can forget to bump it.
    rev: u64,
    /// An open undo GROUP (#371 · #372): while `Some`, every commit lands in the live document but
    /// pushes NO snapshot of its own — the group keeps ONE pre-group snapshot and turns into a
    /// single undo unit at [`EditSession::end_group`] (or rolls the whole group back at
    /// [`EditSession::abort_group`]). This is what makes a host's batch atomic AND one undo step,
    /// and why a 100-edit batch costs one snapshot instead of 100.
    group: Option<UndoGroup>,
    /// The coalesce key of the CURRENT top undo unit (#369), when it was closed by a keyed group.
    /// A later group with the same key may JOIN that unit instead of pushing a new one (word-level
    /// typing undo). Any other mutation — an ungrouped commit, undo, redo, a prevalidated commit, a
    /// limit change that drops the top — clears it, so a join can only ever extend the unit the
    /// key was recorded for.
    top_key: Option<String>,
}

/// State of an open [`EditSession::begin_group`].
struct UndoGroup {
    /// The live document as it was when the group opened — the rollback target of
    /// [`EditSession::abort_group`], and (for a non-joined group) the single snapshot pushed by
    /// [`EditSession::end_group`].
    pre: SemanticDoc,
    /// Revision at open — `end_group` compares to report whether anything changed.
    rev_at_begin: u64,
    /// The group extends the top undo unit (same coalesce key) instead of making a new one.
    joined: bool,
    /// The redo stack as it was at open; a commit inside the group clears the live redo stack (a
    /// new branch), and an abort must hand it back untouched.
    saved_redo: Option<Vec<SemanticDoc>>,
}

/// Result of [`EditSession::end_group`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GroupOutcome {
    /// Something in the group changed the document (a new or extended undo unit exists).
    pub changed: bool,
    /// The group extended the previous undo unit (coalesced) rather than pushing a new one.
    pub joined: bool,
}

/// Budget eviction floor (issue 071): however large the document, at least this many undo steps
/// stay available — predictable minimum UX instead of a budget-starved zero-undo session.
const MIN_UNDO_KEPT: usize = 4;

impl EditSession {
    /// Start a session over a freshly parsed (or built) document. Default history depth 100.
    pub fn new(doc: SemanticDoc) -> Self {
        Self::with_budget(doc, 100, 0)
    }

    /// Like [`EditSession::new`] but with an explicit history depth (`0` = unbounded).
    pub fn with_limit(doc: SemanticDoc, limit: usize) -> Self {
        Self::with_budget(doc, limit, 0)
    }

    /// Like [`EditSession::with_limit`] but ALSO bounding the undo stack's total estimated bytes
    /// (issue 071; `mem_budget == 0` = unbounded). Eviction drops the OLDEST snapshots first and
    /// never trims below [`MIN_UNDO_KEPT`] — see [`SemanticDoc::approx_heap_bytes`] for the
    /// (approximate, eviction-only) size model.
    pub fn with_budget(doc: SemanticDoc, limit: usize, mem_budget: usize) -> Self {
        EditSession {
            doc,
            undo: Vec::new(),
            redo: Vec::new(),
            limit,
            undo_est: Vec::new(),
            mem_budget,
            rev: 0,
            group: None,
            top_key: None,
        }
    }

    /// Change the undo depth (`limit`, `0` = unbounded) and byte budget (`mem_budget`, `0` =
    /// unbounded) of a LIVE session (#372 — hosts on low-memory devices / many tabs). Tightening
    /// evicts the OLDEST snapshots immediately (budget never below [`MIN_UNDO_KEPT`], exactly like a
    /// push). The redo stack is untouched.
    pub fn set_undo_limits(&mut self, limit: usize, mem_budget: usize) {
        self.limit = limit;
        self.mem_budget = mem_budget;
        self.trim_undo();
        if self.undo.is_empty() {
            self.top_key = None;
        }
    }

    /// `(snapshots, estimated bytes)` currently held by the undo stack (#372 diagnostics).
    pub fn undo_stats(&self) -> (usize, usize) {
        (self.undo.len(), self.undo_est.iter().sum())
    }

    /// Open an undo GROUP (#371): every commit until [`EditSession::end_group`] becomes ONE undo
    /// unit, and [`EditSession::abort_group`] rolls the whole group back (document, redo stack —
    /// the revision moves forward so caches never serve the intermediate state).
    ///
    /// `join` = the coalesce key of this group (#369). When it equals the key the CURRENT top undo
    /// unit was closed with, the group EXTENDS that unit (one undo reverts both) instead of
    /// pushing a new one. `None` never joins. Groups do not nest — opening a second one is an error.
    pub fn begin_group(&mut self, join: Option<&str>) -> Result<()> {
        if self.group.is_some() {
            return Err(Error::Other("undo group already open".into()));
        }
        let joined = join.is_some()
            && self.top_key.as_deref() == join
            && !self.undo.is_empty()
            && self.redo.is_empty();
        self.group = Some(UndoGroup {
            pre: self.doc.clone(),
            rev_at_begin: self.rev,
            joined,
            saved_redo: None,
        });
        Ok(())
    }

    /// Whether an undo group is open.
    pub fn in_group(&self) -> bool {
        self.group.is_some()
    }

    /// Close the open group. A group that changed the document becomes ONE undo unit (or extends
    /// the top one when it joined); `key` is recorded as the new top unit's coalesce key so a later
    /// group may join it. A group that changed nothing leaves the stacks and the key as they were.
    /// Closing with no open group is a no-op.
    pub fn end_group(&mut self, key: Option<&str>) -> GroupOutcome {
        let Some(g) = self.group.take() else {
            return GroupOutcome {
                changed: false,
                joined: false,
            };
        };
        let changed = self.rev != g.rev_at_begin;
        if changed {
            if !g.joined {
                self.push_undo(g.pre);
            }
            self.top_key = key.map(str::to_string);
        }
        GroupOutcome {
            changed,
            joined: changed && g.joined,
        }
    }

    /// Roll the open group back: the document returns to its state at `begin_group`, the redo
    /// stack is restored, and no undo unit is added (a joined group leaves the unit it would have
    /// extended exactly as it was). Returns whether anything had to be rolled back.
    pub fn abort_group(&mut self) -> bool {
        let Some(g) = self.group.take() else {
            return false;
        };
        if self.rev == g.rev_at_begin {
            return false;
        }
        self.doc = g.pre;
        if let Some(redo) = g.saved_redo {
            self.redo = redo;
        }
        self.rev += 1;
        true
    }

    /// Record one committed change: inside a group it only clears the redo branch (saving it for
    /// an abort) — the group's single pre-snapshot stands for all of its edits; outside a group it
    /// pushes `snap` as its own undo unit.
    fn commit_snapshot(&mut self, snap: SemanticDoc) {
        if let Some(g) = self.group.as_mut() {
            if g.saved_redo.is_none() {
                g.saved_redo = Some(std::mem::take(&mut self.redo));
            }
            self.redo.clear();
            drop(snap);
        } else {
            self.push_undo(snap);
            self.redo.clear(); // a new branch invalidates any redo future
            self.top_key = None;
        }
        self.rev += 1;
    }

    /// Push a pre-mutation snapshot + trim by COUNT (`limit`) then by BYTES (`mem_budget`, 071).
    /// The single push path for `do_op`/`do_ops`/`redo`, so the parallel `undo_est` can never skew.
    fn push_undo(&mut self, snap: SemanticDoc) {
        self.undo_est.push(snap.approx_heap_bytes());
        self.undo.push(snap);
        self.trim_undo();
    }

    /// Evict the OLDEST snapshots until both the count `limit` and the byte `mem_budget` hold
    /// (the budget never trims below [`MIN_UNDO_KEPT`]).
    fn trim_undo(&mut self) {
        while self.limit != 0 && self.undo.len() > self.limit {
            self.undo.remove(0);
            self.undo_est.remove(0);
        }
        if self.mem_budget != 0 {
            let mut total: usize = self.undo_est.iter().sum();
            while total > self.mem_budget && self.undo.len() > MIN_UNDO_KEPT {
                self.undo.remove(0);
                total -= self.undo_est.remove(0);
            }
        }
    }

    /// The live document (read-only) — feed to the serializer / renderer.
    pub fn doc(&self) -> &SemanticDoc {
        &self.doc
    }

    /// Mutable access to the live document for a NON-EDIT view transform (does NOT bump the revision
    /// or push undo). Used only for the opt-in layout normalization (line-spacing recovery on lossy
    /// hwpx conversions) — a render-IR mutation, never a content edit. A caller that changes the doc
    /// through this MUST invalidate its own render/geometry caches manually (the revision is unchanged
    /// by design, so those caches would otherwise serve stale layout). Do NOT route content edits here
    /// — they must go through `do_op` so they are undoable and bump the revision.
    pub fn doc_mut(&mut self) -> &mut SemanticDoc {
        &mut self.doc
    }

    /// Monotonic revision of the live document — bumps on every applied/undone/redone change.
    /// A render or serialize cache can key on this: equal revision ⇒ identical document.
    pub fn revision(&self) -> u64 {
        self.rev
    }

    /// Consume the session, returning the live document.
    pub fn into_doc(self) -> SemanticDoc {
        self.doc
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Apply an op, committing a snapshot for undo. **Atomic**: on `Err` the document is restored
    /// to its pre-op state and no snapshot is pushed. This is load-bearing — `apply` interns the
    /// shape and may mark earlier in-range paragraphs dirty *before* it can `Err` on a later
    /// non-simple paragraph, so a non-atomic commit would leave an un-undoable partial mutation.
    pub fn do_op(&mut self, op: &Op) -> Result<()> {
        let snap = self.doc.clone();
        if let Err(e) = apply(&mut self.doc, op) {
            self.doc = snap; // restore-on-Err: discard the partial mutation
            return Err(e);
        }
        self.commit_snapshot(snap);
        Ok(())
    }

    /// Apply several ops as ONE atomic, single-undo-unit change (e.g. committing an AI proposal so
    /// one `undo` reverts the whole edit). On any error the document is restored to its pre-batch
    /// state and no snapshot is pushed. An empty batch is a no-op.
    pub fn do_ops(&mut self, ops: &[Op]) -> Result<()> {
        if ops.is_empty() {
            return Ok(());
        }
        let snap = self.doc.clone();
        for op in ops {
            if let Err(e) = apply(&mut self.doc, op) {
                self.doc = snap; // roll the whole batch back
                return Err(e);
            }
        }
        self.commit_snapshot(snap);
        Ok(())
    }

    /// Commit a document that was produced and fully validated on a scratch clone as ONE undo unit.
    ///
    /// This is the transaction boundary used by revision-bound Proposal v1: proposal construction
    /// applies every typed Intent to a detached [`EditSession`], then the live session swaps in that
    /// exact validated snapshot only after its document/session/revision binding is rechecked. The
    /// caller cannot observe a partial batch, and one undo restores the byte/semantic pre-commit state.
    /// The Proposal builder must reject an unchanged scratch revision before reaching this boundary.
    pub fn commit_prevalidated(&mut self, next: SemanticDoc) -> bool {
        let snap = std::mem::replace(&mut self.doc, next);
        self.commit_snapshot(snap);
        true
    }

    /// Undo the last committed op (in-memory swap; emits no XML). Returns false if nothing to undo.
    pub fn undo(&mut self) -> bool {
        if self.group.is_some() {
            return false; // never walk history out from under an open group
        }
        self.top_key = None;
        let Some(prev) = self.undo.pop() else {
            return false;
        };
        self.undo_est.pop(); // keep the 071 size cache parallel to `undo`
        self.redo.push(std::mem::replace(&mut self.doc, prev));
        self.rev += 1;
        true
    }

    /// Redo the last undone op. Returns false if nothing to redo.
    pub fn redo(&mut self) -> bool {
        if self.group.is_some() {
            return false;
        }
        self.top_key = None;
        let Some(next) = self.redo.pop() else {
            return false;
        };
        let prev = std::mem::replace(&mut self.doc, next);
        self.push_undo(prev); // 071: redo re-enters the undo stack through the SAME budgeted path
        self.rev += 1;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A simple, in-place-editable top-level paragraph carrying a NodeId and a one-run body.
    fn simple_para(id: u64, text: &str) -> Paragraph {
        Paragraph {
            id: Some(NodeId(id)),
            runs: vec![Run {
                char_ref: Some("0".into()),
                content: vec![Inline::Text(text.into())],
                ..Default::default()
            }],
            source: Some(ParaSource {
                span: (0, 0),
                simple: true,
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    /// A non-simple (structural) top-level paragraph — every in-place op must refuse it.
    fn structural_para(id: u64, text: &str) -> Paragraph {
        Paragraph {
            id: Some(NodeId(id)),
            runs: vec![Run {
                content: vec![Inline::Text(text.into())],
                ..Default::default()
            }],
            source: Some(ParaSource {
                span: (0, 0),
                simple: false,
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    fn doc_with(paras: Vec<Paragraph>) -> SemanticDoc {
        // Index 0 reserved as the default-shape sentinel, mirroring the real parser.
        let mut doc = SemanticDoc {
            char_shapes: vec![CharShape::default()],
            para_shapes: vec![ParaShape::default()],
            ..Default::default()
        };
        doc.sections.push(Section {
            blocks: paras.into_iter().map(Block::Paragraph).collect(),
            ..Default::default()
        });
        doc
    }

    fn bold() -> CharShape {
        CharShape {
            bold: true,
            ..Default::default()
        }
    }

    /// An appended table names its own holder paragraph shape, so the HWPX saver never lends it the shape
    /// of a neighbouring table's dropped anchor paragraph.
    #[test]
    fn an_appended_table_names_its_own_holder_para_shape() {
        let mut s = EditSession::new(doc_with(vec![simple_para(1, "가나다")]));
        s.do_op(&Op::AppendTable {
            section: 0,
            header: vec!["가".into()],
            rows: vec![vec!["나".into()]],
        })
        .unwrap();
        let Some(Block::Table(t)) = s.doc().sections[0].blocks.last() else {
            panic!("table")
        };
        assert!(t.holder_para_shape.is_some());
    }

    /// 덧붙인 표 · 글자처럼 취급 켜기가 호스트 줄 표지를 다룬다 — 다시 열면 글자처럼 취급 표는 호스트 줄에 실린 표로 읽힌다.
    #[test]
    fn appended_tables_sit_in_their_host_line_and_turning_inline_on_keeps_stored_lines() {
        let mut s = EditSession::new(doc_with(vec![simple_para(1, "가나다")]));
        s.do_op(&Op::AppendTable {
            section: 0,
            header: vec!["가".into()],
            rows: vec![vec!["나".into()]],
        })
        .unwrap();
        s.do_op(&Op::AppendRichTable {
            section: 0,
            rows: vec![vec![CellSpec::default()]],
        })
        .unwrap();
        let flags = |s: &EditSession| -> Vec<bool> {
            s.doc().sections[0]
                .blocks
                .iter()
                .filter_map(|b| match b {
                    Block::Table(t) => Some(t.in_host_line),
                    _ => None,
                })
                .collect()
        };
        assert_eq!(flags(&s), vec![true, true]);
        // 이미 호스트 줄에 실린 저장 줄 표는 글자처럼 취급을 다시 켜도 저장 표지를 잃지 않는다.
        if let Block::Table(t) = &mut s.doc_mut().sections[0].blocks[1] {
            t.host_line_stored = true;
            t.source_anchor_spacing_after = -600;
        }
        s.do_op(&Op::SetTableProps {
            section: 0,
            index: 1,
            path: None,
            props: TablePropsPatch {
                treat_as_char: Some(true),
                ..Default::default()
            },
        })
        .unwrap();
        let Block::Table(t) = &s.doc().sections[0].blocks[1] else {
            panic!("table")
        };
        assert!(t.in_host_line && t.host_line_stored && t.source_anchor_spacing_after == -600);
    }

    #[test]
    fn do_op_then_undo_redo_toggles_dirty() {
        let mut s = EditSession::new(doc_with(vec![simple_para(1, "가나다")]));
        assert!(!s.doc().any_dirty());
        assert!(!s.can_undo());

        s.do_op(&Op::SetCharPr {
            range: Range {
                start: NodeId(1),
                end: NodeId(1),
            },
            shape: bold(),
        })
        .unwrap();
        assert!(s.doc().any_dirty());
        assert!(s.can_undo() && !s.can_redo());

        assert!(s.undo());
        assert!(!s.doc().any_dirty()); // restored to the pristine parsed state
        assert!(!s.can_undo() && s.can_redo());

        assert!(s.redo());
        assert!(s.doc().any_dirty());
    }

    #[test]
    fn do_op_is_atomic_on_error() {
        // Range covers a simple para (1) AND a non-simple para (2). apply() marks para 1 dirty +
        // interns the shape BEFORE erroring on para 2 — do_op must roll the whole thing back.
        let mut s = EditSession::new(doc_with(vec![
            simple_para(1, "가"),
            structural_para(2, "나"),
        ]));
        let pools_before = s.doc().char_shapes.len();

        let err = s.do_op(&Op::SetCharPr {
            range: Range {
                start: NodeId(1),
                end: NodeId(2),
            },
            shape: bold(),
        });
        assert!(err.is_err());
        assert!(!s.doc().any_dirty(), "failed op must leave no dirty node");
        assert!(!s.can_undo(), "failed op must push no snapshot");
        assert_eq!(
            s.doc().char_shapes.len(),
            pools_before,
            "failed op must not grow the pool"
        );
    }

    #[test]
    fn multi_op_undo_redo_is_lifo() {
        let mut s = EditSession::new(doc_with(vec![
            simple_para(1, "가"),
            simple_para(2, "나"),
            simple_para(3, "다"),
        ]));
        for id in 1..=3u64 {
            s.do_op(&Op::SetCharPr {
                range: Range {
                    start: NodeId(id),
                    end: NodeId(id),
                },
                shape: bold(),
            })
            .unwrap();
        }
        // Undo all three → pristine; redo all three → fully applied.
        assert!(s.undo() && s.undo() && s.undo());
        assert!(!s.doc().any_dirty());
        assert!(!s.undo()); // empty
        assert!(s.redo() && s.redo() && s.redo());
        assert!(s.doc().any_dirty());
    }

    #[test]
    fn revision_bumps_on_every_mutation_not_on_failure() {
        let mut s = EditSession::new(doc_with(vec![
            simple_para(1, "가"),
            structural_para(2, "나"),
        ]));
        assert_eq!(s.revision(), 0);
        s.do_op(&Op::SetCharPr {
            range: Range {
                start: NodeId(1),
                end: NodeId(1),
            },
            shape: bold(),
        })
        .unwrap();
        assert_eq!(s.revision(), 1);
        s.do_ops(&[Op::SetCharPr {
            range: Range {
                start: NodeId(1),
                end: NodeId(1),
            },
            shape: bold(),
        }])
        .unwrap();
        assert_eq!(s.revision(), 2);
        assert!(s.undo());
        assert_eq!(s.revision(), 3, "undo is a revision change");
        assert!(s.redo());
        assert_eq!(s.revision(), 4);
        // A FAILED op must not bump the revision (doc unchanged).
        let r = s.do_op(&Op::SetCharPr {
            range: Range {
                start: NodeId(2),
                end: NodeId(2),
            },
            shape: bold(),
        });
        assert!(r.is_err());
        assert_eq!(s.revision(), 4, "failed op leaves the revision unchanged");
    }

    #[test]
    fn do_ops_is_one_atomic_undo_unit() {
        let mut s = EditSession::new(doc_with(vec![simple_para(1, "가"), simple_para(2, "나")]));
        // A batch of 2 ops commits as a SINGLE undo step.
        s.do_ops(&[
            Op::SetCharPr {
                range: Range {
                    start: NodeId(1),
                    end: NodeId(1),
                },
                shape: bold(),
            },
            Op::SetCharPr {
                range: Range {
                    start: NodeId(2),
                    end: NodeId(2),
                },
                shape: bold(),
            },
        ])
        .unwrap();
        assert!(s.doc().any_dirty());
        assert!(s.undo());
        assert!(!s.doc().any_dirty(), "one undo reverts the whole batch");
        assert!(!s.undo(), "the batch was a single undo unit");
    }

    #[test]
    fn prevalidated_snapshot_is_one_undo_unit() {
        let original = doc_with(vec![simple_para(1, "가"), simple_para(2, "나")]);
        let mut next = original.clone();
        apply(
            &mut next,
            &Op::SetCharPr {
                range: Range {
                    start: NodeId(1),
                    end: NodeId(1),
                },
                shape: bold(),
            },
        )
        .unwrap();

        let mut session = EditSession::new(original.clone());
        assert!(session.commit_prevalidated(next));
        assert_eq!(session.revision(), 1);
        assert!(session.doc().any_dirty());
        assert!(session.undo());
        assert!(!session.doc().any_dirty());
        assert!(
            !session.undo(),
            "snapshot commit creates exactly one undo unit"
        );
    }

    #[test]
    fn do_ops_rolls_back_the_whole_batch_on_error() {
        let mut s = EditSession::new(doc_with(vec![
            simple_para(1, "가"),
            structural_para(2, "나"),
        ]));
        let pools = s.doc().char_shapes.len();
        // Second op targets a non-simple para → the entire batch is rolled back.
        let r = s.do_ops(&[
            Op::SetCharPr {
                range: Range {
                    start: NodeId(1),
                    end: NodeId(1),
                },
                shape: bold(),
            },
            Op::SetCharPr {
                range: Range {
                    start: NodeId(2),
                    end: NodeId(2),
                },
                shape: bold(),
            },
        ]);
        assert!(r.is_err());
        assert!(!s.doc().any_dirty(), "failed batch leaves no dirty node");
        assert!(!s.can_undo(), "failed batch pushes no snapshot");
        assert_eq!(
            s.doc().char_shapes.len(),
            pools,
            "failed batch does not grow the pool"
        );
    }

    #[test]
    fn new_op_after_undo_clears_redo() {
        let mut s = EditSession::new(doc_with(vec![simple_para(1, "가"), simple_para(2, "나")]));
        s.do_op(&Op::SetCharPr {
            range: Range {
                start: NodeId(1),
                end: NodeId(1),
            },
            shape: bold(),
        })
        .unwrap();
        assert!(s.undo());
        assert!(s.can_redo());
        // A fresh op invalidates the redo future.
        s.do_op(&Op::SetCharPr {
            range: Range {
                start: NodeId(2),
                end: NodeId(2),
            },
            shape: bold(),
        })
        .unwrap();
        assert!(!s.can_redo());
    }

    #[test]
    fn history_limit_bounds_undo_depth() {
        let mut s = EditSession::with_limit(doc_with(vec![simple_para(1, "가")]), 2);
        for _ in 0..5 {
            s.do_op(&Op::SetCharPr {
                range: Range {
                    start: NodeId(1),
                    end: NodeId(1),
                },
                shape: bold(),
            })
            .unwrap();
        }
        // Only the last 2 snapshots are retained.
        assert!(s.undo() && s.undo());
        assert!(!s.undo());
    }

    // ---- issue 071: undo snapshot MEMORY budget ----

    /// ~1MB-per-snapshot doc: one simple paragraph carrying a 1MB ASCII run (the estimator counts
    /// `Inline::Text` by byte length, so each snapshot's estimate is ≥ 1MB).
    fn megabyte_doc() -> SemanticDoc {
        doc_with(vec![simple_para(1, &"x".repeat(1024 * 1024))])
    }

    fn touch(s: &mut EditSession, i: usize) {
        s.do_op(&Op::SetParagraphText {
            section: 0,
            block: 0,
            text: format!("{}{}", "x".repeat(1024 * 1024), i),
        })
        .unwrap();
    }

    #[test]
    fn budget_evicts_oldest_but_keeps_the_floor() {
        // 3MB budget over ~1MB snapshots → eviction engages, but never below MIN_UNDO_KEPT.
        let mut s = EditSession::with_budget(megabyte_doc(), 50, 3 * 1024 * 1024);
        for i in 0..10 {
            touch(&mut s, i);
        }
        assert_eq!(
            s.undo.len(),
            MIN_UNDO_KEPT,
            "floor holds under a starving budget"
        );
        assert_eq!(s.undo_est.len(), s.undo.len(), "size cache stays parallel");
        // Exactly the floor's worth of undos are available; the 5th honestly reports false.
        for _ in 0..MIN_UNDO_KEPT {
            assert!(s.undo());
        }
        assert!(!s.undo());
    }

    #[test]
    fn budget_leaves_small_docs_at_full_depth() {
        // A small doc's snapshots (~bytes) never reach the budget → depth = edit count (≤ limit).
        let mut s =
            EditSession::with_budget(doc_with(vec![simple_para(1, "가")]), 50, 3 * 1024 * 1024);
        for i in 0..10 {
            s.do_op(&Op::SetParagraphText {
                section: 0,
                block: 0,
                text: format!("본문 {i}"),
            })
            .unwrap();
        }
        assert_eq!(s.undo.len(), 10, "small docs keep every snapshot");
    }

    #[test]
    fn zero_budget_means_unbounded_bytes_count_limit_only() {
        // `with_limit` (budget 0) must behave exactly as before 071 — count cap only.
        let mut s = EditSession::with_limit(megabyte_doc(), 6);
        for i in 0..10 {
            touch(&mut s, i);
        }
        assert_eq!(s.undo.len(), 6, "no byte eviction without a budget");
    }

    #[test]
    fn undo_redo_keep_the_size_cache_parallel_under_budget() {
        let mut s = EditSession::with_budget(megabyte_doc(), 50, 3 * 1024 * 1024);
        for i in 0..6 {
            touch(&mut s, i);
        }
        assert!(s.undo() && s.undo());
        assert_eq!(s.undo_est.len(), s.undo.len());
        assert!(s.redo() && s.redo()); // redo re-enters through the budgeted push path
        assert_eq!(s.undo_est.len(), s.undo.len());
        assert!(
            s.undo.len() >= MIN_UNDO_KEPT && s.undo.len() <= 4,
            "budget still enforced after redo"
        );
    }

    #[test]
    fn estimator_tracks_dominant_text_heap() {
        let small = doc_with(vec![simple_para(1, "가")]).approx_heap_bytes();
        let big = megabyte_doc().approx_heap_bytes();
        assert!(
            big >= 1024 * 1024,
            "1MB of run text must be counted, got {big}"
        );
        assert!(big > small * 100, "estimate must scale with content");
    }

    // ---- Phase 4: SetRunCharPr run-splitting (Korean / UTF-8 safety) ----

    /// A multi-run paragraph from two Korean runs, char_ref Some("0"), char_shape 0.
    fn multirun_para(id: u64, parts: &[&str]) -> Paragraph {
        Paragraph {
            id: Some(NodeId(id)),
            runs: parts
                .iter()
                .map(|t| Run {
                    char_ref: Some("0".into()),
                    content: vec![Inline::Text((*t).into())],
                    ..Default::default()
                })
                .collect(),
            source: Some(ParaSource {
                span: (0, 0),
                simple: true,
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    fn run_texts(p: &Paragraph) -> Vec<String> {
        p.runs.iter().map(run_text).collect()
    }

    fn para_of(doc: &SemanticDoc, id: u64) -> &Paragraph {
        doc.sections[0]
            .blocks
            .iter()
            .find_map(|b| match b {
                Block::Paragraph(p) if p.id == Some(NodeId(id)) => Some(p),
                _ => None,
            })
            .unwrap()
    }

    #[test]
    fn setruncharpr_splits_across_runs_on_codepoint_boundaries() {
        // '가나다'|'라마바' (chars 0..6); format [1,4) → '가' | '나다' | '라' | '마바'.
        let mut doc = doc_with(vec![multirun_para(1, &["가나다", "라마바"])]);
        apply(
            &mut doc,
            &Op::SetRunCharPr {
                para: NodeId(1),
                start: 1,
                end: 4,
                shape: bold(),
            },
        )
        .unwrap();
        let p = para_of(&doc, 1);
        assert_eq!(run_texts(p), vec!["가", "나다", "라", "마바"]);
        // The two middle runs carry the interned bold shape; the outer two stay default + char_ref "0".
        let bold_idx = doc.char_shapes.iter().position(|s| *s == bold()).unwrap();
        let p = para_of(&doc, 1);
        assert_eq!(p.runs[1].char_shape, bold_idx);
        assert_eq!(p.runs[2].char_shape, bold_idx);
        assert_eq!(p.runs[0].char_shape, 0);
        assert_eq!(p.runs[3].char_shape, 0);
        assert_eq!(p.runs[0].char_ref.as_deref(), Some("0"));
        assert_eq!(p.runs[3].char_ref.as_deref(), Some("0"));
        // Concatenation is preserved exactly.
        assert_eq!(run_texts(p).concat(), "가나다라마바");
        assert!(p.dirty.is_dirty());
    }

    #[test]
    fn setruncharpr_mid_single_run_makes_three_runs() {
        let mut doc = doc_with(vec![multirun_para(1, &["가나다"])]);
        apply(
            &mut doc,
            &Op::SetRunCharPr {
                para: NodeId(1),
                start: 1,
                end: 2,
                shape: bold(),
            },
        )
        .unwrap();
        assert_eq!(run_texts(para_of(&doc, 1)), vec!["가", "나", "다"]);
    }

    #[test]
    fn setruncharpr_whole_run_keeps_run_count() {
        let mut doc = doc_with(vec![multirun_para(1, &["가나다", "라마바"])]);
        apply(
            &mut doc,
            &Op::SetRunCharPr {
                para: NodeId(1),
                start: 0,
                end: 3,
                shape: bold(),
            },
        )
        .unwrap();
        let p = para_of(&doc, 1);
        assert_eq!(run_texts(p), vec!["가나다", "라마바"]);
        let bold_idx = doc.char_shapes.iter().position(|s| *s == bold()).unwrap();
        assert_eq!(para_of(&doc, 1).runs[0].char_shape, bold_idx);
        assert_eq!(para_of(&doc, 1).runs[1].char_shape, 0);
    }

    #[test]
    fn setruncharpr_empty_and_invalid_selections() {
        // start == end → Ok, no change, not dirty.
        let mut doc = doc_with(vec![multirun_para(1, &["가나"])]);
        apply(
            &mut doc,
            &Op::SetRunCharPr {
                para: NodeId(1),
                start: 1,
                end: 1,
                shape: bold(),
            },
        )
        .unwrap();
        assert!(!para_of(&doc, 1).dirty.is_dirty());
        assert_eq!(run_texts(para_of(&doc, 1)), vec!["가나"]);

        // start > end → Err.
        let mut doc = doc_with(vec![multirun_para(1, &["가나"])]);
        assert!(apply(
            &mut doc,
            &Op::SetRunCharPr {
                para: NodeId(1),
                start: 2,
                end: 1,
                shape: bold()
            }
        )
        .is_err());

        // end past text end → clamps to the run end (formats the tail).
        let mut doc = doc_with(vec![multirun_para(1, &["가나"])]);
        apply(
            &mut doc,
            &Op::SetRunCharPr {
                para: NodeId(1),
                start: 0,
                end: 99,
                shape: bold(),
            },
        )
        .unwrap();
        assert_eq!(run_texts(para_of(&doc, 1)), vec!["가나"]);
    }

    #[test]
    fn setruncharpr_leading_empty_run_not_reformatted() {
        // ['', '가나'] format [0,1) → empty run stays default, '가' gets bold, '나' stays.
        let mut doc = doc_with(vec![multirun_para(1, &["", "가나"])]);
        apply(
            &mut doc,
            &Op::SetRunCharPr {
                para: NodeId(1),
                start: 0,
                end: 1,
                shape: bold(),
            },
        )
        .unwrap();
        let bold_idx = doc.char_shapes.iter().position(|s| *s == bold()).unwrap();
        let p = para_of(&doc, 1);
        assert_eq!(run_texts(p).concat(), "가나");
        // The empty run (index 0) must NOT be reformatted.
        assert_eq!(
            p.runs[0].char_shape, 0,
            "empty boundary run keeps its shape"
        );
        assert!(
            p.runs.iter().any(|r| r.char_shape == bold_idx),
            "the '가' got bold"
        );
    }

    #[test]
    fn setruncharpr_refuses_non_simple_and_missing() {
        let mut doc = doc_with(vec![structural_para(1, "가나")]);
        assert!(apply(
            &mut doc,
            &Op::SetRunCharPr {
                para: NodeId(1),
                start: 0,
                end: 1,
                shape: bold()
            }
        )
        .is_err());
        let mut doc = doc_with(vec![simple_para(1, "가")]);
        assert!(apply(
            &mut doc,
            &Op::SetRunCharPr {
                para: NodeId(99),
                start: 0,
                end: 1,
                shape: bold()
            }
        )
        .is_err());
    }

    // ---- Phase 5: InsertText / DeleteRange (Caret char-offset addressing) ----

    fn caret(node: u64, offset: usize) -> Caret {
        Caret {
            node: NodeId(node),
            offset,
        }
    }

    #[test]
    fn inserttext_mid_run_inherits_formatting_and_keeps_codepoints() {
        // '가나다' insert '한글' at char offset 2 → '가나한글다' in one run.
        let mut doc = doc_with(vec![simple_para(1, "가나다")]);
        apply(
            &mut doc,
            &Op::InsertText {
                at: caret(1, 2),
                text: "한글".into(),
            },
        )
        .unwrap();
        assert_eq!(run_texts(para_of(&doc, 1)).concat(), "가나한글다");
        assert!(para_of(&doc, 1).dirty.is_dirty());
    }

    #[test]
    fn inserttext_across_run_boundary_attaches_left() {
        // ['가나','다라'] insert 'X' at offset 2 (the boundary) → attaches to the LEFT run.
        let mut doc = doc_with(vec![multirun_para(1, &["가나", "다라"])]);
        apply(
            &mut doc,
            &Op::InsertText {
                at: caret(1, 2),
                text: "X".into(),
            },
        )
        .unwrap();
        let p = para_of(&doc, 1);
        assert_eq!(run_texts(p).concat(), "가나X다라");
        assert_eq!(
            run_texts(p)[0],
            "가나X",
            "boundary insert lands in the left run"
        );
    }

    #[test]
    fn inserttext_strips_control_chars() {
        let mut doc = doc_with(vec![simple_para(1, "가")]);
        apply(
            &mut doc,
            &Op::InsertText {
                at: caret(1, 1),
                text: "A\u{0}B\u{1}\tC".into(),
            },
        )
        .unwrap();
        // NUL and C0 (0x01) stripped; tab kept.
        assert_eq!(run_texts(para_of(&doc, 1)).concat(), "가AB\tC");
    }

    #[test]
    fn inserttext_into_empty_paragraph_and_out_of_range() {
        let mut doc = doc_with(vec![Paragraph {
            id: Some(NodeId(1)),
            runs: vec![],
            source: Some(ParaSource {
                span: (0, 0),
                simple: true,
                ..Default::default()
            }),
            ..Default::default()
        }]);
        apply(
            &mut doc,
            &Op::InsertText {
                at: caret(1, 0),
                text: "시작".into(),
            },
        )
        .unwrap();
        assert_eq!(run_texts(para_of(&doc, 1)).concat(), "시작");

        // out-of-range offset errors (never clamps into another paragraph)
        let mut doc = doc_with(vec![simple_para(1, "가나")]);
        assert!(apply(
            &mut doc,
            &Op::InsertText {
                at: caret(1, 5),
                text: "X".into()
            }
        )
        .is_err());
    }

    #[test]
    fn deleterange_within_and_across_runs() {
        // single run: '가나다라' delete [1,3) → '가라'
        let mut doc = doc_with(vec![simple_para(1, "가나다라")]);
        apply(
            &mut doc,
            &Op::DeleteRange {
                start: caret(1, 1),
                end: caret(1, 3),
            },
        )
        .unwrap();
        assert_eq!(run_texts(para_of(&doc, 1)).concat(), "가라");

        // across runs: ['가나','다라','마바'] delete [1,5) → '가' + '' + '바' = '가바'
        let mut doc = doc_with(vec![multirun_para(1, &["가나", "다라", "마바"])]);
        apply(
            &mut doc,
            &Op::DeleteRange {
                start: caret(1, 1),
                end: caret(1, 5),
            },
        )
        .unwrap();
        assert_eq!(run_texts(para_of(&doc, 1)).concat(), "가바");
    }

    #[test]
    fn deleterange_full_paragraph_leaves_empty_run() {
        let mut doc = doc_with(vec![simple_para(1, "가나다")]);
        apply(
            &mut doc,
            &Op::DeleteRange {
                start: caret(1, 0),
                end: caret(1, 3),
            },
        )
        .unwrap();
        let p = para_of(&doc, 1);
        assert_eq!(run_texts(p).concat(), "");
        assert!(
            !p.runs.is_empty(),
            "a run remains (re-emittable empty paragraph)"
        );
    }

    #[test]
    fn deleterange_invalid_inputs() {
        // start > end
        let mut doc = doc_with(vec![simple_para(1, "가나다")]);
        assert!(apply(
            &mut doc,
            &Op::DeleteRange {
                start: caret(1, 2),
                end: caret(1, 1)
            }
        )
        .is_err());
        // empty range = no-op (not dirty)
        let mut doc = doc_with(vec![simple_para(1, "가나다")]);
        apply(
            &mut doc,
            &Op::DeleteRange {
                start: caret(1, 1),
                end: caret(1, 1),
            },
        )
        .unwrap();
        assert!(!para_of(&doc, 1).dirty.is_dirty());
        // cross-paragraph delete refused
        let mut doc = doc_with(vec![simple_para(1, "가"), simple_para(2, "나")]);
        assert!(apply(
            &mut doc,
            &Op::DeleteRange {
                start: caret(1, 0),
                end: caret(2, 1)
            }
        )
        .is_err());
    }

    // ---- vibe-docs: anchored, positional edits ----

    fn run_spec(text: &str) -> RunSpec {
        RunSpec {
            text: text.into(),
            ..Default::default()
        }
    }

    /// Text of the i-th top-level paragraph block of section 0 (panics if it isn't a paragraph).
    fn block_para_text(doc: &SemanticDoc, i: usize) -> String {
        match &doc.sections[0].blocks[i] {
            Block::Paragraph(p) => run_texts(p).concat(),
            _ => panic!("block {i} is not a paragraph"),
        }
    }

    #[test]
    fn insert_paragraph_at_shifts_later_blocks_and_appends_at_len() {
        let mut doc = doc_with(vec![simple_para(1, "첫"), simple_para(2, "끝")]);
        // insert "목차" between them (index 1)
        apply(
            &mut doc,
            &Op::InsertParagraphAt {
                section: 0,
                index: 1,
                runs: vec![run_spec("목차")],
                para: ParaSpec::default(),
                para_like: None,
            },
        )
        .unwrap();
        assert_eq!(block_para_text(&doc, 0), "첫");
        assert_eq!(block_para_text(&doc, 1), "목차");
        assert_eq!(block_para_text(&doc, 2), "끝");
        // index == len appends
        let n = doc.sections[0].blocks.len();
        apply(
            &mut doc,
            &Op::InsertParagraphAt {
                section: 0,
                index: n,
                runs: vec![run_spec("맨끝")],
                para: ParaSpec::default(),
                para_like: None,
            },
        )
        .unwrap();
        assert_eq!(block_para_text(&doc, n), "맨끝");
        // past the end errors
        assert!(apply(
            &mut doc,
            &Op::InsertParagraphAt {
                section: 0,
                index: 999,
                runs: vec![run_spec("x")],
                para: ParaSpec::default(),
                para_like: None,
            }
        )
        .is_err());
    }

    /// The REAL page-4 개요 list of `apps/hwp-lab/public/samples/sample-8p.hwp` (예비창업패키지 양식),
    /// measured from the lifted IR: 6–8pt EMPTY spacer paragraphs alternating with the 14pt "◦" and
    /// 12pt "-" marker paragraphs, every one of them on the same −6014 hanging indent (para_shape 66).
    fn bullet_list_doc() -> SemanticDoc {
        let mut doc = SemanticDoc {
            char_shapes: vec![CharShape::default()],
            para_shapes: vec![ParaShape::default()],
            ..Default::default()
        };
        // 0 = default sentinel; 1 = 8pt spacer, 2 = 14pt "◦", 3 = 6pt spacer, 4 = 12pt "-".
        for h in [800, 1400, 600, 1200] {
            doc.char_shapes.push(CharShape {
                height: h,
                ..Default::default()
            });
        }
        doc.para_shapes.push(ParaShape {
            indent: -6014,
            ..Default::default()
        });
        let para = |cs: usize, text: &str| {
            Block::Paragraph(Paragraph {
                runs: vec![Run {
                    char_shape: cs,
                    content: vec![Inline::Text(text.into())],
                    ..Default::default()
                }],
                para_shape: 1,
                source: Some(ParaSource {
                    span: (0, 0),
                    simple: true,
                    ..Default::default()
                }),
                ..Default::default()
            })
        };
        doc.sections.push(Section {
            blocks: vec![
                para(1, ""),      // b0 — 8pt spacer
                para(2, " ◦ "),   // b1 — the ◦ bullet line (14pt)
                para(3, ""),      // b2 — 6pt spacer
                para(4, "   - "), // b3 — the - bullet line (12pt)
                para(3, ""),      // b4 — 6pt spacer
            ],
            ..Default::default()
        });
        doc
    }

    #[test]
    fn insert_paragraph_at_inherits_the_bullet_neighbour_shape() {
        // 불릿 채움 회귀: an UNSTYLED InsertParagraphAt inside a 개요 list used to synthesize a
        // height-0 CharShape (→ the typesetter's 10pt fallback) on the DEFAULT ParaShape (indent 0),
        // so the new line rendered smaller than the 12–14pt form text and hung at the margin instead
        // of on the bullet's −6014 indent. It must inherit the nearest text-bearing neighbour.
        let mut doc = bullet_list_doc();
        apply(
            &mut doc,
            &Op::InsertParagraphAt {
                section: 0,
                index: 2, // right after the "◦" line (b1), before the 6pt spacer
                runs: vec![run_spec("오또케는 반려동물 응급 대응 공백을 해소한다")],
                para: ParaSpec::default(),
                para_like: None,
            },
        )
        .unwrap();
        let Block::Paragraph(p) = &doc.sections[0].blocks[2] else {
            panic!("inserted block is not a paragraph");
        };
        assert_eq!(
            doc.char_shapes[p.runs[0].char_shape].height, 1400,
            "unstyled insert must inherit the ◦ bullet's 14pt, not the height-0 default"
        );
        assert_eq!(
            doc.para_shapes[p.para_shape].indent, -6014,
            "unstyled insert must inherit the list's hanging indent, not indent 0"
        );
    }

    #[test]
    fn insert_paragraph_at_skips_a_blank_spacer_when_inheriting() {
        // The neighbour search must not latch onto the 6pt/8pt BLANK spacer lines a form uses for
        // vertical gaps — inheriting those is the very "아주 작게 렌더" failure being fixed.
        let mut doc = bullet_list_doc();
        apply(
            &mut doc,
            &Op::InsertParagraphAt {
                section: 0,
                index: 5, // append at the end — the block before it (b4) is a 6pt EMPTY spacer
                runs: vec![run_spec("추가 항목")],
                para: ParaSpec::default(),
                para_like: None,
            },
        )
        .unwrap();
        let Block::Paragraph(p) = &doc.sections[0].blocks[5] else {
            panic!("inserted block is not a paragraph");
        };
        assert_eq!(
            doc.char_shapes[p.runs[0].char_shape].height, 1200,
            "must skip the 6pt blank spacer and inherit the 12pt '-' bullet line"
        );
    }

    #[test]
    fn insert_paragraph_at_keeps_explicit_formatting() {
        // Explicit wins: a spec that NAMES a size/align is never overridden by the neighbour.
        let mut doc = bullet_list_doc();
        apply(
            &mut doc,
            &Op::InsertParagraphAt {
                section: 0,
                index: 2,
                runs: vec![RunSpec {
                    text: "명시 서식".into(),
                    size_pt: Some(9.0),
                    ..Default::default()
                }],
                para: ParaSpec {
                    align: Some("center".into()),
                    ..Default::default()
                },
                para_like: None,
            },
        )
        .unwrap();
        let Block::Paragraph(p) = &doc.sections[0].blocks[2] else {
            panic!("inserted block is not a paragraph");
        };
        assert_eq!(doc.char_shapes[p.runs[0].char_shape].height, 900);
        assert_eq!(
            doc.para_shapes[p.para_shape].align,
            hwp_model::prelude::HorizontalAlign::Center
        );
    }

    #[test]
    fn set_paragraph_text_keeps_the_targets_own_shape_but_rescues_a_synthesized_one() {
        // (a) The bullet line's OWN 14pt shape survives a fill — Hancom's behaviour when you type
        //     into an existing line, and what the 원 양식 needs.
        let mut doc = bullet_list_doc();
        apply(
            &mut doc,
            &Op::SetParagraphText {
                section: 0,
                block: 1,
                text: " ◦ 오또케 서비스 개요".into(),
            },
        )
        .unwrap();
        let Block::Paragraph(p) = &doc.sections[0].blocks[1] else {
            panic!()
        };
        assert_eq!(doc.char_shapes[p.runs[0].char_shape].height, 1400);

        // (b) A paragraph with NO usable size (a synthesized/height-0 one) falls through to the
        //     nearest text-bearing neighbour instead of committing at the 10pt fallback.
        let mut doc = bullet_list_doc();
        if let Block::Paragraph(p) = &mut doc.sections[0].blocks[2] {
            p.runs[0].char_shape = 0; // the height-0 default sentinel
        }
        apply(
            &mut doc,
            &Op::SetParagraphText {
                section: 0,
                block: 2,
                text: "합성 문단 채움".into(),
            },
        )
        .unwrap();
        let Block::Paragraph(p) = &doc.sections[0].blocks[2] else {
            panic!()
        };
        assert_eq!(
            doc.char_shapes[p.runs[0].char_shape].height, 1400,
            "a height-0 paragraph must inherit the neighbour's size, not stay sizeless"
        );
    }

    #[test]
    fn insert_table_at_anchor_after_table_of_contents() {
        // "목차 아래에 표 만들어줘": find the 목차 block, insert a table right after it.
        let mut doc = doc_with(vec![simple_para(1, "목차"), simple_para(2, "본문")]);
        let cell = |t: &str| CellSpec {
            text: t.into(),
            ..Default::default()
        };
        apply(
            &mut doc,
            &Op::InsertTableAt {
                opts: Default::default(),
                section: 0,
                index: 1,
                rows: vec![vec![cell("항목"), cell("내용")], vec![cell("A"), cell("B")]],
            },
        )
        .unwrap();
        assert_eq!(block_para_text(&doc, 0), "목차");
        match &doc.sections[0].blocks[1] {
            Block::Table(t) => {
                assert_eq!((t.rows, t.cols), (2, 2));
            }
            _ => panic!("expected a table after 목차"),
        }
        assert_eq!(block_para_text(&doc, 2), "본문");
    }

    #[test]
    fn inserted_table_has_explicit_col_widths_and_outer_margins() {
        // A chat-inserted table must carry explicit equal-split col_widths (so it doesn't reflow to a
        // different grid than the doc's parsed tables) and a small outer margin (so it doesn't abut
        // the neighbouring block). Regression for the "3 tables stuck together with weird borders".
        let mut doc = doc_with(vec![simple_para(1, "팀 구성")]);
        let cell = |t: &str| CellSpec {
            text: t.into(),
            ..Default::default()
        };
        apply(
            &mut doc,
            &Op::InsertTableAt {
                opts: Default::default(),
                section: 0,
                index: 1,
                rows: vec![vec![cell("번호"), cell("이름"), cell("역할"), cell("비고")]],
            },
        )
        .unwrap();
        match &doc.sections[0].blocks[1] {
            Block::Table(t) => {
                assert_eq!(t.cols, 4);
                assert_eq!(
                    t.col_widths.len(),
                    t.cols,
                    "col_widths has one entry per column"
                );
                assert!(
                    t.col_widths.iter().all(|&w| w > 0),
                    "all column widths positive (no auto-layout fallback)"
                );
                assert!(
                    t.outer_margin_top > 0 && t.outer_margin_bottom > 0,
                    "outer gap so it doesn't abut"
                );
            }
            _ => panic!("expected a table"),
        }
    }

    #[test]
    fn insert_table_at_cells_get_a_spacing_free_non_default_para_shape_430() {
        // A body on the engine-default para shape (no line spacing at all) + a spaced list paragraph.
        // The new cells must get a NON-default shape (the default one is what the HWPX export maps back
        // to the section's last body paraPr) with 0 spacing and the 160% fallback line spacing, and
        // never the spaced neighbour's shape.
        let mut doc = doc_with(vec![simple_para(1, "앞"), simple_para(2, "뒤")]);
        doc.para_shapes.push(ParaShape {
            space_before: 1200,
            space_after: 300,
            indent: -6014,
            ..Default::default()
        });
        if let Block::Paragraph(p) = &mut doc.sections[0].blocks[1] {
            p.para_shape = 1;
        }
        let cell = |t: &str| CellSpec {
            text: t.into(),
            ..Default::default()
        };
        apply(
            &mut doc,
            &Op::InsertTableAt {
                opts: Default::default(),
                section: 0,
                index: 1,
                rows: vec![vec![cell("가"), cell("나")]],
            },
        )
        .unwrap();
        let Block::Table(t) = &doc.sections[0].blocks[1] else {
            panic!("table")
        };
        for c in &t.cells {
            let Block::Paragraph(p) = &c.blocks[0] else {
                panic!("cell paragraph")
            };
            let ps = &doc.para_shapes[p.para_shape];
            assert!(!ps.is_default(), "never the default (export → body paraPr)");
            assert_eq!((ps.space_before, ps.space_after, ps.indent), (0, 0, 0));
            assert_eq!(
                (ps.line_spacing_type, ps.line_spacing_value),
                (LineSpacingType::Percent, 160)
            );
        }
    }

    #[test]
    fn insert_image_at_embeds_bindata_and_references_it() {
        let mut doc = doc_with(vec![simple_para(1, "여기")]);
        let png = vec![0x89, b'P', b'N', b'G', 1, 2, 3];
        apply(
            &mut doc,
            &Op::InsertImageAt {
                section: 0,
                index: 1,
                bytes: png.clone(),
                kind: "png".into(),
                width: 1000,
                height: 800,
            },
        )
        .unwrap();
        assert_eq!(doc.bin_data.len(), 1);
        assert_eq!(doc.bin_data[0].bytes, png);
        let bin_ref = doc.bin_data[0].bin_ref.clone();
        match &doc.sections[0].blocks[1] {
            Block::Paragraph(p) => match &p.runs[0].content[0] {
                Inline::Image(img) => {
                    assert_eq!(img.bin_ref, bin_ref);
                    assert_eq!((img.width, img.height), (1000, 800));
                }
                _ => panic!("expected an image inline"),
            },
            _ => panic!("expected an image paragraph"),
        }
        // empty bytes refused
        assert!(apply(
            &mut doc,
            &Op::InsertImageAt {
                section: 0,
                index: 1,
                bytes: vec![],
                kind: "png".into(),
                width: 1,
                height: 1,
            }
        )
        .is_err());
    }

    fn chart_series(name: &str, values: &[f64]) -> ChartSeries {
        ChartSeries {
            name: name.into(),
            values: values.to_vec(),
        }
    }

    #[test]
    fn insert_chart_at_inserts_a_chart_block_with_generated_svg() {
        let mut doc = doc_with(vec![simple_para(1, "제목"), simple_para(2, "본문")]);
        apply(
            &mut doc,
            &Op::InsertChartAt {
                section: 0,
                index: 1,
                chart: ChartSpec {
                    kind: "bar".into(),
                    title: Some("연도별 매출".into()),
                    categories: vec!["2024".into(), "2025".into(), "2026".into()],
                    series: vec![chart_series("매출", &[10.0, 18.0, 30.0])],
                    width: None,
                    height: None,
                },
            },
        )
        .unwrap();
        assert_eq!(doc.sections[0].blocks.len(), 3, "one new block inserted");
        match &doc.sections[0].blocks[1] {
            Block::Paragraph(p) => match &p.runs[0].content[0] {
                Inline::Chart(c) => {
                    // Default 400×260 px box → HWPUNIT (×75). Reserved in BOTH place_doc + NaiveLayout.
                    assert_eq!((c.width, c.height), (30000, 19500));
                    let svg = c.rendered_svg.as_deref().expect("a generated SVG fragment");
                    assert!(
                        svg.contains("hwp-gen-chart") && svg.contains("<rect"),
                        "bar chart SVG rides the PaintOp::Image.svg channel: {svg}"
                    );
                    assert!(svg.contains("연도별 매출") && svg.contains("2025"));
                }
                other => panic!("expected an Inline::Chart, got {other:?}"),
            },
            _ => panic!("expected a chart paragraph"),
        }
        // The insert shifted the later block down.
        assert_eq!(block_para_text(&doc, 2), "본문");
    }

    #[test]
    fn insert_chart_at_honors_size_and_type() {
        let mut doc = doc_with(vec![simple_para(1, "x")]);
        apply(
            &mut doc,
            &Op::InsertChartAt {
                section: 0,
                index: 0,
                chart: ChartSpec {
                    kind: "pie".into(),
                    title: None,
                    categories: vec!["a".into(), "b".into()],
                    series: vec![chart_series("s", &[3.0, 1.0])],
                    width: Some(300.0),
                    height: Some(300.0),
                },
            },
        )
        .unwrap();
        match &doc.sections[0].blocks[0] {
            Block::Paragraph(p) => match &p.runs[0].content[0] {
                Inline::Chart(c) => {
                    assert_eq!((c.width, c.height), (22500, 22500), "300px → 22500 HWPUNIT");
                    assert!(
                        c.rendered_svg.as_deref().unwrap().contains("<path"),
                        "pie slices are arc paths"
                    );
                }
                _ => panic!("expected a chart inline"),
            },
            _ => panic!("expected a chart paragraph"),
        }
    }

    #[test]
    fn insert_chart_at_rejects_bad_specs_without_mutating() {
        let mut doc = doc_with(vec![simple_para(1, "x")]);
        let op = |kind: &str, cats: &[&str], series: Vec<ChartSeries>| Op::InsertChartAt {
            section: 0,
            index: 1,
            chart: ChartSpec {
                kind: kind.into(),
                title: None,
                categories: cats.iter().map(|s| s.to_string()).collect(),
                series,
                width: None,
                height: None,
            },
        };
        // unknown type / empty categories / empty series / ragged series → honest error.
        assert!(apply(
            &mut doc,
            &op("donut", &["a"], vec![chart_series("s", &[1.0])])
        )
        .is_err());
        assert!(apply(&mut doc, &op("bar", &[], vec![chart_series("s", &[])])).is_err());
        assert!(apply(&mut doc, &op("bar", &["a"], vec![])).is_err());
        assert!(apply(
            &mut doc,
            &op("bar", &["a"], vec![chart_series("s", &[1.0, 2.0])])
        )
        .is_err());
        // No rejected op inserted a block.
        assert_eq!(doc.sections[0].blocks.len(), 1);
    }

    #[test]
    fn delete_block_removes_and_bounds_check() {
        let mut doc = doc_with(vec![
            simple_para(1, "가"),
            simple_para(2, "나"),
            simple_para(3, "다"),
        ]);
        apply(
            &mut doc,
            &Op::DeleteBlock {
                section: 0,
                index: 1,
            },
        )
        .unwrap();
        assert_eq!(doc.sections[0].blocks.len(), 2);
        assert_eq!(block_para_text(&doc, 0), "가");
        assert_eq!(block_para_text(&doc, 1), "다");
        assert!(apply(
            &mut doc,
            &Op::DeleteBlock {
                section: 0,
                index: 9
            }
        )
        .is_err());
    }

    #[test]
    fn move_block_reorders_forward_and_backward() {
        // [가,나,다,라] move block 0 → slot 2 (over the ORIGINAL list, i.e. before original idx 2 "다").
        // Remove 가 → [나,다,라]; the target rebases past the removed slot → 가 lands before 다 → [나,가,다,라].
        let mut doc = doc_with(vec![
            simple_para(1, "가"),
            simple_para(2, "나"),
            simple_para(3, "다"),
            simple_para(4, "라"),
        ]);
        apply(
            &mut doc,
            &Op::MoveBlock {
                section: 0,
                from: 0,
                to: 2,
            },
        )
        .unwrap();
        assert_eq!(
            (0..4).map(|i| block_para_text(&doc, i)).collect::<Vec<_>>(),
            vec!["나", "가", "다", "라"],
        );
        // now [나,가,다,라]: move block 3 → slot 0 (backward) → 라 to the front → [라,나,가,다].
        apply(
            &mut doc,
            &Op::MoveBlock {
                section: 0,
                from: 3,
                to: 0,
            },
        )
        .unwrap();
        assert_eq!(
            (0..4).map(|i| block_para_text(&doc, i)).collect::<Vec<_>>(),
            vec!["라", "나", "가", "다"],
        );
        // to == len appends to the end: move block 0 (라) to slot 4 → [나,가,다,라].
        apply(
            &mut doc,
            &Op::MoveBlock {
                section: 0,
                from: 0,
                to: 4,
            },
        )
        .unwrap();
        assert_eq!(block_para_text(&doc, 3), "라");
        // bounds + no-op
        assert!(apply(
            &mut doc,
            &Op::MoveBlock {
                section: 0,
                from: 9,
                to: 0
            }
        )
        .is_err());
        assert!(apply(
            &mut doc,
            &Op::MoveBlock {
                section: 0,
                from: 0,
                to: 9
            }
        )
        .is_err());
    }

    #[test]
    fn move_block_is_one_undo_unit_and_restores_order() {
        // A table drag-to-move emits one MoveBlock; a single undo restores the original block order.
        let cell = |t: &str| CellSpec {
            text: t.into(),
            ..Default::default()
        };
        let mut s = EditSession::new(doc_with(vec![simple_para(1, "앞"), simple_para(2, "뒤")]));
        // Seed a table at the end (index 2), as its own undo step.
        s.do_op(&Op::InsertTableAt {
            opts: Default::default(),
            section: 0,
            index: 2,
            rows: vec![vec![cell("표")]],
        })
        .unwrap();
        // Drag it to the front: MoveBlock 2 → 0 (one undo unit).
        s.do_op(&Op::MoveBlock {
            section: 0,
            from: 2,
            to: 0,
        })
        .unwrap();
        assert!(
            matches!(s.doc().sections[0].blocks[0], Block::Table(_)),
            "table moved to the front"
        );
        assert_eq!(block_para_text(s.doc(), 1), "앞");
        // One undo puts the table back at the end.
        assert!(s.undo());
        assert!(
            matches!(s.doc().sections[0].blocks[2], Block::Table(_)),
            "undo restores the table at the end"
        );
        assert_eq!(block_para_text(s.doc(), 0), "앞");
    }

    #[test]
    fn set_image_size_resizes_the_anchored_image() {
        // Insert an image, then resize it — the overlay's pointerup commit.
        let mut doc = doc_with(vec![simple_para(1, "여기")]);
        let png = vec![0x89, b'P', b'N', b'G', 1, 2, 3];
        apply(
            &mut doc,
            &Op::InsertImageAt {
                section: 0,
                index: 1,
                bytes: png,
                kind: "png".into(),
                width: 1000,
                height: 800,
            },
        )
        .unwrap();
        apply(
            &mut doc,
            &Op::SetImageSize {
                section: 0,
                index: 1,
                width: 2500,
                height: 1600,
            },
        )
        .unwrap();
        match &doc.sections[0].blocks[1] {
            Block::Paragraph(p) => match &p.runs[0].content[0] {
                Inline::Image(img) => assert_eq!((img.width, img.height), (2500, 1600)),
                _ => panic!("expected an image inline"),
            },
            _ => panic!("expected an image paragraph"),
        }
        // Non-positive dims refused; a non-image block refused; out-of-range refused.
        assert!(apply(
            &mut doc,
            &Op::SetImageSize {
                section: 0,
                index: 1,
                width: 0,
                height: 10
            }
        )
        .is_err());
        assert!(apply(
            &mut doc,
            &Op::SetImageSize {
                section: 0,
                index: 0,
                width: 10,
                height: 10
            }
        )
        .is_err());
        assert!(apply(
            &mut doc,
            &Op::SetImageSize {
                section: 0,
                index: 9,
                width: 10,
                height: 10
            }
        )
        .is_err());
    }

    #[test]
    fn image_move_is_one_undo_unit_via_delete_plus_insert() {
        // "Move" = DeleteBlock + InsertImageAt batched in one do_ops → a single undoable op.
        let mut s = EditSession::new(doc_with(vec![simple_para(1, "앞"), simple_para(2, "뒤")]));
        let png = vec![0x89, b'P', b'N', b'G', 9];
        // Seed an image at index 1, as its own undo step.
        s.do_op(&Op::InsertImageAt {
            section: 0,
            index: 1,
            bytes: png.clone(),
            kind: "png".into(),
            width: 900,
            height: 600,
        })
        .unwrap();
        let bin_before = s.doc().bin_data.len();
        // Move it to the end: delete then re-insert under ONE batch.
        s.do_ops(&[
            Op::DeleteBlock {
                section: 0,
                index: 1,
            },
            Op::InsertImageAt {
                section: 0,
                index: 2,
                bytes: png,
                kind: "png".into(),
                width: 900,
                height: 600,
            },
        ])
        .unwrap();
        // The image now sits at the new index.
        match &s.doc().sections[0].blocks[2] {
            Block::Paragraph(p) => assert!(matches!(p.runs[0].content[0], Inline::Image(_))),
            _ => panic!("expected the moved image paragraph"),
        }
        // One undo reverts the whole move (delete + insert), leaving the original placement.
        assert!(s.undo());
        match &s.doc().sections[0].blocks[1] {
            Block::Paragraph(p) => assert!(matches!(p.runs[0].content[0], Inline::Image(_))),
            _ => panic!("undo should restore the image at its original index"),
        }
        assert!(
            s.doc().bin_data.len() >= bin_before,
            "move re-embeds bytes; undo keeps the store sane"
        );
    }

    #[test]
    fn set_table_column_shade_recolors_left_column_like_a_header() {
        // "표의 좌측열을 헤더 색상으로": shade column 0 of an existing table.
        let mut doc = doc_with(vec![simple_para(1, "앞")]);
        let cell = |t: &str| CellSpec {
            text: t.into(),
            ..Default::default()
        };
        apply(
            &mut doc,
            &Op::InsertTableAt {
                opts: Default::default(),
                section: 0,
                index: 1,
                rows: vec![
                    vec![cell("구분"), cell("값1")],
                    vec![cell("항목"), cell("값2")],
                ],
            },
        )
        .unwrap();
        apply(
            &mut doc,
            &Op::SetTableCellShade {
                section: 0,
                index: 1,
                sel: CellSel::Col(0),
                shade: Some("#D9E1F2".into()),
            },
        )
        .unwrap();
        let want = Color::from_hex("#D9E1F2");
        if let Block::Table(t) = &doc.sections[0].blocks[1] {
            for c in &t.cells {
                if c.col == 0 {
                    assert_eq!(
                        c.shade_color, want,
                        "left column cell ({},{}) shaded",
                        c.row, c.col
                    );
                } else {
                    assert_eq!(c.shade_color, None, "right column untouched");
                }
            }
        } else {
            panic!("expected table");
        }
        // a selector that hits nothing errors; a non-table block errors
        assert!(apply(
            &mut doc,
            &Op::SetTableCellShade {
                section: 0,
                index: 1,
                sel: CellSel::Col(99),
                shade: None,
            }
        )
        .is_err());
        assert!(apply(
            &mut doc,
            &Op::SetTableCellShade {
                section: 0,
                index: 0,
                sel: CellSel::All,
                shade: None,
            }
        )
        .is_err());
    }

    #[test]
    fn set_cell_range_fmt_restyles_only_the_selected_block() {
        // Build a 3×3 table; batch-format the TOP-LEFT 2×2 block (bold + center) and a shade Rect.
        let mut doc = doc_with(vec![simple_para(1, "앞")]);
        let cell = |t: &str| CellSpec {
            text: t.into(),
            ..Default::default()
        };
        let row = || vec![cell("a"), cell("b"), cell("c")];
        apply(
            &mut doc,
            &Op::InsertTableAt {
                opts: Default::default(),
                section: 0,
                index: 1,
                rows: vec![row(), row(), row()],
            },
        )
        .unwrap();
        // Helpers reading a cell's first run bold + first paragraph alignment.
        let probe = |doc: &SemanticDoc, r: usize, c: usize| -> (bool, HorizontalAlign) {
            let Block::Table(t) = &doc.sections[0].blocks[1] else {
                panic!("not a table")
            };
            let cell = t
                .cells
                .iter()
                .find(|cc| cc.active && cc.row == r && cc.col == c)
                .expect("active cell");
            let p = cell
                .blocks
                .iter()
                .find_map(|b| {
                    if let Block::Paragraph(p) = b {
                        Some(p)
                    } else {
                        None
                    }
                })
                .expect("para");
            let bold = doc.char_shapes[p.runs[0].char_shape].bold;
            let align = doc.para_shapes[p.para_shape].align;
            (bold, align)
        };
        apply(
            &mut doc,
            &Op::SetCellRangeFmt {
                section: 0,
                index: 1,
                r0: 0,
                c0: 0,
                r1: 1,
                c1: 1,
                bold: Some(true),
                italic: None,
                size_pt: None,
                font: None,
                color: None,
                align: Some("center".into()),
            },
        )
        .unwrap();
        for r in 0..3 {
            for c in 0..3 {
                let (bold, align) = probe(&doc, r, c);
                let inside = r <= 1 && c <= 1;
                assert_eq!(bold, inside, "bold @({r},{c}) inside={inside}");
                assert_eq!(
                    align == HorizontalAlign::Center,
                    inside,
                    "center @({r},{c}) inside={inside}"
                );
            }
        }
        // A shade Rect over the same block tints exactly those 4 cells.
        apply(
            &mut doc,
            &Op::SetTableCellShade {
                section: 0,
                index: 1,
                sel: CellSel::Rect {
                    r0: 0,
                    c0: 0,
                    r1: 1,
                    c1: 1,
                },
                shade: Some("#FFF9C4".into()),
            },
        )
        .unwrap();
        let want = Color::from_hex("#FFF9C4");
        if let Block::Table(t) = &doc.sections[0].blocks[1] {
            for cc in &t.cells {
                let inside = cc.row <= 1 && cc.col <= 1;
                assert_eq!(
                    cc.shade_color == want,
                    inside,
                    "shade @({},{}) inside={inside}",
                    cc.row,
                    cc.col
                );
            }
        }
        // A no-attribute call and a non-table target both error.
        assert!(apply(
            &mut doc,
            &Op::SetCellRangeFmt {
                section: 0,
                index: 1,
                r0: 0,
                c0: 0,
                r1: 0,
                c1: 0,
                bold: None,
                italic: None,
                size_pt: None,
                font: None,
                color: None,
                align: None,
            }
        )
        .is_err());
        assert!(apply(
            &mut doc,
            &Op::SetCellRangeFmt {
                section: 0,
                index: 0,
                r0: 0,
                c0: 0,
                r1: 0,
                c1: 0,
                bold: Some(true),
                italic: None,
                size_pt: None,
                font: None,
                color: None,
                align: None,
            }
        )
        .is_err());
    }

    /// Text of the active cell anchored at (row, col) of the table at section-0 block `bi`.
    fn cell_text(doc: &SemanticDoc, bi: usize, row: usize, col: usize) -> String {
        let Block::Table(t) = &doc.sections[0].blocks[bi] else {
            panic!("block {bi} is not a table")
        };
        let cell = t
            .cells
            .iter()
            .find(|c| c.active && c.row == row && c.col == col)
            .expect("active cell");
        cell.blocks
            .iter()
            .filter_map(|b| match b {
                Block::Paragraph(p) => Some(run_texts(p).concat()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn set_table_cell_replaces_existing_cell_text() {
        // "마지막 표의 한 칸을 채워줘": fill an EXISTING cell rather than make a new table.
        let mut doc = doc_with(vec![simple_para(1, "앞")]);
        let cell = |t: &str| CellSpec {
            text: t.into(),
            ..Default::default()
        };
        apply(
            &mut doc,
            &Op::InsertTableAt {
                opts: Default::default(),
                section: 0,
                index: 1,
                rows: vec![vec![cell("항목"), cell("내용")], vec![cell(""), cell("")]],
            },
        )
        .unwrap();
        apply(
            &mut doc,
            &Op::SetTableCell {
                section: 0,
                index: 1,
                row: 1,
                col: 0,
                runs: vec![run_spec("홍길동")],
            },
        )
        .unwrap();
        apply(
            &mut doc,
            &Op::SetTableCell {
                section: 0,
                index: 1,
                row: 1,
                col: 1,
                runs: vec![run_spec("대표")],
            },
        )
        .unwrap();
        assert_eq!(cell_text(&doc, 1, 1, 0), "홍길동");
        assert_eq!(cell_text(&doc, 1, 1, 1), "대표");
        // header row left untouched
        assert_eq!(cell_text(&doc, 1, 0, 0), "항목");
        // bad address / non-table errors
        assert!(apply(
            &mut doc,
            &Op::SetTableCell {
                section: 0,
                index: 1,
                row: 9,
                col: 9,
                runs: vec![run_spec("x")],
            }
        )
        .is_err());
        assert!(apply(
            &mut doc,
            &Op::SetTableCell {
                section: 0,
                index: 0,
                row: 0,
                col: 0,
                runs: vec![run_spec("x")],
            }
        )
        .is_err());
    }

    #[test]
    fn set_table_cell_normalizes_a_covered_coordinate_to_its_merged_origin() {
        // GitHub #11: an AI fill can name a visible coordinate that lies inside a merged cell. The
        // model has not invented a different cell — that coordinate is owned by the active origin.
        // Applying it must update that origin instead of failing with `no active cell`.
        let mut doc = doc_with(vec![simple_para(1, "앞")]);
        let cell = |text: &str, col_span: usize, row_span: usize| CellSpec {
            text: text.into(),
            col_span,
            row_span,
            ..Default::default()
        };
        apply(
            &mut doc,
            &Op::InsertTableAt {
                opts: Default::default(),
                section: 0,
                index: 1,
                rows: vec![
                    vec![cell("가로 병합", 2, 1), cell("오른쪽", 1, 1)],
                    vec![
                        cell("세로 병합", 1, 2),
                        cell("아래", 1, 1),
                        cell("끝", 1, 1),
                    ],
                    vec![cell("아래2", 1, 1), cell("끝2", 1, 1)],
                ],
            },
        )
        .unwrap();

        // (0,1) is covered by the origin at (0,0); (2,0) is covered by (1,0).
        apply(
            &mut doc,
            &Op::SetTableCell {
                section: 0,
                index: 1,
                row: 0,
                col: 1,
                runs: vec![run_spec("가로 수정")],
            },
        )
        .unwrap();
        apply(
            &mut doc,
            &Op::SetTableCell {
                section: 0,
                index: 1,
                row: 2,
                col: 0,
                runs: vec![run_spec("세로 수정")],
            },
        )
        .unwrap();

        assert_eq!(cell_text(&doc, 1, 0, 0), "가로 수정");
        assert_eq!(cell_text(&doc, 1, 1, 0), "세로 수정");
        assert!(apply(
            &mut doc,
            &Op::SetTableCell {
                section: 0,
                index: 1,
                row: 99,
                col: 99,
                runs: vec![run_spec("범위 밖")],
            },
        )
        .is_err());
    }

    #[test]
    fn set_table_cell_preserves_nested_table() {
        // DATA-LOSS regression (issue 064 Tier-1): a cell holding [Paragraph, Table, Paragraph] — a
        // NESTED table between two paragraphs — must keep the nested table when SetTableCell rebuilds
        // its paragraph text. The old wholesale `cell.blocks = <rebuilt paragraphs>` dropped it forever.
        let mut doc = doc_with(vec![simple_para(1, "앞")]);
        let cell = |t: &str| CellSpec {
            text: t.into(),
            ..Default::default()
        };
        apply(
            &mut doc,
            &Op::InsertTableAt {
                opts: Default::default(),
                section: 0,
                index: 1,
                rows: vec![vec![cell("원본1")]],
            },
        )
        .unwrap();
        // Inject a nested 1×1 table (holding "중첩셀") + a trailing paragraph into cell (0,0), so its
        // blocks become [Paragraph("원본1"), Table(nested), Paragraph("원본2")].
        let plain = intern_char_shape(&mut doc, CharShape::default());
        let mk_para = |text: &str| {
            Block::Paragraph(Paragraph {
                runs: vec![Run {
                    char_shape: plain,
                    content: vec![Inline::Text(text.into())],
                    ..Default::default()
                }],
                ..Default::default()
            })
        };
        let nested = Table {
            rows: 1,
            cols: 1,
            col_widths: vec![1],
            cells: vec![Cell {
                row: 0,
                col: 0,
                row_span: 1,
                col_span: 1,
                active: true,
                blocks: vec![mk_para("중첩셀")],
                ..Default::default()
            }],
            ..Default::default()
        };
        {
            let Block::Table(t) = &mut doc.sections[0].blocks[1] else {
                panic!("not a table")
            };
            let c = t
                .cells
                .iter_mut()
                .find(|c| c.active && c.row == 0 && c.col == 0)
                .unwrap();
            c.blocks.push(Block::Table(nested));
            c.blocks.push(mk_para("원본2"));
        }
        // Edit the cell's text (two paragraphs via "\n"): rebuilds the paragraph slots in place.
        apply(
            &mut doc,
            &Op::SetTableCell {
                section: 0,
                index: 1,
                row: 0,
                col: 0,
                runs: vec![run_spec("수정1\n수정2")],
            },
        )
        .unwrap();

        let Block::Table(t) = &doc.sections[0].blocks[1] else {
            panic!("not a table")
        };
        let c = t
            .cells
            .iter()
            .find(|c| c.active && c.row == 0 && c.col == 0)
            .expect("active cell");
        // The nested table SURVIVES — exactly one, still in the middle, still holding "중첩셀".
        let tables: Vec<&Table> = c
            .blocks
            .iter()
            .filter_map(|b| match b {
                Block::Table(t) => Some(t),
                _ => None,
            })
            .collect();
        assert_eq!(tables.len(), 1, "nested table must survive a cell edit");
        assert_eq!(
            run_texts(match &tables[0].cells[0].blocks[0] {
                Block::Paragraph(p) => p,
                _ => panic!("nested cell has no paragraph"),
            })
            .concat(),
            "중첩셀",
            "nested cell content must be intact"
        );
        // Block order preserved: Paragraph, Table, Paragraph.
        assert!(
            matches!(c.blocks[0], Block::Paragraph(_))
                && matches!(c.blocks[1], Block::Table(_))
                && matches!(c.blocks[2], Block::Paragraph(_)),
            "block order [Paragraph, Table, Paragraph] must be preserved"
        );
        // The paragraph text is UPDATED (the two "\n"-split lines landed in the two paragraph slots).
        assert_eq!(cell_text(&doc, 1, 0, 0), "수정1수정2");
    }

    /// issue 064 Tier-2: `Op::SetTableCellPath` walks a LENGTH-2 CellPath to edit a nested LEAF cell,
    /// leaving its siblings + the outer cell + the nesting structure intact.
    #[test]
    fn set_table_cell_path_edits_nested_leaf_preserving_siblings() {
        // Outer 2×1 table; inject a nested 2×2 into cell (0,0) → its blocks become
        // [Paragraph(""), Table(nested)] (the nested Block::Table at cell-block index 1).
        let mut doc = doc_with(vec![simple_para(1, "앞")]);
        let cell = |t: &str| CellSpec {
            text: t.into(),
            ..Default::default()
        };
        apply(
            &mut doc,
            &Op::InsertTableAt {
                opts: Default::default(),
                section: 0,
                index: 1,
                rows: vec![vec![cell("")], vec![cell("아래")]],
            },
        )
        .unwrap();
        let plain = intern_char_shape(&mut doc, CharShape::default());
        let mk_para = |text: &str| {
            Block::Paragraph(Paragraph {
                runs: vec![Run {
                    char_shape: plain,
                    content: vec![Inline::Text(text.into())],
                    ..Default::default()
                }],
                ..Default::default()
            })
        };
        let mk_cell = |r: usize, c: usize, s: &str| Cell {
            row: r,
            col: c,
            row_span: 1,
            col_span: 1,
            active: true,
            blocks: vec![mk_para(s)],
            ..Default::default()
        };
        let nested = Table {
            rows: 2,
            cols: 2,
            col_widths: vec![1, 1],
            cells: vec![
                mk_cell(0, 0, "A"),
                mk_cell(0, 1, "B"),
                mk_cell(1, 0, "C"),
                mk_cell(1, 1, "D"),
            ],
            ..Default::default()
        };
        {
            let Block::Table(t) = &mut doc.sections[0].blocks[1] else {
                panic!("not a table")
            };
            let c00 = t
                .cells
                .iter_mut()
                .find(|c| c.active && c.row == 0 && c.col == 0)
                .unwrap();
            c00.blocks.push(Block::Table(nested));
        }
        // Walk [outer (0,0)] → [nested (1,1)] and replace "D" with "수정".
        apply(
            &mut doc,
            &Op::SetTableCellPath {
                section: 0,
                path: vec![
                    CellStep {
                        block: 1,
                        row: 0,
                        col: 0,
                    },
                    CellStep {
                        block: 1,
                        row: 1,
                        col: 1,
                    },
                ],
                runs: vec![run_spec("수정")],
            },
        )
        .unwrap();
        // Reach the nested table + assert only the (1,1) leaf changed.
        let Block::Table(outer) = &doc.sections[0].blocks[1] else {
            panic!("not a table")
        };
        let c00 = outer
            .cells
            .iter()
            .find(|c| c.active && c.row == 0 && c.col == 0)
            .unwrap();
        let nested = c00
            .blocks
            .iter()
            .find_map(|b| match b {
                Block::Table(t) => Some(t),
                _ => None,
            })
            .expect("nested table survives");
        let leaf_text = |r: usize, cc: usize| -> String {
            let cell = nested
                .cells
                .iter()
                .find(|c| c.active && c.row == r && c.col == cc)
                .unwrap();
            cell.blocks
                .iter()
                .filter_map(|b| match b {
                    Block::Paragraph(p) => Some(run_texts(p).concat()),
                    _ => None,
                })
                .collect::<String>()
        };
        assert_eq!(leaf_text(1, 1), "수정", "nested leaf (1,1) is edited");
        assert_eq!(leaf_text(0, 0), "A", "sibling (0,0) untouched");
        assert_eq!(leaf_text(0, 1), "B", "sibling (0,1) untouched");
        assert_eq!(leaf_text(1, 0), "C", "sibling (1,0) untouched");
        assert_eq!(
            cell_text(&doc, 1, 1, 0),
            "아래",
            "outer sibling cell (1,0) untouched"
        );
        // The outer (0,0) still holds its empty paragraph + the nested table (block order preserved).
        assert!(
            matches!(c00.blocks[0], Block::Paragraph(_))
                && matches!(c00.blocks[1], Block::Table(_)),
            "outer (0,0) keeps [Paragraph, Table]"
        );
    }

    #[test]
    fn delete_nested_block_removes_only_child_table_and_undo_restores_it() {
        let mut doc = doc_with(vec![simple_para(1, "앞")]);
        let cell = |t: &str| CellSpec {
            text: t.into(),
            ..Default::default()
        };
        apply(
            &mut doc,
            &Op::InsertTableAt {
                opts: Default::default(),
                section: 0,
                index: 1,
                rows: vec![vec![cell("바깥")]],
            },
        )
        .unwrap();
        let plain = intern_char_shape(&mut doc, CharShape::default());
        let nested = Table {
            rows: 1,
            cols: 1,
            col_widths: vec![1],
            cells: vec![Cell {
                row: 0,
                col: 0,
                row_span: 1,
                col_span: 1,
                active: true,
                blocks: vec![Block::Paragraph(Paragraph {
                    runs: vec![Run {
                        char_shape: plain,
                        content: vec![Inline::Text("예시".into())],
                        ..Default::default()
                    }],
                    ..Default::default()
                })],
                ..Default::default()
            }],
            ..Default::default()
        };
        {
            let Block::Table(outer) = &mut doc.sections[0].blocks[1] else {
                panic!("outer table")
            };
            outer.cells[0].blocks.push(Block::Table(nested)); // child index 1
        }
        let mut session = EditSession::new(doc);
        session
            .do_op(&Op::DeleteNestedBlock {
                section: 0,
                path: vec![CellStep {
                    block: 1,
                    row: 0,
                    col: 0,
                }],
                index: 1,
            })
            .unwrap();

        assert_eq!(
            session.doc().sections[0].blocks.len(),
            2,
            "outer section blocks stay intact"
        );
        let Block::Table(outer) = &session.doc().sections[0].blocks[1] else {
            panic!("outer table survives")
        };
        assert!(
            outer.cells[0]
                .blocks
                .iter()
                .all(|b| !matches!(b, Block::Table(_))),
            "only nested table is removed"
        );

        assert!(session.undo());
        let Block::Table(outer) = &session.doc().sections[0].blocks[1] else {
            panic!("outer table restored")
        };
        assert!(
            matches!(outer.cells[0].blocks[1], Block::Table(_)),
            "one undo restores nested table in place"
        );
    }

    /// A LENGTH-1 `Op::SetTableCellPath` is equivalent to the flat `Op::SetTableCell` (back-compat).
    #[test]
    fn set_table_cell_path_length_1_equals_flat() {
        let mut doc = doc_with(vec![simple_para(1, "앞")]);
        let cell = |t: &str| CellSpec {
            text: t.into(),
            ..Default::default()
        };
        apply(
            &mut doc,
            &Op::InsertTableAt {
                opts: Default::default(),
                section: 0,
                index: 1,
                rows: vec![vec![cell("a"), cell("b")]],
            },
        )
        .unwrap();
        apply(
            &mut doc,
            &Op::SetTableCellPath {
                section: 0,
                path: vec![CellStep {
                    block: 1,
                    row: 0,
                    col: 1,
                }],
                runs: vec![run_spec("채움")],
            },
        )
        .unwrap();
        assert_eq!(cell_text(&doc, 1, 0, 1), "채움");
        assert_eq!(cell_text(&doc, 1, 0, 0), "a", "the other cell is untouched");
    }

    /// The `CharShape` of the active cell's first run at (row, col) of the table at block `bi`.
    fn cell_first_shape(doc: &SemanticDoc, bi: usize, row: usize, col: usize) -> CharShape {
        let Block::Table(t) = &doc.sections[0].blocks[bi] else {
            panic!("block {bi} is not a table")
        };
        let cell = t
            .cells
            .iter()
            .find(|c| c.active && c.row == row && c.col == col)
            .expect("active cell");
        let idx = cell
            .blocks
            .iter()
            .find_map(|b| match b {
                Block::Paragraph(p) => p.runs.first().map(|r| r.char_shape),
                _ => None,
            })
            .expect("first run");
        doc.char_shapes[idx].clone()
    }

    #[test]
    fn set_table_cell_ai_fill_neutralizes_placeholder_text_color() {
        // Gov-doc templates ship blue/red EXAMPLE text. An AI fill (a single PLAIN run) must KEEP the
        // placeholder cell's font/size but RESET the color to default black — not inherit the red.
        let mut doc = doc_with(vec![simple_para(1, "앞")]);
        let cell = |t: &str| CellSpec {
            text: t.into(),
            ..Default::default()
        };
        apply(
            &mut doc,
            &Op::InsertTableAt {
                opts: Default::default(),
                section: 0,
                index: 1,
                rows: vec![vec![cell("예시")]],
            },
        )
        .unwrap();
        // Stamp the placeholder cell's run with a RED, 14pt, "맑은 고딕" shape.
        let red = CharShape {
            height: 1400,
            text_color: Color {
                r: 255,
                g: 0,
                b: 0,
                a: 0,
            },
            font_family: Some("맑은 고딕".into()),
            ..Default::default()
        };
        let red_idx = intern_char_shape(&mut doc, red);
        {
            let Block::Table(t) = &mut doc.sections[0].blocks[1] else {
                panic!("not a table")
            };
            let c = t
                .cells
                .iter_mut()
                .find(|c| c.active && c.row == 0 && c.col == 0)
                .unwrap();
            for b in &mut c.blocks {
                if let Block::Paragraph(p) = b {
                    for r in &mut p.runs {
                        r.char_shape = red_idx;
                    }
                }
            }
        }
        // AI fill: a single PLAIN run.
        apply(
            &mut doc,
            &Op::SetTableCell {
                section: 0,
                index: 1,
                row: 0,
                col: 0,
                runs: vec![run_spec("홍길동")],
            },
        )
        .unwrap();
        assert_eq!(cell_text(&doc, 1, 0, 0), "홍길동");
        let sh = cell_first_shape(&doc, 1, 0, 0);
        // #481: black as the file gives it back (`textColor="#000000"` parses opaque) — memory = file.
        assert_eq!(
            sh.text_color, OPAQUE_BLACK,
            "AI fill must reset color to default black"
        );
        assert_eq!(sh.height, 1400, "font size preserved");
        assert_eq!(
            sh.font_family.as_deref(),
            Some("맑은 고딕"),
            "font family preserved"
        );

        // Scoping: a run carrying EXPLICIT color (a manual styled edit) is NOT reset — it keeps blue.
        apply(
            &mut doc,
            &Op::SetTableCell {
                section: 0,
                index: 1,
                row: 0,
                col: 0,
                runs: vec![RunSpec {
                    text: "파랑".into(),
                    color: Some("#0000FF".into()),
                    ..Default::default()
                }],
            },
        )
        .unwrap();
        let sh2 = cell_first_shape(&doc, 1, 0, 0);
        assert_eq!(
            sh2.text_color,
            Color::from_hex("#0000FF").unwrap(),
            "explicit manual color must be preserved (scoping)"
        );
    }

    #[test]
    fn set_paragraph_runs_ai_fill_neutralizes_text_color() {
        // Paragraph twin of the cell test: an AI paragraph fill (a plain run) keeps the example
        // paragraph's font/size but resets its blue/red color to default black.
        let mut doc = doc_with(vec![simple_para(1, "예시문구")]);
        let red = CharShape {
            height: 1200,
            text_color: Color {
                r: 200,
                g: 0,
                b: 0,
                a: 0,
            },
            font_family: Some("바탕".into()),
            ..Default::default()
        };
        let red_idx = intern_char_shape(&mut doc, red);
        if let Block::Paragraph(p) = &mut doc.sections[0].blocks[0] {
            for r in &mut p.runs {
                r.char_shape = red_idx;
            }
        }
        apply(
            &mut doc,
            &Op::SetParagraphRuns {
                section: 0,
                block: 0,
                runs: vec![run_spec("실제 내용")],
            },
        )
        .unwrap();
        let p = para_of(&doc, 1);
        assert_eq!(run_texts(p).concat(), "실제 내용");
        let sh = doc.char_shapes[p.runs[0].char_shape].clone();
        // #481: black as the file gives it back (`textColor="#000000"` parses opaque) — memory = file.
        assert_eq!(
            sh.text_color, OPAQUE_BLACK,
            "AI paragraph fill must reset color to default black"
        );
        assert_eq!(sh.height, 1200, "font size preserved");
        assert_eq!(
            sh.font_family.as_deref(),
            Some("바탕"),
            "font family preserved"
        );
    }

    #[test]
    fn set_table_cell_splits_newlines_into_paragraphs_keeping_each_para_shape() {
        // A multi-paragraph cell is joined into the editor with "\n"; committing must split it BACK into
        // one paragraph per line, preserving each ORIGINAL paragraph's para_shape (alignment/spacing) —
        // not collapse every line into one first-shaped paragraph (which silently lost 2nd+ alignment).
        let mut doc = doc_with(vec![simple_para(1, "앞")]);
        let cell = |t: &str| CellSpec {
            text: t.into(),
            ..Default::default()
        };
        apply(
            &mut doc,
            &Op::InsertTableAt {
                opts: Default::default(),
                section: 0,
                index: 1,
                rows: vec![vec![cell("a")]],
            },
        )
        .unwrap();
        // Give the target cell two paragraphs with DISTINCT para_shapes (7 then 9).
        if let Block::Table(t) = &mut doc.sections[0].blocks[1] {
            let c = t
                .cells
                .iter_mut()
                .find(|c| c.active && c.row == 0 && c.col == 0)
                .unwrap();
            c.blocks = vec![
                Block::Paragraph(Paragraph {
                    runs: vec![Run {
                        content: vec![Inline::Text("첫".into())],
                        ..Default::default()
                    }],
                    para_shape: 7,
                    ..Default::default()
                }),
                Block::Paragraph(Paragraph {
                    runs: vec![Run {
                        content: vec![Inline::Text("둘".into())],
                        ..Default::default()
                    }],
                    para_shape: 9,
                    ..Default::default()
                }),
            ];
        } else {
            panic!("expected table");
        }
        // Re-fill via the editor's "\n"-joined form.
        apply(
            &mut doc,
            &Op::SetTableCell {
                section: 0,
                index: 1,
                row: 0,
                col: 0,
                runs: vec![run_spec("가나\n다라")],
            },
        )
        .unwrap();
        if let Block::Table(t) = &doc.sections[0].blocks[1] {
            let c = t
                .cells
                .iter()
                .find(|c| c.active && c.row == 0 && c.col == 0)
                .unwrap();
            let paras: Vec<(&str, usize)> = c
                .blocks
                .iter()
                .filter_map(|b| match b {
                    Block::Paragraph(p) => Some((
                        p.runs[0]
                            .content
                            .iter()
                            .find_map(|i| {
                                if let Inline::Text(s) = i {
                                    Some(s.as_str())
                                } else {
                                    None
                                }
                            })
                            .unwrap_or(""),
                        p.para_shape,
                    )),
                    _ => None,
                })
                .collect();
            assert_eq!(
                paras,
                vec![("가나", 7), ("다라", 9)],
                "split on \\n + preserved each para_shape"
            );
        } else {
            panic!("expected table");
        }
    }

    #[test]
    fn table_insert_rows_appends_three_body_rows() {
        // "마지막 표에 행 3개를 채워줘": append 3 rows to an existing 1-row table.
        let mut doc = doc_with(vec![simple_para(1, "앞")]);
        let cell = |t: &str| CellSpec {
            text: t.into(),
            ..Default::default()
        };
        apply(
            &mut doc,
            &Op::InsertTableAt {
                opts: Default::default(),
                section: 0,
                index: 1,
                rows: vec![vec![cell("번호"), cell("이름"), cell("역할")]],
            },
        )
        .unwrap();
        let team = |a: &str, b: &str, c: &str| vec![cell(a), cell(b), cell(c)];
        apply(
            &mut doc,
            &Op::TableInsertRows {
                section: 0,
                index: 1,
                at: 1,
                rows: vec![
                    team("1", "홍길동", "대표"),
                    team("2", "김철수", "개발"),
                    team("3", "이영희", "디자인"),
                ],
            },
        )
        .unwrap();
        if let Block::Table(t) = &doc.sections[0].blocks[1] {
            assert_eq!(t.rows, 4, "1 header + 3 new body rows");
        } else {
            panic!("expected table");
        }
        assert_eq!(cell_text(&doc, 1, 0, 0), "번호"); // header survived
        assert_eq!(cell_text(&doc, 1, 1, 1), "홍길동");
        assert_eq!(cell_text(&doc, 1, 3, 2), "디자인");
    }

    #[test]
    fn table_insert_rows_in_the_middle_shifts_later_rows_down() {
        let mut doc = doc_with(vec![simple_para(1, "앞")]);
        let cell = |t: &str| CellSpec {
            text: t.into(),
            ..Default::default()
        };
        apply(
            &mut doc,
            &Op::InsertTableAt {
                opts: Default::default(),
                section: 0,
                index: 1,
                rows: vec![vec![cell("머리")], vec![cell("끝")]],
            },
        )
        .unwrap();
        // insert one row at row 1, between header (row 0) and "끝" (was row 1 → now row 2).
        apply(
            &mut doc,
            &Op::TableInsertRows {
                section: 0,
                index: 1,
                at: 1,
                rows: vec![vec![cell("가운데")]],
            },
        )
        .unwrap();
        if let Block::Table(t) = &doc.sections[0].blocks[1] {
            assert_eq!(t.rows, 3);
        } else {
            panic!("expected table");
        }
        assert_eq!(cell_text(&doc, 1, 0, 0), "머리");
        assert_eq!(cell_text(&doc, 1, 1, 0), "가운데");
        assert_eq!(cell_text(&doc, 1, 2, 0), "끝");
        // out-of-range row / non-table / empty rows error
        assert!(apply(
            &mut doc,
            &Op::TableInsertRows {
                section: 0,
                index: 1,
                at: 99,
                rows: vec![vec![cell("x")]],
            }
        )
        .is_err());
        assert!(apply(
            &mut doc,
            &Op::TableInsertRows {
                section: 0,
                index: 0,
                at: 0,
                rows: vec![vec![cell("x")]],
            }
        )
        .is_err());
        assert!(apply(
            &mut doc,
            &Op::TableInsertRows {
                section: 0,
                index: 1,
                at: 0,
                rows: vec![],
            }
        )
        .is_err());
    }

    #[test]
    fn table_append_empty_row_replicates_merged_column_layout() {
        // The "+행" bug: a naive cols-single-cell row breaks a merged-column table. TableAppendEmptyRow
        // must clone the LAST row's column structure (here a 2-col-span cell), not a flat grid.
        let mut doc = doc_with(vec![simple_para(1, "앞")]);
        let cell = |t: &str| CellSpec {
            text: t.into(),
            ..Default::default()
        };
        let wide = |t: &str| CellSpec {
            text: t.into(),
            col_span: 2,
            ..Default::default()
        };
        // Row 0: [A @col0 span1] [B @col1 span2] → 3 logical columns.
        apply(
            &mut doc,
            &Op::InsertTableAt {
                opts: Default::default(),
                section: 0,
                index: 1,
                rows: vec![vec![cell("A"), wide("B")]],
            },
        )
        .unwrap();
        apply(
            &mut doc,
            &Op::TableAppendEmptyRow {
                section: 0,
                index: 1,
            },
        )
        .unwrap();
        let Block::Table(t) = &doc.sections[0].blocks[1] else {
            panic!("expected table")
        };
        assert_eq!(t.rows, 2, "one appended row");
        let new_row: Vec<(usize, usize)> = t
            .cells
            .iter()
            .filter(|c| c.row == 1)
            .map(|c| (c.col, c.col_span))
            .collect();
        // The new row mirrors the template: a single cell at col0 and a 2-span cell at col1 — NOT three
        // single cells (which is what broke the rendered grid).
        assert!(
            new_row.contains(&(0, 1)) && new_row.contains(&(1, 2)),
            "new row replicates merged layout, got {new_row:?}"
        );
        assert_eq!(new_row.len(), 2, "two cells, not a flat 3-cell grid");
        assert_eq!(cell_text(&doc, 1, 1, 0), "", "appended cells are empty");
    }

    #[test]
    fn table_append_empty_row_extends_a_vertical_merge_over_the_last_row() {
        // #457 — a vertical merge covering the LAST (template) row extends over the appended row
        // instead of leaving a blank cell under it (the group label merged down a repeat-row group).
        // Every grid slot of the grown table is covered exactly once.
        let mut doc = doc_with(vec![simple_para(1, "앞")]);
        let cell = |t: &str| CellSpec {
            text: t.into(),
            ..Default::default()
        };
        let tall = |t: &str| CellSpec {
            text: t.into(),
            row_span: 2,
            ..Default::default()
        };
        // Row 0: [L spans rows 0-1 @col0] [R0 @col1]; Row 1: [R1 @col1] (col0 covered by L's row_span).
        apply(
            &mut doc,
            &Op::InsertTableAt {
                opts: Default::default(),
                section: 0,
                index: 1,
                rows: vec![vec![tall("L"), cell("R0")], vec![cell("R1")]],
            },
        )
        .unwrap();
        apply(
            &mut doc,
            &Op::TableAppendEmptyRow {
                section: 0,
                index: 1,
            },
        )
        .unwrap();
        let Block::Table(t) = &doc.sections[0].blocks[1] else {
            panic!("expected table")
        };
        assert_eq!(t.rows, 3);
        assert!(
            t.structure_edited,
            "row append rides the structural export (#457)"
        );
        let l = t
            .cells
            .iter()
            .find(|c| c.active && c.row == 0 && c.col == 0)
            .unwrap();
        assert_eq!(
            l.row_span, 3,
            "the merge over the last row extends over the new row"
        );
        let new_cols: Vec<usize> = t
            .cells
            .iter()
            .filter(|c| c.active && c.row == 2)
            .map(|c| c.col)
            .collect();
        assert_eq!(
            new_cols,
            vec![1],
            "the new row has cells only beside the merge"
        );
        let mut cover = [[0u8; 2]; 3];
        for c in t.cells.iter().filter(|c| c.active) {
            for row in cover.iter_mut().skip(c.row).take(c.row_span.max(1)) {
                for slot in row.iter_mut().skip(c.col).take(c.col_span.max(1)) {
                    *slot += 1;
                }
            }
        }
        assert_eq!(cover, [[1; 2]; 3], "grid covered exactly once");
    }

    #[test]
    fn set_table_col_widths_sets_widths_and_validates_length() {
        let mut doc = doc_with(vec![simple_para(1, "앞")]);
        let cell = |t: &str| CellSpec {
            text: t.into(),
            ..Default::default()
        };
        apply(
            &mut doc,
            &Op::InsertTableAt {
                opts: Default::default(),
                section: 0,
                index: 1,
                rows: vec![vec![cell("a"), cell("b"), cell("c")]],
            },
        )
        .unwrap();
        // #537 — as if the table came from a file: nothing in it edited, so its stored lines hold.
        let Block::Table(t) = &mut doc.sections[0].blocks[1] else {
            panic!("table")
        };
        for c in &mut t.cells {
            c.dirty = Dirty(false);
            for b in &mut c.blocks {
                if let Block::Paragraph(p) = b {
                    p.dirty = Dirty(false);
                }
            }
        }
        assert!((0..t.cells.len()).all(|i| !t.cell_lines_stale(i)));
        let width = t.own_width().expect("an inserted table has a width");
        // Correct length sets the proportions.
        apply(
            &mut doc,
            &Op::SetTableColWidths {
                section: 0,
                index: 1,
                widths: vec![3, 1, 1],
            },
        )
        .unwrap();
        let Block::Table(t) = &doc.sections[0].blocks[1] else {
            panic!("table")
        };
        // …and the table keeps its width.
        assert_eq!(t.col_widths.iter().sum::<HwpUnit>(), width);
        let share = |c: usize| f64::from(t.col_widths[c]) / f64::from(width);
        assert!((share(0) - 0.6).abs() < 0.001 && (share(1) - 0.2).abs() < 0.001);
        // #537 — lines wrap at the column width: after a column-width edit every cell's stored lines
        // are stale (the cells themselves are not marked).
        assert!(t.col_widths_edited);
        assert!((0..t.cells.len()).all(|i| t.cell_lines_stale(i)));
        // Wrong length / non-positive is rejected (no partial mutation).
        assert!(apply(
            &mut doc,
            &Op::SetTableColWidths {
                section: 0,
                index: 1,
                widths: vec![1, 1]
            }
        )
        .is_err());
        assert!(apply(
            &mut doc,
            &Op::SetTableColWidths {
                section: 0,
                index: 1,
                widths: vec![1, 0, 1]
            }
        )
        .is_err());
    }

    #[test]
    fn set_table_row_heights_sets_override_and_validates_length() {
        let mut doc = doc_with(vec![simple_para(1, "앞")]);
        let cell = |t: &str| CellSpec {
            text: t.into(),
            ..Default::default()
        };
        // A 2-row, 1-col table.
        apply(
            &mut doc,
            &Op::InsertTableAt {
                opts: Default::default(),
                section: 0,
                index: 1,
                rows: vec![vec![cell("a")], vec![cell("b")]],
            },
        )
        .unwrap();
        // Default: no override stored (every row content-sized) — the oracle-safe default.
        let Block::Table(t0) = &doc.sections[0].blocks[1] else {
            panic!("table")
        };
        assert!(
            t0.row_heights.is_empty(),
            "parser/insert never fills row_heights"
        );
        // Correct length sets the per-row floor; 0 = keep that row content-sized.
        apply(
            &mut doc,
            &Op::SetTableRowHeights {
                section: 0,
                index: 1,
                heights: vec![4000, 0],
            },
        )
        .unwrap();
        let Block::Table(t) = &doc.sections[0].blocks[1] else {
            panic!("table")
        };
        assert_eq!(t.row_heights, vec![4000, 0]);
        // Wrong length / negative is rejected (no partial mutation).
        assert!(apply(
            &mut doc,
            &Op::SetTableRowHeights {
                section: 0,
                index: 1,
                heights: vec![1000]
            }
        )
        .is_err());
        assert!(apply(
            &mut doc,
            &Op::SetTableRowHeights {
                section: 0,
                index: 1,
                heights: vec![1000, -1]
            }
        )
        .is_err());
    }

    /// #613 검수 — 열 너비를 고친 뒤 행 높이를 고쳐도 「행 높이를 직접 고쳤다」 가 남는다(`col_widths_edited` 와 따로).
    /// 조판은 이 표시로 고정 높이 표의 행을 정확값으로 묶는다(`exact_fixed_row_heights`).
    #[test]
    fn a_row_height_edit_after_a_width_edit_is_recorded_on_its_own() {
        let mut doc = doc_with(vec![simple_para(1, "앞")]);
        let cell = |t: &str| CellSpec {
            text: t.into(),
            ..Default::default()
        };
        apply(
            &mut doc,
            &Op::InsertTableAt {
                opts: Default::default(),
                section: 0,
                index: 1,
                rows: vec![vec![cell("a"), cell("b")]],
            },
        )
        .unwrap();
        apply(
            &mut doc,
            &Op::SetTableColWidths {
                section: 0,
                index: 1,
                widths: vec![3000, 5000],
            },
        )
        .unwrap();
        apply(
            &mut doc,
            &Op::SetTableRowHeights {
                section: 0,
                index: 1,
                heights: vec![1500],
            },
        )
        .unwrap();
        let Block::Table(t) = &doc.sections[0].blocks[1] else {
            panic!("table")
        };
        assert!(t.col_widths_edited && t.row_heights_edited);
    }

    #[test]
    fn set_char_fmt_patches_targeted_attrs_preserving_the_rest() {
        // A paragraph whose run carries underline+italic — patching bold/size/font must PRESERVE those.
        let mut doc = doc_with(vec![simple_para(1, "제목")]);
        let styled = intern_char_shape(
            &mut doc,
            CharShape {
                underline: true,
                italic: true,
                ..Default::default()
            },
        );
        if let Block::Paragraph(p) = &mut doc.sections[0].blocks[0] {
            p.runs[0].char_shape = styled;
        }
        apply(
            &mut doc,
            &Op::SetCharFmt {
                section: 0,
                block: 0,
                cell: None,
                bold: Some(true),
                italic: None,
                size_pt: Some(14.0),
                font: Some("맑은 고딕".into()),
            },
        )
        .unwrap();
        let Block::Paragraph(p) = &doc.sections[0].blocks[0] else {
            panic!("paragraph")
        };
        let sh = &doc.char_shapes[p.runs[0].char_shape];
        assert!(sh.bold, "bold applied");
        assert_eq!(sh.height, 1400, "14pt → height 1400");
        assert_eq!(
            sh.font_family.as_deref(),
            Some("맑은 고딕"),
            "font_family set"
        );
        assert!(sh.underline, "underline PRESERVED (not in the patch)");
        assert!(sh.italic, "italic PRESERVED (not in the patch)");
        // No attribute specified → rejected (no silent no-op edit).
        assert!(apply(
            &mut doc,
            &Op::SetCharFmt {
                section: 0,
                block: 0,
                cell: None,
                bold: None,
                italic: None,
                size_pt: None,
                font: None,
            }
        )
        .is_err());
        // Empty font string clears font_family.
        apply(
            &mut doc,
            &Op::SetCharFmt {
                section: 0,
                block: 0,
                cell: None,
                bold: None,
                italic: None,
                size_pt: None,
                font: Some(String::new()),
            },
        )
        .unwrap();
        let Block::Paragraph(p) = &doc.sections[0].blocks[0] else {
            panic!()
        };
        assert_eq!(
            doc.char_shapes[p.runs[0].char_shape].font_family, None,
            "empty font clears font_family"
        );
    }

    #[test]
    fn set_run_char_fmt_bolds_only_the_range_in_a_cell() {
        // A 1-row 1-col table whose cell paragraph is "ABCDEF"; bold only chars [2,4) → run split so the
        // middle run is bold and the surrounding runs keep their (non-bold) shape. Critically this targets
        // a CELL paragraph (cell=Some), which Op::SetRunCharPr can't reach (no NodeId on cell paragraphs).
        let mut doc = doc_with(vec![simple_para(1, "앞")]);
        let cell = |t: &str| CellSpec {
            text: t.into(),
            ..Default::default()
        };
        apply(
            &mut doc,
            &Op::InsertTableAt {
                opts: Default::default(),
                section: 0,
                index: 1,
                rows: vec![vec![cell("ABCDEF")]],
            },
        )
        .unwrap();
        apply(
            &mut doc,
            &Op::SetRunCharFmt {
                section: 0,
                block: 1,
                cell: Some((0, 0)),
                start: 2,
                end: 4,
                bold: Some(true),
                italic: None,
            },
        )
        .unwrap();
        let Block::Table(t) = &doc.sections[0].blocks[1] else {
            panic!("table")
        };
        let cell0 = t
            .cells
            .iter()
            .find(|c| c.active && c.row == 0 && c.col == 0)
            .unwrap();
        let Block::Paragraph(p) = &cell0.blocks[0] else {
            panic!("cell paragraph")
        };
        // Reconstruct text + bold per char to assert ONLY [2,4) is bold.
        let mut bolded = String::new();
        let mut plain = String::new();
        for r in &p.runs {
            let b = doc
                .char_shapes
                .get(r.char_shape)
                .map(|s| s.bold)
                .unwrap_or(false);
            for inl in &r.content {
                if let Inline::Text(s) = inl {
                    if b {
                        bolded.push_str(s);
                    } else {
                        plain.push_str(s);
                    }
                }
            }
        }
        assert_eq!(bolded, "CD", "only chars [2,4) are bold");
        assert_eq!(plain, "ABEF", "the rest stays non-bold");
        // start==end no-op; start>end errors.
        assert!(apply(
            &mut doc,
            &Op::SetRunCharFmt {
                section: 0,
                block: 1,
                cell: Some((0, 0)),
                start: 1,
                end: 1,
                bold: Some(true),
                italic: None
            }
        )
        .is_ok());
        assert!(apply(
            &mut doc,
            &Op::SetRunCharFmt {
                section: 0,
                block: 1,
                cell: Some((0, 0)),
                start: 3,
                end: 1,
                bold: Some(true),
                italic: None
            }
        )
        .is_err());
    }

    #[test]
    fn set_paragraph_runs_keeps_per_run_styling() {
        // The WYSIWYG commit: a paragraph → two runs, "보통"(plain) + "굵게"(bold). Both runs survive
        // with their own shape (no collapse), and the paragraph stays simple/re-emittable.
        let mut doc = doc_with(vec![simple_para(1, "원본")]);
        let r = |t: &str, bold: bool| RunSpec {
            text: t.into(),
            bold: Some(bold),
            ..Default::default()
        };
        apply(
            &mut doc,
            &Op::SetParagraphRuns {
                section: 0,
                block: 0,
                runs: vec![r("보통", false), r("굵게", true)],
            },
        )
        .unwrap();
        let Block::Paragraph(p) = &doc.sections[0].blocks[0] else {
            panic!("paragraph")
        };
        assert_eq!(p.runs.len(), 2, "two styled runs, not collapsed to one");
        let txt = |r: &Run| -> String {
            r.content
                .iter()
                .filter_map(|i| {
                    if let Inline::Text(s) = i {
                        Some(s.as_str())
                    } else {
                        None
                    }
                })
                .collect()
        };
        assert_eq!(txt(&p.runs[0]), "보통");
        assert_eq!(txt(&p.runs[1]), "굵게");
        assert!(
            !doc.char_shapes[p.runs[0].char_shape].bold,
            "first run plain"
        );
        assert!(
            doc.char_shapes[p.runs[1].char_shape].bold,
            "second run bold"
        );
        // Structural paragraph is refused.
        let mut d2 = doc_with(vec![structural_para(1, "구조적")]);
        assert!(apply(
            &mut d2,
            &Op::SetParagraphRuns {
                section: 0,
                block: 0,
                runs: vec![r("x", false)]
            }
        )
        .is_err());
    }

    #[test]
    fn set_char_fmt_refuses_a_structural_paragraph() {
        // A structural paragraph is kept verbatim on export, so a per-run charPr change would silently
        // vanish on save — refuse it (mirrors SetParagraphText), so the UI can surface + fall back to chat.
        let mut doc = doc_with(vec![structural_para(1, "구조적")]);
        assert!(
            apply(
                &mut doc,
                &Op::SetCharFmt {
                    section: 0,
                    block: 0,
                    cell: None,
                    bold: Some(true),
                    italic: None,
                    size_pt: None,
                    font: None,
                }
            )
            .is_err(),
            "structural paragraph must be refused (no silently-dropped format on export)"
        );
    }

    #[test]
    fn set_paragraph_text_preserves_shape_and_refuses_structural() {
        let mut doc = doc_with(vec![
            simple_para(1, "원래 내용"),
            structural_para(2, "구조적"),
        ]);
        // The simple paragraph keeps its first-run char shape + para shape, only the text changes.
        let before_shape = if let Block::Paragraph(p) = &doc.sections[0].blocks[0] {
            p.runs[0].char_shape
        } else {
            panic!()
        };
        apply(
            &mut doc,
            &Op::SetParagraphText {
                section: 0,
                block: 0,
                text: "새 내용".into(),
            },
        )
        .unwrap();
        if let Block::Paragraph(p) = &doc.sections[0].blocks[0] {
            assert_eq!(p.runs.len(), 1);
            assert_eq!(p.runs[0].char_shape, before_shape, "char shape preserved");
            let txt: String = p.runs[0]
                .content
                .iter()
                .filter_map(|i| {
                    if let Inline::Text(s) = i {
                        Some(s.as_str())
                    } else {
                        None
                    }
                })
                .collect();
            assert_eq!(txt, "새 내용");
        } else {
            panic!("expected paragraph")
        }
        // A structural paragraph is refused (never silently flattened).
        assert!(
            apply(
                &mut doc,
                &Op::SetParagraphText {
                    section: 0,
                    block: 1,
                    text: "x".into()
                }
            )
            .is_err(),
            "structural paragraph refused"
        );
        // Empty text is allowed (clears the paragraph) — "무에서" 시작점.
        assert!(apply(
            &mut doc,
            &Op::SetParagraphText {
                section: 0,
                block: 0,
                text: String::new()
            }
        )
        .is_ok());
    }

    // ── SplitParagraph / MergeParagraph (캐럿의 Enter / 문단-첫머리 Backspace) ────────────────────

    /// `doc_with` 은 para_shape 0(기본)만 쓰므로, 분리가 **정말** 상속하는지 보려면 서로 다른 shape 이 필요하다.
    fn para_with_shape(id: u64, text: &str, shape: usize, style: Option<&str>) -> Paragraph {
        Paragraph {
            para_shape: shape,
            para_ref: Some("7".into()),
            style_name: style.map(str::to_string),
            ..simple_para(id, text)
        }
    }

    fn texts_of(doc: &SemanticDoc) -> Vec<String> {
        doc.sections[0]
            .blocks
            .iter()
            .map(|b| match b {
                Block::Paragraph(p) => p.runs.iter().map(run_text).collect::<String>(),
                _ => "<table>".into(),
            })
            .collect()
    }

    #[test]
    fn split_paragraph_cuts_at_char_offset_and_inherits_shape() {
        let mut doc = doc_with(vec![
            para_with_shape(1, "가나다라", 3, Some("본문")),
            simple_para(2, "뒤"),
        ]);
        apply(
            &mut doc,
            &Op::SplitParagraph {
                section: 0,
                block: 0,
                at: 2,
            },
        )
        .unwrap();
        assert_eq!(texts_of(&doc), vec!["가나", "다라", "뒤"]);
        let Block::Paragraph(head) = &doc.sections[0].blocks[0] else {
            panic!()
        };
        let Block::Paragraph(tail) = &doc.sections[0].blocks[1] else {
            panic!()
        };
        // 꼬리는 모양(정렬/들여쓰기/스타일)을 물려받되 **정체성은 물려받지 않는다**.
        assert_eq!(tail.para_shape, 3);
        assert_eq!(tail.para_ref.as_deref(), Some("7"));
        assert_eq!(tail.style_name.as_deref(), Some("본문"));
        assert_eq!(tail.id, None, "NodeId 복제 금지");
        assert!(tail.source.is_none(), "새 문단은 바이트 스팬이 없다");
        assert!(tail.dirty.0 && head.dirty.0);
        // 머리는 자기 정체성을 그대로 유지한다(바이트 보존 경로).
        assert_eq!(head.id, Some(NodeId(1)));
        assert!(head.source.is_some());
    }

    #[test]
    fn split_paragraph_preserves_per_run_char_shapes_across_the_cut() {
        let mut doc = doc_with(vec![multirun_para(1, &["가나", "다라"])]);
        // 두 번째 런만 볼드로 만들어 두고 첫 런 한가운데를 자른다.
        let bold_idx = intern_char_shape(&mut doc, bold());
        let Block::Paragraph(p) = &mut doc.sections[0].blocks[0] else {
            panic!()
        };
        p.runs[1].char_shape = bold_idx;
        apply(
            &mut doc,
            &Op::SplitParagraph {
                section: 0,
                block: 0,
                at: 1,
            },
        )
        .unwrap();
        assert_eq!(texts_of(&doc), vec!["가", "나다라"]);
        let Block::Paragraph(tail) = &doc.sections[0].blocks[1] else {
            panic!()
        };
        // 잘린 런의 두 쪽 모두 원래 char_shape 을 유지하고, 뒤 런의 볼드도 살아 있다.
        assert_eq!(run_texts(tail), vec!["나", "다라"]);
        assert_eq!(tail.runs[1].char_shape, bold_idx);
        assert_eq!(tail.runs[0].char_ref.as_deref(), Some("0"));
    }

    #[test]
    fn split_paragraph_at_the_edges_makes_an_empty_neighbour() {
        for (at, want) in [(0usize, vec!["", "가나"]), (2, vec!["가나", ""])] {
            let mut doc = doc_with(vec![simple_para(1, "가나")]);
            apply(
                &mut doc,
                &Op::SplitParagraph {
                    section: 0,
                    block: 0,
                    at,
                },
            )
            .unwrap();
            assert_eq!(texts_of(&doc), want);
        }
    }

    #[test]
    fn split_paragraph_refuses_bad_targets() {
        let mut doc = doc_with(vec![simple_para(1, "가나"), structural_para(2, "그림")]);
        let bad = [
            Op::SplitParagraph {
                section: 0,
                block: 0,
                at: 99,
            }, // 문단 끝을 넘어선 오프셋
            Op::SplitParagraph {
                section: 0,
                block: 1,
                at: 1,
            }, // 구조 문단
            Op::SplitParagraph {
                section: 0,
                block: 9,
                at: 0,
            }, // 범위 밖
        ];
        for op in &bad {
            assert!(apply(&mut doc, op).is_err(), "{op:?} 는 거절되어야 한다");
        }
        assert_eq!(texts_of(&doc), vec!["가나", "그림"], "실패는 무변경");
    }

    #[test]
    fn merge_paragraph_is_the_inverse_of_split() {
        let mut doc = doc_with(vec![multirun_para(1, &["가나", "다라"])]);
        apply(
            &mut doc,
            &Op::SplitParagraph {
                section: 0,
                block: 0,
                at: 3,
            },
        )
        .unwrap();
        assert_eq!(texts_of(&doc), vec!["가나다", "라"]);
        apply(
            &mut doc,
            &Op::MergeParagraph {
                section: 0,
                block: 1,
            },
        )
        .unwrap();
        assert_eq!(texts_of(&doc), vec!["가나다라"]);
        let Block::Paragraph(p) = &doc.sections[0].blocks[0] else {
            panic!()
        };
        assert_eq!(p.id, Some(NodeId(1)), "살아남는 쪽은 앞 문단");
    }

    /// 쪽 번호 표지는 나누기에서 꼬리로 복제되지 않고(새 번호가 두 번 걸리면 안 된다), 병합에서 사라지지 않는다.
    #[test]
    fn page_number_marks_are_not_duplicated_by_split_nor_lost_by_merge() {
        let restart = PageNumberMark::Restart(std::num::NonZeroU16::MIN);
        let mut doc = doc_with(vec![simple_para(1, "가나"), simple_para(2, "다라")]);
        let marks_of = |doc: &SemanticDoc| -> Vec<Vec<PageNumberMark>> {
            doc.sections[0]
                .blocks
                .iter()
                .map(|block| match block {
                    Block::Paragraph(p) => p.page_number_marks.clone(),
                    Block::Table(_) => Vec::new(),
                })
                .collect()
        };
        if let Block::Paragraph(p) = &mut doc.sections[0].blocks[0] {
            p.page_number_marks = vec![restart];
        }
        if let Block::Paragraph(p) = &mut doc.sections[0].blocks[1] {
            p.page_number_marks = vec![PageNumberMark::Hide];
        }
        apply(
            &mut doc,
            &Op::SplitParagraph {
                section: 0,
                block: 0,
                at: 1,
            },
        )
        .unwrap();
        assert_eq!(
            marks_of(&doc),
            vec![vec![restart], vec![], vec![PageNumberMark::Hide]]
        );
        apply(
            &mut doc,
            &Op::MergeParagraph {
                section: 0,
                block: 2,
            },
        )
        .unwrap();
        assert_eq!(
            marks_of(&doc),
            vec![vec![restart], vec![PageNumberMark::Hide]]
        );
    }

    #[test]
    fn merge_paragraph_keeps_the_first_paragraphs_shape_and_drops_empty_runs() {
        let mut doc = doc_with(vec![
            para_with_shape(1, "", 3, Some("본문")), // 빈 문단(런 하나, 텍스트 없음)
            para_with_shape(2, "뒤", 5, Some("개요 1")),
        ]);
        apply(
            &mut doc,
            &Op::MergeParagraph {
                section: 0,
                block: 1,
            },
        )
        .unwrap();
        assert_eq!(texts_of(&doc), vec!["뒤"]);
        let Block::Paragraph(p) = &doc.sections[0].blocks[0] else {
            panic!()
        };
        assert_eq!(p.para_shape, 3, "앞 문단의 서식이 이긴다(한글 규약)");
        assert_eq!(p.style_name.as_deref(), Some("본문"));
        assert_eq!(run_texts(p), vec!["뒤"], "빈 런은 정리된다");
    }

    #[test]
    fn merge_paragraph_refuses_bad_targets() {
        let mut doc = doc_with(vec![simple_para(1, "가"), structural_para(2, "그림")]);
        // 표 앵커 문단은 표 컨트롤의 host — 본문 텍스트를 흡수하면 안 된다.
        let mut anchored = doc_with(vec![
            Paragraph {
                is_table_anchor: true,
                ..simple_para(1, "")
            },
            simple_para(2, "뒤"),
        ]);
        for block in [0usize, 1] {
            // 0 = 앞 문단 없음, 1 = 구조 문단
            let op = Op::MergeParagraph { section: 0, block };
            assert!(apply(&mut doc, &op).is_err(), "{op:?} 는 거절되어야 한다");
        }
        assert!(apply(
            &mut anchored,
            &Op::MergeParagraph {
                section: 0,
                block: 1
            }
        )
        .is_err());
        assert_eq!(texts_of(&doc), vec!["가", "그림"]);
        assert_eq!(texts_of(&anchored), vec!["", "뒤"]);
    }

    #[test]
    fn split_then_undo_restores_the_document() {
        let mut s = EditSession::new(doc_with(vec![simple_para(1, "가나다")]));
        s.do_op(&Op::SplitParagraph {
            section: 0,
            block: 0,
            at: 1,
        })
        .unwrap();
        assert_eq!(texts_of(s.doc()), vec!["가", "나다"]);
        assert!(s.undo());
        assert_eq!(texts_of(s.doc()), vec!["가나다"], "스냅샷 undo 하나로 복원");
        assert!(s.redo());
        assert_eq!(texts_of(s.doc()), vec!["가", "나다"]);
    }

    // ── undo groups (#371 atomic batch · #372 one snapshot per batch · #369 coalesced typing) ──────

    fn set_text(s: &mut EditSession, text: &str) -> Result<()> {
        s.do_op(&Op::SetParagraphRuns {
            section: 0,
            block: 0,
            runs: vec![RunSpec {
                text: text.into(),
                ..Default::default()
            }],
        })
    }

    #[test]
    fn group_is_one_undo_unit_and_one_snapshot() {
        let mut s = EditSession::new(doc_with(vec![simple_para(1, "가")]));
        s.begin_group(None).unwrap();
        for t in ["a", "ab", "abc"] {
            set_text(&mut s, t).unwrap();
        }
        assert_eq!(
            s.undo_stats().0,
            0,
            "a group holds no per-edit snapshot while open"
        );
        let out = s.end_group(None);
        assert_eq!(
            out,
            GroupOutcome {
                changed: true,
                joined: false
            }
        );
        assert_eq!(s.undo_stats().0, 1, "one snapshot for the whole group");
        assert_eq!(texts_of(s.doc()), vec!["abc"]);
        assert!(s.undo());
        assert_eq!(
            texts_of(s.doc()),
            vec!["가"],
            "one undo reverts the whole group"
        );
        assert!(!s.can_undo());
        assert!(s.redo());
        assert_eq!(
            texts_of(s.doc()),
            vec!["abc"],
            "one redo replays the whole group"
        );
    }

    #[test]
    fn aborted_group_leaves_doc_stacks_and_redo_untouched() {
        let mut s = EditSession::new(doc_with(vec![simple_para(1, "가")]));
        set_text(&mut s, "one").unwrap();
        set_text(&mut s, "two").unwrap();
        assert!(s.undo()); // redo stack now holds "two"
        let undo_before = s.undo_stats();
        s.begin_group(None).unwrap();
        set_text(&mut s, "x").unwrap();
        set_text(&mut s, "xy").unwrap();
        assert!(
            !s.can_redo(),
            "a commit inside the group opens a new branch"
        );
        assert!(s.abort_group());
        assert_eq!(texts_of(s.doc()), vec!["one"]);
        assert_eq!(s.undo_stats(), undo_before);
        assert!(s.redo(), "the redo branch survives an aborted group");
        assert_eq!(texts_of(s.doc()), vec!["two"]);
    }

    #[test]
    fn keyed_groups_join_the_top_unit_until_something_else_happens() {
        let mut s = EditSession::new(doc_with(vec![simple_para(1, "")]));
        for (t, key) in [("a", "w1"), ("ab", "w1"), ("ab ", "w2"), ("ab c", "w2")] {
            s.begin_group(Some(key)).unwrap();
            set_text(&mut s, t).unwrap();
            s.end_group(Some(key));
        }
        assert_eq!(s.undo_stats().0, 2, "two words → two undo units");
        assert!(s.undo());
        assert_eq!(texts_of(s.doc()), vec!["ab"], "first undo removes ' c'");
        assert!(s.undo());
        assert_eq!(texts_of(s.doc()), vec![""], "second undo removes 'ab'");
        assert!(s.redo());
        assert!(s.redo());
        assert_eq!(texts_of(s.doc()), vec!["ab c"]);

        // After undo/redo the key is gone: the next keyed group starts a fresh unit.
        s.begin_group(Some("w2")).unwrap();
        set_text(&mut s, "ab cd").unwrap();
        assert!(!s.end_group(Some("w2")).joined);
        // An ungrouped commit also ends the run.
        set_text(&mut s, "z").unwrap();
        s.begin_group(Some("w2")).unwrap();
        set_text(&mut s, "zz").unwrap();
        assert!(!s.end_group(Some("w2")).joined);
    }

    #[test]
    fn aborted_joined_group_keeps_the_unit_it_would_have_extended() {
        let mut s = EditSession::new(doc_with(vec![simple_para(1, "")]));
        s.begin_group(Some("k")).unwrap();
        set_text(&mut s, "a").unwrap();
        s.end_group(Some("k"));
        s.begin_group(Some("k")).unwrap();
        set_text(&mut s, "ab").unwrap();
        assert!(s.abort_group());
        assert_eq!(texts_of(s.doc()), vec!["a"]);
        assert_eq!(s.undo_stats().0, 1);
        assert!(s.undo());
        assert_eq!(texts_of(s.doc()), vec![""]);
    }

    #[test]
    fn empty_group_changes_nothing() {
        let mut s = EditSession::new(doc_with(vec![simple_para(1, "가")]));
        let rev = s.revision();
        s.begin_group(None).unwrap();
        assert!(s.begin_group(None).is_err(), "groups do not nest");
        assert_eq!(
            s.end_group(None),
            GroupOutcome {
                changed: false,
                joined: false
            }
        );
        assert_eq!(s.revision(), rev);
        assert!(!s.can_undo());
    }

    #[test]
    fn undo_and_redo_refuse_inside_a_group() {
        let mut s = EditSession::new(doc_with(vec![simple_para(1, "가")]));
        set_text(&mut s, "a").unwrap();
        s.begin_group(None).unwrap();
        assert!(!s.undo());
        assert!(!s.redo());
        s.end_group(None);
        assert!(s.undo());
    }

    #[test]
    fn set_undo_limits_trims_oldest_now() {
        let mut s = EditSession::new(doc_with(vec![simple_para(1, "가")]));
        for i in 0..15 {
            set_text(&mut s, &format!("t{i}")).unwrap();
        }
        assert_eq!(s.undo_stats().0, 15);
        s.set_undo_limits(10, 0);
        assert_eq!(s.undo_stats().0, 10);
        let mut undone = 0;
        while s.undo() {
            undone += 1;
        }
        assert_eq!(undone, 10);
        assert_eq!(
            texts_of(s.doc()),
            vec!["t4"],
            "the 5 oldest snapshots were evicted"
        );
    }
}
