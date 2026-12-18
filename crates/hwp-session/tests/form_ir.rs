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

fn one_cell(rows: usize, cols: usize) -> Table {
    Table {
        rows,
        cols,
        cells: vec![Cell {
            row_span: rows,
            col_span: cols,
            ..Default::default()
        }],
        ..Default::default()
    }
}

fn tables(tables: Vec<Table>) -> SemanticDoc {
    SemanticDoc {
        sections: vec![Section {
            blocks: tables.into_iter().map(Block::Table).collect(),
            ..Default::default()
        }],
        ..Default::default()
    }
}

fn assert_grid_error(doc: SemanticDoc, expected: &str) {
    let Error::Other(message) = read(&doc).unwrap_err() else {
        panic!("expected grid error: {expected}");
    };
    assert_eq!(message, expected);
}

#[test]
fn rejects_holes_overlaps_and_invalid_bounds() {
    let mut sparse = one_cell(1_000_000, 1);
    sparse.cells[0].row_span = 1;
    assert_grid_error(tables(vec![sparse]), "hole in grid at s0/b0");

    let mut t = one_cell(1, 1);
    t.cells[0].active = false;
    assert_grid_error(tables(vec![t.clone()]), "hole in grid at s0/b0");
    t.cells[0].active = true;
    t.cells.push(Cell::default());
    assert_grid_error(tables(vec![t.clone()]), "overlap in grid at s0/b0");
    // Equal total area, but the two origins coincide and column 1 is empty.
    t.cols = 2;
    assert_grid_error(tables(vec![t]), "overlap at s0/b0/r0c0");

    for (rows, cols) in [(0, 1), (1, 0)] {
        // No cells: the bounds check must not mask a missing dimension guard.
        let empty = Table {
            rows,
            cols,
            ..Default::default()
        };
        assert_grid_error(tables(vec![empty]), "invalid form grid at s0/b0");
    }
    for (row, col) in [(1, 0), (0, 1), (usize::MAX, 0), (0, usize::MAX)] {
        let mut t = one_cell(1, 1);
        t.cells[0].row = row;
        t.cells[0].col = col;
        assert_grid_error(tables(vec![t]), "invalid form grid at s0/b0");
    }
}

#[test]
fn slot_budget_checks_overflow_single_and_cumulative_expansion() {
    for (rows, cols) in [(2, usize::MAX), (1000, 1001)] {
        assert_grid_error(
            tables(vec![one_cell(rows, cols)]),
            "form slot budget exceeded at s0/b0",
        );
    }
    // Each table fits on its own. The second exceeds the remaining budget by one.
    assert_grid_error(
        tables(vec![one_cell(1, 1), one_cell(1000, 1000)]),
        "form slot budget exceeded at s0/b1",
    );
}

#[test]
fn nesting_accepts_eight_tables_and_rejects_the_ninth() {
    fn nested(depth: usize) -> Table {
        let mut table = one_cell(1, 1);
        if depth > 1 {
            table.cells[0].blocks.push(Block::Table(nested(depth - 1)));
        }
        table
    }
    read(&tables(vec![nested(8)])).unwrap();
    assert_grid_error(
        tables(vec![nested(9)]),
        &format!("invalid form grid at s0/b0{}", "/r0c0/b0".repeat(8)),
    );
}

