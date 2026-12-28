//! Positioned layout — the bridge from line-broken paragraphs to the PAINT IR.
//!
//! [`NaiveLayout`](crate::NaiveLayout) emits bare [`LineSeg`]s (a `text_pos` + a vertical box) but
//! drops the one thing a renderer needs: the actual glyphs and their horizontal positions. This
//! module re-drives the SAME greedy break + vertical-accumulation paginator (so there is no second
//! layout truth) and emits, per page, fully **positioned** content in absolute page coordinates
//! (HWPUNIT, page-top-left origin, margins applied): every glyph's `(x, baseline, ch, size, color)`,
//! every anchored image's box, and per-line text boxes. `hwp-render` walks this into `PaintOp`s.
//!
//! Horizontal placement honors the paragraph's alignment (left/right/center/justify) by offsetting
//! the line's start within the body width — the layout engine's job, mirroring Hancom. Tables are
//! drawn as their outer + cell boxes (text inside cells is positioned recursively); per-column widths
//! use `Table::col_widths` when present, else an equal split — matching `table_height`'s accounting.

use hwp_model::prelude::*;

use crate::{
    layout_paragraph, line_forces_break, line_spacing_ratio, table_height, BASELINE_RATIO,
    NOTHING_DRAWN,
};

/// A single positioned glyph in absolute page coordinates (HWPUNIT, page-top-left origin).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlacedGlyphOrigin {
    /// A scalar or cluster carried by a document paragraph run.
    SourceText,
    /// A list/numbering marker synthesized by the first-party typesetter.
    GeneratedMarker,
    /// A page decoration synthesized from typed section metadata, such as a page number.
    PageDecoration,
    /// A bounded producer that has not yet established a more specific origin.
    Unknown,
}

#[derive(Clone, Debug)]
pub struct PlacedGlyph {
    /// Left edge of the glyph's advance box.
    pub x: f64,
    /// Baseline y (text sits ABOVE this by the ascent).
    pub baseline: f64,
    pub ch: char,
    /// Glyph size (EM) in HWPUNIT — the renderer scales this to its device units.
    pub size: f64,
    /// Resolved text color (from the run's [`CharShape`]).
    pub color: Color,
    /// Underline requested by the run's char shape (renderer draws the rule).
    pub underline: bool,
    /// Bold weight from the run's char shape (renderer picks a bold face / font-weight).
    pub bold: bool,
    /// Italic slant from the run's char shape (renderer uses an italic face / synthetic oblique).
    pub italic: bool,
    /// Requested font family (CharShape.font_family) — DISPLAY only (the renderer sets it as the SVG
    /// `font-family`); glyph advances still use the default metrics, so a font change re-displays
    /// without reflowing. `None` = the document default face.
    pub font: Option<String>,
    /// Display substitution for a Hanyang-PUA 옛한글 음절 (issue 062-2): the KS X 1026-1 첫가끝 자모
    /// 시퀀스 string to draw INSTEAD of `ch` (which is a full-width metric proxy '가', never drawn).
    /// The renderer draws this as ONE `<text>`/`draw_text` run so an old-hangul-capable OFL face
    /// (Noto Serif CJK KR / Source Han Serif K) shapes the conjoining jamo into a syllable. `None`
    /// for every ordinary glyph → byte-identical to before (`ch` is drawn).
    pub cluster: Option<String>,
    /// Source-neutral production class for visual diagnostics. This never contains text, addresses,
    /// field payloads, or font identity and does not affect layout or paint replay.
    pub origin: PlacedGlyphOrigin,
    /// Drawing-only horizontal scale factor anchored at the glyph's left edge `x` (#618, #655).
    /// It combines the run's 장평, stored-line fit, and (for a wider substituted face) its slot/real
    /// correction clamped at 0.70. Tight Hangul can also be limited by its ink edge (#667).
    /// Layout, carets, hit-testing, selection, and underlines keep using
    /// the separately computed logical `x` and advance.
    pub scale_x: f64,
    /// Drawing-only horizontal offset (HWPUNIT) of the glyph's drawn ORIGIN from `x` (#638). `0.0` for
    /// nearly every glyph; negative when a substituted face draws a full-width glyph's ink to the right
    /// of a slot the measured table narrowed (명조 `【` `「`), so the ink stays inside that slot. Paint
    /// (SVG · PDF) draws at `x + ink_dx` (a `scale_x` then anchors there); layout, carets, hit-testing,
    /// selection, underlines and shading keep using `x`, which stays the advance box's left edge.
    pub ink_dx: f64,
}

/// A positioned image/equation box in absolute page coordinates.
#[derive(Clone, Debug)]
pub struct PlacedImage {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    /// `bin_ref` into [`SemanticDoc::bin_data`]; empty for an equation placeholder.
    pub bin_ref: String,
    /// Precomputed equation SVG fragment (issue 062-5), carried straight to the SVG backend; `None`
    /// for real images and un-rendered equations (→ the stub box, byte-identical to before).
    pub svg: Option<String>,
    /// True for a table-cell image brush. Background images are painted before borders/text and are
    /// excluded from image selection/move APIs; normal inline pictures leave this false.
    pub is_background: bool,
    /// Source provenance: the `(section, block index)` anchor the image's paragraph occupies in the
    /// SemanticDoc — lets an overlay/edit map a placed box back to the editable model (the
    /// `image_bbox` query + a `SetImageSize` op). The renderer ignores these.
    pub section: usize,
    pub block: usize,
}

/// One STEP of a descending CELL PATH (issue 064 Tier-2): which cell of which table. `block` is a block
/// index — at level 0 the top-level table's `(section, block)` block index; at each deeper level the
/// index of the `Block::Table` INSIDE the previous cell's `blocks`. `(row, col)` is the cell address in
/// that table's `edit_target` grid. A length-1 path is exactly today's flat `(section, block, row, col)`,
/// so provenance stays 100% back-compat for a non-nested doc.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CellAddr {
    pub block: usize,
    pub row: usize,
    pub col: usize,
}

/// A positioned table's OUTER box in absolute page coordinates + its model anchor. Provenance only
/// (mirrors [`PlacedImage`]): lets a drag-to-move overlay map a table's placed box back to the
/// editable `(section, block)` so it can emit a `MoveBlock`. The renderer ignores these (the visible
/// table is drawn from `rects`/`lines`); they exist purely so `table_bbox`/`table_at` can find a table.
#[derive(Clone, Debug)]
pub struct PlacedTable {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    /// The `(section, block index)` anchor the OUTERMOST table occupies in the SemanticDoc. A NESTED
    /// table carries its outer table's `(section, block)` here (so `table_at` drag-to-move + the
    /// active-cell ring's `table_cell_box` keep resolving a real top-level block); its own descent is in
    /// `ancestors` + `self_block`.
    pub section: usize,
    pub block: usize,
    /// Logical row/column counts of the WHOLE table — so a quick-edit overlay can append a row
    /// (`TableInsertRows` wants the column count + the append-at row) without a second query. These are
    /// the full-table counts even on a continuation fragment (see `first_row`/`last_row`).
    pub rows: usize,
    pub cols: usize,
    /// The half-open ROW RANGE `[first_row, last_row)` this placed box covers. A table that fits one
    /// page is the degenerate single fragment `0..rows`. A table SPLIT across pages emits one
    /// `PlacedTable` per page, each keyed to the SAME `(section, block)` but covering only its rows — so
    /// a consumer must treat "a fragment is per-page" (pick by page / aggregate), never "one box = whole
    /// table". `cells` holds only this fragment's rows.
    pub first_row: usize,
    pub last_row: usize,
    /// Per-cell page rects (provenance only) so a double-click can resolve which CELL was hit — the
    /// basis for direct "표에 내용 작성" (point a cell → edit it). Empty for tables placed before this
    /// was added; populated by `place_table`. Holds only this fragment's rows when the table is split.
    pub cells: Vec<PlacedCell>,
    /// Descending ANCESTOR-cell path (issue 064 Tier-2) — EMPTY for a top-level table. Each entry is an
    /// enclosing cell, outermost first; combined with `self_block` + a `PlacedCell`'s `(row, col)` it
    /// yields the full leaf `CellPath` (`table_cell_at` appends `{ self_block, row, col }`). A non-nested
    /// doc never populates this, so its provenance is byte-for-byte what it was before Tier-2.
    pub ancestors: Vec<CellAddr>,
    /// This table's block index WITHIN ITS PARENT CELL's `blocks` (== `block`, the section block index,
    /// for a top-level table; the position of the `Block::Table` inside its outer cell for a nested one).
    /// The leaf `CellAddr.block` when `table_cell_at` closes the path.
    pub self_block: usize,
}

/// One placed table cell's page rect + its `(row, col)` address (provenance only; not drawn). Powers
/// `table_cell_at` — a double-click → the cell editor for exactly the clicked cell.
#[derive(Clone, Debug)]
pub struct PlacedCell {
    pub row: usize,
    pub col: usize,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl PlacedTable {
    /// The cell containing page-space `(x, y)` — tightest (smallest-area) on overlap so a merged cell
    /// doesn't swallow a smaller neighbour. `None` if the point is outside every cell.
    pub fn cell_at(&self, x: f64, y: f64) -> Option<&PlacedCell> {
        self.cells
            .iter()
            .filter(|c| x >= c.x && x <= c.x + c.w && y >= c.y && y <= c.y + c.h)
            .min_by(|a, b| (a.w * a.h).total_cmp(&(b.w * b.h)))
    }

    /// Descending `CellPath` to the cell at `(row, col)` of this fragment (issue #48).
    /// Ancestors (outermost first) plus this table's `{self_block, row, col}`.
    pub fn leaf_path(&self, row: usize, col: usize) -> Vec<CellAddr> {
        let mut path = self.ancestors.clone();
        path.push(CellAddr {
            block: self.self_block,
            row,
            col,
        });
        path
    }
}

/// What kind of top-level block a [`PlacedBlock`] band came from — lets a point-action UI label the
/// pointed target ("문단"/"표"/"그림") and decide whether to offer a caret vs an overlay.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockKind {
    Paragraph,
    Table,
    Image,
}

/// The page-space VERTICAL BAND a top-level block occupies on one page + its `(section, block)`
/// anchor. Unlike [`PlacedGlyph`] (no provenance), this is what lets the own-render surface answer
/// "which block did the user point at?" — the missing primitive behind point-to-scope / point-to-insert
/// in the 자체 렌더 view. One band per page-portion (a block spanning a page break gets a band on each
/// page it touches). `x/w` span the body column for a paragraph, or the table's own extent for a table;
/// resolution is by `y` (row-based pointing), see [`PlacedPage::block_at`]. Provenance only — not drawn.
#[derive(Clone, Debug)]
pub struct PlacedBlock {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub section: usize,
    pub block: usize,
    pub kind: BlockKind,
}

/// A positioned box (line text-box, cell, table outline, cell shade). The renderer emits these as
/// `PaintOp::Rect`; `fill` distinguishes a stroked border (None) from a shaded fill (Some(color)).
#[derive(Clone, Debug)]
pub struct PlacedRect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    /// Some → a filled rect (shading); None → a stroked outline (border/line box).
    pub fill: Option<Color>,
}

/// A positioned styled line segment (a single cell edge or a cell diagonal) in absolute page coords.
/// The renderer lowers these into `PaintOp::Line` — distinct from a `PlacedRect` box so a table can
/// draw exactly the sides the doc specifies, each with its own color/style/width.
#[derive(Clone, Debug)]
pub struct PlacedLine {
    pub x1: f64,
    pub y1: f64,
    pub x2: f64,
    pub y2: f64,
    pub color: Color,
    pub style: LineStyle,
    /// Stroke width in device px (the renderer scales to its units).
    pub width: f64,
}

/// All positioned content for one page, ready to lower into a `PageLayerTree`.
#[derive(Clone, Debug, Default)]
pub struct PlacedPage {
    pub width: f64,
    pub height: f64,
    /// Printable-area margins (HWPUNIT, page-top-left origin) from the section's `PageSetup`. Provenance
    /// for the editor's margin guides / ruler chrome — NOT drawn into the page SVG, so they never leak
    /// into export. 0 on a default page.
    pub margin_left: f64,
    pub margin_top: f64,
    pub margin_right: f64,
    pub margin_bottom: f64,
    pub glyphs: Vec<PlacedGlyph>,
    pub images: Vec<PlacedImage>,
    /// Per-table outer-box provenance (anchor → page rect). Provenance only; not drawn (see
    /// [`PlacedTable`]). Powers the drag-to-move overlay's `table_bbox`/`table_at`.
    pub tables: Vec<PlacedTable>,
    /// Per-top-level-block vertical bands (anchor → page band). Provenance only; not drawn. Powers
    /// `own_hit_test` (point → block) so the 자체 렌더 surface can scope/insert at what's pointed at.
    pub blocks: Vec<PlacedBlock>,
    pub rects: Vec<PlacedRect>,
    /// Per-edge cell borders + cell diagonals (styled lines). Drawn after `rects` (which now only
    /// carry shading + the LEGACY uniform box for cells without per-edge data).
    pub lines: Vec<PlacedLine>,
    /// Text rules: underlines (#405), just below the baseline, and strikeouts (#700), through the glyphs — one
    /// segment per contiguous stretch of a line (the spaces between the words included). Painted after the
    /// glyphs. Empty for a document without such runs, so its paint output is unchanged.
    pub underlines: Vec<PlacedLine>,
    /// Text background boxes (글자 음영 — charPr `shadeColor`, A-1) — one rect per contiguous shaded
    /// stretch of a line, covering the glyph EM box. Painted above cell fills, below borders and
    /// glyphs. Empty for a document without shaded runs, so its paint output is unchanged.
    pub text_shades: Vec<PlacedRect>,
    /// 칸 안 잘림(#534) — cells on this page whose content was partly NOT drawn because it did not fit
    /// a fixed-height cell (#347 clip). Provenance only; never painted. Empty when nothing was clipped.
    pub clipped_cells: Vec<PlacedClippedCell>,
    /// 도형 · 글상자 that this page holds but does not draw (#542) — report-only, never painted. Empty
    /// for a document without such shapes.
    pub undrawn_shapes: Vec<PlacedUndrawnShape>,
    /// Diagnostic counter (#618): how many glyphs on this page hit the horizontal compression floor
    /// (`0.70`) because the substituted face's drawn advance exceeded `slot / 0.70`. Never painted.
    pub glyph_scale_floor_hits: usize,
}

/// One 도형 a page holds but does not draw, with why (#542). `(section, block)` is the host paragraph — for
/// [`UndrawnShape::FloatingTableRows`] it is the table block (#544).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlacedUndrawnShape {
    pub section: usize,
    pub block: usize,
    pub reason: UndrawnShape,
}

/// Why a 도형 is not drawn. Only a 글자처럼 취급 `rect` (with a paragraph-only 글상자) is drawn so far.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UndrawnShape {
    /// A 묶음 개체 (`<hp:container>`) — its line space is kept, its members are not drawn.
    Group,
    /// Another kind (ellipse, polygon, line, …) — its line space is kept, the shape is not drawn.
    Shape,
    /// A floating shape (`treatAsChar="0"`) — neither placed nor drawn yet.
    Floating,
    /// A `rect` whose 글상자 body holds a table — the box is drawn, the body is not.
    TableInTextBox,
    /// Rows of a 글 앞 · 글 뒤 table (#544) that are not visible: no page follows to continue them on (a floating
    /// table never adds a page), or they run past the paper edge (a `keep_together` table, or one row taller
    /// than the room). Recorded on the last page the table touches.
    FloatingTableRows,
    /// A table caption that is not laid out (#543): a side (left / right) caption — no horizontal lane yet —,
    /// the caption of a 글 앞 · 글 뒤 table, or of a table nested in a cell. `(section, block)` is the table
    /// block (the outer table's for a nested one); recorded on the page where the table starts.
    TableCaption,
}

impl UndrawnShape {
    /// Stable machine-readable reason (the PDF `text-box` notice's `code`).
    pub fn code(self) -> &'static str {
        match self {
            Self::Group => "group-not-drawn",
            Self::Shape => "shape-not-drawn",
            Self::Floating => "floating-shape-not-drawn",
            Self::TableInTextBox => "text-box-table-not-drawn",
            Self::FloatingTableRows => "floating-table-rows-not-drawn",
            Self::TableCaption => "table-caption-not-drawn",
        }
    }
}

/// One table cell whose content did not fit and was partly left undrawn. Counted where the drawing
/// decides it (`place_cell_content`), not re-measured, so it agrees with the painted page exactly.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlacedClippedCell {
    /// The `(section, block)` of the OUTERMOST table (nested tables carry their outer table's block,
    /// like [`PlacedTable`]); `row`/`col` are the cell's address in the table that owns it.
    pub section: usize,
    pub block: usize,
    pub row: usize,
    pub col: usize,
    /// The cell box on this page (HWPUNIT, page-top-left origin).
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    /// Lines with ink (a visible glyph or an object) whose baseline fell below the cell box and were
    /// not drawn. Blank lines below the box are not counted — nothing is lost.
    pub hidden_lines: usize,
    /// Nested tables that started below the cell box and were not drawn.
    pub hidden_tables: usize,
}

/// Add `[x, x + advance]` of a shaded glyph's EM box to `page.text_shades`, extending the previous
/// box when this glyph continues it on the same line (same top/height/color, abutting x).
fn push_text_shade(
    page: &mut PlacedPage,
    x: f64,
    advance: f64,
    baseline: f64,
    size: f64,
    color: Color,
) {
    if advance.is_nan() || size.is_nan() || advance <= 0.0 || size <= 0.0 {
        return;
    }
    let y = baseline - crate::BASELINE_RATIO * size;
    if let Some(last) = page.text_shades.last_mut() {
        if (last.y - y).abs() < 0.5
            && (last.h - size).abs() < 0.5
            && last.fill == Some(color)
            && (last.x + last.w - x).abs() < 1.0
        {
            last.w = x + advance - last.x;
            return;
        }
    }
    page.text_shades.push(PlacedRect {
        x,
        y,
        w: advance,
        h: size,
        fill: Some(color),
    });
}

/// Underline offset below the baseline, as a fraction of the glyph EM (#405).
const UNDERLINE_OFFSET_EM: f64 = 0.12;
/// Strikeout height above the baseline, as a fraction of the glyph EM (#700).
const STRIKEOUT_OFFSET_EM: f64 = 0.3;
/// Underline and strikeout stroke width as a fraction of the glyph EM in device px (#405); the SVG sink clamps to
/// its hairline floor.
const UNDERLINE_WIDTH_EM: f64 = 0.06;
/// HWPUNIT per device px — the same factor the renderer divides by (`hwp-render::HWPUNIT_PER_PX`).
const UNDERLINE_HWPUNIT_PER_PX: f64 = 75.0;

/// Add a rule `[x, x + advance]` at `y` under or through a glyph to `page.underlines`, extending the segment
/// this glyph continues on the same line (same y and color, abutting x). A glyph has at most two rules, so
/// that segment is one of the last two.
fn push_text_rule(page: &mut PlacedPage, x: f64, advance: f64, y: f64, size: f64, color: Color) {
    if advance.is_nan() || size.is_nan() || advance <= 0.0 || size <= 0.0 {
        return;
    }
    let x2 = x + advance;
    let continued = page
        .underlines
        .iter_mut()
        .rev()
        .take(2)
        .find(|l| (l.y1 - y).abs() < 0.5 && l.color == color && (l.x2 - x).abs() < 1.0);
    if let Some(last) = continued {
        last.x2 = x2;
        last.y2 = y;
        return;
    }
    page.underlines.push(PlacedLine {
        x1: x,
        y1: y,
        x2,
        y2: y,
        color,
        style: LineStyle::Solid,
        width: size / UNDERLINE_HWPUNIT_PER_PX * UNDERLINE_WIDTH_EM,
    });
}

impl PlacedPage {
    /// Resolve a page-space point to the top-level block the user pointed at — the missing primitive
    /// for own-render point-to-scope / point-to-insert. Resolution is ROW-BASED (by `y`): the band
    /// whose vertical extent contains the point wins (tightest height if bands overlap, e.g. a table
    /// inside the flow); if the point falls in an inter-block gap or a margin, the vertically NEAREST
    /// band wins so a near-miss still scopes a real block. `None` only when the page has no blocks.
    pub fn block_at(&self, _x: f64, y: f64) -> Option<&PlacedBlock> {
        if self.blocks.is_empty() {
            return None;
        }
        self.blocks
            .iter()
            .filter(|b| y >= b.y && y <= b.y + b.h)
            .min_by(|a, c| a.h.total_cmp(&c.h))
            .or_else(|| {
                self.blocks
                    .iter()
                    .min_by(|a, c| band_vdist(a, y).total_cmp(&band_vdist(c, y)))
            })
    }
}

/// Vertical distance from `y` to a block's band `[b.y, b.y + b.h]` (0 inside the band).
fn band_vdist(b: &PlacedBlock, y: f64) -> f64 {
    if y < b.y {
        b.y - y
    } else if y > b.y + b.h {
        y - (b.y + b.h)
    } else {
        0.0
    }
}

/// Record full-width band(s) for a top-level block that occupies `[start_page,start_y] ..
/// [end_page,end_y]` in the flow (page-relative y's), one band per page-portion it touches. `mt`/`body_h`
/// frame the body box so a block spanning a page break gets the right slice on each page.
#[allow(clippy::too_many_arguments)]
fn record_block_band(
    pages: &mut [PlacedPage],
    start_page: usize,
    start_y: f64,
    end_page: usize,
    end_y: f64,
    ml: f64,
    body_w: f64,
    mt: f64,
    body_h: f64,
    section: usize,
    block: usize,
    kind: BlockKind,
) {
    if start_page == end_page {
        if let Some(pg) = pages.get_mut(start_page) {
            pg.blocks.push(PlacedBlock {
                x: ml,
                y: start_y,
                w: body_w,
                h: (end_y - start_y).max(0.0),
                section,
                block,
                kind,
            });
        }
        return;
    }
    if let Some(pg) = pages.get_mut(start_page) {
        pg.blocks.push(PlacedBlock {
            x: ml,
            y: start_y,
            w: body_w,
            h: (mt + body_h - start_y).max(0.0),
            section,
            block,
            kind,
        });
    }
    for p in (start_page + 1)..end_page {
        if let Some(pg) = pages.get_mut(p) {
            pg.blocks.push(PlacedBlock {
                x: ml,
                y: mt,
                w: body_w,
                h: body_h,
                section,
                block,
                kind,
            });
        }
    }
    if let Some(pg) = pages.get_mut(end_page) {
        pg.blocks.push(PlacedBlock {
            x: ml,
            y: mt,
            w: body_w,
            h: (end_y - mt).max(0.0),
            section,
            block,
            kind,
        });
    }
}

/// Positioned, paginated document — the renderer's direct input.
#[derive(Clone, Debug, Default)]
pub struct PlacedDoc {
    pub pages: Vec<PlacedPage>,
    /// 쪽 번호를 그리지 않은 구역과 그 이유 — 원본을 읽으며 끈 것([`Section::page_number_off`])과 조판이
    /// 표지가 놓인 쪽을 찾지 못한 것을 한 목록으로 모은다. PDF 내보내기가 진단으로 싣는다.
    pub page_number_off: Vec<PageNumberOffNotice>,
}

impl PlacedDoc {
    /// Total number of glyphs across all pages that hit the horizontal compression floor (#618).
    pub fn glyph_scale_floor_hits(&self) -> usize {
        self.pages.iter().map(|p| p.glyph_scale_floor_hits).sum()
    }
}

/// One section that draws no page number, with why.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PageNumberOffNotice {
    pub section: usize,
    /// The section's first page (0-based) — where its numbers would have started.
    pub first_page: usize,
    pub reason: PageNumberOff,
}

fn page_number_notice(
    section: &Section,
    section_index: usize,
    first_page: usize,
    marks: &PageNumberMarkPages,
) -> Option<PageNumberOffNotice> {
    let reason = section.page_number_off.or_else(|| {
        (section.page_number.is_some() && marks.unresolved).then_some(PageNumberOff::UnplacedMark)
    })?;
    Some(PageNumberOffNotice {
        section: section_index,
        first_page,
        reason,
    })
}

/// Place a whole [`SemanticDoc`] into positioned pages, re-driving the paginator so screen == the
/// `NaiveLayout` page count. `fonts` supplies advances (inject [`crate::RealFontMetrics`] under the
/// `shaper` feature for real glyph widths; [`crate::ApproxFontMetrics`] otherwise).
pub fn place_doc(doc: &SemanticDoc, fonts: &dyn FontMetricsProvider) -> PlacedDoc {
    if crate::uses_column_flow(doc) {
        return place_doc_columns(doc, fonts);
    }
    let mut pages: Vec<PlacedPage> = vec![PlacedPage::default()];
    let mut page_number_off = Vec::new();
    let mut started = false; // any content placed on the current page yet?

    for (sec_idx, sec) in doc.sections.iter().enumerate() {
        let page = &sec.page;
        // 본문 상자는 crate::body_box 단일 지점에서 — 머리말/꼬리말/제본 여백까지 반영해야
        // NaiveLayout 과 쪽수가 어긋나지 않는다(LOCKSTEP, 이슈 074).
        let (ml, mt, body_w, body_h) = crate::body_box(page);

        // Each section starts on a fresh page (matches OWPML section→page + NaiveLayout).
        if started {
            pages.push(PlacedPage::default());
        }
        set_page_size(pages.last_mut().unwrap(), page);
        // After the fresh-page push: decorations must start on THIS section's first page,
        // not the previous section's last page (PR #46 review).
        let section_first_page = pages.len() - 1;
        // "쪽 나누기 앞에서" — NaiveLayout/block_pages 와 공유하는 단일 판정(이슈 080, LOCKSTEP).
        let brk = crate::section_page_breaks(sec, doc);
        let mut vert = 0.0f64; // page-relative vertical cursor (within the body box)
                               // 이슈 307 — 마지막으로 **뭔가 그린** 쪽. 강제 개쪽은 이 쪽에서만 실행된다.
        let mut last_drawn = NOTHING_DRAWN;
        // 쪽 번호 표지가 놓인 쪽(S2). 조판에는 영향이 없고 꾸밈(쪽 번호)만 읽는다.
        let mut marks = PageNumberMarkPages::default();
        // #544 — 글 앞 · 글 뒤 표의 자리. NaiveLayout · block_pages 와 같은 판정(LOCKSTEP).
        let floats = crate::SectionFloatTables::of(sec);
        // 문단 기준 위아래 표의 시각적 흐름 순서(NaiveLayout · block_pages 와 같은 판정, LOCKSTEP).
        let flow_plan = crate::SectionFlowPlan::of(sec);
        let after_blank = crate::AfterBlank::of(sec, &flow_plan, &brk);
        let mut behind_table = false; // the last block laid out is a table that ends above the page end
        let mut anchor_origin: Option<crate::AnchorOrigin> = None;
        // #647 — 한 호스트 줄에 나란히 놓이는 표(NaiveLayout · block_pages 와 같은 판정).
        let mut line_tables = crate::LineTables::of(&sec.blocks, body_w, doc, fonts);
        // #541 — 빈 줄 감추기(NaiveLayout · block_pages 와 같은 판정).
        let mut hider = crate::EmptyLineHider::of(sec);
        // 쪽 아래를 넘은 떠 있는 표의 나머지 행 — 구역을 다 놓은 뒤 다음 쪽들 맨 위에 그린다.
        let mut float_rest: Vec<FloatTableRest> = Vec::new();
        // 「다음 문단과 함께」 묶음(세 걸음이 같은 판정, LOCKSTEP).
        let keep = crate::KeepWithNext::of(sec, doc, fonts, body_w, &floats, &flow_plan, &brk);

        for &blk_idx in flow_plan.order() {
            let block = &sec.blocks[blk_idx];
            if keep.moves(blk_idx, vert, body_h) {
                new_page(&mut pages, page);
                vert = 0.0;
            }
            match block {
                Block::Paragraph(p) => {
                    let ps = doc.para_shapes.get(p.para_shape);
                    // 이슈 307 — 그려진 것이 없는 쪽에서는 강제 개쪽이 무동작이다.
                    if brk[blk_idx] && last_drawn == pages.len() - 1 {
                        new_page(&mut pages, page);
                        vert = 0.0;
                    }
                    // A pure table anchor reserves NO height + draws nothing — the following Table block
                    // owns the space. Mirrors NaiveLayout + block_pages (skip its line) for lockstep.
                    // #544 — an anchor whose tables all float over the text keeps its line.
                    if floats.skips_line(blk_idx, p) {
                        marks.anchor(sec, blk_idx, p);
                        started = true;
                        continue;
                    }
                    // #541 — 감춘 빈 문단은 위 · 아래 간격도 쓰지 않는다: 문단 위로 되돌린다.
                    let para_top = vert;
                    if vert > 0.0 {
                        vert += ps.map(|s| s.space_before).unwrap_or(0).max(0) as f64;
                    }
                    let bstart_page = pages.len() - 1;
                    let bstart_y = mt + vert;
                    let blank = after_blank[blk_idx].only(std::mem::take(&mut behind_table));
                    let placed_para = place_paragraph(
                        p,
                        doc,
                        fonts,
                        ml,
                        mt,
                        body_w,
                        body_h,
                        &mut vert,
                        &mut pages,
                        page,
                        sec_idx,
                        blk_idx,
                        &mut last_drawn,
                        blank,
                        true,
                        &mut hider,
                    );
                    if flow_plan.has_deferred_for(blk_idx) {
                        crate::AnchorOrigin::record_paragraph(
                            &mut anchor_origin,
                            blk_idx,
                            placed_para.anchor_page,
                            0,
                            placed_para.frame.para_top - mt,
                            pages.len() - 1,
                            0,
                            placed_para.inline_bottom,
                        );
                    }
                    marks.on_page(placed_para.first_line_page, p);
                    // #544 — 이 문단이 품은 글 앞 · 글 뒤 표를 문단 위 자리에 그린다(흐름은 안 쓴다).
                    for t_idx in floats.hosted_by(blk_idx) {
                        let Some(Block::Table(t)) = sec.blocks.get(t_idx) else {
                            continue;
                        };
                        let at = placed_para.anchor_page;
                        // 다음 쪽에서 잇는 표의 쪽 번호 표지는 잇기를 그린 뒤(구역 끝)에 찾는다.
                        match place_floating_table(
                            &mut pages,
                            at,
                            t,
                            &placed_para.frame,
                            doc,
                            fonts,
                            sec_idx,
                            t_idx,
                        ) {
                            Some(rest) => float_rest.push(rest),
                            None => marks.on_table(
                                &pages,
                                at,
                                at,
                                sec_idx,
                                t_idx,
                                &sec.blocks[t_idx],
                                t,
                            ),
                        }
                        crate::mark_drawn(&mut last_drawn, at);
                    }
                    // Provenance band for point-to-scope: the paragraph's row extent on each page it
                    // touched. Tag it IMAGE when it carries an anchored object so the UI can label it.
                    let bend_page = pages.len() - 1;
                    let bend_y = mt + vert;
                    let kind = if paragraph_has_object(p) {
                        BlockKind::Image
                    } else {
                        BlockKind::Paragraph
                    };
                    record_block_band(
                        &mut pages,
                        bstart_page,
                        bstart_y,
                        bend_page,
                        bend_y,
                        ml,
                        body_w,
                        mt,
                        body_h,
                        sec_idx,
                        blk_idx,
                        kind,
                    );
                    // #541 — 감춘 빈 문단은 위 간격까지 되돌린다(아래 간격도 쓰지 않는다).
                    if placed_para.hidden {
                        vert = para_top;
                    } else {
                        vert += flow_plan.space_after(blk_idx, ps);
                    }
                    started = true;
                }
                Block::Table(t) => {
                    // 표 앞 강제 개쪽(이슈 080) — 바깥 여백보다 먼저. NaiveLayout/block_pages 동일.
                    // 이슈 307 — 그려진 것이 없는 쪽에서는 강제 개쪽이 무동작이다.
                    if brk[blk_idx] && last_drawn == pages.len() - 1 {
                        new_page(&mut pages, page);
                        vert = 0.0;
                    }
                    // #544 — 글 앞 · 글 뒤 표는 흐름 높이를 쓰지 않는다. 호스트 문단이 그 자리에 그리고
                    // (문단을 놓을 때), 호스트가 그리지 않으면 여기서 지금 커서를 문단 위로 삼아 그린다.
                    if crate::table_floats_over_text(t) {
                        if floats.drawn_by(blk_idx).is_none() {
                            let at = pages.len() - 1;
                            let frame = FloatFrame {
                                body: (ml, mt, body_w, body_h),
                                column: (ml, body_w),
                                para: (ml, body_w),
                                para_top: mt + vert,
                            };
                            match place_floating_table(
                                &mut pages, at, t, &frame, doc, fonts, sec_idx, blk_idx,
                            ) {
                                Some(rest) => float_rest.push(rest),
                                None => marks.on_table(&pages, at, at, sec_idx, blk_idx, block, t),
                            }
                            crate::mark_drawn(&mut last_drawn, at);
                        }
                        started = true;
                        continue;
                    }
                    // Promote a 1×1 frame-wrapper (자가진단표) to its inner table so a tall nested grid
                    // splits at row granularity instead of bumping whole; the outer box rides along as
                    // `frame` and is redrawn per page fragment. Identical predicate in NaiveLayout +
                    // block_pages → lockstep.
                    let frame_caption_shadowed = crate::frame_caption_shadowed(t);
                    let unwrapped = crate::unwrap_frame_table(t);
                    let (t, frame) = match &unwrapped {
                        Some((inner, f)) => (inner, *f),
                        None => (t, None),
                    };
                    // #647 — 한 호스트 줄의 둘째 표부터는 줄 위로 돌아가 나란히 — 제 폭으로, 줄 왼쪽에서 앞 표들 다음 자리에
                    // (LOCKSTEP: NaiveLayout · block_pages).
                    if let Some((host, voff)) = flow_plan.deferred(blk_idx) {
                        vert = crate::AnchorOrigin::deferred_vert(
                            anchor_origin,
                            host,
                            pages.len() - 1,
                            0,
                            voff,
                            vert,
                        );
                    }
                    let entry_page = pages.len() - 1;
                    vert = line_tables.begin(t, blk_idx, entry_page, vert, body_h, |w| {
                        crate::table_page_flow_row_heights(t, w, body_h, doc, fonts)
                            .iter()
                            .sum()
                    });
                    let entry = (entry_page, vert);
                    let body_w = line_tables.width(blk_idx, body_w);
                    let ml = ml + line_tables.x(blk_idx);
                    // Outer top margin (바깥 여백): the gap HWP keeps above the table — at the top of a page
                    // only above one that stands in its paragraph's line.
                    vert += crate::block_table_top_margin(
                        &line_tables,
                        &sec.blocks,
                        blk_idx,
                        t,
                        vert,
                        body_w,
                        body_h,
                        doc,
                        fonts,
                    );
                    let rows = crate::table_row_heights(t, body_w, doc, fonts);
                    if let Some((_, caption_height)) =
                        crate::table_caption_metrics(t, body_w, doc, fonts)
                    {
                        if crate::keep_captioned_table_on_fresh_lane(
                            t,
                            &rows,
                            caption_height,
                            vert,
                            body_h,
                        ) {
                            new_page(&mut pages, page);
                            vert = 0.0;
                        }
                    }
                    if t.caption
                        .as_ref()
                        .is_some_and(|caption| caption.position == TableCaptionPosition::Top)
                    {
                        vert = place_caption(
                            t.caption.as_ref().expect("checked caption"),
                            doc,
                            fonts,
                            ml,
                            mt,
                            body_w,
                            body_h,
                            vert,
                            &mut pages,
                            page,
                            sec_idx,
                            blk_idx,
                        );
                        vert += t.caption.as_ref().unwrap().spacing.max(0) as f64;
                    }
                    let start_page = pages.len() - 1;
                    // #543 — 옆(왼 · 오른) 캡션은 아직 배치하지 않는다 — 알린다.
                    report_unplaced_caption(&mut pages[start_page], t, sec_idx, blk_idx, false);
                    if frame_caption_shadowed {
                        // #543 — 틀과 올려진 안쪽 표가 둘 다 캡션을 가지면 안쪽 것만 그린다 — 틀의 것은 알린다.
                        report_undrawn(
                            &mut pages[start_page],
                            sec_idx,
                            blk_idx,
                            UndrawnShape::TableCaption,
                        );
                    }
                    // place_table SPLITS the table across pages itself (한글식 row-level break): a
                    // first-row reserve, then a new page whenever the next row crosses the body bottom,
                    // emitting one bordered fragment per page. Returns the final page-relative cursor.
                    vert = place_table(
                        t, doc, fonts, ml, mt, body_h, vert, body_w, &mut pages, page, sec_idx,
                        blk_idx, frame,
                    );
                    last_drawn = pages.len() - 1; // 이슈 307 — 표는 그려진다
                    if t.caption
                        .as_ref()
                        .is_some_and(|caption| caption.position == TableCaptionPosition::Bottom)
                    {
                        vert += t.caption.as_ref().unwrap().spacing.max(0) as f64;
                        vert = place_caption(
                            t.caption.as_ref().expect("checked caption"),
                            doc,
                            fonts,
                            ml,
                            mt,
                            body_w,
                            body_h,
                            vert,
                            &mut pages,
                            page,
                            sec_idx,
                            blk_idx,
                        );
                    }
                    let end_page = pages.len() - 1;
                    behind_table = crate::AfterBlank::is_behind(vert, body_h);
                    if let Some(host) = flow_plan.inline_host(blk_idx) {
                        let first_frag_page = (entry.0..=end_page)
                            .find(|&p| {
                                pages[p].tables.iter().any(|pt| {
                                    pt.section == sec_idx
                                        && pt.block == blk_idx
                                        && pt.ancestors.is_empty()
                                })
                            })
                            .unwrap_or(end_page);
                        crate::AnchorOrigin::record_inline_table(
                            &mut anchor_origin,
                            host,
                            entry.0,
                            0,
                            entry.1,
                            first_frag_page,
                            0,
                            end_page,
                            0,
                            vert + t.outer_margin_bottom.max(0) as f64,
                        );
                    }
                    marks.on_table(&pages, start_page, end_page, sec_idx, blk_idx, block, t);
                    // Provenance bands for point-to-scope: one band per fragment page from its ACTUAL box,
                    // so own_hit_test resolves the table — and the scope pin hugs it — on EVERY page it
                    // touches. A degenerate 0×N table pushes no fragment, so the find simply yields none.
                    for pg in pages.iter_mut().take(end_page + 1).skip(start_page) {
                        let band = pg
                            .tables
                            .iter()
                            .rev()
                            // The OUTER fragment only (`ancestors.is_empty()`): a NESTED table (issue 064
                            // Tier-2) now shares this `(section, block)`, so without this guard `rev().find`
                            // would grab the nested box and shrink the point-to-scope band.
                            .find(|pt| {
                                pt.section == sec_idx
                                    && pt.block == blk_idx
                                    && pt.ancestors.is_empty()
                            })
                            .map(|pt| PlacedBlock {
                                x: pt.x,
                                y: pt.y,
                                w: pt.w,
                                h: pt.h,
                                section: sec_idx,
                                block: blk_idx,
                                kind: BlockKind::Table,
                            });
                        if let Some(b) = band {
                            pg.blocks.push(b);
                        }
                    }
                    // Outer bottom margin so the next block doesn't abut the table. NO trailing
                    // page-slice: place_table already broke every row that didn't fit, so any leftover
                    // (an over-tall row's clipped overflow, or a bottom-margin spill) is left as
                    // vert>body_h and resolved by the NEXT block's page reserve — IDENTICAL to
                    // NaiveLayout, keeping the two page counts in lockstep (a `while vert>body_h` here
                    // would re-fragment an over-tall row that NaiveLayout leaves whole → page drift).
                    let after = crate::table_after_advance(t, &sec.blocks, blk_idx, doc);
                    vert = line_tables.end(t, blk_idx, entry, pages.len() - 1, vert, after);
                    if let Some((host, _)) = flow_plan.deferred(blk_idx) {
                        crate::AnchorOrigin::advance_deferred(
                            &mut anchor_origin,
                            host,
                            pages.len() - 1,
                            0,
                            vert,
                        );
                    }
                    started = true;
                }
            }
        }
        // #544 — 쪽 아래를 넘은 떠 있는 표는 흐름이 만든 다음 쪽들 맨 위에서 잇는다(쪽을 더하지 않는다).
        for rest in float_rest {
            if let Some(block @ Block::Table(t)) = sec.blocks.get(rest.block) {
                let last =
                    continue_floating_table(&mut pages, rest, t, mt, body_h, doc, fonts, sec_idx);
                marks.on_table(&pages, rest.page, last, sec_idx, rest.block, block, t);
            }
        }
        marks.finish(pages.len() - 1);
        place_section_decorations(&mut pages, section_first_page, sec, doc, fonts, &marks);
        page_number_off.extend(page_number_notice(sec, sec_idx, section_first_page, &marks));
    }
    PlacedDoc {
        pages,
        page_number_off,
    }
}

/// Explicit-column placement lane. The established single-column implementation above is retained
/// unchanged and remains the path for every document without a column-zone/break signal.
fn place_doc_columns(doc: &SemanticDoc, fonts: &dyn FontMetricsProvider) -> PlacedDoc {
    // #647 — 문서에 저장된 호스트 줄이 있는가(표마다 다시 훑지 않게 한 번).
    let mut pages = vec![PlacedPage::default()];
    let mut page_number_off = Vec::new();
    let mut started = false;
    for (section_index, section) in doc.sections.iter().enumerate() {
        let page = &section.page;
        let (body_x, body_y, body_w, body_h) = crate::body_box(page);
        if started {
            pages.push(PlacedPage::default());
        }
        set_page_size(pages.last_mut().expect("page exists"), page);
        let section_first_page = pages.len() - 1;
        let breaks = crate::section_page_breaks(section, doc);
        let mut flow = crate::ColumnFlow::new(body_w);
        let mut marks = PageNumberMarkPages::default();
        // #544 — 글 앞 · 글 뒤 표(한 단 걸음과 같은 판정).
        let floats = crate::SectionFloatTables::of(section);
        let flow_plan = crate::SectionFlowPlan::of(section);
        let mut anchor_origin: Option<crate::AnchorOrigin> = None;
        let mut float_rest: Vec<FloatTableRest> = Vec::new();

        for &block_index in flow_plan.order() {
            let block = &section.blocks[block_index];
            match block {
                Block::Paragraph(paragraph) => {
                    let shape = doc.para_shapes.get(paragraph.para_shape);
                    if let Some(columns) = &paragraph.column_layout_before {
                        if flow.start_zone(columns, body_w, body_h) {
                            new_page(&mut pages, page);
                        }
                    }
                    if breaks[block_index] && flow.y() > 0.0 {
                        new_page(&mut pages, page);
                        flow.reset_page();
                    } else if paragraph.column_break_before && flow.advance_column() {
                        new_page(&mut pages, page);
                    }
                    if floats.skips_line(block_index, paragraph) {
                        marks.anchor(section, block_index, paragraph);
                        started = true;
                        continue;
                    }
                    if flow.vert() > 0.0 {
                        flow.add(shape.map(|value| value.space_before).unwrap_or(0).max(0) as f64);
                    }
                    let start_page = pages.len() - 1;
                    let start_column = flow.column_index();
                    let start_box = flow.box_now();
                    let start_y = body_y + flow.y();
                    let placed_para = place_paragraph_columns(
                        paragraph,
                        doc,
                        fonts,
                        body_x,
                        body_y,
                        body_h,
                        &mut flow,
                        &mut pages,
                        page,
                        section_index,
                        block_index,
                        None,
                        true,
                    );
                    if flow_plan.has_deferred_for(block_index) {
                        crate::AnchorOrigin::record_paragraph(
                            &mut anchor_origin,
                            block_index,
                            placed_para.anchor_page,
                            placed_para.anchor_col,
                            placed_para.anchor_vert,
                            pages.len() - 1,
                            flow.column_index(),
                            placed_para.inline_bottom,
                        );
                    }
                    marks.on_page(placed_para.first_line_page, paragraph);
                    // #544 — 이 문단이 품은 글 앞 · 글 뒤 표(한 단 걸음과 같다).
                    for t_idx in floats.hosted_by(block_index) {
                        let Some(Block::Table(t)) = section.blocks.get(t_idx) else {
                            continue;
                        };
                        let at = placed_para.anchor_page;
                        match place_floating_table(
                            &mut pages,
                            at,
                            t,
                            &placed_para.frame,
                            doc,
                            fonts,
                            section_index,
                            t_idx,
                        ) {
                            Some(rest) => float_rest.push(rest),
                            None => marks.on_table(
                                &pages,
                                at,
                                at,
                                section_index,
                                t_idx,
                                &section.blocks[t_idx],
                                t,
                            ),
                        }
                    }
                    let end_page = pages.len() - 1;
                    let end_y = body_y + flow.y();
                    let kind = if paragraph_has_object(paragraph) {
                        BlockKind::Image
                    } else {
                        BlockKind::Paragraph
                    };
                    if start_page == end_page && start_column == flow.column_index() {
                        pages[start_page].blocks.push(PlacedBlock {
                            x: body_x + start_box.x,
                            y: start_y,
                            w: start_box.width,
                            h: (end_y - start_y).max(0.0),
                            section: section_index,
                            block: block_index,
                            kind,
                        });
                    }
                    flow.add(flow_plan.space_after(block_index, shape));
                    started = true;
                }
                Block::Table(table) => {
                    if breaks[block_index] && flow.y() > 0.0 {
                        new_page(&mut pages, page);
                        flow.reset_page();
                    }
                    // #544 — 떠 있는 표는 흐름을 쓰지 않는다(한 단 걸음과 같다).
                    if crate::table_floats_over_text(table) {
                        if floats.drawn_by(block_index).is_none() {
                            let at = pages.len() - 1;
                            let column = flow.box_now();
                            let frame = FloatFrame {
                                body: (body_x, body_y, body_w, body_h),
                                column: (body_x + column.x, column.width),
                                para: (body_x + column.x, column.width),
                                para_top: body_y + flow.y(),
                            };
                            match place_floating_table(
                                &mut pages,
                                at,
                                table,
                                &frame,
                                doc,
                                fonts,
                                section_index,
                                block_index,
                            ) {
                                Some(rest) => float_rest.push(rest),
                                None => marks.on_table(
                                    &pages,
                                    at,
                                    at,
                                    section_index,
                                    block_index,
                                    block,
                                    table,
                                ),
                            }
                        }
                        started = true;
                        continue;
                    }
                    let frame_caption_shadowed = crate::frame_caption_shadowed(table);
                    let promoted = crate::unwrap_frame_table(table);
                    let (table, frame) = match &promoted {
                        Some((inner, frame)) => (inner, *frame),
                        None => (table, None),
                    };
                    if let Some((host, voff)) = flow_plan.deferred(block_index) {
                        let next_v = crate::AnchorOrigin::deferred_vert(
                            anchor_origin,
                            host,
                            pages.len() - 1,
                            flow.column_index(),
                            voff,
                            flow.vert(),
                        );
                        flow.set_vert(next_v);
                    }
                    let entry_lane = (pages.len() - 1, flow.column_index(), flow.vert());
                    if flow.vert() > 0.0 {
                        flow.add(table.outer_margin_top.max(0) as f64);
                    }
                    let rows = crate::table_row_heights(table, flow.min_width(), doc, fonts);
                    if let Some((_, caption_height)) =
                        crate::table_caption_metrics(table, flow.min_width(), doc, fonts)
                    {
                        if crate::keep_captioned_table_on_fresh_lane(
                            table,
                            &rows,
                            caption_height,
                            flow.vert(),
                            flow.available_height(body_h),
                        ) && flow.advance_column()
                        {
                            new_page(&mut pages, page);
                        }
                    }
                    if table
                        .caption
                        .as_ref()
                        .is_some_and(|caption| caption.position == TableCaptionPosition::Top)
                    {
                        place_caption_columns(
                            table.caption.as_ref().expect("checked caption"),
                            doc,
                            fonts,
                            body_x,
                            body_y,
                            body_h,
                            &mut flow,
                            &mut pages,
                            page,
                            section_index,
                            block_index,
                        );
                        flow.add(table.caption.as_ref().unwrap().spacing.max(0) as f64);
                    }
                    let start_page = pages.len() - 1;
                    report_unplaced_caption(
                        &mut pages[start_page],
                        table,
                        section_index,
                        block_index,
                        false,
                    );
                    if frame_caption_shadowed {
                        report_undrawn(
                            &mut pages[start_page],
                            section_index,
                            block_index,
                            UndrawnShape::TableCaption,
                        );
                    }
                    let first_frag = place_table_columns(
                        table,
                        doc,
                        fonts,
                        body_x,
                        body_y,
                        body_h,
                        &mut flow,
                        &mut pages,
                        page,
                        section_index,
                        block_index,
                        frame,
                    );
                    if table
                        .caption
                        .as_ref()
                        .is_some_and(|caption| caption.position == TableCaptionPosition::Bottom)
                    {
                        flow.add(table.caption.as_ref().unwrap().spacing.max(0) as f64);
                        place_caption_columns(
                            table.caption.as_ref().expect("checked caption"),
                            doc,
                            fonts,
                            body_x,
                            body_y,
                            body_h,
                            &mut flow,
                            &mut pages,
                            page,
                            section_index,
                            block_index,
                        );
                    }
                    let end_page = pages.len() - 1;
                    if let Some(host) = flow_plan.inline_host(block_index) {
                        crate::AnchorOrigin::record_inline_table(
                            &mut anchor_origin,
                            host,
                            entry_lane.0,
                            entry_lane.1,
                            entry_lane.2,
                            first_frag.0,
                            first_frag.1,
                            end_page,
                            flow.column_index(),
                            flow.vert() + table.outer_margin_bottom.max(0) as f64,
                        );
                    }
                    marks.on_table(
                        &pages,
                        start_page,
                        end_page,
                        section_index,
                        block_index,
                        block,
                        table,
                    );
                    for output in pages.iter_mut().take(end_page + 1).skip(start_page) {
                        if let Some(placed) = output.tables.iter().rev().find(|placed| {
                            placed.section == section_index
                                && placed.block == block_index
                                && placed.ancestors.is_empty()
                        }) {
                            output.blocks.push(PlacedBlock {
                                x: placed.x,
                                y: placed.y,
                                w: placed.w,
                                h: placed.h,
                                section: section_index,
                                block: block_index,
                                kind: BlockKind::Table,
                            });
                        }
                    }
                    flow.add(crate::table_flow_advance(
                        flow.vert(),
                        crate::table_after_advance(table, &section.blocks, block_index, doc),
                    ));
                    if let Some((host, _)) = flow_plan.deferred(block_index) {
                        crate::AnchorOrigin::advance_deferred(
                            &mut anchor_origin,
                            host,
                            pages.len() - 1,
                            flow.column_index(),
                            flow.vert(),
                        );
                    }
                    started = true;
                }
            }
        }
        let separator_layouts = section
            .blocks
            .iter()
            .filter_map(|block| match block {
                Block::Paragraph(paragraph) => paragraph.column_layout_before.as_ref(),
                Block::Table(_) => None,
            })
            .filter(|layout| layout.separator.is_some())
            .collect::<Vec<_>>();
        // The common HWP/HWPX contract is one column definition per section. For that exact case,
        // emit the rule once per physical page; it is lowered through the same PaintOp::Line path to
        // both SVG and PDF. Multiple separator-bearing zones need vertical span ownership and remain
        // deliberately undrawn rather than overlapping contradictory rules.
        if let [layout] = separator_layouts.as_slice() {
            for output in pages.iter_mut().skip(section_first_page) {
                emit_column_separators(output, layout, body_x, body_y, body_w, body_h);
            }
        }
        for rest in float_rest {
            if let Some(block @ Block::Table(t)) = section.blocks.get(rest.block) {
                let last = continue_floating_table(
                    &mut pages,
                    rest,
                    t,
                    body_y,
                    body_h,
                    doc,
                    fonts,
                    section_index,
                );
                marks.on_table(&pages, rest.page, last, section_index, rest.block, block, t);
            }
        }
        marks.finish(pages.len() - 1);
        place_section_decorations(&mut pages, section_first_page, section, doc, fonts, &marks);
        page_number_off.extend(page_number_notice(
            section,
            section_index,
            section_first_page,
            &marks,
        ));
    }
    PlacedDoc {
        pages,
        page_number_off,
    }
}

fn emit_column_separators(
    page: &mut PlacedPage,
    layout: &ColumnLayout,
    body_x: f64,
    body_y: f64,
    body_w: f64,
    body_h: f64,
) {
    let Some(separator) = layout.separator else {
        return;
    };
    let mut boxes = crate::column_boxes(layout, body_w);
    boxes.sort_by(|left, right| left.x.total_cmp(&right.x));
    for pair in boxes.windows(2) {
        let gap_left = pair[0].x + pair[0].width;
        let gap_right = pair[1].x;
        let x = body_x + (gap_left + gap_right) / 2.0;
        page.lines.push(PlacedLine {
            x1: x,
            y1: body_y,
            x2: x,
            y2: body_y + body_h,
            color: separator.color,
            style: separator.style,
            width: separator.width_px,
        });
    }
}

/// Map each top-level block to the 0-based page index its first line/row STARTS on, re-driving the
/// SAME vertical accounting as [`place_doc`] (fresh page per section, paragraph space-before/after,
/// table outer margins + fit/overflow page breaks) WITHOUT placing glyphs. `out[section][block]` =
/// page index. Lets a document-outline / page-nav panel scroll the page list to a heading's page.
pub fn block_pages(doc: &SemanticDoc, fonts: &dyn FontMetricsProvider) -> Vec<Vec<usize>> {
    if crate::uses_column_flow(doc) {
        return block_pages_columns(doc, fonts);
    }
    walk_block_pages(doc, fonts)
        .into_iter()
        .map(|sec| sec.into_iter().map(|units| units[0]).collect())
        .collect()
}

/// The page of every LINE of each top-level paragraph and the first / last page of each top-level
/// table — `out[section][block]`: a paragraph's lines in order (one entry for an empty paragraph or a
/// table anchor), a table's `[start, end]`. The same walk as [`block_pages`] (so the same accounting as
/// [`place_doc`]); what a measurement needs to say WHERE a page starts, not just which block. `None`
/// for a multi-column document (its flow breaks columns, not only pages).
pub fn block_line_pages(
    doc: &SemanticDoc,
    fonts: &dyn FontMetricsProvider,
) -> Option<Vec<Vec<Vec<usize>>>> {
    (!crate::uses_column_flow(doc)).then(|| walk_block_pages(doc, fonts))
}

/// The single-column walk behind [`block_pages`] and [`block_line_pages`].
fn walk_block_pages(doc: &SemanticDoc, fonts: &dyn FontMetricsProvider) -> Vec<Vec<Vec<usize>>> {
    let mut out: Vec<Vec<Vec<usize>>> = Vec::with_capacity(doc.sections.len());
    let mut page_idx = 0usize; // current (global) page index
    let mut started = false;
    for sec in &doc.sections {
        let page = &sec.page;
        let (_, _, body_w, body_h) = crate::body_box(page);
        if started {
            page_idx += 1; // each section starts on a fresh page
        }
        let mut vert = 0.0f64;
        let mut sec_pages: Vec<Vec<usize>> = vec![Vec::new(); sec.blocks.len()];
        // "쪽 나누기 앞에서" — NaiveLayout/place_doc 와 공유하는 단일 판정(이슈 080, LOCKSTEP).
        let brk = crate::section_page_breaks(sec, doc);
        // 이슈 307 — 마지막으로 **뭔가 그린** 쪽. 강제 개쪽은 이 쪽에서만 실행된다.
        let mut last_drawn = NOTHING_DRAWN;
        // #544 — 글 앞 · 글 뒤 표의 자리(NaiveLayout · place_doc 과 같은 판정). 호스트가 뒤에 오는 표(HWPX
        // 순서)는 호스트를 놓은 뒤 쪽을 고쳐 적고, 앞에 오는 표(.hwp 순서)는 여기 적어 둔 쪽을 쓴다.
        let floats = crate::SectionFloatTables::of(sec);
        let mut float_page: Vec<Option<usize>> = vec![None; sec.blocks.len()];
        let flow_plan = crate::SectionFlowPlan::of(sec);
        let after_blank = crate::AfterBlank::of(sec, &flow_plan, &brk);
        let mut behind_table = false; // the last block laid out is a table that ends above the page end
        let mut anchor_origin: Option<crate::AnchorOrigin> = None;
        // #647 — 한 호스트 줄에 나란히 놓이는 표(NaiveLayout · place_doc 과 같은 판정).
        let mut line_tables = crate::LineTables::of(&sec.blocks, body_w, doc, fonts);
        // #541 — 빈 줄 감추기(NaiveLayout · place_doc 과 같은 판정).
        let mut hider = crate::EmptyLineHider::of(sec);
        // 「다음 문단과 함께」 묶음(세 걸음이 같은 판정, LOCKSTEP).
        let keep = crate::KeepWithNext::of(sec, doc, fonts, body_w, &floats, &flow_plan, &brk);
        for &blk_idx in flow_plan.order() {
            let block = &sec.blocks[blk_idx];
            if keep.moves(blk_idx, vert, body_h) {
                page_idx += 1;
                vert = 0.0;
            }
            match block {
                Block::Paragraph(p) => {
                    let ps = doc.para_shapes.get(p.para_shape);
                    // 이슈 307 — 그려진 것이 없는 쪽에서는 강제 개쪽이 무동작이다.
                    if brk[blk_idx] && last_drawn == page_idx {
                        page_idx += 1;
                        vert = 0.0;
                    }
                    // A pure table anchor reserves no height; still record ONE start page (block→page must
                    // stay 1:1) at the current page, then skip. Mirrors NaiveLayout + place_doc.
                    // #544 — an anchor whose tables all float over the text keeps its line.
                    if floats.skips_line(blk_idx, p) {
                        sec_pages[blk_idx] = vec![page_idx];
                        started = true;
                        continue;
                    }
                    // #541 — 감춘 빈 문단은 위 · 아래 간격도 쓰지 않는다: 문단 위로 되돌린다.
                    let para_top = vert;
                    let mut hidden = false;
                    if vert > 0.0 {
                        vert += ps.map(|s| s.space_before).unwrap_or(0).max(0) as f64;
                    }
                    let ratio = line_spacing_ratio(p, doc);
                    let ind = indent_of(p, doc, body_w, fonts);
                    let lines = layout_paragraph(p, doc, ind.wrap_w, fonts);
                    let mut line_pages = Vec::with_capacity(lines.len().max(1));
                    // #542 — 떠 있는 「자리 차지」 도형의 띠. NaiveLayout · place_doc 과 같은 계획.
                    let band = crate::float_band_plan(p, &lines, ratio, vert, body_h);
                    let (band_page, band_top) = (page_idx, vert);
                    // 문단 위가 놓인 쪽(place_paragraph 의 `para_anchor` 와 같은 규칙) — 떠 있는 표의 쪽.
                    let mut anchor_page = band_page;
                    let mut anchor_para_top = band_top;
                    let blank = after_blank[blk_idx].only(std::mem::take(&mut behind_table));
                    let first_line_pushed = band.is_some_and(|plan| plan.pushes_line(0));
                    let mut last_line_leading = 0.0f64;
                    for (li, ls) in lines.iter().enumerate() {
                        if let Some(crate::FloatBandPlan::Here {
                            shift_line: Some(at),
                            shift,
                            ..
                        }) = band
                        {
                            if li == at {
                                vert += shift;
                            }
                        }
                        // #541 — 빈 줄 감추기(NaiveLayout · place_doc 과 같은 자리 · 같은 판정).
                        let hide = vert + ls.vert_size > body_h
                            && vert > 0.0
                            && hider.hides(page_idx, p, lines.len());
                        hidden |= hide;
                        // 이슈 302 — `NaiveLayout`·`place_doc` 과 같은 판정을 쓴다(불변식 2).
                        if !hide
                            && vert + ls.vert_size > body_h
                            && vert > 0.0
                            && line_forces_break(ls, vert, body_h, blank)
                        {
                            page_idx += 1;
                            vert = 0.0;
                            if li == 0 && !first_line_pushed {
                                anchor_page = page_idx;
                                anchor_para_top = 0.0;
                            }
                        }
                        if ls.horz_size > 0.0 && !hide {
                            last_drawn = page_idx; // 이슈 307
                        }
                        line_pages.push(page_idx); // the block starts where its first line lands
                        if !hide {
                            last_line_leading = crate::trailing_leading(ls, ratio);
                            vert += crate::line_advance(ls, ratio);
                        }
                    }
                    if line_pages.is_empty() {
                        line_pages.push(page_idx);
                    }
                    let mut band_extended = false;
                    match band {
                        Some(crate::FloatBandPlan::Here { end, .. }) if page_idx == band_page => {
                            let next_v = vert.max(band_top + end);
                            band_extended = next_v > vert;
                            vert = next_v;
                            last_drawn = band_page; // 이슈 307 — 도형이 그 쪽을 차지한다
                        }
                        Some(crate::FloatBandPlan::NextPage { height }) => {
                            page_idx += 1;
                            vert = height;
                            band_extended = true;
                            last_drawn = page_idx;
                        }
                        _ => {}
                    }
                    if flow_plan.has_deferred_for(blk_idx) {
                        let inline_bottom = if hidden {
                            anchor_para_top
                        } else if band_extended {
                            vert
                        } else {
                            (vert - last_line_leading).max(anchor_para_top)
                        };
                        crate::AnchorOrigin::record_paragraph(
                            &mut anchor_origin,
                            blk_idx,
                            anchor_page,
                            0,
                            anchor_para_top,
                            page_idx,
                            0,
                            inline_bottom,
                        );
                    }
                    // #544 — 이 문단이 품은 떠 있는 표는 문단 위 쪽에 그려진다.
                    for t_idx in floats.hosted_by(blk_idx) {
                        crate::mark_drawn(&mut last_drawn, anchor_page);
                        if sec_pages[t_idx].is_empty() {
                            float_page[t_idx] = Some(anchor_page);
                        } else {
                            sec_pages[t_idx] = vec![anchor_page, anchor_page];
                        }
                    }
                    sec_pages[blk_idx] = line_pages;
                    if hidden {
                        vert = para_top;
                    } else {
                        vert += flow_plan.space_after(blk_idx, ps);
                    }
                    started = true;
                }
                Block::Table(t) => {
                    // 표 앞 강제 개쪽(이슈 080) — 바깥 여백보다 먼저. NaiveLayout/place_doc 동일.
                    // 이슈 307 — 그려진 것이 없는 쪽에서는 강제 개쪽이 무동작이다.
                    if brk[blk_idx] && last_drawn == page_idx {
                        page_idx += 1;
                        vert = 0.0;
                    }
                    // #544 — 떠 있는 표는 흐름을 쓰지 않고, 호스트 문단 위 쪽에 놓인다(호스트가 뒤에
                    // 오면 그 문단을 놓을 때 이 자리를 고쳐 적는다).
                    if crate::table_floats_over_text(t) {
                        let at = float_page[blk_idx].unwrap_or(page_idx);
                        if floats.drawn_by(blk_idx).is_none() {
                            crate::mark_drawn(&mut last_drawn, at);
                        }
                        sec_pages[blk_idx] = vec![at, at];
                        started = true;
                        continue;
                    }
                    // Promote a 1×1 frame-wrapper (자가진단표) to its inner table — identical to place_doc +
                    // NaiveLayout so the start pages stay lockstep.
                    let unwrapped = crate::unwrap_frame_table(t);
                    let t = unwrapped.as_ref().map(|(it, _)| it).unwrap_or(t);
                    if let Some((host, voff)) = flow_plan.deferred(blk_idx) {
                        vert = crate::AnchorOrigin::deferred_vert(
                            anchor_origin,
                            host,
                            page_idx,
                            0,
                            voff,
                            vert,
                        );
                    }
                    // #647 — 한 호스트 줄의 둘째 표부터는 줄 위로 돌아가 나란히(LOCKSTEP: place_doc · NaiveLayout).
                    vert = line_tables.begin(t, blk_idx, page_idx, vert, body_h, |w| {
                        crate::table_page_flow_row_heights(t, w, body_h, doc, fonts)
                            .iter()
                            .sum()
                    });
                    let entry = (page_idx, vert);
                    let body_w = line_tables.width(blk_idx, body_w);
                    vert += crate::block_table_top_margin(
                        &line_tables,
                        &sec.blocks,
                        blk_idx,
                        t,
                        vert,
                        body_w,
                        body_h,
                        doc,
                        fonts,
                    );
                    // Row-level split accounting, matching place_doc/place_table: a row that doesn't fit
                    // the remaining body flows to the next page. Record the page where the FIRST row
                    // lands as the table's start page (outline/page-nav only needs the start).
                    let mut row_h =
                        crate::table_page_flow_row_heights(t, body_w, body_h, doc, fonts);
                    let caption_metrics = crate::table_caption_metrics(t, body_w, doc, fonts);
                    if let Some((_, caption_height)) = caption_metrics {
                        if crate::keep_captioned_table_on_fresh_lane(
                            t,
                            &row_h,
                            caption_height,
                            vert,
                            body_h,
                        ) {
                            page_idx += 1;
                            vert = 0.0;
                        }
                    } else if crate::keep_table_on_fresh_lane(t, &row_h, vert, body_h) {
                        page_idx += 1;
                        vert = 0.0;
                    }
                    if t.caption
                        .as_ref()
                        .is_some_and(|caption| caption.position == TableCaptionPosition::Top)
                    {
                        advance_caption_block_pages(
                            t.caption.as_ref().expect("checked caption"),
                            doc,
                            fonts,
                            body_w,
                            body_h,
                            &mut page_idx,
                            &mut vert,
                        );
                        vert += t.caption.as_ref().unwrap().spacing.max(0) as f64;
                    }
                    crate::lower_row_to_page_foot(t, &mut row_h, vert, body_h, body_w, doc, fonts);
                    // `rh <= body_h` on both checks: an over-tall row (taller than the whole body) never
                    // forces a page bump — mirrors place_table + NaiveLayout so the start pages stay aligned.
                    if vert > 0.0
                        && row_h
                            .first()
                            .map(|&rh| vert + rh > body_h && rh <= body_h)
                            .unwrap_or(false)
                    {
                        page_idx += 1;
                        vert = 0.0;
                    }
                    let table_start = page_idx; // the table starts here (where its first row lands)
                    let repeated_header = crate::repeated_header_height(
                        t,
                        row_h.first().copied().unwrap_or(0.0),
                        body_h,
                    );
                    for r in 0..row_h.len() {
                        let fitted = crate::page_end_last_row_height(
                            t, r, &row_h, vert, body_h, body_w, doc, fonts,
                        );
                        row_h[r] = fitted;
                        let rh = row_h[r];
                        let header = if r > 0 { repeated_header } else { 0.0 };
                        if let Some(fragments) = crate::over_tall_cell_fragments(
                            t,
                            r,
                            rh,
                            (body_h - vert).max(1.0),
                            (body_h - header).max(1.0),
                        ) {
                            for (index, fragment) in fragments.iter().enumerate() {
                                if index > 0 {
                                    page_idx += 1;
                                    vert = header;
                                }
                                last_drawn = page_idx; // 이슈 307
                                vert += fragment;
                            }
                            continue;
                        }
                        if r > 0 && vert + rh > body_h && vert > 0.0 && rh <= body_h {
                            page_idx += 1;
                            vert = 0.0;
                        }
                        last_drawn = page_idx; // 이슈 307 — 표의 행은 그려진다
                        vert += rh;
                    }
                    if t.caption
                        .as_ref()
                        .is_some_and(|caption| caption.position == TableCaptionPosition::Bottom)
                    {
                        vert += t.caption.as_ref().unwrap().spacing.max(0) as f64;
                        advance_caption_block_pages(
                            t.caption.as_ref().expect("checked caption"),
                            doc,
                            fonts,
                            body_w,
                            body_h,
                            &mut page_idx,
                            &mut vert,
                        );
                    }
                    behind_table = crate::AfterBlank::is_behind(vert, body_h);
                    if let Some(host) = flow_plan.inline_host(blk_idx) {
                        crate::AnchorOrigin::record_inline_table(
                            &mut anchor_origin,
                            host,
                            entry.0,
                            0,
                            entry.1,
                            table_start,
                            0,
                            page_idx,
                            0,
                            vert + t.outer_margin_bottom.max(0) as f64,
                        );
                    }
                    let after = crate::table_after_advance(t, &sec.blocks, blk_idx, doc);
                    vert = line_tables.end(t, blk_idx, entry, page_idx, vert, after);
                    if let Some((host, _)) = flow_plan.deferred(blk_idx) {
                        crate::AnchorOrigin::advance_deferred(
                            &mut anchor_origin,
                            host,
                            page_idx,
                            0,
                            vert,
                        );
                    }
                    sec_pages[blk_idx] = vec![table_start, page_idx];
                    // No trailing page-slice (matches place_doc/NaiveLayout): a leftover over-tall row /
                    // margin spill is resolved by the next block's reserve, so the recorded start pages
                    // stay aligned with place_doc's fragment pages.
                    started = true;
                }
            }
        }
        out.push(sec_pages);
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn advance_caption_block_pages(
    caption: &TableCaption,
    doc: &SemanticDoc,
    fonts: &dyn FontMetricsProvider,
    avail_w: f64,
    body_h: f64,
    page_index: &mut usize,
    vert: &mut f64,
) {
    let width = if caption.max_width > 0 {
        avail_w.min(caption.max_width as f64)
    } else {
        avail_w
    }
    .max(1.0);
    for child in &caption.blocks {
        match child {
            Block::Paragraph(paragraph) => {
                let shape = doc.para_shapes.get(paragraph.para_shape);
                if *vert > 0.0 {
                    *vert += shape.map(|value| value.space_before).unwrap_or(0).max(0) as f64;
                }
                let ratio = line_spacing_ratio(paragraph, doc);
                for line in layout_paragraph(paragraph, doc, width, fonts) {
                    if *vert + line.vert_size > body_h && *vert > 0.0 {
                        *page_index += 1;
                        *vert = 0.0;
                    }
                    *vert += crate::line_advance(&line, ratio);
                }
                *vert += shape.map(|value| value.space_after).unwrap_or(0).max(0) as f64;
            }
            Block::Table(table) => {
                let height = table_height(table, width, doc, fonts);
                if *vert + height > body_h && *vert > 0.0 && height <= body_h {
                    *page_index += 1;
                    *vert = 0.0;
                }
                *vert += height;
            }
        }
    }
    *vert -= crate::caption_trailing_leading(caption, doc, fonts, width);
}

#[allow(clippy::too_many_arguments)]
fn advance_caption_columns_pages(
    caption: &TableCaption,
    doc: &SemanticDoc,
    fonts: &dyn FontMetricsProvider,
    body_h: f64,
    flow: &mut crate::ColumnFlow,
    page_index: &mut usize,
) {
    let width = if caption.max_width > 0 {
        flow.min_width().min(caption.max_width as f64)
    } else {
        flow.min_width()
    }
    .max(1.0);
    for child in &caption.blocks {
        match child {
            Block::Paragraph(paragraph) => {
                let shape = doc.para_shapes.get(paragraph.para_shape);
                if flow.vert() > 0.0 {
                    flow.add(shape.map(|value| value.space_before).unwrap_or(0).max(0) as f64);
                }
                let ratio = line_spacing_ratio(paragraph, doc);
                for line in layout_paragraph(paragraph, doc, width, fonts) {
                    if flow.vert() + line.vert_size > flow.available_height(body_h)
                        && flow.vert() > 0.0
                        && flow.advance_column()
                    {
                        *page_index += 1;
                    }
                    flow.add(crate::line_advance(&line, ratio));
                }
                flow.add(shape.map(|value| value.space_after).unwrap_or(0).max(0) as f64);
            }
            Block::Table(table) => {
                let height = table_height(table, width, doc, fonts);
                if flow.vert() + height > flow.available_height(body_h)
                    && flow.vert() > 0.0
                    && height <= flow.available_height(body_h)
                    && flow.advance_column()
                {
                    *page_index += 1;
                }
                flow.add(height);
            }
        }
    }
    flow.add(-crate::caption_trailing_leading(caption, doc, fonts, width));
}

fn block_pages_columns(doc: &SemanticDoc, fonts: &dyn FontMetricsProvider) -> Vec<Vec<usize>> {
    // #647 — 문서에 저장된 호스트 줄이 있는가(표마다 다시 훑지 않게 한 번).
    let mut output = Vec::with_capacity(doc.sections.len());
    let mut page_index = 0usize;
    let mut started = false;
    for section in &doc.sections {
        let page = &section.page;
        let (_, _, body_w, body_h) = crate::body_box(page);
        if started {
            page_index += 1;
        }
        let breaks = crate::section_page_breaks(section, doc);
        let mut flow = crate::ColumnFlow::new(body_w);
        let mut section_pages = vec![0usize; section.blocks.len()];
        // #544 — 글 앞 · 글 뒤 표(한 단 걸음 `walk_block_pages` 와 같은 규칙).
        let floats = crate::SectionFloatTables::of(section);
        let mut float_page: Vec<Option<usize>> = vec![None; section.blocks.len()];
        let mut float_recorded: Vec<bool> = vec![false; section.blocks.len()];
        let flow_plan = crate::SectionFlowPlan::of(section);
        let mut anchor_origin: Option<crate::AnchorOrigin> = None;
        for &block_index in flow_plan.order() {
            let block = &section.blocks[block_index];
            match block {
                Block::Paragraph(paragraph) => {
                    let shape = doc.para_shapes.get(paragraph.para_shape);
                    if let Some(columns) = &paragraph.column_layout_before {
                        if flow.start_zone(columns, body_w, body_h) {
                            page_index += 1;
                        }
                    }
                    if breaks[block_index] && flow.y() > 0.0 {
                        page_index += 1;
                        flow.reset_page();
                    } else if paragraph.column_break_before && flow.advance_column() {
                        page_index += 1;
                    }
                    if floats.skips_line(block_index, paragraph) {
                        section_pages[block_index] = page_index;
                        started = true;
                        continue;
                    }
                    if flow.vert() > 0.0 {
                        flow.add(shape.map(|value| value.space_before).unwrap_or(0).max(0) as f64);
                    }
                    let ratio = line_spacing_ratio(paragraph, doc);
                    let indent = indent_of(paragraph, doc, flow.min_width(), fonts);
                    let lines = layout_paragraph(paragraph, doc, indent.wrap_w, fonts);
                    let mut recorded = false;
                    // #542 — 떠 있는 「자리 차지」 도형의 띠(layout_columns 와 같은 계획).
                    let band = crate::float_band_plan(
                        paragraph,
                        &lines,
                        ratio,
                        flow.vert(),
                        flow.available_height(body_h),
                    );
                    let band_lane = (page_index, flow.column_index(), flow.vert());
                    // 문단 위가 놓인 쪽(place_paragraph_columns 의 `para_anchor` 와 같은 규칙).
                    let mut anchor_page = page_index;
                    let mut anchor_col = flow.column_index();
                    let mut anchor_vert = flow.vert();
                    let first_line_pushed = band.is_some_and(|plan| plan.pushes_line(0));
                    let mut last_line_leading = 0.0f64;
                    for (index, line) in lines.iter().enumerate() {
                        if let Some(crate::FloatBandPlan::Here {
                            shift_line: Some(at),
                            shift,
                            ..
                        }) = band
                        {
                            if index == at {
                                flow.add(shift);
                            }
                        }
                        let lane_before = (page_index, flow.column_index());
                        if flow.vert() + line.vert_size > flow.available_height(body_h)
                            && flow.vert() > 0.0
                            && flow.advance_column()
                        {
                            page_index += 1;
                        }
                        if index == 0
                            && !first_line_pushed
                            && (page_index, flow.column_index()) != lane_before
                        {
                            anchor_page = page_index;
                            anchor_col = flow.column_index();
                            anchor_vert = flow.vert();
                        }
                        if !recorded {
                            section_pages[block_index] = page_index;
                            recorded = true;
                        }
                        last_line_leading = crate::trailing_leading(line, ratio);
                        flow.add(crate::line_advance(line, ratio));
                    }
                    if !recorded {
                        section_pages[block_index] = page_index;
                    }
                    let mut band_extended = false;
                    match band {
                        Some(crate::FloatBandPlan::Here { end, .. })
                            if (page_index, flow.column_index()) == (band_lane.0, band_lane.1) =>
                        {
                            let extra = (band_lane.2 + end - flow.vert()).max(0.0);
                            band_extended = extra > 0.0;
                            flow.add(extra);
                        }
                        Some(crate::FloatBandPlan::NextPage { height }) => {
                            if flow.advance_column() {
                                page_index += 1;
                            }
                            flow.add(height);
                            band_extended = true;
                        }
                        _ => {}
                    }
                    if flow_plan.has_deferred_for(block_index) {
                        let inline_bottom = if band_extended {
                            flow.vert()
                        } else {
                            (flow.vert() - last_line_leading).max(anchor_vert)
                        };
                        crate::AnchorOrigin::record_paragraph(
                            &mut anchor_origin,
                            block_index,
                            anchor_page,
                            anchor_col,
                            anchor_vert,
                            page_index,
                            flow.column_index(),
                            inline_bottom,
                        );
                    }
                    for t_idx in floats.hosted_by(block_index) {
                        if float_recorded[t_idx] {
                            section_pages[t_idx] = anchor_page;
                        } else {
                            float_page[t_idx] = Some(anchor_page);
                        }
                    }
                    flow.add(flow_plan.space_after(block_index, shape));
                    started = true;
                }
                Block::Table(table) => {
                    if breaks[block_index] && flow.y() > 0.0 {
                        page_index += 1;
                        flow.reset_page();
                    }
                    // #544 — 떠 있는 표는 흐름을 쓰지 않고 호스트 문단 위 쪽에 놓인다.
                    if crate::table_floats_over_text(table) {
                        section_pages[block_index] = float_page[block_index].unwrap_or(page_index);
                        float_recorded[block_index] = true;
                        started = true;
                        continue;
                    }
                    let promoted = crate::unwrap_frame_table(table);
                    let table = promoted.as_ref().map(|(inner, _)| inner).unwrap_or(table);
                    if let Some((host, voff)) = flow_plan.deferred(block_index) {
                        let next_v = crate::AnchorOrigin::deferred_vert(
                            anchor_origin,
                            host,
                            page_index,
                            flow.column_index(),
                            voff,
                            flow.vert(),
                        );
                        flow.set_vert(next_v);
                    }
                    let entry_lane = (page_index, flow.column_index(), flow.vert());
                    if flow.vert() > 0.0 {
                        flow.add(table.outer_margin_top.max(0) as f64);
                    }
                    let rows = crate::table_row_heights(table, flow.min_width(), doc, fonts);
                    let caption_metrics =
                        crate::table_caption_metrics(table, flow.min_width(), doc, fonts);
                    let should_advance = if let Some((_, caption_height)) = caption_metrics {
                        crate::keep_captioned_table_on_fresh_lane(
                            table,
                            &rows,
                            caption_height,
                            flow.vert(),
                            flow.available_height(body_h),
                        )
                    } else {
                        crate::keep_table_on_fresh_lane(
                            table,
                            &rows,
                            flow.vert(),
                            flow.available_height(body_h),
                        )
                    };
                    if should_advance && flow.advance_column() {
                        page_index += 1;
                    }
                    if table
                        .caption
                        .as_ref()
                        .is_some_and(|caption| caption.position == TableCaptionPosition::Top)
                    {
                        advance_caption_columns_pages(
                            table.caption.as_ref().expect("checked caption"),
                            doc,
                            fonts,
                            body_h,
                            &mut flow,
                            &mut page_index,
                        );
                        flow.add(table.caption.as_ref().unwrap().spacing.max(0) as f64);
                    }
                    if flow.vert() > 0.0
                        && rows.first().is_some_and(|height| {
                            let available = flow.available_height(body_h);
                            flow.vert() + height > available && *height <= available
                        })
                        && flow.advance_column()
                    {
                        page_index += 1;
                    }
                    let first_frag = (page_index, flow.column_index());
                    section_pages[block_index] = page_index;
                    for (row, height) in rows.iter().enumerate() {
                        let available = flow.available_height(body_h);
                        if row > 0
                            && flow.vert() + height > available
                            && flow.vert() > 0.0
                            && *height <= available
                            && flow.advance_column()
                        {
                            page_index += 1;
                        }
                        flow.add(*height);
                    }
                    if table
                        .caption
                        .as_ref()
                        .is_some_and(|caption| caption.position == TableCaptionPosition::Bottom)
                    {
                        flow.add(table.caption.as_ref().unwrap().spacing.max(0) as f64);
                        advance_caption_columns_pages(
                            table.caption.as_ref().expect("checked caption"),
                            doc,
                            fonts,
                            body_h,
                            &mut flow,
                            &mut page_index,
                        );
                    }
                    if let Some(host) = flow_plan.inline_host(block_index) {
                        crate::AnchorOrigin::record_inline_table(
                            &mut anchor_origin,
                            host,
                            entry_lane.0,
                            entry_lane.1,
                            entry_lane.2,
                            first_frag.0,
                            first_frag.1,
                            page_index,
                            flow.column_index(),
                            flow.vert() + table.outer_margin_bottom.max(0) as f64,
                        );
                    }
                    flow.add(crate::table_flow_advance(
                        flow.vert(),
                        crate::table_after_advance(table, &section.blocks, block_index, doc),
                    ));
                    if let Some((host, _)) = flow_plan.deferred(block_index) {
                        crate::AnchorOrigin::advance_deferred(
                            &mut anchor_origin,
                            host,
                            page_index,
                            flow.column_index(),
                            flow.vert(),
                        );
                    }
                    started = true;
                }
            }
        }
        output.push(section_pages);
    }
    output
}

/// 문단 들여쓰기/여백 (paragraph indent geometry) resolved from a [`ParaShape`].
///
/// `left` is the block left inset (`ParaShape.left_margin`, clamped ≥0) applied to EVERY line;
/// `first_extra` is the additional offset on the FIRST line only (positive = 들여쓰기, negative =
/// 내어쓰기/hanging — clamped so the first line never crosses left of the block's left inset);
/// `wrap_w` is the line-break width shrunk by the block's left+right margins (so wrapping stays
/// correct under the inset). The first-line indent is a positional x-shift, not a width change.
struct Indent {
    left: f64,
    first_extra: f64,
    wrap_w: f64,
    /// 글머리표 — how far before the first line's text its mark starts (0 = none).
    mark: f64,
}

/// Resolve indent geometry for a paragraph against an available width (body width or cell text width).
fn indent_of(
    p: &Paragraph,
    doc: &SemanticDoc,
    avail_w: f64,
    fonts: &dyn FontMetricsProvider,
) -> Indent {
    let ps = doc.para_shapes.get(p.para_shape);
    let left = ps.map(|s| s.left_margin).unwrap_or(0).max(0) as f64;
    let indent = ps.map(|s| s.indent).unwrap_or(0) as f64;
    // First-line indent: positive shifts in (들여쓰기); negative is hanging (내어쓰기) — clamp so the
    // first line's start never crosses left of the block left inset (i.e. first_extra >= -left… but
    // since `left` is the new origin, the clamp is first_extra >= -0 relative to that origin → ≥ -left
    // in absolute terms; we apply it relative to `left`, so clamp to ≥ -left is the same as the line
    // not going past the page/body left). Hanging text simply starts back at the block left edge.
    let first_extra = indent.max(-left);
    // Wrap width shrinks by left+right block margins so line breaking respects the inset. Keep ≥1.
    let wrap_w = crate::paragraph_wrap_width(p, doc, avail_w, fonts);
    // A 글머리표 moves the first line's text past the mark, and the lines after it too when it hangs.
    let head = crate::paragraph_head(p, doc, fonts);
    Indent {
        left: left + head.hang,
        first_extra: first_extra + head.width - head.hang,
        wrap_w,
        mark: head.width,
    }
}

/// Draw the 글머리표 of `p` before its first line's text, which starts at `x`.
fn place_mark(
    page: &mut PlacedPage,
    p: &Paragraph,
    x: f64,
    baseline: f64,
    doc: &SemanticDoc,
    fonts: &dyn FontMetricsProvider,
) {
    let Some((bullet, cs, size)) = crate::paragraph_mark(p, doc) else {
        return;
    };
    let mut x = x;
    for ch in bullet.mark().unwrap_or_default().chars() {
        let ch = crate::mark_glyph(ch);
        let slot = crate::script_slot(ch);
        page.glyphs.push(PlacedGlyph {
            x,
            baseline,
            ch,
            size: f64::from(size),
            color: cs.map(|c| c.text_color).unwrap_or_default(),
            underline: false,
            bold: cs.is_some_and(|c| c.bold),
            italic: cs.is_some_and(|c| c.italic),
            font: display_font(cs, slot, fonts),
            cluster: None,
            origin: PlacedGlyphOrigin::GeneratedMarker,
            scale_x: 1.0,
            ink_dx: 0.0,
        });
        x += crate::mark_advance(ch, cs, size, fonts);
    }
}

/// Place one paragraph's lines (glyphs + a line text-box), advancing `vert` and paginating exactly
/// like [`crate::NaiveLayout`]. `ml`/`mt` are the body-origin margins; `body_w`/`body_h` the body box.
#[allow(clippy::too_many_arguments)]
fn place_paragraph(
    p: &Paragraph,
    doc: &SemanticDoc,
    fonts: &dyn FontMetricsProvider,
    ml: f64,
    mt: f64,
    body_w: f64,
    body_h: f64,
    vert: &mut f64,
    pages: &mut Vec<PlacedPage>,
    page: &PageSetup,
    section: usize,
    block: usize,
    // 이슈 307 — 마지막으로 **뭔가 그린** 쪽. 여기서 폭이 있는 줄을 놓을 때만 갱신한다.
    last_drawn: &mut usize,
    // 이슈 302 · 314 — 이 문단의 빈 줄 뒤에 무엇이 오는가(그 줄이 여는 쪽이 비는가).
    after_blank: crate::AfterBlank,
    // #542 — 떠 있는 「자리 차지」 도형의 띠를 적용하는가. 본문 흐름만 그렇다: 캡션 · 머리말 경로의 줄
    // 걸음(flow_caption_naive · advance_caption_block_pages …)은 띠를 모르므로 LOCKSTEP 을 위해 끈다.
    float_band: bool,
    // #541 — 빈 줄 감추기. 본문 흐름은 구역의 것을, 그 밖의 경로는 `EmptyLineHider::off()` 를 넘긴다.
    hider: &mut crate::EmptyLineHider,
) -> ParaPlaced {
    // Flat (char, size, color, underline) over the paragraph's text — same order layout_paragraph
    // breaks on, so line `text_pos` indexes straight into this.
    let atoms = paragraph_atoms(p, doc, fonts);
    let align = doc
        .para_shapes
        .get(p.para_shape)
        .map(|s| s.align)
        .unwrap_or_default();
    let ratio = line_spacing_ratio(p, doc);
    // Paragraph indent: block left/right margins shrink the wrap width; first-line indent shifts line 0.
    let ind = indent_of(p, doc, body_w, fonts);
    let lines = layout_paragraph(p, doc, ind.wrap_w, fonts);
    // 첫 줄이 놓인 쪽 — 쪽 번호 표지가 효력을 내는 쪽이다(줄이 없으면 지금 쪽).
    let mut first_line_page = None;
    // #542 — 떠 있는 「자리 차지」 도형의 띠. NaiveLayout · block_pages · 캐럿과 같은 계획.
    let band = crate::float_band_plan(p, &lines, ratio, *vert, body_h).filter(|_| float_band);
    let (band_page, band_top) = (pages.len() - 1, *vert);
    // 문단 위 — 떠 있는 도형의 문단 기준 자리. 첫 줄이 다음 쪽으로 넘어가면 그 쪽 맨 위다 — 단, 첫 줄이
    // 띠에 밀려 넘어간 것이면 문단(과 띠)은 이 쪽에 남는다(띠는 이 쪽에 들어간다고 정해진 `Here` 다).
    let mut para_anchor = (band_page, band_top);
    let first_line_pushed = band.is_some_and(|plan| plan.pushes_line(0));
    let mut hidden = false;
    let mut last_line_leading = 0.0f64;

    for (li, ls) in lines.iter().enumerate() {
        if let Some(crate::FloatBandPlan::Here {
            shift_line: Some(at),
            shift,
            ..
        }) = band
        {
            if li == at {
                *vert += shift;
            }
        }
        // #541 — 빈 줄 감추기(NaiveLayout · block_pages 와 같은 자리 · 같은 판정): 이 쪽에 높이 0 으로 남는다.
        let hide = *vert + ls.vert_size > body_h
            && *vert > 0.0
            && hider.hides(pages.len() - 1, p, lines.len());
        hidden |= hide;
        // 이슈 302 — 그려질 것이 없는 줄로 쪽을 만들면 그 쪽이 통째로 빈다.
        if !hide
            && *vert + ls.vert_size > body_h
            && *vert > 0.0
            && line_forces_break(ls, *vert, body_h, after_blank)
        {
            new_page(pages, page);
            *vert = 0.0;
            if li == 0 && !first_line_pushed {
                para_anchor = (pages.len() - 1, 0.0);
            }
        }
        first_line_page.get_or_insert(pages.len() - 1);
        if ls.horz_size > 0.0 && !hide {
            *last_drawn = pages.len() - 1; // 이슈 307
        }
        let pg = pages.last_mut().unwrap();
        let line_top = mt + *vert;
        let line_w = ls.horz_size;
        // First-line indent only shifts (and narrows the usable slack of) line 0.
        let line_indent = ind.left + if li == 0 { ind.first_extra } else { 0.0 };
        // Alignment offset within the indented width (left/justify = 0, right = full slack, center = ½).
        let slack = (ind.wrap_w
            - if li == 0 {
                ind.first_extra.max(0.0)
            } else {
                0.0
            }
            - line_w)
            .max(0.0);
        let x0 = ml
            + line_indent
            + match align {
                HorizontalAlign::Right => slack,
                HorizontalAlign::Center => slack / 2.0,
                _ => 0.0,
            };
        let baseline = line_top + ls.baseline;
        if li == 0 && ind.mark > 0.0 && !hide {
            place_mark(pg, p, x0 - ind.mark, baseline, doc, fonts);
        }

        // Walk this line's glyphs, accumulating x by real advances.
        let start = ls.text_pos as usize;
        let end = lines
            .get(li + 1)
            .map(|n| n.text_pos as usize)
            .unwrap_or(atoms.len());
        let mut x = x0;
        for atom in atoms.get(start..end.min(atoms.len())).unwrap_or(&[]) {
            x += place_atom(
                pg, atom, x, line_top, baseline, doc, fonts, section, block, 1.0,
            );
        }

        // (No per-line text-box: the SvgSink strokes fill:None rects as borders, so a box per line
        // cluttered the display with little frames around every bullet/line. The own-render is a
        // read-only fidelity view — caret hit-testing uses the rhwp path, not these boxes — so only
        // table/cell borders are drawn. Line-level hit geometry can come back behind a flag if the
        // own surface ever becomes editable.)

        if !hide {
            last_line_leading = crate::trailing_leading(ls, ratio);
            *vert += crate::line_advance(ls, ratio);
        }
    }
    let mut spill = None;
    let mut band_extended = false;
    match band {
        Some(crate::FloatBandPlan::Here { end, .. }) if pages.len() - 1 == band_page => {
            let next_v = vert.max(band_top + end);
            band_extended = next_v > *vert;
            *vert = next_v;
            *last_drawn = band_page; // 이슈 307 — 도형이 그 쪽을 차지한다
        }
        Some(crate::FloatBandPlan::NextPage { height }) => {
            new_page(pages, page);
            spill = Some(FloatSpill {
                page: pages.len() - 1,
                top: mt,
                column: (ml, body_w),
                para: (ml + ind.left, ind.wrap_w),
            });
            *vert = height;
            band_extended = true;
            *last_drawn = pages.len() - 1;
        }
        _ => {}
    }
    let inline_bottom = if hidden {
        para_anchor.1
    } else if band_extended {
        *vert
    } else {
        (*vert - last_line_leading).max(para_anchor.1)
    };
    let first = first_line_page.unwrap_or(pages.len() - 1);
    let frame = FloatFrame {
        body: (ml, mt, body_w, body_h),
        column: (ml, body_w),
        para: (ml + ind.left, ind.wrap_w),
        para_top: mt + para_anchor.1,
    };
    place_floating_shapes(
        pages,
        p,
        para_anchor.0,
        frame,
        spill,
        doc,
        fonts,
        section,
        block,
    );
    ParaPlaced {
        first_line_page: first,
        anchor_page: para_anchor.0,
        anchor_col: 0,
        anchor_vert: para_anchor.1,
        inline_bottom,
        frame,
        hidden,
    }
}

/// Multi-column twin of [`place_paragraph`]. It uses the shared [`crate::ColumnFlow`] transition
/// state and the narrowest active column as the wrap width, which guarantees that a paragraph that
/// crosses into an unequal-width column never paints outside that column's body box.
#[allow(clippy::too_many_arguments)]
fn place_paragraph_columns(
    p: &Paragraph,
    doc: &SemanticDoc,
    fonts: &dyn FontMetricsProvider,
    ml: f64,
    mt: f64,
    body_h: f64,
    flow: &mut crate::ColumnFlow,
    pages: &mut Vec<PlacedPage>,
    page: &PageSetup,
    section: usize,
    block: usize,
    width_cap: Option<f64>,
    // #542 — 본문 흐름만 띠를 적용한다(`place_paragraph` 의 같은 인자 참조).
    float_band: bool,
) -> ParaPlaced {
    let atoms = paragraph_atoms(p, doc, fonts);
    let align = doc
        .para_shapes
        .get(p.para_shape)
        .map(|shape| shape.align)
        .unwrap_or_default();
    let ratio = line_spacing_ratio(p, doc);
    let layout_width = width_cap
        .map(|cap| flow.min_width().min(cap))
        .unwrap_or_else(|| flow.min_width())
        .max(1.0);
    let ind = indent_of(p, doc, layout_width, fonts);
    let lines = layout_paragraph(p, doc, ind.wrap_w, fonts);
    let mut first_line_page = None;
    // #542 — 떠 있는 「자리 차지」 도형의 띠(layout_columns · block_pages_columns 와 같은 계획).
    let band = crate::float_band_plan(p, &lines, ratio, flow.vert(), flow.available_height(body_h))
        .filter(|_| float_band);
    let band_lane = (pages.len(), flow.column_index(), flow.vert());
    // 문단 위(쪽 번호 · 단 번호 · 단 상대 y · 쪽 위 y · 단 상자) — 떠 있는 도형의 문단 · 단 기준 자리.
    let mut para_anchor = (
        pages.len() - 1,
        flow.column_index(),
        flow.vert(),
        mt + flow.y(),
        flow.box_now(),
    );
    let first_line_pushed = band.is_some_and(|plan| plan.pushes_line(0));
    let mut last_line_leading = 0.0f64;

    for (line_index, line) in lines.iter().enumerate() {
        if let Some(crate::FloatBandPlan::Here {
            shift_line: Some(at),
            shift,
            ..
        }) = band
        {
            if line_index == at {
                flow.add(shift);
            }
        }
        let lane_before = (pages.len(), flow.column_index());
        if flow.vert() + line.vert_size > flow.available_height(body_h)
            && flow.vert() > 0.0
            && flow.advance_column()
        {
            new_page(pages, page);
        }
        // 첫 줄이 다음 단 · 쪽으로 넘어가면 문단 위도 거기다(띠로 내린 양은 문단 위가 아니다). 첫 줄이 띠에
        // 밀려 넘어간 것이면 문단(과 띠)은 이 단에 남는다.
        if line_index == 0
            && !first_line_pushed
            && (pages.len(), flow.column_index()) != lane_before
        {
            para_anchor = (
                pages.len() - 1,
                flow.column_index(),
                flow.vert(),
                mt + flow.y(),
                flow.box_now(),
            );
        }
        first_line_page.get_or_insert(pages.len() - 1);
        let column = flow.box_now();
        let effective_width = width_cap
            .map(|cap| column.width.min(cap))
            .unwrap_or(column.width)
            .max(1.0);
        let line_top = mt + flow.y();
        let line_indent = ind.left
            + if line_index == 0 {
                ind.first_extra
            } else {
                0.0
            };
        let slack = (effective_width
            - ind.left
            - if line_index == 0 {
                ind.first_extra.max(0.0)
            } else {
                0.0
            }
            - line.horz_size)
            .max(0.0);
        let x0 = ml
            + column.x
            + line_indent
            + match align {
                HorizontalAlign::Right => slack,
                HorizontalAlign::Center => slack / 2.0,
                _ => 0.0,
            };
        let baseline = line_top + line.baseline;
        let start = line.text_pos as usize;
        let end = lines
            .get(line_index + 1)
            .map(|next| next.text_pos as usize)
            .unwrap_or(atoms.len());
        let mut x = x0;
        let page_out = pages.last_mut().expect("placed document always has a page");
        if line_index == 0 && ind.mark > 0.0 {
            place_mark(page_out, p, x0 - ind.mark, baseline, doc, fonts);
        }
        for atom in atoms.get(start..end.min(atoms.len())).unwrap_or(&[]) {
            x += place_atom(
                page_out, atom, x, line_top, baseline, doc, fonts, section, block, 1.0,
            );
        }
        last_line_leading = crate::trailing_leading(line, ratio);
        flow.add(crate::line_advance(line, ratio));
    }
    let mut spill = None;
    let mut band_extended = false;
    match band {
        Some(crate::FloatBandPlan::Here { end, .. })
            if (pages.len(), flow.column_index()) == (band_lane.0, band_lane.1) =>
        {
            let extra = (band_lane.2 + end - flow.vert()).max(0.0);
            band_extended = extra > 0.0;
            flow.add(extra);
        }
        Some(crate::FloatBandPlan::NextPage { height }) => {
            if flow.advance_column() {
                new_page(pages, page);
            }
            // The NEXT column's box (after `advance_column`) — not the anchor's.
            let next = flow.box_now();
            spill = Some(FloatSpill {
                page: pages.len() - 1,
                top: mt + flow.y(),
                column: (ml + next.x, next.width),
                para: (ml + next.x + ind.left, ind.wrap_w),
            });
            flow.add(height);
            band_extended = true;
        }
        _ => {}
    }
    let first = first_line_page.unwrap_or(pages.len() - 1);
    let (_, _, body_w, _) = crate::body_box(page);
    let (anchor_page, anchor_col, anchor_vert, para_top, column) = para_anchor;
    let inline_bottom = if band_extended {
        flow.vert()
    } else {
        (flow.vert() - last_line_leading).max(anchor_vert)
    };
    let frame = FloatFrame {
        body: (ml, mt, body_w, body_h),
        column: (ml + column.x, column.width),
        para: (ml + column.x + ind.left, ind.wrap_w),
        para_top,
    };
    place_floating_shapes(
        pages,
        p,
        anchor_page,
        frame,
        spill,
        doc,
        fonts,
        section,
        block,
    );
    ParaPlaced {
        first_line_page: first,
        anchor_page,
        anchor_col,
        anchor_vert,
        inline_bottom,
        frame,
        hidden: false, // 다단 흐름은 빈 줄 감추기를 쓰지 않는다(#541 — 단이 하나인 구역만)
    }
}

#[allow(clippy::too_many_arguments)]
fn place_caption(
    caption: &TableCaption,
    doc: &SemanticDoc,
    fonts: &dyn FontMetricsProvider,
    ml: f64,
    mt: f64,
    avail_w: f64,
    body_h: f64,
    mut vert: f64,
    pages: &mut Vec<PlacedPage>,
    page: &PageSetup,
    section: usize,
    block: usize,
) -> f64 {
    let width = if caption.max_width > 0 {
        avail_w.min(caption.max_width as f64)
    } else {
        avail_w
    }
    .max(1.0);
    for child in &caption.blocks {
        match child {
            Block::Paragraph(paragraph) => {
                let shape = doc.para_shapes.get(paragraph.para_shape);
                if vert > 0.0 {
                    vert += shape.map(|value| value.space_before).unwrap_or(0).max(0) as f64;
                }
                // 이 경로(캡션 흐름)는 강제 개쪽을 실행하지 않으므로 기록만 버린다.
                let mut ignored = NOTHING_DRAWN;
                place_paragraph(
                    paragraph,
                    doc,
                    fonts,
                    ml,
                    mt,
                    width,
                    body_h,
                    &mut vert,
                    pages,
                    page,
                    section,
                    block,
                    &mut ignored,
                    crate::AfterBlank::NewPage,
                    false,
                    &mut crate::EmptyLineHider::off(),
                );
                vert += shape.map(|value| value.space_after).unwrap_or(0).max(0) as f64;
            }
            Block::Table(table) => {
                vert = place_table(
                    table, doc, fonts, ml, mt, body_h, vert, width, pages, page, section, block,
                    None,
                );
            }
        }
    }
    vert - crate::caption_trailing_leading(caption, doc, fonts, width)
}

#[allow(clippy::too_many_arguments)]
fn place_caption_columns(
    caption: &TableCaption,
    doc: &SemanticDoc,
    fonts: &dyn FontMetricsProvider,
    ml: f64,
    mt: f64,
    body_h: f64,
    flow: &mut crate::ColumnFlow,
    pages: &mut Vec<PlacedPage>,
    page: &PageSetup,
    section: usize,
    block: usize,
) {
    for child in &caption.blocks {
        match child {
            Block::Paragraph(paragraph) => {
                let shape = doc.para_shapes.get(paragraph.para_shape);
                if flow.vert() > 0.0 {
                    flow.add(shape.map(|value| value.space_before).unwrap_or(0).max(0) as f64);
                }
                place_paragraph_columns(
                    paragraph,
                    doc,
                    fonts,
                    ml,
                    mt,
                    body_h,
                    flow,
                    pages,
                    page,
                    section,
                    block,
                    (caption.max_width > 0).then_some(caption.max_width as f64),
                    false,
                );
                flow.add(shape.map(|value| value.space_after).unwrap_or(0).max(0) as f64);
            }
            Block::Table(table) => {
                let _ = place_table_columns(
                    table, doc, fonts, ml, mt, body_h, flow, pages, page, section, block, None,
                );
            }
        }
    }
    // #543 — 캡션 블록의 마지막 줄은 줄 간격을 쓰지 않는다(`caption_trailing_leading`).
    let width = if caption.max_width > 0 {
        flow.min_width().min(caption.max_width as f64)
    } else {
        flow.min_width()
    }
    .max(1.0);
    flow.add(-crate::caption_trailing_leading(caption, doc, fonts, width));
}

/// Place a table, SPLITTING it across pages at row boundaries when it doesn't fit (한글식 표 나눔).
/// Column widths come from `col_widths` (else an equal split, mirroring `table_height`). `vert` is the
/// page-relative cursor where the table starts; `mt`/`body_h` frame the body. A first-row reserve moves
/// the table to a fresh page if even its first row won't fit the remaining space; thereafter each row
/// that would cross the body bottom starts a NEW page (via `new_page`). Emits ONE `PlacedTable` fragment
/// per page (a proper bordered box over only that page's rows), so the per-page renderer draws the table
/// form on each page with no table awareness. Returns the final page-relative cursor (last fragment's
/// bottom). A table that fits yields exactly one fragment — byte-identical to the pre-split output.
#[allow(clippy::too_many_arguments)]
fn place_table(
    t: &Table,
    doc: &SemanticDoc,
    fonts: &dyn FontMetricsProvider,
    ml: f64,
    mt: f64,
    body_h: f64,
    vert: f64,
    avail_w: f64,
    pages: &mut Vec<PlacedPage>,
    page: &PageSetup,
    section: usize,
    block: usize,
    frame: Option<CellEdge>,
) -> f64 {
    if t.rows == 0 || t.cols == 0 {
        return vert;
    }
    let col_x = column_offsets(t, avail_w);
    // Per-row heights: the SAME sizing the reservation summed (table_height), so fragment heights add up
    // exactly and the page boundaries match NaiveLayout's row-level accounting.
    let mut row_h = crate::table_page_flow_row_heights(t, avail_w, body_h, doc, fonts);

    let mut vert = vert;
    if !crate::has_flow_caption(t) && crate::keep_table_on_fresh_lane(t, &row_h, vert, body_h) {
        new_page(pages, page);
        vert = 0.0;
    }
    crate::lower_row_to_page_foot(t, &mut row_h, vert, body_h, avail_w, doc, fonts);
    // First-row reserve: if not at page top and even the first row won't fit the remaining body, start
    // the table on a fresh page (a table that fits stays put; one that doesn't begins on a clean page).
    // EXCEPT a row taller than the whole body (e.g. the 자가진단표 wrapped in one 1×1 cell): bumping it to
    // a fresh page can't help — it won't fit there either — and only wastes the current page (leaving the
    // heading's page blank below it). Draw it here and let it overflow/clip, same as a mid-table over-tall
    // row. Mirrored in NaiveLayout + block_pages (lib.rs) to keep the page counts in lockstep.
    if vert > 0.0 && vert + row_h[0] > body_h && row_h[0] <= body_h {
        new_page(pages, page);
        vert = 0.0;
    }
    let mut frag_first = 0usize; // first row index of the current page fragment
    let mut frag_top = mt + vert; // absolute y of the current fragment's top edge
    let mut y = mt + vert; // absolute running top of the next row
    let repeated_header =
        crate::repeated_header_height(t, row_h.first().copied().unwrap_or(0.0), body_h);
    for r in 0..t.rows {
        let fitted =
            crate::page_end_last_row_height(t, r, &row_h, y - mt, body_h, avail_w, doc, fonts);
        row_h[r] = fitted;
        let header = if r > 0 { repeated_header } else { 0.0 };
        if let Some(fragments) = crate::over_tall_cell_fragments(
            t,
            r,
            row_h[r],
            (body_h - (y - mt)).max(1.0),
            (body_h - header).max(1.0),
        ) {
            if frag_first < r {
                flush_fragment(
                    pages, t, doc, fonts, ml, frag_top, &col_x, &row_h, frag_first, r, section,
                    block, frame,
                );
            }
            let final_height = flush_over_tall_row(
                pages, t, doc, fonts, ml, y, mt, &col_x, &row_h, r, &fragments, header, page,
                section, block, frame,
            );
            frag_first = r + 1;
            y = mt + final_height;
            frag_top = y;
            continue;
        }
        // Break BEFORE row r if it would cross the body bottom — but never before a fragment's own first
        // row (a row taller than a whole page draws and clips, like before, rather than looping forever),
        // and never to give a row TALLER than the whole body its own page (it can't fit there either, so
        // the break would only waste the current page). `rh <= body_h` mirrors NaiveLayout/block_pages.
        if ((r > frag_first) || (r == frag_first && frag_top > mt))
            && (y - mt) + row_h[r] > body_h
            && row_h[r] <= body_h
        {
            flush_fragment(
                pages, t, doc, fonts, ml, frag_top, &col_x, &row_h, frag_first, r, section, block,
                frame,
            );
            new_page(pages, page);
            frag_first = r;
            frag_top = mt;
            y = mt;
        }
        y += row_h[r];
    }
    if frag_first < t.rows {
        flush_fragment(
            pages, t, doc, fonts, ml, frag_top, &col_x, &row_h, frag_first, t.rows, section, block,
            frame,
        );
    }
    y - mt // final page-relative cursor (bottom of the last fragment)
}

/// Paint one text-only over-tall row as repeated page fragments. Geometry is emitted from an empty
/// clone through the ordinary `flush_fragment` path, so cell boxes/provenance stay identical. Text is
/// laid out once in the full logical row, then each glyph is translated into exactly one page slice;
/// no paragraph is re-shaped per page and no glyph can be duplicated.
#[allow(clippy::too_many_arguments)]
fn flush_over_tall_row(
    pages: &mut Vec<PlacedPage>,
    table: &Table,
    doc: &SemanticDoc,
    fonts: &dyn FontMetricsProvider,
    ml: f64,
    first_top: f64,
    body_top: f64,
    col_x: &[f64],
    row_heights: &[f64],
    row: usize,
    fragments: &[f64],
    repeated_header: f64,
    page: &PageSetup,
    section: usize,
    block: usize,
    frame: Option<CellEdge>,
) -> f64 {
    let mut logical = vec![PlacedPage::default()];
    flush_fragment(
        &mut logical,
        table,
        doc,
        fonts,
        ml,
        0.0,
        col_x,
        row_heights,
        row,
        row + 1,
        section,
        block,
        None,
    );
    let logical_glyphs = std::mem::take(&mut logical[0].glyphs);

    let mut shell = table.clone();
    for cell in &mut shell.cells {
        cell.blocks.clear();
        cell.fill_image = None;
    }
    let mut slice_heights = row_heights.to_vec();
    let mut offset = 0.0;
    for (index, height) in fragments.iter().copied().enumerate() {
        let slice_top = if index == 0 {
            first_top
        } else {
            new_page(pages, page);
            if repeated_header > 0.0 && row > 0 {
                flush_fragment(
                    pages,
                    table,
                    doc,
                    fonts,
                    ml,
                    body_top,
                    col_x,
                    row_heights,
                    0,
                    1,
                    section,
                    block,
                    frame,
                );
            }
            body_top + repeated_header
        };
        slice_heights[row] = height;
        flush_fragment(
            pages,
            &shell,
            doc,
            fonts,
            ml,
            slice_top,
            col_x,
            &slice_heights,
            row,
            row + 1,
            section,
            block,
            frame,
        );
        let end = offset + height;
        if let Some(current) = pages.last_mut() {
            current.glyphs.extend(
                logical_glyphs
                    .iter()
                    .filter(|glyph| glyph.baseline > offset && glyph.baseline <= end)
                    .cloned()
                    .map(|mut glyph| {
                        glyph.baseline = slice_top + glyph.baseline - offset;
                        glyph
                    }),
            );
        }
        offset = end;
    }
    if fragments.len() > 1 {
        repeated_header + fragments.last().copied().unwrap_or(0.0)
    } else {
        (first_top - body_top) + fragments.last().copied().unwrap_or(0.0)
    }
}

/// Column-aware row fragmentation twin of [`place_table`]. Row heights are measured at the
/// narrowest active column, so a fragment remains bounded when unequal columns are traversed.
#[allow(clippy::too_many_arguments)]
fn place_table_columns(
    t: &Table,
    doc: &SemanticDoc,
    fonts: &dyn FontMetricsProvider,
    ml: f64,
    mt: f64,
    body_h: f64,
    flow: &mut crate::ColumnFlow,
    pages: &mut Vec<PlacedPage>,
    page: &PageSetup,
    section: usize,
    block: usize,
    frame: Option<CellEdge>,
) -> (usize, usize) {
    if t.rows == 0 || t.cols == 0 {
        return (pages.len() - 1, flow.column_index());
    }
    let table_width = flow.min_width();
    let col_x = column_offsets(t, table_width);
    let row_h = row_heights(t, table_width, doc, fonts);
    let available = flow.available_height(body_h);
    if !crate::has_flow_caption(t)
        && crate::keep_table_on_fresh_lane(t, &row_h, flow.vert(), available)
        && flow.advance_column()
    {
        new_page(pages, page);
    }
    let available = flow.available_height(body_h);
    if flow.vert() > 0.0
        && flow.vert() + row_h[0] > available
        && row_h[0] <= available
        && flow.advance_column()
    {
        new_page(pages, page);
    }
    let first_frag = (pages.len() - 1, flow.column_index());

    let mut fragment_first = 0usize;
    let mut fragment_x = ml + flow.box_now().x;
    let mut fragment_top = mt + flow.y();
    for row in 0..t.rows {
        let available = flow.available_height(body_h);
        if row > fragment_first && flow.vert() + row_h[row] > available && row_h[row] <= available {
            flush_fragment(
                pages,
                t,
                doc,
                fonts,
                fragment_x,
                fragment_top,
                &col_x,
                &row_h,
                fragment_first,
                row,
                section,
                block,
                frame,
            );
            if flow.advance_column() {
                new_page(pages, page);
            }
            fragment_first = row;
            fragment_x = ml + flow.box_now().x;
            fragment_top = mt + flow.y();
        }
        flow.add(row_h[row]);
    }
    flush_fragment(
        pages,
        t,
        doc,
        fonts,
        fragment_x,
        fragment_top,
        &col_x,
        &row_h,
        fragment_first,
        t.rows,
        section,
        block,
        frame,
    );
    first_frag
}

/// Draw ONE page fragment of a table: rows `[first, last)` anchored at `frag_top` on the LAST page, as a
/// bordered box with per-cell shade/edges/diagonal/text. Pushes one `PlacedTable` covering this row range
/// (keyed to the table's `(section, block)`). A merged cell straddling the fragment boundary has its
/// drawn span CLAMPED to this fragment's rows (its box continues on each page; its TEXT is drawn only in
/// the fragment that owns the cell's top row, so it isn't duplicated across the break).
#[allow(clippy::too_many_arguments)]
fn flush_fragment(
    pages: &mut [PlacedPage],
    t: &Table,
    doc: &SemanticDoc,
    fonts: &dyn FontMetricsProvider,
    ml: f64,
    frag_top: f64,
    col_x: &[f64],
    row_h: &[f64],
    first: usize,
    last: usize,
    section: usize,
    block: usize,
    frame: Option<CellEdge>,
) {
    if first >= last {
        return;
    }
    // Row tops within THIS fragment, rebased to frag_top (index r-first).
    let mut row_top = vec![frag_top; last - first + 1];
    for r in first..last {
        row_top[r + 1 - first] = row_top[r - first] + row_h[r];
    }
    let top_of = |r: usize| -> f64 { row_top[r.clamp(first, last) - first] };

    let pg = match pages.last_mut() {
        Some(p) => p,
        None => return,
    };
    // Outer-box provenance (anchor → page rect) for the drag-to-move overlay + point-to-scope. Drawn
    // from the actual placed extents so it matches the visible fragment exactly. Provenance only.
    // `table_idx` PINS this fragment: `place_cell_content` (below) may push NESTED `PlacedTable`s (issue
    // 064 Tier-2), so the old `pg.tables.last_mut()` would have attached our cells to the deepest nested
    // table instead of this one.
    let table_idx = pg.tables.len();
    pg.tables.push(PlacedTable {
        x: ml,
        y: frag_top,
        w: col_x[t.cols],
        h: row_top[last - first] - frag_top,
        section,
        block,
        rows: t.rows,
        cols: t.cols,
        first_row: first,
        last_row: last,
        cells: Vec::new(),     // filled below, then attached
        ancestors: Vec::new(), // top-level table → no nesting ancestors (length-1 leaf path)
        self_block: block,     // top-level: block-within-parent == the section block index
    });
    let mut placed_cells: Vec<PlacedCell> = Vec::new();
    // 셀 실폭 상자(이슈 074) — 예약(row_heights)과 **같은 폭**으로 그려야 글이 상자를 넘지 않는다.
    let boxes = cell_boxes(t, col_x[t.cols]);
    for (ci, c) in t.cells.iter().enumerate() {
        if !c.active {
            continue;
        }
        // Defensive clamp: an LLM edit can append a row with MORE cells than the table has columns (or a
        // stray row index). Such a cell would otherwise reuse the last column/row and draw over a real
        // cell or outside the table box. Skip it entirely so nothing overlaps/escapes.
        if c.col >= t.cols || c.row >= t.rows {
            continue;
        }
        // Clamp the cell's drawn ROW span to THIS fragment; skip a cell wholly outside it.
        let r0 = c.row.max(first);
        let r1 = (c.row + c.row_span.max(1)).min(last);
        if r0 >= r1 {
            continue;
        }
        let (bx, bw) = cell_box_at(t, &boxes, col_x, ci);
        let cx = ml + bx;
        let cw = bw.max(1.0);
        let cy = top_of(r0);
        let ch = (top_of(r1) - cy).max(1.0);
        // Cell provenance rect (point→cell for double-click editing) — keyed to the real (row, col).
        placed_cells.push(PlacedCell {
            row: c.row,
            col: c.col,
            x: cx,
            y: cy,
            w: cw,
            h: ch,
        });
        // Cell shade (fill) UNDER its border so the border stays visible.
        if let Some(shade) = c.shade_color {
            pg.rects.push(PlacedRect {
                x: cx,
                y: cy,
                w: cw,
                h: ch,
                fill: Some(shade),
            });
        }
        if let Some(image) = &c.fill_image {
            pg.images.push(PlacedImage {
                x: cx,
                y: cy,
                w: cw,
                h: ch,
                bin_ref: image.bin_ref.clone(),
                svg: None,
                is_background: true,
                section,
                block,
            });
        }
        // Cell borders. Two paths:
        //  - PER-EDGE (lifted from the real borderFill): draw each visible edge as its own styled line,
        //    skipping 선없음 sides — makes the ※ guide boxes DASHED, the section-header band a pentagon.
        //  - LEGACY (no per-edge data, e.g. inserted/test cells): the uniform stroked box, gated on
        //    `has_border`, exactly as before — so nothing regresses.
        if c.has_edge_borders() {
            push_cell_edges(pg, &c.borders, cx, cy, cw, ch);
        } else if c.has_border {
            pg.rects.push(PlacedRect {
                x: cx,
                y: cy,
                w: cw,
                h: ch,
                fill: None,
            });
        }
        // Cell diagonal (HWP borderFill `diagonal`), with or without text in the cell — the corner header
        // cell of a table ("row label \\ column label") carries both, and Hancom draws both. A fill whose
        // diagonal has a direction but no line type draws none; the readers leave `diagonal` empty for it.
        if let Some(d) = c.diagonal {
            for (y1, y2) in diagonal_segments(d.kind, cy, ch) {
                pg.lines.push(PlacedLine {
                    x1: cx,
                    y1,
                    x2: cx + cw,
                    y2,
                    color: d.color,
                    style: LineStyle::Solid,
                    width: d.width_px.max(HAIRLINE_MIN_PX),
                });
            }
        }
        // Cell TEXT: only in the fragment that OWNS the cell's TOP row (c.row >= first) so a cell whose
        // span crosses the page break doesn't draw its text twice. Starts where the cell's
        // vertAlign says ([`CellVert`]), honoring each paragraph's horizontal align. The top-level `NestCtx` has NO
        // ancestors and `self_block == block` (the section block index) → a nested table found inside this
        // cell records a length-2 CellPath `[{block, c.row, c.col}, {bi, r, c}]` (issue 064 Tier-2).
        if c.row >= first {
            let ctx = NestCtx {
                section,
                outer_block: block,
                ancestors: Vec::new(),
                self_block: block,
            };
            let (pad_left, pad_right) = crate::cell_horizontal_padding(t, c);
            // #347 / #613: clip overflowing content at the cell box when the whole cell lies in
            // this fragment (a cell split across a page keeps the historical draw) — on an
            // exact-height table only (`.hwp` stored-line tables, explicit row-height edits), so
            // overflow does not paint over the next row. A declared-floor table
            // (`crate::floor_row_heights`) grows the rows where ink would be hidden and never
            // clips: whatever its rows still cannot hold is drawn, not dropped.
            let clip =
                crate::exact_fixed_row_heights(t) && r1 == c.row.saturating_add(c.row_span.max(1));
            place_cell_content(
                pg,
                &c.blocks,
                cx,
                cy,
                cw,
                ch,
                pad_left,
                pad_right,
                doc,
                fonts,
                &ctx,
                c.row,
                c.col,
                CellVert::of(t, c),
                clip,
            );
        }
    }
    // Outer frame (an unwrapped 1×1-wrapper's box, e.g. 자가진단표): the left/right sides draw on EVERY
    // fragment; the top only on the table's TRUE first row and the bottom only on its TRUE last row — so
    // the box continues across the page split (한글식) instead of closing per page.
    if let Some(f) = frame.filter(|f| f.style != LineStyle::None) {
        let x0 = ml;
        let x1 = ml + col_x[t.cols];
        let y0 = frag_top;
        let y1 = row_top[last - first];
        let w = f.width_px.max(HAIRLINE_MIN_PX);
        let mut edge = |x1_: f64, y1_: f64, x2_: f64, y2_: f64| {
            pg.lines.push(PlacedLine {
                x1: x1_,
                y1: y1_,
                x2: x2_,
                y2: y2_,
                color: f.color,
                style: f.style,
                width: w,
            });
        };
        edge(x0, y0, x0, y1); // left
        edge(x1, y0, x1, y1); // right
        if first == 0 {
            edge(x0, y0, x1, y0); // top — only the table's first fragment
        }
        if last == t.rows {
            edge(x0, y1, x1, y1); // bottom — only the last fragment
        }
    }
    // Attach the per-cell rects to the fragment we pushed — by its PINNED index (nested tables may have
    // been appended after it during the cell loop), never `last_mut()`.
    pg.tables[table_idx].cells = placed_cells;
}

/// Vertical endpoint pairs `(y1, y2)` for a cell diagonal, each drawing one line from the cell's left
/// (`x = cx`) to its right (`x = cx + cw`). `cy`/`ch` are the cell's top/height. Slash = bottom-left→
/// top-right (one line); BackSlash = top-left→bottom-right (one line); Cross = BOTH, an X (two lines).
/// The single-line endpoints are reused verbatim for the X so the crossing matches Hancom's rendering
/// (mirrors rhwp `render_cell_diagonal`, which runs both the slash and backslash blocks when both
/// direction bits are set — 062-4).
fn diagonal_segments(kind: DiagonalKind, cy: f64, ch: f64) -> Vec<(f64, f64)> {
    let slash = (cy + ch, cy); // bottom-left → top-right
    let backslash = (cy, cy + ch); // top-left → bottom-right
    match kind {
        DiagonalKind::Slash => vec![slash],
        DiagonalKind::BackSlash => vec![backslash],
        DiagonalKind::Cross => vec![slash, backslash],
    }
}

/// Emit up to four styled edge lines for a cell box `(cx,cy,cw,ch)` from its per-edge `borders`
/// (`[left, right, top, bottom]`). A `LineStyle::None` edge (선없음) emits NOTHING — that is how a
/// per-edge cell suppresses a side (e.g. the section-header band's right/inner edges). A 0-px width
/// is clamped to 1 so a hairline stays visible.
fn push_cell_edges(
    pg: &mut PlacedPage,
    borders: &[Option<CellEdge>; 4],
    cx: f64,
    cy: f64,
    cw: f64,
    ch: f64,
) {
    // (edge_index, x1, y1, x2, y2) — left, right, top, bottom.
    let segs = [
        (0usize, cx, cy, cx, cy + ch),      // left
        (1, cx + cw, cy, cx + cw, cy + ch), // right
        (2, cx, cy, cx + cw, cy),           // top
        (3, cx, cy + ch, cx + cw, cy + ch), // bottom
    ];
    for (i, x1, y1, x2, y2) in segs {
        let Some(edge) = borders[i] else { continue };
        if edge.style == LineStyle::None {
            continue; // 선없음 — side suppressed, draw nothing
        }
        pg.lines.push(PlacedLine {
            x1,
            y1,
            x2,
            y2,
            color: edge.color,
            style: edge.style,
            width: edge.width_px.max(HAIRLINE_MIN_PX),
        });
    }
}

/// Horizontal inset for cell text from the cell's left/right edges (HWPUNIT ≈ 0.7mm). Cell text is
/// laid out (and its height RESERVED) at `cw - 2*CELL_PAD_X` so the reservation equals what's drawn —
/// otherwise a label that fits at the full `cw` but wraps at the padded width drew a 2nd line BELOW the
/// reserved row, overlapping the next cell.
pub(crate) const CELL_PAD_X: f64 = 80.0;

/// Floor for any border/diagonal stroke width (device px). Matches rhwp's hairline clamp so a 0.4px
/// gov-doc border still renders as a crisp ~0.5px hairline instead of vanishing at our scale.
const HAIRLINE_MIN_PX: f64 = 0.5;

/// Nesting-provenance context (issue 064 Tier-2) threaded down `place_cell_content`/`place_nested_table`
/// so a nested table can record the full descending `CellPath` to each of its cells WITHOUT changing any
/// geometry. Describes the CONTAINER table whose cell content is being placed: the outermost
/// `(section, outer_block)` anchor (→ `PlacedTable.section/block`), the ancestor cells above the container
/// (empty at the top level), and the container's own block-within-parent (`self_block`).
struct NestCtx {
    section: usize,
    outer_block: usize,
    ancestors: Vec<CellAddr>,
    self_block: usize,
}

impl NestCtx {
    /// The descending `CellPath` (ancestors + this container's `(self_block, row, col)`) to the cell at
    /// `(row, col)` of the container table — the ancestor list a nested table INSIDE that cell inherits.
    fn cell_path(&self, row: usize, col: usize) -> Vec<CellAddr> {
        let mut path = self.ancestors.clone();
        path.push(CellAddr {
            block: self.self_block,
            row,
            col,
        });
        path
    }
}

/// Draw a NESTED table (a table that lives inside a cell) at origin `(ox, oy)` within width `avail_w` on a
/// SINGLE page. A nested table never paginates internally — its whole height is reserved as part of the
/// outer cell's row — so this draws ALL rows at once (clipping if taller than the page, matching how an
/// over-tall outer row already clips). Mirrors `flush_fragment`'s per-cell drawing (shade → border → diagonal
/// → content) minus the page/fragment logic, and recurses through `place_cell_content` for deeper nesting.
/// Pushes a `PlacedTable` (+ per-cell `PlacedCell`s) carrying `ctx`'s descending `CellPath` (issue 064
/// Tier-2) so a click inside the nested grid resolves to the nested LEAF cell — ADDITIVE metadata only,
/// drawn AFTER the outer cell so `table_at`/`table_cell_at`'s `rfind` (topmost wins) naturally picks it.
#[allow(clippy::too_many_arguments)]
fn place_nested_table(
    pg: &mut PlacedPage,
    t: &Table,
    ox: f64,
    oy: f64,
    avail_w: f64,
    doc: &SemanticDoc,
    fonts: &dyn FontMetricsProvider,
    ctx: &NestCtx,
) {
    if t.rows == 0 || t.cols == 0 {
        return;
    }
    let col_x = column_offsets(t, avail_w);
    let row_h = row_heights(t, avail_w, doc, fonts);
    // Absolute row tops (rebased to oy) — same accounting flush_fragment uses, so the drawn height equals
    // the height the cell stack reserved for this nested table (`crate::cell_block_advance`).
    let mut row_top = vec![oy; t.rows + 1];
    for r in 0..t.rows {
        row_top[r + 1] = row_top[r] + row_h[r];
    }
    // Provenance (issue 064 Tier-2): the nested table's outer box + descending CellPath so a click resolves
    // the LEAF cell. Pushed FIRST (its `cells` filled below) — like `flush_fragment` — and, because it lands
    // AFTER the outer table's own `PlacedTable` in `pg.tables`, `rfind` (topmost) picks the innermost hit.
    // `table_idx` pins this exact fragment so the deeper `PlacedTable`s that the recursion below appends
    // (yet-more-nested tables) don't get our `cells` mis-attached.
    // #543 — 칸 안 표의 캡션은 그리지 않는다(자리도 없다). 조용히 넘기지 않는다.
    report_unplaced_caption(pg, t, ctx.section, ctx.outer_block, true);
    let table_idx = pg.tables.len();
    pg.tables.push(PlacedTable {
        x: ox,
        y: oy,
        w: col_x[t.cols],
        h: row_top[t.rows] - oy,
        section: ctx.section,
        block: ctx.outer_block,
        rows: t.rows,
        cols: t.cols,
        first_row: 0,
        last_row: t.rows,
        cells: Vec::new(),
        ancestors: ctx.ancestors.clone(),
        self_block: ctx.self_block,
    });
    let mut placed_cells: Vec<PlacedCell> = Vec::new();
    // 중첩 표도 셀 실폭 상자를 쓴다(이슈 074) — 예약(row_heights)과 같은 폭.
    let boxes = cell_boxes(t, col_x[t.cols]);
    for (ci, c) in t.cells.iter().enumerate() {
        if !c.active || c.col >= t.cols || c.row >= t.rows {
            continue;
        }
        let (bx, bw) = cell_box_at(t, &boxes, &col_x, ci);
        let cx = ox + bx;
        let cw = bw.max(1.0);
        let cy = row_top[c.row];
        let r1 = (c.row + c.row_span.max(1)).min(t.rows);
        let ch = (row_top[r1] - cy).max(1.0);
        placed_cells.push(PlacedCell {
            row: c.row,
            col: c.col,
            x: cx,
            y: cy,
            w: cw,
            h: ch,
        });
        if let Some(shade) = c.shade_color {
            pg.rects.push(PlacedRect {
                x: cx,
                y: cy,
                w: cw,
                h: ch,
                fill: Some(shade),
            });
        }
        if let Some(image) = &c.fill_image {
            pg.images.push(PlacedImage {
                x: cx,
                y: cy,
                w: cw,
                h: ch,
                bin_ref: image.bin_ref.clone(),
                svg: None,
                is_background: true,
                section: ctx.section,
                block: ctx.outer_block,
            });
        }
        if c.has_edge_borders() {
            push_cell_edges(pg, &c.borders, cx, cy, cw, ch);
        } else if c.has_border {
            pg.rects.push(PlacedRect {
                x: cx,
                y: cy,
                w: cw,
                h: ch,
                fill: None,
            });
        }
        if let Some(d) = c.diagonal {
            for (y1, y2) in diagonal_segments(d.kind, cy, ch) {
                pg.lines.push(PlacedLine {
                    x1: cx,
                    y1,
                    x2: cx + cw,
                    y2,
                    color: d.color,
                    style: LineStyle::Solid,
                    width: d.width_px.max(HAIRLINE_MIN_PX),
                });
            }
        }
        let (pad_left, pad_right) = crate::cell_horizontal_padding(t, c);
        place_cell_content(
            pg,
            &c.blocks,
            cx,
            cy,
            cw,
            ch,
            pad_left,
            pad_right,
            doc,
            fonts,
            ctx,
            c.row,
            c.col,
            CellVert::of(t, c),
            // Same rule as `flush_fragment`: only an exact-height table clips (#613).
            crate::exact_fixed_row_heights(t),
        );
    }
    // Attach the per-cell rects to the nested fragment we pushed (by its pinned index — the recursion may
    // have appended deeper nested `PlacedTable`s after it).
    pg.tables[table_idx].cells = placed_cells;
}

/// Where a cell's content starts in its box (OWPML `<hp:subList vertAlign>`). The painter, the caret and hit-test
/// walk ([`walk_cell_lines`]) and the ink predicate below ask this one place, so they agree.
///
/// ⚠️ `BOTTOM` is still laid out like `CENTER`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum CellVert {
    Center,
    /// The content starts this far below the top of the box — the cell's own top padding, else its table's.
    Top(f64),
}

impl CellVert {
    pub(crate) fn of(t: &Table, c: &Cell) -> Self {
        if c.attrs.as_ref().is_some_and(|a| a.vert_align == "TOP") {
            let padding = c.padding.as_ref().or(t.padding.as_ref());
            Self::Top(padding.map_or(crate::CELL_PAD / 2.0, |p| p[2].max(0) as f64))
        } else {
            Self::Center
        }
    }

    /// From the top of a box `box_h` tall to content `content_h` tall. Never below the centred place: a box with
    /// less room than its padding keeps every line where it was, so no row grows for it.
    fn start(self, box_h: f64, content_h: f64) -> f64 {
        let centered = ((box_h - content_h) / 2.0).max(0.0);
        match self {
            Self::Center => centered,
            Self::Top(padding) => padding.min(centered),
        }
    }
}

/// #613 — whether a cell box `box_h` tall would hide ink of `blocks` (the cell's stack at text width
/// `textw`): a painting line whose baseline falls below the box (the placer drops it), or a nested table
/// that ends below it (the placer drops it, or it paints over the next row). [`place_cell_content`]'s clip
/// test (content taller than the box starts at the box top), so the
/// row reserve can grow a declared-height row ONLY when the placer would otherwise drop ink. Overflow that
/// is only blank — a trailing empty line, the last paragraph's spacing, padding — keeps the declared
/// height: it was laid out by Hangul when the file was saved, and our stack is taller than Hangul's in many
/// unedited cells (#370), so growing those moved pages away from it (#613: the `.hwp` → HWPX round trip
/// gained a page).
pub(crate) fn cell_hides_ink(
    blocks: &[Block],
    doc: &SemanticDoc,
    textw: f64,
    fonts: &dyn FontMetricsProvider,
    box_h: f64,
    vert: CellVert,
) -> bool {
    let (steps, content_h) = crate::cell_layout_steps(blocks, doc, textw, fonts);
    cell_hides_ink_measured(blocks, &steps, content_h, doc, textw, fonts, box_h, vert)
}

/// Stricter #659 page-foot predicate: shortening a row must retain the WHOLE painting line box
/// (descenders, underline and character shade), not merely the text baseline. Object ink uses its
/// actual height as well, including floating picture/equation/chart atoms whose line slot is zero.
pub(crate) fn cell_hides_page_end_ink(
    blocks: &[Block],
    doc: &SemanticDoc,
    textw: f64,
    fonts: &dyn FontMetricsProvider,
    box_h: f64,
    vert: CellVert,
) -> bool {
    let (steps, content_h) = crate::cell_layout_steps(blocks, doc, textw, fonts);
    cell_hides_ink_measured_with_policy(
        blocks, &steps, content_h, doc, textw, fonts, box_h, vert, true,
    )
}

/// [`cell_hides_ink`] over the visual steps [`crate::cell_layout_steps`] already measured. The stack
/// starts where [`place_cell_content`] starts it ([`CellVert`]) when it is shorter than the box
/// (a line under tight spacing can still reach past the box), and ink is a painting text line's
/// baseline or the bottom of an object / rectangle line or of a nested table.
#[allow(clippy::too_many_arguments)]
pub(crate) fn cell_hides_ink_measured(
    blocks: &[Block],
    steps: &[crate::CellBlockPlacement],
    content_h: f64,
    doc: &SemanticDoc,
    textw: f64,
    fonts: &dyn FontMetricsProvider,
    box_h: f64,
    vert: CellVert,
) -> bool {
    cell_hides_ink_measured_with_policy(
        blocks, steps, content_h, doc, textw, fonts, box_h, vert, false,
    )
}

#[allow(clippy::too_many_arguments)]
fn cell_hides_ink_measured_with_policy(
    blocks: &[Block],
    steps: &[crate::CellBlockPlacement],
    content_h: f64,
    doc: &SemanticDoc,
    textw: f64,
    fonts: &dyn FontMetricsProvider,
    box_h: f64,
    vert: CellVert,
    preserve_text_line_box: bool,
) -> bool {
    let clip_y = box_h + 0.5;
    let base_y = vert.start(box_h, content_h);
    let mut vy = base_y;
    for step in steps {
        let bi = step.index;
        let b = &blocks[bi];
        let Block::Paragraph(p) = b else {
            // A nested table below the box is not drawn; one that runs past it paints over the next row.
            let tbl_y = step.anchored_y.map(|y| base_y + y).unwrap_or(vy);
            if tbl_y + step.advance - step.table_bottom_margin > clip_y {
                return true;
            }
            vy = if step.anchored_y.is_some() {
                vy.max(tbl_y + step.advance)
            } else {
                tbl_y + step.advance
            };
            continue;
        };
        if crate::cell_table_host(blocks, bi) {
            vy += step.advance;
            continue;
        }
        let atoms = paragraph_atoms(p, doc, fonts);
        let ratio = line_spacing_ratio(p, doc);
        let ind = indent_of(p, doc, textw, fonts);
        let lines = layout_paragraph(p, doc, ind.wrap_w, fonts);
        for (li, ls) in lines.iter().enumerate() {
            let start = ls.text_pos as usize;
            let end = lines
                .get(li + 1)
                .map(|n| n.text_pos as usize)
                .unwrap_or(atoms.len());
            let line_atoms = atoms.get(start..end.min(atoms.len())).unwrap_or(&[]);
            let text_ink = (li == 0 && ind.mark > 0.0)
                || line_atoms
                    .iter()
                    .any(|atom| matches!(atom, ParagraphAtom::Glyph(_)) && atom.paints());
            let box_ink = line_atoms
                .iter()
                .any(|atom| !matches!(atom, ParagraphAtom::Glyph(_)) && atom.paints());
            let object_height = line_atoms.iter().fold(0.0_f64, |height, atom| match atom {
                ParagraphAtom::Object {
                    height: object_height,
                    ..
                } if atom.paints() => height.max(*object_height),
                _ => height,
            });
            let text_bottom = if preserve_text_line_box {
                ls.vert_size
            } else {
                ls.baseline
            };
            let object_bottom = ls.vert_size.max(object_height);
            if (text_ink && vy + text_bottom > clip_y) || (box_ink && vy + object_bottom > clip_y) {
                return true;
            }
            vy += crate::line_advance(ls, ratio);
        }
        if !crate::keeps_trailing_leading(blocks, bi) {
            if let Some(last) = lines.last() {
                vy -= crate::trailing_leading(last, ratio);
            }
        }
    }
    false
}

/// Place a cell's block content (paragraph glyphs + nested tables) inside its box `(cx,cy,cw,ch)`,
/// starting where `vert` says. A nested table is drawn in place (see `place_nested_table`). `ctx` + `(cell_row,
/// cell_col)` identify WHICH cell (of which container table) these blocks belong to, so a nested table
/// found here can record its descending `CellPath` (issue 064 Tier-2) — provenance only, no geometry.
#[allow(clippy::too_many_arguments)]
fn place_cell_content(
    pg: &mut PlacedPage,
    blocks: &[Block],
    cx: f64,
    cy: f64,
    cw: f64,
    ch: f64,
    pad_left: f64,
    pad_right: f64,
    doc: &SemanticDoc,
    fonts: &dyn FontMetricsProvider,
    ctx: &NestCtx,
    cell_row: usize,
    cell_col: usize,
    vert: CellVert,
    clip: bool,
) {
    let textw = (cw - pad_left - pad_right).max(1.0);
    // #347 clip line: with `clip`, a line whose baseline falls below the cell box is not drawn instead of
    // being painted over the next row. Line-granular —
    // a line whose baseline is inside the box draws whole. The cursor still advances, so reserve and
    // caret geometry are untouched (LOCKSTEP).
    let clip_y = if clip { cy + ch + 0.5 } else { f64::INFINITY };
    let (mut hidden_lines, mut hidden_tables) = (0usize, 0usize);
    // Total content height → where the content starts within the cell box.
    let (steps, content_h) = crate::cell_layout_steps(blocks, doc, textw, fonts);
    let base_y = cy + vert.start(ch, content_h);
    let mut vy = base_y;
    for step in &steps {
        let bi = step.index;
        let b = &blocks[bi];
        let Block::Paragraph(p) = b else {
            // A NESTED table (a table inside this cell): DRAW it at the current cursor — its height is
            // already reserved in `content_h` (`crate::cell_layout_steps`), so the cursor advances
            // by the SAME amount and the pagination math is untouched. Before this, the nested table's
            // glyphs/borders were skipped entirely → the cell (e.g. the 자가진단표 wrapped in a 1×1 table)
            // rendered BLANK. Other block kinds just advance the cursor as before.
            let tbl_y = step.anchored_y.map(|y| base_y + y).unwrap_or(vy);
            if let Block::Table(nt) = b {
                // The nested table's descent: its ancestors = this cell's full CellPath; its own
                // block-within-parent = `bi` (this `Block::Table`'s index in the cell's blocks). The walk
                // in hwp-ops/hwp-session mirrors this (edit_target at level 0, raw index deeper).
                let child = NestCtx {
                    section: ctx.section,
                    outer_block: ctx.outer_block,
                    ancestors: ctx.cell_path(cell_row, cell_col),
                    self_block: bi,
                };
                // #613: a table on its host line sits below the line's outer top margin.
                if tbl_y < clip_y {
                    place_nested_table(
                        pg,
                        nt,
                        cx + pad_left,
                        tbl_y + step.table_top_margin,
                        textw,
                        doc,
                        fonts,
                        &child,
                    );
                } else {
                    hidden_tables += 1;
                }
            }
            vy = if step.anchored_y.is_some() {
                vy.max(tbl_y + step.advance)
            } else {
                tbl_y + step.advance
            };
            continue;
        };
        // #613: a table's empty host paragraph hangs no line of its own — the table took it. Only its
        // leading (when a paragraph follows) and paragraph spacing move the cursor, as the reserve does.
        if crate::cell_table_host(blocks, bi) {
            vy += step.advance;
            continue;
        }
        let atoms = paragraph_atoms(p, doc, fonts);
        let align = doc
            .para_shapes
            .get(p.para_shape)
            .map(|s| s.align)
            .unwrap_or_default();
        let ratio = line_spacing_ratio(p, doc);
        // Same paragraph indent as the body: block left/right margins shrink wrap; first line shifts.
        let ind = indent_of(p, doc, textw, fonts);
        let lines = layout_paragraph(p, doc, ind.wrap_w, fonts);
        for (li, ls) in lines.iter().enumerate() {
            let line_indent = ind.left + if li == 0 { ind.first_extra } else { 0.0 };
            let avail = ind.wrap_w
                - if li == 0 {
                    ind.first_extra.max(0.0)
                } else {
                    0.0
                };
            let fit = stored_line_fit(ls, avail);
            let slack = (avail - ls.horz_size * fit).max(0.0);
            let x0 = cx
                + pad_left
                + line_indent
                + match align {
                    HorizontalAlign::Right => slack,
                    HorizontalAlign::Center => slack / 2.0,
                    _ => 0.0,
                };
            let baseline = vy + ls.baseline;
            let start = ls.text_pos as usize;
            let end = lines
                .get(li + 1)
                .map(|n| n.text_pos as usize)
                .unwrap_or(atoms.len());
            let line_atoms = atoms.get(start..end.min(atoms.len())).unwrap_or(&[]);
            let marked = li == 0 && ind.mark > 0.0;
            if baseline > clip_y {
                // A blank line below the box loses nothing; only a line that would have put ink counts.
                if marked || line_atoms.iter().any(ParagraphAtom::paints) {
                    hidden_lines += 1;
                }
                vy += crate::line_advance(ls, ratio);
                continue;
            }
            if marked {
                place_mark(pg, p, x0 - ind.mark, baseline, doc, fonts);
            }
            let mut x = x0;
            for atom in line_atoms {
                x += place_atom(
                    pg,
                    atom,
                    x,
                    vy,
                    baseline,
                    doc,
                    fonts,
                    ctx.section,
                    ctx.outer_block,
                    fit,
                );
            }
            vy += crate::line_advance(ls, ratio);
        }
        // Trailing-leading trim — LOCKSTEP with `crate::cell_paragraph_height` (the reserve helper this
        // cell's box height was sized by). Line-spacing leading sits BETWEEN lines, not below a
        // paragraph's LAST line, so the NEXT paragraph (or the cell bottom) must start at the trimmed
        // position. Without this the drawn stack over-advanced by one line's leading PER paragraph: a
        // multi-paragraph cell (자가진단표 r16 = 11 paragraphs) drifted ~1278 HWPUNIT and pushed its final
        // line ("…이사장 귀하") BELOW the cell/frame box, so 귀하 escaped the outer 상자 (issue 024). The
        // reserve already subtracts this leading, so trimming the DRAW makes drawn == reserved and the
        // content sits inside the box. The trimmed span is empty space below the last line's ink → no
        // glyph is clipped. Reserve-only (pagination) is untouched, so page counts stay in lockstep.
        // #596: a paragraph followed by another paragraph keeps the leading — the gap Hangul keeps
        // (see `crate::cell_blocks_height`, which the reserve uses).
        if !crate::keeps_trailing_leading(blocks, bi) {
            if let Some(last) = lines.last() {
                vy -= crate::trailing_leading(last, ratio);
            }
        }
    }
    if hidden_lines + hidden_tables > 0 {
        pg.clipped_cells.push(PlacedClippedCell {
            section: ctx.section,
            block: ctx.outer_block,
            row: cell_row,
            col: cell_col,
            x: cx,
            y: cy,
            w: cw,
            h: ch,
            hidden_lines,
            hidden_tables,
        });
    }
}

// ---- Cell-addressed caret geometry (issue 053) ----------------------------------------------
//
// Read-only re-derivation of `place_cell_content`'s glyph math so a caret can be placed inside a
// TABLE CELL at character precision, in the SAME own-render coordinates the visible SVG was drawn
// from (V4: the caret layer never touches layout — these functions only re-run the identical
// helpers `place_cell_content` used and report positions). This closes the CARET-GAP §5 P1 hole:
// cell text has no NodeId, so the caret is addressed by `(section, block, row, col, para, offset)`
// — the same address space `SetTableCellRuns` commits to.

/// A caret rectangle inside a table cell, in own-render ABSOLUTE page coords (HWPUNIT). `page` is
/// the 0-based page the owning table fragment (the one that draws the cell's text) landed on.
#[derive(Clone, Debug)]
pub struct CellCaretRect {
    pub page: usize,
    pub x: f64,
    pub top: f64,
    pub height: f64,
}

/// A page-space point resolved to a CELL TEXT caret target: the cell address `(section, block,
/// row, col)` (row/col MODEL-GLOBAL, like [`PlacedCell`]), the paragraph ordinal `para`, the char
/// `offset` within it, that paragraph's char count `para_len`, and the caret geometry at the
/// resolved offset. All geometry HWPUNIT (the session facade converts to px).
///
/// ## `para`/`offset` address space — the EDITOR ("\n"-split) space, on purpose
/// `para` counts the cell text's **"\n"-separated segments** in reading order — NOT raw model
/// paragraph blocks. A model cell paragraph can contain a FORCED line break (`'\n'` inside a run,
/// e.g. "라벨\n(Problem)"), and the WHOLE edit lane already treats every `'\n'` as a paragraph
/// boundary: `block_runs` joins cell paragraphs with "\n" runs, and `SetTableCellRuns` splits the
/// committed runs back on every `'\n'`. Addressing the caret in that same space means
/// `global_offset = Σ(para_len_i + 1 for i < para) + offset` over the joined editor text is EXACT —
/// no separator/forced-break ambiguity between what the caret points at and what a commit rewrites.
/// `offset ∈ [0, para_len]` never counts a `'\n'` (it is the boundary itself).
#[derive(Clone, Debug)]
pub struct CellTextHit {
    pub section: usize,
    pub block: usize,
    pub row: usize,
    pub col: usize,
    pub para: usize,
    pub offset: usize,
    pub para_len: usize,
    pub caret: CellCaretRect,
    /// Descending `CellPath` to this cell. Empty for a depth-1 (top-level) hit so existing
    /// consumers keep the flat `(section, block, row, col)` lane (issue #48 A2). Length ≥ 2
    /// addresses a nested leaf; the DTO then omits the flat row/col (R2).
    pub path: Vec<CellAddr>,
}

/// One laid-out cell text line handed to [`walk_cell_lines`]'s callback, in the EDITOR address
/// space (see [`CellTextHit`]): the "\n"-segment ordinal `para` (cell-global), the segment-local
/// char offset of the line's first glyph `line_start`, the segment's char count `para_len`
/// (excluding the `'\n'` separator), the absolute line geometry, and the per-glyph advances +
/// chars for the line (a forced-break line INCLUDES its trailing `'\n'` glyph — callers cap at it).
/// A line never spans two segments: a `'\n'` always ENDS its line (layout_paragraph's forced break).
struct CellLineGeom<'a> {
    para: usize,
    line_start: usize,
    x0: f64,
    top: f64,
    height: f64,
    /// Where a click means this line, top to bottom: its box — but for the empty paragraph that holds a
    /// table, the line that table stands in. Its caret is drawn below the table, over the next line's text
    /// (#698).
    band: (f64, f64),
    advances: &'a [f64],
    chars: &'a [char],
    para_len: usize,
}

/// #645 — the horizontal scale a cell line is drawn at: `1.0`, except a line broken at Hangul's stored
/// breaks ([`LineSeg::from_stored`]) that this engine measures wider than `avail` (its box) is squeezed to
/// the box — never below [`crate::STORED_LINE_SQUEEZE_FLOOR`] (the break itself was refused past that).
/// The painter and the caret walk use the same value, so a caret sits on the squeezed glyphs.
fn stored_line_fit(ls: &LineSeg, avail: f64) -> f64 {
    if ls.from_stored && ls.horz_size > avail && avail > 0.0 {
        (avail / ls.horz_size).max(crate::STORED_LINE_SQUEEZE_FLOOR)
    } else {
        1.0
    }
}

/// Re-drive `place_cell_content`'s EXACT vertical/horizontal accounting over a cell's blocks —
/// same start ([`CellVert`]), same indent/align/slack, same per-glyph advances, same trailing-leading
/// trim — but instead of pushing `PlacedGlyph`s, hand each LINE's geometry to `on_line`. Return
/// `true` from the callback to stop early. Nested tables advance the cursor (walk the LEAF cell
/// separately via its `CellPath` — issue #48).
#[allow(clippy::too_many_arguments)]
fn walk_cell_lines(
    blocks: &[Block],
    cx: f64,
    cy: f64,
    cw: f64,
    ch: f64,
    pad_left: f64,
    pad_right: f64,
    vert: CellVert,
    doc: &SemanticDoc,
    fonts: &dyn FontMetricsProvider,
    on_line: &mut dyn FnMut(&CellLineGeom) -> bool,
) {
    let textw = (cw - pad_left - pad_right).max(1.0);
    let (steps, content_h) = crate::cell_layout_steps(blocks, doc, textw, fonts);
    let base_y = cy + vert.start(ch, content_h);
    let mut vy = base_y;
    let mut seg_base = 0usize; // cell-global ordinal of this model paragraph's FIRST "\n"-segment
    let mut tables_top: Option<f64> = None; // of the tables listed since the last paragraph
    for step in &steps {
        let bi = step.index;
        let b = &blocks[bi];
        let Block::Paragraph(p) = b else {
            let tbl_y = step.anchored_y.map(|y| base_y + y).unwrap_or(vy);
            vy = if step.anchored_y.is_some() {
                vy.max(tbl_y + step.advance)
            } else {
                tbl_y + step.advance
            };
            tables_top.get_or_insert(tbl_y);
            continue;
        };
        let held_top = tables_top.take();
        // #613 — a table's empty host paragraph (`crate::cell_table_host`) draws no line; its caret sits
        // where the next line would start and the cursor moves exactly as `place_cell_content` moves it.
        let host_advance = crate::cell_table_host(blocks, bi).then_some(step.advance);
        let atoms = paragraph_atoms(p, doc, fonts);
        let glyphs: Vec<&GlyphInfo> = atoms
            .iter()
            .filter_map(|atom| match atom {
                ParagraphAtom::Glyph(glyph) => Some(glyph),
                ParagraphAtom::Object { .. } | ParagraphAtom::Shape(_) => None,
            })
            .collect();
        let mut text_prefix = Vec::with_capacity(atoms.len() + 1);
        text_prefix.push(0usize);
        for atom in &atoms {
            let next = text_prefix.last().copied().unwrap_or(0)
                + usize::from(matches!(atom, ParagraphAtom::Glyph(_)));
            text_prefix.push(next);
        }
        // "\n"-segment map (the EDITOR address space — see CellTextHit): positions of the forced
        // breaks split the paragraph into nl_pos.len()+1 segments; a glyph at index i belongs to the
        // segment holding it, with segment-local offset i - seg_start.
        let nl_pos: Vec<usize> = glyphs
            .iter()
            .enumerate()
            .filter(|(_, g)| g.ch == '\n')
            .map(|(i, _)| i)
            .collect();
        let seg_of = |i: usize| nl_pos.partition_point(|&pos| pos < i);
        let seg_start = |s: usize| if s == 0 { 0 } else { nl_pos[s - 1] + 1 };
        let seg_end = |s: usize| nl_pos.get(s).copied().unwrap_or(glyphs.len()); // exclusive of the '\n'
        let align = doc
            .para_shapes
            .get(p.para_shape)
            .map(|s| s.align)
            .unwrap_or_default();
        let ratio = line_spacing_ratio(p, doc);
        let ind = indent_of(p, doc, textw, fonts);
        let lines = layout_paragraph(p, doc, ind.wrap_w, fonts);
        for (li, ls) in lines.iter().enumerate() {
            let line_indent = ind.left + if li == 0 { ind.first_extra } else { 0.0 };
            let avail = ind.wrap_w
                - if li == 0 {
                    ind.first_extra.max(0.0)
                } else {
                    0.0
                };
            let fit = stored_line_fit(ls, avail);
            let slack = (avail - ls.horz_size * fit).max(0.0);
            let x0 = cx
                + pad_left
                + line_indent
                + match align {
                    HorizontalAlign::Right => slack,
                    HorizontalAlign::Center => slack / 2.0,
                    _ => 0.0,
                };
            let start = ls.text_pos as usize;
            let end = lines
                .get(li + 1)
                .map(|n| n.text_pos as usize)
                .unwrap_or(atoms.len())
                .min(atoms.len());
            let text_start = text_prefix[start.min(atoms.len())];
            let mut pending_object_advance = 0.0;
            let mut advances = Vec::new();
            let mut chars = Vec::new();
            for atom in atoms.get(start..end).unwrap_or(&[]) {
                match atom {
                    ParagraphAtom::Object { .. } | ParagraphAtom::Shape(_) => {
                        pending_object_advance += atom.advance(fonts)
                    }
                    ParagraphAtom::Glyph(glyph) => {
                        advances.push(pending_object_advance + atom.advance(fonts) * fit);
                        pending_object_advance = 0.0;
                        chars.push(glyph.ch);
                    }
                }
            }
            let s = seg_of(text_start); // a '\n' ends its line, so lines never straddle segments
            let stop = !p.not_a_line
                && on_line(&CellLineGeom {
                    para: seg_base + s,
                    line_start: text_start - seg_start(s),
                    x0,
                    top: vy,
                    height: ls.vert_size,
                    band: match held_top.filter(|_| host_advance.is_some()) {
                        Some(top) => (top, vy),
                        None => (vy, vy + ls.vert_size),
                    },
                    advances: &advances,
                    chars: &chars,
                    para_len: seg_end(s) - seg_start(s),
                });
            if stop {
                return;
            }
            if host_advance.is_none() {
                vy += crate::line_advance(ls, ratio);
            }
        }
        if !p.not_a_line {
            seg_base += nl_pos.len() + 1;
        }
        if let Some(advance) = host_advance {
            vy += advance;
            continue;
        }
        // Trailing-leading trim — LOCKSTEP with place_cell_content (see its comment).
        if !crate::keeps_trailing_leading(blocks, bi) {
            if let Some(last) = lines.last() {
                vy -= crate::trailing_leading(last, ratio);
            }
        }
    }
}

/// The `(page, PlacedCell)` whose fragment DRAWS the cell's text — the fragment that owns the
/// cell's TOP row (`flush_fragment` draws cell text only there, so a split table's continuation
/// rect never yields a duplicate/false caret).
fn owning_cell_rect(
    placed: &PlacedDoc,
    section: usize,
    block: usize,
    row: usize,
    col: usize,
) -> Option<(usize, PlacedCell)> {
    for (pi, pg) in placed.pages.iter().enumerate() {
        for t in pg
            .tables
            .iter()
            .filter(|t| t.section == section && t.block == block)
        {
            if row < t.first_row || row >= t.last_row {
                continue;
            }
            if let Some(c) = t.cells.iter().find(|c| c.row == row && c.col == col) {
                return Some((pi, c.clone()));
            }
        }
    }
    None
}

/// The ACTIVE model cell at `(row, col)` of the table block at `(section, block)`, resolved through
/// a 1×1 frame wrapper (자가진단표) via `edit_target` — the SAME resolution `block_runs`/
/// `SetTableCellRuns` use, so the caret address space and the commit address space agree.
fn model_cell(
    doc: &SemanticDoc,
    section: usize,
    block: usize,
    row: usize,
    col: usize,
) -> Option<(&Table, &Cell)> {
    let Some(Block::Table(t)) = doc.sections.get(section).and_then(|s| s.blocks.get(block)) else {
        return None;
    };
    let t = t.edit_target();
    let cell = t
        .cells
        .iter()
        .find(|c| c.active && c.row == row && c.col == col)?;
    Some((t, cell))
}

/// Walk a descending `CellPath` to the LEAF table+cell (issue #48). Level 0 unwraps a 1×1 frame
/// wrapper via `edit_target`; deeper levels index the RAW `Block::Table` inside the previous cell
/// (mirrors `place_nested_table` / `hwp_ops::resolve_cell`). Length-1 is the flat 053 lane (A2).
fn model_cell_path<'a>(
    doc: &'a SemanticDoc,
    section: usize,
    path: &[CellAddr],
) -> Option<(&'a Table, &'a Cell)> {
    let (first, rest) = path.split_first()?;
    if rest.is_empty() {
        return model_cell(doc, section, first.block, first.row, first.col);
    }
    let sec = doc.sections.get(section)?;
    let Block::Table(t0) = sec.blocks.get(first.block)? else {
        return None;
    };
    let t0 = t0.edit_target();
    let mut cell = t0
        .cells
        .iter()
        .find(|c| c.active && c.row == first.row && c.col == first.col)?;
    for (i, addr) in rest.iter().enumerate() {
        let Block::Table(nt) = cell.blocks.get(addr.block)? else {
            return None;
        };
        if i + 1 == rest.len() {
            let leaf = nt
                .cells
                .iter()
                .find(|c| c.active && c.row == addr.row && c.col == addr.col)?;
            return Some((nt, leaf));
        }
        cell = nt
            .cells
            .iter()
            .find(|c| c.active && c.row == addr.row && c.col == addr.col)?;
    }
    None
}

/// The `(page, PlacedCell)` that draws the leaf cell of `path` (issue #48). Matches the fragment
/// whose `ancestors` + `self_block` equal the path prefix + last step's block.
fn owning_cell_rect_path(
    placed: &PlacedDoc,
    section: usize,
    path: &[CellAddr],
) -> Option<(usize, PlacedCell)> {
    let last = path.last()?;
    let prefix = &path[..path.len() - 1];
    for (pi, pg) in placed.pages.iter().enumerate() {
        for t in pg.tables.iter().filter(|t| t.section == section) {
            if t.ancestors.as_slice() != prefix || t.self_block != last.block {
                continue;
            }
            if last.row < t.first_row || last.row >= t.last_row {
                continue;
            }
            if let Some(c) = t
                .cells
                .iter()
                .find(|c| c.row == last.row && c.col == last.col)
            {
                return Some((pi, c.clone()));
            }
        }
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn caret_rect_in_cell(
    doc: &SemanticDoc,
    fonts: &dyn FontMetricsProvider,
    page: usize,
    pc: &PlacedCell,
    table: &Table,
    cell: &Cell,
    para: usize,
    offset: usize,
) -> Option<CellCaretRect> {
    let (pad_left, pad_right) = crate::cell_horizontal_padding(table, cell);
    let mut out: Option<CellCaretRect> = None;
    walk_cell_lines(
        &cell.blocks,
        pc.x,
        pc.y,
        pc.w,
        pc.h,
        pad_left,
        pad_right,
        CellVert::of(table, cell),
        doc,
        fonts,
        &mut |lg| {
            if lg.para > para {
                return true; // past the target paragraph — the recorded candidate stands
            }
            if lg.para < para {
                return false;
            }
            let o = offset.min(lg.para_len); // past-end clamps to the paragraph end (CaretRect contract)
            if o < lg.line_start {
                return false; // resolved on an earlier line already
            }
            // Chars of THIS line within the segment (a forced-break line's trailing '\n' is the
            // separator itself — offset o == para_len sits BEFORE it, i.e. at most count-1 advances in).
            let n = (o - lg.line_start).min(lg.advances.len());
            // LAST line with `line_start <= o` wins: an offset on a wrap boundary belongs to the
            // FOLLOWING line's start (typing continues there) — the loop's later overwrite does that.
            if o <= lg.line_start + lg.advances.len() {
                let x = lg.x0 + lg.advances[..n].iter().sum::<f64>();
                out = Some(CellCaretRect {
                    page,
                    x,
                    top: lg.top,
                    height: lg.height,
                });
            }
            false
        },
    );
    out
}

/// Cell-addressed caret rect (issue 053): the caret geometry at char `offset` of the `para`-th
/// paragraph of cell `(row, col)` of the table at `(section, block)` — own-render ABSOLUTE page
/// HWPUNIT, on the page the owning fragment landed on. A past-end `offset` CLAMPS to the paragraph
/// end and returns a rect (never `None` for it — the same contract as the NodeId `CaretRect`).
/// `None` when the address doesn't resolve (no such table/cell/paragraph, or the cell isn't placed).
#[allow(clippy::too_many_arguments)]
pub fn cell_caret_rect(
    doc: &SemanticDoc,
    placed: &PlacedDoc,
    fonts: &dyn FontMetricsProvider,
    section: usize,
    block: usize,
    row: usize,
    col: usize,
    para: usize,
    offset: usize,
) -> Option<CellCaretRect> {
    let (page, pc) = owning_cell_rect(placed, section, block, row, col)?;
    let (table, cell) = model_cell(doc, section, block, row, col)?;
    caret_rect_in_cell(doc, fonts, page, &pc, table, cell, para, offset)
}

/// Path-addressed twin of [`cell_caret_rect`] (issue #48). A length-1 path is the flat 053
/// lane (A2 — do not reimplement depth-1 here). Length ≥ 2 walks the nested leaf.
pub fn cell_caret_rect_path(
    doc: &SemanticDoc,
    placed: &PlacedDoc,
    fonts: &dyn FontMetricsProvider,
    section: usize,
    path: &[CellAddr],
    para: usize,
    offset: usize,
) -> Option<CellCaretRect> {
    if path.len() <= 1 {
        let step = path.first()?;
        return cell_caret_rect(
            doc, placed, fonts, section, step.block, step.row, step.col, para, offset,
        );
    }
    let (page, pc) = owning_cell_rect_path(placed, section, path)?;
    let (table, cell) = model_cell_path(doc, section, path)?;
    caret_rect_in_cell(doc, fonts, page, &pc, table, cell, para, offset)
}

// ---- Cell fit / overflow signal (#347 / #613) -----------------------------------------------
//
// Reports, per cell, how much text fits in the placed box and whether content overflows an
// exact-height row ([`crate::exact_fixed_row_heights`]: `.hwp` tables with stored line extents or
// `fixed_row_heights` tables whose row heights were explicitly edited). HWPX `<hp:tbl noAdjust="1">`
// tables without stored lines treat declared heights as a floor (#613, matching Hancom PDF), so
// their rows grow to fit and report `fixed: false, overflow: false`. Everything below re-runs the
// SAME helpers the placer and the pagination reserve use (`crate::cell_block_advance`,
// `layout_cell_paragraph`, `CELL_PAD`), so the numbers agree with what is drawn.

/// One table cell's fit report, in HWPUNIT (the session layer converts to px). See [`table_cell_fits`].
#[derive(Clone, Debug, PartialEq)]
pub struct CellFit {
    pub row: usize,
    pub col: usize,
    pub row_span: usize,
    pub col_span: usize,
    /// 0-based page of the fragment that draws this cell's text (its top row).
    pub page: usize,
    /// Drawn cell box (the owning fragment's rect).
    pub width: f64,
    pub height: f64,
    /// Box width minus the cell's horizontal inner margins — the wrap width of its text.
    pub text_width: f64,
    /// Height the content may use: `height − CELL_PAD` (the vertical inset an auto-fit row adds on
    /// top of its content). `content_height > available_height` ⇔ an auto-fit row would have grown.
    pub available_height: f64,
    /// Laid-out height of the current content at `text_width` (paragraphs + nested tables).
    pub content_height: f64,
    /// Laid-out lines of the current content (paragraphs only).
    pub lines: usize,
    /// One line's advance (line box × line spacing) in the cell's first-paragraph style.
    pub line_advance: f64,
    /// Lines of that style that fit in `available_height` (one paragraph; its 위/아래 간격 counted once).
    pub line_capacity: usize,
    /// Full-width (한글) characters per line in that style at `text_width` — measured by the real
    /// line breaker, so 장평/자간/들여쓰기 are included.
    pub chars_per_line: usize,
    /// Whether this table clamps its rows to exact heights ([`crate::exact_fixed_row_heights`]:
    /// `.hwp` tables with stored line extents, or `fixed_row_heights` tables whose row heights
    /// were explicitly edited via `SetTableRowHeights`). HWPX `<hp:tbl noAdjust="1">` tables
    /// without stored lines use declared heights as a floor (#613, matching Hancom PDF), so their
    /// rows grow on overflow and report `fixed: false`.
    pub fixed: bool,
    /// On an exact-height (`fixed: true`) table: `content_height > available_height` — this text is
    /// (partly) not drawn by our render. On a declared-floor table (`crate::declared_floor_rows`,
    /// HWPX `noAdjust="1"` without stored lines): [`cell_hides_ink`] at the placed box — a painting
    /// line, object or nested table would reach past it. Such rows grow, so this is normally `false`
    /// after layout even when blank lines or spacing overflow. On other tables (rows grow with their
    /// content) it is `content_height > available_height`, true only in a row-spanning cell whose rows
    /// are pinned elsewhere.
    pub overflow: bool,
}

/// Per-cell fit report for the top-level table at `(section, block)` (resolved through a 1×1 frame
/// wrapper via `edit_target`, the same address space as `SetTableCellRuns`), for every active cell
/// that was placed. `None` when the block is not a table or the table was not placed.
pub fn table_cell_fits(
    doc: &SemanticDoc,
    placed: &PlacedDoc,
    fonts: &dyn FontMetricsProvider,
    section: usize,
    block: usize,
) -> Option<Vec<CellFit>> {
    let Some(Block::Table(outer)) = doc.sections.get(section).and_then(|s| s.blocks.get(block))
    else {
        return None;
    };
    let t = outer.edit_target();
    let mut out = Vec::new();
    for c in t.cells.iter().filter(|c| c.active) {
        // The fragment that owns the cell's TOP row draws its text (flush_fragment's rule).
        let Some((page, pc)) = placed.pages.iter().enumerate().find_map(|(pi, pg)| {
            pg.tables
                .iter()
                .filter(|pt| {
                    pt.section == section
                        && pt.block == block
                        && pt.ancestors.is_empty()
                        && (pt.first_row..pt.last_row).contains(&c.row)
                })
                .find_map(|pt| pt.cells.iter().find(|x| x.row == c.row && x.col == c.col))
                .map(|x| (pi, x.clone()))
        }) else {
            continue;
        };
        let (pad_left, pad_right) = crate::cell_horizontal_padding(t, c);
        let text_width = (pc.w - pad_left - pad_right).max(1.0);
        let content_height = crate::cell_blocks_height(&c.blocks, doc, text_width, fonts);
        let lines = c
            .blocks
            .iter()
            .map(|b| match b {
                Block::Paragraph(p) => {
                    crate::layout_cell_paragraph(p, doc, text_width, fonts).len()
                }
                Block::Table(_) => 0,
            })
            .sum();
        let available_height = (pc.h - crate::CELL_PAD).max(0.0);
        let (line_advance, line_capacity, chars_per_line) =
            style_probe(c, doc, text_width, available_height, fonts);
        out.push(CellFit {
            row: c.row,
            col: c.col,
            row_span: c.row_span.max(1),
            col_span: c.col_span.max(1),
            page,
            width: pc.w,
            height: pc.h,
            text_width,
            available_height,
            content_height,
            lines,
            line_advance,
            line_capacity,
            chars_per_line,
            fixed: crate::exact_fixed_row_heights(t),
            // #613: a declared-floor row grows exactly where ink would be dropped, so its overflow is the
            // placer's clip test at the placed box, not the padded content height.
            overflow: if crate::declared_floor_rows(t) {
                cell_hides_ink(&c.blocks, doc, text_width, fonts, pc.h, CellVert::of(t, c))
            } else {
                content_height > available_height + 0.5
            },
        });
    }
    (!out.is_empty()).then_some(out)
}

/// `(line_advance, line_capacity, chars_per_line)` for text written in the cell's FIRST paragraph
/// style (its paraPr + first run's charPr) — lay out a long run of '가' with the real breaker.
fn style_probe(
    c: &Cell,
    doc: &SemanticDoc,
    text_width: f64,
    available: f64,
    fonts: &dyn FontMetricsProvider,
) -> (f64, usize, usize) {
    const PROBE: usize = 400;
    let base = c
        .blocks
        .iter()
        .find_map(|b| match b {
            Block::Paragraph(p) => Some(p.clone()),
            Block::Table(_) => None,
        })
        .unwrap_or_default();
    let first = base.runs.first();
    let mut probe = base.clone();
    // #645 — the probe's text is not the paragraph's: its stored line breaks do not apply.
    probe.stored_lines.clear();
    probe.runs = vec![Run {
        char_shape: first.map(|r| r.char_shape).unwrap_or(0),
        char_ref: first.and_then(|r| r.char_ref.clone()),
        content: vec![Inline::Text("가".repeat(PROBE))],
    }];
    let lines = crate::layout_cell_paragraph(&probe, doc, text_width, fonts);
    let Some(l0) = lines.first() else {
        return (0.0, 0, 0);
    };
    let ratio = crate::line_spacing_ratio(&probe, doc);
    let advance = crate::line_advance(l0, ratio);
    let ps = doc.para_shapes.get(probe.para_shape);
    let space = ps.map(|s| s.space_before).unwrap_or(0).max(0) as f64
        + ps.map(|s| s.space_after).unwrap_or(0).max(0) as f64;
    // n lines occupy (n−1)·advance + vert_size (trailing leading trimmed, like the reserve).
    let room = available - space - l0.vert_size;
    let capacity = if room < -0.5 || advance <= 0.0 {
        0
    } else {
        ((room.max(0.0) + 0.5) / advance).floor() as usize + 1
    };
    let per_line = lines.get(1).map(|l| l.text_pos as usize).unwrap_or(PROBE);
    (advance, capacity, per_line)
}

/// Per-page vertical usage of the BODY area, in HWPUNIT (see [`page_usage`]).
#[derive(Clone, Debug, PartialEq)]
pub struct PageUsage {
    pub page: usize,
    /// Body area height: page height − top − bottom margins.
    pub body_height: f64,
    /// From the body top to the lowest placed block band on the page (0 for a page with no block).
    pub used_height: f64,
}

/// How full each page's body is — the lowest top-level block band per page (a table fragment's
/// band covers its rows; a paragraph band its lines). Header/footer/page-number decorations are
/// not blocks and are not counted.
pub fn page_usage(placed: &PlacedDoc) -> Vec<PageUsage> {
    placed
        .pages
        .iter()
        .enumerate()
        .map(|(i, pg)| {
            let body_height = (pg.height - pg.margin_top - pg.margin_bottom).max(0.0);
            let bottom = pg
                .blocks
                .iter()
                .map(|b| b.y + b.h)
                .fold(f64::NEG_INFINITY, f64::max);
            let used_height = if bottom.is_finite() {
                (bottom - pg.margin_top).max(0.0)
            } else {
                0.0
            };
            PageUsage {
                page: i,
                body_height,
                used_height,
            }
        })
        .collect()
}

/// Cell-addressed hit test (issue 053): resolve a page-space point (HWPUNIT) to the CELL TEXT caret
/// target under it — the inverse of [`cell_caret_rect`]. Picks the topmost table fragment containing
/// the point, the cell within it, then the vertically NEAREST text line and the char boundary
/// nearest to `x` (a click in the padding still carets the closest position — 근접 스냅, mirroring
/// `block_at`'s nearest-band rule). `None` off any table cell, on a continuation fragment of a
/// row-spanning cell (its text lives on the owning page), or when the cell has no paragraph.
/// Smallest-area table fragment containing `(x, y)` (issue #48 A1). Nested tables sit inside
/// their parent so min-area == innermost; a same-area tie prefers the deeper path, then the
/// later (painted-on-top) fragment.
fn table_at_min_area(pg: &PlacedPage, x: f64, y: f64) -> Option<&PlacedTable> {
    pg.tables
        .iter()
        .enumerate()
        .filter(|(_, t)| x >= t.x && x <= t.x + t.w && y >= t.y && y <= t.y + t.h)
        .min_by(|(ia, a), (ib, b)| {
            (a.w * a.h)
                .total_cmp(&(b.w * b.h))
                .then_with(|| b.ancestors.len().cmp(&a.ancestors.len()))
                .then_with(|| ib.cmp(ia))
        })
        .map(|(_, t)| t)
}

pub fn cell_text_hit(
    doc: &SemanticDoc,
    placed: &PlacedDoc,
    fonts: &dyn FontMetricsProvider,
    page: usize,
    x: f64,
    y: f64,
) -> Option<CellTextHit> {
    let pg = placed.pages.get(page)?;
    let t = table_at_min_area(pg, x, y)?;
    let pc = t.cell_at(x, y)?;
    if pc.row < t.first_row {
        return None; // continuation fragment — the text (and its caret) lives on the owning page
    }
    let path = t.leaf_path(pc.row, pc.col);
    let (section, block) = (t.section, t.block);
    let (table, cell) = if path.len() > 1 {
        model_cell_path(doc, section, &path)?
    } else {
        model_cell(doc, section, block, pc.row, pc.col)?
    };
    let (pad_left, pad_right) = crate::cell_horizontal_padding(table, cell);
    let (row, col, cx, cy, cw, chh) = (pc.row, pc.col, pc.x, pc.y, pc.w, pc.h);
    let hit_path = if path.len() > 1 { path } else { Vec::new() };
    let mut best: Option<((f64, f64), CellTextHit)> = None;
    walk_cell_lines(
        &cell.blocks,
        cx,
        cy,
        cw,
        chh,
        pad_left,
        pad_right,
        CellVert::of(table, cell),
        doc,
        fonts,
        &mut |lg| {
            // Vertical distance from the click to this line's band (0 inside it) — nearest line wins,
            // first (upper) line on a tie. Inside two bands (line spacing under 100 %) the nearer middle does.
            let (top, bottom) = lg.band;
            let vd = (
                (top - y).max(y - bottom).max(0.0),
                if y >= top && y <= bottom {
                    (y - (top + bottom) / 2.0).abs()
                } else {
                    0.0
                },
            );
            if best.as_ref().map(|(d, _)| vd < *d).unwrap_or(true) {
                // Nearest char boundary: advance while the click is past the glyph's midpoint. A forced
                // line break ('\n') caps the walk — the caret never lands PAST it (that position IS the
                // segment end; the next segment starts on the next line).
                let mut cxp = lg.x0;
                let mut off = lg.line_start;
                for (i, &a) in lg.advances.iter().enumerate() {
                    if lg.chars[i] == '\n' {
                        break;
                    }
                    if x > cxp + a / 2.0 {
                        cxp += a;
                        off += 1;
                    } else {
                        break;
                    }
                }
                best = Some((
                    vd,
                    CellTextHit {
                        section,
                        block,
                        row,
                        col,
                        para: lg.para,
                        offset: off,
                        para_len: lg.para_len,
                        caret: CellCaretRect {
                            page,
                            x: cxp,
                            top: lg.top,
                            height: lg.height,
                        },
                        path: hit_path.clone(),
                    },
                ));
            }
            false
        },
    );
    best.map(|(_, h)| h)
}

/// Per-column LEFT offsets (len `cols + 1`, last = full width) from `col_widths` or an equal split.
pub fn column_offsets(t: &Table, avail_w: f64) -> Vec<f64> {
    let mut xs = vec![0.0f64; t.cols + 1];
    if t.col_widths.len() == t.cols && t.col_widths.iter().all(|&w| w > 0) {
        let total: f64 = t.col_widths.iter().map(|&w| w as f64).sum();
        let scale = if total > 0.0 { avail_w / total } else { 1.0 };
        for i in 0..t.cols {
            xs[i + 1] = xs[i] + t.col_widths[i] as f64 * scale;
        }
    } else {
        let cw = avail_w / t.cols as f64;
        for (i, x) in xs.iter_mut().enumerate() {
            *x = cw * i as f64;
        }
    }
    xs
}

/// 셀별 `(x, 폭)` (표 좌상단 기준, 그려지는 단위) — **저장된 셀 실폭**(`Cell::width`)으로 행마다
/// 따로 눕힌다. 반환은 `t.cells` 와 인덱스 정렬. 한 셀이라도 실폭이 없으면 `None` 을 돌려주고
/// 호출자는 열 격자([`column_offsets`])로 되돌아간다.
///
/// 왜(이슈 074): 한글 표의 열 경계는 **행마다 다를 수 있다**. benchmark1 의 24×13 표는 13열 격자로
/// 환산하면 어떤 셀이 실폭 12528 → 6606(절반)으로, 다른 셀은 6373 → 13212(두 배)로 어긋난다.
/// 폭이 절반이면 셀 글이 두 배로 줄바꿈되고 행이 부풀어(+4285 HWPUNIT = 한 문단이 다음 쪽으로
/// 밀리고, 그 다음 쪽 나누기 때문에 한 쪽이 통째로 버려졌다) 쪽수가 늘어난다.
///
/// 축척: 표 실폭(행별 합의 최대) → `avail_w`. `column_offsets` 와 같은 규칙이라 표 전체 폭은 동일.
///
/// ⚠️ **사용자가 열 너비를 편집했으면(`Table::geometry_edited`) 쓰지 않는다.** 그때는 op 이 갱신한
/// `col_widths` 가 진실이고, 파싱 당시의 셀 실폭은 낡은 값이다 — 이걸 계속 쓰면 열 경계 드래그가
/// 화면에 **전혀 반영되지 않는다**(036/031 e2e: 드래그 후 apply-verify 가 "경계가 안 움직였다"로
/// 판정 → 성공 토스트가 안 뜬다). 편집 전에는 두 값이 같은 표를 가리키므로 이 분기는 무해하다.
pub(crate) fn cell_boxes(t: &Table, avail_w: f64) -> Option<Vec<(f64, f64)>> {
    if t.rows == 0 || t.cells.is_empty() || t.geometry_edited {
        return None;
    }
    if t.cells
        .iter()
        .any(|c| c.active && c.width.unwrap_or(0) <= 0)
    {
        return None; // 실폭을 모르는 셀이 하나라도 있으면 격자 근사로
    }
    // 행 r 을 덮는 활성 셀(위 행에서 세로 병합돼 내려온 셀 포함)을 열 순으로 — 한 번만 버킷팅해
    // 두고 재사용한다(행마다 전 셀을 훑으면 큰 표에서 O(행×셀)이 된다).
    let mut covering: Vec<Vec<usize>> = vec![Vec::new(); t.rows];
    for (i, c) in t.cells.iter().enumerate() {
        if !c.active || c.row >= t.rows {
            continue;
        }
        let end = (c.row + c.row_span.max(1)).min(t.rows);
        for row in covering.iter_mut().take(end).skip(c.row) {
            row.push(i);
        }
    }
    for row in &mut covering {
        row.sort_by_key(|&i| t.cells[i].col);
    }
    // 표 실폭 = 행별 덮개 폭 합의 최대(행마다 열 경계가 달라도 표 전체 폭은 같다).
    let width_of = |i: usize| t.cells[i].width.unwrap_or(0) as f64;
    let total = covering
        .iter()
        .map(|row| row.iter().copied().map(width_of).sum::<f64>())
        .fold(0.0f64, f64::max);
    if total <= 0.0 {
        return None;
    }
    let scale = avail_w / total;
    let mut out = vec![(0.0f64, 0.0f64); t.cells.len()];
    for (r, row) in covering.iter().enumerate() {
        let mut x = 0.0f64;
        for &i in row {
            let w = width_of(i) * scale;
            // 세로 병합 셀은 시작 행에서 정한 상자를 유지한다(아래 행에서 다시 쓰지 않음).
            if t.cells[i].row == r {
                out[i] = (x, w);
            }
            x += w;
        }
    }
    Some(out)
}

/// 셀 i 의 `(x, 폭)` — 저장 실폭 상자가 있으면 그것을, 없으면 열 격자 근사를.
pub(crate) fn cell_box_at(
    t: &Table,
    boxes: &Option<Vec<(f64, f64)>>,
    xs: &[f64],
    i: usize,
) -> (f64, f64) {
    if let Some(b) = boxes {
        let (x, w) = b[i];
        if w > 0.0 {
            return (x, w);
        }
    }
    let c = &t.cells[i];
    let col = c.col.min(t.cols.saturating_sub(1));
    let col_end = (c.col + c.col_span.max(1)).min(t.cols);
    let x = xs[col];
    ((x), (xs[col_end] - x).max(1.0))
}

/// Per-row heights — **[`crate::table_row_heights`] 자체를 부른다**. 예전엔 같은 식을 여기에 한 벌
/// 더 두었는데(표기만 다른 쌍둥이), 한쪽만 고치면 예약과 그리기가 어긋나 LOCKSTEP 이 깨진다.
/// 이제 계산은 한 곳뿐이다(이슈 074).
fn row_heights(
    t: &Table,
    avail_w: f64,
    doc: &SemanticDoc,
    fonts: &dyn FontMetricsProvider,
) -> Vec<f64> {
    crate::table_row_heights(t, avail_w, doc, fonts)
}

/// Cumulative row TOPS relative to the table's top edge, length `rows + 1` — the row twin of
/// [`column_offsets`]. `row_offsets[r]` is the y of row r's top edge; `row_offsets[rows]` is the
/// table's content height. Needs `doc`/`fonts` because row heights are content-measured (unlike the
/// explicit column widths). Powers the `table_row_boundaries` resize-handle geometry.
pub fn row_offsets(
    t: &Table,
    avail_w: f64,
    doc: &SemanticDoc,
    fonts: &dyn FontMetricsProvider,
) -> Vec<f64> {
    let row_h = row_heights(t, avail_w, doc, fonts);
    let mut tops = vec![0.0f64; t.rows + 1];
    for r in 0..t.rows {
        tops[r + 1] = tops[r] + row_h[r];
    }
    tops
}

/// Flat (char, size, color, underline) over a paragraph's text runs — the SAME enumeration order
/// `layout_paragraph` breaks on, so a line's `text_pos` indexes straight into this slice.
#[derive(Clone)]
struct GlyphInfo {
    ch: char,
    size: f64,
    color: Color,
    underline: bool,
    strikeout: bool,
    /// Visible text background (글자 음영, A-1) — [`CharShape::highlight`].
    shade: Option<Color>,
    bold: bool,
    italic: bool,
    /// Requested font family (CharShape.font_family) — display only (the SVG/text font-family); advances
    /// still use the default metrics, so a font change re-DISPLAYS without reflowing.
    font: Option<String>,
    /// Exact metric selection key. This is resolved once with the same family substitution as the
    /// display face, keeping the line breaker and positioned glyph advances in lockstep.
    metric_font: FontKey,
    spacing: crate::GlyphSpacing,
    /// Old-hangul jamo cluster to draw instead of `ch` (issue 062-2), else `None`. See [`PlacedGlyph::cluster`].
    cluster: Option<String>,
}

#[derive(Clone)]
enum ParagraphAtom<'a> {
    Glyph(GlyphInfo),
    Object {
        width: f64,
        height: f64,
        bin_ref: String,
        svg: Option<String>,
        treat_as_char: bool,
    },
    /// #542 — a 글자처럼 취급 도형 (only those get an atom — see `layout_paragraph`).
    Shape(&'a ShapeRef),
}

impl ParagraphAtom<'_> {
    /// Whether [`place_atom`] puts ink for this atom: a visible glyph (not a space, tab, or line break),
    /// an object, or a drawn 도형 (`rect`).
    fn paints(&self) -> bool {
        match self {
            // A blank with an underline, a strikeout or a text shade still paints (a signature line) — only a line
            // break draws nothing (#613 review).
            Self::Glyph(glyph) => {
                glyph.ch != '\n'
                    && (glyph_paints(glyph.ch)
                        || glyph.underline
                        || glyph.strikeout
                        || glyph.shade.is_some())
            }
            Self::Object { .. } => true,
            Self::Shape(shape) => shape.kind == ShapeKind::Rect,
        }
    }

    fn advance(&self, fonts: &dyn FontMetricsProvider) -> f64 {
        match self {
            Self::Glyph(glyph) => glyph.spacing.advance(
                fonts.advance_width(&glyph.metric_font, glyph.ch, glyph.size as i32),
                glyph.size,
            ),
            Self::Object {
                width,
                treat_as_char,
                ..
            } => {
                if *treat_as_char {
                    *width
                } else {
                    0.0
                }
            }
            Self::Shape(shape) => crate::shape_box(shape).0,
        }
    }
}

/// Spaces, tabs, and line breaks advance the pen but place no glyph.
fn glyph_paints(ch: char) -> bool {
    !matches!(ch, ' ' | '\t' | '\n')
}

/// #638 — the drawing-only origin offset ([`PlacedGlyph::ink_dx`]) that keeps the ink of a full-width glyph
/// inside a layout slot the measured table narrowed below 1 EM (`【` `】` `「`, [`crate::advance_table`]).
/// A 명조 substitute draws `【` with its ink in the right half of a ~1 EM advance (ink x ≈ 0.57–0.90 EM), so
/// in the 0.508 EM slot the ink would land on the next glyph.
///
/// The ink must end within `min(advance, table × 장평) × fit` of the slot start. The measured ink
/// bounds are scaled by the same `장평 × fit` that [`PlacedGlyph::scale_x`] applies to the outline; otherwise
/// a narrowed glyph would be pulled as though its ink were still 100% wide. A negative 자간 cuts the boundary
/// back because the next glyph starts there. A positive 자간 is the empty gap after the glyph, so the ink
/// does not move into it. This boundary is a no-overlap rule, not a Hancom measurement: Hancom's own PDFs in
/// the baseline set carry these brackets only at 장평 100% · 자간 0%. The origin moves left just far enough
/// that the scaled ink's right edge meets the boundary, and never past the point where its left edge crosses
/// the slot start. The gate is the TABLE width without 장평, so a compressed run of ordinary 1 EM glyphs is
/// never pulled. A glyph whose ink already fits (`】` ink on the left, 고딕 faces) gets 0, as does anything
/// the provider cannot measure. Layout, carets, hit-testing, selection, underlines and shading never read
/// this — `PlacedGlyph.x` stays the advance box's left edge.
fn ink_pull_dx(glyph: &GlyphInfo, fonts: &dyn FontMetricsProvider, fit: f64) -> f64 {
    if !glyph.metric_font.substituted || !crate::is_full_width(glyph.ch) {
        return 0.0;
    }
    let size_i32 = glyph.size as i32;
    let table = fonts.advance_width(&glyph.metric_font, glyph.ch, size_i32);
    if !(table.is_finite() && table > 0.0 && table < glyph.size * 0.999) {
        return 0.0;
    }
    let outline_scale = glyph.spacing.ratio * fit;
    let bound = glyph
        .spacing
        .advance(table, glyph.size)
        .min(table * glyph.spacing.ratio)
        * fit;
    if !(outline_scale.is_finite() && outline_scale > 0.0 && bound.is_finite() && bound > 0.0) {
        return 0.0;
    }
    let Some((left, right)) = fonts.drawn_ink_x(
        &glyph.metric_font,
        glyph.font.as_deref(),
        glyph.ch,
        size_i32,
    ) else {
        return 0.0;
    };
    let left = left * outline_scale;
    let right = right * outline_scale;
    if !(left.is_finite() && right.is_finite()) || right <= bound {
        return 0.0;
    }
    (bound - right).max(-left).min(0.0)
}

/// #667: the PDF origins can be closer together than the bundled Hangul ink is wide.
/// Preserve normal side bearings until the ink itself exceeds the slot, then
/// cap the right edge at the next origin. A cluster's proxy cannot measure its ink.
fn hangul_ink_scale(
    glyph: &GlyphInfo,
    fonts: &dyn FontMetricsProvider,
    advance: f64,
    scale: f64,
) -> f64 {
    if !glyph.spacing.compressed()
        || !glyph.metric_font.substituted
        || glyph.cluster.is_some()
        || !matches!(glyph.ch, '가'..='힣')
        || advance <= 0.0
    {
        return scale;
    }
    match fonts.drawn_ink_x(
        &glyph.metric_font,
        glyph.font.as_deref(),
        glyph.ch,
        glyph.size as i32,
    ) {
        Some((left, right)) if right.is_finite() && (right - left.max(0.0)) * scale > advance => {
            advance / right
        }
        _ => scale,
    }
}

/// Minimum horizontal compression factor for a wider substituted glyph (#618).
const GLYPH_SCALE_X_FLOOR: f64 = 0.70;

#[allow(clippy::too_many_arguments)]
/// `fit` (#645): the horizontal scale of the line — `1.0` except on a stored cell line wider than its box
/// ([`stored_line_fit`]), whose glyphs advance and draw squeezed by it.
fn place_atom(
    page: &mut PlacedPage,
    atom: &ParagraphAtom,
    x: f64,
    line_top: f64,
    baseline: f64,
    doc: &SemanticDoc,
    fonts: &dyn FontMetricsProvider,
    section: usize,
    block: usize,
    fit: f64,
) -> f64 {
    match atom {
        ParagraphAtom::Glyph(glyph) => {
            let advance = atom.advance(fonts) * fit;
            if let Some(shade) = glyph.shade.filter(|_| glyph.ch != '\n') {
                push_text_shade(page, x, advance, baseline, glyph.size, shade);
            }
            if glyph.underline && glyph.ch != '\n' {
                let y = baseline + UNDERLINE_OFFSET_EM * glyph.size;
                push_text_rule(page, x, advance, y, glyph.size, glyph.color);
            }
            if glyph.strikeout && glyph.ch != '\n' {
                let y = baseline - STRIKEOUT_OFFSET_EM * glyph.size;
                push_text_rule(page, x, advance, y, glyph.size, glyph.color);
            }
            if glyph_paints(glyph.ch) {
                let (scale_x, floor_hit) =
                    if glyph.metric_font.substituted && !crate::is_full_width(glyph.ch) {
                        let size_i32 = glyph.size as i32;
                        let slot = fonts.advance_width(&glyph.metric_font, glyph.ch, size_i32);
                        match fonts.drawn_advance(
                            &glyph.metric_font,
                            glyph.font.as_deref(),
                            glyph.ch,
                            size_i32,
                        ) {
                            Some(real)
                                if slot > 0.0
                                    && real > slot
                                    && real.is_finite()
                                    && slot.is_finite() =>
                            {
                                let raw = slot / real;
                                if (1.0 - raw) <= 1e-9 {
                                    (1.0, false)
                                } else if raw < GLYPH_SCALE_X_FLOOR {
                                    (GLYPH_SCALE_X_FLOOR, true)
                                } else {
                                    (raw, false)
                                }
                            }
                            _ => (1.0, false),
                        }
                    } else {
                        (1.0, false)
                    };
                if floor_hit {
                    page.glyph_scale_floor_hits += 1;
                }
                page.glyphs.push(PlacedGlyph {
                    x,
                    baseline,
                    ch: glyph.ch,
                    size: glyph.size,
                    color: glyph.color,
                    underline: glyph.underline,
                    bold: glyph.bold,
                    italic: glyph.italic,
                    font: glyph.font.clone(),
                    cluster: glyph.cluster.clone(),
                    origin: PlacedGlyphOrigin::SourceText,
                    scale_x: hangul_ink_scale(
                        glyph,
                        fonts,
                        advance,
                        scale_x * glyph.spacing.ratio * fit,
                    ),
                    ink_dx: ink_pull_dx(glyph, fonts, fit),
                });
            }
            advance
        }
        ParagraphAtom::Object {
            width,
            height,
            bin_ref,
            svg,
            ..
        } => {
            page.images.push(PlacedImage {
                x,
                y: line_top,
                w: *width,
                h: *height,
                bin_ref: bin_ref.clone(),
                svg: svg.clone(),
                is_background: false,
                section,
                block,
            });
            atom.advance(fonts)
        }
        ParagraphAtom::Shape(shape) => {
            place_shape(page, shape, x, line_top, doc, fonts, section, block);
            atom.advance(fonts)
        }
    }
}

/// Draw a 글자처럼 취급 도형 in its line slot at `(x, line_top)` (#542 PR-2). What [`draw_shape`] cannot draw keeps
/// its line space, and the page records it (`text-box` notice) instead of dropping it silently.
#[allow(clippy::too_many_arguments)]
fn place_shape(
    pg: &mut PlacedPage,
    shape: &ShapeRef,
    x: f64,
    line_top: f64,
    doc: &SemanticDoc,
    fonts: &dyn FontMetricsProvider,
    section: usize,
    block: usize,
) {
    // ⚠️ Unconfirmed, like `crate::shape_box`: no public sample has a non-zero outer margin here.
    let [left, _, top, _] = shape.out_margin.map(|m| m.max(0) as f64);
    draw_shape(
        pg,
        shape,
        x + left,
        line_top + top,
        doc,
        fonts,
        section,
        block,
    );
}

/// Draw a 도형 with its box's top-left at `(bx, by)`: a `rect`, or the `rect` members of a group in their order. Other
/// kinds and turned members are not drawn yet; the page records them.
#[allow(clippy::too_many_arguments)]
fn draw_shape(
    pg: &mut PlacedPage,
    shape: &ShapeRef,
    bx: f64,
    by: f64,
    doc: &SemanticDoc,
    fonts: &dyn FontMetricsProvider,
    section: usize,
    block: usize,
) {
    let own = [0, 0, shape.width, shape.height];
    let (parts, reason) = match shape.kind {
        ShapeKind::Rect => (vec![(shape, Some(own))], UndrawnShape::Shape),
        ShapeKind::Container => {
            let members = shape.members().into_iter();
            (
                members.map(|m| (m, m.group_box)).collect(),
                UndrawnShape::Group,
            )
        }
        ShapeKind::Other(_) => (Vec::new(), UndrawnShape::Shape),
    };
    let mut all = !parts.is_empty();
    for (part, at) in parts {
        match at {
            Some([x, y, w, h]) if part.kind == ShapeKind::Rect => {
                let at = [bx + x as f64, by + y as f64, w as f64, h as f64];
                draw_rect(pg, part, at, doc, fonts, section, block);
            }
            _ => all = false,
        }
    }
    if !all {
        pg.undrawn_shapes.push(PlacedUndrawnShape {
            section,
            block,
            reason,
        });
    }
}

/// Draw a `rect` in the box `(x, y, w, h)`: its fill, outline and 글상자 body.
#[allow(clippy::too_many_arguments)]
fn draw_rect(
    pg: &mut PlacedPage,
    shape: &ShapeRef,
    [bx, by, bw, bh]: [f64; 4],
    doc: &SemanticDoc,
    fonts: &dyn FontMetricsProvider,
    section: usize,
    block: usize,
) {
    let (bw, bh) = (bw.max(0.0), bh.max(0.0));
    if let Some(fill) = shape.fill {
        pg.rects.push(PlacedRect {
            x: bx,
            y: by,
            w: bw,
            h: bh,
            fill: Some(fill),
        });
    }
    if let Some(color) = shape.line_color {
        // `<hp:lineShape width>` is HWPUNIT; a stroke is device px (75 HWPUNIT = 1px at 96 dpi).
        let edge = CellEdge {
            color,
            style: shape.line_style,
            width_px: shape.line_width.max(0) as f64 / 75.0,
        };
        push_cell_edges(pg, &[Some(edge); 4], bx, by, bw, bh);
    }
    if let Some(text_box) = &shape.text_box {
        place_text_box(pg, text_box, bx, by, bw, bh, doc, fonts, section, block);
    }
}

/// Lay a 글상자 body into its shape's box `(bx, by, bw, bh)` minus the text margins, aligned by its
/// `vertAlign` (TOP / CENTER / BOTTOM). The body is drawn the way a table cell's is
/// ([`place_cell_content`]) but never clipped — a clip would report it as cell text. A body holding a
/// table is not drawn (a nested table's provenance points at a table block) and the page says so.
#[allow(clippy::too_many_arguments)]
fn place_text_box(
    pg: &mut PlacedPage,
    text_box: &TextBox,
    bx: f64,
    by: f64,
    bw: f64,
    bh: f64,
    doc: &SemanticDoc,
    fonts: &dyn FontMetricsProvider,
    section: usize,
    block: usize,
) {
    if text_box
        .body
        .iter()
        .any(|b| !matches!(b, Block::Paragraph(_)))
    {
        pg.undrawn_shapes.push(PlacedUndrawnShape {
            section,
            block,
            reason: UndrawnShape::TableInTextBox,
        });
        return;
    }
    let [left, right, top, bottom] = text_box.margin.map(|m| m.max(0) as f64);
    let (inner_y, inner_h) = (by + top, (bh - top - bottom).max(0.0));
    let textw = (bw - left - right).max(1.0);
    // `place_cell_content` centers the body in the box it gets — give it a box exactly the body's
    // height at the top or bottom for those alignments.
    let content_h = crate::cell_blocks_height(&text_box.body, doc, textw, fonts);
    let (cy, ch) = match text_box.vert_align.as_str() {
        "TOP" => (inner_y, content_h),
        "BOTTOM" => (inner_y + inner_h - content_h, content_h),
        _ => (inner_y, inner_h),
    };
    let ctx = NestCtx {
        section,
        outer_block: block,
        ancestors: Vec::new(),
        self_block: block,
    };
    place_cell_content(
        pg,
        &text_box.body,
        bx,
        cy,
        bw,
        ch,
        left,
        right,
        doc,
        fonts,
        &ctx,
        0,
        0,
        CellVert::Center,
        false,
    );
}

/// The boxes a floating 도형's `<hp:pos>` can be relative to (HWPUNIT, page-top-left origin):
/// `PAGE` = the body box (⚠️ an assumption — no public floating 도형 is `PAGE`-relative; and in a 머리말 /
/// 꼬리말 paragraph `place_deco_blocks` passes the header band here, so `PAGE` there means that band), `COLUMN` = the anchor's column, `PARA` = the paragraph's indented width with
/// its top at `para_top`. `PAPER` is the whole page.
#[derive(Clone, Copy, Debug)]
struct FloatFrame {
    body: (f64, f64, f64, f64),
    column: (f64, f64),
    para: (f64, f64),
    para_top: f64,
}

/// Where [`place_paragraph`] / [`place_paragraph_columns`] put a paragraph.
#[derive(Clone, Copy, Debug)]
struct ParaPlaced {
    /// The page its first line is on — where its page-number marks take effect.
    first_line_page: usize,
    /// The page its top (anchor) is on — where its floating objects go (#542 도형 · #544 표).
    anchor_page: usize,
    /// The column index its top (anchor) is on (0 for single-column sections).
    anchor_col: usize,
    /// Column/page-relative vertical cursor at the paragraph's top (anchor).
    anchor_vert: f64,
    /// Column/page-relative vertical cursor at the bottom of the paragraph's inline content
    /// (last line's box bottom, without trailing leading — where a `TOP_AND_BOTTOM` `vertRelTo="PARA"`
    /// table anchored to this paragraph clears the inline text).
    inline_bottom: f64,
    /// The boxes those objects are placed against there.
    frame: FloatFrame,
    /// #541 — its one empty line was hidden at the page bottom (the caller rewinds the paragraph's spacing).
    hidden: bool,
}

/// The rows of a floating table (#544) that did not fit its anchor page — continued at the top of the
/// following pages once the section is laid out ([`continue_floating_table`]).
#[derive(Clone, Copy, Debug)]
struct FloatTableRest {
    block: usize,
    page: usize,
    first_row: usize,
    x: f64,
    avail_w: f64,
}

/// The rows `[first, end)` of a table that fit from `top` down to `bottom` — at least one, so a row taller
/// than the room still draws (clipped) instead of looping.
fn rows_that_fit(row_h: &[f64], first: usize, top: f64, bottom: f64) -> usize {
    let mut y = top;
    let mut end = first;
    while end < row_h.len() && (end == first || y + row_h[end] <= bottom + 1e-6) {
        y += row_h[end];
        end += 1;
    }
    end
}

/// Draw a 글 앞 · 글 뒤 table (#544, [`crate::table_floats_over_text`]) on page `page_idx` at its
/// `<hp:pos>` against `frame` — [`floating_box`], the rule the floating 도형 use. It takes no flow height;
/// its block band rides along for point-to-scope, and cell carets and hit tests follow the placed
/// fragments as for any table.
///
/// Rows that run past the body bottom continue on the next page (between rows; a `keep_together` table is
/// drawn whole). Evidence — ONE sample, the only floating table in either corpus that runs past the page:
/// the public 14×9 글 앞 table stores `<hp:sz height="66284">` — exactly its rows
/// 0–9 (3 × 3,319 + 5,831 + 15,097 + 19,175 + 3 × 3,340 + 6,204), the rows that fit under its anchor
/// (6,480 + 1,228 + 283 + 66,284 = 74,275 of a 74,934 body), while all 14 rows' stored cells add up to
/// 115,721. The rest is returned to be drawn at the top of the following pages
/// ([`continue_floating_table`]). ⚠️ Where the continuation sits (the body top here) and that it takes no
/// flow there either are assumptions: the PDF of that document puts its last line where no table takes
/// any flow, on the page the continuation is on. The drawing order does not follow 글 앞 / 글 뒤 yet: the
/// table paints with the page's tables, under the text. A placement token not handled puts the table at
/// the anchor's column left and paragraph top.
#[allow(clippy::too_many_arguments)]
fn place_floating_table(
    pages: &mut [PlacedPage],
    page_idx: usize,
    t: &Table,
    frame: &FloatFrame,
    doc: &SemanticDoc,
    fonts: &dyn FontMetricsProvider,
    section: usize,
    block: usize,
) -> Option<FloatTableRest> {
    let at = t.float_placement.as_ref()?;
    if t.rows == 0 || t.cols == 0 || page_idx >= pages.len() {
        return None;
    }
    let avail_w = frame.column.1;
    let col_x = column_offsets(t, avail_w);
    let row_h = crate::table_page_flow_row_heights(t, avail_w, frame.body.3, doc, fonts);
    let size = (col_x[t.cols], row_h.iter().sum::<f64>());
    let (page_w, page_h) = (pages[page_idx].width, pages[page_idx].height);
    let (x, y) = floating_box(&FloatPos::of_table(t, at, size), page_w, page_h, frame)
        .unwrap_or((frame.column.0, frame.para_top));
    let end = if t.keep_together {
        t.rows
    } else {
        rows_that_fit(&row_h, 0, y, frame.body.1 + frame.body.3)
    };
    flush_fragment(
        &mut pages[..=page_idx],
        t,
        doc,
        fonts,
        x,
        y,
        &col_x,
        &row_h,
        0,
        end,
        section,
        block,
        None,
    );
    let drawn_h: f64 = row_h[..end].iter().sum();
    pages[page_idx].blocks.push(PlacedBlock {
        x,
        y,
        w: size.0,
        h: drawn_h,
        section,
        block,
        kind: BlockKind::Table,
    });
    // #543 — 떠 있는 표의 캡션은 아직 그리지 않는다.
    report_unplaced_caption(&mut pages[page_idx], t, section, block, true);
    report_rows_past_paper(&mut pages[page_idx], y + drawn_h, section, block);
    (end < t.rows).then_some(FloatTableRest {
        block,
        page: page_idx,
        first_row: end,
        x,
        avail_w,
    })
}

/// Draw the rows [`place_floating_table`] left over, from the top of the body (`top` · `body_h`) of each
/// following page, and return the last page drawn on. Only pages the flow made are used — a floating table
/// never adds a page (so the page count stays the flow's, in LOCKSTEP); rows with no page left are not drawn.
#[allow(clippy::too_many_arguments)]
fn continue_floating_table(
    pages: &mut [PlacedPage],
    rest: FloatTableRest,
    t: &Table,
    top: f64,
    body_h: f64,
    doc: &SemanticDoc,
    fonts: &dyn FontMetricsProvider,
    section: usize,
) -> usize {
    let col_x = column_offsets(t, rest.avail_w);
    let row_h = crate::table_page_flow_row_heights(t, rest.avail_w, body_h, doc, fonts);
    let (mut first, mut page) = (rest.first_row, rest.page + 1);
    while first < t.rows && page < pages.len() {
        let end = rows_that_fit(&row_h, first, top, top + body_h);
        flush_fragment(
            &mut pages[..=page],
            t,
            doc,
            fonts,
            rest.x,
            top,
            &col_x,
            &row_h,
            first,
            end,
            section,
            rest.block,
            None,
        );
        let drawn_h: f64 = row_h[first..end].iter().sum();
        pages[page].blocks.push(PlacedBlock {
            x: rest.x,
            y: top,
            w: col_x[t.cols],
            h: drawn_h,
            section,
            block: rest.block,
            kind: BlockKind::Table,
        });
        report_rows_past_paper(&mut pages[page], top + drawn_h, section, rest.block);
        (first, page) = (end, page + 1);
    }
    let last = page - 1;
    // 흐름이 다음 쪽을 만들지 않아 남은 행 — 쪽을 더하지 않으므로 그리지 못한다. 조용히 넘기지 않는다.
    if first < t.rows {
        report_floating_table_rows(&mut pages[last], section, rest.block);
    }
    last
}

/// Record [`UndrawnShape::FloatingTableRows`] on `page` for table block `block` (once per page and table).
fn report_floating_table_rows(page: &mut PlacedPage, section: usize, block: usize) {
    report_undrawn(page, section, block, UndrawnShape::FloatingTableRows);
}

/// Record `reason` for `(section, block)` on `page`, once.
fn report_undrawn(page: &mut PlacedPage, section: usize, block: usize, reason: UndrawnShape) {
    let undrawn = PlacedUndrawnShape {
        section,
        block,
        reason,
    };
    if !page.undrawn_shapes.contains(&undrawn) {
        page.undrawn_shapes.push(undrawn);
    }
}

/// #543 — a caption table `t` has that the drawing at hand does not lay out: any caption of a floating or
/// nested table (`all`), else a side caption (top / bottom ones flow with the table).
fn report_unplaced_caption(
    page: &mut PlacedPage,
    t: &Table,
    section: usize,
    block: usize,
    all: bool,
) {
    if t.caption.is_some() && (all || !crate::has_flow_caption(t)) {
        report_undrawn(page, section, block, UndrawnShape::TableCaption);
    }
}

/// A floating table fragment ending at `bottom` past the paper edge of `page` has rows no one sees.
fn report_rows_past_paper(page: &mut PlacedPage, bottom: f64, section: usize, block: usize) {
    if page.height > 0.0 && bottom > page.height + 1e-6 {
        report_floating_table_rows(page, section, block);
    }
}

/// Where a paragraph-relative 「자리 차지」 도형 goes when [`crate::FloatBandPlan::NextPage`] moved its band:
/// the page, the page y its band starts at, and the column / paragraph boxes there — in multi-column flow
/// that is the NEXT column, not the anchor's (#565 리뷰 r2: drawing it in the anchor's column covered that
/// column's text).
#[derive(Clone, Copy, Debug)]
struct FloatSpill {
    page: usize,
    top: f64,
    column: (f64, f64),
    para: (f64, f64),
}

/// The `<hp:pos>` placement of one floating object — a 도형 (#542) or a 글 앞 · 글 뒤 table (#544) — so
/// [`floating_box`] places both by one rule.
struct FloatPos<'a> {
    /// The object's box (HWPUNIT), outer margins excluded.
    size: (f64, f64),
    /// Outer margins left · top (바깥 여백) — added before the box.
    out: (f64, f64),
    horz_rel_to: &'a str,
    vert_rel_to: &'a str,
    horz_align: &'a str,
    vert_align: &'a str,
    horz_offset: f64,
    vert_offset: f64,
}

impl<'a> FloatPos<'a> {
    fn of_shape(shape: &'a ShapeRef) -> Self {
        let [out_left, _, out_top, _] = shape.out_margin.map(|m| m.max(0) as f64);
        FloatPos {
            size: (shape.width.max(0) as f64, shape.height.max(0) as f64),
            out: (out_left, out_top),
            horz_rel_to: &shape.horz_rel_to,
            vert_rel_to: &shape.vert_rel_to,
            horz_align: &shape.horz_align,
            vert_align: &shape.vert_align,
            horz_offset: shape.horz_offset as f64,
            vert_offset: shape.vert_offset as f64,
        }
    }

    /// A floating table laid out `size` big (its column widths · row heights as placed).
    fn of_table(t: &'a Table, at: &'a TableFloat, size: (f64, f64)) -> Self {
        FloatPos {
            size,
            out: (
                t.outer_margin_left.max(0) as f64,
                t.outer_margin_top.max(0) as f64,
            ),
            horz_rel_to: &at.horz_rel_to,
            vert_rel_to: &at.vert_rel_to,
            horz_align: &at.horz_align,
            vert_align: &at.vert_align,
            horz_offset: at.horz_offset as f64,
            vert_offset: at.vert_offset as f64,
        }
    }
}

/// One floating object's box on its page (HWPUNIT, page-top-left origin), from its `<hp:pos>` — or `None`
/// for a placement token not handled (then it is not drawn and the page says so).
///
/// Offsets go from the reference box's left / top for `LEFT` / `TOP` and from its centre for `CENTER`
/// (2022.hwpx: a 48,189-wide rect, `PAPER` · `CENTER` · offset 0, sits at the 5,669 left margin of a
/// 59,528 page). ⚠️ `RIGHT` / `BOTTOM` (offset measured inward from the far edge) and the outer margin
/// added before the box (as for a 글자처럼 취급 도형) have no public sample: every floating 도형 there is
/// `LEFT` / `TOP` but one, with outer margins of 0 on the drawn kind. The three public 글 앞 tables (#544)
/// are `PARA` · `TOP` and `COLUMN` · `LEFT` too.
fn floating_box(
    pos: &FloatPos,
    page_w: f64,
    page_h: f64,
    frame: &FloatFrame,
) -> Option<(f64, f64)> {
    let (w, h) = pos.size;
    let (out_left, out_top) = pos.out;
    let (bx, by, bw, bh) = frame.body;
    let (rx, rw) = match pos.horz_rel_to {
        "PAPER" => (0.0, page_w),
        "PAGE" => (bx, bw),
        "COLUMN" => frame.column,
        "PARA" => frame.para,
        _ => return None,
    };
    let along = |start: f64, span: f64, size: f64, align: &str, offset: f64| match align {
        "CENTER" => start + (span - size) / 2.0 + offset,
        "RIGHT" | "BOTTOM" => start + span - size - offset,
        _ => start + offset,
    };
    let x = along(rx, rw, w, pos.horz_align, pos.horz_offset);
    let y = match pos.vert_rel_to {
        "PAPER" => along(0.0, page_h, h, pos.vert_align, pos.vert_offset),
        "PAGE" => along(by, bh, h, pos.vert_align, pos.vert_offset),
        // A paragraph has no height to align in: the offset goes down from its top.
        "PARA" => frame.para_top + pos.vert_offset,
        _ => return None,
    };
    Some((x + out_left, y + out_top))
}

/// Draw the floating 도형 (`treatAsChar="0"`) paragraph `p` anchors, on the page its first line is on
/// (`anchor_page`), at their `<hp:pos>` (#542 PR-3) — a `rect` like a 글자처럼 취급 one (fill, outline,
/// 글상자 body), but over or under the text without moving it (a 「자리 차지」 one's room is
/// [`crate::float_band_plan`]'s). When the plan moved that room to the next page or column (`spill`), a
/// 「자리 차지」 paragraph-relative shape is drawn there — that column's box, its offset dropped.
///
/// What is not drawn is recorded on the anchor page (`floating-shape-not-drawn`): another kind than
/// `rect` or a group (an ellipse, …), a placement token not handled, or a wrap whose text flow is not laid
/// out yet (어울림 · paper/page-relative 「자리 차지」). The drawing order cannot follow
/// 글 앞 / 글 뒤 yet: a fill always paints under the text.
#[allow(clippy::too_many_arguments)]
fn place_floating_shapes(
    pages: &mut [PlacedPage],
    p: &Paragraph,
    anchor_page: usize,
    frame: FloatFrame,
    spill: Option<FloatSpill>,
    doc: &SemanticDoc,
    fonts: &dyn FontMetricsProvider,
    section: usize,
    block: usize,
) {
    for inline in p.runs.iter().flat_map(|run| &run.content) {
        let Inline::Shape(shape) = inline else {
            continue;
        };
        if shape.treat_as_char {
            continue;
        }
        let pushes_flow = shape.text_wrap == "TOP_AND_BOTTOM" && shape.vert_rel_to == "PARA";
        let (page_idx, frame) = match spill {
            Some(to) if pushes_flow => (
                to.page,
                FloatFrame {
                    column: to.column,
                    para: to.para,
                    para_top: to.top - shape.vert_offset as f64,
                    ..frame
                },
            ),
            _ => (anchor_page, frame),
        };
        // Drawn only where the text around it is laid out as Hangul does: 글 앞 · 글 뒤 never move the text,
        // and a paragraph-relative 「자리 차지」 one has its band. An 어울림 (`SQUARE`) or paper/page-relative
        // 「자리 차지」 box would sit over text Hangul moves aside (a drop cap over its own line), so it
        // stays undrawn and reported until that flow exists.
        let wrap_honoured =
            matches!(shape.text_wrap.as_str(), "IN_FRONT_OF_TEXT" | "BEHIND_TEXT") || pushes_flow;
        let drawn = matches!(shape.kind, ShapeKind::Rect | ShapeKind::Container);
        let at = (drawn && wrap_honoured)
            .then(|| {
                floating_box(
                    &FloatPos::of_shape(shape),
                    pages[page_idx].width,
                    pages[page_idx].height,
                    &frame,
                )
            })
            .flatten();
        match at {
            Some((x, y)) => draw_shape(
                &mut pages[page_idx],
                shape,
                x,
                y,
                doc,
                fonts,
                section,
                block,
            ),
            None => pages[anchor_page].undrawn_shapes.push(PlacedUndrawnShape {
                section,
                block,
                reason: UndrawnShape::Floating,
            }),
        }
    }
}

fn paragraph_atoms<'a>(
    p: &'a Paragraph,
    doc: &SemanticDoc,
    fonts: &dyn FontMetricsProvider,
) -> Vec<ParagraphAtom<'a>> {
    let mut out = Vec::new();
    for run in &p.runs {
        let cs = doc.char_shapes.get(run.char_shape);
        let size = cs.map(|c| c.height).filter(|&h| h > 0).unwrap_or(1000) as f64;
        let color = cs.map(|c| c.text_color).unwrap_or_default();
        let underline = cs.map(|c| c.underline).unwrap_or(false);
        let strikeout = cs.map(|c| c.strikeout).unwrap_or(false);
        let shade = cs.and_then(CharShape::highlight);
        let bold = cs.map(|c| c.bold).unwrap_or(false);
        let italic = cs.map(|c| c.italic).unwrap_or(false);
        // Per-run memo keyed by script slot: the metric key and display face depend only on (char
        // shape, slot), so resolve them once per slot instead of per glyph (#350 — 0.0.6 regression).
        let mut faces: [Option<(FontKey, Option<String>)>; 7] = Default::default();
        for inl in &run.content {
            match inl {
                Inline::Text(t) => {
                    for ch in t.chars() {
                        // Issue 062-2: a Hanyang-PUA 옛한글 음절 draws as its 첫가끝 자모 시퀀스 (an OFL-
                        // coverable cluster) while `subst_glyph` swaps `ch` to the full-width metric proxy
                        // — so advances/breaking (via layout_paragraph) stay in lockstep with the drawn cell.
                        let cluster = crate::old_hangul_cluster(ch);
                        let sch = crate::subst_glyph(ch);
                        let slot = crate::script_slot(sch);
                        let (metric_font, font) = faces[slot as usize]
                            .get_or_insert_with(|| {
                                (
                                    crate::resolved_font_key(cs, sch, fonts),
                                    display_font(cs, slot, fonts),
                                )
                            })
                            .clone();
                        out.push(ParagraphAtom::Glyph(GlyphInfo {
                            ch: sch,
                            size,
                            color,
                            underline,
                            strikeout,
                            shade,
                            bold,
                            italic,
                            font,
                            metric_font,
                            spacing: crate::GlyphSpacing::resolve(cs, slot),
                            cluster,
                        }));
                    }
                }
                // LOCKSTEP with `layout_paragraph`: an inline gets an atom exactly when
                // `crate::inline_object_slot` gives it a line slot — one rule, not a second copy of it
                // (a floating 도형 gets none; a picture · equation · chart always gets one).
                inline if crate::inline_object_slot(inline).is_none() => {}
                Inline::Image(image) => out.push(ParagraphAtom::Object {
                    width: image.width.max(0) as f64,
                    height: image.height.max(0) as f64,
                    bin_ref: image.bin_ref.clone(),
                    svg: None,
                    treat_as_char: image.treat_as_char,
                }),
                Inline::Equation(equation) => out.push(ParagraphAtom::Object {
                    width: equation.width.max(0) as f64,
                    height: equation.height.max(0) as f64,
                    bin_ref: String::new(),
                    svg: equation.rendered_svg.clone(),
                    treat_as_char: equation.treat_as_char,
                }),
                Inline::Chart(chart) => out.push(ParagraphAtom::Object {
                    width: chart.width.max(0) as f64,
                    height: chart.height.max(0) as f64,
                    bin_ref: String::new(),
                    svg: chart.rendered_svg.clone(),
                    treat_as_char: chart.treat_as_char,
                }),
                Inline::Shape(shape) => out.push(ParagraphAtom::Shape(shape)),
                _ => {}
            }
        }
    }
    out
}

#[cfg(test)]
fn paragraph_glyphs(
    p: &Paragraph,
    doc: &SemanticDoc,
    fonts: &dyn FontMetricsProvider,
) -> Vec<GlyphInfo> {
    paragraph_atoms(p, doc, fonts)
        .into_iter()
        .filter_map(|atom| match atom {
            ParagraphAtom::Glyph(glyph) => Some(glyph),
            ParagraphAtom::Object { .. } | ParagraphAtom::Shape(_) => None,
        })
        .collect()
}

/// The OFL substitute display family for a glyph (issue 058): resolve the char shape's per-script font
/// NAME (HWP docs carry 함초롬바탕(명조)/함초롬돋움(고딕) in `CharShape.fonts`, one per [`ScriptClass`]),
/// falling back to the single `font_family` (an in-app 글꼴 change / HWPX), then classify it to a bundled
/// substitute ([`hwp_model::font_class::substitute_family`]). `None` = the default gothic (NanumGothic,
/// the SVG's universal fallback) — so 고딕/기타 runs keep their pre-058 rendering (and golden bytes).
/// DISPLAY only: the metric provider stays family-blind, so advances/pagination (and the gate) are
/// unchanged — only which face draws the glyph shape changes.
fn display_font(
    cs: Option<&CharShape>,
    slot: ScriptClass,
    fonts: &dyn FontMetricsProvider,
) -> Option<String> {
    let cs = cs?;
    let name = cs
        .fonts
        .get(slot as usize)
        .and_then(|o| o.as_deref())
        .or(cs.font_family.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())?;
    // Issue 058 follow-up: a definitive PANOSE (typeInfo) hint for this slot wins over the name
    // heuristic; an absent/indeterminate hint (the empty-Vec common case) falls back to the name.
    // 폰트 제공 (explicit-family bypass): a face name that matches a REGISTERED (injected) family
    // keeps ITSELF — the user explicitly picked a catalog face (or uploaded their own 함초롬), so the
    // 058 class substitute must not overwrite it. Doc-native names (함초롬…) never match → unchanged.
    if fonts.has_family(name) {
        return Some(name.to_string());
    }
    let panose = cs.font_panose.get(slot as usize).and_then(Option::as_ref);
    hwp_model::font_class::substitute_family_with_panose(name, panose).map(str::to_string)
}

fn paragraph_has_object(p: &Paragraph) -> bool {
    p.runs.iter().any(|run| {
        run.content.iter().any(|inline| {
            matches!(
                inline,
                Inline::Image(_) | Inline::Equation(_) | Inline::Chart(_)
            )
        })
    })
}

fn set_page_size(pg: &mut PlacedPage, page: &PageSetup) {
    // Guides must use the same swapped paper as body_box / pg.width (HWP5 landscape).
    let (pw, ph) = crate::display_paper(page);
    pg.width = pw as f64;
    pg.height = ph as f64;
    // 여백 안내선은 **글자가 실제로 놓이는 상자**(= crate::body_box)를 가리켜야 한다 — 제본/
    // 머리말/꼬리말 여백을 빼먹으면 눈금자와 본문이 어긋난다(이슈 074).
    let (ml, mt, bw, bh) = crate::body_box(page);
    pg.margin_left = ml;
    pg.margin_top = mt;
    pg.margin_right = (pw as f64 - ml - bw).max(0.0);
    pg.margin_bottom = (ph as f64 - mt - bh).max(0.0);
}

fn new_page(pages: &mut Vec<PlacedPage>, page: &PageSetup) {
    let mut pg = PlacedPage::default();
    set_page_size(&mut pg, page);
    pages.push(pg);
}

fn deco_applies(apply: ApplyPage, page_idx: usize) -> bool {
    match apply {
        ApplyPage::Both => true,
        ApplyPage::Odd => page_idx.is_multiple_of(2),
        ApplyPage::Even => page_idx % 2 == 1,
    }
}

/// 쪽 번호 표지([`Paragraph::page_number_marks`])가 놓인 쪽을 모은다. 조판 루프가 문단 첫 줄의 쪽과
/// 표 조각의 행 범위를 알려 주면 그대로 적기만 한다 — 쪽 나눔 · 본문 위치에는 손대지 않는다
/// (LOCKSTEP · NaiveLayout · `block_pages` 무변경). 놓인 쪽을 찾지 못한 표지가 하나라도 있으면
/// `unresolved` 가 켜지고, 그 구역은 쪽 번호를 그리지 않는다(틀린 번호보다 없는 번호).
#[derive(Default)]
struct PageNumberMarkPages {
    /// (전역 쪽 번호, 표지) — 문서 순서.
    placed: Vec<(usize, PageNumberMark)>,
    /// 표 앵커 문단(높이 없음)의 표지 중 아직 표를 못 만난 것 — 바로 뒤 표의 첫 조각 쪽에서 효력을 낸다.
    pending: Vec<PageNumberMark>,
    /// 이미 놓은 표 블록 → 첫 조각의 쪽.
    table_first_page: std::collections::BTreeMap<usize, usize>,
    unresolved: bool,
}

impl PageNumberMarkPages {
    /// 표 앵커 문단(줄을 예약하지 않는다)의 표지는 그 문단이 품은 표의 첫 조각 쪽에서 효력을 낸다.
    /// HWPX 는 블록 순서가 `[표, 앵커]`(앵커의 원본 범위가 앞 표를 품는다 — `section_page_breaks` 와
    /// 같은 판정), HWP5 lift 는 `[앵커, 표]` 다.
    fn anchor(&mut self, section: &Section, index: usize, paragraph: &Paragraph) {
        if paragraph.page_number_marks.is_empty() {
            return;
        }
        let owner = crate::hoist_to_owned_table(section, index, paragraph);
        if owner == index {
            self.pending.extend_from_slice(&paragraph.page_number_marks);
            return;
        }
        match self.table_first_page.get(&owner) {
            Some(page) => self.placed.extend(
                paragraph
                    .page_number_marks
                    .iter()
                    .map(|mark| (*page, *mark)),
            ),
            None => self.unresolved = true,
        }
    }

    fn on_page(&mut self, page: usize, paragraph: &Paragraph) {
        self.flush_pending(page);
        self.placed
            .extend(paragraph.page_number_marks.iter().map(|mark| (page, *mark)));
    }

    /// `block` is the section's original block; `placed` is the table actually laid out (the inner
    /// grid when a 1×1 frame wrapper was promoted). Marks inside cells resolve to the first fragment
    /// whose row range holds that row; marks deeper in nested tables use the outer cell's row.
    #[allow(clippy::too_many_arguments)]
    fn on_table(
        &mut self,
        pages: &[PlacedPage],
        start_page: usize,
        end_page: usize,
        section: usize,
        block_index: usize,
        block: &Block,
        placed: &Table,
    ) {
        let Block::Table(original) = block else {
            return;
        };
        if let Some(first) = (start_page..=end_page).find(|page| {
            pages.get(*page).is_some_and(|page| {
                page.tables.iter().any(|fragment| {
                    fragment.section == section
                        && fragment.block == block_index
                        && fragment.ancestors.is_empty()
                })
            })
        }) {
            self.table_first_page.insert(block_index, first);
        }
        let mut rows = Vec::new();
        // `placed` is `original` itself unless the caller promoted a 1×1 frame to its inner grid.
        if std::ptr::eq(original, placed) {
            collect_cell_marks(original, &mut rows);
        } else {
            // 승격된 1×1 틀: 바깥 칸의 (글자 없는) 문단 표지는 안쪽 표의 첫 행에서, 안쪽 표의 표지는 그 행에서.
            for cell in &original.cells {
                for child in &cell.blocks {
                    if let Block::Paragraph(paragraph) = child {
                        rows.extend(paragraph.page_number_marks.iter().map(|mark| (0, *mark)));
                    }
                }
            }
            collect_cell_marks(placed, &mut rows);
        }
        if self.pending.is_empty() && rows.is_empty() {
            return;
        }
        let row_page = |row: usize| {
            pages
                .iter()
                .enumerate()
                .take(end_page + 1)
                .skip(start_page)
                .find(|(_, page)| {
                    page.tables.iter().any(|fragment| {
                        fragment.section == section
                            && fragment.block == block_index
                            && fragment.ancestors.is_empty()
                            && fragment.first_row <= row
                            && row < fragment.last_row
                    })
                })
                .map(|(index, _)| index)
        };
        if !self.pending.is_empty() {
            match row_page(0) {
                Some(page) => self.flush_pending(page),
                None => {
                    self.pending.clear();
                    self.unresolved = true;
                }
            }
        }
        for (row, mark) in rows {
            match row_page(row) {
                Some(page) => self.placed.push((page, mark)),
                None => self.unresolved = true,
            }
        }
    }

    /// 앵커 뒤에 표가 오지 않았으면 지금 쪽에서 효력을 낸다.
    fn finish(&mut self, current_page: usize) {
        self.flush_pending(current_page);
    }

    fn flush_pending(&mut self, page: usize) {
        self.placed
            .extend(self.pending.drain(..).map(|mark| (page, mark)));
    }
}

/// Every mark inside `table`'s cells as `(row of the cell in THIS table, mark)`, nested tables folded
/// onto the containing cell's row.
fn collect_cell_marks(table: &Table, out: &mut Vec<(usize, PageNumberMark)>) {
    fn nested(blocks: &[Block], row: usize, out: &mut Vec<(usize, PageNumberMark)>) {
        for child in blocks {
            match child {
                Block::Paragraph(paragraph) => {
                    out.extend(paragraph.page_number_marks.iter().map(|mark| (row, *mark)))
                }
                Block::Table(inner) => {
                    for cell in &inner.cells {
                        nested(&cell.blocks, row, out);
                    }
                }
            }
        }
    }
    for cell in &table.cells {
        nested(&cell.blocks, cell.row, out);
    }
}

/// 구역의 쪽마다 그릴 번호(`None` = 그리지 않음).
/// - 한컴 PDF 로 확인한 규칙: 번호는 구역 첫 쪽에서 `start` 로 시작해 쪽마다 1씩 늘고 감춘 쪽도 센다.
///   `Restart(n)` 이 놓인 쪽은 `n` 이 되고, `Hide` 가 놓인 쪽은 그리지 않는다.
/// - 우리 선택(확인 전): 한 쪽에 새 번호가 여럿이면 문서 순서의 마지막. `Show` 가 하나라도 있으면 가장 이른
///   `Show` 쪽부터 보인다 — 첫 쪽 번호 위치가 2쪽 이후에 놓인 대조 문서가 없어, 그 앞 쪽은 틀린 번호 대신 비운다.
///   `Show` 가 없으면 첫 쪽부터 보인다.
fn page_number_plan(
    first_page: usize,
    page_count: usize,
    start: std::num::NonZeroU16,
    marks: &[(usize, PageNumberMark)],
) -> Vec<Option<usize>> {
    let show_from = marks
        .iter()
        .filter(|(_, mark)| *mark == PageNumberMark::Show)
        .map(|(page, _)| *page)
        .min()
        .unwrap_or(first_page);
    let mut counter = usize::from(start.get());
    (first_page..first_page + page_count)
        .map(|page| {
            for (at, mark) in marks {
                if let (true, PageNumberMark::Restart(number)) = (*at == page, mark) {
                    counter = usize::from(number.get());
                }
            }
            let hidden = marks
                .iter()
                .any(|(at, mark)| *at == page && *mark == PageNumberMark::Hide);
            let shown = (page >= show_from && !hidden).then_some(counter);
            counter += 1;
            shown
        })
        .collect()
}

/// Paint lifted 머리말/꼬리말 into the reserved header/footer bands.
/// Body pagination is unchanged (LOCKSTEP): the bands are already subtracted by `body_box`.
fn place_section_decorations(
    pages: &mut [PlacedPage],
    first_page: usize,
    sec: &Section,
    doc: &SemanticDoc,
    fonts: &dyn FontMetricsProvider,
    marks: &PageNumberMarkPages,
) {
    if sec.decorations.is_empty() && sec.page_number.is_none() {
        return;
    }
    let page = &sec.page;
    let (pw, ph) = crate::display_paper(page);
    let left = (page.margin_left + page.margin_gutter.max(0)) as f64;
    let right = page.margin_right.max(0) as f64;
    let band_w = (pw as f64 - left - right).max(1.0);
    let header_y = page.margin_header.max(0) as f64;
    let header_h = page.margin_top.max(0) as f64;
    let footer_h = page.margin_bottom.max(0) as f64;
    let footer_y = (ph as f64 - page.margin_footer.max(0) as f64 - footer_h).max(0.0);
    // 아래쪽 쪽 번호는 꼬리말 띠가 아니라 아래 여백 선(쪽 높이 − 아래 여백)에 맞춘다 — [`place_page_number`].
    let bottom_line = (ph as f64 - page.margin_bottom.max(0) as f64).max(0.0);
    let numbers = match sec.page_number {
        Some(number) if !marks.unresolved => page_number_plan(
            first_page,
            pages.len().saturating_sub(first_page),
            number.start,
            &marks.placed,
        ),
        _ => Vec::new(),
    };

    for (i, pg) in pages.iter_mut().enumerate().skip(first_page) {
        for deco in &sec.decorations {
            if !deco_applies(deco.apply, i) {
                continue;
            }
            let (y, h) = match deco.kind {
                DecoKind::Header => (header_y, header_h.max(1.0)),
                DecoKind::Footer => (footer_y, footer_h.max(1.0)),
            };
            place_deco_blocks(pg, &deco.blocks, doc, fonts, left, y, band_w, h, page);
        }
        if let (Some(number), Some(Some(value))) = (sec.page_number, numbers.get(i - first_page)) {
            place_page_number(
                pg,
                number,
                *value,
                fonts,
                left,
                band_w,
                header_y,
                header_h,
                bottom_line,
            );
        }
    }
}

/// 아래쪽 쪽 번호의 기준선 = 아래 여백 선 − 글자 크기의 이 비율(#637).
///
/// 한컴이 만든 PDF 실측(아래쪽 가운데 「- N -」 · 10pt): 기준선이 꼬리말 띠 안의 자리가 아니라 **쪽 높이 − 아래 여백** 에서
/// 늘 같은 거리만큼 위에 있다 — 한컴독스 4문서(아래 여백 10mm · 꼬리말 15mm 와 그 반대 둘 다) 2.46~2.48pt, 한글 데스크톱
/// 2.2~3.2pt, Mac 인쇄 1.5~2.3pt. 꼬리말 띠 가운데에 두면 아래 여백이 꼬리말보다 작은 구역에서 번호가 약 22pt 위로 떴다.
const PAGE_NUMBER_BOTTOM_GAP_EM: f64 = 0.25;

/// 쪽 번호 한 줄을 놓는다. 위쪽 번호는 머리말 띠(`header_y` · `header_h`) 가운데, 아래쪽 번호는 아래 여백 선
/// `bottom_line`(쪽 높이 − 아래 여백)에서 [`PAGE_NUMBER_BOTTOM_GAP_EM`] 위가 기준선이다.
#[allow(clippy::too_many_arguments)]
fn place_page_number(
    page: &mut PlacedPage,
    decoration: PageNumberDecoration,
    page_number: usize,
    fonts: &dyn FontMetricsProvider,
    left: f64,
    band_w: f64,
    header_y: f64,
    header_h: f64,
    bottom_line: f64,
) {
    if decoration.position == PageNumberPosition::None {
        return;
    }
    let size = 1_000.0;
    let key = FontKey {
        family: String::new(),
        bold: false,
        italic: false,
        substituted: true,
    };
    // (글자, 나아갈 폭). 줄표와 번호 사이는 한컴처럼 띄운다 — 한컴 PDF 11문서(한컴독스 · 데스크톱 · Mac 인쇄)
    // 모두 「- N -」이고 줄표와 숫자 사이가 4.9~5.1pt(10pt 글자의 반 칸)였다. 공백 글자를 실어 텍스트
    // 추출도 「- N -」이 되게 하고, 폭은 글꼴 공백 폭 대신 반 칸으로 고정한다.
    let side_gap = size * 0.5;
    let advance = |ch: char| fonts.advance_width(&key, ch, size as i32);
    let mut text: Vec<(char, f64)> = Vec::new();
    if let Some(dash) = decoration.dash {
        text.push((dash, advance(dash)));
        text.push((' ', side_gap));
    }
    if let Some(prefix) = decoration.prefix {
        text.push((prefix, advance(prefix)));
    }
    text.extend(
        format_page_number(page_number, decoration.format)
            .chars()
            .map(|ch| (ch, advance(ch))),
    );
    if let Some(suffix) = decoration.suffix {
        text.push((suffix, advance(suffix)));
    }
    if let Some(dash) = decoration.dash {
        text.push((' ', side_gap));
        text.push((dash, advance(dash)));
    }
    let width = text.iter().map(|(_, step)| step).sum::<f64>();
    let is_odd = page_number % 2 == 1;
    let (at_top, horizontal) = match decoration.position {
        PageNumberPosition::TopLeft => (true, 0),
        PageNumberPosition::TopCenter => (true, 1),
        PageNumberPosition::TopRight => (true, 2),
        PageNumberPosition::BottomLeft => (false, 0),
        PageNumberPosition::BottomCenter => (false, 1),
        PageNumberPosition::BottomRight => (false, 2),
        PageNumberPosition::OutsideTop => (true, usize::from(is_odd) * 2),
        PageNumberPosition::OutsideBottom => (false, usize::from(is_odd) * 2),
        PageNumberPosition::InsideTop => (true, usize::from(!is_odd) * 2),
        PageNumberPosition::InsideBottom => (false, usize::from(!is_odd) * 2),
        PageNumberPosition::None => return,
    };
    let mut x = match horizontal {
        0 => left,
        1 => left + (band_w - width) / 2.0,
        _ => left + band_w - width,
    };
    let baseline = if at_top {
        header_y + (header_h.max(size) - size) / 2.0 + BASELINE_RATIO * size
    } else {
        bottom_line - PAGE_NUMBER_BOTTOM_GAP_EM * size
    };
    for (ch, step) in text {
        page.glyphs.push(PlacedGlyph {
            x,
            baseline,
            ch,
            size,
            color: Color::default(),
            underline: false,
            bold: false,
            italic: false,
            font: None,
            cluster: None,
            origin: PlacedGlyphOrigin::PageDecoration,
            scale_x: 1.0,
            ink_dx: 0.0,
        });
        x += step;
    }
}

fn format_page_number(number: usize, format: PageNumberFormat) -> String {
    match format {
        PageNumberFormat::Digit => number.to_string(),
        PageNumberFormat::CircledDigit if (1..=20).contains(&number) => {
            char::from_u32(0x2460 + number as u32 - 1)
                .expect("circled digit range is scalar")
                .to_string()
        }
        PageNumberFormat::CircledDigit => number.to_string(),
        PageNumberFormat::RomanUpper => format_roman(number, true),
        PageNumberFormat::RomanLower => format_roman(number, false),
        PageNumberFormat::LatinUpper => format_latin(number, true),
        PageNumberFormat::LatinLower => format_latin(number, false),
    }
}

fn format_roman(mut number: usize, upper: bool) -> String {
    if number == 0 || number > 3_999 {
        return number.to_string();
    }
    let values = [1_000, 900, 500, 400, 100, 90, 50, 40, 10, 9, 5, 4, 1];
    let upper_symbols = [
        "M", "CM", "D", "CD", "C", "XC", "L", "XL", "X", "IX", "V", "IV", "I",
    ];
    let lower_symbols = [
        "m", "cm", "d", "cd", "c", "xc", "l", "xl", "x", "ix", "v", "iv", "i",
    ];
    let symbols = if upper {
        &upper_symbols
    } else {
        &lower_symbols
    };
    let mut out = String::new();
    for (value, symbol) in values.into_iter().zip(symbols) {
        while number >= value {
            out.push_str(symbol);
            number -= value;
        }
    }
    out
}

fn format_latin(mut number: usize, upper: bool) -> String {
    if number == 0 {
        return String::new();
    }
    let mut out = String::new();
    while number != 0 {
        number -= 1;
        let base = if upper { b'A' } else { b'a' };
        out.insert(0, (base + (number % 26) as u8) as char);
        number /= 26;
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn place_deco_blocks(
    dest: &mut PlacedPage,
    blocks: &[Block],
    doc: &SemanticDoc,
    fonts: &dyn FontMetricsProvider,
    ml: f64,
    mt: f64,
    body_w: f64,
    body_h: f64,
    page: &PageSetup,
) {
    let mut tmp = vec![dest.clone()];
    let mut vert = 0.0;
    for (bi, block) in blocks.iter().enumerate() {
        match block {
            Block::Paragraph(p) => {
                if p.is_table_anchor {
                    continue;
                }
                // 높이 측정용 임시 배치 — 강제 개쪽 판정과 무관하다.
                let mut ignored = NOTHING_DRAWN;
                place_paragraph(
                    p,
                    doc,
                    fonts,
                    ml,
                    mt,
                    body_w,
                    body_h,
                    &mut vert,
                    &mut tmp,
                    page,
                    0,
                    bi,
                    &mut ignored,
                    crate::AfterBlank::NewPage,
                    false,
                    &mut crate::EmptyLineHider::off(),
                );
            }
            Block::Table(t) => {
                let unwrapped = crate::unwrap_frame_table(t);
                let (t, frame) = match &unwrapped {
                    Some((inner, f)) => (inner, *f),
                    None => (t, None),
                };
                vert = place_table(
                    t, doc, fonts, ml, mt, body_h, vert, body_w, &mut tmp, page, 0, bi, frame,
                );
            }
        }
        if tmp.len() > 1 {
            tmp.truncate(1);
        }
    }
    *dest = tmp.remove(0);
}

/// Re-export so the renderer can compute a baseline from a bare size without re-deriving the ratio.
pub fn baseline_of(size: f64) -> f64 {
    size * BASELINE_RATIO
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ApproxFontMetrics;

    fn para(text: &str) -> Paragraph {
        Paragraph {
            runs: vec![Run {
                char_shape: 0,
                content: vec![Inline::Text(text.into())],
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    fn doc_with(blocks: Vec<Block>) -> SemanticDoc {
        let mut doc = SemanticDoc::default();
        doc.char_shapes.push(CharShape::default()); // index 0 → size 1000
        doc.para_shapes.push(ParaShape::default());
        let sec = Section {
            blocks,
            ..Default::default()
        };
        doc.sections.push(sec);
        doc
    }

    fn mixed_object_paragraph() -> Paragraph {
        let equation = |name: &str, height| {
            Inline::Equation(EquationRef {
                script: name.into(),
                font: String::new(),
                base_unit: 1000,
                baseline: 0,
                color: Color::default(),
                width: 800,
                height,
                treat_as_char: true,
                version: String::new(),
                rendered_svg: Some(format!("<g id=\"{name}\"/>")),
            })
        };
        Paragraph {
            runs: vec![Run {
                char_shape: 0,
                content: vec![
                    Inline::Text("A".into()),
                    equation("EqA", 1200),
                    Inline::Text("B".into()),
                    equation("EqB", 1400),
                    Inline::Text("C".into()),
                    Inline::Chart(ChartRef {
                        width: 800,
                        height: 1600,
                        treat_as_char: true,
                        rendered_svg: Some("<g id=\"ChartC\"/>".into()),
                    }),
                ],
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    #[test]
    fn mixed_inline_objects_place_in_order_in_body_and_cell() {
        let mut body = doc_with(vec![Block::Paragraph(mixed_object_paragraph())]);
        body.sections[0].page.width = 3000;
        body.sections[0].page.height = 10000;
        body.sections[0].page.margin_left = 0;
        body.sections[0].page.margin_right = 0;
        body.sections[0].page.margin_top = 0;
        body.sections[0].page.margin_bottom = 0;
        let placed = place_doc(&body, &ApproxFontMetrics);
        let images = &placed.pages[0].images;
        assert_eq!(images.len(), 3, "every object atom is painted exactly once");
        assert!(images[0].svg.as_deref().unwrap().contains("EqA"));
        assert!(images[1].svg.as_deref().unwrap().contains("EqB"));
        assert!(images[2].svg.as_deref().unwrap().contains("ChartC"));
        assert_ne!((images[0].x, images[0].y), (images[1].x, images[1].y));
        assert!(images[2].y > images[1].y, "ChartC wraps to the next line");
        assert_eq!(
            placed.pages.len(),
            crate::NaiveLayout
                .layout(&body, &ApproxFontMetrics)
                .unwrap()
                .pages
                .len(),
            "body placement stays in LOCKSTEP"
        );

        let table = Table {
            rows: 1,
            cols: 1,
            col_widths: vec![6000],
            cells: vec![Cell {
                row: 0,
                col: 0,
                width: Some(6000),
                blocks: vec![Block::Paragraph(mixed_object_paragraph())],
                ..Default::default()
            }],
            ..Default::default()
        };
        let cell_doc = doc_with(vec![Block::Table(table)]);
        let cell_placed = place_doc(&cell_doc, &ApproxFontMetrics);
        assert_eq!(cell_placed.pages[0].images.len(), 3);
        let start = cell_caret_rect(
            &cell_doc,
            &cell_placed,
            &ApproxFontMetrics,
            0,
            0,
            0,
            0,
            0,
            0,
        )
        .expect("cell caret before mixed flow");
        let end = cell_caret_rect(
            &cell_doc,
            &cell_placed,
            &ApproxFontMetrics,
            0,
            0,
            0,
            0,
            0,
            3,
        )
        .expect("cell caret after mixed flow");
        assert!(
            end.x > start.x,
            "caret geometry includes inline object advances"
        );
        assert_eq!(
            cell_placed.pages.len(),
            crate::NaiveLayout
                .layout(&cell_doc, &ApproxFontMetrics)
                .unwrap()
                .pages
                .len(),
            "cell placement stays in LOCKSTEP"
        );
    }

    #[test]
    fn explicit_columns_keep_all_three_layout_paths_in_lockstep_and_bounded() {
        let columns = ColumnLayout {
            widths: vec![2_000, 3_000],
            gaps: vec![500],
            separator: Some(ColumnSeparator {
                color: Color {
                    r: 255,
                    g: 0,
                    b: 0,
                    a: 255,
                },
                style: LineStyle::Solid,
                width_px: 0.5,
            }),
            ..ColumnLayout::default()
        };
        let mut first = para("가\n나\n다\n라\n마\n바\n사\n아\n자\n차");
        first.column_layout_before = Some(columns);
        let mut second = para("둘째 단");
        second.column_break_before = true;
        let mut table = Table {
            rows: 2,
            cols: 1,
            ..Table::default()
        };
        for row in 0..2 {
            table.cells.push(Cell {
                row,
                col: 0,
                row_span: 1,
                col_span: 1,
                active: true,
                blocks: vec![Block::Paragraph(para("표"))],
                ..Cell::default()
            });
        }
        let mut doc = doc_with(vec![
            Block::Paragraph(first),
            Block::Paragraph(second),
            Block::Table(table),
        ]);
        doc.sections[0].page = PageSetup {
            width: 5_500,
            height: 5_000,
            margin_left: 0,
            margin_right: 0,
            margin_top: 0,
            margin_bottom: 0,
            ..PageSetup::default()
        };

        let placed = place_doc(&doc, &ApproxFontMetrics);
        let naive = crate::NaiveLayout
            .layout(&doc, &ApproxFontMetrics)
            .expect("column layout succeeds through the public engine");
        let mapped = block_pages(&doc, &ApproxFontMetrics);
        assert_eq!(placed.pages.len(), naive.pages.len(), "LOCKSTEP page count");
        assert_eq!(mapped[0].len(), doc.sections[0].blocks.len());
        for page in &placed.pages {
            assert!(page.glyphs.iter().all(|glyph| {
                (glyph.x >= 0.0 && glyph.x < 2_000.0) || (glyph.x >= 2_500.0 && glyph.x < 5_500.0)
            }));
            assert!(page.tables.iter().all(|table| {
                (table.x >= 0.0 && table.x + table.w <= 2_000.0)
                    || (table.x >= 2_500.0 && table.x + table.w <= 5_500.0)
            }));
            assert!(page.lines.iter().any(|line| {
                line.x1 == 2_250.0 && line.x2 == 2_250.0 && line.color.r == 255 && line.width == 0.5
            }));
        }
        let second_column_has_content = placed.pages.iter().any(|page| {
            page.glyphs.iter().any(|glyph| glyph.x >= 2_500.0)
                || page.tables.iter().any(|table| table.x >= 2_500.0)
        });
        assert!(
            second_column_has_content,
            "explicit column break advances flow"
        );
    }

    #[test]
    fn unequal_rtl_columns_page_break_zone_change_and_section_transition_are_lockstep() {
        let rtl = ColumnLayout {
            direction: ColumnDirection::RightToLeft,
            widths: vec![1_000, 2_000, 3_000],
            gaps: vec![500, 500],
            ..ColumnLayout::default()
        };
        let mut first = para("첫");
        first.column_layout_before = Some(rtl.clone());
        let mut second = para("둘");
        second.column_break_before = true;
        let mut third = para("셋");
        third.page_break_before = true;
        let mut one_column = para("통단");
        one_column.column_layout_before = Some(ColumnLayout {
            widths: vec![7_000],
            gaps: Vec::new(),
            ..ColumnLayout::default()
        });
        let mut doc = doc_with(vec![
            Block::Paragraph(first),
            Block::Paragraph(second),
            Block::Paragraph(third),
            Block::Paragraph(one_column),
        ]);
        doc.sections[0].page = PageSetup {
            width: 7_000,
            height: 4_000,
            margin_left: 0,
            margin_right: 0,
            margin_top: 0,
            margin_bottom: 0,
            ..PageSetup::default()
        };
        let mut next_section = Section {
            blocks: vec![Block::Paragraph({
                let mut paragraph = para("다음 구역");
                paragraph.column_layout_before = Some(rtl);
                paragraph
            })],
            page: doc.sections[0].page,
            ..Section::default()
        };
        next_section.page.columns = 3;
        doc.sections.push(next_section);

        let placed = place_doc(&doc, &ApproxFontMetrics);
        let naive = crate::NaiveLayout
            .layout(&doc, &ApproxFontMetrics)
            .expect("layout");
        let mapped = block_pages(&doc, &ApproxFontMetrics);
        assert_eq!(placed.pages.len(), naive.pages.len());
        assert_eq!(mapped.len(), 2);
        assert!(placed.pages[0]
            .glyphs
            .iter()
            .any(|glyph| glyph.x >= 4_000.0));
        assert!(placed.pages[0]
            .glyphs
            .iter()
            .any(|glyph| (1_500.0..4_000.0).contains(&glyph.x)));
        assert!(placed.pages.len() >= 3, "page break + section transition");
        assert!(placed.pages[1]
            .glyphs
            .iter()
            .any(|glyph| glyph.x >= 4_000.0));
        assert!(placed.pages[1].glyphs.iter().any(|glyph| glyph.x < 1_000.0));
    }

    #[test]
    fn page_number_decoration_does_not_change_pagination_or_body_geometry() {
        let mut doc = doc_with(vec![Block::Paragraph(para(
            "가\n나\n다\n라\n마\n바\n사\n아",
        ))]);
        doc.sections[0].page = PageSetup {
            width: 5_000,
            height: 3_000,
            margin_left: 500,
            margin_right: 500,
            margin_top: 500,
            margin_bottom: 500,
            margin_header: 100,
            margin_footer: 100,
            ..PageSetup::default()
        };
        let without = place_doc(&doc, &ApproxFontMetrics);
        doc.sections[0].page_number = Some(PageNumberDecoration {
            start: std::num::NonZeroU16::new(7).unwrap(),
            format: PageNumberFormat::LatinUpper,
            position: PageNumberPosition::BottomCenter,
            prefix: Some('['),
            suffix: Some(']'),
            dash: Some('-'),
        });

        let placed = place_doc(&doc, &ApproxFontMetrics);
        let naive = crate::NaiveLayout
            .layout(&doc, &ApproxFontMetrics)
            .expect("page-number decoration keeps layout valid");
        assert_eq!(placed.pages.len(), without.pages.len());
        assert_eq!(placed.pages.len(), naive.pages.len());
        assert!(placed.pages.len() >= 2);
        for (before, after) in without.pages.iter().zip(&placed.pages) {
            assert_eq!(before.rects.len(), after.rects.len());
            assert_eq!(before.tables.len(), after.tables.len());
            assert_eq!(before.images.len(), after.images.len());
            assert!(after.glyphs.len() > before.glyphs.len());
        }
        let first_footer = placed.pages[0]
            .glyphs
            .iter()
            .filter(|glyph| glyph.origin == PlacedGlyphOrigin::PageDecoration)
            .map(|glyph| glyph.ch)
            .collect::<String>();
        let second_footer = placed.pages[1]
            .glyphs
            .iter()
            .filter(|glyph| glyph.origin == PlacedGlyphOrigin::PageDecoration)
            .map(|glyph| glyph.ch)
            .collect::<String>();
        assert_eq!(first_footer, "- [G] -");
        assert_eq!(second_footer, "- [H] -");
    }

    #[test]
    fn page_number_formats_are_deterministic_and_bounded() {
        assert_eq!(format_page_number(20, PageNumberFormat::CircledDigit), "⑳");
        assert_eq!(format_page_number(21, PageNumberFormat::CircledDigit), "21");
        assert_eq!(format_page_number(14, PageNumberFormat::RomanUpper), "XIV");
        assert_eq!(format_page_number(14, PageNumberFormat::RomanLower), "xiv");
        assert_eq!(format_page_number(27, PageNumberFormat::LatinUpper), "AA");
        assert_eq!(format_page_number(27, PageNumberFormat::LatinLower), "aa");
    }

    #[test]
    fn page_number_positions_map_to_bands_and_duplex_edges() {
        let decoration = |position| PageNumberDecoration {
            start: std::num::NonZeroU16::MIN,
            format: PageNumberFormat::Digit,
            position,
            prefix: None,
            suffix: None,
            dash: None,
        };
        let placed = |position, number| {
            let mut page = PlacedPage::default();
            place_page_number(
                &mut page,
                decoration(position),
                number,
                &ApproxFontMetrics,
                100.0,
                600.0,
                200.0,
                100.0,
                3_000.0,
            );
            page.glyphs.first().map(|glyph| (glyph.x, glyph.baseline))
        };

        let top_left = placed(PageNumberPosition::TopLeft, 1).unwrap();
        let top_center = placed(PageNumberPosition::TopCenter, 1).unwrap();
        let top_right = placed(PageNumberPosition::TopRight, 1).unwrap();
        let bottom_left = placed(PageNumberPosition::BottomLeft, 1).unwrap();
        let bottom_center = placed(PageNumberPosition::BottomCenter, 1).unwrap();
        let bottom_right = placed(PageNumberPosition::BottomRight, 1).unwrap();
        assert!(top_left.0 < top_center.0 && top_center.0 < top_right.0);
        assert!(bottom_left.0 < bottom_center.0 && bottom_center.0 < bottom_right.0);
        assert_eq!(top_left.1, top_center.1);
        assert_eq!(top_center.1, top_right.1);
        assert_eq!(bottom_left.1, bottom_center.1);
        assert_eq!(bottom_center.1, bottom_right.1);
        assert!(top_left.1 < bottom_left.1);
        // #637: 아래쪽 번호의 기준선 = 아래 여백 선(3,000) − 0.25 em.
        assert_eq!(
            bottom_center.1,
            3_000.0 - PAGE_NUMBER_BOTTOM_GAP_EM * 1_000.0
        );
        assert!(placed(PageNumberPosition::None, 1).is_none());
        assert_eq!(
            placed(PageNumberPosition::OutsideTop, 1).unwrap().0,
            top_right.0
        );
        assert_eq!(
            placed(PageNumberPosition::OutsideTop, 2).unwrap().0,
            top_left.0
        );
        assert_eq!(
            placed(PageNumberPosition::InsideBottom, 1).unwrap().0,
            bottom_left.0
        );
        assert_eq!(
            placed(PageNumberPosition::InsideBottom, 2).unwrap().0,
            bottom_right.0
        );
    }

    #[test]
    fn page_number_restart_is_scoped_to_each_section() {
        let mut doc = doc_with(vec![Block::Paragraph(para("가"))]);
        doc.sections[0].page = PageSetup {
            width: 5_000,
            height: 3_000,
            margin_left: 500,
            margin_right: 500,
            margin_top: 500,
            margin_bottom: 500,
            margin_header: 100,
            margin_footer: 100,
            ..PageSetup::default()
        };
        let number = PageNumberDecoration {
            start: std::num::NonZeroU16::MIN,
            format: PageNumberFormat::Digit,
            position: PageNumberPosition::BottomCenter,
            prefix: None,
            suffix: None,
            dash: None,
        };
        doc.sections[0].page_number = Some(number);
        let restarted = PageNumberDecoration {
            start: std::num::NonZeroU16::new(7).unwrap(),
            ..number
        };
        doc.sections.push(Section {
            blocks: vec![Block::Paragraph(para("나"))],
            page: doc.sections[0].page,
            page_number: Some(restarted),
            ..Section::default()
        });

        let placed = place_doc(&doc, &ApproxFontMetrics);
        assert_eq!(placed.pages.len(), 2);
        let footer_text = |page: &PlacedPage| {
            page.glyphs
                .iter()
                .filter(|glyph| glyph.origin == PlacedGlyphOrigin::PageDecoration)
                .map(|glyph| glyph.ch)
                .collect::<String>()
        };
        assert_eq!(footer_text(&placed.pages[0]), "1");
        assert_eq!(footer_text(&placed.pages[1]), "7");
    }

    fn nz(value: u16) -> std::num::NonZeroU16 {
        std::num::NonZeroU16::new(value).unwrap()
    }

    fn digit_number() -> PageNumberDecoration {
        PageNumberDecoration {
            start: std::num::NonZeroU16::MIN,
            format: PageNumberFormat::Digit,
            position: PageNumberPosition::BottomCenter,
            prefix: None,
            suffix: None,
            dash: None,
        }
    }

    /// The page-number glyphs of each page, in order (`""` = none drawn).
    fn page_number_texts(placed: &PlacedDoc) -> Vec<String> {
        placed
            .pages
            .iter()
            .map(|page| {
                page.glyphs
                    .iter()
                    .filter(|glyph| glyph.origin == PlacedGlyphOrigin::PageDecoration)
                    .map(|glyph| glyph.ch)
                    .collect()
            })
            .collect()
    }

    fn body_glyphs(placed: &PlacedDoc) -> Vec<Vec<(i64, i64, char)>> {
        placed
            .pages
            .iter()
            .map(|page| {
                page.glyphs
                    .iter()
                    .filter(|glyph| glyph.origin != PlacedGlyphOrigin::PageDecoration)
                    .map(|glyph| {
                        (
                            glyph.x.round() as i64,
                            glyph.baseline.round() as i64,
                            glyph.ch,
                        )
                    })
                    .collect()
            })
            .collect()
    }

    #[test]
    fn page_number_plan_follows_hancom_restart_hide_and_show_rules() {
        use PageNumberMark::{Hide, Restart, Show};
        let one = std::num::NonZeroU16::MIN;
        let plan =
            |count, marks: &[(usize, PageNumberMark)]| page_number_plan(10, count, one, marks);
        assert_eq!(plan(3, &[]), vec![Some(1), Some(2), Some(3)]);
        // 쪽 중간의 새 번호 + 감춘 쪽도 센다: 한컴 `1 2 1 2 3 4 5 · 7`.
        assert_eq!(
            plan(9, &[(12, Restart(one)), (17, Hide)]),
            [1, 2, 1, 2, 3, 4, 5, 0, 7]
                .map(|n| (n != 0).then_some(n))
                .to_vec()
        );
        // 표지 · 목차를 감추고 본문에서 1로: 한컴 `· 2 · 1 2`.
        assert_eq!(
            plan(5, &[(10, Hide), (12, Hide), (13, Restart(one))]),
            vec![None, Some(2), None, Some(1), Some(2)]
        );
        // 쪽 번호 위치가 셋째 쪽에 놓이면 그 앞 쪽은 비운다(번호는 센다).
        assert_eq!(plan(4, &[(12, Show)]), vec![None, None, Some(3), Some(4)]);
        // Show 가 여럿이면 가장 이른 쪽부터. 한 쪽에 새 번호가 여럿이면 문서 순서의 마지막.
        assert_eq!(
            plan(
                3,
                &[
                    (12, Show),
                    (11, Show),
                    (11, Restart(nz(5))),
                    (11, Restart(nz(8)))
                ]
            ),
            vec![None, Some(8), Some(9)]
        );
        // 시작 번호는 구역 값에서.
        assert_eq!(page_number_plan(0, 2, nz(7), &[]), vec![Some(7), Some(8)]);
    }

    #[test]
    fn page_number_marks_take_effect_on_the_page_holding_the_paragraph() {
        // 넘침으로 다음 쪽에 밀린 문단 — 표지는 첫 줄이 놓인 쪽(= block_pages 의 쪽)에서 효력을 낸다.
        let mut marked = para("사");
        marked.page_number_marks = vec![PageNumberMark::Restart(nz(5))];
        let mut hidden = para("자");
        hidden.page_break_before = true;
        hidden.page_number_marks = vec![PageNumberMark::Hide];
        let mut doc = doc_with(vec![
            Block::Paragraph(para("가\n나\n다\n라\n마\n바")),
            Block::Paragraph(marked),
            Block::Paragraph(para("아")),
            Block::Paragraph(hidden),
            Block::Paragraph(para("차")),
        ]);
        doc.sections[0].page = PageSetup {
            width: 5_000,
            height: 3_000,
            margin_left: 500,
            margin_right: 500,
            margin_top: 500,
            margin_bottom: 500,
            margin_header: 100,
            margin_footer: 100,
            ..PageSetup::default()
        };
        doc.sections[0].page_number = Some(digit_number());
        let mut unmarked = doc.clone();
        for block in &mut unmarked.sections[0].blocks {
            if let Block::Paragraph(paragraph) = block {
                paragraph.page_number_marks.clear();
            }
        }

        let placed = place_doc(&doc, &ApproxFontMetrics);
        let marked_page = block_pages(&doc, &ApproxFontMetrics)[0][1];
        let hidden_page = block_pages(&doc, &ApproxFontMetrics)[0][3];
        assert!(
            marked_page >= 1,
            "the marked paragraph must start past page 1"
        );
        let texts = page_number_texts(&placed);
        let expected: Vec<String> = (0..placed.pages.len())
            .map(|page| {
                if page == hidden_page {
                    String::new()
                } else if page < marked_page {
                    (page + 1).to_string()
                } else {
                    (5 + page - marked_page).to_string()
                }
            })
            .collect();
        assert_eq!(texts, expected);

        // 꾸밈만 바뀐다: 쪽 수 · 본문 글자 위치는 표지가 없을 때와 같고 NaiveLayout 과도 같다.
        let without = place_doc(&unmarked, &ApproxFontMetrics);
        assert_eq!(placed.pages.len(), without.pages.len());
        assert_eq!(body_glyphs(&placed), body_glyphs(&without));
        let naive = crate::NaiveLayout
            .layout(&doc, &ApproxFontMetrics)
            .expect("marks keep layout valid");
        assert_eq!(placed.pages.len(), naive.pages.len());
        assert_eq!(
            page_number_texts(&without),
            (1..=without.pages.len())
                .map(|n| n.to_string())
                .collect::<Vec<_>>()
        );
    }

    /// 다단 흐름(`place_doc_columns`)도 같은 표지 규칙을 따른다.
    #[test]
    fn page_number_marks_apply_in_the_column_flow_lane() {
        let columns = ColumnLayout {
            widths: vec![2_000, 2_000],
            gaps: vec![500],
            ..ColumnLayout::default()
        };
        let mut first = para("가\n나\n다\n라\n마\n바\n사\n아\n자\n차\n카\n타");
        first.column_layout_before = Some(columns);
        let mut marked = para("표지");
        marked.page_number_marks = vec![PageNumberMark::Restart(nz(5))];
        let mut doc = doc_with(vec![
            Block::Paragraph(first),
            Block::Paragraph(para("가\n나\n다\n라\n마\n바\n사\n아\n자\n차\n카\n타")),
            Block::Paragraph(marked),
        ]);
        doc.sections[0].page = PageSetup {
            width: 4_500,
            height: 3_000,
            margin_left: 0,
            margin_right: 0,
            margin_top: 500,
            margin_bottom: 500,
            margin_header: 100,
            margin_footer: 100,
            ..PageSetup::default()
        };
        doc.sections[0].page_number = Some(digit_number());
        assert!(crate::uses_column_flow(&doc));
        let placed = place_doc(&doc, &ApproxFontMetrics);
        let marked_page = block_pages(&doc, &ApproxFontMetrics)[0][2];
        assert!(
            marked_page >= 1,
            "the marked paragraph must start past page 1"
        );
        let expected: Vec<String> = (0..placed.pages.len())
            .map(|page| {
                if page < marked_page {
                    (page + 1).to_string()
                } else {
                    (5 + page - marked_page).to_string()
                }
            })
            .collect();
        assert_eq!(page_number_texts(&placed), expected);
    }

    /// 둘째 구역 첫 문단의 새 번호 표지는 조판 단계에서 그 구역 첫 쪽의 번호가 된다(구역마다 따로 센다).
    #[test]
    fn a_restart_mark_on_a_later_sections_first_paragraph_numbers_its_first_page() {
        let mut doc = doc_with_page(vec![Block::Paragraph(para("가"))], 10_000);
        doc.sections[0].page_number = Some(digit_number());
        let mut first = para("나");
        first.page_number_marks = vec![PageNumberMark::Restart(nz(5))];
        let mut second = doc.sections[0].clone();
        second.blocks = vec![
            Block::Paragraph(first),
            Block::Paragraph(para("다")),
            Block::Table(fixed_height_table(6, 3000, false)),
        ];
        doc.sections.push(second);
        let placed = place_doc(&doc, &ApproxFontMetrics);
        // 첫 구역 1쪽, 둘째 구역은 5 부터 이어 센다(그 구역이 세 쪽).
        assert_eq!(page_number_texts(&placed), ["1", "5", "6", "7"]);
        assert!(placed.page_number_off.is_empty());
    }

    /// 승격된 1×1 틀(`ptr::eq` 의 else 쪽): 바깥 칸의 글자 없는 문단 표지는 안쪽 표 첫 행의 쪽에서,
    /// 안쪽 표 칸의 표지는 그 행의 쪽에서 효력을 낸다.
    #[test]
    fn page_number_marks_in_a_promoted_frame_table_use_the_inner_rows() {
        let frame = |outer: Option<PageNumberMark>, inner_row: Option<(usize, PageNumberMark)>| {
            let mut inner = fixed_height_table(6, 3000, false);
            if let Some((row, mark)) = inner_row {
                if let Some(Block::Paragraph(paragraph)) = inner.cells[row].blocks.first_mut() {
                    paragraph.page_number_marks = vec![mark];
                }
            }
            let mut host = para("");
            host.page_number_marks = outer.into_iter().collect();
            let table = Table {
                rows: 1,
                cols: 1,
                cells: vec![Cell {
                    blocks: vec![Block::Paragraph(host), Block::Table(inner)],
                    ..Default::default()
                }],
                col_widths: vec![1],
                ..Default::default()
            };
            assert!(
                crate::unwrap_frame_table(&table).is_some(),
                "a frame wrapper"
            );
            let mut doc = doc_with_page(vec![Block::Table(table)], 10_000);
            doc.sections[0].page_number = Some(digit_number());
            let placed = place_doc(&doc, &ApproxFontMetrics);
            assert!(
                placed.page_number_off.is_empty(),
                "{:?}",
                placed.page_number_off
            );
            page_number_texts(&placed)
        };
        assert_eq!(frame(None, None), ["1", "2"]);
        assert_eq!(
            frame(Some(PageNumberMark::Restart(nz(9))), None),
            ["9", "10"]
        );
        assert_eq!(
            frame(None, Some((4, PageNumberMark::Restart(nz(20))))),
            ["1", "20"]
        );
        assert_eq!(frame(None, Some((5, PageNumberMark::Hide))), ["1", ""]);
    }

    #[test]
    fn page_number_marks_in_table_cells_use_the_rows_fragment_page() {
        let marked_table = |row: usize, mark: PageNumberMark| {
            let mut table = fixed_height_table(6, 3000, false);
            for cell in &mut table.cells {
                if cell.row == row {
                    if let Some(Block::Paragraph(paragraph)) = cell.blocks.first_mut() {
                        paragraph.page_number_marks = vec![mark];
                    }
                }
            }
            table
        };
        let numbered = |table: Table| {
            let mut doc = doc_with_page(vec![Block::Table(table)], 10_000);
            doc.sections[0].page_number = Some(digit_number());
            page_number_texts(&place_doc(&doc, &ApproxFontMetrics))
        };
        assert_eq!(numbered(fixed_height_table(6, 3000, false)), ["1", "2"]);
        // 넷째 · 다섯째 행은 둘째 쪽 조각에 있다.
        assert_eq!(
            numbered(marked_table(4, PageNumberMark::Restart(nz(9)))),
            ["1", "9"]
        );
        assert_eq!(
            numbered(marked_table(1, PageNumberMark::Restart(nz(9)))),
            ["9", "10"]
        );
        assert_eq!(numbered(marked_table(5, PageNumberMark::Hide)), ["1", ""]);

        // 표 앵커 문단(높이 없음)의 표지는 바로 뒤 표의 첫 조각 쪽에서.
        let mut anchor = para("");
        anchor.is_table_anchor = true;
        anchor.page_number_marks = vec![PageNumberMark::Hide];
        let mut doc = doc_with_page(
            vec![
                Block::Paragraph(anchor),
                Block::Table(fixed_height_table(6, 3000, false)),
            ],
            10_000,
        );
        doc.sections[0].page_number = Some(digit_number());
        assert_eq!(
            page_number_texts(&place_doc(&doc, &ApproxFontMetrics)),
            ["", "2"]
        );

        // HWPX 순서 `[표, 앵커]`: 앵커의 원본 범위가 앞 표를 품으면 그 표의 첫 조각 쪽에서.
        let mut owned = fixed_height_table(6, 3000, false);
        owned.src_span = Some((10, 20));
        let mut host = para("");
        host.is_table_anchor = true;
        host.source = Some(ParaSource {
            span: (0, 30),
            ..Default::default()
        });
        host.page_number_marks = vec![PageNumberMark::Restart(nz(4))];
        let mut doc = doc_with_page(
            vec![
                Block::Paragraph(para("앞")),
                Block::Table(owned),
                Block::Paragraph(host),
            ],
            10_000,
        );
        doc.sections[0].page_number = Some(digit_number());
        assert_eq!(
            page_number_texts(&place_doc(&doc, &ApproxFontMetrics)),
            ["4", "5", "6"]
        );

        // 놓인 쪽을 찾지 못하는 표지(없는 행)는 그 구역의 쪽 번호를 끈다 — 틀린 번호보다 없는 번호.
        let mut orphan = fixed_height_table(6, 3000, false);
        orphan.cells[5].row = 99;
        if let Some(Block::Paragraph(paragraph)) = orphan.cells[5].blocks.first_mut() {
            paragraph.page_number_marks = vec![PageNumberMark::Restart(nz(9))];
        }
        assert_eq!(numbered(orphan.clone()), ["", ""]);
        // 그리고 조용히 넘기지 않는다 — 이유가 PlacedDoc 에 남는다.
        let mut doc = doc_with_page(vec![Block::Table(orphan)], 10_000);
        doc.sections[0].page_number = Some(digit_number());
        assert_eq!(
            place_doc(&doc, &ApproxFontMetrics).page_number_off,
            vec![PageNumberOffNotice {
                section: 0,
                first_page: 0,
                reason: PageNumberOff::UnplacedMark,
            }]
        );
        // 원본을 읽으며 끈 이유도 같은 목록으로 모인다(쪽 번호 없는 구역은 목록에 없다).
        let mut doc = doc_with_page(vec![Block::Paragraph(para("가"))], 10_000);
        doc.sections.push(Section {
            blocks: vec![Block::Paragraph(para("나"))],
            page: doc.sections[0].page,
            page_number_off: Some(PageNumberOff::ContinuesPreviousSection),
            ..Section::default()
        });
        assert_eq!(
            place_doc(&doc, &ApproxFontMetrics).page_number_off,
            vec![PageNumberOffNotice {
                section: 1,
                first_page: 1,
                reason: PageNumberOff::ContinuesPreviousSection,
            }]
        );
    }

    #[test]
    fn hwp5_landscape_section_gets_swapped_page_box() {
        let mut doc = doc_with(vec![Block::Paragraph(para("가로"))]);
        doc.sections[0].page = PageSetup {
            width: 59528,
            height: 84188,
            landscape: true,
            margin_left: 1000,
            margin_right: 1000,
            margin_top: 1000,
            margin_bottom: 1000,
            ..Default::default()
        };
        let placed = place_doc(&doc, &crate::ApproxFontMetrics);
        assert_eq!(placed.pages.len(), 1);
        assert!(
            placed.pages[0].width > placed.pages[0].height,
            "landscape must paint a wide page, got {}×{}",
            placed.pages[0].width,
            placed.pages[0].height
        );
        let naive = crate::NaiveLayout
            .layout(&doc, &crate::ApproxFontMetrics)
            .unwrap();
        assert_eq!(naive.pages.len(), 1);
        assert_eq!(naive.pages[0].width, placed.pages[0].width);
        assert_eq!(naive.pages[0].height, placed.pages[0].height);
    }

    /// PR #46 review: landscape guides subtract from `display_paper`, not the unswapped box.
    #[test]
    fn landscape_margin_guides_match_display_paper_and_body_box() {
        let mut doc = doc_with(vec![Block::Paragraph(para("가로"))]);
        doc.sections[0].page = PageSetup {
            width: 59528,
            height: 84188,
            landscape: true,
            margin_left: 1000,
            margin_right: 2000,
            margin_top: 3000,
            margin_bottom: 4000,
            margin_header: 1500,
            margin_footer: 2500,
            margin_gutter: 500,
            ..Default::default()
        };
        let placed = place_doc(&doc, &crate::ApproxFontMetrics);
        assert_eq!(placed.pages.len(), 1);
        let pg = &placed.pages[0];
        let (pw, ph) = crate::display_paper(&doc.sections[0].page);
        let (ml, mt, bw, bh) = crate::body_box(&doc.sections[0].page);
        assert_eq!(pg.width, pw as f64);
        assert_eq!(pg.height, ph as f64);
        assert!(
            pg.margin_right > 0.0,
            "landscape right guide must stay positive, got {}",
            pg.margin_right
        );
        assert_eq!(pg.margin_left, ml);
        assert_eq!(pg.margin_top, mt);
        assert_eq!(
            pg.margin_left + bw + pg.margin_right,
            pw as f64,
            "left+body_w+right must equal display width"
        );
        assert_eq!(
            pg.margin_top + bh + pg.margin_bottom,
            ph as f64,
            "top+body_h+bottom must equal display height"
        );
    }

    #[test]
    fn header_decoration_paints_in_header_band_without_extra_pages() {
        let mut doc = doc_with(vec![Block::Paragraph(para("본문"))]);
        doc.sections[0].page = PageSetup {
            width: 59528,
            height: 84188,
            margin_left: 2000,
            margin_right: 2000,
            margin_top: 4000,
            margin_bottom: 2000,
            margin_header: 2000,
            margin_footer: 2000,
            ..Default::default()
        };
        doc.sections[0].decorations.push(PageDecoration {
            kind: DecoKind::Header,
            apply: ApplyPage::Both,
            blocks: vec![Block::Paragraph(para("제목표"))],
            from_source: false,
        });
        let placed = place_doc(&doc, &crate::ApproxFontMetrics);
        assert_eq!(placed.pages.len(), 1);
        let header_glyphs: Vec<_> = placed.pages[0]
            .glyphs
            .iter()
            .filter(|g| g.baseline < 6000.0)
            .collect();
        assert!(
            !header_glyphs.is_empty(),
            "header band must contain glyphs, got {:?}",
            placed.pages[0]
                .glyphs
                .iter()
                .map(|g| (g.ch, g.baseline))
                .collect::<Vec<_>>()
        );
        assert!(
            header_glyphs.iter().any(|g| g.ch == '제' || g.ch == '목'),
            "title text must appear in the header band"
        );
    }

    /// PR #46 review: next-section decorations must not paint on the previous section's last page.
    #[test]
    fn later_section_header_does_not_paint_on_prior_section_last_page() {
        fn page() -> PageSetup {
            PageSetup {
                width: 59528,
                height: 84188,
                margin_left: 2000,
                margin_right: 2000,
                margin_top: 4000,
                margin_bottom: 2000,
                margin_header: 2000,
                margin_footer: 2000,
                ..Default::default()
            }
        }
        fn header(text: &str) -> PageDecoration {
            PageDecoration {
                kind: DecoKind::Header,
                apply: ApplyPage::Both,
                blocks: vec![Block::Paragraph(para(text))],
                from_source: false,
            }
        }
        let mut doc = SemanticDoc::default();
        doc.char_shapes.push(CharShape::default());
        doc.para_shapes.push(ParaShape::default());
        let mut first_second = para("본문계속");
        first_second.page_break_before = true;
        doc.sections.push(Section {
            page: page(),
            blocks: vec![
                Block::Paragraph(para("본문하나")),
                Block::Paragraph(first_second),
            ],
            decorations: vec![header("甲머리")],
            ..Default::default()
        });
        doc.sections.push(Section {
            page: page(),
            blocks: vec![Block::Paragraph(para("본문둘"))],
            decorations: vec![header("乙머리")],
            ..Default::default()
        });

        let placed = place_doc(&doc, &crate::ApproxFontMetrics);
        assert_eq!(placed.pages.len(), 3, "2 body pages + 1 next-section page");
        let header_chars = |pg: &PlacedPage| -> String {
            pg.glyphs
                .iter()
                .filter(|g| g.baseline < 6000.0)
                .map(|g| g.ch)
                .collect()
        };
        let last_of_first = header_chars(&placed.pages[1]);
        assert!(
            last_of_first.contains('甲'),
            "section 1 last page must keep its own header, got {last_of_first}"
        );
        assert!(
            !last_of_first.contains('乙'),
            "section 1 last page must not carry section 2 header, got {last_of_first}"
        );
        let first_of_second = header_chars(&placed.pages[2]);
        assert!(
            first_of_second.contains('乙'),
            "section 2 first page must paint its header, got {first_of_second}"
        );
        let naive = crate::NaiveLayout
            .layout(&doc, &crate::ApproxFontMetrics)
            .unwrap();
        assert_eq!(naive.pages.len(), placed.pages.len(), "LOCKSTEP");
    }

    fn title_table(text: &str) -> Table {
        Table {
            rows: 1,
            cols: 1,
            cells: vec![Cell {
                row: 0,
                col: 0,
                blocks: vec![Block::Paragraph(para(text))],
                ..Default::default()
            }],
            col_widths: vec![10_000],
            stored_row_heights: vec![2000],
            row_heights: vec![2000],
            ..Default::default()
        }
    }

    /// #42 / T0: 머리말 **표**가 머리말 밴드에 그려지고 본문 쪽수는 늘지 않는다.
    #[test]
    fn header_table_paints_in_header_band_without_extra_pages() {
        let mut doc = doc_with(vec![Block::Paragraph(para("본문"))]);
        doc.sections[0].page = PageSetup {
            width: 59528,
            height: 84188,
            margin_left: 2000,
            margin_right: 2000,
            margin_top: 4000,
            margin_bottom: 2000,
            margin_header: 2000,
            margin_footer: 2000,
            ..Default::default()
        };
        doc.sections[0].decorations.push(PageDecoration {
            kind: DecoKind::Header,
            apply: ApplyPage::Both,
            blocks: vec![Block::Table(title_table("제목표"))],
            from_source: false,
        });
        let placed = place_doc(&doc, &crate::ApproxFontMetrics);
        assert_eq!(
            placed.pages.len(),
            1,
            "머리말 표는 본문 쪽을 늘리면 안 된다"
        );
        assert!(
            !placed.pages[0].tables.is_empty(),
            "머리말 표가 배치되어야 한다"
        );
        let header_tables: Vec<_> = placed.pages[0]
            .tables
            .iter()
            .filter(|t| t.y < 6000.0)
            .collect();
        assert!(
            !header_tables.is_empty(),
            "표가 머리말 밴드에 있어야 한다, tables={:?}",
            placed.pages[0]
                .tables
                .iter()
                .map(|t| (t.x, t.y, t.w, t.h))
                .collect::<Vec<_>>()
        );
        let naive = crate::NaiveLayout
            .layout(&doc, &crate::ApproxFontMetrics)
            .unwrap();
        assert_eq!(naive.pages.len(), placed.pages.len(), "LOCKSTEP");
    }

    /// #42 / T0: 폼 체크박스 표식은 글리프로 보여야 한다 (rhwp 무관 IR 픽스처).
    #[test]
    fn form_checkbox_marks_paint_as_glyphs() {
        let doc = doc_with(vec![
            Block::Paragraph(para("☐ 공연제작")),
            Block::Paragraph(para("☑ 완료")),
        ]);
        let placed = place_doc(&doc, &crate::ApproxFontMetrics);
        let chars: String = placed.pages[0].glyphs.iter().map(|g| g.ch).collect();
        assert!(chars.contains('☐'), "empty checkbox missing in {chars}");
        assert!(chars.contains('☑'), "checked checkbox missing in {chars}");
        assert!(chars.contains('공'), "caption missing in {chars}");
    }

    /// #42 / T0: 세로 6쪽 + 가로 1쪽 = 7쪽. 머리말 표를 붙여도 7==7, LOCKSTEP.
    #[test]
    fn mixed_orientation_and_header_table_keep_seven_pages() {
        let portrait = PageSetup {
            width: 59528,
            height: 84188,
            landscape: false,
            margin_left: 2000,
            margin_right: 2000,
            margin_top: 4000,
            margin_bottom: 2000,
            margin_header: 2000,
            margin_footer: 2000,
            ..Default::default()
        };
        let landscape = PageSetup {
            width: 59528,
            height: 84188,
            landscape: true,
            ..portrait
        };
        let header = PageDecoration {
            kind: DecoKind::Header,
            apply: ApplyPage::Both,
            blocks: vec![Block::Table(title_table("제목표"))],
            from_source: false,
        };
        let mut doc = SemanticDoc::default();
        doc.char_shapes.push(CharShape::default());
        doc.para_shapes.push(ParaShape::default());
        let portrait_blocks: Vec<Block> = (0..6)
            .map(|i| {
                let mut p = para(&format!("세로{i}"));
                p.page_break_before = i > 0;
                Block::Paragraph(p)
            })
            .collect();
        doc.sections.push(Section {
            page: portrait,
            blocks: portrait_blocks,
            decorations: vec![header.clone()],
            ..Default::default()
        });
        doc.sections.push(Section {
            page: landscape,
            blocks: vec![Block::Paragraph(para("가로"))],
            decorations: vec![header],
            ..Default::default()
        });

        let placed = place_doc(&doc, &crate::ApproxFontMetrics);
        assert_eq!(placed.pages.len(), 7, "7==7 body pages");
        assert!(
            placed.pages[0].height > placed.pages[0].width,
            "first pages stay portrait"
        );
        assert!(
            placed.pages[6].width > placed.pages[6].height,
            "last page must swap to landscape, got {}×{}",
            placed.pages[6].width,
            placed.pages[6].height
        );
        assert!(
            placed
                .pages
                .iter()
                .all(|p| p.tables.iter().any(|t| t.y < 6000.0)),
            "every page should paint the header table"
        );
        let naive = crate::NaiveLayout
            .layout(&doc, &crate::ApproxFontMetrics)
            .unwrap();
        assert_eq!(naive.pages.len(), 7, "LOCKSTEP 7==7");
        assert_eq!(naive.pages[6].width, placed.pages[6].width);
        assert_eq!(naive.pages[6].height, placed.pages[6].height);
    }

    fn one_cell_table(margin: i32) -> Table {
        Table {
            rows: 1,
            cols: 1,
            cells: vec![Cell {
                row: 0,
                col: 0,
                blocks: vec![Block::Paragraph(para("가"))],
                ..Default::default()
            }],
            col_widths: vec![1],
            outer_margin_top: margin,
            outer_margin_bottom: margin,
            ..Default::default()
        }
    }

    fn bottom_table_y(margin: i32) -> f64 {
        let doc = doc_with(vec![
            Block::Table(one_cell_table(margin)),
            Block::Table(one_cell_table(margin)),
        ]);
        let placed = place_doc(&doc, &ApproxFontMetrics);
        // The bottom-most rect's y is the 2nd table's border top.
        placed.pages[0]
            .rects
            .iter()
            .map(|r| r.y)
            .fold(0.0, f64::max)
    }

    /// 이슈 074 회귀: 행마다 열 경계가 다른(ragged) 표는 **저장된 셀 실폭**으로 눕힌다.
    /// 열 격자 근사를 쓰면 r1 의 두 칸이 5:5 로 잘려 실폭(8:2)과 어긋나고, 좁아진 칸의 글이
    /// 두 배로 줄바꿈돼 행이 부푼다.
    #[test]
    fn ragged_rows_use_stored_cell_widths() {
        let mut t = Table {
            rows: 2,
            cols: 2,
            col_widths: vec![5000, 5000], // 격자 근사: 5:5
            ..Default::default()
        };
        // r0 은 격자와 같은 5:5, r1 은 실제로 8:2 (한글 표는 이런 게 흔하다).
        for (row, (w0, w1)) in [(0usize, (5000, 5000)), (1, (8000, 2000))] {
            t.cells.push(Cell {
                row,
                col: 0,
                blocks: vec![Block::Paragraph(para("가"))],
                width: Some(w0),
                ..Default::default()
            });
            t.cells.push(Cell {
                row,
                col: 1,
                blocks: vec![Block::Paragraph(para("나"))],
                width: Some(w1),
                ..Default::default()
            });
        }
        let boxes = cell_boxes(&t, 10000.0).expect("모든 셀에 실폭이 있으면 상자를 만든다");
        let xs = column_offsets(&t, 10000.0);
        // r1 의 첫 칸은 8000, 둘째 칸은 2000 이어야 한다(격자였다면 둘 다 5000).
        let boxes = Some(boxes);
        assert_eq!(cell_box_at(&t, &boxes, &xs, 2).1, 8000.0);
        assert_eq!(cell_box_at(&t, &boxes, &xs, 3), (8000.0, 2000.0));
        // 실폭이 하나라도 없으면 격자로 되돌아간다(합성/삽입 셀 안전망).
        let mut partial = t.clone();
        partial.cells[3].width = None;
        assert!(cell_boxes(&partial, 10000.0).is_none());
        let xs2 = column_offsets(&partial, 10000.0);
        assert_eq!(cell_box_at(&partial, &None, &xs2, 3), (5000.0, 5000.0));

        // 사용자가 열 너비를 드래그해 바꿨으면(`SetTableColWidths` → geometry_edited) **격자가 진실**이다.
        // 파싱 당시의 셀 실폭을 계속 쓰면 열 경계 드래그가 화면에 반영되지 않는다(031 무반영 버그).
        let mut resized = t.clone();
        resized.geometry_edited = true;
        resized.col_widths = vec![7000, 3000]; // 드래그 결과 = 7:3
        assert!(
            cell_boxes(&resized, 10000.0).is_none(),
            "편집된 표는 격자를 쓴다"
        );
        let xs3 = column_offsets(&resized, 10000.0);
        assert_eq!(cell_box_at(&resized, &None, &xs3, 0), (0.0, 7000.0));
        assert_eq!(cell_box_at(&resized, &None, &xs3, 1), (7000.0, 3000.0));
    }

    #[test]
    fn block_pages_agrees_with_place_doc_pagination() {
        // Two paragraphs + a table; block_pages must give one page index per block, all within the
        // page count place_doc produces, monotonically non-decreasing in reading order.
        let mut t = Table {
            rows: 1,
            cols: 1,
            col_widths: vec![1],
            ..Default::default()
        };
        t.cells.push(Cell {
            row: 0,
            col: 0,
            blocks: vec![Block::Paragraph(para("셀"))],
            ..Default::default()
        });
        let doc = doc_with(vec![
            Block::Paragraph(para("첫 문단")),
            Block::Table(t),
            Block::Paragraph(para("끝 문단")),
        ]);
        let placed = place_doc(&doc, &ApproxFontMetrics);
        let bp = block_pages(&doc, &ApproxFontMetrics);
        assert_eq!(bp.len(), 1, "one section");
        assert_eq!(bp[0].len(), 3, "one page index per block");
        let npages = placed.pages.len();
        assert!(
            bp[0].iter().all(|&p| p < npages),
            "every block page index is in range: {bp:?} of {npages}"
        );
        assert!(
            bp[0].windows(2).all(|w| w[0] <= w[1]),
            "block pages are non-decreasing in reading order"
        );
        // The last block's start page never exceeds the last page.
        assert_eq!(
            *bp[0].iter().max().unwrap(),
            npages - 1,
            "content reaches the last page"
        );
    }

    #[test]
    fn old_hangul_pua_is_full_width_and_draws_jamo_cluster() {
        use crate::layout_paragraph;
        // Empty doc just to supply char_shape[0]/para_shape[0] that `para()` references.
        let doc = doc_with(vec![]);
        // U+E1A7 (Hanyang-PUA 옛한글) → 첫가끝 ᄀᆞ (U+1100 U+119E) per the KTUG Public-Domain table.
        let p_old = para("\u{E1A7}나");
        let p_ref = para("가나");

        // (1) Drawing: the PUA char becomes the full-width metric proxy '가' carrying the jamo cluster;
        //     the following ordinary char is untouched (no cluster).
        let g = paragraph_glyphs(&p_old, &doc, &crate::ApproxFontMetrics);
        assert_eq!(g.len(), 2);
        assert_eq!(
            g[0].ch, '\u{AC00}',
            "ch is the metric proxy, not the raw PUA codepoint"
        );
        assert_eq!(
            g[0].cluster.as_deref(),
            Some("\u{1100}\u{119E}"),
            "draws the 첫가끝 자모 시퀀스"
        );
        assert_eq!(g[1].ch, '나');
        assert!(g[1].cluster.is_none(), "ordinary glyph carries no cluster");

        // (2) Lockstep width: an old-hangul syllable measures as ONE full-width cell, so a line with
        //     it is exactly as wide as the same line with a plain Hangul syllable — the gate-relevant
        //     advance is unchanged for a full-width cell.
        let w_old = layout_paragraph(&p_old, &doc, 1.0e9, &ApproxFontMetrics)[0].horz_size;
        let w_ref = layout_paragraph(&p_ref, &doc, 1.0e9, &ApproxFontMetrics)[0].horz_size;
        assert_eq!(w_old, w_ref, "옛한글 음절 = 전각 한 칸 (advance lockstep)");
    }

    /// A doc with one section whose page is `height` tall (no margins, wide body) — lets a test force a
    /// table to overflow with a known body height.
    fn doc_with_page(blocks: Vec<Block>, height: i32) -> SemanticDoc {
        let mut doc = SemanticDoc::default();
        doc.char_shapes.push(CharShape::default());
        doc.para_shapes.push(ParaShape::default());
        let mut sec = Section::default();
        sec.page.width = 60000;
        sec.page.height = height;
        sec.page.margin_left = 0;
        sec.page.margin_top = 0;
        sec.page.margin_right = 0;
        sec.page.margin_bottom = 0;
        sec.blocks = blocks;
        doc.sections.push(sec);
        doc
    }

    fn n_row_table(n: usize) -> Table {
        let cells = (0..n)
            .map(|r| Cell {
                row: r,
                col: 0,
                blocks: vec![Block::Paragraph(para("행"))],
                ..Default::default()
            })
            .collect();
        Table {
            rows: n,
            cols: 1,
            cells,
            col_widths: vec![1],
            ..Default::default()
        }
    }

    /// #534 / #613 — 정확값 고정 높이 칸(`geometry_edited` 또는 저장 줄 범위가 있는 표)에서 그리지 않은 줄을
    /// 그 자리에서 센다. 저장 줄 없는 `noAdjust="1"` 표는 바닥값으로 행이 자라므로 잘림 기록이 0 이다.
    #[test]
    fn a_clipped_fixed_height_cell_is_recorded_where_lines_are_skipped() {
        let tall_text = "가\n나\n다\n라\n마\n바\n사\n아\n자\n차";
        let mut clipped = fixed_height_table(1, 1000, false);
        clipped.cells[0].blocks = vec![Block::Paragraph(para(tall_text))];
        clipped.geometry_edited = true;
        let placed = place_doc(
            &doc_with_page(vec![Block::Table(clipped.clone())], 20_000),
            &ApproxFontMetrics,
        );
        assert_eq!(placed.pages.len(), 1);
        let records = &placed.pages[0].clipped_cells;
        assert_eq!(records.len(), 1);
        let record = records[0];
        assert_eq!(
            (record.section, record.block, record.row, record.col),
            (0, 0, 0, 0)
        );
        assert!(
            record.hidden_lines > 0 && record.hidden_lines < 10,
            "{record:?}"
        );
        assert_eq!(record.hidden_tables, 0);
        // 그린 줄 + 그리지 않은 줄 = 전체 10줄(줄마다 한 글자).
        let drawn = placed.pages[0]
            .glyphs
            .iter()
            .filter(|glyph| glyph.origin == PlacedGlyphOrigin::SourceText)
            .count();
        assert_eq!(drawn + record.hidden_lines, 10);

        // #613: 저장 줄 없는 `noAdjust="1"` 표(미편집)도 바닥값으로 행이 자라므로 기록이 없다.
        let mut floor_noadjust = clipped.clone();
        floor_noadjust.geometry_edited = false;
        let placed = place_doc(
            &doc_with_page(vec![Block::Table(floor_noadjust)], 20_000),
            &ApproxFontMetrics,
        );
        assert!(placed
            .pages
            .iter()
            .all(|page| page.clipped_cells.is_empty()));

        // 같은 내용이라도 자동 높이 행은 늘어나므로 기록이 없다.
        let mut grown = clipped.clone();
        grown.fixed_row_heights = false;
        let placed = place_doc(
            &doc_with_page(vec![Block::Table(grown)], 20_000),
            &ApproxFontMetrics,
        );
        assert!(placed
            .pages
            .iter()
            .all(|page| page.clipped_cells.is_empty()));
        // 넘치지 않는 고정 높이 칸도 기록이 없다.
        let placed = place_doc(
            &doc_with_page(
                vec![Block::Table(fixed_height_table(2, 3000, false))],
                20_000,
            ),
            &ApproxFontMetrics,
        );
        assert!(placed
            .pages
            .iter()
            .all(|page| page.clipped_cells.is_empty()));
    }

    /// #596 · #370 — 칸 안 문단 사이에는 앞 문단 마지막 줄의 줄 간격이 남는다(한글이 저장한 칸 줄: 다음 문단 첫 줄 =
    /// 앞 줄 `vertpos + vertsize + spacing`). 칸 마지막 줄 뒤의 간격만 깎는다 — 그리기 · 예약 둘 다.
    #[test]
    fn cell_paragraphs_keep_their_line_spacing_between_them() {
        let place = |texts: &[&str]| {
            let mut table = one_cell_table(0);
            table.cells[0].blocks = texts
                .iter()
                .map(|text| Block::Paragraph(para(text)))
                .collect();
            let mut doc = doc_with_page(vec![Block::Table(table)], 20_000);
            doc.para_shapes[0].line_spacing_type = LineSpacingType::Percent;
            doc.para_shapes[0].line_spacing_value = 150;
            let placed = place_doc(&doc, &ApproxFontMetrics);
            (doc, placed)
        };
        let (doc, two) = place(&["가", "나"]);
        let baselines: Vec<f64> = two.pages[0]
            .glyphs
            .iter()
            .filter(|glyph| glyph.origin == PlacedGlyphOrigin::SourceText)
            .map(|glyph| glyph.baseline)
            .collect();
        assert_eq!(baselines.len(), 2);
        let pitch = baselines[1] - baselines[0];
        assert!(
            (pitch - 1500.0).abs() < 1.0,
            "문단 사이 피치 = 글자 1000 × 150% = 1500, 얻은 값 {pitch}"
        );
        // 캐럿 기하(`walk_cell_lines`)도 그리기와 같은 피치다.
        let caret_top = |para: usize| {
            cell_caret_rect(&doc, &two, &ApproxFontMetrics, 0, 0, 0, 0, para, 0)
                .expect("caret")
                .top
        };
        let caret_pitch = caret_top(1) - caret_top(0);
        assert!(
            (caret_pitch - 1500.0).abs() < 1.0,
            "캐럿 피치 = 1500, 얻은 값 {caret_pitch}"
        );
        // 예약: 두 문단 칸은 한 문단 칸보다 한 줄 진행(1500)만큼 크다 — 둘째 문단 뒤(칸 끝)는 깎는다.
        let (_, one) = place(&["가"]);
        let height = |placed: &PlacedDoc| placed.pages[0].tables[0].cells[0].h;
        let grown = height(&two) - height(&one);
        assert!(
            (grown - 1500.0).abs() < 1.0,
            "두 문단 칸 − 한 문단 칸 = 1500, 얻은 값 {grown}"
        );
    }

    /// 쪽을 넘는 행은 조각마다 이어 그리므로(잘림이 아니므로) 기록하지 않는다.
    #[test]
    fn a_row_continued_across_pages_is_not_recorded_as_clipped() {
        let mut table = n_row_table(1);
        table.split_over_tall_cells = true;
        table.cells[0].blocks = vec![Block::Paragraph(para(&"줄\n".repeat(60)))];
        let placed = place_doc(
            &doc_with_page(vec![Block::Table(table)], 5_000),
            &ApproxFontMetrics,
        );
        assert!(placed.pages.len() >= 2);
        assert!(placed
            .pages
            .iter()
            .all(|page| page.clipped_cells.is_empty()));
    }

    /// #534 — 정확값 고정 높이 칸 아래로 넘친 줄이 빈 줄뿐이면 잃은 것이 없으므로 기록하지 않는다.
    #[test]
    fn blank_lines_below_a_fixed_height_cell_are_not_recorded() {
        let mut blank_tail = fixed_height_table(1, 1000, false);
        blank_tail.geometry_edited = true;
        blank_tail.cells[0].blocks = vec![
            Block::Paragraph(para("가")),
            Block::Paragraph(para("")),
            Block::Paragraph(para(" ")),
            Block::Paragraph(para("")),
        ];
        let placed = place_doc(
            &doc_with_page(vec![Block::Table(blank_tail.clone())], 20_000),
            &ApproxFontMetrics,
        );
        assert!(placed.pages[0].glyphs.iter().any(|glyph| glyph.ch == '가'));
        assert!(
            placed.pages[0].clipped_cells.is_empty(),
            "{:?}",
            placed.pages[0].clipped_cells
        );

        // 같은 자리에 글이 있으면 센다.
        blank_tail.cells[0].blocks[3] = Block::Paragraph(para("끝"));
        let placed = place_doc(
            &doc_with_page(vec![Block::Table(blank_tail)], 20_000),
            &ApproxFontMetrics,
        );
        let records = &placed.pages[0].clipped_cells;
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].hidden_lines, 1);
        assert!(!placed.pages[0].glyphs.iter().any(|glyph| glyph.ch == '끝'));
    }

    /// #534 — 정확값 고정 높이 칸 아래로 밀려 그리지 않은 중첩 표도 센다(글 줄과 따로).
    #[test]
    fn a_nested_table_pushed_below_a_fixed_height_cell_is_counted() {
        let mut clipped = fixed_height_table(1, 1000, false);
        clipped.geometry_edited = true;
        clipped.cells[0].blocks = vec![
            Block::Paragraph(para("가\n나\n다\n라\n마")),
            Block::Table(n_row_table(1)),
        ];
        let placed = place_doc(
            &doc_with_page(vec![Block::Table(clipped.clone())], 20_000),
            &ApproxFontMetrics,
        );
        let records = &placed.pages[0].clipped_cells;
        assert_eq!(records.len(), 1, "{records:?}");
        assert_eq!(records[0].hidden_tables, 1);
        assert!(records[0].hidden_lines > 0);
        assert!(!placed.pages[0].glyphs.iter().any(|glyph| glyph.ch == '행'));

        let mut grown = clipped;
        grown.fixed_row_heights = false;
        let placed = place_doc(
            &doc_with_page(vec![Block::Table(grown)], 20_000),
            &ApproxFontMetrics,
        );
        assert!(placed.pages[0].clipped_cells.is_empty());
        assert!(placed.pages[0].glyphs.iter().any(|glyph| glyph.ch == '행'));
    }

    fn fixed_height_table(rows: usize, row_height: HwpUnit, keep_together: bool) -> Table {
        let mut table = n_row_table(rows);
        table.row_heights = vec![row_height; rows];
        table.fixed_row_heights = true;
        table.keep_together = keep_together;
        table
    }

    fn mark_clean_hwpx(table: &mut Table) {
        table.src_span = Some((0, 1));
        table.provenance.source = Some(SourceFormat::Hwpx);
    }

    fn captioned_table(position: TableCaptionPosition, keep_together: bool) -> Table {
        let mut table = fixed_height_table(1, 3000, keep_together);
        table.caption = Some(TableCaption {
            position,
            blocks: vec![Block::Paragraph(para("캡션"))],
            spacing: 500,
            max_width: 48_000,
            ..Default::default()
        });
        table
    }

    #[test]
    fn top_and_bottom_captions_paint_on_the_expected_side_in_lockstep() {
        use crate::LayoutEngine;

        for (position, expect_top) in [
            (TableCaptionPosition::Top, true),
            (TableCaptionPosition::Bottom, false),
        ] {
            let doc = doc_with_page(vec![Block::Table(captioned_table(position, false))], 20_000);
            let placed = place_doc(&doc, &ApproxFontMetrics);
            let naive = crate::NaiveLayout
                .layout(&doc, &ApproxFontMetrics)
                .expect("caption layout");
            assert_eq!(
                placed.pages.len(),
                naive.pages.len(),
                "LOCKSTEP {position:?}"
            );
            assert_eq!(block_pages(&doc, &ApproxFontMetrics)[0][0], 0);

            let table = placed.pages[0].tables.first().expect("placed table");
            let caption_baseline = placed.pages[0]
                .glyphs
                .iter()
                .find(|glyph| glyph.ch == '캡')
                .expect("caption glyph")
                .baseline;
            if expect_top {
                assert!(caption_baseline < table.y, "top caption must precede table");
                assert!(
                    table.y - caption_baseline >= 500.0,
                    "stored caption gap must separate caption and table"
                );
            } else {
                assert!(
                    caption_baseline > table.y + table.h,
                    "bottom caption must follow table"
                );
                assert!(
                    caption_baseline - (table.y + table.h) >= 500.0,
                    "stored caption gap must separate table and caption"
                );
            }
        }
    }

    #[test]
    fn column_flow_honors_caption_max_width_for_centered_glyphs() {
        use crate::LayoutEngine;

        let plain_lead = para("");
        let mut column_lead = plain_lead.clone();
        column_lead.column_layout_before = Some(ColumnLayout {
            widths: vec![60_000],
            gaps: vec![],
            ..ColumnLayout::default()
        });
        let table = captioned_table(TableCaptionPosition::Top, false);
        let mut uncapped_table = table.clone();
        uncapped_table
            .caption
            .as_mut()
            .expect("synthetic caption")
            .max_width = 0;
        let mut plain = doc_with_page(
            vec![Block::Paragraph(plain_lead), Block::Table(table.clone())],
            20_000,
        );
        let mut column = doc_with_page(
            vec![Block::Paragraph(column_lead), Block::Table(table)],
            20_000,
        );
        let mut uncapped_column = column.clone();
        uncapped_column.sections[0].blocks[1] = Block::Table(uncapped_table);
        plain.para_shapes[0].align = HorizontalAlign::Center;
        column.para_shapes[0].align = HorizontalAlign::Center;
        uncapped_column.para_shapes[0].align = HorizontalAlign::Center;

        let plain_placed = place_doc(&plain, &ApproxFontMetrics);
        let column_placed = place_doc(&column, &ApproxFontMetrics);
        let uncapped_placed = place_doc(&uncapped_column, &ApproxFontMetrics);
        let first_caption_x = |placed: &PlacedDoc| {
            placed
                .pages
                .iter()
                .flat_map(|page| &page.glyphs)
                .find(|glyph| glyph.ch == '캡')
                .expect("synthetic caption glyph")
                .x
        };
        assert_eq!(
            first_caption_x(&plain_placed).to_bits(),
            first_caption_x(&column_placed).to_bits(),
            "an explicit one-column zone must not discard caption.max_width"
        );
        assert_eq!(
            first_caption_x(&uncapped_placed) - first_caption_x(&column_placed),
            (60_000.0 - 48_000.0) / 2.0,
            "centered caption offset is half the body/max-width discriminator"
        );
        assert_eq!(plain_placed.pages.len(), column_placed.pages.len());
        assert_eq!(
            crate::NaiveLayout
                .layout(&column, &ApproxFontMetrics)
                .unwrap()
                .pages
                .len(),
            column_placed.pages.len(),
            "LOCKSTEP"
        );
    }

    #[test]
    fn keep_together_moves_caption_and_table_as_one_without_blank_loop() {
        use crate::LayoutEngine;

        let doc = doc_with_page(
            vec![
                Block::Table(fixed_height_table(1, 4_000, false)),
                Block::Table(captioned_table(TableCaptionPosition::Top, true)),
            ],
            8_000,
        );
        let placed = place_doc(&doc, &ApproxFontMetrics);
        let naive = crate::NaiveLayout
            .layout(&doc, &ApproxFontMetrics)
            .expect("caption layout");
        assert_eq!(placed.pages.len(), naive.pages.len(), "LOCKSTEP");
        assert_eq!(placed.pages.len(), 2, "one bounded advance");
        assert!(
            placed.pages[1].glyphs.iter().any(|glyph| glyph.ch == '캡'),
            "caption advances with its table"
        );
        assert_eq!(placed.pages[1].tables.len(), 1, "table follows caption");
        assert_eq!(block_pages(&doc, &ApproxFontMetrics)[0], vec![0, 1]);

        let mut over_tall = captioned_table(TableCaptionPosition::Top, true);
        over_tall.row_heights = vec![10_000];
        let hostile = doc_with_page(vec![Block::Table(over_tall)], 5_000);
        let hostile_placed = place_doc(&hostile, &ApproxFontMetrics);
        let hostile_naive = crate::NaiveLayout
            .layout(&hostile, &ApproxFontMetrics)
            .expect("bounded hostile caption layout");
        assert_eq!(hostile_placed.pages.len(), hostile_naive.pages.len());
        assert_eq!(hostile_placed.pages.len(), 1, "no blank-page loop");
    }

    /// 이슈 080 — 표 호스트 앵커에 걸린 `<hp:p pageBreak="1">` 은 **표 앞**에서 쪽을 넘겨야 한다.
    /// 우리 HWPX 블록 순서는 왕복 해자 때문에 `[Table, 앵커]` 라, 앵커 자리에서 실행하면 쪽이 표
    /// **뒤**에서 넘어간다(표만 이전 쪽에 남는다). 판정은 세 조판 경로가 공유하는
    /// [`crate::section_page_breaks`] 하나뿐이므로 LOCKSTEP 도 여기서 함께 잠근다.
    #[test]
    fn anchor_page_break_hoists_to_its_table_in_all_three_paginators() {
        use crate::LayoutEngine;
        // 앵커의 `<hp:p>` 스팬(100..900)이 표의 `<hp:tbl>` 스팬(200..800)을 감싼다 = 그 표의 주인.
        let mut t = n_row_table(2);
        t.src_span = Some((200, 800));
        let anchor = Paragraph {
            is_table_anchor: true,
            page_break_before: true,
            source: Some(ParaSource {
                span: (100, 900),
                ..Default::default()
            }),
            ..Default::default()
        };
        let doc = doc_with_page(
            vec![
                Block::Paragraph(para("앞 문단")),
                Block::Table(t),
                Block::Paragraph(anchor),
            ],
            800_000, // 아주 긴 쪽 — 흐름 때문에 넘어갈 일은 없다(강제 개쪽만 검증).
        );
        assert_eq!(
            crate::section_page_breaks(&doc.sections[0], &doc),
            vec![false, true, false],
            "break 는 앵커(2번)가 아니라 그 표(1번) 앞에 선다"
        );
        // ① block_pages
        assert_eq!(
            block_pages(&doc, &ApproxFontMetrics)[0],
            vec![0, 1, 1],
            "표와 앵커가 2쪽으로 함께 넘어간다"
        );
        // ② place_doc — 표는 2쪽에만 그려진다.
        let placed = place_doc(&doc, &ApproxFontMetrics);
        assert_eq!(placed.pages.len(), 2);
        assert!(placed.pages[0].tables.is_empty(), "1쪽에는 표가 없다");
        assert!(!placed.pages[1].tables.is_empty(), "표는 2쪽 맨 위");
        // ③ NaiveLayout(오라클) — 쪽수 LOCKSTEP.
        assert_eq!(
            crate::NaiveLayout
                .layout(&doc, &ApproxFontMetrics)
                .unwrap()
                .pages
                .len(),
            2
        );
    }

    /// 쪽 끝에 남은 자리보다 조금 큰 한 행 표: 한글이 그 자리에서 낮춰 그렸으면(`page_foot_height`) 옮기지 않고 낮춘다.
    /// 글이 다 들어가지 않거나 그런 기록이 없으면 다음 쪽으로 간다.
    #[test]
    fn a_one_row_table_hangul_lowered_stays_at_the_page_foot() {
        use crate::LayoutEngine;
        let pages = |drawn: Option<HwpUnit>, lines: usize| {
            let mut t = fixed_height_table(1, 9_000, false);
            t.page_foot_height = drawn;
            mark_clean_hwpx(&mut t);
            t.cells[0].blocks = vec![Block::Paragraph(para(&vec!["가"; lines].join("\n")))];
            let doc = doc_with_page(
                vec![Block::Paragraph(para("앞 문단")), Block::Table(t)],
                10_000,
            );
            let placed = place_doc(&doc, &ApproxFontMetrics);
            let on = placed
                .pages
                .iter()
                .position(|p| !p.tables.is_empty())
                .unwrap();
            assert_eq!(block_pages(&doc, &ApproxFontMetrics)[0], vec![0, on]);
            assert_eq!(
                crate::NaiveLayout
                    .layout(&doc, &ApproxFontMetrics)
                    .unwrap()
                    .pages
                    .len(),
                placed.pages.len()
            );
            (on, placed.pages[on].tables[0].h)
        };
        assert_eq!(pages(None, 2), (1, 9_000.0));
        assert_eq!(pages(Some(7_000), 2), (0, 7_000.0));
        assert_eq!(pages(Some(7_000), 5), (1, 9_000.0), "글이 넘친다");
    }

    /// 표와 글이 한 문단에 있으면(표 옆 · 아래에 글) 쪽은 그 문단 **앞**에서 넘어간다 — 표와 글 사이가 아니다.
    #[test]
    fn a_break_before_a_paragraph_with_a_table_and_text_moves_both() {
        let mut t = n_row_table(2);
        t.src_span = Some((200, 800));
        let mut host = para("표 옆의 글");
        host.page_break_before = true;
        host.source = Some(ParaSource {
            span: (100, 900),
            ..Default::default()
        });
        let doc = doc_with_page(
            vec![
                Block::Paragraph(para("앞 문단")),
                Block::Table(t),
                Block::Paragraph(host),
            ],
            800_000,
        );
        assert_eq!(
            crate::section_page_breaks(&doc.sections[0], &doc),
            vec![false, true, false]
        );
        assert_eq!(block_pages(&doc, &ApproxFontMetrics)[0], vec![0, 1, 1]);
        let placed = place_doc(&doc, &ApproxFontMetrics);
        assert_eq!(placed.pages.len(), 2);
        assert!(placed.pages[0].tables.is_empty());
    }

    /// 같은 플래그라도 **.hwp lift 순서**(`[앵커, Table]`)에서는 끌어올릴 것이 없다 — 앵커가
    /// 이미 표 앞이라 제자리에서 실행해야 한다. 소스 스팬이 없으면(lift/합성) 판정은 그대로 false.
    #[test]
    fn lift_order_anchor_keeps_its_break_in_place() {
        let anchor = Paragraph {
            is_table_anchor: true,
            page_break_before: true,
            ..Default::default()
        };
        let doc = doc_with_page(
            vec![
                Block::Paragraph(para("앞 문단")),
                Block::Paragraph(anchor),
                Block::Table(n_row_table(2)),
            ],
            800_000,
        );
        assert_eq!(
            crate::section_page_breaks(&doc.sections[0], &doc),
            vec![false, true, false],
            "lift 순서에서는 앵커 자리가 곧 표 앞이다"
        );
        assert_eq!(block_pages(&doc, &ApproxFontMetrics)[0], vec![0, 1, 1]);
    }

    /// #613 (이슈 080 갱신) — 한컴 PDF 실측으로 바닥값이 맞음(18쌍 · 798칸):
    /// 저장 줄 범위가 없고 행 높이를 편집하지 않은 `<hp:tbl noAdjust="1">` 표는 선언 높이를 **바닥값**으로
    /// 써서 내용이 넘치면 행을 키운다. 정확값은 저장 줄 범위(`stored_line_extent`, `.hwp` 표) 또는
    /// 사용자 행 높이 편집(`geometry_edited`) 표에만 남는다.
    #[test]
    fn fixed_row_height_is_exact_not_a_floor() {
        let placed_h = |t: Table| -> f64 {
            let doc = doc_with_page(vec![Block::Table(t)], 800_000);
            place_doc(&doc, &ApproxFontMetrics).pages[0]
                .tables
                .first()
                .expect("표")
                .h
        };
        let mut t = n_row_table(1);
        // 한 줄짜리 저장 높이보다 확실히 큰 내용(5문단)을 넣는다.
        t.cells[0].blocks = (0..5).map(|_| Block::Paragraph(para("행"))).collect();
        t.row_heights = vec![500];
        let content_h = placed_h(t.clone());
        assert!(
            content_h > 500.0,
            "자동 맞춤(기본)은 저장 높이를 바닥으로만 쓴다 — 내용이 이긴다: {content_h}"
        );
        t.fixed_row_heights = true;
        assert_eq!(
            placed_h(t.clone()),
            content_h,
            "저장 줄 없는 noAdjust=1 은 한컴 PDF 실측대로 바닥값 — 내용만큼 행을 키운다"
        );
        let mut with_stored = t.clone();
        with_stored.cells[0].stored_line_extent = Some(200);
        assert_eq!(
            placed_h(with_stored),
            500.0,
            "저장 줄 범위(.hwp)가 있으면 정확값 규칙 유지"
        );
        let mut user_edited = t;
        user_edited.geometry_edited = true;
        assert_eq!(
            placed_h(user_edited),
            500.0,
            "행 높이 직접 편집(geometry_edited)은 사용자 지정 정확값 유지"
        );
    }

    /// #613 — 저장 줄 범위가 없는 `noAdjust="1"` 표는 선언 높이를 바닥값으로 써서 내용이 넘치면 행을 키우고
    /// 글을 자르지 않는다(`clipped_cells` 0 · `table_cell_fits` `fixed: false, overflow: false`).
    #[test]
    fn noadjust_without_stored_lines_grows_row_and_does_not_clip() {
        let mut t = fixed_height_table(1, 1_500, false);
        t.cells[0].blocks = (0..6)
            .map(|_| Block::Paragraph(para("넘치는 글")))
            .collect();
        let mut auto_t = t.clone();
        auto_t.fixed_row_heights = false;

        let doc = doc_with_page(vec![Block::Table(t)], 800_000);
        let auto_doc = doc_with_page(vec![Block::Table(auto_t)], 800_000);
        let placed = place_doc(&doc, &ApproxFontMetrics);
        let auto_placed = place_doc(&auto_doc, &ApproxFontMetrics);

        let h = placed.pages[0].tables[0].h;
        let auto_h = auto_placed.pages[0].tables[0].h;
        assert!(h > 1_500.0, "내용이 저장 높이를 넘으면 행이 자란다: {h}");
        assert_eq!(h, auto_h, "자동 맞춤과 같은 내용 높이로 자란다");
        assert_eq!(
            placed.pages[0]
                .glyphs
                .iter()
                .filter(|g| g.ch == '넘')
                .count(),
            6,
            "모든 줄이 잘리지 않고 그려진다"
        );
        assert!(
            placed.pages[0].clipped_cells.is_empty(),
            "자란 행에서는 clipped_cell_text 신호가 0 이어야 한다: {:?}",
            placed.pages[0].clipped_cells
        );
        let fits = table_cell_fits(&doc, &placed, &ApproxFontMetrics, 0, 0).expect("fits");
        assert_eq!(fits.len(), 1);
        assert!(
            !fits[0].fixed && !fits[0].overflow,
            "행이 자라는 표는 fixed=false · overflow=false: {:?}",
            fits[0]
        );
    }

    /// #645 — 편집하지 않은 HWPX 칸: 우리 줄바꿈(두 줄)이 한컴 저장 줄(한 줄)보다 많으면 저장 줄대로 한 줄로 그리고 고정 높이
    /// 행은 선언 높이 그대로다(예약 · 그리기 · 쪽 수 LOCKSTEP). 우리 글자 폭으로는 칸보다 넓은 줄이라 칸 폭에 맞게 눌러 그리고,
    /// 캐럿도 눌린 글자 위에 선다. 문단을 고치면 저장 줄은 무효 — 우리 줄바꿈으로 두 줄 · 행이 자란다(#613).
    #[test]
    fn an_unedited_cell_draws_hangul_stored_line_inside_its_declared_row() {
        use crate::LayoutEngine;
        let mut t = fixed_height_table(1, 1_500, false);
        t.col_widths = vec![7_580];
        t.cells[0].width = Some(7_580);
        t.cells[0].padding = Some([140, 140, 140, 140]);
        let mut p = para(&"가".repeat(8));
        p.stored_lines = vec![StoredLine {
            text_pos: 0,
            horz_pos: 0,
            horz_size: 7_300,
            ..Default::default()
        }];
        t.cells[0].blocks = vec![Block::Paragraph(p)];
        let mut doc = doc_with_page(vec![Block::Table(t.clone())], 800_000);
        doc.sections[0].page.width = 7_580;
        let placed = place_doc(&doc, &ApproxFontMetrics);
        let table = &placed.pages[0].tables[0];
        assert_eq!(table.h, 1_500.0, "선언 높이 그대로");
        assert_eq!(
            crate::table_height(&t, 7_580.0, &doc, &ApproxFontMetrics),
            1_500.0,
            "예약도 같은 높이(LOCKSTEP)"
        );
        let naive = crate::NaiveLayout.layout(&doc, &ApproxFontMetrics).unwrap();
        assert_eq!(naive.pages.len(), placed.pages.len());
        let glyphs: Vec<&PlacedGlyph> = placed.pages[0]
            .glyphs
            .iter()
            .filter(|g| g.ch == '가')
            .collect();
        assert_eq!(glyphs.len(), 8, "다 그린다");
        assert!(
            glyphs.iter().all(|g| g.baseline == glyphs[0].baseline),
            "한 줄"
        );
        let advance = crate::layout_paragraph_live(&para("가"), &doc, 7_300.0, &ApproxFontMetrics)
            [0]
        .horz_size;
        let fit = 7_300.0 / (8.0 * advance);
        assert!(
            (crate::STORED_LINE_SQUEEZE_FLOOR..1.0).contains(&fit),
            "전제: 누를 줄 {fit}"
        );
        for (i, g) in glyphs.iter().enumerate() {
            assert!((g.scale_x - fit).abs() < 1e-9, "{i}: {}", g.scale_x);
            assert!(
                (g.x - (glyphs[0].x + i as f64 * advance * fit)).abs() < 1e-6,
                "{i}"
            );
        }
        let cell = &table.cells[0];
        let right = glyphs[7].x + advance * fit;
        assert!(
            right <= cell.x + cell.w - 140.0 + 1e-6,
            "칸 안: {right} > {}",
            cell.x + cell.w - 140.0
        );
        // 캐럿: 줄 끝 캐럿이 눌린 마지막 글자 오른쪽 끝에 선다.
        let caret =
            cell_caret_rect(&doc, &placed, &ApproxFontMetrics, 0, 0, 0, 0, 0, 8).expect("caret");
        assert!((caret.x - right).abs() < 1e-6, "캐럿 {} ≠ {right}", caret.x);
        // 히트 왕복: 글자마다 캐럿 x 가 그린(눌린) 글자 왼쪽 끝과 같고, 글자 왼쪽 4분의 1 을 누르면 그 글자 앞이 잡힌다.
        for (i, g) in glyphs.iter().enumerate() {
            let at = cell_caret_rect(&doc, &placed, &ApproxFontMetrics, 0, 0, 0, 0, 0, i)
                .expect("caret i");
            assert!((at.x - g.x).abs() < 1e-6, "캐럿 {i}: {} ≠ {}", at.x, g.x);
            let hit = cell_text_hit(
                &doc,
                &placed,
                &ApproxFontMetrics,
                0,
                g.x + advance * fit * 0.25,
                g.baseline - 100.0,
            )
            .expect("hit");
            assert_eq!(
                (hit.row, hit.col, hit.para, hit.offset),
                (0, 0, 0, i),
                "글자 {i}"
            );
        }

        // 고친 문단 — 저장 줄 무효: 두 줄 · 행이 자란다.
        let mut edited = doc.clone();
        let Block::Table(et) = &mut edited.sections[0].blocks[0] else {
            unreachable!()
        };
        let Block::Paragraph(ep) = &mut et.cells[0].blocks[0] else {
            unreachable!()
        };
        ep.dirty.mark();
        let placed = place_doc(&edited, &ApproxFontMetrics);
        assert!(placed.pages[0].tables[0].h > 1_500.0);
        let baselines: std::collections::BTreeSet<i64> = placed.pages[0]
            .glyphs
            .iter()
            .map(|g| g.baseline as i64)
            .collect();
        assert_eq!(baselines.len(), 2);
        assert!(placed.pages[0].glyphs.iter().all(|g| g.scale_x == 1.0));
    }

    /// #613 — HWPX 칸 안 `[표, 표만 품은 호스트 문단, 글 문단]` 최소 재현. 한컴은 호스트 문단에 줄을 **하나만** 건다:
    /// 줄 높이 = 표 높이 + 바깥 위 · 아래 여백, 줄 간격 = (비율 − 1) × 호스트 글자 크기(다음 문단이 있을 때만).
    /// 한컴이 저장한 칸 줄(공개 코퍼스 · 한컴 원본 양식 45개 호스트 줄 전부 `vertsize = 표 + 바깥 위 · 아래`,
    /// 다음 문단이 있는 21개 전부 `다음 vertpos = vertpos + vertsize + spacing`, spacing = (비율 − 1) × 글자 크기).
    /// 전에는 호스트 문단을 빈 글 줄(1,000 + 간격 600)로 따로 세고 바깥 여백은 빼서, 한컴에서는 선언 높이에 들어가는
    /// 칸이 바닥값 규칙에서 행을 키웠다(한컴 쌍 HS-06: 20 → 21쪽).
    #[test]
    fn a_nested_table_host_takes_one_line_in_a_cell_like_hangul_stores_it() {
        use crate::LayoutEngine;
        let mut nested = fixed_height_table(1, 3_000, false);
        nested.outer_margin_top = 141;
        nested.outer_margin_bottom = 141;
        let anchor = hwpx_host_anchor(vec![]);
        // 한컴: 3,000 + 282 + 600(1.6 × 1,000 − 1,000) + 1,000 = 4,882 + 칸 여백 280 = 5,162 ≤ 5,400.
        let mut t = fixed_height_table(1, 5_400, false);
        t.cells[0].blocks = vec![
            Block::Table(nested.clone()),
            Block::Paragraph(anchor.clone()),
            Block::Paragraph(para("본문")),
        ];
        let doc = doc_with_page(vec![Block::Table(t.clone())], 800_000);
        let placed = place_doc(&doc, &ApproxFontMetrics);
        let outer = &placed.pages[0].tables[0];
        assert_eq!(outer.h, 5_400.0, "들어가는 칸은 선언 높이 그대로");
        assert_eq!(
            crate::table_height(&t, 60_000.0, &doc, &ApproxFontMetrics),
            5_400.0,
            "예약도 같은 높이(LOCKSTEP)"
        );
        let naive = crate::NaiveLayout.layout(&doc, &ApproxFontMetrics).unwrap();
        assert_eq!(naive.pages.len(), placed.pages.len());
        assert!(placed.pages[0].clipped_cells.is_empty());

        // 그리기: 안쪽 표는 호스트 줄의 바깥 위 여백 아래에, 글 줄은 호스트 줄 + 줄 간격 아래에.
        let inner = placed.pages[0]
            .tables
            .iter()
            .find(|placed_table| placed_table.h == 3_000.0)
            .expect("안쪽 표");
        let offset = (5_400.0 - 4_882.0) / 2.0;
        assert_eq!(inner.y, outer.y + offset + 141.0);
        let body_line =
            &crate::layout_paragraph(&para("본문"), &doc, 60_000.0, &ApproxFontMetrics)[0];
        let glyph = placed.pages[0]
            .glyphs
            .iter()
            .find(|glyph| glyph.ch == '본')
            .expect("본문 글자");
        assert_eq!(
            glyph.baseline,
            inner.y + 3_000.0 + 141.0 + 600.0 + body_line.baseline
        );

        // 호스트 문단이 칸의 마지막이면 줄 간격도 없다: 3,000 + 282 = 3,282(안쪽 표가 1,000 칸을 넘어 행이 자란다).
        let mut last = t.clone();
        last.cells[0].blocks = vec![Block::Table(nested), Block::Paragraph(anchor)];
        last.row_heights = vec![1_000];
        assert_eq!(
            crate::table_height(&last, 60_000.0, &doc, &ApproxFontMetrics),
            3_282.0 + crate::CELL_PAD
        );
    }

    /// #613 — 바닥값 표는 선언 높이를 **먼저** 깔고, 세로 병합 칸은 덮는 행의 합이 모자랄 때만 부족분을 더한다.
    /// 거꾸로(내용으로 잰 행에 병합 칸 부족분을 먼저 더하고 바닥을 나중에) 하면, 선언 높이로 충분한 병합 칸이 마지막
    /// 행을 키웠다(벤치마크 왕복 재열기에서 3,007 → 4,350). 그리는 줄이 칸 밖으로 밀리지 않으면 행은 그대로다.
    #[test]
    fn declared_floors_come_before_row_spanning_shortfall() {
        use crate::LayoutEngine;
        let cell = |row: usize, col: usize, row_span: usize, text: &str| Cell {
            row,
            col,
            row_span,
            blocks: vec![Block::Paragraph(para(text))],
            ..Default::default()
        };
        let t = Table {
            rows: 2,
            cols: 2,
            cells: vec![
                cell(0, 0, 1, "행"),
                cell(0, 1, 2, "가\n나"),
                cell(1, 0, 1, "행"),
            ],
            col_widths: vec![1, 1],
            row_heights: vec![3_000, 1_000],
            fixed_row_heights: true,
            ..Default::default()
        };
        let doc = doc_with_page(vec![Block::Table(t.clone())], 800_000);
        assert_eq!(
            crate::table_row_heights(&t, 60_000.0, &doc, &ApproxFontMetrics),
            vec![3_000.0, 1_000.0],
            "병합 칸(두 줄)은 선언 높이 합 4,000 에 들어간다"
        );
        let placed = place_doc(&doc, &ApproxFontMetrics);
        assert_eq!(placed.pages[0].tables[0].h, 4_000.0);
        assert!(placed.pages[0].clipped_cells.is_empty());
        let naive = crate::NaiveLayout.layout(&doc, &ApproxFontMetrics).unwrap();
        assert_eq!(naive.pages.len(), placed.pages.len());
    }

    /// #613 — 바닥값 칸의 내용이 선언 높이보다 커도 넘친 것이 **빈 줄뿐**이면(그리는 줄은 모두 칸 안) 행은 선언 높이
    /// 그대로다. 선언 높이는 저장할 때의 한컴 조판이고, 빈 자리만 넘친 행을 키우면 `.hwp` → HWPX 변환본이 한 쪽 늘었다.
    #[test]
    fn a_floor_row_keeps_its_declared_height_when_only_blank_lines_overflow() {
        use crate::LayoutEngine;
        let mut t = fixed_height_table(1, 1_500, false);
        t.cells[0].blocks = vec![
            Block::Paragraph(para("글")),
            Block::Paragraph(para("")),
            Block::Paragraph(para("")),
        ];
        let doc = doc_with_page(vec![Block::Table(t.clone())], 800_000);
        let width = crate::table_cell_text_width(&t, 60_000.0, 0);
        assert!(
            crate::cell_blocks_height(&t.cells[0].blocks, &doc, width, &ApproxFontMetrics)
                > 1_500.0,
            "내용(빈 줄 포함)은 선언 높이보다 크다"
        );
        assert_eq!(
            crate::table_height(&t, 60_000.0, &doc, &ApproxFontMetrics),
            1_500.0
        );
        let placed = place_doc(&doc, &ApproxFontMetrics);
        assert_eq!(placed.pages[0].tables[0].h, 1_500.0);
        assert!(placed.pages[0].clipped_cells.is_empty(), "잃은 글이 없다");
        assert!(placed.pages[0].glyphs.iter().any(|glyph| glyph.ch == '글'));
        let naive = crate::NaiveLayout.layout(&doc, &ApproxFontMetrics).unwrap();
        assert_eq!(naive.pages.len(), placed.pages.len());
        let fits = table_cell_fits(&doc, &placed, &ApproxFontMetrics, 0, 0).expect("fits");
        assert!(!fits[0].fixed && !fits[0].overflow, "{:?}", fits[0]);

        // 같은 칸에 그리는 줄이 칸 밖으로 밀리면 자란다.
        let mut inked = t;
        inked.cells[0].blocks.push(Block::Paragraph(para("끝")));
        assert!(crate::table_height(&inked, 60_000.0, &doc, &ApproxFontMetrics) > 1_500.0);
    }

    /// A cell's 세로 정렬 「위」 (`vertAlign="TOP"`) starts its text below its top padding; 「가운데」 and a cell that says
    /// nothing stay centred. The caret and a click use the same place as the painter, and nothing changes the row's height.
    #[test]
    fn a_top_aligned_cell_starts_at_its_top_padding_for_painter_caret_and_click() {
        let place = |align: Option<&str>, own: Option<[i32; 4]>, row: i32| {
            let mut table = fixed_height_table(1, row, false);
            let cell = &mut table.cells[0];
            cell.blocks = vec![Block::Paragraph(para("가")), Block::Paragraph(para("나"))];
            cell.padding = own;
            cell.attrs = align.and_then(|a| {
                hwp_model::document::CellAttrs {
                    vert_align: a.into(),
                    ..Default::default()
                }
                .boxed()
            });
            let doc = doc_with_page(vec![Block::Table(table)], 800_000);
            let placed = place_doc(&doc, &ApproxFontMetrics);
            (doc, placed)
        };
        // Where the first line stands below the top of its cell, and the row's height.
        let first = |placed: &PlacedDoc| {
            let cell = &placed.pages[0].tables[0].cells[0];
            (placed.pages[0].glyphs[0].baseline - cell.y, cell.h)
        };
        let (_, centered) = place(None, None, 12_000);
        let (from_center, row) = first(&centered);
        for align in ["CENTER", "BOTTOM"] {
            assert_eq!(
                first(&place(Some(align), None, 12_000).1).0,
                from_center,
                "{align}"
            );
        }
        for (own, padding) in [
            (None, crate::CELL_PAD / 2.0),
            (Some([500, 500, 700, 100]), 700.0),
        ] {
            let (doc, placed) = place(Some("TOP"), own, 12_000);
            let (baseline, height) = first(&placed);
            let line =
                layout_paragraph(&para("가"), &doc, 40_000.0, &ApproxFontMetrics)[0].baseline;
            assert!(
                (baseline - padding - line).abs() < 1e-6,
                "{baseline} ≠ {padding} + {line}"
            );
            assert_eq!(height, row, "the row is as tall as before");
            for (at, glyph) in placed.pages[0].glyphs.iter().enumerate() {
                let caret = cell_caret_rect(&doc, &placed, &ApproxFontMetrics, 0, 0, 0, 0, at, 0)
                    .expect("caret");
                assert!(
                    caret.top < glyph.baseline && glyph.baseline < caret.top + caret.height,
                    "caret {} + {} does not hold line {at} at {}",
                    caret.top,
                    caret.height,
                    glyph.baseline
                );
                let (x, y) = (glyph.x + 10.0, glyph.baseline - 200.0);
                let hit = cell_text_hit(&doc, &placed, &ApproxFontMetrics, 0, x, y).expect("hit");
                assert_eq!((hit.para, hit.offset), (at, 0), "a click on line {at}");
            }
        }
        // A cell with less room than its padding keeps its lines where they were.
        let tight = |align| first(&place(align, Some([0, 0, 900, 900]), 2_700).1);
        assert_eq!(tight(Some("TOP")), tight(None));
    }

    /// Two 글자처럼 취급 tables of one paragraph that do not fit side by side stand on two lines of it, so the
    /// paragraph's line spacing is between them as it is after the last one — derived from the paragraph's shape,
    /// or as Hangul stored it. Tables on one line get none.
    #[test]
    fn two_tables_of_one_paragraph_keep_its_line_spacing_between_them() {
        use crate::LayoutEngine;
        let blocks = |width: i32, stored: Option<i32>| {
            let table = |shares: bool| {
                let mut t = one_cell_table(300);
                t.col_widths = vec![width];
                t.in_host_line = true;
                t.shares_host_line = shares;
                t
            };
            let mut last = table(true);
            last.host_line_stored = stored.is_some();
            last.source_anchor_spacing_after = stored.unwrap_or(0);
            vec![
                Block::Paragraph(para("앞")),
                Block::Table(table(false)),
                Block::Table(last),
                Block::Paragraph(hwpx_host_anchor(vec![])),
                Block::Paragraph(para("뒤")),
            ]
        };
        let doc_of = |blocks| {
            let mut doc = doc_with(blocks);
            doc.char_shapes[0].height = 1_100;
            doc.para_shapes[0].line_spacing_type = LineSpacingType::Percent;
            doc.para_shapes[0].line_spacing_value = 160;
            doc
        };
        let gap = |doc: &SemanticDoc| {
            let tops = top_level_table_tops(doc);
            tops[1].0 - (tops[0].0 + tops[0].1)
        };
        let wide = doc_of(blocks(40_000, None));
        assert_eq!(gap(&wide), 300.0 + 300.0 + 660.0, "margins + 1,100 × 60 %");
        assert_eq!(
            gap(&doc_of(blocks(40_000, Some(552)))),
            300.0 + 300.0 + 552.0
        );
        let narrow = top_level_table_tops(&doc_of(blocks(9_000, None)));
        assert_eq!(narrow[0].0, narrow[1].0, "one line");
        // The three walks count the same pages wherever the page ends.
        for height in (4_000..16_000).step_by(250) {
            let mut doc = wide.clone();
            doc.sections[0].page = doc_with_page(vec![], height).sections[0].page.clone();
            let placed = place_doc(&doc, &ApproxFontMetrics).pages.len();
            let naive = crate::NaiveLayout
                .layout(&doc, &ApproxFontMetrics)
                .unwrap()
                .pages
                .len();
            let walked = block_pages(&doc, &ApproxFontMetrics)[0]
                .iter()
                .max()
                .unwrap()
                + 1;
            assert_eq!((placed, placed), (naive, walked), "page height {height}");
        }
    }

    /// A 글자처럼 취급 table at the top of a page stands its outer top margin below it, as Hangul's line box holds the
    /// margin; one that is not in a line starts at the top. A table that fits the page only without the margin
    /// goes without: no walk opens another page for it.
    #[test]
    fn a_table_in_its_paragraphs_line_keeps_its_top_margin_at_the_top_of_a_page() {
        use crate::LayoutEngine;
        let table = |in_line: bool, height: i32| {
            let mut t = fixed_height_table(1, height, false);
            t.outer_margin_top = 283;
            t.outer_margin_bottom = 283;
            t.in_host_line = in_line;
            t
        };
        let doc_of = |t: Table| {
            let host = Block::Paragraph(hwpx_host_anchor(vec![]));
            doc_with_page(vec![Block::Table(t), host], 20_000)
        };
        let pages = |doc: &SemanticDoc| {
            let placed = place_doc(doc, &ApproxFontMetrics).pages.len();
            let naive = crate::NaiveLayout
                .layout(doc, &ApproxFontMetrics)
                .unwrap()
                .pages
                .len();
            let walked = block_pages(doc, &ApproxFontMetrics)[0]
                .iter()
                .max()
                .unwrap()
                + 1;
            assert_eq!((placed, placed), (naive, walked));
            placed
        };
        for (in_line, height, top) in [
            (true, 3_000, 283.0),
            (false, 3_000, 0.0),
            (true, 19_717, 283.0), // just fits with the margin
            (true, 19_800, 0.0),   // fits only without it
            (true, 20_000, 0.0),
            (true, 26_000, 0.0),
        ] {
            let doc = doc_of(table(in_line, height));
            assert_eq!(
                top_level_table_tops(&doc)[0].0,
                top,
                "in line {in_line}, {height} tall"
            );
            assert_eq!(pages(&doc), 1, "in line {in_line}, {height} tall");
        }
        // Side by side at the top of a page: both stand below their margins.
        let mut left = table(true, 3_000);
        left.col_widths = vec![9_000];
        let mut right = left.clone();
        right.shares_host_line = true;
        let host = Block::Paragraph(hwpx_host_anchor(vec![]));
        let doc = doc_with_page(vec![Block::Table(left), Block::Table(right), host], 20_000);
        let tops = top_level_table_tops(&doc);
        assert_eq!((tops[0].0, tops[1].0), (283.0, 283.0));
        pages(&doc);
    }

    /// An empty paragraph that comes when the page is already full — a table's bottom margin and line spacing took the
    /// rest — is the first line of the next page when text follows it. When only a page break or nothing follows, it
    /// stays: the page it opened would be blank.
    #[test]
    fn an_empty_paragraph_after_a_full_page_goes_to_the_next_page_with_its_text() {
        use crate::LayoutEngine;
        let full = |below: i32| {
            let mut t = fixed_height_table(1, 9_000, false);
            t.outer_margin_bottom = below;
            Block::Table(t)
        };
        let blank = || Block::Paragraph(para(""));
        let text = |breaks: bool| {
            let mut p = para("가");
            p.page_break_before = breaks;
            Block::Paragraph(p)
        };
        let lay = |blocks: Vec<Block>| {
            let doc = doc_with_page(blocks, 10_000);
            let placed = place_doc(&doc, &ApproxFontMetrics);
            let naive = crate::NaiveLayout.layout(&doc, &ApproxFontMetrics).unwrap();
            let walked = block_pages(&doc, &ApproxFontMetrics)[0]
                .iter()
                .max()
                .unwrap()
                + 1;
            assert_eq!(
                (placed.pages.len(), placed.pages.len()),
                (naive.pages.len(), walked)
            );
            let last = placed.pages.last().unwrap();
            let y = last.glyphs.last().map(|g| g.baseline);
            (placed.pages.len(), y)
        };
        let line = layout_paragraph(&para("가"), &doc_with(vec![]), 40_000.0, &ApproxFontMetrics)
            .remove(0);
        let ratio = line_spacing_ratio(&para(""), &doc_with(vec![]));
        let blank_line = crate::line_advance(&line, ratio);
        // The margin ends past the page, exactly at its end, or leaves too little for the line.
        for below in [1_500, 1_000, 500] {
            let got = lay(vec![full(below), blank(), text(false)]);
            assert_eq!(got, (2, Some(blank_line + line.baseline)), "margin {below}");
            let two = lay(vec![full(below), blank(), blank(), text(false)]);
            assert_eq!(
                two,
                (2, Some(2.0 * blank_line + line.baseline)),
                "margin {below}"
            );
        }
        assert_eq!(
            lay(vec![full(1_500), blank(), text(true)]),
            (2, Some(line.baseline))
        );
        for below in [1_500, 500] {
            assert_eq!(
                lay(vec![full(below), blank(), blank()]).0,
                1,
                "margin {below}"
            );
        }
        // A table that itself runs to the end of the page or past it: the page keeps the line.
        for height in [10_000, 10_400] {
            let taller = Block::Table(fixed_height_table(1, height, false));
            assert_eq!(
                lay(vec![taller, blank(), text(false)]),
                (2, Some(line.baseline)),
                "{height} tall"
            );
        }
        // Nor does a second empty line go over when the first one still fitted: 9,000 + 1,600 > 10,000.
        assert_eq!(
            lay(vec![full(0), blank(), blank(), text(false)]),
            (2, Some(line.baseline))
        );
    }

    /// #613 검수 — HWPX 칸 안 표 호스트 문단(`[표, 호스트]` 순서, HWPX 출처)의 꼴.
    fn hwpx_host_anchor(content: Vec<Inline>) -> Paragraph {
        Paragraph {
            is_table_anchor: true,
            runs: vec![Run {
                char_shape: 0,
                content,
                ..Default::default()
            }],
            provenance: Provenance {
                source: Some(SourceFormat::Hwpx),
                raw: None,
            },
            ..Default::default()
        }
    }

    /// #613 검수(막는 것 1) — `.hwp` 칸 `[호스트1, 표1, 호스트2, 표2]` 에서 호스트2 를 표1 의 HWPX 호스트로 오인하지
    /// 않는다. `.hwp` 경로는 호스트 줄 규칙 전과 같은 높이(빈 줄 + 표, 바깥 여백 없음)다.
    #[test]
    fn hwp_order_consecutive_nested_tables_keep_the_old_cell_stack() {
        let mut nested = fixed_height_table(1, 3_000, false);
        nested.outer_margin_top = 141;
        nested.outer_margin_bottom = 141;
        let anchor = Paragraph {
            is_table_anchor: true,
            runs: vec![Run {
                char_shape: 0,
                content: vec![],
                ..Default::default()
            }],
            ..Default::default()
        };
        let blocks = vec![
            Block::Paragraph(anchor.clone()),
            Block::Table(nested.clone()),
            Block::Paragraph(anchor.clone()),
            Block::Table(nested.clone()),
        ];
        let doc = doc_with_page(vec![], 800_000);
        let w = 40_000.0;
        let f = &ApproxFontMetrics;
        let old: f64 = crate::cell_paragraph_height(&anchor, &doc, w, f) * 2.0
            + crate::table_height(&nested, w, &doc, f) * 2.0;
        assert_eq!(crate::cell_blocks_height(&blocks, &doc, w, f), old);
        assert!(!(0..blocks.len()).any(|i| crate::cell_table_host(&blocks, i)));
    }

    /// #613 검수(막는 것 2) — 표와 같은 호스트 문단에 든 글자처럼 취급 그림은 사라지지 않는다(그 문단은 호스트 줄로
    /// 접지 않고 예전처럼 그린다).
    #[test]
    fn a_host_paragraph_holding_an_inline_object_still_draws_it() {
        let mut nested = fixed_height_table(1, 3_000, false);
        nested.outer_margin_top = 141;
        nested.outer_margin_bottom = 141;
        let picture = Inline::Image(ImageRef {
            bin_ref: "pic".into(),
            width: 2_000,
            height: 1_000,
            treat_as_char: true,
            source_xml: None,
        });
        let mut t = fixed_height_table(1, 20_000, false);
        t.cells[0].blocks = vec![
            Block::Table(nested),
            Block::Paragraph(hwpx_host_anchor(vec![picture])),
            Block::Paragraph(para("본문")),
        ];
        let placed = place_doc(
            &doc_with_page(vec![Block::Table(t)], 800_000),
            &ApproxFontMetrics,
        );
        assert_eq!(placed.pages[0].images.len(), 1, "그림이 그려진다");
    }

    /// #613 검수(막는 것 3) — 호스트 문단이 명시적 0% 줄 간격이어도 표 아래 글이 표 위로 올라가지 않는다.
    #[test]
    fn a_zero_percent_host_paragraph_never_moves_the_cursor_up() {
        let mut nested = fixed_height_table(1, 3_000, false);
        nested.outer_margin_top = 141;
        nested.outer_margin_bottom = 141;
        let mut doc = doc_with_page(vec![], 800_000);
        doc.para_shapes.push(ParaShape {
            line_spacing_type: LineSpacingType::Percent,
            line_spacing_value: 0,
            zero_line_spacing: true,
            ..Default::default()
        });
        let mut anchor = hwpx_host_anchor(vec![]);
        anchor.para_shape = 1;
        let blocks = vec![
            Block::Table(nested),
            Block::Paragraph(anchor),
            Block::Paragraph(para("본문")),
        ];
        let f = &ApproxFontMetrics;
        assert!(crate::cell_block_advance(&blocks, 1, &doc, 40_000.0, f) >= 0.0);
        let mut t = fixed_height_table(1, 20_000, false);
        t.cells[0].blocks = blocks;
        doc.sections[0].blocks = vec![Block::Table(t)];
        let placed = place_doc(&doc, f);
        let inner = placed.pages[0]
            .tables
            .iter()
            .find(|x| x.h == 3_000.0)
            .expect("안쪽 표");
        let glyph = placed.pages[0]
            .glyphs
            .iter()
            .find(|g| g.ch == '본')
            .expect("본문");
        assert!(glyph.baseline > inner.y + inner.h, "글은 안쪽 표 아래");
    }

    /// #613 검수(막는 것 4) — 줄 간격 50% 칸(줄 상자보다 진행이 짧음)의 바닥값 행에서 글이 잘려 사라지지 않는다.
    #[test]
    fn a_floor_row_never_drops_text_under_tight_line_spacing() {
        for declared in [600, 400] {
            let mut doc = doc_with_page(vec![], 800_000);
            doc.para_shapes.push(ParaShape {
                line_spacing_type: LineSpacingType::Percent,
                line_spacing_value: 50,
                ..Default::default()
            });
            let mut p = para("가");
            p.para_shape = 1;
            let mut t = fixed_height_table(1, declared, false);
            t.cells[0].blocks = vec![Block::Paragraph(p)];
            doc.sections[0].blocks = vec![Block::Table(t)];
            let placed = place_doc(&doc, &ApproxFontMetrics);
            assert!(
                placed.pages[0].clipped_cells.is_empty(),
                "{declared}: 잘린 칸 없음"
            );
            assert!(
                placed.pages[0].glyphs.iter().any(|g| g.ch == '가'),
                "{declared}: 글이 그려진다"
            );
        }
    }

    /// #613 검수(막는 것 5) — 열 너비를 고친 뒤 행 높이를 고친 고정 높이 표는 정확값(`fixed: true`)이다.
    #[test]
    fn a_row_height_edit_after_a_column_width_edit_pins_the_rows() {
        let mut t = fixed_height_table(1, 1_500, false);
        t.geometry_edited = true;
        t.col_widths_edited = true;
        t.row_heights_edited = true;
        assert!(crate::exact_fixed_row_heights(&t));
        let doc = doc_with_page(vec![Block::Table(t)], 800_000);
        let placed = place_doc(&doc, &ApproxFontMetrics);
        let fits = table_cell_fits(&doc, &placed, &ApproxFontMetrics, 0, 0).expect("fits");
        assert!(fits[0].fixed, "{:?}", fits[0]);
    }

    /// #613 검수(막는 것 6) — 중첩된 바닥값 표의 행 높이 계산은 깊이마다 같은 칸을 여러 번 다시 조판하지 않는다
    /// (깊이 하나가 늘 때 글자 폭 측정 횟수가 두 배를 넘지 않는다 — 전에는 세 배씩 늘었다).
    #[test]
    fn nested_floor_tables_do_not_re_typeset_exponentially() {
        use std::cell::Cell as Counter;
        struct Counting(Counter<usize>);
        impl FontMetricsProvider for Counting {
            fn advance_width(&self, _font: &FontKey, _ch: char, size: i32) -> f64 {
                self.0.set(self.0.get() + 1);
                size as f64
            }
        }
        fn nest(depth: usize) -> Table {
            let mut t = fixed_height_table(1, 500, false);
            t.cells[0].blocks = if depth == 0 {
                vec![
                    Block::Paragraph(para("가나다")),
                    Block::Paragraph(para("라마바")),
                ]
            } else {
                vec![Block::Table(nest(depth - 1)), Block::Paragraph(para("끝"))]
            };
            t
        }
        let doc = doc_with_page(vec![], 800_000);
        let calls = |depth: usize| {
            let fonts = Counting(Counter::new(0));
            crate::table_height(&nest(depth), 40_000.0, &doc, &fonts);
            fonts.0.get()
        };
        let (a, b) = (calls(5), calls(6));
        assert!(b <= a * 2, "깊이 5 → 6: {a} → {b}");
    }

    /// #613 검수(권장 1) — 칸 아래로 삐져나가는 글자처럼 취급 그림(기준선은 칸 안)은 행을 키운다.
    #[test]
    fn a_floor_row_grows_for_an_inline_object_running_past_it() {
        let mut t = fixed_height_table(1, 9_000, false);
        t.cells[0].blocks = vec![Block::Paragraph(Paragraph {
            runs: vec![Run {
                char_shape: 0,
                content: vec![Inline::Image(ImageRef {
                    bin_ref: "pic".into(),
                    width: 2_000,
                    height: 10_000,
                    treat_as_char: true,
                    source_xml: None,
                })],
                ..Default::default()
            }],
            ..Default::default()
        })];
        let placed = place_doc(
            &doc_with_page(vec![Block::Table(t)], 800_000),
            &ApproxFontMetrics,
        );
        let table = &placed.pages[0].tables[0];
        let image = &placed.pages[0].images[0];
        assert!(
            image.y + image.h <= table.y + table.h + 0.5,
            "그림이 칸 안: {} > {}",
            image.y + image.h,
            table.y + table.h
        );
    }

    /// #613 검수(권장 2) — 밑줄만 있는 빈칸 줄(서명란)도 그리는 줄이다: 칸 밖으로 밀리면 행이 자란다.
    #[test]
    fn an_underlined_blank_line_counts_as_ink() {
        let mut doc = doc_with_page(vec![], 800_000);
        doc.char_shapes.push(CharShape {
            underline: true,
            ..Default::default()
        });
        let mut blank = para("        ");
        blank.runs[0].char_shape = 1;
        let mut t = fixed_height_table(1, 1_500, false);
        t.cells[0].blocks = vec![Block::Paragraph(para("서명")), Block::Paragraph(blank)];
        doc.sections[0].blocks = vec![Block::Table(t)];
        let placed = place_doc(&doc, &ApproxFontMetrics);
        assert!(
            placed.pages[0].tables[0].h > 1_500.0,
            "밑줄 줄을 담으려 행이 자란다"
        );
        assert!(placed.pages[0].clipped_cells.is_empty());
    }

    /// #613 검수(권장 4) — 반복 머리 행이 바닥값으로 쪽 높이 이상 자라도 쪽이 폭증하지 않는다.
    #[test]
    fn a_header_row_taller_than_the_page_does_not_explode_pages() {
        let mut t = fixed_height_table(3, 1_000, false);
        t.split_over_tall_cells = true;
        t.repeat_first_row = true;
        t.cells[0].blocks = vec![Block::Paragraph(para(&["가"; 12].join("\n")))];
        t.cells[1].blocks = vec![Block::Paragraph(para(&["나"; 5].join("\n")))];
        let doc = doc_with_page(vec![Block::Table(t)], 8_000);
        let placed = place_doc(&doc, &ApproxFontMetrics);
        assert!(placed.pages.len() <= 6, "{}쪽", placed.pages.len());
    }

    /// #613 — 내용이 저장 높이에 들어가면 `noAdjust="1"` 표의 행 높이는 선언값 그대로(±0) 유지된다.
    #[test]
    fn noadjust_fitting_content_keeps_declared_row_height_unchanged() {
        let mut t = fixed_height_table(1, 5_000, false);
        t.cells[0].blocks = vec![Block::Paragraph(para("한 줄"))];
        let doc = doc_with_page(vec![Block::Table(t.clone())], 800_000);
        let placed = place_doc(&doc, &ApproxFontMetrics);
        let reserved = crate::table_height(&t, 40_000.0, &doc, &ApproxFontMetrics);
        assert_eq!(placed.pages[0].tables[0].h, 5_000.0);
        assert_eq!(reserved, 5_000.0);
        assert!(placed.pages[0].clipped_cells.is_empty());
    }

    /// #613 — 저장 줄 범위(`Cell::stored_line_extent`)가 있는 표(= `.hwp` 꼴)는 `Table::grow_fixed_rows`
    /// 가 키우기 규칙을 맡으므로 `apply_row_overrides` 의 정확값 규칙을 그대로 유지한다.
    #[test]
    fn stored_line_extent_table_keeps_exact_row_height_rule() {
        let mut t = fixed_height_table(1, 1_500, false);
        t.cells[0].blocks = (0..6)
            .map(|_| Block::Paragraph(para("넘치는 글")))
            .collect();
        t.cells[0].stored_line_extent = Some(1_000); // 1_000 + CELL_PAD(280) = 1_280 <= 1_500
        let doc = doc_with_page(vec![Block::Table(t.clone())], 800_000);
        let placed = place_doc(&doc, &ApproxFontMetrics);
        let reserved = crate::table_height(&t, 40_000.0, &doc, &ApproxFontMetrics);
        assert_eq!(placed.pages[0].tables[0].h, 1_500.0);
        assert_eq!(reserved, 1_500.0);
        assert_eq!(placed.pages[0].clipped_cells.len(), 1);
        let fits = table_cell_fits(&doc, &placed, &ApproxFontMetrics, 0, 0).expect("fits");
        assert!(fits[0].fixed && fits[0].overflow, "{:?}", fits[0]);
    }

    /// #613 — 사용자가 행 높이를 직접 편집한 표(`geometry_edited`, 열 너비 편집 없음)는 사용자 지정 정확값을
    /// 유지한다. 열 너비 편집(`col_widths_edited`)까지 함께 켜지면 행이 다시 내용만큼 자란다.
    #[test]
    fn geometry_edited_fixed_table_keeps_user_row_heights() {
        let mut t = fixed_height_table(1, 1_500, false);
        t.cells[0].blocks = (0..6)
            .map(|_| Block::Paragraph(para("넘치는 글")))
            .collect();
        t.geometry_edited = true;
        let doc = doc_with_page(vec![Block::Table(t.clone())], 800_000);
        let placed = place_doc(&doc, &ApproxFontMetrics);
        let reserved = crate::table_height(&t, 40_000.0, &doc, &ApproxFontMetrics);
        assert_eq!(placed.pages[0].tables[0].h, 1_500.0);
        assert_eq!(reserved, 1_500.0);
        assert_eq!(placed.pages[0].clipped_cells.len(), 1);
        let fits = table_cell_fits(&doc, &placed, &ApproxFontMetrics, 0, 0).expect("fits");
        assert!(fits[0].fixed && fits[0].overflow, "{:?}", fits[0]);

        let mut col_resized = t;
        col_resized.col_widths_edited = true;
        let doc2 = doc_with_page(vec![Block::Table(col_resized)], 800_000);
        let placed2 = place_doc(&doc2, &ApproxFontMetrics);
        assert!(placed2.pages[0].tables[0].h > 1_500.0);
        assert!(placed2.pages[0].clipped_cells.is_empty());
        let fits2 = table_cell_fits(&doc2, &placed2, &ApproxFontMetrics, 0, 0).expect("fits");
        assert!(!fits2[0].fixed && !fits2[0].overflow, "{:?}", fits2[0]);
    }

    /// #613 — 바닥값으로 자란 `noAdjust="1"` 표가 쪽 경계를 넘을 때 `NaiveLayout`(예약) · `place_doc`(그리기) ·
    /// `block_pages` 세 경로가 같은 쪽 수로 맞는다(LOCKSTEP).
    #[test]
    fn noadjust_floor_growth_stays_in_lockstep_between_naive_and_place_doc() {
        use crate::LayoutEngine;
        let mut t = fixed_height_table(3, 1_500, false);
        for cell in &mut t.cells {
            cell.blocks = (0..4)
                .map(|_| Block::Paragraph(para("넘치는 줄")))
                .collect();
        }
        // 저장 높이 합(4,500)은 한 쪽(8,000)에 들어가지만, 각 행이 4줄로 자라면 두 쪽 이상으로 나뉜다.
        let doc = doc_with_page(vec![Block::Table(t), Block::Paragraph(para("끝"))], 8_000);
        let placed = place_doc(&doc, &ApproxFontMetrics);
        let naive = crate::NaiveLayout.layout(&doc, &ApproxFontMetrics).unwrap();
        let walked = block_pages(&doc, &ApproxFontMetrics);
        assert!(
            placed.pages.len() >= 2,
            "자란 행이 쪽을 넘겨야 한다: {}쪽",
            placed.pages.len()
        );
        assert_eq!(
            naive.pages.len(),
            placed.pages.len(),
            "LOCKSTEP: NaiveLayout {} == place_doc {}",
            naive.pages.len(),
            placed.pages.len()
        );
        let end_page = placed
            .pages
            .iter()
            .position(|pg| pg.glyphs.iter().any(|g| g.ch == '끝'))
            .expect("끝 문단");
        assert_eq!(walked[0][1], end_page, "block_pages 도 같은 끝 쪽");
        assert!(
            placed.pages.iter().all(|pg| pg.clipped_cells.is_empty()),
            "자란 행에서는 잘림 기록이 없어야 한다"
        );
    }

    /// #347 / #613 — an exact-height row (`geometry_edited` or `.hwp` stored-line table) does not
    /// grow, and its overflowing text is clipped at the cell box while the fit query flags that
    /// cell. Reserve (page count, table height) stays in lockstep. (Unedited HWPX `noAdjust="1"`
    /// without stored lines now grows as a floor — covered by the #613 tests above.)
    fn overfull_fixed_table() -> Table {
        let mut t = fixed_height_table(3, 1500, false);
        t.geometry_edited = true;
        // Row 1 gets far more text than a 1500-HWPUNIT row holds (1000-size glyphs → ~1 line fits).
        t.cells[1].blocks = (0..6)
            .map(|_| Block::Paragraph(para("넘치는 글")))
            .collect();
        t
    }

    #[test]
    fn fixed_row_overflow_is_clipped_not_drawn_over_the_next_row() {
        let doc = doc_with_page(vec![Block::Table(overfull_fixed_table())], 800_000);
        let placed = place_doc(&doc, &ApproxFontMetrics);
        let pg = &placed.pages[0];
        let t = pg.tables.first().expect("표");
        let row1 = t.cells.iter().find(|c| c.row == 1).unwrap();
        let bottom = row1.y + row1.h;
        let row2_top = t.cells.iter().find(|c| c.row == 2).unwrap().y;
        assert!((bottom - row2_top).abs() < 1e-6, "rows are contiguous");
        // Glyphs of row 1's text ("넘치는 글") must stay inside row 1's box.
        let spill: Vec<f64> = pg
            .glyphs
            .iter()
            .filter(|g| g.ch == '넘' && g.baseline > bottom + 0.5)
            .map(|g| g.baseline)
            .collect();
        assert!(
            spill.is_empty(),
            "overflow painted below the cell: {spill:?}"
        );
        assert!(
            pg.glyphs.iter().any(|g| g.ch == '넘'),
            "the lines that fit still draw"
        );
        // Row 2's own text still draws.
        assert_eq!(pg.glyphs.iter().filter(|g| g.ch == '행').count(), 2);
        // LOCKSTEP: the fixed rows keep their exact height.
        assert_eq!(t.h, 4500.0);
    }

    #[test]
    fn auto_fit_row_is_never_clipped() {
        let mut t = overfull_fixed_table();
        t.fixed_row_heights = false; // same content, rows may grow
        let doc = doc_with_page(vec![Block::Table(t)], 800_000);
        let placed = place_doc(&doc, &ApproxFontMetrics);
        assert_eq!(
            placed.pages[0]
                .glyphs
                .iter()
                .filter(|g| g.ch == '넘')
                .count(),
            6,
            "every line draws when the row grows"
        );
    }

    #[test]
    fn cell_fit_flags_only_the_overflowing_fixed_cell() {
        let doc = doc_with_page(vec![Block::Table(overfull_fixed_table())], 800_000);
        let placed = place_doc(&doc, &ApproxFontMetrics);
        let fits = table_cell_fits(&doc, &placed, &ApproxFontMetrics, 0, 0).expect("표 자리");
        assert_eq!(fits.len(), 3);
        let over: Vec<usize> = fits.iter().filter(|f| f.overflow).map(|f| f.row).collect();
        assert_eq!(over, vec![1], "{fits:#?}");
        let f1 = &fits[1];
        assert!(f1.fixed && f1.height == 1500.0);
        assert_eq!(f1.available_height, 1500.0 - crate::CELL_PAD);
        assert!(f1.content_height > f1.available_height);
        assert_eq!(f1.lines, 6);
        // Capacity agrees with the content measure: `line_capacity` lines of the probe style fit,
        // one more does not.
        assert!(f1.line_capacity >= 1 && f1.line_capacity < 6, "{f1:?}");
        assert!(f1.line_advance > 0.0 && f1.chars_per_line > 0);
        // An unedited 1-line cell fits and reports the same capacity (same style, same box).
        assert!(!fits[0].overflow && fits[0].line_capacity == f1.line_capacity);
        // Not a table / out of range → None.
        assert!(table_cell_fits(&doc, &placed, &ApproxFontMetrics, 0, 9).is_none());
    }

    #[test]
    fn line_capacity_and_chars_per_line_match_the_content_measure() {
        // `chars_per_line × line_capacity` 한글 in one paragraph fits; one line more overflows.
        let doc = doc_with_page(vec![Block::Table(overfull_fixed_table())], 800_000);
        let placed = place_doc(&doc, &ApproxFontMetrics);
        let f = table_cell_fits(&doc, &placed, &ApproxFontMetrics, 0, 0).unwrap()[1].clone();
        for (n, expect_overflow) in [(f.line_capacity, false), (f.line_capacity + 1, true)] {
            let mut t = overfull_fixed_table();
            let text = "가".repeat(f.chars_per_line * n);
            t.cells[1].blocks = vec![Block::Paragraph(para(&text))];
            let doc = doc_with_page(vec![Block::Table(t)], 800_000);
            let placed = place_doc(&doc, &ApproxFontMetrics);
            let g = &table_cell_fits(&doc, &placed, &ApproxFontMetrics, 0, 0).unwrap()[1];
            assert_eq!(g.lines, n, "chars_per_line is the real wrap: {g:?}");
            assert_eq!(g.overflow, expect_overflow, "n={n} {g:?}");
        }
    }

    #[test]
    fn page_usage_reports_body_fill() {
        let doc = doc_with_page(vec![Block::Table(overfull_fixed_table())], 800_000);
        let placed = place_doc(&doc, &ApproxFontMetrics);
        let u = page_usage(&placed);
        assert_eq!(u.len(), 1);
        assert_eq!(u[0].body_height, 800_000.0);
        assert!((u[0].used_height - 4500.0).abs() < 1.0, "{u:?}");
    }

    #[test]
    fn table_anchor_paragraph_reserves_no_height() {
        use crate::LayoutEngine;
        // A pure table-anchor paragraph (empty, is_table_anchor) reserves NO vertical space: the table
        // starts at the page top, exactly as if the anchor weren't there. A normal empty paragraph would
        // push the table down by one line. Regression for the benchmark1 phantom-anchor over-reservation.
        let anchor = Paragraph {
            is_table_anchor: true,
            ..Default::default()
        };
        let doc = doc_with_page(
            vec![Block::Paragraph(anchor), Block::Table(n_row_table(2))],
            800_000,
        );
        let placed = place_doc(&doc, &ApproxFontMetrics);
        let t = placed.pages[0]
            .tables
            .first()
            .expect("table placed on page 0");
        assert!(
            (t.y - 0.0).abs() < 1.0,
            "anchor reserves no line → table top at page-top (mt=0), got {}",
            t.y
        );
        // Lockstep with the oracle.
        let naive = crate::NaiveLayout
            .layout(&doc, &ApproxFontMetrics)
            .unwrap()
            .pages
            .len();
        assert_eq!(
            placed.pages.len(),
            naive,
            "place_doc {} == NaiveLayout {naive}",
            placed.pages.len()
        );
    }

    #[test]
    fn frame_wrapper_table_unwraps_and_splits_at_row_granularity() {
        use crate::LayoutEngine;
        // 자가진단표 regression: a 1×1 table whose only cell wraps a 20-row nested table, preceded by a
        // heading paragraph (vert>0). The nested grid must be PROMOTED and SPLIT at row boundaries
        // (flowing from the heading's page) — NOT bumped whole to the next page as one atomic 1×1 row.
        let frame = CellEdge {
            color: Color {
                r: 0,
                g: 0,
                b: 0,
                a: 255,
            },
            style: LineStyle::Solid,
            width_px: 2.0,
        };
        let outer = Table {
            rows: 1,
            cols: 1,
            col_widths: vec![1],
            cells: vec![Cell {
                row: 0,
                col: 0,
                blocks: vec![Block::Table(n_row_table(20))],
                borders: [Some(frame); 4],
                ..Default::default()
            }],
            ..Default::default()
        };
        let doc = doc_with_page(
            vec![Block::Paragraph(para("Ⅰ. 자가진단표")), Block::Table(outer)],
            8000,
        );
        let placed = place_doc(&doc, &ApproxFontMetrics);
        // Promoted + split: ≥2 row fragments (the atomic 1×1 outer would have yielded exactly one).
        let frags: Vec<&PlacedTable> = placed.pages.iter().flat_map(|p| p.tables.iter()).collect();
        assert!(
            frags.len() >= 2,
            "frame wrapper splits into ≥2 row fragments, got {}",
            frags.len()
        );
        // Promoted to the inner 20×1, not the 1×1 outer.
        assert_eq!(
            frags[0].rows, 20,
            "fragments are keyed to the promoted inner table (20 rows)"
        );
        // Flows from the heading's page (page 0), not bumped to a fresh page.
        assert!(
            !placed.pages[0].tables.is_empty(),
            "the grid starts on the heading's page"
        );
        // The outer frame is redrawn on the first fragment's page (a stroked box continues across the split).
        assert!(
            !placed.pages[0].lines.is_empty(),
            "the frame box draws on the first fragment"
        );
        // Lockstep with the oracle.
        let naive = crate::NaiveLayout
            .layout(&doc, &ApproxFontMetrics)
            .unwrap()
            .pages
            .len();
        assert_eq!(
            placed.pages.len(),
            naive,
            "place_doc {} == NaiveLayout {naive}",
            placed.pages.len()
        );
    }

    #[test]
    fn table_that_fits_yields_exactly_one_fragment() {
        // A 2-row table on a tall page → ONE PlacedTable covering 0..rows (byte-identical to pre-split).
        let doc = doc_with_page(vec![Block::Table(n_row_table(2))], 800_000);
        let placed = place_doc(&doc, &ApproxFontMetrics);
        let frags: Vec<&PlacedTable> = placed.pages.iter().flat_map(|p| p.tables.iter()).collect();
        assert_eq!(frags.len(), 1, "a fitting table is one fragment");
        assert_eq!((frags[0].first_row, frags[0].last_row), (0, 2));
        assert_eq!(placed.pages.len(), 1, "no extra pages");
    }

    #[test]
    fn text_only_cell_row_taller_than_page_continues_without_duplicate_glyphs() {
        use crate::LayoutEngine;

        let mut table = n_row_table(2);
        table.split_over_tall_cells = true;
        table.cells[1].blocks = vec![Block::Paragraph(para(
            "가\n나\n다\n라\n마\n바\n사\n아\n자\n차\n카\n타",
        ))];
        let doc = doc_with_page(vec![Block::Table(table.clone())], 5_000);
        let placed = place_doc(&doc, &ApproxFontMetrics);
        let naive = crate::NaiveLayout
            .layout(&doc, &ApproxFontMetrics)
            .expect("continued cell layout");
        assert_eq!(placed.pages.len(), naive.pages.len(), "LOCKSTEP");
        assert!(placed.pages.len() >= 3, "one over-tall row must continue");
        assert_eq!(
            placed
                .pages
                .iter()
                .flat_map(|page| &page.glyphs)
                .filter(|glyph| glyph.ch != '행')
                .count(),
            12,
            "each continued cell glyph is painted exactly once"
        );
        assert_eq!(block_pages(&doc, &ApproxFontMetrics)[0], vec![0]);

        table.cells[1].source_page_segments = 5;
        assert_eq!(
            crate::over_tall_cell_fragments(&table, 1, 12_000.0, 4_000.0, 5_000.0)
                .expect("stored clean continuation lower bound")
                .len(),
            5,
            "clean HWPX lineseg resets preserve a content-free minimum fragment count"
        );
        table.cells[0].dirty.mark();
        assert_eq!(
            crate::over_tall_cell_fragments(&table, 1, 12_000.0, 4_000.0, 5_000.0)
                .expect("an edit in another cell")
                .len(),
            5,
            "an edited cell leaves the evidence of the others, as the saved file does (#694)"
        );
        table.cells[1].source_page_segments = 0;
        assert_eq!(
            crate::over_tall_cell_fragments(&table, 1, 12_000.0, 4_000.0, 5_000.0)
                .expect("measured continuation")
                .len(),
            3,
            "an edited cell has no source segments left (`drop_stale_stored_lines`)"
        );
        table.cells[0].dirty = Default::default();
        table.cells[1].source_page_segments = 257;
        assert_eq!(
            crate::over_tall_cell_fragments(&table, 1, 12_000.0, 4_000.0, 5_000.0)
                .expect("oversize untrusted cache falls back to measurement")
                .len(),
            3,
            "hostile lineseg reset counts cannot manufacture unbounded pages"
        );
        table.cells[1].source_page_segments = 5;
        table.repeat_first_row = true;
        let source_locked = doc_with_page(vec![Block::Table(table.clone())], 5_000);
        let source_placed = place_doc(&source_locked, &ApproxFontMetrics);
        assert!(source_placed.pages.len() >= 5);
        assert_eq!(
            source_placed
                .pages
                .iter()
                .flat_map(|page| &page.glyphs)
                .filter(|glyph| glyph.ch == '행')
                .count(),
            source_placed.pages.len(),
            "the first row is repeated once per continued page"
        );
        assert_eq!(
            source_placed
                .pages
                .iter()
                .flat_map(|page| &page.glyphs)
                .filter(|glyph| glyph.ch != '행')
                .count(),
            12,
            "source fragment lower bounds cannot duplicate or lose body glyphs"
        );
        assert_eq!(
            crate::NaiveLayout
                .layout(&source_locked, &ApproxFontMetrics)
                .unwrap()
                .pages
                .len(),
            source_placed.pages.len(),
            "source-fragment continuation remains LOCKSTEP"
        );

        table.split_over_tall_cells = false;
        let legacy = doc_with_page(vec![Block::Table(table)], 5_000);
        assert_eq!(place_doc(&legacy, &ApproxFontMetrics).pages.len(), 1);
        assert_eq!(
            crate::NaiveLayout
                .layout(&legacy, &ApproxFontMetrics)
                .unwrap()
                .pages
                .len(),
            1,
            "pageBreak=NONE remains bounded legacy overflow"
        );
    }

    #[test]
    fn keep_together_fits_current_page_without_advancing() {
        use crate::LayoutEngine;

        let table = fixed_height_table(2, 2_000, true);
        let doc = doc_with_page(
            vec![Block::Paragraph(para("앞")), Block::Table(table)],
            6_000,
        );
        let placed = place_doc(&doc, &ApproxFontMetrics);
        let fragments = placed.pages[0].tables.iter().collect::<Vec<_>>();
        assert_eq!(placed.pages.len(), 1);
        assert_eq!(fragments.len(), 1);
        assert_eq!((fragments[0].first_row, fragments[0].last_row), (0, 2));
        assert_eq!(
            crate::NaiveLayout
                .layout(&doc, &ApproxFontMetrics)
                .unwrap()
                .pages
                .len(),
            1
        );
        assert_eq!(block_pages(&doc, &ApproxFontMetrics)[0], vec![0, 0]);
    }

    #[test]
    fn keep_together_moves_whole_table_in_all_three_paginators() {
        use crate::LayoutEngine;

        let table = fixed_height_table(2, 2_700, true);
        let doc = doc_with_page(
            vec![Block::Paragraph(para("앞")), Block::Table(table)],
            6_000,
        );
        let placed = place_doc(&doc, &ApproxFontMetrics);
        assert_eq!(placed.pages.len(), 2);
        assert!(placed.pages[0].tables.is_empty());
        assert_eq!(placed.pages[1].tables.len(), 1);
        assert_eq!(
            (
                placed.pages[1].tables[0].first_row,
                placed.pages[1].tables[0].last_row
            ),
            (0, 2)
        );
        assert_eq!(
            crate::NaiveLayout
                .layout(&doc, &ApproxFontMetrics)
                .unwrap()
                .pages
                .len(),
            2
        );
        assert_eq!(block_pages(&doc, &ApproxFontMetrics)[0], vec![0, 1]);
    }

    #[test]
    fn keep_together_over_tall_table_keeps_row_fragment_fallback() {
        use crate::LayoutEngine;

        let table = fixed_height_table(3, 3_000, true);
        let doc = doc_with_page(
            vec![Block::Paragraph(para("앞")), Block::Table(table)],
            6_000,
        );
        let placed = place_doc(&doc, &ApproxFontMetrics);
        assert!(
            !placed.pages[0].tables.is_empty(),
            "over-tall keep-together table must not waste the current page"
        );
        let fragments = placed
            .pages
            .iter()
            .flat_map(|page| &page.tables)
            .collect::<Vec<_>>();
        assert!(fragments.len() >= 2);
        assert_eq!(fragments.first().unwrap().first_row, 0);
        assert_eq!(fragments.last().unwrap().last_row, 3);
        assert_eq!(
            crate::NaiveLayout
                .layout(&doc, &ApproxFontMetrics)
                .unwrap()
                .pages
                .len(),
            placed.pages.len()
        );
        assert_eq!(block_pages(&doc, &ApproxFontMetrics)[0][1], 0);
    }

    #[test]
    fn default_table_retains_row_fragmentation() {
        let table = fixed_height_table(2, 2_700, false);
        let doc = doc_with_page(
            vec![Block::Paragraph(para("앞")), Block::Table(table)],
            6_000,
        );
        let placed = place_doc(&doc, &ApproxFontMetrics);
        assert!(!placed.pages[0].tables.is_empty());
        assert!(!placed.pages[1].tables.is_empty());
        assert_eq!(placed.pages[0].tables[0].first_row, 0);
        assert_eq!(placed.pages[0].tables[0].last_row, 1);
    }

    /// 한 단 문서의 블록마다 시작하는 쪽. place_doc 과 NaiveLayout 의 쪽 수가 같은지도 본다.
    fn block_pages_in_lockstep(doc: &SemanticDoc) -> Vec<usize> {
        use crate::LayoutEngine;
        let pages = block_pages(doc, &ApproxFontMetrics).remove(0);
        // A block that ends on a later page counts where it starts.
        let count = place_doc(doc, &ApproxFontMetrics).pages.len();
        assert!(pages.iter().all(|&page| page < count));
        let naive = crate::NaiveLayout.layout(doc, &ApproxFontMetrics);
        assert_eq!(naive.unwrap().pages.len(), count);
        pages
    }

    /// 「다음 문단과 함께」 — 제목 둘과 본문. 한 줄은 1,600 을 쓰고 줄 높이는 1,000 이다: 본문 첫 줄은 5,800 에서 끝난다.
    #[test]
    fn a_heading_goes_to_the_next_page_with_the_paragraph_it_is_kept_with() {
        let doc = |keep: bool, next: Block, height: i32| {
            let heading = |text: &str| {
                let mut p = para(text);
                p.para_shape = usize::from(keep);
                Block::Paragraph(p)
            };
            let first = Block::Paragraph(para("앞"));
            let blocks = vec![first, heading("제목"), heading("소제목"), next];
            let mut doc = doc_with_page(blocks, height);
            for (keep_with_next, keep_lines) in [(true, false), (false, true)] {
                doc.para_shapes.push(ParaShape {
                    keep_with_next,
                    keep_lines,
                    ..Default::default()
                });
            }
            doc
        };
        let pages =
            |keep, next: &Block, height| block_pages_in_lockstep(&doc(keep, next.clone(), height));
        let body = Block::Paragraph(para("본문\n둘째 줄"));
        // 첫 줄이 들어가면 그대로, 안 들어가면 제목 둘이 함께 넘어간다.
        assert_eq!(pages(true, &body, 5_800), [0, 0, 0, 0]);
        assert_eq!(pages(true, &body, 5_799), [0, 1, 1, 1]);
        assert_eq!(pages(false, &body, 5_799), [0, 0, 0, 1]);
        // 묶음이 한 쪽보다 크면 묶지 않는다.
        assert_eq!(pages(true, &body, 4_199), [0, 0, 1, 1]);

        // 다음 문단이 「문단 보호」 면 두 줄이 다 들어가야 한다.
        let Block::Paragraph(mut protected) = body.clone() else {
            unreachable!()
        };
        protected.para_shape = 2;
        assert_eq!(
            pages(true, &Block::Paragraph(protected), 5_800),
            [0, 1, 1, 1]
        );

        // 문서가 스스로 나눈 자리는 묶지 않는다.
        let Block::Paragraph(mut parted) = body else {
            unreachable!()
        };
        parted.page_break_before = true;
        assert_eq!(pages(true, &Block::Paragraph(parted), 5_799), [0, 0, 0, 1]);

        // 표: 나뉘는 표는 첫 행, 글자처럼 취급한 표(1×1 틀에 든 표도)는 전체가 들어가야 한다. 묶음이 아니면 행마다 나뉜다.
        let mut table = fixed_height_table(2, 1_500, false);
        table.holder_para_shape = Some(0);
        assert_eq!(
            pages(true, &Block::Table(table.clone()), 7_000),
            [0, 1, 1, 1]
        );
        assert_eq!(
            pages(false, &Block::Table(table.clone()), 7_000),
            [0, 0, 0, 0]
        );
        let mut frame = n_row_table(1);
        frame.holder_para_shape = Some(0);
        frame.cells[0].blocks = vec![Block::Table(table.clone())];
        assert!(crate::unwrap_frame_table(&frame).is_some());
        assert_eq!(pages(true, &Block::Table(frame), 7_000), [0, 1, 1, 1]);
        table.treat_as_char = Some(false);
        assert_eq!(pages(true, &Block::Table(table), 7_000), [0, 0, 0, 0]);
    }

    /// #659 — a clean HWPX table may use the remaining page-foot box for its LAST row when shortening
    /// only removes blank reserve. The following forced break then advances once, not once for a false
    /// one-row tail and once again for the authored break. A one-row table is never eligible, so the real
    /// guidance tail still advances to a fresh page. All three pagination walks must agree.
    #[test]
    fn clean_hwpx_last_row_trims_only_blank_page_foot_reserve() {
        use crate::LayoutEngine;

        let mut lead = fixed_height_table(1, 10_000, false);
        lead.geometry_edited = true; // exact synthetic spacer

        let mut target = fixed_height_table(3, 2_000, false);
        target.split_over_tall_cells = true;
        target.repeat_first_row = true;
        mark_clean_hwpx(&mut target);
        if let Block::Paragraph(paragraph) = &mut target.cells[2].blocks[0] {
            paragraph.stored_lines = vec![StoredLine {
                text_pos: 0,
                horz_pos: 0,
                horz_size: 10_000,
                vertical_pos: 0,
                vertical_size: 1_000,
                spacing: 300,
            }];
        }

        let mut authored_break = para("다음 절");
        authored_break.page_break_before = true;
        let doc = doc_with_page(
            vec![
                Block::Table(lead.clone()),
                Block::Table(target.clone()),
                Block::Paragraph(authored_break),
            ],
            15_900,
        );
        let placed = place_doc(&doc, &ApproxFontMetrics);
        let naive = crate::NaiveLayout
            .layout(&doc, &ApproxFontMetrics)
            .expect("layout");
        assert_eq!(placed.pages.len(), 2, "no false last-row tail page");
        assert_eq!(placed.pages.len(), naive.pages.len(), "LOCKSTEP");
        assert_eq!(block_pages(&doc, &ApproxFontMetrics)[0], vec![0, 0, 1]);
        let target_box = placed.pages[0]
            .tables
            .iter()
            .find(|table| table.block == 1)
            .expect("target table stays on the first page");
        assert_eq!((target_box.first_row, target_box.last_row), (0, 3));
        assert_eq!(
            target_box.h, 5_580.0,
            "the authored 1,580-HWPUNIT line reserve replaces the 2,000-HWPUNIT final row"
        );
        assert!(placed.pages[0].clipped_cells.is_empty(), "no ink is lost");

        let mut inked = target;
        inked.cells[2].blocks = vec![Block::Paragraph(para("가\n나"))];
        let rows = vec![2_000.0; 3];
        assert_eq!(
            crate::page_end_last_row_height(
                &inked,
                2,
                &rows,
                14_000.0,
                15_900.0,
                60_000.0,
                &doc,
                &ApproxFontMetrics,
            ),
            2_000.0,
            "painting text may not be trimmed"
        );

        let mut tail = fixed_height_table(1, 2_000, false);
        tail.split_over_tall_cells = true;
        tail.repeat_first_row = true;
        mark_clean_hwpx(&mut tail);
        if let Block::Paragraph(paragraph) = &mut tail.cells[0].blocks[0] {
            paragraph.stored_lines = vec![StoredLine {
                vertical_size: 1_000,
                spacing: 300,
                ..Default::default()
            }];
        }
        let mut tail_lead = fixed_height_table(1, 14_000, false);
        tail_lead.geometry_edited = true;
        let tail_doc = doc_with_page(vec![Block::Table(tail_lead), Block::Table(tail)], 15_900);
        let tail_placed = place_doc(&tail_doc, &ApproxFontMetrics);
        assert_eq!(tail_placed.pages.len(), 2, "first/only row still advances");
        assert!(tail_placed.pages[0]
            .tables
            .iter()
            .all(|table| table.block != 1));
        assert_eq!(
            tail_placed.pages[1]
                .tables
                .iter()
                .find(|table| table.block == 1)
                .expect("tail table")
                .y,
            0.0
        );
        assert_eq!(
            tail_placed.pages.len(),
            crate::NaiveLayout
                .layout(&tail_doc, &ApproxFontMetrics)
                .unwrap()
                .pages
                .len(),
            "tail LOCKSTEP"
        );
    }

    /// #659 — a clean short HWPX CELL-flow table with a repeated header moves whole instead of
    /// leaving one body row alone on the continuation page (the 4×5 cooperation-table shape).
    #[test]
    fn short_repeated_header_table_avoids_a_single_body_row_tail() {
        use crate::LayoutEngine;

        let mut lead = fixed_height_table(1, 3_500, false);
        lead.geometry_edited = true;
        let mut table = n_row_table(4);
        table.stored_row_heights = vec![2_000; 4];
        table.split_over_tall_cells = true;
        table.repeat_first_row = true;
        mark_clean_hwpx(&mut table);
        let doc = doc_with_page(vec![Block::Table(lead), Block::Table(table)], 10_000);
        let placed = place_doc(&doc, &ApproxFontMetrics);
        assert_eq!(placed.pages.len(), 2);
        assert!(placed.pages[0].tables.iter().all(|table| table.block != 1));
        let fragment = placed.pages[1]
            .tables
            .iter()
            .find(|table| table.block == 1)
            .expect("whole table on fresh page");
        assert_eq!((fragment.first_row, fragment.last_row), (0, 4));
        assert_eq!(
            placed.pages.len(),
            crate::NaiveLayout
                .layout(&doc, &ApproxFontMetrics)
                .unwrap()
                .pages
                .len(),
            "LOCKSTEP"
        );
        assert_eq!(block_pages(&doc, &ApproxFontMetrics)[0], vec![0, 1]);
    }

    #[test]
    fn page_end_auto_height_trim_has_a_minimum_and_safety_guards() {
        let doc = doc_with_page(Vec::new(), 100_000);
        let rows = vec![2_000.0; 2];
        let height = |table: &Table, vert: f64, available: f64| {
            crate::page_end_last_row_height(
                table,
                1,
                &rows,
                vert,
                available,
                60_000.0,
                &doc,
                &ApproxFontMetrics,
            )
        };
        let mut clean = n_row_table(2);
        clean.split_over_tall_cells = true;
        mark_clean_hwpx(&mut clean);
        clean.cells[1].blocks = vec![Block::Paragraph(para(""))];

        assert_eq!(
            height(&clean, 14_100.0, 15_900.0),
            1_800.0,
            "an auto-height last row may consume a safe page-foot remainder"
        );
        assert_eq!(
            crate::page_end_last_row_height(
                &clean,
                1,
                &[2_000.0, 400.0],
                99_800.0,
                100_000.0,
                60_000.0,
                &doc,
                &ApproxFontMetrics,
            ),
            400.0,
            "an auto-height row may not collapse below CELL_PAD"
        );
        assert_eq!(
            height(&clean, 14_900.0, 15_900.0),
            2_000.0,
            "a trim over 3% of the body is outside the page-foot tolerance"
        );

        let mut captioned = clean.clone();
        captioned.caption = Some(TableCaption::default());
        assert_eq!(height(&captioned, 14_100.0, 15_900.0), 2_000.0);

        let mut edited = Vec::new();
        let mut table = clean.clone();
        table.cells[0].dirty.mark();
        table.dirty.mark();
        edited.push(("cell dirty", table));
        let mut table = clean.clone();
        if let Block::Paragraph(paragraph) = &mut table.cells[0].blocks[0] {
            paragraph.dirty.mark();
        }
        edited.push(("paragraph dirty", table));
        let mut table = clean.clone();
        table.geometry_edited = true;
        edited.push(("geometry edited", table));
        let mut table = clean.clone();
        table.structure_edited = true;
        edited.push(("structure edited", table));
        let mut table = clean.clone();
        table.row_heights_edited = true;
        edited.push(("row heights edited", table));
        let mut table = clean;
        table.lines_reflowed = true;
        edited.push(("widths reflowed", table));
        // The reopened file is trimmed, so the edited document is too (#694).
        for (reason, table) in edited {
            assert_eq!(height(&table, 14_100.0, 15_900.0), 1_800.0, "{reason}");
        }
    }

    #[test]
    fn page_end_auto_height_trim_retains_half_the_original_height() {
        let doc = doc_with_page(Vec::new(), 100_000);
        let rows = vec![2_000.0; 2];
        let mut clean = n_row_table(2);
        clean.split_over_tall_cells = true;
        mark_clean_hwpx(&mut clean);
        clean.cells[1].blocks = vec![Block::Paragraph(para(""))];

        let height = |remaining: f64| {
            crate::page_end_last_row_height(
                &clean,
                1,
                &rows,
                100_000.0 - remaining,
                100_000.0,
                60_000.0,
                &doc,
                &ApproxFontMetrics,
            )
        };
        assert_eq!(
            height(800.0),
            2_000.0,
            "an empty form row may not collapse to 40% of its original height"
        );
        assert_eq!(
            height(1_000.0),
            1_000.0,
            "exactly half the original height remains eligible"
        );
    }

    #[test]
    fn page_end_trim_fails_closed_without_complete_row_evidence() {
        let doc = doc_with_page(Vec::new(), 15_900);
        let rows = vec![2_000.0; 2];
        let height = |table: &Table| {
            crate::page_end_last_row_height(
                table,
                1,
                &rows,
                14_100.0,
                15_900.0,
                60_000.0,
                &doc,
                &ApproxFontMetrics,
            )
        };
        let stored = || StoredLine {
            vertical_size: 1_000,
            spacing: 300,
            ..Default::default()
        };
        let mut fixed = fixed_height_table(2, 2_000, false);
        fixed.split_over_tall_cells = true;
        mark_clean_hwpx(&mut fixed);
        if let Block::Paragraph(paragraph) = &mut fixed.cells[1].blocks[0] {
            paragraph.stored_lines = vec![stored()];
        }
        assert_eq!(height(&fixed), 1_580.0, "complete stored line evidence");

        let mut absent = fixed.clone();
        if let Block::Paragraph(paragraph) = &mut absent.cells[1].blocks[0] {
            paragraph.stored_lines.clear();
        }
        assert_eq!(height(&absent), 2_000.0, "missing stored lines");

        // The measured pre-TIPS row is short (1,914 HU) and has one authored line cell plus plain
        // cells whose persisted edit removed their lineseg cache. It may use that reserve only
        // because the row itself is within the 3% page-foot tolerance; every cell's live full ink
        // box is still checked below. The same incomplete evidence must not authorize a tall row.
        let mut incomplete = fixed.clone();
        incomplete.cols = 2;
        incomplete.col_widths = vec![30_000; 2];
        incomplete.cells.push(Cell {
            row: 1,
            col: 1,
            blocks: vec![Block::Paragraph(para("저장 줄 없음"))],
            ..Default::default()
        });
        assert_eq!(
            crate::page_end_last_row_height(
                &incomplete,
                1,
                &[2_000.0, 1_914.0],
                68_259.0,
                70_014.0,
                60_000.0,
                &doc,
                &ApproxFontMetrics,
            ),
            1_580.0,
            "a short incomplete row still verifies every live ink box"
        );
        if let Block::Paragraph(paragraph) = &mut incomplete.cells[1].blocks[0] {
            paragraph.stored_lines[0].vertical_size = 32_657;
            paragraph.stored_lines[0].spacing = 0;
        }
        assert_eq!(
            crate::page_end_last_row_height(
                &incomplete,
                1,
                &[2_000.0, 33_720.0],
                38_495.0,
                71_432.0,
                60_000.0,
                &doc,
                &ApproxFontMetrics,
            ),
            33_720.0,
            "a tall row with incomplete evidence fails closed"
        );

        let mut repeated = fixed.clone();
        if let Block::Paragraph(paragraph) = &mut repeated.cells[1].blocks[0] {
            paragraph.stored_lines = vec![stored(), stored()];
        }
        assert_eq!(height(&repeated), 2_000.0, "repeated vertpos=0");

        let mut source_split = fixed.clone();
        source_split.cells[1].source_page_segments = 2;
        assert_eq!(height(&source_split), 2_000.0, "source page split");

        let mut nested = n_row_table(2);
        nested.split_over_tall_cells = true;
        mark_clean_hwpx(&mut nested);
        nested.cells[1].blocks = vec![Block::Table(n_row_table(1))];
        assert!(
            !cell_hides_page_end_ink(
                &nested.cells[1].blocks,
                &doc,
                60_000.0,
                &ApproxFontMetrics,
                1_800.0,
                CellVert::Center,
            ),
            "the nested-table scope guard, not the ink predicate, must reject this trim"
        );
        assert_eq!(height(&nested), 2_000.0, "mixed nested-table cell");
    }

    #[test]
    fn page_end_trim_preserves_line_boxes_objects_and_cell_images() {
        let doc = doc_with_page(Vec::new(), 15_900);
        let blocks = vec![Block::Paragraph(para("가"))];
        assert!(
            !cell_hides_ink(
                &blocks,
                &doc,
                60_000.0,
                &ApproxFontMetrics,
                900.0,
                CellVert::Center,
            ) && cell_hides_page_end_ink(
                &blocks,
                &doc,
                60_000.0,
                &ApproxFontMetrics,
                900.0,
                CellVert::Center,
            ),
            "the ordinary clip predicate stops at the baseline; page-end trim keeps the full line box"
        );

        let rows = vec![2_000.0; 2];
        let height = |table: &Table| {
            crate::page_end_last_row_height(
                table,
                1,
                &rows,
                14_100.0,
                15_900.0,
                60_000.0,
                &doc,
                &ApproxFontMetrics,
            )
        };
        let mut clean = n_row_table(2);
        clean.split_over_tall_cells = true;
        mark_clean_hwpx(&mut clean);

        let objects = [
            (
                "floating picture",
                Inline::Image(ImageRef {
                    width: 100,
                    height: 100,
                    treat_as_char: false,
                    ..Default::default()
                }),
            ),
            (
                "floating equation",
                Inline::Equation(EquationRef {
                    script: "x".into(),
                    font: String::new(),
                    base_unit: 100,
                    baseline: 0,
                    color: Color::default(),
                    width: 100,
                    height: 100,
                    treat_as_char: false,
                    version: String::new(),
                    rendered_svg: None,
                }),
            ),
            (
                "floating chart",
                Inline::Chart(ChartRef {
                    width: 100,
                    height: 100,
                    treat_as_char: false,
                    rendered_svg: None,
                }),
            ),
        ];
        for (reason, object) in objects {
            let mut table = clean.clone();
            if let Block::Paragraph(paragraph) = &mut table.cells[1].blocks[0] {
                paragraph.runs[0].content = vec![object];
            }
            assert_eq!(height(&table), 2_000.0, "{reason}");
        }

        let mut background = clean;
        background.cells[1].fill_image = Some(ImageRef::default());
        assert_eq!(height(&background), 2_000.0, "cell fill image");
    }

    #[test]
    fn single_tail_row_rule_rejects_every_scope_guard() {
        let rows = vec![2_000.0; 4];
        let mut clean = n_row_table(4);
        clean.split_over_tall_cells = true;
        clean.repeat_first_row = true;
        mark_clean_hwpx(&mut clean);
        assert!(crate::keep_table_on_fresh_lane(
            &clean, &rows, 3_500.0, 10_000.0
        ));
        // #708 — a source table whose first row holds no title cell repeats nothing and is moved all the same.
        let mut untitled = clean.clone();
        untitled.title_cells_known = true;
        assert!(!untitled.repeats_first_row());
        assert!(crate::keep_table_on_fresh_lane(
            &untitled, &rows, 3_500.0, 10_000.0
        ));

        let mut two_rows = clean.clone();
        two_rows.rows = 2;
        two_rows.cells.truncate(2);
        assert!(!crate::keep_table_on_fresh_lane(
            &two_rows,
            &rows[..2],
            6_500.0,
            10_000.0,
        ));
        assert!(!crate::keep_table_on_fresh_lane(
            &clean,
            &[3_000.0; 4],
            1_000.0,
            10_000.0,
        ));

        let mut captioned = clean.clone();
        captioned.caption = Some(TableCaption::default());
        assert!(!crate::keep_table_on_fresh_lane(
            &captioned, &rows, 3_500.0, 10_000.0,
        ));
        // An edit does not lift the rule: the saved file would bring it back (#694).
        let mut edited = clean.clone();
        edited.cells[0].dirty.mark();
        assert!(crate::keep_table_on_fresh_lane(
            &edited, &rows, 3_500.0, 10_000.0,
        ));
        let mut synthesized = clean;
        synthesized.src_span = None;
        assert!(!crate::keep_table_on_fresh_lane(
            &synthesized,
            &rows,
            3_500.0,
            10_000.0,
        ));
    }

    #[test]
    fn keep_together_advances_to_fresh_column_in_lockstep() {
        use crate::LayoutEngine;

        let mut first = para("앞");
        first.column_layout_before = Some(ColumnLayout {
            widths: vec![2_500, 2_500],
            gaps: vec![0],
            ..ColumnLayout::default()
        });
        let mut table = fixed_height_table(2, 2_700, true);
        table.col_widths = vec![2_500];
        let doc = doc_with_page(vec![Block::Paragraph(first), Block::Table(table)], 6_000);
        let placed = place_doc(&doc, &ApproxFontMetrics);
        assert_eq!(placed.pages.len(), 1);
        assert_eq!(placed.pages[0].tables.len(), 1);
        let fragment = &placed.pages[0].tables[0];
        assert!(fragment.x >= 2_500.0, "table begins in the second column");
        assert_eq!((fragment.first_row, fragment.last_row), (0, 2));
        assert_eq!(
            crate::NaiveLayout
                .layout(&doc, &ApproxFontMetrics)
                .unwrap()
                .pages
                .len(),
            1
        );
        assert_eq!(block_pages(&doc, &ApproxFontMetrics)[0], vec![0, 0]);
    }

    #[test]
    fn keep_together_over_tall_column_table_fragments_without_blank_lane() {
        use crate::LayoutEngine;

        let mut first = para("앞");
        first.column_layout_before = Some(ColumnLayout {
            widths: vec![2_500, 2_500],
            gaps: vec![0],
            ..ColumnLayout::default()
        });
        let mut table = fixed_height_table(3, 3_000, true);
        table.col_widths = vec![2_500];
        let doc = doc_with_page(vec![Block::Paragraph(first), Block::Table(table)], 6_000);
        let placed = place_doc(&doc, &ApproxFontMetrics);
        assert_eq!(placed.pages.len(), 1);
        assert!(placed.pages[0].tables.len() >= 2);
        assert!(
            placed.pages[0].tables[0].x < 2_500.0,
            "over-tall table begins in the current column instead of wasting it"
        );
        assert_eq!(placed.pages[0].tables.first().unwrap().first_row, 0);
        assert_eq!(placed.pages[0].tables.last().unwrap().last_row, 3);
        assert_eq!(
            crate::NaiveLayout
                .layout(&doc, &ApproxFontMetrics)
                .unwrap()
                .pages
                .len(),
            1
        );
        assert_eq!(block_pages(&doc, &ApproxFontMetrics)[0], vec![0, 0]);
    }

    #[test]
    fn tall_table_splits_into_contiguous_per_page_fragments() {
        use crate::LayoutEngine;
        // A 20-row table on a SHORT page → must split across pages, row by row.
        let rows = 20;
        let doc = doc_with_page(vec![Block::Table(n_row_table(rows))], 5000);
        let placed = place_doc(&doc, &ApproxFontMetrics);
        // Collect fragments in page order, each carrying its (first_row, last_row, page, height).
        let mut frags: Vec<(usize, &PlacedTable)> = Vec::new();
        for (pi, pg) in placed.pages.iter().enumerate() {
            for pt in &pg.tables {
                assert_eq!((pt.section, pt.block), (0, 0));
                frags.push((pi, pt));
            }
        }
        assert!(
            frags.len() >= 2,
            "a too-tall table splits into ≥2 fragments, got {}",
            frags.len()
        );
        // Contiguous, gap-free row coverage 0..rows, one page step per fragment.
        assert_eq!(frags.first().unwrap().1.first_row, 0, "starts at row 0");
        assert_eq!(
            frags.last().unwrap().1.last_row,
            rows,
            "ends at the last row"
        );
        for w in frags.windows(2) {
            assert_eq!(
                w[0].1.last_row, w[1].1.first_row,
                "fragments are row-contiguous (no gap/overlap)"
            );
            assert!(w[1].0 > w[0].0, "each fragment is on a later page");
            assert!(w[0].1.last_row > w[0].1.first_row, "no empty fragment");
        }
        // Fragment heights sum to the whole-table height (the reservation invariant).
        let body_w = 60000.0;
        let total_h: f64 = frags.iter().map(|(_, pt)| pt.h).sum();
        let table_h = crate::table_height(&n_row_table(rows), body_w, &doc, &ApproxFontMetrics);
        assert!(
            (total_h - table_h).abs() < 1.0,
            "fragment heights sum to table_height: {total_h} vs {table_h}"
        );
        // Every row's cell is placed in exactly one fragment (later-page rows stay clickable).
        let mut seen_rows: Vec<usize> = placed
            .pages
            .iter()
            .flat_map(|p| p.tables.iter())
            .flat_map(|t| t.cells.iter().map(|c| c.row))
            .collect();
        seen_rows.sort_unstable();
        seen_rows.dedup();
        assert_eq!(
            seen_rows,
            (0..rows).collect::<Vec<_>>(),
            "all rows have a placed cell across the fragments"
        );
        // place_doc's page count agrees with the oracle's NaiveLayout accounting (lockstep → oracle-safe).
        let naive = crate::NaiveLayout
            .layout(&doc, &ApproxFontMetrics)
            .unwrap()
            .pages
            .len();
        assert_eq!(
            placed.pages.len(),
            naive,
            "own-render pages == NaiveLayout pages (kept in lockstep)"
        );
    }

    #[test]
    fn over_tall_row_keeps_place_doc_and_naive_in_lockstep() {
        use crate::LayoutEngine;
        // A single row TALLER than the page body must NOT re-fragment in place_doc while NaiveLayout
        // leaves it whole (the over-tall row draws + clips; a following block breaks). Regression for the
        // page-drift blocker (place_doc 13 vs NaiveLayout 1).
        let tall = (0..40)
            .map(|_| Block::Paragraph(para("긴 내용")))
            .collect::<Vec<_>>();
        let t = Table {
            rows: 1,
            cols: 1,
            col_widths: vec![1],
            cells: vec![Cell {
                row: 0,
                col: 0,
                blocks: tall,
                ..Default::default()
            }],
            ..Default::default()
        };
        let doc = doc_with_page(vec![Block::Table(t)], 5000);
        let placed = place_doc(&doc, &ApproxFontMetrics).pages.len();
        let naive = crate::NaiveLayout
            .layout(&doc, &ApproxFontMetrics)
            .unwrap()
            .pages
            .len();
        assert_eq!(
            placed, naive,
            "over-tall row: place_doc {placed} == NaiveLayout {naive} (no re-fragment drift)"
        );
    }

    #[test]
    fn over_tall_table_after_heading_stays_on_the_heading_page() {
        use crate::LayoutEngine;
        // 자가진단표 regression: a heading paragraph (vert>0) followed by a 1×1 table whose single row is
        // TALLER than the body. The first-row reserve must NOT bump it to a fresh page (that left the
        // heading's page blank below the heading); the over-tall row draws on the heading's page instead.
        let tall = (0..40)
            .map(|_| Block::Paragraph(para("자가진단 항목 내용")))
            .collect::<Vec<_>>();
        let t = Table {
            rows: 1,
            cols: 1,
            col_widths: vec![1],
            cells: vec![Cell {
                row: 0,
                col: 0,
                blocks: tall,
                ..Default::default()
            }],
            ..Default::default()
        };
        let doc = doc_with_page(
            vec![Block::Paragraph(para("Ⅰ. 자가진단표")), Block::Table(t)],
            5000,
        );
        let placed = place_doc(&doc, &ApproxFontMetrics);
        // The table fragment must land on page 0 — the same page as the heading (no blank-page bump).
        let table_page = placed.pages.iter().position(|p| !p.tables.is_empty());
        assert_eq!(
            table_page,
            Some(0),
            "over-tall table starts on the heading's page, not a fresh one"
        );
        // …and the two layout paths still agree (lockstep → oracle-safe).
        let naive = crate::NaiveLayout
            .layout(&doc, &ApproxFontMetrics)
            .unwrap()
            .pages
            .len();
        assert_eq!(
            placed.pages.len(),
            naive,
            "place_doc {} == NaiveLayout {naive}",
            placed.pages.len()
        );
    }

    #[test]
    fn table_outer_margins_keep_place_doc_and_naive_in_lockstep() {
        use crate::LayoutEngine;
        // A multi-page table carrying outer margins, preceded by a paragraph (so vert>0) — the margins
        // must be accounted IDENTICALLY in both paths. Regression for the margin page-drift (9 vs 8).
        let mut tbl = n_row_table(15);
        tbl.outer_margin_top = 2000;
        tbl.outer_margin_bottom = 2000;
        let doc = doc_with_page(
            vec![Block::Paragraph(para("앞 문단")), Block::Table(tbl)],
            5000,
        );
        let placed = place_doc(&doc, &ApproxFontMetrics).pages.len();
        let naive = crate::NaiveLayout
            .layout(&doc, &ApproxFontMetrics)
            .unwrap()
            .pages
            .len();
        assert_eq!(
            placed, naive,
            "table outer margins: place_doc {placed} == NaiveLayout {naive}"
        );
    }

    #[test]
    fn consecutive_tables_get_an_outer_margin_gap() {
        // Outer margins (바깥 여백) must push the 2nd table down so back-to-back tables don't abut.
        // With 500-unit top+bottom margins the gap adds ~1000 HWPUNIT vs no margins.
        let with = bottom_table_y(500);
        let without = bottom_table_y(0);
        assert!(
            with > without + 900.0,
            "outer margins separate consecutive tables: {with} vs {without}"
        );
    }

    fn table_with_margins(top: i32, bottom: i32) -> Table {
        let mut table = one_cell_table(0);
        table.outer_margin_top = top;
        table.outer_margin_bottom = bottom;
        table
    }

    fn top_level_table_tops(doc: &SemanticDoc) -> Vec<(f64, f64)> {
        place_doc(doc, &ApproxFontMetrics).pages[0]
            .tables
            .iter()
            .filter(|table| table.ancestors.is_empty())
            .map(|table| (table.y, table.h))
            .collect()
    }

    #[test]
    fn consecutive_table_gap_is_exact_bottom_plus_top_margin() {
        use crate::LayoutEngine;

        for (first_bottom, second_top) in [(0, 0), (300, 0), (0, 700), (300, 700)] {
            let doc = doc_with(vec![
                Block::Table(table_with_margins(900, first_bottom)),
                Block::Table(table_with_margins(second_top, 800)),
            ]);
            let tables = top_level_table_tops(&doc);
            let gap = tables[1].0 - (tables[0].0 + tables[0].1);
            assert_eq!(
                gap,
                f64::from(first_bottom + second_top),
                "only the preceding bottom and following top margins form the gap"
            );
            if first_bottom > 0 && second_top > 0 {
                assert_ne!(
                    gap,
                    f64::from(first_bottom.max(second_top)),
                    "the current contract sums margins instead of collapsing to max"
                );
            }
            assert_eq!(
                tables[0].0, 7_200.0,
                "page-top suppresses the first table margin but keeps the page margin"
            );
            assert_eq!(
                place_doc(&doc, &ApproxFontMetrics).pages.len(),
                crate::NaiveLayout
                    .layout(&doc, &ApproxFontMetrics)
                    .unwrap()
                    .pages
                    .len(),
                "LOCKSTEP"
            );
            assert_eq!(block_pages(&doc, &ApproxFontMetrics)[0], vec![0, 0]);
        }
    }

    /// #647 — 한 호스트 문단에 든 글자처럼 취급 표 둘(파서가 둘째 표에 `shares_host_line`)은 그 줄에 나란히 놓인다:
    /// 같은 위끝 · 제 폭 · 앞 표 다음 x, 줄 높이 = 더 큰 표. 합친 폭이 본문 폭을 넘거나 호스트가 HWPX 앵커가 아니면
    /// 예전처럼 세로로 쌓인다. 세 조판 걸음이 같은 쪽 수를 낸다(LOCKSTEP).
    #[test]
    fn tables_in_one_host_line_sit_side_by_side() {
        use crate::LayoutEngine;

        let narrow = |w: i32, h_lines: usize, shares: bool| {
            let mut t = one_cell_table(0);
            t.col_widths = vec![w];
            t.cells[0].blocks = (0..h_lines).map(|_| Block::Paragraph(para("가"))).collect();
            t.outer_margin_left = 100;
            t.outer_margin_right = 100;
            t.shares_host_line = shares;
            t
        };
        let anchor = || {
            Block::Paragraph(Paragraph {
                is_table_anchor: true,
                provenance: Provenance {
                    source: Some(SourceFormat::Hwpx),
                    ..Default::default()
                },
                ..Default::default()
            })
        };
        let side = doc_with(vec![
            Block::Table(narrow(8_000, 1, false)),
            Block::Table(narrow(12_000, 3, true)),
            anchor(),
            Block::Table(narrow(8_000, 1, false)),
        ]);
        let placed = place_doc(&side, &ApproxFontMetrics);
        let tables: Vec<_> = placed.pages[0]
            .tables
            .iter()
            .filter(|t| t.ancestors.is_empty())
            .map(|t| (t.x, t.y, t.w, t.h))
            .collect();
        let ml = placed.pages[0].margin_left;
        assert_eq!(tables[0].1, tables[1].1, "같은 줄 = 같은 위끝");
        assert_eq!(
            (tables[0].0, tables[0].2),
            (ml + 100.0, 8_000.0),
            "제 폭 · 바깥 왼 여백"
        );
        assert_eq!(
            tables[1].0,
            ml + 100.0 + 8_000.0 + 100.0 + 100.0,
            "앞 표 다음 자리"
        );
        assert!(tables[1].3 > tables[0].3);
        assert_eq!(
            tables[2].1,
            tables[1].1 + tables[1].3,
            "다음 블록은 더 큰 표 아래(바깥 여백 0 · 간격 0)"
        );
        assert_eq!(
            place_doc(&side, &ApproxFontMetrics).pages.len(),
            crate::NaiveLayout
                .layout(&side, &ApproxFontMetrics)
                .unwrap()
                .pages
                .len(),
            "LOCKSTEP"
        );

        // 표 사이 글(빈칸 둘 = 0.5 EM × 2 × 1,000)만큼 뒤 표가 오른쪽으로 간다. 글이 남는 폭을 넘으면 줄 끝에 맞춘다.
        let second_x = |lead: &str| {
            let mut second = narrow(12_000, 1, true);
            second.host_line_lead = lead.to_string();
            let doc = doc_with(vec![
                Block::Table(narrow(8_000, 1, false)),
                Block::Table(second),
                anchor(),
            ]);
            let placed = place_doc(&doc, &ApproxFontMetrics);
            let page = &placed.pages[0];
            let body_right = page.width - page.margin_right;
            let t = page
                .tables
                .iter()
                .filter(|t| t.ancestors.is_empty())
                .nth(1)
                .unwrap();
            (t.x - page.margin_left, body_right - (t.x + t.w + 100.0))
        };
        assert_eq!(
            second_x("  ").0,
            100.0 + 8_000.0 + 100.0 + 1_000.0 + 100.0,
            "사이 빈칸 폭"
        );
        let (x, right_slack) = second_x(&" ".repeat(400));
        assert!(
            x > 8_300.0 && right_slack.abs() < 1e-6,
            "넘치는 글은 줄 끝까지만: x {x} · 남은 폭 {right_slack}"
        );

        // 묶이지 않는 경우 — 파서 표지 없음 · 본문 폭 초과 · HWPX 앵커 아님: 예전처럼 쌓인다.
        let stacked = |blocks| {
            let doc = doc_with(blocks);
            let tops = top_level_table_tops(&doc);
            tops[1].0 > tops[0].0
        };
        assert!(stacked(vec![
            Block::Table(narrow(8_000, 1, false)),
            Block::Table(narrow(12_000, 1, false)),
            anchor(),
        ]));
        assert!(stacked(vec![
            Block::Table(narrow(40_000, 1, false)),
            Block::Table(narrow(40_000, 1, true)),
            anchor(),
        ]));
        assert!(stacked(vec![
            Block::Table(narrow(8_000, 1, false)),
            Block::Table(narrow(12_000, 1, true)),
            Block::Paragraph(Paragraph {
                is_table_anchor: true,
                ..Default::default()
            }),
        ]));
        // 호스트에 글 아닌 개체(책갈피 등)가 있으면 표만 품은 호스트가 아니다.
        let mut busy = match anchor() {
            Block::Paragraph(p) => p,
            Block::Table(_) => unreachable!(),
        };
        busy.runs = vec![Run {
            content: vec![Inline::Bookmark("표".into())],
            ..Default::default()
        }];
        assert!(stacked(vec![
            Block::Table(narrow(8_000, 1, false)),
            Block::Table(narrow(12_000, 1, true)),
            Block::Paragraph(busy),
        ]));
        // 앞 표가 묶이지 못하면(열 너비 모름) 줄을 함께 쓰는 뒤 표들도 묶지 않는다 — 줄 왼쪽부터 놓으면 앞 표 자리를 덮는다.
        let mut unknown = narrow(8_000, 1, false);
        unknown.col_widths.clear();
        let doc = doc_with(vec![
            Block::Table(unknown),
            Block::Table(narrow(8_000, 1, true)),
            Block::Table(narrow(8_000, 1, true)),
            anchor(),
        ]);
        let tops = top_level_table_tops(&doc);
        assert!(
            tops[2].0 > tops[1].0 && tops[1].0 > tops[0].0,
            "셋 다 쌓인다: {tops:?}"
        );
    }

    /// #647 — 1×1 틀로 감싼 표 뒤 간격은 벗긴 안쪽 표의 아래 여백(바깥이 0 이면 안쪽 값)이다 — 세 걸음이 같은 값.
    #[test]
    fn a_frame_table_keeps_its_inner_tables_bottom_margin() {
        let mut inner = one_cell_table(0);
        inner.rows = 2;
        inner.cells.push(Cell {
            row: 1,
            col: 0,
            blocks: vec![Block::Paragraph(para("나"))],
            ..Default::default()
        });
        inner.outer_margin_bottom = 700;
        let mut frame = one_cell_table(0);
        frame.cells[0].blocks = vec![Block::Table(inner)];
        assert!(crate::unwrap_frame_table(&frame).is_some(), "전제: 틀");
        let doc = doc_with(vec![
            Block::Table(frame),
            Block::Table(table_with_margins(0, 0)),
        ]);
        let tops = top_level_table_tops(&doc);
        let last = tops.last().unwrap().0;
        let first_bottom = tops
            .iter()
            .map(|t| t.0 + t.1)
            .filter(|b| *b <= last)
            .fold(0.0, f64::max);
        assert_eq!(last - first_bottom, 700.0, "안쪽 표 아래 여백: {tops:?}");
    }

    /// #647 — 저장 줄 없는 호스트 줄(구역 정의 문단 등)의 간격은 문단 모양으로 셈한다: 비율 60 % · 글자 1,500 이면
    /// −600.
    #[test]
    fn an_unstored_host_line_derives_its_spacing_from_the_paragraph_shape() {
        let host = |para_shape: usize| {
            Block::Paragraph(Paragraph {
                is_table_anchor: true,
                para_shape,
                runs: vec![Run {
                    char_shape: 1,
                    ..Default::default()
                }],
                provenance: Provenance {
                    source: Some(SourceFormat::Hwpx),
                    ..Default::default()
                },
                ..Default::default()
            })
        };
        let table = |stored: bool, spacing: i32| {
            let mut t = table_with_margins(0, 0);
            t.in_host_line = true;
            t.host_line_stored = stored;
            t.source_anchor_spacing_after = spacing;
            t
        };
        let doc_of = |blocks| {
            let mut doc = doc_with(blocks);
            doc.char_shapes.push(CharShape {
                height: 1_500,
                ..Default::default()
            });
            doc.para_shapes.push(ParaShape {
                line_spacing_type: LineSpacingType::Percent,
                line_spacing_value: 60,
                ..Default::default()
            });
            doc
        };
        let gap = |doc: &SemanticDoc| {
            let tops = top_level_table_tops(doc);
            tops[1].0 - (tops[0].0 + tops[0].1)
        };
        // 첫 표는 저장 줄 없음, 둘째 표는 저장 줄(간격 300)이 있는 문서 → 첫 표 뒤 −600
        let mixed = doc_of(vec![
            Block::Table(table(false, 0)),
            host(1),
            Block::Table(table(true, 300)),
            host(1),
            Block::Table(table(true, 0)),
            host(1),
        ]);
        assert_eq!(gap(&mixed), -600.0, "글자 1,500 × (60 % − 100 %)");
        let after = |i: usize| {
            let Block::Table(t) = &mixed.sections[0].blocks[i] else {
                unreachable!()
            };
            crate::table_after_advance(t, &mixed.sections[0].blocks, i, &mixed)
        };
        assert_eq!(after(0), -600.0);
        assert_eq!(after(2), 300.0, "저장 줄이 있으면 저장 간격");
        // 저장 줄이 하나도 없는 문서(변환 · 합성)도 같다
        let unstored = doc_of(vec![
            Block::Table(table(false, 0)),
            host(1),
            Block::Table(table(false, 0)),
            host(1),
        ]);
        assert_eq!(gap(&unstored), -600.0);
    }

    /// #647 — 한 줄에 나란히 놓인 표들이 쪽 경계 어디에 걸려도 세 조판 걸음(place_doc · NaiveLayout · block_pages)의 쪽 수가
    /// 같다. 쪽 높이를 훑어 줄 첫 표가 다음 쪽으로 통째로 넘어가는 경우 · 둘째 표가 줄 위에 안 들어가 풀리는 경우 · 첫 표가 더
    /// 높은 경우를 모두 지난다. 풀린 표는 줄 왼쪽에, 통째로 넘어간 줄은 새 쪽 맨 위에서 다시 나란히 놓인다.
    #[test]
    fn side_by_side_tables_stay_in_lockstep_across_a_page_boundary() {
        use crate::LayoutEngine;

        let narrow = |w: i32, lines: usize, shares: bool| {
            let mut t = one_cell_table(0);
            t.col_widths = vec![w];
            t.cells[0].blocks = (0..lines).map(|_| Block::Paragraph(para("가"))).collect();
            t.outer_margin_left = 100;
            t.outer_margin_right = 100;
            t.outer_margin_top = 200;
            t.outer_margin_bottom = 300;
            t.in_host_line = true;
            t.shares_host_line = shares;
            t
        };
        let anchor = || {
            Block::Paragraph(Paragraph {
                is_table_anchor: true,
                provenance: Provenance {
                    source: Some(SourceFormat::Hwpx),
                    ..Default::default()
                },
                ..Default::default()
            })
        };
        let line = |first: usize, second: usize| {
            let mut blocks: Vec<Block> = (0..3).map(|_| Block::Paragraph(para("앞 글"))).collect();
            blocks.push(Block::Table(narrow(8_000, first, false)));
            blocks.push(Block::Table(narrow(12_000, second, true)));
            blocks.push(anchor());
            blocks.extend((0..3).map(|_| Block::Paragraph(para("뒤 글"))));
            blocks
        };
        let walks = |doc: &SemanticDoc| {
            let placed = place_doc(doc, &ApproxFontMetrics).pages.len();
            let naive = crate::NaiveLayout
                .layout(doc, &ApproxFontMetrics)
                .unwrap()
                .pages
                .len();
            let pages = block_pages(doc, &ApproxFontMetrics);
            let walked = pages[0].iter().max().map_or(1, |p| p + 1);
            (placed, naive, walked)
        };
        let mut seen = std::collections::BTreeSet::new();
        for (first, second) in [(1, 3), (3, 1), (1, 6)] {
            for height in (3_000..14_000).step_by(100) {
                let doc = doc_with_page(line(first, second), height);
                let (placed, naive, walked) = walks(&doc);
                assert_eq!(
                    (placed, naive),
                    (walked, walked),
                    "LOCKSTEP: 줄 ({first}, {second}) · 쪽 높이 {height}"
                );
                seen.insert(placed);
                // 둘째 표는 앞 표 다음 자리(나란히)거나 줄 왼쪽(풀림) — 오른쪽 여백을 넘지 않는다.
                let out = place_doc(&doc, &ApproxFontMetrics);
                for page in &out.pages {
                    for t in page.tables.iter().filter(|t| t.ancestors.is_empty()) {
                        assert!(
                            t.x + t.w <= page.width - page.margin_right + 1e-6,
                            "쪽 높이 {height}: 표가 오른쪽 여백을 넘었다"
                        );
                    }
                }
            }
        }
        assert!(seen.len() >= 2, "쪽 경계를 지나야 한다: {seen:?}");

        // 첫 표가 더 높으면 다음 블록은 첫 표 아래(+ 아래 여백)에서 시작한다.
        let doc = doc_with_page(line(3, 1), 60_000);
        let out = place_doc(&doc, &ApproxFontMetrics);
        let tables: Vec<_> = out.pages[0]
            .tables
            .iter()
            .filter(|t| t.ancestors.is_empty())
            .collect();
        assert_eq!(tables[0].y, tables[1].y, "같은 줄");
        assert!(tables[0].h > tables[1].h);
        let after = out.pages[0]
            .blocks
            .iter()
            .find(|b| b.block == 6)
            .expect("뒤 글 첫 줄");
        assert_eq!(
            after.y,
            tables[0].y + tables[0].h + 300.0,
            "다음 블록은 첫 표 아래 끝 + 아래 여백"
        );

        // 줄 첫 표가 통째로 다음 쪽으로 넘어가면 둘째 표도 그 쪽 맨 위에 나란히 놓인다.
        let one_line = place_doc(&doc_with_page(line(1, 1), 60_000), &ApproxFontMetrics);
        let lead_top = one_line.pages[0]
            .tables
            .iter()
            .find(|t| t.ancestors.is_empty())
            .unwrap()
            .y;
        let row = one_line.pages[0]
            .tables
            .iter()
            .find(|t| t.ancestors.is_empty())
            .unwrap()
            .h;
        let moved = doc_with_page(line(1, 1), (lead_top + row * 0.5) as i32);
        let out = place_doc(&moved, &ApproxFontMetrics);
        let on: Vec<(usize, f64, f64)> = out
            .pages
            .iter()
            .enumerate()
            .flat_map(|(i, p)| {
                p.tables
                    .iter()
                    .filter(|t| t.ancestors.is_empty())
                    .map(move |t| (i, t.x, t.y))
            })
            .collect();
        assert_eq!(on.len(), 2, "{on:?}");
        assert_eq!(
            (on[0].0, on[0].2),
            (on[1].0, on[1].2),
            "새 쪽 맨 위에서 같은 줄: {on:?}"
        );
        assert!(on[1].1 > on[0].1 + 8_000.0, "나란히: {on:?}");

        // 둘째 표가 줄 위에 안 들어가면 줄을 풀고 줄 왼쪽(왼 여백)에 쌓는다.
        let tall = place_doc(&doc_with_page(line(1, 1), 60_000), &ApproxFontMetrics);
        let t1 = tall.pages[0]
            .tables
            .iter()
            .filter(|t| t.ancestors.is_empty())
            .nth(1)
            .unwrap();
        let fits_top = t1.y;
        let unfit = doc_with_page(line(1, 6), (fits_top + row * 2.0) as i32);
        let out = place_doc(&unfit, &ApproxFontMetrics);
        let second = out
            .pages
            .iter()
            .flat_map(|p| {
                p.tables
                    .iter()
                    .filter(|t| t.ancestors.is_empty())
                    .map(move |t| (t.x, p.margin_left))
            })
            .nth(1)
            .unwrap();
        assert_eq!(second.0, second.1, "풀린 표는 줄 왼쪽");
    }

    /// #647 — 편집으로 넣은 표(자기 문단 모양을 가진다)의 호스트 줄 간격은 뒤따르는 이웃 앵커의 문단 모양이 아니라 제 문단 모양으로
    /// 셈한다 — 다시 열면 그 표를 감싸는 문단이 제 모양으로 호스트 앵커가 되기 때문이다.
    #[test]
    fn an_inserted_table_derives_its_host_spacing_from_its_own_paragraph_shape() {
        let anchor = || {
            Block::Paragraph(Paragraph {
                is_table_anchor: true,
                para_shape: 1,
                runs: vec![Run {
                    char_shape: 1,
                    ..Default::default()
                }],
                provenance: Provenance {
                    source: Some(SourceFormat::Hwpx),
                    ..Default::default()
                },
                ..Default::default()
            })
        };
        let mut stored = table_with_margins(0, 0);
        stored.in_host_line = true;
        stored.host_line_stored = true;
        let mut inserted = table_with_margins(0, 0);
        inserted.in_host_line = true;
        inserted.holder_para_shape = Some(2);
        let mut doc = doc_with(vec![
            Block::Table(stored),
            anchor(),
            Block::Table(inserted),
            anchor(),
        ]);
        doc.char_shapes.push(CharShape {
            height: 1_500,
            ..Default::default()
        });
        for value in [60, 200] {
            doc.para_shapes.push(ParaShape {
                line_spacing_type: LineSpacingType::Percent,
                line_spacing_value: value,
                ..Default::default()
            });
        }
        let Block::Table(t) = &doc.sections[0].blocks[2] else {
            unreachable!()
        };
        assert_eq!(
            crate::table_after_advance(t, &doc.sections[0].blocks, 2, &doc),
            1_500.0,
            "제 문단 모양(200 %): 글자 1,500 × 1.0 — 이웃 앵커 모양(60 %)이 아니다"
        );
    }

    /// #647 — 표 뒤 간격의 네 갈래(저장 음수 · 저장 양수 · 저장 줄 없는 호스트의 문단 모양 셈 · 1×1 틀 안쪽 아래 여백)가 쪽 경계
    /// 어디에 걸려도 세 조판 걸음(place_doc · NaiveLayout · block_pages)의 쪽 수가 같고, 쪽이 넉넉할 때 뒤 글은 표 아래 끝에서
    /// 그 간격만큼 떨어진 자리에서 시작한다.
    #[test]
    fn table_after_spacing_kinds_stay_in_lockstep_across_a_page_boundary() {
        use crate::LayoutEngine;

        let anchor = || {
            Block::Paragraph(Paragraph {
                is_table_anchor: true,
                para_shape: 1,
                runs: vec![Run {
                    char_shape: 1,
                    ..Default::default()
                }],
                provenance: Provenance {
                    source: Some(SourceFormat::Hwpx),
                    ..Default::default()
                },
                ..Default::default()
            })
        };
        let stored = |bottom: i32, spacing: i32| {
            let mut t = table_with_margins(0, bottom);
            t.in_host_line = true;
            t.host_line_stored = true;
            t.source_anchor_spacing_after = spacing;
            t
        };
        let frame = || {
            let mut inner = one_cell_table(0);
            inner.rows = 2;
            inner.cells.push(Cell {
                row: 1,
                col: 0,
                blocks: vec![Block::Paragraph(para("나"))],
                ..Default::default()
            });
            inner.outer_margin_bottom = 700;
            let mut frame = one_cell_table(0);
            frame.cells[0].blocks = vec![Block::Table(inner)];
            assert!(crate::unwrap_frame_table(&frame).is_some(), "전제: 틀");
            frame
        };
        let unstored = || {
            let mut t = table_with_margins(0, 0);
            t.in_host_line = true;
            t
        };
        // (이름, 표 앞 표지 표, 그 표, 기대 간격)
        let cases: Vec<(&str, Option<Table>, Table, f64)> = vec![
            ("저장 음수", None, stored(283, -600), 283.0 - 600.0),
            ("저장 양수", None, stored(300, 700), 1_000.0),
            ("문단 모양 셈", Some(stored(0, 300)), unstored(), -600.0),
            ("틀 안쪽 아래 여백", None, frame(), 700.0),
        ];
        for (name, lead, table, expected) in cases {
            let build = |height: i32| {
                let mut blocks: Vec<Block> =
                    (0..3).map(|_| Block::Paragraph(para("앞 글"))).collect();
                if let Some(lead) = lead.clone() {
                    blocks.push(Block::Table(lead));
                    blocks.push(anchor());
                }
                blocks.push(Block::Table(table.clone()));
                blocks.push(anchor());
                blocks.extend((0..3).map(|_| Block::Paragraph(para("뒤 글"))));
                let mut doc = doc_with_page(blocks, height);
                doc.char_shapes.push(CharShape {
                    height: 1_500,
                    ..Default::default()
                });
                doc.para_shapes.push(ParaShape {
                    line_spacing_type: LineSpacingType::Percent,
                    line_spacing_value: 60,
                    ..Default::default()
                });
                doc
            };
            let mut seen = std::collections::BTreeSet::new();
            for height in (3_000..14_000).step_by(100) {
                let doc = build(height);
                let placed = place_doc(&doc, &ApproxFontMetrics).pages.len();
                let naive = crate::NaiveLayout
                    .layout(&doc, &ApproxFontMetrics)
                    .unwrap()
                    .pages
                    .len();
                let walked = block_pages(&doc, &ApproxFontMetrics)[0]
                    .iter()
                    .max()
                    .map_or(1, |p| p + 1);
                assert_eq!(
                    (placed, naive),
                    (walked, walked),
                    "{name}: LOCKSTEP · 쪽 높이 {height}"
                );
                seen.insert(placed);
            }
            assert!(seen.len() >= 2, "{name}: 쪽 경계를 지나야 한다: {seen:?}");
            // 쪽이 넉넉할 때: 뒤 글 첫 줄은 마지막 표 아래 끝에서 기대 간격만큼 떨어진다.
            let doc = build(60_000);
            let out = place_doc(&doc, &ApproxFontMetrics);
            let tables: Vec<_> = out.pages[0]
                .tables
                .iter()
                .filter(|t| t.ancestors.is_empty())
                .collect();
            let last = tables.last().expect("table");
            let after_block = doc.sections[0]
                .blocks
                .iter()
                .rposition(|b| matches!(b, Block::Paragraph(p) if !p.is_table_anchor && p.runs.iter().any(|r| r.content.iter().any(|i| matches!(i, Inline::Text(t) if t == "뒤 글")))))
                .map(|i| i - 2)
                .expect("뒤 글");
            let after = out.pages[0]
                .blocks
                .iter()
                .find(|b| b.block == after_block)
                .expect("뒤 글 첫 줄");
            assert_eq!(
                after.y - (last.y + last.h),
                expected,
                "{name}: 표 아래 간격"
            );
        }
    }

    /// #647 — 음수 간격이 커도 커서는 쪽 맨 위(0) 아래로 가지 않는다: 다음 표는 여전히 「쪽 맨 위가 아닌」 표라 위 여백을 받는다.
    #[test]
    fn a_large_negative_host_spacing_never_rewinds_the_cursor_to_the_page_top() {
        let mut first = table_with_margins(0, 0);
        first.source_anchor_spacing_after = -1_000_000;
        let doc = doc_with(vec![
            Block::Table(first),
            Block::Table(table_with_margins(500, 0)),
        ]);
        let tops = top_level_table_tops(&doc);
        assert!(tops[1].0 >= 500.0, "위 여백이 살아 있다: {tops:?}");
        let lockstep = (
            place_doc(&doc, &ApproxFontMetrics).pages.len(),
            block_pages(&doc, &ApproxFontMetrics)[0]
                .iter()
                .max()
                .map_or(1, |p| p + 1),
        );
        assert_eq!(lockstep.0, lockstep.1);
    }

    /// #647 — 호스트 줄 간격이 음수(비율 100 % 아래)면 다음 블록은 앞 표 아래 끝보다 위에서 시작한다 — 한컴 식
    /// `vertpos + vertsize + spacing` 그대로(저장소 문서 17곳이 아래 여백 283 · 간격 −600: 표 아래 끝보다 317 위). 다음 표는 제 위
    /// 여백만큼 내려와 앞 표 아래 끝과 34 겹친다 — 한컴 식이 주는 자리. 0 으로 자르던 때는 머리 표마다 그만큼 아래로 밀렸다.
    #[test]
    fn negative_anchor_spacing_pulls_the_next_block_into_the_bottom_margin() {
        use crate::LayoutEngine;

        let mut first = table_with_margins(0, 283);
        first.source_anchor_spacing_after = -600;
        let doc = doc_with(vec![
            Block::Table(first),
            Block::Table(table_with_margins(283, 0)),
        ]);
        let tables = top_level_table_tops(&doc);
        assert_eq!(
            tables[1].0 - (tables[0].0 + tables[0].1),
            283.0 - 600.0 + 283.0,
            "bottom margin + negative stored spacing + next top margin"
        );
        assert_eq!(
            place_doc(&doc, &ApproxFontMetrics).pages.len(),
            crate::NaiveLayout
                .layout(&doc, &ApproxFontMetrics)
                .unwrap()
                .pages
                .len(),
            "LOCKSTEP"
        );
    }

    #[test]
    fn hwp5_anchor_spacing_is_added_once_and_does_not_carry_to_a_fresh_lane() {
        use crate::LayoutEngine;

        let mut first = table_with_margins(0, 300);
        first.source_anchor_spacing_after = 700;
        let doc = doc_with(vec![
            Block::Table(first),
            Block::Table(table_with_margins(500, 0)),
        ]);
        let tables = top_level_table_tops(&doc);
        assert_eq!(
            tables[1].0 - (tables[0].0 + tables[0].1),
            1_500.0,
            "bottom margin + source anchor spacing + next top margin, exactly once"
        );
        assert_eq!(
            place_doc(&doc, &ApproxFontMetrics).pages.len(),
            crate::NaiveLayout
                .layout(&doc, &ApproxFontMetrics)
                .unwrap()
                .pages
                .len(),
            "LOCKSTEP"
        );

        let mut overflowing = one_cell_table(0);
        overflowing.row_heights = vec![1_000];
        overflowing.source_anchor_spacing_after = 2_000;
        let mut following = one_cell_table(0);
        following.row_heights = vec![1_000];
        let fresh_page = doc_with_page(
            vec![
                Block::Table(overflowing.clone()),
                Block::Table(following.clone()),
            ],
            2_500,
        );
        let placed = place_doc(&fresh_page, &ApproxFontMetrics);
        let naive = crate::NaiveLayout
            .layout(&fresh_page, &ApproxFontMetrics)
            .unwrap();
        assert_eq!(placed.pages.len(), 2);
        assert_eq!(placed.pages.len(), naive.pages.len(), "LOCKSTEP");
        assert_eq!(placed.pages[1].tables[0].y, 0.0, "spacing is not carried");
        assert_eq!(block_pages(&fresh_page, &ApproxFontMetrics)[0], vec![0, 1]);

        let column_anchor = Paragraph {
            is_table_anchor: true,
            column_layout_before: Some(ColumnLayout {
                widths: vec![10_000, 10_000],
                gaps: vec![1_000],
                ..ColumnLayout::default()
            }),
            ..Paragraph::default()
        };
        let columns = doc_with_page(
            vec![
                Block::Paragraph(column_anchor),
                Block::Table(overflowing),
                Block::Table(following),
            ],
            2_500,
        );
        let placed = place_doc(&columns, &ApproxFontMetrics);
        let naive = crate::NaiveLayout
            .layout(&columns, &ApproxFontMetrics)
            .unwrap();
        assert_eq!(placed.pages.len(), 1);
        assert_eq!(placed.pages.len(), naive.pages.len(), "column LOCKSTEP");
        assert!(placed.pages[0].tables[1].x > placed.pages[0].tables[0].x);
        assert_eq!(block_pages(&columns, &ApproxFontMetrics)[0], vec![0, 0, 0]);
    }

    #[test]
    fn table_anchor_is_zero_but_real_spacer_and_page_break_are_owned() {
        use crate::LayoutEngine;

        let anchor = Paragraph {
            is_table_anchor: true,
            ..Default::default()
        };
        let without_anchor = doc_with(vec![
            Block::Table(one_cell_table(0)),
            Block::Table(one_cell_table(0)),
        ]);
        let with_anchor = doc_with(vec![
            Block::Table(one_cell_table(0)),
            Block::Paragraph(anchor.clone()),
            Block::Table(one_cell_table(0)),
        ]);
        assert_eq!(
            top_level_table_tops(&without_anchor),
            top_level_table_tops(&with_anchor),
            "a pure host anchor contributes no line"
        );

        let with_spacer = doc_with(vec![
            Block::Table(one_cell_table(0)),
            Block::Paragraph(para("")),
            Block::Table(one_cell_table(0)),
        ]);
        let spacer_tables = top_level_table_tops(&with_spacer);
        let spacer_placed = place_doc(&with_spacer, &ApproxFontMetrics);
        let spacer_band = spacer_placed.pages[0]
            .blocks
            .iter()
            .find(|block| block.block == 1)
            .expect("real blank spacer has a provenance band");
        assert_eq!(
            spacer_tables[1].0 - (spacer_tables[0].0 + spacer_tables[0].1),
            spacer_band.h,
        );

        let break_anchor = Paragraph {
            is_table_anchor: true,
            page_break_before: true,
            ..Default::default()
        };
        let mut before_break = one_cell_table(0);
        before_break.source_anchor_spacing_after = 700;
        let page_break = doc_with(vec![
            Block::Table(before_break),
            Block::Paragraph(break_anchor),
            Block::Table(table_with_margins(700, 0)),
        ]);
        let placed = place_doc(&page_break, &ApproxFontMetrics);
        let naive = crate::NaiveLayout
            .layout(&page_break, &ApproxFontMetrics)
            .unwrap();
        assert_eq!(placed.pages.len(), 2);
        assert_eq!(placed.pages.len(), naive.pages.len(), "LOCKSTEP");
        assert_eq!(placed.pages[1].tables[0].y, 7_200.0);
        assert_eq!(
            block_pages(&page_break, &ApproxFontMetrics)[0],
            vec![0, 1, 1]
        );
    }

    #[test]
    fn placed_blocks_resolve_point_to_the_right_block() {
        // Two paragraphs framing a table: every top-level block must get exactly one provenance band
        // (in reading order), and `block_at` must map a page point back to the block the user pointed
        // at — the primitive behind own-render point-to-scope / point-to-insert.
        let doc = doc_with(vec![
            Block::Paragraph(para("첫 문단")),
            Block::Table(one_cell_table(0)),
            Block::Paragraph(para("끝 문단")),
        ]);
        let placed = place_doc(&doc, &ApproxFontMetrics);
        let pg = &placed.pages[0];
        assert_eq!(pg.blocks.len(), 3, "one band per top-level block");
        // Bands are in reading order, anchored to their real block index, and the table is tagged.
        assert_eq!(
            pg.blocks.iter().map(|b| b.block).collect::<Vec<_>>(),
            vec![0, 1, 2]
        );
        assert_eq!(
            pg.blocks[1].kind,
            BlockKind::Table,
            "the middle band is the table"
        );
        assert!(
            pg.blocks[0].kind == BlockKind::Paragraph && pg.blocks[2].kind == BlockKind::Paragraph
        );
        // Bands descend the page in order, no overlap of the paragraph rows with the table.
        assert!(
            pg.blocks[0].y < pg.blocks[1].y && pg.blocks[1].y < pg.blocks[2].y,
            "bands flow downward"
        );
        // A point inside each band resolves to that exact block.
        let mid = |i: usize| pg.blocks[i].y + pg.blocks[i].h / 2.0;
        assert_eq!(
            pg.block_at(8000.0, mid(0)).unwrap().block,
            0,
            "point in para-0 → block 0"
        );
        let tbl = pg.block_at(8000.0, mid(1)).unwrap();
        assert_eq!(
            (tbl.block, tbl.kind),
            (1, BlockKind::Table),
            "point in the table → block 1 (table)"
        );
        assert_eq!(
            pg.block_at(8000.0, mid(2)).unwrap().block,
            2,
            "point in para-2 → block 2"
        );
        // A point far BELOW all content snaps to the nearest band (the last block) — a near-miss in the
        // bottom margin still scopes a real block instead of failing.
        assert_eq!(
            pg.block_at(8000.0, 10_000_000.0).unwrap().block,
            2,
            "below-everything snaps to last"
        );
    }

    #[test]
    fn empty_table_does_not_borrow_a_prior_tables_band() {
        // A degenerate 0×0 table makes place_table early-return without pushing a PlacedTable, so the
        // band recorder's `tables.last()` would point at the PREVIOUS table. The anchor guard must keep
        // the empty table from stealing the real table's (section, block) band.
        let real = one_cell_table(0); // 1×1, block 0
        let empty = Table {
            rows: 0,
            cols: 0,
            ..Default::default()
        }; // block 1, draws nothing
        let doc = doc_with(vec![Block::Table(real), Block::Table(empty)]);
        let placed = place_doc(&doc, &ApproxFontMetrics);
        let pg = &placed.pages[0];
        assert!(
            pg.blocks.iter().all(|b| b.block == 0),
            "the empty table must not produce a band (esp. not one carrying block 0's geometry): {:?}",
            pg.blocks.iter().map(|b| (b.block, b.kind)).collect::<Vec<_>>()
        );
    }

    #[test]
    fn places_glyphs_with_increasing_x_on_one_line() {
        let doc = doc_with(vec![Block::Paragraph(para("가나다"))]);
        let placed = place_doc(&doc, &ApproxFontMetrics);
        assert_eq!(placed.pages.len(), 1);
        let g = &placed.pages[0].glyphs;
        assert_eq!(g.len(), 3, "three Hangul glyphs placed");
        assert_eq!(g.iter().map(|p| p.ch).collect::<String>(), "가나다");
        // x strictly increases (1 EM advance each), and all sit on the same baseline.
        assert!(g[0].x < g[1].x && g[1].x < g[2].x, "x increases left→right");
        assert!(
            (g[0].baseline - g[2].baseline).abs() < 1e-6,
            "same baseline"
        );
        // First glyph starts at the left margin (default A4: 7200 HWPUNIT).
        assert!(
            (g[0].x - 7200.0).abs() < 1.0,
            "first glyph at the left margin, got {}",
            g[0].x
        );
    }

    #[test]
    fn center_alignment_offsets_the_line() {
        let mut doc = doc_with(vec![Block::Paragraph({
            let mut p = para("가");
            p.para_shape = 1;
            p
        })]);
        // ParaShape index 1 = centered.
        doc.para_shapes.push(ParaShape {
            align: HorizontalAlign::Center,
            ..Default::default()
        });
        let placed = place_doc(&doc, &ApproxFontMetrics);
        let g = &placed.pages[0].glyphs;
        assert_eq!(g.len(), 1);
        // body_w = 59528 - 2*7200 = 45128; one 1000-wide glyph → slack/2 = (45128-1000)/2 = 22064;
        // x = ml(7200) + 22064 = 29264.
        assert!(
            (g[0].x - 29264.0).abs() < 2.0,
            "centered glyph offset, got {}",
            g[0].x
        );
    }

    #[test]
    fn paragraph_left_margin_indents_every_line() {
        let mut doc = doc_with(vec![Block::Paragraph({
            let mut p = para("가");
            p.para_shape = 1;
            p
        })]);
        // ParaShape 1 = left margin 3000 HWPUNIT (들여쓰기 block inset), left-aligned.
        doc.para_shapes.push(ParaShape {
            align: HorizontalAlign::Left,
            left_margin: 3000,
            ..Default::default()
        });
        let placed = place_doc(&doc, &ApproxFontMetrics);
        let g = &placed.pages[0].glyphs;
        assert_eq!(g.len(), 1);
        // ml(7200) + left_margin(3000) = 10200.
        assert!(
            (g[0].x - 10200.0).abs() < 1.0,
            "left margin shifts the line in, got {}",
            g[0].x
        );
    }

    #[test]
    fn first_line_indent_only_shifts_the_first_line() {
        // Long enough to wrap to >=2 lines so we can compare line 0 vs line 1.
        let text: String = "가".repeat(60);
        let mut doc = doc_with(vec![Block::Paragraph({
            let mut p = para(&text);
            p.para_shape = 1;
            p
        })]);
        // First-line indent 2000, left-aligned, no block margin.
        doc.para_shapes.push(ParaShape {
            align: HorizontalAlign::Left,
            indent: 2000,
            ..Default::default()
        });
        let placed = place_doc(&doc, &ApproxFontMetrics);
        let g = &placed.pages[0].glyphs;
        assert!(g.len() > 1, "wrapped to multiple glyphs");
        let first = g[0].x;
        // Find the first glyph on a later line: its x should be back at the bare margin (7200), while
        // the first glyph sits indented by 2000 (→ 9200).
        let later = g.iter().find(|gl| (gl.x - 7200.0).abs() < 1.0);
        assert!(
            (first - 9200.0).abs() < 1.0,
            "first line indented by 2000, got {}",
            first
        );
        assert!(
            later.is_some(),
            "a later line starts back at the left margin (no first-line indent)"
        );
    }

    #[test]
    fn hanging_indent_clamps_to_the_left_margin() {
        // 내어쓰기: negative indent larger than the block left margin must clamp so the first line does
        // not cross left of the block inset.
        let mut doc = doc_with(vec![Block::Paragraph({
            let mut p = para("가");
            p.para_shape = 1;
            p
        })]);
        doc.para_shapes.push(ParaShape {
            align: HorizontalAlign::Left,
            left_margin: 1000,
            indent: -5000, // way past the 1000 inset
            ..Default::default()
        });
        let placed = place_doc(&doc, &ApproxFontMetrics);
        let g = &placed.pages[0].glyphs;
        // first_extra clamps to -left(1000); line_indent = left(1000) + (-1000) = 0 → x = ml(7200).
        assert!(
            (g[0].x - 7200.0).abs() < 1.0,
            "hanging indent clamped to left margin, got {}",
            g[0].x
        );
    }

    #[test]
    fn paragraph_text_color_carries_to_placed_glyph() {
        let blue = Color::from_hex("#0000FF").unwrap();
        let mut doc = doc_with(vec![Block::Paragraph(para("파"))]);
        doc.char_shapes[0] = CharShape {
            text_color: blue,
            ..Default::default()
        };
        let placed = place_doc(&doc, &ApproxFontMetrics);
        let g = &placed.pages[0].glyphs;
        assert_eq!(g.len(), 1);
        assert_eq!(g[0].color, blue, "run text color flows to the placed glyph");
    }

    #[test]
    fn myeongjo_hangul_font_routes_to_the_serif_substitute() {
        // Issue 058: a per-script 명조 (함초롬바탕) Hangul face routes the placed glyph's DISPLAY font to
        // the OFL serif substitute (Nanum Myeongjo); a 고딕 (함초롬돋움) face → None (the default gothic).
        // DISPLAY only — advances are unchanged (metric-neutral), so a font routing never moves the glyph
        // x or shifts pagination. `x` is captured to prove the position is face-independent.
        let mut doc = doc_with(vec![Block::Paragraph(para("가"))]);
        doc.char_shapes[0] = CharShape {
            fonts: vec![Some("함초롬바탕".to_string())],
            ..Default::default()
        };
        let placed = place_doc(&doc, &ApproxFontMetrics);
        assert_eq!(placed.pages[0].glyphs.len(), 1);
        let serif_x = placed.pages[0].glyphs[0].x;
        assert_eq!(
            placed.pages[0].glyphs[0].font.as_deref(),
            Some("Nanum Myeongjo"),
            "명조 Hangul face → serif substitute"
        );

        // 고딕 face → no explicit substitute (default gothic) AND the glyph x is byte-identical (metric-
        // neutral: the face routing is display-only).
        doc.char_shapes[0].fonts = vec![Some("함초롬돋움".to_string())];
        let placed2 = place_doc(&doc, &ApproxFontMetrics);
        assert_eq!(
            placed2.pages[0].glyphs[0].font, None,
            "고딕 Hangul face stays on the default gothic (None)"
        );
        assert_eq!(
            placed2.pages[0].glyphs[0].x, serif_x,
            "font routing is display-only — the glyph x is face-independent"
        );
    }

    #[test]
    fn panose_hint_routes_font_when_name_is_ambiguous() {
        // Issue 058 follow-up: a face whose NAME the heuristic can't classify ("사용자정의체" → Other →
        // default gothic) still routes to the serif substitute when its PANOSE (typeInfo) says serif
        // (Family Kind 2 Latin Text, Serif Style 3 = Obtuse Cove). Metric-neutral: the glyph x is
        // captured from a bare (name-only) placement first and must be byte-identical with the hint.
        let mut doc = doc_with(vec![Block::Paragraph(para("가"))]);
        doc.char_shapes[0] = CharShape {
            fonts: vec![Some("사용자정의체".to_string())],
            ..Default::default()
        };
        let bare = place_doc(&doc, &ApproxFontMetrics);
        let bare_x = bare.pages[0].glyphs[0].x;
        assert_eq!(
            bare.pages[0].glyphs[0].font, None,
            "an unrecognized NAME alone → default gothic (no substitute)"
        );

        // Attach a definitive serif PANOSE for the Hangul slot → now routes to the serif substitute.
        doc.char_shapes[0].font_panose = vec![Some([2, 3, 0, 0, 0, 0, 0, 0, 0, 0])];
        let hinted = place_doc(&doc, &ApproxFontMetrics);
        assert_eq!(
            hinted.pages[0].glyphs[0].font.as_deref(),
            Some("Nanum Myeongjo"),
            "definitive serif PANOSE routes the ambiguous-named face to the serif substitute"
        );
        assert_eq!(
            hinted.pages[0].glyphs[0].x, bare_x,
            "PANOSE routing is display-only — the glyph x is unchanged (metric-neutral)"
        );

        // A definitive SANS PANOSE overrides a serif-looking name (함초롬바탕 → serif by name) → gothic.
        doc.char_shapes[0].fonts = vec![Some("함초롬바탕".to_string())];
        doc.char_shapes[0].font_panose = vec![Some([2, 11, 0, 0, 0, 0, 0, 0, 0, 0])];
        let corrected = place_doc(&doc, &ApproxFontMetrics);
        assert_eq!(
            corrected.pages[0].glyphs[0].font, None,
            "definitive sans PANOSE overrides the serif-looking name → default gothic"
        );
    }

    #[test]
    fn cell_glyph_carries_run_text_color() {
        let blue = Color::from_hex("#0000FF").unwrap();
        let mut t = Table {
            rows: 1,
            cols: 1,
            ..Default::default()
        };
        t.cells.push(Cell {
            row: 0,
            col: 0,
            blocks: vec![Block::Paragraph(para("셀"))],
            ..Default::default()
        });
        let mut doc = doc_with(vec![Block::Table(t)]);
        doc.char_shapes[0] = CharShape {
            text_color: blue,
            ..Default::default()
        };
        let placed = place_doc(&doc, &ApproxFontMetrics);
        let cell_glyph = placed.pages[0]
            .glyphs
            .iter()
            .find(|g| g.ch == '셀')
            .unwrap();
        assert_eq!(
            cell_glyph.color, blue,
            "cell run text color flows to the placed glyph"
        );
    }

    #[test]
    fn over_wide_row_does_not_overlap_or_escape() {
        // A 2-col table, but a row whose cells claim col indices 0,1,2,3 (LLM added extras). The
        // out-of-range cells (col >= 2) must be skipped, not stacked on the last column.
        let mut t = Table {
            rows: 1,
            cols: 2,
            ..Default::default()
        };
        for c in 0..4 {
            t.cells.push(Cell {
                row: 0,
                col: c,
                blocks: vec![Block::Paragraph(para("x"))],
                ..Default::default()
            });
        }
        let doc = doc_with(vec![Block::Table(t)]);
        let placed = place_doc(&doc, &ApproxFontMetrics); // must not panic
                                                          // Exactly 2 cell borders (cols 0 and 1); the over-wide cells produced none.
        let borders = placed.pages[0]
            .rects
            .iter()
            .filter(|r| r.fill.is_none())
            .count();
        assert_eq!(
            borders, 2,
            "only in-range cells draw a border, got {borders}"
        );
        // Every cell rect stays within the table box (page left margin .. right margin).
        let page_right = 59528.0 - 7200.0;
        for r in placed.pages[0].rects.iter().filter(|r| r.fill.is_none()) {
            assert!(
                r.x + r.w <= page_right + 1.0,
                "cell stays inside the table box"
            );
        }
    }

    #[test]
    fn cell_paragraph_center_align_offsets_within_cell_width() {
        // A single full-width-table cell with a centered short paragraph: the glyph should sit roughly
        // in the middle of the cell text width, not flush-left (gov-table numbers/headers center).
        let mut t = Table {
            rows: 1,
            cols: 1,
            ..Default::default()
        };
        t.cells.push(Cell {
            row: 0,
            col: 0,
            blocks: vec![Block::Paragraph({
                let mut p = para("중");
                p.para_shape = 1;
                p
            })],
            ..Default::default()
        });
        let mut doc = doc_with(vec![Block::Table(t)]);
        doc.para_shapes.push(ParaShape {
            align: HorizontalAlign::Center,
            ..Default::default()
        });
        let placed = place_doc(&doc, &ApproxFontMetrics);
        let g = placed.pages[0]
            .glyphs
            .iter()
            .find(|g| g.ch == '중')
            .unwrap();
        // Cell spans the full body width (45128); text width = 45128 - 2*CELL_PAD_X = 44728; one
        // 1000-wide glyph centered → x ≈ ml(7200) + CELL_PAD_X(200) + (44728-1000)/2 = 29264.
        let left_flush = 7200.0 + CELL_PAD_X;
        assert!(
            g.x > left_flush + 5000.0,
            "centered cell glyph is pushed right of flush-left, got {}",
            g.x
        );
    }

    #[test]
    fn out_of_range_row_index_is_skipped() {
        let mut t = Table {
            rows: 1,
            cols: 1,
            ..Default::default()
        };
        t.cells.push(Cell {
            row: 0,
            col: 0,
            blocks: vec![Block::Paragraph(para("ok"))],
            ..Default::default()
        });
        t.cells.push(Cell {
            row: 5,
            col: 0,
            blocks: vec![Block::Paragraph(para("bad"))],
            ..Default::default()
        });
        let doc = doc_with(vec![Block::Table(t)]);
        let placed = place_doc(&doc, &ApproxFontMetrics); // must not panic
        let borders = placed.pages[0]
            .rects
            .iter()
            .filter(|r| r.fill.is_none())
            .count();
        assert_eq!(
            borders, 1,
            "the out-of-range row cell is skipped, got {borders}"
        );
    }

    #[test]
    fn table_emits_cell_boxes() {
        let mut t = Table {
            rows: 2,
            cols: 2,
            ..Default::default()
        };
        for r in 0..2 {
            for c in 0..2 {
                t.cells.push(Cell {
                    row: r,
                    col: c,
                    blocks: vec![Block::Paragraph(para("x"))],
                    ..Default::default()
                });
            }
        }
        let doc = doc_with(vec![Block::Table(t)]);
        let placed = place_doc(&doc, &ApproxFontMetrics);
        let cell_borders = placed.pages[0]
            .rects
            .iter()
            .filter(|r| r.fill.is_none())
            .count();
        // 4 cell borders + the line text-boxes inside each cell paragraph.
        assert!(
            cell_borders >= 4,
            "at least 4 cell border boxes, got {cell_borders}"
        );
    }

    /// Build a 1-cell table whose single cell carries the given per-edge borders + diagonal.
    fn edge_table(borders: [Option<CellEdge>; 4], diagonal: Option<CellDiagonal>) -> SemanticDoc {
        edge_table_text(borders, diagonal, "x")
    }

    fn edge_table_text(
        borders: [Option<CellEdge>; 4],
        diagonal: Option<CellDiagonal>,
        text: &str,
    ) -> SemanticDoc {
        let cell = Cell {
            row: 0,
            col: 0,
            blocks: vec![Block::Paragraph(para(text))],
            borders,
            diagonal,
            ..Default::default()
        };
        doc_with(vec![Block::Table(Table {
            rows: 1,
            cols: 1,
            cells: vec![cell],
            col_widths: vec![1],
            ..Default::default()
        })])
    }

    #[test]
    fn per_edge_borders_skip_none_and_emit_styled_lines() {
        let blue = Color {
            r: 0,
            g: 0,
            b: 255,
            a: 255,
        };
        // left = dashed blue, right = 선없음 (suppressed), top = solid black, bottom = unspecified.
        let borders = [
            Some(CellEdge {
                color: blue,
                style: LineStyle::Dashed,
                width_px: 2.0,
            }),
            Some(CellEdge {
                color: Color::default(),
                style: LineStyle::None,
                width_px: 1.0,
            }),
            Some(CellEdge {
                color: Color::default(),
                style: LineStyle::Solid,
                width_px: 1.0,
            }),
            None,
        ];
        let doc = edge_table(borders, None);
        let placed = place_doc(&doc, &ApproxFontMetrics);
        let lines = &placed.pages[0].lines;
        // A per-edge cell does NOT emit the legacy uniform border rect.
        assert_eq!(
            placed.pages[0]
                .rects
                .iter()
                .filter(|r| r.fill.is_none())
                .count(),
            0,
            "per-edge cell must not draw the legacy uniform box"
        );
        // Exactly two visible edges: the dashed-blue left and the solid-black top. The 선없음 right
        // emits NO line; the unspecified (None) bottom emits no line either.
        assert_eq!(
            lines.len(),
            2,
            "only the two visible edges emit lines, got {}",
            lines.len()
        );
        let dashed = lines
            .iter()
            .find(|l| l.style == LineStyle::Dashed)
            .expect("a dashed edge line");
        assert_eq!(dashed.color, blue, "dashed edge keeps its blue color");
        assert_eq!(dashed.width, 2.0, "dashed edge keeps its width px");
        let solid = lines
            .iter()
            .find(|l| l.style == LineStyle::Solid)
            .expect("the solid top edge");
        // A 1.0px (above-floor) edge keeps its width — placement only clamps the floor, never rounds.
        assert_eq!(
            solid.width, 1.0,
            "an above-floor edge width is preserved verbatim"
        );
        assert!(
            !lines.iter().any(|l| l.style == LineStyle::None),
            "a 선없음 edge never emits a Line"
        );
    }

    #[test]
    fn sub_floor_edge_width_clamps_to_hairline_not_zero() {
        // A 0.3px hairline (below HAIRLINE_MIN_PX) must clamp UP to the floor so it stays visible —
        // not pass through at 0.3 (would anti-alias to nothing) nor round up to a heavier 1px.
        let borders = [
            Some(CellEdge {
                color: Color::default(),
                style: LineStyle::Solid,
                width_px: 0.3,
            }),
            None,
            None,
            None,
        ];
        let placed = place_doc(&edge_table(borders, None), &ApproxFontMetrics);
        let edge = placed.pages[0].lines.first().expect("the one visible edge");
        assert_eq!(
            edge.width, HAIRLINE_MIN_PX,
            "sub-floor width clamps to the hairline floor"
        );
    }

    #[test]
    fn cell_diagonal_emits_a_line_corner_to_corner_on_empty_cell() {
        let red = Color {
            r: 255,
            g: 0,
            b: 0,
            a: 255,
        };
        // An EMPTY cell with a back-slash diagonal (top-left → bottom-right): the diagonal forms a
        // shape (the section-header band's pointed end / an N/A slash) so it IS drawn.
        let doc = edge_table_text(
            [None; 4],
            Some(CellDiagonal {
                kind: DiagonalKind::BackSlash,
                rays: DiagonalKind::BackSlash.rays(),
                color: red,
                width_px: 1.0,
            }),
            "",
        );
        let placed = place_doc(&doc, &ApproxFontMetrics);
        let lines = &placed.pages[0].lines;
        let diag = lines
            .iter()
            .find(|l| l.color == red)
            .expect("a diagonal line on the empty cell");
        assert!(
            diag.x2 > diag.x1 && diag.y2 > diag.y1,
            "back-slash runs top-left → bottom-right"
        );
    }

    #[test]
    fn cell_diagonal_is_drawn_under_the_text_of_its_cell() {
        // The corner header cell of a table ("구분 \\ 연도"): Hancom draws the line and the words.
        let red = Color {
            r: 255,
            g: 0,
            b: 0,
            a: 255,
        };
        for (kind, count) in [
            (DiagonalKind::Slash, 1),
            (DiagonalKind::BackSlash, 1),
            (DiagonalKind::Cross, 2),
        ] {
            let doc = edge_table_text(
                [None; 4],
                Some(CellDiagonal {
                    kind,
                    rays: kind.rays(),
                    color: red,
                    width_px: 1.0,
                }),
                "제목",
            );
            let page = &place_doc(&doc, &ApproxFontMetrics).pages[0];
            let drawn = page.lines.iter().filter(|l| l.color == red).count();
            assert_eq!(drawn, count, "{kind:?} over text");
            assert!(page.glyphs.iter().any(|g| g.ch == '제'), "the text stays");

            // The same cell in a table inside a cell.
            let Block::Table(inner) = doc.sections[0].blocks[0].clone() else {
                panic!("table");
            };
            let mut outer = edge_table_text([None; 4], None, "겉");
            if let Block::Table(t) = &mut outer.sections[0].blocks[0] {
                t.cells[0].blocks.push(Block::Table(inner));
            }
            let page = &place_doc(&outer, &ApproxFontMetrics).pages[0];
            let drawn = page.lines.iter().filter(|l| l.color == red).count();
            assert_eq!(drawn, count, "{kind:?} over text, nested");
        }
    }

    #[test]
    fn cell_diagonal_cross_emits_two_lines_on_empty_cell() {
        let red = Color {
            r: 255,
            g: 0,
            b: 0,
            a: 255,
        };
        // An EMPTY cell with an X-cross diagonal (HWP set BOTH direction bits) draws BOTH corner-to-
        // corner lines — the slash AND the backslash, overlapping into an X (062-4).
        let doc = edge_table_text(
            [None; 4],
            Some(CellDiagonal {
                kind: DiagonalKind::Cross,
                rays: DiagonalKind::Cross.rays(),
                color: red,
                width_px: 1.0,
            }),
            "",
        );
        let placed = place_doc(&doc, &ApproxFontMetrics);
        let diag: Vec<_> = placed.pages[0]
            .lines
            .iter()
            .filter(|l| l.color == red)
            .collect();
        assert_eq!(
            diag.len(),
            2,
            "X-cross pushes two diagonal lines, got {}",
            diag.len()
        );
        // One slash (bottom-left → top-right: y2 < y1) AND one backslash (top-left → bottom-right:
        // y2 > y1) — the same endpoints the single-direction kinds use, drawn together.
        assert!(
            diag.iter().any(|l| l.y2 < l.y1),
            "a slash line (bottom-left → top-right)"
        );
        assert!(
            diag.iter().any(|l| l.y2 > l.y1),
            "a backslash line (top-left → bottom-right)"
        );
    }

    // ---- Cell-addressed caret geometry (issue 053) ----

    /// A 1×2 table: cell (0,0) holds "가나다", cell (0,1) holds two paragraphs "행1"/"행2".
    fn caret_doc() -> SemanticDoc {
        let t = Table {
            rows: 1,
            cols: 2,
            cells: vec![
                Cell {
                    row: 0,
                    col: 0,
                    blocks: vec![Block::Paragraph(para("가나다"))],
                    ..Default::default()
                },
                Cell {
                    row: 0,
                    col: 1,
                    blocks: vec![Block::Paragraph(para("행1")), Block::Paragraph(para("행2"))],
                    ..Default::default()
                },
            ],
            col_widths: vec![1, 1],
            ..Default::default()
        };
        doc_with(vec![Block::Table(t)])
    }

    #[test]
    fn cell_caret_rect_places_offset_zero_at_text_origin_and_is_monotonic() {
        let doc = caret_doc();
        let placed = place_doc(&doc, &ApproxFontMetrics);
        let pc = placed.pages[0].tables[0]
            .cells
            .iter()
            .find(|c| c.col == 0)
            .unwrap()
            .clone();
        let r0 = cell_caret_rect(&doc, &placed, &ApproxFontMetrics, 0, 0, 0, 0, 0, 0)
            .expect("caret at offset 0");
        assert_eq!(r0.page, 0);
        assert!(
            (r0.x - (pc.x + CELL_PAD_X)).abs() < 1.0,
            "offset 0 sits at the cell text origin (left align): {} vs {}",
            r0.x,
            pc.x + CELL_PAD_X
        );
        assert!(
            r0.top >= pc.y && r0.top + r0.height <= pc.y + pc.h + 1.0,
            "caret stays inside the cell box"
        );
        // Monotonic advance: each next char boundary sits strictly right of the previous.
        let xs: Vec<f64> = (0..=3)
            .map(|o| {
                cell_caret_rect(&doc, &placed, &ApproxFontMetrics, 0, 0, 0, 0, 0, o)
                    .unwrap()
                    .x
            })
            .collect();
        assert!(
            xs.windows(2).all(|w| w[1] > w[0]),
            "boundaries advance: {xs:?}"
        );
        // Past-end clamps to the paragraph end (a rect, never None) — the CaretRect contract.
        let past = cell_caret_rect(&doc, &placed, &ApproxFontMetrics, 0, 0, 0, 0, 0, 999)
            .expect("past-end clamps");
        assert_eq!(past.x, xs[3], "offset 999 == offset para_len");
    }

    #[test]
    fn cell_text_hit_roundtrips_with_cell_caret_rect() {
        let doc = caret_doc();
        let placed = place_doc(&doc, &ApproxFontMetrics);
        // Click just right of the 2nd char boundary of cell (0,0)'s text: expect offset 2 and the
        // caret geometry to agree with the address-based query.
        let b2 = cell_caret_rect(&doc, &placed, &ApproxFontMetrics, 0, 0, 0, 0, 0, 2).unwrap();
        let hit = cell_text_hit(
            &doc,
            &placed,
            &ApproxFontMetrics,
            0,
            b2.x + 1.0,
            b2.top + b2.height / 2.0,
        )
        .expect("hit inside the cell text");
        assert_eq!(
            (hit.section, hit.block, hit.row, hit.col, hit.para),
            (0, 0, 0, 0, 0)
        );
        assert_eq!(hit.offset, 2, "nearest boundary is the queried one");
        assert_eq!(hit.para_len, 3);
        assert!(
            (hit.caret.x - b2.x).abs() < 0.01 && (hit.caret.top - b2.top).abs() < 0.01,
            "hit caret == addressed caret"
        );
    }

    #[test]
    fn cell_text_hit_addresses_second_paragraph() {
        let doc = caret_doc();
        let placed = place_doc(&doc, &ApproxFontMetrics);
        // Cell (0,1) has two paragraphs; the caret for para 1 sits BELOW para 0's.
        let p0 =
            cell_caret_rect(&doc, &placed, &ApproxFontMetrics, 0, 0, 0, 1, 0, 0).expect("para 0");
        let p1 =
            cell_caret_rect(&doc, &placed, &ApproxFontMetrics, 0, 0, 0, 1, 1, 0).expect("para 1");
        assert!(
            p1.top > p0.top,
            "para 1 line sits below para 0: {} vs {}",
            p1.top,
            p0.top
        );
        // A click on para 1's line resolves to para 1.
        let hit = cell_text_hit(
            &doc,
            &placed,
            &ApproxFontMetrics,
            0,
            p1.x + 1.0,
            p1.top + p1.height / 2.0,
        )
        .unwrap();
        assert_eq!((hit.para, hit.offset), (1, 0));
        assert_eq!(hit.para_len, 2);
    }

    #[test]
    fn cell_caret_forced_break_addresses_as_editor_segments() {
        // ONE model paragraph "가\n나" (forced break inside a run) must address as TWO editor
        // paragraphs — the same "\n"-split space block_runs/SetTableCellRuns speak — so a caret
        // commit can never garble a forced-broken label cell.
        let t = Table {
            rows: 1,
            cols: 1,
            cells: vec![Cell {
                row: 0,
                col: 0,
                blocks: vec![Block::Paragraph(para("가\n나"))],
                ..Default::default()
            }],
            col_widths: vec![1],
            ..Default::default()
        };
        let doc = doc_with(vec![Block::Table(t)]);
        let placed = place_doc(&doc, &ApproxFontMetrics);
        let p0 = cell_caret_rect(&doc, &placed, &ApproxFontMetrics, 0, 0, 0, 0, 0, 0)
            .expect("segment 0");
        let p1 = cell_caret_rect(&doc, &placed, &ApproxFontMetrics, 0, 0, 0, 0, 1, 0)
            .expect("segment 1 (after the forced break)");
        assert!(
            p1.top > p0.top,
            "segment 1 renders on the next line: {} vs {}",
            p1.top,
            p0.top
        );
        assert!(
            cell_caret_rect(&doc, &placed, &ApproxFontMetrics, 0, 0, 0, 0, 2, 0).is_none(),
            "only 2 segments"
        );
        // Hits on each line report segment-local addresses with para_len EXCLUDING the '\n'.
        let h0 = cell_text_hit(
            &doc,
            &placed,
            &ApproxFontMetrics,
            0,
            p0.x + 1.0,
            p0.top + p0.height / 2.0,
        )
        .unwrap();
        assert_eq!((h0.para, h0.offset, h0.para_len), (0, 0, 1));
        let h1 = cell_text_hit(
            &doc,
            &placed,
            &ApproxFontMetrics,
            0,
            p1.x + 1.0,
            p1.top + p1.height / 2.0,
        )
        .unwrap();
        assert_eq!((h1.para, h1.offset, h1.para_len), (1, 0, 1));
        // A click right of the text end (still INSIDE the cell) stops AT the '\n' — the caret never
        // lands past the separator (that position is the next segment's start).
        let h_end = cell_text_hit(
            &doc,
            &placed,
            &ApproxFontMetrics,
            0,
            p0.x + 20_000.0,
            p0.top + p0.height / 2.0,
        )
        .unwrap();
        assert_eq!(
            (h_end.para, h_end.offset),
            (0, 1),
            "caps at the segment end"
        );
    }

    #[test]
    fn cell_caret_null_policy_for_unresolvable_addresses() {
        let doc = caret_doc();
        let placed = place_doc(&doc, &ApproxFontMetrics);
        // Unknown cell / paragraph / block → None (018 null policy), never a panic.
        assert!(
            cell_caret_rect(&doc, &placed, &ApproxFontMetrics, 0, 0, 5, 5, 0, 0).is_none(),
            "no such cell"
        );
        assert!(
            cell_caret_rect(&doc, &placed, &ApproxFontMetrics, 0, 0, 0, 0, 9, 0).is_none(),
            "no such paragraph"
        );
        assert!(
            cell_caret_rect(&doc, &placed, &ApproxFontMetrics, 0, 9, 0, 0, 0, 0).is_none(),
            "no such block"
        );
        // A point off any table → None.
        assert!(
            cell_text_hit(&doc, &placed, &ApproxFontMetrics, 0, 59_000.0, 700_000.0).is_none(),
            "off-table click"
        );
        assert!(
            cell_text_hit(&doc, &placed, &ApproxFontMetrics, 7, 100.0, 100.0).is_none(),
            "page out of range"
        );
    }

    #[test]
    fn cell_caret_queries_do_not_change_pagination() {
        // V4: the caret surface is read-only — placing carets never perturbs place_doc/NaiveLayout.
        use crate::LayoutEngine;
        let doc = caret_doc();
        let placed = place_doc(&doc, &ApproxFontMetrics);
        let before = placed.pages.len();
        let _ = cell_text_hit(&doc, &placed, &ApproxFontMetrics, 0, 10_000.0, 10_000.0);
        let _ = cell_caret_rect(&doc, &placed, &ApproxFontMetrics, 0, 0, 0, 0, 0, 1);
        let again = place_doc(&doc, &ApproxFontMetrics);
        let naive = crate::NaiveLayout
            .layout(&doc, &ApproxFontMetrics)
            .unwrap()
            .pages
            .len();
        assert_eq!(again.pages.len(), before);
        assert_eq!(
            again.pages.len(),
            naive,
            "LOCKSTEP holds after caret queries"
        );
    }

    #[test]
    fn placed_page_count_matches_naive_layout() {
        let mut sec_blocks = Vec::new();
        for _ in 0..100 {
            sec_blocks.push(Block::Paragraph(para("한 줄")));
        }
        let doc = doc_with(sec_blocks);
        let placed = place_doc(&doc, &ApproxFontMetrics);
        let naive = crate::NaiveLayout
            .layout(&doc, &ApproxFontMetrics)
            .unwrap()
            .pages
            .len();
        assert_eq!(
            placed.pages.len(),
            naive,
            "placed pagination == NaiveLayout pagination"
        );
        assert!(placed.pages.len() >= 2, "100 lines paginate");
    }

    /// #542 PR-2 — 여백 0 인 쪽(폭 60,000)에 문단들을 놓는다. 문단 모양 0 = 퍼센트 160%, 글자 크기 1000.
    fn shape_doc(blocks: Vec<Block>) -> SemanticDoc {
        let mut doc = doc_with(blocks);
        doc.para_shapes[0].line_spacing_type = LineSpacingType::Percent;
        doc.para_shapes[0].line_spacing_value = 160;
        let page = &mut doc.sections[0].page;
        page.width = 60_000;
        page.height = 80_000;
        page.margin_left = 0;
        page.margin_right = 0;
        page.margin_top = 0;
        page.margin_bottom = 0;
        doc
    }

    fn shape_para(shape: ShapeRef) -> Paragraph {
        Paragraph {
            runs: vec![Run {
                char_shape: 0,
                content: vec![Inline::Text(String::new()), Inline::Shape(shape)],
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    /// 글자처럼 취급 `rect`(20,000 × 6,000) — 채움 · 점선 테두리 · 글상자 본문 `body`(세로 정렬 `valign`).
    fn text_box_rect(body: Vec<Block>, valign: &str) -> ShapeRef {
        ShapeRef {
            kind: ShapeKind::Rect,
            width: 20_000,
            height: 6_000,
            treat_as_char: true,
            line_color: Some(Color::default()),
            line_width: 113,
            line_style: LineStyle::Dashed,
            fill: Color::from_hex("#FFFFFF"),
            text_box: Some(TextBox {
                margin: [283, 283, 283, 283],
                vert_align: valign.into(),
                body,
            }),
            ..Default::default()
        }
    }

    /// #542 PR-2 — 글자처럼 취급 `rect` 는 줄 자리에 채움 · 테두리 넷 · 글상자 본문을 그리고, 다음 문단은
    /// 그 줄의 진행(높이 + (비율 − 1) × 글자 크기 = 6,000 + 600) 아래에서 시작한다.
    #[test]
    fn a_tac_rect_draws_its_fill_outline_and_text_box_body() {
        let doc = shape_doc(vec![
            Block::Paragraph(shape_para(text_box_rect(
                vec![Block::Paragraph(para("글상자"))],
                "CENTER",
            ))),
            Block::Paragraph(para("다음")),
        ]);
        let placed = place_doc(&doc, &ApproxFontMetrics);
        let page = &placed.pages[0];
        let fill: Vec<_> = page.rects.iter().filter(|r| r.fill.is_some()).collect();
        assert_eq!(fill.len(), 1);
        assert_eq!(
            (fill[0].x, fill[0].y, fill[0].w, fill[0].h),
            (0.0, 0.0, 20_000.0, 6_000.0)
        );
        assert_eq!(page.lines.len(), 4, "테두리 네 변");
        assert!(page
            .lines
            .iter()
            .all(|l| l.style == LineStyle::Dashed && (l.width - 113.0 / 75.0).abs() < 1e-9));
        let body: Vec<_> = page
            .glyphs
            .iter()
            .filter(|g| "글상자".contains(g.ch))
            .collect();
        assert_eq!(body.len(), 3, "글상자 본문 글자");
        for g in &body {
            assert!(g.x >= 283.0 && g.x < 20_000.0 - 283.0, "x {}", g.x);
            assert!(
                g.baseline > 283.0 && g.baseline < 6_000.0 - 283.0,
                "baseline {}",
                g.baseline
            );
        }
        let next = page
            .glyphs
            .iter()
            .find(|g| g.ch == '다')
            .expect("다음 문단");
        assert!(
            (next.baseline - (6_600.0 + 1_000.0 * BASELINE_RATIO)).abs() < 1.0,
            "다음 문단 기준선 {}",
            next.baseline
        );
        assert!(page.undrawn_shapes.is_empty(), "{:?}", page.undrawn_shapes);
    }

    /// #542 — 줄바꿈이 잰 도형 폭과 그릴 때의 도형 진행이 같다: 도형 뒤 첫 글자는 도형 오른쪽(폭 20,000)에서
    /// 시작한다. 바깥 여백이 있으면 두 걸음이 함께 그만큼 더 간다(`shape_box` 한 규칙). 여백 쪽 값은 한글 참값이
    /// 아니라 두 걸음이 어긋나지 않는다는 잠금이다 — 바깥 여백이 있는 표본은 아직 확인하지 못했다.
    #[test]
    fn the_first_glyph_after_a_tac_shape_starts_at_the_shape_width() {
        for (out_margin, want) in [([0, 0, 0, 0], 20_000.0), ([300, 200, 0, 0], 20_500.0)] {
            let mut shape = text_box_rect(Vec::new(), "TOP");
            shape.out_margin = out_margin;
            let mut p = shape_para(shape);
            p.runs[0].content.push(Inline::Text("가나".into()));
            let doc = shape_doc(vec![Block::Paragraph(p)]);
            let placed = place_doc(&doc, &ApproxFontMetrics);
            let first = placed.pages[0]
                .glyphs
                .iter()
                .find(|g| g.ch == '가')
                .expect("도형 뒤 글자");
            assert!(
                (first.x - want).abs() < 1e-6,
                "바깥 여백 {out_margin:?}: 첫 글자 x {} ≠ {want}",
                first.x
            );
        }
    }

    /// 리뷰 r2 「고치면 좋은 것 1」 — `paragraph_atoms` 는 `layout_paragraph` 와 같은 칸을 만든다: 글자마다
    /// 하나, 그리고 `inline_object_slot` 이 칸을 주는 개체마다 하나. 떠 있는 도형 · 책갈피는 칸이 없고, 떠 있는
    /// 그림은 크기 0 칸이다. 줄의 `text_pos` 가 원자 번호이므로 둘이 어긋나면 글자가 다른 줄에 그려진다.
    #[test]
    fn paragraph_atoms_take_exactly_the_layout_slots() {
        let shape = |tac: bool| {
            Inline::Shape(ShapeRef {
                kind: ShapeKind::Rect,
                width: 5_000,
                height: 2_000,
                treat_as_char: tac,
                ..Default::default()
            })
        };
        let image = |tac: bool| {
            Inline::Image(ImageRef {
                width: 3_000,
                height: 1_000,
                treat_as_char: tac,
                ..Default::default()
            })
        };
        let p = Paragraph {
            runs: vec![Run {
                char_shape: 0,
                content: vec![
                    Inline::Text("가나".into()),
                    shape(true),
                    shape(false),
                    image(true),
                    image(false),
                    Inline::Bookmark("b".into()),
                    Inline::Text("다".into()),
                ],
                ..Default::default()
            }],
            ..Default::default()
        };
        let doc = shape_doc(vec![Block::Paragraph(p.clone())]);
        let slots: usize = p
            .runs
            .iter()
            .flat_map(|run| &run.content)
            .map(|inline| match inline {
                Inline::Text(t) => t.chars().count(),
                other => usize::from(crate::inline_object_slot(other).is_some()),
            })
            .sum();
        assert_eq!(slots, 3 + 1 + 2, "글자 3 · 글자처럼 취급 도형 1 · 그림 2");
        assert_eq!(paragraph_atoms(&p, &doc, &ApproxFontMetrics).len(), slots);
        // 좁은 폭에서 줄을 나눠도 마지막 줄의 시작은 원자 범위 안이다.
        let lines = crate::layout_paragraph(&p, &doc, 4_000.0, &ApproxFontMetrics);
        assert!(lines.len() > 1, "줄이 나뉜다");
        assert!(lines.iter().all(|l| (l.text_pos as usize) < slots));
    }

    /// 글상자 본문은 세로 정렬을 따른다 — 위 < 가운데 < 아래.
    #[test]
    fn a_text_box_body_follows_its_vertical_alignment() {
        let baseline = |valign: &str| {
            let doc = shape_doc(vec![Block::Paragraph(shape_para(text_box_rect(
                vec![Block::Paragraph(para("가"))],
                valign,
            )))]);
            let placed = place_doc(&doc, &ApproxFontMetrics);
            placed.pages[0]
                .glyphs
                .iter()
                .find(|g| g.ch == '가')
                .expect("본문 글자")
                .baseline
        };
        let (top, center, bottom) = (baseline("TOP"), baseline("CENTER"), baseline("BOTTOM"));
        assert!(top < center && center < bottom, "{top} {center} {bottom}");
    }

    /// 그리지 않는 도형은 쪽 기록으로 남는다: 묶음 개체 · 다른 종류는 줄 자리를 지키고, 떠 있는 도형은 자리도
    /// 없다. 본문에 표가 있는 글상자는 상자만 그린다.
    #[test]
    fn undrawn_shapes_keep_their_line_space_and_are_recorded() {
        let shape = |kind: ShapeKind, height: i32, tac: bool| ShapeRef {
            kind,
            width: 10_000,
            height,
            treat_as_char: tac,
            ..Default::default()
        };
        let doc = shape_doc(vec![
            Block::Paragraph(shape_para(shape(ShapeKind::Container, 4_000, true))),
            Block::Paragraph(shape_para(shape(
                ShapeKind::Other("ellipse".into()),
                3_000,
                true,
            ))),
            Block::Paragraph(shape_para(shape(ShapeKind::Rect, 9_000, false))),
            Block::Paragraph(shape_para(text_box_rect(
                vec![Block::Table(Table::default())],
                "CENTER",
            ))),
            Block::Paragraph(para("끝")),
        ]);
        let placed = place_doc(&doc, &ApproxFontMetrics);
        let page = &placed.pages[0];
        let reasons: Vec<_> = page
            .undrawn_shapes
            .iter()
            .map(|u| (u.block, u.reason))
            .collect();
        assert_eq!(
            reasons,
            vec![
                (0, UndrawnShape::Group),
                (1, UndrawnShape::Shape),
                (2, UndrawnShape::Floating),
                (3, UndrawnShape::TableInTextBox),
            ]
        );
        // 그려진 것은 표가 든 글상자의 상자(채움 1 · 테두리 4)뿐, 본문은 없다.
        assert_eq!(page.rects.iter().filter(|r| r.fill.is_some()).count(), 1);
        assert_eq!(page.lines.len(), 4);
        // 자리: 4,000 + 600 · 3,000 + 600 · 떠 있는 도형 = 빈 줄(1,000 × 1.6) · 6,000 + 600.
        let end = page.glyphs.iter().find(|g| g.ch == '끝').expect("끝 문단");
        let top = 4_600.0 + 3_600.0 + 1_600.0 + 6_600.0;
        assert!(
            (end.baseline - (top + 1_000.0 * BASELINE_RATIO)).abs() < 1.0,
            "끝 문단 기준선 {} — 줄 위 {top}",
            end.baseline
        );
    }

    /// 묶음은 rect 멤버를 묶음 안 제 자리 · 제 크기로 그린다(안쪽 묶음의 멤버도). 그리지 못하는 멤버(타원 · 돌린 것)가 있을 때만
    /// 쪽 기록이 남는다.
    #[test]
    fn a_group_draws_its_rects_at_their_boxes() {
        let member = |kind: ShapeKind, group_box: Option<[i32; 4]>| ShapeRef {
            kind,
            fill: Some(Color {
                a: 255,
                ..Default::default()
            }),
            group_box,
            ..Default::default()
        };
        let rect = |at| member(ShapeKind::Rect, at);
        let laid = |children: Vec<ShapeRef>| {
            let group = ShapeRef {
                kind: ShapeKind::Container,
                width: 10_000,
                height: 4_000,
                treat_as_char: true,
                children,
                ..Default::default()
            };
            let doc = shape_doc(vec![Block::Paragraph(shape_para(group))]);
            place_doc(&doc, &ApproxFontMetrics).pages.remove(0)
        };
        let inner = ShapeRef {
            children: vec![rect(Some([500, 300, 9_500, 3_700]))],
            ..member(ShapeKind::Container, None)
        };
        let page = laid(vec![rect(Some([0, 0, 9_000, 3_000])), inner]);
        let boxes: Vec<_> = page.rects.iter().map(|r| (r.x, r.y, r.w, r.h)).collect();
        let (x, y, ..) = boxes[0];
        assert_eq!(
            boxes,
            [
                (x, y, 9_000.0, 3_000.0),
                (x + 500.0, y + 300.0, 9_500.0, 3_700.0)
            ]
        );
        assert!(page.undrawn_shapes.is_empty());
        for undrawn in [
            member(ShapeKind::Other("ellipse".into()), Some([0, 0, 100, 100])),
            rect(None),
        ] {
            let page = laid(vec![rect(Some([0, 0, 9_000, 3_000])), undrawn]);
            assert_eq!(page.rects.len(), 1);
            let reasons: Vec<_> = page.undrawn_shapes.iter().map(|u| u.reason).collect();
            assert_eq!(reasons, [UndrawnShape::Group]);
        }
    }

    /// #542 PR-3 — 떠 있는 도형(위아래 배치 시험용): 폭 10,000, 문단 기준 가로.
    fn floating_shape(
        wrap: &str,
        vert_rel_to: &str,
        offset: i32,
        height: i32,
        out: i32,
    ) -> ShapeRef {
        ShapeRef {
            kind: ShapeKind::Rect,
            width: 10_000,
            height,
            treat_as_char: false,
            text_wrap: wrap.into(),
            vert_rel_to: vert_rel_to.into(),
            horz_rel_to: "PARA".into(),
            vert_offset: offset,
            out_margin: [0, 0, out, out],
            ..Default::default()
        }
    }

    fn floating_para(shape: ShapeRef, text: &str) -> Paragraph {
        let mut p = shape_para(shape);
        p.runs[0].content[0] = Inline::Text(text.into());
        p
    }

    /// 세 걸음(place_doc · NaiveLayout · block_pages)이 같은 쪽 수를 내는지 보고, 「끝」 문단 줄의 (쪽, 위)를
    /// 세 걸음 각각에서 돌려준다.
    fn end_line_in_three_walks(doc: &SemanticDoc) -> [(usize, f64); 3] {
        use crate::LayoutEngine;
        let placed = place_doc(doc, &ApproxFontMetrics);
        let naive = crate::NaiveLayout.layout(doc, &ApproxFontMetrics).unwrap();
        let walked = block_pages(doc, &ApproxFontMetrics);
        assert_eq!(
            placed.pages.len(),
            naive.pages.len(),
            "LOCKSTEP place_doc · NaiveLayout"
        );
        let last = doc.sections[0].blocks.len() - 1;
        let (pi, glyph) = placed
            .pages
            .iter()
            .enumerate()
            .find_map(|(i, pg)| pg.glyphs.iter().find(|g| g.ch == '끝').map(|g| (i, g)))
            .expect("끝 문단 글자");
        let naive_page = naive.pages.len() - 1;
        let naive_top = naive.pages[naive_page]
            .lines
            .last()
            .expect("끝 줄")
            .vert_pos;
        [
            (pi, glyph.baseline - 1_000.0 * BASELINE_RATIO),
            (naive_page, naive_top),
            (walked[0][last], f64::NAN),
        ]
    }

    /// #542 PR-3 — 문단 기준 「자리 차지」(위아래) 떠 있는 도형은 흐름을 민다. ⚠️ 기대값은 **도형의 한글 저장
    /// 값이 아니라, 같은 배치의 떠 있는 표에서 온 값을 도형에 옮긴 가정**이다 — 공개 코퍼스의 그런 도형 표본은
    /// 마지막 문단 하나(mot.hwpx)뿐이라 규칙을 가를 수 없다. 표는 서로 다른 31개 중 18개를 줄 단위로 맞춰 모두
    /// 일치(쪽을 넘는 표 1개 — 도형과 무관 · 대조 안 한 12개). 쓴 표 값: SimpleTable(0 + 283 + 8,657 + 283 = 9,223) · test.hwpx
    /// (20251107) 구역 1 문단 74(오프셋 45) · 75(오프셋 1,130 — 1,000 높이 빈 줄이 띠 위에 든다) · 82(글 한
    /// 칸 줄은 띠 아래로 내려간다: 38,339 뒤 + 1,600). 글 앞 · 글 뒤 · 어울림 · 종이 기준은 밀지 않는다.
    #[test]
    fn table_derived_band_assumed_for_a_top_and_bottom_floating_shape() {
        let tb = "TOP_AND_BOTTOM";
        let cases: [(&str, ShapeRef, &str, f64); 9] = [
            (
                "빈 문단 · 오프셋 0",
                floating_shape(tb, "PARA", 0, 8_657, 283),
                "",
                9_223.0,
            ),
            (
                "빈 문단 · 오프셋 45",
                floating_shape(tb, "PARA", 45, 19_995, 141),
                "",
                20_322.0,
            ),
            (
                "빈 줄이 띠 위에 든다",
                floating_shape(tb, "PARA", 1_130, 29_891, 141),
                "",
                31_303.0,
            ),
            (
                "빈칸 하나인 줄은 내려간다",
                floating_shape(tb, "PARA", 0, 38_057, 141),
                " ",
                39_939.0,
            ),
            (
                "글 줄은 내려간다",
                floating_shape(tb, "PARA", 0, 38_057, 141),
                "가",
                39_939.0,
            ),
            (
                "글 앞",
                floating_shape("IN_FRONT_OF_TEXT", "PARA", 0, 8_657, 283),
                "",
                1_600.0,
            ),
            (
                "글 뒤",
                floating_shape("BEHIND_TEXT", "PARA", 0, 8_657, 283),
                "",
                1_600.0,
            ),
            (
                "어울림",
                floating_shape("SQUARE", "PARA", 0, 8_657, 283),
                "",
                1_600.0,
            ),
            (
                "종이 기준(미지원)",
                floating_shape(tb, "PAPER", 0, 8_657, 283),
                "",
                1_600.0,
            ),
        ];
        for (name, shape, text, want) in cases {
            let doc = shape_doc(vec![
                Block::Paragraph(floating_para(shape, text)),
                Block::Paragraph(para("끝")),
            ]);
            let [(pp, py), (np, ny), (wp, _)] = end_line_in_three_walks(&doc);
            assert_eq!((pp, np, wp), (0, 0, 0), "{name}: 쪽");
            assert!(
                (py - want).abs() < 1e-6,
                "{name}: place_doc 「끝」 위 {py} ≠ {want}"
            );
            assert!(
                (ny - want).abs() < 1e-6,
                "{name}: NaiveLayout 「끝」 위 {ny} ≠ {want}"
            );
        }
        // 글 줄 자체가 띠 아래(38,339)로 내려간다.
        let doc = shape_doc(vec![Block::Paragraph(floating_para(
            floating_shape(tb, "PARA", 0, 38_057, 141),
            "가",
        ))]);
        let placed = place_doc(&doc, &ApproxFontMetrics);
        let g = placed.pages[0]
            .glyphs
            .iter()
            .find(|g| g.ch == '가')
            .expect("호스트 글자");
        assert!((g.baseline - (38_339.0 + 1_000.0 * BASELINE_RATIO)).abs() < 1e-6);
    }

    /// #542 PR-3 — 띠가 남은 자리에 안 들어가면 호스트 줄은 제자리에 남고, 도형은 다음 쪽 맨 위로 간다(오프셋은
    /// 버린다). ⚠️ 저장 표본으로 확인하지 못한 가정 — 떠 있는 **표** 하나의 저장 값을 도형에 옮겼다(도형 표본 없음): test.hwpx(20251107) 구역 1 문단 77 은 74,178 에 줄이
    /// 남고, 다음 문단이 다음 쪽 19,994 = 141 + 19,712 + 141 에서 시작한다. 한 단 · 다단 두 길 모두 LOCKSTEP.
    #[test]
    fn table_derived_assumption_a_band_that_does_not_fit_moves_to_the_next_page_top() {
        use crate::LayoutEngine;
        let tb = "TOP_AND_BOTTOM";
        let mut spilled = floating_shape(tb, "PARA", 45, 19_712, 141);
        spilled.fill = Color::from_hex("#FFFFFF");
        for columns in [false, true] {
            let mut first = floating_para(floating_shape(tb, "PARA", 0, 70_000, 0), "");
            if columns {
                first.column_layout_before = Some(ColumnLayout::default());
            }
            let doc = shape_doc(vec![
                Block::Paragraph(first),
                Block::Paragraph(floating_para(spilled.clone(), "")),
                Block::Paragraph(para("끝")),
            ]);
            let placed = place_doc(&doc, &ApproxFontMetrics);
            // 넘어간 도형은 다음 쪽 맨 위(바깥 위 141)에 그린다 — 오프셋 45 는 버린다.
            let fills: Vec<_> = placed.pages[1]
                .rects
                .iter()
                .filter(|r| r.fill.is_some())
                .collect();
            assert_eq!(fills.len(), 1, "columns={columns}: 둘째 쪽의 도형");
            assert_eq!(fills[0].y, 141.0, "columns={columns}: 도형 위");
            let naive = crate::NaiveLayout.layout(&doc, &ApproxFontMetrics).unwrap();
            let walked = block_pages(&doc, &ApproxFontMetrics);
            assert_eq!(placed.pages.len(), 2, "columns={columns}: place_doc 쪽 수");
            assert_eq!(naive.pages.len(), 2, "columns={columns}: NaiveLayout 쪽 수");
            assert_eq!(walked[0], vec![0, 0, 1], "columns={columns}: block_pages");
            let end = placed.pages[1]
                .glyphs
                .iter()
                .find(|g| g.ch == '끝')
                .expect("둘째 쪽 「끝」");
            assert!(
                (end.baseline - (19_994.0 + 1_000.0 * BASELINE_RATIO)).abs() < 1e-6,
                "columns={columns}: 「끝」 기준선 {}",
                end.baseline
            );
            // 둘째 호스트의 빈 줄은 첫 쪽 70,000 에 남는다(NaiveLayout 이 놓은 줄).
            assert_eq!(
                naive.pages[0].lines.last().map(|l| l.vert_pos),
                Some(70_000.0)
            );
            if !columns {
                assert!(naive
                    .breaks
                    .iter()
                    .any(|b| b.reason == BreakReason::FloatingObject && b.block == 1));
            }
        }
    }

    /// #542 PR-3 — 떠 있는 `rect` 는 `<hp:pos>` 자리에 채움 · 테두리 · 글상자 본문을 그리고 흐름은 그대로다.
    /// 종이(PAPER) · 쪽(PAGE = 본문 상자) · 단 · 문단 기준을 가르려고 여백을 둔 쪽(왼쪽 3,000 · 위 4,000)을 쓴다.
    /// 가운데 정렬: 2022.hwpx 의 `PAPER` · `CENTER` · 오프셋 0 rect(폭 48,189)는 59,528 쪽의 왼쪽 여백 5,669 에
    /// 놓인다 — 같은 식(`(쪽 폭 − 폭) / 2`)을 잠근다.
    #[test]
    fn a_floating_rect_draws_at_its_position_without_moving_the_flow() {
        let rect = |wrap: &str, vrel: &str, hrel: &str, halign: &str| {
            let mut s = text_box_rect(vec![Block::Paragraph(para("상자"))], "TOP");
            s.treat_as_char = false;
            s.text_wrap = wrap.into();
            s.vert_rel_to = vrel.into();
            s.horz_rel_to = hrel.into();
            s.horz_align = halign.into();
            s.vert_offset = 7_000;
            s.horz_offset = 5_000;
            s
        };
        let cases: [(&str, ShapeRef, (f64, f64)); 4] = [
            (
                "종이",
                rect("IN_FRONT_OF_TEXT", "PAPER", "PAPER", "LEFT"),
                (5_000.0, 7_000.0),
            ),
            (
                "쪽",
                rect("BEHIND_TEXT", "PAGE", "PAGE", "LEFT"),
                (8_000.0, 11_000.0),
            ),
            (
                "문단 · 단",
                rect("IN_FRONT_OF_TEXT", "PARA", "COLUMN", "LEFT"),
                (8_000.0, 11_000.0),
            ),
            (
                "종이 가운데",
                rect("IN_FRONT_OF_TEXT", "PAPER", "PAPER", "CENTER"),
                (20_000.0 + 5_000.0, 7_000.0),
            ),
        ];
        for (name, shape, (x, y)) in cases {
            let mut doc = shape_doc(vec![
                Block::Paragraph(floating_para(shape, "")),
                Block::Paragraph(para("끝")),
            ]);
            doc.sections[0].page.margin_left = 3_000;
            doc.sections[0].page.margin_top = 4_000;
            let placed = place_doc(&doc, &ApproxFontMetrics);
            let page = &placed.pages[0];
            let fill: Vec<_> = page.rects.iter().filter(|r| r.fill.is_some()).collect();
            assert_eq!(fill.len(), 1, "{name}: 채움 하나");
            assert_eq!(
                (fill[0].x, fill[0].y, fill[0].w, fill[0].h),
                (x, y, 20_000.0, 6_000.0),
                "{name}: 상자 자리"
            );
            assert_eq!(page.lines.len(), 4, "{name}: 테두리 네 변");
            let body = page
                .glyphs
                .iter()
                .find(|g| g.ch == '상')
                .expect("글상자 본문");
            assert!(
                body.x >= x && body.baseline > y && body.baseline < y + 6_000.0,
                "{name}: 본문은 상자 안"
            );
            assert!(page.undrawn_shapes.is_empty(), "{name}: 알림 없음");
            // 흐름은 그대로: 「끝」은 빈 줄(1,600) 아래.
            let end = page.glyphs.iter().find(|g| g.ch == '끝').expect("끝");
            assert!(
                (end.baseline - (4_000.0 + 1_600.0 + 1_000.0 * BASELINE_RATIO)).abs() < 1e-6,
                "{name}"
            );
        }
    }

    /// #542 PR-3 — 그리지 못하는 떠 있는 도형(그릴 멤버가 없는 묶음 · 다른 종류 · 모르는 자리 기준)은 그리지 않고 쪽에 알린다.
    /// 문단 기준 위아래는 그리지 못해도 자리는 잡는다.
    #[test]
    fn floating_shapes_not_drawn_are_recorded_and_still_take_their_band() {
        let mut group = floating_shape("TOP_AND_BOTTOM", "PARA", 0, 5_000, 0);
        group.kind = ShapeKind::Container;
        let mut ellipse = floating_shape("IN_FRONT_OF_TEXT", "PAPER", 0, 5_000, 0);
        ellipse.kind = ShapeKind::Other("ellipse".into());
        let mut unknown = floating_shape("IN_FRONT_OF_TEXT", "PAPER", 0, 5_000, 0);
        unknown.horz_rel_to = String::new();
        // 어울림 · 종이 기준 위아래는 글 흐름(줄 좁히기 · 밀기)이 아직 없어 그리지 않는다.
        let square = floating_shape("SQUARE", "PARA", 0, 5_000, 0);
        let paper_band = floating_shape("TOP_AND_BOTTOM", "PAPER", 0, 5_000, 0);
        let doc = shape_doc(vec![
            Block::Paragraph(floating_para(group, "")),
            Block::Paragraph(floating_para(ellipse, "")),
            Block::Paragraph(floating_para(unknown, "")),
            Block::Paragraph(floating_para(square, "")),
            Block::Paragraph(floating_para(paper_band, "")),
            Block::Paragraph(para("끝")),
        ]);
        let placed = place_doc(&doc, &ApproxFontMetrics);
        let page = &placed.pages[0];
        let reasons: Vec<_> = page
            .undrawn_shapes
            .iter()
            .map(|u| (u.block, u.reason))
            .collect();
        assert_eq!(
            reasons,
            vec![
                (0, UndrawnShape::Group),
                (1, UndrawnShape::Floating),
                (2, UndrawnShape::Floating),
                (3, UndrawnShape::Floating),
                (4, UndrawnShape::Floating),
            ]
        );
        assert!(
            page.rects.is_empty() && page.lines.is_empty(),
            "그린 것 없음"
        );
        let end = page.glyphs.iter().find(|g| g.ch == '끝').expect("끝");
        let top = 5_000.0 + 1_600.0 * 4.0;
        assert!((end.baseline - (top + 1_000.0 * BASELINE_RATIO)).abs() < 1e-6);
    }

    /// #542 PR-3 — 글 줄이 띠 아래로 내려가도 문단 기준 도형은 **문단 위**(오프셋 0)에 그린다 — 한 단 · 다단 두 길.
    #[test]
    fn a_paragraph_relative_band_shape_is_drawn_at_the_paragraph_top_not_below_the_pushed_text() {
        for columns in [false, true] {
            let mut shape = floating_shape("TOP_AND_BOTTOM", "PARA", 0, 10_000, 0);
            shape.fill = Color::from_hex("#FFFFFF");
            let mut host = floating_para(shape, "가");
            let lead = if columns {
                let mut lead = para("앞");
                lead.column_layout_before = Some(ColumnLayout::default());
                lead
            } else {
                para("앞")
            };
            host.runs[0].content.push(Inline::Text("나".into()));
            let doc = shape_doc(vec![Block::Paragraph(lead), Block::Paragraph(host)]);
            let placed = place_doc(&doc, &ApproxFontMetrics);
            let page = &placed.pages[0];
            let fill: Vec<_> = page.rects.iter().filter(|r| r.fill.is_some()).collect();
            assert_eq!(fill.len(), 1, "columns={columns}");
            assert_eq!(
                fill[0].y, 1_600.0,
                "columns={columns}: 문단 위(앞 문단 1,600 아래)"
            );
            let g = page
                .glyphs
                .iter()
                .find(|g| g.ch == '가')
                .expect("호스트 글자");
            assert!(
                (g.baseline - (1_600.0 + 10_000.0 + 1_000.0 * BASELINE_RATIO)).abs() < 1e-6,
                "columns={columns}: 글 줄은 띠 아래 — 기준선 {}",
                g.baseline
            );
        }
    }

    /// #542 리뷰 1 — 띠에 밀린 첫 글 줄이 남은 자리에 안 들어가 다음 쪽(단)으로 넘어가도, 띠는 이 쪽에 들어간다고
    /// 정해졌으므로(`Here`) 도형은 **이 쪽**의 문단 위에 그리고, 넘어간 글은 덮지 않는다. 세 걸음의 줄 쪽도 같다
    /// (리뷰 M1 — `block_line_pages` 가 글 줄을 안 내리면 이 시험이 빨개진다). 한 단 · 다단 두 길.
    #[test]
    fn a_pushed_first_line_that_moves_on_leaves_the_shape_on_the_band_page() {
        use crate::LayoutEngine;
        let tb = "TOP_AND_BOTTOM";
        for columns in [false, true] {
            let mut lead = floating_para(floating_shape(tb, "PARA", 0, 9_000, 0), "");
            if columns {
                lead.column_layout_before = Some(ColumnLayout::default());
            }
            let mut shape = floating_shape(tb, "PARA", 0, 16_500, 0);
            shape.fill = Color::from_hex("#FFFFFF");
            let mut doc = shape_doc(vec![
                Block::Paragraph(lead),
                Block::Paragraph(floating_para(shape, "가가가")),
                Block::Paragraph(para("끝")),
            ]);
            doc.sections[0].page.height = 26_000;
            let placed = place_doc(&doc, &ApproxFontMetrics);
            let naive = crate::NaiveLayout.layout(&doc, &ApproxFontMetrics).unwrap();
            assert_eq!(
                placed.pages.len(),
                naive.pages.len(),
                "columns={columns}: LOCKSTEP"
            );
            assert_eq!(placed.pages.len(), 2, "columns={columns}: 쪽 수");
            // 도형: 첫 쪽, 문단 위 9,000.
            let fills: Vec<_> = placed
                .pages
                .iter()
                .enumerate()
                .flat_map(|(i, pg)| {
                    pg.rects
                        .iter()
                        .filter(|r| r.fill.is_some())
                        .map(move |r| (i, r.y))
                })
                .collect();
            assert_eq!(
                fills,
                vec![(0, 9_000.0)],
                "columns={columns}: 도형은 띠를 잡은 쪽에"
            );
            // 글: 둘째 쪽 맨 위.
            let g = placed.pages[1]
                .glyphs
                .iter()
                .find(|g| g.ch == '가')
                .expect("넘어간 글");
            assert!(
                (g.baseline - 1_000.0 * BASELINE_RATIO).abs() < 1e-6,
                "columns={columns}: 글 기준선 {}",
                g.baseline
            );
            if !columns {
                let walked = block_line_pages(&doc, &ApproxFontMetrics).expect("한 단");
                assert_eq!(
                    walked[0][1],
                    vec![1],
                    "block_line_pages: 밀린 글 줄은 둘째 쪽"
                );
                assert_eq!(walked[0][2], vec![1], "block_line_pages: 「끝」");
            } else {
                assert_eq!(block_pages(&doc, &ApproxFontMetrics)[0], vec![0, 1, 1]);
            }
        }
    }

    /// #542 리뷰 M5 · M6 — 다음 쪽으로 넘기지 않는 두 갈래: 쪽 맨 위의 띠(오프셋 때문에 쪽 끝을 넘어도)와 한 쪽보다
    /// 큰 띠. 둘 다 `Here` 로 이 쪽에 두고, `FloatingObject` 쪽 넘김은 없다.
    #[test]
    fn a_band_at_the_page_top_or_taller_than_a_page_never_moves_to_the_next_page() {
        use crate::LayoutEngine;
        let tb = "TOP_AND_BOTTOM";
        // 쪽 맨 위: 띠 [70,000, 85,000] 이 80,000 쪽을 넘지만 넘기지 않는다 → 「끝」은 줄이 넘겨 둘째 쪽 맨 위.
        let top = shape_doc(vec![
            Block::Paragraph(floating_para(
                floating_shape(tb, "PARA", 70_000, 15_000, 0),
                "",
            )),
            Block::Paragraph(para("끝")),
        ]);
        // 한 쪽보다 큰 띠(90,000): 앞 문단 뒤라도 넘기지 않는다.
        let tall = shape_doc(vec![
            Block::Paragraph(para("앞")),
            Block::Paragraph(floating_para(floating_shape(tb, "PARA", 0, 90_000, 0), "")),
            Block::Paragraph(para("끝")),
        ]);
        for (name, doc) in [("쪽 맨 위", &top), ("쪽보다 큰 띠", &tall)] {
            let naive = crate::NaiveLayout.layout(doc, &ApproxFontMetrics).unwrap();
            assert!(
                !naive
                    .breaks
                    .iter()
                    .any(|b| b.reason == BreakReason::FloatingObject),
                "{name}: FloatingObject 넘김 없음"
            );
            let placed = place_doc(doc, &ApproxFontMetrics);
            assert_eq!(placed.pages.len(), naive.pages.len(), "{name}: LOCKSTEP");
            let end = placed.pages[1]
                .glyphs
                .iter()
                .find(|g| g.ch == '끝')
                .expect("둘째 쪽 「끝」");
            assert!(
                (end.baseline - 1_000.0 * BASELINE_RATIO).abs() < 1e-6,
                "{name}: 「끝」은 둘째 쪽 맨 위 — 기준선 {}",
                end.baseline
            );
        }
    }

    /// #542 리뷰 M8 — 도형이 여럿이면 띠는 가장 이른 위 · 가장 늦은 끝, 넘어갈 때의 높이는 가장 큰 것.
    #[test]
    fn a_band_of_several_shapes_spans_them_all() {
        let tb = "TOP_AND_BOTTOM";
        let mut p = floating_para(floating_shape(tb, "PARA", 0, 5_000, 0), "");
        p.runs[0]
            .content
            .push(Inline::Shape(floating_shape(tb, "PARA", 4_000, 3_000, 0)));
        p.runs[0].content.push(Inline::Shape(floating_shape(
            "IN_FRONT_OF_TEXT",
            "PARA",
            0,
            50_000,
            0,
        )));
        let band = crate::floating_flow_band(&p).expect("띠");
        assert_eq!(
            (band.top, band.bottom, band.height),
            (0.0, 7_000.0, 5_000.0)
        );
    }

    /// #542 리뷰 M14 — 띠만 있는 쪽도 「그린 쪽」이다(이슈 307): 다음 문단의 쪽 나누기가 실행된다. 저장 표본(표):
    /// test.hwpx(20251107) 구역 1 문단 78 의 띠 쪽 뒤 문단 79 가 쪽 나누기로 새 쪽에서 시작한다.
    #[test]
    fn a_page_holding_only_a_band_still_honours_the_next_page_break() {
        use crate::LayoutEngine;
        let mut end = para("끝");
        end.page_break_before = true;
        let doc = shape_doc(vec![
            Block::Paragraph(floating_para(
                floating_shape("TOP_AND_BOTTOM", "PARA", 0, 9_000, 0),
                "",
            )),
            Block::Paragraph(end),
        ]);
        let placed = place_doc(&doc, &ApproxFontMetrics);
        let naive = crate::NaiveLayout.layout(&doc, &ApproxFontMetrics).unwrap();
        assert_eq!(placed.pages.len(), 2, "place_doc");
        assert_eq!(naive.pages.len(), 2, "NaiveLayout");
        assert_eq!(block_pages(&doc, &ApproxFontMetrics)[0], vec![0, 1]);
    }

    /// #542 리뷰 M11 · M15 — 정렬별 자리. 세로 `PAPER` · `CENTER` 는 가로와 같은 식(`(쪽 높이 − 높이) / 2 + 오프셋`).
    /// ⚠️ RIGHT/BOTTOM(먼 쪽에서 안으로 오프셋)과 `PAGE` = 본문 상자는 공개 표본이 없는 **가정의 잠금**이다.
    #[test]
    fn floating_box_alignment_follows_each_reference_box() {
        let frame = FloatFrame {
            body: (3_000.0, 4_000.0, 50_000.0, 70_000.0),
            column: (3_000.0, 50_000.0),
            para: (3_000.0, 50_000.0),
            para_top: 4_000.0,
        };
        let shape = |hrel: &str, halign: &str, vrel: &str, valign: &str| ShapeRef {
            kind: ShapeKind::Rect,
            width: 10_000,
            height: 6_000,
            horz_rel_to: hrel.into(),
            horz_align: halign.into(),
            vert_rel_to: vrel.into(),
            vert_align: valign.into(),
            horz_offset: 500,
            vert_offset: 700,
            ..Default::default()
        };
        let at = |s: ShapeRef| {
            floating_box(&FloatPos::of_shape(&s), 60_000.0, 80_000.0, &frame).expect("자리")
        };
        assert_eq!(
            at(shape("PAPER", "CENTER", "PAPER", "CENTER")),
            (25_500.0, 37_700.0)
        );
        assert_eq!(
            at(shape("PAPER", "RIGHT", "PAPER", "BOTTOM")),
            (49_500.0, 73_300.0)
        );
        assert_eq!(
            at(shape("PAGE", "RIGHT", "PAGE", "BOTTOM")),
            (42_500.0, 67_300.0)
        );
        assert_eq!(at(shape("PARA", "LEFT", "PARA", "TOP")), (3_500.0, 4_700.0));
    }

    /// 두 단(27,000 · 간격 2,000 · 27,000 — 본문 폭에 맞춰 늘어난다) — 떠 있는 도형 시험용.
    fn two_columns() -> ColumnLayout {
        ColumnLayout {
            widths: vec![27_000, 27_000],
            gaps: vec![2_000],
            ..ColumnLayout::default()
        }
    }

    /// #565 리뷰 r2 — 다단에서 띠가 남은 단 높이에 안 들어가 다음 **단**으로 가면(NextPage), 도형은 그 단의
    /// x · 폭으로 그 단 맨 위에 그린다. 원래 단의 글(앞 문단 · 호스트 글)을 덮지 않는다.
    #[test]
    fn a_band_moved_to_the_next_column_is_drawn_in_that_column() {
        let mut lead = para(&["나"; 6].join("\n"));
        lead.column_layout_before = Some(two_columns());
        let mut shape = floating_shape("TOP_AND_BOTTOM", "PARA", 0, 17_000, 0);
        shape.fill = Color::from_hex("#FFFFFF");
        let mut doc = shape_doc(vec![
            Block::Paragraph(lead),
            Block::Paragraph(floating_para(shape, "가")),
            Block::Paragraph(para("끝")),
        ]);
        doc.sections[0].page.height = 26_000;
        let placed = place_doc(&doc, &ApproxFontMetrics);
        assert_eq!(placed.pages.len(), 1, "다음 단(같은 쪽)으로 간다");
        let page = &placed.pages[0];
        let fills: Vec<_> = page.rects.iter().filter(|r| r.fill.is_some()).collect();
        assert_eq!(fills.len(), 1);
        let second = crate::column_boxes(&two_columns(), 60_000.0)[1];
        assert_eq!((fills[0].x, fills[0].y), (second.x, 0.0), "둘째 단 맨 위");
        let host = page
            .glyphs
            .iter()
            .find(|g| g.ch == '가')
            .expect("호스트 글");
        assert!(host.x < 27_000.0, "호스트 글은 첫 단에 남는다");
        let end = page.glyphs.iter().find(|g| g.ch == '끝').expect("끝");
        assert!(
            end.x >= 29_000.0 && end.baseline > 17_000.0,
            "「끝」은 둘째 단의 띠 아래"
        );
    }

    /// #565 리뷰 1 · r2 — 성질 시험(결정적 의사 난수): 한 단 · 두 단, 앞 문단 줄 수, 띠의 오프셋 · 높이, 호스트가
    /// 빈 문단인지 글 문단인지, 뒤 문단 수, 쪽 높이를 바꿔 가며 놓고 둘을 단언한다.
    /// 1. 그려진 문단 기준 위아래 도형의 상자는 같은 쪽의 본문 글리프와 겹치지 않는다(띠가 글을 비켜 놓으므로).
    /// 2. 그 상자는 한 단(한 단 흐름이면 본문 상자) 안에 있고 본문 위보다 아래에서 시작한다.
    ///
    /// 리뷰어가 퍼징으로 찾은 두 구멍(밀린 첫 줄을 따라 쪽을 넘긴 도형 · 다음 단으로 간 도형의 가로)과 다단 길의
    /// 내린 글 위 그리기(dc56a3c)를 모두 이 시험이 잡는다(되돌려 넣어 확인).
    #[test]
    fn drawn_band_shapes_never_cover_body_text_and_stay_in_their_column() {
        let mut seed: u64 = 0x5eed_0542;
        let mut next = |n: u64| {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) % n
        };
        let mut drawn = 0;
        for case in 0..600 {
            let columns = next(2) == 1;
            let page_h = 20_000 + next(60_000) as i32;
            let mut blocks = Vec::new();
            let lead_lines = next(14) as usize;
            if lead_lines > 0 {
                blocks.push(Block::Paragraph(para(&vec!["나"; lead_lines].join("\n"))));
            }
            let mut shape = floating_shape(
                "TOP_AND_BOTTOM",
                "PARA",
                next(6_000) as i32,
                1_000 + next(30_000) as i32,
                next(400) as i32,
            );
            shape.fill = Color::from_hex("#FFFFFF");
            let host_text = ["", "가", "가가가가\n가가", " "][next(4) as usize];
            blocks.push(Block::Paragraph(floating_para(shape, host_text)));
            for _ in 0..next(4) {
                blocks.push(Block::Paragraph(para("다다다\n다")));
            }
            if columns {
                if let Block::Paragraph(first) = &mut blocks[0] {
                    first.column_layout_before = Some(two_columns());
                }
            }
            let mut doc = shape_doc(blocks);
            doc.sections[0].page.height = page_h;
            let placed = place_doc(&doc, &ApproxFontMetrics);
            let lanes: Vec<(f64, f64)> = if columns {
                crate::column_boxes(&two_columns(), 60_000.0)
                    .iter()
                    .map(|b| (b.x, b.width))
                    .collect()
            } else {
                vec![(0.0, 60_000.0)]
            };
            for (pi, page) in placed.pages.iter().enumerate() {
                for r in page.rects.iter().filter(|r| r.fill.is_some()) {
                    drawn += 1;
                    let ctx = format!(
                        "case {case}: columns={columns} page_h={page_h} lead={lead_lines} \
                         host={host_text:?} page {pi} rect ({}, {}) {}x{}",
                        r.x, r.y, r.w, r.h
                    );
                    assert!(
                        lanes
                            .iter()
                            .any(|&(x, w)| r.x >= x - 1e-6 && r.x + r.w <= x + w + 1e-6),
                        "{ctx}: 한 단 안"
                    );
                    assert!(r.y >= -1e-6, "{ctx}: 본문 위보다 아래");
                    for g in &page.glyphs {
                        let mid = g.baseline - g.size / 2.0;
                        let covered = g.x + 1.0 > r.x
                            && g.x + 1.0 < r.x + r.w
                            && mid > r.y
                            && mid < r.y + r.h;
                        assert!(
                            !covered,
                            "{ctx}: 글 {:?} ({}, {}) 를 덮음",
                            g.ch, g.x, g.baseline
                        );
                    }
                }
            }
        }
        assert!(drawn > 500, "그려진 도형 수 {drawn}");
    }

    /// #544 — 글 앞으로 띄운 표(행 하나 · 높이 `h` 고정 · 폭 20,000 · 칸 글 「표」) — 문단 기준 세로 `v` · 단
    /// 기준 가로 `x`.
    fn front_table(h: HwpUnit, v: i32, x: i32) -> Table {
        let mut t = fixed_height_table(1, h, false);
        t.col_widths = vec![20_000];
        t.cells[0].blocks = vec![Block::Paragraph(para("표"))];
        t.float_placement = Some(TableFloat {
            text_wrap: "IN_FRONT_OF_TEXT".into(),
            vert_rel_to: "PARA".into(),
            horz_rel_to: "COLUMN".into(),
            vert_align: "TOP".into(),
            horz_align: "LEFT".into(),
            vert_offset: v,
            horz_offset: x,
            z_order: 1,
        });
        t.treat_as_char = Some(false);
        t
    }

    /// 표와 그 호스트 문단(글 `text`, 없으면 표 앵커) — `hwpx` 면 HWPX 파서 순서 `[표, 호스트]`(호스트 원본
    /// 범위가 표를 품는다), 아니면 .hwp 리프트 순서 `[호스트, 표]`.
    fn hosted(t: Table, text: &str, hwpx: bool, key: usize) -> Vec<Block> {
        let base = key * 1_000;
        let mut host = para(text);
        host.is_table_anchor = text.trim().is_empty();
        let mut t = t;
        if hwpx {
            host.source = Some(ParaSource {
                span: (base, base + 900),
                ..Default::default()
            });
            t.src_span = Some((base + 10, base + 800));
            vec![Block::Table(t), Block::Paragraph(host)]
        } else {
            vec![Block::Paragraph(host), Block::Table(t)]
        }
    }

    fn table_on(placed: &PlacedDoc, block: usize) -> Vec<(usize, f64, f64, f64)> {
        placed
            .pages
            .iter()
            .enumerate()
            .flat_map(|(pi, pg)| {
                pg.tables
                    .iter()
                    .filter(move |t| t.block == block && t.ancestors.is_empty())
                    .map(move |t| (pi, t.x, t.y, t.h))
            })
            .collect()
    }

    /// #544 — 글 앞 표는 흐름 높이를 쓰지 않고, 표만 품은 호스트는 보통 빈 줄 하나를 쓴다(저장 줄: 32,200 높이
    /// 글 앞 표의 호스트 줄 = 앞 줄 + 1,500 + 720 · 본문 폭). 표는 호스트 문단 위 + 오프셋에 그려진다. 두 블록
    /// 순서(HWPX · .hwp) 모두, 세 걸음이 같다.
    #[test]
    fn a_floating_table_takes_no_flow_and_its_host_keeps_its_line() {
        for hwpx in [true, false] {
            let mut blocks = hosted(front_table(30_000, 500, 7_000), "", hwpx, 1);
            blocks.push(Block::Paragraph(para("끝")));
            let doc = shape_doc(blocks);
            let [placed_end, naive_end, walked_end] = end_line_in_three_walks(&doc);
            // 호스트 빈 줄 하나(1,000 × 160%) 아래 — 표 30,000 은 흐름에 없다.
            assert_eq!(placed_end, (0, 1_600.0), "hwpx={hwpx} place_doc");
            assert_eq!(naive_end, (0, 1_600.0), "hwpx={hwpx} NaiveLayout");
            assert_eq!(walked_end.0, 0, "hwpx={hwpx} block_pages");
            let t_idx = if hwpx { 0 } else { 1 };
            let placed = place_doc(&doc, &ApproxFontMetrics);
            assert_eq!(
                table_on(&placed, t_idx),
                vec![(0, 7_000.0, 500.0, 30_000.0)],
                "hwpx={hwpx}: 호스트 위 0 + 오프셋 500, 단 왼쪽 0 + 7,000 — 한 조각"
            );
            assert_eq!(block_pages(&doc, &ApproxFontMetrics)[0][t_idx], 0);
            // 대조: 배치가 없으면(흐름 표) 지금처럼 표 높이만큼 민다.
            let mut flow = doc.clone();
            for b in &mut flow.sections[0].blocks {
                match b {
                    Block::Table(t) => t.float_placement = None,
                    Block::Paragraph(p) => p.source = None,
                }
            }
            let [flow_end, ..] = end_line_in_three_walks(&flow);
            assert!(flow_end.1 >= 30_000.0, "hwpx={hwpx} 흐름 표: {flow_end:?}");
        }
    }

    /// #544 — 호스트의 첫 줄이 다음 쪽으로 넘어가면 표도 그 쪽(문단 위)에 그려지고, 블록 → 쪽 지도도 그 쪽을
    /// 적는다. HWPX 순서에서는 표 블록이 호스트보다 먼저 오므로, 표 블록 자리에서 쪽을 적으면 틀린다.
    #[test]
    fn a_floating_table_follows_its_host_to_the_next_page() {
        for hwpx in [true, false] {
            // 「가」 49줄 × 1,600 = 78,400 — 본문 79,000 에 호스트 빈 줄(1,000)이 안 들어가 다음 쪽 맨 위로.
            let mut blocks: Vec<Block> = (0..49).map(|_| Block::Paragraph(para("가"))).collect();
            let t_idx = blocks.len() + usize::from(!hwpx);
            blocks.extend(hosted(front_table(10_000, 300, 0), "", hwpx, 1));
            blocks.push(Block::Paragraph(para("끝")));
            let mut doc = shape_doc(blocks);
            doc.sections[0].page.height = 79_000;
            let [placed_end, naive_end, walked_end] = end_line_in_three_walks(&doc);
            assert_eq!(placed_end, (1, 1_600.0), "hwpx={hwpx}");
            assert_eq!(naive_end, (1, 1_600.0), "hwpx={hwpx}");
            assert_eq!(walked_end.0, 1, "hwpx={hwpx}");
            let placed = place_doc(&doc, &ApproxFontMetrics);
            assert_eq!(
                table_on(&placed, t_idx),
                vec![(1, 0.0, 300.0, 10_000.0)],
                "hwpx={hwpx}"
            );
            assert_eq!(
                block_line_pages(&doc, &ApproxFontMetrics).expect("한 단")[0][t_idx],
                vec![1, 1],
                "hwpx={hwpx}: 표의 쪽 = 호스트 첫 줄의 쪽"
            );
        }
    }

    /// #544 — 떠 있는 표만 그려진 쪽도 「그린 쪽」이다(이슈 307): 뒤 문단의 쪽 나누기가 실행된다. 공개 코퍼스
    /// 재난안전 문서의 표지(빈 줄 둘 + 떠 있는 개체들, 다음 문단 `pageBreak="1"` · 저장 줄 0)가 이 모양이다.
    #[test]
    fn a_page_holding_only_a_floating_table_still_takes_a_forced_break() {
        for hwpx in [true, false] {
            let mut blocks = hosted(front_table(5_000, 0, 0), "", hwpx, 1);
            let mut end = para("끝");
            end.page_break_before = true;
            blocks.push(Block::Paragraph(end));
            let doc = shape_doc(blocks);
            let [placed_end, naive_end, walked_end] = end_line_in_three_walks(&doc);
            assert_eq!(placed_end, (1, 0.0), "hwpx={hwpx}");
            assert_eq!(naive_end, (1, 0.0), "hwpx={hwpx}");
            assert_eq!(walked_end.0, 1, "hwpx={hwpx}");
        }
        // 대조: 표 없이 빈 줄만 있는 쪽에서는 쪽 나누기가 무동작이다(이슈 307 그대로).
        let mut end = para("끝");
        end.page_break_before = true;
        let doc = shape_doc(vec![Block::Paragraph(para("")), Block::Paragraph(end)]);
        assert_eq!(end_line_in_three_walks(&doc)[0].0, 0);
    }

    /// #544 — 쪽 아래를 넘는 떠 있는 표는 행 사이에서 나뉘어 다음 쪽 본문 맨 위에서 잇는다(공개 14×9 글 앞 표:
    /// 저장 `sz` 높이 66,284 = 앵커 아래 들어가는 행 0~9 의 합). 흐름 · 쪽 수는 그대로이고, 흐름이 만든 쪽이
    /// 없으면 남은 행은 그리지 않는다.
    #[test]
    fn a_floating_table_past_the_page_bottom_continues_on_the_next_page() {
        // 행 넷 × 30,000 — 문단 위 0 + 오프셋 10,000 에서 시작하면 80,000 본문에 둘(70,000)만 들어간다.
        let mut t = fixed_height_table(4, 30_000, false);
        t.col_widths = vec![20_000];
        t.float_placement = front_table(1, 10_000, 0).float_placement;
        let mut blocks = hosted(t.clone(), "", true, 1);
        // 다음 쪽을 만드는 본문: 「가」 60줄(96,000).
        blocks.extend((0..60).map(|_| Block::Paragraph(para("가"))));
        let doc = shape_doc(blocks);
        let placed = place_doc(&doc, &ApproxFontMetrics);
        let naive = crate::NaiveLayout.layout(&doc, &ApproxFontMetrics).unwrap();
        assert_eq!(placed.pages.len(), 2);
        assert_eq!(naive.pages.len(), 2, "LOCKSTEP");
        let pieces: Vec<_> = placed
            .pages
            .iter()
            .enumerate()
            .flat_map(|(pi, pg)| {
                pg.tables
                    .iter()
                    .filter(|t| t.block == 0 && t.ancestors.is_empty())
                    .map(move |t| (pi, t.y, t.first_row, t.last_row))
            })
            .collect();
        assert_eq!(pieces, vec![(0, 10_000.0, 0, 2), (1, 0.0, 2, 4)]);
        // 흐름이 만든 쪽이 하나뿐이면 남은 행은 그리지 않는다(쪽을 더하지 않는다).
        let short = shape_doc(hosted(t, "", true, 1));
        let placed = place_doc(&short, &ApproxFontMetrics);
        assert_eq!(placed.pages.len(), 1);
        assert_eq!(table_on(&placed, 0).len(), 1);
        assert_eq!(placed.pages[0].tables[0].last_row, 2);
    }

    /// #544 — 다음 쪽에서 잇는 행 안의 쪽 번호 표지는 그 쪽에서 효력을 낸다. 잇기 전에 찾으면 「놓인 쪽을 못
    /// 찾음」으로 구역의 쪽 번호가 통째로 꺼졌다.
    #[test]
    fn a_page_number_mark_in_a_continued_row_takes_effect_on_that_page() {
        let mut t = fixed_height_table(4, 30_000, false);
        t.col_widths = vec![20_000];
        t.float_placement = front_table(1, 10_000, 0).float_placement;
        let mut marked = para("행");
        marked.page_number_marks = vec![PageNumberMark::Restart(nz(7))];
        t.cells[3].blocks = vec![Block::Paragraph(marked)];
        let mut blocks = hosted(t, "", true, 1);
        blocks.extend((0..60).map(|_| Block::Paragraph(para("가"))));
        let mut doc = shape_doc(blocks);
        doc.sections[0].page_number = Some(digit_number());
        let placed = place_doc(&doc, &ApproxFontMetrics);
        assert!(
            placed.page_number_off.is_empty(),
            "{:?}",
            placed.page_number_off
        );
        assert_eq!(
            page_number_texts(&placed),
            vec!["1".to_string(), "7".to_string()]
        );
    }

    fn table_rows_reports(placed: &PlacedDoc) -> Vec<(usize, usize)> {
        placed
            .pages
            .iter()
            .enumerate()
            .flat_map(|(pi, pg)| {
                pg.undrawn_shapes
                    .iter()
                    .filter(|u| u.reason == UndrawnShape::FloatingTableRows)
                    .map(move |u| (pi, u.block))
            })
            .collect()
    }

    /// 행 넷 × 30,000 의 글 앞 표 — 문단 기준 세로 `v`.
    fn tall_front_table(v: i32) -> Table {
        let mut t = fixed_height_table(4, 30_000, false);
        t.col_widths = vec![20_000];
        t.float_placement = front_table(1, v, 0).float_placement;
        t.treat_as_char = Some(false);
        t
    }

    /// #544 리뷰 1 — 흐름이 다음 쪽을 만들지 않아 그리지 못한 떠 있는 표의 행, 종이 아래로 넘친 행(`keep_together`)은
    /// 조용히 사라지지 않고 `FloatingTableRows` 로 알린다(마지막으로 닿은 쪽 · 표 블록). 다 그려진 표는 알리지 않는다.
    /// 쪽 수는 늘지 않는다.
    #[test]
    fn floating_table_rows_that_no_one_sees_are_reported() {
        // 다음 쪽이 없음: 행 0~1 만 1쪽에, 2~3 은 갈 쪽이 없다.
        let placed = place_doc(
            &shape_doc(hosted(tall_front_table(10_000), "", true, 1)),
            &ApproxFontMetrics,
        );
        assert_eq!(placed.pages.len(), 1);
        assert_eq!(table_rows_reports(&placed), vec![(0, 0)]);
        // 다음 쪽이 있음: 2쪽에서 이어 다 그린다 → 알림 없음.
        let mut blocks = hosted(tall_front_table(10_000), "", true, 1);
        blocks.extend((0..60).map(|_| Block::Paragraph(para("가"))));
        let placed = place_doc(&shape_doc(blocks), &ApproxFontMetrics);
        assert_eq!(table_rows_reports(&placed), vec![]);
        // 들어가는 표 → 알림 없음.
        let placed = place_doc(
            &shape_doc(hosted(front_table(30_000, 500, 0), "", true, 1)),
            &ApproxFontMetrics,
        );
        assert_eq!(table_rows_reports(&placed), vec![]);
        // keep_together: 통째로 그려 종이(80,000) 아래로 넘친다 — 같은 신호.
        let mut kept = tall_front_table(10_000);
        kept.keep_together = true;
        let mut blocks = hosted(kept, "", true, 1);
        blocks.extend((0..60).map(|_| Block::Paragraph(para("가"))));
        let placed = place_doc(&shape_doc(blocks), &ApproxFontMetrics);
        assert_eq!(table_on(&placed, 0).len(), 1, "통째로 한 조각");
        assert_eq!(table_rows_reports(&placed), vec![(0, 0)]);
    }

    /// #544 리뷰 2 Mf — 잇는 행의 경계: 행이 본문 아래 끝에 딱 맞으면 그 쪽에 들어간다(문단 위 0 + 20,000 + 2 × 30,000
    /// = 80,000 = 본문 높이).
    #[test]
    fn a_floating_table_row_ending_exactly_at_the_body_bottom_stays_on_the_page() {
        let mut blocks = hosted(tall_front_table(20_000), "", true, 1);
        blocks.extend((0..60).map(|_| Block::Paragraph(para("가"))));
        let placed = place_doc(&shape_doc(blocks), &ApproxFontMetrics);
        let pieces: Vec<_> = placed
            .pages
            .iter()
            .enumerate()
            .flat_map(|(pi, pg)| {
                pg.tables
                    .iter()
                    .filter(|t| t.block == 0 && t.ancestors.is_empty())
                    .map(move |t| (pi, t.y, t.first_row, t.last_row))
            })
            .collect();
        assert_eq!(pieces, vec![(0, 20_000.0, 0, 2), (1, 0.0, 2, 4)]);
    }

    /// #544 리뷰 2 Mb — 떠 있는 표와 흐름 표를 함께 품은 빈 호스트는 줄을 쓰지 않는다(흐름 표가 그 자리를 차지한다).
    /// ⚠️ 표본 없음 — 가정이다(`SectionFloatTables::of` 주석). 떠 있는 표는 호스트가 그리지 않으므로 제 블록 자리
    /// (지금 커서)에 그린다.
    #[test]
    fn a_host_holding_a_floating_and_a_flow_table_reserves_no_line() {
        let mut floating = front_table(5_000, 300, 0);
        floating.src_span = Some((1_010, 1_100));
        let mut flow = fixed_height_table(1, 10_000, false);
        flow.src_span = Some((1_200, 1_800));
        let mut host = para("");
        host.is_table_anchor = true;
        host.source = Some(ParaSource {
            span: (1_000, 1_900),
            ..Default::default()
        });
        let doc = shape_doc(vec![
            Block::Table(floating),
            Block::Table(flow),
            Block::Paragraph(host),
            Block::Paragraph(para("끝")),
        ]);
        let [placed_end, naive_end, walked_end] = end_line_in_three_walks(&doc);
        assert_eq!(placed_end, (0, 10_000.0), "흐름 표 높이만 — 호스트 줄 없음");
        assert_eq!(naive_end, (0, 10_000.0));
        assert_eq!(walked_end.0, 0);
        let placed = place_doc(&doc, &ApproxFontMetrics);
        assert_eq!(table_on(&placed, 0), vec![(0, 0.0, 300.0, 5_000.0)]);
    }

    /// #544 리뷰 2 Mc — HWPX 순서에서 뒤 문단의 원본 범위가 표 범위를 품지 않으면 그 문단은 호스트가 아니다(편집으로
    /// 블록이 옮겨진 경우). 앵커는 품은 표가 없으니 예전처럼 줄을 쓰지 않고, 떠 있는 표는 제 블록 자리에 그린다.
    #[test]
    fn a_paragraph_whose_span_does_not_hold_the_table_is_not_its_host() {
        let mut table = front_table(5_000, 300, 0);
        table.src_span = Some((5_010, 5_100));
        let mut anchor = para("");
        anchor.is_table_anchor = true;
        anchor.source = Some(ParaSource {
            span: (1_000, 1_900),
            ..Default::default()
        });
        let doc = shape_doc(vec![
            Block::Table(table),
            Block::Paragraph(anchor),
            Block::Paragraph(para("끝")),
        ]);
        let [placed_end, naive_end, walked_end] = end_line_in_three_walks(&doc);
        assert_eq!(placed_end, (0, 0.0));
        assert_eq!(naive_end, (0, 0.0));
        assert_eq!(walked_end.0, 0);
        assert_eq!(
            table_on(&place_doc(&doc, &ApproxFontMetrics), 0),
            vec![(0, 0.0, 300.0, 5_000.0)]
        );
    }

    /// #544 리뷰 2 Md — 호스트 문단이 쪽을 넘어 이어지면, 표를 그린 문단 위 쪽(앞 쪽)으로 `last_drawn` 을 되돌리지
    /// 않는다. 되돌리면 다음 문단의 쪽 나누기가 「그린 것 없는 쪽」으로 보여 무동작이 된다(이슈 307).
    #[test]
    fn a_floating_table_never_moves_last_drawn_back_to_an_earlier_page() {
        // 호스트 글 60줄(50줄 = 한 쪽) → 1 · 2쪽. 표는 1쪽(문단 위)에 그려진다.
        let host_text = vec!["가"; 60].join("\n");
        let mut blocks = hosted(front_table(5_000, 300, 0), &host_text, true, 1);
        let mut end = para("끝");
        end.page_break_before = true;
        blocks.push(Block::Paragraph(end));
        let doc = shape_doc(blocks);
        let [placed_end, naive_end, walked_end] = end_line_in_three_walks(&doc);
        assert_eq!(placed_end, (2, 0.0));
        assert_eq!(naive_end, (2, 0.0));
        assert_eq!(walked_end.0, 2);
    }

    /// #544 리뷰 2 Mg — 호스트를 찾지 못한 떠 있는 표는 제 블록 자리의 커서를 문단 위로 삼는다 — 다단에서는 그 단의
    /// 지금 자리(단 맨 위가 아니다). 한 단도 같다.
    #[test]
    fn a_hostless_floating_table_sits_at_the_cursor_in_columns_too() {
        for columns in [false, true] {
            let mut lead = para("가\n가\n가");
            lead.source = Some(ParaSource {
                span: (0, 10),
                ..Default::default()
            });
            if columns {
                lead.column_layout_before = Some(two_columns());
            }
            let doc = shape_doc(vec![
                Block::Paragraph(lead),
                Block::Table(front_table(5_000, 300, 0)),
                Block::Paragraph(para("끝")),
            ]);
            // 호스트 없음(뒤 문단 · 원본 범위 없음 · 앞 문단은 원본 범위가 있어 .hwp 순서도 아님).
            assert_eq!(
                table_on(&place_doc(&doc, &ApproxFontMetrics), 1),
                vec![(0, 0.0, 3.0 * 1_600.0 + 300.0, 5_000.0)],
                "columns={columns}"
            );
        }
    }

    /// #543 — 캡션 하나(문단 「캡션」 · 간격 850)를 단 표.
    fn captioned(mut t: Table, position: TableCaptionPosition) -> Table {
        t.caption = Some(TableCaption {
            position,
            blocks: vec![Block::Paragraph(para("캡션"))],
            spacing: 850,
            width: 8_504,
            ..Default::default()
        });
        t
    }

    fn caption_reports(placed: &PlacedDoc) -> Vec<(usize, usize)> {
        placed
            .pages
            .iter()
            .enumerate()
            .flat_map(|(pi, pg)| {
                pg.undrawn_shapes
                    .iter()
                    .filter(|u| u.reason == UndrawnShape::TableCaption)
                    .map(move |u| (pi, u.block))
            })
            .collect()
    }

    fn caption_glyphs(placed: &PlacedDoc) -> usize {
        placed
            .pages
            .iter()
            .flat_map(|pg| &pg.glyphs)
            .filter(|g| g.ch == '캡')
            .count()
    }

    /// #543 — 그리지 않는 표 캡션은 조용히 넘기지 않는다: 옆(왼 · 오른) 캡션 · 떠 있는 표의 캡션 · 칸 안 표의 캡션은
    /// `TableCaption` 으로 표가 시작하는 쪽에 알린다. 위 · 아래 캡션은 그려지고 알리지 않는다.
    #[test]
    fn table_captions_that_are_not_laid_out_are_reported() {
        let flow = |position| {
            let doc = shape_doc(vec![
                Block::Table(captioned(fixed_height_table(1, 3_000, false), position)),
                Block::Paragraph(para("끝")),
            ]);
            place_doc(&doc, &ApproxFontMetrics)
        };
        for position in [TableCaptionPosition::Top, TableCaptionPosition::Bottom] {
            let placed = flow(position);
            assert_eq!(caption_reports(&placed), vec![], "{position:?}");
            assert_eq!(caption_glyphs(&placed), 1, "{position:?} 그려짐");
        }
        for position in [TableCaptionPosition::Left, TableCaptionPosition::Right] {
            let placed = flow(position);
            assert_eq!(caption_reports(&placed), vec![(0, 0)], "{position:?}");
            assert_eq!(caption_glyphs(&placed), 0, "{position:?}");
        }
        // 떠 있는 표의 캡션(#544 길은 캡션을 그리지 않는다).
        let floating = captioned(front_table(5_000, 300, 0), TableCaptionPosition::Top);
        let mut blocks = hosted(floating, "", true, 1);
        blocks.push(Block::Paragraph(para("끝")));
        let placed = place_doc(&shape_doc(blocks), &ApproxFontMetrics);
        assert_eq!(caption_reports(&placed), vec![(0, 0)]);
        // 칸 안 표의 캡션 — 바깥 표 블록으로.
        let nested = captioned(
            fixed_height_table(1, 2_000, false),
            TableCaptionPosition::Top,
        );
        let mut outer = fixed_height_table(1, 6_000, false);
        outer.cells[0].blocks = vec![Block::Table(nested), Block::Paragraph(para("행"))];
        let doc = shape_doc(vec![Block::Paragraph(para("앞")), Block::Table(outer)]);
        let placed = place_doc(&doc, &ApproxFontMetrics);
        assert_eq!(caption_reports(&placed), vec![(0, 1)]);
    }

    /// #543 — 1×1 틀 표가 안쪽 표로 올려질 때(자가진단표 꼴) 틀의 캡션도 함께 간다. 전에는 두 형식 모두 틀의 캡션이
    /// 알림 없이 빠졌다. 세 걸음이 같은 쪽 · 자리다.
    #[test]
    fn a_frame_tables_caption_goes_with_the_promoted_table() {
        let mut frame = Table {
            rows: 1,
            cols: 1,
            cells: vec![Cell {
                blocks: vec![Block::Table(n_row_table(3))],
                ..Default::default()
            }],
            col_widths: vec![1],
            ..Default::default()
        };
        frame = captioned(frame, TableCaptionPosition::Top);
        let doc = shape_doc(vec![Block::Table(frame), Block::Paragraph(para("끝"))]);
        let placed = place_doc(&doc, &ApproxFontMetrics);
        assert_eq!(caption_glyphs(&placed), 1, "틀의 캡션이 그려진다");
        let cap = placed.pages[0]
            .glyphs
            .iter()
            .find(|g| g.ch == '캡')
            .expect("캡션 글자");
        let table_top = placed.pages[0]
            .tables
            .iter()
            .filter(|t| t.ancestors.is_empty())
            .map(|t| t.y)
            .fold(f64::INFINITY, f64::min);
        assert!(
            cap.baseline < table_top,
            "위 캡션은 표 위: {} < {table_top}",
            cap.baseline
        );
        // 세 걸음이 같은 쪽 수(LOCKSTEP) — end_line_in_three_walks 가 단언한다.
        let [placed_end, naive_end, _] = end_line_in_three_walks(&doc);
        assert_eq!(placed_end.0, naive_end.0);
        assert!(
            (placed_end.1 - naive_end.1).abs() < 1e-6,
            "{placed_end:?} {naive_end:?}"
        );
    }

    /// #543 리뷰 — 틀 표와 올려진 안쪽 표가 둘 다 캡션을 가지면 안쪽 캡션만 그리고(틀 캡션이 덮지 않는다) 틀 캡션은
    /// `TableCaption` 으로 알린다. 한 단 · 두 단 같다.
    #[test]
    fn a_frame_caption_shadowed_by_the_inner_tables_is_reported() {
        for columns in [false, true] {
            let mut frame = Table {
                rows: 1,
                cols: 1,
                cells: vec![Cell {
                    blocks: vec![Block::Table(captioned(
                        n_row_table(3),
                        TableCaptionPosition::Top,
                    ))],
                    ..Default::default()
                }],
                col_widths: vec![1],
                ..Default::default()
            };
            frame.caption = Some(TableCaption {
                position: TableCaptionPosition::Top,
                blocks: vec![Block::Paragraph(para("틀"))],
                spacing: 850,
                ..Default::default()
            });
            let mut lead = para("앞");
            if columns {
                lead.column_layout_before = Some(two_columns());
            }
            let doc = shape_doc(vec![
                Block::Paragraph(lead),
                Block::Table(frame),
                Block::Paragraph(para("끝")),
            ]);
            let placed = place_doc(&doc, &ApproxFontMetrics);
            let glyphs = |ch| {
                placed
                    .pages
                    .iter()
                    .flat_map(|pg| &pg.glyphs)
                    .filter(|g| g.ch == ch)
                    .count()
            };
            assert_eq!(glyphs('캡'), 1, "단 {columns}: 안쪽 캡션을 그린다");
            assert_eq!(glyphs('틀'), 0, "단 {columns}: 틀 캡션은 그리지 않는다");
            assert_eq!(
                caption_reports(&placed),
                vec![(0, 1)],
                "단 {columns}: 틀 캡션을 알린다"
            );
        }
    }

    /// #543 리뷰 — 두 단에서도 옆(왼 · 오른) 캡션은 알린다(한 단 시험의 다단 짝).
    #[test]
    fn side_captions_are_reported_in_columns_too() {
        for position in [TableCaptionPosition::Left, TableCaptionPosition::Right] {
            let mut lead = para("앞");
            lead.column_layout_before = Some(two_columns());
            let doc = shape_doc(vec![
                Block::Paragraph(lead),
                Block::Table(captioned(fixed_height_table(1, 3_000, false), position)),
                Block::Paragraph(para("끝")),
            ]);
            let placed = place_doc(&doc, &ApproxFontMetrics);
            assert_eq!(caption_reports(&placed), vec![(0, 1)], "{position:?}");
            assert_eq!(caption_glyphs(&placed), 0, "{position:?}");
        }
    }

    /// #564 수용 기준 2 — 왼 · 오른 여백 · 들여쓰기 · 내어쓰기 문단에 본문보다 넓은 것까지 글자처럼 취급 상자 도형이
    /// 앞 · 뒤에 붙어도 NaiveLayout 과 다른 걸음의 줄 수 · 쪽 수가 같다(리뷰 탐침 퍼징의 꼴 — main 은 363건이 갈렸다).
    /// 한 단 · 두 단, 쪽 높이 둘.
    #[test]
    fn indented_paragraphs_with_wide_inline_shapes_agree_in_every_walk() {
        use crate::LayoutEngine;
        let shape = |width: i32| ShapeRef {
            kind: ShapeKind::Rect,
            width,
            height: 2_000,
            treat_as_char: true,
            ..Default::default()
        };
        for columns in [false, true] {
            for height in [15_000, 40_000] {
                let mut blocks = Vec::new();
                let mut shapes = Vec::new();
                for (i, (left, right, indent)) in [
                    (0, 0, -6_000),
                    (9_000, 3_000, 4_000),
                    (15_000, 10_000, -3_000),
                    (3_000, 0, 6_000),
                ]
                .into_iter()
                .enumerate()
                {
                    for (j, width) in [5_000, 30_000, 70_000].into_iter().enumerate() {
                        let mut p = para(&"가".repeat(60 + 17 * j));
                        p.para_shape = 1 + i;
                        let at = if (i + j) % 2 == 0 { 0 } else { 1 };
                        p.runs[0].content.insert(at, Inline::Shape(shape(width)));
                        if blocks.is_empty() && columns {
                            p.column_layout_before = Some(two_columns());
                        }
                        blocks.push(Block::Paragraph(p));
                    }
                    shapes.push((left, right, indent));
                }
                let mut doc = shape_doc(blocks);
                doc.sections[0].page.height = height;
                for (left, right, indent) in shapes {
                    let mut ps = doc.para_shapes[0].clone();
                    ps.left_margin = left;
                    ps.right_margin = right;
                    ps.indent = indent;
                    doc.para_shapes.push(ps);
                }
                let case = format!("두 단 {columns} · 쪽 높이 {height}");
                let placed = place_doc(&doc, &ApproxFontMetrics);
                let naive = crate::NaiveLayout.layout(&doc, &ApproxFontMetrics).unwrap();
                assert_eq!(naive.pages.len(), placed.pages.len(), "{case}: LOCKSTEP");
                if let Some(walked) = block_line_pages(&doc, &ApproxFontMetrics) {
                    let naive_lines: usize = naive.pages.iter().map(|p| p.lines.len()).sum();
                    let walked_lines: usize = walked[0].iter().map(Vec::len).sum();
                    assert_eq!(naive_lines, walked_lines, "{case}: 줄 수");
                }
            }
        }
    }

    /// #564 리뷰 — 여백 문단의 줄 수 기대값: 본문 60,000 에서 왼 9,000 · 오른 3,000 을 뺀 48,000 이 줄 폭이라 「가」
    /// 200자(글자 1,000)는 48자씩 다섯 줄이다. 오른 여백을 빼지 않으면 넉 줄(세 걸음이 같이 틀려 LOCKSTEP 으로는 못 잡는다).
    #[test]
    fn a_margin_paragraph_wraps_at_body_width_minus_both_margins() {
        use crate::LayoutEngine;
        let mut p = para(&"가".repeat(200));
        p.para_shape = 1;
        let mut doc = shape_doc(vec![Block::Paragraph(p)]);
        let mut ps = doc.para_shapes[0].clone();
        ps.left_margin = 9_000;
        ps.right_margin = 3_000;
        doc.para_shapes.push(ps);
        let naive = crate::NaiveLayout.layout(&doc, &ApproxFontMetrics).unwrap();
        assert_eq!(naive.pages[0].lines.len(), 5);
        let walked = block_line_pages(&doc, &ApproxFontMetrics).unwrap();
        assert_eq!(walked[0][0].len(), 5);
    }

    /// #537 PR-1 리뷰 — 구역 시작 판정의 두 꼴: 「앞에 놓은 블록이 있는 구역 → 빈 구역 → 내용 있는 구역」과 「표만 있는
    /// 구역」. 어느 쪽이든 다음 구역은 앞 구역 뒤 새 쪽에서 시작하고, 세 걸음(place_doc · NaiveLayout · block_pages)이 같다.
    /// 빈 구역이 「앞에 놓은 것」을 잊게 하거나(`started =`) 문단만 「놓은 것」으로 세면 갈린다. 한 단 · 두 단.
    #[test]
    fn section_starts_agree_after_an_empty_or_a_table_only_section() {
        use crate::LayoutEngine;
        for columns in [false, true] {
            for (name, middle) in [
                ("빈 구역", vec![]),
                (
                    "표만 있는 구역",
                    vec![Block::Table(fixed_height_table(2, 3_000, false))],
                ),
            ] {
                let mut lead = para("앞");
                if columns {
                    lead.column_layout_before = Some(two_columns());
                }
                let mut doc = shape_doc(vec![Block::Paragraph(lead)]);
                let mut mid = doc.sections[0].clone();
                mid.blocks = middle;
                let mut last = doc.sections[0].clone();
                last.blocks = vec![Block::Paragraph(para("끝"))];
                doc.sections.push(mid);
                doc.sections.push(last);
                let case = format!("{name} · 두 단 {columns}");
                let placed = place_doc(&doc, &ApproxFontMetrics);
                let naive = crate::NaiveLayout.layout(&doc, &ApproxFontMetrics).unwrap();
                let walked = block_pages(&doc, &ApproxFontMetrics);
                let end_page = placed
                    .pages
                    .iter()
                    .position(|pg| pg.glyphs.iter().any(|g| g.ch == '끝'))
                    .expect("끝 문단");
                assert!(end_page >= 1, "{case}: 끝 구역은 앞 구역 뒤 새 쪽");
                assert_eq!(naive.pages.len(), placed.pages.len(), "{case}: LOCKSTEP");
                assert_eq!(walked[2][0], end_page, "{case}: block_pages");
            }
            // 표만 있는 첫 구역 — 표도 「놓은 블록」이다.
            let mut last = para("끝");
            if columns {
                last.column_layout_before = Some(two_columns());
            }
            let mut doc = shape_doc(vec![Block::Table(fixed_height_table(2, 3_000, false))]);
            let mut next = doc.sections[0].clone();
            next.blocks = vec![Block::Paragraph(last)];
            doc.sections.push(next);
            let case = format!("표만 있는 첫 구역 · 두 단 {columns}");
            let placed = place_doc(&doc, &ApproxFontMetrics);
            let naive = crate::NaiveLayout.layout(&doc, &ApproxFontMetrics).unwrap();
            let walked = block_pages(&doc, &ApproxFontMetrics);
            let end_page = placed
                .pages
                .iter()
                .position(|pg| pg.glyphs.iter().any(|g| g.ch == '끝'))
                .expect("끝 문단");
            assert_eq!(end_page, 1, "{case}: 끝 구역은 새 쪽");
            assert_eq!(naive.pages.len(), placed.pages.len(), "{case}: LOCKSTEP");
            assert_eq!(walked[1][0], end_page, "{case}: block_pages");
        }
    }

    /// #537 / #613 — 저장 줄 범위가 있는 고정 높이 행(`.hwp`)은 칸이 더 필요할 때만 키운다. 고치지 않은 칸은 한글이
    /// 저장한 그 칸 줄의 길이 + 칸 위 · 아래 여백(저장 줄이 칸보다 길면 한글은 행을 키워 다 그린다), 편집한 칸 · 열 너비를
    /// 고친 표는 조판 내용으로 판단한다. 저장 줄이 없고 행 높이를 편집하지 않은 표(`noAdjust="1"`)는 선언 높이를 바닥값으로
    /// 써서 내용만큼 자란다(#613). 세 걸음이 같은 높이를 쓴다.
    #[test]
    fn a_fixed_row_grows_to_what_its_cells_need() {
        let row_h = |t: &Table| {
            let doc = shape_doc(vec![Block::Table(t.clone()), Block::Paragraph(para("끝"))]);
            let placed = place_doc(&doc, &ApproxFontMetrics);
            let [placed_end, naive_end, _] = end_line_in_three_walks(&doc);
            assert_eq!(placed_end.0, naive_end.0, "LOCKSTEP");
            placed.pages[0].tables[0].h
        };
        let mut t = fixed_height_table(1, 1_000, false);
        t.padding = Some([0, 0, 141, 141]);
        assert_eq!(
            row_h(&t),
            1_000.0,
            "#613: 저장 줄 없음 · 미편집 → 선언 높이가 바닥값 — 글 한 줄(1,000)은 들어가고 모자란 것은 여백뿐이라 그대로"
        );
        let mut tall = t.clone();
        tall.cells[0].blocks = vec![Block::Paragraph(para(&["가"; 4].join("\n")))];
        assert!(
            row_h(&tall) > 1_000.0,
            "#613: 저장 줄 없음 · 미편집 · 글 넉 줄 → 그리는 줄이 칸 밖으로 밀리므로 내용만큼 자란다"
        );
        t.cells[0].stored_line_extent = Some(700);
        assert_eq!(row_h(&t), 1_000.0, "저장 줄 + 여백(982)이 들어감 → 정확값");
        t.cells[0].stored_line_extent = Some(1_800);
        assert_eq!(row_h(&t), 2_082.0, "저장 줄 + 여백 1,800 + 282 → 그만큼");
        t.cells[0].padding = Some([0, 0, 212, 212]);
        assert_eq!(
            row_h(&t),
            2_224.0,
            "칸 자신의 여백이 표 여백보다 먼저(#247 사례 1,800 + 424)"
        );
        // 편집한 칸은 저장 줄이 낡았다 — 조판 내용(글 넉 줄)으로.
        let mut edited = fixed_height_table(1, 1_000, false);
        edited.cells[0].blocks = vec![Block::Paragraph(para(&["가"; 4].join("\n")))];
        edited.cells[0].stored_line_extent = Some(1_000);
        let before = row_h(&edited);
        edited.cells[0].dirty.mark();
        let grown = row_h(&edited);
        assert!(
            grown > before && grown > 4_000.0,
            "편집한 칸은 내용만큼: {before} → {grown}"
        );
        // 칸 안 문단만 고친 경우(서식 편집은 칸이 아니라 문단에 표시한다)도 칸의 저장 줄이 낡았다.
        let mut para_edited = fixed_height_table(1, 1_000, false);
        para_edited.cells[0].blocks = vec![Block::Paragraph(para(&["가"; 4].join("\n")))];
        para_edited.cells[0].stored_line_extent = Some(1_000);
        if let Block::Paragraph(p) = &mut para_edited.cells[0].blocks[0] {
            p.dirty.mark();
        }
        assert!(
            row_h(&para_edited) > 4_000.0,
            "칸 안 문단을 고친 칸도 내용만큼"
        );
        // 열 너비를 고친 표는 모든 칸의 저장 줄이 낡았다(줄은 열 너비에서 나뉜다).
        let mut regeom = fixed_height_table(1, 1_000, false);
        regeom.cells[0].blocks = vec![Block::Paragraph(para(&["가"; 4].join("\n")))];
        regeom.geometry_edited = true;
        assert_eq!(
            row_h(&regeom),
            1_000.0,
            "행 높이 편집(geometry_edited 만)은 저장 줄을 낡게 하지 않는다"
        );
        regeom.col_widths_edited = true;
        assert!(row_h(&regeom) > 4_000.0, "열 너비를 고친 표는 내용만큼");
    }

    /// #537 — 글자처럼 취급 표는 저장 줄로 키운 합이 한글이 저장한 표 개체 높이를 넘지 않는다(개체 높이 ≥ 저장 행 합일 때).
    /// 키운 양은 행마다 그 비율로 줄인다(⚠️ 가정 — 파일에는 표 전체 높이만 있다). 개체 높이가 저장 행 합보다 작거나 내용으로
    /// 정하는 행(높이 0)이 있으면 상한을 쓰지 않는다. 편집한 칸의 조판 내용은 상한 위에 얹고, 다른 행은 그대로다.
    #[test]
    fn a_grown_fixed_table_stops_at_hanguls_object_height() {
        let rows_of = |t: &Table| {
            let doc = shape_doc(vec![Block::Table(t.clone())]);
            crate::table_row_heights(t, 60_000.0, &doc, &ApproxFontMetrics)
        };
        let mut t = fixed_height_table(2, 1_000, false);
        t.padding = Some([0, 0, 0, 0]);
        t.cells[0].stored_line_extent = Some(3_000); // +2,000
        t.cells[1].stored_line_extent = Some(2_000); // +1,000
        assert_eq!(rows_of(&t), vec![3_000.0, 2_000.0], "상한 없음");
        t.stored_object_height = Some(3_500); // 저장 2,000 + 키움 1,500 까지
        assert_eq!(
            rows_of(&t),
            vec![2_000.0, 1_500.0],
            "키운 양 3,000 중 1,500 — 비율대로"
        );
        t.stored_object_height = Some(1_800); // 저장 행 합보다 작음 → 상한으로 쓰지 않는다
        assert_eq!(rows_of(&t), vec![3_000.0, 2_000.0]);
        t.stored_object_height = Some(2_000); // 저장 행 합과 같음 → 한글은 키우지 않았다
        assert_eq!(rows_of(&t), vec![1_000.0, 1_000.0]);
        // 칸 하나를 고치면 그 칸만 조판 내용으로 — 다른 행의 상한은 그대로다.
        let mut edited = t.clone();
        edited.stored_object_height = Some(3_500); // 고치기 전: [2,000, 1,500]
        edited.cells[0].blocks = vec![Block::Paragraph(para(&["가"; 4].join("\n")))];
        edited.cells[0].dirty.mark();
        let rows = rows_of(&edited);
        assert!(rows[0] > 4_000.0, "고친 칸은 내용만큼: {rows:?}");
        assert_eq!(
            rows[1], 1_500.0,
            "다른 행은 고치기 전 그대로(상한 몫은 저장한 그대로의 표로 정한다)"
        );
        // 행 높이 편집(geometry_edited)은 상한을 끄지 않는다.
        let mut row_edit = t.clone();
        row_edit.geometry_edited = true;
        assert_eq!(rows_of(&row_edit), vec![1_000.0, 1_000.0]);
        // 내용으로 정하는 행(높이 0)이 있는 표는 상한을 쓰지 않는다(쓰개가 그 행을 잴 수 없어 두 걸음이 갈린다).
        let mut zero = fixed_height_table(3, 1_000, false);
        zero.padding = Some([0, 0, 0, 0]);
        zero.row_heights[2] = 0;
        zero.cells[0].stored_line_extent = Some(30_000);
        zero.stored_object_height = Some(5_000); // 저장 합(2,000 + 내용 행)보다 크고 키운 합보다 작다
        assert_eq!(rows_of(&zero)[0], 30_000.0, "높이 0 행이 있으면 상한 없음");
        zero.row_heights[2] = 1_000;
        assert!(rows_of(&zero)[0] < 30_000.0, "모든 행이 저장 높이면 상한");
    }

    /// #537 — 여러 행을 덮는 칸의 저장 줄이 덮는 행들의 합보다 길면 모자란 만큼만 마지막 행에 더한다.
    #[test]
    fn a_row_spanning_cells_stored_lines_extend_its_last_row() {
        let mut t = fixed_height_table(2, 1_000, false);
        t.padding = Some([0, 0, 0, 0]);
        t.cells[0].row_span = 2;
        t.cells[1].active = false;
        t.cells[0].stored_line_extent = Some(3_000);
        let doc = shape_doc(vec![Block::Table(t), Block::Paragraph(para("끝"))]);
        let rows = crate::table_row_heights(
            match &doc.sections[0].blocks[0] {
                Block::Table(t) => t,
                Block::Paragraph(_) => unreachable!(),
            },
            60_000.0,
            &doc,
            &ApproxFontMetrics,
        );
        assert_eq!(rows, vec![1_000.0, 2_000.0]);
    }

    /// #541 — 「빈 줄 감추기」가 켜진 구역: 쪽 끝에 안 들어가는 빈 문단은 그 쪽에 높이 0 으로 남는다(쪽당 둘, 공백만
    /// 있는 문단 포함) · 셋째는 다음 쪽 · 감춘 수는 쪽마다 다시 센다. 꺼진 구역은 지금처럼 다음 쪽(이슈 302). 세 걸음이
    /// 같은 쪽에 놓는다(LOCKSTEP).
    #[test]
    fn hidden_empty_lines_stay_at_the_page_bottom_two_per_page() {
        use crate::LayoutEngine;
        // 본문 높이를 줄 진행(1,600)의 배수에서 비켜, 첫 쪽 마지막 글 줄 뒤에 자리가 조금 남게 한다(쪽이 꼭 차면
        // 이미 넘친 쪽에 온 빈 줄을 흡수하는 이슈 302 규칙이 먼저 걸린다).
        let doc_of = |blocks: Vec<Block>| {
            let mut doc = shape_doc(blocks);
            doc.sections[0].page.height = 79_200;
            doc
        };
        // 첫 쪽에 들어가는 글 문단 수(k) — 다음 문단은 줄 하나도 안 들어간다(빈 문단도 같은 줄 높이).
        let k = {
            let doc = doc_of(
                (0..400)
                    .map(|i| Block::Paragraph(para(&format!("줄 {i}"))))
                    .collect(),
            );
            let walked = block_pages(&doc, &ApproxFontMetrics);
            walked[0]
                .iter()
                .position(|&pg| pg == 1)
                .expect("a second page")
        };
        let text = |n: usize| -> Vec<Block> {
            (0..n)
                .map(|i| Block::Paragraph(para(&format!("줄 {i}"))))
                .collect()
        };
        let empty = |s: &str| Block::Paragraph(para(s));
        let pages_of = |blocks: Vec<Block>, hide: bool| {
            let mut doc = doc_of(blocks);
            doc.sections[0].page.hide_first_empty_line = hide;
            let placed = place_doc(&doc, &ApproxFontMetrics);
            let naive = crate::NaiveLayout.layout(&doc, &ApproxFontMetrics).unwrap();
            let walked = block_pages(&doc, &ApproxFontMetrics);
            assert_eq!(
                placed.pages.len(),
                naive.pages.len(),
                "hide {hide}: LOCKSTEP"
            );
            assert_eq!(
                walked[0].last().copied(),
                Some(placed.pages.len() - 1),
                "hide {hide}: block_pages"
            );
            walked[0].clone()
        };
        // 글 k 개 + 빈 문단 넷(하나는 공백만) + 끝. 빈 줄이 글 줄보다 낮으면 첫 쪽 남은 자리에 몇 개(fit)는 그냥
        // 들어간다 — 꺼진 구역에서 센다.
        let mut blocks = text(k);
        blocks.extend([empty(""), empty("  "), empty(""), empty(""), empty("끝")]);
        let off = pages_of(blocks.clone(), false);
        let fit = off[k..k + 4].iter().filter(|&&pg| pg == 0).count();
        assert_eq!(fit, 0, "남은 자리에는 빈 줄도 안 들어간다: {off:?}");
        assert!(
            off[k + fit..].iter().all(|&pg| pg == 1),
            "꺼진 구역은 안 들어가는 빈 줄을 넘김"
        );
        let on = pages_of(blocks, true);
        let mut want = vec![0; fit + 2];
        want.resize(5, 1);
        assert_eq!(
            on[k..],
            want,
            "안 들어가는 빈 줄 둘은 첫 쪽에 남고 그다음부터 다음 쪽"
        );
        // 감춘 수는 쪽마다: 글 k · 빈 (fit+2) · 글 k · 빈 (fit+2) · 끝 → 빈 문단은 하나도 넘어가지 않는다.
        let n = fit + 2;
        let mut blocks = text(k);
        blocks.extend((0..n).map(|_| empty("")));
        blocks.extend(text(k));
        blocks.extend((0..n).map(|_| empty("")));
        blocks.push(empty("끝"));
        let on = pages_of(blocks, true);
        assert!(on[k..k + n].iter().all(|&pg| pg == 0), "{on:?}");
        assert_eq!(on[k + n], 1, "다음 글은 다음 쪽 맨 위부터");
        assert!(
            on[2 * k + n..2 * k + 2 * n].iter().all(|&pg| pg == 1),
            "{on:?}"
        );
        assert_eq!(on[2 * k + 2 * n], 2);
        // 글이 있는 문단은 감추지 않는다.
        let mut blocks = text(k);
        blocks.push(empty("글"));
        assert_eq!(pages_of(blocks, true)[k], 1);
    }

    /// #541 — 감춘 빈 문단은 위 · 아래 간격까지 되돌린다: 쪽 끝에 감춘 둘이 같은 세로 자리에 겹친다(한글의 저장 줄도
    /// 같은 `vertpos`). 다단 구역은 감추지 않는다(켜져 있어도 꺼진 구역과 같은 쪽).
    #[test]
    fn hidden_empty_lines_overlap_and_multi_column_sections_do_not_hide() {
        use crate::LayoutEngine;
        let doc_of = |blocks: Vec<Block>, columns: u8| {
            let mut doc = shape_doc(blocks);
            doc.sections[0].page.height = 79_200;
            doc.sections[0].page.columns = columns;
            doc.sections[0].page.hide_first_empty_line = true;
            let spaced = ParaShape {
                space_before: 2_000,
                space_after: 2_000,
                ..doc.para_shapes[0].clone()
            };
            doc.para_shapes.push(spaced);
            doc
        };
        let text = |n: usize| -> Vec<Block> {
            (0..n)
                .map(|i| Block::Paragraph(para(&format!("줄 {i}"))))
                .collect()
        };
        let k = block_pages(&doc_of(text(400), 1), &ApproxFontMetrics)[0]
            .iter()
            .position(|&pg| pg == 1)
            .expect("a second page");
        let spaced_empty = || {
            Block::Paragraph(Paragraph {
                para_shape: 1,
                ..para("")
            })
        };
        let mut blocks = text(k);
        blocks.extend([spaced_empty(), spaced_empty(), Block::Paragraph(para("끝"))]);
        let doc = doc_of(blocks, 1);
        assert_eq!(
            block_pages(&doc, &ApproxFontMetrics)[0][k..],
            [0, 0, 1],
            "간격이 있어도 둘은 첫 쪽에 남는다"
        );
        let naive = crate::NaiveLayout.layout(&doc, &ApproxFontMetrics).unwrap();
        let tail: Vec<_> = naive.pages[0]
            .lines
            .iter()
            .rev()
            .take(2)
            .map(|l| l.vert_pos)
            .collect();
        assert_eq!(tail[0], tail[1], "NaiveLayout: 감춘 둘이 같은 자리");
        let placed = place_doc(&doc, &ApproxFontMetrics);
        assert_eq!(placed.pages.len(), naive.pages.len(), "LOCKSTEP");
        let band_y = |b: usize| {
            placed.pages[0]
                .blocks
                .iter()
                .find(|band| band.block == b)
                .map(|band| band.y)
        };
        assert!(band_y(k).is_some(), "감춘 문단도 첫 쪽에 자리가 있다");
        assert_eq!(band_y(k), band_y(k + 1), "place_doc: 감춘 둘이 같은 자리");

        // 다단 구역: 켜져 있어도 감추지 않는다(세 걸음 모두 꺼진 구역과 같은 쪽).
        let mut blocks = text(2 * k + 1);
        blocks.extend([spaced_empty(), spaced_empty(), spaced_empty()]);
        blocks.push(Block::Paragraph(para("끝")));
        let on = doc_of(blocks.clone(), 2);
        let mut off = doc_of(blocks, 2);
        off.sections[0].page.hide_first_empty_line = false;
        for doc in [&on, &off] {
            assert_eq!(
                place_doc(doc, &ApproxFontMetrics).pages.len(),
                crate::NaiveLayout
                    .layout(doc, &ApproxFontMetrics)
                    .unwrap()
                    .pages
                    .len(),
                "다단 LOCKSTEP"
            );
        }
        assert_eq!(
            block_pages(&on, &ApproxFontMetrics),
            block_pages(&off, &ApproxFontMetrics),
            "다단 구역은 감추지 않음"
        );
    }

    /// #541 — 감춘 빈 문단의 위 간격까지 되돌리므로, 그 뒤의 낮은 줄은 감추기 전 자리에 들어간다. 세 걸음이 모두 그렇다
    /// (한 걸음만 되돌리지 않으면 그 걸음만 낮은 줄을 다음 쪽으로 넘긴다 — LOCKSTEP 갈림).
    #[test]
    fn a_short_line_after_a_hidden_empty_line_fits_where_it_would_have() {
        use crate::LayoutEngine;
        let doc_of = |blocks: Vec<Block>, hide: bool| {
            let mut doc = shape_doc(blocks);
            doc.sections[0].page.height = 79_200;
            doc.sections[0].page.hide_first_empty_line = hide;
            doc.para_shapes.push(ParaShape {
                space_before: 2_000,
                ..doc.para_shapes[0].clone()
            });
            doc.char_shapes.push(CharShape {
                height: 500,
                ..Default::default()
            });
            doc
        };
        let text = |n: usize| -> Vec<Block> {
            (0..n)
                .map(|i| Block::Paragraph(para(&format!("줄 {i}"))))
                .collect()
        };
        let k = block_pages(&doc_of(text(400), false), &ApproxFontMetrics)[0]
            .iter()
            .position(|&pg| pg == 1)
            .expect("a second page");
        let short = || {
            let mut p = para("작은 글");
            p.runs[0].char_shape = 1;
            Block::Paragraph(p)
        };
        let spaced_empty = || {
            Block::Paragraph(Paragraph {
                para_shape: 1,
                ..para("")
            })
        };
        let walks = |doc: &SemanticDoc| {
            let placed = place_doc(doc, &ApproxFontMetrics).pages.len();
            let naive = crate::NaiveLayout
                .layout(doc, &ApproxFontMetrics)
                .unwrap()
                .pages
                .len();
            let walked = block_pages(doc, &ApproxFontMetrics)[0].clone();
            (placed, naive, walked)
        };
        // 대조: 글 k 줄 뒤의 남은 자리에 낮은 줄 하나는 들어간다.
        let mut blocks = text(k);
        blocks.push(short());
        let (placed, naive, walked) = walks(&doc_of(blocks, true));
        assert_eq!(
            (placed, naive, walked[k]),
            (1, 1, 0),
            "낮은 줄은 첫 쪽에 들어간다"
        );
        // 그 사이에 위 간격이 있는 빈 문단: 감추면 위 간격까지 되돌려 낮은 줄이 그대로 첫 쪽에.
        let mut blocks = text(k);
        blocks.extend([spaced_empty(), short()]);
        let (placed, naive, walked) = walks(&doc_of(blocks.clone(), true));
        assert_eq!(walked[k..], [0, 0], "감춘 빈 줄 뒤 낮은 줄도 첫 쪽");
        assert_eq!((placed, naive), (1, 1), "세 걸음 같은 쪽 수");
        // 꺼진 구역: 위 간격으로 이미 넘친 자리의 빈 줄은 그 쪽이 흡수하고(이슈 302) 진행은 쌓여, 낮은 줄은 다음 쪽.
        let (placed, naive, walked) = walks(&doc_of(blocks, false));
        assert_eq!(walked[k..], [0, 1]);
        assert_eq!((placed, naive), (2, 2));
    }

    /// #541 — 줄은 남은 자리에 들어가는데 문단 위 간격 때문에만 넘치는 빈 문단도 감춘다. 위 간격까지 되돌리므로 그 뒤
    /// 간격 없는 글 문단은 그 쪽에 들어간다 — 세 걸음이 같은 쪽(한 걸음만 되돌리지 않으면 그 걸음만 다음 쪽 · LOCKSTEP 갈림).
    /// ⚠️ 이 경우 한글도 뒤 글을 앞 쪽에 넣는지는 저장 줄 표본이 없어 확인하지 못했다(rhwp 조판도 같은 꼴).
    #[test]
    fn an_empty_line_hidden_only_by_its_space_before_lets_the_next_text_fit() {
        use crate::LayoutEngine;
        let doc_of = |blocks: Vec<Block>, hide: bool| {
            let mut doc = shape_doc(blocks);
            doc.sections[0].page.height = 79_200;
            doc.sections[0].page.hide_first_empty_line = hide;
            doc.para_shapes.push(ParaShape {
                space_before: 4_000,
                ..doc.para_shapes[0].clone()
            });
            doc
        };
        let text = |n: usize| -> Vec<Block> {
            (0..n)
                .map(|i| Block::Paragraph(para(&format!("줄 {i}"))))
                .collect()
        };
        let k = block_pages(&doc_of(text(400), false), &ApproxFontMetrics)[0]
            .iter()
            .position(|&pg| pg == 1)
            .expect("a second page");
        let walks = |doc: &SemanticDoc| {
            let placed = place_doc(doc, &ApproxFontMetrics).pages.len();
            let naive = crate::NaiveLayout
                .layout(doc, &ApproxFontMetrics)
                .unwrap()
                .pages
                .len();
            (
                placed,
                naive,
                block_pages(doc, &ApproxFontMetrics)[0].clone(),
            )
        };
        // 글 (k−1) 줄 + 위 간격 4,000 인 빈 문단 + 「끝」. 빈 줄 자체는 남은 자리(줄 하나 반쯤)에 들어가지만 위 간격을 더하면
        // 넘친다.
        let mut blocks = text(k - 1);
        blocks.extend([
            Block::Paragraph(Paragraph {
                para_shape: 1,
                ..para("")
            }),
            Block::Paragraph(para("끝")),
        ]);
        let (placed, naive, walked) = walks(&doc_of(blocks.clone(), true));
        assert_eq!(walked[k - 1..], [0, 0], "감춘 빈 줄 뒤 「끝」도 첫 쪽");
        assert_eq!((placed, naive), (1, 1), "세 걸음 같은 쪽 수");
        // 꺼진 구역: 이미 넘친 자리의 빈 줄은 그 쪽이 흡수하고(이슈 302) 진행이 쌓여 「끝」은 다음 쪽.
        let (placed, naive, walked) = walks(&doc_of(blocks, false));
        assert_eq!(walked[k - 1..], [0, 1]);
        assert_eq!((placed, naive), (2, 2));
    }

    /// #537 — 병합 칸이 덮는 행 가운데 하나라도 내용으로 정하는 행(높이 0)이면 그 칸의 저장 줄로 키우지 않는다(그 행은
    /// 이미 내용 높이를 받는다).
    #[test]
    fn a_span_over_a_content_sized_row_does_not_grow() {
        let mut t = fixed_height_table(2, 1_000, false);
        t.padding = Some([0, 0, 0, 0]);
        t.row_heights[1] = 0;
        t.cells[0].row_span = 2;
        t.cells[1].active = false;
        t.cells[0].stored_line_extent = Some(30_000);
        let doc = shape_doc(vec![Block::Table(t.clone())]);
        let rows = crate::table_row_heights(&t, 60_000.0, &doc, &ApproxFontMetrics);
        assert!(rows.iter().sum::<f64>() < 30_000.0, "{rows:?}");
    }

    /// #537 PR-1 — 왼 · 오른 여백이 있는 문단은 세 걸음 모두 여백을 뺀 폭에서 줄을 나눈다. NaiveLayout 만 본문 폭 그대로
    /// 나눠 줄이 적게 나왔고(공개 k-water-rfp 의 한 문단 4줄 · 다른 두 걸음 5줄), 쪽 시작이 벌어지다 큰 표 하나에 쪽 수까지
    /// 갈렸다. 한 단 · 두 단.
    #[test]
    fn a_margin_paragraph_breaks_at_the_same_width_in_every_walk() {
        use crate::LayoutEngine;
        for columns in [false, true] {
            let mut blocks = Vec::new();
            for i in 0..10 {
                let mut p = para(&"가".repeat(200));
                p.para_shape = 1;
                if i == 0 && columns {
                    p.column_layout_before = Some(two_columns());
                }
                blocks.push(Block::Paragraph(p));
            }
            let mut doc = shape_doc(blocks);
            let mut margined = doc.para_shapes[0].clone();
            margined.left_margin = 9_000;
            margined.right_margin = 3_000;
            doc.para_shapes.push(margined);
            let placed = place_doc(&doc, &ApproxFontMetrics);
            let naive = crate::NaiveLayout.layout(&doc, &ApproxFontMetrics).unwrap();
            let naive_lines: usize = naive.pages.iter().map(|p| p.lines.len()).sum();
            let walked_lines: usize = block_line_pages(&doc, &ApproxFontMetrics)
                .map(|s| s[0].iter().map(Vec::len).sum())
                .unwrap_or(naive_lines);
            assert_eq!(naive_lines, walked_lines, "두 단 {columns}: 줄 수");
            assert_eq!(
                naive.pages.len(),
                placed.pages.len(),
                "두 단 {columns}: LOCKSTEP place_doc · NaiveLayout"
            );
        }
    }

    /// #537 PR-1 — 구역의 마지막 쪽에 표의 행만 있으면(앞 쪽에서 넘어온 행 · 쪽보다 큰 행) 다음 구역은 새 쪽에서
    /// 시작한다 — 세 걸음이 같다. NaiveLayout 은 「마지막 쪽에 줄이 있는가」로 구역 쪽을 넘겨, 줄 없이 행만 있는 쪽 뒤에서는
    /// 다음 구역을 같은 쪽에 이어 놓았다(place_doc · block_pages 는 「앞에 놓은 블록이 있는가」). 고정 행을 내용만큼
    /// 키우면(#537) 공개 문서 둘에서 드러났고, 고정 표가 아니어도 행 높이를 끌어 키우면(`row_heights` 바닥) 같다.
    #[test]
    fn a_section_whose_last_page_holds_only_table_rows_ends_there_in_every_walk() {
        use crate::LayoutEngine;
        for columns in [false, true] {
            for (name, heights, fixed) in [
                // 네 행 — 두 단에서도 마지막 쪽이 행만 남도록(한 단에 한 행씩).
                ("넘어온 고정 행", vec![50_000; 4], true),
                ("쪽보다 큰 고정 행", vec![90_000], true),
                ("끌어 키운 행(바닥)", vec![50_000; 4], false),
            ] {
                let mut table = n_row_table(heights.len());
                table.row_heights = heights.clone();
                table.fixed_row_heights = fixed;
                let mut lead = para("앞");
                if columns {
                    lead.column_layout_before = Some(two_columns());
                }
                let mut doc = shape_doc(vec![Block::Paragraph(lead), Block::Table(table)]);
                let mut next = doc.sections[0].clone();
                next.blocks = vec![Block::Paragraph(para("끝"))];
                doc.sections.push(next);
                let placed = place_doc(&doc, &ApproxFontMetrics);
                let naive = crate::NaiveLayout.layout(&doc, &ApproxFontMetrics).unwrap();
                let walked = block_pages(&doc, &ApproxFontMetrics);
                let end_page = placed
                    .pages
                    .iter()
                    .position(|pg| pg.glyphs.iter().any(|g| g.ch == '끝'))
                    .expect("끝 문단");
                let table_last = placed
                    .pages
                    .iter()
                    .rposition(|pg| pg.blocks.iter().any(|b| b.section == 0 && b.block == 1))
                    .expect("표");
                let case = format!("{name} · 두 단 {columns}");
                assert_eq!(end_page, table_last + 1, "{case}: 다음 구역은 새 쪽");
                assert_eq!(
                    naive.pages.len(),
                    placed.pages.len(),
                    "{case}: LOCKSTEP place_doc · NaiveLayout"
                );
                assert_eq!(walked[1][0], end_page, "{case}: block_pages");
            }
        }
    }

    /// #543 리뷰 — 여러 줄 캡션이 붙은 표를 쪽 끝 근처로 밀어 가며, place_doc ↔ block_pages 가 **표 블록 쪽**(아래 캡션은 표 뒤
    /// 「끝」 문단 쪽도)에서 같고 place_doc ↔ NaiveLayout 이 쪽 수에서 같은지 본다(성질 시험). 캡션 높이 규칙(마지막 줄 간격 빼기)을 한 걸음만
    /// 빠뜨리면 경계 근처에서 표 쪽이 갈린다. 위 · 아래 캡션, 한 단 · 두 단.
    #[test]
    fn three_walks_agree_on_a_multi_line_captioned_tables_page() {
        for position in [TableCaptionPosition::Top, TableCaptionPosition::Bottom] {
            for columns in [false, true] {
                let mut boundaries = 0;
                let mut last_page = None;
                for height in (14_000..=22_000).step_by(100) {
                    // 두 단은 앞 문단이 둘째 단까지 차야 표가 쪽 경계를 만난다.
                    let lines = if columns { 14 } else { 6 };
                    let mut lead = para(&vec!["나"; lines].join("\n"));
                    if columns {
                        lead.column_layout_before = Some(two_columns());
                    }
                    let mut table = fixed_height_table(1, 3_000, false);
                    table.caption = Some(TableCaption {
                        position,
                        blocks: vec![Block::Paragraph(para(&["캡"; 3].join("\n")))],
                        spacing: 850,
                        ..Default::default()
                    });
                    let mut doc = shape_doc(vec![
                        Block::Paragraph(lead),
                        Block::Table(table),
                        Block::Paragraph(para("끝")),
                    ]);
                    doc.sections[0].page.height = height;
                    let placed = place_doc(&doc, &ApproxFontMetrics);
                    let naive = crate::NaiveLayout.layout(&doc, &ApproxFontMetrics).unwrap();
                    assert_eq!(placed.pages.len(), naive.pages.len(), "LOCKSTEP {height}");
                    let placed_page = placed
                        .pages
                        .iter()
                        .position(|pg| {
                            pg.blocks
                                .iter()
                                .any(|b| b.block == 1 && b.kind == BlockKind::Table)
                        })
                        .expect("표 블록");
                    let end_page = placed
                        .pages
                        .iter()
                        .position(|pg| pg.glyphs.iter().any(|g| g.ch == '끝'))
                        .expect("끝 문단");
                    let walked = block_pages(&doc, &ApproxFontMetrics);
                    assert_eq!(
                        (walked[0][1], walked[0][2]),
                        (placed_page, end_page),
                        "{position:?} 단 {columns} 쪽 높이 {height}: block_pages ↔ place_doc (표 · 끝) 쪽"
                    );
                    let placed_page = (placed_page, end_page);
                    if last_page.is_some_and(|p| p != placed_page) {
                        boundaries += 1;
                    }
                    last_page = Some(placed_page);
                }
                assert!(
                    boundaries > 0,
                    "{position:?} 단 {columns}: 쪽 경계를 한 번은 지난다(헛돌지 않게)"
                );
            }
        }
    }

    /// #543 — 캡션 블록의 마지막 줄은 줄 간격을 쓰지 않는다(한글 저장 줄 30개): 위 캡션 한 줄(글자 1,000 · 160%)이면
    /// 표는 1,000 + 간격 850 아래에서 시작하고(1,600 + 850 이 아니다), 아래 캡션 뒤 문단도 같은 양만 밀린다. 세 걸음이
    /// 같다. 음수 줄 간격(80%)도 줄 높이 그대로 쓴다.
    #[test]
    fn a_caption_takes_its_line_heights_not_its_last_line_spacing() {
        for (pct, position) in [
            (160, TableCaptionPosition::Top),
            (160, TableCaptionPosition::Bottom),
            (80, TableCaptionPosition::Top),
        ] {
            let mut doc = shape_doc(vec![
                Block::Table(captioned(fixed_height_table(1, 3_000, false), position)),
                Block::Paragraph(para("끝")),
            ]);
            doc.para_shapes[0].line_spacing_value = pct;
            let placed = place_doc(&doc, &ApproxFontMetrics);
            let table_y = placed.pages[0].tables[0].y;
            let want_table_y = if position == TableCaptionPosition::Top {
                1_000.0 + 850.0
            } else {
                0.0
            };
            assert_eq!(table_y, want_table_y, "{pct}% {position:?} 표 위");
            // 「끝」: 표 3,000 + 캡션 줄 1,000 + 간격 850 = 4,850(줄 간격은 안 셈).
            let [placed_end, naive_end, _] = end_line_in_three_walks(&doc);
            assert_eq!(placed_end, (0, 4_850.0), "{pct}% {position:?}");
            assert_eq!(naive_end, (0, 4_850.0), "{pct}% {position:?}");
        }
    }

    /// #544 — 오프셋으로 옮겨 그린 떠 있는 표에서도 칸 캐럿은 그려진 칸 안에 있다.
    #[test]
    fn a_cell_caret_sits_inside_a_floating_table_drawn_at_its_offset() {
        let mut blocks = hosted(front_table(3_000, 400, 9_000), "", true, 1);
        blocks.push(Block::Paragraph(para("끝")));
        let doc = shape_doc(blocks);
        let placed = place_doc(&doc, &ApproxFontMetrics);
        let caret =
            cell_caret_rect(&doc, &placed, &ApproxFontMetrics, 0, 0, 0, 0, 0, 0).expect("칸 캐럿");
        assert_eq!(caret.page, 0);
        assert!(
            (9_000.0..=29_000.0).contains(&caret.x),
            "캐럿 x {} — 표 9,000 ~ 29,000",
            caret.x
        );
        assert!(
            (400.0..=3_400.0).contains(&caret.top),
            "캐럿 위 {} — 표 400 ~ 3,400",
            caret.top
        );
    }

    /// #544 성질 시험(고정 시드) — 떠 있는 표는 본문 글 자리를 바꾸지 않는다: 같은 문서에서 표 블록을 빼고
    /// 호스트를 보통 문단으로 둔 것과 본문 글자(쪽 · x · 기준선)가 모두 같다. 또 place_doc · NaiveLayout 쪽
    /// 수가 같고(LOCKSTEP), 표는 한 조각으로 블록 → 쪽 지도가 적은 쪽에 그려진다. 한 단 · 두 단, 두 블록
    /// 순서, 호스트 글 있음 · 없음.
    #[test]
    fn floating_tables_never_move_body_text_and_stay_in_lockstep() {
        use crate::LayoutEngine;
        let mut seed: u64 = 0x5eed_0544;
        let mut next = |n: u64| {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) % n
        };
        let (mut later_page, mut cases) = (0, 0);
        for case in 0..400 {
            let columns = next(2) == 1;
            let hwpx = next(2) == 1;
            let page_h = 20_000 + next(60_000) as i32;
            let lead = next(60) as usize;
            let host_text = [
                "",
                "",
                "가",
                "가가
가",
            ][next(4) as usize];
            let table = front_table(
                1_000 + next(60_000) as i32,
                next(20_000) as i32,
                next(20_000) as i32,
            );
            let tail = next(4) as usize;
            let build = |with_table: bool| {
                let mut blocks = Vec::new();
                if lead > 0 {
                    blocks.push(Block::Paragraph(para(&vec!["나"; lead].join("\n"))));
                }
                if with_table {
                    blocks.extend(hosted(table.clone(), host_text, hwpx, 1));
                } else {
                    blocks.push(Block::Paragraph(para(host_text)));
                }
                for _ in 0..tail {
                    blocks.push(Block::Paragraph(para("다다다\n다")));
                }
                if columns {
                    if let Block::Paragraph(first) = &mut blocks[0] {
                        first.column_layout_before = Some(two_columns());
                    }
                }
                let mut doc = shape_doc(blocks);
                doc.sections[0].page.height = page_h;
                doc
            };
            let (with, without) = (build(true), build(false));
            let ctx = format!(
                "case {case}: columns={columns} hwpx={hwpx} page_h={page_h} lead={lead} \
                 host={host_text:?} tail={tail}"
            );
            let placed = place_doc(&with, &ApproxFontMetrics);
            let naive = crate::NaiveLayout
                .layout(&with, &ApproxFontMetrics)
                .unwrap();
            assert_eq!(placed.pages.len(), naive.pages.len(), "{ctx}: LOCKSTEP");
            let text = |doc: &PlacedDoc| -> Vec<(usize, i64, i64, char)> {
                doc.pages
                    .iter()
                    .enumerate()
                    .flat_map(|(pi, pg)| {
                        pg.glyphs
                            .iter()
                            .filter(|g| g.ch != '표')
                            .map(move |g| (pi, g.x.round() as i64, g.baseline.round() as i64, g.ch))
                    })
                    .collect()
            };
            assert_eq!(
                text(&placed),
                text(&place_doc(&without, &ApproxFontMetrics)),
                "{ctx}: 본문 글자 자리"
            );
            let t_idx = with.sections[0]
                .blocks
                .iter()
                .position(|b| matches!(b, Block::Table(_)))
                .expect("표 블록");
            let drawn = table_on(&placed, t_idx);
            assert!(!drawn.is_empty(), "{ctx}: 그린 표");
            assert_eq!(
                drawn[0].0,
                block_pages(&with, &ApproxFontMetrics)[0][t_idx],
                "{ctx}: 블록 → 쪽 지도"
            );
            // 이어지는 조각은 바로 다음 쪽들의 본문 맨 위에 있다(쪽을 더하지 않는다).
            for (k, piece) in drawn.iter().enumerate().skip(1) {
                assert_eq!(piece.0, drawn[0].0 + k, "{ctx}: 다음 쪽");
                assert_eq!(piece.2, 0.0, "{ctx}: 본문 맨 위");
            }
            cases += 1;
            if drawn[0].0 > 0 {
                later_page += 1;
            }
        }
        assert_eq!(cases, 400);
        assert!(
            later_page > 100,
            "표가 둘째 쪽 뒤에 그려진 경우 {later_page}"
        );
    }

    /// #618 · #655 — 대체 글꼴에서 칸보다 넓은 글리프는
    /// `scale_x = (slot / real).max(0.70) × 장평`으로 압축한다. 한글(전각) · 등록 글꼴
    /// (`substituted: false`) · 칸보다 좁은 글리프에는 대체 글꼴 보정 없이 장평만 적용한다.
    /// 잉크를 측정할 수 없는 이 모형에서 음수 자간은 다음 글자의 위치에만 반영한다.
    #[test]
    fn glyph_scale_x_compresses_wide_substituted_glyphs_and_clamps_floor() {
        struct MockScaleFonts {
            report_drawn: bool,
        }
        impl FontMetricsProvider for MockScaleFonts {
            fn advance_width(&self, _font: &FontKey, ch: char, size_hwpunit: i32) -> f64 {
                let em = size_hwpunit.max(1) as f64;
                match ch {
                    ':' => em * 0.215,
                    '0' => em * 0.55,
                    'W' => em * 0.50,
                    'i' => em * 0.26,
                    _ if crate::is_full_width(ch) => em,
                    _ => em * 0.50,
                }
            }
            fn has_family(&self, family: &str) -> bool {
                family.eq_ignore_ascii_case("RegisteredFace")
            }
            fn drawn_advance(
                &self,
                _font: &FontKey,
                _drawn_font: Option<&str>,
                ch: char,
                size_hwpunit: i32,
            ) -> Option<f64> {
                if !self.report_drawn {
                    return None;
                }
                let em = size_hwpunit.max(1) as f64;
                let ratio = match ch {
                    ':' => 0.303,  // 0.215 / 0.303 ≈ 0.70957 (< 1.0, > 0.70)
                    '0' => 0.606,  // 0.550 / 0.606 ≈ 0.90759 (< 1.0)
                    'W' => 1.000,  // 0.500 / 1.000 = 0.500 (< 0.70 → floor 0.70)
                    'i' => 0.200,  // real < slot → never stretches (1.0)
                    '가' => 1.200, // full-width → never scales (1.0)
                    _ => 0.500,
                };
                Some(em * ratio)
            }
        }

        let with_drawn = MockScaleFonts { report_drawn: true };
        let without_drawn = MockScaleFonts {
            report_drawn: false,
        };

        // 1) 대체 글꼴(기본 CharShape): 장평 80%는 실제 윤곽에도 곱하고, 자간 -10%는 x에만 쓴다.
        let mut doc = doc_with(vec![Block::Paragraph(para("가:0Wi"))]);
        doc.char_shapes[0].ratio = PerScript::uniform(80);
        doc.char_shapes[0].spacing = PerScript::uniform(-10);

        let placed = place_doc(&doc, &with_drawn);
        let placed_unscaled = place_doc(&doc, &without_drawn);
        let glyphs = &placed.pages[0].glyphs;
        assert_eq!(glyphs.len(), 5);

        let scale_of = |ch: char| glyphs.iter().find(|g| g.ch == ch).unwrap().scale_x;
        assert_eq!(scale_of('가'), 0.8, "전각 한글 윤곽은 장평 80%");
        assert!(
            (glyphs[1].x - glyphs[0].x - glyphs[0].size * 0.72).abs() < 1e-9,
            "다음 글자 시작은 장평 80% × 자간 계수 90% = 0.72em: got {}",
            glyphs[1].x - glyphs[0].x
        );
        assert!(
            (scale_of(':') - (0.215 / 0.303) * 0.8).abs() < 1e-9,
            "쌍점은 slot/real × 장평: got {}",
            scale_of(':')
        );
        assert!(
            (scale_of('0') - (0.55 / 0.606) * 0.8).abs() < 1e-9,
            "숫자는 slot/real × 장평: got {}",
            scale_of('0')
        );
        assert!(
            (scale_of('W') - 0.70 * 0.8).abs() < 1e-9,
            "아주 넓은 글리프는 하한 0.70 × 장평: got {}",
            scale_of('W')
        );
        assert_eq!(scale_of('i'), 0.8, "real < slot 글리프는 장평만 적용한다");
        assert_eq!(
            placed.pages[0].glyph_scale_floor_hits, 1,
            "하한에 걸린 글자 수(W 1건)"
        );
        assert_eq!(placed.glyph_scale_floor_hits(), 1);

        // 캐럿/배치 x 불변: drawn_advance 유무와 무관하게 x · baseline 이 비트 동일.
        let xs: Vec<(char, f64, f64)> = glyphs.iter().map(|g| (g.ch, g.x, g.baseline)).collect();
        let xs_unscaled: Vec<(char, f64, f64)> = placed_unscaled.pages[0]
            .glyphs
            .iter()
            .map(|g| (g.ch, g.x, g.baseline))
            .collect();
        assert_eq!(xs, xs_unscaled, "PlacedGlyph.x 는 scale_x 와 무관");

        // 2) 등록 글꼴(has_family == true → substituted: false): 모두 1.0, floor hit 0.
        let mut reg_doc = doc_with(vec![Block::Paragraph(para(":0W"))]);
        reg_doc.char_shapes[0].font_family = Some("RegisteredFace".into());
        let reg_placed = place_doc(&reg_doc, &with_drawn);
        assert!(
            reg_placed.pages[0].glyphs.iter().all(|g| g.scale_x == 1.0),
            "등록 글꼴은 scale_x == 1.0 유지: {:?}",
            reg_placed.pages[0]
                .glyphs
                .iter()
                .map(|g| (g.ch, g.scale_x))
                .collect::<Vec<_>>()
        );
        assert_eq!(reg_placed.glyph_scale_floor_hits(), 0);
    }

    #[test]
    fn bracket_ink_pull_scales_its_boundary_with_ratio_and_stored_line_fit() {
        struct MockBracketInk;
        impl FontMetricsProvider for MockBracketInk {
            fn advance_width(&self, _font: &FontKey, _ch: char, _size_hwpunit: i32) -> f64 {
                500.0
            }

            fn drawn_ink_x(
                &self,
                _font: &FontKey,
                _drawn_font: Option<&str>,
                _ch: char,
                _size_hwpunit: i32,
            ) -> Option<(f64, f64)> {
                Some((300.0, 900.0))
            }
        }

        let mut glyph = GlyphInfo {
            ch: '【',
            size: 1_000.0,
            color: Color::default(),
            underline: false,
            strikeout: false,
            shade: None,
            bold: false,
            italic: false,
            font: None,
            metric_font: FontKey::default(),
            spacing: crate::GlyphSpacing::resolve(None, ScriptClass::Other),
            cluster: None,
        };
        assert_eq!(
            ink_pull_dx(&glyph, &MockBracketInk, 1.0),
            -300.0,
            "장평 100% · fit 1은 기존 잉크 당김 그대로"
        );

        glyph.spacing.ratio = 0.8;
        let compressed_pull = ink_pull_dx(&glyph, &MockBracketInk, 0.8);
        assert!(
            (compressed_pull + 192.0).abs() < 1e-9,
            "잉크 경계와 bbox 모두 장평 0.8 × fit 0.8로 축소: {compressed_pull}"
        );
    }

    #[cfg(feature = "shaper")]
    #[test]
    fn glyph_scale_x_real_font_scales_colon_and_digits_not_hangul_or_registered() {
        let fonts = crate::RealFontMetrics::new();
        assert!(fonts.is_real(), "번들 NanumGothic 이 로드돼야 한다");

        let doc = doc_with(vec![Block::Paragraph(para("한글 13:00~17:00(4h)"))]);
        let placed = place_doc(&doc, &fonts);
        let glyphs = &placed.pages[0].glyphs;
        for ch in ['한', '글'] {
            let g = glyphs.iter().find(|g| g.ch == ch).unwrap();
            assert_eq!(g.scale_x, 1.0, "한글 '{ch}' 는 1.0");
        }
        for ch in [':', '0', '1', '3'] {
            let g = glyphs.iter().find(|g| g.ch == ch).unwrap();
            assert!(
                g.scale_x < 1.0 && g.scale_x >= 0.70,
                "대체 글꼴 '{ch}' 은 [0.70, 1.0) 압축: got {}",
                g.scale_x
            );
        }

        // 캐럿/배치 x 불변: substituted:true 는 ApproxFontMetrics 와 같은 실측 표를 쓰므로 x 완전 일치.
        let approx_placed = place_doc(&doc, &ApproxFontMetrics);
        let real_xs: Vec<(char, f64)> = glyphs.iter().map(|g| (g.ch, g.x)).collect();
        let approx_xs: Vec<(char, f64)> = approx_placed.pages[0]
            .glyphs
            .iter()
            .map(|g| (g.ch, g.x))
            .collect();
        assert_eq!(real_xs, approx_xs, "scale_x 도입 뒤에도 PlacedGlyph.x 불변");

        // 명시 등록 글꼴(substituted: false)은 scale_x == 1.0 유지.
        let font_path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/fonts/NanumGothic-Regular.ttf"
        );
        let bytes = std::fs::read(font_path).expect("번들 NanumGothic 읽기");
        let reg_fonts = crate::RealFontMetrics::from_registry(&[("RegisteredNanum".into(), bytes)]);
        let mut reg_doc = doc_with(vec![Block::Paragraph(para("13:00"))]);
        reg_doc.char_shapes[0].font_family = Some("RegisteredNanum".into());
        let reg_placed = place_doc(&reg_doc, &reg_fonts);
        assert!(
            reg_placed.pages[0].glyphs.iter().all(|g| g.scale_x == 1.0),
            "등록 글꼴(substituted: false)은 scale_x == 1.0"
        );
    }

    #[cfg(feature = "shaper")]
    #[test]
    fn glyph_scale_x_measures_drawn_bundled_face_for_serif_and_bold() {
        let fonts = crate::RealFontMetrics::new();
        assert!(fonts.is_real(), "번들 글꼴이 로드돼야 한다");

        let regular_key = FontKey::default();
        let bold_key = FontKey {
            bold: true,
            ..FontKey::default()
        };

        // (a) 같은 글자·크기에서 명조(Some("Nanum Myeongjo"))와 고딕(None)의 drawn_advance 가 다르다.
        for ch in ['.', '(', ':', '-', '0'] {
            let gothic_adv = fonts
                .drawn_advance(&regular_key, None, ch, 1000)
                .expect("고딕 번들 면 전진 폭");
            let myeongjo_adv = fonts
                .drawn_advance(
                    &regular_key,
                    Some(hwp_model::font_class::SERIF_SUBSTITUTE),
                    ch,
                    1000,
                )
                .expect("명조 번들 면 전진 폭");
            assert!(
                (gothic_adv - myeongjo_adv).abs() > 1e-3,
                "'{ch}' 의 명조({myeongjo_adv})와 고딕({gothic_adv}) drawn_advance 가 달라야 한다"
            );
        }

        // Bold 변형이 실제로 별도 번들 면(NanumGothic-Bold / NanumMyeongjo-Bold)을 읽는다.
        let g_reg_tick = fonts
            .drawn_advance(&regular_key, None, '`', 1000)
            .expect("고딕 레귤러");
        let g_bold_tick = fonts
            .drawn_advance(&bold_key, None, '`', 1000)
            .expect("고딕 볼드");
        assert!(
            (g_reg_tick - g_bold_tick).abs() > 1.0,
            "GothicBold 는 NanumGothic-Bold 를 읽어야 한다: reg={g_reg_tick}, bold={g_bold_tick}"
        );
        let m_reg_pct = fonts
            .drawn_advance(&regular_key, Some("Nanum Myeongjo"), '%', 1000)
            .expect("명조 레귤러");
        let m_bold_pct = fonts
            .drawn_advance(&bold_key, Some("Nanum Myeongjo"), '%', 1000)
            .expect("명조 볼드");
        assert!(
            (m_reg_pct - m_bold_pct).abs() > 1.0,
            "MyeongjoBold 는 NanumMyeongjo-Bold 를 읽어야 한다: reg={m_reg_pct}, bold={m_bold_pct}"
        );

        // (b) 명조 문단의 '.' '(' ':' '-' — 명조 면 전진 폭으로 scale_x 를 구해 고딕 판정과 달라진다.
        // 번들 NanumMyeongjo-Regular 실측(em=1.0): '.' 0.2734 (>0.220), '(' 0.3652 (>0.304),
        // ':' 0.4102 (>0.215, floor 0.70), '-' 0.6387 (>0.413, 고딕은 0.363<=0.413 이라 1.0).
        let text = ".(:-";
        let gothic_doc = doc_with(vec![Block::Paragraph(para(text))]);
        let mut serif_doc = doc_with(vec![Block::Paragraph(para(text))]);
        serif_doc.char_shapes[0].font_family = Some("함초롬바탕".into());

        let gothic_placed = place_doc(&gothic_doc, &fonts);
        let serif_placed = place_doc(&serif_doc, &fonts);
        let gothic_glyphs = &gothic_placed.pages[0].glyphs;
        let serif_glyphs = &serif_placed.pages[0].glyphs;
        assert_eq!(gothic_glyphs.len(), serif_glyphs.len());

        // 조판 x 위치는 고딕/명조 무관하게 불변.
        let gx: Vec<f64> = gothic_glyphs.iter().map(|g| g.x).collect();
        let sx: Vec<f64> = serif_glyphs.iter().map(|g| g.x).collect();
        assert_eq!(gx, sx, "면 선택 변경이 조판 x 위치를 바꾸지 않는다");

        for ch in ['.', '(', ':'] {
            let g = gothic_glyphs.iter().find(|g| g.ch == ch).unwrap();
            let s = serif_glyphs.iter().find(|g| g.ch == ch).unwrap();
            assert_eq!(s.font.as_deref(), Some("Nanum Myeongjo"));
            assert!(
                s.scale_x < 1.0 && s.scale_x >= 0.70,
                "명조 '{ch}' 은 칸보다 넓어 [0.70, 1.0) 압축: got {}",
                s.scale_x
            );
            assert!(
                (s.scale_x - g.scale_x).abs() > 1e-4,
                "명조 '{ch}' scale_x({}) 는 고딕({})과 달라야 한다",
                s.scale_x,
                g.scale_x
            );
        }
        // ':' 는 고딕(~0.7096)에서는 하한 밖이지만 명조(0.215/0.4102≈0.524)에서는 하한 0.70 에 걸린다.
        let serif_colon = serif_glyphs.iter().find(|g| g.ch == ':').unwrap();
        assert!(
            (serif_colon.scale_x - 0.70).abs() < 1e-9,
            "명조 ':' 는 하한 0.70 클램프: got {}",
            serif_colon.scale_x
        );
        // '-' 는 고딕(0.363 < 0.413)에서 무변환(1.0), 명조(0.6387 > 0.413)에서 0.70 으로 압축된다.
        let gothic_dash = gothic_glyphs.iter().find(|g| g.ch == '-').unwrap();
        let serif_dash = serif_glyphs.iter().find(|g| g.ch == '-').unwrap();
        assert_eq!(gothic_dash.scale_x, 1.0, "고딕 '-' 는 칸 이내라 1.0");
        assert!(
            (serif_dash.scale_x - 0.70).abs() < 1e-9,
            "명조 '-' 는 칸보다 넓어 하한 0.70 압축: got {}",
            serif_dash.scale_x
        );

        // (c) 굵은 숫자('0'..'9')는 GothicBold 면 폭(0.606em > 실측 칸 0.544..0.554em)으로 재서 압축된다.
        let mut bold_doc = doc_with(vec![Block::Paragraph(para("0123456789"))]);
        bold_doc.char_shapes[0].bold = true;
        let bold_placed = place_doc(&bold_doc, &fonts);
        for g in &bold_placed.pages[0].glyphs {
            assert!(g.bold, "굵은 숫자 '{}' 의 bold 플래그", g.ch);
            let size_i32 = g.size as i32;
            let slot = fonts.advance_width(&bold_key, g.ch, size_i32);
            let real = fonts
                .drawn_advance(&bold_key, g.font.as_deref(), g.ch, size_i32)
                .expect("GothicBold 전진 폭");
            let expected = (slot / real).max(0.70);
            assert!(
                g.scale_x < 1.0 && (g.scale_x - expected).abs() < 1e-9,
                "굵은 숫자 '{}' 는 GothicBold 면 폭 기준 scale_x({expected}) 여야 한다: got {}",
                g.ch,
                g.scale_x
            );
        }
    }

    /// #638 — the drawn ink span of a placed glyph: its origin `x + ink_dx`, scaled by `scale_x` about that
    /// origin (the SVG `transform` and the PDF matrix both draw it this way).
    #[cfg(feature = "shaper")]
    fn drawn_ink(fonts: &crate::RealFontMetrics, g: &PlacedGlyph) -> (f64, f64) {
        let (l, r) = fonts
            .drawn_ink_x(&FontKey::default(), g.font.as_deref(), g.ch, g.size as i32)
            .expect("ink bbox");
        let origin = g.x + g.ink_dx;
        (origin + g.scale_x * l, origin + g.scale_x * r)
    }

    #[test]
    fn non_right_alignments_keep_compressed_trailing_spaces_in_width_and_placement() {
        use HorizontalAlign::{Center, Justify, Left};
        let p = para("가나  ");
        let mut doc = doc_with(vec![Block::Paragraph(p.clone())]);
        doc.char_shapes[0].height = 1500;
        doc.char_shapes[0].ratio = PerScript::uniform(80);
        doc.char_shapes[0].spacing = PerScript::uniform(-31);
        let (left, _, width, _) = crate::body_box(&doc.sections[0].page);
        let total = 2.0 * 828.0 + 2.0 * 414.0;
        for align in [Left, Center, Justify] {
            doc.para_shapes[0].align = align;
            let lines = layout_paragraph(&p, &doc, width, &ApproxFontMetrics);
            assert_eq!(lines.len(), 1);
            assert_eq!(lines[0].horz_size, total, "{align:?}");
            let start = if align == Center {
                left + (width - total) / 2.0
            } else {
                left
            };
            let placed = place_doc(&doc, &ApproxFontMetrics);
            let glyphs = &placed.pages[0].glyphs;
            assert_eq!(glyphs.len(), 2);
            assert_eq!(
                [glyphs[0].x, glyphs[1].x],
                [start, start + 828.0],
                "{align:?}"
            );
        }
    }

    #[test]
    fn right_aligned_cell_anchors_the_last_box_and_keeps_trailing_caret_slots() {
        let mut table = one_cell_table(0);
        let mut p = para("㎡ (");
        let mut tail = para("가나 )").runs.remove(0);
        tail.char_shape = 1;
        p.runs.push(tail);
        p.runs.extend(para("  ").runs);
        table.cells[0].blocks = vec![Block::Paragraph(p.clone())];
        let mut doc = doc_with_page(vec![Block::Table(table)], 80000);
        doc.para_shapes[0].align = HorizontalAlign::Right;
        doc.char_shapes = [-10, -31]
            .map(|gap| CharShape {
                height: 1500,
                ratio: PerScript::uniform(80),
                spacing: PerScript::uniform(gap),
                ..Default::default()
            })
            .to_vec();
        let fonts = ApproxFontMetrics;
        let placed = place_doc(&doc, &fonts);
        let page = &placed.pages[0];
        let cell = &page.tables[0].cells[0];
        let right = cell.x + cell.w - CELL_PAD_X;
        let caret = |i| {
            cell_caret_rect(&doc, &placed, &fonts, 0, 0, 0, 0, 0, i)
                .unwrap()
                .x
        };
        // ㎡ takes a full EM. The final ')' occupies its full 0.301 EM × 80%
        // box at the edge, but the editing cursor follows the spaced advance.
        let close = right - 361.2;
        let first = close - 414.0 - 2.0 * 828.0;
        for (g, (slot, x)) in page.glyphs.iter().zip([
            (0, first - 328.32 - 540.0 - 1080.0),
            (2, first - 328.32),
            (3, first),
            (4, first + 828.0),
            (6, close),
        ]) {
            assert!((g.x - x).abs() < 1e-6, "{}: {} vs {x}", g.ch, g.x);
            assert!((caret(slot) - x).abs() < 1e-6);
        }
        assert_eq!(page.glyphs.len(), 5);
        assert!((caret(9) - close - 249.228 - 1080.0).abs() < 1e-6);
        let lines = layout_paragraph(&p, &doc, cell.w, &fonts);
        assert!((lines[0].horz_size - (right - caret(0))).abs() < 1e-6);
        assert_eq!(
            layout_paragraph(&para("  "), &doc, cell.w, &fonts)[0].horz_size,
            1080.0
        );
    }

    #[cfg(feature = "shaper")]
    #[test]
    fn compressed_hangul_preserves_registered_faces_clusters_and_fitting_ink() {
        let bytes = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/fonts/NanumGothic-Regular.ttf"
        ))
        .unwrap();
        let registered =
            crate::RealFontMetrics::from_registry(&[("RegisteredNanum".into(), bytes)]);
        let substitute = crate::RealFontMetrics::new();
        // The cluster uses '가' only as a metric proxy. Its ink cannot be inferred.
        for (fonts, family, text, gap) in [
            (&registered, Some("RegisteredNanum"), "가", -31),
            (&substitute, None, "\u{E1A7}", -31),
            (&substitute, None, "가", -10),
        ] {
            let mut doc = doc_with(vec![Block::Paragraph(para(text))]);
            let cs = &mut doc.char_shapes[0];
            cs.font_family = family.map(str::to_owned);
            cs.ratio = PerScript::uniform(80);
            cs.spacing = PerScript::uniform(gap);
            let key = crate::resolved_font_key(Some(cs), '가', fonts);
            assert_eq!(key.substituted, family.is_none());
            let placed = place_doc(&doc, fonts);
            let glyph = &placed.pages[0].glyphs[0];
            assert_eq!(glyph.cluster.is_some(), text == "\u{E1A7}");
            assert_eq!(glyph.scale_x, 0.8, "{family:?} {text} {gap}");
            // At -10% the ink span fits even though its right edge crosses the next origin.
            let (l, r) = drawn_ink(fonts, glyph);
            let advance = if gap == -10 { 720.0 } else { 552.0 };
            assert_eq!(r - l <= advance, gap == -10);
            assert!(r > glyph.x + advance);
        }
    }

    #[cfg(feature = "shaper")]
    #[test]
    fn compressed_hangul_matches_hancom_origins_and_keeps_substitute_ink_apart() {
        // 15 pt, 80% width, -31% spacing. Hancom PDF origins relative to the first,
        // sampled on a 0.24 pt grid. The synthetic paragraph needs no source document.
        let fonts = crate::RealFontMetrics::new();
        for face in ["휴먼명조", "맑은 고딕"] {
            let p = para("전용면적");
            let mut doc = doc_with(vec![Block::Paragraph(p.clone())]);
            let cs = &mut doc.char_shapes[0];
            cs.height = 1500;
            cs.font_family = Some(face.to_string());
            cs.ratio = PerScript::uniform(80);
            cs.spacing = PerScript::uniform(-31);
            assert!((fonts.advance_scaled('전', 1500, cs) - 828.0).abs() < 1e-6);
            assert!((fonts.advance_scaled(' ', 1500, cs) - 414.0).abs() < 1e-6);
            let lines = layout_paragraph(&p, &doc, 3313.0, &fonts);
            assert_eq!(lines.len(), 1);
            assert!((lines[0].horz_size - 3312.0).abs() < 1e-6);
            assert_eq!(layout_paragraph(&p, &doc, 3200.0, &fonts).len(), 2);

            let placed = place_doc(&doc, &fonts);
            let glyphs = &placed.pages[0].glyphs;
            assert_eq!(glyphs.len(), 4);
            for (g, pt) in glyphs.iter().zip([0.0, 8.16, 16.56, 24.72]) {
                let x = (g.x - glyphs[0].x) / 100.0;
                assert!((x - pt).abs() <= 0.12001, "{face} {}: {x} vs {pt}", g.ch);
                assert!(g.scale_x > 0.0 && g.scale_x <= 0.8);
            }
            for pair in glyphs.windows(2) {
                assert!((pair[1].x - pair[0].x - 828.0).abs() < 1e-6);
                let (_, right) = drawn_ink(&fonts, &pair[0]);
                let (left, _) = drawn_ink(&fonts, &pair[1]);
                assert!(right <= left, "{face}: {right} > {left}");
            }
        }
    }

    /// #638 — the same fonts with ink measurement switched off: the placement BEFORE the ink pull.
    #[cfg(feature = "shaper")]
    struct WithoutInk<'a>(&'a dyn FontMetricsProvider);

    #[cfg(feature = "shaper")]
    impl FontMetricsProvider for WithoutInk<'_> {
        fn advance_width(&self, font: &FontKey, ch: char, size_hwpunit: i32) -> f64 {
            self.0.advance_width(font, ch, size_hwpunit)
        }
        fn line_height(&self, size_hwpunit: i32) -> f64 {
            self.0.line_height(size_hwpunit)
        }
        fn has_family(&self, family: &str) -> bool {
            self.0.has_family(family)
        }
        fn drawn_advance(
            &self,
            font: &FontKey,
            drawn_font: Option<&str>,
            ch: char,
            size_hwpunit: i32,
        ) -> Option<f64> {
            self.0.drawn_advance(font, drawn_font, ch, size_hwpunit)
        }
    }

    /// #638 — a narrowed 전각 괄호 (table width < 1 em: `【` `】` 0.508 · `「` 0.550) drawn with a 명조 or 고딕
    /// substitute keeps its ink inside `min(advance, table × 장평)` and off the next glyph, at the
    /// 장평 · 자간 real forms use with 명조 brackets (95% · −6%, 100% · −5%) and at the default. A pulled
    /// bracket's ink ends exactly on that boundary and does not land on the glyph before it. `.【` puts a
    /// narrow glyph before the bracket; `【사` puts the smallest 명조 left bearing (사, 0.019 em) after it.
    /// Ordinary Hangul ink is covered separately by the #667 spacing test.
    #[cfg(feature = "shaper")]
    #[test]
    fn narrowed_brackets_keep_their_ink_in_the_scaled_slot_and_off_the_next_glyph() {
        let fonts = crate::RealFontMetrics::new();
        assert!(fonts.is_real(), "번들 글꼴이 로드돼야 한다");
        let key = FontKey::default();
        let text = "【가나다】「가나」.【사아】";
        let mut pulled = 0;
        for face in [None, Some("함초롬바탕")] {
            for (ratio, spacing) in [(100u8, 0i8), (95, -6), (100, -5)] {
                let mut doc = doc_with(vec![Block::Paragraph(para(text))]);
                doc.char_shapes[0].font_family = face.map(str::to_string);
                doc.char_shapes[0].ratio = PerScript::uniform(ratio);
                doc.char_shapes[0].spacing = PerScript::uniform(spacing);
                let placed = place_doc(&doc, &fonts);
                let glyphs = &placed.pages[0].glyphs;
                assert_eq!(glyphs.len(), text.chars().count());
                let tag = format!("{face:?} 장평 {ratio}% · 자간 {spacing}%");
                for (i, g) in glyphs.iter().enumerate() {
                    let table = fonts.advance_width(&key, g.ch, g.size as i32);
                    if !(crate::is_full_width(g.ch) && table < g.size * 0.999) {
                        assert_eq!(g.ink_dx, 0.0, "{tag}: '{}' 는 옮기지 않는다", g.ch);
                        continue;
                    }
                    let bound = table * f64::from(ratio) / 100.0
                        + f64::from(spacing.min(0)) / 100.0 * g.size;
                    let (l, r) = drawn_ink(&fonts, g);
                    assert!(
                        l >= g.x - 1e-6 && r <= g.x + bound + 1e-6,
                        "{tag}: '{}' 잉크 [{l}, {r}] 가 칸 [{}, {}] 밖",
                        g.ch,
                        g.x,
                        g.x + bound
                    );
                    if g.ink_dx < 0.0 {
                        pulled += 1;
                        assert!(
                            (r - (g.x + bound)).abs() < 1e-6,
                            "{tag}: 당긴 '{}' 의 잉크 오른쪽 {r} 은 경계 {} 에 닿아야 한다",
                            g.ch,
                            g.x + bound
                        );
                        if let Some(prev) = i.checked_sub(1).map(|j| &glyphs[j]) {
                            let (_, prev_right) = drawn_ink(&fonts, prev);
                            assert!(
                                prev_right <= l + 1e-6,
                                "{tag}: '{}' 의 잉크 오른쪽 {prev_right} 이 당긴 '{}' 의 잉크 왼쪽 {l} 을 넘는다",
                                prev.ch,
                                g.ch
                            );
                        }
                    }
                    if matches!(g.ch, '【' | '「') {
                        if let Some(next) = glyphs.get(i + 1) {
                            let (next_left, _) = drawn_ink(&fonts, next);
                            assert!(
                                r <= next_left + 1e-6,
                                "{tag}: '{}' 의 잉크 오른쪽 {r} 이 '{}' 의 잉크 왼쪽 {next_left} 을 넘는다",
                                g.ch,
                                next.ch
                            );
                        }
                    }
                }
            }
        }
        // The precondition that makes this test mean something: unshifted, the 명조 【 ink runs past its
        // 0.508 em slot, and the opening brackets were actually pulled.
        let (_, right) = fonts
            .drawn_ink_x(&key, Some("Nanum Myeongjo"), '【', 1000)
            .expect("명조 【 ink");
        assert!(
            right > 508.0,
            "명조 【 잉크 오른쪽 {right} 이 칸(508)을 넘어야 한다"
        );
        assert!(
            pulled >= 9,
            "명조 【 「 는 세 조건 모두에서 당겨져야 한다: {pulled}"
        );
    }

    /// #638 — the ink pull is drawing-only. Against the same fonts with ink measurement off (the placement
    /// before the pull), every glyph `x` · baseline, every underline and every 글자 음영 is identical — for
    /// a bracket that opens the paragraph, `.【`, body text and a table cell — and the cell caret and its
    /// hit round trip land on the logical `x`. Only `ink_dx` differs.
    #[cfg(feature = "shaper")]
    #[test]
    fn bracket_ink_pull_never_moves_logical_x_carets_underlines_or_shading() {
        let fonts = crate::RealFontMetrics::new();
        assert!(fonts.is_real(), "번들 글꼴이 로드돼야 한다");
        let cell_text = "【가나】.【다라】";
        let mut doc = doc_with(vec![
            Block::Paragraph(para("【가나다】 「가나」.【라마】")),
            Block::Table(Table {
                rows: 1,
                cols: 1,
                cells: vec![Cell {
                    row: 0,
                    col: 0,
                    blocks: vec![Block::Paragraph(para(cell_text))],
                    ..Default::default()
                }],
                col_widths: vec![1],
                ..Default::default()
            }),
        ]);
        let cs = &mut doc.char_shapes[0];
        cs.font_family = Some("함초롬바탕".into());
        cs.underline = true;
        cs.shade_color = Color {
            r: 0xFF,
            g: 0xEE,
            b: 0x00,
            a: 0xFF,
        };
        cs.ratio = PerScript::uniform(95);
        cs.spacing = PerScript::uniform(-6);
        let without = WithoutInk(&fonts);
        let real = place_doc(&doc, &fonts);
        let before = place_doc(&doc, &without);
        let (rp, bp) = (&real.pages[0], &before.pages[0]);
        assert!(
            rp.glyphs.iter().any(|g| g.ch == '【' && g.ink_dx < 0.0),
            "명조 【 는 실제로 당겨져야 시험이 의미 있다"
        );
        assert!(bp.glyphs.iter().all(|g| g.ink_dx == 0.0));
        let logical = |p: &PlacedPage| {
            p.glyphs
                .iter()
                .map(|g| (g.ch, g.x, g.baseline, g.scale_x))
                .collect::<Vec<_>>()
        };
        assert_eq!(logical(rp), logical(bp), "글자 x 는 그리기 보정과 무관");
        let rules = |p: &PlacedPage| {
            p.underlines
                .iter()
                .map(|l| (l.x1, l.x2, l.y1))
                .collect::<Vec<_>>()
        };
        assert!(!rp.underlines.is_empty(), "밑줄이 그려져야 한다");
        assert_eq!(rules(rp), rules(bp), "밑줄은 논리 x 기준");
        let shades = |p: &PlacedPage| {
            p.text_shades
                .iter()
                .map(|s| (s.x, s.w, s.y, s.h))
                .collect::<Vec<_>>()
        };
        assert!(!rp.text_shades.is_empty(), "글자 음영이 그려져야 한다");
        assert_eq!(shades(rp), shades(bp), "글자 음영은 논리 x 기준");
        // A bracket that opens a paragraph starts exactly at the text origin, never left of it: its
        // underline and shade begin on it.
        let first = &rp.glyphs[0];
        assert_eq!(first.ch, '【');
        assert!(first.ink_dx < 0.0, "문단 맨 앞 명조 【 도 당겨진다");
        assert!(
            rp.underlines.iter().any(|l| (l.x1 - first.x).abs() < 1e-6),
            "밑줄이 문단 첫 글자 x 에서 시작한다"
        );
        assert!(
            rp.text_shades.iter().any(|s| (s.x - first.x).abs() < 1e-6),
            "음영이 문단 첫 글자 x 에서 시작한다"
        );

        // Cell: the caret at every character boundary is the same before and after, and sits on the
        // placed glyph's logical x; a click just right of it comes back to the same offset.
        let pc = rp.tables[0].cells[0].clone();
        let cell_glyphs: Vec<&PlacedGlyph> = rp
            .glyphs
            .iter()
            .filter(|g| {
                g.x >= pc.x && g.x <= pc.x + pc.w && g.baseline >= pc.y && g.baseline <= pc.y + pc.h
            })
            .collect();
        assert_eq!(cell_glyphs.len(), cell_text.chars().count());
        assert!(
            cell_glyphs.iter().any(|g| g.ink_dx < 0.0),
            "칸 안 명조 【 도 당겨진다"
        );
        for (offset, (ch, g)) in cell_text.chars().zip(&cell_glyphs).enumerate() {
            assert_eq!(g.ch, ch);
            let caret = cell_caret_rect(&doc, &real, &fonts, 0, 1, 0, 0, 0, offset)
                .unwrap_or_else(|| panic!("칸 오프셋 {offset} 캐럿 없음"));
            let caret_before = cell_caret_rect(&doc, &before, &without, 0, 1, 0, 0, 0, offset)
                .expect("보정 전 칸 캐럿");
            assert_eq!(
                caret.x, caret_before.x,
                "칸 오프셋 {offset}('{ch}') 캐럿은 보정과 무관"
            );
            assert!(
                (caret.x - g.x).abs() < 0.5,
                "칸 오프셋 {offset}('{ch}', ink_dx={}): 캐럿 x {} ≠ PlacedGlyph.x {}",
                g.ink_dx,
                caret.x,
                g.x
            );
            let hit = cell_text_hit(
                &doc,
                &real,
                &fonts,
                0,
                caret.x + 1.0,
                caret.top + caret.height / 2.0,
            )
            .expect("칸 글 히트");
            assert_eq!(hit.offset, offset, "칸 오프셋 {offset}('{ch}') 왕복 히트");
        }
    }

    #[test]
    fn negative_letter_spacing_never_walks_the_pen_backwards() {
        // U+3000 · U+2007 are 0.239 em; with 자간 -50% the raw sum is negative.
        for ch in ['\u{3000}', '\u{2007}'] {
            let mut doc = doc_with(vec![Block::Paragraph(para(&format!("가{ch}나")))]);
            doc.char_shapes[0].spacing = PerScript::uniform(-50);
            let placed = place_doc(&doc, &ApproxFontMetrics);
            let xs: Vec<f64> = placed.pages[0].glyphs.iter().map(|g| g.x).collect();
            assert!(
                xs.windows(2).all(|w| w[1] >= w[0]),
                "U+{:04X}: 펜이 뒤로 간다 {xs:?}",
                ch as u32
            );
        }
    }
}
