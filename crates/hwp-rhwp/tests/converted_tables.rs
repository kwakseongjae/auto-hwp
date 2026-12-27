//! `.hwp` → HWPX conversion keeps what a table and its cells say about themselves, the paragraph a table stands in, and
//! the lines Hangul broke a cell's text into.
#![cfg(feature = "rhwp")]

use hwp_model::prelude::*;

const DOCS: [&str; 4] = [
    "benchmarks/benchmark1.hwp",
    "benchmarks/benchmark2.hwp",
    "corpus/hwp/hwp-multi-001.hwp",
    "corpus/hwp/k-water-rfp.hwp",
];

fn lift(rel: &str) -> SemanticDoc {
    let path = format!("{}/../../{rel}", env!("CARGO_MANIFEST_DIR"));
    let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("read {path}: {e}"));
    hwp_rhwp::RhwpEngine::new()
        .parse(&bytes, SourceFormat::Hwp5)
        .expect("rhwp lift")
}

fn reopen(doc: &SemanticDoc) -> SemanticDoc {
    let hwpx = hwp_hwpx::serialize::serialize(doc).expect("serialize to HWPX");
    hwp_hwpx::HwpxParser::new()
        .parse(&hwpx, SourceFormat::Hwpx)
        .expect("HWPX parser")
}

