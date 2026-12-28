//! auto-hwp **shell-independent document-session logic** (issue 012).
//!
//! This crate holds the document logic that used to live inside the Tauri viewer's command bodies
//! (`hwp-viewer/src/lib.rs`): DTO assembly, own-engine geometry queries, styled-run reads, HTML/PDF
//! export projection, and the image-insert proposal builder. It is a **pure, synchronous, wasm-safe
//! leaf**: no `tauri`, no locks/threads/async, and no `std::fs` unless the `fs` feature is on. The
//! three shells (Tauri app / headless service / wasm npm) each own their I/O + state and wrap the
//! SAME functions here, so a change lands identically everywhere.
//!
//! ## Facade surface (what a shell wraps)
//! Every entry point takes a `&SemanticDoc` (the live document the shell holds) plus plain scalars,
//! and returns a serde-serializable DTO / SVG string / HTML string — never a session handle:
//! - **render**: [`render_svg`] (per-page own-render SVG), [`outline`] (heading nav).
//! - **geometry** (own-render px space, converts px↔HWPUNIT at the boundary): [`image_bbox`],
//!   [`image_at`], [`table_bbox`], [`table_at`], [`own_hit_test`], [`table_cell_at`],
//!   [`table_cell_box`], [`table_col_boundaries`], [`table_row_boundaries`], [`page_geometry`].
//! - **style reads**: [`char_fmt`], [`block_runs`], [`block_style`].
//! - **export**: [`emit_html`] (+ [`emit_pdf`] under `pdf`).
//! - **image insert**: [`build_insert_image_proposal`] (+ [`stash_image`] under `fs`).
//!
//! The op-bus edit lane (`Intent`/`apply_intent`, undo/redo, the shared `Session`) stays in the
//! shell — it carries locks/threads and (via `hwp-mcp`) a non-wasm `getrandom`/`std::net` surface, so
//! folding it in here would break the wasm-safe guarantee. Unifying that behind this facade is the
//! follow-up the recon deferred (Session absorb, issue 013).

use hwp_model::prelude::SemanticDoc;
use serde_json::{json, Value};

pub mod font_registry;
pub mod form_ir;

/// The positioned, paginated document produced by [`place`] — re-exported so a caller (the wasm
/// `HwpDoc` layout cache, issue 025) can name and store it without depending on `hwp-typeset` directly.
pub use hwp_typeset::PlacedDoc;

// ---- Own-engine geometry unit boundary --------------------------------------------------------
//
// Own-engine geometry lives in HWPUNIT in `place_doc`, but the own-render SVG (and therefore the
// clicks `screenToPage` produces + the boxes the overlays draw) is in CSS px = HWPUNIT /
// HWPUNIT_PER_PX (the SvgSink divides by the same factor). So every own-engine geometry query here
// accepts clicks AND returns boxes in PX, converting at the boundary — otherwise the ~75× mismatch
// makes clicks never hit and handles land far off-screen (the bug behind "이미지/표 이동·리사이즈가
// 전혀 안 됨"). This is the ONLY place px↔HWPUNIT conversion happens; the edit-commit lane already
// speaks HWPUNIT/mm end-to-end.
pub const HWPUNIT_PER_PX: f64 = 7200.0 / 96.0;

/// Choose the font-metrics provider for the OWN renderer: the real rustybuzz shaper under
/// `--features shaper` (real Latin advances + EM-grid Hangul), else the per-script approximation.
/// Every own-render / geometry path uses this, so the in-app view, `auto-hwp own-render`, and the
/// geometry overlays all measure identically.
#[cfg(feature = "shaper")]
pub fn own_render_fonts() -> Box<dyn hwp_model::prelude::FontMetricsProvider> {
    Box::new(hwp_typeset::RealFontMetrics::new())
}
#[cfg(not(feature = "shaper"))]
pub fn own_render_fonts() -> Box<dyn hwp_model::prelude::FontMetricsProvider> {
    Box::new(hwp_typeset::ApproxFontMetrics)
}

/// Like [`own_render_fonts`], but backed by CALLER-INJECTED font bytes when present — the wasm/web
/// path where `std::fs` finds no fonts to discover (issue 022 §1, mirroring 018's PDF byte-injection).
/// The FIRST parseable injected face backs the rustybuzz shaper, so the SCREEN SVG, the LAYOUT
/// pagination and the PDF embed all measure with the SAME bytes. An EMPTY slice returns EXACTLY
/// [`own_render_fonts`] (same provider construction → byte-identical output), and a build WITHOUT the
/// `shaper` feature ignores the bytes (no rustybuzz to feed) and stays on the Approx fallback — so the
/// native discover/Approx paths are byte-unchanged (the golden regime). v1 uses the first injected
/// face for every document font name (the "모든 문서 폰트명 → 현재 선택 폰트 1개" mapping, issue §3).
#[cfg(feature = "shaper")]
pub fn own_render_fonts_with(
    injected: &[(String, Vec<u8>)],
) -> Box<dyn hwp_model::prelude::FontMetricsProvider> {
    if injected.iter().any(|(_, bytes)| !bytes.is_empty()) {
        Box::new(hwp_typeset::RealFontMetrics::from_registry(injected))
    } else {
        own_render_fonts()
    }
}
#[cfg(not(feature = "shaper"))]
pub fn own_render_fonts_with(
    injected: &[(String, Vec<u8>)],
) -> Box<dyn hwp_model::prelude::FontMetricsProvider> {
    // No `shaper` feature → no rustybuzz to feed the injected bytes into; Approx is the deterministic
    // fallback (the injected face still drives the PDF embed via `emit_pdf_with_fonts`). The FAMILY
    // names still ride along (폰트제공): the explicit-family display bypass works metrics-free.
    if injected.iter().any(|(_, b)| !b.is_empty()) {
        Box::new(WithFamilies {
            inner: own_render_fonts(),
            families: injected.iter().map(|(f, _)| f.clone()).collect(),
        })
    } else {
        own_render_fonts()
    }
}

/// Provider wrapper carrying the INJECTED family names (폰트 제공): display stamping asks
/// [`hwp_model::prelude::FontMetricsProvider::has_family`] so an EXPLICITLY-set registered family
/// (e.g. "Pretendard") bypasses the 058 class substitute and keeps its own name (the screen
/// `@font-face` and the PDF per-family embed pick it up). Metrics delegate untouched (V5 게이트 불변); the
/// zero-injection path never builds this, so golden bytes are unchanged.
#[cfg(not(feature = "shaper"))]
struct WithFamilies {
    inner: Box<dyn hwp_model::prelude::FontMetricsProvider>,
    families: Vec<String>,
}

#[cfg(not(feature = "shaper"))]
impl hwp_model::prelude::FontMetricsProvider for WithFamilies {
    fn advance_width(
        &self,
        font: &hwp_model::prelude::FontKey,
        ch: char,
        size_hwpunit: i32,
    ) -> f64 {
        self.inner.advance_width(font, ch, size_hwpunit)
    }
    fn line_height(&self, size_hwpunit: i32) -> f64 {
        self.inner.line_height(size_hwpunit)
    }
    fn has_family(&self, family: &str) -> bool {
        self.families
            .iter()
            .any(|f| f.trim().eq_ignore_ascii_case(family.trim()))
    }
    fn drawn_advance(
        &self,
        font: &hwp_model::prelude::FontKey,
        drawn_font: Option<&str>,
        ch: char,
        size_hwpunit: i32,
    ) -> Option<f64> {
        self.inner.drawn_advance(font, drawn_font, ch, size_hwpunit)
    }
    fn drawn_ink_x(
        &self,
        font: &hwp_model::prelude::FontKey,
        drawn_font: Option<&str>,
        ch: char,
        size_hwpunit: i32,
    ) -> Option<(f64, f64)> {
        self.inner.drawn_ink_x(font, drawn_font, ch, size_hwpunit)
    }
}

/// Render every page of `doc` through OUR OWN engine (`place_doc` → paint IR → `SvgSink`), one
/// standalone SVG string per page. The self-owned, browser-independent fidelity surface — the SAME
/// path the CLI `own-render` runs and the in-app "자체 렌더" view shows. Under `shaper` glyph
/// x-positions are real (rustybuzz advances).
pub fn render_svg(doc: &SemanticDoc) -> Vec<String> {
    let fonts = own_render_fonts();
    hwp_render::render_doc_svg(doc, fonts.as_ref())
}

/// Like [`render_svg`], but measures with CALLER-INJECTED font bytes (issue 022 §2) so the wasm/web
/// screen SVG uses the SAME face as its layout + PDF. An EMPTY slice is byte-identical to
/// [`render_svg`] (delegates through [`own_render_fonts_with`]). Registering/replacing a font changes
/// pagination, so the host MUST re-query [`crate`]-derived page counts after `registerFont` (the wasm
/// `HwpDoc` invalidates its revision-keyed SVG cache on register).
pub fn render_svg_with(doc: &SemanticDoc, injected: &[(String, Vec<u8>)]) -> Vec<String> {
    let fonts = own_render_fonts_with(injected);
    hwp_render::render_doc_svg(doc, fonts.as_ref())
}

// ---- Reusable placement (issue 025 — layout cache) --------------------------------------------

/// Typeset the whole document ONCE into positioned pages — the reusable geometry surface (issue 025).
/// Every `*_placed` query below reads a `&PlacedDoc` instead of re-typesetting, so a caller (the wasm
/// `HwpDoc` cache, a shell) can place once per document revision and answer many clicks / drags /
/// marquees without paying the pagination cost on every event (the body of "선택·드래그 딜레이"). The
/// bare and `_with` query families are re-expressed as `place() + *_placed()` — the geometry logic lives
/// ONLY in the `_placed` bodies, so there is no duplicated (drift-prone) copy.
///
/// `injected` threads caller-supplied font faces exactly like the `_with` family: an EMPTY slice is
/// byte-identical to the discover/Approx placement (`own_render_fonts_with(&[]) == own_render_fonts`),
/// so the native golden path (own-render / export-pdf / layout-check) is unchanged.
pub fn place(doc: &SemanticDoc, injected: &[(String, Vec<u8>)]) -> PlacedDoc {
    let fonts = own_render_fonts_with(injected);
    hwp_typeset::place_doc(doc, fonts.as_ref())
}

/// Content-free inventory used by Proposal verification. Both page counts are deliberately driven
/// with the exact same font provider: a mismatch is therefore a real LOCKSTEP failure, not a host
/// font-discovery artifact.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VerificationLayoutInventory {
    pub pages: usize,
    pub lockstep_pages: usize,
    pub lines: usize,
    pub glyphs: usize,
    pub blocks: usize,
    pub tables: usize,
    pub images: usize,
    pub placeholder_objects: usize,
}

pub fn verification_layout_inventory(
    doc: &SemanticDoc,
) -> Result<VerificationLayoutInventory, String> {
    use hwp_model::capability::LayoutEngine;
    let fonts = own_render_fonts();
    let placed = hwp_typeset::place_doc(doc, fonts.as_ref());
    let lockstep = hwp_typeset::NaiveLayout
        .layout(doc, fonts.as_ref())
        .map_err(|e| format!("verification layout failed: {e}"))?;
    Ok(VerificationLayoutInventory {
        pages: placed.pages.len(),
        lockstep_pages: lockstep.pages.len(),
        lines: lockstep.pages.iter().map(|page| page.lines.len()).sum(),
        glyphs: placed.pages.iter().map(|page| page.glyphs.len()).sum(),
        blocks: placed.pages.iter().map(|page| page.blocks.len()).sum(),
        tables: placed.pages.iter().map(|page| page.tables.len()).sum(),
        images: placed.pages.iter().map(|page| page.images.len()).sum(),
        placeholder_objects: placed
            .pages
            .iter()
            .flat_map(|page| &page.images)
            .filter(|image| image.bin_ref.is_empty() && image.svg.is_none())
            .count(),
    })
}

// ---- Outline (heading nav) --------------------------------------------------------------------

/// One heading in the document outline: where it lives in the model + the page it starts on.
#[derive(serde::Serialize)]
pub struct OutlineItem {
    pub section: usize,
    pub block: usize,
    pub level: u8,
    pub text: String,
    pub page: u32,
}

/// Document outline for the left nav panel: the gov-doc's top-level headings — □-prefixed section
/// labels and numbered section bands ("1. 문제 인식 …") — each with the 0-based page it starts on
/// (via [`hwp_typeset::block_pages`]). Heuristic + gov-doc-tuned; empty when the doc has none.
pub fn outline(doc: &SemanticDoc) -> Vec<OutlineItem> {
    let fonts = own_render_fonts();
    let pages = hwp_typeset::block_pages(doc, fonts.as_ref());
    let mut out = Vec::new();
    for (si, sec) in doc.sections.iter().enumerate() {
        for (bi, block) in sec.blocks.iter().enumerate() {
            if let Some((level, text)) = outline_heading(block) {
                let page = pages.get(si).and_then(|p| p.get(bi)).copied().unwrap_or(0) as u32;
                out.push(OutlineItem {
                    section: si,
                    block: bi,
                    level,
                    text,
                    page,
                });
            }
        }
    }
    out
}

/// Detect a heading block → `(level, text)`. Level 1 = a □/■-prefixed section label paragraph;
/// level 2 = a numbered section-band table ("N. …"). Returns `None` for body content.
fn outline_heading(block: &hwp_model::document::Block) -> Option<(u8, String)> {
    use hwp_model::document::{Block, Inline};
    fn para_text(p: &hwp_model::document::Paragraph) -> String {
        p.runs
            .iter()
            .flat_map(|r| {
                r.content.iter().filter_map(|i| {
                    if let Inline::Text(s) = i {
                        Some(s.as_str())
                    } else {
                        None
                    }
                })
            })
            .collect()
    }
    match block {
        Block::Paragraph(p) => {
            let t = para_text(p);
            let tt = t.trim();
            if (tt.starts_with('□') || tt.starts_with('■')) && tt.chars().count() < 40 {
                return Some((1, tt.to_string()));
            }
            None
        }
        Block::Table(t) => {
            // The first non-empty cell text; a numbered band starts with a digit and contains '.'.
            let first = t.cells.iter().find_map(|c| {
                let s: String = c
                    .blocks
                    .iter()
                    .filter_map(|b| {
                        if let Block::Paragraph(p) = b {
                            Some(para_text(p))
                        } else {
                            None
                        }
                    })
                    .collect();
                let s = s.trim().to_string();
                (!s.is_empty()).then_some(s)
            })?;
            let numbered = first
                .chars()
                .next()
                .map(|c| c.is_ascii_digit())
                .unwrap_or(false)
                && first.contains('.');
            (numbered && first.chars().count() < 80).then_some((2, first))
        }
    }
}

// ---- Document profile (issue 067 — AI doc-context grounding) ----------------------------------

/// Char-budget caps for the profile — keep the WHOLE profile a small, bounded doc-context block so it
/// can ride every AI request without threatening the anchors/grids budget (067 §예산).
const PROFILE_EXCERPT_MAX: usize = 1200;
const PROFILE_HEADINGS_MAX: usize = 20;
const PROFILE_TABLES_MAX: usize = 20;
const PROFILE_HEADER_CELLS_MAX: usize = 6;
const PROFILE_HEADER_CELL_LEN: usize = 24;
const PROFILE_TITLE_MAX: usize = 60;

/// One detected heading for the profile — [`outline`] WITHOUT the page number, so building the
/// profile stays a PURE MODEL read (`outline()` pays a `block_pages` typeset pass for the nav
/// panel's page jump; the model doesn't need pages — `[s/b]` anchors are the edit currency).
#[derive(serde::Serialize)]
pub struct ProfileHeading {
    pub section: usize,
    pub block: usize,
    pub level: u8,
    pub text: String,
}

/// One table's inventory line for the profile: model address + shape + first-row (header) cell
/// texts — so the model can tell WHICH table the user means without a marked anchor. `(section,
/// block)` are the SAME addresses `tableGrid`/`SetTableCell` target (`edit_target` inner table).
#[derive(serde::Serialize)]
pub struct ProfileTable {
    pub section: usize,
    pub block: usize,
    pub rows: usize,
    pub cols: usize,
    pub header: Vec<String>,
}

/// The deterministic document profile (issue 067): title candidate + structure counts + headings +
/// table inventory + a `to_markdown` body excerpt — what the chat doc-context needs to ground
/// "what IS this document" without the user marking anchors or re-explaining it each session, with
/// ZERO LLM calls. Pure model read (no placement, no fonts) — cheap enough to compute per AI
/// request, so it is never stale after an edit. Counts include NESTED content (cell blocks).
#[derive(serde::Serialize)]
pub struct DocProfileDto {
    pub title: Option<String>,
    pub sections: usize,
    pub paragraph_count: usize,
    pub table_count: usize,
    pub image_count: usize,
    pub chart_count: usize,
    pub equation_count: usize,
    pub headings: Vec<ProfileHeading>,
    pub tables: Vec<ProfileTable>,
    /// #441 — `tables` stops at 20 (the AI context budget); `true` when more top-level tables exist.
    /// Use [`table_blocks`] (wasm `tableBlocks`) for every table's address.
    pub tables_truncated: bool,
    pub excerpt: String,
}

/// Truncate to `max` CHARS (not bytes — never splits a Hangul scalar), appending "…" when elided.
fn truncate_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let t: String = s.chars().take(max).collect();
        format!("{t}…")
    }
}

/// Build the document profile — see [`DocProfileDto`]. Every ingredient is an existing surface:
/// heading detection = [`outline`]'s `outline_heading`, table shape/text = the [`table_grid`] lane
/// (`edit_target` + active cells), excerpt = `hwp_ai::to_markdown` (the 004 structure-preserving
/// projection). Nothing here re-typesets.
pub fn doc_profile(doc: &SemanticDoc) -> DocProfileDto {
    use hwp_model::document::{Block, Inline};

    // Recursive structure counts — a nested table (a table inside a cell) counts like the visible
    // content it is; Raw/field/bookmark inlines are ignored (un-modeled passthrough).
    fn walk(
        blocks: &[Block],
        p: &mut usize,
        t: &mut usize,
        img: &mut usize,
        ch: &mut usize,
        eq: &mut usize,
    ) {
        for b in blocks {
            match b {
                Block::Paragraph(para) => {
                    *p += 1;
                    for run in &para.runs {
                        for inl in &run.content {
                            match inl {
                                Inline::Image(_) => *img += 1,
                                Inline::Chart(_) => *ch += 1,
                                Inline::Equation(_) => *eq += 1,
                                _ => {}
                            }
                        }
                    }
                }
                Block::Table(table) => {
                    *t += 1;
                    for cell in &table.cells {
                        walk(&cell.blocks, p, t, img, ch, eq);
                    }
                }
            }
        }
    }

    let (mut paragraphs, mut tables_n, mut images, mut charts, mut equations) = (0, 0, 0, 0, 0);
    let mut headings = Vec::new();
    let mut tables = Vec::new();
    let mut first_para_text: Option<String> = None;
    let mut top_tables = 0usize;
    for (si, sec) in doc.sections.iter().enumerate() {
        walk(
            &sec.blocks,
            &mut paragraphs,
            &mut tables_n,
            &mut images,
            &mut charts,
            &mut equations,
        );
        for (bi, block) in sec.blocks.iter().enumerate() {
            if headings.len() < PROFILE_HEADINGS_MAX {
                if let Some((level, text)) = outline_heading(block) {
                    headings.push(ProfileHeading {
                        section: si,
                        block: bi,
                        level,
                        text,
                    });
                }
            }
            match block {
                Block::Paragraph(p) => {
                    if first_para_text.is_none() {
                        let t: String = p
                            .runs
                            .iter()
                            .flat_map(|r| &r.content)
                            .filter_map(|i| match i {
                                Inline::Text(s) => Some(s.as_str()),
                                _ => None,
                            })
                            .collect();
                        let t = t.trim().to_string();
                        if !t.is_empty() {
                            first_para_text = Some(t);
                        }
                    }
                }
                Block::Table(t) => {
                    top_tables += 1;
                    if tables.len() < PROFILE_TABLES_MAX {
                        let t = t.edit_target(); // SAME coordinate frame as tableGrid/SetTableCell
                        let (rows, cols) = (t.rows.max(1), t.cols.max(1));
                        let mut first_row: Vec<_> = t
                            .cells
                            .iter()
                            .filter(|c| c.active && c.row == 0 && c.col < cols)
                            .collect();
                        first_row.sort_by_key(|c| c.col);
                        let header = first_row
                            .into_iter()
                            .take(PROFILE_HEADER_CELLS_MAX)
                            .map(|c| {
                                truncate_chars(cell_plain_text(c).trim(), PROFILE_HEADER_CELL_LEN)
                            })
                            .collect();
                        tables.push(ProfileTable {
                            section: si,
                            block: bi,
                            rows,
                            cols,
                            header,
                        });
                    }
                }
            }
        }
    }

    // Title candidate: the first level-1 heading, else the first non-empty paragraph (a gov-doc's
    // big centered title is normally the first text block). Honest `None` when neither exists.
    let title = headings
        .iter()
        .find(|h| h.level == 1)
        .map(|h| h.text.clone())
        .or(first_para_text)
        .map(|t| truncate_chars(&t, PROFILE_TITLE_MAX));

    let excerpt = {
        let md = hwp_ai::to_markdown(doc).unwrap_or_default();
        truncate_chars(md.trim(), PROFILE_EXCERPT_MAX)
    };

    DocProfileDto {
        title,
        sections: doc.sections.len(),
        paragraph_count: paragraphs,
        table_count: tables_n,
        image_count: images,
        chart_count: charts,
        equation_count: equations,
        headings,
        tables_truncated: top_tables > tables.len(),
        tables,
        excerpt,
    }
}

/// #441 — one top-level table's address and shape (`edit_target` frame: the SAME `(section, block)`
/// and `rows`×`cols` `tableGrid` / `SetTableCell` use).
#[derive(serde::Serialize)]
pub struct TableBlockDto {
    pub section: usize,
    pub block: usize,
    pub rows: usize,
    pub cols: usize,
}

/// #441 — EVERY top-level table block of the document, in order (no cap — unlike
/// [`DocProfileDto::tables`], which stops at 20 for the AI budget). Pure model read.
pub fn table_blocks(doc: &SemanticDoc) -> Vec<TableBlockDto> {
    use hwp_model::prelude::Block;
    doc.sections
        .iter()
        .enumerate()
        .flat_map(|(si, sec)| {
            sec.blocks
                .iter()
                .enumerate()
                .filter_map(move |(bi, b)| match b {
                    Block::Table(t) => {
                        let t = t.edit_target();
                        Some(TableBlockDto {
                            section: si,
                            block: bi,
                            rows: t.rows.max(1),
                            cols: t.cols.max(1),
                        })
                    }
                    _ => None,
                })
        })
        .collect()
}

// ---- Image move/resize overlay geometry -------------------------------------------------------

/// An anchored image's placed box in own-render PX (own SVG space) + its model anchor. The frontend
/// draws the 8-handle overlay over `x/y/w/h` and commits a resize via `set_image_size`.
#[derive(serde::Serialize)]
pub struct ImageBoxDto {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub section: usize,
    pub block: usize,
}

/// Locate the placed box of the image anchored at `(section, block)` on `page`, in own-render px.
/// Re-drives `place_doc` over the LIVE IR with the SAME `own_render_fonts` as [`render_svg`], so the
/// box matches the "자체 렌더" SVG exactly. `None` if that image doesn't fall on the queried page or
/// the anchor holds no image.
pub fn image_bbox(
    doc: &SemanticDoc,
    page: u32,
    section: usize,
    block: usize,
) -> Option<ImageBoxDto> {
    image_bbox_placed(&place(doc, &[]), page, section, block)
}

/// [`image_bbox`] against an already-placed document (issue 025 cache surface). No typesetting here —
/// pure geometry over `placed`.
pub fn image_bbox_placed(
    placed: &PlacedDoc,
    page: u32,
    section: usize,
    block: usize,
) -> Option<ImageBoxDto> {
    let pg = placed.pages.get(page as usize)?;
    let k = HWPUNIT_PER_PX;
    pg.images
        .iter()
        .find(|im| {
            !im.is_background
                && im.section == section
                && im.block == block
                && !im.bin_ref.is_empty()
        })
        .map(|im| ImageBoxDto {
            x: im.x / k,
            y: im.y / k,
            w: im.w / k,
            h: im.h / k,
            section: im.section,
            block: im.block,
        })
}

/// Click-to-select: the topmost image whose placed box contains page-space `(x, y)` on `page`, in
/// own-render px (with its `(section, block)` anchor). `None` if the click misses every image.
pub fn image_at(doc: &SemanticDoc, page: u32, x: f64, y: f64) -> Option<ImageBoxDto> {
    image_at_placed(&place(doc, &[]), page, x, y)
}

/// [`image_at`] against an already-placed document (issue 025 cache surface).
pub fn image_at_placed(placed: &PlacedDoc, page: u32, x: f64, y: f64) -> Option<ImageBoxDto> {
    let pg = placed.pages.get(page as usize)?;
    let k = HWPUNIT_PER_PX;
    let (x, y) = (x * k, y * k); // px click → HWPUNIT (place_doc space)
                                 // Last match wins → topmost in paint order (later images draw over earlier ones).
    pg.images
        .iter()
        .filter(|im| !im.is_background && !im.bin_ref.is_empty())
        .rfind(|im| x >= im.x && x <= im.x + im.w && y >= im.y && y <= im.y + im.h)
        .map(|im| ImageBoxDto {
            x: im.x / k,
            y: im.y / k,
            w: im.w / k,
            h: im.h / k,
            section: im.section,
            block: im.block,
        })
}

// ---- Table move/select/edit overlay geometry --------------------------------------------------

