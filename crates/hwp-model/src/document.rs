//! The [`SemanticDoc`] AST — the source of truth. Formats are codecs around it;
//! rendering is a downstream projection. Every editable node carries provenance +
//! a passthrough bag + a dirty flag so untouched content round-trips byte-verbatim.

use crate::style::{CharShape, ParaShape, ParaShapePatch};
use crate::types::{Dirty, HwpUnit, NodeId, Passthrough, Provenance};
use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU16;

/// A whole document.
#[derive(Clone, Debug, Default)]
pub struct SemanticDoc {
    pub sections: Vec<Section>,
    /// `header.xml` dedup pools — runs/paras reference these by index.
    pub char_shapes: Vec<CharShape>,
    pub para_shapes: Vec<ParaShape>,
    /// Read-only snapshot of the ORIGINAL header.xml `charPr`/`paraPr` pools parsed to values
    /// (keyed by their XML id) — lets the editor *read* an existing run/paragraph's formatting
    /// (e.g. to toggle bold) and the serializer dedup synthesized shapes against real entries.
    pub header_pools: HeaderPools,
    /// Embedded binaries (images, OLE) keyed by `bin_ref`.
    pub bin_data: Vec<BinData>,
    /// Document-level un-modeled parts (settings, history, master pages, …).
    pub passthrough: Passthrough,
    /// The on-disk format this document was opened FROM (`None` = synthesized/unknown). Remembered so
    /// downstream (export, UI) can show the original kind and pick a save policy: HWPX round-trips,
    /// `.hwp`/`.docx` are conversions, `.pdf` is view-mostly. Set by `Engine::open`/the readers.
    pub origin: Option<crate::types::SourceFormat>,
    /// #481: a char shape an EDIT derived from a pool shape (the shape of the run a `RunSpec`
    /// replaces, cloned, then the fields the spec names applied) → that ORIGINAL pool index (the root,
    /// one of [`Self::hwpx_pool_char_shapes`]; deriving from a derivation points at the same root).
    /// The HWPX serializer clones the root's own `<hh:charPr>` and patches only the fields whose value
    /// differs from the root's, so what the spec left out (장평 · 자간 · 상대 크기 · 글자 위치 · 계열별
    /// 글꼴, and the attributes the model does not read) stays the original's and the memory value
    /// matches the file. Never holds a pool index as a key. Empty for docs from other sources.
    pub char_shape_derived: BTreeMap<usize, usize>,
    /// `char_shapes`/`para_shapes` indices that the HWPX parser INTERNED FROM the original
    /// `header.xml` pools (resolving each run's `charPrIDRef` / paragraph's `paraPrIDRef` so layout
    /// reads the real size/color/bold/align/indent/spacing instead of the reserved index-0 default).
    /// The serializer SKIPS re-synthesizing these: an UNEDITED run/paragraph re-emits its ORIGINAL
    /// IDRef (via [`Run::char_ref`] / the byte-verbatim `<hp:p>` open tag) rather than a lossy
    /// re-synthesized duplicate — preserving the round-trip moat even when a NEIGHBOURING run in the
    /// same paragraph is edited. Empty for docs from other sources (HWP lift / synthesized) so their
    /// behavior is unchanged.
    pub hwpx_pool_char_shapes: BTreeSet<usize>,
    pub hwpx_pool_para_shapes: BTreeSet<usize>,
    /// #387: each pool index above → the ORIGINAL header `charPr` / `paraPr` id it came from. The HWPX
    /// parser gives every original id its OWN index (never merged by the lossy parsed value — two ids
    /// that differ only in 글머리표 · 번호 · 개요 수준 or another un-modeled attribute stay distinct), so
    /// the serializer can point NEW content carrying that index (a split tail, a rebuilt table cell)
    /// back at exactly that id. Empty for docs from other sources.
    pub hwpx_pool_char_ids: BTreeMap<usize, u64>,
    pub hwpx_pool_para_ids: BTreeMap<usize, u64>,
    /// #483 — `para_shapes` indices created by `SetParagraphShape`: each is `base` (the index the
    /// paragraph used before — usually a pool shape parsed from header.xml) with `patch` applied. The
    /// HWPX writer clones `base`'s ORIGINAL `<hh:paraPr>` (numbering, tabs, borders and the other break
    /// settings intact) and patches only these attributes, instead of re-synthesizing from the default
    /// paraPr. Depth is always 1: a second edit overlays its patch onto the same base.
    pub para_shape_derived: BTreeMap<usize, ParaShapeDerivation>,
}

/// #483 — how a derived `para_shapes` entry was made (see [`SemanticDoc::para_shape_derived`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ParaShapeDerivation {
    /// The `para_shapes` index the edit started from (never itself derived).
    pub base: usize,
    pub patch: ParaShapePatch,
}

/// The document's original `header.xml` shape pools, parsed to typed values (issue #003, P1).
#[derive(Clone, Debug, Default)]
pub struct HeaderPools {
    pub char: BTreeMap<u64, CharShape>,
    pub para: BTreeMap<u64, ParaShape>,
    /// `<hh:borderFill>` pool, keyed by XML id (issue #196 Batch C) — a table/cell's
    /// `borderFillIDRef` resolves against this to its per-edge borders, background shade, and
    /// diagonal (the HWPX twin of the .hwp lift's `cell_borders`/`cell_shade`/`cell_diagonal`).
    pub border: BTreeMap<u64, BorderFillDef>,
}

/// A parsed `<hh:borderFill>` pool entry (issue #196 Batch C) — the resolved values a table/cell
/// applies when it references this fill by `borderFillIDRef`. Mirrors what the .hwp lift derives from
/// the binary borderFill so the SHARED renderer draws HWPX tables with the SAME fidelity as HWP.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BorderFillDef {
    /// Per-edge borders `[left, right, top, bottom]`. All four are `Some` when the fill resolves
    /// (a 선없음 edge is `Some(LineStyle::None)`), so a consuming cell's `has_edge_borders()` is true
    /// and the renderer draws each edge individually (mirrors the .hwp lift's `cell_borders`).
    pub borders: [Option<CellEdge>; 4],
    /// Solid background shade, or `None` for an unfilled / white / black cell.
    pub shade: Option<crate::types::Color>,
    /// Diagonal line, or `None` when neither slash direction is set.
    pub diagonal: Option<CellDiagonal>,
    /// True if ANY edge draws a visible line (a `line_type` other than 선없음).
    pub has_border: bool,
    /// The picture the cell is filled with: its `binaryItemIDRef` and the whole `<hc:imgBrush>`.
    pub image: Option<(String, String)>,
}

impl SemanticDoc {
    /// The `CharShape` of a run's original `charPrIDRef` (if it was parsed from the header pool).
    /// Use this to read existing formatting before modifying it.
    pub fn char_shape_of_ref(&self, char_ref: &str) -> Option<&CharShape> {
        let id: u64 = char_ref.trim().parse().ok()?;
        self.header_pools.char.get(&id)
    }

    /// The `ParaShape` of a paragraph's original `paraPrIDRef` (if it was parsed from the header
    /// pool). The paragraph twin of [`Self::char_shape_of_ref`].
    pub fn para_shape_of_ref(&self, para_ref: &str) -> Option<&ParaShape> {
        let id: u64 = para_ref.trim().parse().ok()?;
        self.header_pools.para.get(&id)
    }
}

impl SemanticDoc {
    /// True if any node has been edited since load (drives dirty-only re-serialization).
    pub fn any_dirty(&self) -> bool {
        self.sections.iter().any(Section::any_dirty)
    }

    /// Reading-order plain text (one line per paragraph; table cells in row/col order).
    /// The seed of the structure-preserving AST→text projection used for AI/RAG.
    pub fn plain_text(&self) -> String {
        let mut s = String::new();
        for sec in &self.sections {
            for b in &sec.blocks {
                block_text(b, &mut s);
            }
        }
        s
    }
}

fn block_text(b: &Block, out: &mut String) {
    match b {
        Block::Paragraph(p) => {
            for run in &p.runs {
                for inl in &run.content {
                    if let Inline::Text(t) = inl {
                        out.push_str(t);
                    }
                }
            }
            out.push('\n');
        }
        Block::Table(t) => {
            for cell in &t.cells {
                for cb in &cell.blocks {
                    block_text(cb, out);
                }
            }
        }
    }
}

/// A 구역 (section): the unit page-setup/columns/headers are scoped to.
#[derive(Clone, Debug, Default)]
pub struct Section {
    pub blocks: Vec<Block>,
    pub page: PageSetup,
    /// Optional page-number decoration scoped to this section. The typesetter derives progression
    /// from the source-neutral section start, format, position, and final page order.
    pub page_number: Option<PageNumberDecoration>,
    /// Why this section draws no page number although its source carries page-number controls we
    /// could not read or whose rule is unconfirmed — set by the readers through
    /// [`PageNumberFacts::resolve`], so the decision is never skipped silently. `None` when
    /// numbering is on or the source has none.
    pub page_number_off: Option<PageNumberOff>,
    /// A page-number edit the writer still has to put into the section's original XML (#701). `page_number`
    /// already shows it; `None` = the file's own controls stand.
    pub page_number_edit: Option<PageNumberEdit>,
    /// Headers/footers of the file an edit took away (#701): the writer cuts them out of the original XML.
    pub removed_decorations: Vec<(DecoKind, ApplyPage)>,
    /// True once `page` was explicitly edited — the serializer then patches the section's `secPr`
    /// (parsed sections leave this false so their original page setup round-trips verbatim).
    pub page_edited: bool,
    /// 머리말/꼬리말 (headers/footers) scoped to this section. DEFAULT EMPTY ⇒ no secPr change,
    /// so HWPX-in round-trip is untouched; the converter splices these into the secPr-carrier run.
    pub decorations: Vec<PageDecoration>,
    pub provenance: Provenance,
    pub passthrough: Passthrough,
    pub dirty: Dirty,
    /// SERIALIZE-ONLY tombstones (#342): the original-XML byte spans (`[start, end)` into
    /// `provenance.raw`) of source-backed top-level blocks an op REMOVED from `blocks` — a paragraph's
    /// `ParaSource::span` (`<hp:p>…</hp:p>`) or a table's `src_span` (`<hp:tbl>…</hp:tbl>`, which sits
    /// INSIDE its host `<hp:p>`). The HWPX serializer patches the original section XML in place, so a
    /// block that is simply gone from `blocks` would otherwise ride along verbatim (the deleted
    /// paragraph/table came back on reopen). `Op::DeleteBlock` records here; the serializer cuts
    /// these spans out. Blocks without a span (fresh / .hwp lift) record nothing. Default EMPTY ⇒
    /// every existing round-trip is byte-identical.
    pub removed_spans: Vec<(usize, usize)>,
}

/// See [`Section::page_number_edit`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageNumberEdit {
    /// One number for the whole section, in place of whatever the file has. `start` = the number of the
    /// section's first page; `None` leaves the file's restarts alone.
    Set {
        look: PageNumberDecoration,
        start: Option<NonZeroU16>,
    },
    Remove,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PageNumberDecoration {
    /// The first visible number in this section. Zero is not a valid authored restart value.
    pub start: NonZeroU16,
    pub format: PageNumberFormat,
    pub position: PageNumberPosition,
    pub prefix: Option<char>,
    pub suffix: Option<char>,
    pub dash: Option<char>,
}

/// 쪽 번호를 끈 이유. 원칙은 「틀린 번호보다 없는 번호」 — 읽을 수 없거나 규칙을 확인하지 못한 꼴이면 그 구역의
/// 쪽 번호를 그리지 않고, 이 값으로 이유를 남긴다(PDF 내보내기 알림 `notices` · CLI 경고).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageNumberOff {
    /// 모르는 위치 · 형식 · 줄표, 0 으로 시작하는 새 번호, 모르는 속성 비트.
    UnreadValue,
    /// 같은 구역 안에 모양이 다른 쪽 번호 위치가 둘 이상.
    ConflictingPositions,
    /// 본문이 아닌 곳(머리말 · 꼬리말 · 각주 · 메모 · 글상자 · 캡션 · 표 속 표)의 쪽 번호 제어. HWPX 는 칸 안의
    /// 글상자 · 캡션과 표 속 표의 칸을 칸 문단으로 받으므로 거기서는 이 이유가 나지 않는다(HWP5 와 다르다).
    OutsideBody,
    /// 구역 정의의 시작 쪽 번호가 0(이어 세기)이 아니다 — 그 꼴은 대조 문서가 없어 규칙을 확인하지 못했다.
    NonzeroSectionStart,
    /// 둘째 구역 이후인데 첫 문단에 새 번호가 없다 — 앞 구역에서 이어 센 번호를 구역마다 세는 조판이 모른다.
    ContinuesPreviousSection,
    /// HWP5: 쪽 번호 전용 추출과 rhwp 본문의 구역 · 문단 · 표 · 칸이 맞지 않는다.
    SourceMismatch,
    /// HWP5: 쪽 번호 전용 추출이 문서를 받지 않았다 — 배포용 · 암호 문서, 크기 · 항목 · 압축 해제 한도 초과,
    /// 구역 번호 불연속, CFB · 압축 · 레코드를 엄격하게 읽지 못함, 추출이 읽는 레코드가 짧음. 쪽 번호가
    /// 있었는지 모르므로 번호가 없는 첫 구역 하나에만 단다(문서 단위).
    SourceUnreadable,
    /// 조판: 표지가 놓인 쪽을 찾지 못했다(행 조각이 없는 표 등).
    UnplacedMark,
}

impl PageNumberOff {
    /// Stable, content-free code for diagnostics.
    pub fn code(self) -> &'static str {
        match self {
            Self::UnreadValue => "page-number.unread-value",
            Self::ConflictingPositions => "page-number.conflicting-positions",
            Self::OutsideBody => "page-number.outside-body",
            Self::NonzeroSectionStart => "page-number.nonzero-section-start",
            Self::ContinuesPreviousSection => "page-number.continues-previous-section",
            Self::SourceMismatch => "page-number.source-mismatch",
            Self::SourceUnreadable => "page-number.source-unreadable",
            Self::UnplacedMark => "page-number.unplaced-mark",
        }
    }
}

/// 한 구역의 쪽 번호 사실 — HWPX 파서와 HWP5 쪽 번호 추출이 같은 꼴로 채우고, 켤지 끌지는
/// [`PageNumberFacts::resolve`] **한곳**에서 정한다.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PageNumberFacts {
    /// 구역 안 쪽 번호 위치(같은 값의 반복은 하나). 시작 번호는 1 — 새 번호는 문단 표지가 맡는다.
    pub decoration: Option<PageNumberDecoration>,
    /// 읽는 도중 끈 이유(처음 것).
    pub off: Option<PageNumberOff>,
    /// 구역 정의의 시작 쪽 번호. 0 = 앞 구역에서 이어 센다.
    pub start_page: u16,
    /// 구역 첫 최상위 문단에 직접 놓인 새 번호 — 구역 첫 쪽의 번호를 확정한다.
    pub restart_at_start: bool,
}

impl PageNumberFacts {
    /// 읽는 도중 끈다(이유는 처음 것만 남긴다).
    pub fn turn_off(&mut self, reason: PageNumberOff) {
        self.off.get_or_insert(reason);
    }

