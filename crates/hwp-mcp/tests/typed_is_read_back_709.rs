//! #709 — what is typed into a cell is what the cell reads, whatever the cell holds beside its text: the caret counts
//! lines by the read, so one line more there sends the next letter to another line ("가나다" came out as 다 · 나 · 가).

use hwp_mcp::{apply_intent_json, export_bytes, open_bytes, Session};
use hwp_model::prelude::*;
use hwp_ops::{resolve_cell, CellStep};
use hwp_session::CellAddrDto;
use serde_json::{json, Value};

const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";

fn open(bytes: &[u8]) -> Session {
    let mut s = Session::default();
    open_bytes(&mut s, bytes, "t").expect("open");
    s
}

fn doc(s: &Session) -> &SemanticDoc {
    s.doc.as_ref().expect("doc").doc()
}

fn corpus(name: &str) -> Vec<u8> {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../corpus");
    std::fs::read(format!("{root}/{name}")).expect("corpus file")
}

fn wire(path: &[CellStep]) -> Value {
    path.iter()
        .map(|s| json!({"block": s.block, "row": s.row, "col": s.col}))
        .collect()
}

fn addr(path: &[CellStep]) -> Vec<CellAddrDto> {
    serde_json::from_value(wire(path)).expect("path")
}

fn cell<'a>(s: &'a Session, path: &[CellStep]) -> &'a Cell {
    resolve_cell(doc(s), 0, path).expect("cell")
}

/// Every cell, tables inside cells included.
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
                walk(&c.blocks, &path, out);
                out.push(path);
            }
        }
    }
    let mut out = Vec::new();
    walk(&doc.sections[0].blocks, &[], &mut out);
    out
}

/// The cell's lines as an editor reads them.
fn read(s: &Session, path: &[CellStep]) -> Vec<String> {
    let runs = hwp_session::block_runs_path(doc(s), 0, &addr(path));
    let text: String = runs.iter().map(|r| r.text.as_str()).collect();
    text.split('\n').map(String::from).collect()
}

fn write(s: &mut Session, path: &[CellStep], lines: &[String]) -> std::result::Result<(), String> {
    let leaf = path.last().expect("a step");
    let intent = json!({"intent":"SetTableCellRuns","section":0,"index":path[0].block,"path":wire(path),
        "row":leaf.row,"col":leaf.col,"runs":[{"text":lines.join("\n")}]});
    apply_intent_json(s, &intent).map(drop)
}

/// Type "가나다" at the end of line `para`, a letter at a time, the way the caret does: read the lines, put the
/// letter in at the caret, write them all. The number of letters taken; a refusal ends it.
fn type_at(s: &mut Session, path: &[CellStep], para: usize, at: &str) -> usize {
    let mut lines = read(s, path);
    for (n, letter) in ["가", "나", "다"].into_iter().enumerate() {
        lines[para].push_str(letter);
        if write(s, path, &lines).is_err() {
            assert_eq!(n, 0, "{at}: refused after {n} letters");
            return 0;
        }
        assert_eq!(read(s, path), lines, "{at}, letter {n}");
    }
    3
}