/// A placed table's OUTER box in own-render PX + its model anchor.
#[derive(serde::Serialize)]
pub struct TableBoxDto {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub section: usize,
    pub block: usize,
    pub rows: usize,
    pub cols: usize,
    /// Descending path to the PARENT CELL when this is a nested table. Empty for a top-level table.
    /// Together with `self_block` this is a complete, mutation-safe address for deleting only the
    /// selected nested table instead of its outer top-level table block (issue #19).
    pub path: Vec<CellAddrDto>,
    /// This table's block index inside its parent cell. For a top-level table this equals `block` and
    /// `path` is empty, so existing flat consumers keep using `(section, block)` unchanged.
    pub self_block: usize,
    /// For a table SPLIT across pages, this fragment's FIRST global row index (0 for a single-page
    /// table). The cell-range selection adds this offset to its fragment-local row indices so a batch
    /// op targets the correct GLOBAL rows of the (possibly frame-wrapped) table.
    pub first_row: usize,
}

/// Locate the placed outer box of the table anchored at `(section, block)` on `page`, in own-render
/// px. `None` if that table doesn't fall on the queried page.
pub fn table_bbox(
    doc: &SemanticDoc,
    page: u32,
    section: usize,
    block: usize,
) -> Option<TableBoxDto> {
    table_bbox_placed(&place(doc, &[]), page, section, block)
}

/// [`table_bbox`] against an already-placed document (issue 025 cache surface).
pub fn table_bbox_placed(
    placed: &PlacedDoc,
    page: u32,
    section: usize,
    block: usize,
) -> Option<TableBoxDto> {
    let pg = placed.pages.get(page as usize)?;
    let k = HWPUNIT_PER_PX;
    pg.tables
        .iter()
        .find(|t| t.section == section && t.block == block)
        .map(|t| TableBoxDto {
            x: t.x / k,
            y: t.y / k,
            w: t.w / k,
            h: t.h / k,
            section: t.section,
            block: t.block,
            rows: t.rows,
            cols: t.cols,
            path: t.ancestors.iter().map(CellAddrDto::from).collect(),
            self_block: t.self_block,
            first_row: t.first_row,
        })
}

/// Click-to-select: the topmost table whose placed outer box contains page-space `(x, y)` on `page`,
/// in own-render px (with its `(section, block)` anchor). `None` if the click misses every table.
pub fn table_at(doc: &SemanticDoc, page: u32, x: f64, y: f64) -> Option<TableBoxDto> {
    table_at_placed(&place(doc, &[]), page, x, y)
}

/// [`table_at`] measured with CALLER-INJECTED font bytes (issue 022) — the wasm/web path where a
/// registered font changed the pagination, so the geometry MUST agree with the injected-metric SVG or
/// clicks miss. Empty slice → identical to [`table_at`].
pub fn table_at_with(
    doc: &SemanticDoc,
    page: u32,
    x: f64,
    y: f64,
    injected: &[(String, Vec<u8>)],
) -> Option<TableBoxDto> {
    table_at_placed(&place(doc, injected), page, x, y)
}

/// [`table_at`] against an already-placed document (issue 025 cache surface). The wasm `HwpDoc` calls
/// this with its cached `PlacedDoc` so a click does not re-typeset the document.
pub fn table_at_placed(placed: &PlacedDoc, page: u32, x: f64, y: f64) -> Option<TableBoxDto> {
    let pg = placed.pages.get(page as usize)?;
    let k = HWPUNIT_PER_PX;
    let (x, y) = (x * k, y * k); // px click → HWPUNIT (place_doc space)
                                 // Last match wins → topmost in paint order (a nested table draws after its outer table).
    pg.tables
        .iter()
        .rfind(|t| x >= t.x && x <= t.x + t.w && y >= t.y && y <= t.y + t.h)
        .map(|t| TableBoxDto {
            x: t.x / k,
            y: t.y / k,
            w: t.w / k,
            h: t.h / k,
            section: t.section,
            block: t.block,
            rows: t.rows,
            cols: t.cols,
            path: t.ancestors.iter().map(CellAddrDto::from).collect(),
            self_block: t.self_block,
            first_row: t.first_row,
        })
}

// ---- Own-render point-to-block ----------------------------------------------------------------

/// The top-level block the user pointed at, in own-render px: its `(section, block)` anchor, a label
/// `kind` ("paragraph"/"table"/"image"), and its band box `x/y/w/h`.
#[derive(serde::Serialize)]
pub struct BlockHitDto {
    pub section: usize,
    pub block: usize,
    pub kind: String,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    /// The block's plain text when it is a top-level PARAGRAPH (else empty) — lets a double-click open
    /// the inline editor pre-filled. Empty for a table band (cells edit via `table_cell_at`).
    pub text: String,
    /// True when a PARAGRAPH is inline-editable (simple, all-text) — matches SetParagraphText's accept
    /// rule, so the UI can gate double-click and avoid the user typing into a paragraph that will refuse.
    pub editable: bool,
}

/// Whether a top-level paragraph block is inline-editable (mirrors SetParagraphText's accept rule:
/// `source.simple` AND no non-text inline, OR — W4.2 — a structural paragraph that carries an
/// editable [`text_zone`](hwp_model::prelude::TextZone), e.g. the section's `<hp:secPr>`-hosting
/// first paragraph, or text with elements in it (#712)). False for tables/images/other structural paragraphs.
fn model_para_editable(doc: &SemanticDoc, section: usize, block: usize) -> bool {
    use hwp_model::prelude::{Block, Inline};
    let Some(sec) = doc.sections.get(section) else {
        return false;
    };
    let Some(Block::Paragraph(p)) = sec.blocks.get(block) else {
        return false;
    };
    let simple = p.source.as_ref().map(|s| s.simple).unwrap_or(true);
    let all_text = p
        .runs
        .iter()
        .all(|r| r.content.iter().all(|i| matches!(i, Inline::Text(_))));
    if simple && all_text {
        return true;
    }
    p.source.as_ref().is_some_and(|s| {
        s.edits_around_elements()
            || s.text_zone
                .is_some_and(|z| z.runs.0 < z.runs.1 && z.runs.1 <= p.runs.len())
    })
}

/// Concatenate the plain text of a top-level paragraph block `(section, block)` (empty if not a simple
/// paragraph). Used to pre-fill the inline paragraph editor.
fn model_para_text(doc: &SemanticDoc, section: usize, block: usize) -> String {
    use hwp_model::prelude::{Block, Inline};
    let Some(sec) = doc.sections.get(section) else {
        return String::new();
    };
    let Some(Block::Paragraph(p)) = sec.blocks.get(block) else {
        return String::new();
    };
    let mut out = String::new();
    for r in &p.runs {
        for i in &r.content {
            if let Inline::Text(s) = i {
                out.push_str(s);
            }
        }
    }
    out
}

/// Click-to-point (own-render only): resolve a page-space click to the top-level block under it, in
/// own-render px geometry. Unlike [`image_at`]/[`table_at`] this resolves PARAGRAPHS too. `None` only
/// when the page has no placed blocks.
pub fn own_hit_test(doc: &SemanticDoc, page: u32, x: f64, y: f64) -> Option<BlockHitDto> {
    own_hit_test_placed(doc, &place(doc, &[]), page, x, y)
}

/// [`own_hit_test`] measured with CALLER-INJECTED font bytes (issue 022) — the wasm/web path so the
/// click-to-point geometry agrees with the injected-metric SVG. Empty slice → identical to
/// [`own_hit_test`].
pub fn own_hit_test_with(
    doc: &SemanticDoc,
    page: u32,
    x: f64,
    y: f64,
    injected: &[(String, Vec<u8>)],
) -> Option<BlockHitDto> {
    own_hit_test_placed(doc, &place(doc, injected), page, x, y)
}

/// [`own_hit_test`] against an already-placed document (issue 025 cache surface). Takes BOTH `placed`
/// (geometry) and `doc` (the model text/editable read-back), so the wasm `HwpDoc` can serve every click
/// from its cached `PlacedDoc` while still resolving the paragraph pre-fill text from the live model.
pub fn own_hit_test_placed(
    doc: &SemanticDoc,
    placed: &PlacedDoc,
    page: u32,
    x: f64,
    y: f64,
) -> Option<BlockHitDto> {
    let pg = placed.pages.get(page as usize)?;
    let k = HWPUNIT_PER_PX;
    pg.block_at(x * k, y * k).map(|b| BlockHitDto {
        section: b.section,
        block: b.block,
        kind: match b.kind {
            hwp_typeset::BlockKind::Paragraph => "paragraph",
            hwp_typeset::BlockKind::Table => "table",
            hwp_typeset::BlockKind::Image => "image",
        }
        .into(),
        x: b.x / k,
        y: b.y / k,
        w: b.w / k,
        h: b.h / k,
        text: if b.kind == hwp_typeset::BlockKind::Paragraph {
            model_para_text(doc, b.section, b.block)
        } else {
            String::new()
        },
        editable: b.kind == hwp_typeset::BlockKind::Paragraph
            && model_para_editable(doc, b.section, b.block),
    })
}

/// Marquee (rubber-band) select (own-render only): every top-level block whose placed BAND intersects
/// the page-space rectangle `(x0,y0)-(x1,y1)`, in own-render px geometry. The rectangle corners come in
/// either order (a drag can go up-left); they're normalized here. Additive to [`own_hit_test`] — it uses
/// the SAME `PlacedBlock` bands, but tests full 2-D AABB overlap against the rect (not the point-nearest
/// fallback), so only blocks the box actually crosses are returned. One [`BlockHitDto`] per distinct
/// `(section, block)` (a block appears once per page). Empty vec when nothing intersects (never `None`).
///
/// Units mirror [`own_hit_test`]: the rect is in own-render px (= HWPUNIT/75, page-local), converted to
/// place_doc HWPUNIT at the boundary; the returned boxes are back in px. Multi-page marquee is out of
/// scope — the caller clips the rect to the start page and queries that page only.
pub fn blocks_in_rect(
    doc: &SemanticDoc,
    page: u32,
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
) -> Vec<BlockHitDto> {
    blocks_in_rect_placed(doc, &place(doc, &[]), page, x0, y0, x1, y1)
}

/// [`blocks_in_rect`] measured with CALLER-INJECTED font bytes (issue 022) — the wasm/web path so the
/// marquee geometry agrees with the injected-metric SVG. Empty slice → identical to [`blocks_in_rect`].
pub fn blocks_in_rect_with(
    doc: &SemanticDoc,
    page: u32,
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
    injected: &[(String, Vec<u8>)],
) -> Vec<BlockHitDto> {
    blocks_in_rect_placed(doc, &place(doc, injected), page, x0, y0, x1, y1)
}

/// [`blocks_in_rect`] against an already-placed document (issue 025 cache surface) — the marquee path.
/// The wasm `HwpDoc` calls this with its cached `PlacedDoc` on pointer-up so a rubber-band select does
/// not re-typeset. `doc` is still needed for each block's model text/editable read-back.
pub fn blocks_in_rect_placed(
    doc: &SemanticDoc,
    placed: &PlacedDoc,
    page: u32,
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
) -> Vec<BlockHitDto> {
    let Some(pg) = placed.pages.get(page as usize) else {
        return Vec::new();
    };
    let k = HWPUNIT_PER_PX;
    // Normalize the (possibly reversed) corners, then px → HWPUNIT (place_doc space).
    let (rx0, rx1) = (x0.min(x1) * k, x0.max(x1) * k);
    let (ry0, ry1) = (y0.min(y1) * k, y0.max(y1) * k);
    let mut seen: std::collections::BTreeSet<(usize, usize)> = std::collections::BTreeSet::new();
    let mut out: Vec<BlockHitDto> = Vec::new();
    for b in &pg.blocks {
        // 2-D AABB overlap: the band [b.x, b.x+b.w] × [b.y, b.y+b.h] intersects the rect.
        let overlaps = b.x <= rx1 && b.x + b.w >= rx0 && b.y <= ry1 && b.y + b.h >= ry0;
        if !overlaps {
            continue;
        }
        if !seen.insert((b.section, b.block)) {
            continue; // one chip per block even if it somehow bands twice on a page
        }
        let kind = match b.kind {
            hwp_typeset::BlockKind::Paragraph => "paragraph",
            hwp_typeset::BlockKind::Table => "table",
            hwp_typeset::BlockKind::Image => "image",
        };
        out.push(BlockHitDto {
            section: b.section,
            block: b.block,
            kind: kind.into(),
            x: b.x / k,
            y: b.y / k,
            w: b.w / k,
            h: b.h / k,
            text: if b.kind == hwp_typeset::BlockKind::Paragraph {
                model_para_text(doc, b.section, b.block)
            } else {
                String::new()
            },
            editable: b.kind == hwp_typeset::BlockKind::Paragraph
                && model_para_editable(doc, b.section, b.block),
        });
    }
    out
}

/// One step of a descending `CellPath` (issue 064 Tier-2) — the FE↔Rust wire twin of
/// `hwp_typeset::CellAddr`. `block` is a block index (top-level: the section block index; deeper: the
/// `Block::Table`'s index INSIDE the previous cell); `(row, col)` is that table's `edit_target` cell
/// address. `Deserialize` too (the `SetTableCell`/`SetTableCellRuns` write path carries a path back).
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct CellAddrDto {
    pub block: usize,
    pub row: usize,
    pub col: usize,
}

impl From<&hwp_typeset::CellAddr> for CellAddrDto {
    fn from(a: &hwp_typeset::CellAddr) -> Self {
        CellAddrDto {
            block: a.block,
            row: a.row,
            col: a.col,
        }
    }
}

/// Walk a descending `CellPath` from `section`'s blocks to the LEAF cell (issue 064 Tier-2). Level 0
/// resolves `section.blocks[path[0].block].edit_target()` (unwrapping a 자가진단표 frame wrapper — the
/// SAME unwrap the top-level render does); each deeper level indexes the RAW `Block::Table` at
/// `blocks[addr.block]` inside the previous cell (mirroring `place_nested_table`, which draws nested
/// tables un-unwrapped). A length-1 path is exactly the plain top-level cell → 100% back-compat. `None`
/// when any step doesn't resolve (bad index / not-a-table / covered cell).
fn resolve_cell_path<'a>(
    doc: &'a SemanticDoc,
    section: usize,
    path: &[CellAddrDto],
) -> Option<&'a hwp_model::prelude::Cell> {
    use hwp_model::prelude::Block;
    let sec = doc.sections.get(section)?;
    let (first, rest) = path.split_first()?;
    let Block::Table(t) = sec.blocks.get(first.block)? else {
        return None;
    };
    let t = t.edit_target(); // level 0: unwrap a 1×1 frame wrapper, as place_doc did
    let mut cell = t
        .cells
        .iter()
        .find(|c| c.active && c.row == first.row && c.col == first.col)?;
    for addr in rest {
        let Block::Table(nt) = cell.blocks.get(addr.block)? else {
            return None;
        };
        // Deeper levels: RAW nested table (no edit_target) — matches place_nested_table's drawn coords.
        cell = nt
            .cells
            .iter()
            .find(|c| c.active && c.row == addr.row && c.col == addr.col)?;
    }
    Some(cell)
}

/// The table CELL the user double-clicked: its table anchor `(section, block)`, the cell `(row, col)`,
/// the table's `(rows, cols)`, the cell's CURRENT text, and its PX box (own SVG space).
#[derive(serde::Serialize)]
pub struct CellHitDto {
    pub section: usize,
    pub block: usize,
    pub row: usize,
    pub col: usize,
    pub rows: usize,
    pub cols: usize,
    pub text: String,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    /// True when the resolved LEAF cell contains a NESTED table (`Block::Table` among its blocks). With
    /// Tier-2 a nested cell is EDITABLE (via `path`), so the UI no longer refuses it — this flag now just
    /// tells a consumer the cell has a further nested grid inside (the deepest reachable level reads
    /// `false`). Retained for back-compat with Tier-1 consumers.
    pub nested: bool,
    /// The DESCENDING `CellPath` to this (possibly nested) cell (issue 064 Tier-2). Level 0 is the
    /// top-level table cell; each deeper entry indexes the nested `Block::Table` inside the previous
    /// cell. A length-1 path equals the flat `(section, block, row, col)` above (the leaf) → 100%
    /// back-compat for a non-nested doc. The write path (`SetTableCellRuns` + `Op::SetTableCell`) walks
    /// this to reach the LEAF cell.
    pub path: Vec<CellAddrDto>,
}

/// Join a table cell's paragraphs into plain text — multiple paragraphs joined with '\n' so a
/// multi-line cell reads back readably (the layout engine renders a '\n' inside a run as a forced line
/// break, so an edit round-trips). The SHARED readback used by both the cell-hit chip
/// ([`table_cell_at_placed`], via the resolved leaf cell) and the AI grid ([`table_grid`]).
pub fn cell_plain_text(cell: &hwp_model::prelude::Cell) -> String {
    use hwp_model::prelude::Inline;
    let mut paras: Vec<String> = Vec::new();
    for (_, p) in cell.lines() {
        let mut line = String::new();
        for r in &p.runs {
            for i in &r.content {
                if let Inline::Text(s) = i {
                    line.push_str(s);
                }
            }
        }
        paras.push(line);
    }
    paras.join("\n")
}

// (issue 064 Tier-2) The cell's text + nested-table flag are now read straight off the LEAF cell that
// `resolve_cell_path` returns (see `table_cell_at_placed`), so the earlier level-0-only `model_cell_text`
// / `model_cell_has_nested_table` helpers are gone — the path reaches nested cells the flat lookup missed.

/// One ACTIVE (uncovered) cell of a marked table's grid (issue 066): its MODEL-GLOBAL `(row, col)`
/// address + current plain text. The address is the SAME space [`hwp_ops::Op::SetTableCell`] writes
/// (see [`table_grid`] §좌표계), so an AI fill/target lands on the intended cell.
#[derive(serde::Serialize)]
pub struct GridCellDto {
    pub row: usize,
    pub col: usize,
    pub text: String,
    /// #441 — merge extent (1 = not merged).
    pub row_span: usize,
    pub col_span: usize,
    /// #441 — the cell background `#RRGGBB` (its borderFill brush / an op-set shade), `None` = none.
    pub fill: Option<String>,
    /// #441 — the cell's stored width in HWPUNIT (`<hp:cellSz width>`), `None` = unknown (a cell
    /// an op created without a width — the table's `col_widths` grid applies).
    pub width: Option<i32>,
}

/// The full cell grid of the table BLOCK at `(section, block)` — its `rows`×`cols` plus every ACTIVE
/// (uncovered) cell's `(row, col, text)`, read straight from the MODEL (no placement, no fonts). The
/// doc-context source for vibe table editing (issue 066): the model needs to SEE each cell's address +
/// current text (which are label cells, which are blank) to fill or target cells correctly — the thin
/// anchor-only context (`text=""`) left it blind, so "표 채워줘" produced zero edits.
///
/// §좌표계 정합 (issue 066 §함정): unwraps via `edit_target()` (a 1×1 프레임 wrapper 자가진단표 → the
/// inner table), the SAME unwrapping `SetTableCell` / `resolve_cell_path` / `table_col_boundaries` do, so
/// the `(row, col)` the model READS here equals the address an edit WRITES. Rows/cols are MODEL-GLOBAL:
/// split-table fragments are a placement concept and never enter here (the model table carries every
/// row), so this is fragment-free by construction. Covered/merged slots are ABSENT — only their origin
/// cell (which holds the text) is listed, exactly like the coverage the edit ops see. Returns `None`
/// when `(section, block)` is out of range or the block is not a table.
#[derive(serde::Serialize)]
pub struct TableGridDto {
    pub section: usize,
    pub block: usize,
    pub rows: usize,
    pub cols: usize,
    pub cells: Vec<GridCellDto>,
    /// #441 — per-column widths in HWPUNIT (`cols` entries), empty when unknown.
    pub col_widths: Vec<i32>,
}

/// Read the cell grid of the table block at `(section, block)` for the AI doc-context (issue 066). See
/// [`TableGridDto`] for the coordinate contract. Pure model read — no geometry, so it is cheap and
/// works identically on binary `.hwp` and HWPX.
pub fn table_grid(doc: &SemanticDoc, section: usize, block: usize) -> Option<TableGridDto> {
    use hwp_model::prelude::Block;
    let sec = doc.sections.get(section)?;
    let Block::Table(t) = sec.blocks.get(block)? else {
        return None;
    };
    let t = t.edit_target(); // frame wrapper (자가진단표) → the inner table SetTableCell edits
    let (rows, cols) = (t.rows.max(1), t.cols.max(1));
    let cells = t
        .cells
        .iter()
        .filter(|c| c.active && c.row < rows && c.col < cols)
        .map(|c| GridCellDto {
            row: c.row,
            col: c.col,
            text: cell_plain_text(c),
            row_span: c.row_span.max(1),
            col_span: c.col_span.max(1),
            fill: c.shade_color.map(|col| col.to_hex()),
            width: c.width.filter(|&w| w > 0),
        })
        .collect();
    Some(TableGridDto {
        section,
        block,
        rows,
        cols,
        cells,
        col_widths: if t.col_widths.len() == cols {
            t.col_widths.clone()
        } else {
            Vec::new()
        },
    })
}

/// Click-to-edit (own-render only): the table cell under a page-space double-click, in own-render px
/// geometry. `None` when the point isn't over any table cell.
pub fn table_cell_at(doc: &SemanticDoc, page: u32, x: f64, y: f64) -> Option<CellHitDto> {
    table_cell_at_placed(doc, &place(doc, &[]), page, x, y)
}

/// [`table_cell_at`] against an already-placed document (issue 025 cache surface). Takes BOTH `placed`
/// (geometry) and `doc` (the cell text read-back), so the wasm `HwpDoc` serves cell-marking clicks from
/// its cached `PlacedDoc`. `row`/`col` stay MODEL-GLOBAL (do NOT re-add `first_row` on a split fragment).
pub fn table_cell_at_placed(
    doc: &SemanticDoc,
    placed: &PlacedDoc,
    page: u32,
    x: f64,
    y: f64,
) -> Option<CellHitDto> {
    let pg = placed.pages.get(page as usize)?;
    let k = HWPUNIT_PER_PX;
    let (hx, hy) = (x * k, y * k); // px click → HWPUNIT
                                   // Topmost table containing the point, then the cell within it.
    let t = pg
        .tables
        .iter()
        .rfind(|t| hx >= t.x && hx <= t.x + t.w && hy >= t.y && hy <= t.y + t.h)?;
    let cell = t.cell_at(hx, hy)?;
    // The full DESCENDING CellPath to this (possibly nested) LEAF cell (issue 064 Tier-2): the placed
    // table's ancestor cells + this table's own `(self_block, row, col)`. For a top-level table `ancestors`
    // is empty and `self_block == block`, so the path is the length-1 `[{block, row, col}]` — 100%
    // back-compat. The topmost `rfind` above already picks the INNERMOST table (its `PlacedTable` was
    // pushed after the outer one), so a click in a nested grid lands on the nested leaf naturally.
    let mut path: Vec<CellAddrDto> = t.ancestors.iter().map(CellAddrDto::from).collect();
    path.push(CellAddrDto {
        block: t.self_block,
        row: cell.row,
        col: cell.col,
    });
    // Read the LEAF cell's text + nested flag straight off the resolved cell (the path walks through
    // nesting; the flat `model_cell_text` only reaches level 0). Fallback keeps the length-1 behavior.
    let leaf = resolve_cell_path(doc, t.section, &path);
    let text = leaf.map(cell_plain_text).unwrap_or_default();
    let nested = leaf
        .map(|c| {
            c.blocks
                .iter()
                .any(|b| matches!(b, hwp_model::prelude::Block::Table(_)))
        })
        .unwrap_or(false);
    Some(CellHitDto {
        section: t.section,
        block: t.block,
        row: cell.row,
        col: cell.col,
        rows: t.rows,
        cols: t.cols,
        text,
        x: cell.x / k,
        y: cell.y / k,
        w: cell.w / k,
        h: cell.h / k,
        nested,
        path,
    })
}

/// [`table_cell_at`] measured with CALLER-INJECTED font bytes (issue 022/023) — the wasm/web path where
/// a registered font changed the pagination, so the CELL geometry MUST agree with the injected-metric
/// SVG (and with `table_at_with`/`own_hit_test_with`) or a click resolves to the wrong cell / misses.
/// 022 added the `_with` metric variants for `table_at`/`own_hit_test`/`blocks_in_rect` but not for the
/// cell hit; this is the missing member of that family (additive — no new geometry logic). Empty slice →
/// byte-identical to [`table_cell_at`]. `row`/`col` remain MODEL-GLOBAL (PlacedCell.row is global even in
/// a split fragment — do NOT re-add `first_row`, issue §좌표계).
pub fn table_cell_at_with(
    doc: &SemanticDoc,
    page: u32,
    x: f64,
    y: f64,
    injected: &[(String, Vec<u8>)],
) -> Option<CellHitDto> {
    table_cell_at_placed(doc, &place(doc, injected), page, x, y)
}