    /// 쪽 번호 위치 하나를 더한다. 같은 값의 반복은 하나로 보고, 모양이 다르면 끈다.
    pub fn add_position(&mut self, decoration: PageNumberDecoration) {
        match self.decoration {
            Some(existing) if existing != decoration => {
                self.turn_off(PageNumberOff::ConflictingPositions)
            }
            _ => self.decoration = Some(decoration),
        }
    }

    /// 이 구역에 그릴 쪽 번호 모양, 또는 끈 이유. 쪽 번호 제어가 없으면 `Ok(None)`.
    pub fn resolve(
        &self,
        section_index: usize,
    ) -> Result<Option<PageNumberDecoration>, PageNumberOff> {
        if let Some(reason) = self.off {
            return Err(reason);
        }
        let Some(decoration) = self.decoration else {
            return Ok(None);
        };
        if self.start_page != 0 {
            return Err(PageNumberOff::NonzeroSectionStart);
        }
        if section_index > 0 && !self.restart_at_start {
            return Err(PageNumberOff::ContinuesPreviousSection);
        }
        Ok(Some(decoration))
    }

    /// [`Self::resolve`] 의 결론을 구역에 적는다 — 켜면 모양을, 끄면 이유를.
    pub fn apply_to(&self, section: &mut Section, section_index: usize) {
        match self.resolve(section_index) {
            Ok(decoration) => {
                section.page_number = decoration;
                section.page_number_off = None;
            }
            Err(reason) => {
                section.page_number = None;
                section.page_number_off = Some(reason);
            }
        }
    }
}

/// One page-number control anchored in a paragraph (see [`Paragraph::page_number_marks`]). It takes
/// effect on the page where that paragraph's first line (or, inside a table, that cell's row) lands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageNumberMark {
    /// 쪽 번호 위치 — numbering becomes visible from this page on. Pages of the section before the
    /// earliest `Show` carry no number — OUR conservative choice (a missing number rather than a guessed
    /// one): no reference document puts the first position control past page 1, so Hancom's behavior
    /// there is unconfirmed. A section without any `Show` shows numbers from its first page.
    Show,
    /// 새 번호로 시작 — this page shows `n`; later pages count up from it.
    Restart(NonZeroU16),
    /// 현재 쪽만 감추기 — no number is drawn on this page; the counter still advances.
    Hide,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PageNumberFormat {
    #[default]
    Digit,
    CircledDigit,
    RomanUpper,
    RomanLower,
    LatinUpper,
    LatinLower,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PageNumberPosition {
    #[default]
    None,
    TopLeft,
    TopCenter,
    TopRight,
    BottomLeft,
    BottomCenter,
    BottomRight,
    OutsideTop,
    OutsideBottom,
    InsideTop,
    InsideBottom,
}

/// A header or footer (master pages deferred) and which pages it applies to.
#[derive(Clone, Debug)]
pub struct PageDecoration {
    pub kind: DecoKind,
    pub apply: ApplyPage,
    pub blocks: Vec<Block>,
    /// True when this decoration was PARSED from the section's own XML, which the serializer
    /// re-emits byte-verbatim via `Section.provenance.raw` — so re-synthesizing it would splice a
    /// **duplicate** `<hp:header>` into a section that already has one. Set by the HWPX parser;
    /// false for decorations the lift/converter/JSX build (those must be emitted, since their
    /// target XML has none). 왕복 바이트 보존 해자를 지키는 스위치다 — HWPX-in 은 항상 true.
    pub from_source: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecoKind {
    Header,
    Footer,
}

/// Which pages a header/footer applies to (OWPML `applyPageType`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApplyPage {
    Both,
    Even,
    Odd,
}

impl Section {
    fn any_dirty(&self) -> bool {
        self.dirty.is_dirty() || self.blocks.iter().any(Block::any_dirty)
    }
}

#[derive(Clone, Debug)]
pub enum Block {
    Paragraph(Paragraph),
    Table(Table),
}

impl Block {
    /// True if this block — or, for a table, ANY of its cells RECURSIVELY (nested tables included)
    /// — is dirty. This is the FRAME-TRANSPARENT dirty predicate: a table edit op marks only the
    /// `edit_target` (the inner table of a 1×1 frame wrapper), never the outer wrapper table/cell,
    /// so the HWPX emitter must gate on THIS (not a one-level `t.dirty || cells.any(c.dirty)`) or a
    /// 자가진단표 edit is silently dropped on save (issue 060). Shared by `SemanticDoc::any_dirty`
    /// and the serializer's emit gates.
    pub fn any_dirty(&self) -> bool {
        match self {
            Block::Paragraph(p) => p.dirty.is_dirty(),
            Block::Table(t) => t.dirty.is_dirty() || t.cells.iter().any(|c| c.any_dirty()),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Paragraph {
    pub id: Option<NodeId>,
    /// Index into `SemanticDoc::para_shapes`.
    pub para_shape: usize,
    /// Original `paraPrIDRef` (parsed from HWPX, for EVERY paragraph incl. nested cell paragraphs) —
    /// the fallback ref for re-emit when the paragraph's interned `para_shape` is still the default
    /// (unedited). The paragraph twin of [`Run::char_ref`]; the HWPX resolve pass reads it to point
    /// `para_shape` at the real align/indent/line-spacing pool entry.
    pub para_ref: Option<String>,
    /// A hard 쪽 나누기 (page break) BEFORE this paragraph — per-INSTANCE, from HWP's paragraph
    /// `column_type == Page/Section` (NOT the shared para_shape's attr1 bit19, which can't carry a
    /// per-paragraph break). Pagination forces a fresh page when set, OR'd with the para_shape flag.
    pub page_break_before: bool,
    /// A hard 단 나누기 before this paragraph. In a multi-column zone this advances to the
    /// next column, or to column zero on a fresh page when the current column is the last one.
    pub column_break_before: bool,
    /// A new source-neutral column zone beginning before this paragraph. HWP5 stores this as a
    /// `cold` control and HWPX as a section/column property. Keeping the geometry on the paragraph
    /// (rather than only on [`PageSetup`]) preserves documents that switch 1→2→1 columns inside a
    /// section. `None` means the preceding zone remains active.
    pub column_layout_before: Option<ColumnLayout>,
    /// This (empty) paragraph is a pure TABLE/object ANCHOR — in HWP a table control hangs off a host
    /// paragraph; the lift emits that host as an empty `Paragraph` immediately before the `Table` block.
    /// The anchor reserves no ordinary text line, so pagination skips its height (a genuine blank
    /// spacer paragraph — text-empty but NOT hosting a control — keeps its line). Binary HWP5 may
    /// separately store inter-object distance in the anchor line's `line_spacing`; that source-owned
    /// axis is diagnosed by #225 and must not be confused with restoring a phantom text line.
    pub is_table_anchor: bool,
    /// RENDER-IR ONLY (never serialized): this paragraph's inline tables sit BELOW its visible text
    /// ([`Table::below_host_text`]). When the text ends in a forced break (`글<hp:lineBreak/>[표]`) the blank
    /// line after it is the table's own line, so the paragraph lays no line for it.
    pub table_on_last_line: bool,
    /// A cell paragraph an edit left only for the table or picture it holds: the cell's new text has no line for it,
    /// so it is not one of the cell's lines ([`Cell::lines`], #709). In memory only — read from a file, it is one.
    pub not_a_line: bool,
    /// Requested named style (e.g. "개요 1"); resolved to a `styleIDRef` by the serializer.
    pub style_name: Option<String>,
    pub runs: Vec<Run>,
    /// 쪽 번호 표지 — page-number controls anchored in THIS paragraph (HWP5 `pgnp`/`nwno`/`pghd`, HWPX
    /// `<hp:pageNum>`/`<hp:newNum numType="PAGE">`/`<hp:pageHiding hidePageNum="1">`). Hancom applies
    /// each one on the page that holds it, so it lives on the paragraph (body or table cell) and moves
    /// with it under edits. The decoration's look stays on [`Section::page_number`]; these only say
    /// where numbering becomes visible, restarts, or is hidden. Empty by default ⇒ numbering behaves
    /// exactly as before (visible on every page of a section that has a decoration).
    pub page_number_marks: Vec<PageNumberMark>,
    /// Source-authored line boxes (HWPUNIT), captured from binary HWP `PARA_LINE_SEG` for true blank
    /// spacer paragraphs in decorative image-fill forms.
    ///
    /// This is a render-only fidelity cache: when the paragraph is still clean and our reflow produces
    /// the same number of lines, the typesetter reuses these height/text/baseline metrics. It does NOT
    /// dictate line breaks and is ignored after an edit, so stale Hancom layout never overrides changed
    /// content. Binary forms often use empty spacer paragraphs whose line box is 1500 HWPUNIT even when
    /// no char-shape ref remains; dropping that fact pulled later inline tables hundreds of pixels upward.
    pub source_line_metrics: Vec<SourceLineMetric>,
    /// Source-neutral HWP5 `PARA_LINE_SEG` geometry retained only for diagnostics. Unlike
    /// [`source_line_metrics`], this is never consulted by layout, line breaking, pagination, paint,
    /// or editing. It contains no text offset, flag bits, glyph, font, or binary provenance.
    pub source_line_geometry: Vec<SourceLineGeometry>,
    /// EXPORT ONLY: the line records of a binary `.hwp` table-cell paragraph of plain text, written back as its
    /// `<hp:linesegarray>` — the reopened file then breaks the cell where Hangul did ([`Paragraph::stored_lines`]).
    /// Empty for every other paragraph.
    pub line_records: Vec<LineRecord>,
    /// RENDER-IR ONLY (#645, never serialized): the lines Hangul stored for an HWPX **table-cell**
    /// paragraph (`<hp:lineseg>` text and box geometry), kept only when the paragraph is
    /// plain text (no control, object, tab or other inline control — so `textpos` is a character index).
    /// The typesetter breaks a clean paragraph at these starts when its own breaker would make MORE
    /// lines at the same wrap width (`hwp_typeset::layout_paragraph`) — the row then keeps the height
    /// Hangul saved instead of growing past it. Ignored once the paragraph is edited (`dirty`); after every
    /// op [`drop_stale_stored_lines`] clears the lines that no longer hold, by the rule the HWPX writer
    /// follows for `<hp:linesegarray>`. Empty for every other paragraph.
    pub stored_lines: Vec<StoredLine>,
    /// Provenance for a TOP-LEVEL paragraph parsed from HWPX — enables in-place (non-verbatim)
    /// re-emit: if this paragraph is edited (dirty) the serializer replaces exactly its byte span;
    /// untouched paragraphs ride along byte-verbatim. `None` ⇒ synthesized/appended (legacy path).
    pub source: Option<ParaSource>,
    /// Where a TABLE-CELL paragraph read from HWPX sits in its section XML, and the elements it holds
    /// besides text ([`CellParaSource`]). `None` for every other paragraph (body paragraphs use `source`)
    /// and for a paragraph an op created. Export provenance only — layout and rendering ignore it.
    pub cell_source: Option<CellParaSource>,
    pub provenance: Provenance,
    pub passthrough: Passthrough,
    pub dirty: Dirty,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SourceLineMetric {
    pub height: HwpUnit,
    pub text_height: HwpUnit,
    pub baseline: HwpUnit,
}

/// #645 — one line Hangul stored for a table-cell paragraph ([`Paragraph::stored_lines`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StoredLine {
    /// First character of the line (`textpos` — a character index in a plain-text paragraph).
    pub text_pos: u32,
    /// The line's start offset inside the paragraph box (`horzpos`, HWPUNIT).
    pub horz_pos: HwpUnit,
    /// The width Hangul laid the line out in (`horzsize`, HWPUNIT).
    pub horz_size: HwpUnit,
    /// The line's vertical start inside the cell (`vertpos`, HWPUNIT).
    pub vertical_pos: HwpUnit,
    /// The stored line-box height (`vertsize`, HWPUNIT).
    pub vertical_size: HwpUnit,
    /// The stored advance after the line (`spacing`, HWPUNIT).
    pub spacing: HwpUnit,
}

/// One line of [`Paragraph::line_records`] — the fields of `<hp:lineseg>`, `text_pos` in UTF-16 units, sizes in HWPUNIT.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LineRecord {
    pub text_pos: u32,
    pub vert_pos: HwpUnit,
    pub vert_size: HwpUnit,
    pub text_height: HwpUnit,
    pub baseline: HwpUnit,
    pub spacing: HwpUnit,
    pub horz_pos: HwpUnit,
    pub horz_size: HwpUnit,
    pub flags: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SourceLineGeometry {
    pub vertical_pos: HwpUnit,
    pub height: HwpUnit,
    pub text_height: HwpUnit,
    pub baseline: HwpUnit,
    pub line_spacing: HwpUnit,
    pub column_start: HwpUnit,
    pub segment_width: HwpUnit,
}

impl Paragraph {
    /// #483 — a fingerprint of the run content (text, inline objects, char-shape indices). Two calls
    /// agree iff nothing in `runs` changed in between (deterministic within one build).
    pub fn runs_fingerprint(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        format!("{:?}", self.runs).hash(&mut h);
        h.finish()
    }
}

/// Where a parsed top-level paragraph came from in the section XML, for surgical re-emit.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ParaSource {
    /// `[start, end)` byte range of `<hp:p>…</hp:p>` within `Section.provenance.raw`.
    pub span: (usize, usize),
    /// Original `paraPrIDRef` (re-emitted verbatim).
    pub para_pr: Option<String>,
    /// Original `styleIDRef`.
    pub style: Option<String>,
    /// Original XML `id` string (re-emitted verbatim — distinct from the in-memory `NodeId`).
    pub id: Option<String>,
    /// True iff the original `<hp:p>` contained ONLY `hp:run`/`hp:t` children (no secPr/ctrl/tbl/
    /// linesegarray/pic/equation). The replace-in-place path refuses non-simple paragraphs.
    pub simple: bool,
    /// #483 — set by `SetParagraphShape` on a paragraph whose body was untouched: the
    /// [`Paragraph::runs_fingerprint`] at that moment. While the runs still match it, the HWPX writer
    /// re-emits only the open tag (the body — runs and layout cache — stays byte-verbatim), even for a
    /// `simple` paragraph that a body edit would rebuild. `None` = no such guarantee.
    pub shape_edit_runs: Option<u64>,
    /// W4.2 — the TEXT-ONLY run window of a paragraph that is *not* `simple` but is still safe to
    /// edit: its structural children (`<hp:secPr>`, `<hp:ctrl>`, `<hp:pic>` …) all live in runs that
    /// carry no text, and the text-bearing runs are contiguous. `None` ⇒ text edits stay refused.
    pub text_zone: Option<TextZone>,
    /// #712 — the non-text elements of a paragraph with text. Where there is no [`text_zone`](Self::text_zone) — one
    /// run holds both (a title line that carries the page-number control), or an element stands between the letters
    /// (a footnote) — the text is edited around them, as in a table cell ([`CellParaSource`]); splitting and joining
    /// such paragraphs moves them. Empty for a `simple` paragraph and for one that holds a table.
    pub elements: Vec<CellElement>,
    /// The text around [`elements`](Self::elements) was edited: the writer rebuilds the body, else it stays verbatim.
    pub elements_edited: bool,
}

impl ParaSource {
    /// Whether the paragraph's text can be edited around its elements ([`ParaSource::elements`]).
    pub fn edits_around_elements(&self) -> bool {
        !self.simple && self.text_zone.is_none() && !self.elements.is_empty()
    }
}

/// The editable text window of a structural (non-`simple`) paragraph — W4.2.
///
/// A section's FIRST paragraph hosts `<hp:secPr>` (page geometry) and is therefore never `simple`,
/// which used to make its title text uneditable. The zone lets the serializer splice ONLY the text
/// runs' byte range and keep everything around it (secPr/ctrl/objects) byte-verbatim, exactly the
/// way the table lane splices a single `<hp:tc>` and leaves the rest of the table alone (057).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextZone {
    /// Half-open `[lo, hi)` window into `Paragraph::runs` holding the editable text runs. Ops that
    /// replace text splice into this window and update `hi`; runs outside it are structural and are
    /// never emitted from the AST (their original XML is re-used verbatim).
    pub runs: (usize, usize),
    /// `[start, end)` byte range of the corresponding `<hp:run>…</hp:run>` sequence within
    /// `Section.provenance.raw` (same coordinate space as [`ParaSource::span`]).
    pub span: (usize, usize),
    /// Set by the ops that replace text in this window. While it is `false` the serializer keeps the
    /// paragraph's body BYTE-VERBATIM — a structural paragraph can also be marked dirty by an
    /// open-tag-only edit (SetParaPr/ApplyStyle), and that must not rewrite its runs.
    pub text_edited: bool,
}

/// A table-cell paragraph's place in its section XML. A cell edit rewrites only the paragraph's TEXT: every
/// element that is not text (a picture, a check box, a field marker, …) is copied back from these bytes at
/// the character position it was read at — including the ones the model has no type for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CellParaSource {
    /// Byte range of `<hp:p …>…</hp:p>` in the section XML (same buffer as [`Table::src_span`]).
    pub span: (usize, usize),
    /// The paragraph belongs to an element of ANOTHER paragraph of the same cell (a text box's or a
    /// picture caption's text, which the parser lists beside the cell's own paragraphs). Its bytes ride
    /// inside that element, so its text cannot be edited through the cell.
    pub nested: bool,
    /// The non-text elements, in document order.
    pub elements: Vec<CellElement>,
}

/// One non-text element of a table-cell paragraph ([`CellParaSource`]) or of a body one ([`ParaSource::elements`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CellElement {
    /// Characters of the paragraph's text before it — the coordinate every cell text edit keeps up to date.
    pub at: usize,
    /// Byte range of the element in the section XML.
    pub span: (usize, usize),
    /// OWPML element name (`pic`, `checkBtn`, …; for `<hp:ctrl>` the control inside it; a field start
    /// carries its type: `fieldBegin:HYPERLINK`).
    pub name: String,
    pub role: CellElementRole,
    /// `charPrIDRef` of the run it was read in.
    pub char_ref: Option<String>,
    pub place: CellElementPlace,
    /// How many of the paragraph's non-text [`Inline`]s model this element (0 = not modeled).
    pub inlines: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CellElementRole {
    /// A nested table — also a [`Block::Table`] of the same cell.
    Table,
    /// Start / end of a field range; the id pairs them.
    FieldBegin(u32),
    FieldEnd(u32),
    /// Nothing visible of its own (a bookmark, a page-number control, a highlight boundary, …).
    Marker,
    /// Something the reader sees at this position (a picture, a check box, an equation, a note, …).
    Object,
}

/// Which element directly holds a [`CellElement`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CellElementPlace {
    /// `<hp:run>`.
    Run,
    /// `<hp:t>`.
    Text,
    /// `<hp:p>` itself.
    Paragraph,
}

