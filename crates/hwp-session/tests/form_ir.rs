//! #661. Real save/reopen through the HWPX codec. The source text oracle
//! is SemanticDoc::plain_text with non-table body blocks removed.
use hwp_hwpx::{parse::parse_semantic, serialize::serialize};
use hwp_model::prelude::*;
use hwp_session::form_ir::*;
use std::collections::BTreeSet;

const DOCUMENTS: [&str; 20] = [
    "corpus/hwpx/FormattingShowcase.hwpx",
    "corpus/hwpx/footnote-01.hwpx",
    "corpus/hwpxlib_corpus/error/20230426/HwpxTest1.hwpx",
    "corpus/hwpxlib_corpus/error/20230728/test.hwpx",
    "corpus/hwpxlib_corpus/error/20230818/test.hwpx",
    "corpus/hwpxlib_corpus/error/20241104/mot.hwpx",
    "corpus/hwpxlib_corpus/error/20251107/test.hwpx",
    "corpus/hwpxlib_corpus/tool/finder/TestFinder.hwpx",
    "corpus/hwpxlib_corpus/tool/textextractor/Table.hwpx",
    "benchmarks/benchmark1.hwpx",
    "external/rhwp/samples/hwpx/table-text.hwpx",
    "external/rhwp/samples/table-vpos-01.hwpx",
    "external/rhwp/samples/rowbreak-problem-pages.hwpx",
    "external/rhwp/samples/issue1949_giant_cell_nested_tables_perf.hwpx",
    "external/rhwp/samples/table_giant_cell_overfill.hwpx",
    "external/rhwp/samples/valign_fixtures/cell_vcenter_multi_nested_overcount.hwpx",
    "external/rhwp/samples/task2097/none_table_declared_fits.hwpx",
    "external/rhwp/samples/task1772/table_outer_margin_common_sync.hwpx",
    "external/rhwp/samples/valign_fixtures/cell_vbottom_nested_overcount.hwpx",
    "external/rhwp/samples/task1716/table_scattered_header_rowbreak.hwpx",
];

fn open(path: &str) -> SemanticDoc {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(path);
    parse_semantic(&std::fs::read(path).unwrap()).unwrap()
}

#[derive(Default)]
struct Audit {
    plain: String,
    ids: BTreeSet<String>,
    paragraphs: BTreeSet<String>,
    characters: BTreeSet<String>,
    formats: BTreeSet<usize>,
    features: BTreeSet<&'static str>,
    cells: usize,
    slots: usize,
    largest: usize,
}