/// The PX box (own SVG space) + page of the cell at `(section, block, row, col)`, looked up BY ADDRESS
/// (not by point) across all pages — so the active-cell ring can be re-placed against FRESH geometry
/// after an edit GROWS the row. `None` if the cell isn't placed (degenerate/covered cell).
#[derive(serde::Serialize)]
pub struct CellBox {
    pub page: u32,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

pub fn table_cell_box(
    doc: &SemanticDoc,
    section: usize,
    block: usize,
    row: usize,
    col: usize,
) -> Option<CellBox> {
    table_cell_box_placed(&place(doc, &[]), section, block, row, col)
}

/// [`table_cell_box`] against an already-placed document (issue 025 cache surface).
pub fn table_cell_box_placed(
    placed: &PlacedDoc,
    section: usize,
    block: usize,
    row: usize,
    col: usize,
) -> Option<CellBox> {
    let k = HWPUNIT_PER_PX;
    for (pi, pg) in placed.pages.iter().enumerate() {
        for t in pg
            .tables
            .iter()
            .filter(|t| t.section == section && t.block == block)
        {
            if let Some(cell) = t.cells.iter().find(|c| c.row == row && c.col == col) {
                return Some(CellBox {
                    page: pi as u32,
                    x: cell.x / k,
                    y: cell.y / k,
                    w: cell.w / k,
                    h: cell.h / k,
                });
            }
        }
    }
    None
}

/// 한 쪽에 놓인 **모든 표 칸**(중첩 표 칸 포함)의 주소 · 칸 글 · PX 사각형 (#511 — 호스트의 「편집 가능 영역 표시」 재료).
/// `block` 은 `CellHitDto` 처럼 바깥 표의 구역 블록 번호, `row`/`col` 은 **그 칸이 속한 표 안의** 모델 전역 좌표(쪽으로 나뉜 표에서도 그대로),
/// `path` 는 바깥 칸부터 내려오는 전체 `CellPath`(최상위 표면 길이 1). 크기가 없는 칸은 뺀다.
#[derive(serde::Serialize)]
pub struct CellBoxItemDto {
    pub section: usize,
    pub block: usize,
    pub row: usize,
    pub col: usize,
    pub path: Vec<CellAddrDto>,
    pub text: String,
    /// #507: editor-space paragraph segment → original block index inside this cell. Retains the
    /// positions of intervening nested tables/objects; multiple newline segments can share one block.
    pub paragraph_blocks: Vec<usize>,
    /// 칸이 **글이 아닌 것**(안쪽 표 · 그림 · 도형 …)을 품고 있다 — `text` 가 비어도 빈 칸이 아니다(래퍼 칸).
    pub objects: bool,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// 칸에 문단 글이 아닌 것이 있나 — 문단이 아닌 블록(표 등) 또는 글이 아닌 인라인(그림 · 수식 …)
fn cell_has_objects(cell: &hwp_model::prelude::Cell) -> bool {
    use hwp_model::prelude::{Block, Inline};
    cell.blocks.iter().any(|b| match b {
        Block::Paragraph(p) => p
            .runs
            .iter()
            .any(|r| r.content.iter().any(|i| !matches!(i, Inline::Text(_)))),
        _ => true,
    })
}

fn cell_paragraph_blocks(cell: &hwp_model::prelude::Cell) -> Vec<usize> {
    use hwp_model::prelude::Inline;
    let mut out = Vec::new();
    for (index, p) in cell.lines() {
        out.push(index);
        for run in &p.runs {
            for inline in &run.content {
                if let Inline::Text(text) = inline {
                    out.extend(text.matches('\n').map(|_| index));
                }
            }
        }
    }
    out
}

/// [`CellBoxItemDto`] 목록 — 이미 놓인 문서(`placed`)에서(쪽 캐시 표면, 조판을 다시 하지 않는다). 쪽이 없으면 빈 목록.
pub fn cell_boxes_placed(doc: &SemanticDoc, placed: &PlacedDoc, page: u32) -> Vec<CellBoxItemDto> {
    let Some(pg) = placed.pages.get(page as usize) else {
        return Vec::new();
    };
    let k = HWPUNIT_PER_PX;
    let mut out = Vec::new();
    for t in &pg.tables {
        for cell in &t.cells {
            if !(cell.w > 0.0 && cell.h > 0.0) {
                continue;
            }
            let path: Vec<CellAddrDto> = t
                .leaf_path(cell.row, cell.col)
                .iter()
                .map(CellAddrDto::from)
                .collect();
            let leaf = resolve_cell_path(doc, t.section, &path);
            let text = leaf.map(cell_plain_text).unwrap_or_default();
            let objects = leaf.map(cell_has_objects).unwrap_or(false);
            out.push(CellBoxItemDto {
                section: t.section,
                block: t.block,
                row: cell.row,
                col: cell.col,
                path,
                text,
                paragraph_blocks: leaf.map(cell_paragraph_blocks).unwrap_or_default(),
                objects,
                x: cell.x / k,
                y: cell.y / k,
                w: cell.w / k,
                h: cell.h / k,
            });
        }
    }
    out
}

// ---- Cell-addressed caret (issue 053 — CARET-GAP §5 P1) ----------------------------------------

/// Cell-addressed caret rect DTO (own-render PX + the 0-based page the owning fragment landed on).
/// Geometry comes from the SAME `place_doc` output the visible SVG was drawn from, so the caret can
/// never drift from the screen (bypasses the own-render↔rhwp page divergence, CARET-GAP §3†).
#[derive(serde::Serialize)]
pub struct CellCaretDto {
    pub page: u32,
    pub x: f64,
    pub top: f64,
    pub height: f64,
}

/// A click resolved to a CELL TEXT caret target (own-render PX): the cell address `(section, block,
/// row, col)` (row/col MODEL-GLOBAL), the paragraph ordinal `para` among the cell's paragraphs (the
/// SAME order [`block_runs`] joins with "\n"), the char `offset` within it, `para_len` (the clamp
/// bound), and the caret geometry at the resolved offset.
#[derive(serde::Serialize)]
pub struct CellTextHitDto {
    pub section: usize,
    pub block: usize,
    /// Flat leaf `(row, col)` for a depth-1 hit. Omitted on a nested hit (issue #48 R2) so a
    /// consumer cannot treat outer-table coords as the edit target.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub row: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub col: Option<usize>,
    pub para: usize,
    pub offset: usize,
    pub para_len: usize,
    pub caret: CellCaretDto,
    /// Descending `CellPath` for a nested leaf. Omitted on depth-1 so existing JSON stays the
    /// six-field 053 shape (additive, issue #48 A2).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<Vec<CellAddrDto>>,
}

fn cell_caret_dto(r: hwp_typeset::CellCaretRect) -> CellCaretDto {
    let k = HWPUNIT_PER_PX;
    CellCaretDto {
        page: r.page as u32,
        x: r.x / k,
        top: r.top / k,
        height: r.height / k,
    }
}

/// Cell-addressed caret rect (issue 053): the caret geometry at `(section, block, row, col, para,
/// offset)` in own-render PX, or `None` when the address doesn't resolve (018 null policy). A
/// past-end `offset` CLAMPS to the paragraph end and returns a rect — never `None` for it.
pub fn cell_caret_rect(
    doc: &SemanticDoc,
    section: usize,
    block: usize,
    row: usize,
    col: usize,
    para: usize,
    offset: usize,
) -> Option<CellCaretDto> {
    let fonts = own_render_fonts();
    let placed = hwp_typeset::place_doc(doc, fonts.as_ref());
    cell_caret_rect_placed(
        doc,
        &placed,
        fonts.as_ref(),
        section,
        block,
        row,
        col,
        para,
        offset,
    )
}

/// [`cell_caret_rect`] against an already-placed document (issue 025 cache surface). Pass the SAME
/// `fonts` provider `placed` was built with (advance re-derivation must match the drawn glyphs).
#[allow(clippy::too_many_arguments)]
pub fn cell_caret_rect_placed(
    doc: &SemanticDoc,
    placed: &PlacedDoc,
    fonts: &dyn hwp_model::prelude::FontMetricsProvider,
    section: usize,
    block: usize,
    row: usize,
    col: usize,
    para: usize,
    offset: usize,
) -> Option<CellCaretDto> {
    hwp_typeset::cell_caret_rect(doc, placed, fonts, section, block, row, col, para, offset)
        .map(cell_caret_dto)
}

/// Per-cell FIT report (#347 / #613) of a table, in own-render PX (lengths ÷ [`HWPUNIT_PER_PX`]).
/// On exact-height (`fixed: true`) tables (`.hwp` tables with stored line extents, or
/// `fixed_row_heights` tables whose row heights were explicitly edited), `overflow` ⇔ the content
/// needs more than `available_height`, so our render clips it and the caller can re-write the cell
/// shorter. HWPX `<hp:tbl noAdjust="1">` tables without stored lines treat declared heights as a
/// floor (#613), so rows grow to fit and report `fixed: false, overflow: false`.
/// `line_capacity`/`chars_per_line` size a rewrite in the cell's first-paragraph style.
#[derive(serde::Serialize, Clone, Debug, PartialEq)]
pub struct CellFitDto {
    pub row: usize,
    pub col: usize,
    pub row_span: usize,
    pub col_span: usize,
    pub page: u32,
    pub width: f64,
    pub height: f64,
    pub text_width: f64,
    pub available_height: f64,
    pub content_height: f64,
    pub lines: usize,
    pub line_advance: f64,
    pub line_capacity: usize,
    pub chars_per_line: usize,
    pub fixed: bool,
    pub overflow: bool,
}

/// Per-page body usage (#347), own-render PX: `used_height` = body top → lowest placed block.
#[derive(serde::Serialize, Clone, Debug, PartialEq)]
pub struct PageUsageDto {
    pub page: u32,
    pub body_height: f64,
    pub used_height: f64,
}

/// [`hwp_typeset::table_cell_fits`] over the CACHED placement, converted to px. `None` when
/// `(section, block)` is not a placed table (018 null policy).
pub fn table_cell_fits_placed(
    doc: &SemanticDoc,
    placed: &PlacedDoc,
    fonts: &dyn hwp_model::prelude::FontMetricsProvider,
    section: usize,
    block: usize,
) -> Option<Vec<CellFitDto>> {
    let k = HWPUNIT_PER_PX;
    let fits = hwp_typeset::table_cell_fits(doc, placed, fonts, section, block)?;
    Some(
        fits.into_iter()
            .map(|f| CellFitDto {
                row: f.row,
                col: f.col,
                row_span: f.row_span,
                col_span: f.col_span,
                page: f.page as u32,
                width: f.width / k,
                height: f.height / k,
                text_width: f.text_width / k,
                available_height: f.available_height / k,
                content_height: f.content_height / k,
                lines: f.lines,
                line_advance: f.line_advance / k,
                line_capacity: f.line_capacity,
                chars_per_line: f.chars_per_line,
                fixed: f.fixed,
                overflow: f.overflow,
            })
            .collect(),
    )
}

/// [`hwp_typeset::page_usage`] over the CACHED placement, converted to px.
pub fn page_usage_placed(placed: &PlacedDoc) -> Vec<PageUsageDto> {
    let k = HWPUNIT_PER_PX;
    hwp_typeset::page_usage(placed)
        .into_iter()
        .map(|u| PageUsageDto {
            page: u.page as u32,
            body_height: u.body_height / k,
            used_height: u.used_height / k,
        })
        .collect()
}

/// Path-addressed twin of [`cell_caret_rect_placed`] (issue #48). Length-1 delegates to the
/// flat 053 lane (A2).
pub fn cell_caret_rect_path_placed(
    doc: &SemanticDoc,
    placed: &PlacedDoc,
    fonts: &dyn hwp_model::prelude::FontMetricsProvider,
    section: usize,
    path: &[CellAddrDto],
    para: usize,
    offset: usize,
) -> Option<CellCaretDto> {
    let addrs: Vec<hwp_typeset::CellAddr> = path
        .iter()
        .map(|a| hwp_typeset::CellAddr {
            block: a.block,
            row: a.row,
            col: a.col,
        })
        .collect();
    hwp_typeset::cell_caret_rect_path(doc, placed, fonts, section, &addrs, para, offset)
        .map(cell_caret_dto)
}

/// Cell text hit (issue 053): resolve a PAGE-LOCAL px click to the cell-text caret target under it —
/// the cell-addressed twin of the NodeId `HitTest`, covering the `in_cell → node:None` gap
/// (docs/CARET-GAP.md §2). `None` off any table cell (018 null policy).
pub fn cell_text_hit(doc: &SemanticDoc, page: u32, x: f64, y: f64) -> Option<CellTextHitDto> {
    let fonts = own_render_fonts();
    let placed = hwp_typeset::place_doc(doc, fonts.as_ref());
    cell_text_hit_placed(doc, &placed, fonts.as_ref(), page, x, y)
}

/// [`cell_text_hit`] against an already-placed document (issue 025 cache surface). Pass the SAME
/// `fonts` provider `placed` was built with.
pub fn cell_text_hit_placed(
    doc: &SemanticDoc,
    placed: &PlacedDoc,
    fonts: &dyn hwp_model::prelude::FontMetricsProvider,
    page: u32,
    x: f64,
    y: f64,
) -> Option<CellTextHitDto> {
    let k = HWPUNIT_PER_PX;
    hwp_typeset::cell_text_hit(doc, placed, fonts, page as usize, x * k, y * k).map(|h| {
        let nested = h.path.len() > 1;
        CellTextHitDto {
            section: h.section,
            block: h.block,
            row: if nested { None } else { Some(h.row) },
            col: if nested { None } else { Some(h.col) },
            para: h.para,
            offset: h.offset,
            para_len: h.para_len,
            caret: cell_caret_dto(h.caret),
            path: if nested {
                Some(h.path.iter().map(CellAddrDto::from).collect())
            } else {
                None
            },
        }
    })
}

// ---- Tick boxes (확인란 글머리표) ---------------------------------------------------------------

/// The tick box under a click: the address `SetParagraphShape` takes to turn it on or off, whether it is on,
/// and the mark's box in own-render px.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct TickBoxDto {
    pub section: usize,
    /// The paragraph, or the top-level table that holds it.
    pub block: usize,
    /// The cell, outer to inner. `None` in the body.
    pub path: Option<Vec<CellAddrDto>>,
    /// The paragraph's block number in that cell. `None` in the body.
    pub para: Option<usize>,
    pub checked: bool,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// How far outside its mark a click still means the box, px.
const TICK_BOX_REACH: f64 = 2.0;

/// The tick box at PAGE-LOCAL px `(x, y)`, or `None` (018). A mark is no text, so the text hits
/// ([`cell_text_hit_placed`], [`body_text_hit_placed`]) answer the caret after it.
pub fn tick_box_at_placed(
    doc: &SemanticDoc,
    placed: &PlacedDoc,
    fonts: &dyn hwp_model::prelude::FontMetricsProvider,
    page: u32,
    x: f64,
    y: f64,
) -> Option<TickBoxDto> {
    use hwp_model::prelude::{Block, ParaBullet, Paragraph};
    let bullet = |p: &Paragraph| -> Option<&ParaBullet> {
        doc.para_shapes
            .get(p.para_shape)?
            .bullet
            .as_deref()
            .filter(|b| b.is_tick_box())
    };
    // The caret before the paragraph's first character stands where its text starts: the mark is one
    // `ParagraphHead::width` to the left.
    let mark_box = |p: &Paragraph, caret_x: f64, top: f64, height: f64| {
        let head = hwp_typeset::paragraph_head(p, doc, fonts);
        (
            caret_x - head.width / HWPUNIT_PER_PX,
            top,
            head.mark / HWPUNIT_PER_PX,
            height,
        )
    };
    let inside = |(bx, by, bw, bh): (f64, f64, f64, f64)| {
        x >= bx - TICK_BOX_REACH && x <= bx + bw + TICK_BOX_REACH && y >= by && y <= by + bh
    };
    if let Some(hit) = cell_text_hit_placed(doc, placed, fonts, page, x, y) {
        let path = hit.path.unwrap_or_else(|| {
            vec![CellAddrDto {
                block: hit.block,
                row: hit.row.unwrap_or(0),
                col: hit.col.unwrap_or(0),
            }]
        });
        let cell = resolve_cell_path(doc, hit.section, &path)?;
        // The caret counts the cell's lines of text: a paragraph is one more than its own line breaks.
        let mut line = 0;
        for (para, p) in cell.lines() {
            let breaks = p
                .runs
                .iter()
                .flat_map(|r| &r.content)
                .map(|i| match i {
                    hwp_model::prelude::Inline::Text(t) => t.matches('\n').count(),
                    _ => 0,
                })
                .sum::<usize>();
            let at = line;
            line += breaks + 1;
            let Some(bullet) = bullet(p) else { continue };
            let Some(caret) =
                cell_caret_rect_path_placed(doc, placed, fonts, hit.section, &path, at, 0)
            else {
                continue;
            };
            let mark = mark_box(p, caret.x, caret.top, caret.height);
            if caret.page == page && inside(mark) {
                return Some(TickBoxDto {
                    section: hit.section,
                    block: path[0].block,
                    path: Some(path),
                    para: Some(para),
                    checked: bullet.checked,
                    x: mark.0,
                    y: mark.1,
                    w: mark.2,
                    h: mark.3,
                });
            }
        }
        return None;
    }
    let hit = own_hit_test_placed(doc, placed, page, x, y)?;
    let Some(Block::Paragraph(p)) = doc.sections.get(hit.section)?.blocks.get(hit.block) else {
        return None;
    };
    let bullet = bullet(p)?;
    let caret = body_caret_rect_placed(doc, placed, fonts, page, hit.section, hit.block, 0)?;
    let mark = mark_box(p, caret.x, caret.y, caret.h);
    inside(mark).then_some(TickBoxDto {
        section: hit.section,
        block: hit.block,
        path: None,
        para: None,
        checked: bullet.checked,
        x: mark.0,
        y: mark.1,
        w: mark.2,
        h: mark.3,
    })
}

// ---- Body-paragraph caret (own-render PlacedGlyph authority) ----------------------------------

/// Body-paragraph caret rect in own-render PX. `w == 0`: the engine defines the DOCUMENT caret as a
/// zero-width insertion boundary; the host chooses its device-pixel stroke width. `page` is included
/// because one top-level paragraph can split across pages. `y`/`h` are the line box (not the glyph
/// ink box), matching the own typesetter's `LineSeg`.
#[derive(serde::Serialize)]
pub struct BodyCaretDto {
    pub page: u32,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// A PAGE-LOCAL click resolved to an editable top-level body paragraph. `offset` and `para_len` are
/// Unicode-scalar counts in the SAME model text space `SetParagraphRuns` edits. `caret` is the
/// PAGE-LOCAL visual-affinity result, included like [`CellTextHitDto`] so a click needs no second
/// layout query. At a wrapped line end it remains on the clicked upstream line; the address-based
/// [`body_caret_rect`] uses canonical downstream affinity for that same boundary.
#[derive(serde::Serialize)]
pub struct BodyTextHitDto {
    pub section: usize,
    pub block: usize,
    pub offset: usize,
    pub para_len: usize,
    pub caret: BodyCaretDto,
}

#[derive(Clone, Debug)]
struct BodyCharGeom {
    offset: usize,
    x: f64,
    advance: f64,
}

#[derive(Clone, Debug)]
struct BodyLineGeom {
    page: usize,
    start: usize,
    end: usize,
    x0: f64,
    end_x: f64,
    top: f64,
    height: f64,
    chars: Vec<BodyCharGeom>,
}

#[derive(Debug)]
struct BodyParagraphGeom {
    section: usize,
    block: usize,
    para_len: usize,
    lines: Vec<BodyLineGeom>,
}

fn body_model_paragraph(
    doc: &SemanticDoc,
    section: usize,
    block: usize,
) -> Option<&hwp_model::prelude::Paragraph> {
    use hwp_model::prelude::Block;
    if !model_para_editable(doc, section, block) {
        return None;
    }
    match doc.sections.get(section)?.blocks.get(block)? {
        Block::Paragraph(p) if !p.is_table_anchor => Some(p),
        _ => None,
    }
}

/// Flatten a simple paragraph into the model chars the edit ops address, retaining each char's run
/// shape so the fallback advance can be obtained from the PUBLIC `layout_paragraph` truth without
/// copying its private script/old-Hangul/spacing rules into this facade.
fn body_model_chars(p: &hwp_model::prelude::Paragraph) -> Vec<(char, usize)> {
    use hwp_model::prelude::Inline;
    let mut out = Vec::new();
    for run in &p.runs {
        for inline in &run.content {
            if let Inline::Text(text) = inline {
                out.extend(text.chars().map(|ch| (ch, run.char_shape)));
            }
        }
    }
    out
}

/// One flow slot of a body paragraph as `layout_paragraph` counts them (#542): a model char (its offset)
/// or an object, which takes a slot and its advance but no model offset.
enum BodySlot {
    Char(usize),
    Object(f64),
}

/// The paragraph's layout slots in flow order — text one per char, objects by
/// [`hwp_typeset::inline_object_slot`], the same rule `layout_paragraph` breaks lines on.
fn body_layout_slots(p: &hwp_model::prelude::Paragraph) -> Vec<BodySlot> {
    use hwp_model::prelude::Inline;
    let mut out = Vec::new();
    let mut model = 0usize;
    for run in &p.runs {
        for inline in &run.content {
            match inline {
                Inline::Text(text) => {
                    for _ in text.chars() {
                        out.push(BodySlot::Char(model));
                        model += 1;
                    }
                }
                other => {
                    if let Some((advance, _)) = hwp_typeset::inline_object_slot(other) {
                        out.push(BodySlot::Object(advance));
                    }
                }
            }
        }
    }
    out
}

/// Exact one-char advance from the existing public typesetter. This deliberately avoids a second
/// width implementation in hwp-session: `layout_paragraph` already applies substitution, per-script
/// 장평/자간 and the caller's font provider. Callers memoize by `(char_shape, char)`.
fn body_char_advance(
    doc: &SemanticDoc,
    fonts: &dyn hwp_model::prelude::FontMetricsProvider,
    char_shape: usize,
    ch: char,
) -> f64 {
    use hwp_model::prelude::{Inline, Paragraph, Run};
    if ch == '\n' {
        return 0.0;
    }
    let probe = Paragraph {
        // No paragraph style: even style 0 can right-align the glyph's box (#667).
        para_shape: usize::MAX,
        runs: vec![Run {
            char_shape,
            content: vec![Inline::Text(ch.to_string())],
            ..Default::default()
        }],
        ..Default::default()
    };
    hwp_typeset::layout_paragraph(&probe, doc, f64::MAX / 4.0, fonts)
        .first()
        .map(|l| l.horz_size.max(0.0))
        .unwrap_or(0.0)
}

/// Build the body paragraph's addressable line/char geometry. The VISIBLE-char positions come from
/// `PlacedGlyph` (the same cached placement the SVG lowers), while public `layout_paragraph` supplies
/// line boundaries and the otherwise-unplaced ASCII space/tab/newline advances. A renderer backend
/// may therefore change its SVG markup freely without changing this API.
///
/// A paragraph split across pages is aligned as ONE model stream: offsets remain global, and every
/// line records its owning page. An empty paragraph still has the one zero-width line emitted by
/// `layout_paragraph`, yielding a real caret at its placed block band. Any provenance/count mismatch
/// returns `None` (018: no caret is safer than a wrong caret).
fn body_paragraph_geom(
    doc: &SemanticDoc,
    placed: &PlacedDoc,
    fonts: &dyn hwp_model::prelude::FontMetricsProvider,
    section: usize,
    block: usize,
) -> Option<BodyParagraphGeom> {
    use hwp_model::prelude::HorizontalAlign;
    use std::collections::HashMap;

    let p = body_model_paragraph(doc, section, block)?;
    let chars = body_model_chars(p);
    // #542: a line's `text_pos` counts LAYOUT slots, and an object (a 글자처럼 취급 도형) takes a slot
    // that is no model char. Map slots back: `model_at[k]` = model chars before slot `k`.
    let slots = body_layout_slots(p);
    let model_at: Vec<usize> = std::iter::once(0)
        .chain(slots.iter().scan(0usize, |model, slot| {
            if matches!(slot, BodySlot::Char(_)) {
                *model += 1;
            }
            Some(*model)
        }))
        .collect();
    if model_at.last().copied() != Some(chars.len()) {
        return None;
    }

    let mut bands = Vec::new();
    for (page, pg) in placed.pages.iter().enumerate() {
        for band in &pg.blocks {
            if band.section == section
                && band.block == block
                && band.kind == hwp_typeset::BlockKind::Paragraph
            {
                bands.push((page, band));
            }
        }
    }
    let (first_page, first_band) = bands.first().copied()?;
    // Contract lifted from the current JS workaround's `emptyParaBoxes`: a TRULY EMPTY paragraph
    // gets one band-based line. Whitespace-only paragraphs must continue through layout_paragraph:
    // spaces/tabs have real advances, '\n' creates lines/pages, and U+3000 has a PlacedGlyph.
    if chars.is_empty() {
        // place_doc may leave a zero-height page-bottom ghost band when it defers the whole paragraph
        // to the next page. `emptyParaBoxes` rejects that band (`h <= 0`) and resolves the real
        // positive-height fragment, so lift the same rule into the engine contract.
        let (empty_page, empty_band) = bands.iter().copied().find(|(_, band)| band.h > 0.0)?;
        // #542 — a floating 「자리 차지」 도형 stretches the paragraph's band to its own height; the caret is
        // still the one empty line (the band absorbs the line, it does not grow it).
        // 글머리표 — typing starts after the mark.
        let text_x = empty_band.x + hwp_typeset::paragraph_head(p, doc, fonts).width;
        let height = if hwp_typeset::floating_flow_band(p).is_some() {
            hwp_typeset::layout_paragraph(p, doc, empty_band.w.max(1.0), fonts)
                .first()
                .map_or(empty_band.h, |line| line.vert_size.min(empty_band.h))
        } else {
            empty_band.h
        };
        return Some(BodyParagraphGeom {
            section,
            block,
            para_len: chars.len(),
            lines: vec![BodyLineGeom {
                page: empty_page,
                start: 0,
                end: chars.len(),
                x0: text_x,
                end_x: text_x,
                top: empty_band.y,
                height,
                chars: chars
                    .iter()
                    .enumerate()
                    .map(|(offset, _)| BodyCharGeom {
                        offset,
                        x: text_x,
                        advance: 0.0,
                    })
                    .collect(),
            }],
        });
    }
    let page_setup = &doc.sections.get(section)?.page;
    let (_ml, mt, _setup_body_w, body_h) = hwp_typeset::body_box(page_setup);
    // `PlacedBlock.w` is the exact body width used by place_paragraph. Prefer it so this remains tied
    // to the consumed placement if PageSetup grows another body-box term later.
    let body_w = first_band.w.max(1.0);
    let ps = doc.para_shapes.get(p.para_shape);
    let left = ps.map(|s| s.left_margin).unwrap_or(0).max(0) as f64;
    let indent = ps.map(|s| s.indent).unwrap_or(0) as f64;
    // 글머리표 — the text starts after the mark (`place::indent_of`).
    let head = hwp_typeset::paragraph_head(p, doc, fonts);
    let first_extra = indent.max(-left) + head.width - head.hang;
    let left = left + head.hang;
    // #564 — the same wrap width every walk uses.
    let wrap_w = hwp_typeset::paragraph_wrap_width(p, doc, body_w, fonts);
    let align = ps.map(|s| s.align).unwrap_or_default();
    let laid = hwp_typeset::layout_paragraph(p, doc, wrap_w, fonts);
    if laid.is_empty() {
        return None;
    }

    let mut page = first_page;
    let mut vert = first_band.y - mt;
    let ratio = hwp_typeset::line_spacing_ratio(p, doc);
    let mut advance_cache: HashMap<(usize, char), f64> = HashMap::new();
    let mut out = Vec::with_capacity(laid.len());
    // #542 — a floating 「자리 차지」 도형 moves the text lines it overlaps below it: the same plan
    // place_paragraph follows, so the caret line sits on its placed glyphs.
    let band = hwp_typeset::float_band_plan(p, &laid, ratio, vert, body_h);

    for (li, ls) in laid.iter().enumerate() {
        if let Some(hwp_typeset::FloatBandPlan::Here {
            shift_line: Some(at),
            shift,
            ..
        }) = band
        {
            if li == at {
                vert += shift;
            }
        }
        if vert + ls.vert_size > body_h && vert > 0.0 {
            page += 1;
            vert = 0.0;
        }
        let pg = placed.pages.get(page)?;
        let band = pg.blocks.iter().find(|band| {
            band.section == section
                && band.block == block
                && band.kind == hwp_typeset::BlockKind::Paragraph
        })?;
        let slot_start = ls.text_pos as usize;
        let slot_end = laid
            .get(li + 1)
            .map(|next| next.text_pos as usize)
            .unwrap_or(slots.len())
            .min(slots.len());
        if slot_start > slot_end {
            return None;
        }
        let (start, end) = (model_at[slot_start], model_at[slot_end]);

        let line_indent = left + if li == 0 { first_extra } else { 0.0 };
        let slack =
            (wrap_w - if li == 0 { first_extra.max(0.0) } else { 0.0 } - ls.horz_size).max(0.0);
        let x0 = first_band.x
            + line_indent
            + match align {
                HorizontalAlign::Right => slack,
                HorizontalAlign::Center => slack / 2.0,
                _ => 0.0,
            };
        let expected_top = mt + vert;
        let expected_baseline = expected_top + ls.baseline;
        const EPS: f64 = 0.05;
        let mut glyphs: Vec<&hwp_typeset::PlacedGlyph> = pg
            .glyphs
            .iter()
            .filter(|g| {
                // A 글머리표 is drawn on the line but is no model char.
                g.origin != hwp_typeset::PlacedGlyphOrigin::GeneratedMarker
                    && (g.baseline - expected_baseline).abs() <= EPS
                    && g.x >= band.x - EPS
                    && g.x <= band.x + band.w + EPS
            })
            .collect();
        glyphs.sort_by(|a, b| a.x.total_cmp(&b.x));
        // place_paragraph omits exactly these three chars from PlacedGlyph. Other Unicode whitespace
        // (notably U+3000 full-width space) IS placed and must stay in the one-to-one stream.
        let expected_glyphs = chars[start..end]
            .iter()
            .filter(|(ch, _)| !matches!(*ch, ' ' | '\t' | '\n'))
            .count();
        if glyphs.len() != expected_glyphs {
            return None;
        }

        let top = glyphs
            .first()
            .map(|g| g.baseline - ls.baseline)
            .unwrap_or(expected_top);
        let mut cursor = x0;
        let mut gi = 0usize;
        let mut line_chars = Vec::with_capacity(end - start);
        for slot in &slots[slot_start..slot_end] {
            let offset = match *slot {
                // An object owns no model offset; it only moves the pen (a space after it starts there).
                BodySlot::Object(advance) => {
                    cursor += advance;
                    continue;
                }
                BodySlot::Char(offset) => offset,
            };
            let (ch, shape) = chars[offset];
            let advance = *advance_cache
                .entry((shape, ch))
                .or_insert_with(|| body_char_advance(doc, fonts, shape, ch));
            let x = if matches!(ch, ' ' | '\t' | '\n') {
                cursor
            } else {
                let x = glyphs.get(gi)?.x;
                gi += 1;
                x
            };
            line_chars.push(BodyCharGeom { offset, x, advance });
            cursor = x + advance;
        }
        out.push(BodyLineGeom {
            page,
            start,
            end,
            x0,
            // Alignment can omit trailing spaces or restore the last negative gap.
            // The caret follows the pen through all spaces, stopping before a hard break.
            end_x: cursor,
            top,
            height: ls.vert_size,
            chars: line_chars,
        });
        // The same advance placement uses (#556 — an object line adds spacing from its font size).
        vert += hwp_typeset::line_advance(ls, ratio);
    }

    Some(BodyParagraphGeom {
        section,
        block,
        para_len: chars.len(),
        lines: out,
    })
}

fn body_caret_on_line(line: &BodyLineGeom, offset: usize) -> BodyCaretDto {
    let x = line
        .chars
        .iter()
        .find(|c| c.offset == offset)
        .map(|c| c.x)
        .unwrap_or_else(|| {
            if offset <= line.start {
                line.x0
            } else {
                line.end_x
            }
        });
    BodyCaretDto {
        page: line.page as u32,
        x: x / HWPUNIT_PER_PX,
        y: line.top / HWPUNIT_PER_PX,
        w: 0.0,
        h: line.height / HWPUNIT_PER_PX,
    }
}

fn body_caret_from_geom(geom: &BodyParagraphGeom, offset: usize) -> Option<BodyCaretDto> {
    let offset = offset.min(geom.para_len);
    // The LAST line whose start is at/before the offset wins: an address queried on a wrap boundary
    // has canonical DOWNSTREAM affinity, the same typing-continuation rule as cell_caret_rect.
    let line = geom.lines.iter().rev().find(|line| line.start <= offset)?;
    Some(body_caret_on_line(line, offset))
}

/// Body-paragraph caret rect at `(page, section, block, offset)` in own-render PX. A past-end offset
/// CLAMPS to the paragraph end and still returns a rect. For a page-split paragraph the offset owns
/// exactly one page; asking another page returns `None`. Unknown/non-editable/non-placed addresses
/// also return `None` (018 null policy).
pub fn body_caret_rect(
    doc: &SemanticDoc,
    page: u32,
    section: usize,
    block: usize,
    offset: usize,
) -> Option<BodyCaretDto> {
    let fonts = own_render_fonts();
    let placed = hwp_typeset::place_doc(doc, fonts.as_ref());
    body_caret_rect_placed(doc, &placed, fonts.as_ref(), page, section, block, offset)
}

/// [`body_caret_rect`] against an already-placed document. Pass the SAME `fonts` provider used to
/// build `placed`; the wasm handle does this with its injected-font cache.
#[allow(clippy::too_many_arguments)]
pub fn body_caret_rect_placed(
    doc: &SemanticDoc,
    placed: &PlacedDoc,
    fonts: &dyn hwp_model::prelude::FontMetricsProvider,
    page: u32,
    section: usize,
    block: usize,
    offset: usize,
) -> Option<BodyCaretDto> {
    let geom = body_paragraph_geom(doc, placed, fonts, section, block)?;
    let caret = body_caret_from_geom(&geom, offset)?;
    (caret.page == page).then_some(caret)
}

/// Resolve a PAGE-LOCAL own-render px click to an editable BODY-paragraph target. The point must be
/// vertically INSIDE the paragraph's placed band (unlike `own_hit_test`'s nearest-block fallback), so
/// clicking a margin never leaves a caret in an unrelated paragraph. Within the band, y snaps to the
/// nearest text line and x to the nearest char boundary. Returns `None` for table/image/non-simple
/// paragraphs or an alignment miss (018).
pub fn body_text_hit(doc: &SemanticDoc, page: u32, x: f64, y: f64) -> Option<BodyTextHitDto> {
    let fonts = own_render_fonts();
    let placed = hwp_typeset::place_doc(doc, fonts.as_ref());
    body_text_hit_placed(doc, &placed, fonts.as_ref(), page, x, y)
}

/// [`body_text_hit`] against an already-placed document, using the same placement/font contract as
/// [`body_caret_rect_placed`].
pub fn body_text_hit_placed(
    doc: &SemanticDoc,
    placed: &PlacedDoc,
    fonts: &dyn hwp_model::prelude::FontMetricsProvider,
    page: u32,
    x: f64,
    y: f64,
) -> Option<BodyTextHitDto> {
    let pg = placed.pages.get(page as usize)?;
    let (hx, hy) = (x * HWPUNIT_PER_PX, y * HWPUNIT_PER_PX);
    let band = pg
        .blocks
        .iter()
        .filter(|band| {
            band.kind == hwp_typeset::BlockKind::Paragraph
                && hy >= band.y
                && hy <= band.y + band.h
                && body_model_paragraph(doc, band.section, band.block).is_some()
        })
        .min_by(|a, b| a.h.total_cmp(&b.h))?;
    let geom = body_paragraph_geom(doc, placed, fonts, band.section, band.block)?;
    let line = geom
        .lines
        .iter()
        .filter(|line| line.page == page as usize)
        .min_by(|a, b| {
            let dist = |line: &BodyLineGeom| {
                if hy < line.top {
                    line.top - hy
                } else if hy > line.top + line.height {
                    hy - (line.top + line.height)
                } else {
                    0.0
                }
            };
            dist(a).total_cmp(&dist(b))
        })?;
    let mut offset = line.start;
    for c in &line.chars {
        if hx < c.x + c.advance / 2.0 {
            offset = c.offset;
            break;
        }
        offset = c.offset + 1;
    }
    offset = offset.min(line.end).min(geom.para_len);
    // A hit is page-local. At the right edge of a line, `offset == line.end` can also be the next
    // line's start (possibly on the next page); keep the embedded visual caret on the CLICKED
    // upstream line. `body_caret_rect` intentionally retains canonical downstream affinity.
    let caret = body_caret_on_line(line, offset);
    Some(BodyTextHitDto {
        section: geom.section,
        block: geom.block,
        offset,
        para_len: geom.para_len,
        caret,
    })
}

/// Column-boundary x-positions (PX, own SVG space) of the table at `(section, block)` on `page` — the
/// x's the column-resize handles are drawn on. `cols + 1` absolute px boundaries from the table left to
/// the table right, derived from `column_offsets` so they land exactly on the drawn grid. `None` if the
/// table isn't on the page.
pub fn table_col_boundaries(
    doc: &SemanticDoc,
    page: u32,
    section: usize,
    block: usize,
) -> Option<Vec<f64>> {
    table_col_boundaries_placed(doc, &place(doc, &[]), page, section, block)
}

/// [`table_col_boundaries`] against an already-placed document (issue 025 cache surface). `doc` is still
/// read for the model table's `column_offsets`.
pub fn table_col_boundaries_placed(
    doc: &SemanticDoc,
    placed: &PlacedDoc,
    page: u32,
    section: usize,
    block: usize,
) -> Option<Vec<f64>> {
    let pg = placed.pages.get(page as usize)?;
    let pt = pg
        .tables
        .iter()
        .find(|t| t.section == section && t.block == block)?;
    let hwp_model::prelude::Block::Table(model) = doc
        .sections
        .get(section)
        .and_then(|s| s.blocks.get(block))?
    else {
        return None;
    };
    let model = model.edit_target(); // a frame wrapper (자가진단표) → the inner table the grid drew
    let k = HWPUNIT_PER_PX;
    // column_offsets rescales the model col_widths to the table's drawn width (pt.w), so the boundary
    // x's match the painted grid exactly. Absolute px = (table-left + col_x) / 75.
    let col_x = hwp_typeset::column_offsets(model, pt.w);
    Some(col_x.iter().map(|x| (pt.x + x) / k).collect())
}

/// Row-resize geometry (own-render only) — `rows + 1` absolute px y-boundaries of the `block`-th table
/// on `page`, top→bottom, for the row-height drag handles. `None` when the table isn't on the page.
pub fn table_row_boundaries(
    doc: &SemanticDoc,
    page: u32,
    section: usize,
    block: usize,
) -> Option<Vec<f64>> {
    let fonts = own_render_fonts();
    let placed = hwp_typeset::place_doc(doc, fonts.as_ref());
    table_row_boundaries_placed(doc, &placed, fonts.as_ref(), page, section, block)
}

/// [`table_row_boundaries`] against an already-placed document (issue 025 cache surface). Unlike the
/// other `_placed` queries this ALSO needs the `fonts` provider, because `row_offsets` re-measures the
/// row content heights the same way `place_table` drew them — pass the SAME provider `placed` was built
/// with, or the boundaries won't line up with the painted grid.
pub fn table_row_boundaries_placed(
    doc: &SemanticDoc,
    placed: &PlacedDoc,
    fonts: &dyn hwp_model::prelude::FontMetricsProvider,
    page: u32,
    section: usize,
    block: usize,
) -> Option<Vec<f64>> {
    let pg = placed.pages.get(page as usize)?;
    let pt = pg
        .tables
        .iter()
        .find(|t| t.section == section && t.block == block)?;
    let hwp_model::prelude::Block::Table(model) = doc
        .sections
        .get(section)
        .and_then(|s| s.blocks.get(block))?
    else {
        return None;
    };
    let model = model.edit_target(); // frame wrapper (자가진단표) → the inner table the grid drew
    let k = HWPUNIT_PER_PX;
    // row_offsets measures content (+ any row_heights override) the SAME way place_table draws, so
    // the boundary y's line up with the painted rows. A SPLIT table's `pt` is the per-page FRAGMENT,
    // so slice row_offsets to the fragment's [first_row, last_row] and rebase to the fragment top —
    // otherwise the whole-table rows would be squashed onto one fragment's box. For a single-fragment
    // table (first_row=0, last_row=rows) this is identical to the full set.
    let row_y = hwp_typeset::row_offsets(model, pt.w, doc, fonts);
    let (f, l) = (pt.first_row, pt.last_row);
    if f >= l || l >= row_y.len() {
        return None;
    }
    let base = row_y[f];
    let frag_total = row_y[l] - base;
    let scale = if frag_total > 0.0 {
        pt.h / frag_total
    } else {
        1.0
    };
    Some(
        row_y[f..=l]
            .iter()
            .map(|y| (pt.y + (y - base) * scale) / k)
            .collect(),
    )
}

/// Page geometry in CSS px (own-render only): the page box + the printable-area margins of `page`, for
/// the editor chrome (한글식 모서리 영역 표시 + 줄자). All values are px (HWPUNIT / 75). `None` when the
/// page is out of range.
#[derive(serde::Serialize)]
pub struct PageGeom {
    pub w: f64,
    pub h: f64,
    pub ml: f64,
    pub mt: f64,
    pub mr: f64,
    pub mb: f64,
}

pub fn page_geometry(doc: &SemanticDoc, page: u32) -> Option<PageGeom> {
    page_geometry_placed(&place(doc, &[]), page)
}

/// [`page_geometry`] against an already-placed document (issue 025 cache surface).
pub fn page_geometry_placed(placed: &PlacedDoc, page: u32) -> Option<PageGeom> {
    let pg = placed.pages.get(page as usize)?;
    let k = HWPUNIT_PER_PX;
    Some(PageGeom {
        w: pg.width / k,
        h: pg.height / k,
        ml: pg.margin_left / k,
        mt: pg.margin_top / k,
        mr: pg.margin_right / k,
        mb: pg.margin_bottom / k,
    })
}

// ---- Character-format / styled-run reads ------------------------------------------------------

/// The CURRENT character format of a target's first run — so the manual format bar can show + toggle
/// the right state. `None` if the target/run can't be resolved.
#[derive(serde::Serialize)]
pub struct CharFmt {
    pub bold: bool,
    pub italic: bool,
    pub size_pt: f32,
    pub font: Option<String>,
    pub color: Option<String>,
}

/// Read the first run's char format of the `block`-th paragraph (row/col `None`) or the `(row, col)`
/// cell of that table. `None` if the target/run can't be resolved.
pub fn char_fmt(
    doc: &SemanticDoc,
    section: usize,
    block: usize,
    row: Option<usize>,
    col: Option<usize>,
) -> Option<CharFmt> {
    use hwp_model::prelude::Block;
    let sec = doc.sections.get(section)?;
    let blk = sec.blocks.get(block)?;
    let first_run_shape = match (blk, row, col) {
        (Block::Paragraph(p), None, None) => p.runs.first().map(|r| r.char_shape),
        (Block::Table(t), Some(r), Some(c)) => t
            .edit_target()
            .cells
            .iter()
            .find(|cell| cell.active && cell.row == r && cell.col == c)
            .and_then(|cell| {
                cell.blocks.iter().find_map(|b| match b {
                    Block::Paragraph(p) => p.runs.first().map(|run| run.char_shape),
                    _ => None,
                })
            }),
        _ => None,
    };
    let idx = first_run_shape?;
    let sh = doc.char_shapes.get(idx).cloned().unwrap_or_default();
    let default_color = hwp_model::prelude::CharShape::default().text_color;
    Some(CharFmt {
        bold: sh.bold,
        italic: sh.italic,
        size_pt: if sh.height > 0 {
            sh.height as f32 / 100.0
        } else {
            10.0
        },
        font: sh.font_family.clone(),
        color: if sh.text_color == default_color {
            None
        } else {
            Some(sh.text_color.to_hex())
        },
    })
}

/// FE↔Rust wire type for a STYLED text run — the WYSIWYG editor reads a block's runs ([`block_runs`])
/// to render styled spans, and writes them back (via the run-based table-cell / paragraph commits).
#[derive(serde::Serialize, serde::Deserialize, Clone, Default)]
pub struct RunDto {
    pub text: String,
    #[serde(default)]
    pub bold: bool,
    #[serde(default)]
    pub italic: bool,
    #[serde(default)]
    pub underline: bool,
    #[serde(default)]
    pub strike: bool,
    #[serde(default)]
    pub size_pt: Option<f32>,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub highlight: Option<String>,
    #[serde(default)]
    pub font: Option<String>,
}
impl RunDto {
    /// The op-bus run. A `RunDto` is the editor's FULL run state (what [`block_runs`] read, as edited),
    /// so its flags and highlight are NAMED values (#481 — `bold: false` turns bold off, a `None`
    /// highlight clears it); a size/font it does not know (`None`) is left out and inherits the run
    /// it replaces.
    pub fn to_run_spec(&self) -> hwp_ops::RunSpec {
        hwp_ops::RunSpec {
            text: self.text.clone(),
            bold: Some(self.bold),
            italic: Some(self.italic),
            underline: Some(self.underline),
            strike: Some(self.strike),
            size_pt: self.size_pt,
            color: self.color.clone(),
            highlight: Some(self.highlight.clone()),
            font: self.font.clone(),
        }
    }
}

/// Convert a slice of [`RunDto`] (the WYSIWYG editor's wire form) into op-bus [`hwp_ops::RunSpec`]s —
/// the ONLY transform the run-commit commands need before delegating to the op-bus.
pub fn run_specs(runs: &[RunDto]) -> Vec<hwp_ops::RunSpec> {
    runs.iter().map(RunDto::to_run_spec).collect()
}

/// Append one paragraph's styled runs (per-run char shapes) to `out` — the shared reader behind
/// [`block_runs`]/[`block_runs_path`] so the WYSIWYG editor renders each run as a styled span.
fn push_para_runs(doc: &SemanticDoc, p: &hwp_model::prelude::Paragraph, out: &mut Vec<RunDto>) {
    use hwp_model::prelude::{CharShape, Inline};
    let default_color = CharShape::default().text_color;
    for run in &p.runs {
        let sh = doc
            .char_shapes
            .get(run.char_shape)
            .cloned()
            .unwrap_or_default();
        let text: String = run
            .content
            .iter()
            .filter_map(|i| {
                if let Inline::Text(t) = i {
                    Some(t.as_str())
                } else {
                    None
                }
            })
            .collect();
        out.push(RunDto {
            text,
            bold: sh.bold,
            italic: sh.italic,
            underline: sh.underline,
            strike: sh.strikeout,
            size_pt: if sh.height > 0 {
                Some(sh.height as f32 / 100.0)
            } else {
                None
            },
            color: if sh.text_color == default_color {
                None
            } else {
                Some(sh.text_color.to_hex())
            },
            // #410: the run's 글자 음영 (charPr `shadeColor`) — symmetric with `RunSpec.highlight`.
            highlight: sh.highlight().map(|c| c.to_hex()),
            font: sh.font_family.clone(),
        });
    }
}

/// All styled runs of a resolved cell (its paragraphs joined by a `\n` run — parity with the cell-text
/// reader). The nesting-agnostic core: `block_runs`/`block_runs_path` differ only in how they RESOLVE
/// the cell (flat vs descending path).
fn cell_runs(doc: &SemanticDoc, cell: &hwp_model::prelude::Cell) -> Vec<RunDto> {
    let mut out: Vec<RunDto> = Vec::new();
    let mut first = true;
    for (_, p) in cell.lines() {
        if !first {
            out.push(RunDto {
                text: "\n".into(),
                ..Default::default()
            });
        }
        push_para_runs(doc, p, &mut out);
        first = false;
    }
    out
}

/// Read ALL styled runs of a target paragraph/cell (per-run shapes) so the WYSIWYG editor can render
/// them as styled spans. Unlike [`char_fmt`] (first run only), this returns every run. A multi-paragraph
/// cell's paragraphs are joined by a `\n` run (parity with the cell-text reader). The `(row, col)` cell
/// case is the length-1 fast path of [`block_runs_path`] (issue 064 Tier-2) — a nested LEAF cell prefills
/// via `block_runs_path` with its full `CellPath`.
pub fn block_runs(
    doc: &SemanticDoc,
    section: usize,
    block: usize,
    row: Option<usize>,
    col: Option<usize>,
) -> Vec<RunDto> {
    use hwp_model::prelude::Block;
    match (row, col) {
        // A cell target → the length-1 descending path (edit_target unwrap happens inside).
        (Some(r), Some(c)) => block_runs_path(
            doc,
            section,
            &[CellAddrDto {
                block,
                row: r,
                col: c,
            }],
        ),
        // A paragraph target (row/col omitted).
        _ => {
            let Some(Block::Paragraph(p)) =
                doc.sections.get(section).and_then(|s| s.blocks.get(block))
            else {
                return Vec::new();
            };
            let mut out = Vec::new();
            push_para_runs(doc, p, &mut out);
            out
        }
    }
}

/// [`block_runs`] for a (possibly NESTED) cell addressed by its descending `CellPath` (issue 064 Tier-2).
/// Walks the path to the LEAF cell ([`resolve_cell_path`]) and reads its runs, so the inline editor
/// prefills a nested cell's text/style. A length-1 path is exactly the flat `(section, block, row, col)`
/// cell → back-compat with [`block_runs`]. Empty when the path doesn't resolve.
pub fn block_runs_path(doc: &SemanticDoc, section: usize, path: &[CellAddrDto]) -> Vec<RunDto> {
    match resolve_cell_path(doc, section, path) {
        Some(cell) => cell_runs(doc, cell),
        None => Vec::new(),
    }
}

/// One paragraph's shape in the words the `SetParagraphShape` intent takes, so a host reads back what it set (#715).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ParaShapeDto {
    /// The paragraph's block number: in the section, or in its cell (the intent's `para`).
    pub block: usize,
    #[serde(flatten)]
    pub shape: ParaShapeWords,
    /// The shape the paragraph had before `SetParagraphShape` changed it. `None` while it is as the file made it.
    pub original: Option<ParaShapeWords>,
    /// Line breaks inside the paragraph's own text. [`block_runs`] joins paragraphs with the same `\n`.
    pub line_breaks: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ParaShapeWords {
    /// The document's number for the whole shape, indents and borders included. Paragraphs made from one another (a split)
    /// keep it. Good until the document is closed.
    pub shape: usize,
    /// `left|center|right|justify|distribute|distribute_space`.
    pub align: &'static str,
    /// Percent; `None` for the other kinds (fixed, between lines, at least).
    pub line_spacing_pct: Option<u32>,
    /// Whether the paragraph's tick box is on; `None` when it has none.
    pub checked: Option<bool>,
}

fn para_shape_words(doc: &SemanticDoc, index: usize) -> ParaShapeWords {
    use hwp_model::prelude::{HorizontalAlign, LineSpacingType};
    let shape = doc.para_shapes.get(index).cloned().unwrap_or_default();
    ParaShapeWords {
        shape: index,
        align: match shape.align {
            HorizontalAlign::Left => "left",
            HorizontalAlign::Center => "center",
            HorizontalAlign::Right => "right",
            HorizontalAlign::Justify => "justify",
            HorizontalAlign::Distribute => "distribute",
            HorizontalAlign::DistributeSpace => "distribute_space",
        },
        line_spacing_pct: match (shape.line_spacing_type, shape.line_spacing_value) {
            (LineSpacingType::Percent, 0) if !shape.zero_line_spacing => Some(160),
            (LineSpacingType::Percent, v) => u32::try_from(v).ok(),
            _ => None,
        },
        checked: shape
            .bullet
            .as_deref()
            .filter(|b| b.is_tick_box())
            .map(|b| b.checked),
    }
}

fn para_shape_dto(
    doc: &SemanticDoc,
    block: usize,
    p: &hwp_model::prelude::Paragraph,
) -> ParaShapeDto {
    use hwp_model::prelude::Inline;
    let breaks = |i: &Inline| match i {
        Inline::Text(t) => t.matches('\n').count(),
        _ => 0,
    };
    ParaShapeDto {
        block,
        shape: para_shape_words(doc, p.para_shape),
        original: doc
            .para_shape_derived
            .get(&p.para_shape)
            .map(|d| para_shape_words(doc, d.base)),
        line_breaks: p.runs.iter().flat_map(|r| &r.content).map(breaks).sum(),
    }
}

/// The shape of a paragraph, or of every paragraph of a cell in the order [`block_runs`] joins them. Empty when the
/// target is not there (#715).
pub fn paragraph_shapes(
    doc: &SemanticDoc,
    section: usize,
    block: usize,
    row: Option<usize>,
    col: Option<usize>,
) -> Vec<ParaShapeDto> {
    use hwp_model::prelude::Block;
    if let (Some(row), Some(col)) = (row, col) {
        return paragraph_shapes_path(doc, section, &[CellAddrDto { block, row, col }]);
    }
    match doc.sections.get(section).and_then(|s| s.blocks.get(block)) {
        Some(Block::Paragraph(p)) => vec![para_shape_dto(doc, block, p)],
        _ => Vec::new(),
    }
}

/// [`paragraph_shapes`] for a cell a CellPath reaches, tables inside cells included.
pub fn paragraph_shapes_path(
    doc: &SemanticDoc,
    section: usize,
    path: &[CellAddrDto],
) -> Vec<ParaShapeDto> {
    resolve_cell_path(doc, section, path)
        .map(|cell| {
            cell.lines()
                .map(|(block, p)| para_shape_dto(doc, block, p))
                .collect()
        })
        .unwrap_or_default()
}

/// The target cell/paragraph's BACKGROUND fill + horizontal alignment + per-paragraph indent — the
/// WYSIWYG inline editor paints itself to MATCH the original (shaded cell stays shaded, centered header
/// stays centered, numbered list keeps its indent) instead of a plain white left-aligned box.
#[derive(serde::Serialize)]
pub struct BlockStyleDto {
    /// Cell fill as "#RRGGBB" (None = no fill / a paragraph → the white page background).
    pub shade: Option<String>,
    /// Horizontal text alignment: "left" | "center" | "right" | "justify".
    pub align: String,
    /// Paragraph indent geometry in HWPUNIT (mirrors the FIRST paragraph — back-compat single-para path).
    pub indent_left: i32,
    pub indent_first: i32,
    pub indent_right: i32,
    /// PER-PARAGRAPH style, one entry per paragraph in the SAME order [`block_runs`] emits them
    /// (a cell's paragraphs joined by standalone "\n" runs), so each editor block keeps its own indent.
    pub paragraphs: Vec<ParaStyleDto>,
}

/// One paragraph's indent (HWPUNIT) + alignment — the per-paragraph half of [`BlockStyleDto`].
#[derive(serde::Serialize)]
pub struct ParaStyleDto {
    pub indent_left: i32,
    pub indent_first: i32,
    pub indent_right: i32,
    pub align: String,
}

/// One paragraph's [`ParaStyleDto`] (align + indent, HWPUNIT) — the shared unit behind
/// [`block_style`]/[`block_style_path`]. Mirrors `hwp_typeset::place::indent_of`'s clamping so the
/// editor's inset matches the placed glyphs.
fn para_style_dto(doc: &SemanticDoc, p: &hwp_model::prelude::Paragraph) -> ParaStyleDto {
    use hwp_model::prelude::HorizontalAlign;
    let align = match doc
        .para_shapes
        .get(p.para_shape)
        .map(|ps| ps.align)
        .unwrap_or_default()
    {
        HorizontalAlign::Left => "left",
        HorizontalAlign::Right => "right",
        HorizontalAlign::Center => "center",
        _ => "justify", // Justify (양쪽, default) / Distribute / DistributeSpace
    }
    .to_string();
    let ps = doc.para_shapes.get(p.para_shape);
    let left = ps.map(|s| s.left_margin).unwrap_or(0).max(0);
    let right = ps.map(|s| s.right_margin).unwrap_or(0).max(0);
    let indent = ps.map(|s| s.indent).unwrap_or(0);
    let first = indent.max(-left); // 들여(+)/내어(−)쓰기, clamped so line 0 never crosses the inset
    ParaStyleDto {
        indent_left: left,
        indent_first: first,
        indent_right: right,
        align,
    }
}

/// The first paragraph drives the back-compat single-indent fields + the container alignment.
fn finalize_block_style(dto: &mut BlockStyleDto) {
    if let Some(first) = dto.paragraphs.first() {
        dto.align = first.align.clone();
        dto.indent_left = first.indent_left;
        dto.indent_first = first.indent_first;
        dto.indent_right = first.indent_right;
    }
}

/// A resolved cell's [`BlockStyleDto`] (shade + per-paragraph style). SAME paragraph iteration as
/// [`cell_runs`] so `paragraphs[i]` aligns with the i-th editor block (lockstep — an off-by-one would
/// mis-indent every later line).
fn cell_block_style(doc: &SemanticDoc, cell: &hwp_model::prelude::Cell) -> BlockStyleDto {
    let mut dto = BlockStyleDto {
        shade: cell.shade_color.map(|c| c.to_hex()),
        align: "justify".into(),
        indent_left: 0,
        indent_first: 0,
        indent_right: 0,
        paragraphs: Vec::new(),
    };
    for (_, p) in cell.lines() {
        dto.paragraphs.push(para_style_dto(doc, p));
    }
    finalize_block_style(&mut dto);
    dto
}

pub fn block_style(
    doc: &SemanticDoc,
    section: usize,
    block: usize,
    row: Option<usize>,
    col: Option<usize>,
) -> BlockStyleDto {
    use hwp_model::prelude::Block;
    match (row, col) {
        // A cell target → the length-1 descending path (edit_target unwrap happens inside).
        (Some(r), Some(c)) => block_style_path(
            doc,
            section,
            &[CellAddrDto {
                block,
                row: r,
                col: c,
            }],
        ),
        // A paragraph target (row/col omitted).
        _ => {
            let mut dto = BlockStyleDto {
                shade: None,
                align: "justify".into(),
                indent_left: 0,
                indent_first: 0,
                indent_right: 0,
                paragraphs: Vec::new(),
            };
            if let Some(Block::Paragraph(p)) =
                doc.sections.get(section).and_then(|s| s.blocks.get(block))
            {
                dto.paragraphs.push(para_style_dto(doc, p));
            }
            finalize_block_style(&mut dto);
            dto
        }
    }
}

/// [`block_style`] for a (possibly NESTED) cell addressed by its descending `CellPath` (issue 064
/// Tier-2). Walks to the LEAF cell ([`resolve_cell_path`]) so the inline editor paints a nested cell's
/// shade/align/indent. A length-1 path is the flat `(section, block, row, col)` cell → back-compat.
pub fn block_style_path(doc: &SemanticDoc, section: usize, path: &[CellAddrDto]) -> BlockStyleDto {
    match resolve_cell_path(doc, section, path) {
        Some(cell) => cell_block_style(doc, cell),
        None => {
            let mut dto = BlockStyleDto {
                shade: None,
                align: "justify".into(),
                indent_left: 0,
                indent_first: 0,
                indent_right: 0,
                paragraphs: Vec::new(),
            };
            finalize_block_style(&mut dto);
            dto
        }
    }
}

// ---- Export (HTML / PDF) ----------------------------------------------------------------------

/// Project the LIVE document to a self-contained HTML string via the JSX(content)/CSS(design) path:
/// `hwp_jsx::emit` → `hwp_export::emit_html`. Byte-identical to the CLI `export-html` and the in-app
/// HTML preview. `title` = the browser/document title (e.g. the file stem), or `None`.
///
/// When a section or table cell contains a `TOP_AND_BOTTOM` `vertRelTo="PARA"` (`vertOffset > 0`)
/// anchored table that `hwp-typeset` (`section_flow_order` / `cell_flow_order`) visually orders
/// after inline host content, blocks are projected in that visual flow order on a temporary copy
/// without mutating the live `SemanticDoc` (preserving `Section.blocks` / `Cell.blocks` indices
/// and `hwp-jsx` round-trip invariants).
pub fn emit_html(doc: &SemanticDoc, title: Option<String>) -> String {
    let proj = if doc_has_deferred_table(doc) {
        let mut ordered = doc.clone();
        for sec in &mut ordered.sections {
            let order = hwp_typeset::section_flow_order(sec);
            reorder_blocks_for_html(&mut sec.blocks, order, doc);
        }
        hwp_jsx::emit(&ordered)
    } else {
        hwp_jsx::emit(doc)
    };
    hwp_export::emit_html(&proj, &hwp_export::HtmlOptions { title })
}

fn blocks_have_deferred_table(blocks: &[hwp_model::document::Block]) -> bool {
    blocks.iter().any(|b| match b {
        hwp_model::document::Block::Table(t) => {
            t.para_anchor_vert_offset.is_some_and(|v| v > 0)
                || t.below_host_text
                || t.cells
                    .iter()
                    .any(|c| blocks_have_deferred_table(&c.blocks))
        }
        hwp_model::document::Block::Paragraph(_) => false,
    })
}

fn doc_has_deferred_table(doc: &SemanticDoc) -> bool {
    doc.sections
        .iter()
        .any(|s| blocks_have_deferred_table(&s.blocks))
}

fn reorder_blocks_for_html(
    blocks: &mut Vec<hwp_model::document::Block>,
    order: Vec<usize>,
    doc: &SemanticDoc,
) {
    if order.len() == blocks.len() && order.iter().enumerate().any(|(pos, &idx)| pos != idx) {
        let mut slots: Vec<Option<hwp_model::document::Block>> =
            blocks.drain(..).map(Some).collect();
        for idx in order {
            if let Some(b) = slots[idx].take() {
                blocks.push(b);
            }
        }
    }
    for b in blocks.iter_mut() {
        if let hwp_model::document::Block::Table(t) = b {
            for c in &mut t.cells {
                let cell_order = hwp_typeset::cell_flow_order(&c.blocks, doc);
                reorder_blocks_for_html(&mut c.blocks, cell_order, doc);
            }
        }
    }
}

/// Export the LIVE document to PDF bytes through OUR OWN engine (`place_doc` → PageLayerTree →
/// krilla), embedding a subset of the discovered Korean face. Under `shaper` the real rustybuzz
/// advances drive placement. Returns the krilla export result (bytes + page count + embedded font
/// path). Needs the `pdf` feature.
///
/// Native shells (viewer/CLI) call this — it forwards to [`emit_pdf_with_fonts`] with no injected
/// fonts, so the discover path (and its bytes) are unchanged.
#[cfg(feature = "pdf")]
pub fn emit_pdf(
    doc: &SemanticDoc,
    title: Option<String>,
) -> Result<hwp_export::pdf::PdfExport, String> {
    emit_pdf_with_fonts(doc, title, &[])
}

/// Like [`emit_pdf`], but threads CALLER-INJECTED font faces `(family, bytes)` all the way to krilla
/// (issue 018) — the wasm/web path where `std::fs` has no fonts. When `injected_fonts` is non-empty and
/// parseable, the injected face backs the glyphs; an empty slice takes the native discover path
/// unchanged. TTF/OTF single-face bytes only (a TTC collection isn't accepted by krilla's simple-text).
///
/// ## 화면 == PDF (이슈 6): 메트릭도 주입 폰트로 재구동한다
/// 이 함수는 예전에 [`own_render_fonts`]로 조판했다 — 네이티브(fs 폰트 발견)에서는 우연히 같은 face 라
/// 티가 안 났지만, **wasm/web 에서는 `std::fs` 가 비어 `RealFontMetrics::new()` 가 Approx 로 떨어져**
/// 화면([`render_svg_with`] / [`place`] — 둘 다 `own_render_fonts_with(injected)`)과 **다른 메트릭으로
/// 재조판**됐다. 결과: 같은 문서인데 PDF 만 줄바꿈·페이지 수·글리프 x 가 어긋나고, `WithFamilies` 가
/// 없어 `has_family` 가 항상 false → 명시 지정 서체(폰트 제공 우회, `place::display_font`)까지 058 클래스
/// 대체로 덮어써졌다("화면과 전혀 다른 폰트"의 실체). 이제 화면과 **동일한** provider 를 쓴다.
/// 빈 슬라이스는 `own_render_fonts_with(&[]) == own_render_fonts` 라 네이티브 경로는 바이트 불변이다.
#[cfg(feature = "pdf")]
pub fn emit_pdf_with_fonts(
    doc: &SemanticDoc,
    title: Option<String>,
    injected_fonts: &[(String, Vec<u8>)],
) -> Result<hwp_export::pdf::PdfExport, String> {
    let fonts = own_render_fonts_with(injected_fonts);
    hwp_export::pdf::export_pdf_with_fonts(
        doc,
        fonts.as_ref(),
        &hwp_export::pdf::PdfOptions { title },
        injected_fonts,
    )
}

// ---- Image insert (proposal builder + fs stash) -----------------------------------------------

/// Build a single-`InsertImage` [`hwp_ai::edit::EditScript`] anchored at the pointed target and
/// validate it into a [`hwp_ai::Proposal`] against the LIVE doc (the SAME op-bus path the AI uses).
/// Shared by the propose (chat, review-first) and apply (drag-drop, immediate) image-insert lanes.
pub fn build_insert_image_proposal(
    doc: &SemanticDoc,
    path: &std::path::Path,
    scope_section: Option<usize>,
    scope_block: Option<usize>,
    width_mm: Option<f32>,
    height_mm: Option<f32>,
) -> Result<hwp_ai::Proposal, String> {
    let script = build_insert_image_script(path, scope_section, scope_block, width_mm, height_mm)?;
    hwp_ai::propose_from_edit_script(doc, &script, "이미지 삽입").map_err(|e| e.to_string())
}

/// Build the typed authoring script for a chat-attached image. Proposal v1 callers serialize this
/// value and let the engine parse/compile it again on the detached scratch transaction.
pub fn build_insert_image_script(
    path: &std::path::Path,
    scope_section: Option<usize>,
    scope_block: Option<usize>,
    width_mm: Option<f32>,
    height_mm: Option<f32>,
) -> Result<hwp_ai::edit::EditScript, String> {
    let (section, block, position) = match (scope_section, scope_block) {
        (Some(sec), Some(blk)) => (sec, blk, "after"),
        (Some(sec), None) => (sec, 0, "end"),
        _ => (0, 0, "end"),
    };
    Ok(hwp_ai::edit::EditScript {
        edits: vec![serde_json::from_value(serde_json::json!({
            "op": "insert_image",
            "section": section,
            "block": block,
            "position": position,
            "path": path.to_string_lossy(),
            "width_mm": width_mm,
            "height_mm": height_mm,
        }))
        .map_err(|e| format!("이미지 편집 구성 실패: {e}"))?],
    })
}

/// Shape a validated [`hwp_ai::Proposal`] into the structured JSON the chat panel renders: the
/// provider name (for the honest mock badge), the rationale prose, and one `ProposalOp` per op.
pub fn proposal_json(provider: &str, proposal: &hwp_ai::Proposal) -> Value {
    json!({
        "provider": provider,
        "rationale": proposal.rationale,
        "ops": proposal.structured_ops(),
    })
}

/// Materialize image bytes to a temp file the op-bus can read back, and return
/// `(temp_path, safe_basename)`. The bytes come from EITHER a base64 payload (`data_b64`, the
/// chat-attach lane) OR a source file `src_path` (a native OS drag-drop gives a path); exactly one
/// must be present. A sanitized basename keeps the extension. Needs the `fs` feature (touches disk).
#[cfg(feature = "fs")]
pub fn stash_image(
    name: &str,
    data_b64: Option<&str>,
    src_path: Option<&str>,
) -> Result<(std::path::PathBuf, String), String> {
    use base64::Engine as _;
    let bytes = match (data_b64, src_path) {
        (Some(b64), _) => base64::engine::general_purpose::STANDARD
            .decode(b64.as_bytes())
            .map_err(|e| format!("이미지 디코드 실패: {e}"))?,
        (None, Some(p)) => {
            std::fs::read(p).map_err(|e| format!("이미지 파일 읽기 실패: {p} — {e}"))?
        }
        (None, None) => return Err("이미지 데이터(dataB64) 또는 경로(srcPath)가 필요합니다".into()),
    };
    if bytes.is_empty() {
        return Err("빈 이미지입니다".into());
    }
    // A native drop carries the source path; prefer ITS basename for the visible name when given.
    let basis = src_path.filter(|_| data_b64.is_none()).unwrap_or(name);
    let safe: String = std::path::Path::new(basis)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("image.png")
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let dir = std::env::temp_dir().join("tfhwp_imgs");
    std::fs::create_dir_all(&dir).map_err(|e| format!("임시 폴더 생성 실패: {e}"))?;
    let path = dir.join(&safe);
    std::fs::write(&path, &bytes).map_err(|e| format!("이미지 저장 실패: {e}"))?;
    Ok((path, safe))
}

// ---- AI edit-scope directive ------------------------------------------------------------------

/// One structural edit ANCHOR the user marked in the viewer (issue #009), deserialized from the JSON
/// the UI passes. Coordinates are STRUCTURE indices (never pixels): `rows`/`cols` are inclusive GLOBAL
/// bounds addressing the live model table directly (same space as `hwp_ai::edit::EditCommand`).
#[derive(serde::Deserialize)]
pub struct AnchorDto {
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub section: usize,
    #[serde(default)]
    pub block: usize,
    #[serde(default)]
    pub rows: Option<[usize; 2]>,
    #[serde(default)]
    pub cols: Option<[usize; 2]>,
    #[serde(default)]
    pub label: String,
}

/// Turn the marked anchors into a Korean directive prepended to the user's instruction, telling the
/// model to edit ONLY those spots (with their exact `[s/b]` + row/col structure coords). Returns
/// `None` when the JSON is absent/empty/unparseable, so the caller falls back to the click-scope path.
pub fn anchor_directive(anchors_json: Option<&str>, instruction: &str) -> Option<String> {
    let list: Vec<AnchorDto> = serde_json::from_str(anchors_json?).ok()?;
    if list.is_empty() {
        return None;
    }
    let mut lines = String::new();
    for a in &list {
        let mut coord = format!("section={}, block={}", a.section, a.block);
        if let Some([r0, r1]) = a.rows {
            if r0 == r1 {
                coord.push_str(&format!(", row={r0}"));
            } else {
                coord.push_str(&format!(", row {r0}..={r1}"));
            }
        }
        if let Some([c0, c1]) = a.cols {
            if c0 == c1 {
                coord.push_str(&format!(", col={c0}"));
            } else {
                coord.push_str(&format!(", col {c0}..={c1}"));
            }
        }
        let label = if a.label.is_empty() {
            a.kind.as_str()
        } else {
            a.label.as_str()
        };
        lines.push_str(&format!(
            "- [s{}/b{}] {label} ({coord})\n",
            a.section, a.block
        ));
    }
    Some(format!(
        "[편집 대상 앵커 — 사용자가 문서에서 직접 지정한 위치입니다. 아래 앵커가 가리키는 곳만 편집하고, \
         다른 블록은 절대 건드리지 마세요. 좌표는 0부터 시작하는 구조 인덱스(섹션/블록/행/열)입니다:\n\
         {lines}]\n사용자 요청: {instruction}"
    ))
}

// ---- Table-fill header/shade guard (issue #011 "표 채우기") ------------------------------------

/// The set of rows that MUST NOT be overwritten by a "표 채우기" preset for the table at
/// `(section, block)`: the header row (row 0) plus every row that carries a background shade in the
/// live document. Detecting shade needs the doc, so this reads the model directly.
fn protected_rows(
    doc: &SemanticDoc,
    section: usize,
    block: usize,
) -> std::collections::BTreeSet<usize> {
    use hwp_model::document::Block;
    let mut rows = std::collections::BTreeSet::new();
    rows.insert(0); // the header row is always protected
    if let Some(Block::Table(t)) = doc.sections.get(section).and_then(|s| s.blocks.get(block)) {
        for cell in t
            .cells
            .iter()
            .filter(|c| c.active && c.shade_color.is_some())
        {
            rows.insert(cell.row);
        }
    }
    rows
}

/// Post-process guard (issue #011 "표 채우기"): the preset's prompt tells the model to preserve the
/// header row (row 0) and any 음영(shaded) row, but a prompt is not a guarantee. This makes the guard
/// STRUCTURAL — it drops every pending text-fill op (`Op::SetTableCell`) that targets a protected row
/// of a table the user marked, so a model that ignores the prompt still can never clobber a header or
/// shaded row. Formatting/shading ops are left untouched (they don't overwrite content). Reads the
/// marked anchors' `(section, block)` and returns how many writes were blocked (0 = nothing stripped),
/// so the caller can surface a note. No-op when no anchor rides along or the JSON is empty/unparseable.
pub fn protect_table_header_rows(
    doc: &SemanticDoc,
    ops: &mut Vec<hwp_ops::Op>,
    anchors_json: Option<&str>,
) -> usize {
    let Some(json) = anchors_json else { return 0 };
    let Ok(anchors): std::result::Result<Vec<AnchorDto>, _> = serde_json::from_str(json) else {
        return 0;
    };
    if anchors.is_empty() {
        return 0;
    }
    // Protected rows keyed by the anchored table's (section, block). A single marked table/range is the
    // common case, but several anchors are handled the same way.
    let mut guard: std::collections::HashMap<(usize, usize), std::collections::BTreeSet<usize>> =
        std::collections::HashMap::new();
    for a in &anchors {
        guard
            .entry((a.section, a.block))
            .or_insert_with(|| protected_rows(doc, a.section, a.block));
    }
    let before = ops.len();
    ops.retain(|op| match op {
        hwp_ops::Op::SetTableCell {
            section,
            index,
            row,
            ..
        } => !guard
            .get(&(*section, *index))
            .is_some_and(|rows| rows.contains(row)),
        _ => true,
    });
    before - ops.len()
}

/// EditScript-level form of [`protect_table_header_rows`]. Filtering before Proposal v1 keeps the
/// normalized authoring payload and its immediately compiled scratch snapshot exactly aligned.
pub fn protect_table_header_edit_script(
    doc: &SemanticDoc,
    script: &mut hwp_ai::edit::EditScript,
    anchors_json: Option<&str>,
) -> usize {
    let Some(json) = anchors_json else { return 0 };
    let Ok(anchors): std::result::Result<Vec<AnchorDto>, _> = serde_json::from_str(json) else {
        return 0;
    };
    let mut guard: std::collections::HashMap<(usize, usize), std::collections::BTreeSet<usize>> =
        std::collections::HashMap::new();
    for anchor in anchors {
        guard
            .entry((anchor.section, anchor.block))
            .or_insert_with(|| protected_rows(doc, anchor.section, anchor.block));
    }
    let mut blocked = 0;
    script.edits.retain_mut(|edit| match edit {
        hwp_ai::edit::EditCommand::SetCell {
            section,
            block,
            row,
            ..
        } => {
            let protected = guard
                .get(&(*section, *block))
                .is_some_and(|rows| rows.contains(row));
            blocked += usize::from(protected);
            !protected
        }
        hwp_ai::edit::EditCommand::SetCells {
            section,
            block,
            cells,
        } => {
            let before = cells.len();
            if let Some(rows) = guard.get(&(*section, *block)) {
                cells.retain(|cell| !rows.contains(&cell.row));
            }
            blocked += before - cells.len();
            !cells.is_empty()
        }
        _ => true,
    });
    blocked
}

#[cfg(test)]
mod tests {
    use super::*;
    use hwp_ops::{CellSel, CellSpec, Op, RunSpec};