#[derive(Clone, Debug, Default)]
pub struct Run {
    /// Index into `SemanticDoc::char_shapes`.
    pub char_shape: usize,
    /// Original `charPrIDRef` (parsed from HWPX) — the fallback ref for re-emit when the run's
    /// interned `char_shape` is still the default (i.e. this run wasn't re-formatted).
    pub char_ref: Option<String>,
    pub content: Vec<Inline>,
}

#[derive(Clone, Debug)]
pub enum Inline {
    Text(String),
    Image(ImageRef),
    /// A 수식 (equation) — its HWP/OWPML script + display attributes.
    Equation(EquationRef),
    /// A 차트 (OOXML DrawingML chart) — render-only (issue 062-7). Carries just the reserved box
    /// size + a precomputed SVG fragment (rhwp's native OOXML chart renderer).
    Chart(ChartRef),
    /// Start of a field range (hyperlink / click-here / cross-ref …) — wraps the runs up to the
    /// matching [`Inline::FieldEnd`].
    FieldBegin(FieldMarker),
    /// End of a field range; carries the matching `FieldBegin` id (`beginIDRef`).
    FieldEnd(u32),
    /// A 책갈피 (bookmark) anchor with its name.
    Bookmark(String),
    /// A 각주/미주 (foot/endnote): an inline reference marker whose body is a block sequence.
    Note(NoteRef),
    /// Verbatim un-modeled inline content (shape, chart, …) — the raw `<hp:…>` XML, preserved on
    /// export, even before an edit op exists.
    Raw(crate::types::RawPart),
    /// A 도형 (rectangle, group, …) with its optional 글상자 (text box) body — see [`ShapeRef`].
    Shape(ShapeRef),
}

/// A 도형 anchored in a paragraph (#542): its box, placement, outline / fill and — for a 글상자 — the
/// text-box paragraphs (`<hp:drawText><hp:subList>`), which are NOT body paragraphs (issue 80: they
/// stay out of the section's paragraph stream and the stored-layout pairing).
///
/// The host paragraph is never `simple`, so a save re-emits the shape's original XML verbatim; a document without
/// XML (a converted `.hwp`) writes [`ShapeRef::markup`].
#[derive(Clone, Debug, Default)]
pub struct ShapeRef {
    pub kind: ShapeKind,
    /// Box size (`<hp:sz>`, HWPUNIT). For a member of a group, the current size (`<hp:curSz>`) — its place and size as
    /// drawn are [`ShapeRef::group_box`].
    pub width: HwpUnit,
    pub height: HwpUnit,
    /// Placement (`<hp:pos>`): a 글자처럼 취급 shape is one inline atom of the host line; otherwise it
    /// floats relative to `vert_rel_to` / `horz_rel_to` (OWPML tokens: `PARA`, `PAPER`, `COLUMN`, …).
    pub treat_as_char: bool,
    pub vert_rel_to: String,
    pub horz_rel_to: String,
    pub vert_align: String,
    pub horz_align: String,
    pub vert_offset: HwpUnit,
    pub horz_offset: HwpUnit,
    /// `textWrap` of the shape element (`TOP_AND_BOTTOM`, `IN_FRONT_OF_TEXT`, …).
    pub text_wrap: String,
    /// `<hp:outMargin>` — left, right, top, bottom.
    pub out_margin: [HwpUnit; 4],
    /// A group member's box — x, y, width, height — inside its outermost group ([`group_member_box`]). `None` = not a
    /// member, or a turned one.
    pub group_box: Option<[HwpUnit; 4]>,
    /// Outline (`<hp:lineShape>`): `None` style means no stroke. Width in HWPUNIT.
    pub line_color: Option<crate::types::Color>,
    pub line_width: HwpUnit,
    pub line_style: LineStyle,
    /// Solid fill (`<hc:winBrush faceColor>`); `None` = no fill.
    pub fill: Option<crate::types::Color>,
    /// The text box (`<hp:drawText>`), when the shape has one.
    pub text_box: Option<TextBox>,
    /// The members of a group (`ShapeKind::Container`).
    pub children: Vec<ShapeRef>,
    /// The element for a document with no XML of its own (a binary `.hwp`). `None` = the host paragraph's
    /// original XML carries the shape.
    pub markup: Option<Box<ShapeMarkup>>,
}

/// An OWPML shape element cut where its text box's paragraphs and its members go: `head` + body + members +
/// `tail`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShapeMarkup {
    pub head: String,
    pub tail: String,
    /// `BinData` references of the pictures drawn by the markup.
    pub images: Vec<String>,
}

/// Where a group member of the original size `size` (`<hp:orgSz>`) lands inside its outermost group: `transforms` are
/// its `<hp:renderingInfo>` matrices in the file's order (row-major 2×3, outermost first), all applied to
/// `(0, 0, size)`. `None` when one of them turns it. In all 185 groups of a document corpus the members' boxes
/// fill exactly the box of the group.
pub fn group_member_box(
    transforms: &[[f64; 6]],
    (width, height): (HwpUnit, HwpUnit),
) -> Option<[HwpUnit; 4]> {
    let (mut scale, mut shift) = ([1.0, 1.0], [0.0, 0.0]);
    for &[a, b, dx, c, d, dy] in transforms {
        if b.abs() > 1e-3 || c.abs() > 1e-3 {
            return None;
        }
        shift = [shift[0] + scale[0] * dx, shift[1] + scale[1] * dy];
        scale = [scale[0] * a, scale[1] * d];
    }
    let (w, h) = (scale[0] * f64::from(width), scale[1] * f64::from(height));
    // A mirrored member has a negative size.
    let rect = [
        shift[0] + w.min(0.0),
        shift[1] + h.min(0.0),
        w.abs(),
        h.abs(),
    ];
    Some(rect.map(|v| v.round() as HwpUnit))
}

impl ShapeRef {
    /// The shapes a group draws, in drawing order: its members, and those of the groups inside it.
    pub fn members(&self) -> Vec<&ShapeRef> {
        self.children
            .iter()
            .flat_map(|c| match c.kind {
                ShapeKind::Container => c.members(),
                _ => vec![c],
            })
            .collect()
    }

    /// Every block list inside the shape: its text box, and its members' text boxes.
    pub fn bodies(&self) -> Vec<&[Block]> {
        let own = self.text_box.iter().map(|t| t.body.as_slice());
        own.chain(self.children.iter().flat_map(ShapeRef::bodies))
            .collect()
    }
}

/// What kind of 도형. Kinds without their own variant keep the OWPML element name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ShapeKind {
    #[default]
    Rect,
    /// 묶음 개체 (`<hp:container>`) — its members are [`ShapeRef::children`].
    Container,
    Other(String),
}

/// A shape's text box: inner margins (`<hp:textMargin>` — left, right, top, bottom), the vertical
/// alignment of its body (`<hp:subList vertAlign>`), and the body itself.
#[derive(Clone, Debug, Default)]
pub struct TextBox {
    pub margin: [HwpUnit; 4],
    pub vert_align: String,
    pub body: Vec<Block>,
}

/// 각주 vs 미주.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoteKind {
    Foot,
    End,
}

/// A foot/endnote: the reference appears inline; the `body` (paragraphs, possibly with tables/
/// images) renders at the page foot (footnote) or document/section end (endnote).
#[derive(Clone, Debug)]
pub struct NoteRef {
    pub kind: NoteKind,
    pub number: u16,
    /// Decoration chars (WChar code points) around the number; 0 = none.
    pub prefix_char: u16,
    pub suffix_char: u16,
    pub inst_id: u32,
    pub body: Vec<Block>,
}

/// A field start marker (hyperlink, click-here, cross-reference, …).
#[derive(Clone, Debug, Default)]
pub struct FieldMarker {
    /// Unique field id; the matching `FieldEnd` references it as `beginIDRef`.
    pub id: u32,
    /// OWPML field type token, e.g. "HYPERLINK", "CLICK_HERE".
    pub field_type: String,
    /// The field command/payload (a hyperlink's URL, a click-here's guide text, …).
    pub command: String,
}

#[derive(Clone, Debug)]
pub struct ImageRef {
    pub bin_ref: String,
    pub width: HwpUnit,
    pub height: HwpUnit,
    /// When false the picture is a floating wrap object: still drawn, but its box is not a body
    /// line. Hancom stores the host's lineseg at text height (issue 82: issue_265.hwp). Default
    /// true preserves the previous "always reserve" behaviour for HWPX / inserted images.
    pub treat_as_char: bool,
    /// EXPORT ONLY (#697): the original `<hp:pic>…</hp:pic>` of a picture an op took out of its paragraph and
    /// put elsewhere — written back with its crop, effects and placement. `None` for a picture still in its
    /// source paragraph (those bytes are kept there) and for a new one.
    pub source_xml: Option<String>,
}

impl Default for ImageRef {
    fn default() -> Self {
        Self {
            bin_ref: String::new(),
            width: 0,
            height: 0,
            treat_as_char: true,
            source_xml: None,
        }
    }
}

/// A 수식. The `script` is HWP's equation markup (e.g. `"1 over 2"`), which is the SAME language as
/// OWPML's `<hp:script>` — so it round-trips verbatim (no transcode). The rest are display attrs.
#[derive(Clone, Debug)]
pub struct EquationRef {
    pub script: String,
    /// Equation font (e.g. "HYhwpEQ"); empty → the default symbol font on export.
    pub font: String,
    /// Base size in HWPUNIT (OWPML `baseUnit`).
    pub base_unit: u32,
    pub baseline: i16,
    pub color: crate::types::Color,
    pub width: HwpUnit,
    pub height: HwpUnit,
    /// Whether the equation participates in the text line as one inline atom. Floating equations
    /// retain their anchor/order but do not reserve line width or height.
    pub treat_as_char: bool,
    /// e.g. "Equation Version 60"; empty → the default on export.
    pub version: String,
    /// PRECOMPUTED render (issue 062-5): the `<g>`-embeddable SVG fragment rhwp's equation engine
    /// produces from `script` at lift time (in the own-render px scale = HWPUNIT/75). A DERIVED cache,
    /// never part of the equation's semantic identity: `None` (no rhwp / un-rendered) keeps the old
    /// stub-box behavior byte-for-byte, so this is purely additive. Consumed by the own-render SvgSink
    /// (embedded as a `<g transform=translate(box)>`) and the HTML export (inline `<svg>`); the PDF
    /// backend replays the same bounded primitive subset as vectors (#102).
    pub rendered_svg: Option<String>,
}