#[test]
fn reset_shapes_do_not_shadow_original_ids() {
    let mut doc = open(DOCUMENTS[0]);
    let before = read(&doc).unwrap();
    let Block::Table(t) = &mut doc.sections[0].blocks[6] else {
        unreachable!()
    };
    let blocks = &mut t.cells[0].blocks;
    let Block::Paragraph(mut reset) = blocks[0].clone() else {
        unreachable!()
    };
    assert_eq!(reset.para_ref.as_deref(), Some("16"));
    assert_eq!(reset.runs[0].char_ref.as_deref(), Some("0"));
    reset.para_shape = 0;
    reset.runs[0].char_shape = 0;
    // Visit the reset before the normal paragraph so a collision poisons the pool.
    blocks.insert(0, Block::Paragraph(reset.clone()));
    // Header-only styles are known even if no source paragraph used them.
    assert!(doc.header_pools.para.contains_key(&4));
    assert!(!doc.hwpx_pool_para_ids.values().any(|&id| id == 4));
    reset.para_ref = Some("4".into());
    blocks.push(Block::Paragraph(reset.clone()));
    reset.para_ref = Some("999999".into());
    reset.runs[0].char_ref = Some("999999".into());
    blocks.push(Block::Paragraph(reset));

    let ir = read(&doc).unwrap();
    let refs = |ir: &HwpFormIR, index: usize, para: &str, run: &str| {
        let CellBlock::Paragraph(p) = &ir.sections[0].tables[0].cells[0].blocks[index] else {
            unreachable!()
        };
        assert_eq!(p.style_ref, para);
        assert_eq!(p.runs[0].style_ref, run);
    };
    refs(&ir, 0, "live:0", "live:0");
    refs(&ir, 1, "16", "0");
    refs(&ir, 2, "live:0", "live:0");
    refs(&ir, 3, "999999", "999999");
    assert_eq!(ir.styles.characters["0"], before.styles.characters["0"]);
    assert_eq!(ir.styles.paragraphs["16"], before.styles.paragraphs["16"]);

    // Without XML pools stale references cannot replace numeric model indices.
    doc.hwpx_pool_para_ids.clear();
    doc.hwpx_pool_char_ids.clear();
    refs(&read(&doc).unwrap(), 3, "0", "0");
}

#[test]
fn derived_paragraph_retains_base_bullet_under_a_live_id() {
    let mut doc = open(DOCUMENTS[1]);
    let base = doc
        .hwpx_pool_para_ids
        .iter()
        .find_map(|(&index, &id)| (id == 10).then_some(index))
        .unwrap();
    let patch = ParaShapePatch {
        keep_with_next: Some(!doc.para_shapes[base].keep_with_next),
        ..Default::default()
    };
    let index = doc.para_shapes.len();
    doc.para_shapes.push(patch.apply(&doc.para_shapes[base]));
    doc.para_shape_derived
        .insert(index, ParaShapeDerivation { base, patch });
    let mut t = one_cell(1, 1);
    for para_shape in [index, base] {
        t.cells[0].blocks.push(Block::Paragraph(Paragraph {
            para_shape,
            para_ref: Some("10".into()),
            ..Default::default()
        }));
    }
    doc.sections[0].blocks = vec![Block::Table(t)];
    let ir = read(&doc).unwrap();
    let original = &ir.styles.paragraphs["10"];
    let derived = &ir.styles.paragraphs[&format!("live:{index}")];
    assert_ne!(derived.keep_with_next, original.keep_with_next);
    assert_eq!(
        original.heading,
        Some(Heading {
            kind: "BULLET".into(),
            id: 3,
            level: Some(3)
        })
    );
    assert_eq!(derived.heading, original.heading);
}

#[test]
fn shared_cell_templates_are_scoped_to_section_xml() {
    let mut doc = SemanticDoc::default();
    for height in [123, 456] {
        let raw = format!(r#"<hp:tc><hp:cellSz height="{height}"/></hp:tc>"#).into_bytes();
        let span = Some((0, raw.len()));
        let mut t = one_cell(1, 1);
        t.cols = 2;
        t.cells[0].src_span = span;
        t.cells.push(Cell {
            col: 1,
            template_span: span,
            ..Default::default()
        });
        let mut section = Section::default();
        section.provenance.raw = Some(raw);
        section.blocks.push(Block::Table(t));
        doc.sections.push(section);
    }
    let ir = read(&doc).unwrap();
    for (section, height) in ir.sections.iter().zip([123, 456]) {
        let cells = &section.tables[0].cells;
        assert_eq!(cells[0].height, Some(height));
        assert_eq!(cells[1].height, Some(height));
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
