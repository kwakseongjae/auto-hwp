//! Format-routing façade for the first-party auto-hwp engine.
//!
//! HWPX parse/write, live layout, render, PDF export, and editing are owned by this
//! workspace. The replaceable rhwp boundary is limited to binary HWP5/HWP3 decode plus
//! explicitly named read-only oracle/enrichment helpers (see `docs/RHWP-FORK-GOVERNANCE.md`).

use hwp_hwpx::HwpxParser;
pub use hwp_model::layout::BreakReason;
use hwp_model::prelude::*;
use hwp_rhwp::RhwpEngine;
use hwp_typeset::{NaiveLayout, NullFontMetrics};

/// Stateless format router. Production layout/render/export are called through the
/// first-party crates directly; this type must not assemble a dormant rhwp renderer.
#[derive(Default)]
pub struct Engine;

impl Engine {
    /// Open a document: detect format, route to the matching parser.
    ///
    /// HWPX/HWP keep their existing parsers; DOCX (full-ish edit) and PDF (VIEW-MOSTLY, positioned
    /// glyphs) route to `hwp-foreign` behind the `docx`/`pdfin` features. With a feature off, the
    /// foreign readers return [`Error::CapabilityUnavailable`] so the routing seam is always present
    /// and the default build pulls no extra deps. Every path stamps `doc.origin` with the detected
    /// format so downstream (export/UI) can pick a save policy.
    pub fn open(bytes: &[u8]) -> Result<SemanticDoc> {
        let fmt = hwp_ingest::detect(bytes);
        let mut doc = match fmt {
            SourceFormat::Hwpx => {
                let mut d = HwpxParser::new().parse(bytes, fmt)?;
                enrich_equations(&mut d);
                d
            }
            SourceFormat::Hwp5 => {
                // Bootstrap body decode remains on governed rhwp. A strict first-party parse may
                // Enrich only strictly owned render metadata that rhwp omitted; unsupported/conflicting
                // input is an atomic no-op for each axis, never a hidden parser cutover.
                let mut d = RhwpEngine::new().parse(bytes, fmt)?;
                enrich_hwp5_owned_page_numbers(bytes, &mut d);
                d
            }
            SourceFormat::Hwp3 => RhwpEngine::new().parse(bytes, fmt)?,
            SourceFormat::Docx => hwp_foreign::read_docx(bytes)?,
            SourceFormat::Pdf => hwp_foreign::read_pdf(bytes)?,
            SourceFormat::Unknown => return Err(Error::UnknownFormat),
        };
        if doc.origin.is_none() {
            doc.origin = Some(fmt);
        }
        Ok(doc)
    }

    /// Detected source format for the given bytes.
    pub fn detect(bytes: &[u8]) -> SourceFormat {
        hwp_ingest::detect(bytes)
    }
}

/// Enrich the rhwp bootstrap model with strictly owned HWP5 facts, each axis atomically.
///
/// - 쪽 번호(S2): the page-number-only owned extraction ([`hwp_hwp5::OwnHwp5Parser::page_numbers`]),
///   which does NOT need the whole document to parse strictly — real forms fail that parse on
///   unrelated records (bullets, image fills, section-definition children).
/// - Table anchor spacing and source line geometry still require the complete strict parse.
fn enrich_hwp5_owned_page_numbers(bytes: &[u8], target: &mut SemanticDoc) {
    apply_page_number_extraction(target, hwp_hwp5::OwnHwp5Parser::new().page_numbers(bytes));
    let Ok(owned) = hwp_hwp5::OwnHwp5Parser::new().parse(bytes) else {
        return;
    };
    merge_owned_table_anchor_spacings(target, &owned);
    merge_owned_source_line_geometry(target, &owned);
}

/// Where an owned page-number mark lands in the rhwp-lifted section: a top-level block, or
/// `(table block, cell index, block inside the cell)`.
#[derive(Clone, Copy)]
enum MarkPath {
    Top(usize),
    Cell(usize, usize, usize),
}

fn paragraph_indices(blocks: &[Block]) -> impl Iterator<Item = usize> + '_ {
    blocks
        .iter()
        .enumerate()
        .filter(|(_, block)| matches!(block, Block::Paragraph(_)))
        .map(|(index, _)| index)
}

/// Resolve an owned site onto the rhwp-lifted blocks: the k-th top-level paragraph, or the cell
/// paragraph of the t-th table the k-th paragraph hosts (rhwp emits each host paragraph followed by
/// its tables). `None` when the topology does not line up.
fn resolve_mark_path(
    blocks: &[Block],
    tops: &[usize],
    site: hwp_hwp5::PageNumberSite,
) -> Option<MarkPath> {
    match site {
        hwp_hwp5::PageNumberSite::Paragraph(paragraph) => {
            tops.get(paragraph).map(|i| MarkPath::Top(*i))
        }
        hwp_hwp5::PageNumberSite::Cell {
            paragraph,
            table,
            row,
            col,
            cell_paragraph,
        } => {
            let start = *tops.get(paragraph)?;
            let end = tops.get(paragraph + 1).copied().unwrap_or(blocks.len());
            let table_index = (start + 1..end)
                .filter(|index| matches!(blocks[*index], Block::Table(_)))
                .nth(table)?;
            let Block::Table(found) = &blocks[table_index] else {
                return None;
            };
            let mut cells = found
                .cells
                .iter()
                .enumerate()
                .filter(|(_, cell)| cell.active && cell.row == row && cell.col == col);
            let (cell_index, cell) = cells.next()?;
            if cells.next().is_some() {
                return None;
            }
            let block_index = paragraph_indices(&cell.blocks).nth(cell_paragraph)?;
            Some(MarkPath::Cell(table_index, cell_index, block_index))
        }
    }
}

fn mark_paragraph(blocks: &mut [Block], path: MarkPath) -> Option<&mut Paragraph> {
    let block = match path {
        MarkPath::Top(index) => blocks.get_mut(index)?,
        MarkPath::Cell(table, cell, index) => match blocks.get_mut(table)? {
            Block::Table(found) => found.cells.get_mut(cell)?.blocks.get_mut(index)?,
            Block::Paragraph(_) => return None,
        },
    };
    match block {
        Block::Paragraph(paragraph) => Some(paragraph),
        Block::Table(_) => None,
    }
}

/// 쪽 번호 전용 추출 결과를 붙인다. 추출이 실패하면(배포용 · 암호 문서, 한도 초과, CFB · 압축 · 레코드를
/// 엄격하게 읽지 못함 — rhwp 는 이 중 일부를 연다) 쪽 번호 제어가 있었는지 모른다. 조용히 넘기지 않되, 구역마다
/// 이유를 달면 쪽 번호가 아예 없는 문서에도 구역 수만큼 알림이 쌓이므로, 번호가 없는 **첫 구역 하나에만**
/// [`PageNumberOff::SourceUnreadable`] 을 단다(문서 단위 알림 한 건).
fn apply_page_number_extraction(
    target: &mut SemanticDoc,
    extracted: hwp_hwp5::Result<Vec<hwp_hwp5::OwnedSectionPageNumbers>>,
) -> bool {
    match extracted {
        Ok(numbers) => merge_owned_page_number_marks(target, &numbers),
        Err(_) => {
            turn_unnumbered_sections_off(
                target.sections.iter_mut().take(1),
                PageNumberOff::SourceUnreadable,
            );
            false
        }
    }
}

fn turn_unnumbered_sections_off<'a>(
    sections: impl Iterator<Item = &'a mut Section>,
    reason: PageNumberOff,
) {
    for section in sections.filter(|section| section.page_number.is_none()) {
        section.page_number_off = Some(reason);
    }
}

/// Resolve every owned mark of one numbered section onto the rhwp-lifted blocks; `None` when the
/// topology does not line up or a target paragraph already carries marks.
fn plan_section_marks(
    section: &Section,
    numbers: &hwp_hwp5::OwnedSectionPageNumbers,
    decoration: PageNumberDecoration,
) -> Option<Vec<(MarkPath, PageNumberMark)>> {
    if section
        .page_number
        .is_some_and(|current| current != decoration)
    {
        return None;
    }
    let tops: Vec<usize> = paragraph_indices(&section.blocks).collect();
    if tops.len() != numbers.top_level_paragraphs {
        return None;
    }
    numbers
        .marks
        .iter()
        .map(|owned| {
            let path = resolve_mark_path(&section.blocks, &tops, owned.site)?;
            let empty = match path {
                MarkPath::Top(index) => matches!(
                    section.blocks.get(index),
                    Some(Block::Paragraph(p)) if p.page_number_marks.is_empty()
                ),
                MarkPath::Cell(table, cell, index) => matches!(
                    section.blocks.get(table),
                    Some(Block::Table(t)) if matches!(
                        t.cells.get(cell).and_then(|c| c.blocks.get(index)),
                        Some(Block::Paragraph(p)) if p.page_number_marks.is_empty()
                    )
                ),
            };
            empty.then_some((path, owned.mark))
        })
        .collect()
}

/// Attach the owned page-number decoration + marks to the rhwp-lifted document. Whether a section is
/// numbered at all is decided by [`PageNumberFacts::resolve`] (the same rule the HWPX reader uses);
/// a turned-off section records its reason. Every numbered section is validated (section count,
/// top-level paragraph count, every mark's table/cell/paragraph, no conflicting decoration, no marks
/// already present) before ANY mark is attached — a mismatch attaches nothing and records
/// [`PageNumberOff::SourceMismatch`] on the sections that would have been numbered.
fn merge_owned_page_number_marks(
    target: &mut SemanticDoc,
    owned: &[hwp_hwp5::OwnedSectionPageNumbers],
) -> bool {
    if target.sections.len() != owned.len() {
        if owned
            .iter()
            .any(|numbers| numbers.facts.decoration.is_some() || numbers.facts.off.is_some())
        {
            turn_unnumbered_sections_off(target.sections.iter_mut(), PageNumberOff::SourceMismatch);
        }
        return false;
    }
    let mut plan = Vec::new();
    let mut turned_off = Vec::new();
    let mut mismatched = Vec::new();
    for (index, (section, numbers)) in target.sections.iter().zip(owned).enumerate() {
        match numbers.facts.resolve(index) {
            Err(reason) => turned_off.push((index, reason)),
            Ok(None) => {}
            Ok(Some(decoration)) => match plan_section_marks(section, numbers, decoration) {
                Some(marks) => plan.push((index, decoration, marks)),
                None => mismatched.push(index),
            },
        }
    }
    for (index, reason) in turned_off {
        if target.sections[index].page_number.is_none() {
            target.sections[index].page_number_off = Some(reason);
        }
    }
    if !mismatched.is_empty() {
        let would_number = plan.iter().map(|(index, _, _)| *index).chain(mismatched);
        for index in would_number.collect::<Vec<_>>() {
            if target.sections[index].page_number.is_none() {
                target.sections[index].page_number_off = Some(PageNumberOff::SourceMismatch);
            }
        }
        return false;
    }
    for (index, decoration, marks) in plan {
        let section = &mut target.sections[index];
        section.page_number = Some(decoration);
        section.page_number_off = None;
        for (path, mark) in marks {
            mark_paragraph(&mut section.blocks, path)
                .expect("validated above")
                .page_number_marks
                .push(mark);
        }
    }
    true
}

#[derive(PartialEq, Eq)]
enum ParagraphInlineIdentity {
    Text(String),
    FieldBegin(String, String),
    FieldEnd,
    Bookmark(String),
    Image,
    Equation,
    Chart,
    Note,
    Raw,
}

fn paragraph_inline_identity(paragraph: &Paragraph) -> Vec<ParagraphInlineIdentity> {
    let mut identity = Vec::new();
    for inline in paragraph.runs.iter().flat_map(|run| &run.content) {
        match inline {
            Inline::Text(text) => match identity.last_mut() {
                Some(ParagraphInlineIdentity::Text(previous)) => previous.push_str(text),
                _ => identity.push(ParagraphInlineIdentity::Text(text.clone())),
            },
            Inline::FieldBegin(field) => identity.push(ParagraphInlineIdentity::FieldBegin(
                field.field_type.clone(),
                field.command.clone(),
            )),
            Inline::FieldEnd(_) => identity.push(ParagraphInlineIdentity::FieldEnd),
            Inline::Bookmark(name) => {
                identity.push(ParagraphInlineIdentity::Bookmark(name.clone()))
            }
            Inline::Image(_) => identity.push(ParagraphInlineIdentity::Image),
            Inline::Equation(_) => identity.push(ParagraphInlineIdentity::Equation),
            Inline::Chart(_) => identity.push(ParagraphInlineIdentity::Chart),
            Inline::Note(_) => identity.push(ParagraphInlineIdentity::Note),
            Inline::Raw(_) => identity.push(ParagraphInlineIdentity::Raw),
            // #542: a 도형 is carried but not consumed — it must not change which paragraphs pair.
            Inline::Shape(_) => {}
        }
    }
    identity
}

fn paragraph_identity(left: &Paragraph, right: &Paragraph) -> bool {
    paragraph_inline_identity(left) == paragraph_inline_identity(right)
}

fn source_line_section_compatible(target: &Section, owned: &Section) -> bool {
    target.blocks.len() == owned.blocks.len()
        && target
            .blocks
            .iter()
            .zip(&owned.blocks)
            .all(|(target, owned)| match (target, owned) {
                (Block::Paragraph(target), Block::Paragraph(owned)) => {
                    paragraph_identity(target, owned)
                        && (target.source_line_geometry.is_empty()
                            || target.source_line_geometry == owned.source_line_geometry)
                }
                (Block::Table(_), Block::Table(_)) => true,
                _ => false,
            })
}

/// Atomically attach strict first-party HWP5 line geometry to the rhwp bootstrap model. This is
/// diagnostic-only metadata: `hwp-typeset` does not read it, and any block/content/conflict mismatch
/// leaves the entire production document unchanged.
fn merge_owned_source_line_geometry(target: &mut SemanticDoc, owned: &SemanticDoc) -> bool {
    if target.sections.len() != owned.sections.len()
        || !target
            .sections
            .iter()
            .zip(&owned.sections)
            .all(|(target, owned)| source_line_section_compatible(target, owned))
    {
        return false;
    }
    for (target, owned) in target.sections.iter_mut().zip(&owned.sections) {
        for (target, owned) in target.blocks.iter_mut().zip(&owned.blocks) {
            if let (Block::Paragraph(target), Block::Paragraph(owned)) = (target, owned) {
                target.source_line_geometry = owned.source_line_geometry.clone();
            }
        }
    }
    true
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct TableTopology {
    rows: usize,
    cols: usize,
    cells: Vec<(usize, usize, usize, usize, bool, Option<HwpUnit>)>,
    col_widths: Vec<HwpUnit>,
    row_heights: Vec<HwpUnit>,
    margins: [HwpUnit; 4],
}

fn visit_tables<'a>(blocks: &'a [Block], output: &mut Vec<&'a Table>) {
    for block in blocks {
        match block {
            Block::Paragraph(paragraph) => {
                for run in &paragraph.runs {
                    for inline in &run.content {
                        if let Inline::Note(note) = inline {
                            visit_tables(&note.body, output);
                        }
                    }
                }
            }
            Block::Table(table) => {
                output.push(table);
                if let Some(caption) = &table.caption {
                    visit_tables(&caption.blocks, output);
                }
                for cell in &table.cells {
                    visit_tables(&cell.blocks, output);
                }
            }
        }
    }
}

fn section_table_topology(section: &Section) -> Vec<TableTopology> {
    let mut tables = Vec::new();
    visit_tables(&section.blocks, &mut tables);
    tables
        .into_iter()
        .map(|table| TableTopology {
            rows: table.rows,
            cols: table.cols,
            cells: table
                .cells
                .iter()
                .map(|cell| {
                    (
                        cell.row,
                        cell.col,
                        cell.row_span,
                        cell.col_span,
                        cell.active,
                        cell.width,
                    )
                })
                .collect(),
            col_widths: table.col_widths.clone(),
            row_heights: table.row_heights.clone(),
            margins: [
                table.outer_margin_left,
                table.outer_margin_right,
                table.outer_margin_top,
                table.outer_margin_bottom,
            ],
        })
        .collect()
}

fn visit_table_spacings_mut(blocks: &mut [Block], spacings: &mut impl Iterator<Item = HwpUnit>) {
    for block in blocks {
        match block {
            Block::Paragraph(paragraph) => {
                for run in &mut paragraph.runs {
                    for inline in &mut run.content {
                        if let Inline::Note(note) = inline {
                            visit_table_spacings_mut(&mut note.body, spacings);
                        }
                    }
                }
            }
            Block::Table(table) => {
                table.source_anchor_spacing_after = spacings
                    .next()
                    .expect("table topology validated before mutation");
                if let Some(caption) = &mut table.caption {
                    visit_table_spacings_mut(&mut caption.blocks, spacings);
                }
                for cell in &mut table.cells {
                    visit_table_spacings_mut(&mut cell.blocks, spacings);
                }
            }
        }
    }
}

/// Copy strictly owned HWP5 table-host spacing only after every section/table signature and every
/// pre-existing typed value is compatible. Validation completes before the first mutation.
fn merge_owned_table_anchor_spacings(target: &mut SemanticDoc, owned: &SemanticDoc) -> bool {
    if target.sections.len() != owned.sections.len() {
        return false;
    }
    let mut owned_by_section = Vec::with_capacity(owned.sections.len());
    for (target_section, owned_section) in target.sections.iter().zip(&owned.sections) {
        if section_table_topology(target_section) != section_table_topology(owned_section) {
            return false;
        }
        let mut target_tables = Vec::new();
        let mut owned_tables = Vec::new();
        visit_tables(&target_section.blocks, &mut target_tables);
        visit_tables(&owned_section.blocks, &mut owned_tables);
        if target_tables
            .iter()
            .zip(&owned_tables)
            .any(|(target, owned)| {
                target.source_anchor_spacing_after != 0
                    && target.source_anchor_spacing_after != owned.source_anchor_spacing_after
            })
        {
            return false;
        }
        owned_by_section.push(
            owned_tables
                .iter()
                .map(|table| table.source_anchor_spacing_after)
                .collect::<Vec<_>>(),
        );
    }
    for (section, spacings) in target.sections.iter_mut().zip(owned_by_section) {
        let mut spacings = spacings.into_iter();
        visit_table_spacings_mut(&mut section.blocks, &mut spacings);
        debug_assert!(spacings.next().is_none());
    }
    true
}

/// Run only the first-party HWP5 parser lane. This entry point is intentionally separate from
/// [`Engine::open`]: it accepts only explicitly owned strict subsets and returns a parse error for
/// every unsupported construct. It never calls or falls back to rhwp.
pub fn open_hwp5_own(bytes: &[u8]) -> Result<SemanticDoc> {
    hwp_hwp5::OwnHwp5Parser::new()
        .parse(bytes)
        .map_err(|error| Error::Parse(error.to_string()))
}

