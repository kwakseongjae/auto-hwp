//! #695 · #490 — a table, a picture and a paragraph's shape INSIDE a table cell: saved in place, drawn as it
//! reopens, and nothing else in the cell or the table touched.

use hwp_mcp::{apply_intent_json, apply_intents_json, export_bytes, open_bytes, Session};
use hwp_model::prelude::*;
use hwp_ops::{resolve_cell, CellStep};
use serde_json::{json, Value};

const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";
const PLAIN: &str = "hwpx/FormattingShowcase.hwpx";
/// A document with tables inside cells.
const NESTED: &str = "hwpxlib_corpus/error/20230818/test.hwpx";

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

fn save(s: &Session) -> Vec<u8> {
    export_bytes(s).expect("save")
}

fn section_xml(bytes: &[u8]) -> String {
    use std::io::Read;
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).expect("zip");
    let mut xml = String::new();
    zip.by_name("Contents/section0.xml")
        .expect("section")
        .read_to_string(&mut xml)
        .expect("utf-8");
    xml
}

fn corpus(name: &str) -> Vec<u8> {
    std::fs::read(format!(
        "{}/../../corpus/{name}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .expect("corpus file")
}

fn wire(path: &[CellStep]) -> Value {
    path.iter()
        .map(|s| json!({"block": s.block, "row": s.row, "col": s.col}))
        .collect()
}

/// Every cell of the document, tables inside cells included, with its number of blocks.
fn cells(doc: &SemanticDoc) -> Vec<(Vec<CellStep>, usize)> {
    fn walk(blocks: &[Block], at: &[CellStep], out: &mut Vec<(Vec<CellStep>, usize)>) {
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
                out.push((path.clone(), c.blocks.len()));
                walk(&c.blocks, &path, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(&doc.sections[0].blocks, &[], &mut out);
    out
}

/// A cell's blocks in one line each: what kind, and the text.
fn shape(s: &Session, path: &[CellStep]) -> Vec<String> {
    resolve_cell(doc(s), 0, path)
        .expect("cell")
        .blocks
        .iter()
        .map(|b| match b {
            Block::Table(t) => format!("table {}x{}", t.rows, t.cols),
            Block::Paragraph(p) => p
                .runs
                .iter()
                .flat_map(|r| &r.content)
                .map(|i| match i {
                    Inline::Text(t) => t.as_str(),
                    Inline::Image(_) => "<picture>",
                    _ => "<other>",
                })
                .collect(),
        })
        .collect()
}

fn table(path: &[CellStep], index: Option<usize>, inline: bool) -> Value {
    json!({"intent":"InsertTableAt","section":0,"index":index,"path":wire(path),"treat_as_char":inline,
        "rows":[[{"text":"가"},{"text":"나"}],[{"text":"다\n둘째"},{"text":"라","bold":true,"shade":"#DDEEFF"}]]})
}

fn picture(path: &[CellStep], index: Option<usize>) -> Value {
    json!({"intent":"InsertImage","section":0,"block":null,"index":index,"path":wire(path),
        "data_b64":PNG,"width":6000,"height":5000})
}

#[test]
fn a_table_or_picture_goes_into_a_cell_and_reopens_the_same() {
    for (file, step) in [(PLAIN, 1), (NESTED, 7)] {
        let bytes = corpus(file);
        let original = open(&bytes);
        let all = cells(doc(&original));
        assert!(all
            .iter()
            .any(|(p, _)| p.len() == if file == NESTED { 2 } else { 1 }));
        let deep = all.iter().filter(|(p, _)| p.len() > 1).take(3);
        for (path, n) in all.iter().step_by(step).chain(deep) {
            let before = shape(&original, path);
            for (intent, at, made) in [
                (table(path, Some(0), true), 0, vec!["table 2x2", ""]),
                (table(path, None, false), *n, vec!["table 2x2", ""]),
                (picture(path, Some(0)), 0, vec!["<picture>"]),
                (picture(path, None), *n, vec!["<picture>"]),
            ] {
                let mut s = open(&bytes);
                apply_intent_json(&mut s, &intent)
                    .unwrap_or_else(|e| panic!("{file}: {e}\n{intent}"));
                let mut want = before.clone();
                want.splice(at..at, made.iter().map(|m| m.to_string()));
                assert_eq!(shape(&s, path), want, "{file}: {intent}");
                let again = open(&save(&s));
                assert_eq!(shape(&again, path), want, "{file}: reopened, {intent}");
                assert!(
                    pages(&s) == pages(&again),
                    "{file}: drawn differently once reopened, {intent}"
                );
            }
        }
    }
}

/// A block put right after a table that was just inserted lands after the paragraph holding that table — in
/// every place of every cell, the way the file has it once reopened. (Cells of one depth do not move each
/// other, so they are edited together and saved once.)
#[test]
fn a_block_right_after_a_new_table_lands_where_it_reopens() {
    for (file, places) in [(PLAIN, 10), (NESTED, 700)] {
        let bytes = corpus(file);
        let all = cells(doc(&open(&bytes)));
        let depth = all.iter().map(|(path, _)| path.len()).max().unwrap();
        let blocks = all.iter().map(|(_, n)| *n).max().unwrap();
        let mut tried = 0;
        for (depth, at) in (1..=depth).flat_map(|d| (0..=blocks).map(move |at| (d, at))) {
            for second in ["table", "picture"] {
                let mut s = open(&bytes);
                let paths: Vec<_> = all
                    .iter()
                    .filter(|(p, n)| p.len() == depth && at <= *n)
                    .map(|(p, _)| p)
                    .collect();
                if paths.is_empty() {
                    continue;
                }
                let shapes = |s: &Session| paths.iter().map(|p| shape(s, p)).collect::<Vec<_>>();
                let before = shapes(&s);
                let first: Vec<_> = paths.iter().map(|p| table(p, Some(at), true)).collect();
                apply_intents_json(&mut s, &first).expect("the first tables");
                let one = shapes(&s);
                // One put before the holder of a table of the file has moved past it.
                let places: Vec<usize> = before
                    .iter()
                    .zip(&one)
                    .map(|(before, one)| {
                        (at..=before.len())
                            .find(|&i| {
                                let mut with = before.clone();
                                with.splice(i..i, ["table 2x2".into(), String::new()]);
                                with == *one
                            })
                            .expect("the first table is in its place")
                    })
                    .collect();
                let next = |p: &[CellStep], at| match second {
                    "table" => table(p, Some(at + 1), true),
                    _ => picture(p, Some(at + 1)),
                };
                let made: &[&str] = match second {
                    "table" => &["table 2x2", ""],
                    _ => &["<picture>"],
                };
                let intents: Vec<_> = paths
                    .iter()
                    .zip(&places)
                    .map(|(p, at)| next(p, *at))
                    .collect();
                apply_intents_json(&mut s, &intents).expect("the blocks right after them");
                let mut wanted = one;
                for (want, at) in wanted.iter_mut().zip(&places) {
                    want.splice(at + 2..at + 2, made.iter().map(|m| m.to_string()));
                }
                let again = open(&save(&s));
                for (what, s) in [("edited", &s), ("reopened", &again)] {
                    for (path, want) in paths.iter().zip(&wanted) {
                        assert_eq!(
                            shape(s, path),
                            *want,
                            "{file}: {what}, {path:?} at {at}, {second}"
                        );
                    }
                }
                tried += wanted.len();
            }
        }
        assert!(tried > places, "{file}: {tried}");
    }
}

/// The new table is as wide as the cell's inside, and what was in the cell keeps its bytes.
#[test]
fn the_new_table_fits_the_cell_and_the_cell_keeps_its_own() {
    let bytes = corpus(PLAIN);
    let mut s = open(&bytes);
    let path = [CellStep {
        block: 6,
        row: 1,
        col: 2,
    }];
    let old = section_xml(&bytes);
    let own: Vec<String> = resolve_cell(doc(&s), 0, &path)
        .expect("cell")
        .blocks
        .iter()
        .filter_map(|b| match b {
            Block::Paragraph(p) => p.cell_source.as_ref(),
            Block::Table(_) => None,
        })
        .map(|src| old[src.span.0..src.span.1].to_string())
        .collect();
    assert!(!own.is_empty());
    apply_intent_json(&mut s, &table(&path, None, true)).expect("insert");
    let Block::Table(outer) = &doc(&s).sections[0].blocks[6] else {
        panic!("a table");
    };
    let host = resolve_cell(doc(&s), 0, &path).expect("cell");
    let new = host
        .blocks
        .iter()
        .find_map(|b| match b {
            Block::Table(t) => Some(t),
            Block::Paragraph(_) => None,
        })
        .expect("the new table");
    let pad = host.padding.or(outer.padding).expect("margins");
    assert_eq!(
        new.col_widths.iter().sum::<i32>(),
        outer.col_widths[2] - pad[0] - pad[1]
    );
    let xml = section_xml(&save(&s));
    for p in own {
        let text = p.split("<hp:linesegarray").next().expect("text");
        assert!(xml.contains(text), "{text}");
    }
}

#[test]
fn the_new_table_is_edited_and_deleted_like_any_other() {
    for file in [PLAIN, NESTED] {
        let bytes = corpus(file);
        let mut s = open(&bytes);
        let (path, _) = cells(doc(&s)).pop().expect("a cell");
        let before = shape(&s, &path);
        let saved = save(&s);
        apply_intent_json(&mut s, &table(&path, Some(0), true)).expect("insert");
        let mut inner = path.clone();
        inner.push(CellStep {
            block: 0,
            row: 1,
            col: 0,
        });
        let first = inner[0].clone();
        apply_intent_json(
            &mut s,
            &json!({"intent":"SetTableCellRuns","section":0,"index":first.block,"row":first.row,"col":first.col,
                "path":wire(&inner),"runs":[{"text":"고친 글"}]}),
        )
        .expect("edit inside");
        let again = open(&save(&s));
        assert_eq!(shape(&again, &inner), ["고친 글"], "{file}");
        assert!(pages(&s) == pages(&again), "{file}");

        apply_intent_json(
            &mut s,
            &json!({"intent":"DeleteNestedBlock","section":0,"path":wire(&path),"index":0}),
        )
        .expect("delete");
        assert_eq!(shape(&s, &path), before, "{file}: no line left behind");
        assert_eq!(shape(&open(&save(&s)), &path), before, "{file}");

        for _ in 0..3 {
            assert!(s.doc.as_mut().expect("doc").undo());
        }
        assert!(save(&s) == saved, "{file}: undone");
    }
}

#[test]
fn a_cell_paragraph_takes_its_own_line_spacing() {
    for file in [PLAIN, NESTED] {
        let bytes = corpus(file);
        for (path, n) in cells(doc(&open(&bytes))).iter().step_by(5) {
            let mut s = open(&bytes);
            let own = |s: &Session, k: usize| match &resolve_cell(doc(s), 0, path)
                .expect("cell")
                .blocks[k]
            {
                Block::Paragraph(p) => Some(doc(s).para_shapes[p.para_shape].clone()),
                Block::Table(_) => None,
            };
            let Some(k) = (0..*n).rev().find(|&k| own(&s, k).is_some()) else {
                continue;
            };
            let others: Vec<_> = (0..*n).filter(|&o| o != k).map(|o| own(&s, o)).collect();
            let mut want = own(&s, k).expect("a paragraph");
            let text = shape(&s, path);
            apply_intent_json(
                &mut s,
                &json!({"intent":"SetParagraphShape","section":0,"block":path[0].block,"path":wire(path),"para":k,
                    "line_spacing_pct":230,"align":"right"}),
            )
            .unwrap_or_else(|e| panic!("{file} {path:?}: {e}"));
            want.line_spacing_type = LineSpacingType::Percent;
            want.line_spacing_value = 230;
            want.align = HorizontalAlign::Right;
            let again = open(&save(&s));
            for s in [&s, &again] {
                assert_eq!(own(s, k).as_ref(), Some(&want), "{file} {path:?}");
                assert_eq!(shape(s, path), text, "{file} {path:?}");
                let rest: Vec<_> = (0..*n).filter(|&o| o != k).map(|o| own(s, o)).collect();
                assert_eq!(rest, others, "{file} {path:?}: its neighbours");
            }
            assert!(pages(&s) == pages(&again), "{file} {path:?}");
        }
    }
}

#[test]
fn what_cannot_be_done_is_refused_by_name() {
    let bytes = corpus(NESTED);
    let mut s = open(&bytes);
    let (path, table_at) = cells(doc(&s))
        .into_iter()
        .find_map(|(p, _)| {
            let blocks = &resolve_cell(doc(&s), 0, &p)?.blocks;
            let at = blocks.iter().position(|b| matches!(b, Block::Table(_)))?;
            Some((p, at))
        })
        .expect("a table in a cell");
    let at = json!({"intent":"SetParagraphShape","section":0,"block":0,"align":"center"});
    let with = |more: Value| {
        let mut v = at.clone();
        v.as_object_mut()
            .expect("object")
            .extend(more.as_object().expect("object").clone());
        v
    };
    let nowhere = json!([{"block":path[0].block,"row":99,"col":0}]);
    for (intent, why) in [
        (with(json!({"path":wire(&path)})), "invalid intent:"),
        (with(json!({"para":0})), "invalid intent:"),
        (
            with(json!({"path":wire(&path),"para":table_at})),
            "invalid target:",
        ),
        (with(json!({"path":wire(&path),"para":999})), "out of range"),
        (with(json!({"path":nowhere,"para":0})), "out of range"),
        (table(&path, Some(999), true), "out of range"),
        (picture(&path, Some(999)), "out of range"),
        (
            json!({"intent":"InsertImage","section":0,"block":0,"index":0,"data_b64":PNG,"width":1,"height":1}),
            "invalid intent:",
        ),
        (
            json!({"intent":"InsertTableAt","section":0,"index":null,"path":nowhere,"rows":[[{}]]}),
            "out of range",
        ),
        // A lost cell address is not the body.
        (table(&[], Some(0), true), "InsertTableAt.path is empty"),
        (table(&[], None, true), "InsertTableAt.path is empty"),
        (picture(&[], Some(0)), "InsertImage.path is empty"),
        (with(json!({"path":[],"para":0})), "invalid intent:"),
    ] {
        let e = apply_intent_json(&mut s, &intent).err().expect("refused");
        assert!(e.contains(why), "{intent}: {e}");
    }
    assert!(save(&s) == save(&open(&bytes)), "nothing changed");
}