/// A 차트 (OOXML DrawingML chart), render-only (issue 062-7). v1 carries only the reserved box size
/// (from the stored chart object — typeset input is unchanged, so pagination is gate-neutral, exactly
/// like [`EquationRef`]) and a PRECOMPUTED SVG fragment produced by rhwp's native OOXML chart renderer
/// at lift time (in the own-render px scale = HWPUNIT/75). The SVG is a DERIVED cache, never part of
/// the chart's identity: `None` (no rhwp / legacy OLE VtChart / parse failure) keeps the stub box
/// byte-for-byte, so this is purely additive. Consumed by the own-render SvgSink (rides the SHARED
/// `PaintOp::Image.svg` channel — same as an equation) and the HTML export (inline `<svg>`); the PDF
/// backend replays the same bounded primitive subset as vectors (#102).
#[derive(Clone, Debug)]
pub struct ChartRef {
    pub width: HwpUnit,
    pub height: HwpUnit,
    /// Whether the chart participates in the text line as one inline atom.
    pub treat_as_char: bool,
    pub rendered_svg: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Table {
    pub rows: usize,
    pub cols: usize,
    pub cells: Vec<Cell>,
    /// Whether this 1×1 table is only a frame around the table inside it ([`Table::frame_inner`]). `None` = its
    /// content says. The first edit of the document settles it and it stays: what an edit leaves in the cell must not
    /// turn the address of the cell into that of another one (#710). In memory only — read from a file, it is `None`.
    pub frame: Option<bool>,
    /// Optional text caption owned by this table. Captions live in the shared IR rather than in an
    /// HWP5-only side channel so the own typesetter, SVG renderer, and PDF exporter consume the same
    /// content. Top/bottom are the currently supported flow positions; side captions are retained as
    /// typed data and deliberately left out of vertical flow until a horizontal lane model exists.
    pub caption: Option<TableCaption>,
    /// Keep the table on one page/column when its fully measured height fits a fresh lane. If the
    /// current lane lacks room, all three pagination paths advance once before placing row 0. A table
    /// taller than a fresh lane still uses the existing row-fragmentation fallback, so hostile or
    /// genuinely over-tall input cannot create an advance loop. `false` preserves legacy behavior.
    pub keep_together: bool,
    /// RENDER-IR ONLY: an HWPX `<hp:tbl pageBreak="CELL">` may continue the text of one
    /// auto-fit cell/row on the next page when that row is taller than a page body. The old
    /// row-boundary-only paginator clipped such rows onto one page. Binary HWP and synthesized
    /// tables leave this false until their equivalent provenance is modeled. Ordinary rows retain
    /// their stored sizing; only a text stack taller than a fresh page lane activates continuation.
    pub split_over_tall_cells: bool,
    /// HWPX `repeatHeader="1"` (표 속성 「제목 줄 자동 반복」). The first table row is repeated before a
    /// continued `pageBreak="CELL"` slice and consumes flow height on every continuation page — when
    /// [`Table::repeats_first_row`] says so (a source table needs a 제목 셀 in that row).
    pub repeat_first_row: bool,
    /// The table came from HWPX source, whose cells carry the 제목 셀 flag ([`Cell::header`]). OWPML
    /// repeats only rows of 제목 셀, so [`Table::repeats_first_row`] then also needs one in the first
    /// row. Tables built by ops or imports (no title-cell data) leave it false — the property alone.
    pub title_cells_known: bool,
    /// An op explicitly turned the header row OFF (A-3 `InsertTableAt.header_row: false`). The HWPX
    /// serializer then writes `repeatHeader="0"` and no header cells for a (re-)emitted table; every
    /// other table keeps the legacy `repeatHeader="1"` + header first row. Parsed tables leave it false.
    pub repeat_header_off: bool,
    /// EXPORT PROVENANCE (never serialized itself): an op inserted/deleted rows or columns
    /// (#442 `TableDeleteRows` · `TableInsertCols` · `TableDeleteCols`; #457 `TableAppendEmptyRow` ·
    /// `TableInsertRows`), so the cells' grid addresses no
    /// longer match their original `<hp:tc>` XML. The HWPX serializer then rebuilds the `<hp:tr>` rows
    /// from each cell's ORIGINAL `<hp:tc>` (byte-verbatim body) with re-addressed
    /// `cellAddr`/`cellSpan`/`cellSz`, instead of the per-cell patch (stale addresses) or the lossy
    /// whole-table re-emit. Parsed/lifted tables leave it false.
    pub structure_edited: bool,
    /// EXPORT PROVENANCE (#457, never serialized itself): the net HWPUNIT height row-structure ops
    /// added (+, `TableAppendEmptyRow`/`TableInsertRows`) or removed (−,
    /// `TableDeleteRows`) since parse. The structural re-emit ([`Table::structure_edited`]) patches the
    /// table's `<hp:sz height>` as ORIGINAL + this delta — the stored attribute does not always equal
    /// the sum of the derived per-row floors, so re-summing would rewrite an untouched table's height.
    pub height_delta: i64,
    /// EXPORT ONLY: the paragraph shape of the `<hp:p>` that HOLDS this table when the serializer
    /// synthesizes that wrapper (a table an op inserted — `InsertTableAt`, #440). `None` = the legacy
    /// section-fallback `paraPrIDRef` (parsed tables keep their original holder byte-verbatim and never
    /// read this). Fixed at insert time, so the holder's look does not depend on what else was edited.
    pub holder_para_shape: Option<usize>,
    /// EXPORT ONLY (#696): the char shape of that wrapper's run — with [`Table::holder_para_shape`] it sets
    /// the spacing of the line the table stands in. `None` = the section's last `charPrIDRef` (legacy).
    pub holder_char_shape: Option<usize>,
    /// EXPORT ONLY (#441): `<hp:pos treatAsChar>` for a table the serializer synthesizes. `None` = the
    /// legacy `"1"`; parsed tables keep their original `<hp:pos>` byte-verbatim and never read this.
    pub treat_as_char: Option<bool>,
    /// Floating placement for a table that sits in front of / behind the text (#467 export, #544
    /// layout) — `<hp:tbl textWrap zOrder>` + the table's own `<hp:pos>` offsets. `None` = inline
    /// (`<hp:pos treatAsChar="1">` on export) or a table in the text flow.
    /// The .hwp lift and the HWPX parser fill it only for `IN_FRONT_OF_TEXT`/`BEHIND_TEXT` tables —
    /// those take no flow space in Hancom, so emitting them inline pushed the text down (기안문 직인
    /// box → 빈 둘째 쪽). Non-inline `TOP_AND_BOTTOM`/`SQUARE` tables are deliberately left `None` for
    /// now (they ship as inline and lay out in the flow, which is nearly the same).
    /// LAYOUT READS THIS (#544, `hwp_typeset::table_floats_over_text`): such a table takes no flow height
    /// and is drawn at its `<hp:pos>` against its host paragraph, whose line it leaves in place.
    pub float_placement: Option<TableFloat>,
    /// EXPORT ONLY: `textWrap` and `<hp:pos>` of a binary `.hwp` table that stands in the text flow without being
    /// 글자처럼 취급 (`TOP_AND_BOTTOM`, `SQUARE`, …), so the converted file anchors it to its paragraph the same way.
    /// Layout does not read it: the reopened file's own `<hp:pos>` decides.
    pub flow_placement: Option<TableFloat>,
    /// EXPORT ONLY: where a binary `.hwp` table stands in its host paragraph — the block before it, or before the
    /// other tables of that paragraph — as the count of text characters (U+FFFC excepted) ahead of it. Set when that
    /// paragraph also has text or a second table, so the converted file keeps them in one `<hp:p>`, in order. `None` =
    /// the table is alone in its paragraph, or the paragraph is not known.
    pub host_offset: Option<usize>,
    /// EXPORT ONLY: `<hp:tbl pageBreak>` of a binary `.hwp` table. `None` = `CELL`.
    pub page_break: Option<TablePageBreak>,
    /// EXPORT (#483 `SetTableProps`): placement attributes an op set explicitly. The HWPX writer applies
    /// them to the emitted `<hp:tbl pageBreak repeatHeader>` / the table's own `<hp:pos treatAsChar>` —
    /// patched onto the original bytes for a parsed table, at emission for a synthesized or re-emitted
    /// one. Layout does not read this (a reopened document's parser derives the render fields).
    pub props_override: TablePropsPatch,
    /// Per-column widths (HWPUNIT), `cols` entries — for faithful column proportions on render.
    /// Empty when unknown (then the renderer falls back to auto-layout).
    pub col_widths: Vec<HwpUnit>,
    /// Per-row MINIMUM height OVERRIDE (HWPUNIT), `rows` entries — a user-set row height (드래그로 행
    /// 높이 조정). EMPTY = every row sizes to its content (the default; the parser never fills this, so
    /// existing docs/layout/oracle are unaffected). A slot of `0` means "that row stays content-sized";
    /// a slot `> 0` is honored as a FLOOR (`max(content, override)`) in the typesetter
    /// (`hwp_typeset::apply_row_overrides`). Honored by the own-render surface, the PDF export (both go
    /// through `place_doc`), the HTML export (`data-rowh` → per-row `min-height`), AND the HWPX
    /// serializer (issue 054, F2): `<hp:cellSz>` re-emits these stored heights so a reopened
    /// conversion lifts back the SAME floors (round-trip pagination stability).
    pub row_heights: Vec<HwpUnit>,
    /// RENDER-IR ONLY (never serialized directly — HWPX export emits `noAdjust="1"` when set):
    /// this table declared `<hp:tbl noAdjust="1">` or came from a binary `.hwp` table with saved
    /// row heights.
    ///
    /// #613 — Hancom PDF measurements (18 pairs · 798 cells) show Hancom treats declared
    /// `noAdjust="1"` row heights as a **floor**: rows keep the declared height when content fits
    /// and grow to content when it overflows. Accordingly the typesetter (`floor_row_heights`)
    /// uses [`Table::row_heights`] as a floor for HWPX `noAdjust="1"` tables without stored lines —
    /// growing a row only where a painting line or nested table would otherwise fall outside the
    /// declared box — and keeps exact height clamping only for:
    /// 1. `.hwp` tables carrying [`Cell::stored_line_extent`] (where [`Table::grow_fixed_rows`]
    ///    owns Hancom's stored-line growth rule, #537), and
    /// 2. tables whose row heights the user explicitly edited (`geometry_edited && !col_widths_edited`).
    pub fixed_row_heights: bool,
    /// RENDER-IR ONLY (never serialized): the stored `<hp:cellSz height>` floor for an AUTO-FIT
    /// (`noAdjust="0"`) HWPX table — `rows` entries, or EMPTY for fixed/lift/synth tables. The HWPX
    /// parser records this SEPARATELY from `row_heights` (which stays content-driven for auto-fit so the
    /// round-trip codec is unaffected) so the app can offer two faithful readings of a lossy hwp→hwpx
    /// conversion WITHOUT touching the round-trip bytes: FAITHFUL (mirror Hancom — floor rows to these
    /// stored heights, `hwp_model::normalize::apply_faithful_table_heights`) vs 레이아웃 정리 (recover
    /// the .hwp look — content-fit, `content_fit_autofit_tables`). Non-empty ONLY for HWPX auto-fit
    /// tables, so those helpers use its presence to target exactly them. Never round-trips: an unedited
    /// table re-emits via `src_span` verbatim, so this never reaches saved bytes.
    pub stored_row_heights: Vec<HwpUnit>,
    /// RENDER-IR ONLY (#537): the height Hangul stored for this table OBJECT (HWP5 common-object height),
    /// set by the `.hwp` readers for a 글자처럼 취급 (treat-as-char) table. Hangul writes the height it
    /// actually drew there (the total, also for a table running over several pages), which can exceed
    /// the stored row heights (rows grown to their lines). See [`Table::grow_fixed_rows`] for when it
    /// caps the growth. `None` for HWPX and floating tables.
    pub stored_object_height: Option<HwpUnit>,
    /// The height Hangul drew this one-row table at when it is less than the row's own (the object height of a table that is
    /// not 글자처럼 취급). At the foot of a page Hangul lowers such a row to what is left when its text still fits,
    /// instead of moving the table: every one-row table of the public corpus saved lower than its cells whose lines do
    /// not run on to a next page (8 of 8) holds them all. `None` for a table drawn at its rows' height or over pages.
    pub page_foot_height: Option<HwpUnit>,
    /// 「크기 고정」 — `<hp:sz protect="1">`. Hangul keeps a locked table at its saved size: a row stays at its
    /// declared height even where a cell holds more lines than fit, while the same cell in an unlocked
    /// table grows its row. The saved table heights of the public corpus say so (343 HWPX files: every
    /// locked table whose cells need more than their rows is saved at the sum of its declared rows — 11 of
    /// 11 — and no unlocked table in its host line is — 0 of 507), and so do two Hancom PDFs of such
    /// tables. The typesetter reads the declared heights as floors (`declared_floor_rows`): it still grows
    /// a row where this engine would otherwise drop ink.
    pub size_locked: bool,
    /// True once an OP changed `col_widths`/`row_heights` (표 열너비/행높이 편집) — distinct from the
    /// geometry the HWPX parser now fills from the original `<hp:cellSz>` (issue #196 Batch C). The
    /// HWPX serializer gates its per-cell in-place surgery on `!geometry_edited`: a table whose geometry
    /// is the ORIGINAL (parse-populated) still re-emits untouched sibling cells byte-verbatim, while a
    /// genuinely resized table falls back to a whole-table re-emit (which applies the new geometry).
    /// Parsed/lifted tables leave this false; only [`crate`]-level geometry ops set it.
    pub geometry_edited: bool,
    /// #537: true once `SetTableColWidths` changed the column widths — lines wrap at the column width,
    /// so every cell's stored lines are stale ([`Table::cell_lines_stale`]). Column insert/delete do not
    /// set it: they mark the cells they move or resize dirty instead (every cell when the table's widths
    /// are known). A row-height edit sets [`Table::geometry_edited`] but not this.
    pub col_widths_edited: bool,
    /// RENDER-IR ONLY (never serialized): an op set this table's row heights explicitly
    /// (`SetTableRowHeights`). Independent of [`Table::col_widths_edited`] — a row-height edit made
    /// after a column-width edit still pins a fixed-height table's rows (#613).
    pub row_heights_edited: bool,
    /// RENDER-IR ONLY (#645, never serialized): an op may have changed this table's cell widths without
    /// [`Table::col_widths_edited`] — a column inserted or deleted, the page layout (body width) changed.
    /// See [`Table::widths_reflowed`].
    pub lines_reflowed: bool,
    /// RENDER-IR ONLY (#647, never serialized): this 글자처럼 취급(treat-as-char) table sits in the SAME host
    /// line as the table right before it — one `<hp:p>` holds both (HWPX block order `[표, 표, 호스트]`). Hangul
    /// lays such tables side by side on that line when they fit its width. Set by the HWPX parser for every
    /// inline table after the first in a top-level host paragraph; `false` everywhere else.
    pub shares_host_line: bool,
    /// RENDER-IR ONLY (#647, never serialized): this table sits in its TOP-LEVEL host paragraph's line
    /// (`<hp:pos treatAsChar="1"`, not floating). Hangul's line box for it is `표 높이 + 바깥 위 · 아래 여백`.
    pub in_host_line: bool,
    /// RENDER-IR ONLY (never serialized): this 글자처럼 취급(treat-as-char) table starts on a line BELOW the
    /// visible text of its host paragraph (`글 … [표]` — the table did not fit beside the text), and no visible
    /// text follows it. The blocks stay `[표…, 호스트]`; the typesetter lays the host's text first, in the
    /// section and in a cell. Set by the HWPX parser from Hangul's stored lines, or from the widths when the
    /// paragraph carries none.
    pub below_host_text: bool,
    /// RENDER-IR ONLY (never serialized): `<hp:pos vertOffset>` (HWPUNIT) when this table is an
    /// anchored `TOP_AND_BOTTOM` flow object (`treatAsChar="0"`, `textWrap="TOP_AND_BOTTOM"`,
    /// `vertRelTo="PARA"`). `None` for inline (`treatAsChar="1"`), overlay-floating
    /// (`float_placement`), or non-PARA tables.
    pub para_anchor_vert_offset: Option<HwpUnit>,
    /// RENDER-IR ONLY (#647, never serialized): Hangul stored the host line of this table
    /// (`<hp:linesegarray>` on the host paragraph) — [`Table::source_anchor_spacing_after`] is that line's
    /// spacing (even when 0). `false` with [`Table::in_host_line`] = the host paragraph carries no stored line
    /// (a section-definition paragraph a non-Hangul writer left uncached, a converted file); the typesetter
    /// then derives the spacing from the host's paragraph shape the way Hangul does.
    pub host_line_stored: bool,
    /// RENDER-IR ONLY (#647, never serialized): the text Hangul lays on the shared host line between the table
    /// before this one and this one (`<hp:t>` in the same run, usually spaces). Hangul draws it as glyphs, so a
    /// side-by-side table starts that far to the right. Set by the HWPX parser on [`Table::shares_host_line`]
    /// tables; empty everywhere else.
    pub host_line_lead: String,
    /// Outer vertical margins (바깥 여백, HWPUNIT) above/below the table object — the gap HWP keeps
    /// between a table and its neighbours. Lifted from the binary; 0 when unknown. Without these,
    /// consecutive tables abut with no breathing room (the "tables stuck together" artifact).
    pub outer_margin_top: HwpUnit,
    pub outer_margin_bottom: HwpUnit,
    /// RENDER-IR ONLY (never serialized): the authored gap Hangul keeps after the pure paragraph that
    /// hosts this table. The host itself remains a zero-height anchor; this field preserves only its
    /// positive stored line-spacing evidence. Binary HWP5: the strict first-party HWP5 parser owns the
    /// value (`PARA_LINE_SEG.line_spacing`) and production may copy it into an rhwp-base document only
    /// after a fail-closed table-topology check. HWPX (#643): the parser reads the host's first stored
    /// `<hp:lineseg spacing>` when the table sits in that line (`treatAsChar="1"`, not floating) and the
    /// host is a top-level paragraph. Files without stored lines, cell hosts and synthesized tables leave it
    /// at zero.
    pub source_anchor_spacing_after: HwpUnit,
    /// `[start, end)` byte range of this TOP-LEVEL `<hp:tbl>…</hp:tbl>` within
    /// `Section.provenance.raw` (set by the HWPX parser only) — lets the serializer re-emit a
    /// dirty table IN PLACE at its original anchor instead of appending it at the section end
    /// (issue 057). `None` ⇒ synthesized/lifted table (no original XML to anchor to) → the
    /// legacy append path. Export provenance only — render/equality ignore it.
    pub src_span: Option<(usize, usize)>,
    /// Outer horizontal margins (바깥 여백 좌/우, HWPUNIT) — captured for faithful HWPX re-emission
    /// (`<hp:outMargin>`); the typesetter doesn't consume these yet (issue 054, F2). 0 when unknown.
    pub outer_margin_left: HwpUnit,
    pub outer_margin_right: HwpUnit,
    /// Table-default cell inner padding `[left, right, top, bottom]` (안쪽 여백, HWPUNIT — HWPX
    /// `<hp:inMargin>`). A cell WITHOUT its own [`Cell::padding`] uses this. `None` = unknown (an
    /// editor-inserted table): the serializer emits the legacy 510/141 defaults, byte-stable with
    /// pre-F2 output. (issue 054, F2 — replaces the hardcoded 510/141.)
    pub padding: Option<[HwpUnit; 4]>,
    /// Table OUTLINE borders `[left, right, top, bottom]` from the table's own borderFill (표 외곽
    /// 테두리 — HWPX `<hp:tbl borderFillIDRef>`). Captured for faithful re-emission; `[None; 4]` =
    /// unknown (serializer falls back to reusing an existing table borderFill, the pre-F2 behavior).
    pub borders: [Option<CellEdge>; 4],
    pub provenance: Provenance,
    pub passthrough: Passthrough,
    pub dirty: Dirty,
}

/// Source-neutral table caption position.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TableCaptionPosition {
    Left,
    Right,
    Top,
    #[default]
    Bottom,
}