    /// A section-0 doc whose block 1 is a 3-row × 2-col table (row 0 = header, rows 1–2 = body).
    fn doc_with_table() -> SemanticDoc {
        use hwp_model::document::{Block, Paragraph, Section};
        let mut doc = SemanticDoc {
            char_shapes: vec![Default::default()],
            para_shapes: vec![Default::default()],
            ..Default::default()
        };
        doc.sections.push(Section {
            blocks: vec![Block::Paragraph(Paragraph::default())],
            ..Default::default()
        });
        let cell = |t: &str| CellSpec {
            text: t.into(),
            ..Default::default()
        };
        hwp_ops::apply(
            &mut doc,
            &Op::InsertTableAt {
                opts: Default::default(),
                section: 0,
                index: 1,
                rows: vec![
                    vec![cell("항목"), cell("내용")],
                    vec![cell(""), cell("")],
                    vec![cell(""), cell("")],
                ],
            },
        )
        .expect("seed table");
        doc
    }

    // ---- doc_profile (issue 067) ----

    /// The profile is a PURE MODEL read that sees the fixture's structure: 1 table (3×2, header
    /// 항목/내용), its cell paragraphs counted, and a to_markdown excerpt carrying the table grid.
    #[test]
    fn doc_profile_reads_fixture_structure() {
        let doc = doc_with_table();
        let p = doc_profile(&doc);
        assert_eq!(p.sections, 1);
        assert_eq!(p.table_count, 1);
        assert_eq!(p.tables.len(), 1);
        let t = &p.tables[0];
        assert_eq!((t.section, t.block, t.rows, t.cols), (0, 1, 3, 2));
        assert_eq!(t.header, vec!["항목".to_string(), "내용".to_string()]);
        // 1 top-level paragraph + 6 cell paragraphs (nested cell blocks ARE walked).
        assert!(
            p.paragraph_count >= 7,
            "cell paragraphs must be counted, got {}",
            p.paragraph_count
        );
        assert!(
            p.excerpt.contains("표 3×2"),
            "excerpt must carry the to_markdown table header: {}",
            p.excerpt
        );
        assert_eq!((p.image_count, p.chart_count, p.equation_count), (0, 0, 0));
    }

