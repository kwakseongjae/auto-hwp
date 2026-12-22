//! #696 — a new table or picture is drawn, right after the insert, the way the saved file draws it: the insert
//! decides the heights, margins, lines and shapes the file will hold instead of leaving them to the writer.

use hwp_mcp::{apply_intent_json, export_bytes, open_bytes, Session};
use hwp_model::prelude::*;
use serde_json::{json, Value};

const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";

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

fn reopened(s: &Session) -> Session {
    open(&export_bytes(s).expect("save"))
}

fn corpus(name: &str) -> Vec<u8> {
    std::fs::read(format!(
        "{}/../../corpus/{name}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .expect("corpus file")
}

fn inserts(at: usize) -> Vec<Value> {
    let rows = json!([[{"text":"가"},{"text":"나"}],[{"text":"다\n둘째"},{"text":"라","bold":true,"shade":"#DDEEFF"}],[{"text":""},{"text":""}]]);
    vec![
        json!({"intent":"InsertTableAt","section":0,"index":at,"rows":rows}),
        json!({"intent":"InsertTableAt","section":0,"index":at,"rows":rows,"treat_as_char":false,"header_row":false}),
        json!({"intent":"InsertTableAt","section":0,"index":at,"rows":rows,"col_widths":[1.0,3.0],"border":{"type":"solid","width_mm":0.4,"color":"#FF0000"}}),
        json!({"intent":"InsertImage","section":0,"block":at,"data_b64":PNG,"width":20000,"height":15000}),
    ]
}

#[test]
fn a_new_table_or_picture_is_drawn_as_it_reopens() {
    for file in [
        "hwpx/FormattingShowcase.hwpx",
        "hwpx/Skeleton.hwpx",
        "hwpxlib_corpus/reader_writer/SimpleTable.hwpx",
        "hwpxlib_corpus/reader_writer/SimplePicture.hwpx",
    ] {
        let bytes = corpus(file);
        assert_eq!(
            pages(&open(&bytes)),
            pages(&reopened(&open(&bytes))),
            "{file}: before any edit"
        );
        // Every position, the ones between a table and the paragraph that holds it too.
        for at in 0..doc(&open(&bytes)).sections[0].blocks.len() {
            for intent in inserts(at) {
                let mut s = open(&bytes);
                apply_intent_json(&mut s, &intent).expect("insert");
                assert!(
                    pages(&s) == pages(&reopened(&s)),
                    "{file}: {intent} is drawn differently once reopened"
                );
            }
        }
    }
}

/// A document whose only text sits in table cells: the new table takes that text's size.
#[test]
fn a_document_of_tables_lends_its_cell_text() {
    let mut s = open(&corpus("hwpx/FormattingShowcase.hwpx"));
    let n = doc(&s).sections[0].blocks.len();
    for i in (0..n).rev() {
        let text =
            matches!(&doc(&s).sections[0].blocks[i], Block::Paragraph(p) if !p.is_table_anchor);
        if text {
            apply_intent_json(
                &mut s,
                &json!({"intent":"DeleteBlock","section":0,"index":i}),
            )
            .expect("delete");
        }
    }
    let mut s = open(&export_bytes(&s).expect("save"));
    apply_intent_json(&mut s, &inserts(0)[0]).expect("insert");
    let Some(Block::Table(t)) = doc(&s).sections[0]
        .blocks
        .iter()
        .find(|b| matches!(b, Block::Table(t) if t.src_span.is_none()))
    else {
        panic!("the new table");
    };
    let Block::Paragraph(p) = &t.cells[0].blocks[0] else {
        panic!("a paragraph");
    };
    assert!(doc(&s).char_shapes[p.runs[0].char_shape].height > 0);
    assert!(pages(&s) == pages(&reopened(&s)));
}

/// New rows take the look of the row above them — on screen as in the file.
#[test]
fn a_new_row_looks_like_the_row_above() {
    let mut s = open(&corpus("hwpx/FormattingShowcase.hwpx"));
    apply_intent_json(
        &mut s,
        &json!({"intent":"TableInsertRows","section":0,"index":6,"at":1,"count":2,"cols":3}),
    )
    .expect("rows");
    let Block::Table(t) = &doc(&s).sections[0].blocks[6] else {
        panic!("a table");
    };
    let look = |row: usize| {
        let c = t
            .cells
            .iter()
            .find(|c| (c.row, c.col) == (row, 2))
            .expect("cell");
        let Block::Paragraph(p) = &c.blocks[0] else {
            panic!("a paragraph");
        };
        (
            c.borders,
            c.padding,
            c.header,
            p.para_shape,
            p.runs[0].char_shape,
        )
    };
    assert_eq!(look(0), look(1));
    assert_eq!(look(0), look(2));
    assert!(pages(&s) == pages(&reopened(&s)));
}

/// Between a table and the paragraph that holds it there is no room in the file: the block goes after both,
/// before the save as after it.
#[test]
fn a_block_put_between_a_table_and_its_holder_goes_after_them() {
    let mut s = open(&corpus("hwpx/FormattingShowcase.hwpx"));
    let holder = &doc(&s).sections[0].blocks[7];
    assert!(matches!(&doc(&s).sections[0].blocks[6], Block::Table(_)));
    assert!(matches!(holder, Block::Paragraph(p) if p.is_table_anchor));
    apply_intent_json(
        &mut s,
        &json!({"intent":"InsertParagraphAt","section":0,"index":7,"runs":[{"text":"끼운 글"}]}),
    )
    .expect("insert");
    for s in [&s, &reopened(&s)] {
        let Block::Paragraph(p) = &doc(s).sections[0].blocks[8] else {
            panic!("a paragraph");
        };
        assert!(matches!(&p.runs[0].content[0], Inline::Text(t) if t == "끼운 글"));
    }
}