/// Floating object placement as OWPML writes it (`<hp:pos>` + `textWrap`/`zOrder`). Tokens are the
/// OWPML attribute values (`IN_FRONT_OF_TEXT`, `PARA`, `COLUMN`, `TOP`, `LEFT`, …); offsets are
/// HWPUNIT, relative to `vert_rel_to`/`horz_rel_to`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TableFloat {
    pub text_wrap: String,
    pub vert_rel_to: String,
    pub horz_rel_to: String,
    pub vert_align: String,
    pub horz_align: String,
    pub vert_offset: HwpUnit,
    pub horz_offset: HwpUnit,
    pub z_order: i32,
}

/// `<hp:tbl pageBreak>` — how a table may split at a page boundary (#483).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TablePageBreak {
    /// `NONE` — never split.
    None,
    /// `TABLE` — split between rows.
    Table,
    /// `CELL` — split between rows, and inside a row taller than the page.
    Cell,
}

impl TablePageBreak {
    /// The OWPML attribute token.
    pub fn token(self) -> &'static str {
        match self {
            TablePageBreak::None => "NONE",
            TablePageBreak::Table => "TABLE",
            TablePageBreak::Cell => "CELL",
        }
    }
}

/// #483 — table placement attributes an op set explicitly (`SetTableProps`); `None` = keep.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TablePropsPatch {
    /// `<hp:pos treatAsChar>` — 글자처럼 취급.
    pub treat_as_char: Option<bool>,
    pub page_break: Option<TablePageBreak>,
    /// `<hp:tbl repeatHeader>` — 제목 행 반복.
    pub repeat_header: Option<bool>,
}

impl TablePropsPatch {
    /// True when the patch changes nothing.
    pub fn is_empty(&self) -> bool {
        *self == TablePropsPatch::default()
    }

    /// `self` with every `Some` field of `later` laid over it.
    pub fn overlay(&self, later: &TablePropsPatch) -> TablePropsPatch {
        TablePropsPatch {
            treat_as_char: later.treat_as_char.or(self.treat_as_char),
            page_break: later.page_break.or(self.page_break),
            repeat_header: later.repeat_header.or(self.repeat_header),
        }
    }
}

/// A table caption expressed in ordinary document blocks. `spacing` is the gap between caption and
/// table; `width` is the side-caption lane width, while `max_width` bounds top/bottom text flow.
#[derive(Clone, Debug, Default)]
pub struct TableCaption {
    pub position: TableCaptionPosition,
    pub blocks: Vec<Block>,
    pub spacing: HwpUnit,
    pub width: HwpUnit,
    pub max_width: HwpUnit,
    pub include_margin: bool,
}

/// The vertical padding (HWPUNIT, top + bottom) the typesetter gives a table cell that declares none.
/// Shared so the HWPX writer's #537 row growth uses the same value as layout.
pub const CELL_PAD_DEFAULT: f64 = 280.0;

/// What a new table gets when nothing says otherwise: each row's height and the cells' margins (left, right,
/// top, bottom), HWPUNIT. The insert ops put them in the model and the HWPX writer falls back to the same
/// numbers, so a table is drawn as it will reopen (#696).
pub const NEW_TABLE_ROW_HEIGHT: HwpUnit = 2200; // ~7.7mm
pub const NEW_TABLE_PADDING: [HwpUnit; 4] = [510, 510, 141, 141];

/// #537 — the stored extent of a cell's lines from its stored `(vertical position, line height)` pairs, in
/// order (positions run on across the cell's paragraphs): the last line's bottom minus the first line's
/// top. When every line sits at one position (a file that leaves positions unfilled) the bare heights are
/// summed instead. `None` when there are no lines. Shared by the `.hwp` readers ([`Cell::stored_line_extent`]).
pub fn stored_line_extent(lines: impl IntoIterator<Item = (i64, i64)>) -> Option<HwpUnit> {
    let lines: Vec<(i64, i64)> = lines.into_iter().collect();
    let (&(first_pos, _), &(last_pos, last_height)) = (lines.first()?, lines.last()?);
    let extent = if lines.len() == 1 || last_pos > first_pos {
        last_pos + last_height - first_pos
    } else {
        lines.iter().map(|&(_, height)| height).sum()
    };
    HwpUnit::try_from(extent.max(0)).ok()
}

/// The row heights the stored cell heights imply, from `(row, row span, height)` of each cell; 0 = nothing sizes the
/// row. A file stores no row heights of its own.
///
/// 1. a one-row cell gives its row's height;
/// 2. a merged cell whose rows are all known but one gives that one what is left, until no cell settles another row;
/// 3. what a merged cell still lacks goes to the last row it covers without a height, else to its last row — not evenly,
///    which would raise its short rows to the average (#074).
pub fn rows_from_cell_heights(
    cells: impl IntoIterator<Item = (usize, usize, HwpUnit)>,
    rows: usize,
) -> Vec<HwpUnit> {
    let mut heights: Vec<HwpUnit> = vec![0; rows];
    let mut merged: Vec<(std::ops::Range<usize>, HwpUnit)> = Vec::new();
    for (row, span, height) in cells {
        if row >= rows || height <= 0 {
        } else if span <= 1 {
            heights[row] = heights[row].max(height);
        } else {
            merged.push((row..(row + span).min(rows), height));
        }
    }
    merged.sort_by_key(|(covers, _)| covers.len());
    let lacking = |heights: &[HwpUnit], covers: &std::ops::Range<usize>, height: HwpUnit| {
        height.saturating_sub(heights[covers.clone()].iter().sum())
    };
    let mut settled = true;
    while std::mem::take(&mut settled) {
        for (covers, height) in &merged {
            let mut open = covers.clone().filter(|&r| heights[r] == 0);
            let (Some(row), None) = (open.next(), open.next()) else {
                continue;
            };
            let left = lacking(&heights, covers, *height);
            if left > 0 {
                heights[row] = left;
                settled = true;
            }
        }
    }
    for (covers, height) in &merged {
        let left = lacking(&heights, covers, *height);
        if left > 0 {
            let row = covers
                .clone()
                .rev()
                .find(|&r| heights[r] == 0)
                .unwrap_or(covers.end - 1);
            heights[row] += left;
        }
    }
    heights
}

/// True when any block in a cell's body tree is edited — the cell's CONTENT was replaced or changed.
/// The HWPX writer rebuilds such a cell's body (its paragraphs lose their `<hp:linesegarray>`); a cell
/// dirty only at the cell level (a shade change) keeps its body byte-verbatim.
pub fn cell_content_dirty(blocks: &[Block]) -> bool {
    blocks.iter().any(|b| match b {
        Block::Paragraph(p) => p.dirty.is_dirty(),
        Block::Table(t) => {
            t.dirty.is_dirty()
                || t.cells
                    .iter()
                    .any(|c| c.dirty.is_dirty() || c.content_dirty())
        }
    })
}

/// #645 — clear [`Paragraph::stored_lines`] wherever Hangul's stored lines no longer hold after edits,
/// by the same rule the HWPX writer follows when it decides which cell bodies keep their
/// `<hp:linesegarray>` — so a document reopened after saving lays out as it did before saving:
///
/// - a table whose cell widths may have changed ([`Table::widths_reflowed`]) — every stored line in it
///   (nested tables too); the writer drops the whole table's `<hp:linesegarray>`;
/// - an edited top-level table, at the table the writer patches ([`Table::inplace_target`]): all of it
///   when the writer rewrites it whole ([`Table::rewrites_whole`]); else in each cell whose content was
///   edited ([`cell_content_dirty`]) the cell's own paragraphs and the nested tables that carry an edit
///   (rebuilt), while an untouched nested table keeps its lines (written byte-verbatim). A cell changed
///   only at the cell level (shade) and every other cell keep theirs.
///
/// `blocks` is a section's top-level blocks. Run after every op (`hwp_ops::apply`).
pub fn drop_stale_stored_lines(blocks: &mut [Block]) {
    for block in blocks {
        let Block::Table(t) = block else { continue };
        // The writer drops the whole top-level table's `<hp:linesegarray>` when it or any table inside it was
        // reflowed — edited or not (a column edit in a nested table of an ordinary grid included).
        if table_subtree_reflowed(t) {
            clear_table_stored_lines(t);
            continue;
        }
        if !table_any_dirty(t) {
            // Untouched: written byte-verbatim.
            continue;
        }
        let into_inner = !std::ptr::eq(t.inplace_target(), &*t);
        if into_inner {
            if let Some(inner) = sole_nested_table_mut(t) {
                drop_in_target(inner);
            }
        } else {
            drop_in_target(t);
        }
    }
}

fn table_any_dirty(t: &Table) -> bool {
    t.dirty.is_dirty() || t.cells.iter().any(|c| c.any_dirty())
}

/// #645 — this table or any table inside it was reflowed ([`Table::widths_reflowed`]).
pub fn table_subtree_reflowed(t: &Table) -> bool {
    t.widths_reflowed()
        || t.cells.iter().any(|c| {
            c.blocks
                .iter()
                .any(|b| matches!(b, Block::Table(nt) if table_subtree_reflowed(nt)))
        })
}

fn sole_nested_table_mut(t: &mut Table) -> Option<&mut Table> {
    let cell = t
        .cells
        .iter_mut()
        .find(|c| c.active && c.row == 0 && c.col == 0)?;
    cell.blocks.iter_mut().find_map(|b| match b {
        Block::Table(nt) => Some(nt),
        Block::Paragraph(_) => None,
    })
}

fn drop_in_target(t: &mut Table) {
    if t.widths_reflowed() || t.rewrites_whole() {
        clear_table_stored_lines(t);
        return;
    }
    for cell in &mut t.cells {
        if !cell.any_dirty() {
            continue;
        }
        if cell.own_dirty() {
            if !cell.content_dirty() {
                continue;
            }
            for b in &mut cell.blocks {
                match b {
                    Block::Paragraph(p) => p.stored_lines.clear(),
                    Block::Table(nt) => {
                        nt.forget_host_line();
                        if table_any_dirty(nt) {
                            clear_table_stored_lines(nt);
                        }
                    }
                }
            }
            cell.source_page_segments = 0;
        } else {
            // Only nested table(s) inside this clean cell were edited: when every dirty nested
            // table carries a source span, the HWPX writer patches each nested table in place,
            // leaving this cell's own paragraphs and untouched nested cells verbatim (#479).
            let all_spanned = cell.blocks.iter().all(|b| match b {
                Block::Table(nt) if table_any_dirty(nt) => nt.src_span.is_some(),
                _ => true,
            });
            if all_spanned {
                for b in &mut cell.blocks {
                    if let Block::Table(nt) = b {
                        if table_any_dirty(nt) {
                            drop_in_target(nt);
                        }
                    }
                }
            } else {
                for b in &mut cell.blocks {
                    match b {
                        Block::Paragraph(p) => p.stored_lines.clear(),
                        Block::Table(nt) => {
                            nt.forget_host_line();
                            if table_any_dirty(nt) {
                                clear_table_stored_lines(nt);
                            }
                        }
                    }
                }
                cell.source_page_segments = 0;
            }
        }
    }
}