/// Every table, tables inside cells included, in order.
fn tables(doc: &SemanticDoc) -> Vec<&Table> {
    fn walk<'a>(blocks: &'a [Block], out: &mut Vec<&'a Table>) {
        for b in blocks {
            if let Block::Table(t) = b {
                out.push(t);
                for c in t.cells.iter().filter(|c| c.active) {
                    walk(&c.blocks, out);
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

fn text(p: &Paragraph) -> String {
    p.runs
        .iter()
        .flat_map(|r| &r.content)
        .filter_map(|i| match i {
            Inline::Text(t) => Some(t.as_str()),
            _ => None,
        })
        .collect()
}

#[test]
fn a_converted_table_says_what_the_original_did() {
    let (mut titles, mut squares, mut flows, mut whole) = (0, 0, 0, 0);
    for rel in DOCS {
        let doc = lift(rel);
        let reopened = reopen(&doc);
        let (before, after) = (tables(&doc), tables(&reopened));
        assert_eq!(before.len(), after.len(), "{rel}");
        for (i, (b, a)) in before.iter().zip(&after).enumerate() {
            let at = format!("{rel}: table {i}");
            assert_eq!(b.repeats_first_row(), a.repeats_first_row(), "{at}");
            for (x, y) in b.cells.iter().zip(&a.cells) {
                assert_eq!((x.header, &x.attrs), (y.header, &y.attrs), "{at}");
            }
            assert_eq!(b.float_placement, a.float_placement, "{at}");
            assert_eq!(
                b.flow_placement
                    .as_ref()
                    .filter(|p| p.text_wrap == "TOP_AND_BOTTOM" && p.vert_rel_to == "PARA")
                    .map(|p| p.vert_offset),
                a.para_anchor_vert_offset,
                "{at}"
            );
            assert_eq!(
                b.page_break == Some(TablePageBreak::Cell),
                a.split_over_tall_cells,
                "{at}"
            );
            titles += usize::from(!b.repeats_first_row());
            squares += b.cells.iter().filter(|c| c.attrs.is_some()).count();
            flows += usize::from(b.flow_placement.is_some());
            whole += usize::from(b.page_break == Some(TablePageBreak::None));
        }
    }
    // The documents have each case.
    assert!(titles > 0 && squares > 0 && flows > 0 && whole > 0);
}

/// A cell filled with a picture keeps it, with how it is laid out in the cell, and its bytes.
#[test]
fn a_converted_cell_keeps_the_picture_it_is_filled_with() {
    let brush = r#"<hc:imgBrush mode="ZOOM"><hc:img binaryItemIDRef="fill7" bright="0" contrast="0" effect="REAL_PIC" alpha="0"/></hc:imgBrush>"#;
    let mut doc = lift("benchmarks/benchmark1.hwp");
    let table = doc.sections[0]
        .blocks
        .iter_mut()
        .find_map(|b| match b {
            Block::Table(t) if t.cells.len() > 1 => Some(t),
            _ => None,
        })
        .expect("a table");
    table.cells[0].fill_image = Some(ImageRef {
        bin_ref: "fill7".into(),
        source_xml: Some(brush.into()),
        ..Default::default()
    });
    doc.bin_data.push(BinData {
        bin_ref: "fill7".into(),
        bytes: b"\x89PNG".to_vec(),
        kind: "png".into(),
    });
    let reopened = reopen(&doc);
    let filled: Vec<&ImageRef> = tables(&reopened)
        .into_iter()
        .flat_map(|t| &t.cells)
        .filter_map(|c| c.fill_image.as_ref())
        .collect();
    assert_eq!(filled.len(), 1, "that cell only");
    assert_eq!(filled[0].bin_ref, "fill7");
    assert_eq!(filled[0].source_xml.as_deref(), Some(brush));
    assert!(reopened
        .bin_data
        .iter()
        .any(|b| b.bin_ref == "fill7" && b.bytes == b"\x89PNG"));
}

/// A table beside text, or two tables of one paragraph, share one `<hp:p>` after conversion too.
#[test]
fn a_table_stays_in_the_paragraph_it_shares() {
    let mut shared = 0;
    for rel in DOCS {
        let doc = lift(rel);
        let reopened = reopen(&doc);
        let after: Vec<&Block> = reopened.sections.iter().flat_map(|s| &s.blocks).collect();
        for section in &doc.sections {
            for (i, block) in section.blocks.iter().enumerate() {
                let Block::Paragraph(p) = block else { continue };
                let hosted = section.blocks[i + 1..]
                    .iter()
                    .take_while(|b| matches!(b, Block::Table(t) if t.host_offset.is_some()))
                    .count();
                if hosted == 0 || text(p).trim().is_empty() {
                    continue;
                }
                shared += 1;
                let span = after
                    .iter()
                    .find_map(|b| match b {
                        Block::Paragraph(q) if text(q) == text(p) => q.source.as_ref(),
                        _ => None,
                    })
                    .unwrap_or_else(|| panic!("{rel}: the text beside a table"))
                    .span;
                let inside = after
                    .iter()
                    .filter(|b| {
                        matches!(b, Block::Table(t)
                            if t.src_span.is_some_and(|(s, e)| span.0 <= s && e <= span.1))
                    })
                    .count();
                assert_eq!(inside, hosted, "{rel}: {}", text(p));
            }
        }
    }
    assert!(shared > 0, "the documents have a table beside text");
}

#[test]
fn a_converted_cell_keeps_hanguls_line_breaks_until_it_is_edited() {
    fn cell_paragraphs(t: &Table) -> impl Iterator<Item = &Paragraph> {
        t.cells
            .iter()
            .flat_map(|c| &c.blocks)
            .filter_map(|b| match b {
                Block::Paragraph(p) => Some(p),
                Block::Table(_) => None,
            })
    }
    let mut doc = lift("benchmarks/benchmark1.hwp");
    let reopened = reopen(&doc);
    let (mut kept, mut wrapped) = (0, 0);
    for (b, a) in tables(&doc).into_iter().zip(tables(&reopened)) {
        for (p, q) in cell_paragraphs(b).zip(cell_paragraphs(a)) {
            if p.line_records.is_empty() {
                continue;
            }
            let lines: Vec<_> = q
                .stored_lines
                .iter()
                .map(|l| {
                    (
                        l.text_pos,
                        l.vertical_pos,
                        l.vertical_size,
                        l.spacing,
                        l.horz_size,
                    )
                })
                .collect();
            let records: Vec<_> = p
                .line_records
                .iter()
                .map(|l| (l.text_pos, l.vert_pos, l.vert_size, l.spacing, l.horz_size))
                .collect();
            assert_eq!(lines, records, "{}", text(p));
            kept += 1;
            wrapped += usize::from(records.len() > 1);
        }
    }
    assert!(
        kept > 100 && wrapped > 0,
        "{kept} paragraphs, {wrapped} of several lines"
    );

    // An edit before the conversion makes that cell's records stale, and only that cell's.
    let table = doc.sections[0]
        .blocks
        .iter_mut()
        .find_map(|b| match b {
            Block::Table(t)
                if cell_paragraphs(t)
                    .filter(|p| !p.line_records.is_empty())
                    .count()
                    > 1 =>
            {
                Some(t)
            }
            _ => None,
        })
        .expect("a table with records");
    let edited = table
        .cells
        .iter()
        .position(
            |c| matches!(c.blocks.first(), Some(Block::Paragraph(p)) if !p.line_records.is_empty()),
        )
        .expect("a cell with records");
    let Some(Block::Paragraph(p)) = table.cells[edited].blocks.first_mut() else {
        unreachable!()
    };
    p.runs[0].content = vec![Inline::Text("고친 글".into())];
    p.dirty.mark();
    let reopened = reopen(&doc);
    let after = tables(&reopened)
        .into_iter()
        .find(|t| cell_paragraphs(t).any(|p| text(p) == "고친 글"))
        .expect("the edited table");
    for p in cell_paragraphs(after) {
        if text(p) == "고친 글" {
            assert!(p.stored_lines.is_empty());
        }
    }
    assert!(cell_paragraphs(after).any(|p| !p.stored_lines.is_empty()));
}
