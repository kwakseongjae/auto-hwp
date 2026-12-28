//! Typography / layout engine — the separable "(B) layout" half of the typography subsystem.
//!
//! Pure function: (paragraphs + resolved char/para shapes + page setup + injected font metrics) →
//! line segments + pagination. This is THE production critical path (PLAN §3.1, GUI memory seam #1):
//! it gates faithful in-app rendering, our own `linesegarray` emission (so rhwp/Hancom paginate our
//! converted .hwpx correctly), and the WYSIWYG caret (screen↔doc coordinate mapping).
//!
//! STATUS: a real greedy line-breaker + vertical-accumulation paginator. The DEFAULT build runs on
//! per-script APPROXIMATE metrics ([`ApproxFontMetrics`]); the `shaper` feature swaps in a real
//! rustybuzz (pure-Rust HarfBuzz) advance/metrics path ([`shaper::RealFontMetrics`]) with 자간/장평
//! scaling from the [`CharShape`]. NOT YET: Korean 금칙 (kinsoku), 배분/나눔 justification,
//! cluster-aware line breaking, vertical text. Those layer on this skeleton.

use hwp_model::prelude::*;

#[cfg(feature = "shaper")]
pub mod shaper;
#[cfg(feature = "shaper")]
pub use shaper::RealFontMetrics;

/// 한컴 PDF 실측 기반 근사 글자 전진 폭 표 (이슈 #610).
pub mod advance_table;
pub use advance_table::approx_advance_em;

/// Hanyang-PUA 옛한글 → 첫가끝 자모 매핑 (이슈 062-2, KTUG Public Domain 표). 텍스트 처리 지점
/// (`subst_glyph` 측정 프록시 + `place::paragraph_glyphs` 그리기 확장)에서 소비된다.
mod old_hangul;

/// Content-free differential diagnostics for two already-positioned documents. This never replaces
/// layout or rendering; it only classifies evidence produced by the shared typesetter.
pub mod diagnostic;
pub use diagnostic::{
    compare_placed_docs, GeometryDeltaSummary, PagePlacementDelta, PlacedDocDeltaReport,
};

/// Positioned layout (glyphs/images/boxes per page) — the paint-IR bridge consumed by `hwp-render`.
pub mod place;
pub use place::{
    block_line_pages, block_pages, cell_caret_rect, cell_caret_rect_path, cell_text_hit,
    column_offsets, page_usage, place_doc, row_offsets, table_cell_fits, BlockKind, CellAddr,
    CellCaretRect, CellFit, CellTextHit, PageNumberOffNotice, PageUsage, PlacedBlock, PlacedCell,
    PlacedClippedCell, PlacedDoc, PlacedGlyph, PlacedGlyphOrigin, PlacedImage, PlacedPage,
    PlacedRect, PlacedTable, PlacedUndrawnShape, UndrawnShape,
};

/// Default line advance as a fraction of the line's max glyph size (≈ 160% line spacing) when a
/// paragraph carries no explicit percent line spacing.
const DEFAULT_LINESPACE: f64 = 1.6;
/// Baseline as a fraction of the line height (matches Hancom's 850/1000 convention).
pub(crate) const BASELINE_RATIO: f64 = 0.85;
/// Stored HWPX lineseg caches are untrusted hints, never authority to manufacture unbounded pages.
/// Real public fixtures need single digits; this ceiling is intentionally generous and fail-closed.
const MAX_SOURCE_CELL_PAGE_SEGMENTS: usize = 256;

/// 본문 상자(HWPUNIT) — `(원점_x, 원점_y, 너비, 높이)`. **쪽수 계산의 단일 진실**이라
/// `NaiveLayout`·`place_doc`·`block_pages` 셋이 전부 이걸 거쳐야 LOCKSTEP 이 깨지지 않는다.
///
/// 왜 별도 함수인가(이슈 074): 한컴의 본문 상자는 `여백 top/bottom` 만으로 정해지지 않는다.
/// **머리말/꼬리말 여백은 위/아래 여백에 더해지고, 제본 여백은 왼쪽 여백에 더해진다**
/// (한컴 도움말 = rhwp `PageAreas::from_page_def_for_page`: `content_top = margin_header +
/// margin_top`, `content_bottom = height − margin_footer − margin_bottom`). 이 셋을 빼먹으면
/// 본문이 실제보다 길어져 페이지를 덜 넘긴다 — benchmark1 기준 본문 높이 77103 vs 실제 71435
/// (+7.9%), benchmark1.hwpx 는 77103 vs 68599 (+12.4%) 였고 그만큼 쪽수가 모자랐다.
///
/// 한컴 실측 대조(benchmark1.hwp): 한컴이 저장한 `<hp:lineseg>` 의 최대 세로 위치가 71891 로
/// **71435 짜리 본문 상자에 맞고 77103 에는 한참 못 미친다** — 즉 71435 가 한컴이 실제로 쓴
/// 본문 높이다.
/// Paper size used for layout/paint. HWP5 stores unswapped A4 + `landscape=true`;
/// rhwp swaps at render (`PageAreas::from_page_def_for_page`). OWPML likewise stores
/// short/long paper edges plus a separate NARROWLY/WIDELY orientation token, so we
/// swap only when the landscape flag is set and the stored box is still portrait.
pub fn display_paper(page: &PageSetup) -> (i32, i32) {
    if page.landscape && page.width < page.height {
        (page.height, page.width)
    } else {
        (page.width, page.height)
    }
}

pub fn body_box(page: &PageSetup) -> (f64, f64, f64, f64) {
    let (pw, ph) = display_paper(page);
    let left = page.margin_left + page.margin_gutter.max(0);
    let top = page.margin_top + page.margin_header.max(0);
    let bottom = page.margin_bottom + page.margin_footer.max(0);
    let w = (pw - left - page.margin_right).max(1) as f64;
    let h = (ph - top - bottom).max(1) as f64;
    (left as f64, top as f64, w, h)
}

/// One column body box relative to the section body's left edge. Returned in **flow order**; an RTL
/// layout therefore yields the physically rightmost box first while every `x` remains page-relative.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColumnBox {
    pub x: f64,
    pub width: f64,
}

/// Resolve source-neutral absolute column geometry against the actual body width. The empty/default
/// layout is exactly the historic single-column body. Invalid editor-created geometry degrades to a
/// single bounded column; strict file parsers reject it before it reaches this defensive layer.
pub fn column_boxes(layout: &ColumnLayout, body_w: f64) -> Vec<ColumnBox> {
    if layout.widths.is_empty()
        || layout.widths.iter().any(|width| *width <= 0)
        || layout.gaps.len() + 1 != layout.widths.len()
        || layout.gaps.iter().any(|gap| *gap < 0)
    {
        return vec![ColumnBox {
            x: 0.0,
            width: body_w.max(1.0),
        }];
    }

    let raw_total = layout.widths.iter().map(|value| *value as f64).sum::<f64>()
        + layout.gaps.iter().map(|value| *value as f64).sum::<f64>();
    if raw_total <= 0.0 {
        return vec![ColumnBox {
            x: 0.0,
            width: body_w.max(1.0),
        }];
    }
    // Small integer-rounding residue is absorbed by the same scale as a defensive over-wide input;
    // this guarantees the final box cannot escape the body right edge.
    let scale = body_w.max(1.0) / raw_total;
    let mut x = 0.0;
    let mut boxes = Vec::with_capacity(layout.widths.len());
    for (index, width) in layout.widths.iter().enumerate() {
        let width = *width as f64 * scale;
        boxes.push(ColumnBox { x, width });
        if let Some(gap) = layout.gaps.get(index) {
            x += width + *gap as f64 * scale;
        }
    }
    if layout.direction == ColumnDirection::RightToLeft {
        boxes.reverse();
    }
    boxes
}

/// Shared vertical/column cursor used by all three pagination paths. Keeping transitions here makes
/// page-count LOCKSTEP structural instead of relying on three hand-copied interpretations.
#[derive(Clone, Debug)]
pub(crate) struct ColumnFlow {
    boxes: Vec<ColumnBox>,
    column: usize,
    zone_top: f64,
    vert: f64,
    max_vert: f64,
}

impl ColumnFlow {
    pub(crate) fn new(body_w: f64) -> Self {
        Self {
            boxes: column_boxes(&ColumnLayout::default(), body_w),
            column: 0,
            zone_top: 0.0,
            vert: 0.0,
            max_vert: 0.0,
        }
    }

    pub(crate) fn box_now(&self) -> ColumnBox {
        self.boxes[self.column]
    }

    pub(crate) fn column_index(&self) -> usize {
        self.column
    }

    pub(crate) fn min_width(&self) -> f64 {
        self.boxes
            .iter()
            .map(|column| column.width)
            .fold(f64::INFINITY, f64::min)
            .max(1.0)
    }

    pub(crate) fn y(&self) -> f64 {
        self.zone_top + self.vert
    }

    pub(crate) fn vert(&self) -> f64 {
        self.vert
    }

    pub(crate) fn add(&mut self, value: f64) {
        self.vert += value;
        self.max_vert = self.max_vert.max(self.vert);
    }

    pub(crate) fn set_vert(&mut self, value: f64) {
        self.vert = value;
        self.max_vert = self.max_vert.max(self.vert);
    }

    pub(crate) fn available_height(&self, body_h: f64) -> f64 {
        (body_h - self.zone_top).max(1.0)
    }

    /// Advance to the next flow column. Returns true when the caller must create a fresh page.
    pub(crate) fn advance_column(&mut self) -> bool {
        self.max_vert = self.max_vert.max(self.vert);
        if self.column + 1 < self.boxes.len() {
            self.column += 1;
            self.vert = 0.0;
            false
        } else {
            self.reset_page();
            true
        }
    }

    pub(crate) fn reset_page(&mut self) {
        self.column = 0;
        self.zone_top = 0.0;
        self.vert = 0.0;
        self.max_vert = 0.0;
    }

    /// Close the current column zone at its greatest consumed height and activate new geometry.
    /// Returns true when the new zone cannot start on this page and must begin on a fresh page.
    pub(crate) fn start_zone(&mut self, layout: &ColumnLayout, body_w: f64, body_h: f64) -> bool {
        self.max_vert = self.max_vert.max(self.vert);
        self.zone_top += self.max_vert;
        self.boxes = column_boxes(layout, body_w);
        self.column = 0;
        self.vert = 0.0;
        self.max_vert = 0.0;
        if self.zone_top >= body_h {
            self.reset_page();
            true
        } else {
            false
        }
    }
}

fn uses_column_flow(doc: &SemanticDoc) -> bool {
    doc.sections.iter().any(|section| {
        section.blocks.iter().any(|block| {
            matches!(
                block,
                Block::Paragraph(paragraph)
                    if paragraph.column_layout_before.is_some() || paragraph.column_break_before
            )
        })
    })
}

/// 강제 쪽 나누기("쪽 나누기 앞에서")의 **블록 단위 단일 진실** — `sec.blocks[i]` 앞에서 쪽을
/// 넘겨야 하면 `out[i] == true`. `NaiveLayout`·[`place_doc`]·[`block_pages`] 셋이 전부 이 하나를
/// 거쳐야 LOCKSTEP 이 구조적으로 보장된다(불변식 #2 — 세 경로에 같은 판정을 세 번 손으로 적으면
/// 언젠가 갈린다).
///
/// 왜 단순히 `Paragraph::page_break_before` 를 보면 안 되나(이슈 080):
/// HWPX 파서는 왕복 바이트 보존 해자 때문에 표 호스트 문단을 `[Table, 호스트문단]` 순서로 낸다
/// (`</hp:tbl>` 이 `</hp:p>` 보다 먼저 닫힌다 — parse.rs 주석 참조). 그래서 `<hp:p pageBreak="1">`
/// 이 표만 품은 호스트 문단에 걸려 있으면, 그 문단 자리에서 break 를 실행할 경우 쪽이 표 **뒤**에서
/// 넘어간다(원본은 표 **앞**). 여기서 그 break 를 자기 표의 첫 블록으로 **끌어올린다**.
///
/// 판정은 추측이 아니라 소스 스팬 포함 관계다: 호스트 문단의 `<hp:p>` 스팬이 그 표의 `<hp:tbl>`
/// 스팬을 감싸고 있으면 그 표는 이 문단의 소유다. 스팬이 없는 .hwp lift 경로는 애초에 순서가
/// `[앵커, Table]` 라 끌어올릴 것이 없고, 이 판정도 자연히 false 가 된다(무해).
/// 이 블록이 **무언가를 그리는가** (이슈 314).
///
/// 표는 그린다. 문단은 **인라인 객체가 있거나 글자가 하나라도 있으면** 그린다 —
/// 공백만 있는 문단도 폭을 차지하므로 그리는 쪽이다(`horz_size > 0` 과 어긋나지 않게).
/// 표 앵커 문단은 자기 줄을 만들지 않지만 자기 표가 따로 블록으로 있으므로 여기서는
/// 글자 기준 그대로 둔다 — 앵커는 배치 경로에서 이미 건너뛴다.
fn block_draws_something(block: &Block) -> bool {
    match block {
        Block::Paragraph(p) => p.runs.iter().any(|run| {
            run.content.iter().any(|inline| match inline {
                Inline::Text(text) => !text.is_empty(),
                // #542: a 글자처럼 취급 도형 takes its line's space (and a `rect` draws), so its page is
                // alive even when the kind is not drawn yet; a floating one takes no space here (PR-3).
                Inline::Shape(shape) => shape.treat_as_char,
                _ => true,
            })
        }),
        _ => true,
    }
}

/// 구역에서 **마지막으로 그리는 블록**의 인덱스 — 없으면 `None` (이슈 314).
///
/// 그 뒤의 블록에서 나온 **폭 0 인 줄**은 쪽을 만들지 못한다. 문서 끝에 빈 문단이 몇 개
/// 붙어 있으면 그것들만 놓인 쪽이 통째로 비기 때문이다(실측: `어스샷 공모전` 의 `b92`·`b93`
/// 이 94블록짜리 문서의 마지막 둘이고 둘 다 빈 문단이라 6쪽이 백지였다).
///
/// **`None` 이면 규칙은 아예 발동하지 않는다.** 「뒤따르는 빈 줄」이라는 말 자체가 앞에
/// 무언가 있어야 성립한다 — 그리는 블록이 하나도 없는 문서(예: `"\n\n"` 하나뿐인 문단)는
/// 지금 동작 그대로 쪽을 나눈다. 캐럿이 그 빈 줄에 앉아야 하기 때문이고,
/// `hwp-session::body_caret_whitespace_keeps_forced_lines_and_real_advances` 가 그것을 지킨다.
///
/// `section_page_breaks` 와 같은 모양으로 **구역마다 한 번 계산해 세 경로가 공유**한다
/// (불변식 2 — 경로마다 「그린다」를 따로 적으면 그 순간 갈린다).
pub fn section_last_drawing_block(sec: &Section) -> Option<usize> {
    sec.blocks.iter().rposition(block_draws_something)
}

pub fn section_page_breaks(sec: &Section, doc: &SemanticDoc) -> Vec<bool> {
    let flow = SectionFlowPlan::of(sec);
    let mut out = vec![false; sec.blocks.len()];
    for (i, b) in sec.blocks.iter().enumerate() {
        let Block::Paragraph(p) = b else { continue };
        let ps = doc.para_shapes.get(p.para_shape);
        // per-instance 플래그(HWP column_type Page/Section · HWPX `hp:p pageBreak`) OR
        // 공유 para_shape 의 attr1 bit19.
        if !(p.page_break_before || ps.map(|s| s.page_break_before).unwrap_or(false)) {
            continue;
        }
        out[hoist_to_owned_table_in_flow(sec, i, p, &flow)] = true;
    }
    out
}

/// [`section_page_breaks`] 의 보정 한 줄: 표를 품은 문단이면 **자기 표들(과 글)의 흐름상 첫 블록**
/// 인덱스를, 아니면 자기 인덱스를 돌려준다. 글이 함께 있어도 같다 — 쪽은 그 문단 앞에서 넘어가지, 표와 글 사이에서
/// 넘어가지 않는다. 앵커 자체에서는 같은 break 를 다시 실행하지 않는다
/// (끌어올린 자리에만 표시된다).
pub(crate) fn hoist_to_owned_table(sec: &Section, i: usize, p: &Paragraph) -> usize {
    let flow = SectionFlowPlan::of(sec);
    hoist_to_owned_table_in_flow(sec, i, p, &flow)
}

fn hoist_to_owned_table_in_flow(
    sec: &Section,
    i: usize,
    p: &Paragraph,
    flow: &SectionFlowPlan,
) -> usize {
    let Some(span) = p.source.as_ref().map(|s| s.span) else {
        return i;
    };
    let mut first = i;
    while first > 0 {
        // 바로 앞 블록이 이 문단의 XML 스팬 **안에** 있는 표인 동안 계속 끌어올린다
        // (한 호스트 문단이 표를 여러 개 품을 수 있다).
        match &sec.blocks[first - 1] {
            Block::Table(t) => match t.src_span {
                Some((ts, te)) if ts >= span.0 && te <= span.1 => first -= 1,
                _ => break,
            },
            _ => break,
        }
    }
    if first == i {
        return i;
    }
    // 글도 든 호스트 문단은 자기 글이 표보다 먼저 흐를 수 있다 — 그 문단까지 넣어 고른다.
    let end = if p.is_table_anchor { i } else { i + 1 };
    (first..end)
        .min_by_key(|&k| flow.flow_pos(k))
        .unwrap_or(first)
}

/// Minimum line height (HWPUNIT) of paragraph `p` from its runs' char shapes (fallback 1000 = 10pt).
fn para_min_line_height(p: &Paragraph, doc: &SemanticDoc) -> i32 {
    let h = p
        .runs
        .iter()
        .filter_map(|r| doc.char_shapes.get(r.char_shape))
        .map(|c| c.height)
        .max()
        .unwrap_or(0);
    if h > 0 {
        h
    } else {
        1_000
    }
}

/// A 글자처럼 취급 table that starts on a line below its host paragraph's text ([`Table::below_host_text`]) —
/// unless an op has made it an anchored or floating one since.
fn starts_below_host_text(b: &Block) -> bool {
    matches!(b, Block::Table(t) if t.below_host_text
        && t.treat_as_char != Some(false)
        && t.para_anchor_vert_offset.is_none()
        && !table_floats_over_text(t))
}

/// `blocks[h]` is a host paragraph whose text goes on the line(s) ABOVE its tables: the first block of the
/// `[표…, 호스트]` run, when every table of that paragraph that takes flow starts below the text. Hangul
/// lays the text line first, then the table on the next line (`vertpos` of the table's line = the text line's
/// `vertpos + vertsize + spacing`). Shared by the section walks and the cell stack.
fn tables_below_host_text(blocks: &[Block], h: usize) -> Option<usize> {
    let Some(Block::Paragraph(host)) = blocks.get(h) else {
        return None;
    };
    if host.is_table_anchor {
        return None;
    }
    let span = host
        .source
        .as_ref()
        .map(|s| s.span)
        .or(host.cell_source.as_ref().map(|s| s.span))?;
    let hosted = |b: &Block| {
        matches!(b, Block::Table(t)
            if t.src_span.is_some_and(|(start, end)| span.0 <= start && end <= span.1))
    };
    let first = blocks[..h]
        .iter()
        .rposition(|b| !hosted(b))
        .map_or(0, |k| k + 1);
    let run = &blocks[first..h];
    let floats = |b: &Block| matches!(b, Block::Table(t) if table_floats_over_text(t));
    (run.iter().any(starts_below_host_text)
        && run.iter().all(|b| starts_below_host_text(b) || floats(b)))
    .then_some(first)
}

/// Visual flow order and host-anchor relationships for a section's blocks.
///
/// HWPX emits `<hp:tbl>` blocks before their enclosing host `<hp:p>`. When a section-level host
/// paragraph owns BOTH an inline `treatAsChar="1"` table AND an anchored `TOP_AND_BOTTOM`
/// `vertRelTo="PARA"` table with `vertOffset > 0`, Hancom lays the inline content first at
/// `para_top` and starts the anchored table below it at `para_top + vertOffset`. `SectionFlowPlan`
/// provides that visual order without mutating `Section.blocks` (preserving `src_span`,
/// serialization, `FormIR`, and block indices), shared across all six pagination walks,
/// [`section_page_breaks`], and HTML export ([`section_flow_order`]).
///
/// **Intentional rule split (section body vs table cell)**:
/// - At **section level** (`SectionFlowPlan`), a text-only host paragraph (visible text + anchored
///   table with `vertOffset > 0`, but NO inline `treatAsChar="1"` table) intentionally keeps the
///   legacy `table → text` order. Deferring text-only hosts at section level shifts a public
///   oracle corpus table down by 2,495 HU and exposes missing mid-row cell splitting (5→6 pages),
///   regressing the locked `oracle-sweep` page-count baseline; section-level text-only deferral
///   will land together with mid-row cell splitting.
/// - Inside **table cells** ([`cell_layout_steps`] / [`cell_flow_order`]), both inline-table hosts
///   and text-only hosts (`vertOffset >= para_min_line_height`) defer the anchored table (`text →
///   table`) safely without affecting section-level pagination.
#[derive(Clone, Debug)]
pub(crate) struct SectionFlowPlan {
    /// Host paragraphs laid BEFORE their inline tables ([`tables_below_host_text`]).
    text_first: Vec<bool>,
    order: Vec<usize>,
    deferred: Vec<Option<(usize, i32)>>,
    inline_host: Vec<Option<usize>>,
    has_deferred: Vec<bool>,
    flow_pos: Vec<usize>,
}

impl SectionFlowPlan {
    pub(crate) fn of(sec: &Section) -> Self {
        let n = sec.blocks.len();
        let any_offset = sec.blocks.iter().any(|b| {
            matches!(
                b,
                Block::Table(t) if t.para_anchor_vert_offset.is_some_and(|v| v > 0)
            )
        });
        let mut text_first = vec![false; n];
        if !any_offset && !sec.blocks.iter().any(starts_below_host_text) {
            return Self {
                text_first,
                order: (0..n).collect(),
                deferred: vec![None; n],
                inline_host: vec![None; n],
                has_deferred: vec![false; n],
                flow_pos: (0..n).collect(),
            };
        }
        let host_of: Vec<Option<usize>> = (0..n).map(|i| table_host(sec, i)).collect();
        let mut order = Vec::with_capacity(n);
        let mut deferred = vec![None; n];
        let mut inline_host = vec![None; n];
        let mut has_deferred = vec![false; n];
        let mut i = 0;
        while i < n {
            if let Some(h) = host_of[i].filter(|&h| h > i && h < n) {
                let contiguous = (i..h).all(|k| host_of[k] == Some(h));
                if contiguous {
                    if let Block::Paragraph(host) = &sec.blocks[h] {
                        let has_inline_table = (i..h).any(|k| {
                            matches!(
                                &sec.blocks[k],
                                Block::Table(t) if t.in_host_line && !table_floats_over_text(t)
                            )
                        });
                        if tables_below_host_text(&sec.blocks, h) == Some(i) {
                            let (below, floating): (Vec<usize>, Vec<usize>) =
                                (i..h).partition(|&k| starts_below_host_text(&sec.blocks[k]));
                            order.extend(floating);
                            order.push(h);
                            order.extend(below);
                            text_first[h] = true;
                            i = h + 1;
                            continue;
                        }
                        // Defer section-level `TOP_AND_BOTTOM` `vertRelTo="PARA"` (`vertOffset > 0`)
                        // tables only when the same host paragraph also carries an inline table
                        // (`treatAsChar="1"`). Extending this to text-only host paragraphs at
                        // section level shifts `corpus/hwpxlib_corpus/error/20230818/test.hwpx`'s
                        // 37-row table down by 2,495 HU (putting its heading on page 1 instead of
                        // page 5, which is right) but exposes missing mid-row splitting (5→6 pages)
                        // and breaks the locked oracle-sweep baseline until S5 lands. Cell stacks
                        // (`cell_layout_steps`) already defer text-only host paragraphs safely.
                        let has_text = !host.is_table_anchor;
                        let mut before = Vec::new();
                        let mut after: Vec<(usize, i32)> = Vec::new();
                        for k in i..h {
                            let defer = match &sec.blocks[k] {
                                Block::Table(t)
                                    if has_inline_table
                                        && !table_floats_over_text(t)
                                        && !t.in_host_line =>
                                {
                                    t.para_anchor_vert_offset.filter(|&v| v > 0)
                                }
                                _ => None,
                            };
                            if let Some(voff) = defer {
                                after.push((k, voff));
                            } else {
                                before.push(k);
                            }
                        }
                        if !after.is_empty() {
                            after.sort_by_key(|&(_, voff)| voff);
                            for &k in &before {
                                if matches!(
                                    &sec.blocks[k],
                                    Block::Table(t) if t.in_host_line && !table_floats_over_text(t)
                                ) {
                                    inline_host[k] = Some(h);
                                }
                                order.push(k);
                            }
                            if has_text {
                                has_deferred[h] = true;
                            }
                            order.push(h);
                            for &(k, voff) in &after {
                                deferred[k] = Some((h, voff));
                                order.push(k);
                            }
                            i = h + 1;
                            continue;
                        }
                    }
                }
            }
            order.push(i);
            i += 1;
        }
        let mut flow_pos = vec![0; n];
        for (pos, &blk) in order.iter().enumerate() {
            flow_pos[blk] = pos;
        }
        Self {
            text_first,
            order,
            deferred,
            inline_host,
            has_deferred,
            flow_pos,
        }
    }

    /// 문단 `blk` 의 줄 다음에 더할 문단 아래 간격. 제 표가 글 아래 줄에 앉는 문단은 그 표 다음에 더한다
    /// ([`table_after_advance`]).
    pub(crate) fn space_after(&self, blk: usize, shape: Option<&ParaShape>) -> f64 {
        if self.text_first.get(blk).copied().unwrap_or(false) {
            return 0.0;
        }
        shape.map_or(0, |s| s.space_after).max(0) as f64
    }

    pub(crate) fn order(&self) -> &[usize] {
        &self.order
    }

    pub(crate) fn deferred(&self, blk: usize) -> Option<(usize, i32)> {
        self.deferred.get(blk).copied().flatten()
    }

    pub(crate) fn inline_host(&self, blk: usize) -> Option<usize> {
        self.inline_host.get(blk).copied().flatten()
    }

    pub(crate) fn has_deferred_for(&self, host: usize) -> bool {
        self.has_deferred.get(host).copied().unwrap_or(false)
    }

    pub(crate) fn flow_pos(&self, blk: usize) -> usize {
        self.flow_pos.get(blk).copied().unwrap_or(blk)
    }
}

/// Visual block order for a section's top-level `blocks`, matching [`NaiveLayout`] and
/// [`place_doc`] (`SectionFlowPlan`). Used by non-paginating consumers such as HTML export so they
/// emit blocks in the same visual order without mutating `Section.blocks`.
pub fn section_flow_order(sec: &Section) -> Vec<usize> {
    SectionFlowPlan::of(sec).order().to_vec()
}

/// Host paragraph anchor origin tracked across all six pagination walks so a deferred
/// `TOP_AND_BOTTOM` `vertRelTo="PARA"` table starts at `max(para_top + vertOffset, inline_bottom)`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct AnchorOrigin {
    host: usize,
    page: usize,
    col: usize,
    para_top: f64,
    inline_bottom: f64,
}