/// [`Table::below_host_text`] of a paragraph without stored lines (edited since, or written by another tool): the mark
/// is cleared when the table may share the last line of the text before it. A text ending in a forced break always puts
/// the table on the next line. Otherwise the widths decide, without fonts: every character is taken at its narrowest
/// ([`least_advance`]), so the mark stays only where the table surely goes to the next line. Of a text longer than a
/// line only the table's own width is known to matter.
///
/// Shared by the HWPX reader and the op bus (`hwp_ops::apply`): what an edit leaves on screen is what the saved file
/// opens as.
pub fn settle_unstored_host_text(doc: &mut SemanticDoc) {
    let (sections, chars) = (&mut doc.sections, &doc.char_shapes);
    for sec in sections {
        let page = &sec.page;
        let width = page.width - page.margin_left - page.margin_gutter.max(0) - page.margin_right;
        settle_unstored_in(&mut sec.blocks, width, chars);
    }
}

fn settle_unstored_in(blocks: &mut [Block], line_width: i32, chars: &[CharShape]) {
    for i in 0..blocks.len() {
        let (before, rest) = blocks.split_at_mut(i);
        match &mut rest[0] {
            Block::Paragraph(host) => {
                let first = before
                    .iter()
                    .rposition(|b| !stands_below(b, host))
                    .map_or(0, |k| k + 1);
                let tables = &mut before[first..];
                let stored = |b: &Block| matches!(b, Block::Table(t) if t.host_line_stored);
                host.table_on_last_line = !tables.is_empty()
                    && (tables.iter().any(stored)
                        || leaves_no_room(host, tables, line_width, chars));
                if !host.table_on_last_line {
                    for b in tables {
                        if let Block::Table(t) = b {
                            t.below_host_text = false;
                        }
                    }
                }
            }
            Block::Table(t) => {
                let table_padding = t.padding.unwrap_or(NEW_TABLE_PADDING);
                for c in &mut t.cells {
                    let [left, right, ..] = c.padding.unwrap_or(table_padding);
                    if let Some(width) = c.width {
                        settle_unstored_in(&mut c.blocks, width - left - right, chars);
                    }
                }
            }
        }
    }
}

/// `b` is a table of `host` marked to start below its text ([`Table::below_host_text`]).
fn stands_below(b: &Block, host: &Paragraph) -> bool {
    let span = (host.source.as_ref().map(|s| s.span)).or(host.cell_source.as_ref().map(|s| s.span));
    matches!((b, span), (Block::Table(t), Some((from, to)))
        if t.below_host_text
            && t.treat_as_char != Some(false)
            && t.para_anchor_vert_offset.is_none()
            && t.float_placement.is_none()
            && t.src_span.is_some_and(|(a, z)| from <= a && z <= to))
}

/// Whether the first of `tables` has no room beside the text of `host`.
fn leaves_no_room(
    host: &Paragraph,
    tables: &[Block],
    line_width: i32,
    chars: &[CharShape],
) -> bool {
    let mut last_line: Vec<(char, i32)> = Vec::new(); // what follows the last forced break, with its least advance
    let mut breaks = false;
    for run in &host.runs {
        let shape = chars.get(run.char_shape);
        for inline in &run.content {
            let Inline::Text(text) = inline else { continue };
            for ch in text.chars() {
                if ch == '\n' {
                    last_line.clear();
                    breaks = true;
                } else {
                    last_line.push((ch, least_advance(ch, shape)));
                }
            }
        }
    }
    let table = tables.iter().find_map(|b| match b {
        Block::Table(t) => Some(
            t.col_widths.iter().sum::<i32>()
                + t.outer_margin_left.max(0)
                + t.outer_margin_right.max(0),
        ),
        Block::Paragraph(_) => None,
    });
    let Some(table) = table else {
        return false; // the table is gone, or no longer in the line
    };
    let Some(end) = last_line.iter().rposition(|(ch, _)| !ch.is_whitespace()) else {
        return breaks;
    };
    let start = last_line
        .iter()
        .position(|(ch, _)| !ch.is_whitespace())
        .unwrap_or(0);
    let text: i32 = last_line[start..=end].iter().map(|(_, w)| w).sum();
    let needs = if text > line_width {
        last_line[end].1
    } else {
        text
    };
    table + needs > line_width
}

/// The least a character takes on its line (HWPUNIT): Hangul · Hanja · full-width forms 85 % of the letter size (the
/// narrowest Hangul faces), the rest half of it, with the shape's 장평 and 자간. An unset size is 10pt, as in the
/// typesetter.
fn least_advance(ch: char, shape: Option<&CharShape>) -> i32 {
    let size = shape.map(|s| s.height).filter(|h| *h > 0).unwrap_or(1000);
    let wide = matches!(ch, '\u{1100}'..='\u{11ff}' | '\u{3130}'..='\u{318f}' | '\u{ac00}'..='\u{d7a3}'
        | '\u{3400}'..='\u{9fff}' | '\u{ff01}'..='\u{ff60}');
    let ratio = shape.map_or(100, |s| match s.ratio.0[0] {
        0 => 100,
        r => i32::from(r),
    });
    let spacing = shape.map_or(0, |s| i32::from(s.spacing.0[0]));
    let face = if wide { 85 } else { 50 };
    (size * face / 100 * ratio / 100 + size * spacing / 100).max(0)
}

/// Clear every [`Paragraph::stored_lines`] in a table (nested tables included), and the page count
/// ([`Cell::source_page_segments`]) that was read off them.
pub fn clear_table_stored_lines(t: &mut Table) {
    for cell in &mut t.cells {
        cell.source_page_segments = 0;
        for b in &mut cell.blocks {
            match b {
                Block::Paragraph(p) => p.stored_lines.clear(),
                Block::Table(nt) => {
                    nt.forget_host_line();
                    clear_table_stored_lines(nt);
                }
            }
        }
    }
}

impl Table {
    /// The line 한/글 stored for this table's host paragraph goes from the file with an edit of that paragraph (or of
    /// the cell it stands in).
    pub fn forget_host_line(&mut self) {
        if self.src_span.is_some() {
            self.host_line_stored = false;
            self.source_anchor_spacing_after = 0;
        }
    }

    /// Whether the first row repeats at the top of every continuation page. OWPML's `repeatHeader`
    /// repeats the 제목 행 — rows of 제목 셀 (`<hp:tc header="1">`): a source table whose first row holds
    /// no title cell repeats nothing in Hangul (rhwp: `repeat_header && has_header_cells`). Read live,
    /// so a row edit (deleting the title row) moves the answer with the cells. Tables without
    /// title-cell data ([`Table::title_cells_known`] false) follow the property alone.
    pub fn repeats_first_row(&self) -> bool {
        self.repeat_first_row
            && (!self.title_cells_known
                || self
                    .cells
                    .iter()
                    .any(|c| c.active && c.row == 0 && c.header))
    }

    /// #537 — grow this fixed-height table's rows (`rows`: the row heights so far, one per row) where a
    /// cell needs more. Two claims, applied in this order:
    ///
    /// 1. an unedited cell needs its stored lines ([`Table::stored_lines_need`]); the growth from these
    ///    is capped at Hangul's stored object height ([`Table::stored_object_height`]);
    /// 2. a cell whose stored lines are stale ([`Table::cell_lines_stale`] — the cell or anything in it
    ///    was edited, or the table's column widths changed) needs `laid_out(i)`, its laid-out content,
    ///    on top of the capped rows.
    ///
    /// A one-row cell raises its row; a row-spanning cell adds only its shortfall to the last row it
    /// covers (narrower spans first), only when every row it covers has a stored height. Rows without a
    /// stored height (`row_heights[r] <= 0`) are left alone. No-op unless `fixed_row_heights`.
    /// Shared by the typesetter (laid-out rows) and the HWPX writer, which bakes claim 1 into a `.hwp` →
    /// HWPX conversion (it does no layout, so it passes `|_| 0.0`) — both grow the same rows by the
    /// same rule. `default_pad`: the vertical padding of a cell that declares none ([`CELL_PAD_DEFAULT`]).
    pub fn grow_fixed_rows(
        &self,
        rows: &mut [f64],
        default_pad: f64,
        laid_out: impl Fn(usize) -> f64,
    ) {
        if !self.fixed_row_heights || self.row_heights.len() != rows.len() {
            return;
        }
        let before: Vec<f64> = rows.to_vec();
        // The cap's cut is set by the table as Hangul saved it (every cell's stored lines, edited or
        // not), so an edit in one cell leaves the other rows where they were.
        let mut as_saved = before.clone();
        self.raise_rows(&mut as_saved, |i| self.saved_lines_need(i, default_pad));
        let keep = self.stored_object_height_keep(&before, &as_saved);
        self.raise_rows(rows, |i| self.stored_lines_need(i, default_pad));
        if keep < 1.0 {
            for (row, base) in rows.iter_mut().zip(&before) {
                *row = base + (*row - base) * keep;
            }
        }
        self.raise_rows(rows, |i| {
            if self.cell_lines_stale(i) {
                laid_out(i)
            } else {
                0.0
            }
        });
    }

    fn raise_rows(&self, rows: &mut [f64], wants: impl Fn(usize) -> f64) {
        let fixed = |r: usize| self.row_heights.get(r).is_some_and(|&h| h > 0);
        for (i, c) in self.cells.iter().enumerate() {
            if c.active && c.row_span.max(1) == 1 && c.row < rows.len() && fixed(c.row) {
                rows[c.row] = rows[c.row].max(wants(i));
            }
        }
        let mut spans: Vec<usize> = (0..self.cells.len())
            .filter(|&i| {
                let c = &self.cells[i];
                c.active && c.row_span.max(1) > 1 && c.row < rows.len()
            })
            .collect();
        spans.sort_by_key(|&i| self.cells[i].row_span);
        for i in spans {
            let c = &self.cells[i];
            let end = (c.row + c.row_span.max(1)).min(rows.len());
            if !(c.row..end).all(fixed) {
                continue;
            }
            let sum: f64 = rows[c.row..end].iter().sum();
            let want = wants(i);
            if want > sum {
                rows[end - 1] += want - sum;
            }
        }
    }

    /// #537 — a 글자처럼 취급 (treat-as-char) table never grows past the object height Hangul stored for
    /// it ([`Table::stored_object_height`] — what Hangul drew; for a table that runs over several pages
    /// it is still the total). Applies to the growth from stored lines only (an edited cell's laid-out
    /// need goes on top, see [`Table::grow_fixed_rows`]), and only when the object height is at least
    /// the stored row sum and every row has a stored height — a row sized by its content (height 0)
    /// has no stored value the writer could compare against, so the typesetter and the HWPX writer
    /// would cap differently. On 69 such tables of two forms the grown height matched it on 68; the
    /// one that did not grew 900 HWPUNIT more than Hangul and pushed a row onto an extra page.
    /// ⚠️ Assumption: the file stores only the table's total, so the cut is shared between the grown
    /// rows in proportion to their growth — the total (and so the page break) is Hangul's, a single
    /// row's height is not checked against Hangul. The share is set by the table as Hangul saved it
    /// (every cell's stored lines), so editing one cell leaves the other rows' share unchanged. ⚠️ The object height is what Hangul's desktop
    /// editor stored; a table whose object height equals the stored row sum is not grown at all.
    fn stored_object_height_keep(&self, before: &[f64], grown: &[f64]) -> f64 {
        let Some(cap) = self.stored_object_height.map(f64::from) else {
            return 1.0;
        };
        if self.row_heights.iter().any(|&h| h <= 0) {
            return 1.0;
        }
        let stored: f64 = before.iter().sum();
        let total: f64 = grown.iter().sum();
        if cap < stored || total <= cap || total <= stored {
            return 1.0;
        }
        (cap - stored) / (total - stored)
    }

    /// #645 — this table's cell widths may no longer be the ones the file was laid out at
    /// ([`Table::col_widths_edited`] or [`Table::lines_reflowed`]). Hangul's stored lines in its cells then
    /// no longer hold: [`drop_stale_stored_lines`] clears them and the HWPX writer drops the table's
    /// `<hp:linesegarray>` — the one rule both sides read.
    pub fn widths_reflowed(&self) -> bool {
        self.col_widths_edited || self.lines_reflowed
    }

    /// The HWPX writer patches THIS table itself (not only a nested one) when an op edited it directly:
    /// structure, geometry, any of its own cells, or any paragraph directly inside one of its cells.
    pub fn own_edit_dirty(&self) -> bool {
        self.structure_edited || self.geometry_edited || self.cells.iter().any(Cell::own_dirty)
    }

    /// The single nested table inside a 1×1 table's only cell — structurally, with no judgement on the
    /// paragraphs beside it (unlike [`Table::frame_inner`]).
    pub fn sole_nested_table(&self) -> Option<&Table> {
        if self.rows != 1 || self.cols != 1 {
            return None;
        }
        let cell = self
            .cells
            .iter()
            .find(|c| c.active && c.row == 0 && c.col == 0)?;
        let mut tables = cell.blocks.iter().filter_map(|b| match b {
            Block::Table(nt) => Some(nt),
            Block::Paragraph(_) => None,
        });
        let first = tables.next()?;
        tables.next().is_none().then_some(first)
    }

    /// The edited table the HWPX writer patches in place for this top-level table: itself when it was
    /// edited directly ([`Table::own_edit_dirty`]), else the 1×1 wrapper's sole nested table when that
    /// one carries the edit and its source span, else itself. (The writer also checks that the span
    /// still addresses a `<hp:tbl>` in the section XML.)
    pub fn inplace_target(&self) -> &Table {
        if self.own_edit_dirty() {
            return self;
        }
        match self.sole_nested_table() {
            Some(inner) if inner.src_span.is_some() && table_any_dirty(inner) => inner,
            _ => self,
        }
    }

    /// The HWPX writer re-emits this edited table whole (every cell rebuilt from the model, no stored
    /// lines): not a row/column structure edit, and either its geometry was edited or no cell (direct
    /// or nested) is dirty (the per-cell / nested surgical lane needs at least one).
    pub fn rewrites_whole(&self) -> bool {
        !self.structure_edited && (self.geometry_edited || !self.cells.iter().any(Cell::any_dirty))
    }

    /// #537 — whether cell `i`'s stored lines no longer describe it: the cell or anything in it
    /// (recursively — a paragraph's format, a nested table) was edited, or the table's column widths
    /// changed ([`Table::col_widths_edited`] — lines wrap at the column width). A row-height edit
    /// alone leaves them valid.
    pub fn cell_lines_stale(&self, i: usize) -> bool {
        self.col_widths_edited || self.cells.get(i).is_some_and(Cell::any_dirty)
    }

    /// #537 — the height an UNEDITED cell's stored lines need: [`Cell::stored_line_extent`] plus its vertical
    /// padding (its own, else the table's, else `default_pad`). 0 when the cell stores no lines, or when
    /// the stored lines are stale ([`Table::cell_lines_stale`]).
    pub fn stored_lines_need(&self, i: usize, default_pad: f64) -> f64 {
        if self.cell_lines_stale(i) {
            return 0.0;
        }
        self.saved_lines_need(i, default_pad)
    }

    /// What cell `i`'s stored lines need as Hangul saved them, stale or not.
    fn saved_lines_need(&self, i: usize, default_pad: f64) -> f64 {
        let Some(c) = self.cells.get(i) else {
            return 0.0;
        };
        let Some(extent) = c.stored_line_extent else {
            return 0.0;
        };
        let pad = match c.padding.as_ref().or(self.padding.as_ref()) {
            Some(p) => (p[2].max(0) + p[3].max(0)) as f64,
            None => default_pad,
        };
        extent.max(0) as f64 + pad
    }

