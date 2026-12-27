//! #715 — what SetParagraphShape sets is read back in the same words, for a body paragraph and for every line of a cell.

use hwp_mcp::{apply_intent_json, export_bytes, open_bytes, Session};
use hwp_model::prelude::*;
use hwp_model::style::ParaShape;
use hwp_ops::CellStep;
use hwp_session::{
    paragraph_shapes, paragraph_shapes_path, CellAddrDto, ParaShapeDto, ParaShapeWords,
};
use serde_json::{json, Value};

const PLAIN: &str = "hwpx/FormattingShowcase.hwpx";
/// A document with several lines in a cell and with tables inside cells.
const NESTED: &str = "hwpxlib_corpus/error/20230818/test.hwpx";

fn open(bytes: &[u8]) -> Session {
    let mut s = Session::default();
    open_bytes(&mut s, bytes, "t.hwpx").expect("open");
    s
}

fn doc(s: &Session) -> &SemanticDoc {
    s.doc.as_ref().expect("doc").doc()
}

fn corpus(name: &str) -> Vec<u8> {
    std::fs::read(format!(
        "{}/../../corpus/{name}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .expect("corpus file")
}

fn addr(path: &[CellStep]) -> Vec<CellAddrDto> {
    path.iter()
        .map(|s| CellAddrDto {
            block: s.block,
            row: s.row,
            col: s.col,
        })
        .collect()
}

fn wire(path: &[CellStep]) -> Value {
    path.iter()
        .map(|s| json!({"block": s.block, "row": s.row, "col": s.col}))
        .collect()
}

/// Every cell of the first section, tables inside cells included.
fn cells(doc: &SemanticDoc) -> Vec<Vec<CellStep>> {
    fn walk(blocks: &[Block], at: &[CellStep], out: &mut Vec<Vec<CellStep>>) {
        for (block, b) in blocks.iter().enumerate() {
            let Block::Table(t) = b else { continue };
            let t = if at.is_empty() { t.edit_target() } else { t };
            for c in t.cells.iter().filter(|c| c.active) {
                let mut path = at.to_vec();
                path.push(CellStep {
                    block,
                    row: c.row,
                    col: c.col,
                });
                out.push(path.clone());
                walk(&c.blocks, &path, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(&doc.sections[0].blocks, &[], &mut out);
    out
}

fn of_cell(s: &Session, path: &[CellStep]) -> Vec<ParaShapeDto> {
    paragraph_shapes_path(doc(s), 0, &addr(path))
}

fn of_body(s: &Session, block: usize) -> ParaShapeDto {
    let mut read = paragraph_shapes(doc(s), 0, block, None, None);
    assert_eq!(read.len(), 1, "block {block}");
    read.remove(0)
}

#[test]
fn a_cell_reads_one_shape_for_each_of_its_lines() {
    for file in [PLAIN, NESTED] {
        let s = open(&corpus(file));
        let all = cells(doc(&s));
        assert_eq!(all.iter().any(|p| of_cell(&s, p).len() > 1), file == NESTED);
        assert_eq!(all.iter().any(|p| p.len() > 1), file == NESTED);
        for path in all {
            // A cell always has a line, so an empty list would mean "not found".
            let shapes = of_cell(&s, &path);
            assert!(!shapes.is_empty(), "{file} {path:?}");
            let text: String = hwp_session::block_runs_path(doc(&s), 0, &addr(&path))
                .into_iter()
                .map(|r| r.text)
                .collect();
            let lines: usize = shapes.iter().map(|p| 1 + p.line_breaks).sum();
            assert_eq!(text.split('\n').count(), lines, "{file} {path:?}: {text:?}");
            if let [only] = path.as_slice() {
                let flat = paragraph_shapes(doc(&s), 0, only.block, Some(only.row), Some(only.col));
                assert_eq!(flat, shapes, "{file} {path:?}");
            }
        }
    }
}

#[test]
fn what_is_set_in_a_cell_is_read_back_and_after_reopening() {
    // Every word the intent takes, so none can be missing from the reader.
    let words = [
        "left",
        "center",
        "right",
        "justify",
        "distribute",
        "distribute_space",
    ];
    let bytes = corpus(NESTED);
    let first = open(&bytes);
    for depth in [1, 2] {
        let path = cells(doc(&first))
            .into_iter()
            .filter(|p| p.len() == depth)
            .max_by_key(|p| of_cell(&first, p).len())
            .expect("a cell");
        // The last of several lines, so its neighbours show that only one changed.
        let line = of_cell(&first, &path).len() - 1;
        assert!(line > 0, "depth {depth}");
        let first_shape = of_cell(&first, &path)[line].shape.shape;
        for (i, word) in words.into_iter().enumerate() {
            let pct = 130 + i as u32 * 10;
            let mut s = open(&bytes);
            let mut want = of_cell(&s, &path);
            assert!(want.iter().all(|p| p.original.is_none()), "{depth}");
            want[line].original = Some(want[line].shape.clone());
            want[line].shape = ParaShapeWords {
                shape: 0,
                align: word,
                line_spacing_pct: Some(pct),
                checked: want[line].shape.checked,
            };
            apply_intent_json(
                &mut s,
                &json!({"intent":"SetParagraphShape","section":0,"block":path[0].block,"path":wire(&path),
                    "para":want[line].block,"align":word,"line_spacing_pct":pct}),
            )
            .unwrap_or_else(|e| panic!("{depth} {word}: {e}"));
            let now = of_cell(&s, &path);
            assert_ne!(now[line].shape.shape, first_shape);
            want[line].shape.shape = now[line].shape.shape;
            assert_eq!(now, want, "{depth} {word}");
            // The saved file is the new starting point, with a number of its own for the changed shape.
            let again = of_cell(&open(&export_bytes(&s).expect("save")), &path);
            let own = again[line].shape.shape;
            assert!((0..again.len()).all(|i| i == line || again[i].shape.shape != own));
            want[line].original = None;
            want[line].shape.shape = own;
            assert_eq!(again, want, "{depth} {word}: reopened");
        }
    }
}

#[test]
fn a_body_paragraph_keeps_its_first_original() {
    let mut s = open(&corpus(PLAIN));
    let block = doc(&s).sections[0]
        .blocks
        .iter()
        .position(|b| matches!(b, Block::Paragraph(p) if p.source.as_ref().is_some_and(|x| x.simple) && p.runs.iter().flat_map(|r| &r.content).any(|i| matches!(i, Inline::Text(t) if t.chars().count() > 2))))
        .expect("a body paragraph");
    let before = of_body(&s, block);
    assert_eq!((before.block, &before.original), (block, &None));
    let set = |s: &mut Session, more: Value| {
        let mut intent = json!({"intent":"SetParagraphShape","section":0,"block":block});
        intent
            .as_object_mut()
            .expect("object")
            .extend(more.as_object().expect("object").clone());
        apply_intent_json(s, &intent).expect("shape");
    };
    set(&mut s, json!({"align":"right","line_spacing_pct":200}));
    let again = open(&export_bytes(&s).expect("save"));
    for (s, original) in [(&s, Some(before.shape.clone())), (&again, None)] {
        let now = of_body(s, block);
        assert_eq!(
            (now.shape.align, now.shape.line_spacing_pct),
            ("right", Some(200))
        );
        assert_eq!(now.original, original);
    }
    set(&mut s, json!({"align":"center"}));
    apply_intent_json(
        &mut s,
        &json!({"intent":"SplitParagraph","section":0,"block":block,"at":1}),
    )
    .expect("split");
    assert_eq!(
        of_body(&s, block).shape.shape,
        of_body(&s, block + 1).shape.shape
    );
    for b in [block, block + 1] {
        let now = of_body(&s, b);
        assert_eq!(
            (now.block, now.shape.align, now.shape.line_spacing_pct),
            (b, "center", Some(200))
        );
        assert_eq!(now.original.as_ref(), Some(&before.shape), "block {b}");
    }
}

#[test]
fn only_percent_spacing_is_a_percent_and_a_missing_target_is_empty() {
    let shape = |kind, value, zero| ParaShape {
        line_spacing_type: kind,
        line_spacing_value: value,
        zero_line_spacing: zero,
        ..Default::default()
    };
    let mut d = SemanticDoc {
        para_shapes: vec![
            shape(LineSpacingType::Percent, 0, false),
            shape(LineSpacingType::Percent, 0, true),
            shape(LineSpacingType::Percent, 130, false),
            shape(LineSpacingType::Fixed, 1600, false),
            shape(LineSpacingType::BetweenLines, 600, false),
            shape(LineSpacingType::AtLeast, 1600, false),
        ],
        ..Default::default()
    };
    let mut section = Section::default();
    for para_shape in 0..d.para_shapes.len() {
        section.blocks.push(Block::Paragraph(Paragraph {
            para_shape,
            ..Default::default()
        }));
    }
    d.sections = vec![section];
    let read: Vec<_> = (0..6)
        .map(|b| {
            paragraph_shapes(&d, 0, b, None, None)[0]
                .shape
                .line_spacing_pct
        })
        .collect();
    assert_eq!(read, [Some(160), Some(0), Some(130), None, None, None]);
    assert!(paragraph_shapes(&d, 0, 6, None, None).is_empty());
    assert!(paragraph_shapes(&d, 9, 0, None, None).is_empty());
    assert!(paragraph_shapes(&d, 0, 0, Some(0), Some(0)).is_empty());
}