/// Produce a diagnostic clone-equivalent model for proving whether HWP5 empty-run representation
/// differences affect our shared layout/render/export stack. The first-party parser never calls this
/// automatically, so source semantics and production routing remain unchanged.
pub fn normalize_hwp5_empty_runs_for_layout_evidence(doc: &mut SemanticDoc) {
    hwp_hwp5::normalize_empty_runs_for_layout_evidence(doc);
}

/// Content-free structural comparison between the first-party HWP5 candidate and the current rhwp
/// semantic oracle. Production routing is not changed by this diagnostic.
pub fn hwp5_differential(bytes: &[u8]) -> Result<hwp_hwp5::DifferentialReport> {
    let native = hwp_hwp5::probe(bytes).map_err(|error| Error::Parse(error.to_string()))?;
    let semantic = RhwpEngine::new().parse(bytes, SourceFormat::Hwp5)?;
    Ok(hwp_hwp5::compare_with_semantic(&native, &semantic))
}

/// Fail-closed production-cutover diagnostic. An unsupported first-party parse becomes a static,
/// content-free ineligible result; rhwp is consulted only when the candidate parse succeeds, and
/// remains the production parser regardless of the result.
pub fn hwp5_own_parser_eligibility(bytes: &[u8]) -> Result<hwp_hwp5::OwnParserEligibilityReport> {
    let source = match hwp_hwp5::probe(bytes) {
        Ok(source) => source,
        Err(error) => return Ok(hwp_hwp5::rejected_eligibility(error.eligibility_code())),
    };
    let candidate = match hwp_hwp5::OwnHwp5Parser::new().parse(bytes) {
        Ok(candidate) => candidate,
        Err(error) => {
            return Ok(hwp_hwp5::rejected_eligibility_with_source(
                &source,
                error.eligibility_code(),
            ));
        }
    };
    let oracle = RhwpEngine::new().parse(bytes, SourceFormat::Hwp5)?;
    Ok(hwp_hwp5::compare_semantic_candidates_with_source(
        &source, &candidate, &oracle,
    ))
}

#[cfg(all(test, feature = "rhwp"))]
mod hwp5_candidate_tests {
    use super::*;
    use std::num::NonZeroU16;

    fn benchmark() -> Vec<u8> {
        std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../benchmarks/benchmark.hwp"
        ))
        .unwrap()
    }

    #[test]
    fn own_only_completes_benchmark_without_consulting_rhwp() {
        let doc = open_hwp5_own(&benchmark()).expect("strict first-party benchmark parse succeeds");
        assert_eq!(doc.origin, Some(SourceFormat::Hwp5));
        assert_eq!(doc.sections.len(), 1);
        assert!(!doc.sections[0].blocks.is_empty());
    }

    fn number(start: u16, position: PageNumberPosition) -> PageNumberDecoration {
        PageNumberDecoration {
            start: NonZeroU16::new(start).unwrap(),
            format: PageNumberFormat::Digit,
            position,
            prefix: None,
            suffix: None,
            dash: Some('-'),
        }
    }

    fn table_doc(rows: usize, spacing: HwpUnit) -> SemanticDoc {
        SemanticDoc {
            sections: vec![Section {
                blocks: vec![Block::Table(Table {
                    rows,
                    cols: 1,
                    source_anchor_spacing_after: spacing,
                    ..Table::default()
                })],
                ..Section::default()
            }],
            ..SemanticDoc::default()
        }
    }

    fn line_geometry(vertical_pos: HwpUnit) -> SourceLineGeometry {
        SourceLineGeometry {
            vertical_pos,
            height: 1_500,
            text_height: 1_200,
            baseline: 900,
            line_spacing: 300,
            column_start: 0,
            segment_width: 40_000,
        }
    }

    fn paragraph_doc(text_runs: &[&str], geometry: &[SourceLineGeometry]) -> SemanticDoc {
        SemanticDoc {
            sections: vec![Section {
                blocks: vec![Block::Paragraph(Paragraph {
                    runs: text_runs
                        .iter()
                        .map(|text| Run {
                            content: vec![Inline::Text((*text).into())],
                            ..Run::default()
                        })
                        .collect(),
                    source_line_geometry: geometry.to_vec(),
                    ..Paragraph::default()
                })],
                ..Section::default()
            }],
            ..SemanticDoc::default()
        }
    }

    fn owned_numbers(
        decoration: Option<PageNumberDecoration>,
        top_level_paragraphs: usize,
        marks: &[(hwp_hwp5::PageNumberSite, PageNumberMark)],
    ) -> hwp_hwp5::OwnedSectionPageNumbers {
        hwp_hwp5::OwnedSectionPageNumbers {
            facts: PageNumberFacts {
                decoration,
                ..PageNumberFacts::default()
            },
            top_level_paragraphs,
            marks: marks
                .iter()
                .map(|(site, mark)| hwp_hwp5::OwnedPageNumberMark {
                    site: *site,
                    mark: *mark,
                })
                .collect(),
        }
    }

    /// `[문단, 문단(표 호스트), 표(2×1), 문단]` — rhwp lift 의 순서(호스트 문단 뒤에 그 표).
    fn hosted_table_doc() -> SemanticDoc {
        let cell = |row| Cell {
            row,
            col: 0,
            blocks: vec![Block::Paragraph(Paragraph::default())],
            active: true,
            ..Cell::default()
        };
        SemanticDoc {
            sections: vec![Section {
                blocks: vec![
                    Block::Paragraph(Paragraph::default()),
                    Block::Paragraph(Paragraph::default()),
                    Block::Table(Table {
                        rows: 2,
                        cols: 1,
                        cells: vec![cell(0), cell(1)],
                        ..Table::default()
                    }),
                    Block::Paragraph(Paragraph::default()),
                ],
                ..Section::default()
            }],
            ..SemanticDoc::default()
        }
    }

    type MarkView = (Vec<Vec<PageNumberMark>>, Vec<Vec<PageNumberMark>>);

    fn marks_at(doc: &SemanticDoc) -> MarkView {
        let blocks = &doc.sections[0].blocks;
        let top = blocks
            .iter()
            .map(|block| match block {
                Block::Paragraph(paragraph) => paragraph.page_number_marks.clone(),
                Block::Table(_) => Vec::new(),
            })
            .collect();
        let Block::Table(table) = &blocks[2] else {
            unreachable!()
        };
        let cells = table
            .cells
            .iter()
            .map(|cell| match &cell.blocks[0] {
                Block::Paragraph(paragraph) => paragraph.page_number_marks.clone(),
                Block::Table(_) => Vec::new(),
            })
            .collect();
        (top, cells)
    }

    #[test]
    fn page_number_marks_merge_onto_rhwp_blocks_atomically() {
        use hwp_hwp5::PageNumberSite::{Cell as InCell, Paragraph as Top};
        let first = number(1, PageNumberPosition::BottomCenter);
        let one = NonZeroU16::MIN;
        let in_row = |row| InCell {
            paragraph: 1,
            table: 0,
            row,
            col: 0,
            cell_paragraph: 0,
        };
        let good = owned_numbers(
            Some(first),
            3,
            &[
                (in_row(0), PageNumberMark::Show),
                (in_row(1), PageNumberMark::Hide),
                (Top(2), PageNumberMark::Restart(one)),
            ],
        );

        let mut doc = hosted_table_doc();
        assert!(merge_owned_page_number_marks(
            &mut doc,
            std::slice::from_ref(&good)
        ));
        assert_eq!(doc.sections[0].page_number, Some(first));
        assert_eq!(
            marks_at(&doc),
            (
                vec![vec![], vec![], vec![], vec![PageNumberMark::Restart(one)]],
                vec![vec![PageNumberMark::Show], vec![PageNumberMark::Hide]],
            )
        );

        // 어긋나면 아무것도 바꾸지 않는다: 구역 수 · 최상위 문단 수 · 없는 칸 · 없는 표 · 다른 모양.
        // 어긋나면 표지는 하나도 붙이지 않고, 켜졌을 구역에 이유(SourceMismatch)를 남긴다.
        let untouched = |owned: &[hwp_hwp5::OwnedSectionPageNumbers], mut doc: SemanticDoc| {
            assert!(!merge_owned_page_number_marks(&mut doc, owned));
            assert_eq!(marks_at(&doc), marks_at(&hosted_table_doc()));
            if doc.sections[0].page_number.is_none() {
                assert_eq!(
                    doc.sections[0].page_number_off,
                    Some(PageNumberOff::SourceMismatch)
                );
            }
            doc.sections[0].page_number
        };
        assert_eq!(
            untouched(&[good.clone(), good.clone()], hosted_table_doc()),
            None
        );
        let mut short = good.clone();
        short.top_level_paragraphs = 4;
        assert_eq!(untouched(&[short], hosted_table_doc()), None);
        let missing_cell = owned_numbers(
            Some(first),
            3,
            &[
                (Top(0), PageNumberMark::Show),
                (in_row(5), PageNumberMark::Hide),
            ],
        );
        assert_eq!(untouched(&[missing_cell], hosted_table_doc()), None);
        let no_hosted_table = InCell {
            paragraph: 0,
            table: 0,
            row: 0,
            col: 0,
            cell_paragraph: 0,
        };
        let missing_table =
            owned_numbers(Some(first), 3, &[(no_hosted_table, PageNumberMark::Hide)]);
        assert_eq!(untouched(&[missing_table], hosted_table_doc()), None);
        let mut conflicting = hosted_table_doc();
        let other = number(1, PageNumberPosition::TopCenter);
        conflicting.sections[0].page_number = Some(other);
        assert_eq!(
            untouched(std::slice::from_ref(&good), conflicting),
            Some(other)
        );

        // 쪽 시작 번호가 0 이 아니거나, 둘째 구역인데 첫 문단에 새 번호가 없으면 그 구역은 켜지 않는다.
        let mut explicit_start = good.clone();
        explicit_start.facts.start_page = 3;
        let mut doc = hosted_table_doc();
        assert!(merge_owned_page_number_marks(&mut doc, &[explicit_start]));
        assert_eq!(doc.sections[0].page_number, None);
        assert_eq!(
            doc.sections[0].page_number_off,
            Some(PageNumberOff::NonzeroSectionStart)
        );
        assert_eq!(marks_at(&doc), marks_at(&hosted_table_doc()));
        assert_eq!(
            good.facts.resolve(1),
            Err(PageNumberOff::ContinuesPreviousSection)
        );

        // 추출이 실패하면 쪽 번호가 있었는지 모른다 — 조용히 넘기지 않고 이유를 남긴다.
        let mut doc = hosted_table_doc();
        assert!(!apply_page_number_extraction(
            &mut doc,
            Err(hwp_hwp5::Error::MissingStream("DocInfo"))
        ));
        assert_eq!(
            doc.sections[0].page_number_off,
            Some(PageNumberOff::SourceUnreadable)
        );
        // 배포용처럼 rhwp 는 열고 추출만 실패하는 문서: 구역이 여럿이어도 이유는 문서 단위 한 건이다.
        let mut doc = hosted_table_doc();
        let section = doc.sections[0].clone();
        doc.sections.extend([section.clone(), section]);
        assert!(!apply_page_number_extraction(
            &mut doc,
            Err(hwp_hwp5::Error::OpaqueBody(0x02))
        ));
        assert_eq!(
            doc.sections
                .iter()
                .map(|section| section.page_number_off)
                .collect::<Vec<_>>(),
            vec![Some(PageNumberOff::SourceUnreadable), None, None]
        );
        // 쪽 번호 제어가 없는 문서는 끈 것이 아니다.
        let mut doc = hosted_table_doc();
        assert!(apply_page_number_extraction(
            &mut doc,
            Ok(vec![owned_numbers(None, 3, &[])])
        ));
        assert_eq!(doc.sections[0].page_number_off, None);
    }

    #[test]
    fn production_hwp5_open_reads_page_numbers_without_a_whole_document_strict_parse() {
        let doc = Engine::open(&benchmark()).expect("production HWP5 open succeeds");
        assert_eq!(doc.sections.len(), 1);
        assert_eq!(
            doc.sections[0].page_number,
            open_hwp5_own(&benchmark()).unwrap().sections[0].page_number
        );
        let first_marks = |doc: &SemanticDoc| {
            doc.sections[0]
                .blocks
                .iter()
                .enumerate()
                .find_map(|(index, block)| match block {
                    Block::Paragraph(p) if !p.page_number_marks.is_empty() => {
                        Some((index, p.page_number_marks.clone()))
                    }
                    _ => None,
                })
        };
        // 쪽 번호 위치 · 새 번호가 첫 문단에 두 번씩(같은 값) — 그대로 표지가 된다.
        let one = NonZeroU16::MIN;
        assert_eq!(
            first_marks(&doc),
            Some((
                0,
                vec![
                    PageNumberMark::Show,
                    PageNumberMark::Restart(one),
                    PageNumberMark::Show,
                    PageNumberMark::Restart(one),
                ]
            ))
        );
        // 엄격 파싱은 쪽 번호와 무관한 레코드에서 실패하지만(BULLET 확장 · 구역 정의 자식) 쪽 번호는 읽힌다.
        for (name, top_paragraph) in [("benchmark1.hwp", 0usize), ("benchmark2.hwp", 4)] {
            let bytes = std::fs::read(format!(
                "{}/../../benchmarks/{name}",
                env!("CARGO_MANIFEST_DIR")
            ))
            .unwrap();
            let doc = Engine::open(&bytes).unwrap();
            assert_eq!(
                doc.sections[0].page_number,
                Some(number(1, PageNumberPosition::BottomCenter)),
                "{name}"
            );
            let (index, marks) = first_marks(&doc).expect(name);
            let ordinal = doc.sections[0].blocks[..index]
                .iter()
                .filter(|block| matches!(block, Block::Paragraph(_)))
                .count();
            assert_eq!(
                (ordinal, marks),
                (top_paragraph, vec![PageNumberMark::Show]),
                "{name}"
            );
        }
    }

    #[test]
    fn table_anchor_spacing_merge_is_atomic_for_topology_and_typed_conflicts() {
        let owned = table_doc(1, 300);

        let mut topology = table_doc(2, 0);
        assert!(!merge_owned_table_anchor_spacings(&mut topology, &owned));
        let Block::Table(table) = &topology.sections[0].blocks[0] else {
            unreachable!()
        };
        assert_eq!(table.source_anchor_spacing_after, 0);

        let mut conflict = table_doc(1, 200);
        assert!(!merge_owned_table_anchor_spacings(&mut conflict, &owned));
        let Block::Table(table) = &conflict.sections[0].blocks[0] else {
            unreachable!()
        };
        assert_eq!(table.source_anchor_spacing_after, 200);

        let mut compatible = table_doc(1, 0);
        assert!(merge_owned_table_anchor_spacings(&mut compatible, &owned));
        let Block::Table(table) = &compatible.sections[0].blocks[0] else {
            unreachable!()
        };
        assert_eq!(table.source_anchor_spacing_after, 300);
    }

    #[test]
    fn production_hwp5_open_enriches_owned_anchor_spacing_without_rhwp_ownership() {
        let bytes = benchmark();
        let owned = open_hwp5_own(&bytes).unwrap();
        let rhwp = RhwpEngine::new().parse(&bytes, SourceFormat::Hwp5).unwrap();
        let production = Engine::open(&bytes).unwrap();
        let spacing = |doc: &SemanticDoc, block: usize| match &doc.sections[0].blocks[block] {
            Block::Table(table) => table.source_anchor_spacing_after,
            Block::Paragraph(_) => panic!("expected canonical table block"),
        };

        for (block, expected) in [(1, 452), (15, 960), (32, 960)] {
            assert_eq!(spacing(&owned, block), expected);
            assert_eq!(spacing(&rhwp, block), 0, "rhwp lift is not the owner");
            assert_eq!(spacing(&production, block), expected);
        }
    }

    #[test]
    fn source_line_geometry_merge_is_atomic_and_run_boundary_neutral() {
        let geometry = line_geometry(100);
        let owned = paragraph_doc(&["a", "b"], &[geometry]);

        let mut compatible = paragraph_doc(&["ab"], &[]);
        assert!(merge_owned_source_line_geometry(&mut compatible, &owned));
        let Block::Paragraph(paragraph) = &compatible.sections[0].blocks[0] else {
            unreachable!()
        };
        assert_eq!(paragraph.source_line_geometry, vec![geometry]);

        let mut content_conflict = paragraph_doc(&["ac"], &[]);
        assert!(!merge_owned_source_line_geometry(
            &mut content_conflict,
            &owned
        ));
        let Block::Paragraph(paragraph) = &content_conflict.sections[0].blocks[0] else {
            unreachable!()
        };
        assert!(paragraph.source_line_geometry.is_empty());

        let existing = line_geometry(200);
        let mut typed_conflict = paragraph_doc(&["ab"], &[existing]);
        assert!(!merge_owned_source_line_geometry(
            &mut typed_conflict,
            &owned
        ));
        let Block::Paragraph(paragraph) = &typed_conflict.sections[0].blocks[0] else {
            unreachable!()
        };
        assert_eq!(paragraph.source_line_geometry, vec![existing]);

        let mut topology = paragraph_doc(&["ab"], &[]);
        topology.sections[0]
            .blocks
            .push(Block::Table(Table::default()));
        assert!(!merge_owned_source_line_geometry(&mut topology, &owned));
        let Block::Paragraph(paragraph) = &topology.sections[0].blocks[0] else {
            unreachable!()
        };
        assert!(paragraph.source_line_geometry.is_empty());
    }

    #[test]
    fn production_hwp5_open_enriches_owned_line_geometry_without_rhwp_ownership() {
        let bytes = benchmark();
        let owned = open_hwp5_own(&bytes).unwrap();
        let rhwp = RhwpEngine::new().parse(&bytes, SourceFormat::Hwp5).unwrap();
        let production = Engine::open(&bytes).unwrap();
        let count = |doc: &SemanticDoc| {
            doc.sections
                .iter()
                .flat_map(|section| &section.blocks)
                .filter_map(|block| match block {
                    Block::Paragraph(paragraph) => Some(paragraph.source_line_geometry.len()),
                    Block::Table(_) => None,
                })
                .sum::<usize>()
        };

        assert!(count(&owned) > 0);
        assert_eq!(count(&rhwp), 0, "rhwp lift is not the owner");
        assert_eq!(count(&production), count(&owned));
    }

    #[test]
    fn differential_is_content_free_and_deterministic() {
        let first = hwp5_differential(&benchmark()).unwrap();
        let second = hwp5_differential(&benchmark()).unwrap();
        eprintln!("{}", serde_json::to_string_pretty(&first).unwrap());
        assert_eq!(first, second);
        assert!(first.native.paragraphs > 0);
        assert!(first.oracle.paragraphs > 0);
        let json = serde_json::to_string(&first).unwrap();
        assert!(!json.contains("benchmark.hwp"));
        assert!(!json.contains("BodyText"));
        assert!(json.contains("topo-fnv1a64:"));
    }

    #[test]
    fn eligibility_uses_semantic_coordinates_and_is_content_free() {
        let legacy = hwp5_differential(&benchmark()).unwrap();
        let first = hwp5_own_parser_eligibility(&benchmark()).unwrap();
        let second = hwp5_own_parser_eligibility(&benchmark()).unwrap();
        assert_eq!(first, second);
        assert_eq!(first.schema, "auto-hwp.hwp5-own-parser-eligibility.v2");
        assert!(!first.eligible);
        assert_eq!(first.rejection_code, Some("render-parity-unproven"));
        let source = first.source_records.expect("source record classification");
        assert_eq!(source.paragraph_headers, 353);
        assert_eq!(source.run_position_tuples, 389);
        assert_eq!(source.control_headers.tables, 32);
        assert_eq!(source.control_headers.section_definitions, 1);
        assert_eq!(source.control_headers.column_definitions, 1);
        assert_eq!(source.control_headers.page_number_positions, 2);
        assert_eq!(source.control_headers.new_number_controls, 2);
        assert_eq!(source.control_headers.other, 0);
        assert_eq!(legacy.delta.paragraphs, 1);
        assert_eq!(legacy.delta.runs, 7);
        assert_eq!(legacy.delta.controls, 6);
        let comparison = first.comparison.as_ref().expect("owned benchmark parses");
        assert_eq!(comparison.schema, "auto-hwp.hwp5-semantic-differential.v2");
        assert!(comparison.text_matches);
        assert!(!comparison.topology_matches);
        assert_eq!(
            comparison.candidate.paragraphs,
            comparison.oracle.paragraphs
        );
        assert_eq!(comparison.candidate.controls, comparison.oracle.controls);
        assert_eq!(
            comparison.candidate.runs.body,
            comparison.oracle.runs.body + 2
        );
        assert_eq!(
            comparison.candidate.runs.table_cells,
            comparison.oracle.runs.table_cells + 4
        );
        assert_eq!(
            comparison.candidate.empty_text_runs.body,
            comparison.oracle.empty_text_runs.body + 2
        );
        assert_eq!(
            comparison.candidate.empty_text_runs.table_cells,
            comparison.oracle.empty_text_runs.table_cells + 4
        );
        assert!(comparison.empty_run_typography_equivalent);
        assert_eq!(comparison.empty_run_typography.len(), 6);
        assert_eq!(
            comparison
                .empty_run_typography
                .iter()
                .filter(|observation| observation.paragraph_has_visible_content)
                .count(),
            5
        );
        assert!(comparison
            .empty_run_typography
            .iter()
            .filter(|observation| !observation.paragraph_has_visible_content)
            .all(|observation| observation.effective_height_matches));
        let json = serde_json::to_string(&first).unwrap();
        assert!(!json.contains("benchmark.hwp"));
        assert!(!json.contains("BodyText"));
        assert!(json.contains("topo-fnv1a64:"));
    }

    #[test]
    fn unsupported_input_is_ineligible_without_dynamic_error_details() {
        let report = hwp5_own_parser_eligibility(b"fixture-input-marker").unwrap();
        assert!(!report.eligible);
        assert_eq!(report.rejection_code, Some("invalid-container"));
        assert!(report.source_records.is_none());
        assert!(report.comparison.is_none());
        let json = serde_json::to_string(&report).unwrap();
        assert!(!json.contains("fixture-input-marker"));
    }
}