/// Every reader of the cell counts the same lines, and each line is where the block numbers say.
fn check_numbers(s: &Session, path: &[CellStep], at: &str) {
    let (d, lines) = (doc(s), read(s, path));
    let blocks = &cell(s, path).blocks;
    let fonts = hwp_session::own_render_fonts();
    let placed = hwp_session::place(d, &[]);
    let own = serde_json::to_value(addr(path)).expect("path");
    let mut seen = false;
    for b in
        (0..placed.pages.len() as u32).flat_map(|p| hwp_session::cell_boxes_placed(d, &placed, p))
    {
        if serde_json::to_value(&b.path).expect("path") != own {
            continue;
        }
        seen = true;
        // A click anywhere in the cell — on the picture too — is on one of these lines.
        for step in 0..20 {
            let y = b.y + b.h * (f64::from(step) + 0.5) / 20.0;
            let hit =
                hwp_session::cell_text_hit_placed(d, &placed, fonts.as_ref(), 0, b.x + 8.0, y);
            if let Some(hit) = hit.filter(|h| h.path.is_none()) {
                let line = lines.get(hit.para);
                let len = line.map(|l| l.chars().count());
                assert_eq!(
                    len,
                    Some(hit.para_len),
                    "{at}: a click at line {}",
                    hit.para
                );
            }
        }
        assert_eq!(b.text, lines.join("\n"), "{at}");
        assert_eq!(b.paragraph_blocks.len(), lines.len(), "{at}");
        for (line, block) in lines.iter().zip(&b.paragraph_blocks) {
            let Block::Paragraph(p) = &blocks[*block] else {
                panic!("{at}: line {line:?} is a table")
            };
            let text = p.runs.iter().flat_map(|r| &r.content);
            let text: String = text
                .filter_map(|i| match i {
                    Inline::Text(t) => Some(t.as_str()),
                    _ => None,
                })
                .collect();
            assert!(
                text.split('\n').any(|l| l == line),
                "{at}: {line:?} {text:?}"
            );
        }
        let mut paras = b.paragraph_blocks.clone();
        paras.dedup();
        let style = hwp_session::block_style_path(d, 0, &addr(path));
        assert_eq!(style.paragraphs.len(), paras.len(), "{at}");
    }
    assert!(seen, "{at}: not drawn");
    // The caret goes right within a line and down from line to line, and a click on it comes back to it.
    let caret = |para, offset| {
        hwp_session::cell_caret_rect_path_placed(
            d,
            &placed,
            fonts.as_ref(),
            0,
            &addr(path),
            para,
            offset,
        )
        .unwrap_or_else(|| panic!("{at}: no caret at {para}:{offset}"))
    };
    for (para, line) in lines.iter().enumerate() {
        let n = line.chars().count();
        let (from, to) = (caret(para, 0), caret(para, n));
        assert!(n == 0 || to.x > from.x, "{at}: line {para}");
        assert!(
            para == 0 || from.top >= caret(para - 1, 0).top,
            "{at}: line {para}"
        );
        if n == 0 {
            continue; // a blank line beside a table may share its height with the next one
        }
        let hit = hwp_session::cell_text_hit_placed(
            d,
            &placed,
            fonts.as_ref(),
            to.page,
            to.x,
            to.top + to.height / 2.0,
        )
        .expect("a hit");
        assert_eq!((hit.para, hit.offset), (para, n), "{at}");
    }
}

fn saved(s: &Session) -> Session {
    open(&export_bytes(s).expect("save"))
}

/// The lines with letters on them.
fn letters(lines: Vec<String>) -> Vec<String> {
    lines.into_iter().filter(|l| !l.trim().is_empty()).collect()
}

fn check_saved(s: &Session, path: &[CellStep], at: &str) {
    let again = saved(s);
    assert_eq!(letters(read(&again, path)), letters(read(s, path)), "{at}");
    let svg = |s: &Session| hwp_session::render_svg(doc(s));
    assert!(svg(&again) == svg(s), "{at}: drawn otherwise reopened");
}