    /// Title candidate: a □-heading wins; without one the first non-empty paragraph text is used.
    #[test]
    fn doc_profile_title_prefers_heading() {
        use hwp_model::document::{Block, Inline, Paragraph, Run, Section};
        let para = |text: &str| {
            Block::Paragraph(Paragraph {
                runs: vec![Run {
                    content: vec![Inline::Text(text.to_string())],
                    ..Default::default()
                }],
                ..Default::default()
            })
        };
        let mut doc = SemanticDoc {
            char_shapes: vec![Default::default()],
            para_shapes: vec![Default::default()],
            ..Default::default()
        };
        doc.sections.push(Section {
            blocks: vec![para("2026년 사업계획서"), para("□ 일반현황")],
            ..Default::default()
        });
        let p = doc_profile(&doc);
        assert_eq!(p.title.as_deref(), Some("□ 일반현황"));
        assert_eq!(p.headings.len(), 1);
        assert_eq!(p.headings[0].level, 1);

        // Drop the heading → the first paragraph text becomes the candidate.
        doc.sections[0].blocks.pop();
        let p = doc_profile(&doc);
        assert_eq!(p.title.as_deref(), Some("2026년 사업계획서"));
        assert!(p.headings.is_empty());
    }

    /// Char-safe elision: a long header cell / title is cut at CHAR boundaries with "…" (never a
    /// byte split through a Hangul scalar).
    #[test]
    fn doc_profile_truncates_char_safe() {
        let long = "가".repeat(100);
        let cut = truncate_chars(&long, 24);
        assert_eq!(cut.chars().count(), 25); // 24 chars + '…'
        assert!(cut.ends_with('…'));
    }