/// **W4.4 — HWPX 수식 enrichment.** HWPX 파서는 `<hp:equation>` 을 verbatim(script + 박스)으로만
/// 잡아 `EquationRef::rendered_svg` 가 비어 있고, 그래서 own-render/HTML 이 스텁 박스를 그린다.
/// `.hwp` lift 는 062-5 에서 이미 rhwp 수식 엔진을 부르고 있으므로, 같은 엔진을
/// [`hwp_rhwp::equation_svg`] 로 **파스 직후 한 번** 더 돌려 캐시만 채운다 — 포맷만 바꿔 읽었다고
/// 수식이 박스로 퇴화하지 않게 하는 쌍둥이 맞춤이다.
///
/// 불변식: ① `rendered_svg` 는 DERIVED 캐시라 `script`/박스/`src_span` 은 손대지 않는다 → 무편집
/// HWPX 는 그대로 byte-verbatim 왕복한다. ② 이미 채워진 값은 덮지 않는다(멱등). ③ rhwp 미배선
/// 빌드/렌더 실패는 `None` → 종전 스텁 박스와 바이트동일.
fn enrich_equations(doc: &mut SemanticDoc) {
    for sec in &mut doc.sections {
        enrich_blocks(&mut sec.blocks);
        for deco in &mut sec.decorations {
            enrich_blocks(&mut deco.blocks);
        }
    }
}

/// [`enrich_equations`] 의 재귀 워커 — 표 셀(중첩 표 포함)과 각주/미주 본문까지 훑는다.
fn enrich_blocks(blocks: &mut [Block]) {
    for b in blocks {
        match b {
            Block::Paragraph(p) => {
                for run in &mut p.runs {
                    for inl in &mut run.content {
                        match inl {
                            Inline::Equation(eq) if eq.rendered_svg.is_none() => {
                                eq.rendered_svg = hwp_rhwp::equation_svg(eq);
                            }
                            Inline::Note(n) => enrich_blocks(&mut n.body),
                            _ => {}
                        }
                    }
                }
            }
            Block::Table(t) => {
                if let Some(caption) = &mut t.caption {
                    enrich_blocks(&mut caption.blocks);
                }
                for c in &mut t.cells {
                    enrich_blocks(&mut c.blocks);
                }
            }
        }
    }
}

// ---- HWPX edit/export (rhwp-free; the round-trip moat) ----

/// Open ANY supported document as an editable, HWPX-serializable `SemanticDoc`, reporting whether a
/// binary→HWPX conversion happened. A binary HW5 (`.hwp`) is lifted via rhwp (needs `--features
/// rhwp`) and serializes through the from-scratch synthesis path; an HWPX parses normally.
/// `was_converted` is true for `.hwp`/`.hwp3` so callers can surface what was lost ([`conversion_losses`]).
pub fn open_as_hwpx(bytes: &[u8]) -> Result<(SemanticDoc, bool)> {
    let was_converted = matches!(
        Engine::detect(bytes),
        SourceFormat::Hwp5 | SourceFormat::Hwp3
    );
    Ok((Engine::open(bytes)?, was_converted))
}

/// Serialize a SemanticDoc back to HWPX (verbatim passthrough + dirty-only re-emit).
pub fn serialize_hwpx(doc: &SemanticDoc) -> Result<Vec<u8>> {
    hwp_hwpx::HwpxWriter.serialize(doc)
}

/// How tables that came from a binary `.hwp` write their row heights into HWPX (`<hp:tbl noAdjust>`).
///
/// Where `noAdjust` comes from on export:
/// - **HWPX input**: the file's own `noAdjust` rides through untouched (verbatim span / in-place cell
///   patch); a whole-table re-emit writes back the value the parser read. This option never changes it.
/// - **`.hwp` input** (converted to HWPX): since 0.0.6 (#247/#275) every lifted table is written with
///   `noAdjust="1"`, because a `.hwp`'s stored row heights are the layout Hancom actually saved — that
///   keeps a round-trip on the same page count. Reopened as HWPX (no stored lines), a row keeps that
///   height and grows only where filled text would otherwise be hidden (#613) — so longer filled text
///   is drawn, and the page count can grow.
/// - **Tables inserted by an edit**: always `noAdjust="0"`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HwpRowHeights {
    /// `noAdjust="1"` — rows keep the `.hwp`'s saved heights (0.0.6 default; page-count faithful).
    #[default]
    Exact,
    /// `noAdjust="0"` — rows may grow with their content in Hancom (the pre-0.0.6 behaviour). Use
    /// when filling a `.hwp` form with generated content.
    Auto,
}

/// Options for [`serialize_hwpx_with`]. `Default` = exactly [`serialize_hwpx`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HwpxExportOptions {
    pub hwp_row_heights: HwpRowHeights,
}

/// [`serialize_hwpx`] with export options. Only tables lifted from a `.hwp` (`Provenance.source ==
/// Hwp5`) are affected; the in-memory document is not modified.
pub fn serialize_hwpx_with(doc: &SemanticDoc, opts: &HwpxExportOptions) -> Result<Vec<u8>> {
    if opts.hwp_row_heights == HwpRowHeights::Exact {
        return serialize_hwpx(doc);
    }
    fn relax(blocks: &mut [hwp_model::document::Block]) {
        for b in blocks {
            if let hwp_model::document::Block::Table(t) = b {
                if t.provenance.source == Some(SourceFormat::Hwp5) {
                    t.fixed_row_heights = false;
                }
                for c in &mut t.cells {
                    relax(&mut c.blocks);
                }
            }
        }
    }
    let mut doc = doc.clone();
    for sec in &mut doc.sections {
        relax(&mut sec.blocks);
    }
    serialize_hwpx(&doc)
}

/// Editor-open-safety gate on HWPX bytes.
pub fn validate_hwpx(bytes: &[u8]) -> SafetyReport {
    hwp_hwpx::HwpxWriter.validate_open_safety(bytes)
}

/// Crash-safe file write: never leave a half-written document where the user's original was.
///
/// We write `bytes` into a sibling temp file in the SAME directory as the (symlink-resolved) target
/// (so the final `rename` is an atomic intra-filesystem swap — a cross-device move would copy,
/// defeating the guarantee), `fsync` the data to disk, then `rename` over the target. A crash before
/// the rename leaves the original untouched; after it you get the new content — never a torn file.
/// On overwrite we copy the existing file's permissions onto the temp first, so the fresh-inode
/// rename does not reset mode to the umask default (which would silently widen access). A symlinked
/// path is resolved so we replace the link's target, preserving the link. The temp name carries the
/// pid + a process-local counter so a save never overwrites another's temp; a crash between create
/// and rename can still leave an orphan `.tmp` dotfile (harmless), and two saves racing on the same
/// target are last-rename-wins (still never torn). The parent dir is fsync'd best-effort for rename
/// durability.
pub fn atomic_write(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    // Resolve through a symlink so we replace the link's TARGET (preserving the link), not the link
    // itself. canonicalize fails for a not-yet-existing target (first save) — then write at `path`.
    let target = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());

    let dir = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| std::path::Path::new("."));
    let stem = target
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp = dir.join(format!(".{stem}.tmp.{}.{n}", std::process::id()));

    // Write + fsync into the temp file in its own scope so the handle is dropped before the rename.
    {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    // Preserve the existing file's permissions on overwrite — a fresh-inode rename would otherwise
    // reset mode to the umask default (e.g. 0o600 → 0o644), silently widening access.
    if let Ok(meta) = std::fs::metadata(&target) {
        let _ = std::fs::set_permissions(&tmp, meta.permissions());
    }
    // Atomic within a filesystem (old-or-new, never torn); clean up the temp if the swap fails.
    std::fs::rename(&tmp, &target).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })?;
    // Best-effort: fsync the directory entry so the rename itself survives a power loss.
    if let Ok(d) = std::fs::File::open(dir) {
        let _ = d.sync_all();
    }
    Ok(())
}

// ---- Own-engine pagination (rhwp-free; always available) ----

/// Page count of an EDITABLE `SemanticDoc` via OUR layout engine (`hwp-typeset` `NaiveLayout`) — no
/// rhwp, no synthesized-HWPX re-render. This is the page count for an EDITED document: the rhwp SVG
/// path is faithful only for the UNEDITED original, so an edited doc must page-count (and display)
/// from the IR, never by serializing the edited model to HWPX and re-rendering it through rhwp (which
/// can silently drop content — issue #196). Falls back to 1 page for an empty doc.
pub fn own_page_count(doc: &SemanticDoc) -> u32 {
    NaiveLayout
        .layout(doc, &NullFontMetrics)
        .map(|r| r.pages.len().max(1) as u32)
        .unwrap_or(1)
}

/// 한 쪽의 사용 높이 (이슈 294).
///
/// 쪽수가 어긋나는데 **왜** 어긋나는지 볼 도구가 없었다. `--rows`(행 높이)·`--cells`(줄 수)는
/// 있는데 쪽별 자료가 없어서, "내용 높이는 맞는데 쪽만 더 쓴다" 를 확인만 하고 **어느 쪽에서
/// 비는지** 를 못 봤다(#247).
#[derive(Clone, Copy, Debug)]
pub struct PageFill {
    /// 1부터 세는 쪽 번호.
    pub page: usize,
    /// 본문에 실제로 들어찬 높이 (HWPUNIT) — 줄들의 `vert_pos + vert_size` 최대값.
    pub used: f64,
    /// 그 쪽의 본문 높이 (HWPUNIT).
    pub body: f64,
    /// 이 쪽에 놓인 것의 개수(글리프+이미지+표). 0 이면 정말로 빈 쪽이다.
    pub items: usize,
    /// 이 쪽에 표가 놓인 블록 구간 `(첫, 끝)` — 없으면 `None` (이슈 296).
    ///
    /// 글리프에는 블록 인덱스가 없어서 **표가 없는 쪽은 비어 있다.** 정부 양식은 표 중심이라
    /// 대부분 잡히지만, 본문만 있는 쪽은 못 낸다 — 그건 엔진에 블록을 실어야 하는 일이다.
    pub blocks: Option<(usize, usize)>,
    /// 다음 쪽 첫 표의 높이 (HWPUNIT) — 역산한 **근사**다.
    ///
    /// ⚠️ 중첩 표가 바깥 블록 번호를 달고 쪼개진 표가 범위를 왜곡해서, 표인데도 안 잡히는
    /// 블록이 있다(#296). **`break_reason` 이 있으면 그쪽을 믿는다.**
    pub next_block_height: Option<f64>,
    /// 이 쪽에 그려진 **공백 아닌 글자 수** (이슈 321).
    ///
    /// 저장 `lineseg` 가 제거된 문서(변환 HWPX)에서 「쪽당 얼마나 담았나」를 재는 유일한
    /// 공통 기준이다 — 한컴 쪽은 `page_text_anchors` 의 글자를 **같은 방식**으로 센다.
    ///
    /// **줄 수를 쓰지 않는 이유**: 「서로 다른 baseline 의 개수」는 줄 수가 아니다.
    /// 나란한 셀의 줄이 같은 baseline 을 공유하면 하나로 합쳐지고, **두 엔진이 다르게
    /// 합친다** — 실측으로 `복학원서.hwp` 는 저장 lineseg 기준 **100% 정확**인데
    /// baseline 개수로는 `우리 39 · 한컴 60` 으로 벌어졌다. 그 수로 재면 틀린다.
    pub chars: usize,
    /// 이 쪽 글리프의 **서로 다른 baseline 개수**. 줄 수가 **아니다**(위 설명) —
    /// 같은 쪽 안의 수직 분포를 보는 참고 값이다.
    pub baselines: usize,
    /// 그려진 글자의 **아래끝** (HWPUNIT, 본문 상자 기준) — `used` 는 표·이미지까지 포함하는데
    /// 이 값은 글자만 본다. 한컴의 `max(top + height)` 와 맞댄다.
    pub text_bottom: f64,
    /// 이 쪽을 **시작시킨** break 의 기록 (이슈 299) — 조판기가 그 자리에서 남긴 것이다.
    ///
    /// `(사유, 일으킨 블록, 들어가려던 높이, 남아 있던 높이)`. **`needed <= available` 인데
    /// 넘겼다면 그게 잃은 쪽이다.** 역산이 아니라 조판기의 증언이라 구멍이 없다.
    ///
    /// **블록 번호가 함께 있어야 쓸모가 있다**(이슈 307). `blocks` 는 표가 놓인 구간이라
    /// 본문만 있는 쪽은 비어 있고, 백지 쪽은 놓인 것이 없어서 **언제나** 비어 있다 —
    /// 그러면 「무엇이 이 쪽을 만들었나」를 물을 대상이 없다.
    pub break_reason: Option<(BreakReason, usize, f64, f64)>,
}

impl PageFill {
    /// 남는 공간 (HWPUNIT). 음수면 본문을 넘겼다는 뜻이다.
    pub fn slack(&self) -> f64 {
        self.body - self.used
    }
    /// 채움 비율 (0.0~1.0+).
    pub fn ratio(&self) -> f64 {
        if self.body > 0.0 {
            self.used / self.body
        } else {
            0.0
        }
    }
}