    /// The width of the table itself (HWPUNIT): its widest row by the widths the cells were stored with, else its columns
    /// together. `None` = not known (a table made without widths) — it takes the room it is given.
    pub fn own_width(&self) -> Option<HwpUnit> {
        let mut rows = vec![0i64; self.rows];
        let stored = !self.geometry_edited
            && self.cells.iter().filter(|c| c.active).all(|c| {
                let width = c.width.unwrap_or(0);
                let end = (c.row + c.row_span.max(1)).min(self.rows);
                for row in rows.iter_mut().take(end).skip(c.row) {
                    *row += i64::from(width);
                }
                width > 0
            });
        let widest = rows.into_iter().max().filter(|&w| stored && w > 0);
        let columns = || {
            (self.cols > 0
                && self.col_widths.len() == self.cols
                && self.col_widths.iter().all(|&w| w > 0))
            .then(|| self.col_widths.iter().map(|&w| i64::from(w)).sum())
        };
        widest
            .or_else(columns)
            .and_then(|w| HwpUnit::try_from(w).ok())
    }

    /// If this is a 1×1 "frame wrapper" whose single active cell holds exactly ONE multi-row nested table
    /// (plus only empty paragraphs), return that inner table. This is what actually gets RENDERED and
    /// EDITED (e.g. the 자가진단표 = a 17×3 grid wrapped in a 1×1). The render unwrap (hwp_typeset) AND the
    /// edit commands/ops resolve THROUGH this, so a click/double-click/edit on a nested cell targets the
    /// SAME table the renderer drew — without it, nested cells were un-editable (the edit op only saw the
    /// outer 1×1's single cell). `None` for any normal table.
    pub fn frame_inner(&self) -> Option<&Table> {
        if self.rows != 1 || self.cols != 1 || self.frame == Some(false) {
            return None;
        }
        let cell = self
            .cells
            .iter()
            .find(|c| c.active && c.row == 0 && c.col == 0)?;
        if self.frame == Some(true) {
            return self.sole_nested_table();
        }
        let mut inner: Option<&Table> = None;
        for b in &cell.blocks {
            match b {
                Block::Table(t) => {
                    if inner.is_some() {
                        return None; // two nested tables → not a simple wrapper
                    }
                    inner = Some(t);
                }
                Block::Paragraph(p) => {
                    let has_text = p.runs.iter().any(|r| {
                        r.content
                            .iter()
                            .any(|i| matches!(i, Inline::Text(s) if !s.trim().is_empty()))
                    });
                    if has_text {
                        return None; // real text beside the table → keep the whole cell
                    }
                }
            }
        }
        inner.filter(|t| t.rows > 1)
    }

    /// Mutable twin of [`frame_inner`] — the nested table to MUTATE when editing a frame-wrapper's cell.
    pub fn frame_inner_mut(&mut self) -> Option<&mut Table> {
        self.frame_inner()?; // the immutable borrow ends here, so the mutable walk below is fine (NLL)
        let cell = self
            .cells
            .iter_mut()
            .find(|c| c.active && c.row == 0 && c.col == 0)?;
        cell.blocks.iter_mut().find_map(|b| {
            if let Block::Table(t) = b {
                Some(t)
            } else {
                None
            }
        })
    }

    /// The table a click/edit at `(row, col)` should target: the inner table for a frame wrapper, else
    /// this table. Use everywhere a cell is read/edited so nested 자가진단표 cells become editable.
    pub fn edit_target(&self) -> &Table {
        self.frame_inner().unwrap_or(self)
    }

    /// Mutable [`edit_target`]. Two-phase (probe immutably, then re-borrow mutably) to satisfy the
    /// borrow checker — returning `self` in a `match self.frame_inner_mut()` arm would overlap borrows.
    pub fn edit_target_mut(&mut self) -> &mut Table {
        if self.frame_inner().is_some() {
            self.frame_inner_mut()
                .expect("frame_inner_mut agrees with frame_inner")
        } else {
            self
        }
    }
}

#[derive(Clone, Debug)]
pub struct Cell {
    pub row: usize,
    pub col: usize,
    pub row_span: usize,
    pub col_span: usize,
    pub blocks: Vec<Block>,
    /// Merge convention: covered cells are *deactivated* (span 1×1, size 0), not removed
    /// (matches Hancom/python-hwpx; a renderer must honor this).
    pub active: bool,
    /// Optional cell background shade (synthesized into a borderFill `fillBrush` on export).
    pub shade_color: Option<crate::types::Color>,
    /// Optional raster image used as the cell's borderFill brush. Render-only for binary HWP input:
    /// the image is fitted to the final cell box and painted behind borders/text. This is how Hancom
    /// templates implement decorative bands (for example the blue title rules in `modu-startup.hwp`);
    /// treating it as a normal inline image would reserve layout space and make it selectable.
    pub fill_image: Option<ImageRef>,
    /// Whether this cell draws a visible border box. Lifted from the cell's borderFill (false when
    /// all four edges are "선없음"). Default `true` keeps the legacy behavior for inserted/test cells
    /// (which want a normal border). A `false` cell is skipped by the renderer — this removes the
    /// spurious grid lines on borderless cells (e.g. the section-header banner's filler cell, spacer
    /// cells) that made the own render look like a plain table instead of the original's clean band.
    ///
    /// NOTE: when `borders` carries per-edge styles (lifted from the real borderFill), the renderer
    /// honors those EDGE-by-edge and ignores `has_border`. `has_border` is the LEGACY fallback for
    /// cells WITHOUT per-edge data (inserted/test cells, older projects) — it still draws a uniform
    /// solid box so nothing regresses.
    pub has_border: bool,
    /// The edges below are not the file's: every cell of its table says 선없음, as a conversion that loses the
    /// lines leaves it, and the reader drew the usual thin grid. The writer keeps saying 선없음 (#705).
    pub borders_recovered: bool,
    /// Per-edge border styles in `[left, right, top, bottom]` order (HWP's borderFill `borders`
    /// ordering). `None` for an edge means "unspecified" — the renderer then leaves that edge to the
    /// legacy `has_border` box. A specified `Some(edge)` overrides per side; a 선없음 edge becomes
    /// `Some(CellEdge { style: None, .. })`-equivalent by being SET-but-invisible: we model that as
    /// the edge simply being absent (`None` = legacy) vs present-and-drawn. Concretely: any edge the
    /// real doc draws is `Some`, any edge the real doc suppresses is also `Some` (with a style flagged
    /// so the renderer skips it). See [`CellEdge`].
    pub borders: [Option<CellEdge>; 4],
    /// An optional diagonal line across the cell (HWP borderFill `diagonal`). Drawing this on the
    /// section-header banner's right cell — together with suppressed right edges — turns the 1×2 band
    /// into a pointed pentagon.
    pub diagonal: Option<CellDiagonal>,
    /// `[start, end)` byte range of this cell's `<hp:tc>…</hp:tc>` within `Section.provenance.raw`
    /// (set by the HWPX parser only) — lets the serializer patch ONLY a dirty cell's subList
    /// content in place while the rest of the table stays byte-verbatim (issue 057). `None` ⇒
    /// synthesized/inserted cell (no original XML) → the enclosing table falls back to a
    /// whole-table re-emit (still anchored in place when the table carries a span).
    pub src_span: Option<(usize, usize)>,
    /// Cell-OWN inner padding `[left, right, top, bottom]` (HWPUNIT) — `Some` ONLY when the cell
    /// declares its own margins (HWP list_attr bit 16, `apply_inner_margin`; HWPX `hasMargin="1"`).
    /// `None` = inherit the table default ([`Table::padding`], else the serializer's legacy 510/141).
    /// Captured for faithful HWPX re-emission (issue 054, F2). The typesetter consumes the horizontal
    /// pair for line breaking, glyph placement, and caret geometry; vertical padding still follows
    /// the calibrated row-height reserve.
    pub padding: Option<[HwpUnit; 4]>,
    /// 이 셀이 **실제로 저장하고 있는 가로 폭**(HWPUNIT, HWP `cell.width` / HWPX `<hp:cellSz width>`).
    /// `None` = 알 수 없음(합성/삽입 셀) → 조판기가 열 격자([`Table::col_widths`])로 근사한다.
    ///
    /// 왜 필요한가(이슈 074): 한글 표는 **행마다 열 경계가 다를 수 있다**(ragged). benchmark1 의
    /// 24행 표는 13열 격자로 환산하면 어떤 셀은 실폭 12528 을 6606 으로, 어떤 셀은 6373 을 13212 로
    /// 잡는다. 폭이 절반이면 셀 글이 두 배로 줄바꿈되고 그만큼 행이 부풀어(+4285 HWPUNIT) 페이지가
    /// 밀린다. 격자 근사는 폭 조절 UI 용으로 남기고, **조판/그리기는 저장된 실폭**을 쓴다.
    pub width: Option<HwpUnit>,
    /// RENDER-IR ONLY: number of page fragments observed in this HWPX cell's stored line layout
    /// (`vertpos` reset count + 1). Used only as a lower bound for an unedited
    /// `pageBreak="CELL"` continuation; cell/table dirtiness or table geometry edits discard this
    /// stale cache and return pagination to live measurement.
    pub source_page_segments: usize,
    /// RENDER-IR ONLY (#537): Hangul's stored extent of this cell's lines (HWPUNIT) — from the first
    /// stored line's top to the last line's bottom (`PARA_LINE_SEG`), `None` when the file stores none.
    /// A fixed-height row whose stored lines (plus the cell's vertical padding) do not fit the stored
    /// row height grows to them — what Hangul draws (#537: the stored height can be smaller than the
    /// lines Hangul itself stored). An edit in the cell (recursively) or a column-width edit makes it
    /// stale ([`Table::cell_lines_stale`]); live measurement then decides instead. ⚠️ The rule is checked against Hangul's stored lines, not
    /// row by row against a Hangul PDF.
    pub stored_line_extent: Option<HwpUnit>,
    /// EXPORT PROVENANCE (#457, never serialized itself): a FRESH cell a row op cloned from an
    /// original cell (the template row's cell) — that cell's `<hp:tc>` byte range in
    /// `Section.provenance.raw`. The structural re-emit copies that XML (height · borders · cell
    /// shape) with the address re-written. `None` = no original to copy (the serializer then borrows
    /// the nearest cell's XML, the #442 rule). Parsed cells leave it `None` (they have `src_span`).
    pub template_span: Option<(usize, usize)>,
    /// EXPORT PROVENANCE (#457, never serialized itself): the net HWPUNIT height row ops added to (+)
    /// or removed from (−) this cell's row span — a vertical merge extended over appended rows, or
    /// shrunk by deleted rows. The structural re-emit writes the cell's `<hp:cellSz height>` as its
    /// ORIGINAL height + this delta.
    pub height_delta: i64,
    /// Edit-state flag (#479): true when an op mutated this cell's own block list (e.g.
    /// `DeleteNestedBlock` removed a block), even if every surviving block in `self.blocks` is clean
    /// or `self.blocks` is empty. Distinguishes a content edit from a shade-only edit.
    pub content_edited: bool,
    /// OWPML 제목 셀 (`<hp:tc header="1">`, 셀 속성 「제목 셀」) as parsed — the rows a table's
    /// `repeatHeader` repeats ([`Table::repeats_first_row`]). Re-emitted as written.
    pub header: bool,
    /// What the cell says about itself beyond the fields above: re-emitted as written, and the typesetter reads
    /// `vert_align`. `None` = the values of a new cell.
    pub attrs: Option<Box<CellAttrs>>,
    pub dirty: Dirty,
}

/// `<hp:tc name protect editable>` and `<hp:subList textDirection lineWrap vertAlign>` (OWPML tokens) — see
/// [`Cell::attrs`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CellAttrs {
    /// 셀 필드 이름.
    pub name: String,
    pub protect: bool,
    /// 양식 모드에서 편집 가능.
    pub editable: bool,
    pub text_direction: String,
    /// `BREAK`, or `SQUEEZE` for a cell set to 「한 줄로 입력」.
    pub line_wrap: String,
    pub vert_align: String,
}

impl Default for CellAttrs {
    fn default() -> Self {
        Self {
            name: String::new(),
            protect: false,
            editable: false,
            text_direction: "HORIZONTAL".to_string(),
            line_wrap: "BREAK".to_string(),
            vert_align: "CENTER".to_string(),
        }
    }
}

impl CellAttrs {
    /// [`Cell::attrs`] of a cell with these values: `None` when they are the ones of a new cell.
    pub fn boxed(self) -> Option<Box<Self>> {
        (self != Self::default()).then(|| Box::new(self))
    }
}

/// One cell edge's rendered border (a side of the box). Lifted from a borderFill `BorderLine`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CellEdge {
    pub color: crate::types::Color,
    pub style: LineStyle,
    /// Stroke width in device px (≈ the SVG/PDF stroke width). Lifted from the HWP width index.
    /// f64 so sub-px gov-doc hairlines (0.5/0.7px) survive — not rounded up to a heavier 1px.
    pub width_px: f64,
}

/// How a border line is drawn. `None` = 선없음 (the edge is suppressed: NO stroke emitted) — this is
/// how a per-edge-aware cell turns OFF a side (e.g. the banner band's inner/right edges).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum LineStyle {
    /// 선없음 — the edge is not drawn at all.
    None,
    #[default]
    Solid,
    Dashed,
    Dotted,
    Double,
}

/// A cell diagonal line (HWP borderFill `diagonal`). `kind` picks which corners it connects.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CellDiagonal {
    pub kind: DiagonalKind,
    /// The rays each direction draws, `[slash, backslash]`, as the file's 3-bit codes: 0 = none, 2 = the one
    /// corner-to-corner line, 3 / 6 / 7 = that line with more rays. Only `kind` is drawn; the codes are kept so a
    /// file written from this one says what the original did.
    pub rays: [u8; 2],
    pub color: crate::types::Color,
    /// Stroke width in device px (f64 — same hairline rationale as [`CellEdge::width_px`]).
    pub width_px: f64,
}

/// Slash = bottom-left→top-right (/); BackSlash = top-left→bottom-right (\\);
/// Cross = both drawn together (X) — HWP set BOTH the slash and backslash direction bits (062-4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiagonalKind {
    Slash,
    BackSlash,
    Cross,
}

impl DiagonalKind {
    /// [`CellDiagonal::rays`] of the plain line(s) of this kind.
    pub fn rays(self) -> [u8; 2] {
        match self {
            DiagonalKind::Slash => [2, 0],
            DiagonalKind::BackSlash => [0, 2],
            DiagonalKind::Cross => [2, 2],
        }
    }
}

/// How content is distributed across a column zone.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ColumnKind {
    #[default]
    Normal,
    Distribute,
    Parallel,
}

/// Physical order in which columns receive content.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ColumnDirection {
    #[default]
    LeftToRight,
    RightToLeft,
}

/// Optional rule drawn in the middle of every inter-column gap.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColumnSeparator {
    pub color: crate::types::Color,
    pub style: LineStyle,
    /// Device-pixel stroke width, shared by the SVG and PDF paint sinks.
    pub width_px: f64,
}