    fn fill(row: usize, col: usize) -> Op {
        Op::SetTableCell {
            section: 0,
            index: 1,
            row,
            col,
            runs: vec![RunSpec {
                text: "x".into(),
                ..Default::default()
            }],
        }
    }

    #[test]
    fn guard_strips_header_and_shaded_writes_keeps_body() {
        let mut doc = doc_with_table();
        // Shade the whole SECOND body row (model row 2) → it becomes protected alongside the header.
        hwp_ops::apply(
            &mut doc,
            &Op::SetTableCellShade {
                section: 0,
                index: 1,
                sel: CellSel::Row(2),
                shade: Some("#FFF2CC".into()),
            },
        )
        .expect("shade row 2");

        let anchors =
            r#"[{"kind":"range","section":0,"block":1,"rows":[0,2],"cols":[0,1],"label":"표"}]"#;
        let mut ops = vec![
            fill(0, 0), // header → stripped
            fill(0, 1), // header → stripped
            fill(1, 0), // body   → kept
            fill(1, 1), // body   → kept
            fill(2, 0), // shaded → stripped
        ];
        let blocked = protect_table_header_rows(&doc, &mut ops, Some(anchors));
        assert_eq!(blocked, 3, "row 0 (header ×2) + row 2 (shaded ×1) stripped");
        assert_eq!(ops.len(), 2, "only the two unshaded body writes survive");
        assert!(ops
            .iter()
            .all(|o| matches!(o, Op::SetTableCell { row: 1, .. })));
    }

    #[test]
    fn guard_is_noop_without_anchors() {
        let doc = doc_with_table();
        let mut ops = vec![fill(0, 0), fill(1, 0)];
        assert_eq!(protect_table_header_rows(&doc, &mut ops, None), 0);
        assert_eq!(protect_table_header_rows(&doc, &mut ops, Some("[]")), 0);
        assert_eq!(ops.len(), 2, "nothing stripped when no anchor rides along");
    }

    #[test]
    fn proposal_v1_script_guard_filters_the_authoring_payload_before_compile() {
        let doc = doc_with_table();
        let anchors =
            r#"[{"kind":"range","section":0,"block":1,"rows":[0,1],"cols":[0,1],"label":"표"}]"#;
        let mut script: hwp_ai::edit::EditScript = serde_json::from_value(serde_json::json!({
            "edits": [{
                "op": "set_cells",
                "section": 0,
                "block": 1,
                "cells": [
                    {"row": 0, "col": 0, "text": "blocked"},
                    {"row": 1, "col": 0, "text": "kept"}
                ]
            }]
        }))
        .unwrap();
        assert_eq!(
            protect_table_header_edit_script(&doc, &mut script, Some(anchors)),
            1
        );
        let ops = hwp_ai::edit::compile_edits(&doc, &script).unwrap();
        assert_eq!(ops.len(), 1);
        assert!(matches!(ops[0], Op::SetTableCell { row: 1, .. }));
    }

    /// A section-0 doc with THREE distinct top-level blocks stacked down the page: a header paragraph,
    /// a 3×2 table, then a footer paragraph — so `blocks_in_rect` has separable vertical bands to test.
    fn doc_with_stacked_blocks() -> SemanticDoc {
        use hwp_model::document::{Block, Paragraph, Section};
        use hwp_ops::ParaSpec;
        let mut doc = SemanticDoc {
            char_shapes: vec![Default::default()],
            para_shapes: vec![Default::default()],
            ..Default::default()
        };
        doc.sections.push(Section {
            blocks: vec![Block::Paragraph(Paragraph::default())],
            ..Default::default()
        });
        // block 0 = header paragraph.
        hwp_ops::apply(
            &mut doc,
            &Op::SetParagraphText {
                section: 0,
                block: 0,
                text: "머리말 문단입니다".into(),
            },
        )
        .expect("header text");
        // block 1 = table.
        let cell = |t: &str| CellSpec {
            text: t.into(),
            ..Default::default()
        };
        hwp_ops::apply(
            &mut doc,
            &Op::InsertTableAt {
                opts: Default::default(),
                section: 0,
                index: 1,
                rows: vec![
                    vec![cell("항목"), cell("내용")],
                    vec![cell("A"), cell("B")],
                    vec![cell("C"), cell("D")],
                ],
            },
        )
        .expect("seed table");
        // block 2 = footer paragraph (appended after the table).
        hwp_ops::apply(
            &mut doc,
            &Op::InsertParagraphAt {
                section: 0,
                index: 2,
                runs: vec![RunSpec {
                    text: "꼬리말 문단입니다".into(),
                    ..Default::default()
                }],
                para: ParaSpec::default(),
                para_like: None,
            },
        )
        .expect("footer para");
        doc
    }

    #[test]
    fn blocks_in_rect_full_returns_all_narrow_returns_subset() {
        let doc = doc_with_stacked_blocks();
        // A generous rect covering the whole page (px units, page-local) hits every stacked block.
        let all = blocks_in_rect(&doc, 0, 0.0, 0.0, 100_000.0, 100_000.0);
        let anchors: std::collections::BTreeSet<(usize, usize)> =
            all.iter().map(|b| (b.section, b.block)).collect();
        assert!(
            anchors.contains(&(0, 0)),
            "header paragraph is in the full-page marquee"
        );
        assert!(
            anchors.contains(&(0, 1)),
            "table is in the full-page marquee"
        );
        assert!(
            anchors.contains(&(0, 2)),
            "footer paragraph is in the full-page marquee"
        );
        assert_eq!(
            anchors.len(),
            all.len(),
            "no duplicate (section, block) chips"
        );

        // Returned boxes are px (page-local): within the page's px extent, never HWPUNIT-scale.
        let geom = page_geometry(&doc, 0).expect("page 0 geometry");
        for b in &all {
            assert!(
                b.x >= -0.5 && b.x + b.w <= geom.w + 1.0,
                "band x in page px [0,{}]: got {}..{}",
                geom.w,
                b.x,
                b.x + b.w
            );
            assert!(
                b.y >= -0.5 && b.y + b.h <= geom.h + 1.0,
                "band y in page px [0,{}]: got {}..{}",
                geom.h,
                b.y,
                b.y + b.h
            );
        }

        // A narrow rect hugging ONLY the table band's vertical extent is a strict subset (excludes the
        // footer paragraph below it). Use the table's own returned box as the probe rect.
        let table = all
            .iter()
            .find(|b| b.kind == "table")
            .expect("table block present");
        let mid_y = table.y + table.h / 2.0;
        let narrow = blocks_in_rect(
            &doc,
            0,
            table.x + 1.0,
            mid_y - 1.0,
            table.x + table.w - 1.0,
            mid_y + 1.0,
        );
        let narrow_anchors: std::collections::BTreeSet<(usize, usize)> =
            narrow.iter().map(|b| (b.section, b.block)).collect();
        assert!(
            narrow_anchors.contains(&(0, 1)),
            "the narrow rect over the table still hits the table"
        );
        assert!(
            !narrow_anchors.contains(&(0, 2)),
            "the narrow rect does NOT reach the footer paragraph"
        );
        assert!(
            narrow.len() < all.len(),
            "narrow marquee is a strict subset of the full-page marquee"
        );
    }

    #[test]
    fn render_svg_with_empty_matches_render_svg() {
        // The golden invariant (issue 022 §1): an EMPTY injection must be byte-identical to the
        // discover/Approx path — the injection is a NEW entry point, the old one is untouched.
        let doc = doc_with_stacked_blocks();
        assert_eq!(
            render_svg_with(&doc, &[]),
            render_svg(&doc),
            "empty injection == render_svg"
        );
        // Geometry `_with` variants likewise agree with their bare counterparts on an empty slice.
        assert_eq!(
            blocks_in_rect_with(&doc, 0, 0.0, 0.0, 1e5, 1e5, &[]).len(),
            blocks_in_rect(&doc, 0, 0.0, 0.0, 1e5, 1e5).len(),
        );
    }

    /// 이슈 6 (화면 == PDF, 회귀 잠금): `emit_pdf_with_fonts` MUST typeset with the SAME provider the
    /// screen uses — `own_render_fonts_with(injected)` — not the bare `own_render_fonts()`.
    ///
    /// Why this matters (and why the bug hid for so long): on NATIVE both providers usually resolve to
    /// the same discovered NanumGothic, so the old code looked fine. On **wasm** `std::fs` is empty →
    /// `own_render_fonts()` silently degrades to the Approx metrics while the screen measures the
    /// REGISTERED bytes, so the PDF re-typeset itself with different advances (실측: sample-8p 1쪽에서
    /// 글리프 x 최대 11.75pt 어긋남). Here we reproduce that on native by injecting a DIFFERENT face
    /// (NanumMyeongjo) than the one `own_render_fonts()` discovers: the PDF must follow the injected
    /// metrics, and must NOT equal the bare-provider export.
    #[cfg(feature = "pdf")]
    #[test]
    fn emit_pdf_uses_the_injected_metrics_like_the_screen() {
        let Ok(myeongjo) = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/fonts/NanumMyeongjo-Regular.ttf"
        )) else {
            return; // 폰트 자산이 없는 환경(체크아웃 부분) — 조용히 skip
        };
        let mut doc = body_para_doc(&"가나다라마바사 abcdefg ".repeat(60), 20_000);
        // #610: 문서가 선언한 글꼴이 호스트가 등록한 글꼴과 같을 때만 그 글꼴의 메트릭을 쓴다(대체 · 미등록 글꼴은
        // 한컴 실측 근사 표). 그래서 이 문서는 등록 글꼴 이름을 선언해야 「주입 face 가 메트릭을 정한다」 를 잠글 수 있다.
        doc.char_shapes[0].font_family = Some("Nanum Myeongjo".to_string());
        let injected = vec![("Nanum Myeongjo".to_string(), myeongjo)];

        // 화면과 같은 provider 로 조판된 PDF == 명시적으로 그 provider 를 넘긴 export 와 바이트 동일.
        let via_session = emit_pdf_with_fonts(&doc, None, &injected).expect("pdf");
        let fonts = own_render_fonts_with(&injected);
        let via_screen_provider = hwp_export::pdf::export_pdf_with_fonts(
            &doc,
            fonts.as_ref(),
            &hwp_export::pdf::PdfOptions { title: None },
            &injected,
        )
        .expect("pdf");
        assert_eq!(
            via_session.bytes, via_screen_provider.bytes,
            "PDF 는 화면과 동일한 메트릭 provider 로 조판돼야 한다"
        );

        // 그리고 예전 코드(바 provider)와는 달라야 한다 — 다르지 않으면 이 테스트가 아무것도 안 잠근다.
        let bare = own_render_fonts();
        let old = hwp_export::pdf::export_pdf_with_fonts(
            &doc,
            bare.as_ref(),
            &hwp_export::pdf::PdfOptions { title: None },
            &injected,
        )
        .expect("pdf");
        assert_ne!(
            via_session.bytes, old.bytes,
            "주입 face 와 발견 face 의 메트릭이 다르므로 예전 경로와는 반드시 달라야 한다 \
             (같다면 이 회귀 잠금이 무의미 — 픽스처를 바꿀 것)"
        );

        // 빈 슬라이스는 네이티브 경로 그대로(골든 불변).
        assert_eq!(
            emit_pdf_with_fonts(&doc, None, &[]).expect("pdf").bytes,
            hwp_export::pdf::export_pdf_with_fonts(
                &doc,
                bare.as_ref(),
                &hwp_export::pdf::PdfOptions { title: None },
                &[],
            )
            .expect("pdf")
            .bytes,
            "빈 주입 = discover 경로, 바이트 동일"
        );
    }