/// 쪽별 사용 높이 (이슈 294).
///
/// **`NaiveLayout` 의 `lines` 로는 못 잰다.** 거기서 표는 세로 커서만 진행시키고 `lines` 를
/// 만들지 않아서, 표만 있는 쪽이 "줄 0개" 로 보인다 — 처음에 그걸 「빈 쪽」으로 잘못 셌다.
///
/// 그래서 **실제로 그리는 경로**(`place_doc`)를 쓴다. `PlacedPage` 는 글리프·이미지·표 상자를
/// 모두 들고 있으므로, 그 아래끝의 최대값이 그 쪽이 실제로 쓴 높이다. `place_doc` 과
/// `NaiveLayout` 은 쪽수가 LOCKSTEP 이라 쪽 경계도 같다.
pub fn own_page_fills(doc: &SemanticDoc) -> Vec<PageFill> {
    // **채점과 같은 메트릭을 써야 한다.** `layout-check` 의 점수는 `shaper` 일 때 실제 폰트
    // advance 로 채점하는데, 진단기가 `NullFontMetrics` 를 쓰면 **다른 쪽수**가 나온다 —
    // 실측으로 한 문서에서 진단 3쪽 · 점수 4쪽이 나왔다. 같은 것을 말하지 않는 도구는
    // 추적을 늦출 뿐이다.
    #[cfg(feature = "shaper")]
    let fonts = hwp_typeset::RealFontMetrics::new();
    #[cfg(not(feature = "shaper"))]
    let fonts = hwp_typeset::ApproxFontMetrics;
    let body = doc
        .sections
        .first()
        .map(|s| hwp_typeset::body_box(&s.page).3)
        .unwrap_or(0.0);
    let placed = hwp_typeset::place_doc(doc, &fonts);
    // 사유는 오라클 경로(`NaiveLayout`)가 남긴다. `place_doc` 과 쪽수가 LOCKSTEP 이라 쪽 번호가
    // 같은 자리를 가리킨다(불변식 2).
    let reasons: std::collections::BTreeMap<usize, (BreakReason, usize, f64, f64)> = NaiveLayout
        .layout(doc, &fonts)
        .map(|r| {
            r.breaks
                .iter()
                .map(|b| (b.page, (b.reason, b.block, b.needed, b.available)))
                .collect()
        })
        .unwrap_or_default();
    placed
        .pages
        .iter()
        .enumerate()
        .map(|(i, p)| {
            // 글리프는 베이스라인 기준이라 아래끝을 EM 만큼 여유로 본다(정확한 디센트는
            // 폰트마다 다르고, 여기서 재는 것은 "얼마나 찼는가" 라 그 정도면 충분하다).
            let glyph_bottom = p
                .glyphs
                .iter()
                .map(|g| g.baseline + g.size * 0.25)
                .fold(0.0f64, f64::max);
            let image_bottom = p.images.iter().map(|m| m.y + m.h).fold(0.0f64, f64::max);
            let table_bottom = p.tables.iter().map(|t| t.y + t.h).fold(0.0f64, f64::max);
            let blocks = if p.tables.is_empty() {
                None
            } else {
                Some((
                    p.tables.iter().map(|t| t.block).min().unwrap_or(0),
                    p.tables.iter().map(|t| t.block).max().unwrap_or(0),
                ))
            };
            // 다음 쪽의 **첫** 표(블록이 가장 이른 것)의 높이. 그게 이 쪽에 밀린 후보다.
            let next_block_height = placed
                .pages
                .get(i + 1)
                .and_then(|n| n.tables.iter().min_by_key(|t| t.block).map(|t| t.h));
            // 이슈 321 — 서로 다른 baseline 의 개수가 곧 줄 수다. 부동소수 비교를 피하려고
            // 1 HWPUNIT 로 반올림해 센다(한 줄 안의 글리프는 baseline 이 정확히 같다).
            let mut baselines: Vec<i64> =
                p.glyphs.iter().map(|g| g.baseline.round() as i64).collect();
            baselines.sort_unstable();
            baselines.dedup();
            let chars = p.glyphs.iter().filter(|g| !g.ch.is_whitespace()).count();
            PageFill {
                page: i + 1,
                used: glyph_bottom.max(image_bottom).max(table_bottom),
                body,
                items: p.glyphs.len() + p.images.len() + p.tables.len(),
                chars,
                baselines: baselines.len(),
                text_bottom: glyph_bottom,
                blocks,
                next_block_height,
                break_reason: reasons.get(&(i + 1)).copied(),
            }
        })
        .collect()
}

// ---- rhwp bootstrap render path (feature `rhwp`) ----
// Faithful "원본 그대로" view via the vendored rhwp, in-process. ONLY for the UNEDITED original (a
// view-only faithful render); an edited document displays + paginates from the IR (`own_page_count`
// + the JSX/CSS→HTML projection), never by re-rendering synthesized HWPX through rhwp.

/// Page count of raw bytes via the rhwp bootstrap (faithful original render).
#[cfg(feature = "rhwp")]
pub fn page_count(bytes: &[u8]) -> Result<u32> {
    hwp_rhwp::page_count(bytes)
}

/// Render one page to faithful SVG via the rhwp bootstrap.
#[cfg(feature = "rhwp")]
pub fn render_page_svg(bytes: &[u8], page: u32) -> Result<String> {
    hwp_rhwp::render_page_svg(bytes, page)
}

/// What a `.hwp` → HWPX conversion dropped, by kind ([`hwp_rhwp::conversion_losses`]).
#[cfg(feature = "rhwp")]
pub use hwp_rhwp::{conversion_losses, Loss};

/// Score OUR layout engine (line-breaking + pagination) against Hancom's actual layout — the
/// linesegs rhwp parses out of the original `.hwp`. The measurable oracle for the layout engine.
#[cfg(feature = "rhwp")]
pub use hwp_rhwp::{
    layout_fidelity, layout_fidelity_all_cells, table_row_audit, LayoutFidelity, RowAudit,
    TableRowAuditReport,
};

/// Persistent layout/render cache (engine seam 1): reuse ONE parsed document across page renders
/// so scrolling does not re-parse per page. Hold one per open document; it self-invalidates when
/// the input bytes change.
#[cfg(feature = "rhwp")]
pub use hwp_rhwp::RenderCache;

/// WYSIWYG caret geometry (engine half of click-to-edit): per-page glyph boxes, pure hit-test /
/// caret-rect over them, and the stable-key↔NodeId resolver. See `hwp_rhwp` for the model + caveats.
#[cfg(feature = "rhwp")]
pub use hwp_rhwp::{
    caret_rect_in_page, hit_test_page, node_to_section_para_ord, page_glyph_boxes,
    page_text_anchors, parse_stable_key, resolve_key_to_node, CaretRect, GlyphBox, HitTarget,
    ParsedKey, TextAnchor,
};

#[cfg(test)]
mod inplace_tests {
    use super::*;
    use hwp_ops::{apply, EditSession, Op, Range};