impl Audit {
    fn table(&mut self, src: &Table, t: &FormTable, id: &str) {
        assert_eq!(t.id, id);
        assert!(self.ids.insert(t.id.clone()));
        assert_eq!((src.rows, src.cols), (t.rows, t.cols));
        assert_eq!(t.grid.len(), t.rows);
        assert_eq!(t.row_heights.len(), t.rows);
        assert_eq!(t.cells.len(), src.cells.iter().filter(|c| c.active).count());
        self.cells += t.cells.len();
        self.slots += t.rows * t.cols;
        self.largest = self.largest.max(t.rows * t.cols);
        if t.props.repeat_header {
            self.features.insert("repeat");
        }
        if t.props.has_caption {
            self.features.insert("caption");
        }
        if t.row_heights.iter().any(|r| r.fixed) {
            self.features.insert("fixed");
        }
        let mut area = 0;
        for (index, (c, original)) in t
            .cells
            .iter()
            .zip(src.cells.iter().filter(|c| c.active))
            .enumerate()
        {
            assert_eq!(
                (c.row, c.col, c.row_span, c.col_span),
                (
                    original.row,
                    original.col,
                    original.row_span.max(1),
                    original.col_span.max(1)
                )
            );
            assert_eq!(t.grid[c.row][c.col], Slot::Active(index));
            area += c.row_span * c.col_span;
            self.formats.insert(c.format_ref);
            assert_eq!(c.blocks.len(), original.blocks.len());
            for (i, (block, source)) in c.blocks.iter().zip(&original.blocks).enumerate() {
                match (block, source) {
                    (CellBlock::Paragraph(p), Block::Paragraph(op)) => {
                        if let Some(id) = &op.para_ref {
                            assert_eq!(&p.style_ref, id);
                        }
                        self.paragraphs.insert(p.style_ref.clone());
                        assert_eq!(p.runs.len(), op.runs.len());
                        for (run, orig) in p.runs.iter().zip(&op.runs) {
                            if let Some(id) = &orig.char_ref {
                                assert_eq!(&run.style_ref, id);
                            }
                            self.characters.insert(run.style_ref.clone());
                            self.plain.push_str(&run.text);
                            self.features.extend(run.marks.iter().map(|m| m.kind));
                        }
                        self.plain.push('\n');
                    }
                    (CellBlock::Table(n), Block::Table(on)) => {
                        self.features.insert("nested");
                        self.table(on, n, &format!("{id}/r{}c{}/b{i}", c.row, c.col));
                    }
                    _ => panic!("block order changed at {id}"),
                }
            }
        }
        // Check each slot backwards against the source rectangles. Equal total
        // area and one valid owner per slot also rule out any double coverage.
        assert_eq!(area, t.rows * t.cols);
        for (r, line) in t.grid.iter().enumerate() {
            assert_eq!(line.len(), t.cols);
            for (col, slot) in line.iter().enumerate() {
                let index = match *slot {
                    Slot::Active(i) => {
                        assert_eq!((t.cells[i].row, t.cells[i].col), (r, col));
                        i
                    }
                    Slot::Covered([y, x]) => {
                        self.features.insert("covered");
                        let Slot::Active(i) = t.grid[y][x] else {
                            panic!("covered points to covered at {id}")
                        };
                        i
                    }
                };
                let c = &t.cells[index];
                assert!(
                    (c.row..c.row + c.row_span).contains(&r)
                        && (c.col..c.col + c.col_span).contains(&col),
                    "wrong owner at {id}/r{r}c{col}"
                );
            }
        }
    }
}

#[test]
fn twenty_documents_roundtrip_text_refs_and_exact_coverage() {
    let mut features = BTreeSet::new();
    for path in DOCUMENTS {
        let mut doc = open(path);
        let ir = read(&doc).unwrap_or_else(|e| panic!("{path}: {e}"));
        assert_eq!(ir.version, 1);
        assert!(!doc.any_dirty());
        let reopened = parse_semantic(&serialize(&doc).unwrap()).unwrap();
        assert!(
            ir == read(&reopened).unwrap(),
            "form changed after save: {path}"
        );
        assert_eq!(ir.sections.len(), doc.sections.len());
        let mut audit = Audit::default();
        for (si, (section, src)) in ir.sections.iter().zip(&mut doc.sections).enumerate() {
            assert_eq!(section.section, si);
            let mut tables = section.tables.iter();
            for (bi, b) in src.blocks.iter().enumerate() {
                if let Block::Table(t) = b {
                    audit.table(t, tables.next().unwrap(), &format!("s{si}/b{bi}"));
                }
            }
            assert!(tables.next().is_none());
            src.blocks.retain(|b| matches!(b, Block::Table(_)));
        }
        assert!(audit.cells > 0, "empty fixture: {path}");
        assert!(
            audit.plain == doc.plain_text(),
            "cell text mismatch: {path}"
        );
        assert!(audit.characters.iter().eq(ir.styles.characters.keys()));
        assert!(audit.paragraphs.iter().eq(ir.styles.paragraphs.keys()));
        assert!(audit.formats.iter().copied().eq(0..ir.styles.cells.len()));
        for style in ir.styles.characters.values() {
            if style.width_pct != [100; 7] {
                audit.features.insert("width");
            }
            if style.spacing_pct != [0; 7] {
                audit.features.insert("spacing");
            }
        }
        if ir.styles.paragraphs.values().any(|s| s.heading.is_some()) {
            audit.features.insert("heading");
        }
        eprintln!(
            "{path} tables={} cells={} slots={} max={} {:?}",
            audit.ids.len(),
            audit.cells,
            audit.slots,
            audit.largest,
            audit.features
        );
        features.extend(audit.features);
    }
    for expected in [
        "repeat", "caption", "fixed", "covered", "nested", "checkbox", "image", "equation",
        "width", "spacing", "heading",
    ] {
        assert!(features.contains(expected), "missing {expected}");
    }
}