    /// Issue 215 RED: a requested family must choose the same face for placement regardless of
    /// registration order. Before the registry fix, `own_render_fonts_with` measured every run with
    /// the first injected face, while the PDF embedder could select the requested second face.
    #[cfg(feature = "shaper")]
    #[test]
    fn injected_metrics_follow_the_requested_family_not_the_first_face() {
        let Ok(gothic) = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/fonts/NanumGothic-Regular.ttf"
        )) else {
            return;
        };
        let Ok(myeongjo) = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/fonts/NanumMyeongjo-Regular.ttf"
        )) else {
            return;
        };
        let mut doc = body_para_doc("MWMW narrow iii", 20_000);
        doc.char_shapes[0].font_family = Some("Nanum Myeongjo".to_string());

        let requested_only = place(&doc, &[("Nanum Myeongjo".to_string(), myeongjo.clone())]);
        let requested_second = place(
            &doc,
            &[
                ("Nanum Gothic".to_string(), gothic),
                ("Nanum Myeongjo".to_string(), myeongjo),
            ],
        );
        let xs = |placed: &PlacedDoc| {
            placed.pages[0]
                .glyphs
                .iter()
                .map(|glyph| glyph.x)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            xs(&requested_second),
            xs(&requested_only),
            "the requested family must drive layout metrics even when registered second"
        );
    }

    #[cfg(all(feature = "shaper", feature = "pdf"))]
    #[test]
    fn exact_registry_face_is_reported_and_exports_stable_pdf_bytes() {
        use crate::font_registry::{
            FontFaceInput, FontRegistry, FontRegistryLimits, FontStyle, RealizationStatus,
        };
        let Ok(gothic) = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/fonts/NanumGothic-Regular.ttf"
        )) else {
            return;
        };
        let Ok(myeongjo) = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/fonts/NanumMyeongjo-Regular.ttf"
        )) else {
            return;
        };
        let registry = FontRegistry::new(
            vec![
                FontFaceInput {
                    family: "Nanum Gothic".into(),
                    style: FontStyle::Regular,
                    bytes: gothic,
                    face_index: 0,
                },
                FontFaceInput {
                    family: "Nanum Myeongjo".into(),
                    style: FontStyle::Regular,
                    bytes: myeongjo,
                    face_index: 0,
                },
            ],
            FontRegistryLimits::default(),
        )
        .unwrap();
        let mut doc = body_para_doc("exact family proof", 20_000);
        doc.char_shapes[0].font_family = Some("Nanum Myeongjo".into());
        let report = registry.realization_report(&doc);
        assert_eq!(report.lanes.len(), 1);
        assert_eq!(report.lanes[0].status, RealizationStatus::Exact);
        assert_eq!(
            report.lanes[0]
                .selected_face_sha256
                .as_deref()
                .map(str::len),
            Some(64)
        );
        let faces = registry.injected_faces();
        let first = emit_pdf_with_fonts(&doc, None, &faces).unwrap();
        let second = emit_pdf_with_fonts(&doc, None, &faces).unwrap();
        assert_eq!(first.bytes, second.bytes);
    }

    #[test]
    fn blocks_in_rect_empty_on_out_of_range_page() {
        let doc = doc_with_stacked_blocks();
        assert!(
            blocks_in_rect(&doc, 99, 0.0, 0.0, 100_000.0, 100_000.0).is_empty(),
            "off-page marquee → empty vec, not a panic"
        );
    }

    /// #544 — 글 앞으로 띄운 표는 본문 문단 띠 위에 겹친다. 그 자리를 누르면 표와 칸이 잡힌다 — 화면은 표 ·
    /// 칸을 먼저 묻는다(`selection.resolveHit` 의 `tableAt` · `caretRouter` 의 칸 캐럿). `own_hit_test` 는 지금처럼
    /// 세로 띠 기준이라 그 아래 본문 문단을 돌려준다(표가 잡히지 않을 때만 화면이 쓴다). 두 블록 순서 모두.
    #[test]
    fn a_click_on_a_floating_table_over_body_text_resolves_to_the_table() {
        use hwp_model::document::{
            Block, Cell, Inline, ParaSource, Paragraph, Run, Table, TableFloat,
        };
        let para = |text: &str| Paragraph {
            runs: vec![Run {
                char_shape: 0,
                content: vec![Inline::Text(text.into())],
                ..Default::default()
            }],
            ..Default::default()
        };
        for hwpx in [true, false] {
            let mut doc = body_para_doc("", 80_000);
            let mut table = Table {
                rows: 1,
                cols: 1,
                cells: vec![Cell {
                    blocks: vec![Block::Paragraph(para("칸"))],
                    ..Default::default()
                }],
                col_widths: vec![20_000],
                row_heights: vec![10_000],
                fixed_row_heights: true,
                float_placement: Some(TableFloat {
                    text_wrap: "IN_FRONT_OF_TEXT".into(),
                    vert_rel_to: "PARA".into(),
                    horz_rel_to: "COLUMN".into(),
                    vert_align: "TOP".into(),
                    horz_align: "LEFT".into(),
                    vert_offset: 0,
                    horz_offset: 5_000,
                    z_order: 1,
                }),
                treat_as_char: Some(false),
                ..Default::default()
            };
            let mut host = para("");
            host.is_table_anchor = true;
            let mut blocks = Vec::new();
            if hwpx {
                host.source = Some(ParaSource {
                    span: (0, 900),
                    ..Default::default()
                });
                table.src_span = Some((10, 800));
                blocks.push(Block::Table(table));
                blocks.push(Block::Paragraph(host));
            } else {
                blocks.push(Block::Paragraph(host));
                blocks.push(Block::Table(table));
            }
            blocks.extend((0..8).map(|_| Block::Paragraph(para("가나다"))));
            doc.sections[0].blocks = blocks;
            let t_idx = usize::from(!hwpx);
            // 칸 안(가로 5,000 ~ 25,000 · 세로 0 ~ 10,000) — 본문 줄(1,600 간격)이 그 아래로 흐른다.
            let (x, y) = (15_000.0 / HWPUNIT_PER_PX, 5_000.0 / HWPUNIT_PER_PX);
            let table = table_at(&doc, 0, x, y).expect("표");
            assert_eq!(table.block, t_idx, "hwpx={hwpx}");
            assert!(
                (table.x * HWPUNIT_PER_PX - 5_000.0).abs() < 0.5,
                "hwpx={hwpx}"
            );
            let cell = cell_text_hit(&doc, 0, x, y).expect("칸");
            assert_eq!(
                (cell.block, cell.row, cell.col),
                (t_idx, Some(0), Some(0)),
                "hwpx={hwpx}"
            );
            let band = own_hit_test(&doc, 0, x, y).expect("띠");
            assert_eq!(band.kind, "paragraph", "hwpx={hwpx}: 세로 띠 기준");
        }
    }

    fn body_para_doc(text: &str, page_height: i32) -> SemanticDoc {
        use hwp_model::document::{Block, Inline, Paragraph, Run, Section};
        let mut doc = SemanticDoc {
            char_shapes: vec![Default::default()],
            para_shapes: vec![Default::default()],
            ..Default::default()
        };
        let mut section = Section::default();
        section.page.width = 60_000;
        section.page.height = page_height;
        section.page.margin_left = 0;
        section.page.margin_top = 0;
        section.page.margin_right = 0;
        section.page.margin_bottom = 0;
        section.page.margin_header = 0;
        section.page.margin_footer = 0;
        section.blocks.push(Block::Paragraph(Paragraph {
            runs: vec![Run {
                char_shape: 0,
                content: vec![Inline::Text(text.to_string())],
                ..Default::default()
            }],
            ..Default::default()
        }));
        doc.sections.push(section);
        doc
    }

    /// #542 — 글자처럼 취급 도형(폭 `box_w`) 런 하나 + 글 런 하나인 본문 문단. HWPX 처럼 구조 문단이고
    /// 글 런만 편집 구역(`text_zone`)이라 편집할 수 있다. 쪽 폭 60,000 · 여백 0.
    fn shape_text_para_doc(box_w: i32, text: &str, text_box: Option<&str>) -> SemanticDoc {
        use hwp_model::document::{
            Block, Inline, ParaSource, Paragraph, Run, ShapeKind, ShapeRef, TextBox, TextZone,
        };
        let mut doc = body_para_doc("", 80_000);
        let shape = ShapeRef {
            kind: ShapeKind::Rect,
            width: box_w,
            height: 3_000,
            treat_as_char: true,
            text_box: text_box.map(|body| TextBox {
                margin: [283, 283, 283, 283],
                vert_align: "CENTER".into(),
                body: vec![Block::Paragraph(Paragraph {
                    runs: vec![Run {
                        char_shape: 0,
                        content: vec![Inline::Text(body.into())],
                        ..Default::default()
                    }],
                    ..Default::default()
                })],
            }),
            ..Default::default()
        };
        doc.sections[0].blocks[0] = Block::Paragraph(Paragraph {
            runs: vec![
                Run {
                    char_shape: 0,
                    content: vec![Inline::Shape(shape)],
                    ..Default::default()
                },
                Run {
                    char_shape: 0,
                    content: vec![Inline::Text(text.into())],
                    ..Default::default()
                },
            ],
            source: Some(ParaSource {
                simple: false,
                text_zone: Some(TextZone {
                    runs: (1, 2),
                    ..Default::default()
                }),
                ..Default::default()
            }),
            ..Default::default()
        });
        doc
    }

    /// #542 — 도형 뒤에 글이 이어지는 문단: 줄의 `text_pos` 는 레이아웃 칸(도형 칸 포함)이고 캐럿은 모델 글자
    /// 번호다. 리뷰 실측 네 경우(한 줄 · 두 줄 · 도형이 한 줄을 다 차지 · 줄 경계가 빈칸)와 도형 바로 뒤 빈칸에서
    /// 모든 오프셋이 캐럿을 갖고, 보이는 글자의 캐럿 x 는 그 글자의 `PlacedGlyph` x 와 같으며, 클릭이 같은
    /// 오프셋으로 돌아온다.
    #[test]
    fn body_caret_counts_model_chars_past_a_tac_shape() {
        // (이름, 도형 폭, 글, 글상자 본문, 줄 수)
        let cases: [(&str, i32, String, Option<&str>, usize); 7] = [
            ("한 줄", 30_000, "가".repeat(9), None, 1),
            ("두 줄", 30_000, "가".repeat(40), None, 2),
            ("도형이 한 줄을 다 차지", 60_000, "가".repeat(20), None, 2),
            (
                "줄 경계가 빈칸",
                30_000,
                format!("{} {}", "가".repeat(29), "가".repeat(10)),
                None,
                2,
            ),
            // 리뷰 r2 「참고 2」 — 줄 경계의 빈칸이 다음 줄 머리로 가는 모양(가 30자 + 빈칸).
            (
                "줄 경계 빈칸이 다음 줄 머리로",
                30_000,
                format!("{} {}", "가".repeat(30), "가".repeat(9)),
                None,
                2,
            ),
            (
                "도형 바로 뒤 빈칸",
                30_000,
                format!(" {}", "가".repeat(5)),
                None,
                1,
            ),
            ("글상자 본문", 30_000, "가".repeat(40), Some("상자 안"), 2),
        ];
        let fonts = own_render_fonts();
        for (name, box_w, text, body, lines) in cases {
            let doc = shape_text_para_doc(box_w, &text, body);
            let placed = place(&doc, &[]);
            let geom = body_paragraph_geom(&doc, &placed, fonts.as_ref(), 0, 0)
                .unwrap_or_else(|| panic!("{name}: 캐럿 기하가 없다"));
            let n = text.chars().count();
            assert_eq!(geom.para_len, n, "{name}");
            assert_eq!(geom.lines.len(), lines, "{name}: 줄 수");
            // 이 문단의 보이는 글자(본문 '가')를 놓인 순서(줄 → x)로.
            let mut glyphs: Vec<_> = placed.pages[0]
                .glyphs
                .iter()
                .filter(|g| g.ch == '가')
                .collect();
            glyphs.sort_by(|a, b| a.baseline.total_cmp(&b.baseline).then(a.x.total_cmp(&b.x)));
            let mut visible = glyphs.iter();
            for (offset, ch) in text.chars().enumerate() {
                let c = body_caret_rect_placed(&doc, &placed, fonts.as_ref(), 0, 0, 0, offset)
                    .unwrap_or_else(|| panic!("{name}: 오프셋 {offset} 캐럿 없음"));
                if ch == ' ' {
                    continue;
                }
                let g = visible.next().expect("놓인 글자");
                assert!(
                    (c.x * HWPUNIT_PER_PX - g.x).abs() < 0.5,
                    "{name}: 오프셋 {offset} 캐럿 x {} ≠ 글자 x {}",
                    c.x * HWPUNIT_PER_PX,
                    g.x
                );
                let hit = body_text_hit_placed(
                    &doc,
                    &placed,
                    fonts.as_ref(),
                    0,
                    c.x + 0.1,
                    c.y + c.h / 2.0,
                )
                .unwrap_or_else(|| panic!("{name}: 오프셋 {offset} 클릭 없음"));
                assert_eq!(hit.offset, offset, "{name}: 클릭 → 오프셋");
            }
            assert!(
                visible.next().is_none(),
                "{name}: 놓인 글자 수 = 모델 글자 수"
            );
            assert!(
                body_caret_rect_placed(&doc, &placed, fonts.as_ref(), 0, 0, 0, n).is_some(),
                "{name}: 문단 끝 캐럿"
            );
        }

        // 줄 경계 빈칸(오프셋 30)은 첫 줄 끝에 매달리고(#610 — 줄 끝 공백은 폭에 안 세고 줄 끝에 둔다), 그 뒤
        // 글자(31)가 둘째 줄 머리다. 한컴도 줄 끝 공백을 줄 끝에 둔다(줄 끝 위치 지표 · 한컴 PDF 28쌍).
        let text = format!("{} {}", "가".repeat(30), "가".repeat(9));
        let doc = shape_text_para_doc(30_000, &text, None);
        let space = body_caret_rect(&doc, 0, 0, 0, 30).expect("줄 경계 빈칸 캐럿");
        let next = body_caret_rect(&doc, 0, 0, 0, 31).expect("빈칸 뒤 글자 캐럿");
        let first = body_caret_rect(&doc, 0, 0, 0, 0).expect("첫 글자 캐럿");
        assert_eq!(space.y, first.y, "빈칸은 첫 줄 끝에 매달림");
        assert!(next.y > first.y, "빈칸 뒤 글자는 둘째 줄");
        assert!(
            next.x.abs() < 0.01,
            "빈칸 뒤 글자 캐럿 x {} — 둘째 줄 머리",
            next.x
        );
        assert!(space.x > 0.0, "빈칸 캐럿 x {} — 첫 줄 끝쪽", space.x);

        // 도형 바로 뒤 빈칸은 도형 오른쪽(30,000)에서 시작한다 — 줄 머리(0)가 아니다.
        let doc = shape_text_para_doc(30_000, " 가", None);
        let space = body_caret_rect(&doc, 0, 0, 0, 0).expect("빈칸 캐럿");
        assert!(
            (space.x * HWPUNIT_PER_PX - 30_000.0).abs() < 0.5,
            "빈칸 캐럿 x {}",
            space.x * HWPUNIT_PER_PX
        );
    }

    /// #542 PR-3 — 문단 기준 「자리 차지」 떠 있는 도형 아래로 내려간 글 줄에도 캐럿이 있고, 캐럿 줄은 놓인
    /// 글자 줄과 같다(`float_band_plan` 을 place_paragraph 와 같이 따른다).
    #[test]
    fn body_caret_follows_text_pushed_below_a_floating_band() {
        use hwp_model::document::{Block, Inline};
        let mut doc = shape_text_para_doc(10_000, "가나다", None);
        let Block::Paragraph(p) = &mut doc.sections[0].blocks[0] else {
            panic!("문단");
        };
        let Inline::Shape(shape) = &mut p.runs[0].content[0] else {
            panic!("도형");
        };
        shape.treat_as_char = false;
        shape.text_wrap = "TOP_AND_BOTTOM".into();
        shape.vert_rel_to = "PARA".into();
        shape.height = 20_000;
        let placed = place(&doc, &[]);
        let fonts = own_render_fonts();
        let first = placed.pages[0]
            .glyphs
            .iter()
            .find(|g| g.ch == '가')
            .expect("놓인 글자");
        let top = placed.pages[0].margin_top;
        assert!(
            first.baseline > top + 20_000.0,
            "글 줄이 띠 아래로 내려갔다"
        );
        for offset in 0..3 {
            let c = body_caret_rect_placed(&doc, &placed, fonts.as_ref(), 0, 0, 0, offset)
                .unwrap_or_else(|| panic!("오프셋 {offset} 캐럿 없음"));
            assert!(
                c.y * HWPUNIT_PER_PX >= top + 20_000.0 - 0.5,
                "오프셋 {offset}: 캐럿 y {} 는 띠 아래",
                c.y * HWPUNIT_PER_PX
            );
        }
    }

    /// #542 PR-3(리뷰 M13) — 쪽 끝 근처의 띠 문단: 띠가 남은 자리에 안 들어가 도형이 다음 쪽으로 가면(NextPage)
    /// 글 줄은 제자리다. 캐럿은 문단이 실제로 시작하는 자리(쪽 맨 위가 아님)로 계획을 세워야 글 줄을 짚는다.
    #[test]
    fn body_caret_near_the_page_end_follows_the_next_page_band_plan() {
        use hwp_model::document::{Block, Inline, Paragraph, Run};
        let mut doc = shape_text_para_doc(10_000, "가나다", None);
        let Block::Paragraph(p) = &mut doc.sections[0].blocks[0] else {
            panic!("문단");
        };
        let Inline::Shape(shape) = &mut p.runs[0].content[0] else {
            panic!("도형");
        };
        shape.treat_as_char = false;
        shape.text_wrap = "TOP_AND_BOTTOM".into();
        shape.vert_rel_to = "PARA".into();
        shape.height = 20_000;
        let lead = vec!["앞"; 42].join("\n");
        doc.sections[0].blocks.insert(
            0,
            Block::Paragraph(Paragraph {
                runs: vec![Run {
                    char_shape: 0,
                    content: vec![Inline::Text(lead)],
                    ..Default::default()
                }],
                ..Default::default()
            }),
        );
        let placed = place(&doc, &[]);
        let fonts = own_render_fonts();
        let host_glyph_page = placed
            .pages
            .iter()
            .position(|pg| pg.glyphs.iter().any(|g| g.ch == '가'))
            .expect("놓인 글자");
        assert_eq!(
            host_glyph_page, 0,
            "전제: 글 줄은 띠에 밀리지 않고 첫 쪽에 남는다(NextPage)"
        );
        assert_eq!(placed.pages.len(), 2, "전제: 도형은 다음 쪽으로 간다");
        for offset in 0..3 {
            let c = body_caret_rect_placed(&doc, &placed, fonts.as_ref(), 0, 0, 1, offset)
                .unwrap_or_else(|| panic!("오프셋 {offset} 캐럿 없음"));
            assert_eq!(c.page, 0, "오프셋 {offset}: 캐럿 쪽");
        }
    }

    /// #542 PR-3 — 빈 문단이 문단 기준 위아래 도형을 품으면 문단 띠는 도형 높이까지 늘지만, 캐럿은 빈 줄 하나의
    /// 높이다(문단 띠 높이가 아니다).
    #[test]
    fn body_caret_on_an_empty_floating_band_host_is_one_line_tall() {
        use hwp_model::document::{Block, Inline};
        let mut doc = shape_text_para_doc(10_000, "", None);
        let Block::Paragraph(p) = &mut doc.sections[0].blocks[0] else {
            panic!("문단");
        };
        let Inline::Shape(shape) = &mut p.runs[0].content[0] else {
            panic!("도형");
        };
        shape.treat_as_char = false;
        shape.text_wrap = "TOP_AND_BOTTOM".into();
        shape.vert_rel_to = "PARA".into();
        shape.height = 20_000;
        let c = body_caret_rect(&doc, 0, 0, 0, 0).expect("빈 문단 캐럿");
        assert!(
            c.h * HWPUNIT_PER_PX < 3_000.0,
            "캐럿 높이 {} 는 빈 줄 하나",
            c.h * HWPUNIT_PER_PX
        );
    }

    #[test]
    fn body_caret_empty_paragraph_uses_band_line_and_clamps() {
        let doc = body_para_doc("", 20_000);
        let c = body_caret_rect(&doc, 0, 0, 0, 999).expect("empty paragraph has a caret");
        assert_eq!(c.page, 0);
        assert_eq!(c.w, 0.0);
        assert!(c.h > 0.0);
        let h = body_text_hit(&doc, 0, c.x + 5.0, c.y + c.h / 2.0)
            .expect("click in the empty paragraph band resolves");
        assert_eq!((h.section, h.block, h.offset, h.para_len), (0, 0, 0, 0));
        assert!((h.caret.x - c.x).abs() < 0.01);
        assert!(
            body_text_hit(&doc, 0, c.x, c.y + c.h * 3.0).is_none(),
            "outside the strict paragraph band is null"
        );
    }

    #[test]
    fn right_aligned_body_keeps_compressed_carets_and_hit_midpoints() {
        use hwp_model::prelude::{HorizontalAlign, PerScript};

        let mut doc = body_para_doc("가나 )  ", 20_000);
        doc.para_shapes[0].align = HorizontalAlign::Right;
        doc.char_shapes[0].height = 1500;
        doc.char_shapes[0].ratio = PerScript::uniform(80);
        doc.char_shapes[0].spacing = PerScript::uniform(-31);
        let fonts = own_render_fonts();
        let placed = place(&doc, &[]);
        let geom = body_paragraph_geom(&doc, &placed, fonts.as_ref(), 0, 0).unwrap();
        let line = &geom.lines[0];
        let first = body_caret_rect(&doc, 0, 0, 0, 0).unwrap();
        let hit = |dx| {
            body_text_hit(
                &doc,
                0,
                first.x + dx / HWPUNIT_PER_PX,
                first.y + first.h / 2.0,
            )
            .unwrap()
        };
        // The last ')' box aligns to the margin, but its pen step is only 249.228 HU.
        let xs = [0.0, 828.0, 1656.0, 2070.0, 2319.228, 2733.228, 3147.228];
        for c in &line.chars[..2] {
            assert!((c.advance - 828.0).abs() < 1e-6, "advance = {}", c.advance);
        }
        for (offset, dx) in xs.into_iter().enumerate() {
            let caret = body_caret_rect(&doc, 0, 0, 0, offset).unwrap();
            let actual = (caret.x - first.x) * HWPUNIT_PER_PX;
            assert!((actual - dx).abs() < 1e-6, "{offset}: {actual} vs {dx}");
        }
        for (i, pair) in xs.windows(2).enumerate() {
            let mid = (pair[0] + pair[1]) / 2.0;
            assert_eq!(hit(mid - 1.0).offset, i);
            assert_eq!(hit(mid + 1.0).offset, i + 1);
        }
    }

    #[test]
    fn body_caret_whitespace_keeps_forced_lines_and_real_advances() {
        // Whitespace-only is NOT the empty-paragraph shortcut. Each forced break owns a real line;
        // on this short page the second '\n' line lands on page 1 with global model offset 1.
        let split = body_para_doc("\n\n", 1_700);
        let placed = place(&split, &[]);
        let fonts = own_render_fonts();
        assert_eq!(placed.pages.len(), 2, "two forced blank lines split pages");
        let p0 = body_caret_rect_placed(&split, &placed, fonts.as_ref(), 0, 0, 0, 0)
            .expect("first blank line");
        let p1 = body_caret_rect_placed(&split, &placed, fonts.as_ref(), 1, 0, 0, 1)
            .expect("second blank line");
        assert_eq!((p0.page, p1.page), (0, 1));
        assert!(
            body_caret_rect_placed(&split, &placed, fonts.as_ref(), 0, 0, 0, 1).is_none(),
            "the second forced line is not owned by page 0"
        );
        let end = body_caret_rect_placed(&split, &placed, fonts.as_ref(), 1, 0, 0, 999)
            .expect("past-end clamps on the final forced line");
        assert_eq!(end.page, 1);

        // Leading ASCII spaces get exact layout advances, while U+3000 consumes its real
        // PlacedGlyph. No whitespace boundary collapses to the empty paragraph x.
        let spaced = body_para_doc("  \u{3000}가", 20_000);
        let xs: Vec<f64> = (0..=4)
            .map(|offset| {
                body_caret_rect(&spaced, 0, 0, 0, offset)
                    .expect("whitespace boundary")
                    .x
            })
            .collect();
        assert!(
            xs.windows(2).all(|pair| pair[1] > pair[0]),
            "space/U+3000/visible advances stay monotonic: {xs:?}"
        );
        let pure = body_para_doc(" \u{3000}", 20_000);
        let pure_xs: Vec<f64> = (0..=2)
            .map(|offset| {
                body_caret_rect(&pure, 0, 0, 0, offset)
                    .expect("pure-whitespace boundary")
                    .x
            })
            .collect();
        assert!(
            pure_xs.windows(2).all(|pair| pair[1] > pair[0]),
            "pure ASCII/U+3000 whitespace must not collapse to empty-paragraph x: {pure_xs:?}"
        );
    }

    #[test]
    fn body_hit_wrap_boundary_keeps_page_local_visual_affinity() {
        let text = "가".repeat(5_000);
        let doc = body_para_doc(&text, 20_000);
        let placed = place(&doc, &[]);
        let fonts = own_render_fonts();
        let geom = body_paragraph_geom(&doc, &placed, fonts.as_ref(), 0, 0)
            .expect("long body paragraph geometry");
        let pair = geom
            .lines
            .windows(2)
            .find(|pair| pair[0].page != pair[1].page && pair[0].end == pair[1].start)
            .expect("a wrap boundary crosses pages");
        let (upstream, downstream) = (&pair[0], &pair[1]);

        let hit = body_text_hit_placed(
            &doc,
            &placed,
            fonts.as_ref(),
            upstream.page as u32,
            upstream.end_x / HWPUNIT_PER_PX + 10.0,
            (upstream.top + upstream.height / 2.0) / HWPUNIT_PER_PX,
        )
        .expect("right-edge click on upstream page");
        assert_eq!(hit.offset, upstream.end);
        assert_eq!(
            hit.caret.page, upstream.page as u32,
            "a page-local hit never embeds a caret from the next page"
        );
        assert!(
            (hit.caret.x - upstream.end_x / HWPUNIT_PER_PX).abs() < 0.01,
            "visual-affinity caret stays at the clicked line end"
        );

        let canonical = body_caret_rect_placed(
            &doc,
            &placed,
            fonts.as_ref(),
            downstream.page as u32,
            0,
            0,
            hit.offset,
        )
        .expect("address query has canonical downstream affinity");
        assert_eq!(canonical.page, downstream.page as u32);
        assert!(
            body_caret_rect_placed(
                &doc,
                &placed,
                fonts.as_ref(),
                upstream.page as u32,
                0,
                0,
                hit.offset,
            )
            .is_none(),
            "canonical address ownership remains downstream"
        );
    }

    #[test]
    fn body_caret_page_split_has_global_offsets_and_page_local_rects() {
        // One 1000-HWPUNIT line per 1700-HWPUNIT page under the default 160% advance. Forced line
        // breaks make the model offsets deterministic: "가\\n나\\n다" starts on offsets 0, 2, 4.
        let doc = body_para_doc("가\n나\n다", 1_700);
        let placed = place(&doc, &[]);
        assert_eq!(placed.pages.len(), 3, "the paragraph spans three pages");
        let fonts = own_render_fonts();
        let c0 = body_caret_rect_placed(&doc, &placed, fonts.as_ref(), 0, 0, 0, 0)
            .expect("offset 0 is on page 0");
        let c1 = body_caret_rect_placed(&doc, &placed, fonts.as_ref(), 1, 0, 0, 2)
            .expect("offset 2 is on page 1");
        let c2 = body_caret_rect_placed(&doc, &placed, fonts.as_ref(), 2, 0, 0, 4)
            .expect("offset 4 is on page 2");
        assert!(
            body_caret_rect_placed(&doc, &placed, fonts.as_ref(), 0, 0, 0, 2).is_none(),
            "an offset queried on the wrong fragment page is null"
        );
        let end = body_caret_rect_placed(&doc, &placed, fonts.as_ref(), 2, 0, 0, 999)
            .expect("past-end clamps to the paragraph end on page 2");
        assert!(end.x > c2.x, "paragraph-end caret follows the last glyph");

        for (page, want, caret) in [(0, 0, c0), (1, 2, c1), (2, 4, c2)] {
            let hit = body_text_hit_placed(
                &doc,
                &placed,
                fonts.as_ref(),
                page,
                caret.x + 0.1,
                caret.y + caret.h / 2.0,
            )
            .expect("caret-line click resolves");
            assert_eq!(
                hit.offset, want,
                "page {page} keeps the global model offset"
            );
            assert_eq!(hit.para_len, 5);
            assert_eq!(hit.caret.page, page);
        }
    }

    #[test]
    fn body_caret_placed_and_replacing_queries_match() {
        let doc = body_para_doc("앞 글자와 뒤 글자", 20_000);
        let placed = place(&doc, &[]);
        let fonts = own_render_fonts();
        let cached = body_caret_rect_placed(&doc, &placed, fonts.as_ref(), 0, 0, 0, 3);
        let bare = body_caret_rect(&doc, 0, 0, 0, 3);
        assert_eq!(
            serde_json::to_string(&cached).unwrap(),
            serde_json::to_string(&bare).unwrap(),
            "cached placement is a pure factoring"
        );
        let c = bare.expect("body caret");
        assert_eq!(
            serde_json::to_string(&body_text_hit_placed(
                &doc,
                &placed,
                fonts.as_ref(),
                0,
                c.x,
                c.y + c.h / 2.0,
            ))
            .unwrap(),
            serde_json::to_string(&body_text_hit(&doc, 0, c.x, c.y + c.h / 2.0)).unwrap(),
        );
    }

    /// A section-0 doc that is ONE tall single-column table on a SHORT page, so `place_doc` splits it
    /// across many page fragments (row-granular). Row `r`'s cell text is `"행{r}"`.
    fn tall_split_table_doc(rows: usize, page_height: i32) -> SemanticDoc {
        use hwp_model::document::{Block, Cell, Paragraph, Run, Section, Table};
        use hwp_model::prelude::Inline;
        let mut doc = SemanticDoc {
            char_shapes: vec![Default::default()],
            para_shapes: vec![Default::default()],
            ..Default::default()
        };
        let cells = (0..rows)
            .map(|r| Cell {
                row: r,
                col: 0,
                active: true,
                blocks: vec![Block::Paragraph(Paragraph {
                    runs: vec![Run {
                        char_shape: 0,
                        content: vec![Inline::Text(format!("행{r}"))],
                        ..Default::default()
                    }],
                    ..Default::default()
                })],
                ..Default::default()
            })
            .collect();
        let table = Table {
            rows,
            cols: 1,
            cells,
            col_widths: vec![1],
            ..Default::default()
        };
        let mut sec = Section::default();
        sec.page.width = 60000;
        sec.page.height = page_height;
        sec.page.margin_left = 0;
        sec.page.margin_top = 0;
        sec.page.margin_right = 0;
        sec.page.margin_bottom = 0;
        sec.blocks = vec![Block::Table(table)];
        doc.sections.push(sec);
        doc
    }

    #[test]
    fn table_cell_at_reports_global_row_on_a_split_fragment() {
        // 023 §함정 (1순위 예상 버그): a table SPLIT across pages must report a MODEL-GLOBAL row on a
        // LATER fragment — PlacedCell.row is already global, so `table_cell_at` returns it verbatim (NO
        // first_row re-add / fragment-local reset, the 009 desktop landmine). Round-trip: look a KNOWN
        // global row up BY ADDRESS (`table_cell_box` → its page + px box), click that box's center
        // (`table_cell_at`), and assert the hit's row is the SAME global index on a page > 0.
        let rows = 30usize;
        let doc = tall_split_table_doc(rows, 5000);
        let target_row = rows - 3; // a high row → guaranteed onto a later fragment
        let bx = table_cell_box(&doc, 0, 0, target_row, 0).expect("target row is placed");
        assert!(
            bx.page > 0,
            "row {target_row} must land on a later fragment (page>0), got page {}",
            bx.page
        );
        let hit = table_cell_at(&doc, bx.page, bx.x + bx.w / 2.0, bx.y + bx.h / 2.0)
            .expect("cell center hits a cell");
        assert_eq!(
            hit.row, target_row,
            "split fragment reports the GLOBAL row (no first_row double-add)"
        );
        assert_eq!(hit.col, 0);
        assert_eq!(hit.rows, rows, "the whole-table row count rides along");
        assert_eq!(
            hit.text,
            format!("행{target_row}"),
            "the hit's snippet is that global cell's text"
        );
        // A low row still resolves to its own global index (round-trip on page 0 too).
        let b0 = table_cell_box(&doc, 0, 0, 1, 0).expect("row 1 placed");
        let h0 =
            table_cell_at(&doc, b0.page, b0.x + b0.w / 2.0, b0.y + b0.h / 2.0).expect("row 1 hit");
        assert_eq!(h0.row, 1, "row 1 → global row 1");
    }

    #[test]
    fn table_cell_at_with_empty_matches_table_cell_at() {
        // Golden invariant (issue 022/023 §1): the injected-metric `_with` variant on an EMPTY slice is
        // byte-identical to the bare metric path — the wasm cell hit is a NEW entry point, the old one is
        // untouched. (The wasm binding always calls `_with`, so this pins its no-injection equivalence.)
        let doc = tall_split_table_doc(30, 5000);
        let bx = table_cell_box(&doc, 0, 0, 27, 0).expect("row 27 placed");
        let (px, py) = (bx.x + bx.w / 2.0, bx.y + bx.h / 2.0);
        let bare = table_cell_at(&doc, bx.page, px, py).expect("bare hit");
        let with = table_cell_at_with(&doc, bx.page, px, py, &[]).expect("with-empty hit");
        assert_eq!(
            (with.section, with.block, with.row, with.col),
            (bare.section, bare.block, bare.row, bare.col)
        );
        assert_eq!(with.text, bare.text);
        // A miss returns None (not a panic) on both paths (018 null policy).
        assert!(
            table_cell_at(&doc, 999, 0.0, 0.0).is_none(),
            "off-page → None"
        );
        assert!(
            table_cell_at_with(&doc, 0, -1.0, -1.0, &[]).is_none(),
            "off-table → None"
        );
    }

    #[test]
    fn table_grid_reports_active_cells_with_model_coords_and_none_for_non_table() {
        // issue 066: the AI doc-context grid must report every ACTIVE cell at its MODEL-GLOBAL
        // (row, col) — the SAME address SetTableCell writes — with the cell's current text, and a blank
        // value cell as empty text. Build a 2×2 table: (0,0)="아이디어명", (0,1)="" (blank value cell),
        // (1,0)="담당자", (1,1)="김철수", with a plain PARAGRAPH as block 0 so the non-table path is covered.
        use hwp_model::document::{Block, Cell, Paragraph, Run, Section, Table};
        use hwp_model::prelude::Inline;
        let cell = |r: usize, c: usize, text: &str| Cell {
            row: r,
            col: c,
            active: true,
            blocks: vec![Block::Paragraph(Paragraph {
                runs: if text.is_empty() {
                    vec![]
                } else {
                    vec![Run {
                        char_shape: 0,
                        content: vec![Inline::Text(text.to_string())],
                        ..Default::default()
                    }]
                },
                ..Default::default()
            })],
            ..Default::default()
        };
        let table = Table {
            rows: 2,
            cols: 2,
            cells: vec![
                cell(0, 0, "아이디어명"),
                cell(0, 1, ""),
                cell(1, 0, "담당자"),
                cell(1, 1, "김철수"),
            ],
            col_widths: vec![1, 1],
            ..Default::default()
        };
        let mut doc = SemanticDoc {
            char_shapes: vec![Default::default()],
            para_shapes: vec![Default::default()],
            ..Default::default()
        };
        let sec = Section {
            blocks: vec![
                Block::Paragraph(Paragraph::default()), // block 0 = a non-table paragraph
                Block::Table(table),                    // block 1 = the marked table
            ],
            ..Default::default()
        };
        doc.sections.push(sec);

        let grid = table_grid(&doc, 0, 1).expect("block 1 is a table");
        assert_eq!((grid.rows, grid.cols), (2, 2));
        assert_eq!(grid.cells.len(), 4, "every active cell is listed");
        let at = |r: usize, c: usize| {
            grid.cells
                .iter()
                .find(|g| g.row == r && g.col == c)
                .map(|g| g.text.as_str())
        };
        assert_eq!(at(0, 0), Some("아이디어명"));
        assert_eq!(at(0, 1), Some(""), "a blank value cell reports empty text");
        assert_eq!(at(1, 0), Some("담당자"));
        assert_eq!(at(1, 1), Some("김철수"));

        // A non-table block → None (the caller then attaches no grid); out-of-range → None (no panic).
        assert!(table_grid(&doc, 0, 0).is_none(), "paragraph block → None");
        assert!(table_grid(&doc, 9, 9).is_none(), "out-of-range → None");
    }

    #[test]
    fn placed_queries_equal_the_re_placing_queries() {
        // Issue 025 §동일성: a query answered from a SHARED `place()` result must be byte-identical to
        // the bare query that re-typesets internally — the cache surface is a pure factoring, not a new
        // geometry. Place ONCE, then compare every `_placed` variant to its self-placing sibling.
        let doc = doc_with_stacked_blocks();
        let placed = place(&doc, &[]);

        // own_hit_test: probe the centre of every stacked block's band.
        for probe_y in [50.0f64, 300.0, 500.0] {
            let bare = own_hit_test(&doc, 0, 40.0, probe_y);
            let cached = own_hit_test_placed(&doc, &placed, 0, 40.0, probe_y);
            assert_eq!(
                serde_json::to_string(&bare).unwrap(),
                serde_json::to_string(&cached).unwrap(),
                "own_hit_test == own_hit_test_placed at y={probe_y}"
            );
        }
        // blocks_in_rect over the whole page.
        assert_eq!(
            serde_json::to_string(&blocks_in_rect(&doc, 0, 0.0, 0.0, 1e5, 1e5)).unwrap(),
            serde_json::to_string(&blocks_in_rect_placed(&doc, &placed, 0, 0.0, 0.0, 1e5, 1e5))
                .unwrap(),
        );
        // page geometry.
        assert_eq!(
            serde_json::to_string(&page_geometry(&doc, 0)).unwrap(),
            serde_json::to_string(&page_geometry_placed(&placed, 0)).unwrap(),
        );
        // A table lives at block 1 — its outer box + cell hit + col boundaries all match.
        let tb = table_bbox(&doc, 0, 0, 1).expect("table present");
        assert_eq!(
            serde_json::to_string(&Some(&tb)).unwrap(),
            serde_json::to_string(&table_bbox_placed(&placed, 0, 0, 1)).unwrap(),
        );
        let (cx, cy) = (tb.x + tb.w / 2.0, tb.y + tb.h / 2.0);
        assert_eq!(
            serde_json::to_string(&table_at(&doc, 0, cx, cy)).unwrap(),
            serde_json::to_string(&table_at_placed(&placed, 0, cx, cy)).unwrap(),
        );
        assert_eq!(
            serde_json::to_string(&table_cell_at(&doc, 0, cx, cy)).unwrap(),
            serde_json::to_string(&table_cell_at_placed(&doc, &placed, 0, cx, cy)).unwrap(),
        );
        assert_eq!(
            serde_json::to_string(&table_col_boundaries(&doc, 0, 0, 1)).unwrap(),
            serde_json::to_string(&table_col_boundaries_placed(&doc, &placed, 0, 0, 1)).unwrap(),
        );
    }

    #[test]
    fn place_empty_injection_equals_place_via_with_variants() {
        // The `_with` family and the bare family must both fold onto `place()`: an empty injection is
        // byte-identical, so a `_placed` result driven by `place(&doc, &[])` equals the `_with(&[])` path.
        let doc = tall_split_table_doc(30, 5000);
        let placed = place(&doc, &[]);
        let bx = table_cell_box_placed(&placed, 0, 0, 27, 0).expect("row 27 placed");
        let (px, py) = (bx.x + bx.w / 2.0, bx.y + bx.h / 2.0);
        assert_eq!(
            serde_json::to_string(&table_cell_at_with(&doc, bx.page, px, py, &[])).unwrap(),
            serde_json::to_string(&table_cell_at_placed(
                &doc,
                &place(&doc, &[]),
                bx.page,
                px,
                py
            ))
            .unwrap(),
        );
        // table_cell_box likewise round-trips through the placed surface.
        assert_eq!(
            serde_json::to_string(&table_cell_box(&doc, 0, 0, 27, 0)).unwrap(),
            serde_json::to_string(&table_cell_box_placed(&placed, 0, 0, 27, 0)).unwrap(),
        );
    }

    #[test]
    fn guard_leaves_formatting_and_shading_ops_untouched() {
        // Only text-fill (SetTableCell) writes are guarded; a shade op on the header must survive
        // (freeform "헤더 색 바꿔줘" through a preset must still work).
        let doc = doc_with_table();
        let anchors = r#"[{"kind":"table","section":0,"block":1,"label":"표"}]"#;
        let mut ops = vec![
            Op::SetTableCellShade {
                section: 0,
                index: 1,
                sel: CellSel::Row(0),
                shade: Some("#D9E1F2".into()),
            },
            fill(0, 0), // header text → stripped
        ];
        let blocked = protect_table_header_rows(&doc, &mut ops, Some(anchors));
        assert_eq!(blocked, 1);
        assert_eq!(ops.len(), 1);
        assert!(
            matches!(ops[0], Op::SetTableCellShade { .. }),
            "shade op is preserved"
        );
    }

    // ── issue 064 Tier-2: descending CellPath ────────────────────────────────
    /// A section-0 doc whose block 1 is a 2×1 OUTER table; its cell (0,0) holds a NESTED 2×2 table
    /// (blocks `[Paragraph(""), Table(nested)]`, so the nested table is at cell-block index 1). The outer
    /// table has 2 rows, so `unwrap_frame_table` does NOT promote it — the nested grid is drawn by
    /// `place_nested_table` with its own provenance.
    fn doc_with_nested_table() -> SemanticDoc {
        use hwp_model::document::{Block, Cell, Paragraph, Run, Section, Table};
        use hwp_model::prelude::Inline;
        let mut doc = SemanticDoc {
            char_shapes: vec![Default::default()],
            para_shapes: vec![Default::default()],
            ..Default::default()
        };
        doc.sections.push(Section {
            blocks: vec![Block::Paragraph(Paragraph::default())],
            ..Default::default()
        });
        hwp_ops::apply(
            &mut doc,
            &Op::InsertTableAt {
                opts: Default::default(),
                section: 0,
                index: 1,
                rows: vec![
                    vec![CellSpec {
                        text: "".into(),
                        ..Default::default()
                    }],
                    vec![CellSpec {
                        text: "아래".into(),
                        ..Default::default()
                    }],
                ],
            },
        )
        .expect("outer table");
        let mk_para = |s: &str| {
            Block::Paragraph(Paragraph {
                runs: vec![Run {
                    char_shape: 0,
                    content: vec![Inline::Text(s.into())],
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
        if let Block::Table(t) = &mut doc.sections[0].blocks[1] {
            let cell00 = t
                .cells
                .iter_mut()
                .find(|c| c.active && c.row == 0 && c.col == 0)
                .unwrap();
            cell00.blocks.push(Block::Table(nested)); // → [Paragraph(""), Table(nested)] (index 1)
        }
        doc
    }

    #[test]
    fn table_cell_at_resolves_nested_leaf_path() {
        let doc = doc_with_nested_table();
        let placed = place(&doc, &[]);
        // The nested table's PlacedTable is the one carrying ancestor provenance.
        let (pi, nt) = placed
            .pages
            .iter()
            .enumerate()
            .find_map(|(pi, pg)| {
                pg.tables
                    .iter()
                    .find(|t| !t.ancestors.is_empty())
                    .map(|t| (pi, t))
            })
            .expect("a nested PlacedTable with descent provenance");
        assert_eq!(nt.ancestors.len(), 1, "one ancestor cell (the outer (0,0))");
        assert_eq!(
            nt.self_block, 1,
            "nested Block::Table sits at cell-block index 1"
        );
        let leaf = nt
            .cells
            .iter()
            .find(|c| c.row == 1 && c.col == 1)
            .expect("nested (1,1) placed");
        let k = HWPUNIT_PER_PX;
        let px = (leaf.x + leaf.w / 2.0) / k;
        let py = (leaf.y + leaf.h / 2.0) / k;
        let table_hit =
            table_at_placed(&placed, pi as u32, px, py).expect("nested table hit resolves");
        assert_eq!(
            table_hit.path,
            nt.ancestors
                .iter()
                .map(CellAddrDto::from)
                .collect::<Vec<_>>(),
            "table selection carries its parent-cell path"
        );
        assert_eq!(
            table_hit.self_block, 1,
            "table selection carries its block index inside that cell"
        );
        let hit = table_cell_at_placed(&doc, &placed, pi as u32, px, py)
            .expect("nested cell hit resolves");
        // The DEEPER path wins (rfind picks the innermost table).
        assert_eq!(hit.path.len(), 2, "1-deep nesting → length-2 CellPath");
        assert_eq!(
            hit.path[0],
            CellAddrDto {
                block: 1,
                row: 0,
                col: 0
            },
            "level 0 = outer table block, its (0,0) cell"
        );
        assert_eq!(
            hit.path[1],
            CellAddrDto {
                block: 1,
                row: 1,
                col: 1
            },
            "level 1 = nested Block::Table (index 1), its (1,1) leaf"
        );
        // Flat row/col mirror the LEAF for back-compat; the leaf reads its own text "D".
        assert_eq!((hit.row, hit.col), (1, 1));
        assert_eq!(hit.text, "D");
    }

    #[test]
    fn cell_boxes_lists_every_placed_cell_with_text_and_page_rect() {
        let doc = doc_with_table(); // block 1 = 3×2 table
        let placed = place(&doc, &[]);
        let boxes = cell_boxes_placed(&doc, &placed, 0);
        assert_eq!(boxes.len(), 6, "3 rows × 2 cols");
        let mut addrs: Vec<(usize, usize, usize)> =
            boxes.iter().map(|b| (b.block, b.row, b.col)).collect();
        addrs.sort();
        assert_eq!(
            addrs,
            vec![
                (1, 0, 0),
                (1, 0, 1),
                (1, 1, 0),
                (1, 1, 1),
                (1, 2, 0),
                (1, 2, 1)
            ]
        );
        for b in &boxes {
            assert!(
                b.w > 0.0 && b.h > 0.0 && b.x >= 0.0 && b.y >= 0.0,
                "{b:?}",
                b = b.text
            );
            assert_eq!(b.path.len(), 1, "top-level table → length-1 path");
            assert_eq!(
                (b.path[0].block, b.path[0].row, b.path[0].col),
                (b.block, b.row, b.col)
            );
        }
        let text = |r, c| {
            boxes
                .iter()
                .find(|b| b.row == r && b.col == c)
                .unwrap()
                .text
                .clone()
        };
        assert_eq!((text(0, 0).as_str(), text(0, 1).as_str()), ("항목", "내용"));
        // 같은 칸의 상자는 `table_cell_at` 이 같은 점에서 답하는 사각형과 같다
        let b = boxes.iter().find(|b| b.row == 1 && b.col == 1).unwrap();
        let hit = table_cell_at_placed(&doc, &placed, 0, b.x + b.w / 2.0, b.y + b.h / 2.0).unwrap();
        assert_eq!((hit.row, hit.col), (1, 1));
        assert!((hit.x - b.x).abs() < 1e-6 && (hit.w - b.w).abs() < 1e-6);
    }

    #[test]
    fn cell_boxes_split_table_fragment_keeps_model_global_rows_per_page() {
        let doc = doc_with_table(); // block 1 = 3×2 table
        let mut placed = place(&doc, &[]);
        // 표를 쪽 사이에서 가른 것처럼 — 0쪽은 행 0..2, 1쪽 조각은 행 2..3(`first_row` = 2)
        let mut frag = placed.pages[0].tables[0].clone();
        let (keep, moved): (Vec<_>, Vec<_>) = frag.cells.iter().cloned().partition(|c| c.row < 2);
        placed.pages[0].tables[0].cells = keep;
        placed.pages[0].tables[0].last_row = 2;
        frag.cells = moved;
        frag.first_row = 2;
        frag.last_row = 3;
        let mut page1 = hwp_typeset::PlacedPage::default();
        page1.tables.push(frag);
        placed.pages.push(page1);
        let rows = |page: u32| {
            let mut r: Vec<usize> = cell_boxes_placed(&doc, &placed, page)
                .iter()
                .map(|b| b.row)
                .collect();
            r.sort();
            r
        };
        assert_eq!(rows(0), vec![0, 0, 1, 1]);
        assert_eq!(
            rows(1),
            vec![2, 2],
            "조각의 행은 모델 전역(2) 그대로 — first_row 를 다시 더하지 않는다"
        );
        let b = &cell_boxes_placed(&doc, &placed, 1)[0];
        assert_eq!((b.block, b.path[0].row), (1, 2));
    }

    #[test]
    fn cell_boxes_flags_cells_that_hold_objects_even_without_text() {
        let doc = doc_with_nested_table();
        let placed = place(&doc, &[]);
        let boxes = cell_boxes_placed(&doc, &placed, 0);
        // 바깥 표의 (0,0) 칸은 안쪽 표를 품는다 — 글이 없어도 빈 칸이 아니다
        let outer = boxes
            .iter()
            .find(|b| b.path.len() == 1 && b.row == 0 && b.col == 0)
            .expect("outer (0,0)");
        assert!(outer.objects, "안쪽 표를 품은 칸");
        // 안쪽 표의 글 칸 · 평범한 칸은 아니다
        let leaf = boxes
            .iter()
            .find(|b| b.path.len() == 2 && b.row == 1 && b.col == 1)
            .expect("nested (1,1)");
        assert!(!leaf.objects);
    }

    #[test]
    fn cell_boxes_paragraph_blocks_preserve_nested_reading_order_507() {
        use hwp_model::prelude::{Block, Inline, Paragraph, Run};
        let mut doc = doc_with_nested_table();
        if let Block::Table(t) = &mut doc.sections[0].blocks[1] {
            let cell = t
                .cells
                .iter_mut()
                .find(|c| c.row == 0 && c.col == 0)
                .unwrap();
            cell.blocks.push(Block::Paragraph(Paragraph {
                runs: vec![Run {
                    char_shape: 0,
                    content: vec![Inline::Text("after\nlast".into())],
                    ..Default::default()
                }],
                ..Default::default()
            }));
        }
        let placed = place(&doc, &[]);
        let boxes = cell_boxes_placed(&doc, &placed, 0);
        let outer = boxes
            .iter()
            .find(|b| b.path.len() == 1 && b.row == 0 && b.col == 0)
            .unwrap();
        assert_eq!(outer.paragraph_blocks, vec![0, 2, 2]);
        let leaf = boxes
            .iter()
            .find(|b| b.path.len() == 2 && b.row == 0 && b.col == 0)
            .unwrap();
        assert_eq!(leaf.paragraph_blocks, vec![0]);
    }

    #[test]
    fn cell_boxes_includes_nested_cells_with_full_path_and_no_page_is_empty() {
        let doc = doc_with_nested_table();
        let placed = place(&doc, &[]);
        let boxes = cell_boxes_placed(&doc, &placed, 0);
        let nested: Vec<_> = boxes.iter().filter(|b| b.path.len() == 2).collect();
        assert!(!nested.is_empty(), "중첩 표 칸도 나온다");
        let leaf = nested
            .iter()
            .find(|b| b.row == 1 && b.col == 1)
            .expect("nested (1,1)");
        assert_eq!(leaf.text, "D");
        assert_eq!(
            (leaf.path[0].block, leaf.path[0].row, leaf.path[0].col),
            (1, 0, 0)
        );
        assert_eq!(
            (leaf.path[1].block, leaf.path[1].row, leaf.path[1].col),
            (1, 1, 1)
        );
        assert_eq!(leaf.block, 1, "바깥 표의 구역 블록 번호");
        assert!(cell_boxes_placed(&doc, &placed, 99).is_empty());
    }

    #[test]
    fn table_cell_at_non_nested_stays_length_1() {
        // A plain top-level table (no nesting) resolves the flat quad as a length-1 path — 100% back-compat.
        let doc = doc_with_table();
        let placed = place(&doc, &[]);
        let t = placed.pages[0]
            .tables
            .iter()
            .find(|t| t.ancestors.is_empty())
            .expect("top-level table");
        let cell = t
            .cells
            .iter()
            .find(|c| c.row == 1 && c.col == 0)
            .expect("cell (1,0)");
        let k = HWPUNIT_PER_PX;
        let px = (cell.x + cell.w / 2.0) / k;
        let py = (cell.y + cell.h / 2.0) / k;
        let hit = table_cell_at_placed(&doc, &placed, 0, px, py).expect("cell hit");
        assert_eq!(hit.path.len(), 1, "no nesting → length-1 path");
        assert_eq!(
            hit.path[0],
            CellAddrDto {
                block: 1,
                row: 1,
                col: 0
            }
        );
        assert_eq!((hit.section, hit.block, hit.row, hit.col), (0, 1, 1, 0));
        assert!(!hit.nested, "a plain cell is not nested");
    }

    /// #618 — 대체 글꼴에서 쌍점 · 숫자 등이 `scale_x < 1.0` 으로 압축돼 그려져도 캐럿 `x` 와
    /// 히트테스트는 `PlacedGlyph.x` · 조판 advance 기준 그대로다.
    #[test]
    fn body_caret_x_matches_placed_glyph_x_when_scale_x_is_compressed() {
        use hwp_model::prelude::*;

        let text = "한글 13:00~17:00(4h)";
        let mut doc = SemanticDoc::default();
        doc.char_shapes.push(CharShape::default());
        doc.para_shapes.push(ParaShape::default());
        doc.sections.push(Section {
            blocks: vec![Block::Paragraph(Paragraph {
                runs: vec![Run {
                    char_shape: 0,
                    content: vec![Inline::Text(text.into())],
                    ..Default::default()
                }],
                ..Default::default()
            })],
            ..Default::default()
        });
        let fonts = own_render_fonts();
        let placed = place(&doc, &[]);
        #[cfg(feature = "shaper")]
        assert!(
            placed.pages[0]
                .glyphs
                .iter()
                .any(|g| g.ch == ':' && g.scale_x < 1.0),
            "shaper 경로에서 쌍점은 실제로 압축(scale_x < 1.0)돼야 한다"
        );
        let mut glyphs = placed.pages[0].glyphs.iter();
        for (offset, ch) in text.chars().enumerate() {
            let c = body_caret_rect_placed(&doc, &placed, fonts.as_ref(), 0, 0, 0, offset)
                .unwrap_or_else(|| panic!("오프셋 {offset} 캐럿 없음"));
            if ch == ' ' {
                continue;
            }
            let g = glyphs.next().expect("놓인 글자");
            assert_eq!(g.ch, ch);
            assert!(
                (c.x * HWPUNIT_PER_PX - g.x).abs() < 0.5,
                "오프셋 {offset}('{ch}', scale_x={}): 캐럿 x {} ≠ PlacedGlyph.x {}",
                g.scale_x,
                c.x * HWPUNIT_PER_PX,
                g.x
            );
            let hit =
                body_text_hit_placed(&doc, &placed, fonts.as_ref(), 0, c.x + 0.1, c.y + c.h / 2.0)
                    .expect("클릭 히트");
            assert_eq!(hit.offset, offset, "오프셋 {offset}('{ch}') 왕복 히트");
        }
    }

    /// #638 — 명조 대체 글꼴에서 줄어든 【 「 의 잉크를 당겨 그려도(`ink_dx < 0`) 본문 캐럿 · 히트는 `PlacedGlyph.x`
    /// (논리 칸 왼쪽) 그대로다. 문단 맨 앞의 【 는 문단 띠 왼쪽에 있어야 띠 안 글자로 잡히고, 「.【」 는 앞 글자보다 오른쪽이어야
    /// 글자 순서가 뒤집히지 않는다. 범위 선택 상자는 이 캐럿들로 만들어지므로(editor-core `caretRange`) 같은 자리를 지킨다.
    /// 장평 95% · 자간 −6% 도 본다.
    #[test]
    fn body_caret_and_hit_stay_on_logical_x_when_bracket_ink_is_pulled() {
        use hwp_model::prelude::*;

        let text = "【가나다】 「가나」.【라마】";
        for (ratio, spacing) in [(100u8, 0i8), (95, -6)] {
            let mut doc = SemanticDoc::default();
            doc.char_shapes.push(CharShape {
                font_family: Some("함초롬바탕".into()),
                ratio: PerScript::uniform(ratio),
                spacing: PerScript::uniform(spacing),
                ..Default::default()
            });
            doc.para_shapes.push(ParaShape::default());
            doc.sections.push(Section {
                blocks: vec![Block::Paragraph(Paragraph {
                    runs: vec![Run {
                        char_shape: 0,
                        content: vec![Inline::Text(text.into())],
                        ..Default::default()
                    }],
                    ..Default::default()
                })],
                ..Default::default()
            });
            let fonts = own_render_fonts();
            let placed = place(&doc, &[]);
            let glyphs = &placed.pages[0].glyphs;
            #[cfg(feature = "shaper")]
            assert!(
                glyphs
                    .first()
                    .is_some_and(|g| g.ch == '【' && g.ink_dx < 0.0)
                    && glyphs.iter().filter(|g| g.ink_dx < 0.0).count() >= 3,
                "shaper 경로에서 명조 【 「 는 실제로 당겨져야 한다(문단 맨 앞 포함)"
            );
            assert!(
                glyphs.windows(2).all(|w| w[1].x > w[0].x),
                "장평 {ratio}% · 자간 {spacing}%: 글자 x 는 글 순서대로 늘어난다"
            );
            let mut glyph_iter = glyphs.iter();
            for (offset, ch) in text.chars().enumerate() {
                let c = body_caret_rect_placed(&doc, &placed, fonts.as_ref(), 0, 0, 0, offset)
                    .unwrap_or_else(|| {
                        panic!("장평 {ratio}% · 자간 {spacing}%: 오프셋 {offset} 캐럿 없음")
                    });
                if ch == ' ' {
                    continue;
                }
                let g = glyph_iter.next().expect("놓인 글자");
                assert_eq!(g.ch, ch);
                assert!(
                    (c.x * HWPUNIT_PER_PX - g.x).abs() < 0.5,
                    "오프셋 {offset}('{ch}', ink_dx={}): 캐럿 x {} ≠ PlacedGlyph.x {}",
                    g.ink_dx,
                    c.x * HWPUNIT_PER_PX,
                    g.x
                );
                let hit = body_text_hit_placed(
                    &doc,
                    &placed,
                    fonts.as_ref(),
                    0,
                    c.x + 0.1,
                    c.y + c.h / 2.0,
                )
                .expect("클릭 히트");
                assert_eq!(hit.offset, offset, "오프셋 {offset}('{ch}') 왕복 히트");
            }
            let end = body_caret_rect_placed(
                &doc,
                &placed,
                fonts.as_ref(),
                0,
                0,
                0,
                text.chars().count(),
            )
            .expect("문단 끝 캐럿");
            let last = glyphs.last().expect("마지막 글자");
            assert!(
                end.x * HWPUNIT_PER_PX > last.x,
                "범위 끝(문단 끝) 캐럿은 마지막 글자의 논리 x 오른쪽"
            );
        }
    }

    #[test]
    fn emit_html_follows_para_anchored_table_visual_order() {
        use hwp_model::prelude::*;
        let mk_para = |text: &str, is_anchor: bool, span: Option<(usize, usize)>| {
            Block::Paragraph(Paragraph {
                para_shape: 0,
                is_table_anchor: is_anchor,
                runs: if text.is_empty() {
                    Vec::new()
                } else {
                    vec![Run {
                        char_shape: 0,
                        char_ref: None,
                        content: vec![Inline::Text(text.into())],
                    }]
                },
                source: span.map(|s| ParaSource {
                    span: s,
                    para_pr: None,
                    style: None,
                    id: None,
                    simple: false,
                    shape_edit_runs: None,
                    elements: Vec::new(),
                    elements_edited: false,
                    text_zone: None,
                }),
                ..Paragraph::default()
            })
        };
        let mk_tbl = |label: &str, span: (usize, usize), in_host_line: bool, voff: Option<i32>| {
            let cell = Cell {
                row: 0,
                col: 0,
                blocks: vec![mk_para(label, false, None)],
                ..Cell::default()
            };
            Block::Table(Table {
                rows: 1,
                cols: 1,
                cells: vec![cell],
                in_host_line,
                para_anchor_vert_offset: voff,
                src_span: Some(span),
                ..Table::default()
            })
        };

        // 1. Section-level mixed host: XML order [big(voff=7306), hdr(inline), host] → HTML puts hdr before big.
        // 2. Nested cell: XML order [nested(voff=1630), caption_para("셀캡션")] → HTML puts caption before nested.
        let nested_tbl = mk_tbl("중첩내부", (100, 110), false, Some(1_630));
        let outer_tbl = Block::Table(Table {
            rows: 1,
            cols: 1,
            cells: vec![Cell {
                row: 0,
                col: 0,
                blocks: vec![nested_tbl, mk_para("셀캡션", false, Some((90, 120)))],
                ..Cell::default()
            }],
            in_host_line: true,
            src_span: Some((20, 30)),
            ..Table::default()
        });
        // 3. Section-level text-only host: XML order [text_only_tbl(voff=2500), "본문글"] → stays table before text.
        let doc = SemanticDoc {
            char_shapes: vec![CharShape::default()],
            para_shapes: vec![ParaShape::default()],
            sections: vec![Section {
                blocks: vec![
                    mk_tbl("큰본표", (10, 20), false, Some(7_306)),
                    outer_tbl,
                    mk_para("", true, Some((0, 40))),
                    mk_tbl("단독표", (210, 220), false, Some(2_500)),
                    mk_para("본문글", false, Some((200, 230))),
                ],
                ..Section::default()
            }],
            ..SemanticDoc::default()
        };

        let html = emit_html(&doc, None);
        let pos_cap = html.find("셀캡션").expect("cell caption in html");
        let pos_nested = html.find("중첩내부").expect("nested table in html");
        let pos_big = html.find("큰본표").expect("big anchored table in html");
        let pos_solo_tbl = html
            .find("단독표")
            .expect("text-only anchored table in html");
        let pos_body_txt = html.find("본문글").expect("text-only host text in html");

        assert!(
            pos_cap < pos_nested,
            "nested cell caption ({pos_cap}) must precede nested anchored table ({pos_nested})"
        );
        assert!(
            pos_nested < pos_big,
            "inline outer table ({pos_nested}) must precede deferred big table ({pos_big})"
        );
        assert!(
            pos_solo_tbl < pos_body_txt,
            "section text-only host keeps legacy table ({pos_solo_tbl}) before text ({pos_body_txt})"
        );
        // Live document block order must remain unmutated (XML order).
        assert!(matches!(
            &doc.sections[0].blocks[0],
            Block::Table(t) if t.para_anchor_vert_offset == Some(7_306)
        ));

        // 4. An inline table on the line below its host's text: the text first, with no anchored table around.
        let mut below = mk_tbl("아래표", (10, 20), true, None);
        if let Block::Table(t) = &mut below {
            t.below_host_text = true;
        }
        let doc = SemanticDoc {
            char_shapes: vec![CharShape::default()],
            para_shapes: vec![ParaShape::default()],
            sections: vec![Section {
                blocks: vec![below, mk_para("윗글", false, Some((0, 40)))],
                ..Section::default()
            }],
            ..SemanticDoc::default()
        };
        let html = emit_html(&doc, None);
        assert!(
            html.find("윗글") < html.find("아래표"),
            "the text above its table"
        );
    }
}
