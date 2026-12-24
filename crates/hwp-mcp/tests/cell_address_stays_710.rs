//! #710 — an edit does not turn a cell's address into another cell's. A 1×1 table around one other table is a frame:
//! its address goes through to the table inside. Whether it is one used to be read from its text on every use, so
//! emptying the text beside the inner table made the next write land in that table.

use hwp_mcp::{apply_intent_json, export_bytes, open_bytes, Session};
use hwp_model::prelude::*;
use hwp_session::CellAddrDto;
use serde_json::{json, Value};

fn open(bytes: &[u8]) -> Session {
    let mut s = Session::default();
    open_bytes(&mut s, bytes, "t.hwpx").expect("open");
    s
}

fn doc(s: &Session) -> &SemanticDoc {
    s.doc.as_ref().expect("doc").doc()
}

fn corpus(name: &str) -> Vec<u8> {
    std::fs::read(format!("{}/../../{name}", env!("CARGO_MANIFEST_DIR"))).expect("sample")
}

fn run(s: &mut Session, intent: Value) {
    apply_intent_json(s, &intent).unwrap_or_else(|e| panic!("{intent}: {e}"));
}

fn read(s: &Session, path: &Value) -> String {
    let path: Vec<CellAddrDto> = serde_json::from_value(path.clone()).expect("path");
    let runs = hwp_session::block_runs_path(doc(s), 0, &path);
    runs.iter().map(|r| r.text.as_str()).collect()
}

fn write(s: &mut Session, path: &Value, text: &str) {
    let steps = path.as_array().expect("steps");
    let (first, leaf) = (&steps[0], steps.last().expect("a step"));
    run(
        s,
        json!({"intent":"SetTableCellRuns","section":0,"index":first["block"],"path":path,
            "row":leaf["row"],"col":leaf["col"],"runs":[{"text":text}]}),
    );
}

/// The addresses of the drawn cells, with their text.
fn boxes(s: &Session) -> Vec<(Value, String)> {
    let placed = hwp_session::place(doc(s), &[]);
    let pages = 0..placed.pages.len() as u32;
    pages
        .flat_map(|p| hwp_session::cell_boxes_placed(doc(s), &placed, p))
        .map(|b| (serde_json::to_value(&b.path).expect("path"), b.text))
        .collect()
}

const AT: usize = 1;

/// A document whose block 1 is a 1×1 table: `text` in its cell, then a table of `rows` rows.
fn boxed(text: &str, rows: usize, reopened: bool) -> (Session, Value, Value) {
    let mut s = open(&corpus("corpus/hwpx/FormattingShowcase.hwpx"));
    run(
        &mut s,
        json!({"intent":"InsertTableAt","section":0,"index":AT,"rows":[[{"text":text}]]}),
    );
    let cell = json!([{"block":AT,"row":0,"col":0}]);
    let inner: Vec<Value> = (0..rows)
        .map(|r| json!([{"text":format!("속{r}")},{"text":"표"}]))
        .collect();
    run(
        &mut s,
        json!({"intent":"InsertTableAt","section":0,"index":null,"path":cell,"rows":inner}),
    );
    if reopened {
        s = open(&export_bytes(&s).expect("save"));
    }
    let first = json!([{"block":AT,"row":0,"col":0},{"block":1,"row":0,"col":0}]);
    (s, cell, first)
}

#[test]
fn emptying_a_cell_with_a_table_in_it_keeps_its_address() {
    for reopened in [false, true] {
        let (mut s, cell, first) = boxed("안내", 3, reopened);
        assert_eq!(read(&s, &first), "속0");
        // A letter at a time, as Backspace does, and by replacing the word.
        for replace in [false, true] {
            if replace {
                run(
                    &mut s,
                    json!({"intent":"Replace","query":"안내","replacement":"","case_sensitive":true,"whole_word":false,"all":true}),
                );
            } else {
                write(&mut s, &cell, "안");
                write(&mut s, &cell, "");
            }
            assert_eq!(read(&s, &cell).trim(), "", "{reopened} {replace}");
            assert_eq!(read(&s, &first), "속0", "{reopened} {replace}");
            // Both the cell and the table in it are still drawn, where they were.
            let drawn = boxes(&s);
            for path in [&cell, &first] {
                assert!(drawn.iter().any(|(p, _)| p == path), "{path} {drawn:?}");
            }
            write(&mut s, &cell, "안내");
            assert_eq!(read(&s, &cell).trim(), "안내");
            assert_eq!(read(&s, &first), "속0", "{reopened} {replace}");
        }
        let saved = open(&export_bytes(&s).expect("save"));
        assert_eq!(read(&saved, &cell).trim(), "안내");
        assert_eq!(read(&saved, &first), "속0");
    }
}

#[test]
fn a_table_put_into_an_empty_cell_does_not_take_its_address() {
    let (mut s, cell, _) = boxed("", 3, false);
    write(&mut s, &cell, "앞");
    let nested = json!([{"block":AT,"row":0,"col":0},{"block":0,"row":0,"col":0}]);
    let at = |s: &Session, b: usize| {
        let mut p = nested.clone();
        p[1]["block"] = json!(b);
        read(s, &p)
    };
    assert_eq!(read(&s, &cell).trim(), "앞");
    assert!((0..3).any(|b| at(&s, b) == "속0"));
}

/// The other way round: a frame stays one when the table inside is cut down to one row.
#[test]
fn a_frame_stays_one_when_its_table_is_cut_to_one_row() {
    let (s, cell, _) = boxed("", 3, false);
    let mut s = open(&export_bytes(&s).expect("save"));
    assert_eq!(read(&s, &cell), "속0", "a frame");
    run(
        &mut s,
        json!({"intent":"TableDeleteRows","section":0,"index":AT,"at":1,"count":2}),
    );
    assert_eq!(read(&s, &cell), "속0");
    assert!(boxes(&s).contains(&(cell.clone(), "속0".into())));
    write(&mut s, &cell, "바꾼 글");
    let saved = open(&export_bytes(&s).expect("save"));
    let inside = serde_json::json!(boxes(&saved));
    assert!(inside.to_string().contains("바꾼 글") && !inside.to_string().contains("속0"));
}

/// Every cell of a sample file with text of its own and a table in it.
#[test]
fn emptying_and_writing_again_leaves_the_inner_tables_alone() {
    let mut seen = 0;
    for name in [
        "benchmarks/benchmark1.hwpx",
        "corpus/hwpxlib_corpus/error/20230818/test.hwpx",
    ] {
        let mut s = open(&corpus(name));
        let all = boxes(&s);
        // The cells of the tables in the cell at `path`: their text, in order. (Their block numbers move with the lines.)
        let inside = |all: &[(Value, String)], path: &Value| -> Vec<String> {
            let steps = path.as_array().expect("steps");
            let deeper = all.iter().filter(|(p, _)| {
                let p = p.as_array().expect("steps");
                p.len() > steps.len() && p[..steps.len()] == steps[..]
            });
            deeper.map(|(_, t)| t.clone()).collect()
        };
        for (path, text) in &all {
            let inner = inside(&all, path);
            if text.trim().is_empty() || inner.is_empty() {
                continue;
            }
            seen += 1;
            write(&mut s, path, "");
            write(&mut s, path, "다시 쓴 글");
            assert_eq!(read(&s, path), "다시 쓴 글", "{name} {path}");
            assert_eq!(inside(&boxes(&s), path), inner, "{name} {path}");
            for _ in 0..2 {
                assert!(s.doc.as_mut().expect("doc").undo());
            }
        }
    }
    assert!(seen > 3, "{seen}");
}