    fn showcase() -> Vec<u8> {
        let p = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../corpus/hwpx/FormattingShowcase.hwpx"
        );
        std::fs::read(p).unwrap()
    }

    /// Find a simple, single-run editable paragraph's NodeId (a bullet).
    fn first_simple_node(doc: &SemanticDoc) -> NodeId {
        doc.sections[0]
            .blocks
            .iter()
            .find_map(|b| match b {
                Block::Paragraph(p) => {
                    let id = p.id?;
                    let src = p.source.as_ref()?;
                    (src.simple && p.runs.len() == 1 && !p.runs[0].content.is_empty()).then_some(id)
                }
                _ => None,
            })
            .expect("an editable single-run paragraph")
    }

    /// P2: an in-place SetCharPr op addresses an existing paragraph by NodeId, re-formats it
    /// (bold+red), and re-emits ONLY that paragraph — through the real op-bus + serializer.
    #[test]
    fn setcharpr_op_edits_existing_paragraph_in_place() {
        let mut doc = Engine::open(&showcase()).unwrap();
        // Find a simple, single-run paragraph (a bullet) and grab its NodeId.
        let para_text = |p: &Paragraph| -> String {
            p.runs
                .iter()
                .flat_map(|r| r.content.iter())
                .filter_map(|i| match i {
                    Inline::Text(t) => Some(t.as_str()),
                    _ => None,
                })
                .collect()
        };
        let target = doc.sections[0].blocks.iter().find_map(|b| match b {
            Block::Paragraph(p) => {
                let id = p.id?;
                let src = p.source.as_ref()?;
                (src.simple && p.runs.len() == 1 && para_text(p).contains("표와 셀 병합"))
                    .then_some(id)
            }
            _ => None,
        });
        let node = target.expect("found an editable single-run paragraph");

        apply(
            &mut doc,
            &Op::SetCharPr {
                range: Range {
                    start: node,
                    end: node,
                },
                shape: CharShape {
                    bold: true,
                    text_color: Color::from_hex("#C00000").unwrap(),
                    ..Default::default()
                },
            },
        )
        .unwrap();

        let out = serialize_hwpx(&doc).unwrap();
        assert!(validate_hwpx(&out).ok, "editor-open-safety");
        let doc2 = Engine::open(&out).unwrap();
        assert!(
            doc2.plain_text().contains("표와 셀 병합"),
            "edited text preserved"
        );
        assert!(
            doc2.plain_text().contains("형식 테스트 문서"),
            "other content preserved"
        );
        let _ = std::fs::write(std::env::temp_dir().join("setcharpr-op.hwpx"), &out);
    }

    /// SetCharPr on a structural (non-simple) paragraph must error, never silently drop the edit.
    #[test]
    fn setcharpr_refuses_non_simple_paragraph() {
        let mut doc = Engine::open(&showcase()).unwrap();
        let structural = doc.sections[0].blocks.iter().find_map(|b| match b {
            Block::Paragraph(p) => {
                let id = p.id?;
                (!p.source.as_ref()?.simple).then_some(id)
            }
            _ => None,
        });
        if let Some(node) = structural {
            let r = apply(
                &mut doc,
                &Op::SetCharPr {
                    range: Range {
                        start: node,
                        end: node,
                    },
                    shape: CharShape {
                        bold: true,
                        ..Default::default()
                    },
                },
            );
            assert!(r.is_err(), "structural paragraph edit is refused");
        }
    }

    /// Phase 5: InsertText + DeleteRange edit an existing paragraph's text in place (Caret offsets),
    /// surviving round-trip + open-safety; a literal `&`/`<` exercises the xml_escape path.
    #[test]
    fn inserttext_deleterange_ops_edit_text_in_place() {
        use hwp_ops::Caret;
        let mut doc = Engine::open(&showcase()).unwrap();
        let node = first_simple_node(&doc);
        // Insert text (incl. XML-special chars) at the start of the paragraph.
        apply(
            &mut doc,
            &Op::InsertText {
                at: Caret { node, offset: 0 },
                text: "A&B<C 삽입 ".into(),
            },
        )
        .unwrap();
        let out = serialize_hwpx(&doc).unwrap();
        assert!(validate_hwpx(&out).ok, "open-safety after insert");
        let doc2 = Engine::open(&out).unwrap();
        assert!(
            doc2.plain_text().contains("A&B<C 삽입"),
            "inserted text (with &/< ) round-trips"
        );

        // Now delete the first 3 chars of that same paragraph and re-export.
        let node2 = first_simple_node(&doc2);
        let mut doc2 = doc2;
        apply(
            &mut doc2,
            &Op::DeleteRange {
                start: Caret {
                    node: node2,
                    offset: 0,
                },
                end: Caret {
                    node: node2,
                    offset: 3,
                },
            },
        )
        .unwrap();
        let out2 = serialize_hwpx(&doc2).unwrap();
        assert!(validate_hwpx(&out2).ok, "open-safety after delete");
        let _ = std::fs::write(std::env::temp_dir().join("inserttext-op.hwpx"), &out);
        let _ = std::fs::write(std::env::temp_dir().join("deleterange-op.hwpx"), &out2);
    }

    /// Phase 4: SetRunCharPr formats a sub-paragraph char range, splitting runs, and re-emits in
    /// place — header gains the charPr, plain text + other paragraphs are preserved, file opens.
    #[test]
    fn setruncharpr_op_formats_sub_paragraph_range() {
        let mut doc = Engine::open(&showcase()).unwrap();
        // A simple paragraph with enough text to carve a sub-range out of.
        let target = doc.sections[0].blocks.iter().find_map(|b| match b {
            Block::Paragraph(p) => {
                let id = p.id?;
                let src = p.source.as_ref()?;
                let chars: usize = p
                    .runs
                    .iter()
                    .flat_map(|r| r.content.iter())
                    .map(|i| match i {
                        Inline::Text(t) => t.chars().count(),
                        _ => 0,
                    })
                    .sum();
                (src.simple && chars >= 4).then_some((id, chars))
            }
            _ => None,
        });
        let (node, chars) = target.expect("a simple paragraph with >=4 chars");
        let before_text = doc.plain_text();

        apply(
            &mut doc,
            &Op::SetRunCharPr {
                para: node,
                start: 1,
                end: (chars - 1).min(3),
                shape: CharShape {
                    bold: true,
                    text_color: Color::from_hex("#1F4E79").unwrap(),
                    ..Default::default()
                },
            },
        )
        .unwrap();

        let out = serialize_hwpx(&doc).unwrap();
        assert!(validate_hwpx(&out).ok, "editor-open-safety");
        let doc2 = Engine::open(&out).unwrap();
        assert_eq!(
            doc2.plain_text(),
            before_text,
            "sub-range formatting preserves all text"
        );
        let _ = std::fs::write(std::env::temp_dir().join("setruncharpr-op.hwpx"), &out);
    }

    /// Phase 3: SetParaPr through the op-bus re-shapes an existing paragraph (center align) and
    /// re-emits it; ApplyStyle re-points another at a named style. Both survive round-trip + open.
    #[test]
    fn setparapr_and_applystyle_ops_edit_in_place() {
        let mut doc = Engine::open(&showcase()).unwrap();
        let node = first_simple_node(&doc);

        let shape = ParaShape {
            align: HorizontalAlign::Center,
            ..Default::default()
        };
        apply(
            &mut doc,
            &Op::SetParaPr {
                range: Range {
                    start: node,
                    end: node,
                },
                shape,
            },
        )
        .unwrap();

        // A second simple paragraph gets a named style.
        let node2 = doc.sections[0].blocks.iter().find_map(|b| match b {
            Block::Paragraph(p) => {
                let id = p.id?;
                (id != node && p.source.as_ref()?.simple).then_some(id)
            }
            _ => None,
        });
        if let Some(n2) = node2 {
            apply(
                &mut doc,
                &Op::ApplyStyle {
                    range: Range { start: n2, end: n2 },
                    style: "개요 1".into(),
                },
            )
            .unwrap();
        }

        let out = serialize_hwpx(&doc).unwrap();
        assert!(validate_hwpx(&out).ok, "editor-open-safety");
        let doc2 = Engine::open(&out).unwrap();
        assert!(
            doc2.plain_text().contains("형식 테스트 문서"),
            "content preserved"
        );
        let _ = std::fs::write(std::env::temp_dir().join("setparapr-op.hwpx"), &out);
    }

    /// Phase 6: SetParaPr / ApplyStyle are ALLOWED on a structural (non-simple) paragraph (they
    /// only patch the open tag), but body-rebuilding ops (SetCharPr / SetRunCharPr / InsertText /
    /// DeleteRange) are still REFUSED so structural content is never silently dropped.
    #[test]
    fn nonsimple_paragraph_allows_open_tag_edits_refuses_body_edits() {
        use hwp_ops::Caret;
        let mut doc = Engine::open(&showcase()).unwrap();
        let structural = doc.sections[0].blocks.iter().find_map(|b| match b {
            Block::Paragraph(p) => {
                let id = p.id?;
                (!p.source.as_ref()?.simple).then_some(id)
            }
            _ => None,
        });
        let Some(node) = structural else { return };
        let r = Range {
            start: node,
            end: node,
        };

        // Open-tag-only edits succeed.
        apply(
            &mut doc,
            &Op::SetParaPr {
                range: r.clone(),
                shape: ParaShape {
                    align: HorizontalAlign::Center,
                    ..Default::default()
                },
            },
        )
        .unwrap();
        apply(
            &mut doc,
            &Op::ApplyStyle {
                range: r.clone(),
                style: "개요 1".into(),
            },
        )
        .unwrap();

        // Body-rebuilding edits are refused.
        assert!(apply(
            &mut doc,
            &Op::SetCharPr {
                range: r.clone(),
                shape: CharShape {
                    bold: true,
                    ..Default::default()
                }
            }
        )
        .is_err());
        assert!(apply(
            &mut doc,
            &Op::SetRunCharPr {
                para: node,
                start: 0,
                end: 1,
                shape: CharShape {
                    bold: true,
                    ..Default::default()
                }
            }
        )
        .is_err());
        assert!(apply(
            &mut doc,
            &Op::InsertText {
                at: Caret { node, offset: 0 },
                text: "X".into()
            }
        )
        .is_err());
        assert!(apply(
            &mut doc,
            &Op::DeleteRange {
                start: Caret { node, offset: 0 },
                end: Caret { node, offset: 1 }
            }
        )
        .is_err());

        // The open-tag edits round-trip + open, with structural content preserved.
        let out = serialize_hwpx(&doc).unwrap();
        assert!(
            validate_hwpx(&out).ok,
            "structural-paragraph open-tag edit opens"
        );
        let doc2 = Engine::open(&out).unwrap();
        assert!(
            doc2.sections[0].blocks.iter().any(
                |b| matches!(b, Block::Paragraph(p) if p.source.as_ref().is_some_and(|s| !s.simple))
                    || matches!(b, Block::Table(_))
            ),
            "structural content survived"
        );
        let _ = std::fs::write(std::env::temp_dir().join("nonsimple-parapr.hwpx"), &out);
    }

    /// DIAGNOSTIC: does a HW5 (.hwp) document round-trip to a valid HWPX today? (Critical: HWP
    /// compatibility.) Reports serialize Ok/Err + open-safety + how much content the lift captured.
    #[cfg(feature = "rhwp")]
    #[test]
    #[ignore = "diagnostic; run with --features rhwp --ignored --nocapture"]
    fn hwp5_to_hwpx_export_behavior() {
        let p = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../benchmarks/benchmark.hwp"
        );
        let bytes = std::fs::read(p).unwrap();
        assert_eq!(
            Engine::detect(&bytes),
            SourceFormat::Hwp5,
            "benchmark.hwp is HW5"
        );
        let doc = Engine::open(&bytes).unwrap();
        let blocks: usize = doc.sections.iter().map(|s| s.blocks.len()).sum();
        let text_len = doc.plain_text().len();
        match serialize_hwpx(&doc) {
            Ok(b) => eprintln!(
                "HWP5→HWPX: serialize OK · {} bytes · open_safe={} · sections={} · blocks={} · text={}B",
                b.len(),
                validate_hwpx(&b).ok,
                doc.sections.len(),
                blocks,
                text_len
            ),
            Err(e) => eprintln!("HWP5→HWPX: serialize ERR: {e} · sections={} · blocks={} · text={}B", doc.sections.len(), blocks, text_len),
        }
    }

    /// Track A Phase 1 acceptance: a binary .hwp now CONVERTS to a valid, open-safe HWPX whose text
    /// round-trips. (Before the from-scratch synthesis path, serialize_hwpx errored "no original
    /// HWPX provenance".) Formatting fidelity is Phase 2+; this pins the plumbing: text in → text
    /// out, openable. Writes the artifact to TMPDIR for the LibreOffice+H2Orestart oracle.
    #[cfg(feature = "rhwp")]
    #[test]
    fn hwp5_converts_to_openable_hwpx_with_text_roundtrip() {
        let bytes = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../benchmarks/benchmark.hwp"
        ))
        .unwrap();
        let doc = Engine::open(&bytes).unwrap();
        let original = doc.plain_text();
        assert!(!original.trim().is_empty(), "lift must capture text");

        let out = serialize_hwpx(&doc).expect("HWP5→HWPX must serialize (was erroring)");
        assert!(validate_hwpx(&out).ok, "converted HWPX must be open-safe");

        // Reopen the converted HWPX and confirm every non-whitespace character survives. (The
        // Skeleton's secPr stub contributes one leading empty paragraph; lifted text follows it.)
        // Every non-whitespace character must survive — including multi-paragraph table cells and
        // tables nested inside cells (the benchmark has 10), which the cell emitter handles recursively.
        let reopened = Engine::open(&out).unwrap();
        let norm = |s: &str| s.split_whitespace().collect::<String>();
        assert_eq!(
            norm(&reopened.plain_text()),
            norm(&original),
            "text must round-trip through conversion"
        );

        let _ = std::fs::write(std::env::temp_dir().join("benchmark-converted.hwpx"), &out);
    }

    /// Track A Phase 2: the DEEP lift captures per-run character formatting + paragraph shapes, and
    /// the converter synthesizes them into the HWPX header pools. (Phase 1 was text-only.)
    #[cfg(feature = "rhwp")]
    #[test]
    fn hwp5_lift_captures_formatting_and_synthesizes_charpr() {
        let bytes = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../benchmarks/benchmark.hwp"
        ))
        .unwrap();
        let doc = Engine::open(&bytes).unwrap();

        // Pools translated (index 0 = default, then the document's real shapes).
        assert!(
            doc.char_shapes.len() > 1,
            "char_shape pool translated: {}",
            doc.char_shapes.len()
        );
        assert!(
            doc.para_shapes.len() > 1,
            "para_shape pool translated: {}",
            doc.para_shapes.len()
        );
        assert!(
            !doc.header_pools.char.is_empty(),
            "header_pools mirrored for the editor"
        );

        // Run splitting + non-default formatting captured.
        let runs: usize = doc
            .sections
            .iter()
            .flat_map(|s| &s.blocks)
            .map(|b| match b {
                Block::Paragraph(p) => p.runs.len(),
                _ => 0,
            })
            .sum();
        let formatted_shapes = doc.char_shapes.iter().filter(|c| !c.is_default()).count();
        let bold = doc.char_shapes.iter().filter(|c| c.bold).count();
        let colored = doc
            .char_shapes
            .iter()
            .filter(|c| c.text_color != crate::Color::default())
            .count();
        let aligned = doc
            .para_shapes
            .iter()
            .filter(|p| p.align != HorizontalAlign::Justify)
            .count();
        eprintln!(
            "Phase2: char_shapes={} para_shapes={} runs={} formatted={} bold={} colored={} non-justify-paras={}",
            doc.char_shapes.len(), doc.para_shapes.len(), runs, formatted_shapes, bold, colored, aligned
        );
        assert!(
            formatted_shapes > 0,
            "at least one non-default char_shape (formatting captured)"
        );

        // The synthesized header gains charPr entries beyond the Skeleton's 7 (itemCnt grows), and
        // the open-safety gate still passes.
        let out = serialize_hwpx(&doc).unwrap();
        assert!(
            validate_hwpx(&out).ok,
            "converted HWPX stays open-safe with synthesized shapes"
        );
        let pkg = hwp_hwpx::package::Package::open(&out).unwrap();
        let header = String::from_utf8(pkg.read_header().unwrap()).unwrap();
        let char_cnt = hwp_hwpx::synth::max_pool_id(&header, "charProperties");
        eprintln!(
            "Phase2: synthesized charProperties max id = {char_cnt} (Skeleton default max = 6)"
        );
        assert!(
            char_cnt > 6,
            "synthesized at least one charPr beyond the Skeleton's pool"
        );
        // The actual formatting reached the header (not just a bigger pool): bold + a real color.
        assert!(
            header.contains("<hh:bold/>"),
            "a bold charPr was synthesized into the header"
        );
        let has_color = header
            .match_indices("textColor=\"#")
            .any(|(i, _)| !header[i..].starts_with("textColor=\"#000000"));
        assert!(
            has_color,
            "a non-black textColor was synthesized into the header"
        );
    }

    /// Track A Phase 3: the converted HWPX carries the .hwp's OWN page geometry — orientation, size,
    /// margins — instead of inheriting the Skeleton stub's hardcoded landscape A4. benchmark.hwp is
    /// portrait A4, so its secPr must read landscape="WIDELY" with portrait dimensions — OWPML의
    /// 토큰 의미는 직관과 반대다(실물 한컴 세로 문서 다수가 WIDELY, H2Orestart도 NARROWLY=가로로
    /// 해석 — synth.rs pagePr 패치 주석의 실측 근거 참조).
    #[cfg(feature = "rhwp")]
    #[test]
    fn hwp5_page_geometry_is_lifted_not_skeleton_landscape() {
        let bytes = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../benchmarks/benchmark.hwp"
        ))
        .unwrap();
        let doc = Engine::open(&bytes).unwrap();
        assert!(!doc.sections[0].page.landscape, "benchmark is portrait");
        assert!(
            doc.sections[0].page_edited,
            "page marked edited so the secPr is patched"
        );

        let out = serialize_hwpx(&doc).unwrap();
        let pkg = hwp_hwpx::package::Package::open(&out).unwrap();
        let sec0 = String::from_utf8(pkg.read_part("Contents/section0.xml").unwrap()).unwrap();
        let pagepr = &sec0[sec0.find("<hp:pagePr").expect("has pagePr")..][..120];
        assert!(
            pagepr.contains(r#"landscape="WIDELY""#),
            "portrait must serialize as WIDELY (OWPML inverted semantics): {pagepr}"
        );
        assert!(
            pagepr.contains(r#"width="59528""#),
            "portrait A4 width (210mm), not landscape: {pagepr}"
        );
    }

    /// Track A Tier-3 (frontier safe-drop): a doc with draw shapes / OLE — features we do NOT yet
    /// faithfully convert — still converts to an open-safe HWPX with all OTHER content preserved
    /// (shapes/OLE are dropped, never emitted as malformed/blank objects that would corrupt the doc).
    #[cfg(feature = "rhwp")]
    #[test]
    fn hwp5_shapes_drop_safely() {
        for f in ["draw-group.hwp", "shape-001.hwp", "한셀OLE.hwp"] {
            let path = format!("{}/../../corpus/hwp/{}", env!("CARGO_MANIFEST_DIR"), f);
            let bytes = std::fs::read(&path).unwrap();
            let doc = Engine::open(&bytes).unwrap();
            let out = serialize_hwpx(&doc).unwrap_or_else(|e| panic!("{f} must convert: {e}"));
            assert!(
                validate_hwpx(&out).ok,
                "{f} converts to an open-safe HWPX (shapes/OLE dropped)"
            );
        }
    }

    /// Track A Tier-3: hyperlinks are lifted (Control::Field + FieldType::Hyperlink →
    /// FieldBegin/FieldEnd markers) and emitted as balanced <hp:fieldBegin>/<hp:fieldEnd> pairs.
    #[cfg(feature = "rhwp")]
    #[test]
    fn hwp5_hyperlinks_convert_to_balanced_fields() {
        let bytes = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../corpus/hwp/tac-img-02.hwp"
        ))
        .unwrap();
        let doc = Engine::open(&bytes).unwrap();
        let begins = doc
            .sections
            .iter()
            .flat_map(|s| &s.blocks)
            .map(|b| match b {
                Block::Paragraph(p) => p
                    .runs
                    .iter()
                    .flat_map(|r| &r.content)
                    .filter(|i| matches!(i, Inline::FieldBegin(_)))
                    .count(),
                _ => 0,
            })
            .sum::<usize>();
        assert!(begins > 0, "lift captured hyperlink fields: {begins}");

        let out = serialize_hwpx(&doc).unwrap();
        // validate_hwpx includes the field begin/end pairing gate (an unpaired field corrupts the doc).
        assert!(validate_hwpx(&out).ok, "hyperlink output open-safe");
        let pkg = hwp_hwpx::package::Package::open(&out).unwrap();
        let sec0 = String::from_utf8(pkg.read_part("Contents/section0.xml").unwrap()).unwrap();
        let nb = sec0.matches("<hp:fieldBegin ").count();
        let ne = sec0.matches("<hp:fieldEnd ").count();
        assert!(nb > 0 && nb == ne, "balanced fields: {nb} begin / {ne} end");
        assert!(
            sec0.contains(r#"type="HYPERLINK""#),
            "hyperlink field emitted"
        );

        // ---- 교차포맷 왕복: 우리 HWPX 파서가 필드 범위를 되살린다 ----
        // 예전엔 `<hp:fieldBegin>`/`<hp:fieldEnd>` 가 폴백에서 버려져 하이퍼링크 범위가 소실됐다.
        let back = Engine::open(&out).unwrap();
        let (mut b2, mut e2) = (0usize, 0usize);
        for i in back
            .sections
            .iter()
            .flat_map(|s| &s.blocks)
            .filter_map(|b| match b {
                Block::Paragraph(p) => Some(p),
                _ => None,
            })
            .flat_map(|p| p.runs.iter().flat_map(|r| &r.content))
        {
            match i {
                Inline::FieldBegin(m) => {
                    assert_eq!(m.field_type, "HYPERLINK");
                    assert!(!m.command.is_empty(), "Command(URL) 파라미터도 살아야 한다");
                    b2 += 1;
                }
                Inline::FieldEnd(_) => e2 += 1,
                _ => {}
            }
        }
        assert_eq!(
            (b2, e2),
            (nb, ne),
            "재파싱이 필드 짝을 그대로 복원해야 한다"
        );

        // ---- 직렬화 대칭: 편집해도 필드가 복제되지 않는다 ----
        let mut edited = back;
        mark_first_paragraph_dirty(&mut edited);
        let out2 = serialize_hwpx(&edited).unwrap();
        let pkg2 = hwp_hwpx::package::Package::open(&out2).unwrap();
        let sec2 = String::from_utf8(pkg2.read_part("Contents/section0.xml").unwrap()).unwrap();
        assert_eq!(
            (
                sec2.matches("<hp:fieldBegin ").count(),
                sec2.matches("<hp:fieldEnd ").count()
            ),
            (nb, ne),
            "편집 후 재직렬화가 필드를 복제하지 않아야 한다"
        );
        assert!(validate_hwpx(&out2).ok);
    }

    /// Track A Tier-3: equations are lifted (Control::Equation → Inline::Equation) and emitted as
    /// <hp:equation> with the script verbatim (HWP eqed == OWPML <hp:script>).
    #[cfg(feature = "rhwp")]
    #[test]
    fn hwp5_equations_convert_to_hp_equation() {
        let bytes = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../corpus/hwp/math-001.hwp"
        ))
        .unwrap();
        let doc = Engine::open(&bytes).unwrap();
        let paragraphs = doc
            .sections
            .iter()
            .flat_map(|section| &section.blocks)
            .filter(|block| matches!(block, Block::Paragraph(_)))
            .count();
        let eqs = collect_equations(&doc).len();
        assert_eq!(paragraphs, 19, "one rhwp paragraph stays one IR paragraph");
        assert_eq!(eqs, 44, "every equation control stays inline on its host");

        let out = serialize_hwpx(&doc).unwrap();
        assert!(validate_hwpx(&out).ok, "equation output open-safe");
        let pkg = hwp_hwpx::package::Package::open(&out).unwrap();
        let sec0 = String::from_utf8(pkg.read_part("Contents/section0.xml").unwrap()).unwrap();
        assert_eq!(
            sec0.matches("<hp:equation ").count(),
            eqs,
            "every equation emitted"
        );
        assert!(
            sec0.contains("<hp:script>"),
            "equation script emitted verbatim"
        );

        // ---- 교차포맷 왕복: 그 HWPX 를 **우리 HWPX 파서**로 다시 읽는다 ----
        // 예전엔 `<hp:equation>` 이 `parse_section` 의 `other =>` 폴백에서 통째로 버려져 수식이
        // 재파싱에서 **전멸**했다(스텁 박스조차 없음). 이제 스크립트까지 살아 돌아와야 한다.
        let back = Engine::open(&out).unwrap();
        let eqs_back: Vec<_> = collect_equations(&back);
        assert_eq!(
            eqs_back.len(),
            eqs,
            "재파싱이 수식을 하나도 잃지 않아야 한다"
        );
        assert!(
            eqs_back.iter().any(|e| !e.script.trim().is_empty()),
            "수식 스크립트(<hp:script>)가 재파싱에서 살아야 한다"
        );

        // ---- 직렬화 대칭: 편집으로 섹션이 dirty 가 돼도 수식이 **중복 출력되지 않는다** ----
        // (머리말이 밟았던 바로 그 함정 — 파서가 읽어온 것을 직렬화가 또 붙이면 두 벌이 된다.)
        let mut edited = back;
        mark_first_paragraph_dirty(&mut edited);
        let out2 = serialize_hwpx(&edited).unwrap();
        let pkg2 = hwp_hwpx::package::Package::open(&out2).unwrap();
        let sec2 = String::from_utf8(pkg2.read_part("Contents/section0.xml").unwrap()).unwrap();
        assert_eq!(
            sec2.matches("<hp:equation ").count(),
            eqs,
            "편집 후 재직렬화가 수식을 복제하지 않아야 한다"
        );
        assert!(validate_hwpx(&out2).ok);
    }

    /// **W4.4** — 같은 문서를 `.hwp` 로 읽든 그 HWPX 쌍둥이로 읽든 수식은 **실렌더**여야 한다.
    /// 062-5 는 `.hwp` lift 에만 rhwp 수식 엔진을 배선해서, HWPX 경로는 script/박스만 살아남고
    /// `rendered_svg` 가 비어 스텁 박스로 그려졌다. `Engine::open(Hwpx)` 후처리가 그 갭을 메운다.
    #[cfg(feature = "rhwp")]
    #[test]
    fn hwpx_equations_render_like_their_hwp_twin() {
        let bytes = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../corpus/hwp/math-001.hwp"
        ))
        .unwrap();
        // ① `.hwp` — lift 가 이미 렌더한다(062-5).
        let doc = Engine::open(&bytes).unwrap();
        let hwp_eqs = collect_equations(&doc);
        let hwp_rendered = hwp_eqs.iter().filter(|e| e.rendered_svg.is_some()).count();
        assert!(
            hwp_rendered > 0,
            ".hwp 쌍둥이가 이미 실렌더여야 대조가 성립한다"
        );

        // ② 같은 문서를 HWPX 로 저장했다가 다시 연다.
        let out = serialize_hwpx(&doc).unwrap();
        let twin_eqs = collect_equations(&Engine::open(&out).unwrap());
        assert_eq!(
            twin_eqs.len(),
            hwp_eqs.len(),
            "HWPX 재파싱이 수식을 잃지 않는다"
        );
        assert_eq!(
            twin_eqs.iter().filter(|e| e.rendered_svg.is_some()).count(),
            hwp_rendered,
            "HWPX 쪽 수식도 .hwp 와 같은 수만큼 실렌더돼야 한다(스텁 박스 금지)"
        );
        assert!(
            twin_eqs
                .iter()
                .filter_map(|e| e.rendered_svg.as_deref())
                .all(|s| !s.trim().is_empty()),
            "빈 프래그먼트는 실렌더가 아니다"
        );
    }

    /// 수식 enrichment 는 DERIVED 캐시(`rendered_svg`)만 채운다 — 무편집 HWPX 의 섹션 XML 은
    /// 여전히 byte-verbatim 으로 왕복해야 한다(왕복 해자 불변).
    #[test]
    fn equation_enrichment_keeps_the_noedit_roundtrip_verbatim() {
        for name in [
            "/../../corpus/hwpx/FormattingShowcase.hwpx",
            "/../../benchmarks/benchmark1.hwpx",
        ] {
            let path = format!("{}{name}", env!("CARGO_MANIFEST_DIR"));
            let Ok(bytes) = std::fs::read(&path) else {
                continue;
            };
            let before = hwp_hwpx::package::Package::open(&bytes)
                .unwrap()
                .read_part("Contents/section0.xml")
                .unwrap();
            let out = serialize_hwpx(&Engine::open(&bytes).unwrap()).unwrap();
            let after = hwp_hwpx::package::Package::open(&out)
                .unwrap()
                .read_part("Contents/section0.xml")
                .unwrap();
            assert_eq!(before, after, "{name}: 무편집 섹션 XML 이 바뀌었다");
        }
    }

    /// 문서 전체(셀/각주 본문 포함)의 `Inline::Equation` 을 모은다.
    #[cfg(feature = "rhwp")]
    fn collect_equations(doc: &SemanticDoc) -> Vec<hwp_model::document::EquationRef> {
        fn walk(bs: &[Block], out: &mut Vec<hwp_model::document::EquationRef>) {
            for b in bs {
                match b {
                    Block::Paragraph(p) => {
                        for i in p.runs.iter().flat_map(|r| &r.content) {
                            if let Inline::Equation(e) = i {
                                out.push(e.clone());
                            }
                        }
                    }
                    Block::Table(t) => {
                        for c in &t.cells {
                            walk(&c.blocks, out);
                        }
                    }
                }
            }
        }
        let mut out = Vec::new();
        for s in &doc.sections {
            walk(&s.blocks, &mut out);
        }
        out
    }

    /// 첫 본문 문단을 dirty 로 표시해 "섹션이 편집됐다" 상태를 만든다(재직렬화 경로 진입).
    #[cfg(feature = "rhwp")]
    fn mark_first_paragraph_dirty(doc: &mut SemanticDoc) {
        for s in doc.sections.iter_mut() {
            let mut hit = false;
            for b in s.blocks.iter_mut() {
                if let Block::Paragraph(p) = b {
                    p.dirty.mark();
                    hit = true;
                    break;
                }
            }
            if hit {
                s.dirty.mark();
                return;
            }
        }
    }

    /// Track A v2-D: per-script fonts are lifted from the .hwp and interned into the HWPX fontfaces
    /// pools — the converted doc keeps its REAL fonts instead of the Skeleton's default 함초롬 faces.
    #[cfg(feature = "rhwp")]
    #[test]
    fn hwp5_fonts_are_lifted_into_fontfaces() {
        let bytes = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../benchmarks/benchmark.hwp"
        ))
        .unwrap();
        let doc = Engine::open(&bytes).unwrap();
        // The lift captured per-script font names on the char shapes.
        let lifted_fonts: std::collections::BTreeSet<&str> = doc
            .char_shapes
            .iter()
            .flat_map(|c| c.fonts.iter().filter_map(|f| f.as_deref()))
            .collect();
        assert!(
            lifted_fonts.len() > 1,
            "multiple distinct fonts lifted: {lifted_fonts:?}"
        );

        let out = serialize_hwpx(&doc).unwrap();
        assert!(validate_hwpx(&out).ok, "font output open-safe");
        let pkg = hwp_hwpx::package::Package::open(&out).unwrap();
        let header = String::from_utf8(pkg.read_header().unwrap()).unwrap();
        // A real document font (not in the Skeleton's tiny default set) was interned into fontfaces,
        // and a synthesized charPr references it via a per-script fontRef.
        let synth_fonts = lifted_fonts
            .iter()
            .filter(|f| header.contains(&format!("face=\"{f}\"")))
            .count();
        assert!(
            synth_fonts > 0,
            "a lifted font was interned into the header fontfaces pool"
        );
        assert!(
            header.contains("<hh:fontRef "),
            "synthesized charPr carries a fontRef"
        );
    }

    /// Track A v2: an IMAGE-bearing .hwp converts — Picture controls become BinData parts + <hp:pic>
    /// elements registered in content.hpf, and the output stays open-safe. (Rendering is confirmed
    /// separately by the LibreOffice+H2Orestart oracle embedding the images in its PDF.)
    #[cfg(feature = "rhwp")]
    #[test]
    fn hwp5_images_convert_to_bindata_and_pic() {
        let bytes = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../corpus/hwp/test-image.hwp"
        ))
        .unwrap();
        let doc = Engine::open(&bytes).unwrap();
        assert!(
            !doc.bin_data.is_empty(),
            "lift captured embedded image bytes"
        );
        let has_image = doc.sections.iter().flat_map(|s| &s.blocks).any(|b| matches!(b,
            Block::Paragraph(p) if p.runs.iter().flat_map(|r| &r.content).any(|i| matches!(i, Inline::Image(_)))));
        assert!(has_image, "lift produced an Inline::Image");

        let out = serialize_hwpx(&doc).unwrap();
        assert!(validate_hwpx(&out).ok, "image output open-safe");
        let pkg = hwp_hwpx::package::Package::open(&out).unwrap();
        // A BinData part + a manifest item + a <hp:pic> referencing it, all chained by bin_ref.
        assert!(
            pkg.part_names.iter().any(|n| n.starts_with("BinData/")),
            "BinData part emitted: {:?}",
            pkg.part_names
        );
        let hpf = String::from_utf8(pkg.read_part("Contents/content.hpf").unwrap()).unwrap();
        assert!(
            hpf.contains("isEmbeded=\"1\"") && hpf.contains("BinData/"),
            "image in manifest"
        );
        let sec0 = String::from_utf8(pkg.read_part("Contents/section0.xml").unwrap()).unwrap();
        assert!(
            sec0.contains("<hp:pic ") && sec0.contains("binaryItemIDRef="),
            "hp:pic emitted"
        );
        let _ = std::fs::write(std::env::temp_dir().join("image-converted.hwpx"), &out);
    }

    /// Track A v2: a MULTI-SECTION .hwp converts — every section is emitted (Contents/section0..N)
    /// + registered in content.hpf, and all sections' text round-trips with NO duplication (the
    ///   whitespace-normalized equality would catch a doubled section).
    #[cfg(feature = "rhwp")]
    #[test]
    fn hwp5_multi_section_converts_all_sections() {
        let bytes = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../corpus/hwp/hwp-multi-001.hwp"
        ))
        .unwrap();
        let doc = Engine::open(&bytes).unwrap();
        assert!(
            doc.sections.len() >= 2,
            "fixture is multi-section: {}",
            doc.sections.len()
        );
        let original = doc.plain_text();

        let out = serialize_hwpx(&doc).expect("multi-section converts");
        assert!(validate_hwpx(&out).ok, "multi-section output open-safe");
        let pkg = hwp_hwpx::package::Package::open(&out).unwrap();
        assert!(
            pkg.section_part_names().len() >= 2,
            "≥2 section parts emitted"
        );
        // #357: header.xml secCnt must equal the section parts (Skeleton seeds secCnt="1").
        let header = String::from_utf8(pkg.read_header().unwrap()).unwrap();
        let want = format!(r#"secCnt="{}""#, pkg.section_part_names().len());
        assert!(header.contains(&want), "header must declare {want}");

        let reopened = Engine::open(&out).unwrap();
        // Line by line, in any order: a table that shares a paragraph with text is read before that text in HWPX and
        // after it in the lift.
        let lines = |s: &str| {
            let mut lines: Vec<String> = s
                .lines()
                .map(|line| line.split_whitespace().collect())
                .filter(|line: &String| !line.is_empty())
                .collect();
            lines.sort();
            lines
        };
        let (before, after) = (lines(&original), lines(&reopened.plain_text()));
        assert!(before.len() > 100);
        assert!(before == after, "all sections round-trip, no duplication");
        let _ = std::fs::write(std::env::temp_dir().join("multi-converted.hwpx"), &out);
    }

    /// #358: a .hwp whose body REDEFINES the 머리말/꼬리말 mid-section (k-water-rfp: paragraphs 0.0
    /// and 0.32 both carry header+footer) converts with ONE header/footer per slot in the section's
    /// first paragraph, placed after the colPr ctrl (Hancom's order). Duplicates there made Hancom
    /// lay the section out with default margins — tables clipped at the right page edge.
    #[cfg(feature = "rhwp")]
    #[test]
    fn hwp5_mid_section_header_redefinition_is_not_duplicated() {
        let bytes = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../corpus/hwp/k-water-rfp.hwp"
        ))
        .unwrap();
        let doc = Engine::open(&bytes).unwrap();
        for (i, sec) in doc.sections.iter().enumerate() {
            for (a, d) in sec.decorations.iter().enumerate() {
                assert!(
                    !sec.decorations[..a]
                        .iter()
                        .any(|e| e.kind == d.kind && e.apply == d.apply),
                    "section {i}: duplicate {:?}/{:?} decoration",
                    d.kind,
                    d.apply
                );
            }
        }
        assert!(
            !doc.sections[0].decorations.is_empty(),
            "fixture defines a header/footer in section 0"
        );

        let out = serialize_hwpx(&doc).expect("converts");
        assert!(validate_hwpx(&out).ok, "open-safe");
        let pkg = hwp_hwpx::package::Package::open(&out).unwrap();
        let sec0 = String::from_utf8(pkg.read_part("Contents/section0.xml").unwrap()).unwrap();
        assert_eq!(
            sec0.matches("<hp:header ").count(),
            1,
            "one header in section 0"
        );
        assert_eq!(
            sec0.matches("<hp:footer ").count(),
            1,
            "one footer in section 0"
        );
        let col_pr = sec0.find("<hp:colPr").expect("colPr");
        let first_deco = sec0
            .find("<hp:header ")
            .into_iter()
            .chain(sec0.find("<hp:footer "))
            .min()
            .unwrap();
        assert!(col_pr < first_deco, "colPr ctrl precedes header/footer");
    }

    /// Track A Phase 5: open_as_hwpx flags a binary .hwp as converted and yields a doc that
    /// serializes to an open-safe HWPX (the engine surface behind the CLI `convert` command).
    #[cfg(feature = "rhwp")]
    #[test]
    fn open_as_hwpx_flags_conversion_and_serializes() {
        let hwp = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../benchmarks/benchmark.hwp"
        ))
        .unwrap();
        let (doc, was_converted) = open_as_hwpx(&hwp).unwrap();
        assert!(was_converted, ".hwp must be flagged as a conversion");
        assert!(
            !doc.plain_text().trim().is_empty(),
            "lifted content present"
        );
        assert!(
            validate_hwpx(&serialize_hwpx(&doc).unwrap()).ok,
            "converts to an open-safe HWPX"
        );
    }

    /// Phase 1: undo restores the doc bit-for-bit (the byte-stability moat), redo replays it.
    #[test]
    fn editsession_undo_redo_is_byte_exact() {
        let doc = Engine::open(&showcase()).unwrap();
        let node = first_simple_node(&doc);
        let orig = serialize_hwpx(&doc).unwrap();

        let mut s = EditSession::new(doc);
        s.do_op(&Op::SetCharPr {
            range: Range {
                start: node,
                end: node,
            },
            shape: CharShape {
                bold: true,
                text_color: Color::from_hex("#C00000").unwrap(),
                ..Default::default()
            },
        })
        .unwrap();
        let edited = serialize_hwpx(s.doc()).unwrap();
        assert!(s.doc().any_dirty());
        assert_ne!(edited, orig, "edit changed the bytes");

        assert!(s.undo());
        let after_undo = serialize_hwpx(s.doc()).unwrap();
        assert!(
            !s.doc().any_dirty(),
            "undo restores the pristine dirty state"
        );
        assert_eq!(
            after_undo, orig,
            "undo is byte-identical to the original parse"
        );

        assert!(s.redo());
        let after_redo = serialize_hwpx(s.doc()).unwrap();
        assert_eq!(
            after_redo, edited,
            "redo is byte-identical to the edited output"
        );
    }

    /// Atomic save: `atomic_write` lands the FULL content at the target and leaves no temp file
    /// behind on success — and overwriting an existing file replaces it wholesale (no partial mix).
    #[test]
    fn atomic_write_writes_full_content_and_leaves_no_temp() {
        let dir = std::env::temp_dir().join(format!("tfhwp_atomic_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let target = dir.join("doc.hwpx");

        // Pre-seed the target with old content to prove the rename replaces, not appends.
        std::fs::write(&target, b"OLD-SHORTER").unwrap();

        let payload = vec![0xABu8; 64 * 1024];
        super::atomic_write(&target, &payload).unwrap();

        assert_eq!(
            std::fs::read(&target).unwrap(),
            payload,
            "full new content present"
        );

        // No `.doc.hwpx.tmp.*` sibling survives a successful write.
        let leftover = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .any(|e| e.file_name().to_string_lossy().contains(".tmp."));
        assert!(!leftover, "no temp file left behind on success");

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Overwriting an existing file must NOT widen its permissions — the fresh-inode rename copies
    /// the old mode forward, so an owner-only (0o600) document does not silently become 0o644.
    #[cfg(unix)]
    #[test]
    fn atomic_write_preserves_permissions_on_overwrite() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("tfhwp_atomic_perm_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let target = dir.join("secret.hwpx");

        std::fs::write(&target, b"old").unwrap();
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o600)).unwrap();

        super::atomic_write(&target, b"new content").unwrap();

        let mode = std::fs::metadata(&target).unwrap().permissions().mode() & 0o777;
        assert_eq!(
            mode, 0o600,
            "owner-only mode is preserved across overwrite (got {mode:o})"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Phase 1: a failed op (range spanning a non-simple para) leaves the session pristine —
    /// no partial dirty mutation, serialize stays byte-identical to the original.
    #[test]
    fn editsession_failed_op_is_atomic() {
        let doc = Engine::open(&showcase()).unwrap();
        let orig = serialize_hwpx(&doc).unwrap();
        // A range from the first node id to a large id sweeps across both simple and non-simple paras.
        let max_id = doc.sections[0]
            .blocks
            .iter()
            .filter_map(|b| match b {
                Block::Paragraph(p) => p.id.map(|n| n.0),
                _ => None,
            })
            .max()
            .unwrap();
        let has_structural = doc.sections[0].blocks.iter().any(
            |b| matches!(b, Block::Paragraph(p) if p.source.as_ref().is_some_and(|s| !s.simple)),
        );

        let mut s = EditSession::new(doc);
        let r = s.do_op(&Op::SetCharPr {
            range: Range {
                start: NodeId(1),
                end: NodeId(max_id),
            },
            shape: CharShape {
                bold: true,
                ..Default::default()
            },
        });
        if has_structural {
            assert!(r.is_err(), "a range covering a non-simple para must error");
            assert!(!s.can_undo(), "failed op pushes no snapshot");
            assert!(!s.doc().any_dirty(), "failed op leaves no dirty node");
            assert_eq!(
                serialize_hwpx(s.doc()).unwrap(),
                orig,
                "failed op is byte-identical to original"
            );
        }
    }

    /// REGRESSION (caret-engine adversarial review): the stable-key→NodeId resolver must map rhwp's
    /// body `para:N` to the RIGHT paragraph on a doc whose footnote/endnote BODIES are flattened
    /// (id=None) and interleaved among body paragraphs. The buggy resolver counted ALL
    /// `Block::Paragraph`s → drift (proven: footnote-01 rhwp `para:9` → wrong NodeId, +3 by `para:14`)
    /// → a click silently targets the wrong paragraph. This runs the PRODUCTION path (Engine::open +
    /// page_text_anchors), the path the shipped showcase test did NOT exercise. We assert the resolved
    /// paragraph CONTAINS the run's text (right paragraph) — not an exact char offset, since rhwp
    /// counts note-ref/inline-object chars the model stores as 0-width inlines (offset divergence is a
    /// separately-documented v1 limit; the paragraph must still be correct).
    #[cfg(feature = "rhwp")]
    #[test]
    fn caret_resolver_aligns_on_note_bearing_doc() {
        use hwp_model::prelude::*;
        for fixture in ["footnote-01.hwpx", "form-01.hwpx"] {
            let path = format!(
                "{}/../../corpus/hwpx/{}",
                env!("CARGO_MANIFEST_DIR"),
                fixture
            );
            let bytes = std::fs::read(&path).unwrap_or_else(|_| panic!("{fixture} in corpus/hwpx"));
            let doc = Engine::open(&bytes).expect("open fixture");
            let pages = page_count(&bytes).unwrap();
            let (mut matched, mut mismatched) = (0usize, 0usize);
            for page in 0..pages {
                for a in page_text_anchors(&bytes, page).unwrap() {
                    let Some(key) = a.stable_key.as_deref() else {
                        continue;
                    };
                    if a.text.trim().is_empty() {
                        continue;
                    }
                    // Skip paragraph-head decorations (outline bullets ❏/❍, soft hyphen) — rhwp
                    // emits them as char:0 text runs, but they come from the paraPr head shape, not
                    // run content, so they are never in the model's Text. We test alignment on real
                    // content runs (those carrying an alphanumeric/Hangul char).
                    if !a.text.chars().any(|c| c.is_alphanumeric()) {
                        continue;
                    }
                    let pk = parse_stable_key(key).expect("a well-formed key parses");
                    if pk.cell.is_some() {
                        continue; // cell paragraphs are unaddressed in v1
                    }
                    // section:1 note sentinels in a 1-section doc safely resolve to None → skip.
                    let Some((node, block_idx)) = resolve_key_to_node(&doc, pk.section, pk.para)
                    else {
                        continue;
                    };
                    let Block::Paragraph(p) = &doc.sections[pk.section].blocks[block_idx] else {
                        panic!("block_idx must point at a Paragraph");
                    };
                    assert_eq!(p.id, Some(node));
                    let text: String = p
                        .runs
                        .iter()
                        .flat_map(|r| &r.content)
                        .filter_map(|i| {
                            if let Inline::Text(t) = i {
                                Some(t.as_str())
                            } else {
                                None
                            }
                        })
                        .collect();
                    if text.contains(a.text.trim()) {
                        matched += 1;
                    } else {
                        mismatched += 1;
                        eprintln!(
                            "{fixture} key {key}: para {text:?} does NOT contain run {:?}",
                            a.text
                        );
                    }
                }
            }
            assert_eq!(
                mismatched, 0,
                "{fixture}: {mismatched} anchors resolved to the WRONG paragraph (alignment drift)"
            );
            assert!(
                matched > 0,
                "{fixture}: at least one body anchor resolved + matched"
            );
        }
    }
}

/// P5 foreign-format routing through the `Engine::open` façade (feature-gated). Verifies that the
/// detector + dispatcher actually reach the `hwp-foreign` readers and stamp `doc.origin`.
#[cfg(all(test, feature = "docx"))]
mod docx_routing_tests {
    use super::*;
    use std::io::{Cursor, Write};

    fn tiny_docx() -> Vec<u8> {
        let mut buf = Vec::new();
        {
            let mut zw = zip::ZipWriter::new(Cursor::new(&mut buf));
            let opts: zip::write::FileOptions<()> = zip::write::FileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated);
            zw.start_file("[Content_Types].xml", opts).unwrap();
            zw.write_all(br#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#).unwrap();
            zw.start_file("word/document.xml", opts).unwrap();
            zw.write_all(br#"<?xml version="1.0"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>Routed via Engine::open</w:t></w:r></w:p></w:body></w:document>"#).unwrap();
            zw.finish().unwrap();
        }
        buf
    }

    #[test]
    fn engine_open_routes_docx() {
        let bytes = tiny_docx();
        assert_eq!(Engine::detect(&bytes), SourceFormat::Docx);
        let doc = Engine::open(&bytes).expect("open docx via Engine");
        assert_eq!(doc.origin, Some(SourceFormat::Docx));
        assert!(doc.plain_text().contains("Routed via Engine::open"));
    }
}

/// Issue #065 regression: an HWPX whose `mimetype` entry is DEFLATE-compressed (as 독스헌터 / Hancom
/// 계열 tools write it — 6/24 real files) must still be detected as HWPX and open. The literal
/// `application/hwp+zip` no longer appears in the clear, so detection falls back to the
/// `Contents/header.xml` entry NAME (kept uncompressed in the ZIP central directory). Builds real
/// in-memory ZIPs (dev-dep `zip`), so it drives the full detect → parse → open path — not merely a
/// byte scan. Also pins no-regression on the STORED-`mimetype` case and on a plain non-HWPX zip.
#[cfg(test)]
mod hwpx_compressed_mimetype_tests {
    use super::*;
    use std::io::{Cursor, Write};

    const HWPX_MIMETYPE: &[u8] = b"application/hwp+zip";
    // Minimal valid parts: header (charPr/paraPr pools — may be empty) + one body section.
    const HEADER_XML: &[u8] = br#"<hh:head xmlns:hh="h"><hh:refList/></hh:head>"#;
    const SECTION0_XML: &[u8] = "<hs:sec xmlns:hs=\"s\" xmlns:hp=\"p\"><hp:p><hp:run><hp:t>압축 mimetype 본문</hp:t></hp:run></hp:p></hs:sec>".as_bytes();

    /// Build a real in-memory HWPX. `mimetype_stored` toggles the STORED (fast-path) vs DEFLATE
    /// (issue #065 fallback) encoding of the `mimetype` entry; all other parts are DEFLATE'd.
    fn build_hwpx(mimetype_stored: bool) -> Vec<u8> {
        let mut buf = Vec::new();
        {
            let mut zw = zip::ZipWriter::new(Cursor::new(&mut buf));
            let deflate: zip::write::FileOptions<()> = zip::write::FileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated);
            let mimetype_opts: zip::write::FileOptions<()> = if mimetype_stored {
                zip::write::FileOptions::default()
                    .compression_method(zip::CompressionMethod::Stored)
            } else {
                deflate
            };
            zw.start_file("mimetype", mimetype_opts).unwrap();
            zw.write_all(HWPX_MIMETYPE).unwrap();
            zw.start_file("Contents/header.xml", deflate).unwrap();
            zw.write_all(HEADER_XML).unwrap();
            zw.start_file("Contents/section0.xml", deflate).unwrap();
            zw.write_all(SECTION0_XML).unwrap();
            zw.finish().unwrap();
        }
        buf
    }

    #[test]
    fn compressed_mimetype_hwpx_detects_and_opens() {
        let bytes = build_hwpx(/* mimetype_stored = */ false);
        // Prove we exercise the #065 fallback, not the literal fast path: the deflated mimetype
        // content must not surface `application/hwp+zip` in the first 512 bytes.
        let has_literal = bytes[..bytes.len().min(512)]
            .windows(HWPX_MIMETYPE.len())
            .any(|w| w == HWPX_MIMETYPE);
        assert!(
            !has_literal,
            "setup: deflated mimetype must not leak the literal into the fast-path window"
        );
        assert_eq!(Engine::detect(&bytes), SourceFormat::Hwpx);
        let doc = Engine::open(&bytes).expect("open compressed-mimetype HWPX");
        assert_eq!(doc.origin, Some(SourceFormat::Hwpx));
        assert!(doc.plain_text().contains("압축 mimetype 본문"));
    }

    #[test]
    fn stored_mimetype_hwpx_still_detects_and_opens() {
        let bytes = build_hwpx(/* mimetype_stored = */ true);
        assert_eq!(Engine::detect(&bytes), SourceFormat::Hwpx);
        let doc = Engine::open(&bytes).expect("open stored-mimetype HWPX");
        assert_eq!(doc.origin, Some(SourceFormat::Hwpx));
        assert!(doc.plain_text().contains("압축 mimetype 본문"));
    }

    #[test]
    fn plain_non_hwpx_zip_stays_unknown() {
        let mut buf = Vec::new();
        {
            let mut zw = zip::ZipWriter::new(Cursor::new(&mut buf));
            let opts: zip::write::FileOptions<()> = zip::write::FileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated);
            zw.start_file("data/readme.txt", opts).unwrap();
            zw.write_all(b"just a normal zip, no HWPX or OOXML parts here")
                .unwrap();
            zw.finish().unwrap();
        }
        assert_eq!(Engine::detect(&buf), SourceFormat::Unknown);
    }
}

#[cfg(test)]
mod hwpx_blank_run_tests {
    use super::*;
    use std::io::{Cursor, Write};

    /// #536 — 빈 문단의 줄 높이는 그 런의 글자 크기다. 자기 닫힘 꼴 `<hp:run charPrIDRef="1"/>` 과 열고 닫는 꼴이
    /// 같은 글자 모양 · 같은 빈 줄 높이가 되고, `.hwp` lift(이슈 074)와 같이 10pt 기본값으로 떨어지지 않는다.
    /// 글자 모양 0 = 10pt, 1 = 5pt.
    const HEADER: &str = r#"<hh:head xmlns:hh="h"><hh:refList><hh:charProperties itemCnt="2"><hh:charPr id="0" height="1000"><hh:fontRef hangul="0"/></hh:charPr><hh:charPr id="1" height="500"><hh:fontRef hangul="0"/></hh:charPr></hh:charProperties></hh:refList></hh:head>"#;

    pub(super) fn package(section: &str) -> Vec<u8> {
        package_with_header(HEADER, section)
    }

    pub(super) fn package_with_header(header: &str, section: &str) -> Vec<u8> {
        let mut bytes = Vec::new();
        {
            let mut zw = zip::ZipWriter::new(Cursor::new(&mut bytes));
            let opts: zip::write::FileOptions<()> = zip::write::FileOptions::default()
                .compression_method(zip::CompressionMethod::Stored);
            zw.start_file("mimetype", opts).unwrap();
            zw.write_all(b"application/hwp+zip").unwrap();
            zw.start_file("Contents/header.xml", opts).unwrap();
            zw.write_all(header.as_bytes()).unwrap();
            zw.start_file("Contents/section0.xml", opts).unwrap();
            zw.write_all(section.as_bytes()).unwrap();
            zw.finish().unwrap();
        }
        bytes
    }

    #[test]
    fn a_self_closing_blank_run_sizes_the_blank_line_like_the_paired_form() {
        let section = r#"<hs:sec xmlns:hs="s" xmlns:hp="p"><hp:p><hp:run charPrIDRef="1"/></hp:p><hp:p><hp:run charPrIDRef="1"></hp:run></hp:p><hp:p></hp:p></hs:sec>"#;
        let doc = Engine::open(&package(section)).expect("open synthetic HWPX");
        let blank_line = |index: usize| {
            let hwp_model::document::Block::Paragraph(p) = &doc.sections[0].blocks[index] else {
                panic!("paragraph {index}");
            };
            let sizes: Vec<i32> = p
                .runs
                .iter()
                .map(|run| doc.char_shapes[run.char_shape].height)
                .collect();
            let lines =
                hwp_typeset::layout_paragraph(p, &doc, 40_000.0, &hwp_typeset::ApproxFontMetrics);
            assert_eq!(lines.len(), 1);
            (sizes, lines[0].vert_size)
        };
        let (self_closing, self_closing_height) = blank_line(0);
        let (paired, paired_height) = blank_line(1);
        assert_eq!(self_closing, vec![500]);
        assert_eq!(self_closing, paired);
        assert_eq!(self_closing_height, paired_height);
        // 런이 하나도 없는 빈 문단은 그대로 10pt 기본값이다.
        let (none, none_height) = blank_line(2);
        assert!(none.is_empty());
        assert!(
            self_closing_height < none_height,
            "{self_closing_height} vs {none_height}"
        );
    }

    /// #536 리뷰 — 자기 닫힘 런 하나뿐인 빈 문단에 글을 넣는 편집:
    /// - 구조가 섞인(simple 이 아닌) 문단은 **거절**된다. 받아 놓고 저장에서 글을 버리면 안 된다
    /// - simple 빈 문단은 그대로 편집되어 그 문단 자기 글자 모양(5pt)을 받고, 저장 · 다시 열기 뒤에도 글이 남는다
    #[test]
    fn a_text_edit_into_a_lone_empty_run_is_refused_when_structural_and_kept_when_simple() {
        use hwp_ops::{apply, Op};
        let section = r#"<hs:sec xmlns:hs="s" xmlns:hp="p"><hp:p><hp:run charPrIDRef="1"/><hp:unknownStructure/></hp:p><hp:p><hp:run charPrIDRef="1"/></hp:p></hs:sec>"#;
        let mut doc = Engine::open(&package(section)).expect("open synthetic HWPX");
        let refused = apply(
            &mut doc,
            &Op::SetParagraphText {
                section: 0,
                block: 0,
                text: "가".into(),
            },
        );
        assert!(
            refused.is_err(),
            "구조가 섞인 문단의 빈 런은 글 구역이 아니다"
        );
        apply(
            &mut doc,
            &Op::SetParagraphText {
                section: 0,
                block: 1,
                text: "나".into(),
            },
        )
        .expect("simple 빈 문단은 편집된다");
        let hwp_model::document::Block::Paragraph(edited) = &doc.sections[0].blocks[1] else {
            panic!("paragraph 1");
        };
        assert_eq!(doc.char_shapes[edited.runs[0].char_shape].height, 500);
        let saved = serialize_hwpx(&doc).expect("save");
        let reopened = Engine::open(&saved).expect("reopen");
        let hwp_model::document::Block::Paragraph(p) = &reopened.sections[0].blocks[1] else {
            panic!("paragraph 1");
        };
        let text: String = p
            .runs
            .iter()
            .flat_map(|r| r.content.iter())
            .filter_map(|i| match i {
                hwp_model::document::Inline::Text(t) => Some(t.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(text, "나");
        // #547 — 저장 뒤에도 그 문단 자기 글자 모양(5pt)이다(전에는 저장이 `charPrIDRef="0"` 으로 떨어뜨렸다).
        assert_eq!(reopened.char_shapes[p.runs[0].char_shape].height, 500);
    }
}

/// #547 — `SetParagraphText` 로 고친 문단을 HWPX 로 저장 → 다시 열어도 원래 글자 모양 id · 크기가 남는다.
/// 새 런은 원래 글자 모양 번호를 받지만 원래 id(`char_ref`)는 없어서, 저장 쪽이 원래 헤더 id 표를 보지 않으면
/// `charPrIDRef="0"` 으로 떨어졌다.
#[cfg(test)]
mod hwpx_settext_char_shape_tests {
    use super::hwpx_blank_run_tests::package;
    use super::*;
    use hwp_model::document::{Block, Inline};
    use hwp_ops::{apply, Op};

    /// 문단의 글이 있는 런마다 (글, 원래 id, 글자 크기).
    fn text_runs(doc: &SemanticDoc, block: usize) -> Vec<(String, Option<String>, i32)> {
        let Block::Paragraph(p) = &doc.sections[0].blocks[block] else {
            panic!("paragraph {block}");
        };
        p.runs
            .iter()
            .filter_map(|r| {
                let text: String = r
                    .content
                    .iter()
                    .filter_map(|i| match i {
                        Inline::Text(t) => Some(t.as_str()),
                        _ => None,
                    })
                    .collect();
                (!text.is_empty()).then(|| {
                    (
                        text,
                        r.char_ref.clone(),
                        doc.char_shapes[r.char_shape].height,
                    )
                })
            })
            .collect()
    }

    fn set_text(doc: &mut SemanticDoc, block: usize, text: &str) {
        apply(
            doc,
            &Op::SetParagraphText {
                section: 0,
                block,
                text: text.into(),
            },
        )
        .unwrap_or_else(|e| panic!("block {block}: {e:?}"));
    }

    /// 저장 쪽 두 길: 구역 첫 문단(secPr 런 + 글 런)의 글 구역 덮어쓰기, simple 문단 다시 쓰기.
    /// 글자 모양 0 = 10pt, 1 = 5pt — 두 문단 모두 1번(5pt)이다.
    #[test]
    fn a_text_edit_keeps_its_char_shape_id_through_save_on_both_paths() {
        let section = concat!(
            r#"<hs:sec xmlns:hs="s" xmlns:hp="p">"#,
            r#"<hp:p><hp:run charPrIDRef="0"><hp:secPr id=""><hp:grid lineGrid="0"/></hp:secPr><hp:ctrl><hp:colPr id=""/></hp:ctrl></hp:run>"#,
            r#"<hp:run charPrIDRef="1"><hp:t>옛 제목</hp:t></hp:run></hp:p>"#,
            r#"<hp:p><hp:run charPrIDRef="1"><hp:t>옛 글</hp:t></hp:run></hp:p>"#,
            "</hs:sec>",
        );
        let mut doc = Engine::open(&package(section)).expect("open synthetic HWPX");
        for (block, text) in [(0, "새 제목"), (1, "새 글")] {
            set_text(&mut doc, block, text);
            let edited = text_runs(&doc, block);
            assert_eq!(edited.len(), 1, "{edited:?}");
            assert_eq!(edited[0].2, 500, "편집 직후(메모리) 크기");
        }
        let reopened = Engine::open(&serialize_hwpx(&doc).expect("save")).expect("reopen");
        for (block, text) in [(0, "새 제목"), (1, "새 글")] {
            assert_eq!(
                text_runs(&reopened, block),
                vec![(text.to_string(), Some("1".to_string()), 500)],
                "block {block}: 저장 뒤에도 원래 글자 모양(id 1 · 5pt)"
            );
        }
    }

    /// 이슈의 재현 — 공개 코퍼스 `프로젝트 계획서.hwpx` 문단 75(12pt 글).
    #[test]
    fn a_text_edit_in_the_public_corpus_keeps_its_12pt_char_shape_through_save() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../corpus/hwpxlib_corpus/error/20250523/프로젝트 계획서.hwpx"
        );
        let mut doc = Engine::open(&std::fs::read(path).unwrap()).expect("open corpus doc");
        let before = text_runs(&doc, 75);
        let (_, original_id, size) = before.first().cloned().expect("문단 75 에 글이 있다");
        assert_eq!(size, 1200, "{before:?}");
        set_text(&mut doc, 75, "나");
        let reopened = Engine::open(&serialize_hwpx(&doc).expect("save")).expect("reopen");
        assert_eq!(
            text_runs(&reopened, 75),
            vec![("나".to_string(), original_id, 1200)]
        );
    }
}

#[cfg(test)]
mod stored_cell_lines_645_tests {
    use super::*;
    use hwp_model::document::Block;

    /// 1 × 1 고정 높이 표 — 칸 문단 하나에 한컴 저장 줄 한 줄(폭 `width`).
    fn cell_package(text: &str, width: i32) -> Vec<u8> {
        let section = format!(
            r#"<hs:sec xmlns:hs="s" xmlns:hp="p"><hp:p id="1"><hp:run charPrIDRef="0"><hp:tbl rowCnt="1" colCnt="1" noAdjust="1"><hp:tr><hp:tc><hp:subList><hp:p id="2"><hp:run charPrIDRef="0"><hp:t>{text}</hp:t></hp:run><hp:linesegarray><hp:lineseg textpos="0" vertpos="0" vertsize="1000" horzpos="0" horzsize="{width}"/></hp:linesegarray></hp:p></hp:subList><hp:cellAddr colAddr="0" rowAddr="0"/><hp:cellSpan colSpan="1" rowSpan="1"/><hp:cellSz width="{}" height="1500"/></hp:tc></hp:tr></hp:tbl></hp:run></hp:p></hs:sec>"#,
            width + 1020
        );
        super::hwpx_blank_run_tests::package(&section)
    }

    fn cell_paragraph(doc: &SemanticDoc) -> &hwp_model::document::Paragraph {
        let Some(Block::Table(t)) = doc.sections[0]
            .blocks
            .iter()
            .find(|b| matches!(b, Block::Table(_)))
        else {
            panic!("table");
        };
        let Block::Paragraph(p) = &t.cells[0].blocks[0] else {
            panic!("cell paragraph");
        };
        p
    }

    fn table_index(doc: &SemanticDoc) -> usize {
        doc.sections[0]
            .blocks
            .iter()
            .position(|b| matches!(b, Block::Table(_)))
            .expect("table")
    }

    /// #645 — 채운 칸은 저장 줄을 잃는다: 그 자리에서(`hwp_ops::apply`) 그리고 저장 → 다시 열기 뒤에도(쓰개가 고친
    /// 문단의 `linesegarray` 를 빼므로). 다시 연 문서의 칸 줄은 우리 줄바꿈과 같다 — 낡은 한 줄 배치가 되살아나지 않는다.
    #[test]
    fn a_filled_cell_loses_hangul_stored_lines_and_reopens_on_live_layout() {
        let mut doc = Engine::open(&cell_package("가나다라", 7_000)).expect("open");
        assert_eq!(
            cell_paragraph(&doc).stored_lines.len(),
            1,
            "전제: 저장 줄을 싣는다"
        );
        let index = table_index(&doc);
        hwp_ops::apply(
            &mut doc,
            &hwp_ops::Op::SetTableCell {
                section: 0,
                index,
                row: 0,
                col: 0,
                runs: vec![hwp_ops::RunSpec {
                    text: "가".repeat(30),
                    ..Default::default()
                }],
            },
        )
        .expect("fill");
        assert!(cell_paragraph(&doc).stored_lines.is_empty(), "고친 칸");
        let out = serialize_hwpx(&doc).expect("save");
        let reopened = Engine::open(&out).expect("reopen");
        let p = cell_paragraph(&reopened);
        assert!(
            p.stored_lines.is_empty(),
            "다시 연 칸에 낡은 저장 줄이 없다"
        );
        let fonts = hwp_typeset::ApproxFontMetrics;
        assert_eq!(
            hwp_typeset::layout_paragraph(p, &reopened, 7_000.0, &fonts).len(),
            hwp_typeset::layout_paragraph_live(p, &reopened, 7_000.0, &fonts).len()
        );
        assert!(hwp_typeset::layout_paragraph_live(p, &reopened, 7_000.0, &fonts).len() > 1);
    }

    /// #645 — 열 너비를 고치면 그 표 칸들의 저장 줄은 무효다(`Table::cell_lines_stale`).
    #[test]
    fn a_column_width_edit_drops_the_tables_stored_lines() {
        let mut doc = Engine::open(&cell_package("가나다라", 7_000)).expect("open");
        assert_eq!(cell_paragraph(&doc).stored_lines.len(), 1);
        let index = table_index(&doc);
        hwp_ops::apply(
            &mut doc,
            &hwp_ops::Op::SetTableColWidths {
                section: 0,
                index,
                widths: vec![6_000],
            },
        )
        .expect("widths");
        assert!(cell_paragraph(&doc).stored_lines.is_empty());
    }

    /// #645 — 저장 → 다시 열기 = 메모리: 편집 뒤 모델에서 저장 줄이 남은 문단과, 저장한 파일을 다시 열었을 때 저장 줄이 있는
    /// 문단이 같아야 한다(`drop_stale_stored_lines` 와 HWPX 쓰개가 같은 규칙). 편집마다 새로 연 문서에서 잰다.
    #[test]
    fn stored_lines_after_an_edit_match_the_saved_and_reopened_file() {
        let mut id = 10;
        let mut cell = |r: usize, c: usize, text: &str, width: i32| {
            id += 1;
            format!(
                r#"<hp:tc><hp:subList><hp:p id="{id}"><hp:run charPrIDRef="0"><hp:t>{text}</hp:t></hp:run><hp:linesegarray><hp:lineseg textpos="0" vertpos="0" vertsize="1000" horzpos="0" horzsize="{}"/></hp:linesegarray></hp:p></hp:subList><hp:cellAddr colAddr="{c}" rowAddr="{r}"/><hp:cellSpan colSpan="1" rowSpan="1"/><hp:cellSz width="{width}" height="1500"/></hp:tc>"#,
                width - 1020
            )
        };
        let grid = format!(
            r#"<hp:tbl rowCnt="2" colCnt="2" noAdjust="1"><hp:tr>{}{}</hp:tr><hp:tr>{}{}</hp:tr></hp:tbl>"#,
            cell(0, 0, "가나다라", 8000),
            cell(0, 1, "마바사아", 8000),
            cell(1, 0, "자차카타", 8000),
            {
                // 글 문단 + 안쪽 1 × 1 표(저장 줄 있음)를 함께 품은 칸.
                let nested = format!(
                    r#"<hp:tbl rowCnt="1" colCnt="1" noAdjust="1"><hp:tr>{}</hp:tr></hp:tbl>"#,
                    cell(0, 0, "속표글자", 6000)
                );
                let plain = cell(1, 1, "파하가나", 8000);
                plain.replacen(
                    "</hp:subList>",
                    &format!(r#"<hp:p id="95"><hp:run charPrIDRef="0">{nested}<hp:t></hp:t></hp:run></hp:p></hp:subList>"#),
                    1,
                )
            }
        );
        let inner = format!(
            r#"<hp:tbl rowCnt="2" colCnt="1" noAdjust="1"><hp:tr>{}</hp:tr><hp:tr>{}</hp:tr></hp:tbl>"#,
            cell(0, 0, "안쪽하나", 7000),
            cell(1, 0, "안쪽둘셋", 7000)
        );
        let wrapper = format!(
            r#"<hp:tbl rowCnt="1" colCnt="1" noAdjust="1"><hp:tr><hp:tc><hp:subList><hp:p id="90"><hp:run charPrIDRef="0">{inner}<hp:t></hp:t></hp:run></hp:p></hp:subList><hp:cellAddr colAddr="0" rowAddr="0"/><hp:cellSpan colSpan="1" rowSpan="1"/><hp:cellSz width="8000" height="4000"/></hp:tc></hp:tr></hp:tbl>"#
        );
        let section = format!(
            r#"<hs:sec xmlns:hs="s" xmlns:hp="p"><hp:p id="1"><hp:run charPrIDRef="0">{grid}<hp:t></hp:t></hp:run></hp:p><hp:p id="2"><hp:run charPrIDRef="0">{wrapper}<hp:t></hp:t></hp:run></hp:p></hs:sec>"#
        );
        let bytes = super::hwpx_blank_run_tests::package(&section);

        fn kept(blocks: &[Block], path: &str, out: &mut Vec<(String, bool)>) {
            for (bi, b) in blocks.iter().enumerate() {
                match b {
                    Block::Paragraph(p) => {
                        let text: String = p
                            .runs
                            .iter()
                            .flat_map(|r| &r.content)
                            .filter_map(|i| match i {
                                hwp_model::document::Inline::Text(t) => Some(t.as_str()),
                                _ => None,
                            })
                            .collect();
                        if !text.is_empty() {
                            out.push((format!("{path}/{bi}:{text}"), !p.stored_lines.is_empty()));
                        }
                    }
                    Block::Table(t) => {
                        for c in &t.cells {
                            // #694 — the page count read off a cell's stored lines goes with them.
                            let lines = c.blocks.iter().any(
                                |b| matches!(b, Block::Paragraph(p) if !p.stored_lines.is_empty()),
                            );
                            assert_eq!(c.source_page_segments > 0, lines, "{path}/{bi}");
                            kept(&c.blocks, &format!("{path}/{bi}[{},{}]", c.row, c.col), out);
                        }
                    }
                }
            }
        }
        let map = |doc: &SemanticDoc| {
            let mut out = Vec::new();
            kept(&doc.sections[0].blocks, "", &mut out);
            out.sort();
            out
        };
        let base = Engine::open(&bytes).expect("open");
        let all = map(&base);
        assert_eq!(all.len(), 7, "{all:?}");
        assert!(
            all.iter().all(|(_, k)| *k),
            "전제: 모든 칸 문단이 저장 줄을 싣는다 {all:?}"
        );
        let grid_at = base.sections[0]
            .blocks
            .iter()
            .position(|b| matches!(b, Block::Table(t) if t.cols == 2))
            .expect("grid");
        let wrap_at = base.sections[0]
            .blocks
            .iter()
            .position(|b| matches!(b, Block::Table(t) if t.cols == 1))
            .expect("wrapper");
        let text = |s: &str| {
            vec![hwp_ops::RunSpec {
                text: s.into(),
                ..Default::default()
            }]
        };
        let step = |block, row, col| hwp_ops::CellStep { block, row, col };
        let cases: Vec<(&str, Vec<hwp_ops::Op>, usize)> = vec![
            (
                "칸 채우기",
                vec![hwp_ops::Op::SetTableCell {
                    section: 0,
                    index: grid_at,
                    row: 0,
                    col: 0,
                    runs: text("새 글"),
                }],
                6,
            ),
            (
                "음영",
                vec![hwp_ops::Op::SetTableCellShade {
                    section: 0,
                    index: grid_at,
                    sel: hwp_ops::CellSel::Cell(0, 1),
                    shade: Some("#FFEEAA".into()),
                }],
                7,
            ),
            (
                "안쪽 표 든 칸 채우기",
                vec![hwp_ops::Op::SetTableCell {
                    section: 0,
                    index: grid_at,
                    row: 1,
                    col: 1,
                    runs: text("새 글"),
                }],
                6,
            ),
            (
                "열 넣기",
                vec![hwp_ops::Op::TableInsertCols {
                    section: 0,
                    index: grid_at,
                    path: vec![],
                    at: 2,
                    count: 1,
                }],
                2,
            ),
            (
                "열 지우기",
                vec![hwp_ops::Op::TableDeleteCols {
                    section: 0,
                    index: grid_at,
                    path: vec![],
                    at: 1,
                    count: 1,
                }],
                2,
            ),
            (
                "행 넣기",
                vec![hwp_ops::Op::TableInsertRows {
                    section: 0,
                    index: grid_at,
                    at: 2,
                    rows: vec![vec![
                        hwp_ops::CellSpec::default(),
                        hwp_ops::CellSpec::default(),
                    ]],
                }],
                7,
            ),
            (
                "열 너비 + 행 넣기",
                vec![
                    hwp_ops::Op::SetTableColWidths {
                        section: 0,
                        index: grid_at,
                        widths: vec![7000, 9000],
                    },
                    hwp_ops::Op::TableInsertRows {
                        section: 0,
                        index: grid_at,
                        at: 1,
                        rows: vec![vec![
                            hwp_ops::CellSpec::default(),
                            hwp_ops::CellSpec::default(),
                        ]],
                    },
                ],
                2,
            ),
            (
                // 칸 안 표의 열을 바꾸면 쓰개는 바깥 표 전체의 저장 줄을 버린다 — 메모리도 같이.
                "칸 안 표 열 넣기",
                vec![hwp_ops::Op::TableInsertCols {
                    section: 0,
                    index: 1,
                    path: vec![step(grid_at, 1, 1)],
                    at: 1,
                    count: 1,
                }],
                2,
            ),
            (
                "중첩 칸 채우기",
                vec![hwp_ops::Op::SetTableCellPath {
                    section: 0,
                    path: vec![step(wrap_at, 1, 0)],
                    runs: text("새 안쪽"),
                }],
                6,
            ),
            (
                "쪽 여백",
                vec![hwp_ops::Op::SetPageLayout {
                    section: 0,
                    orientation: None,
                    margins_mm: Some(hwp_ops::PageMargins {
                        left: 40.0,
                        right: 40.0,
                        top: 20.0,
                        bottom: 15.0,
                    }),
                }],
                0,
            ),
        ];
        for (name, ops, keep) in cases {
            let mut doc = Engine::open(&bytes).expect("open");
            for op in &ops {
                hwp_ops::apply(&mut doc, op).unwrap_or_else(|e| panic!("{name}: {e}"));
            }
            let memory = map(&doc);
            let reopened =
                map(&Engine::open(&serialize_hwpx(&doc).expect("save")).expect("reopen"));
            assert_eq!(
                memory, reopened,
                "{name}: 메모리와 다시 연 파일의 저장 줄이 다르다"
            );
            assert_eq!(
                memory.iter().filter(|(_, k)| *k).count(),
                keep,
                "{name}: 남은 저장 줄 {memory:?}"
            );
        }
    }

    /// #645 — 열 너비를 모르는 표(`col_widths` 비어 있음)의 끝에 열을 넣어도 앞 열들의 폭이 바뀐다(고르게 다시 나눔) —
    /// 그 표의 저장 줄은 모두 버린다.
    #[test]
    fn a_column_insert_into_a_table_without_widths_drops_its_stored_lines() {
        let mut doc = Engine::open(&cell_package("가나다라", 7_000)).expect("open");
        let index = table_index(&doc);
        if let Block::Table(t) = &mut doc.sections[0].blocks[index] {
            t.col_widths.clear();
        }
        assert_eq!(cell_paragraph(&doc).stored_lines.len(), 1);
        hwp_ops::apply(
            &mut doc,
            &hwp_ops::Op::TableInsertCols {
                section: 0,
                index,
                path: vec![],
                at: 1,
                count: 1,
            },
        )
        .expect("insert");
        assert!(cell_paragraph(&doc).stored_lines.is_empty());
    }

    /// #643 — 글자처럼 취급을 끄면(위아래 배치) 표 호스트 줄의 저장 간격도 버린다 — 다시 연 파일과 같게.
    #[test]
    fn turning_treat_as_char_off_drops_the_host_line_gap() {
        let mut doc = Engine::open(&cell_package("가나다라", 7_000)).expect("open");
        let index = table_index(&doc);
        if let Block::Table(t) = &mut doc.sections[0].blocks[index] {
            t.source_anchor_spacing_after = 600;
        }
        hwp_ops::apply(
            &mut doc,
            &hwp_ops::Op::SetTableProps {
                section: 0,
                index,
                path: None,
                props: hwp_model::document::TablePropsPatch {
                    treat_as_char: Some(false),
                    ..Default::default()
                },
            },
        )
        .expect("props");
        let Block::Table(t) = &doc.sections[0].blocks[index] else {
            panic!("table")
        };
        assert_eq!(t.source_anchor_spacing_after, 0);
    }

    /// #647 — 한 줄에 나란히 놓인 표 가운데 하나의 글자처럼 취급을 끄면, 메모리의 호스트 줄 표지(줄에 실림 · 저장 줄 · 줄 함께
    /// 쓰기 · 사이 글 · 저장 간격)가 저장 → 다시 열기 뒤와 같다.
    #[test]
    fn turning_treat_as_char_off_in_a_shared_host_line_matches_the_reopened_file() {
        let tbl = |id: u32| {
            format!(
                r#"<hp:tbl id="{id}" rowCnt="1" colCnt="1"><hp:sz width="3000" height="1000"/><hp:pos treatAsChar="1" vertRelTo="PARA" horzRelTo="PARA"/><hp:outMargin left="141" right="141" top="141" bottom="141"/><hp:tr><hp:tc><hp:subList><hp:p id="{}"><hp:run charPrIDRef="0"><hp:t>셀</hp:t></hp:run></hp:p></hp:subList><hp:cellAddr colAddr="0" rowAddr="0"/><hp:cellSpan colSpan="1" rowSpan="1"/><hp:cellSz width="3000" height="1000"/></hp:tc></hp:tr></hp:tbl>"#,
                id + 100
            )
        };
        let section = format!(
            r#"<hs:sec xmlns:hs="s" xmlns:hp="p"><hp:p id="1" paraPrIDRef="0"><hp:run charPrIDRef="0">{}<hp:t>  </hp:t>{}<hp:t/></hp:run><hp:linesegarray><hp:lineseg textpos="0" vertpos="0" vertsize="1282" textheight="1282" baseline="1000" spacing="-600" horzpos="0" horzsize="40000" flags="393216"/></hp:linesegarray></hp:p><hp:p id="2" paraPrIDRef="0"><hp:run charPrIDRef="0"><hp:t>뒤 글</hp:t></hp:run></hp:p></hs:sec>"#,
            tbl(11),
            tbl(12)
        );
        let bytes = super::hwpx_blank_run_tests::package(&section);
        let flags = |doc: &SemanticDoc| -> Vec<(bool, bool, bool, String, i32)> {
            doc.sections[0]
                .blocks
                .iter()
                .filter_map(|b| match b {
                    Block::Table(t) => Some((
                        t.in_host_line,
                        t.host_line_stored,
                        t.shares_host_line,
                        t.host_line_lead.clone(),
                        t.source_anchor_spacing_after,
                    )),
                    Block::Paragraph(_) => None,
                })
                .collect()
        };
        let base = Engine::open(&bytes).expect("open");
        assert_eq!(
            flags(&base),
            vec![
                (true, false, false, String::new(), 0),
                (true, true, true, "  ".to_string(), -600),
            ],
            "전제"
        );
        let tables: Vec<usize> = base.sections[0]
            .blocks
            .iter()
            .enumerate()
            .filter_map(|(i, b)| matches!(b, Block::Table(_)).then_some(i))
            .collect();
        for &index in &tables {
            let mut doc = Engine::open(&bytes).expect("open");
            hwp_ops::apply(
                &mut doc,
                &hwp_ops::Op::SetTableProps {
                    section: 0,
                    index,
                    path: None,
                    props: hwp_model::document::TablePropsPatch {
                        treat_as_char: Some(false),
                        ..Default::default()
                    },
                },
            )
            .expect("props");
            let reopened = Engine::open(&serialize_hwpx(&doc).expect("save")).expect("reopen");
            assert_eq!(
                flags(&doc),
                flags(&reopened),
                "표 {index} 의 글자처럼 취급 끄기"
            );
        }
    }

    /// #647 — `InsertTableAt`(기본 글자처럼 취급)으로 넣은 표의 호스트 줄 표지가 저장 → 다시 열기 뒤와 같다.
    #[test]
    fn an_inserted_inline_table_matches_the_reopened_file_in_its_host_line() {
        let tbl = |id: u32| {
            format!(
                r#"<hp:tbl id="{id}" rowCnt="1" colCnt="1"><hp:sz width="3000" height="1000"/><hp:pos treatAsChar="1" vertRelTo="PARA" horzRelTo="PARA"/><hp:outMargin left="141" right="141" top="141" bottom="141"/><hp:tr><hp:tc><hp:subList><hp:p id="{}"><hp:run charPrIDRef="0"><hp:t>셀</hp:t></hp:run></hp:p></hp:subList><hp:cellAddr colAddr="0" rowAddr="0"/><hp:cellSpan colSpan="1" rowSpan="1"/><hp:cellSz width="3000" height="1000"/></hp:tc></hp:tr></hp:tbl>"#,
                id + 100
            )
        };
        let section = format!(
            r#"<hs:sec xmlns:hs="s" xmlns:hp="p"><hp:p id="1" paraPrIDRef="0"><hp:run charPrIDRef="0">{}<hp:t/></hp:run><hp:linesegarray><hp:lineseg textpos="0" vertpos="0" vertsize="1282" textheight="1282" baseline="1000" spacing="600" horzpos="0" horzsize="40000" flags="393216"/></hp:linesegarray></hp:p><hp:p id="2" paraPrIDRef="0"><hp:run charPrIDRef="0"><hp:t>뒤 글</hp:t></hp:run></hp:p></hs:sec>"#,
            tbl(11)
        );
        // 문단 모양 0 = 비율 160 % (호스트 줄 간격이 글자 크기 × 0.6).
        let header = r#"<hh:head xmlns:hh="h"><hh:refList><hh:charProperties itemCnt="1"><hh:charPr id="0" height="1000"><hh:fontRef hangul="0"/></hh:charPr></hh:charProperties><hh:paraProperties itemCnt="1"><hh:paraPr id="0"><hh:align horizontal="JUSTIFY" vertical="BASELINE"/><hh:lineSpacing type="PERCENT" value="160" unit="HWPUNIT"/></hh:paraPr></hh:paraProperties></hh:refList></hh:head>"#;
        let bytes = super::hwpx_blank_run_tests::package_with_header(header, &section);
        let flags = |doc: &SemanticDoc| -> Vec<String> {
            doc.sections[0]
                .blocks
                .iter()
                .map(|b| match b {
                    Block::Table(t) => format!(
                        "표 in={} stored={} shares={} after={}",
                        t.in_host_line,
                        t.host_line_stored,
                        t.shares_host_line,
                        t.source_anchor_spacing_after
                    ),
                    Block::Paragraph(p) => format!("문단 anchor={}", p.is_table_anchor),
                })
                .collect()
        };
        let mut doc = Engine::open(&bytes).expect("open");
        hwp_ops::apply(
            &mut doc,
            &hwp_ops::Op::InsertTableAt {
                section: 0,
                index: 2,
                rows: vec![vec![hwp_ops::CellSpec::default()]],
                opts: Default::default(),
            },
        )
        .expect("insert");
        let reopened = Engine::open(&serialize_hwpx(&doc).expect("save")).expect("reopen");
        let tables = |doc: &SemanticDoc| -> Vec<String> {
            flags(doc)
                .into_iter()
                .filter(|f| f.starts_with('표'))
                .collect()
        };
        assert_eq!(tables(&doc), tables(&reopened));
        // 표 아래 끝에서 뒤 글까지의 간격(바깥 아래 여백 + 호스트 줄 간격)이 메모리와 다시 연 파일에서 같다.
        // (표 자신의 높이는 다시 열면 칸 안 여백만큼 달라질 수 있어 따로 뺀다.)
        let gap = |doc: &SemanticDoc| -> f64 {
            let placed = hwp_typeset::place_doc(doc, &hwp_typeset::ApproxFontMetrics);
            let blocks = &placed.pages[0].blocks;
            let table = blocks
                .iter()
                .rfind(|b| matches!(b.kind, hwp_typeset::BlockKind::Table))
                .expect("table band");
            let after = blocks.last().expect("last band");
            after.y - (table.y + table.h)
        };
        assert!(
            (gap(&doc) - gap(&reopened)).abs() < 0.01,
            "표 아래 간격 {} vs {}",
            gap(&doc),
            gap(&reopened)
        );
    }

    /// #647 — 떠 있던 표의 글자처럼 취급을 켜면, 메모리의 호스트 줄 표지가 저장 → 다시 열기 뒤와 같다.
    #[test]
    fn turning_treat_as_char_on_matches_the_reopened_file() {
        let section = r#"<hs:sec xmlns:hs="s" xmlns:hp="p"><hp:p id="1" paraPrIDRef="0"><hp:run charPrIDRef="0"><hp:tbl id="11" rowCnt="1" colCnt="1"><hp:sz width="3000" height="1000"/><hp:pos treatAsChar="0" vertRelTo="PARA" horzRelTo="PARA"/><hp:outMargin left="141" right="141" top="141" bottom="141"/><hp:tr><hp:tc><hp:subList><hp:p id="111"><hp:run charPrIDRef="0"><hp:t>셀</hp:t></hp:run></hp:p></hp:subList><hp:cellAddr colAddr="0" rowAddr="0"/><hp:cellSpan colSpan="1" rowSpan="1"/><hp:cellSz width="3000" height="1000"/></hp:tc></hp:tr></hp:tbl><hp:t/></hp:run></hp:p></hs:sec>"#;
        let bytes = super::hwpx_blank_run_tests::package(section);
        let flags = |doc: &SemanticDoc| -> Vec<(bool, bool, bool)> {
            doc.sections[0]
                .blocks
                .iter()
                .filter_map(|b| match b {
                    Block::Table(t) => {
                        Some((t.in_host_line, t.host_line_stored, t.shares_host_line))
                    }
                    Block::Paragraph(_) => None,
                })
                .collect()
        };
        let mut doc = Engine::open(&bytes).expect("open");
        assert_eq!(flags(&doc), vec![(false, false, false)], "전제");
        hwp_ops::apply(
            &mut doc,
            &hwp_ops::Op::SetTableProps {
                section: 0,
                index: 0,
                path: None,
                props: hwp_model::document::TablePropsPatch {
                    treat_as_char: Some(true),
                    ..Default::default()
                },
            },
        )
        .expect("props");
        let reopened = Engine::open(&serialize_hwpx(&doc).expect("save")).expect("reopen");
        assert_eq!(flags(&doc), flags(&reopened));
    }
}