#[test]
fn typing_beside_a_table_or_a_picture_in_a_cell_reads_as_typed() {
    let bytes = corpus("hwpx/FormattingShowcase.hwpx");
    let path = cells(doc(&open(&bytes))).remove(0);
    let table = |index, inline| {
        json!({"intent":"InsertTableAt","section":0,"index":index,"path":wire(&path),"treat_as_char":inline,
            "rows":[[{"text":"속"},{"text":"표"}]]})
    };
    let picture = |index| {
        json!({"intent":"InsertImage","section":0,"block":null,"index":index,"path":wire(&path),
            "data_b64":PNG,"width":6000,"height":5000})
    };
    let first = Some(0);
    let objects = [
        ("a table first", vec![table(first, true)]),
        ("a table last", vec![table(None, true)]),
        ("a floating table last", vec![table(None, false)]),
        ("a picture first", vec![picture(first)]),
        ("a picture last", vec![picture(None)]),
        ("two tables", vec![table(first, true), table(None, true)]),
        (
            "a table and a picture",
            vec![table(first, true), picture(None)],
        ),
        (
            "a picture and a table",
            vec![picture(first), table(None, true)],
        ),
    ];
    let texts = ["", "안내", "안내\n둘째", "\n안내\n"];
    for (what, intents) in &objects {
        for text in texts {
            for reopened in [false, true] {
                let at = format!("{what} beside {text:?}, reopened: {reopened}");
                let mut s = open(&bytes);
                let lines: Vec<String> = text.split('\n').map(String::from).collect();
                write(&mut s, &path, &lines).expect("text");
                for i in intents {
                    apply_intent_json(&mut s, i).unwrap_or_else(|e| panic!("{at}: {e}"));
                }
                let start = if reopened {
                    export_bytes(&s).expect("save")
                } else {
                    Vec::new()
                };
                let fresh = |s: &mut Session| {
                    if reopened {
                        *s = open(&start);
                    } else {
                        while read(s, &path).iter().any(|l| l.contains(['가', '새'])) {
                            assert!(s.doc.as_mut().expect("doc").undo());
                        }
                    }
                };
                fresh(&mut s);
                check_numbers(&s, &path, &at);
                for para in 0..read(&s, &path).len() {
                    fresh(&mut s);
                    let at = format!("{at}, line {para}");
                    assert_eq!(type_at(&mut s, &path, para, &at), 3, "{at}");
                    check_numbers(&s, &path, &at);
                    check_saved(&s, &path, &at);
                    // Typed out again: the line is still there to type into.
                    let mut lines = read(&s, &path);
                    lines[para].clear();
                    write(&mut s, &path, &lines).expect("clear");
                    assert_eq!(read(&s, &path), lines, "{at}, cleared");
                    type_at(&mut s, &path, para, &format!("{at}, cleared"));
                }
                // The first letter takes the place of all the text (a prompt), then an Enter.
                fresh(&mut s);
                write(&mut s, &path, &["새".into()]).expect("write");
                assert_eq!(read(&s, &path), ["새"], "{at}");
                type_at(&mut s, &path, 0, &at);
                write(&mut s, &path, &["새가나다".into(), String::new()]).expect("enter");
                assert_eq!(read(&s, &path), ["새가나다", ""], "{at}");
                type_at(&mut s, &path, 1, &at);
                check_numbers(&s, &path, &at);
                check_saved(&s, &path, &at);
            }
        }
    }
}

#[test]
fn every_cell_of_the_samples_that_holds_an_object_reads_as_written() {
    let (mut cells_seen, mut typed, mut refused) = (0, 0, 0);
    for name in [
        "hwpx/form-01.hwpx",
        "hwpx/footnote-01.hwpx",
        "hwpxlib_corpus/error/20230818/test.hwpx",
        "hwpxlib_corpus/error/20241104/mot.hwpx",
        "hwpxlib_corpus/error/20251107/test.hwpx",
        "../benchmarks/benchmark1.hwpx",
    ] {
        let mut s = open(&corpus(name));
        for path in cells(doc(&s)) {
            let holds = cell(&s, &path).blocks.iter().any(|b| match b {
                Block::Table(_) => true,
                Block::Paragraph(p) => {
                    let mut inlines = p.runs.iter().flat_map(|r| &r.content);
                    inlines.any(|i| !matches!(i, Inline::Text(_)))
                        || p.cell_source
                            .as_ref()
                            .is_some_and(|c| !c.elements.is_empty())
                }
            });
            if !holds {
                continue;
            }
            cells_seen += 1;
            let undo = |s: &mut Session, n: usize| {
                for _ in 0..n {
                    assert!(s.doc.as_mut().expect("doc").undo());
                }
            };
            for para in 0..read(&s, &path).len() {
                let n = type_at(&mut s, &path, para, &format!("{name} {path:?} line {para}"));
                undo(&mut s, n);
                if n == 0 {
                    refused += 1;
                } else {
                    typed += 1;
                }
            }
            let mut written = 0;
            for lines in [vec!["새"], vec!["새", "", "줄"], vec!["줄", "새"]] {
                let lines: Vec<String> = lines.into_iter().map(String::from).collect();
                if write(&mut s, &path, &lines).is_ok() {
                    assert_eq!(read(&s, &path), lines, "{name} {path:?}");
                    written += 1;
                }
            }
            undo(&mut s, written);
        }
    }
    eprintln!("{cells_seen} cells, {typed} lines typed into, {refused} refused");
    assert!(cells_seen > 20 && typed > 80, "{cells_seen} {typed}");
}