impl AnchorOrigin {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn record_paragraph(
        slot: &mut Option<Self>,
        host: usize,
        anchor_page: usize,
        anchor_col: usize,
        para_top: f64,
        end_page: usize,
        end_col: usize,
        inline_bottom: f64,
    ) {
        if (anchor_page, anchor_col) == (end_page, end_col) {
            *slot = Some(Self {
                host,
                page: anchor_page,
                col: anchor_col,
                para_top,
                inline_bottom: inline_bottom.max(para_top),
            });
        } else {
            *slot = None;
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn record_inline_table(
        slot: &mut Option<Self>,
        host: usize,
        entry_page: usize,
        entry_col: usize,
        entry_vert: f64,
        first_page: usize,
        first_col: usize,
        end_page: usize,
        end_col: usize,
        inline_bottom: f64,
    ) {
        if (first_page, first_col) != (end_page, end_col) {
            *slot = None;
            return;
        }
        let para_top = if (first_page, first_col) == (entry_page, entry_col) {
            entry_vert
        } else {
            0.0
        };
        match slot {
            Some(prev) if prev.host == host && prev.page == end_page && prev.col == end_col => {
                prev.inline_bottom = prev.inline_bottom.max(inline_bottom);
            }
            _ => {
                *slot = Some(Self {
                    host,
                    page: end_page,
                    col: end_col,
                    para_top,
                    inline_bottom: inline_bottom.max(para_top),
                });
            }
        }
    }

    pub(crate) fn deferred_vert(
        slot: Option<Self>,
        host: usize,
        page: usize,
        col: usize,
        vert_offset: i32,
        current_vert: f64,
    ) -> f64 {
        match slot {
            Some(o) if o.host == host && o.page == page && o.col == col => {
                (o.para_top + vert_offset as f64).max(o.inline_bottom)
            }
            _ => current_vert,
        }
    }

    pub(crate) fn advance_deferred(
        slot: &mut Option<Self>,
        host: usize,
        page: usize,
        col: usize,
        vert: f64,
    ) {
        if let Some(o) = slot.as_mut() {
            if o.host == host && o.page == page && o.col == col {
                o.inline_bottom = o.inline_bottom.max(vert);
            }
        }
    }
}

/// A plain (no family/style) font key — no host-registered family (`substituted: true`).
fn plain_font() -> FontKey {
    FontKey {
        family: String::new(),
        bold: false,
        italic: false,
        substituted: true,
    }
}

/// True for full-width glyphs (Hangul, CJK, fullwidth forms) — ~1 EM advance; others are ~half EM.
pub fn is_full_width(ch: char) -> bool {
    matches!(ch as u32,
        0x1100..=0x11FF |   // Hangul Jamo
        0x2E80..=0x2FDF |   // CJK radicals / Kangxi
        0x3000..=0x303F |   // CJK symbols & punctuation
        0x3040..=0x30FF |   // Hiragana + Katakana
        0x3130..=0x318F |   // Hangul Compatibility Jamo
        0x33A1 |            // ㎡ (square metre, one CJK unit)
        0x3400..=0x4DBF |   // CJK Ext-A
        0x4E00..=0x9FFF |   // CJK Unified Ideographs
        0xA960..=0xA97F |   // Hangul Jamo Ext-A
        0xAC00..=0xD7A3 |   // Hangul Syllables
        0xD7B0..=0xD7FF |   // Hangul Jamo Ext-B
        0xF900..=0xFAFF |   // CJK Compatibility Ideographs
        0xFF00..=0xFFEF     // Halfwidth/Fullwidth Forms (approx as full)
    )
}

// ── 금칙 (kinsoku) line-break rules ──────────────────────────────────────────────────────────────
// Character sets ported verbatim from external/rhwp (MIT)
// `src/renderer/composer/line_breaking.rs::{is_line_start_forbidden, is_line_end_forbidden}`.
// rhwp reimplements Hancom's 금칙 처리: a small closed set of glyphs that may not begin a line (줄머리
// 금칙 — closing brackets, trailing punctuation, trailing marks) or end one (줄꼬리 금칙 — opening
// brackets, leading currency signs). We re-derive the sets here rather than call across the vendored
// crate (rhwp is not a production layout engine and its submodule is not modified), so
// `layout_paragraph` — the ONE break truth shared by NaiveLayout (oracle) and place_doc (renderer) —
// stays in lockstep for both paths.

/// 줄머리 금칙: this char may NOT start a line (닫는 괄호·구두점·후행 부호). rhwp set, verbatim.
fn is_line_start_forbidden(ch: char) -> bool {
    matches!(
        ch,
        ')' | ']'
            | '}'
            | ','
            | '.'
            | '!'
            | '?'
            | ';'
            | ':'
            | '\''
            | '"'
            | '\u{3001}' // 、
            | '\u{3002}' // 。
            | '\u{2026}' // …
            | '\u{00B7}' // ·
            | '\u{2015}' // ―
            | '\u{30FC}' // ー
            | '\u{300B}' // 》
            | '\u{300D}' // 」
            | '\u{300F}' // 』
            | '\u{3011}' // 】
            | '\u{FF09}' // ）
            | '\u{FF5D}' // ｝
            | '\u{3015}' // 〕
            | '\u{3009}' // 〉
            | '\u{FF1E}' // ＞
            | '\u{226B}' // ≫
            | '\u{FF3D}' // ］
            | '\u{FE5E}' // ﹞
            | '\u{301E}' // 〞
            | '\u{2019}' // ’
            | '\u{201D}' // ”
            | '\u{FF0C}' // ，
            | '\u{FF0E}' // ．
            | '\u{FF01}' // ！
            | '\u{FF1F}' // ？
            | '\u{FF1B}' // ；
            | '\u{FF1A}' // ：
            | '%'
            | '\u{2030}' // ‰
            | '\u{2103}' // ℃
            | '\u{00B0}' // °
            | '\u{FF05}' // ％
    )
}

/// 줄꼬리 금칙: this char may NOT end a line (여는 괄호·선행 통화기호). rhwp set, verbatim.
fn is_line_end_forbidden(ch: char) -> bool {
    matches!(
        ch,
        '(' | '['
            | '{'
            | '\''
            | '"'
            | '\u{300A}' // 《
            | '\u{300C}' // 「
            | '\u{300E}' // 『
            | '\u{3010}' // 【
            | '\u{FF08}' // （
            | '\u{FF5B}' // ｛
            | '\u{3014}' // 〔
            | '\u{3008}' // 〈
            | '\u{FF1C}' // ＜
            | '\u{226A}' // ≪
            | '\u{FF3B}' // ［
            | '\u{301D}' // 〝
            | '\u{2018}' // ‘
            | '\u{201C}' // “
            | '$'
            | '\u{20A9}' // ₩
            | '\u{00A3}' // £
            | '\u{20AC}' // €
            | '\u{00A5}' // ¥
            | '\u{FF04}' // ＄
            | '\u{FFE5}' // ￥
    )
}

/// Cap on how many chars a 줄머리 금칙 hang may pull up past the greedy break, so a pathological run of
/// forbidden glyphs can't collapse a whole paragraph onto one line. Real text hangs 1–2 (e.g. `.)`).
const KINSOKU_MAX_HANG: usize = 8;

/// Adjust a *width-driven* greedy break at `line_end` (the position the NEXT line would begin at) so it
/// honors 금칙. rhwp glues a 줄머리 금칙 char as a suffix onto its preceding 어절 token, so the forbidden
/// char rides with its word and is never isolated at a line head; our breaker shapes per-char, so we
/// reproduce that by HANGING (끌어올리기) the forbidden char(s) up onto this line. Symmetrically, a 줄꼬리
/// 금칙 char at this line's tail is PUSHED (밀어내기) down to the next line. 줄머리 takes precedence so the
/// two straight-quote chars that live in BOTH sets can't ping-pong. Never empties the line, never runs
/// off the paragraph — so a break with no forbidden char at either edge is returned unchanged (exact
/// no-op, preserving byte-identical layout for text without kinsoku boundaries).
fn kinsoku_adjust(chars: &[(char, i32)], start: usize, line_end: usize, n: usize) -> usize {
    // No following line, or the line is already empty → nothing to move.
    if line_end >= n || line_end <= start {
        return line_end;
    }
    // 줄머리 금칙 — hang trailing forbidden char(s) UP onto this line (they follow their word).
    if is_line_start_forbidden(chars[line_end].0) {
        let mut e = line_end;
        let cap = (line_end + KINSOKU_MAX_HANG).min(n);
        while e < cap && is_line_start_forbidden(chars[e].0) {
            e += 1;
        }
        return e;
    }
    // 줄꼬리 금칙 — push trailing forbidden char(s) DOWN to the next line (they lead their content).
    if is_line_end_forbidden(chars[line_end - 1].0) {
        let mut e = line_end;
        while e > start + 1 && is_line_end_forbidden(chars[e - 1].0) {
            e -= 1;
        }
        return e;
    }
    line_end
}

/// Measured approximate metrics ([`advance_table::approx_advance_em`]): space/tab 0.5 EM,
/// ASCII and measured punctuation/symbols from the table, full-width glyphs 1.0 EM, others 0.5 EM.
#[derive(Default)]
pub struct ApproxFontMetrics;

impl FontMetricsProvider for ApproxFontMetrics {
    fn advance_width(&self, _font: &FontKey, ch: char, size_hwpunit: i32) -> f64 {
        let em = size_hwpunit.max(1) as f64;
        em * approx_advance_em(ch)
    }
}

/// Real layout engine: greedy line-breaking + vertical-accumulation pagination over the injected
/// metrics. Replaces the old no-op stub.
#[derive(Default)]
pub struct NaiveLayout;

impl LayoutEngine for NaiveLayout {
    fn layout(&self, doc: &SemanticDoc, fonts: &dyn FontMetricsProvider) -> Result<LayoutResult> {
        if uses_column_flow(doc) {
            return Ok(layout_columns(doc, fonts));
        }
        let mut pages = vec![PageLayout::default()];
        let mut breaks: Vec<PageBreakInfo> = Vec::new();
        // #537 — 앞 구역에 놓은 블록이 있는가(place_doc · block_pages 의 `started` 와 같은 판정). 「마지막 쪽에
        // 줄이 있는가」로 보면 표의 행만 있는 쪽 뒤에서 다음 구역을 같은 쪽에 이어 놓아 쪽 수가 갈렸다.
        let mut started = false;
        for sec in &doc.sections {
            let page = &sec.page;
            let (_, _, body_w, body_h) = body_box(page);
            // Each section starts on a fresh page (matches OWPML section→page).
            if started {
                // 구역은 새 쪽에서 시작한다 — 우리 판단이 아니라 문서 구조다.
                break_page(
                    &mut pages,
                    &mut breaks,
                    page,
                    BreakReason::SectionStart,
                    0,
                    0.0,
                    0.0,
                );
            }
            if let Some(p) = pages.last_mut() {
                let (w, h) = display_paper(page);
                p.width = w as f64;
                p.height = h as f64;
            }
            // "쪽 나누기 앞에서" — 블록별 강제 개쪽 플래그. place_doc/block_pages 와 **같은 함수**를
            // 거쳐야 LOCKSTEP 이 유지된다(이슈 080).
            let brk = crate::section_page_breaks(sec, doc);
            // #544 — 글 앞 · 글 뒤 표의 자리. place_doc · block_pages 와 같은 판정(LOCKSTEP).
            let floats = SectionFloatTables::of(sec);
            // 문단 기준 위아래 표의 시각적 흐름 순서(place_doc · block_pages 와 같은 판정, LOCKSTEP).
            let flow_plan = SectionFlowPlan::of(sec);
            let after_blank = AfterBlank::of(sec, &flow_plan, &brk);
            let mut behind_table = false; // the last block laid out is a table that ends above the page end
            let mut anchor_origin: Option<AnchorOrigin> = None;
            // #647 — 한 호스트 줄에 나란히 놓이는 표(place_doc · block_pages 와 같은 판정).
            let mut line_tables = LineTables::of(&sec.blocks, body_w, doc, fonts);
            // #541 — 빈 줄 감추기(place_doc · block_pages 와 같은 판정).
            let mut hider = EmptyLineHider::of(sec);
            let mut vert = 0.0f64; // page-relative vertical cursor
                                   // 이슈 307 — 마지막으로 **뭔가 그린** 쪽. 강제 개쪽은 이 쪽에서만 실행된다.
            let mut last_drawn = NOTHING_DRAWN;
            // 「다음 문단과 함께」 묶음이 남은 자리에 안 들어가면 묶음째 다음 쪽으로(place_doc · block_pages 와 같은 판정).
            let keep = KeepWithNext::of(sec, doc, fonts, body_w, &floats, &flow_plan, &brk);

            for &blk_idx in flow_plan.order() {
                let block = &sec.blocks[blk_idx];
                if keep.moves(blk_idx, vert, body_h) {
                    break_page(
                        &mut pages,
                        &mut breaks,
                        page,
                        BreakReason::KeepWithNext,
                        blk_idx,
                        keep.need(blk_idx),
                        body_h - vert,
                    );
                    vert = 0.0;
                }
                match block {
                    Block::Paragraph(p) => {
                        let ps = doc.para_shapes.get(p.para_shape);
                        // 이슈 307 — 그려진 것이 없는 쪽에서는 강제 개쪽이 무동작이다.
                        if brk[blk_idx] && last_drawn == pages.len() - 1 {
                            break_page(
                                &mut pages,
                                &mut breaks,
                                page,
                                BreakReason::Forced,
                                blk_idx,
                                0.0,
                                body_h - vert,
                            );
                            vert = 0.0;
                        }
                        // A pure table anchor reserves NO height (Hancom hangs the table off it with no
                        // line); the following Table block accounts for the space. Skip its line + spacing.
                        // #544 — an anchor whose tables all float over the text keeps its line.
                        if floats.skips_line(blk_idx, p) {
                            continue;
                        }
                        // #541 — 감춘 빈 문단은 위 · 아래 간격도 쓰지 않는다: 문단 위로 되돌린다.
                        let para_top = vert;
                        let mut hidden = false;
                        // 문단 위 간격 — Hancom adds it before the paragraph (suppressed at page top).
                        if vert > 0.0 {
                            vert += ps.map(|s| s.space_before).unwrap_or(0).max(0) as f64;
                        }
                        let ratio = line_spacing_ratio(p, doc);
                        // #537 — 문단 왼 · 오른 여백을 뺀 폭에서 줄을 나눈다(place_doc · block_pages 와 같은 폭).
                        let lines = layout_paragraph(
                            p,
                            doc,
                            paragraph_wrap_width(p, doc, body_w, fonts),
                            fonts,
                        );
                        // #542 — 떠 있는 「자리 차지」 도형의 띠. 세 걸음 · 캐럿이 같은 계획을 따른다.
                        let band = float_band_plan(p, &lines, ratio, vert, body_h);
                        let (band_page, band_top) = (pages.len() - 1, vert);
                        // 문단 위가 놓인 쪽 — 이 문단이 품은 떠 있는 표가 그려지는 쪽(place_paragraph 의
                        // `para_anchor` 와 같은 규칙).
                        let mut anchor_page = band_page;
                        let mut anchor_para_top = band_top;
                        let first_line_pushed = band.is_some_and(|plan| plan.pushes_line(0));
                        let blank = after_blank[blk_idx].only(std::mem::take(&mut behind_table));
                        let n_lines = lines.len();
                        let mut last_line_leading = 0.0f64;
                        for (li, ls) in lines.into_iter().enumerate() {
                            if let Some(FloatBandPlan::Here {
                                shift_line: Some(at),
                                shift,
                                ..
                            }) = band
                            {
                                if li == at {
                                    vert += shift;
                                }
                            }
                            // #541 — 빈 줄 감추기: 안 들어가는 빈 문단 줄은 이 쪽에 높이 0 으로 남는다.
                            let hide = vert + ls.vert_size > body_h
                                && vert > 0.0
                                && hider.hides(pages.len() - 1, p, n_lines);
                            hidden |= hide;
                            // 이슈 302 — 아무것도 그리지 않는 줄은 쪽을 넘기지 못한다.
                            if !hide
                                && vert + ls.vert_size > body_h
                                && vert > 0.0
                                && line_forces_break(&ls, vert, body_h, blank)
                            {
                                break_page(
                                    &mut pages,
                                    &mut breaks,
                                    page,
                                    BreakReason::LineOverflow,
                                    blk_idx,
                                    ls.vert_size,
                                    body_h - vert,
                                );
                                vert = 0.0;
                                if li == 0 && !first_line_pushed {
                                    anchor_page = pages.len() - 1;
                                    anchor_para_top = 0.0;
                                }
                            }
                            let adv = if hide { 0.0 } else { line_advance(&ls, ratio) };
                            if !hide {
                                last_line_leading = trailing_leading(&ls, ratio);
                            }
                            if ls.horz_size > 0.0 && !hide {
                                last_drawn = pages.len() - 1; // 이슈 307
                            }
                            pages.last_mut().unwrap().lines.push(LineSeg {
                                vert_pos: vert,
                                ..ls
                            });
                            vert += adv;
                        }
                        let mut band_extended = false;
                        match band {
                            Some(FloatBandPlan::Here { end, .. })
                                if pages.len() - 1 == band_page =>
                            {
                                let next_v = vert.max(band_top + end);
                                band_extended = next_v > vert;
                                vert = next_v;
                                last_drawn = band_page; // 이슈 307 — 도형이 그 쪽을 차지한다
                            }
                            Some(FloatBandPlan::NextPage { height }) => {
                                break_page(
                                    &mut pages,
                                    &mut breaks,
                                    page,
                                    BreakReason::FloatingObject,
                                    blk_idx,
                                    height,
                                    body_h - vert,
                                );
                                vert = height;
                                band_extended = true;
                                last_drawn = pages.len() - 1;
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
                            AnchorOrigin::record_paragraph(
                                &mut anchor_origin,
                                blk_idx,
                                anchor_page,
                                0,
                                anchor_para_top,
                                pages.len() - 1,
                                0,
                                inline_bottom,
                            );
                        }
                        // #544 — 이 문단이 품은 떠 있는 표는 문단 위 쪽에 그려진다(흐름은 안 쓴다).
                        if floats.hosted_by(blk_idx).next().is_some() {
                            mark_drawn(&mut last_drawn, anchor_page);
                        }
                        // 문단 아래 간격. #541 — 감춘 빈 문단은 위 간격까지 되돌린다.
                        if hidden {
                            vert = para_top;
                        } else {
                            vert += flow_plan.space_after(blk_idx, ps);
                        }
                    }
                    // Real table layout for pagination: each row is sized to its tallest cell's
                    // laid-out content (cells break lines at an equal-split width). A row that doesn't
                    // fit the remaining body flows to the NEXT page (한글식 row-level split) instead of
                    // jumping the whole table (which left big white gaps). IDENTICAL accounting to
                    // place_doc/place_table — outer top margin (suppressed at page top), the row-level
                    // split (an over-tall row draws and leaves vert>body_h for the NEXT block to break,
                    // NO trailing page-slice), then the outer bottom margin — so this page count stays
                    // in LOCKSTEP with place_doc's fragment placement (oracle can't drift).
                    Block::Table(t) => {
                        // 표 앞 강제 개쪽(이슈 080): HWPX 는 표를 품은 호스트 문단의 pageBreak 를 여기로
                        // 끌어올린다. 바깥 여백보다 먼저 — 새 쪽 맨 위에는 여백을 두지 않는다.
                        // 이슈 307 — 그려진 것이 없는 쪽에서는 강제 개쪽이 무동작이다.
                        if brk[blk_idx] && last_drawn == pages.len() - 1 {
                            break_page(
                                &mut pages,
                                &mut breaks,
                                page,
                                BreakReason::Forced,
                                blk_idx,
                                0.0,
                                body_h - vert,
                            );
                            vert = 0.0;
                        }
                        // #544 — 글 앞 · 글 뒤 표는 흐름 높이를 쓰지 않는다(바깥 여백 · 쪽 넘김 · 행 나눔
                        // 없음). 호스트 문단이 그 자리에 그리고, 호스트가 없으면 여기(지금 쪽)에 그린다.
                        if table_floats_over_text(t) {
                            if floats.drawn_by(blk_idx).is_none() {
                                mark_drawn(&mut last_drawn, pages.len() - 1);
                            }
                            continue;
                        }
                        // Promote a 1×1 frame-wrapper to its inner table so a tall nested grid splits at
                        // row granularity (자가진단표) instead of bumping whole. Identical in place_doc +
                        // block_pages → lockstep. (NaiveLayout only sizes, so the frame is discarded here.)
                        let unwrapped = unwrap_frame_table(t);
                        let t = unwrapped.as_ref().map(|(it, _)| it).unwrap_or(t);
                        // #647 — 한 호스트 줄의 둘째 표부터는 줄 위로 돌아가 나란히(LOCKSTEP: place_doc · block_pages).
                        if let Some((host, voff)) = flow_plan.deferred(blk_idx) {
                            vert = AnchorOrigin::deferred_vert(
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
                            table_page_flow_row_heights(t, w, body_h, doc, fonts)
                                .iter()
                                .sum()
                        });
                        let entry = (entry_page, vert);
                        let body_w = line_tables.width(blk_idx, body_w);
                        vert += block_table_top_margin(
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
                        let mut rows = table_page_flow_row_heights(t, body_w, body_h, doc, fonts);
                        let caption_metrics = table_caption_metrics(t, body_w, doc, fonts);
                        if let Some((_, caption_height)) = caption_metrics {
                            if keep_captioned_table_on_fresh_lane(
                                t,
                                &rows,
                                caption_height,
                                vert,
                                body_h,
                            ) {
                                let need: f64 = rows.iter().sum::<f64>() + caption_height;
                                break_page(
                                    &mut pages,
                                    &mut breaks,
                                    page,
                                    BreakReason::CaptionKeep,
                                    blk_idx,
                                    need,
                                    body_h - vert,
                                );
                                vert = 0.0;
                            }
                        } else if keep_table_on_fresh_lane(t, &rows, vert, body_h) {
                            let need: f64 = rows.iter().sum();
                            break_page(
                                &mut pages,
                                &mut breaks,
                                page,
                                BreakReason::KeepTogether,
                                blk_idx,
                                need,
                                body_h - vert,
                            );
                            vert = 0.0;
                        }
                        if t.caption
                            .as_ref()
                            .is_some_and(|caption| caption.position == TableCaptionPosition::Top)
                        {
                            vert = flow_caption_naive(
                                t.caption.as_ref().expect("checked caption"),
                                doc,
                                fonts,
                                body_w,
                                body_h,
                                vert,
                                &mut pages,
                                page,
                            );
                            vert += t.caption.as_ref().unwrap().spacing.max(0) as f64;
                        }
                        let repeated_header =
                            repeated_header_height(t, rows.first().copied().unwrap_or(0.0), body_h);
                        let mut first_frag_page = pages.len() - 1;
                        lower_row_to_page_foot(t, &mut rows, vert, body_h, body_w, doc, fonts);
                        for row in 0..rows.len() {
                            let fitted = page_end_last_row_height(
                                t, row, &rows, vert, body_h, body_w, doc, fonts,
                            );
                            rows[row] = fitted;
                            let rh = rows[row];
                            let header = if row > 0 { repeated_header } else { 0.0 };
                            let continued = (body_h - header).max(1.0);
                            let first_available = (body_h - vert).max(1.0);
                            if let Some(fragments) =
                                over_tall_cell_fragments(t, row, rh, first_available, continued)
                            {
                                if row == 0 {
                                    first_frag_page = pages.len() - 1;
                                }
                                for (index, fragment) in fragments.iter().enumerate() {
                                    if index > 0 {
                                        break_page(
                                            &mut pages,
                                            &mut breaks,
                                            page,
                                            BreakReason::OverTallCell,
                                            blk_idx,
                                            *fragment,
                                            body_h - vert,
                                        );
                                        vert = header;
                                    }
                                    last_drawn = pages.len() - 1; // 이슈 307
                                    vert += fragment;
                                }
                                continue;
                            }
                            // `rh <= body_h`: a row taller than the whole body never triggers a break — it
                            // can't fit a fresh page either, so a break would only waste the current page
                            // (the 자가진단표 1×1 mega-cell). Mirrors place_table + block_pages for lockstep.
                            if vert + rh > body_h && vert > 0.0 && rh <= body_h {
                                break_page(
                                    &mut pages,
                                    &mut breaks,
                                    page,
                                    BreakReason::RowOverflow,
                                    blk_idx,
                                    rh,
                                    body_h - vert,
                                );
                                vert = 0.0;
                            }
                            if row == 0 {
                                first_frag_page = pages.len() - 1;
                            }
                            last_drawn = pages.len() - 1; // 이슈 307 — 표의 행은 그려진다
                            vert += rh;
                        }
                        if t.caption
                            .as_ref()
                            .is_some_and(|caption| caption.position == TableCaptionPosition::Bottom)
                        {
                            vert += t.caption.as_ref().unwrap().spacing.max(0) as f64;
                            vert = flow_caption_naive(
                                t.caption.as_ref().expect("checked caption"),
                                doc,
                                fonts,
                                body_w,
                                body_h,
                                vert,
                                &mut pages,
                                page,
                            );
                        }
                        let table_bottom_page = pages.len() - 1;
                        let table_bottom = vert;
                        behind_table = AfterBlank::is_behind(table_bottom, body_h);
                        if let Some(host) = flow_plan.inline_host(blk_idx) {
                            AnchorOrigin::record_inline_table(
                                &mut anchor_origin,
                                host,
                                entry.0,
                                0,
                                entry.1,
                                first_frag_page,
                                0,
                                table_bottom_page,
                                0,
                                table_bottom + t.outer_margin_bottom.max(0) as f64,
                            );
                        }
                        let after = crate::table_after_advance(t, &sec.blocks, blk_idx, doc);
                        vert = line_tables.end(t, blk_idx, entry, pages.len() - 1, vert, after);
                        if let Some((host, _)) = flow_plan.deferred(blk_idx) {
                            AnchorOrigin::advance_deferred(
                                &mut anchor_origin,
                                host,
                                pages.len() - 1,
                                0,
                                vert,
                            );
                        }
                    }
                }
            }
            started |= !sec.blocks.is_empty();
        }
        Ok(LayoutResult { pages, breaks })
    }
}

/// Column-enabled pagination lane. The historic lane above remains byte-for-byte untouched and is
/// selected for every document without an explicit column-zone/break signal.
fn layout_columns(doc: &SemanticDoc, fonts: &dyn FontMetricsProvider) -> LayoutResult {
    // #647 — 문서에 저장된 호스트 줄이 있는가(표마다 다시 훑지 않게 한 번).
    let mut pages = vec![PageLayout::default()];
    // #537 — 한 단 걸음과 같은 판정(앞 구역에 놓은 블록이 있는가 — place_doc_columns 의 `started`).
    let mut started = false;
    for section in &doc.sections {
        let page = &section.page;
        let (_, _, body_w, body_h) = body_box(page);
        if started {
            pages.push(PageLayout::default());
        }
        started |= !section.blocks.is_empty();
        if let Some(output) = pages.last_mut() {
            let (width, height) = display_paper(page);
            output.width = width as f64;
            output.height = height as f64;
        }
        let breaks = section_page_breaks(section, doc);
        // #544 — 글 앞 · 글 뒤 표(한 단 걸음과 같은 판정).
        let floats = SectionFloatTables::of(section);
        let flow_plan = SectionFlowPlan::of(section);
        let mut anchor_origin: Option<AnchorOrigin> = None;
        let mut flow = ColumnFlow::new(body_w);
        for &block_index in flow_plan.order() {
            let block = &section.blocks[block_index];
            match block {
                Block::Paragraph(paragraph) => {
                    let shape = doc.para_shapes.get(paragraph.para_shape);
                    if let Some(columns) = &paragraph.column_layout_before {
                        if flow.start_zone(columns, body_w, body_h) {
                            pages.push(new_page(page));
                        }
                    }
                    if breaks[block_index] && flow.y() > 0.0 {
                        pages.push(new_page(page));
                        flow.reset_page();
                    } else if paragraph.column_break_before && flow.advance_column() {
                        pages.push(new_page(page));
                    }
                    if floats.skips_line(block_index, paragraph) {
                        continue;
                    }
                    if flow.vert() > 0.0 {
                        flow.add(shape.map(|value| value.space_before).unwrap_or(0).max(0) as f64);
                    }
                    let ratio = line_spacing_ratio(paragraph, doc);
                    let lines = layout_paragraph(
                        paragraph,
                        doc,
                        paragraph_wrap_width(paragraph, doc, flow.min_width(), fonts),
                        fonts,
                    );
                    // #542 — 떠 있는 「자리 차지」 도형의 띠(한 단 걸음과 같은 계획).
                    let band = float_band_plan(
                        paragraph,
                        &lines,
                        ratio,
                        flow.vert(),
                        flow.available_height(body_h),
                    );
                    let band_lane = (pages.len(), flow.column_index(), flow.vert());
                    let mut anchor_lane = (pages.len() - 1, flow.column_index(), flow.vert());
                    let first_line_pushed = band.is_some_and(|plan| plan.pushes_line(0));
                    let mut last_line_leading = 0.0f64;
                    for (index, mut line) in lines.into_iter().enumerate() {
                        if let Some(FloatBandPlan::Here {
                            shift_line: Some(at),
                            shift,
                            ..
                        }) = band
                        {
                            if index == at {
                                flow.add(shift);
                            }
                        }
                        let lane_before = (pages.len() - 1, flow.column_index());
                        if flow.vert() + line.vert_size > flow.available_height(body_h)
                            && flow.vert() > 0.0
                            && flow.advance_column()
                        {
                            pages.push(new_page(page));
                        }
                        if index == 0
                            && !first_line_pushed
                            && (pages.len() - 1, flow.column_index()) != lane_before
                        {
                            anchor_lane = (pages.len() - 1, flow.column_index(), flow.vert());
                        }
                        line.horz_pos += flow.box_now().x;
                        let advance = line_advance(&line, ratio);
                        last_line_leading = trailing_leading(&line, ratio);
                        pages.last_mut().expect("page exists").lines.push(LineSeg {
                            vert_pos: flow.y(),
                            ..line
                        });
                        flow.add(advance);
                    }
                    let mut band_extended = false;
                    match band {
                        Some(FloatBandPlan::Here { end, .. })
                            if (pages.len(), flow.column_index()) == (band_lane.0, band_lane.1) =>
                        {
                            let extra = (band_lane.2 + end - flow.vert()).max(0.0);
                            band_extended = extra > 0.0;
                            flow.add(extra);
                        }
                        Some(FloatBandPlan::NextPage { height }) => {
                            if flow.advance_column() {
                                pages.push(new_page(page));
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
                            (flow.vert() - last_line_leading).max(anchor_lane.2)
                        };
                        AnchorOrigin::record_paragraph(
                            &mut anchor_origin,
                            block_index,
                            anchor_lane.0,
                            anchor_lane.1,
                            anchor_lane.2,
                            pages.len() - 1,
                            flow.column_index(),
                            inline_bottom,
                        );
                    }
                    flow.add(flow_plan.space_after(block_index, shape));
                }
                Block::Table(table) => {
                    if breaks[block_index] && flow.y() > 0.0 {
                        pages.push(new_page(page));
                        flow.reset_page();
                    }
                    // #544 — 떠 있는 표는 흐름을 쓰지 않는다(한 단 걸음과 같다).
                    if table_floats_over_text(table) {
                        continue;
                    }
                    let promoted = unwrap_frame_table(table);
                    let table = promoted.as_ref().map(|(inner, _)| inner).unwrap_or(table);
                    if let Some((host, voff)) = flow_plan.deferred(block_index) {
                        let next_v = AnchorOrigin::deferred_vert(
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
                    let rows = table_row_heights(table, flow.min_width(), doc, fonts);
                    let caption_metrics =
                        table_caption_metrics(table, flow.min_width(), doc, fonts);
                    let should_advance = if let Some((_, caption_height)) = caption_metrics {
                        keep_captioned_table_on_fresh_lane(
                            table,
                            &rows,
                            caption_height,
                            flow.vert(),
                            flow.available_height(body_h),
                        )
                    } else {
                        keep_table_on_fresh_lane(
                            table,
                            &rows,
                            flow.vert(),
                            flow.available_height(body_h),
                        )
                    };
                    if should_advance && flow.advance_column() {
                        pages.push(new_page(page));
                    }
                    if table
                        .caption
                        .as_ref()
                        .is_some_and(|caption| caption.position == TableCaptionPosition::Top)
                    {
                        flow_caption_columns_naive(
                            table.caption.as_ref().expect("checked caption"),
                            doc,
                            fonts,
                            body_h,
                            &mut flow,
                            &mut pages,
                            page,
                        );
                        flow.add(table.caption.as_ref().unwrap().spacing.max(0) as f64);
                    }
                    let mut first_frag = (pages.len() - 1, flow.column_index());
                    for (ri, row_height) in rows.into_iter().enumerate() {
                        let available = flow.available_height(body_h);
                        if flow.vert() + row_height > available
                            && flow.vert() > 0.0
                            && row_height <= available
                            && flow.advance_column()
                        {
                            pages.push(new_page(page));
                        }
                        if ri == 0 {
                            first_frag = (pages.len() - 1, flow.column_index());
                        }
                        flow.add(row_height);
                    }
                    if table
                        .caption
                        .as_ref()
                        .is_some_and(|caption| caption.position == TableCaptionPosition::Bottom)
                    {
                        flow.add(table.caption.as_ref().unwrap().spacing.max(0) as f64);
                        flow_caption_columns_naive(
                            table.caption.as_ref().expect("checked caption"),
                            doc,
                            fonts,
                            body_h,
                            &mut flow,
                            &mut pages,
                            page,
                        );
                    }
                    if let Some(host) = flow_plan.inline_host(block_index) {
                        AnchorOrigin::record_inline_table(
                            &mut anchor_origin,
                            host,
                            entry_lane.0,
                            entry_lane.1,
                            entry_lane.2,
                            first_frag.0,
                            first_frag.1,
                            pages.len() - 1,
                            flow.column_index(),
                            flow.vert() + table.outer_margin_bottom.max(0) as f64,
                        );
                    }
                    flow.add(crate::table_flow_advance(
                        flow.vert(),
                        crate::table_after_advance(table, &section.blocks, block_index, doc),
                    ));
                    if let Some((host, _)) = flow_plan.deferred(block_index) {
                        AnchorOrigin::advance_deferred(
                            &mut anchor_origin,
                            host,
                            pages.len() - 1,
                            flow.column_index(),
                            flow.vert(),
                        );
                    }
                }
            }
        }
    }
    // 단(column) 흐름 경로는 사유를 아직 기록하지 않는다 — 빈 벡터가 "모른다" 를 뜻한다.
    // 이 경로를 타는 문서에서 `--pages` 의 사유 칸이 비면 그건 버그가 아니라 미구현이다.
    LayoutResult {
        pages,
        breaks: Vec::new(),
    }
}

/// 쪽을 넘기며 **사유를 남긴다** (이슈 299). 판정은 호출부가 이미 했고, 여기는 기록만 한다.
#[allow(clippy::too_many_arguments)]
fn break_page(
    pages: &mut Vec<PageLayout>,
    breaks: &mut Vec<PageBreakInfo>,
    page: &PageSetup,
    reason: BreakReason,
    block: usize,
    needed: f64,
    available: f64,
) {
    pages.push(new_page(page));
    breaks.push(PageBreakInfo {
        page: pages.len(),
        reason,
        block,
        needed,
        available,
    });
}

fn new_page(page: &PageSetup) -> PageLayout {
    let (w, h) = display_paper(page);
    PageLayout {
        width: w as f64,
        height: h as f64,
        lines: Vec::new(),
    }
}

#[allow(clippy::too_many_arguments)]
fn flow_caption_naive(
    caption: &TableCaption,
    doc: &SemanticDoc,
    fonts: &dyn FontMetricsProvider,
    avail_w: f64,
    body_h: f64,
    mut vert: f64,
    pages: &mut Vec<PageLayout>,
    page: &PageSetup,
) -> f64 {
    let width = if caption.max_width > 0 {
        avail_w.min(caption.max_width as f64)
    } else {
        avail_w
    }
    .max(1.0);
    for block in &caption.blocks {
        match block {
            Block::Paragraph(paragraph) => {
                let shape = doc.para_shapes.get(paragraph.para_shape);
                if vert > 0.0 {
                    vert += shape.map(|value| value.space_before).unwrap_or(0).max(0) as f64;
                }
                let ratio = line_spacing_ratio(paragraph, doc);
                for line in layout_paragraph(paragraph, doc, width, fonts) {
                    if vert + line.vert_size > body_h && vert > 0.0 {
                        pages.push(new_page(page));
                        vert = 0.0;
                    }
                    let advance = line_advance(&line, ratio);
                    pages.last_mut().expect("page exists").lines.push(LineSeg {
                        vert_pos: vert,
                        ..line
                    });
                    vert += advance;
                }
                vert += shape.map(|value| value.space_after).unwrap_or(0).max(0) as f64;
            }
            Block::Table(table) => {
                let height = table_height(table, width, doc, fonts);
                if vert + height > body_h && vert > 0.0 && height <= body_h {
                    pages.push(new_page(page));
                    vert = 0.0;
                }
                vert += height;
            }
        }
    }
    vert - caption_trailing_leading(caption, doc, fonts, width)
}

#[allow(clippy::too_many_arguments)]
fn flow_caption_columns_naive(
    caption: &TableCaption,
    doc: &SemanticDoc,
    fonts: &dyn FontMetricsProvider,
    body_h: f64,
    flow: &mut ColumnFlow,
    pages: &mut Vec<PageLayout>,
    page: &PageSetup,
) {
    let width = if caption.max_width > 0 {
        flow.min_width().min(caption.max_width as f64)
    } else {
        flow.min_width()
    }
    .max(1.0);
    for block in &caption.blocks {
        match block {
            Block::Paragraph(paragraph) => {
                let shape = doc.para_shapes.get(paragraph.para_shape);
                if flow.vert() > 0.0 {
                    flow.add(shape.map(|value| value.space_before).unwrap_or(0).max(0) as f64);
                }
                let ratio = line_spacing_ratio(paragraph, doc);
                for mut line in layout_paragraph(paragraph, doc, width, fonts) {
                    if flow.vert() + line.vert_size > flow.available_height(body_h)
                        && flow.vert() > 0.0
                        && flow.advance_column()
                    {
                        pages.push(new_page(page));
                    }
                    line.horz_pos += flow.box_now().x;
                    let advance = line_advance(&line, ratio);
                    pages.last_mut().expect("page exists").lines.push(LineSeg {
                        vert_pos: flow.y(),
                        ..line
                    });
                    flow.add(advance);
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
                    pages.push(new_page(page));
                }
                flow.add(height);
            }
        }
    }
    flow.add(-caption_trailing_leading(caption, doc, fonts, width));
}

/// The outer top margin table `t` takes when the flow stands at `vert`, `height` being the table's own height.
///
/// Below the top of the page every table keeps it. At the top a 글자처럼 취급 table keeps it as well: it is a
/// character of its paragraph's line, and Hangul's line box is `표 높이 + 바깥 위 · 아래 여백` ([`Table::in_host_line`]).
/// Not when the table would then not fit the page it fits without — it would be cut, or moved off an empty page.
///
/// ⚠️ Not done: a table that moves to a new page by itself, sections with columns, and `.hwp` (its lift does not say
/// which tables stand in a line).
fn table_top_margin(t: &Table, in_host_line: bool, vert: f64, height: f64, body_h: f64) -> f64 {
    let margin = t.outer_margin_top.max(0) as f64;
    if vert > 0.0 || (in_host_line && margin + height <= body_h) {
        margin
    } else {
        0.0
    }
}

/// [`table_top_margin`] of the table drawn for `blocks[i]` (`t`: the inner one of a frame), measured with its caption.
#[allow(clippy::too_many_arguments)]
pub(crate) fn block_table_top_margin(
    line_tables: &LineTables,
    blocks: &[Block],
    i: usize,
    t: &Table,
    vert: f64,
    body_w: f64,
    body_h: f64,
    doc: &SemanticDoc,
    fonts: &dyn FontMetricsProvider,
) -> f64 {
    let in_host_line = matches!(&blocks[i], Block::Table(outer) if outer.in_host_line)
        && !line_tables.beside_one_that_went_over(i);
    if vert > 0.0 || !in_host_line || t.outer_margin_top <= 0 {
        return table_top_margin(t, false, vert, 0.0, body_h);
    }
    let rows = table_page_flow_row_heights(t, body_w, body_h, doc, fonts);
    let caption = table_caption_metrics(t, body_w, doc, fonts).map_or(0.0, |(_, height)| height)
        + t.caption.as_ref().map_or(0, |c| c.spacing).max(0) as f64;
    table_top_margin(t, true, vert, rows.iter().sum::<f64>() + caption, body_h)
}

/// Vertical cell padding (HWPUNIT) — HWP's default top+bottom cell insets (~141 HWPUNIT ≈ 0.49 mm each
/// = ~280 total), measured from rhwp's parsed cell geometry (277.8 on benchmark1 / 281.4 on benchmark).
/// Was 600 (≈2.15× too high), which over-reserved every table row; safe to correct now that the gate's
/// page count is anchored by structural 쪽 나누기 (column_type) rather than inflated row heights.
pub(crate) const CELL_PAD: f64 = hwp_model::document::CELL_PAD_DEFAULT;

/// If `t` is a 1×1 "frame" table whose only active cell wraps exactly ONE multi-row nested table (plus
/// optional empty paragraphs), promote that inner table to the top level so the NORMAL row-level page
/// split applies — instead of collapsing all its rows into one atomic outer row that gets bumped whole to
/// the next page (the 자가진단표: a 17×3 grid wrapped in a 1×1 → page 1 went blank below the heading, the
/// whole grid jumped to page 2). Returns `(inner_table, outer_frame)`: the outer cell's uniform border
/// rides along as `frame` so `place_table`/`flush_fragment` redraws the box around each page fragment (it
/// continues across the split). `None` when `t` isn't such a wrapper — the predicate is deliberately
/// narrow so it fires only on real single-cell frame wrappers, and it is applied IDENTICALLY in place_doc,
/// NaiveLayout and block_pages, so the three page counts stay in lockstep.
/// #543 — a 1×1 frame table promoted to its inner table ([`unwrap_frame_table`]) where BOTH carry a
/// caption: the promoted table keeps its own, so the frame's caption is not laid out (drawing it too has
/// no layout model yet) — the caller reports it instead of dropping it silently.
pub(crate) fn frame_caption_shadowed(t: &Table) -> bool {
    t.caption.is_some()
        && unwrap_frame_table(t).is_some()
        && t.cells
            .iter()
            .filter(|c| c.active && c.row == 0 && c.col == 0)
            .flat_map(|c| &c.blocks)
            .any(|b| matches!(b, Block::Table(nt) if nt.caption.is_some()))
}

pub fn unwrap_frame_table(t: &Table) -> Option<(Table, Option<CellEdge>)> {
    if t.rows != 1 || t.cols != 1 {
        return None;
    }
    let cell = t
        .cells
        .iter()
        .find(|c| c.active && c.row == 0 && c.col == 0)?;
    // The rule every edit goes by, so that what is drawn here has the address an edit takes.
    let mut inner = t.frame_inner()?.clone();
    // Preserve the outer table's breathing room (바깥 여백) if the inner didn't carry its own.
    if inner.outer_margin_top == 0 {
        inner.outer_margin_top = t.outer_margin_top;
    }
    if inner.outer_margin_bottom == 0 {
        inner.outer_margin_bottom = t.outer_margin_bottom;
    }
    if inner.source_anchor_spacing_after == 0 {
        inner.source_anchor_spacing_after = t.source_anchor_spacing_after;
    }
    // #543 — the frame's caption belongs to what is drawn: without this the promoted table lost it (both
    // formats) and nothing said so.
    if inner.caption.is_none() {
        inner.caption = t.caption.clone();
    }
    // The outer cell's frame edge (the box around the wrapped table). Prefer a real per-edge border;
    // fall back to a default hairline only when the cell merely flags a legacy box.
    let frame = cell
        .borders
        .iter()
        .flatten()
        .find(|e| e.style != LineStyle::None)
        .copied()
        .or_else(|| {
            cell.has_border.then_some(CellEdge {
                color: Color {
                    r: 0,
                    g: 0,
                    b: 0,
                    a: 255,
                },
                style: LineStyle::Solid,
                width_px: 1.0,
            })
        });
    Some((inner, frame))
}

/// Reserved height (HWPUNIT) of ONE paragraph INSIDE A TABLE CELL at `width`: 위/아래 간격 +
/// (n−1 inter-line gaps at `vert_size × linespace`) + the LAST line's bare box. Hancom's line-spacing
/// leading sits BETWEEN lines, not below the last one, so a cell paragraph reserves `Σ vert_size×ratio`
/// MINUS the last line's extra leading `vert_size_last × (ratio−1)`. We used to leave that trailing
/// leading in every cell row — a per-row over-reservation (≈ one line's leading) that accumulated tens
/// of thousands of HWPUNIT across benchmark1's page-1 checklist grid and spilled it to a 19th page
/// (issue 020; measured in docs/BENCHMARK1-ROW-AUDIT.md). The last line's leading is empty space BELOW
/// its ink, so dropping it from the reserve never clips the glyphs — it just tightens the row to the
/// text the way 한글 does. The cell stack sizes through [`cell_block_advance`] (reserve, placer and caret
/// walk in LOCKSTEP); this one-paragraph form stays for the tests that pin the rule. Body pagination does
/// NOT use this (NaiveLayout stacks body lines directly), so this rule is scoped to table-cell content only.
#[cfg(test)]
pub(crate) fn cell_paragraph_height(
    p: &Paragraph,
    doc: &SemanticDoc,
    width: f64,
    fonts: &dyn FontMetricsProvider,
) -> f64 {
    cell_paragraph_height_parts(p, doc, width, fonts).0
}

/// [`cell_paragraph_height`] and the trailing leading it trimmed — the leading a paragraph gives back
/// to the next block when it is NOT the last block of its cell (see [`cell_blocks_height`]).
fn cell_paragraph_height_parts(
    p: &Paragraph,
    doc: &SemanticDoc,
    width: f64,
    fonts: &dyn FontMetricsProvider,
) -> (f64, f64) {
    let ps = doc.para_shapes.get(p.para_shape);
    let sb = ps.map(|s| s.space_before).unwrap_or(0).max(0) as f64;
    let sa = ps.map(|s| s.space_after).unwrap_or(0).max(0) as f64;
    let ratio = line_spacing_ratio(p, doc);
    let lines = layout_cell_paragraph(p, doc, width, fonts);
    let text: f64 = lines.iter().map(|l| line_advance(l, ratio)).sum();
    let last_leading = lines
        .last()
        .map(|l| trailing_leading(l, ratio))
        .unwrap_or(0.0);
    (sb + (text - last_leading) + sa, last_leading)
}

/// 문단 뒤 간격(음수는 0) — [`cell_paragraph_height_parts`] 가 더한 그 값.
fn last_paragraph_space_after(p: &Paragraph, doc: &SemanticDoc) -> f64 {
    doc.para_shapes
        .get(p.para_shape)
        .map(|s| s.space_after)
        .unwrap_or(0)
        .max(0) as f64
}

/// Whether the paragraph at `blocks[i]` keeps its last line's leading in a cell stack: only when a
/// PARAGRAPH follows it (#596). Before a nested table — or at the end of the cell — it trims as before;
/// Hangul's stored lines were only checked paragraph → paragraph.
pub(crate) fn keeps_trailing_leading(blocks: &[Block], i: usize) -> bool {
    matches!(blocks.get(i + 1), Some(Block::Paragraph(_)))
}

/// Reserved height (HWPUNIT) of a cell's (or text box's) whole block stack at `width` (#596 · #370).
/// A paragraph followed by another PARAGRAPH keeps its last line's line-spacing leading as the gap
/// between them ([`keeps_trailing_leading`]); the cell's last line (and a paragraph before a nested
/// table, which was not checked against Hangul) gives it back as before. Hangul stores it that way — in its
/// saved cell lines the next paragraph starts at `vertpos + vertsize + spacing` of the previous
/// paragraph's last line (public corpus 694 of 727 paragraph pairs, the rest carry paragraph
/// spacing), while the cell height ends at the last line's box. Trimming every paragraph drew a
/// two-paragraph 150% cell at 100% pitch. LOCKSTEP: the row reserve, the cell placer and the caret
/// walk all size a cell through this one function.
/// One block's visual placement inside a cell's vertical content stack, in visual flow order.
/// Shared by [`cell_blocks_height`], `place_cell_content`, `walk_cell_lines`, and `cell_hides_ink`
/// so row sizing, painting, clipping, and caret/click hit-testing stay in LOCKSTEP even when an
/// anchored nested table (`treatAsChar="0" TOP_AND_BOTTOM vertRelTo="PARA" vertOffset > 0`) sits
/// below its own host paragraph's inline text.
#[derive(Clone, Copy, Debug)]
pub(crate) struct CellBlockPlacement {
    pub index: usize,
    /// When `Some(y)`, this block is a paragraph-anchored table placed after its host; the stack
    /// cursor moves to `base_y + y` before placing it and ends at `max(prev_vy, base_y + y + advance)`.
    pub anchored_y: Option<f64>,
    pub advance: f64,
    pub table_top_margin: f64,
    pub table_bottom_margin: f64,
}

struct CellHostPartition {
    host: usize,
    before: Vec<usize>,
    after: Vec<(usize, i32)>,
    has_text: bool,
    /// The tables start on the line below the host's text ([`tables_below_host_text`]).
    text_first: bool,
}

/// Partition a contiguous `[i..h)` HWPX table run before host paragraph `blocks[h]` inside a table
/// cell. Returns `None` when no table is deferred.
///
/// **Intentional rule split vs [`SectionFlowPlan`]**: inside table cells, BOTH inline-table hosts
/// (`vertOffset > 0`) AND text-only host paragraphs (`vertOffset >= para_min_line_height`) defer
/// anchored `TOP_AND_BOTTOM` `vertRelTo="PARA"` tables below the host line (`text → table`). At
/// section level, text-only hosts intentionally remain in legacy `table → text` order until
/// mid-row cell splitting lands (preserving the locked public oracle page-count baseline).
fn partition_cell_host_tables(
    blocks: &[Block],
    i: usize,
    doc: &SemanticDoc,
) -> Option<CellHostPartition> {
    if !matches!(&blocks[i], Block::Table(t) if t.src_span.is_some()) {
        return None;
    }
    let n = blocks.len();
    let mut h = i;
    while h < n && matches!(&blocks[h], Block::Table(t) if t.src_span.is_some()) {
        h += 1;
    }
    if h >= n {
        return None;
    }
    let Block::Paragraph(host) = &blocks[h] else {
        return None;
    };
    let has_text = !host.is_table_anchor;
    if tables_below_host_text(blocks, h) == Some(i) {
        let (below, before): (Vec<usize>, Vec<usize>) =
            (i..h).partition(|&k| starts_below_host_text(&blocks[k]));
        return Some(CellHostPartition {
            host: h,
            before,
            after: below.into_iter().map(|k| (k, 0)).collect(),
            has_text,
            text_first: true,
        });
    }
    let has_inline_table = (i..h).any(|k| {
        matches!(
            &blocks[k],
            Block::Table(t)
                if !table_floats_over_text(t)
                    && t.para_anchor_vert_offset.is_none()
        )
    });
    let text_min = para_min_line_height(host, doc);
    let mut before = Vec::new();
    let mut after: Vec<(usize, i32)> = Vec::new();
    for (k, blk) in blocks.iter().enumerate().take(h).skip(i) {
        let defer = match blk {
            Block::Table(t) if !table_floats_over_text(t) => {
                t.para_anchor_vert_offset.filter(|&v| {
                    if has_inline_table {
                        v > 0
                    } else if has_text {
                        v >= text_min
                    } else {
                        false
                    }
                })
            }
            _ => None,
        };
        if let Some(voff) = defer {
            after.push((k, voff));
        } else {
            before.push(k);
        }
    }
    if after.is_empty() {
        return None;
    }
    after.sort_by_key(|&(_, voff)| voff);
    Some(CellHostPartition {
        host: h,
        before,
        after,
        has_text,
        text_first: false,
    })
}

/// Whether a cell stack holds a table laid after its host paragraph ([`partition_cell_host_tables`]).
fn cell_defers_tables(blocks: &[Block]) -> bool {
    blocks.iter().any(|b| {
        starts_below_host_text(b)
            || matches!(b, Block::Table(t) if t.para_anchor_vert_offset.is_some_and(|v| v > 0))
    })
}

/// Visual block order for a table cell's `blocks`, sharing the exact deferral rule of
/// [`cell_layout_steps`]. Used by non-paginating consumers such as HTML export.
pub fn cell_flow_order(blocks: &[Block], doc: &SemanticDoc) -> Vec<usize> {
    let n = blocks.len();
    if !cell_defers_tables(blocks) {
        return (0..n).collect();
    }
    let mut order = Vec::with_capacity(n);
    let mut i = 0;
    while i < n {
        if let Some(part) = partition_cell_host_tables(blocks, i, doc) {
            order.extend(part.before);
            order.push(part.host);
            order.extend(part.after.into_iter().map(|(k, _)| k));
            i = part.host + 1;
            continue;
        }
        order.push(i);
        i += 1;
    }
    order
}

/// Visual layout steps + total content height for a cell's `blocks`.
pub(crate) fn cell_layout_steps(
    blocks: &[Block],
    doc: &SemanticDoc,
    width: f64,
    fonts: &dyn FontMetricsProvider,
) -> (Vec<CellBlockPlacement>, f64) {
    if !cell_defers_tables(blocks) {
        let mut steps = Vec::with_capacity(blocks.len());
        let mut vy = 0.0f64;
        for bi in 0..blocks.len() {
            let adv = cell_block_advance(blocks, bi, doc, width, fonts);
            let (tm, bm) = cell_table_host_margins(blocks, bi);
            steps.push(CellBlockPlacement {
                index: bi,
                anchored_y: None,
                advance: adv,
                table_top_margin: tm,
                table_bottom_margin: bm,
            });
            vy += adv;
        }
        return (steps, vy);
    }

    let n = blocks.len();
    let mut steps = Vec::with_capacity(n);
    let mut vy = 0.0f64;
    let mut i = 0;
    while i < n {
        // An HWPX cell paragraph emits its nested tables immediately before itself: `[Table..., Para]`.
        if let Some(CellHostPartition {
            host: h,
            before,
            after,
            has_text,
            text_first,
        }) = partition_cell_host_tables(blocks, i, doc)
        {
            let para_top = vy;
            for &k in &before {
                let adv = cell_block_advance(blocks, k, doc, width, fonts);
                let (tm, bm) = cell_table_host_margins(blocks, k);
                steps.push(CellBlockPlacement {
                    index: k,
                    anchored_y: None,
                    advance: adv,
                    table_top_margin: tm,
                    table_bottom_margin: bm,
                });
                vy += adv;
            }
            let host_adv = cell_block_advance(blocks, h, doc, width, fonts);
            let mut line_gap = 0.0;
            // The space after the paragraph comes after its last line — the table's.
            let after_gap = match &blocks[h] {
                Block::Paragraph(p) if text_first => last_paragraph_space_after(p, doc),
                _ => 0.0,
            };
            let host_box_bottom = if has_text {
                let (h_part, leading) = cell_paragraph_height_parts(
                    match &blocks[h] {
                        Block::Paragraph(p) => p,
                        _ => unreachable!("partition_cell_host_tables guarantees Paragraph"),
                    },
                    doc,
                    width,
                    fonts,
                );
                // A table on the next line of the same paragraph follows the text line's leading.
                line_gap = if text_first { leading } else { 0.0 };
                vy + h_part - after_gap + line_gap
            } else {
                vy
            };
            steps.push(CellBlockPlacement {
                index: h,
                anchored_y: None,
                advance: host_adv,
                table_top_margin: 0.0,
                table_bottom_margin: 0.0,
            });
            let mut inline_bottom = host_box_bottom;
            vy += host_adv;
            // What follows the last table's line: its leading (before another paragraph) and the space after the
            // paragraph. It is part of that table's step, so the next block is drawn past it too.
            let tail = after_gap
                + if keeps_trailing_leading(blocks, h) {
                    line_gap
                } else {
                    0.0
                };
            let last = after.last().map(|&(k, _)| k);
            for &(k, voff) in &after {
                let Block::Table(t) = &blocks[k] else {
                    continue;
                };
                let tail = if Some(k) == last { tail } else { 0.0 };
                let tm = t.outer_margin_top.max(0) as f64;
                let bm = t.outer_margin_bottom.max(0) as f64;
                let tbl_adv = table_height(t, width, doc, fonts) + tm + bm + tail;
                let outer_top = (para_top + voff as f64).max(inline_bottom);
                steps.push(CellBlockPlacement {
                    index: k,
                    anchored_y: Some(outer_top),
                    advance: tbl_adv,
                    table_top_margin: tm,
                    table_bottom_margin: bm + tail,
                });
                inline_bottom = outer_top + tbl_adv;
                vy = vy.max(inline_bottom);
            }
            i = h + 1;
            continue;
        }
        let adv = cell_block_advance(blocks, i, doc, width, fonts);
        let (tm, bm) = cell_table_host_margins(blocks, i);
        steps.push(CellBlockPlacement {
            index: i,
            anchored_y: None,
            advance: adv,
            table_top_margin: tm,
            table_bottom_margin: bm,
        });
        vy += adv;
        i += 1;
    }
    (steps, vy)
}

/// Total vertical content height of a cell's `blocks` (HWPUNIT).
pub(crate) fn cell_blocks_height(
    blocks: &[Block],
    doc: &SemanticDoc,
    width: f64,
    fonts: &dyn FontMetricsProvider,
) -> f64 {
    cell_layout_steps(blocks, doc, width, fonts).1
}

/// #613 — whether `blocks[i]` is the empty host paragraph of the table right before it in a cell stack
/// (`[Table, 표만 품은 호스트 문단]`, the HWPX parser's block order). Hangul hangs ONE line on such a host:
/// the table sits in it. Its saved cell lines say so — every host line in the public corpus and the
/// Hancom-authored original forms (45 of 45) is `vertsize = 표 높이 + 바깥 위 · 아래 여백`, the next paragraph
/// starts at `vertpos + vertsize + spacing` (21 of 21) and `spacing = (비율 − 1) × 호스트 글자 크기`. So the pair
/// takes the table plus its outer margins plus that leading — not the table, then a separate empty text line.
/// A floating table (#544) takes no flow, so it hosts nothing here. The `.hwp` paths put the host FIRST
/// (`[호스트, Table]`) and keep the earlier sizing — their cells carry Hangul's stored lines (#537).
pub(crate) fn cell_table_host(blocks: &[Block], i: usize) -> bool {
    i > 0
        && matches!(blocks.get(i), Some(Block::Paragraph(p)) if is_bare_hwpx_host(p))
        && matches!(blocks.get(i - 1), Some(Block::Table(t)) if !table_floats_over_text(t))
}

/// A table host paragraph the HWPX parser emitted AFTER its table (`[Table, 호스트]` — only that parser
/// uses this order; the `.hwp` paths put the host first, so a `.hwp` host must never pair with the table
/// before it) that holds nothing but blank text. A host that also holds a picture, equation, chart or
/// shape keeps its own line — folding it into the table's line would drop the object (#613 review).
fn is_bare_hwpx_host(p: &Paragraph) -> bool {
    p.is_table_anchor
        && p.provenance.source == Some(SourceFormat::Hwpx)
        && p.runs.iter().all(|run| {
            run.content
                .iter()
                .all(|inline| matches!(inline, Inline::Text(text) if text.trim().is_empty()))
        })
}

/// The outer margins (top, bottom) cell table `blocks[i]` takes on its host line ([`cell_table_host`]),
/// `(0, 0)` for a table without one.
pub(crate) fn cell_table_host_margins(blocks: &[Block], i: usize) -> (f64, f64) {
    match blocks.get(i) {
        Some(Block::Table(t)) if cell_table_host(blocks, i + 1) => (
            t.outer_margin_top.max(0) as f64,
            t.outer_margin_bottom.max(0) as f64,
        ),
        _ => (0.0, 0.0),
    }
}

/// How far `blocks[i]` moves the cell cursor (HWPUNIT) — the ONE per-block formula behind
/// [`cell_blocks_height`]. LOCKSTEP: the row reserve, the cell placer and the caret walk all advance by it.
pub(crate) fn cell_block_advance(
    blocks: &[Block],
    i: usize,
    doc: &SemanticDoc,
    width: f64,
    fonts: &dyn FontMetricsProvider,
) -> f64 {
    match &blocks[i] {
        Block::Paragraph(p) if cell_table_host(blocks, i) => {
            // The host line's box is the table's (counted at the table): only its leading, when a
            // paragraph follows, and its paragraph spacing remain.
            let ps = doc.para_shapes.get(p.para_shape);
            let sb = ps.map(|s| s.space_before).unwrap_or(0).max(0) as f64;
            let sa = ps.map(|s| s.space_after).unwrap_or(0).max(0) as f64;
            // Never negative: an explicit 0% host (#557's negative trim) must not pull the next
            // paragraph up over the table.
            let leading = if keeps_trailing_leading(blocks, i) {
                cell_paragraph_height_parts(p, doc, width, fonts).1.max(0.0)
            } else {
                0.0
            };
            sb + sa + leading
        }
        Block::Paragraph(p) => {
            let (height, leading) = cell_paragraph_height_parts(p, doc, width, fonts);
            if keeps_trailing_leading(blocks, i) {
                height + leading
            } else if i + 1 == blocks.len() {
                // #647 — 칸의 마지막 문단 아래 간격(문단 뒤)은 칸 높이에 들지 않는다. 한컴이 만든 양식 · 공공 문서에서
                // 마지막 문단에 아래 간격이 있는 칸 중 높이가 내용으로 정해지는 13칸이 모두 「마지막 줄 아래 + 칸 위아래
                // 여백」 과 같았다(간격을 더한 값과 같은 칸 0). 그 간격을 더하면 행이 간격만큼 자랐다.
                height - last_paragraph_space_after(p, doc)
            } else {
                height
            }
        }
        Block::Table(t) => {
            let (top, bottom) = cell_table_host_margins(blocks, i);
            table_height(t, width, doc, fonts) + top + bottom
        }
    }
}

/// #647 — 한 호스트 줄에 나란히 놓이는 본문 표. 한컴은 글자처럼 취급한 표 둘 이상을 품은 한 문단을 **줄 하나**에
/// 싣는다: 표가 그 줄에 가로로 늘어서고(합친 폭이 본문 폭 안일 때), 줄 높이는 가장 큰 「표 + 바깥 위 · 아래 여백」 이다
/// (양식 한 건: 표 두 개 5,742 · 11,124 를 품은 첫 문단의 저장 줄 `vertsize` = 2,414 + 282). 우리는 그 표를 세로로
/// 쌓아 첫 쪽이 표 하나만큼(약 2,600) 길어졌다. HWPX 파서의 블록 순서 `[표, 표, …, 호스트 문단]` 에서 호스트 문단 앞에
/// 사이 문단 없이 이어진 표들이 한 문단에 든 표다. 캡션 · 틀 · 떠 있는 표 · 열 너비 모름은 묶지 않는다. 묶인 표는 제 폭으로
/// 조판한다(묶이지 않은 표는 예전처럼 본문 폭). LOCKSTEP: place_doc · NaiveLayout · block_pages 가 이 상태로 같이 민다.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct LineTable {
    /// 줄 왼쪽에서 표 왼쪽 끝까지(앞 표와의 사이 글 · 바깥 왼 여백 포함).
    pub x: f64,
    /// 표 제 폭(열 너비 합).
    pub width: f64,
    /// 이 줄의 첫 표 블록.
    pub leader: usize,
    /// 이 줄의 마지막 표 — 호스트 줄 간격(`source_anchor_spacing_after`)은 여기 뒤에 더한다.
    pub last: bool,
}

#[derive(Clone, Copy, Debug)]
struct LineGroup {
    page: usize,
    top: f64,
    /// The line's first table went over to this page by itself and stands at its very top, without its margin
    /// ([`table_top_margin`]): the ones beside it do too.
    went_over: bool,
    end: f64,
}

/// 한 구역의 [`LineTable`] 자리와 지금 놓고 있는 줄.
pub(crate) struct LineTables {
    slots: Vec<Option<LineTable>>,
    group: Option<LineGroup>,
    /// `begin` 이 줄 위로 돌려 나란히 놓은 표 — 이 표만 `x` 자리에 그린다(풀린 표는 줄 왼쪽).
    joined: Option<usize>,
    /// 줄 첫 표의 행 높이 합(제 폭) — 그 표가 통째로 다음 쪽 맨 위로 넘어갔는지 알아본다.
    lead_rows: f64,
}

/// #647 — 나란한 표 사이 글의 폭: 호스트 문단의 글자 모양(글이 든 첫 런)으로 줄 나누기와 같은 어림을 쓴다.
fn host_line_lead_width(
    lead: &str,
    host: &Paragraph,
    doc: &SemanticDoc,
    fonts: &dyn FontMetricsProvider,
) -> f64 {
    if lead.is_empty() {
        return 0.0;
    }
    let run = host
        .runs
        .iter()
        .find(|r| {
            r.content
                .iter()
                .any(|c| matches!(c, Inline::Text(t) if !t.is_empty()))
        })
        .or(host.runs.first());
    let cs = run.and_then(|r| doc.char_shapes.get(r.char_shape));
    let size = cs.map(|c| c.height).filter(|&h| h > 0).unwrap_or(1000);
    lead.chars()
        .map(|ch| {
            let ch = subst_glyph(ch);
            let font = resolved_font_key(cs, ch, fonts);
            scaled_advance(ch, size, cs, &font, fonts)
        })
        .sum()
}

fn own_table_width(t: &Table) -> Option<f64> {
    (t.cols > 0 && t.col_widths.len() == t.cols && t.col_widths.iter().all(|&w| w > 0))
        .then(|| t.col_widths.iter().map(|&w| w as f64).sum())
}

impl LineTables {
    pub(crate) fn of(
        blocks: &[Block],
        body_w: f64,
        doc: &SemanticDoc,
        fonts: &dyn FontMetricsProvider,
    ) -> Self {
        let mut slots = vec![None; blocks.len()];
        let eligible = |b: &Block| match b {
            Block::Table(t) => {
                !table_floats_over_text(t)
                    && t.caption.is_none()
                    && unwrap_frame_table(t).is_none()
                    && own_table_width(t).is_some()
            }
            Block::Paragraph(_) => false,
        };
        let shares = |b: &Block| matches!(b, Block::Table(t) if t.shares_host_line);
        let mut i = 0;
        while i < blocks.len() {
            // 줄 첫 표는 앞 표와 줄을 함께 쓰지 않는 표다. 함께 쓴다고 적혔는데 앞 표가 묶이지 못했으면(캡션 · 틀 · 폭 모름)
            // 그 줄은 묶지 않는다 — 뒤 표들을 줄 왼쪽부터 나란히 놓으면 앞 표 자리를 덮는다.
            if !eligible(&blocks[i]) || shares(&blocks[i]) {
                i += 1;
                continue;
            }
            // 줄의 첫 표 다음으로, 같은 호스트 줄을 함께 쓴다고 파서가 적은 표만 잇는다.
            let mut j = i + 1;
            while j < blocks.len() && eligible(&blocks[j]) && shares(&blocks[j]) {
                j += 1;
            }
            // 호스트는 글 · 개체 없이 표만 품은 HWPX 문단(칸 안 #613 과 같은 판정).
            let hosted = matches!(blocks.get(j), Some(Block::Paragraph(p)) if is_bare_hwpx_host(p));
            if hosted && j - i >= 2 {
                let boxes: Vec<(f64, f64, f64)> = blocks[i..j]
                    .iter()
                    .map(|b| match b {
                        Block::Table(t) => (
                            t.outer_margin_left.max(0) as f64,
                            own_table_width(t).unwrap_or(body_w),
                            t.outer_margin_right.max(0) as f64,
                        ),
                        Block::Paragraph(_) => unreachable!("eligible blocks are tables"),
                    })
                    .collect();
                let filled = boxes.iter().map(|(l, w, r)| l + w + r).sum::<f64>();
                // 표 사이 글(대개 빈칸)의 폭. 묶을지는 표 상자만으로 정한다 — 한컴이 그 줄을 한 줄로 저장했고, 글
                // 폭은 글꼴 어림이라 판정에 넣으면 어림 차이로 줄이 풀린다. 넘치면 남는 폭 안으로 줄인다.
                let host = match &blocks[j] {
                    Block::Paragraph(p) => p,
                    Block::Table(_) => unreachable!("hosted = a paragraph follows"),
                };
                let leads: Vec<f64> = blocks[i..j]
                    .iter()
                    .map(|b| match b {
                        Block::Table(t) => {
                            host_line_lead_width(&t.host_line_lead, host, doc, fonts)
                        }
                        Block::Paragraph(_) => 0.0,
                    })
                    .collect();
                let lead_sum: f64 = leads.iter().sum();
                let fit = if lead_sum > body_w - filled && lead_sum > 0.0 {
                    ((body_w - filled) / lead_sum).max(0.0)
                } else {
                    1.0
                };
                if filled <= body_w {
                    let mut x = 0.0;
                    for (n, (l, w, r)) in boxes.into_iter().enumerate() {
                        x += leads[n] * fit;
                        slots[i + n] = Some(LineTable {
                            x: x + l,
                            width: w,
                            leader: i,
                            last: i + n + 1 == j,
                        });
                        x += l + w + r;
                    }
                }
            }
            i = j;
        }
        Self {
            slots,
            group: None,
            joined: None,
            lead_rows: 0.0,
        }
    }

    /// 표를 그릴 가로 자리(줄 왼쪽에서). 줄 첫 표와 `begin` 이 나란히 놓은 표만 제 자리, 줄이 풀려 아래에 쌓인 표는 0 —
    /// 풀린 표를 앞 표 다음 자리에 그리면 오른쪽 여백을 넘었다.
    pub(crate) fn x(&self, blk: usize) -> f64 {
        match self.slot(blk) {
            Some(s) if s.leader == blk || self.joined == Some(blk) => s.x,
            _ => 0.0,
        }
    }

    /// Whether `begin` put `blk` beside a table that went over to this page by itself ([`LineGroup::went_over`]).
    fn beside_one_that_went_over(&self, blk: usize) -> bool {
        self.joined == Some(blk) && self.group.is_some_and(|g| g.went_over)
    }

    pub(crate) fn slot(&self, blk: usize) -> Option<LineTable> {
        self.slots.get(blk).copied().flatten()
    }

    /// 표를 조판할 폭 — 줄에 묶인 표는 제 폭, 아니면 본문 폭.
    pub(crate) fn width(&self, blk: usize, body_w: f64) -> f64 {
        self.slot(blk).map_or(body_w, |s| s.width)
    }

    /// 표를 놓기 전 세로 커서. 줄의 둘째 표부터는 줄 위(첫 표를 놓기 전 커서)로 돌아간다 — 같은 쪽이고 그 자리에서
    /// 행이 모두 들어갈 때만(`rows` = 제 폭의 행 높이 합). 아니면 그 줄을 풀고 예전처럼 아래에 쌓는다.
    pub(crate) fn begin(
        &mut self,
        t: &Table,
        blk: usize,
        page: usize,
        vert: f64,
        body_h: f64,
        rows: impl FnOnce(f64) -> f64,
    ) -> f64 {
        self.joined = None;
        let Some(s) = self.slot(blk) else {
            return vert;
        };
        if s.leader == blk {
            self.group = None;
            self.lead_rows = rows(s.width);
            return vert;
        }
        match self.group {
            Some(g) if g.page == page => {
                let rows = rows(s.width);
                let in_line = t.in_host_line && !g.went_over;
                let top = g.top + table_top_margin(t, in_line, g.top, rows, body_h);
                if top + rows <= body_h {
                    self.joined = Some(blk);
                    g.top
                } else {
                    self.group = None;
                    vert
                }
            }
            _ => {
                self.group = None;
                vert
            }
        }
    }

    /// 표를 놓은 뒤 세로 커서(`vert` = 표 아래 끝). 묶이지 않은 표는 [`table_after_advance`] 그대로. 묶인 표는 줄의 가장
    /// 낮은 「표 + 바깥 아래 여백」 까지, 줄의 마지막 표면 거기에 호스트 줄 간격을 더한다. `entry` = 이 표를 놓기 전
    /// (`begin` 이 돌려준 커서, 그때 쪽).
    /// `after` = 이 표의 [`table_after_advance`](틀을 벗긴 표로 잰 값).
    pub(crate) fn end(
        &mut self,
        t: &Table,
        blk: usize,
        entry: (usize, f64),
        page: usize,
        vert: f64,
        after: f64,
    ) -> f64 {
        let Some(s) = self.slot(blk) else {
            return vert + table_flow_advance(vert, after);
        };
        let bottom = vert + t.outer_margin_bottom.max(0) as f64;
        let mut out = bottom;
        if s.leader == blk {
            // 같은 쪽이면 줄 위 = 놓기 전 커서. 줄 첫 표가 통째로 다음 쪽 맨 위로 넘어갔으면(쪽 맨 위라 위 여백 없이 행 높이
            // 합만큼 내려왔다) 그 쪽 맨 위가 줄 위다 — 한컴은 그 줄을 통째로 넘긴다. 행이 쪽에 걸쳐 나뉘었으면 줄을 푼다.
            let top = if page == entry.0 {
                Some(entry.1)
            } else if (vert - self.lead_rows).abs() < 0.5 {
                Some(0.0)
            } else {
                None
            };
            self.group = top.map(|top| LineGroup {
                page,
                top,
                went_over: page != entry.0,
                end: bottom,
            });
        } else if let Some(g) = self.group.as_mut() {
            g.end = g.end.max(bottom);
            out = g.end;
        }
        if s.last {
            // 줄 끝 = 가장 낮은 표 + 아래 여백, 그 뒤 호스트 줄 간격(마지막 표의 `after` − 제 아래 여백).
            out = (out + after - t.outer_margin_bottom.max(0) as f64).max(vert.min(1.0));
            self.group = None;
        }
        out
    }
}

/// #643 · #647 — 본문 표 다음 블록까지 흐름이 더 가는 거리: 바깥 아래 여백 + 호스트 줄 간격([`host_line_spacing`]).
/// 한컴은 표를 제 줄에 실은 호스트 줄 다음 블록을 `vertpos + vertsize + spacing` 에 둔다 — 비율 100 % 아래 호스트 줄
/// (예: 60 %)의 간격은 **음수**라 다음 블록이 표 아래 여백 안에서 시작한다. LOCKSTEP: place_doc · NaiveLayout · block_pages
/// (한 단 · 다단 흐름 모두)가 이 값으로 표 뒤를 민다.
/// `t` = 놓은 표(1×1 틀이면 벗긴 안쪽 표 — 여백 · 저장 간격은 그 표 것), `blocks[i]` = 구역의 그 블록(호스트 줄 표지는
/// 파서가 바깥 표에 적는다).
pub(crate) fn table_after_advance(t: &Table, blocks: &[Block], i: usize, doc: &SemanticDoc) -> f64 {
    let host_space_after = match blocks.get(i + 1) {
        Some(Block::Paragraph(host)) if tables_below_host_text(blocks, i + 1).is_some() => {
            last_paragraph_space_after(host, doc)
        }
        _ => 0.0,
    };
    t.outer_margin_bottom.max(0) as f64 + host_line_spacing(t, blocks, i, doc) + host_space_after
}

/// 표 아래 끝 `bottom` 에서 흐름이 더 갈 거리 `advance` — 음수 간격이 커서가 쪽 맨 위(0) 이하로 가지 않게 한다. 0 이하가 되면
/// 다음 블록이 「쪽 맨 위」 로 읽혀 위 여백 · 쪽 넘김 판정이 꺼진다. 표를 놓은 쪽의 커서는 늘 0 보다 크다.
pub(crate) fn table_flow_advance(bottom: f64, advance: f64) -> f64 {
    (bottom + advance).max(bottom.min(1.0)) - bottom
}

/// #643 · #647 — 표 `blocks[i]` 를 실은 호스트 줄의 간격. 한컴이 그 줄을 저장했으면(`host_line_stored`) 저장 간격
/// (`Table::source_anchor_spacing_after`, .hwp 경로가 싣는 값도 같은 칸)을 쓴다. 저장 줄이 없는 호스트(한컴이 아닌 도구가
/// 남기지 않은 구역 정의 문단 · 변환 파일)는 한컴처럼 호스트 문단 모양으로 셈한다: 비율 줄 간격이면
/// `글자 크기 × (비율 − 1)` — 칸 안 호스트 줄(#613)과 같은 식. 글자 크기 = 그 줄에서 가장 큰 글자. 이 식은 한컴이
/// 저장한 표 줄 4,480개 가운데 4,479개의 간격과 같다.
/// 줄의 마지막 표(다음 블록이 그 호스트 앵커)만 간격을 갖는다.
pub(crate) fn host_line_spacing(t: &Table, blocks: &[Block], i: usize, doc: &SemanticDoc) -> f64 {
    let Some(Block::Table(outer)) = blocks.get(i) else {
        return 0.0;
    };
    let spacing = match blocks.get(i + 1) {
        // 편집 연산이 넣은 표(감싸는 문단 모양을 스스로 가진다)는 다시 열면 그 감싸는 문단이 호스트 앵커로 뒤따라와 위와 같이
        // 셈한다 — 메모리에는 그 앵커가 없으니 같은 값을 표 자신의 문단 모양과 문서 끝 글자 크기로 셈한다.
        _ if outer.in_host_line && !outer.host_line_stored && outer.holder_para_shape.is_some() => {
            let size = outer
                .holder_char_shape
                .or_else(|| {
                    blocks.iter().rev().find_map(|b| match b {
                        Block::Paragraph(p) => p.runs.last().map(|r| r.char_shape),
                        Block::Table(_) => None,
                    })
                })
                .and_then(|i| doc.char_shapes.get(i))
                .map(|c| c.height.max(0))
                .unwrap_or(0);
            derived_spacing(outer.holder_para_shape.unwrap_or(0), size, doc)
        }
        Some(Block::Paragraph(host))
            if outer.in_host_line
                && !outer.host_line_stored
                && (is_bare_hwpx_host(host) || tables_below_host_text(blocks, i + 1).is_some()) =>
        {
            derived_host_line_spacing(host, doc)
        }
        // A table with another of the same paragraph below it ends a line of that paragraph too, so the paragraph's
        // line spacing follows it as well (side by side they are one line: [`LineTables::end`] asks the last only).
        Some(Block::Table(next)) if outer.in_host_line && next.shares_host_line => {
            host_line_spacing_of_the_last(blocks, i + 1, doc)
        }
        _ => t.source_anchor_spacing_after as f64,
    };
    // 아래 캡션이 있는 표는 음수 간격으로 캡션 위까지 끌어올리지 않는다(캡션 붙은 호스트 줄의 한컴 근거가 없다).
    if t.caption.is_some() {
        spacing.max(0.0)
    } else {
        spacing
    }
}

/// The line spacing of the paragraph that holds the run of tables `blocks[from..]` (all [`Table::shares_host_line`]):
/// what its last table has, stored or derived. 0 when the host holds more than tables.
fn host_line_spacing_of_the_last(blocks: &[Block], from: usize, doc: &SemanticDoc) -> f64 {
    let mut last = None;
    for block in &blocks[from..] {
        match block {
            Block::Table(t) if t.shares_host_line => last = Some(t),
            Block::Paragraph(host) if is_bare_hwpx_host(host) => {
                return match last {
                    Some(t) if t.host_line_stored => t.source_anchor_spacing_after as f64,
                    _ => derived_host_line_spacing(host, doc),
                };
            }
            _ => break,
        }
    }
    0.0
}

/// 저장 줄 없는 호스트 줄 간격 — 비율 줄 간격 `글자 크기 × (비율 − 1)`. 글자 크기는 호스트 런들 가운데 가장 큰 것(한 줄의
/// 높이는 그 줄의 가장 큰 글자가 정한다 — 구역 정의 런과 표 런이 나뉘어도 같은 값). 비율이 아니거나 글자 크기를 모르면 0.
fn derived_host_line_spacing(host: &Paragraph, doc: &SemanticDoc) -> f64 {
    let size = host
        .runs
        .iter()
        .filter_map(|run| doc.char_shapes.get(run.char_shape))
        .map(|c| c.height.max(0))
        .max()
        .unwrap_or(0);
    derived_spacing(host.para_shape, size, doc)
}

fn derived_spacing(para_shape: usize, size: i32, doc: &SemanticDoc) -> f64 {
    let Some(shape) = doc.para_shapes.get(para_shape) else {
        return 0.0;
    };
    if shape.line_spacing_type != LineSpacingType::Percent || shape.line_spacing_value <= 0 {
        return 0.0;
    }
    (size as f64) * (shape.line_spacing_value - 100) as f64 / 100.0
}

/// Whether a caption participates in today's vertical table flow. Side captions are preserved in
/// the IR, but require a horizontal lane model and therefore remain deliberately unplaced.
pub(crate) fn has_flow_caption(table: &Table) -> bool {
    table.caption.as_ref().is_some_and(|caption| {
        matches!(
            caption.position,
            TableCaptionPosition::Top | TableCaptionPosition::Bottom
        )
    })
}

/// Text width and measured block height for a top/bottom caption. This is shared by both pagination
/// twins; actual glyph placement still goes through the ordinary paragraph placer.
pub(crate) fn table_caption_metrics(
    table: &Table,
    avail_w: f64,
    doc: &SemanticDoc,
    fonts: &dyn FontMetricsProvider,
) -> Option<(f64, f64)> {
    let caption = table.caption.as_ref()?;
    if !matches!(
        caption.position,
        TableCaptionPosition::Top | TableCaptionPosition::Bottom
    ) {
        return None;
    }
    let width = if caption.max_width > 0 {
        avail_w.min(caption.max_width as f64)
    } else {
        avail_w
    }
    .max(1.0);
    // Caption paragraphs use the ordinary body-flow accounting (not the trimmed cell-height
    // heuristic): full line advance plus paragraph spacing. This is the same formula consumed by
    // `flow_caption_naive` and `place_caption`, so keep-together never decides from a shorter proxy.
    let height = caption
        .blocks
        .iter()
        .map(|block| match block {
            Block::Paragraph(paragraph) => {
                let shape = doc.para_shapes.get(paragraph.para_shape);
                let lines = layout_paragraph(paragraph, doc, width, fonts);
                let ratio = line_spacing_ratio(paragraph, doc);
                shape.map(|value| value.space_before).unwrap_or(0).max(0) as f64
                    + lines
                        .iter()
                        .map(|line| line_advance(line, ratio))
                        .sum::<f64>()
                    + shape.map(|value| value.space_after).unwrap_or(0).max(0) as f64
            }
            Block::Table(table) => table_height(table, width, doc, fonts),
        })
        .sum::<f64>()
        - caption_trailing_leading(caption, doc, fonts, width);
    Some((width, height))
}

/// #543 — what a caption flow over-advances by: the signed leading (`line_leading`) of the caption's last
/// line, 0 when it ends in a table or has no line. Hangul's stored lines size a caption block like a cell's
/// content — its last line takes its own height, not its line spacing. Evidence, all 30 captions with stored
/// lines in the public and private corpora (.hwp 17 · HWPX 13 · top 24 · bottom 6 · one-line captions): the
/// host line of a 글자처럼 취급 table is exactly
/// `표 높이 + 바깥 위 · 아래 + Σ 캡션 줄 높이 + gap` — e.g. 7,492 + 282 + 1,300 + 850 = 9,924 with a 1,300 line
/// whose spacing is 780, and 29,349 + 0 + 1,100 + 850 = 31,299 with a −220 spacing. ⚠️ Every sample is one
/// caption line: that the lines between take their full advance is the cell rule, assumed.
pub(crate) fn caption_trailing_leading(
    caption: &TableCaption,
    doc: &SemanticDoc,
    fonts: &dyn FontMetricsProvider,
    width: f64,
) -> f64 {
    match caption.blocks.last() {
        Some(Block::Paragraph(p)) => layout_paragraph(p, doc, width, fonts)
            .last()
            .map_or(0.0, |line| line_leading(line, line_spacing_ratio(p, doc))),
        _ => 0.0,
    }
}

pub(crate) fn keep_captioned_table_on_fresh_lane(
    table: &Table,
    row_heights: &[f64],
    caption_height: f64,
    vert: f64,
    available: f64,
) -> bool {
    let spacing = table
        .caption
        .as_ref()
        .map(|caption| caption.spacing.max(0) as f64)
        .unwrap_or(0.0);
    let total = row_heights.iter().sum::<f64>() + caption_height + spacing;
    table.keep_together
        && vert > 0.0
        && total > 0.0
        && total <= available
        && vert + total > available
}

/// Estimated height of a table (HWPUNIT): Σ row heights, each row = max content height of the cells
/// occupying it (a row-spanning cell distributes its height evenly across the rows it covers).
/// Cells break lines at an equal-split column width (`avail / cols × col_span`) — no per-column
/// widths yet, but enough for faithful page accounting.
pub fn table_height(
    t: &Table,
    avail_w: f64,
    doc: &SemanticDoc,
    fonts: &dyn FontMetricsProvider,
) -> f64 {
    table_row_heights(t, avail_w, doc, fonts).iter().sum()
}

/// Effective left/right cell inset (HWPUNIT). A parsed cell with its own `padding` wins; otherwise
/// the table-level `<hp:inMargin>` applies. Inserted/legacy tables with neither keep the calibrated
/// fallback [`crate::place::CELL_PAD_X`] on each side.
pub fn cell_horizontal_padding(t: &Table, c: &Cell) -> (f64, f64) {
    match c.padding.as_ref().or(t.padding.as_ref()) {
        Some(p) => (p[0].max(0) as f64, p[1].max(0) as f64),
        None => (crate::place::CELL_PAD_X, crate::place::CELL_PAD_X),
    }
}

/// The horizontal width at which cell `cell_idx` is actually line-broken (HWPUNIT).
///
/// This is intentionally a public diagnostic seam: the layout-fidelity oracle in `hwp-rhwp`
/// must score cell paragraphs at the SAME width the own renderer uses. It therefore shares the
/// ragged-row cell-box calculation from issue 074 and the effective horizontal inset from
/// [`cell_horizontal_padding`], rather than rebuilding either rule in the oracle.
pub fn table_cell_text_width(t: &Table, avail_w: f64, cell_idx: usize) -> f64 {
    if cell_idx >= t.cells.len() || t.cols == 0 {
        return 1.0;
    }
    let xs = crate::place::column_offsets(t, avail_w);
    let boxes = crate::place::cell_boxes(t, avail_w);
    let (_, cw) = crate::place::cell_box_at(t, &boxes, &xs, cell_idx);
    let (left, right) = cell_horizontal_padding(t, &t.cells[cell_idx]);
    (cw - left - right).max(1.0)
}

/// Line-break one paragraph inside a table cell at the same usable width as
/// `place::place_cell_content`.
///
/// `cell_text_w` is the value returned by [`table_cell_text_width`]. Paragraph left/right margins
/// further shrink the wrapping box; this mirrors `place::indent_of` (the positive first-line indent
/// shifts the line origin but, for backward compatibility, does not change the greedy break width).
/// Keeping this helper beside [`layout_paragraph`] gives the cell-lineseg oracle a single,
/// renderer-identical width contract.
pub fn layout_cell_paragraph(
    p: &Paragraph,
    doc: &SemanticDoc,
    cell_text_w: f64,
    fonts: &dyn FontMetricsProvider,
) -> Vec<LineSeg> {
    layout_paragraph(
        p,
        doc,
        paragraph_wrap_width(p, doc, cell_text_w, fonts),
        fonts,
    )
}

/// [`layout_cell_paragraph`] with this engine's greedy break only ([`layout_paragraph_live`]) — what the
/// cell-lineseg oracle compares against Hangul's stored lines (#645).
pub fn layout_cell_paragraph_live(
    p: &Paragraph,
    doc: &SemanticDoc,
    cell_text_w: f64,
    fonts: &dyn FontMetricsProvider,
) -> Vec<LineSeg> {
    layout_paragraph_live(
        p,
        doc,
        paragraph_wrap_width(p, doc, cell_text_w, fonts),
        fonts,
    )
}

/// Per-row heights (HWPUNIT) — the SINGLE sizing truth shared by the pagination reserve
/// ([`table_height`] = their sum), the row-level page split in [`NaiveLayout`], and the cell placer
/// ([`crate::place`] uses an identical computation). Each row = max content height of its cells
/// (a spanning cell distributes evenly) + [`CELL_PAD`], with any `Table::row_heights` override applied
/// as a floor. Column offsets honor the captured `col_widths` — the SAME widths place_table draws with,
/// so the RESERVATION equals the DRAWN height (an equal-split estimate over-reserved a wide-then-narrow
/// gov-doc table by ~1.5×, shoving it onto the next page with the rest empty).
///
/// 행 높이 결정은 **2단계**다(이슈 074): ① 한 행짜리 셀이 각 행을 정하고 ② 세로 병합 셀은 덮는
/// 행들의 합이 모자랄 때만 부족분을 마지막 행에 더한다. 셀 폭은 저장된 실폭
/// ([`crate::place::cell_boxes`])을 우선한다 — 열 격자는 ragged 표에서 폭을 최대 2배 틀리게 잡는다.
pub(crate) fn table_row_heights(
    t: &Table,
    avail_w: f64,
    doc: &SemanticDoc,
    fonts: &dyn FontMetricsProvider,
) -> Vec<f64> {
    if t.rows == 0 {
        return Vec::new();
    }
    let mut row_h = vec![0.0f64; t.rows];
    // 셀 하나의 예약 높이 (내용 + 세로 안쪽 여백).
    let need = |i: usize| -> f64 {
        let c = &t.cells[i];
        // LOCKSTEP with the cell placer: stored cell/table inMargin and ragged-row geometry determine
        // the exact text width. Using the old fixed 80+80 inset made 510+510-margin cells up to
        // 860 HWPUNIT too wide, hiding Hancom-authored wraps from the row reservation.
        let tw = table_cell_text_width(t, avail_w, i);
        cell_blocks_height(&c.blocks, doc, tw, fonts) + CELL_PAD
    };
    if declared_floor_rows(t) {
        return floor_row_heights(t, avail_w, doc, fonts);
    }
    // ① 한 행짜리 셀만으로 각 행 높이를 정한다.
    for (i, c) in t.cells.iter().enumerate() {
        if c.active && c.row_span.max(1) == 1 && c.row < t.rows {
            row_h[c.row] = row_h[c.row].max(need(i));
        }
    }
    // ② 세로 병합 셀은 **덮는 행들의 합이 모자랄 때만** 부족분을 마지막 덮는 행에 더한다.
    //
    // 왜 균등 분배가 아닌가(이슈 074): 예전엔 병합 셀 높이를 span 으로 나눠 각 행에 `max` 로
    // 깔았다. 그러면 짧은 행이 병합 셀의 평균치까지 억지로 부풀려진다 — benchmark.hwp 3쪽 표에서
    // 한컴 실측(rhwp 레이아웃 트리)은 r6=11918 / r7=1845 인데 우리는 11921 / 6884(=13768÷2) 로
    // 5042 HWPUNIT 을 과다 예약했고, 그 한 행이 페이지를 넘겨 뒤따르는 쪽 나누기 때문에 한 쪽이
    // 통째로 낭비됐다. 실제 한글은 행을 제 셀로 먼저 재고, 병합 셀은 **전체 높이 하한**으로만
    // 작용한다(CSS 표 알고리즘과 같은 규칙).
    let mut spans: Vec<usize> = (0..t.cells.len())
        .filter(|&i| t.cells[i].active && t.cells[i].row_span.max(1) > 1 && t.cells[i].row < t.rows)
        .collect();
    // 좁은 병합부터 처리해야 넓은 병합이 이미 채워진 높이를 보고 부족분만 더한다.
    spans.sort_by_key(|&i| t.cells[i].row_span);
    for i in spans {
        let c = &t.cells[i];
        let end = (c.row + c.row_span.max(1)).min(t.rows);
        if end <= c.row {
            continue;
        }
        let sum: f64 = row_h[c.row..end].iter().sum();
        let want = need(i);
        if want > sum {
            row_h[end - 1] += want - sum;
        }
    }
    apply_row_overrides(&mut row_h, t);
    grow_fixed_rows(&mut row_h, t, need);
    row_h
}

/// The repeated header row's height on a continuation page: the first row of a table that repeats it
/// ([`Table::repeats_first_row`] — `repeatHeader` and, for a source table, a 제목 셀 in that row),
/// unless it no longer fits a page — a header as tall as the body (a declared-floor row can grow that tall,
/// #613) leaves no room under it, and repeating it split every later row into 1-HWPUNIT slices (one page
/// each). Shared by every pagination walk (LOCKSTEP).
pub(crate) fn repeated_header_height(t: &Table, first_row: f64, body_h: f64) -> f64 {
    if t.repeats_first_row() && first_row < body_h {
        first_row
    } else {
        0.0
    }
}

/// #613 — whether `t`'s declared row heights are FLOORS ([`floor_row_heights`]): a fixed-height table
/// (`noAdjust="1"`) that is not exact ([`exact_fixed_row_heights`]), or a size-locked one
/// ([`Table::size_locked`]) — Hangul never grows its rows, so blank lines past the declared height do not.
pub(crate) fn declared_floor_rows(t: &Table) -> bool {
    (t.fixed_row_heights || t.size_locked) && !exact_fixed_row_heights(t)
}

/// Row `r`'s declared height (HWPUNIT, 0 = none): the fixed or user-set height, else the stored one.
fn declared_row_height(t: &Table, r: usize) -> i32 {
    [&t.row_heights, &t.stored_row_heights]
        .into_iter()
        .filter_map(|heights| heights.get(r).copied())
        .find(|&h| h > 0)
        .unwrap_or(0)
}

/// #613 — row heights of a declared-floor table ([`declared_floor_rows`]). Hangul keeps a declared row height
/// and grows the row when its content no longer fits (Hancom PDF: 18 pairs · 798 cells). The declared
/// height is Hangul's own layout of the file as saved, so a row grows only where THIS engine would
/// otherwise drop ink at that height ([`crate::place::cell_hides_ink`] — the placer's clip test) and then
/// to its whole content ([`table_row_heights`]' `need`); a cell whose overflow is only blank (a trailing
/// empty line or spacing) keeps the declared height. Rows without a declared height are content-sized.
/// Floors come FIRST, then row-spanning cells add only their shortfall to the last row they cover (the
/// order of [`table_row_heights`] ① → ②) — the other order grew a row by a spanning cell's whole height
/// when the rows it covers were declared tall enough.
fn floor_row_heights(
    t: &Table,
    avail_w: f64,
    doc: &SemanticDoc,
    fonts: &dyn FontMetricsProvider,
) -> Vec<f64> {
    let declared = |r: usize| declared_row_height(t, r) as f64;
    let mut row_h: Vec<f64> = (0..t.rows).map(declared).collect();
    // Each cell's stack is typeset ONCE here (its nested tables included) and reused by the ink test,
    // the row need and the span step — measuring it per question re-typeset a nested floor table three
    // times per level (3^depth, #613 review). The text widths share one column/box computation too.
    let widths: Vec<f64> = if t.cols == 0 {
        vec![1.0; t.cells.len()]
    } else {
        let xs = crate::place::column_offsets(t, avail_w);
        let boxes = crate::place::cell_boxes(t, avail_w);
        (0..t.cells.len())
            .map(|i| {
                let (_, cw) = crate::place::cell_box_at(t, &boxes, &xs, i);
                let (left, right) = cell_horizontal_padding(t, &t.cells[i]);
                (cw - left - right).max(1.0)
            })
            .collect()
    };
    let measured: Vec<(Vec<CellBlockPlacement>, f64)> = t
        .cells
        .iter()
        .enumerate()
        .map(|(i, c)| {
            if c.active && c.row < t.rows {
                cell_layout_steps(&c.blocks, doc, widths[i], fonts)
            } else {
                (Vec::new(), 0.0)
            }
        })
        .collect();
    let need = |i: usize| measured[i].1 + CELL_PAD;
    let hides = |i: usize, box_h: f64| {
        crate::place::cell_hides_ink_measured(
            &t.cells[i].blocks,
            &measured[i].0,
            measured[i].1,
            doc,
            widths[i],
            fonts,
            box_h,
            crate::place::CellVert::of(t, &t.cells[i]),
        )
    };
    for (i, c) in t.cells.iter().enumerate() {
        if !c.active || c.row_span.max(1) != 1 || c.row >= t.rows {
            continue;
        }
        let r = c.row;
        if declared(r) <= 0.0 || hides(i, declared(r)) {
            row_h[r] = row_h[r].max(need(i));
        }
    }
    let mut spans: Vec<usize> = (0..t.cells.len())
        .filter(|&i| t.cells[i].active && t.cells[i].row_span.max(1) > 1 && t.cells[i].row < t.rows)
        .collect();
    spans.sort_by_key(|&i| t.cells[i].row_span);
    for i in spans {
        let c = &t.cells[i];
        let end = c.row.saturating_add(c.row_span.max(1)).min(t.rows);
        if end <= c.row {
            continue;
        }
        let sum: f64 = row_h[c.row..end].iter().sum();
        let undeclared = (c.row..end).any(|r| declared(r) <= 0.0);
        let want = need(i);
        if want > sum && (undeclared || hides(i, sum)) {
            row_h[end - 1] += want - sum;
        }
    }
    row_h
}

/// #537 — a fixed-height row (`fixed_row_heights`, every `.hwp` table) keeps its stored height EXCEPT
/// where a cell needs more: an unedited cell needs Hangul's stored line extent plus its vertical
/// padding ([`Cell::stored_line_extent`] — Hangul draws those lines even when the stored height is
/// smaller), a cell whose stored lines are stale (edited — the cell or anything in it — or after a
/// column-width edit, [`Table::cell_lines_stale`]) needs its laid-out content (`need`). A cell with
/// neither keeps the exact height (#247). Row-spanning cells add only their shortfall to the last row
/// they cover, like [`table_row_heights`] step ②. The rule lives in [`Table::grow_fixed_rows`].
///
/// The «needs» are checked against Hangul's stored lines (measured on the corpus), not row by row
/// against a Hangul PDF; laid-out content decides only for edited cells, because this engine's cell
/// content is taller than Hangul's in many unedited rows (#370) and growing those moved pages away
/// from the stored layout.
fn grow_fixed_rows(row_h: &mut [f64], t: &Table, need: impl Fn(usize) -> f64) {
    t.grow_fixed_rows(row_h, CELL_PAD, need);
}

/// Whether #659's page-foot rules (the trim and the single tail row) apply to this table: one the HWPX parser
/// read, or a new one the writer will save as HWPX.
///
/// An edit does not take the table out (#694): the saved file still holds it, so the rules would be back as
/// soon as it is reopened. What an edit makes stale — the stored lines of the edited cells — is cleared by
/// [`hwp_model::document::drop_stale_stored_lines`], and a cell without them counts as no evidence.
fn flows_as_hwpx_table(table: &Table) -> bool {
    let parsed = table.src_span.is_some() && table.provenance.source == Some(SourceFormat::Hwpx);
    let new = table.src_span.is_none() && table.holder_para_shape.is_some();
    (parsed || new) && table.caption.is_none()
}

fn cell_participates_in_row(cell: &Cell, row: usize, rows: usize) -> bool {
    let end = cell.row.saturating_add(cell.row_span.max(1)).min(rows);
    cell.active && cell.row <= row && row < end
}

/// Paint/storage shapes for which shortening a row is not provably lossless.
fn page_end_cell_is_untrusted(cell: &Cell) -> bool {
    cell.fill_image.is_some()
        || cell.source_page_segments > 1
        || cell.blocks.iter().any(|block| match block {
            // A nested table is mixed cell content. Its source boxes are independent of the outer
            // cell's stored text lines, so those lines cannot authorize shortening the row.
            Block::Table(_) => true,
            Block::Paragraph(paragraph) => paragraph.runs.iter().any(|run| {
                run.content.iter().any(|inline| match inline {
                    Inline::Image(image) => !image.treat_as_char,
                    Inline::Equation(equation) => !equation.treat_as_char,
                    Inline::Chart(chart) => !chart.treat_as_char,
                    _ => false,
                })
            }),
        })
}

/// Authored line-box reserve for every cell that crosses `row`.
///
/// A repeated/non-increasing `vertpos`, source page reset or mixed nested table invalidates the whole
/// row. A plain paragraph with no stored lines is recorded as `incomplete`: the caller may use the
/// remaining evidence only for a short row (<= the same 3% page-foot tolerance) and still verifies
/// every cell's live full ink box before shortening. A tall incomplete row fails closed.
fn authored_page_end_row_height(
    table: &Table,
    row: usize,
    row_heights: &[f64],
) -> Option<(f64, bool)> {
    let mut maximum = 0.0_f64;
    let mut saw_evidence = false;
    let mut incomplete = false;
    for cell in table
        .cells
        .iter()
        .filter(|cell| cell_participates_in_row(cell, row, table.rows))
    {
        if page_end_cell_is_untrusted(cell) || cell.blocks.is_empty() {
            return None;
        }
        let mut first = None::<f64>;
        let mut last_pos = None::<f64>;
        let mut end = 0.0_f64;
        let mut cell_has_evidence = false;
        for block in &cell.blocks {
            let Block::Paragraph(paragraph) = block else {
                return None;
            };
            let mut paragraph_has_evidence = false;
            for line in &paragraph.stored_lines {
                if line.vertical_size <= 0 {
                    continue;
                }
                let pos = line.vertical_pos as f64;
                if last_pos.is_some_and(|last| pos <= last) {
                    return None;
                }
                first.get_or_insert(pos);
                last_pos = Some(pos);
                end = end.max(pos + line.vertical_size as f64 + line.spacing.max(0) as f64);
                paragraph_has_evidence = true;
                cell_has_evidence = true;
            }
            if !paragraph_has_evidence {
                incomplete = true;
            }
        }
        if !cell_has_evidence {
            continue;
        }
        let previous_rows: f64 = row_heights.get(cell.row..row)?.iter().sum();
        maximum = maximum.max((end - first? + CELL_PAD - previous_rows).max(0.0));
        saw_evidence = true;
    }
    (saw_evidence && maximum > 0.0).then_some((maximum, incomplete))
}

/// Whether `t` is 글자처럼 취급: one character of its host's line, so Hangul never cuts it at a page foot.
///
/// Evidence: the stored host lines of 4,022 such tables (350 .hwp files, one-column sections). 4,001 end
/// inside the page; the other 21 are taller than a page and start at its top.
///
/// ⚠️ Only [`KeepWithNext`] asks this so far. On its own such a table is still cut between rows here: moving it
/// whole shows what this engine measures taller than Hangul (text beside a table in its line, 한 줄로 입력 cells)
/// as an extra page, so that comes first.
fn stands_in_line(t: &Table) -> bool {
    if t.src_span.is_some() {
        t.in_host_line
    } else {
        !table_floats_over_text(t) && t.flow_placement.is_none() && t.treat_as_char != Some(false)
    }
}

/// 「다음 문단과 함께」 (`keepWithNext`) of a one-column section: which blocks start a run that goes to the
/// next page as one, and how much height that run needs. Computed once per section and asked by
/// `NaiveLayout`, `place_doc` and `block_pages` before they place a block (LOCKSTEP).
///
/// A run is the consecutive blocks that say so, plus what may not be left behind of the block after them:
/// its first line, all of it when it is 문단 보호 (`keepLines`), a table's first row, or the whole table when
/// Hangul does not cut it ([`stands_in_line`]). Evidence, stored lines of the same files: 1,109 of 1,110 such paragraphs end on the page
/// where the next one starts, and the 43 that were moved are those whose next line did not fit (9 of them
/// because the next paragraph is 문단 보호).
///
/// ⚠️ Not done: sections with columns, and a run taller than a page (it is laid out as if nothing was asked).
#[derive(Clone, Debug, Default)]
pub(crate) struct KeepWithNext {
    /// Per block; 0 = no run starts here. Empty when the section has none.
    needs: Vec<f64>,
}

impl KeepWithNext {
    pub fn of(
        sec: &Section,
        doc: &SemanticDoc,
        fonts: &dyn FontMetricsProvider,
        body_w: f64,
        floats: &SectionFloatTables,
        plan: &SectionFlowPlan,
        forced: &[bool],
    ) -> Self {
        let blocks = &sec.blocks;
        let (_, _, _, body_h) = body_box(&sec.page);
        let shape = |p: &Paragraph| doc.para_shapes.get(p.para_shape);
        let asks = |p: &Paragraph| shape(p).is_some_and(|s| s.keep_with_next);
        let asks_at = |at: usize| doc.para_shapes.get(at).is_some_and(|s| s.keep_with_next);
        if !blocks
            .iter()
            .any(|b| matches!(b, Block::Paragraph(p) if asks(p)))
        {
            return Self::default();
        }
        // A table goes by the paragraph that holds it; one an op inserted names that paragraph's shape itself.
        let keeps = |i: usize| match &blocks[i] {
            Block::Paragraph(p) => asks(p),
            Block::Table(t) => match t.holder_para_shape {
                Some(at) => asks_at(at),
                None => table_host(sec, i)
                    .is_some_and(|h| matches!(&blocks[h], Block::Paragraph(p) if asks(p))),
            },
        };
        // What takes room in the flow: a pure table anchor and a table over the text do not.
        let flow: Vec<usize> = (plan.order().iter().copied())
            .filter(|&i| match &blocks[i] {
                Block::Paragraph(p) => !floats.skips_line(i, p),
                Block::Table(t) => !table_floats_over_text(t),
            })
            .collect();
        let mut needs = vec![0.0; blocks.len()];
        for (at, &start) in flow.iter().enumerate() {
            let goes_on = at > 0 && keeps(flow[at - 1]) && !forced[start];
            if !keeps(start) || goes_on {
                continue;
            }
            let mut run = 0.0;
            for (nth, &i) in flow[at..].iter().enumerate() {
                if nth > 0 && forced[i] {
                    break; // the document itself parts them
                }
                let (whole, first) = match &blocks[i] {
                    Block::Paragraph(p) => {
                        let s = shape(p);
                        let above = s.map_or(0, |s| s.space_before).max(0) as f64;
                        let ratio = line_spacing_ratio(p, doc);
                        let width = paragraph_wrap_width(p, doc, body_w, fonts);
                        let lines = layout_paragraph(p, doc, width, fonts);
                        let height: f64 = lines.iter().map(|l| line_advance(l, ratio)).sum();
                        let first = if s.is_some_and(|s| s.keep_lines) {
                            height - lines.last().map_or(0.0, |l| trailing_leading(l, ratio))
                        } else {
                            lines.first().map_or(0.0, |l| l.vert_size)
                        };
                        (above + height + plan.space_after(i, s), above + first)
                    }
                    Block::Table(t) => {
                        let in_line = stands_in_line(t);
                        let unwrapped = unwrap_frame_table(t);
                        let t = unwrapped.as_ref().map_or(t, |(inner, _)| inner);
                        let above = t.outer_margin_top.max(0) as f64;
                        let rows = table_page_flow_row_heights(t, body_w, body_h, doc, fonts);
                        let caption = table_caption_metrics(t, body_w, doc, fonts)
                            .map_or(0.0, |(_, height)| height)
                            + t.caption.as_ref().map_or(0, |c| c.spacing).max(0) as f64;
                        let height = rows.iter().sum::<f64>() + caption;
                        let uncut = (t.keep_together || in_line) && height <= body_h;
                        let first = if uncut {
                            height
                        } else {
                            rows.first().copied().unwrap_or(0.0)
                        };
                        let below = table_after_advance(t, blocks, i, doc);
                        (above + height + below, above + first)
                    }
                };
                if !keeps(i) {
                    needs[start] = run + first;
                    break;
                }
                run += whole;
            }
        }
        Self { needs }
    }

    /// The height the run that starts at `block` needs; 0 when none does.
    pub fn need(&self, block: usize) -> f64 {
        self.needs.get(block).copied().unwrap_or(0.0)
    }

    /// Whether `block` starts a run that does not fit below `vert` but fits a page of its own.
    pub fn moves(&self, block: usize, vert: f64, body_h: f64) -> bool {
        let need = self.need(block);
        vert > 0.0 && need > 0.0 && need <= body_h && vert + need > body_h
    }
}

/// Whether a keep-together table or a short repeated-header table that would orphan one body row
/// should advance before row 0. The whole measured table must fit a fresh lane; over-tall tables
/// deliberately return false and retain bounded row fragmentation. `vert > 0` also suppresses
/// pointless blank-page/blank-column advances at a lane top.
pub(crate) fn keep_table_on_fresh_lane(
    table: &Table,
    row_heights: &[f64],
    vert: f64,
    available: f64,
) -> bool {
    let total: f64 = row_heights.iter().sum();
    if vert <= 0.0 || total <= 0.0 || total > available || vert + total <= available {
        return false;
    }
    if table.keep_together {
        return true;
    }

    // #659 — a short, clean HWPX CELL-flow table with a repeated header does not leave only one
    // body row on the continuation page. Hangul moves the whole table to the fresh lane instead
    // (the 4×5 cooperation table: three rows fit at the foot, one would be orphaned). Fixed-height
    // tables are excluded: Hangul may instead trim only their last row's blank reserve at the page
    // foot (`page_end_last_row_height`). Runtime/synthesized tables have no source layout evidence.
    // The table's own property counts, not whether a row really repeats (#687): the table Hangul was seen
    // to move has no title cell.
    if !table.split_over_tall_cells
        || !table.repeat_first_row
        || table.fixed_row_heights
        || !flows_as_hwpx_table(table)
        || row_heights.len() < 3
    {
        return false;
    }
    let mut cursor = vert;
    let mut fitted = 0usize;
    for height in row_heights {
        if cursor + height > available {
            break;
        }
        cursor += height;
        fitted += 1;
    }
    fitted > 1 && row_heights.len() - fitted == 1
}

/// #659 — trim only the blank reserve of a clean HWPX table's LAST row at the page foot.
///
/// Hangul keeps the row on the current page when the overflow is small and the shortened cell boxes
/// still contain every painting line/object. This is observable in the filled pre-TIPS file twice:
/// the fixed 9×8 table overflows the page by 159 HWPUNIT but uses its authored 1,580-HWPUNIT line
/// reserve instead of the stored 1,914-HWPUNIT row, and a later image form needs 2,002 HWPUNIT less
/// than its stored last-row reserve. Moving either whole row creates a false tail page.
/// A first row is deliberately ineligible, so the real one-row guidance tail still advances to a
/// fresh page. Dirty/synthesized geometry has no trustworthy source box and retains ordinary flow.
#[allow(clippy::too_many_arguments)]
pub(crate) fn page_end_last_row_height(
    table: &Table,
    row: usize,
    row_heights: &[f64],
    vert: f64,
    available: f64,
    avail_w: f64,
    doc: &SemanticDoc,
    fonts: &dyn FontMetricsProvider,
) -> f64 {
    let original = row_heights.get(row).copied().unwrap_or(0.0);
    if row + 1 != table.rows
        || row == 0
        || !table.split_over_tall_cells
        || !flows_as_hwpx_table(table)
        || vert <= 0.0
        || original <= 0.0
        || original > available
        || vert + original <= available
    {
        return original;
    }
    let remaining = available - vert;
    let participating: Vec<(usize, &Cell)> = table
        .cells
        .iter()
        .enumerate()
        .filter(|(_, cell)| cell_participates_in_row(cell, row, table.rows))
        .collect();
    if participating.is_empty()
        || participating
            .iter()
            .any(|(_, cell)| page_end_cell_is_untrusted(cell))
    {
        return original;
    }
    let fitted = if table.fixed_row_heights {
        match authored_page_end_row_height(table, row, row_heights) {
            Some((height, incomplete))
                if height >= CELL_PAD
                    && height <= remaining
                    && (!incomplete || original <= available * 0.03) =>
            {
                height
            }
            Some(_) | None => return original,
        }
    } else {
        // An auto-height row may use the page-foot remainder, but never collapse below the shared
        // minimum vertical cell padding or half its original height. This prevents a small (<=3%
        // body) overflow from flattening a 1,500–2,000-HU empty form row into a 2.8pt rule.
        if remaining < CELL_PAD.max(original * 0.5) {
            return original;
        }
        remaining
    };
    let trim = original - fitted;
    // Fail closed: this is a page-foot tolerance, not general row auto-sizing. The two measured
    // Hancom trims are 0.5% and 2.9% of the body height.
    if fitted <= 0.0 || trim <= 0.0 || trim > available * 0.03 {
        return original;
    }

    for (cell_index, cell) in participating {
        let end = cell
            .row
            .saturating_add(cell.row_span.max(1))
            .min(table.rows);
        let span_height: f64 = row_heights[cell.row..end].iter().sum::<f64>() - trim;
        let text_width = table_cell_text_width(table, avail_w, cell_index);
        if crate::place::cell_hides_page_end_ink(
            &cell.blocks,
            doc,
            text_width,
            fonts,
            span_height,
            crate::place::CellVert::of(table, cell),
        ) {
            return original;
        }
    }
    fitted
}

/// Lower a one-row table that does not fit the rest of the page, as Hangul drew it there ([`Table::page_foot_height`]),
/// when everything in it still shows. Without that evidence a first row moves to the next page
/// ([`page_end_last_row_height`]).
pub(crate) fn lower_row_to_page_foot(
    table: &Table,
    row_heights: &mut [f64],
    vert: f64,
    available: f64,
    avail_w: f64,
    doc: &SemanticDoc,
    fonts: &dyn FontMetricsProvider,
) {
    let (Some(drawn), [height]) = (table.page_foot_height, row_heights) else {
        return;
    };
    let lowered = f64::from(drawn).min(available - vert);
    if !flows_as_hwpx_table(table)
        || vert <= 0.0
        || *height > available
        || vert + *height <= available
        || lowered < CELL_PAD
        || table.cells.iter().enumerate().any(|(i, cell)| {
            let text_width = table_cell_text_width(table, avail_w, i);
            cell.active
                && crate::place::cell_hides_page_end_ink(
                    &cell.blocks,
                    doc,
                    text_width,
                    fonts,
                    lowered,
                    crate::place::CellVert::of(table, cell),
                )
        })
    {
        return;
    }
    *height = lowered;
}

/// Return page-body slices for an HWPX `pageBreak="CELL"` row that is taller than every fresh
/// continuation lane. `first_available` is the remainder of the page where the row begins;
/// `continued_available` excludes a repeated header row. This is deliberately fail-closed: only a
/// single, text-only row can be continued. Nested tables and paint objects keep bounded overflow
/// until their clipping/replay semantics are modeled.
pub(crate) fn over_tall_cell_fragments(
    table: &Table,
    row: usize,
    row_height: f64,
    first_available: f64,
    continued_available: f64,
) -> Option<Vec<f64>> {
    if !table.split_over_tall_cells
        || row >= table.rows
        || !row_height.is_finite()
        || !first_available.is_finite()
        || !continued_available.is_finite()
        || row_height <= continued_available
        || first_available <= 0.0
        || continued_available <= 0.0
    {
        return None;
    }
    let participating: Vec<&Cell> = table
        .cells
        .iter()
        .filter(|cell| {
            cell.active && cell.row <= row && row < cell.row.saturating_add(cell.row_span.max(1))
        })
        .collect();
    if participating.is_empty()
        || participating.iter().any(|cell| {
            cell.row != row
                || cell.row_span.max(1) != 1
                || cell.fill_image.is_some()
                || cell.blocks.iter().any(|block| match block {
                    Block::Paragraph(paragraph) => paragraph.runs.iter().any(|run| {
                        run.content.iter().any(|inline| {
                            !matches!(
                                inline,
                                Inline::Text(_)
                                    | Inline::FieldBegin(_)
                                    | Inline::FieldEnd(_)
                                    | Inline::Bookmark(_)
                            )
                        })
                    }),
                    Block::Table(_) => true,
                })
        })
    {
        return None;
    }

    let mut fragments = Vec::new();
    let mut remaining = row_height;
    let first = remaining.min(first_available);
    fragments.push(first);
    remaining -= first;
    while remaining > continued_available {
        fragments.push(continued_available);
        remaining -= continued_available;
    }
    if remaining > 0.0 {
        fragments.push(remaining);
    }
    // (An edited cell has none — `drop_stale_stored_lines` clears it with the lines it was read from.)
    let source_minimum = participating
        .iter()
        .map(|cell| cell.source_page_segments)
        .max()
        .unwrap_or(0);
    if source_minimum > fragments.len()
        && source_minimum > 1
        && source_minimum <= MAX_SOURCE_CELL_PAGE_SEGMENTS
    {
        let capacity =
            first_available + continued_available * source_minimum.saturating_sub(1) as f64;
        if row_height <= capacity {
            fragments.clear();
            let mut remaining = row_height;
            for index in 0..source_minimum {
                let slots = (source_minimum - index) as f64;
                let cap = if index == 0 {
                    first_available
                } else {
                    continued_available
                };
                let later_capacity =
                    continued_available * source_minimum.saturating_sub(index + 1) as f64;
                let minimum_here = (remaining - later_capacity).max(f64::EPSILON);
                let slice = (remaining / slots).max(minimum_here).min(cap);
                fragments.push(slice);
                remaining -= slice;
            }
            if let Some(last) = fragments.last_mut() {
                *last += remaining;
            }
        }
    }
    (fragments.len() > 1).then_some(fragments)
}

/// Row heights used only for `pageBreak="CELL"` pagination. A stored HWPX row normally retains
/// its parsed height; when its text itself is taller than a fresh continuation lane, however,
/// CELL flow must paginate that text. Re-measure only those overflowing rows from content while
/// leaving every ordinary/fitting row exact. Paint geometry and serialization remain untouched.
pub(crate) fn table_page_flow_row_heights(
    table: &Table,
    avail_w: f64,
    body_h: f64,
    doc: &SemanticDoc,
    fonts: &dyn FontMetricsProvider,
) -> Vec<f64> {
    let mut rows = table_row_heights(table, avail_w, doc, fonts);
    if !table.split_over_tall_cells || rows.is_empty() {
        return rows;
    }
    let header = if table.rows > 1 {
        repeated_header_height(table, rows[0], body_h)
    } else {
        0.0
    };
    let continued_available = (body_h - header).max(1.0);
    for (row, measured_height) in rows.iter_mut().enumerate() {
        let Some(content_height) = continued_text_row_height(table, row, avail_w, doc, fonts)
        else {
            continue;
        };
        if over_tall_cell_fragments(
            table,
            row,
            content_height,
            continued_available,
            continued_available,
        )
        .is_some()
        {
            *measured_height = content_height;
        }
    }
    rows
}

/// Text stack height for a row that continues through a page boundary: the tallest all-paragraph cell
/// of the row, sized by [`cell_blocks_height`] (the inter-paragraph leading stays, only the cell's
/// last line trims it — since #596 ordinary row sizing uses the same rule).
fn continued_text_row_height(
    table: &Table,
    row: usize,
    avail_w: f64,
    doc: &SemanticDoc,
    fonts: &dyn FontMetricsProvider,
) -> Option<f64> {
    let mut maximum = 0.0f64;
    let mut seen = false;
    for (cell_index, cell) in table.cells.iter().enumerate() {
        if !cell.active || cell.row != row || cell.row_span.max(1) != 1 || cell.fill_image.is_some()
        {
            continue;
        }
        if cell
            .blocks
            .iter()
            .any(|block| !matches!(block, Block::Paragraph(_)))
        {
            return None;
        }
        let text_width = table_cell_text_width(table, avail_w, cell_index);
        let height = cell_blocks_height(&cell.blocks, doc, text_width, fonts);
        maximum = maximum.max(height + CELL_PAD);
        seen = true;
    }
    seen.then_some(maximum)
}

/// Whether `t`'s [`Table::row_heights`] act as EXACT heights (before [`Table::grow_fixed_rows`])
/// rather than a floor (#613, [`declared_floor_rows`] · [`floor_row_heights`]).
///
/// Hancom PDF measurements (18 pairs · 798 cells) show Hancom uses declared
/// `<hp:tbl noAdjust="1">` row heights as a **floor**: rows keep the declared height when content
/// fits and grow to content when it overflows. Only two `fixed_row_heights` cases keep exact row
/// clamping here:
///
/// 1. Tables carrying stored line extents (`Cell::stored_line_extent`, i.e. `.hwp` tables), where
///    [`Table::grow_fixed_rows`] (#537) already owns Hancom's stored-line growth rule.
/// 2. Tables whose row heights the user explicitly edited (`Table::row_heights_edited`, set by
///    `SetTableRowHeights` even after a `SetTableColWidths`; or, for IR built without that flag,
///    `Table::geometry_edited` without `Table::col_widths_edited`) — distinct from parser-populated
///    `noAdjust="1"` `row_heights`. A width edit alone re-expands rows to the rewrapped content.
pub(crate) fn exact_fixed_row_heights(t: &Table) -> bool {
    t.fixed_row_heights
        && (t.row_heights_edited
            || (t.geometry_edited && !t.col_widths_edited)
            || t.cells.iter().any(|c| c.stored_line_extent.is_some()))
}

/// Apply per-row height overrides (HWPUNIT) from [`Table::row_heights`] / [`Table::stored_row_heights`]
/// to content-derived heights. An empty vec or a `0` slot leaves the content size untouched. Used by
/// both the pagination reservation (`table_height`) and the cell placer (`place::row_heights`) so they
/// stay in lockstep.
pub(crate) fn apply_row_overrides(row_h: &mut [f64], t: &Table) {
    let exact = exact_fixed_row_heights(t);
    for (r, slot) in row_h.iter_mut().enumerate() {
        // 명시 행 높이(드래그 리사이즈/noAdjust=1)가 우선, 없으면 **저장된 행 높이**를 바닥으로.
        //
        // 이슈 074 — #196 의 판단을 뒤집는다. 그때는 `stored_row_heights`(자동 맞춤 표의
        // `<hp:cellSz height>`)를 바닥으로 깔면 benchmark1.hwpx 가 +2쪽이 된다고 회귀로 봤다.
        // 근거: `.hwp` 경로(rhwp lift)는 **원래부터** 저장 높이를 무조건 바닥으로 깔고, 그 경로가
        // 게이트(8==8·18==18·24==24)를 통과한다. 같은 문서를 포맷만 바꿔 읽었다고 표 높이가
        // 달라질 이유가 없으므로 HWPX 경로도 같은 규칙으로 맞춘다 — 실제로 이걸 켜야 교차포맷
        // 파리티(`hwpx_rhwp_parity`: 우리 파서 22쪽 == rhwp lift 22쪽)가 성립한다. 한컴 저작 hwpx
        // 표본에서도 오라클 대비 맞아 들어간다(광화문 3==3, 추경 4==4, pps 4==4 — 전부 이전엔 −1).
        // (`row_heights` 를 건드리지 않으므로 라운드트립 코덱은 그대로다.)
        let h = match t.row_heights.get(r) {
            Some(&h) if h > 0 => h,
            _ => t.stored_row_heights.get(r).copied().unwrap_or(0),
        };
        if h > 0 {
            // 고정 높이 표(`fixed_row_heights`)는 여기 오면 정확값이다 — ① 저장 줄 범위가 있는 표
            // (= `.hwp`, `Table::grow_fixed_rows` 가 키우기 담당) ② 사용자가 행 높이를 직접 편집한 표.
            // 그 밖의 고정 높이 표(HWPX `noAdjust="1"`)는 #613 바닥값 규칙(`floor_row_heights`)으로
            // 이 함수에 오지 않는다. 나머지(드래그 리사이즈 · 자동 맞춤 표의 저장 높이)는 바닥이다.
            *slot = if exact && t.row_heights.get(r).is_some_and(|&v| v > 0) {
                h as f64
            } else {
                slot.max(h as f64)
            };
        }
    }
}

/// Per-row decomposition of OUR reserved table-row height (issue 020 diagnostic — kept tracked as the
/// standing fidelity tool). Mirrors [`table_row_heights`] EXACTLY (same column offsets, same padded
/// text width, same span distribution, same override floor) but also records the *determining* cell's
/// term breakdown so the row-audit can attribute an over/under-reservation to a specific term:
/// `lines` × (`raw_em` bare-EM box) × `linespace` = `spaced` line advance, + `space_ba` (문단 위/아래),
/// + [`CELL_PAD`] vertical inset. `reserved` is the final row height (post span-max + override).
#[derive(Clone, Debug, Default)]
pub struct RowTermBreakdown {
    pub reserved: f64,
    /// Total laid-out lines in the determining cell.
    pub lines: usize,
    /// Σ bare-EM line boxes (vert_size) of the determining cell (pre-linespace).
    pub raw_em: f64,
    /// The linespace ratio of the determining cell's first text paragraph (representative).
    pub linespace: f64,
    /// Σ (vert_size × linespace) — the actual stacked line advance of the determining cell.
    pub spaced: f64,
    /// 문단 위/아래 간격 (space_before + space_after) summed across the determining cell's paragraphs.
    pub space_ba: f64,
    /// The constant vertical cell padding term ([`CELL_PAD`]).
    pub cell_pad: f64,
    /// Determining cell's row span (content is divided by this before the per-row max).
    pub row_span: usize,
}

/// One cell's content decomposition at a padded text width — the per-cell half of [`row_term_breakdown`].
/// `spaced` is the ACTUAL reserved line advance (per-paragraph trailing leading trimmed, exactly like
/// [`cell_paragraph_height`]), so `spaced + space_ba + cell_pad` reconciles with the reserved row height.
fn cell_term_breakdown(
    c: &Cell,
    tw: f64,
    doc: &SemanticDoc,
    fonts: &dyn FontMetricsProvider,
) -> RowTermBreakdown {
    let mut b = RowTermBreakdown {
        cell_pad: CELL_PAD,
        row_span: c.row_span.max(1),
        ..Default::default()
    };
    let mut first_ratio: Option<f64> = None;
    for (index, blk) in c.blocks.iter().enumerate() {
        match blk {
            // #613: a table's empty host paragraph adds no line of its own ([`cell_table_host`]).
            Block::Paragraph(_) if cell_table_host(&c.blocks, index) => {
                b.spaced += cell_block_advance(&c.blocks, index, doc, tw, fonts);
            }
            Block::Paragraph(p) => {
                let ps = doc.para_shapes.get(p.para_shape);
                b.space_ba += ps.map(|s| s.space_before).unwrap_or(0).max(0) as f64;
                b.space_ba += ps.map(|s| s.space_after).unwrap_or(0).max(0) as f64;
                let ratio = line_spacing_ratio(p, doc);
                if first_ratio.is_none() {
                    first_ratio = Some(ratio);
                }
                let lines = layout_cell_paragraph(p, doc, tw, fonts);
                let raw: f64 = lines.iter().map(|l| l.vert_size).sum();
                let spaced: f64 = lines.iter().map(|l| line_advance(l, ratio)).sum();
                // Same trim rule as the reserve ([`cell_blocks_height`], #596).
                let last_leading = if keeps_trailing_leading(&c.blocks, index) {
                    0.0
                } else {
                    lines
                        .last()
                        .map(|l| trailing_leading(l, ratio))
                        .unwrap_or(0.0)
                };
                b.lines += lines.len();
                b.raw_em += raw;
                b.spaced += spaced - last_leading;
            }
            // Nested table: fold its whole height into `spaced` as one "line" so the totals reconcile
            // (it is measured, not text — the audit flags it via a jump in raw_em vs spaced).
            Block::Table(_) => {
                let h = cell_block_advance(&c.blocks, index, doc, tw, fonts);
                b.spaced += h;
                b.raw_em += h;
                b.lines += 1;
            }
        }
    }
    b.linespace = first_ratio.unwrap_or(DEFAULT_LINESPACE);
    b
}

/// Per-row term breakdown for a table, LOCKSTEP with [`table_row_heights`]. The reserved height of
/// each row is set by the cell whose `(content)/span` is largest; that cell's decomposition is what
/// the audit reports for the row.
pub fn row_term_breakdown(
    t: &Table,
    avail_w: f64,
    doc: &SemanticDoc,
    fonts: &dyn FontMetricsProvider,
) -> Vec<RowTermBreakdown> {
    if t.rows == 0 {
        return Vec::new();
    }
    let heights = table_row_heights(t, avail_w, doc, fonts);
    let mut per_row: Vec<(f64, RowTermBreakdown)> =
        vec![(0.0, RowTermBreakdown::default()); t.rows];
    for (i, c) in t.cells.iter().enumerate() {
        if !c.active {
            continue;
        }
        let tw = table_cell_text_width(t, avail_w, i);
        let bd = cell_term_breakdown(c, tw, doc, fonts);
        let content = bd.spaced + bd.space_ba + bd.cell_pad;
        let span = c.row_span.max(1);
        let per = content / span as f64;
        let end = (c.row + span).min(t.rows);
        for slot in per_row.iter_mut().take(end).skip(c.row) {
            if per > slot.0 {
                *slot = (per, bd.clone());
            }
        }
    }
    per_row
        .into_iter()
        .enumerate()
        .map(|(r, (_, mut bd))| {
            bd.reserved = heights[r];
            bd
        })
        .collect()
}

/// A Hanyang-PUA 옛한글 음절은 HWP에서 전각 한 칸을 차지한다. 조판(줄바꿈/페이지네이션)에서는
/// 이 대표 전각 음절('가')의 어드밴스로 측정한다 — ApproxFontMetrics도, 실 셰이퍼도(둘 다 PUA
/// 글리프가 없어 직접 재면 notdef) 전각 한 칸으로 일치시키기 위함. 실제 그리기는 자모 시퀀스로
/// 확장한다(`place::paragraph_glyphs`의 `cluster`). '가'가 화면에 그려지지는 않는다(프록시일 뿐).
pub(crate) const OLD_HANGUL_METRIC_PROXY: char = '\u{AC00}';

/// Substitute a few typographic chars that common free Korean faces (e.g. NanumGothic) lack with a
/// present, visually-equivalent glyph, so a missing glyph renders as the intended mark instead of a
/// blank .notdef gap. Applied at glyph-build time in BOTH the line-breaker and the placer so advances
/// and drawing stay in lockstep. Currently: dot-leader / katakana middle dots → the middle dot (·),
/// all used as separators (e.g. "제품·서비스") in gov-doc forms; PLUS Hanyang-PUA 옛한글 → the
/// full-width Hangul metric proxy (issue 062-2 — the drawer expands it to a jamo cluster).
pub(crate) fn subst_glyph(ch: char) -> char {
    match ch {
        // U+2024 ONE DOT LEADER, U+30FB KATAKANA MIDDLE DOT, U+FF65 HALFWIDTH KATAKANA MIDDLE DOT.
        '\u{2024}' | '\u{30FB}' | '\u{FF65}' => '\u{00B7}',
        // Hanyang-PUA 옛한글: cheap BMP-PUA range gate before the table binary-search so all normal
        // text pays only a range compare. The exact table lookup runs solely for PUA-range chars.
        _ if matches!(ch as u32, 0xE000..=0xF8FF) && old_hangul::is_pua_old_hangul(ch) => {
            OLD_HANGUL_METRIC_PROXY
        }
        // 한컴 심볼 PUA (이슈 245): 옛한글과 달리 **평면 15** Supplementary PUA-A 에 산다. 함초롬이
        // 없으면 아무 폰트도 못 그리므로(HTML=두부 · PDF=무성 소실) 표준 문자로 바꾼다. 1:1 치환이라
        // 옛한글의 자모 클러스터와 달리 이 한 지점이 측정·그리기 양쪽을 동시에 처리한다.
        _ if hwp_model::hancom_pua::is_supplementary_pua(ch) => {
            hwp_model::hancom_pua::map_hancom_symbol_pua(ch).unwrap_or(ch)
        }
        _ => ch,
    }
}

/// The KS X 1026-1 첫가끝 자모 시퀀스 to DRAW for a Hanyang-PUA 옛한글 음절 (issue 062-2), or `None`
/// for any ordinary char. The drawer substitutes this string for the glyph's metric-proxy `ch`; the
/// range gate keeps normal text off the table binary-search. Mirrors `subst_glyph`'s gate so the two
/// stay in step (a char returning `Some` here is exactly one `subst_glyph` maps to the proxy).
pub(crate) fn old_hangul_cluster(ch: char) -> Option<String> {
    if !matches!(ch as u32, 0xE000..=0xF8FF) {
        return None;
    }
    old_hangul::map_pua_old_hangul(ch).map(|jamos| jamos.iter().collect())
}

/// 줄바꿈 기회가 되는 공백: ASCII 스페이스 · 전각 공백(U+3000, `<hp:fwSpace/>`) · 고정폭 빈칸
/// (U+2007, #244). 묶음 빈칸(U+00A0, `<hp:nbSpace/>`)은 줄을 끊지 않으므로 의도적으로 제외한다.
#[inline]
fn is_break_space(ch: char) -> bool {
    matches!(ch, ' ' | '\u{3000}' | '\u{2007}')
}

/// Lay out a single paragraph into [`LineSeg`]s (vert_pos left at 0 — the caller stacks them). Greedy
/// break respecting `ParaShape::{break_latin, break_non_latin}` (어절/단어 경계 보존 · 줄 끝 공백 매달기 ·
/// 금칙 · 강제 줄바꿈). Exposed for per-paragraph `linesegarray` emission and shared by `NaiveLayout`,
/// `place_doc`, and `block_pages` (LOCKSTEP).
///
/// #645 — an unedited HWPX table-cell paragraph carrying Hangul's stored lines
/// ([`Paragraph::stored_lines`]) is broken at those lines instead when the greedy break would make MORE
/// lines at a wrap width the stored lines were laid out in ([`stored_cell_lines`]). Every walk (reserve,
/// paint, caret, ink test) goes through here, so they agree. [`layout_paragraph_live`] is the greedy
/// break alone (the cell-lineseg oracle measures it).
pub fn layout_paragraph(
    p: &Paragraph,
    doc: &SemanticDoc,
    line_width: f64,
    fonts: &dyn FontMetricsProvider,
) -> Vec<LineSeg> {
    let slots = ParagraphSlots::collect(p, doc, fonts);
    let live = break_slots(p, doc, &slots, line_width, fonts);
    let mut lines = stored_cell_lines(p, doc, &slots, &live, line_width, fonts).unwrap_or(live);
    // The blank line a forced break leaves before a table is the table's own line.
    if p.table_on_last_line && lines.len() > 1 {
        let start = lines.last().map_or(0, |line| line.text_pos as usize);
        let blank = |slots: &[(char, i32)]| slots.iter().all(|(ch, _)| ch.is_whitespace());
        if slots.chars.get(start..).is_some_and(blank)
            && matches!(slots.chars.get(start.wrapping_sub(1)), Some(('\n', _)))
        {
            lines.pop();
        }
    }
    lines
}

/// [`layout_paragraph`] without #645's stored cell lines — this engine's greedy break only. The
/// cell-lineseg oracle (`layout-check`) compares THIS against Hangul's stored lines; measuring the
/// stored-aware break would compare the stored lines with themselves.
pub fn layout_paragraph_live(
    p: &Paragraph,
    doc: &SemanticDoc,
    line_width: f64,
    fonts: &dyn FontMetricsProvider,
) -> Vec<LineSeg> {
    let slots = ParagraphSlots::collect(p, doc, fonts);
    break_slots(p, doc, &slots, line_width, fonts)
}

/// A paragraph's flow slots — one per text glyph or embedded object, in order.
struct ParagraphSlots {
    chars: Vec<(char, i32)>,
    advs: Vec<f64>,
    object_heights: Vec<f64>,
    run_sizes: Vec<i32>,
    // Slot index and unspaced width of the last non-blank glyph for right alignment.
    right_edge: Option<(usize, f64)>,
}

impl ParagraphSlots {
    fn collect(p: &Paragraph, doc: &SemanticDoc, fonts: &dyn FontMetricsProvider) -> Self {
        // One ordered flow slot per text glyph or embedded object. U+FFFC is only an internal metric
        // proxy: the placer walks the identical Inline order and draws the actual object at that slot.
        let mut chars: Vec<(char, i32)> = Vec::new();
        let mut advs: Vec<f64> = Vec::new();
        let mut object_heights: Vec<f64> = Vec::new();
        // #556: the font size of the run that owns each slot — an object slot's metric size is 1, but
        // percent spacing on an object line is (ratio − 1) × the FONT size of the line's runs.
        let mut run_sizes: Vec<i32> = Vec::new();
        let right_aligned = doc
            .para_shapes
            .get(p.para_shape)
            .is_some_and(|s| s.align == HorizontalAlign::Right);
        let mut right_edge = None;
        for run in &p.runs {
            let cs = doc.char_shapes.get(run.char_shape);
            let size = cs.map(|c| c.height).filter(|&h| h > 0).unwrap_or(1000);
            // The key depends only on (char shape, script slot) — resolve once per slot per run, not per
            // glyph (the per-glyph family substitution made 0.0.6 typesetting ~4× slower, #350).
            let mut keys: [Option<FontKey>; 7] = Default::default();
            for inl in &run.content {
                match inl {
                    Inline::Text(t) => {
                        for ch in t.chars() {
                            let sch = subst_glyph(ch);
                            let slot = script_slot(sch);
                            let font = keys[slot as usize]
                                .get_or_insert_with(|| resolved_font_key(cs, sch, fonts));
                            chars.push((sch, size));
                            run_sizes.push(size);
                            let spacing = GlyphSpacing::resolve(cs, slot);
                            let base = fonts.advance_width(font, sch, size);
                            let advance = spacing.advance(base, f64::from(size));
                            if right_aligned && sch != ' ' && sch != '\n' {
                                right_edge = Some((advs.len(), advance.max(base * spacing.ratio)));
                            }
                            advs.push(advance);
                            object_heights.push(0.0);
                        }
                    }
                    // One slot per object, by the same rule the editor caret uses to map slots back to
                    // model chars ([`inline_object_slot`]). U+FFFC is only the metric proxy; its size is 1.
                    other => {
                        if let Some((width, height)) = inline_object_slot(other) {
                            chars.push(('\u{FFFC}', 1));
                            run_sizes.push(size);
                            right_edge = None;
                            advs.push(width);
                            object_heights.push(height);
                        }
                    }
                }
            }
        }

        ParagraphSlots {
            chars,
            advs,
            object_heights,
            run_sizes,
            right_edge,
        }
    }

    /// #667: Hancom right-aligns the last glyph box. Trailing ASCII blanks and
    /// the last negative gap affect cursor advances, but do not move that box.
    /// Keep every slot for breaking, height, hit testing and editing. An all-blank
    /// line, or a line before the paragraph tail, keeps its measured width.
    fn measure(&self, start: usize, end: usize) -> (f64, i32) {
        let (stop, tail) = self
            .right_edge
            .filter(|(i, _)| (start..end).contains(i))
            .unwrap_or((end, 0.0));
        let width = self.advs[start..stop].iter().sum::<f64>() + tail;
        let size = self.chars[start..end]
            .iter()
            .map(|&(_, sz)| sz)
            .max()
            .unwrap_or(1);
        (width, size.max(1))
    }
}

/// The greedy break over [`ParagraphSlots`] — the body of [`layout_paragraph_live`].
fn break_slots(
    p: &Paragraph,
    doc: &SemanticDoc,
    slots: &ParagraphSlots,
    line_width: f64,
    fonts: &dyn FontMetricsProvider,
) -> Vec<LineSeg> {
    let ParagraphSlots {
        chars,
        advs,
        object_heights,
        run_sizes,
        ..
    } = slots;
    let n = chars.len();
    let adv = |i: usize| advs[i];
    let para_shape = doc.para_shapes.get(p.para_shape);
    let percent_spacing = para_shape.is_some_and(|s| percent_ratio(s).is_some());
    // 라틴 `Hyphenation` 은 하이픈 삽입을 구현하지 않아 `KeepWord`(단어 단위)로 다룬다.
    let keep_latin = !matches!(
        para_shape.map(|s| s.break_latin),
        Some(LineBreakLatin::BreakWord)
    );
    let keep_non_latin = !matches!(
        para_shape.map(|s| s.break_non_latin),
        Some(LineBreakNonLatin::BreakWord)
    );

    if n == 0 {
        // An empty paragraph still occupies one line — height = the object's if it anchors one.
        // (Measured: Hancom gives blank lines this full leading-based height too — the layout-check
        // oracle drops 8→7 pages if we shrink it to the bare EM, so the leading is load-bearing for
        // pagination.)
        //
        // 이슈 074: 빈 줄의 EM 은 **그 문단의 글자 크기**다 — 1000(10pt) 고정이 아니다. 한컴 실측
        // (benchmark1 page 2, 빈 문단): vpos 7665→8317 = 652 = 500(5pt) × 130%. 우리는 1000×130%
        // = 1300 을 잡아 빈 줄마다 두 배로 부풀렸고, 표가 많은 양식에서 누적돼 페이지가 밀렸다.
        let lh = fonts.line_height(empty_para_size(p, doc));
        let mut lines = vec![mk_line(0, lh, 0.0)];
        apply_source_line_metrics(p, &mut lines);
        return lines;
    }

    let mut lines = Vec::new();
    let mut start = 0usize;
    while start < n {
        let mut w = 0.0;
        let mut end = start;
        let mut last_space: Option<usize> = None; // index AFTER a break space following non-space text
        let mut has_non_space = false;
        let mut forced = false; // hit a '\n' (HWP forced line break within the paragraph)
        let mut hung_from: Option<usize> = None; // start index of break space(s) hung past line_width
        while end < n {
            // A '\n' is a hard line break (강제 줄나눔, shift+enter): end the line BEFORE it and
            // consume it (it draws nothing). Without this the breaker flows "라벨\n(Problem)" as one
            // run and wraps by width, producing the wrong line split.
            if chars[end].0 == '\n' {
                forced = true;
                break;
            }
            let a = adv(end);
            if w + a > line_width && end > start {
                // 줄 끝 공백 매달기 (#610): 공백이 줄 폭을 넘기는 자리에 오면 그 공백 때문에
                // 앞 낱말을 일찍 끊거나 다음 줄 맨 앞에 공백을 넘기지 않고 줄 끝에 매단다.
                if is_break_space(chars[end].0) {
                    hung_from = Some(end);
                    while end < n && is_break_space(chars[end].0) {
                        end += 1;
                    }
                    if end < n && chars[end].0 == '\n' {
                        forced = true;
                    }
                    break;
                }
                break;
            }
            w += a;
            let ch = chars[end].0;
            end += 1;
            // A break opportunity follows an ASCII space, a 전각 공백 (U+3000, `<hp:fwSpace/>`) or a
            // 고정폭 빈칸 (U+2007, what HWP5's fixed-width space lifts to). 묶음 빈칸 (U+00A0,
            // `<hp:nbSpace/>`) is unbreakable and is excluded by `is_break_space` (issue #244).
            if is_break_space(ch) {
                // 선행 공백 뒤로는 물러나지 않는다(공백만 남은 빈 첫 줄 방지).
                if has_non_space {
                    last_space = Some(end);
                }
            } else {
                has_non_space = true;
            }
        }
        let at_space_boundary = end > start && is_break_space(chars[end - 1].0);
        // Forced break: the line is [start, end); the '\n' at `end` is consumed (skipped) below.
        let raw_end = if forced || end >= n || at_space_boundary {
            end
        } else {
            // 어절/단어 경계 보존 (#610):
            // - 둘 다 KeepWord(기본)면 공백/U+3000/U+2007 기준 토큰 단위(한글·라틴 혼합 어절 포함).
            // - 한쪽만 KeepWord면 넘친 글자가 전각(한글/CJK)인지에 따라 `keep_non_latin`/`keep_latin`을 따름.
            // - 한 어절/단어가 줄 하나보다 길어 물러날 공백이 없으면 글자 단위 폴백(한컴 기준 PDF
            //   HD-07·HP-01·HS-06 의 좁은 칸 단일 어절 줄바꿈 실측과 일치).
            let keep_at_edge = if is_full_width(chars[end].0) {
                keep_non_latin
            } else {
                keep_latin
            };
            if keep_at_edge {
                match last_space.filter(|&s| s > start) {
                    Some(s) => s,
                    None => end.max(start + 1),
                }
            } else {
                end.max(start + 1)
            }
        };
        // 금칙 (kinsoku): keep 줄머리 금칙 chars off the next line's head (hang them up) and 줄꼬리 금칙
        // chars off this line's tail (push them down). Width-driven breaks only — a forced '\n'
        // boundary is explicit, so it is left exactly where the author put it.
        let line_end = if forced {
            raw_end
        } else {
            kinsoku_adjust(chars, start, raw_end, n)
        };
        // 줄 끝에 매단 공백은 `LineSeg.horz_size` 에서 뺀다: 매단 공백이 줄 폭을 넘겨
        // 가운데·오른쪽 정렬 여백(`slack`)이나 기존 줄 폭 단언·그림 x 위치에 영향을 주지 않도록
        // 한다(금칙이 매단 공백 뒤 글자를 끌어올려 줄 끝이 이동한 경우는 그대로 포함).
        let horz_end = match hung_from {
            Some(hf) if line_end == end => hf,
            _ => line_end,
        };
        let (mut lw, measured_size) = slots.measure(start, line_end);
        if horz_end != line_end {
            lw = slots.measure(start, horz_end).0;
        }
        // An empty line (a '\n' at the line start → blank line) has no glyph to size from; use the
        // break char's own font size so the blank line gets a real height, not a collapsed sliver.
        let max_size = if line_end == start {
            chars.get(start).map(|c| c.1).unwrap_or(1000).max(1)
        } else {
            measured_size
        };
        // Line box height = the font's real leading for the tallest glyph (real shaper) or flat EM
        // (approximation), NOT the bare EM — so rows match the actual face's line height.
        let object_height = object_heights[start..line_end]
            .iter()
            .copied()
            .fold(0.0f64, f64::max);
        let text_height = fonts.line_height(max_size);
        let mut line = mk_line(start as u32, text_height.max(object_height), lw);
        // #556: an object sets this line's height — percent spacing adds (ratio − 1) × the font size
        // of the line's runs (Hangul's stored `spacing`), not (ratio − 1) × the object height.
        if percent_spacing && object_height > text_height {
            line.font_size = run_sizes[start..line_end]
                .iter()
                .copied()
                .max()
                .unwrap_or(1000)
                .max(1) as f64;
        }
        lines.push(line);
        // Consume the '\n' itself on a forced break so the next line starts after it (it draws
        // nothing — the place step skips '\n'). Otherwise advance to the computed break point.
        start = if forced && line_end < n {
            line_end + 1
        } else {
            line_end
        };
    }
    lines
}

/// #645 — the narrowest a stored cell line is drawn: a stored line that this engine measures wider than
/// its box is squeezed to the box, but never below this share of its width. A stored line that would
/// need more is not trusted (the stored lines then came from a different font or width) and the
/// paragraph lays out live.
///
/// Measured (87 HWPX files + 18 Hancom PDF pairs: 86 of 16,757 compared cell paragraphs where this engine
/// made more lines than Hangul stored, 80 of them plain text): the stored lines need 0.77 – 1.05 of their
/// measured width; the Hancom PDFs that can be read draw those paragraphs on Hangul's stored lines (a
/// narrow face this engine has no metrics for — the squeeze stands in for it).
pub const STORED_LINE_SQUEEZE_FLOOR: f64 = 0.75;

/// #645 — the share of the wrap width by which the width Hangul laid a stored line out in
/// (`horzpos + horzsize`) may differ from this engine's wrap width for the stored breaks to still describe
/// the paragraph. Hangul's width differs from ours by −7 % … +4 % in 90 % of 10,553 distinct stored cell paragraphs
/// (its cell inner width is not always ours) and by up to +17 % where it made fewer lines; a cache written
/// for a much wider or narrower box — or one with no width at all — is not trusted.
const STORED_LINE_WIDTH_SLACK: f64 = 0.20;

/// #645 — Hangul's stored line breaks for an unedited table-cell paragraph, when this engine's greedy break
/// (`live`) makes MORE lines than Hangul stored at the same wrap width. A cell's row then keeps the height
/// Hangul saved (a fixed-height `noAdjust="1"` row no longer grows past it, #613's floor) and the lines
/// break where Hangul broke them. `None` (lay out live) unless every check holds:
///
/// - the paragraph is clean and carries stored lines ([`Paragraph::stored_lines`] — plain text only,
///   so a stored `textpos` is a slot index); no object or tab slot, and a line starts after every forced break;
/// - the starts begin at 0, rise strictly and stay inside the text;
/// - every stored line was laid out at this wrap width (within [`STORED_LINE_WIDTH_SLACK`]) — a column
///   width edit or a file whose cache was written for another width falls back to live layout;
/// - no stored line needs squeezing below [`STORED_LINE_SQUEEZE_FLOOR`].
///
/// Only the «more lines» direction: where this engine makes FEWER lines than Hangul stored, it keeps its
/// own (growing those rows is not measured against Hangul PDFs yet).
fn stored_cell_lines(
    p: &Paragraph,
    doc: &SemanticDoc,
    slots: &ParagraphSlots,
    live: &[LineSeg],
    line_width: f64,
    fonts: &dyn FontMetricsProvider,
) -> Option<Vec<LineSeg>> {
    let stored = &p.stored_lines;
    if stored.is_empty() || p.dirty.is_dirty() {
        return None;
    }
    let chars = &slots.chars;
    let n = chars.len();
    if stored.len() >= live.len()
        || n == 0
        || chars.iter().any(|&(c, _)| matches!(c, '\u{FFFC}' | '\t'))
        || stored[0].text_pos != 0
        || !stored.windows(2).all(|w| w[0].text_pos < w[1].text_pos)
        || stored.last().is_some_and(|s| s.text_pos as usize >= n)
        || chars
            .iter()
            .enumerate()
            .any(|(i, &(c, _))| c == '\n' && !stored.iter().any(|s| s.text_pos as usize == i + 1))
    {
        return None;
    }
    let slack = line_width * STORED_LINE_WIDTH_SLACK;
    if stored.iter().any(|s| {
        s.horz_size <= 0 || (s.horz_pos as f64 + s.horz_size as f64 - line_width).abs() > slack
    }) {
        return None;
    }
    // The box each line is drawn in — the placer's `avail` (`place::stored_line_fit`): a positive
    // first-line indent narrows line 0.
    let ps = doc.para_shapes.get(p.para_shape);
    let left = ps.map(|s| s.left_margin).unwrap_or(0).max(0) as f64;
    let first_extra = (ps.map(|s| s.indent).unwrap_or(0) as f64)
        .max(-left)
        .max(0.0);
    let mut lines = Vec::with_capacity(stored.len());
    for (i, s) in stored.iter().enumerate() {
        let start = s.text_pos as usize;
        let end = stored.get(i + 1).map_or(n, |next| next.text_pos as usize);
        let avail = if i == 0 {
            line_width - first_extra
        } else {
            line_width
        };
        let (full, size) = slots.measure(start, end);
        // Trailing break spaces hang past the box (the greedy rule), so they do not widen the line.
        let width = if full <= avail {
            full
        } else {
            let mut trim = end;
            while trim > start && (is_break_space(chars[trim - 1].0) || chars[trim - 1].0 == '\n') {
                trim -= 1;
            }
            slots.measure(start, trim).0
        };
        if width * STORED_LINE_SQUEEZE_FLOOR > avail {
            return None;
        }
        let mut line = mk_line(start as u32, fonts.line_height(size), width);
        line.from_stored = true;
        lines.push(line);
    }
    Some(lines)
}

/// Reuse Hancom's stored line-box metrics for an empty paragraph while it is structurally safe. This
/// helper is deliberately called only from the `n == 0` branch above: applying source line boxes to
/// normal text would turn stored layout into a second typesetter and break HWP→HWPX page-count parity.
/// Empty spacers have no glyph/char-shape evidence from which to reconstruct their authored height, so
/// the cache is both necessary and unambiguous there.
fn apply_source_line_metrics(p: &Paragraph, lines: &mut [LineSeg]) {
    if p.dirty.is_dirty()
        || p.source_line_metrics.is_empty()
        || p.source_line_metrics.len() != lines.len()
    {
        return;
    }
    for (line, source) in lines.iter_mut().zip(&p.source_line_metrics) {
        if source.height > 0 {
            line.vert_size = source.height as f64;
        }
        if source.text_height > 0 {
            line.text_height = source.text_height as f64;
        }
        if source.baseline > 0 {
            line.baseline = source.baseline as f64;
        }
    }
}

/// Run metrics shared by the line breaker, shaper and placed glyphs.
#[derive(Clone, Copy)]
struct GlyphSpacing {
    ratio: f64,
    spacing: f64,
}

impl GlyphSpacing {
    fn resolve(cs: Option<&CharShape>, script: ScriptClass) -> Self {
        let Some(cs) = cs else {
            return Self {
                ratio: 1.0,
                spacing: 0.0,
            };
        };
        let ratio = match *cs.ratio.get(script) {
            0 => 100,
            r => r.clamp(50, 200),
        };
        Self {
            ratio: f64::from(ratio) / 100.0,
            spacing: f64::from((*cs.spacing.get(script)).clamp(-50, 50)) / 100.0,
        }
    }

    fn compressed(self) -> bool {
        self.ratio < 1.0 && self.spacing < 0.0
    }

    fn advance(self, base: f64, em: f64) -> f64 {
        let width = base * self.ratio;
        // #667: use the narrowed width for EM-grid glyphs. The measured tight runs
        // span 0.552–0.7488 EM per Hangul syllable. For proportional glyphs (including
        // spaces), test the ratio and spacing of the glyph's own script slot. For milder
        // runs the substitute metrics plus proportional gaps overrun stored lines.
        const TIGHT_RUN_EM: f64 = 0.75;
        let tight = self.ratio * (1.0 + self.spacing) <= TIGHT_RUN_EM;
        let basis = if self.compressed() && (base == em || tight) {
            width
        } else {
            em
        };
        (width + self.spacing * basis).max(0.0)
    }
}

fn scaled_advance(
    ch: char,
    size: i32,
    cs: Option<&CharShape>,
    font: &FontKey,
    fonts: &dyn FontMetricsProvider,
) -> f64 {
    let base = fonts.advance_width(font, ch, size);
    GlyphSpacing::resolve(cs, script_slot(ch)).advance(base, f64::from(size))
}

/// Coarse Unicode → script slot for the per-script 장평/자간 and font settings.
pub(crate) fn script_slot(ch: char) -> ScriptClass {
    match ch as u32 {
        0x1100..=0x11FF | 0x3130..=0x318F | 0xA960..=0xA97F | 0xAC00..=0xD7A3 | 0xD7B0..=0xD7FF => {
            ScriptClass::Hangul
        }
        0x2E80..=0x2FDF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF => ScriptClass::Hanja,
        0x3040..=0x30FF => ScriptClass::Japanese,
        0x0000..=0x024F => ScriptClass::Latin,
        _ => ScriptClass::Other,
    }
}

/// Resolve one glyph to the same display family/style that the placer and PDF exporter use. An
/// explicitly registered document family wins (`substituted: false`); otherwise the deterministic
/// OFL substitute name (or empty string) is carried with `substituted: true` so metric lookup
/// knows the declared face is not host-registered.
pub(crate) fn resolved_font_key(
    cs: Option<&CharShape>,
    ch: char,
    fonts: &dyn FontMetricsProvider,
) -> FontKey {
    let Some(cs) = cs else { return plain_font() };
    let slot = script_slot(ch);
    let requested = cs
        .fonts
        .get(slot as usize)
        .and_then(|name| name.as_deref())
        .or(cs.font_family.as_deref())
        .map(str::trim)
        .filter(|name| !name.is_empty());
    let (family, substituted) = match requested {
        Some(name) if fonts.has_family(name) => (name.to_string(), false),
        Some(name) => {
            let panose = cs.font_panose.get(slot as usize).and_then(Option::as_ref);
            let family = hwp_model::font_class::substitute_family_with_panose(name, panose)
                .map(str::to_string)
                .unwrap_or_default();
            (family, true)
        }
        None => (String::new(), true),
    };
    FontKey {
        family,
        bold: cs.bold,
        italic: cs.italic,
        substituted,
    }
}

/// One line at `text_pos` with line `height` (HWPUNIT, already resolved via the metrics provider's
/// `line_height`), content `width` (vert_pos filled by the caller).
fn mk_line(text_pos: u32, height: f64, width: f64) -> LineSeg {
    let h = height.max(1.0);
    LineSeg {
        text_pos,
        vert_pos: 0.0,
        vert_size: h,
        text_height: h,
        baseline: h * BASELINE_RATIO,
        horz_pos: 0.0,
        horz_size: width,
        font_size: 0.0,
        from_stored: false,
    }
}

/// 글자 없는 문단의 줄 높이 기준 EM (HWPUNIT) — 그 문단이 **가지고 있는** 글자 모양의 크기를
/// 쓴다(빈 문단도 charPr 참조는 남는다). 런이 하나도 없으면 10pt(1000) 기본값.
///
/// 왜 필요한가(074): 빈 줄을 무조건 1000 으로 잡으면 5pt 짜리 간격 문단(정부 양식이 표 사이를
/// 벌릴 때 흔히 쓴다)이 2배로 부풀어, 표가 많은 문서에서 페이지가 통째로 밀린다.
fn empty_para_size(p: &Paragraph, doc: &SemanticDoc) -> i32 {
    p.runs
        .iter()
        .filter_map(|r| doc.char_shapes.get(r.char_shape))
        .map(|c| c.height)
        .find(|&h| h > 0)
        .unwrap_or(1000)
}

/// Line advance as a multiple of the glyph size, from the paragraph's percent line spacing
/// (default ≈ 160%). Fixed/min spacing types fall back to the default for now.
/// 아무것도 그리지 않는 줄은 쪽을 넘기지 못한다 (이슈 302).
///
/// 빈 문단의 줄은 **높이는 차지하지만 글리프가 없다**. 그 줄이 쪽 끝에서 안 들어간다고
/// 쪽을 넘기면, 뒤이어 강제개쪽이 오거나 문서가 끝나면서 **아무것도 그려지지 않은 쪽**이
/// 남는다. 한컴은 그 쪽을 만들지 않는다.
///
/// 실측(문서 78건): 빈 쪽 7건이 전부 이 모양이었다 — `줄 안 들어감` 으로 생긴 쪽에
/// 요소 0, 바로 다음 쪽은 `강제개쪽`. 문서 끝(04·어스샷)과 문서 중간(01 의 2쪽,
/// prism-moel 의 13쪽 중 2쪽) 양쪽에서 났다.
///
/// **판정을 한 곳에 두는 이유는 불변식 2 다.** `NaiveLayout` · `place_doc` · `block_pages`
/// 가 쪽수에 합의해야 하는데, 경로마다 "빈 줄"을 따로 정의하면 그 순간 갈린다.
/// 세 곳이 이 함수 하나를 부른다.
///
/// `horz_size` 를 쓰는 이유: `LineSeg` 가 들고 있는 값 중 **그려질 것의 유무**를 말하는
/// 유일한 값이다. 글리프가 없으면 0 이다. (높이 `vert_size` 는 빈 줄도 갖는다 — 그래서
/// 진단기의 `필요 1200` 은 빈 줄의 증거가 아니다. 12pt 줄이면 내용이 있어도 1200 이다.)
/// 「아무것도 그려지지 않은 쪽」에서는 **강제 개쪽이 무동작**이다 (이슈 307).
///
/// 원래 가드는 `brk[i] && vert > 0.0` 였고, 뜻은 이미 「쪽 맨 위면 넘기지 마라」 —
/// 즉 **백지 쪽을 만들지 마라**였다. 그런데 **빈 문단은 아무것도 안 그리면서 `vert` 만
/// 올린다.** 그래서 표 뒤에 빈 문단이 몇 개 오고 그다음이 강제 개쪽이면, 빈 문단만 놓인
/// 쪽이 통째로 남는다(실측: `bizinfo 별지1` 의 b332~b335 네 개가 26쪽을 백지로 만들었다).
///
/// 그래서 가드를 「그려진 것이 있나」로 바꾼다. **리셋을 안 해도 되는 형태**로 든다 —
/// 쪽마다 플래그를 껐다 켜면 초기화 지점을 하나라도 빠뜨렸을 때 조용히 틀리는데,
/// 「마지막으로 뭔가 그린 쪽 번호」는 **놓을 때만 쓰면 된다.**
///
/// 「그렸다」의 정의는 세 경로가 **똑같아야** 한다(불변식 2) — `horz_size > 0` 인 줄,
/// 또는 표의 행. 글리프 유무로 재면 갈린다(공백만 있는 줄은 폭이 있는데 글리프가 없다).
pub(crate) const NOTHING_DRAWN: usize = usize::MAX;

/// #537 — the width a body paragraph's lines break at: `avail_w` minus the paragraph's left and right
/// margins (≥ 1). One rule for every walk — NaiveLayout wrapped at the full body width while place_doc ·
/// block_pages took the margins off, so a margin paragraph had more lines in two walks than in the third
/// (k-water-rfp: 5 against 4) and the page starts drifted apart until a taller table turned the drift
/// into a different page count.
pub fn paragraph_wrap_width(
    p: &Paragraph,
    doc: &SemanticDoc,
    avail_w: f64,
    fonts: &dyn FontMetricsProvider,
) -> f64 {
    let ps = doc.para_shapes.get(p.para_shape);
    let left = ps.map(|s| s.left_margin).unwrap_or(0).max(0) as f64;
    let right = ps.map(|s| s.right_margin).unwrap_or(0).max(0) as f64;
    (avail_w - left - right - paragraph_head(p, doc, fonts).hang).max(1.0)
}

/// The room a paragraph's 글머리표 takes before its text. The mark is not text: no line slot, caret offset or
/// stored line counts it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ParagraphHead {
    /// From the start of the first line to its text: the mark and the gap after it. 0 = no mark.
    pub width: f64,
    /// What every line of the paragraph gives up (자동 내어쓰기): the same width, or 0.
    pub hang: f64,
    /// The mark itself, without the gap.
    pub mark: f64,
}

pub fn paragraph_head(
    p: &Paragraph,
    doc: &SemanticDoc,
    fonts: &dyn FontMetricsProvider,
) -> ParagraphHead {
    let Some((bullet, cs, size)) = paragraph_mark(p, doc) else {
        return ParagraphHead::default();
    };
    let advance: f64 = bullet
        .mark()
        .unwrap_or_default()
        .chars()
        .map(|ch| mark_advance(mark_glyph(ch), cs, size, fonts))
        .sum();
    let gap = if bullet.def.text_offset_percent {
        f64::from(size) * f64::from(bullet.def.text_offset) / 100.0
    } else {
        f64::from(bullet.def.text_offset)
    };
    let width = (advance + f64::from(bullet.def.width_adjust) + gap).max(0.0);
    ParagraphHead {
        width,
        hang: if bullet.def.auto_indent { width } else { 0.0 },
        mark: advance.min(width),
    }
}

/// The 글머리표 `p` shows, with the char shape and size it is drawn in: its own, else the paragraph's first.
pub(crate) fn paragraph_mark<'a>(
    p: &Paragraph,
    doc: &'a SemanticDoc,
) -> Option<(&'a ParaBullet, Option<&'a CharShape>, i32)> {
    let bullet = doc.para_shapes.get(p.para_shape)?.bullet.as_deref()?;
    bullet.mark()?;
    if p.is_table_anchor || p.not_a_line {
        return None;
    }
    let own = bullet
        .def
        .char_pr
        .and_then(|id| doc.header_pools.char.get(&u64::from(id)));
    let cs = own.or_else(|| {
        p.runs
            .first()
            .and_then(|r| doc.char_shapes.get(r.char_shape))
    });
    let size = cs.map(|c| c.height).filter(|h| *h > 0).unwrap_or(1000);
    Some((bullet, cs, size))
}

/// The width of one mark character. Hardly any text face has the ballot boxes ☐ ☑ ☒, so a provider answers for
/// them with whatever stands for a missing glyph; Hangul's own faces draw them 0.978 em wide (Hangul PDF).
pub(crate) fn mark_advance(
    ch: char,
    cs: Option<&CharShape>,
    size: i32,
    fonts: &dyn FontMetricsProvider,
) -> f64 {
    match ch {
        '\u{2610}'..='\u{2612}' => f64::from(size) * 0.978,
        _ => fonts.advance_width(&resolved_font_key(cs, ch, fonts), ch, size),
    }
}

/// The character a mark is drawn with. Hangul keeps the Wingdings marks of its 글머리표 list at U+F000 + code,
/// which no text face has.
pub(crate) fn mark_glyph(ch: char) -> char {
    match ch {
        '\u{F06C}' | '\u{F06D}' => '●',
        '\u{F06E}' => '■',
        '\u{F06F}'..='\u{F072}' => '□',
        '\u{F075}' => '◆',
        '\u{F076}' => '❖',
        '\u{F09F}' => '•',
        '\u{F09E}' | '\u{F0A0}' => '·',
        '\u{F0A1}'..='\u{F0A3}' => '○',
        '\u{F0A4}' => '◉',
        '\u{F0A5}' => '◎',
        '\u{F0A7}' => '▪',
        '\u{F0A8}' => '□',
        '\u{F0AB}' => '★',
        '\u{F0D8}' => '➢',
        '\u{F0E8}' => '➔',
        '\u{F0F0}' => '⇨',
        '\u{F0FC}' => '✔',
        '\u{F0FD}' => '☒',
        '\u{F0FE}' => '☑',
        _ => subst_glyph(ch),
    }
}

/// #541 — 쪽마다 감출 수 있는 빈 줄의 수. 한글이 저장한 줄(15건 · 2문서)에서 쪽마다 둘까지 겹쳐 남고 셋째는 다음 쪽으로
/// 갔다. 번들한 rhwp 조판도 같은 수를 쓴다.
pub(crate) const HIDDEN_EMPTY_LINES_PER_PAGE: u8 = 2;

/// #541 — 구역 설정 「빈 줄 감추기」(`PageSetup::hide_first_empty_line`). 켜진 구역에서 쪽 끝에 안 들어가는 빈 문단의
/// 줄은 다음 쪽으로 넘기지 않고 **그 쪽에 높이 0 으로 남긴다**(위 · 아래 간격도 더하지 않는다 — 한글의 저장 줄은 같은
/// 세로 위치에 겹친다). 쪽마다 [`HIDDEN_EMPTY_LINES_PER_PAGE`] 까지, 그다음 빈 줄은 지금처럼 넘긴다.
///
/// 판정은 이 한 곳이고 세 걸음(`NaiveLayout` · [`place_doc`] · [`block_pages`])이 같은 자리에서 부른다(LOCKSTEP).
/// 부르는 쪽은 「이 줄이 지금 쪽에 안 들어감」(`vert > 0` · `vert + 줄 높이 > 본문 높이`)일 때만 묻는다.
/// ⚠️ 단이 하나인 구역에서만 켠다(저장 줄 조사도 단 하나인 구역만 봤다). 공백만 있는 문단도 빈 문단이다(rhwp 와
/// 같은 판정 — 한글이 둘을 같게 다루는지는 저장 줄로 가르지 못했다).
#[derive(Clone, Debug)]
pub(crate) struct EmptyLineHider {
    on: bool,
    page: usize,
    hidden: u8,
}

impl EmptyLineHider {
    pub(crate) fn of(sec: &Section) -> Self {
        let single_column = sec.page.columns <= 1
            && !sec.blocks.iter().any(|b| {
                matches!(b, Block::Paragraph(p) if p.column_layout_before.is_some() || p.column_break_before)
            });
        EmptyLineHider {
            on: sec.page.hide_first_empty_line && single_column,
            page: usize::MAX,
            hidden: 0,
        }
    }

    /// A walk that never hides (captions, measuring passes).
    pub(crate) fn off() -> Self {
        EmptyLineHider {
            on: false,
            page: usize::MAX,
            hidden: 0,
        }
    }

    /// Whether the one line of `p` (it has `n_lines`) that does not fit on `page` stays there, hidden.
    pub(crate) fn hides(&mut self, page: usize, p: &Paragraph, n_lines: usize) -> bool {
        if !self.on || n_lines != 1 || !is_empty_paragraph(p) {
            return false;
        }
        if self.page != page {
            self.page = page;
            self.hidden = 0;
        }
        if self.hidden >= HIDDEN_EMPTY_LINES_PER_PAGE {
            return false;
        }
        self.hidden += 1;
        true
    }
}

/// #541 — 빈 문단: 글이 공백뿐이고 글 아닌 것(제어 · 개체 · 탭 등)이 없다. 공백 `trim` 은 rhwp 와 같고, 제어는
/// 더 엄격하다(rhwp 는 제어 문자를 지운 뒤 판정해 탭만 있는 문단도 빈 문단으로 본다 — 한글의 동작은 근거 없음). 표 · 개체를 품은 문단(`is_table_anchor`),
/// 쪽 번호 표지를 품은 문단, 쪽 나누기로 시작하는 문단은 글이 비어도 빈 문단이 아니다.
pub(crate) fn is_empty_paragraph(p: &Paragraph) -> bool {
    !p.is_table_anchor
        && !p.page_break_before
        && p.page_number_marks.is_empty()
        && p.runs.iter().all(|run| {
            run.content
                .iter()
                .all(|inline| matches!(inline, Inline::Text(text) if text.trim().is_empty()))
        })
}

pub(crate) fn line_forces_break(ls: &LineSeg, vert: f64, body_h: f64, next: AfterBlank) -> bool {
    // 그리는 줄은 언제나 끊는다 — 어딘가에는 그려져야 한다.
    if ls.horz_size > 0.0 {
        return true;
    }
    match next {
        // 이슈 314 — 마지막으로 그리는 블록 **뒤**의 빈 줄. 쪽을 만들어 봐야 그 쪽은 빈다.
        AfterBlank::Nothing => false,
        // 이슈 302 — 이미 넘친 쪽에 도착한 빈 줄만 흡수한다. 여유가 남은 쪽에서는 끊어야
        // 캐럿이 그 줄에 앉는다.
        AfterBlank::NewPage => vert < body_h,
        // The page it opens is not blank — the next block draws there, one line lower, as Hangul has it.
        AfterBlank::Ink => true,
    }
}

/// What follows a blank line that does not fit its page, before anything else is drawn — whether the page it would
/// open stays blank ([`line_forces_break`]).
///
/// Evidence, the stored lines of 312 HWPX files (one-column sections): of the empty paragraphs that come when the page
/// is already full and are not followed by a page break, 20 of 22 are the first line of the next page. (In sections that
/// hide empty lines all 22 stay — [`EmptyLineHider`] decides first.)
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum AfterBlank {
    /// Nothing more is drawn in the section (#314).
    Nothing,
    /// A forced page break — or not known: a blank line inside a paragraph that draws, a caption (#302).
    NewPage,
    /// A block that draws, on the page the line stands on.
    Ink,
}

impl AfterBlank {
    /// The line goes over only from right behind a table that ends above the page's end (`behind_table`,
    /// [`Self::is_behind`]): then what filled the page is the table's own margin and line spacing. Behind anything
    /// else — more empty lines, a table that runs to the end or past it — it is as likely this engine measuring
    /// something taller than Hangul did, and the page keeps the line as before.
    pub(crate) fn only(self, behind_table: bool) -> Self {
        match self {
            Self::Ink if !behind_table => Self::NewPage,
            next => next,
        }
    }

    /// Whether a table that ends at `bottom` ends above the end of its page. One shortened to the page's foot
    /// ([`page_end_last_row_height`]) ends exactly there, so it does not.
    pub(crate) fn is_behind(bottom: f64, body_h: f64) -> bool {
        bottom < body_h - 0.5
    }

    /// Per block of `sec`. `forced` = [`section_page_breaks`]. The three walks ask this one place (LOCKSTEP).
    pub(crate) fn of(sec: &Section, plan: &SectionFlowPlan, forced: &[bool]) -> Vec<Self> {
        // 이슈 314 — 이 뒤의 빈 줄은 쪽을 못 만든다.
        let last = section_last_drawing_block(sec).map(|block| plan.flow_pos(block));
        let mut out = vec![Self::NewPage; sec.blocks.len()];
        let mut next = Self::NewPage;
        for (pos, &i) in plan.order().iter().enumerate().rev() {
            let block = &sec.blocks[i];
            let draws = block_draws_something(block);
            if last.is_some_and(|last| pos > last) {
                out[i] = Self::Nothing;
            } else if !draws {
                out[i] = next;
            }
            // A table over the text takes no room in the flow, so it says nothing about the page.
            if forced[i] {
                next = Self::NewPage;
            } else if draws && !matches!(block, Block::Table(t) if table_floats_over_text(t)) {
                next = Self::Ink;
            }
        }
        out
    }
}

/// The line space a 글자처럼 취급 도형 takes: its box (`<hp:sz>`) plus its outer margins — `(advance,
/// height)` in HWPUNIT. Hangul stores the host line's `vertsize` as exactly this height (#542).
///
/// ⚠️ The outer-margin terms are NOT confirmed by a sample: every shape in the public corpus that
/// fixed the `vertsize` rule has outer margins of 0, so "+ margins" (and where `place_shape` offsets
/// the drawn box) is an assumption to check once a sample with non-zero `<hp:outMargin>` turns up.
pub(crate) fn shape_box(shape: &ShapeRef) -> (f64, f64) {
    let [left, right, top, bottom] = shape.out_margin.map(|m| m.max(0) as f64);
    (
        shape.width.max(0) as f64 + left + right,
        shape.height.max(0) as f64 + top + bottom,
    )
}

/// The flow slot an object inline takes in [`layout_paragraph`] — `Some((advance, height))` in HWPUNIT —
/// or `None` when it takes none. Text is not an object: it takes one slot per char. A picture, equation
/// or chart always takes a slot (zero-sized when it floats); a 도형 takes one only when it is 글자처럼
/// 취급 (#542 — a floating one is placed by PR-3, not on the line). `place::paragraph_atoms` builds the
/// same slots, and the editor caret uses this to tell a layout slot from a model char.
pub fn inline_object_slot(inline: &Inline) -> Option<(f64, f64)> {
    let tac_box = |treat_as_char: bool, width: i32, height: i32| {
        if treat_as_char {
            (width.max(0) as f64, height.max(0) as f64)
        } else {
            (0.0, 0.0)
        }
    };
    match inline {
        Inline::Image(image) => Some(tac_box(image.treat_as_char, image.width, image.height)),
        Inline::Equation(equation) => Some(tac_box(
            equation.treat_as_char,
            equation.width,
            equation.height,
        )),
        Inline::Chart(chart) => Some(tac_box(chart.treat_as_char, chart.width, chart.height)),
        // #542: a 글자처럼 취급 도형 is one inline atom of its line — its box (outer margins included)
        // sets the line height like a picture's, every kind alike (only a `rect` is drawn).
        Inline::Shape(shape) if shape.treat_as_char => Some(shape_box(shape)),
        _ => None,
    }
}

/// #544 — a table floating over the text: 글 앞으로 (`IN_FRONT_OF_TEXT`) or 글 뒤로 (`BEHIND_TEXT`), read
/// from [`Table::float_placement`] (the HWPX parser and the .hwp lift fill it alike). Hangul lays the
/// text out as if such a table were not there: it takes no flow height, and its host paragraph keeps
/// its ordinary line.
///
/// ⚠️ Thin evidence: the public and private corpora (86 HWPX · 40 .hwp) hold THREE such tables in TWO
/// documents, all 글 앞. The rule rests on one document with Hangul's stored lines — a 32,200-tall 글 앞
/// table's empty host line at 2,220 = 0 + 1,500 + 720 (the line before it), full body width — and one
/// document with only another program's PDF — its last text line where 73 paragraphs × 1,620 would put
/// it (118,260 vs. 118,534 measured, 0.23%), i.e. both tables take no flow and both hosts keep a line.
/// No 글 뒤 table exists in either corpus (0 samples): it is ASSUMED to lay out the same way.
pub fn table_floats_over_text(t: &Table) -> bool {
    t.float_placement
        .as_ref()
        .is_some_and(|f| matches!(f.text_wrap.as_str(), "IN_FRONT_OF_TEXT" | "BEHIND_TEXT"))
}

/// The paragraph block that hosts table block `index` of `sec`. The two block orders: the HWPX parser
/// emits `[표…, 호스트]` (the host's source span holds the table's — the rule of
/// [`hoist_to_owned_table`]), the .hwp lift `[호스트, 표…]` (no source spans). `None` when neither
/// holds (a table an op inserted, say).
fn table_host(sec: &Section, index: usize) -> Option<usize> {
    let Some(Block::Table(t)) = sec.blocks.get(index) else {
        return None;
    };
    match t.src_span {
        Some((start, end)) => {
            let (offset, host) =
                sec.blocks[index + 1..]
                    .iter()
                    .enumerate()
                    .find_map(|(k, b)| match b {
                        Block::Paragraph(p) => Some((k, p)),
                        Block::Table(_) => None,
                    })?;
            let span = host.source.as_ref()?.span;
            (span.0 <= start && end <= span.1).then_some(index + 1 + offset)
        }
        None => {
            let (at, host) =
                sec.blocks[..index]
                    .iter()
                    .enumerate()
                    .rev()
                    .find_map(|(k, b)| match b {
                        Block::Paragraph(p) => Some((k, p)),
                        Block::Table(_) => None,
                    })?;
            host.source.is_none().then_some(at)
        }
    }
}

/// Where a section's 글 앞 · 글 뒤 tables ([`table_floats_over_text`]) go (#544) — computed once per
/// section and shared by every pagination walk (`NaiveLayout`, `place_doc`, `block_pages` and their
/// column twins), like [`section_page_breaks`], so they stay in LOCKSTEP. A section without such a
/// table answers exactly as before (no table floats, every pure table anchor reserves no line).
#[derive(Clone, Debug, Default)]
pub(crate) struct SectionFloatTables {
    /// Per block: a floating table → the host paragraph that draws it (its anchor). `None` for a table
    /// in the flow, and for a floating one drawn where it stands (no host, or a host that reserves no
    /// line because it also holds a table in the flow).
    drawn_by: Vec<Option<usize>>,
    /// Per block: a pure table anchor all of whose tables float — it keeps its ordinary line.
    anchor_line: Vec<bool>,
}

impl SectionFloatTables {
    pub fn of(sec: &Section) -> Self {
        let floats = |b: &Block| matches!(b, Block::Table(t) if table_floats_over_text(t));
        if !sec.blocks.iter().any(floats) {
            return Self::default();
        }
        let n = sec.blocks.len();
        let host: Vec<Option<usize>> = (0..n).map(|i| table_host(sec, i)).collect();
        let mut anchor_line = vec![false; n];
        for (i, b) in sec.blocks.iter().enumerate() {
            let Block::Paragraph(p) = b else { continue };
            if !p.is_table_anchor {
                continue;
            }
            // ⚠️ 표본 없음 — 가정: 떠 있는 표와 흐름 표를 함께 품은 빈 호스트는 지금처럼 줄을 쓰지 않는다(흐름 표가
            // 그 자리를 차지한다). 코퍼스(HWPX 86 · .hwp 40)에 그런 호스트는 0개다.
            let mut owned = (0..n).filter(|&t| host[t] == Some(i)).peekable();
            anchor_line[i] = owned.peek().is_some() && owned.all(|t| floats(&sec.blocks[t]));
        }
        let drawn_by = (0..n)
            .map(|t| {
                let h = host[t].filter(|_| floats(&sec.blocks[t]))?;
                let Block::Paragraph(p) = &sec.blocks[h] else {
                    return None;
                };
                (!p.is_table_anchor || anchor_line[h]).then_some(h)
            })
            .collect();
        Self {
            drawn_by,
            anchor_line,
        }
    }

    /// Whether paragraph block `index` reserves no line: a pure table anchor (the table in the flow takes
    /// its room) — but not one whose tables all float.
    pub fn skips_line(&self, index: usize, p: &Paragraph) -> bool {
        p.is_table_anchor && !self.anchor_line.get(index).copied().unwrap_or(false)
    }

    /// The host paragraph that draws floating table block `index` at its anchor; `None` otherwise.
    pub fn drawn_by(&self, index: usize) -> Option<usize> {
        self.drawn_by.get(index).copied().flatten()
    }

    /// The floating table blocks paragraph block `index` draws, in block order.
    pub fn hosted_by(&self, index: usize) -> impl Iterator<Item = usize> + '_ {
        self.drawn_by
            .iter()
            .enumerate()
            .filter_map(move |(t, h)| (*h == Some(index)).then_some(t))
    }
}

/// Record that page `page` holds something drawn (issue 307's `last_drawn`): never moves it back to an
/// earlier page — a floating table drawn at its host's anchor may sit on a page before the cursor's.
pub(crate) fn mark_drawn(last_drawn: &mut usize, page: usize) {
    if *last_drawn == NOTHING_DRAWN || page > *last_drawn {
        *last_drawn = page;
    }
}

/// The flow band of a paragraph's floating 「자리 차지」 도형 (#542 PR-3), in HWPUNIT from the paragraph's
/// top. See [`floating_flow_band`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FloatBand {
    /// The smallest vertical offset (`<hp:pos vertOffset>`) — where the band starts.
    pub top: f64,
    /// The largest `offset + 바깥 위 + 높이 + 바깥 아래` — where the content after the band starts.
    pub bottom: f64,
    /// The largest `바깥 위 + 높이 + 바깥 아래` — the band without its offset (see [`FloatBandPlan::NextPage`]).
    pub height: f64,
}

/// The band a paragraph's floating 도형 take in the text flow (#542 PR-3), or `None` when none pushes it.
///
/// Only a shape that floats (`treatAsChar="0"`), is 「자리 차지」 (`textWrap="TOP_AND_BOTTOM"`) and is placed
/// relative to its paragraph (`vertRelTo="PARA"`) counts, whatever its kind (drawn or not, like a 글자처럼
/// 취급 도형's line slot). 글 앞 · 글 뒤 never move the flow, and 어울림 (`SQUARE`) narrows the lines beside it
/// instead (not handled). A paper- or page-relative 「자리 차지」 shape pushes the lines of OTHER paragraphs too
/// and is not handled yet either.
///
/// ⚠️ An ASSUMPTION for shapes, carried over from tables. Hangul's stored line layout (lineseg) has only
/// ONE paragraph-relative 「자리 차지」 shape in the public corpus, on a document's last paragraph, so its
/// push cannot be seen. The rule is the one Hangul's stored lineseg shows for floating TABLES with the
/// same placement: of 31 distinct such tables, 18 were checked line by line and all 18 agree (about 14 pin
/// the value; the rest only show the next paragraph on a new page), 1 runs over several pages (37 rows whose
/// per-row cell heights add up to 298,147 while its stored `sz` height is 31,502 — a table-only property, a
/// shape has no rows) and 12 were not checked (split across pages or on a last paragraph). The content after the paragraph starts at
/// `문단 위 + offset + 바깥 위 + 높이 + 바깥 아래` (e.g. 0 + 283 + 8,657 + 283 = 9,223; a 45 offset →
/// 20,953 + 45 + 20,277 = 41,275). How each line of the paragraph itself moves is [`float_band_plan`].
pub fn floating_flow_band(p: &Paragraph) -> Option<FloatBand> {
    let mut band: Option<FloatBand> = None;
    for inline in p.runs.iter().flat_map(|run| &run.content) {
        let Inline::Shape(shape) = inline else {
            continue;
        };
        if shape.treat_as_char || shape.text_wrap != "TOP_AND_BOTTOM" || shape.vert_rel_to != "PARA"
        {
            continue;
        }
        let [_, _, out_top, out_bottom] = shape.out_margin.map(|m| m.max(0) as f64);
        let height = out_top + shape.height.max(0) as f64 + out_bottom;
        let top = shape.vert_offset as f64;
        let next = FloatBand {
            top,
            bottom: top + height,
            height,
        };
        band = Some(match band {
            None => next,
            Some(b) => FloatBand {
                top: b.top.min(next.top),
                bottom: b.bottom.max(next.bottom),
                height: b.height.max(next.height),
            },
        });
    }
    band
}

/// How a paragraph with a [`FloatBand`] advances the flow — one plan that every pagination walk
/// (`NaiveLayout`, `place_doc`, `block_pages` and their column twins) and the editor caret follow, so the
/// page counts stay in LOCKSTEP.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FloatBandPlan {
    /// The band fits on this page. Line `shift_line` (and every line after it) moves down by `shift` — the
    /// first line holding text that the band overlaps goes below the band; an empty paragraph's line stays
    /// where it is (Hangul stores it there with width 0) and is absorbed by the band. After the lines, the
    /// flow is at least `end` below the paragraph's top (if the paragraph is still on its first page).
    Here {
        shift_line: Option<usize>,
        shift: f64,
        end: f64,
    },
    /// The band does not fit what is left of the page: the lines stay, the shape moves to the top of the
    /// next page (its offset dropped) and the flow there resumes `height` down. Stored-lineseg sample (a
    /// 위아래 table again): host line kept at 74,178, next paragraph at 19,994 = 141 + 19,712 + 141 on the
    /// next page. ⚠️ An assumption not confirmed by a stored sample for shapes — ONE table sample, assumed
    /// to hold for shapes (like the outer-margin assumption of `shape_box`). ⚠️ The plan is made before the
    /// lines are laid: if the host's own text lines then run over the page (a line overflow), the band still
    /// moves one page further after them — so a page holding only those lines comes before the shape. No
    /// sample shows what Hangul does there (an assumption on top of an assumption).
    NextPage { height: f64 },
}

impl FloatBandPlan {
    /// Whether line `index` of the paragraph is the one the band pushes down (the first text line it
    /// overlaps). Such a line may then not fit and move to the next page / column — the band and the
    /// paragraph's anchor stay where the band was placed.
    pub fn pushes_line(&self, index: usize) -> bool {
        matches!(self, Self::Here { shift_line: Some(at), .. } if *at == index)
    }
}

/// The [`FloatBandPlan`] for paragraph `p` laid out as `lines`, starting `vert` down a page (or column)
/// whose height is `avail_h`. `None` when the paragraph has no [`FloatBand`].
pub fn float_band_plan(
    p: &Paragraph,
    lines: &[LineSeg],
    ratio: f64,
    vert: f64,
    avail_h: f64,
) -> Option<FloatBandPlan> {
    let band = floating_flow_band(p)?;
    // Like a table kept whole: never at the top of a page, and never for a band no page can hold.
    if vert > 0.0 && vert + band.bottom > avail_h && band.height <= avail_h {
        return Some(FloatBandPlan::NextPage {
            height: band.height,
        });
    }
    // Any text, a lone space included (stored: a " " host line goes below the band; an empty one stays).
    let has_text = p
        .runs
        .iter()
        .flat_map(|run| &run.content)
        .any(|inline| matches!(inline, Inline::Text(t) if !t.is_empty()));
    let (mut shift_line, mut shift) = (None, 0.0);
    if has_text {
        let mut y = 0.0;
        for (i, line) in lines.iter().enumerate() {
            if y < band.bottom && y + line.vert_size > band.top {
                shift_line = Some(i);
                shift = band.bottom - y;
                break;
            }
            y += line_advance(line, ratio);
        }
    }
    Some(FloatBandPlan::Here {
        shift_line,
        shift,
        end: band.bottom,
    })
}

/// One line's vertical advance under its paragraph's line-spacing `ratio`. A text line scales its
/// height (its height is the font size); a line whose height an inline object sets adds only
/// (ratio − 1) × its font size, as Hangul stores it (#556 — a 148% line under a 29,196-tall picture
/// advances 29,916, not 43,210). See [`LineSeg::font_size`].
pub fn line_advance(line: &LineSeg, ratio: f64) -> f64 {
    if line.font_size > 0.0 {
        line.vert_size + (ratio - 1.0) * line.font_size
    } else {
        line.vert_size * ratio
    }
}

/// The leading [`line_advance`] adds below a line's box — what a paragraph's LAST line in a cell does
/// not take (the trailing-leading trim). Same rule, so a trimmed object line keeps its whole box.
pub(crate) fn line_leading(line: &LineSeg, ratio: f64) -> f64 {
    line_advance(line, ratio) - line.vert_size
}

/// The leading a paragraph's LAST line gives back in a cell (the trailing-leading trim, issue 020):
/// [`line_leading`], never negative — a line under 100% spacing keeps its shorter advance. An explicit
/// 0% paragraph (#557) is the exception: its lines all sit at one spot, and Hangul still stores the line
/// box (`vertsize`), so the trim hands the box back — in a cell it takes one line box, not nothing (a
/// one-paragraph cell's content was 0 and its text drew half a line low).
pub(crate) fn trailing_leading(last: &LineSeg, ratio: f64) -> f64 {
    let leading = line_leading(last, ratio);
    if ratio == 0.0 {
        leading
    } else {
        leading.max(0.0)
    }
}

/// A paragraph shape's percent line spacing as a ratio, when it has one: a set percent value, or an
/// explicit 0% (#557 — not "unset"). `None` = not percent spacing, or no value.
fn percent_ratio(s: &ParaShape) -> Option<f64> {
    if s.line_spacing_type != LineSpacingType::Percent {
        return None;
    }
    if s.line_spacing_value > 0 {
        Some(s.line_spacing_value as f64 / 100.0)
    } else if s.zero_line_spacing {
        Some(0.0)
    } else {
        None
    }
}

/// A paragraph's line-spacing ratio for [`line_advance`] — its percent spacing (an explicit 0% included, #557), else the default 160%.
/// Public so a caller that walks laid-out lines (caret geometry) advances them the way placement does.
pub fn line_spacing_ratio(p: &Paragraph, doc: &SemanticDoc) -> f64 {
    doc.para_shapes
        .get(p.para_shape)
        .and_then(percent_ratio)
        .unwrap_or(DEFAULT_LINESPACE)
}

/// Placeholder metrics provider (flat ~0.5em). Prefer [`ApproxFontMetrics`] (per-script).
#[derive(Default)]
pub struct NullFontMetrics;

impl FontMetricsProvider for NullFontMetrics {
    fn advance_width(&self, _font: &FontKey, _ch: char, size_hwpunit: i32) -> f64 {
        size_hwpunit as f64 * 0.5
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #350 guard — the font key depends only on (char shape, script slot), so a long single-run
    /// paragraph must resolve it once per slot, not once per glyph (0.0.6 did it per glyph: the
    /// family normalization + substitution scan made whole-document typesetting ~4× slower).
    #[test]
    fn font_key_resolves_once_per_script_slot_not_per_glyph() {
        use std::cell::Cell as Counter;
        struct Counting(Counter<usize>);
        impl FontMetricsProvider for Counting {
            fn advance_width(&self, _font: &FontKey, _ch: char, size: i32) -> f64 {
                size as f64
            }
            fn has_family(&self, _family: &str) -> bool {
                self.0.set(self.0.get() + 1);
                false
            }
        }
        let mut doc = SemanticDoc::default();
        doc.char_shapes.push(CharShape {
            font_family: Some("함초롬바탕".into()),
            ..Default::default()
        });
        doc.para_shapes.push(ParaShape::default());
        let p = Paragraph {
            runs: vec![Run {
                char_shape: 0,
                content: vec![Inline::Text("가나다라마바사아자차 abc".repeat(20))],
                ..Default::default()
            }],
            ..Default::default()
        };
        let fonts = Counting(Counter::new(0));
        let lines = layout_paragraph(&p, &doc, 20_000.0, &fonts);
        assert!(!lines.is_empty());
        // Hangul + Latin (the space shares Latin's slot) → at most 2 resolutions for 280 glyphs.
        assert!(fonts.0.get() <= 2, "resolved {} times", fonts.0.get());
    }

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

    /// #541 — 감출 수 있는 빈 문단: 글이 공백뿐이고 제어 · 개체가 없는 줄 하나짜리 문단. 쪽마다 둘까지, 켜진 단 하나
    /// 구역에서만.
    #[test]
    fn empty_line_hider_judges_only_empty_single_line_paragraphs() {
        let on_section = |columns: u8| {
            let mut sec = Section::default();
            sec.page.hide_first_empty_line = true;
            sec.page.columns = columns;
            sec
        };
        let empty = para("");
        assert!(is_empty_paragraph(&empty));
        assert!(is_empty_paragraph(&para(" \u{3000} ")), "공백만 있는 문단");
        assert!(!is_empty_paragraph(&para("글")));
        let anchor = Paragraph {
            is_table_anchor: true,
            ..para("")
        };
        assert!(!is_empty_paragraph(&anchor), "표 · 개체를 품은 문단");
        let marked = Paragraph {
            page_number_marks: vec![PageNumberMark::Hide],
            ..para("")
        };
        assert!(!is_empty_paragraph(&marked), "쪽 번호 표지를 품은 문단");
        let broken = Paragraph {
            page_break_before: true,
            ..para("")
        };
        assert!(!is_empty_paragraph(&broken), "쪽 나누기로 시작하는 문단");
        let bookmark = Paragraph {
            runs: vec![Run {
                content: vec![Inline::Bookmark("b".into())],
                ..Default::default()
            }],
            ..Default::default()
        };
        assert!(!is_empty_paragraph(&bookmark), "제어를 품은 문단");

        let mut hider = EmptyLineHider::of(&on_section(1));
        assert!(!hider.hides(0, &empty, 2), "줄이 둘인 문단은 감추지 않음");
        assert!(!hider.hides(0, &para("글"), 1));
        assert!(hider.hides(0, &empty, 1) && hider.hides(0, &empty, 1));
        assert!(!hider.hides(0, &empty, 1), "쪽마다 둘까지");
        assert!(hider.hides(1, &empty, 1), "다음 쪽에서 다시 센다");
        let mut off = EmptyLineHider::of(&Section::default());
        assert!(!off.hides(0, &empty, 1), "꺼진 구역");
        assert!(!EmptyLineHider::off().hides(0, &empty, 1));
        assert!(
            !EmptyLineHider::of(&on_section(2)).hides(0, &empty, 1),
            "다단 구역은 감추지 않음"
        );
    }

    #[test]
    fn full_width_classification() {
        assert!(is_full_width('가') && is_full_width('한') && is_full_width('漢'));
        assert!(!is_full_width('a') && !is_full_width('1') && !is_full_width(' '));
    }

    #[test]
    fn approx_metrics_per_script() {
        let m = ApproxFontMetrics;
        let f = plain_font();
        assert_eq!(m.advance_width(&f, '가', 1000), 1000.0); // full EM
        assert_eq!(m.advance_width(&f, 'a', 1000), 520.0); // measured table (0.520 EM)
        assert_eq!(m.advance_width(&f, ' ', 1000), 500.0); // space (0.500 EM)
    }

    #[test]
    fn advance_table_values() {
        assert_eq!(approx_advance_em(' '), 0.5);
        assert_eq!(approx_advance_em('\t'), 0.5);
        assert_eq!(approx_advance_em('.'), 0.22);
        assert_eq!(approx_advance_em(','), 0.217);
        assert_eq!(approx_advance_em('\u{00B7}'), 0.22); // 가운뎃점 ·
        assert_eq!(approx_advance_em('('), 0.304);
        assert_eq!(approx_advance_em(')'), 0.301);
        assert_eq!(approx_advance_em('0'), 0.55);
        assert_eq!(approx_advance_em('4'), 0.554);
        assert_eq!(approx_advance_em('7'), 0.544);
        assert_eq!(approx_advance_em('9'), 0.55);
        assert_eq!(approx_advance_em('가'), 1.0);
        assert_eq!(approx_advance_em('한'), 1.0);
        assert_eq!(approx_advance_em('漢'), 1.0);
        assert_eq!(approx_advance_em('\u{25CB}'), 1.0); // 전각 ○
        assert_eq!(approx_advance_em('\u{318D}'), 1.0); // 전각 ㆍ
        assert_eq!(approx_advance_em('\u{300C}'), 0.55); // 반각 꼴 「
        assert_eq!(approx_advance_em('\u{3010}'), 0.508); // 【 (한컴 실측 보충)
        assert_eq!(approx_advance_em('\u{3011}'), 0.508); // 】 (한컴 실측 보충)
        assert_eq!(approx_advance_em('\u{3000}'), 0.239); // 고정폭 빈칸(HWPX fwSpace) (한컴 실측 보충)
        assert_eq!(approx_advance_em('\u{2007}'), 0.239); // 고정폭 빈칸(.hwp) (한컴 실측 보충)

        // Bundled-font (NanumGothic-Regular) entries for sparse ASCII & punctuation.
        assert_eq!(approx_advance_em('b'), 0.606);
        assert_eq!(approx_advance_em('f'), 0.363);
        assert_eq!(approx_advance_em('W'), 1.029);
        assert_eq!(approx_advance_em('\u{201C}'), 0.35); // “
        assert_eq!(approx_advance_em('\u{201D}'), 0.35); // ”
        assert_eq!(approx_advance_em('\u{2026}'), 0.94); // …
        assert_eq!(approx_advance_em('\u{203B}'), 0.94); // ※

        // Missing from bundled font → class-default 0.5 EM.
        assert_eq!(approx_advance_em('\u{2015}'), 0.5); // ―

        // Table-absent non-full-width characters fall back to 0.5 EM.
        assert_eq!(approx_advance_em('\u{03B1}'), 0.5); // α
        assert_eq!(approx_advance_em('\u{20AC}'), 0.5); // €
    }

    #[test]
    fn resolved_font_key_tracks_substituted_status() {
        struct RegisteredOne(&'static str);
        impl FontMetricsProvider for RegisteredOne {
            fn advance_width(&self, _font: &FontKey, ch: char, size: i32) -> f64 {
                ApproxFontMetrics.advance_width(_font, ch, size)
            }
            fn has_family(&self, family: &str) -> bool {
                family == self.0
            }
        }

        assert!(FontKey::default().substituted);

        let reg = RegisteredOne("NanumGothic");
        assert!(resolved_font_key(None, '가', &reg).substituted);

        let unnamed = CharShape::default();
        assert!(resolved_font_key(Some(&unnamed), '가', &reg).substituted);

        let declared_registered = CharShape {
            font_family: Some("NanumGothic".into()),
            ..Default::default()
        };
        let key_real = resolved_font_key(Some(&declared_registered), '가', &reg);
        assert_eq!(key_real.family, "NanumGothic");
        assert!(!key_real.substituted);

        let declared_unregistered = CharShape {
            font_family: Some("함초롬바탕".into()),
            ..Default::default()
        };
        let key_sub = resolved_font_key(Some(&declared_unregistered), '가', &reg);
        assert_eq!(key_sub.family, "Nanum Myeongjo");
        assert!(key_sub.substituted);

        // No registered faces at all → substituted even if family is set.
        assert!(
            resolved_font_key(Some(&declared_registered), '가', &ApproxFontMetrics).substituted
        );
    }

    #[test]
    fn scaled_advance_applies_ratio_and_spacing_to_space_and_period() {
        let f = plain_font();
        let mut cs = CharShape::default();
        assert_eq!(
            scaled_advance(' ', 1000, Some(&cs), &f, &ApproxFontMetrics),
            500.0
        );
        assert_eq!(
            scaled_advance('.', 1000, Some(&cs), &f, &ApproxFontMetrics),
            220.0
        );

        cs.ratio = PerScript::uniform(150);
        cs.spacing = PerScript::uniform(-10);
        let space = scaled_advance(' ', 1000, Some(&cs), &f, &ApproxFontMetrics);
        let dot = scaled_advance('.', 1000, Some(&cs), &f, &ApproxFontMetrics);
        assert!((space - (500.0 * 1.5 - 100.0)).abs() < 1e-9, "got {space}");
        assert!((dot - (220.0 * 1.5 - 100.0)).abs() < 1e-9, "got {dot}");
    }

    #[test]
    fn right_aligned_trailing_break_preserves_last_glyph_box() {
        let mut doc = SemanticDoc::default();
        doc.para_shapes.push(ParaShape {
            align: HorizontalAlign::Right,
            ..Default::default()
        });
        doc.char_shapes.push(CharShape {
            height: 1500,
            ratio: PerScript::uniform(80),
            spacing: PerScript::uniform(-31),
            ..Default::default()
        });
        let width =
            |text| layout_paragraph(&para(text), &doc, 10_000.0, &ApproxFontMetrics)[0].horz_size;
        let expected = width("가나  ");
        assert_eq!(expected, 828.0 + 1200.0);
        assert_eq!(width("가나  \n"), expected);
    }

    #[test]
    fn negative_spacing_boundary_snapshot_for_proportional_slots() {
        // #667: snapshot the current engine. At 12,080 HU all five
        // pairs change line count. Revisit with measured intermediate spacing.
        let text = "2026년 12월 19일 전용면적 4~5 합계";
        let p = para(text);
        let font = plain_font();
        // ratio, spacing, advances [space, dot, zero, Hangul], unwrapped width, lines
        for (ratio, spacing, expected, width, count) in [
            (90, -16, [290.0, 38.0, 335.0, 756.0], 12073.1, 1),
            (90, -17, [373.5, 164.34, 410.85, 747.0], 13221.153, 2),
            (95, -21, [265.0, 0.0, 312.5, 750.5], 11658.55, 1),
            (95, -22, [370.5, 163.02, 407.55, 741.0], 13114.959, 2),
            (96, -21, [270.0, 1.2, 318.0, 758.4], 11816.64, 1),
            (96, -22, [374.4, 164.736, 411.84, 748.8], 13253.0112, 2),
            (100, -31, [190.0, 0.0, 240.0, 690.0], 9949.0, 1),
            (99, -31, [341.55, 150.282, 375.705, 683.1], 12090.1869, 2),
            (100, -25, [250.0, 0.0, 300.0, 750.0], 11449.0, 1),
            (99, -25, [371.25, 163.35, 408.375, 742.5], 13141.5075, 2),
        ] {
            let mut doc = SemanticDoc::default();
            doc.char_shapes.push(CharShape {
                height: 1000,
                ratio: PerScript::uniform(ratio),
                spacing: PerScript::uniform(spacing),
                ..Default::default()
            });
            let advance =
                |ch| scaled_advance(ch, 1000, doc.char_shapes.first(), &font, &ApproxFontMetrics);
            for (ch, want) in [' ', '.', '0', '가'].into_iter().zip(expected) {
                let actual = advance(ch);
                let single = layout_paragraph_live(
                    &para(&ch.to_string()),
                    &doc,
                    12_080.0,
                    &ApproxFontMetrics,
                );
                assert_eq!(single.len(), 1);
                assert_eq!(single[0].horz_size, actual);
                assert!(
                    (actual - want).abs() < 1e-6,
                    "{ratio}/{spacing} {ch:?}: {actual} vs {want}"
                );
            }
            let total = text.chars().map(advance).sum::<f64>();
            assert!(
                (total - width).abs() < 1e-6,
                "{ratio}/{spacing}: {total} vs {width}"
            );
            let lines = layout_paragraph_live(&p, &doc, 12_080.0, &ApproxFontMetrics);
            assert_eq!(lines.len(), count, "{ratio}/{spacing}");
            let measured = lines.iter().map(|l| l.horz_size).sum::<f64>();
            assert!(
                (measured - width).abs() < 1e-6,
                "{ratio}/{spacing}: {measured} vs {width}"
            );
        }
    }

    #[test]
    fn negative_spacing_distinguishes_em_grid_and_tight_proportional_slots() {
        let mut doc = SemanticDoc::default();
        let shape = |ratio, spacing| CharShape {
            height: 1200,
            ratio: PerScript::uniform(ratio),
            spacing: PerScript::uniform(spacing),
            ..Default::default()
        };
        doc.char_shapes.push(shape(95, -12));
        let p = para("가 나");
        let lines = layout_paragraph_live(&p, &doc, 2440.0, &ApproxFontMetrics);
        // 2 × (1200 × .95 × .88) + (600 × .95 - 144). Scaling the space
        // proportionally here would take 2508 HU and push the last syllable off.
        assert_eq!(lines.len(), 1);
        assert!((lines[0].horz_size - 2432.4).abs() < 1e-6);

        doc.char_shapes[0] = shape(96, -22);
        let lines = layout_paragraph_live(&p, &doc, 2250.0, &ApproxFontMetrics);
        assert_eq!(lines.len(), 1);
        assert!((lines[0].horz_size - 2246.4).abs() < 1e-6);
    }

    #[test]
    fn scaled_advance_never_goes_negative_with_tight_letter_spacing() {
        let f = plain_font();
        let cs = CharShape {
            ratio: PerScript::uniform(100),
            spacing: PerScript::uniform(-50),
            ..Default::default()
        };
        // U+3000 · U+2007 are 0.239 em: 239 − 500 would be −261 without the floor.
        for ch in ['\u{3000}', '\u{2007}'] {
            let adv = scaled_advance(ch, 1000, Some(&cs), &f, &ApproxFontMetrics);
            assert_eq!(adv, 0.0, "U+{:04X}", ch as u32);
        }
        // A wide glyph still shrinks by the spacing and keeps its positive width.
        let adv = scaled_advance('가', 1000, Some(&cs), &f, &ApproxFontMetrics);
        assert!((adv - 500.0).abs() < 1e-9);
    }

    #[test]
    fn hangul_breaks_to_expected_line_count() {
        let mut doc = SemanticDoc::default();
        doc.char_shapes.push(CharShape::default()); // index 0 default → size 1000
                                                    // 30 Hangul syllables at 1000 (1 EM each) → 30000 HWPUNIT of text.
        let p = para(&"가".repeat(30));
        // line width 10000 → 10 full-width glyphs/line → 3 lines.
        let lines = layout_paragraph(&p, &doc, 10000.0, &ApproxFontMetrics);
        assert_eq!(lines.len(), 3, "30 glyphs / 10 per line = 3 lines");
        assert_eq!(lines[0].text_pos, 0);
        assert_eq!(lines[1].text_pos, 10);
        assert_eq!(lines[2].text_pos, 20);
    }

    #[test]
    fn jangpyeong_ratio_compresses_advances_and_fits_more_per_line() {
        // 장평 (CharShape.ratio) scales the line-break advance: at 50% each full-width glyph advances
        // 500 (not 1000), so twice as many fit per line → fewer lines. Regression for the dense gov-doc
        // cell over-wrap (consent/자가진단 tables compress to ratio 90–98%). 자간 0 here isolates 장평.
        let mut doc = SemanticDoc::default();
        doc.char_shapes.push(CharShape {
            ratio: PerScript::uniform(50),
            ..Default::default()
        }); // 50% 장평
        let p = para(&"가".repeat(30));
        // width 10000: at 50% 장평, 20 glyphs/line → 2 lines (vs 3 lines at 100% — see hangul_breaks_*).
        let lines = layout_paragraph(&p, &doc, 10000.0, &ApproxFontMetrics);
        assert_eq!(
            lines.len(),
            2,
            "50% 장평 packs 20 glyphs/line → 2 lines (3 at full width)"
        );
        assert_eq!(lines[1].text_pos, 20);
    }

    #[test]
    fn newline_is_a_forced_line_break() {
        let mut doc = SemanticDoc::default();
        doc.char_shapes.push(CharShape::default());
        // "1. 문제 인식\n(Problem)" — the '\n' must split into exactly two lines regardless of width,
        // and must NOT be drawn (it's consumed). A wide line_width proves the break is forced, not
        // width-driven.
        let p = para("문제\n(Problem)");
        let lines = layout_paragraph(&p, &doc, 100000.0, &ApproxFontMetrics);
        assert_eq!(
            lines.len(),
            2,
            "'\\n' forces a second line even when everything fits one line"
        );
        assert_eq!(lines[0].text_pos, 0, "line 1 starts at the beginning");
        // chars: 문(0) 제(1) \n(2) ((3)... → line 2 starts AFTER the '\n', at index 3.
        assert_eq!(
            lines[1].text_pos, 3,
            "line 2 starts after the consumed '\\n'"
        );
    }

    #[test]
    fn kinsoku_char_sets_match_rhwp() {
        // 줄머리 금칙 (may NOT begin a line) — sampled from the rhwp set.
        assert!(is_line_start_forbidden(')'));
        assert!(is_line_start_forbidden('.'));
        assert!(is_line_start_forbidden(','));
        assert!(is_line_start_forbidden('!'));
        assert!(is_line_start_forbidden('%'));
        assert!(is_line_start_forbidden('\u{3002}')); // 。
        assert!(is_line_start_forbidden('\u{FF09}')); // ）
        assert!(!is_line_start_forbidden('가'));
        assert!(!is_line_start_forbidden('A'));
        // '(' is a TAIL rule, not a head rule.
        assert!(!is_line_start_forbidden('('));
        // 줄꼬리 금칙 (may NOT end a line) — sampled from the rhwp set.
        assert!(is_line_end_forbidden('('));
        assert!(is_line_end_forbidden('['));
        assert!(is_line_end_forbidden('$'));
        assert!(is_line_end_forbidden('\u{20A9}')); // ₩
        assert!(is_line_end_forbidden('\u{300C}')); // 「
        assert!(is_line_end_forbidden('\u{FF08}')); // （
        assert!(!is_line_end_forbidden('가'));
        assert!(!is_line_end_forbidden(')')); // closing bracket is a HEAD rule, not a tail rule
    }

    #[test]
    fn kinsoku_is_a_noop_without_boundary_chars() {
        // Plain Hangul: neither the next line's head nor this line's tail is a 금칙 char → unchanged.
        let chars: Vec<(char, i32)> = "가나다라".chars().map(|c| (c, 1000)).collect();
        assert_eq!(kinsoku_adjust(&chars, 0, 2, chars.len()), 2);
        // A trailing break (no following line) is always left alone.
        assert_eq!(kinsoku_adjust(&chars, 0, 4, chars.len()), 4);
    }

    #[test]
    fn line_head_kinsoku_hangs_closing_paren_up() {
        let mut doc = SemanticDoc::default();
        // size 1000 → 1 EM per full-width glyph. 가나다 fills width 3000; the greedy break would put
        // the fullwidth ） (U+FF09) at the head of the next line — 줄머리 금칙 hangs it UP with its word.
        doc.char_shapes.push(CharShape::default());
        let p = para("가나다）라");
        let lines = layout_paragraph(&p, &doc, 3000.0, &ApproxFontMetrics);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].text_pos, 0);
        // Without 금칙 the break is at index 3 (next line "）라"); 금칙 pulls ） up → line 2 starts at 라.
        assert_eq!(lines[1].text_pos, 4);
    }