/// Absolute, source-neutral column geometry in HWPUNIT.
///
/// `widths` has one positive entry per column and `gaps` has exactly `widths.len()-1` non-negative
/// entries. Parsers must resolve source-specific proportional encodings before constructing this IR.
/// The empty default is the implicit one-column body box and avoids baking a page width into a new
/// document before its [`PageSetup`] is known.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ColumnLayout {
    pub kind: ColumnKind,
    pub direction: ColumnDirection,
    pub widths: Vec<HwpUnit>,
    pub gaps: Vec<HwpUnit>,
    pub separator: Option<ColumnSeparator>,
}

impl ColumnLayout {
    pub fn count(&self) -> usize {
        self.widths.len().max(1)
    }
}

impl Cell {
    /// The paragraphs whose text is the cell's text, with their block numbers. Everything that reads or writes a
    /// cell by line counts these and no others.
    pub fn lines(&self) -> impl Iterator<Item = (usize, &Paragraph)> {
        self.blocks.iter().enumerate().filter_map(|(i, b)| match b {
            Block::Paragraph(p) if !p.not_a_line => Some((i, p)),
            _ => None,
        })
    }

    /// True if this cell or anything inside it (recursively — own paragraphs, removed blocks,
    /// nested tables) was edited.
    pub fn any_dirty(&self) -> bool {
        self.dirty.is_dirty() || self.content_edited || self.blocks.iter().any(Block::any_dirty)
    }

    /// True if this cell itself was directly edited (cell-level flag, own block list modified, or
    /// any direct paragraph inside it is dirty) — distinct from a clean cell holding only a dirty
    /// nested table.
    pub fn own_dirty(&self) -> bool {
        self.dirty.is_dirty()
            || self.content_edited
            || self
                .blocks
                .iter()
                .any(|b| matches!(b, Block::Paragraph(p) if p.dirty.is_dirty()))
    }

    /// True if this cell's `<hp:subList>` body must be rebuilt (own block list modified or any
    /// descendant block is dirty); false for a shade-only cell edit whose body stays verbatim.
    pub fn content_dirty(&self) -> bool {
        self.content_edited || cell_content_dirty(&self.blocks)
    }

    /// True if ANY of the four edges carries a per-edge style (lifted from the real borderFill).
    /// When true the renderer draws each edge individually and ignores the legacy `has_border` box.
    pub fn has_edge_borders(&self) -> bool {
        self.borders.iter().any(Option::is_some)
    }
}

impl Default for Cell {
    fn default() -> Self {
        Cell {
            row: 0,
            col: 0,
            row_span: 1,
            col_span: 1,
            blocks: Vec::new(),
            active: true,
            shade_color: None,
            fill_image: None,
            has_border: true,
            borders_recovered: false,
            borders: [None; 4],
            diagonal: None,
            src_span: None,
            padding: None,
            width: None,
            source_page_segments: 0,
            stored_line_extent: None,
            template_span: None,
            height_delta: 0,
            content_edited: false,
            header: false,
            attrs: None,
            dirty: Dirty::default(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct BinData {
    pub bin_ref: String,
    pub bytes: Vec<u8>,
    /// e.g. "png", "jpg", "ole".
    pub kind: String,
}

/// 편집 용지 — section-scoped page setup.
///
/// ⚠️ 여백 6종은 **본문 상자를 서로 다른 방향으로** 줄인다(이슈 074, 한컴 도움말 + rhwp
/// `PageAreas::from_page_def_for_page` 와 동일 규칙):
/// - 본문 위 = `margin_top + margin_header` · 본문 아래 = `margin_bottom + margin_footer`
/// - 본문 왼쪽 = `margin_left + margin_gutter`(제본 여백, 단면 인쇄 기준)
///
/// 즉 머리말/꼬리말 여백은 위/아래 여백에 **더해지는** 것이지 그 안에 포함되지 않는다. 이 셋을
/// 무시하면 본문 높이를 과대평가해 쪽수를 과소 계산한다(benchmark1: 77103 vs 실제 71435 —
/// +8%). 소비 지점은 [`hwp_typeset::body_box`] 하나로 모아 두었다.
#[derive(Clone, Copy, Debug)]
pub struct PageSetup {
    pub width: HwpUnit,
    pub height: HwpUnit,
    pub margin_left: HwpUnit,
    pub margin_right: HwpUnit,
    pub margin_top: HwpUnit,
    pub margin_bottom: HwpUnit,
    /// 머리말 여백 — 위 여백 **아래**에 추가로 잡히는 띠(본문 시작 = top + header).
    pub margin_header: HwpUnit,
    /// 꼬리말 여백 — 아래 여백 **위**에 추가로 잡히는 띠(본문 끝 = height − bottom − footer).
    pub margin_footer: HwpUnit,
    /// 제본 여백 — 단면 인쇄에서 왼쪽 여백에 더해진다.
    pub margin_gutter: HwpUnit,
    pub landscape: bool,
    pub columns: u8,
    /// #541 구역 설정 「빈 줄 감추기」(HWPX `<hp:visibility hideFirstEmptyLine>` · HWP5 구역 정의 속성 비트 19).
    /// 켜진 구역에서 한글은 쪽 끝에 안 들어가는 빈 줄을 그 쪽에 남긴다(높이 0 · 쪽당 둘까지 — 저장 줄 조사).
    /// 변환은 이 값을 secPr 에 그대로 쓴다.
    pub hide_first_empty_line: bool,
}

impl Default for PageSetup {
    fn default() -> Self {
        // A4 portrait, 1-inch margins, in HWPUNIT (1 inch = 7200).
        PageSetup {
            width: 59528,  // 210mm
            height: 84188, // 297mm
            margin_left: 7200,
            margin_right: 7200,
            margin_top: 7200,
            margin_bottom: 7200,
            // 머리말/꼬리말/제본은 "없음"이 기본 — 파서가 실제 값을 채운다.
            margin_header: 0,
            margin_footer: 0,
            margin_gutter: 0,
            landscape: false,
            columns: 1,
            hide_first_empty_line: false,
        }
    }
}

// ---- Undo snapshot memory estimator (issue 071) -----------------------------------------------

impl SemanticDoc {
    /// APPROXIMATE heap bytes a deep copy ([`Clone`]) of this document retains — the estimator
    /// behind the undo snapshot MEMORY BUDGET (issue 071; 070 실측: 130p 문서 스냅샷당 ~8MB 딥카피가
    /// 편집 50회에 RSS +403MB). Counting rule: every `Vec<T>` contributes its SPINE
    /// (`len × size_of::<T>()` — which already includes by-value struct/enum bodies), plus each
    /// element's OWN heap (strings, raw buffers, nested vecs). `String`/`Vec<u8>` contribute `len`.
    /// Used ONLY for snapshot eviction, never correctness — ±2× accuracy is acceptable; when
    /// extending the model, count new heap carriers here but never double-count by-value fields.
    pub fn approx_heap_bytes(&self) -> usize {
        use std::mem::size_of;
        fn os(x: &Option<String>) -> usize {
            x.as_ref().map_or(0, |v| v.len())
        }
        fn prov(p: &Provenance) -> usize {
            p.raw.as_ref().map_or(0, |r| r.len())
        }
        fn pass(p: &Passthrough) -> usize {
            p.parts.len() * size_of::<crate::types::RawPart>()
                + p.parts
                    .iter()
                    .map(|r| r.tag.len() + r.bytes.len())
                    .sum::<usize>()
        }
        fn inline(i: &Inline) -> usize {
            match i {
                Inline::Text(t) => t.len(),
                Inline::Image(img) => img.bin_ref.len(),
                Inline::Equation(eq) => {
                    eq.script.len()
                        + eq.font.len()
                        + eq.version.len()
                        + eq.rendered_svg.as_ref().map_or(0, |v| v.len())
                }
                Inline::Chart(c) => c.rendered_svg.as_ref().map_or(0, |v| v.len()),
                Inline::FieldBegin(f) => f.field_type.len() + f.command.len(),
                Inline::FieldEnd(_) => 0,
                Inline::Bookmark(b) => b.len(),
                Inline::Note(n) => blocks(&n.body),
                Inline::Raw(r) => r.tag.len() + r.bytes.len(),
                Inline::Shape(s) => shape(s),
            }
        }
        fn shape(s: &ShapeRef) -> usize {
            s.markup.as_ref().map_or(0, |m| m.head.len() + m.tail.len())
                + os_str(&s.vert_rel_to)
                + os_str(&s.horz_rel_to)
                + os_str(&s.vert_align)
                + os_str(&s.horz_align)
                + os_str(&s.text_wrap)
                + s.text_box
                    .as_ref()
                    .map_or(0, |t| os_str(&t.vert_align) + blocks(&t.body))
                + s.children
                    .iter()
                    .map(|c| size_of::<ShapeRef>() + shape(c))
                    .sum::<usize>()
        }
        fn os_str(s: &str) -> usize {
            s.len()
        }
        fn para(p: &Paragraph) -> usize {
            os(&p.style_name)
                + p.column_layout_before.as_ref().map_or(0, |columns| {
                    (columns.widths.len() + columns.gaps.len()) * size_of::<HwpUnit>()
                })
                + p.source
                    .as_ref()
                    .map_or(0, |src| os(&src.para_pr) + os(&src.style) + os(&src.id))
                + p.cell_source.as_ref().map_or(0, |src| {
                    src.elements.len() * size_of::<CellElement>()
                        + src
                            .elements
                            .iter()
                            .map(|e| e.name.len() + os(&e.char_ref))
                            .sum::<usize>()
                })
                + prov(&p.provenance)
                + pass(&p.passthrough)
                + p.runs.len() * size_of::<Run>()
                + p.source_line_geometry.len() * size_of::<SourceLineGeometry>()
                + p.stored_lines.len() * size_of::<StoredLine>()
                + p.runs
                    .iter()
                    .map(|r| {
                        os(&r.char_ref)
                            + r.content.len() * size_of::<Inline>()
                            + r.content.iter().map(inline).sum::<usize>()
                    })
                    .sum::<usize>()
        }
        fn table(t: &Table) -> usize {
            (t.col_widths.len() + t.row_heights.len() + t.stored_row_heights.len())
                * size_of::<HwpUnit>()
                + t.cells.len() * size_of::<Cell>()
                + t.cells.iter().map(|c| blocks(&c.blocks)).sum::<usize>()
        }
        fn blocks(bs: &[Block]) -> usize {
            std::mem::size_of_val(bs)
                + bs.iter()
                    .map(|b| match b {
                        Block::Paragraph(p) => para(p),
                        Block::Table(t) => table(t),
                    })
                    .sum::<usize>()
        }
        let sections = self.sections.len() * size_of::<Section>()
            + self
                .sections
                .iter()
                .map(|sec| {
                    blocks(&sec.blocks)
                        + sec.decorations.len() * size_of::<PageDecoration>()
                        + sec
                            .decorations
                            .iter()
                            .map(|d| blocks(&d.blocks))
                            .sum::<usize>()
                        + prov(&sec.provenance)
                        + pass(&sec.passthrough)
                })
                .sum::<usize>();
        let pools = self.char_shapes.len() * size_of::<CharShape>()
            + self.para_shapes.len() * size_of::<ParaShape>();
        let bins = self.bin_data.len() * size_of::<BinData>()
            + self
                .bin_data
                .iter()
                .map(|b| b.bin_ref.len() + b.bytes.len() + b.kind.len())
                .sum::<usize>();
        // header_pools(파싱 원본 풀 값 맵)는 문서 크기에 비해 작고 형태가 맵이라 생략 — 과소추정 쪽
        // 오차는 BTreeSet 노드 오버헤드 상수(×3)로 일부 상쇄한다.
        sections
            + pools
            + bins
            + pass(&self.passthrough)
            + (self.hwpx_pool_char_shapes.len() + self.hwpx_pool_para_shapes.len())
                * size_of::<usize>()
                * 3
            + (self.hwpx_pool_char_ids.len() + self.hwpx_pool_para_ids.len())
                * (size_of::<usize>() + size_of::<u64>())
                * 3
            + self.char_shape_derived.len() * size_of::<usize>() * 2 * 3
    }
}

#[cfg(test)]
mod row_height_tests {
    use super::rows_from_cell_heights;

    #[test]
    fn a_merged_cell_gives_the_one_row_nothing_else_sizes_what_is_left() {
        // Rows 1 and 2 share a 1,449 cell; row 2 alone is 1,024, so row 1 is 425 — not 1,449 + 425 from the last row.
        let cells = [(0, 1, 500), (2, 1, 1_024), (1, 2, 1_449), (0, 2, 925)];
        assert_eq!(rows_from_cell_heights(cells, 3), [500, 425, 1_024]);
        // One settled row settles the next.
        let chain = [(0, 1, 100), (0, 2, 300), (1, 2, 500)];
        assert_eq!(rows_from_cell_heights(chain, 3), [100, 200, 300]);
        // … also when the merged cell that waits for it is listed first: 300 is not all of row 1.
        let waits = [(0, 2, 300), (1, 2, 300), (2, 1, 100)];
        assert_eq!(rows_from_cell_heights(waits, 3), [100, 200, 100]);
    }

    #[test]
    fn what_no_row_explains_goes_to_the_last_row() {
        // Every row is known and the merged cell is taller.
        assert_eq!(
            rows_from_cell_heights([(0, 1, 100), (1, 1, 100), (0, 2, 500)], 2),
            [100, 400]
        );
        // Two rows without a height: the last of them, though a known row follows.
        assert_eq!(
            rows_from_cell_heights([(2, 1, 100), (0, 3, 500)], 3),
            [0, 400, 100]
        );
        // Out of the table, or no height: nothing.
        assert_eq!(rows_from_cell_heights([(5, 1, 9), (0, 1, 0)], 2), [0, 0]);
    }
}

#[cfg(test)]
mod frame_wrapper_tests {
    use super::*;

    fn n_row_table(rows: usize) -> Table {
        Table {
            rows,
            cols: 1,
            cells: (0..rows)
                .map(|r| Cell {
                    row: r,
                    col: 0,
                    active: true,
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn frame_inner_unwraps_1x1_wrapping_a_multirow_table() {
        // The 자가진단표 shape: a 1×1 whose only cell holds one multi-row table → edits resolve to it.
        let wrapper = Table {
            rows: 1,
            cols: 1,
            cells: vec![Cell {
                row: 0,
                col: 0,
                active: true,
                blocks: vec![Block::Table(n_row_table(3))],
                ..Default::default()
            }],
            ..Default::default()
        };
        assert_eq!(wrapper.frame_inner().map(|t| t.rows), Some(3));
        assert_eq!(wrapper.edit_target().rows, 3);
        assert_eq!(wrapper.clone().edit_target_mut().rows, 3);

        // A normal table is its own edit target (no unwrap).
        let normal = n_row_table(2);
        assert!(normal.frame_inner().is_none());
        assert_eq!(normal.edit_target().rows, 2);

        // A 1×1 holding TEXT (not just a table) is NOT a frame wrapper — keep the whole cell.
        let mut with_text = wrapper.clone();
        with_text.cells[0].blocks.push(Block::Paragraph(Paragraph {
            runs: vec![Run {
                content: vec![Inline::Text("내용".into())],
                ..Default::default()
            }],
            ..Default::default()
        }));
        assert!(
            with_text.frame_inner().is_none(),
            "text beside the table → not a pure wrapper"
        );
    }
}
