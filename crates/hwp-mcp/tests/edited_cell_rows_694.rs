//! #694 — a table row after an edit in one of its cells: as high, and split over pages the same way, as when the
//! saved file is reopened. The document has fixed-height tables, tables inside cells and a table over pages.

use hwp_mcp::{apply_intent_json, export_bytes, open_bytes, Session};
use hwp_model::prelude::*;
use serde_json::{json, Value};

fn open(bytes: &[u8]) -> Session {
    let mut s = Session::default();
    open_bytes(&mut s, bytes, "t.hwpx").expect("open");
    s
}

fn doc(s: &Session) -> &SemanticDoc {
    s.doc.as_ref().expect("doc").doc()
}

fn pages(s: &Session) -> Vec<String> {
    hwp_session::render_svg(doc(s))
}

fn document() -> Vec<u8> {
    std::fs::read(format!(
        "{}/../../corpus/hwpxlib_corpus/error/20230818/test.hwpx",
        env!("CARGO_MANIFEST_DIR")
    ))
    .expect("corpus file")
}

/// The address of every cell, those of tables inside cells too, and whether a table is in it.
fn cells(blocks: &[Block], at: &[Value], out: &mut Vec<(Vec<Value>, bool)>) {
    for (i, b) in blocks.iter().enumerate() {
        let Block::Table(t) = b else { continue };
        let t = if at.is_empty() { t.edit_target() } else { t };
        for c in t.cells.iter().filter(|c| c.active) {
            let mut path = at.to_vec();
            path.push(json!({"block": i, "row": c.row, "col": c.col}));
            let holds = c.blocks.iter().any(|b| matches!(b, Block::Table(_)));
            out.push((path.clone(), holds));
            cells(&c.blocks, &path, out);
        }
    }
}

fn write(path: &[Value], text: &str) -> Value {
    json!({"intent":"SetTableCellRuns","section":0,"index":path[0]["block"],"row":path[0]["row"],"col":path[0]["col"],
        "path":path,"runs":[{"text":text}]})
}

#[test]
fn an_edited_cell_leaves_its_table_as_it_reopens() {
    let bytes = document();
    let mut all = Vec::new();
    cells(&doc(&open(&bytes)).sections[0].blocks, &[], &mut all);
    let nested = all.iter().filter(|(p, _)| p.len() > 1).step_by(5);
    let holding = all.iter().filter(|(_, holds)| *holds);
    let long = "여러 줄이 되도록 길게 쓴 서술 문장이에요. ".repeat(20);
    let mut tried = 0;
    for (path, _) in all.iter().step_by(9).chain(nested).chain(holding) {
        for text in ["가나", "가\n나\n다\n라", &long] {
            let mut s = open(&bytes);
            apply_intent_json(&mut s, &write(path, text))
                .unwrap_or_else(|e| panic!("{path:?}: {e}"));
            let again = open(&export_bytes(&s).expect("save"));
            assert!(pages(&s) == pages(&again), "{path:?} {text:.9}");
            tried += 1;
        }
    }
    assert!(tried > 60, "{tried}");
}

/// Fewer lines than the cell had: the table inside it keeps the paragraph it stands in.
#[test]
fn a_table_in_an_emptied_cell_keeps_its_holder() {
    let bytes = document();
    let mut all = Vec::new();
    cells(&doc(&open(&bytes)).sections[0].blocks, &[], &mut all);
    let (path, _) = all
        .iter()
        .find(|(_, holds)| *holds)
        .expect("a table in a cell");
    let steps: Vec<hwp_ops::CellStep> =
        serde_json::from_value(Value::Array(path.clone())).expect("path");
    let tables = |s: &Session| {
        let blocks = &hwp_ops::resolve_cell(doc(s), 0, &steps)
            .expect("cell")
            .blocks;
        blocks
            .iter()
            .enumerate()
            .filter(|(_, b)| matches!(b, Block::Table(_)))
            .map(|(i, _)| {
                matches!(blocks.get(i + 1), Some(Block::Paragraph(p)) if p.is_table_anchor)
                    || matches!(blocks.get(i + 1), Some(Block::Table(_)))
            })
            .collect::<Vec<_>>()
    };
    let mut s = open(&bytes);
    let before = tables(&s);
    apply_intent_json(&mut s, &write(path, "")).expect("empty the cell");
    assert_eq!(tables(&s), before);
    assert_eq!(tables(&open(&export_bytes(&s).expect("save"))), before);
}