#[test]
fn rejects_holes_overlaps_out_of_bounds_and_excessive_grids() {
    let doc = open(DOCUMENTS[0]);
    for mode in 0..4 {
        let mut bad = doc.clone();
        let t = bad.sections[0]
            .blocks
            .iter_mut()
            .find_map(|b| match b {
                Block::Table(t) => Some(t),
                _ => None,
            })
            .unwrap();
        match mode {
            0 => t.cells[0].active = false,
            1 => t.cells.push(t.cells[0].clone()),
            2 => t.cells[0].row_span = usize::MAX,
            _ => t.cols = usize::MAX,
        }
        assert!(read(&bad).is_err());
    }
}

#[test]
fn read_views_preserve_offsets_and_escape_html() {
    let mut doc = open(DOCUMENTS[0]);
    let t = doc.sections[0]
        .blocks
        .iter_mut()
        .find_map(|b| match b {
            Block::Table(t) => Some(t),
            _ => None,
        })
        .unwrap();
    let Block::Paragraph(p) = &mut t.cells[0].blocks[0] else {
        unreachable!()
    };
    p.runs[0].content = vec![Inline::Text("한😀☑<&>".into()), Inline::Text("■".into())];
    let ir = read(&doc).unwrap();
    let compact: serde_json::Value = serde_json::from_str(&ir.ai_json().unwrap()).unwrap();
    let table = &compact["sections"][0]["tables"][0];
    assert!(table.get("grid").is_none());
    let run = &table["cells"][0]["blocks"][0]["p"][1][0];
    assert_eq!(run[1], "한😀☑<&>■");
    assert_eq!(run[2][0]["at"], 2);
    assert_eq!(run[2][1]["at"], 6);
    assert!(ir.html().contains("한😀☑&lt;&amp;&gt;■"));
    assert_eq!(ir.html().matches("<td ").count(), 5);
}

#[test]
fn nested_alignment_and_live_shapes_do_not_leak_across_scopes() {
    let mut doc = open(DOCUMENTS[18]);
    let ir = read(&doc).unwrap();
    let outer = &ir.sections[0].tables[0].cells[0];
    let inner = outer
        .blocks
        .iter()
        .find_map(|b| match b {
            CellBlock::Table(t) => Some(&t.cells[0]),
            _ => None,
        })
        .unwrap();
    let align = |c: &FormCell| ir.styles.cells[c.format_ref].vertical_align.as_deref();
    assert_eq!(align(outer), Some("BOTTOM"));
    assert_eq!(align(inner), Some("CENTER"));

    let Block::Table(t) = &mut doc.sections[0].blocks[0] else {
        unreachable!()
    };
    t.props_override.page_break = Some(TablePageBreak::Cell);
    t.props_override.repeat_header = Some(true);
    t.props_override.treat_as_char = Some(false);
    let index = doc.char_shapes.len();
    doc.char_shapes.push(CharShape {
        bold: true,
        ratio: PerScript::uniform(77),
        ..Default::default()
    });
    t.cells[0].blocks.push(Block::Paragraph(Paragraph {
        runs: vec![Run {
            char_ref: Some("0".into()),
            char_shape: index,
            content: vec![],
        }],
        ..Default::default()
    }));
    let edited = read(&doc).unwrap();
    let props = &edited.sections[0].tables[0].props;
    assert!(props.repeat_header);
    assert_eq!(props.page_break, "CELL");
    assert_eq!(props.treat_as_char, Some(false));
    let added = &edited.styles.characters[&format!("live:{index}")];
    assert!(added.bold);
    assert_eq!(added.width_pct, [77; 7]);
    assert!(ir
        .styles
        .characters
        .iter()
        .all(|(k, s)| edited.styles.characters.get(k) == Some(s)));
}