    #[test]
    fn line_tail_kinsoku_pushes_opening_paren_down() {
        let mut doc = SemanticDoc::default();
        doc.char_shapes.push(CharShape::default());
        // 가나（ fills width 3000; the greedy break would leave the fullwidth 여는 괄호 （ (U+FF08) at
        // the tail of this line. 줄꼬리 금칙 pushes it DOWN so it leads the next line.
        let p = para("가나（다라");
        let lines = layout_paragraph(&p, &doc, 3000.0, &ApproxFontMetrics);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].text_pos, 0);
        // Without 금칙 line 1 = "가나（"; 금칙 pushes （ down → line 2 starts at index 2 (the （).
        assert_eq!(lines[1].text_pos, 2);
    }

    #[test]
    fn missing_glyph_dot_variants_map_to_middle_dot() {
        // NanumGothic lacks U+2024 (one-dot leader) / U+30FB (katakana middle dot); they're used as
        // separators ("제품·서비스") in gov forms. subst_glyph maps them to U+00B7 so they render.
        assert_eq!(subst_glyph('\u{2024}'), '·');
        assert_eq!(subst_glyph('\u{30FB}'), '·');
        assert_eq!(
            subst_glyph('·'),
            '·',
            "an already-present middle dot is unchanged"
        );
        assert_eq!(subst_glyph('가'), '가', "ordinary glyphs pass through");
        // 이슈 245: 한컴 심볼 PUA 는 평면 15 라 옛한글의 BMP 게이트에 안 걸렸다. 함초롬이 없으면
        // 어느 폰트도 못 그려 PDF 가 조용히 버린다 — 표준 문자로 바꿔야 남는다.
        assert_eq!(subst_glyph('\u{F02B1}'), '\u{2460}', "① 섹션 번호");
        assert_eq!(
            subst_glyph('\u{F02EF}'),
            '\u{00B7}',
            "· 구분점 — 빠지면 제품·서비스가 제품 서비스가 된다"
        );
        assert_eq!(
            subst_glyph('\u{F0001}'),
            '\u{F0001}',
            "매핑 없는 평면15 PUA 는 그대로 통과(추측 금지)"
        );
    }

    #[test]
    fn latin_breaks_at_word_boundary() {
        let mut doc = SemanticDoc::default();
        doc.char_shapes.push(CharShape::default());
        // "aaaa bbbb cccc": table widths a 520 (measured) · b 606 (bundled-font) · c 475 (measured) · space 500 (per 1000).
        let p = para("aaaa bbbb cccc");
        // width 5800: "aaaa "(2580) + "bbbb "(2924) = 5504 fits; adding "cccc"(1900) passes 5800 → wrap.
        let lines = layout_paragraph(&p, &doc, 5800.0, &ApproxFontMetrics);
        assert_eq!(lines.len(), 2, "wraps at a space, not mid-word");
        assert_eq!(
            lines[1].text_pos, 10,
            "line 2 starts at 'cccc' (after 'aaaa bbbb ')"
        );
    }

    #[test]
    fn fixed_width_space_is_a_break_opportunity() {
        // Issue #244: a gov-form label cell reads "문제인식\u{2007}(Problem)" — HWP5's 고정폭 빈칸
        // lifts to U+2007. Without a break opportunity there the Latin gloss has no space to retreat
        // to and char-breaks mid-word ("(Pr"/"oblem)"); Hancom puts the whole gloss on its own line.
        let mut doc = SemanticDoc::default();
        doc.char_shapes.push(CharShape::default());
        // 문제인식 = 4 full-width (1000 each) + U+2007 (500) + "(Problem)" = 9 half-width (500 each).
        let p = para("문제인식\u{2007}(Problem)");
        // 6000 fits the label (4500) but not the whole line (9000) — and fits the gloss alone (4500).
        let lines = layout_paragraph(&p, &doc, 6000.0, &ApproxFontMetrics);
        assert_eq!(lines.len(), 2, "breaks at the 고정폭 빈칸, not mid-word");
        assert_eq!(
            lines[1].text_pos, 5,
            "line 2 starts at '(' — the Latin gloss stays whole"
        );
    }

    /// 묶음 빈칸 (U+00A0, `<hp:nbSpace/>`) is the one that must NOT break — it is the author saying
    /// "keep these together". Guards the #244 fix from being widened into every Unicode space.
    #[test]
    fn nbspace_is_not_a_break_opportunity() {
        let mut doc = SemanticDoc::default();
        doc.char_shapes.push(CharShape::default());
        let p = para("문제인식\u{00A0}(Problem)");
        let lines = layout_paragraph(&p, &doc, 6000.0, &ApproxFontMetrics);
        assert!(
            lines.len() < 2 || lines[1].text_pos != 5,
            "U+00A0 must not become a break opportunity"
        );
    }

    #[test]
    fn approx_line_height_is_bare_em() {
        // The DEFAULT provider keeps the flat-EM line height (no calibration) so the default build's
        // pagination is byte-for-byte what it was before the shaper's vmetrics path landed.
        let m = ApproxFontMetrics;
        assert_eq!(m.line_height(1000), 1000.0);
        assert_eq!(m.line_height(1200), 1200.0);
    }

    /// A metrics provider that reports a taller-than-EM line height (like a real Korean face),
    /// to verify `layout_paragraph` honors `line_height` for the line box.
    struct TallLines;
    impl FontMetricsProvider for TallLines {
        fn advance_width(&self, _f: &FontKey, ch: char, size: i32) -> f64 {
            ApproxFontMetrics.advance_width(_f, ch, size)
        }
        fn line_height(&self, size: i32) -> f64 {
            size.max(1) as f64 * 1.2 // 1.2 EM leading
        }
    }

    #[test]
    fn line_height_provider_drives_lineseg_height() {
        let mut doc = SemanticDoc::default();
        doc.char_shapes.push(CharShape::default()); // size 1000
        let p = para("가나다");
        let flat = layout_paragraph(&p, &doc, 10000.0, &ApproxFontMetrics);
        let tall = layout_paragraph(&p, &doc, 10000.0, &TallLines);
        assert_eq!(flat.len(), 1);
        assert_eq!(tall.len(), 1);
        assert!(
            (flat[0].vert_size - 1000.0).abs() < 1.0,
            "flat = 1 EM, got {}",
            flat[0].vert_size
        );
        assert!(
            (tall[0].vert_size - 1200.0).abs() < 1.0,
            "tall = 1.2 EM, got {}",
            tall[0].vert_size
        );
        // Line breaking (advances) is identical — only the box height changed.
        assert_eq!(flat[0].text_pos, tall[0].text_pos);
    }

    #[test]
    fn table_height_sums_row_content() {
        let mut doc = SemanticDoc::default();
        doc.char_shapes.push(CharShape::default()); // size 1000
                                                    // 3-row × 1-col table, one short line per cell. A SINGLE-line cell has no inter-line gap, so
                                                    // Hancom reserves just the bare EM + CELL_PAD — the line-spacing leading is NOT applied to a
                                                    // lone/last line (issue 020: `cell_paragraph_height` trims the trailing leading).
        let mut t = Table {
            rows: 3,
            cols: 1,
            ..Default::default()
        };
        for r in 0..3 {
            t.cells.push(Cell {
                row: r,
                col: 0,
                row_span: 1,
                col_span: 1,
                active: true,
                blocks: vec![Block::Paragraph(para("셀"))],
                ..Default::default()
            });
        }
        let h = table_height(&t, 40000.0, &doc, &ApproxFontMetrics);
        let per_row = 1000.0 + CELL_PAD; // one bare EM (no trailing leading) + vertical padding
        assert!(
            (h - 3.0 * per_row).abs() < 1.0,
            "3 rows × (EM+pad): got {h}"
        );
    }

    // ── 이슈 074 회귀 ────────────────────────────────────────────────────────────────────────
    // 세 갈래를 잠근다: ① 본문 상자(머리말/꼬리말/제본 여백) ② 병합 셀 행 높이 ③ 저장 행높이 바닥
    // ④ 빈 문단 EM. 넷 다 "쪽수를 조용히 줄이던" 과소 계산이었다.

    #[test]
    fn body_box_subtracts_header_footer_and_gutter() {
        // 한컴 규칙: 본문 위 = top + header, 아래 = bottom + footer, 왼쪽 = left + gutter
        // (rhwp `PageAreas::from_page_def_for_page` 와 동일). benchmark1 실측값으로 확인.
        let page = PageSetup {
            width: 59528,
            height: 84188,
            margin_left: 5669,
            margin_right: 5669,
            margin_top: 4251,
            margin_bottom: 2834,
            margin_header: 2834,
            margin_footer: 2834,
            margin_gutter: 0,
            landscape: false,
            columns: 1,
            hide_first_empty_line: false,
        };
        let (x, y, w, h) = body_box(&page);
        assert_eq!(
            (x, y),
            (5669.0, 7085.0),
            "본문 원점 = (left+gutter, top+header)"
        );
        assert_eq!(w, 48190.0);
        assert_eq!(h, 71435.0, "84188 − (4251+2834) − (2834+2834)");
        // 머리말/꼬리말이 0이면 예전(단순 위/아래 여백) 계산과 동일 — 기존 문서 회귀 없음.
        let plain = PageSetup {
            margin_header: 0,
            margin_footer: 0,
            ..page
        };
        assert_eq!(body_box(&plain).3, 77103.0);
        // 제본 여백은 왼쪽으로 들어간다.
        let bound = PageSetup {
            margin_gutter: 1000,
            ..page
        };
        assert_eq!((body_box(&bound).0, body_box(&bound).2), (6669.0, 47190.0));
    }

    #[test]
    fn display_paper_swaps_hwp5_landscape_portrait_box() {
        let mut page = PageSetup {
            width: 59528,
            height: 84188,
            landscape: true,
            ..Default::default()
        };
        assert_eq!(display_paper(&page), (84188, 59528));
        page.landscape = false;
        assert_eq!(display_paper(&page), (59528, 84188));
        // HWPX already stores display size — do not double-swap.
        page.width = 84188;
        page.height = 59528;
        page.landscape = true;
        assert_eq!(display_paper(&page), (84188, 59528));
    }

    /// 세로 병합 셀은 **덮는 행들의 합이 모자랄 때만** 부족분을 더한다 — 균등 분배 금지.
    #[test]
    fn row_span_cell_tops_up_instead_of_averaging() {
        let mut doc = SemanticDoc::default();
        doc.char_shapes.push(CharShape::default()); // 1000 EM
        let mut t = Table {
            rows: 2,
            cols: 2,
            ..Default::default()
        };
        // c0: 2행 병합, 저장 높이 20000(=한 줄 내용보다 훨씬 큼) → 두 행의 하한 총합만 만든다.
        t.cells.push(Cell {
            row: 0,
            col: 0,
            row_span: 2,
            col_span: 1,
            active: true,
            blocks: vec![Block::Paragraph(para("병합"))],
            ..Default::default()
        });
        // 각 행의 오른쪽 칸: 한 줄짜리.
        for r in 0..2 {
            t.cells.push(Cell {
                row: r,
                col: 1,
                row_span: 1,
                col_span: 1,
                active: true,
                blocks: vec![Block::Paragraph(para("한줄"))],
                ..Default::default()
            });
        }
        // 행 하한(저장 높이): r0 = 9000, r1 = 1500 (한컴이 실제로 이렇게 저장한다 — 균등하지 않다)
        t.row_heights = vec![9000, 1500];
        let rows = table_row_heights(&t, 40000.0, &doc, &ApproxFontMetrics);
        assert_eq!(
            (rows[0], rows[1]),
            (9000.0, 1500.0),
            "병합 셀이 짧은 행(1500)을 평균치로 부풀리면 안 된다 — 균등 분배 시 둘 다 5250이 된다"
        );
        // 병합 셀이 두 행 합보다 크면 그때만 마지막 행이 늘어난다.
        let mut tall = t.clone();
        tall.cells[0].blocks = vec![Block::Paragraph(para(&"가".repeat(60)))]; // 여러 줄
        let rows2 = table_row_heights(&tall, 40000.0, &doc, &ApproxFontMetrics);
        assert_eq!(rows2[0], 9000.0, "부족분은 마지막 덮는 행에만 더한다");
        assert!(rows2[1] > 1500.0, "합이 모자라면 마지막 행이 늘어난다");
    }

    /// `row_heights` 가 비어 있어도 `stored_row_heights`(자동 맞춤 표의 저장 높이)가 바닥이 된다.
    /// #196 은 이 바닥을 껐다가 HWPX 경로 쪽수를 20% 과소 계산했다(이슈 074).
    #[test]
    fn stored_row_heights_are_a_floor_when_row_heights_is_empty() {
        let mut doc = SemanticDoc::default();
        doc.char_shapes.push(CharShape::default());
        let mut t = Table {
            rows: 1,
            cols: 1,
            ..Default::default()
        };
        t.cells.push(Cell {
            row: 0,
            col: 0,
            row_span: 1,
            col_span: 1,
            active: true,
            blocks: vec![Block::Paragraph(para("짧음"))],
            ..Default::default()
        });
        let bare = table_height(&t, 40000.0, &doc, &ApproxFontMetrics);
        assert!(bare < 5000.0, "내용 기준 높이는 작다: {bare}");
        t.stored_row_heights = vec![9000];
        let floored = table_height(&t, 40000.0, &doc, &ApproxFontMetrics);
        assert_eq!(floored, 9000.0, "저장 행높이가 바닥으로 걸려야 한다");
        // 명시 row_heights 가 있으면 그쪽이 우선.
        t.row_heights = vec![12000];
        assert_eq!(table_height(&t, 40000.0, &doc, &ApproxFontMetrics), 12000.0);
    }

    /// #613 (이슈 080/247 갱신) — 한컴 PDF 실측으로 바닥값이 맞음(18쌍 · 798칸):
    /// 저장 줄 범위가 없고 행 높이를 편집하지 않은 `noAdjust="1"` 표는 선언 높이를 **바닥값**으로 써서
    /// 내용이 넘치면 행을 키운다.
    ///
    /// 정확값(내용이 커도 저장 높이를 지킴)은 다음 둘에만 남는다:
    /// ① 저장 줄 범위(`Cell::stored_line_extent`)가 있는 표(= `.hwp` — `Table::grow_fixed_rows` 가
    ///    한컴 저장 줄 기준 키우기를 담당)
    /// ② 사용자가 행 높이를 직접 편집한 표(`geometry_edited`, `SetTableRowHeights`).
    #[test]
    fn fixed_row_heights_clamp_instead_of_growing() {
        let mut doc = SemanticDoc::default();
        doc.char_shapes.push(CharShape::default());
        let mut t = Table {
            rows: 1,
            cols: 1,
            ..Default::default()
        };
        t.cells.push(Cell {
            row: 0,
            col: 0,
            row_span: 1,
            col_span: 1,
            active: true,
            // 저장 높이보다 확실히 큰 내용 — 바닥 의미면 행이 이만큼 커진다.
            blocks: vec![Block::Paragraph(para(&"가".repeat(200)))],
            ..Default::default()
        });
        t.row_heights = vec![1_324];

        // 바닥(auto-fit): 내용이 이기므로 저장 높이보다 커진다.
        let floored = table_height(&t, 40_000.0, &doc, &ApproxFontMetrics);
        assert!(
            floored > 1_324.0,
            "자동 맞춤 표는 내용만큼 커져야 한다: {floored}"
        );

        // #613: 저장 줄 범위가 없는 HWPX `noAdjust="1"` 표도 선언 높이가 바닥값이다.
        t.fixed_row_heights = true;
        assert_eq!(
            table_height(&t, 40_000.0, &doc, &ApproxFontMetrics),
            floored,
            "저장 줄 없는 noAdjust=1 은 한컴 PDF 실측대로 바닥값 — 내용만큼 행을 키운다"
        );

        // ① 저장 줄 범위가 있는 표(.hwp 꼴): 정확값을 유지한다(`grow_fixed_rows` 가 담당).
        let mut with_stored_lines = t.clone();
        with_stored_lines.cells[0].stored_line_extent = Some(700);
        assert_eq!(
            table_height(&with_stored_lines, 40_000.0, &doc, &ApproxFontMetrics),
            1_324.0,
            "저장 줄 범위가 있는 표는 이전과 같은 정확값 규칙"
        );

        // ② 사용자가 행 높이를 직접 편집한 표(`geometry_edited`): 사용자 지정 정확값을 유지한다.
        let mut user_edited = t;
        user_edited.geometry_edited = true;
        assert_eq!(
            table_height(&user_edited, 40_000.0, &doc, &ApproxFontMetrics),
            1_324.0,
            "행 높이 편집(geometry_edited) 표는 사용자 지정 정확값을 유지한다"
        );
    }

    /// #645 — 한컴이 저장한 칸 줄(`Paragraph::stored_lines`). 편집하지 않은 문단을 우리 줄바꿈이 **더 많은 줄**로 나눌 때만
    /// 저장 줄에서 끊는다(저장 줄의 폭이 우리 줄 폭과 같고, 누를 몫이 바닥값 안일 때).
    fn stored_at(starts: &[u32], width: i32) -> Vec<StoredLine> {
        starts
            .iter()
            .map(|&text_pos| StoredLine {
                text_pos,
                horz_pos: 0,
                horz_size: width,
                ..Default::default()
            })
            .collect()
    }

    #[test]
    fn stored_cell_lines_win_only_where_the_greedy_break_makes_more_lines() {
        let mut doc = SemanticDoc::default();
        doc.char_shapes.push(CharShape::default());
        let fonts = ApproxFontMetrics;
        let w = 7_300.0;
        let mut p = para(&"가".repeat(8));
        assert_eq!(
            layout_paragraph(&p, &doc, w, &fonts).len(),
            2,
            "전제: 우리 줄바꿈은 두 줄"
        );

        p.stored_lines = stored_at(&[0], 7_300);
        let lines = layout_paragraph(&p, &doc, w, &fonts);
        assert_eq!(lines.len(), 1, "저장 줄 한 줄을 믿는다");
        assert!(lines[0].from_stored);
        assert_eq!(lines[0].text_pos, 0);
        let live_one = layout_paragraph_live(&para("가"), &doc, w, &fonts)[0].horz_size;
        assert_eq!(
            lines[0].horz_size,
            8.0 * live_one,
            "폭은 우리 글자 폭 그대로(그릴 때 누른다)"
        );
        assert_eq!(
            lines[0].vert_size,
            layout_paragraph_live(&p, &doc, w, &fonts)[0].vert_size
        );
        assert_eq!(
            layout_paragraph_live(&p, &doc, w, &fonts).len(),
            2,
            "오라클은 우리 줄바꿈"
        );

        let live = |q: &Paragraph, width: f64| {
            let lines = layout_paragraph(q, &doc, width, &fonts);
            assert!(lines.iter().all(|l| !l.from_stored), "{lines:?}");
            lines.len()
        };
        // 편집한 문단 — 저장 줄은 무효.
        let mut dirty = p.clone();
        dirty.dirty.mark();
        assert_eq!(live(&dirty, w), 2);
        // 다른 폭에서 저장한 줄(20 % 넘게 다름) · 폭이 없는 줄은 믿지 않는다.
        let mut wide = p.clone();
        wide.stored_lines = stored_at(&[0], 9_000);
        assert_eq!(live(&wide, w), 2);
        let mut no_width = p.clone();
        no_width.stored_lines = stored_at(&[0], 0);
        assert_eq!(live(&no_width, w), 2);
        // 바닥값(0.75)보다 더 눌러야 하는 줄은 믿지 않는다: 8,000 × 0.75 = 6,000 > 5,800.
        let mut squeezed = p.clone();
        squeezed.stored_lines = stored_at(&[0], 5_800);
        assert_eq!(live(&squeezed, 5_800.0), 2);
        // 우리가 더 적게 나누는 쪽은 우리 줄바꿈 그대로.
        let mut fewer = p.clone();
        fewer.stored_lines = stored_at(&[0, 3, 6], 7_300);
        assert_eq!(live(&fewer, w), 2);
        // 시작이 0 이 아니거나 · 오르지 않거나 · 글 밖이면 믿지 않는다.
        for starts in [&[3_u32][..], &[0, 0][..], &[0, 8][..]] {
            let mut bad = para(&"가".repeat(12));
            bad.stored_lines = stored_at(starts, 7_300);
            assert!(
                layout_paragraph(&bad, &doc, w, &fonts)
                    .iter()
                    .all(|l| !l.from_stored),
                "{starts:?}"
            );
        }
        // 첫 줄 들여쓰기(양수)는 그 줄의 칸을 좁힌다 — 누를 몫을 그 칸으로 잰다(그리기와 같은 칸):
        // 7,300 − 1,500 = 5,800 < 8,000 × 0.75 = 6,000 이라 믿지 않는다.
        let mut indented_doc = doc.clone();
        indented_doc.para_shapes.push(ParaShape {
            indent: 1_500,
            ..Default::default()
        });
        let mut indented = p.clone();
        indented.para_shape = indented_doc.para_shapes.len() - 1;
        assert!(
            layout_paragraph(&indented, &indented_doc, w, &fonts)
                .iter()
                .all(|l| !l.from_stored),
            "첫 줄 들여쓰기로 바닥값 밑"
        );
        indented_doc.para_shapes.push(ParaShape::default());
        let mut flush = p.clone();
        flush.para_shape = indented_doc.para_shapes.len() - 1;
        assert!(
            layout_paragraph(&flush, &indented_doc, w, &fonts)[0].from_stored,
            "전제: 들여쓰기가 없으면 믿는다"
        );
        // 강제 줄바꿈은 그 뒤에서 저장 줄이 시작해야 믿는다 — 전각 빈칸은 여느 글자와 같다.
        let mut broken = para("가가가가　가가가가\n가가");
        assert_eq!(layout_paragraph(&broken, &doc, w, &fonts).len(), 3);
        broken.stored_lines = stored_at(&[0, 10], 7_300);
        let lines = layout_paragraph(&broken, &doc, w, &fonts);
        assert_eq!(
            lines.iter().map(|l| l.text_pos).collect::<Vec<_>>(),
            [0, 10]
        );
        assert!(lines.iter().all(|l| l.from_stored));
        broken.stored_lines = stored_at(&[0, 9], 7_300);
        assert_eq!(live(&broken, w), 3, "줄바꿈 글자에서 끊은 줄이 아니다");
        // 강제 줄바꿈 뒤에 저장 줄이 없거나 탭이 든 문단은 믿지 않는다.
        for text in ["가가가가\n가가가가", "가가가가\t가가가"] {
            let mut ctl = para(text);
            ctl.stored_lines = stored_at(&[0], 7_300);
            assert!(
                layout_paragraph(&ctl, &doc, w, &fonts)
                    .iter()
                    .all(|l| !l.from_stored),
                "{text:?}"
            );
        }
    }

    /// #645 — 고정 높이(`noAdjust="1"`) 행: 우리 줄바꿈이면 두 줄째가 가려져 바닥값으로 자라지만(#613), 한컴 저장 줄이
    /// 한 줄이면 선언 높이 그대로다 — 예약(`table_height`)과 행 높이가 같다.
    #[test]
    fn a_stored_single_line_keeps_a_declared_floor_row() {
        let mut doc = SemanticDoc::default();
        doc.char_shapes.push(CharShape::default());
        let mut t = Table {
            rows: 1,
            cols: 1,
            col_widths: vec![7_580],
            row_heights: vec![1_500],
            fixed_row_heights: true,
            ..Default::default()
        };
        t.cells.push(Cell {
            row: 0,
            col: 0,
            row_span: 1,
            col_span: 1,
            active: true,
            width: Some(7_580),
            padding: Some([140, 140, 140, 140]),
            blocks: vec![Block::Paragraph(para(&"가".repeat(8)))],
            ..Default::default()
        });
        let tw = table_cell_text_width(&t, 7_580.0, 0);
        assert_eq!(tw, 7_300.0, "전제: 칸 글 폭");
        let grown = table_height(&t, 7_580.0, &doc, &ApproxFontMetrics);
        assert!(grown > 1_500.0, "전제: 우리 줄바꿈이면 행이 자란다 {grown}");
        let Block::Paragraph(p) = &mut t.cells[0].blocks[0] else {
            unreachable!()
        };
        p.stored_lines = stored_at(&[0], 7_300);
        assert_eq!(table_height(&t, 7_580.0, &doc, &ApproxFontMetrics), 1_500.0);
    }

    /// 빈 문단의 줄 높이는 **그 문단의 글자 크기** × 줄간격 — 1000 고정이 아니다.
    #[test]
    fn empty_paragraph_uses_its_own_char_size() {
        let mut doc = SemanticDoc::default();
        doc.char_shapes.push(CharShape::default()); // 0: 1000
        doc.char_shapes.push(CharShape {
            height: 500,
            ..Default::default()
        }); // 1: 500 (5pt 간격 문단)
        let small = Paragraph {
            runs: vec![Run {
                char_shape: 1,
                content: Vec::new(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let lines = layout_paragraph(&small, &doc, 10000.0, &ApproxFontMetrics);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].vert_size, 500.0, "빈 줄 = 그 문단 글자 크기");
        // 런이 아예 없으면 10pt 기본값(예전 동작) 유지.
        let bare = Paragraph::default();
        assert_eq!(
            layout_paragraph(&bare, &doc, 10000.0, &ApproxFontMetrics)[0].vert_size,
            1000.0
        );
    }

    #[test]
    fn cell_paragraph_trims_only_the_trailing_leading() {
        // A cell paragraph reserves (n−1) inter-line gaps at `ratio` + the last line's BARE box, so a
        // 2-line cell = EM + EM×ratio (one gap), NOT 2×EM×ratio. Guards the issue-020 mechanism against
        // regressing back to the "leading on every line" over-reservation. Width forces exactly 2 lines.
        let mut doc = SemanticDoc::default();
        doc.char_shapes.push(CharShape::default()); // size 1000, full-width glyph advance = 1000
        let p = para("가나"); // two full-width glyphs
        let two_line_w = 1500.0; // one glyph per line (1000 fits, 2000 doesn't)
        let lines = layout_paragraph(&p, &doc, two_line_w, &ApproxFontMetrics);
        assert_eq!(lines.len(), 2, "width forces two lines");
        let h = cell_paragraph_height(&p, &doc, two_line_w, &ApproxFontMetrics);
        let ratio = DEFAULT_LINESPACE; // 1.6 (no explicit percent spacing)
        let want = 1000.0 * ratio + 1000.0; // one gap at ratio + last bare box
        assert!(
            (h - want).abs() < 1.0,
            "2-line cell = EM×ratio + EM ({want}); got {h}"
        );
        // Sanity: strictly less than the old "ratio on every line" reserve.
        assert!(
            h < 2.0 * 1000.0 * ratio,
            "trimmed height is below the untrimmed 2×EM×ratio"
        );
    }

    #[test]
    fn page_break_before_forces_a_new_page() {
        let mut doc = SemanticDoc::default();
        doc.char_shapes.push(CharShape::default());
        doc.para_shapes.push(ParaShape::default()); // index 0 = plain default
                                                    // ParaShape index 1 carries 쪽-나누기-앞에서.
        doc.para_shapes.push(ParaShape {
            page_break_before: true,
            ..Default::default()
        });
        let mut sec = Section::default();
        sec.blocks.push(Block::Paragraph(para("first")));
        let mut second = para("second");
        second.para_shape = 1;
        sec.blocks.push(Block::Paragraph(second));
        doc.sections.push(sec);
        let res = NaiveLayout.layout(&doc, &ApproxFontMetrics).unwrap();
        assert_eq!(
            res.pages.len(),
            2,
            "page-break-before splits two short paragraphs onto 2 pages"
        );
    }

    #[test]
    fn paginates_when_content_exceeds_body_height() {
        let mut doc = SemanticDoc::default();
        doc.char_shapes.push(CharShape::default());
        // A4 portrait body ≈ 84188 - 2*7200 = 69788; line advance ≈ 1000*1.6 = 1600 → ~43 lines/page.
        let mut sec = Section::default();
        for _ in 0..100 {
            sec.blocks.push(Block::Paragraph(para("한 줄")));
        }
        doc.sections.push(sec);
        let res = NaiveLayout.layout(&doc, &ApproxFontMetrics).unwrap();
        assert!(
            res.pages.len() >= 2,
            "100 lines must paginate: got {} pages",
            res.pages.len()
        );
        for pg in &res.pages {
            for ls in &pg.lines {
                assert!(
                    ls.vert_pos < pg.height,
                    "every line sits within its page body"
                );
            }
        }
    }

    /// Issue 062-follow (AI-generated charts): an inserted `Inline::Chart` reserves its FIXED box in
    /// BOTH `NaiveLayout` (the oracle, via `object_height`) and `place_doc` (via `paragraph_object`), so
    /// their page counts stay in LOCKSTEP — the same fixed-box discipline a lifted OOXML chart (062-7)
    /// gets. A tall chart sandwiched in body text must paginate identically in both engines, and the
    /// chart must actually land on the own-render surface as a `PlacedImage` carrying its SVG.
    #[test]
    fn inserted_chart_box_keeps_place_doc_and_naive_layout_in_lockstep() {
        let mut doc = SemanticDoc::default();
        doc.char_shapes.push(CharShape::default());
        doc.para_shapes.push(ParaShape::default());
        let mut sec = Section::default();
        for _ in 0..30 {
            sec.blocks.push(Block::Paragraph(para("한 줄")));
        }
        // A tall chart box (40000 HWPUNIT) — the SAME shape a generated chart produces (empty bin_ref +
        // precomputed SVG on the object channel).
        let mut chart_para = Paragraph::default();
        chart_para.runs.push(Run {
            char_shape: 0,
            content: vec![Inline::Chart(ChartRef {
                width: 30000,
                height: 40000,
                treat_as_char: true,
                rendered_svg: Some("<g class=\"hwp-gen-chart\"><rect/></g>".into()),
            })],
            ..Default::default()
        });
        sec.blocks.push(Block::Paragraph(chart_para));
        for _ in 0..30 {
            sec.blocks.push(Block::Paragraph(para("한 줄")));
        }
        doc.sections.push(sec);

        let oracle = NaiveLayout
            .layout(&doc, &ApproxFontMetrics)
            .unwrap()
            .pages
            .len();
        let placed = place_doc(&doc, &ApproxFontMetrics);
        assert_eq!(
            oracle,
            placed.pages.len(),
            "chart box reserved identically in NaiveLayout and place_doc (LOCKSTEP)"
        );
        assert!(
            oracle >= 2,
            "the tall chart forces pagination: {oracle} pages"
        );

        // The chart lands as a PlacedImage on the object channel (empty bin_ref) carrying its SVG.
        let chart_img = placed
            .pages
            .iter()
            .flat_map(|p| &p.images)
            .find(|im| {
                im.svg
                    .as_deref()
                    .map(|s| s.contains("hwp-gen-chart"))
                    .unwrap_or(false)
            })
            .expect("chart placed as a PlacedImage carrying its precomputed SVG");
        assert!(
            chart_img.bin_ref.is_empty(),
            "chart rides the empty-bin_ref object channel (like a 062 OOXML chart)"
        );
        assert!(
            (chart_img.h - 40000.0).abs() < 1.0,
            "the reserved box height is honored on the placed surface"
        );
    }

    #[test]
    fn mixed_inline_objects_wrap_in_source_order_with_per_line_height() {
        let mut doc = SemanticDoc::default();
        doc.char_shapes.push(CharShape::default());
        let equation = |script: &str, height| {
            Inline::Equation(EquationRef {
                script: script.into(),
                font: String::new(),
                base_unit: 1000,
                baseline: 0,
                color: Color::default(),
                width: 900,
                height,
                treat_as_char: true,
                version: String::new(),
                rendered_svg: None,
            })
        };
        let paragraph = Paragraph {
            runs: vec![Run {
                char_shape: 0,
                content: vec![
                    Inline::Text("A".into()),
                    equation("EqA", 1300),
                    Inline::Text("B".into()),
                    equation("EqB", 1800),
                    Inline::Text("C".into()),
                    Inline::Chart(ChartRef {
                        width: 900,
                        height: 1600,
                        treat_as_char: true,
                        rendered_svg: None,
                    }),
                ],
                ..Default::default()
            }],
            ..Default::default()
        };

        let lines = layout_paragraph(&paragraph, &doc, 2300.0, &ApproxFontMetrics);
        assert_eq!(
            lines.len(),
            3,
            "objects take width and wrap as ordered atoms"
        );
        assert_eq!(
            lines.iter().map(|line| line.text_pos).collect::<Vec<_>>(),
            [0, 3, 5]
        );
        assert_eq!(lines[0].vert_size, 1300.0);
        assert_eq!(lines[1].vert_size, 1800.0);
        assert_eq!(lines[2].vert_size, 1600.0);
    }

    #[test]
    fn floating_equation_keeps_anchor_without_affecting_line_metrics() {
        let mut doc = SemanticDoc::default();
        doc.char_shapes.push(CharShape::default());
        let paragraph = Paragraph {
            runs: vec![Run {
                char_shape: 0,
                content: vec![
                    Inline::Text("A".into()),
                    Inline::Equation(EquationRef {
                        script: "floating".into(),
                        font: String::new(),
                        base_unit: 1000,
                        baseline: 0,
                        color: Color::default(),
                        width: 5000,
                        height: 9000,
                        treat_as_char: false,
                        version: String::new(),
                        rendered_svg: None,
                    }),
                    Inline::Text("B".into()),
                ],
                ..Default::default()
            }],
            ..Default::default()
        };
        // "A" + "B" = measured 663 + 575 per 1000 = 1238 — width leaves room so the float adds nothing.
        let lines = layout_paragraph(&paragraph, &doc, 1400.0, &ApproxFontMetrics);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].horz_size, 1238.0);
        assert_eq!(lines[0].vert_size, 1000.0);
    }

    /// A doc with NO chart is byte-identical to before (the chart path is purely additive): the two
    /// engines agree on the same page count as they did pre-062-follow.
    #[test]
    fn no_chart_doc_pagination_is_unchanged() {
        let mut doc = SemanticDoc::default();
        doc.char_shapes.push(CharShape::default());
        let mut sec = Section::default();
        for _ in 0..100 {
            sec.blocks.push(Block::Paragraph(para("한 줄")));
        }
        doc.sections.push(sec);
        let oracle = NaiveLayout
            .layout(&doc, &ApproxFontMetrics)
            .unwrap()
            .pages
            .len();
        let placed = place_doc(&doc, &ApproxFontMetrics).pages.len();
        assert_eq!(oracle, placed, "no-chart doc stays in lockstep");
    }

    /// #556 — 한 문단: 글자 모양 0(크기 `font`) 런 하나에 글자처럼 취급 그림(높이 `object`) 하나, 줄 간격 종류
    /// · 값은 `kind` · `value`.
    fn object_line_doc(
        font: i32,
        object: i32,
        kind: LineSpacingType,
        value: i32,
    ) -> (SemanticDoc, Paragraph) {
        let mut doc = SemanticDoc::default();
        doc.char_shapes.push(CharShape {
            height: font,
            ..Default::default()
        });
        doc.para_shapes.push(ParaShape {
            line_spacing_type: kind,
            line_spacing_value: value,
            ..Default::default()
        });
        let p = Paragraph {
            runs: vec![Run {
                char_shape: 0,
                content: vec![
                    Inline::Text(String::new()),
                    Inline::Image(ImageRef {
                        bin_ref: "image1".into(),
                        width: 10_000,
                        height: object,
                        treat_as_char: true,
                        source_xml: None,
                    }),
                ],
                ..Default::default()
            }],
            ..Default::default()
        };
        (doc, p)
    }

    /// #556 — 퍼센트 줄 간격이 개체 줄의 높이 전체에 곱해지지 않는다. 대조값은 한글이 저장한 줄 배치
    /// (`lineseg vertsize` + `spacing`)다 — 공개 코퍼스 `hwpxlib_corpus/error/20250808/…재난안전…hwpx` 의
    /// 그림 줄 다섯: 간격 = (비율 − 1) × 그 런의 글자 크기(한글 반올림 ±2).
    #[test]
    fn a_percent_spaced_object_line_adds_spacing_from_the_font_size_not_the_object() {
        // (글자 크기, 그림 높이, 퍼센트, 한글 저장 간격)
        const STORED: [(i32, i32, i32, f64); 5] = [
            (1500, 29_196, 148, 720.0),
            (1200, 58_066, 220, 1_440.0),
            (1600, 13_606, 160, 960.0),
            (1100, 17_007, 150, 552.0),
            (1600, 13_606, 100, 0.0),
        ];
        for (font, object, pct, spacing) in STORED {
            let (doc, p) = object_line_doc(font, object, LineSpacingType::Percent, pct);
            let lines = layout_paragraph(&p, &doc, 40_000.0, &ApproxFontMetrics);
            assert_eq!(lines.len(), 1);
            assert_eq!(lines[0].vert_size, object as f64, "개체가 줄 높이를 정한다");
            let got = line_advance(&lines[0], line_spacing_ratio(&p, &doc));
            let want = object as f64 + spacing;
            assert!(
                (got - want).abs() <= 2.0,
                "{pct}% · 글자 {font} · 그림 {object}: {got} vs 한글 {want}"
            );
        }
    }

    /// #556 — 글 줄은 예전 그대로(줄 높이 × 비율), 퍼센트가 아닌 줄 간격의 개체 줄도 예전 그대로다.
    /// (공개 · 로컬 코퍼스 147문서에 퍼센트가 아닌 개체 줄 표본이 없어, 근거 없이 바꾸지 않는다.)
    #[test]
    fn text_lines_and_non_percent_object_lines_keep_the_old_advance() {
        let (mut doc, _) = object_line_doc(1500, 29_196, LineSpacingType::Percent, 148);
        let text = para("가나다");
        let lines = layout_paragraph(&text, &doc, 40_000.0, &ApproxFontMetrics);
        assert_eq!(lines[0].font_size, 0.0, "글 줄은 글자 크기가 곧 줄 높이");
        assert_eq!(line_advance(&lines[0], 1.48), lines[0].vert_size * 1.48);
        doc.para_shapes[0].line_spacing_type = LineSpacingType::Fixed;
        let (_, p) = object_line_doc(1500, 29_196, LineSpacingType::Fixed, 2_000);
        let lines = layout_paragraph(&p, &doc, 40_000.0, &ApproxFontMetrics);
        assert_eq!(lines[0].font_size, 0.0);
        let ratio = line_spacing_ratio(&p, &doc);
        assert_eq!(line_advance(&lines[0], ratio), lines[0].vert_size * ratio);
    }

    /// #556 — 칸 문단의 마지막 줄은 줄 간격 몫(leading)을 빼고 잰다(trailing-leading trim). 그 몫도 같은 규칙이라,
    /// 개체가 높이를 정한 마지막 줄은 개체 높이를 다 지킨다(예전 규칙의 몫 = 높이 × (비율 − 1)을 빼면 그림보다 작아진다).
    #[test]
    fn a_cell_paragraph_ending_in_an_object_line_keeps_the_whole_object() {
        let (doc, p) = object_line_doc(1500, 29_196, LineSpacingType::Percent, 148);
        let h = cell_paragraph_height(&p, &doc, 40_000.0, &ApproxFontMetrics);
        assert!(
            (h - 29_196.0).abs() < 1.0,
            "칸 문단 높이 {h} — 그림 29,196 그대로여야 한다"
        );
    }

    /// #557 — 표지가 있는 0% 문단은 줄 진행이 0 이다(한글 저장: 간격 = −줄 높이 → 다음 문단이 같은 자리 —
    /// 공개 코퍼스 `hwpxlib_corpus/error/20250808/…재난안전…hwpx` 의 출처 줄 · 빈 줄). 표지 없는 0 은 예전처럼
    /// 기본 160% 다.
    #[test]
    fn an_explicit_zero_percent_line_advances_nothing_and_an_unset_zero_keeps_the_default() {
        let mut doc = SemanticDoc::default();
        doc.char_shapes.push(CharShape {
            height: 1_200,
            ..Default::default()
        });
        doc.para_shapes.push(ParaShape {
            zero_line_spacing: true,
            ..Default::default()
        });
        doc.para_shapes.push(ParaShape::default());
        let mut p = para("자료제공 : 기관");
        let lines = layout_paragraph(&p, &doc, 40_000.0, &ApproxFontMetrics);
        assert_eq!(line_spacing_ratio(&p, &doc), 0.0);
        assert_eq!(
            line_advance(&lines[0], 0.0),
            0.0,
            "0% 줄은 자리를 차지하지 않는다"
        );
        // 칸 안에서는 줄 상자 하나를 차지한다 — 한글이 저장한 0% 칸 문단도 `vertsize` 그대로(공개 코퍼스
        // 재난안전의 칸 18개: vertpos 0 · vertsize 1800 · spacing −1800, 칸 하나에 문단 하나). 0 이면 글이
        // 칸 가운데보다 반 줄 아래에 그려졌다. 다른 문단이 뒤따르면(이어지는 행) 자리는 0 이다.
        let height = cell_paragraph_height(&p, &doc, 40_000.0, &ApproxFontMetrics);
        assert_eq!(height, lines[0].vert_size, "0% 칸 문단 = 줄 상자 하나");
        assert_eq!(
            height + trailing_leading(&lines[0], 0.0),
            0.0,
            "뒤따르는 문단이 있으면 같은 자리"
        );
        p.para_shape = 1;
        assert_eq!(
            line_spacing_ratio(&p, &doc),
            DEFAULT_LINESPACE,
            "표지 없는 0 은 값 없음"
        );
    }

    /// #647 — 칸의 마지막 문단 아래 간격은 칸 높이에 들지 않는다(한컴 양식 · 공공 문서 13칸 실측). 마지막이 아닌
    /// 문단의 아래 간격은 그대로 다음 문단과의 사이에 든다.
    #[test]
    fn a_cells_last_paragraph_space_after_is_not_part_of_the_cell_height() {
        let mut doc = SemanticDoc::default();
        doc.char_shapes.push(CharShape {
            height: 1_000,
            ..Default::default()
        });
        doc.para_shapes.push(ParaShape {
            space_after: 500,
            ..Default::default()
        });
        let blocks = vec![Block::Paragraph(para("가")), Block::Paragraph(para("나"))];
        let one = |b: &[Block]| cell_blocks_height(b, &doc, 40_000.0, &ApproxFontMetrics);
        let first = cell_block_advance(&blocks, 0, &doc, 40_000.0, &ApproxFontMetrics);
        let last = cell_block_advance(&blocks, 1, &doc, 40_000.0, &ApproxFontMetrics);
        let alone = one(&blocks[1..]);
        assert_eq!(last, alone, "마지막 문단 = 혼자일 때와 같은 높이");
        let bare = cell_paragraph_height(
            match &blocks[1] {
                Block::Paragraph(p) => p,
                _ => unreachable!(),
            },
            &doc,
            40_000.0,
            &ApproxFontMetrics,
        );
        assert_eq!(last, bare - 500.0, "마지막 문단의 아래 간격 500 은 빠진다");
        assert!(
            first > last,
            "앞 문단은 아래 간격 · 줄 간격을 다음 문단 사이에 둔다"
        );
    }

    /// #542 — 본문 문단 하나: 글자 모양 0(크기 `font`) 런에 글자 `text` 와 도형 `shapes`(종류 · 폭 · 높이),
    /// 퍼센트 줄 간격 `pct`. `tac` = 글자처럼 취급.
    fn shape_line_doc(
        font: i32,
        pct: i32,
        text: &str,
        shapes: &[(ShapeKind, i32, i32)],
        tac: bool,
    ) -> (SemanticDoc, Paragraph) {
        let mut doc = SemanticDoc::default();
        doc.char_shapes.push(CharShape {
            height: font,
            ..Default::default()
        });
        doc.para_shapes.push(ParaShape {
            line_spacing_type: LineSpacingType::Percent,
            line_spacing_value: pct,
            ..Default::default()
        });
        let mut content = vec![Inline::Text(text.into())];
        content.extend(shapes.iter().map(|(kind, width, height)| {
            Inline::Shape(ShapeRef {
                kind: kind.clone(),
                width: *width,
                height: *height,
                treat_as_char: tac,
                ..Default::default()
            })
        }));
        let p = Paragraph {
            runs: vec![Run {
                char_shape: 0,
                content,
                ..Default::default()
            }],
            ..Default::default()
        };
        (doc, p)
    }

    /// #542 PR-2 — 글자처럼 취급 도형의 호스트 줄: 높이는 도형 `sz` 높이, 진행은 그 높이 + (비율 − 1) × 글자 크기.
    /// 비교 값은 한글이 저장한 호스트 lineseg(`vertsize` · `spacing`) — 공개 코퍼스에서, 아래 값 표의 순서대로
    /// `hwpxlib_corpus/error/20250808/…재난안전…hwpx` 구역 0 의 b10 · b38 · b75 · b200, `error/20230728/test.hwpx`
    /// 구역 1 의 b392, 다시 재난안전 구역 0 의 b256(블록 번호는 구역의 최상위 `<hp:p>` 순서). 종류는 묶음 개체도
    /// 같다 — 자리는 모든 종류가 갖고, 그리기만 `rect` 다.
    #[test]
    fn a_tac_shape_sets_its_host_line_like_hangul_stores_it() {
        use ShapeKind::{Container, Rect};
        /// (글자 크기, 퍼센트, 글자, 도형들(종류 · 폭 · 높이), 저장 vertsize, 저장 spacing)
        type Stored = (i32, i32, &'static str, Vec<(ShapeKind, i32, i32)>, f64, f64);
        let stored: [Stored; 6] = [
            (1500, 150, "", vec![(Rect, 47_250, 6_663)], 6_663.0, 752.0),
            (1500, 190, "", vec![(Rect, 47_250, 9_720)], 9_720.0, 1_352.0),
            (
                1500,
                205,
                "",
                vec![(Container, 37_319, 4_218)],
                4_218.0,
                1_576.0,
            ),
            (
                1100,
                128,
                "",
                vec![(Container, 47_336, 21_570)],
                21_570.0,
                308.0,
            ),
            (
                1400,
                200,
                "",
                vec![(Rect, 50_472, 18_882)],
                18_882.0,
                1_400.0,
            ),
            (
                1500,
                90,
                "가나다라마바사아",
                vec![(Container, 17_623, 17_280), (Container, 17_573, 17_100)],
                17_280.0,
                -152.0,
            ),
        ];
        for (font, pct, text, shapes, vertsize, spacing) in stored {
            let (doc, p) = shape_line_doc(font, pct, text, &shapes, true);
            let lines = layout_paragraph(&p, &doc, 48_328.0, &ApproxFontMetrics);
            assert_eq!(lines.len(), 1, "{shapes:?}: 한 줄(저장 lineseg 1개)");
            assert_eq!(lines[0].vert_size, vertsize, "{shapes:?}: 줄 높이");
            let ratio = line_spacing_ratio(&p, &doc);
            let advance = line_advance(&lines[0], ratio);
            assert!(
                (advance - vertsize - spacing).abs() <= 3.0,
                "{shapes:?}: 진행 {advance} — 저장 {vertsize} + {spacing}"
            );
        }
    }

    /// #542 — 떠 있는 도형(`treatAsChar="0"`)은 줄에 자리를 갖지 않는다: 그것만 품은 문단은 빈 문단과, 글과
    /// 함께면 글만 있는 문단과 똑같이 놓인다(자리는 PR-3). 쪽도 살리지 않는다.
    #[test]
    fn a_floating_shape_takes_no_slot_and_keeps_no_page_alive() {
        let shape = [(ShapeKind::Rect, 20_000, 9_000)];
        for text in ["", "글"] {
            let (doc, floating) = shape_line_doc(1500, 160, text, &shape, false);
            let (_, bare) = shape_line_doc(1500, 160, text, &[], false);
            let a = layout_paragraph(&floating, &doc, 40_000.0, &ApproxFontMetrics);
            let b = layout_paragraph(&bare, &doc, 40_000.0, &ApproxFontMetrics);
            assert_eq!(a.len(), b.len());
            for (x, y) in a.iter().zip(&b) {
                assert_eq!(
                    (x.text_pos, x.vert_size, x.horz_size, x.font_size),
                    (y.text_pos, y.vert_size, y.horz_size, y.font_size)
                );
            }
        }
        let (_, floating) = shape_line_doc(1500, 160, "", &shape, false);
        let (_, placed) = shape_line_doc(1500, 160, "", &shape, true);
        assert!(!block_draws_something(&Block::Paragraph(floating)));
        assert!(block_draws_something(&Block::Paragraph(placed)));
    }

    fn doc_with_break(latin: LineBreakLatin, non_latin: LineBreakNonLatin) -> SemanticDoc {
        let mut doc = SemanticDoc::default();
        doc.char_shapes.push(CharShape::default());
        doc.para_shapes.push(ParaShape {
            break_latin: latin,
            break_non_latin: non_latin,
            ..Default::default()
        });
        doc
    }

    /// 【 】 는 한컴이 반각에 가깝게 그린다(실측 0.508 em). 전각(1 em)으로 재면 한컴이 한 줄에 담는 「【…】」 문단의
    /// 끝 어절이 다음 줄로 넘어가고, 그 한 줄만큼 아래 내용이 밀린다(#610 의 공백 0.5 em 와 겹쳐 드러남).
    #[test]
    fn lenticular_brackets_use_measured_half_em_so_a_hancom_full_line_stays_one_line() {
        // 【(508) + "가나다 라마바 사아자"(9 × 1000 + 2 × 500) + 】(508) = 11,016 — 전각으로 재면 12,000.
        let p = para("【가나다 라마바 사아자】");
        let doc = doc_with_break(LineBreakLatin::KeepWord, LineBreakNonLatin::KeepWord);
        let lines = layout_paragraph(&p, &doc, 11_500.0, &ApproxFontMetrics);
        assert_eq!(lines.len(), 1, "한 줄이어야 한다: {lines:?}");
        assert!(
            (lines[0].horz_size - 11_016.0).abs() < 1e-6,
            "줄 폭 = 괄호 둘 0.508 em: {}",
            lines[0].horz_size
        );
    }

    /// #610: 한글 KeepWord 는 줄 끝 어절을 통째로 다음 줄로 넘기고, BreakWord 는 이전처럼 글자 단위로 끊는다.
    #[test]
    fn hangul_keep_word_moves_whole_word_to_next_line_while_break_word_splits_char() {
        // "가나다라 "(4500) + "마바"(2000) = 6500; '사'(+1000)가 6500을 넘는다.
        let p = para("가나다라 마바사아");
        let keep_doc = doc_with_break(LineBreakLatin::KeepWord, LineBreakNonLatin::KeepWord);
        let keep_lines = layout_paragraph(&p, &keep_doc, 6500.0, &ApproxFontMetrics);
        assert_eq!(keep_lines.len(), 2);
        assert_eq!(
            keep_lines[1].text_pos, 5,
            "KeepWord: '마바사아' 어절 통째로 다음 줄"
        );

        let break_doc = doc_with_break(LineBreakLatin::KeepWord, LineBreakNonLatin::BreakWord);
        let break_lines = layout_paragraph(&p, &break_doc, 6500.0, &ApproxFontMetrics);
        assert_eq!(break_lines.len(), 2);
        assert_eq!(
            break_lines[1].text_pos, 7,
            "BreakWord: 기존처럼 '가나다라 마바' / '사아' 로 글자 단위 끊김"
        );
    }

    /// #610: KeepWord 에서 한 어절이 줄 폭보다 길어 물러날 공백이 없으면 글자 단위로 폴백한다.
    /// 선행 공백만 있는 줄(빈 첫 줄)을 만들지도 않는다.
    #[test]
    fn hangul_keep_word_long_word_falls_back_to_char_break() {
        let doc = doc_with_break(LineBreakLatin::KeepWord, LineBreakNonLatin::KeepWord);

        // 첫 어절 "가나 "(2500) 뒤 긴 어절 "다라마바사아자"(7000) → 1줄은 공백으로 물러나고,
        // 2줄은 물러날 공백이 없어 글자 단위로 끊는다(4글자씩).
        let p = para("가나 다라마바사아자");
        let lines = layout_paragraph(&p, &doc, 4000.0, &ApproxFontMetrics);
        assert_eq!(
            lines.iter().map(|l| l.text_pos).collect::<Vec<_>>(),
            vec![0, 3, 7]
        );

        // 공백 없는 단일 긴 어절: 바로 글자 단위 폴백.
        let single = para("가나다라마바사");
        let single_lines = layout_paragraph(&single, &doc, 4000.0, &ApproxFontMetrics);
        assert_eq!(
            single_lines.iter().map(|l| l.text_pos).collect::<Vec<_>>(),
            vec![0, 4]
        );

        // 선행 공백 2개(1000) + 긴 어절(6000) — 선행 공백 뒤로 물러나 빈 첫 줄을 만들면 안 된다.
        let leading = para("  가나다라마바");
        let leading_lines = layout_paragraph(&leading, &doc, 4000.0, &ApproxFontMetrics);
        assert_eq!(
            leading_lines.iter().map(|l| l.text_pos).collect::<Vec<_>>(),
            vec![0, 5]
        );
    }

    /// #610: 라틴 3종 — KeepWord 와 Hyphenation(미구현 폴백)은 단어 단위, BreakWord 는 글자 단위.
    #[test]
    fn latin_break_modes_keep_hyphenation_and_break_word() {
        // "aaaa bbbb "(5504) + "cc"(950) = 6454 <= 6500; 세 번째 'c'(6929)가 넘는다.
        let p = para("aaaa bbbb cccc");

        let keep = doc_with_break(LineBreakLatin::KeepWord, LineBreakNonLatin::KeepWord);
        let keep_lines = layout_paragraph(&p, &keep, 6500.0, &ApproxFontMetrics);
        assert_eq!(
            keep_lines.iter().map(|l| l.text_pos).collect::<Vec<_>>(),
            vec![0, 10]
        );

        let hyph = doc_with_break(LineBreakLatin::Hyphenation, LineBreakNonLatin::KeepWord);
        let hyph_lines = layout_paragraph(&p, &hyph, 6500.0, &ApproxFontMetrics);
        assert_eq!(
            hyph_lines.iter().map(|l| l.text_pos).collect::<Vec<_>>(),
            vec![0, 10],
            "Hyphenation 은 KeepWord 로 다룬다"
        );

        let brk = doc_with_break(LineBreakLatin::BreakWord, LineBreakNonLatin::KeepWord);
        let brk_lines = layout_paragraph(&p, &brk, 6500.0, &ApproxFontMetrics);
        assert_eq!(
            brk_lines.iter().map(|l| l.text_pos).collect::<Vec<_>>(),
            vec![0, 12],
            "BreakWord 는 라틴 낱말 중간에서도 글자 단위로 끊는다"
        );
    }

    /// #610: 줄 끝 공백 매달기 — 공백이 줄 폭을 넘기는 자리에 와도 앞 낱말을 일찍 다음 줄로 넘기거나
    /// 다음 줄 맨 앞에 공백을 남기지 않는다.
    #[test]
    fn trailing_space_hangs_without_wrapping_preceding_word_early() {
        let doc = doc_with_break(LineBreakLatin::KeepWord, LineBreakNonLatin::KeepWord);

        // "가나 "(2500) + "다라마"(3000) = 5500; 뒤 공백(500)이 5500을 넘긴다.
        let p = para("가나 다라마 바");
        let lines = layout_paragraph(&p, &doc, 5500.0, &ApproxFontMetrics);
        assert_eq!(
            lines.iter().map(|l| l.text_pos).collect::<Vec<_>>(),
            vec![0, 7],
            "매단 공백 뒤 '바'(index 7)에서 다음 줄이 시작해야 한다"
        );
        assert_eq!(
            lines[0].horz_size, 5500.0,
            "매단 공백은 LineSeg.horz_size 에 세지 않는다"
        );

        // 줄 끝 매단 공백 바로 뒤에 강제 줄바꿈(\n)이 오면 빈 줄을 끼워 넣지 않는다.
        let with_nl = para("가나다라마 \n바");
        let nl_lines = layout_paragraph(&with_nl, &doc, 5000.0, &ApproxFontMetrics);
        assert_eq!(
            nl_lines.iter().map(|l| l.text_pos).collect::<Vec<_>>(),
            vec![0, 7]
        );

        // 문단 끝 연속 공백만 남으면 새 줄을 만들지 않는다.
        let tail_spaces = para("가나다라마   ");
        let tail_lines = layout_paragraph(&tail_spaces, &doc, 5000.0, &ApproxFontMetrics);
        assert_eq!(tail_lines.len(), 1);
        assert_eq!(tail_lines[0].horz_size, 5000.0);
    }

    /// #610: 한글·라틴 혼합 어절은 공백(스페이스/U+3000/U+2007) 기준 토큰 단위로 KeepWord 적용,
    /// 묶음 빈칸(U+00A0)은 여전히 줄바꿈 기회가 아니다.
    #[test]
    fn mixed_hangul_latin_token_kept_whole_under_keep_word() {
        let doc = doc_with_break(LineBreakLatin::KeepWord, LineBreakNonLatin::KeepWord);

        // "가나다라 "(4500) + "AI기"(663+306+1000=1969) = 6469 <= 6500; '반'(+1000)이 넘는다.
        let p1 = para("가나다라 AI기반 테스트");
        let l1 = layout_paragraph(&p1, &doc, 6500.0, &ApproxFontMetrics);
        assert_eq!(
            l1[1].text_pos, 5,
            "혼합 토큰 'AI기반' 이 통째로 다음 줄로 이동"
        );

        // "가나다라 "(4500) + "한글"(2000) = 6500; 'a'(+520)가 7000을 넘는다.
        let p2 = para("가나다라 한글aaaa 끝");
        let l2 = layout_paragraph(&p2, &doc, 7000.0, &ApproxFontMetrics);
        assert_eq!(
            l2[1].text_pos, 5,
            "혼합 토큰 '한글aaaa' 이 통째로 다음 줄로 이동"
        );

        // 전각 공백(U+3000) · 고정폭 빈칸(U+2007) 경계.
        let fw = para("가나다라\u{3000}마바사아");
        assert_eq!(
            layout_paragraph(&fw, &doc, 7000.0, &ApproxFontMetrics)[1].text_pos,
            5
        );
        let fig = para("가나다라\u{2007}마바사아");
        assert_eq!(
            layout_paragraph(&fig, &doc, 6500.0, &ApproxFontMetrics)[1].text_pos,
            5
        );

        // 묶음 빈칸(U+00A0)은 줄바꿈 기회가 아니므로 5에서 끊지 않고 글자 폴백(7).
        let nb = para("가나다라\u{00A0}마바사아");
        let nb_lines = layout_paragraph(&nb, &doc, 6500.0, &ApproxFontMetrics);
        assert_eq!(nb_lines[1].text_pos, 7);
    }

    /// #610: KeepWord 에서도 강제 줄바꿈(\n) 위치는 불변이다.
    #[test]
    fn forced_newline_preserved_under_keep_word() {
        let doc = doc_with_break(LineBreakLatin::KeepWord, LineBreakNonLatin::KeepWord);
        let p = para("가나다라 마바사아\n자차");
        let lines = layout_paragraph(&p, &doc, 6500.0, &ApproxFontMetrics);
        assert_eq!(
            lines.iter().map(|l| l.text_pos).collect::<Vec<_>>(),
            vec![0, 5, 10]
        );
    }

    /// #610: LOCKSTEP — KeepWord 문단이 BreakWord 보다 쪽 수가 늘어날 때에도
    /// `NaiveLayout` 과 `place_doc` 의 쪽 수가 항상 일치한다.
    #[test]
    fn keep_word_lockstep_between_naive_layout_and_place_doc() {
        let make_doc = |non_latin: LineBreakNonLatin| {
            let mut doc = SemanticDoc::default();
            doc.char_shapes.push(CharShape {
                height: 1500,
                ..Default::default()
            });
            doc.para_shapes.push(ParaShape {
                break_latin: LineBreakLatin::KeepWord,
                break_non_latin: non_latin,
                ..Default::default()
            });
            let mut sec = Section::default();
            // 한 줄 폭 약 42,520 HWPUNIT(1500 기준 28.3글자)에서 15글자 어절 3개(총 폭 69,000):
            // BreakWord 는 2줄, KeepWord 는 어절 두 개가 한 줄(45,750)을 넘어 3줄이 된다.
            let text = "가나다라마바사아자차카타파하가 가나다라마바사아자차카타파하가 가나다라마바사아자차카타파하가";
            for _ in 0..12 {
                sec.blocks.push(Block::Paragraph(para(text)));
            }
            doc.sections.push(sec);
            doc
        };

        let keep_doc = make_doc(LineBreakNonLatin::KeepWord);
        let break_doc = make_doc(LineBreakNonLatin::BreakWord);

        let naive_keep = NaiveLayout
            .layout(&keep_doc, &ApproxFontMetrics)
            .unwrap()
            .pages
            .len();
        let placed_keep = place_doc(&keep_doc, &ApproxFontMetrics).pages.len();
        let naive_break = NaiveLayout
            .layout(&break_doc, &ApproxFontMetrics)
            .unwrap()
            .pages
            .len();
        let placed_break = place_doc(&break_doc, &ApproxFontMetrics).pages.len();

        assert_eq!(naive_keep, placed_keep, "KeepWord LOCKSTEP");
        assert_eq!(naive_break, placed_break, "BreakWord LOCKSTEP");
        assert!(
            naive_keep > naive_break,
            "KeepWord({naive_keep}p)가 BreakWord({naive_break}p)보다 쪽 수가 많아야 어절 줄바꿈 효과가 실증된다"
        );
    }
}
