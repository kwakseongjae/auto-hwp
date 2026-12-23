//! #692 — find and replace reach the text of table cells: every cell, merged ones, nested tables, the inner
//! table of a 1×1 frame. A match says which cell and line holds it, in the addresses every other cell
//! command takes; a replacement keeps the formats and the elements around it.

use hwp_hwpx::package::Package;
use hwp_mcp::{apply_intent_json, export_bytes, open_bytes, outcome_to_json, Session};
use hwp_model::prelude::*;
use hwp_ops::CellStep;
use serde_json::{json, Value};
use std::io::{Cursor, Write};

const SKELETON: &[u8] = include_bytes!("../../../corpus/hwpx/Skeleton.hwpx");

fn section0(bytes: &[u8]) -> String {
    let pkg = Package::open(bytes).expect("open package");
    String::from_utf8(pkg.read_part("Contents/section0.xml").expect("section0")).expect("utf8")
}

fn document(body: &str) -> Vec<u8> {
    let base = section0(SKELETON);
    let at = base.rfind("</hs:sec>").expect("section end");
    let xml = format!("{}{body}{}", &base[..at], &base[at..]);
    let mut zin = zip::ZipArchive::new(Cursor::new(SKELETON.to_vec())).expect("zip");
    let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for i in 0..zin.len() {
        let raw = zin.by_index_raw(i).expect("entry");
        if raw.name() == "Contents/section0.xml" {
            drop(raw);
            out.start_file(
                "Contents/section0.xml",
                zip::write::SimpleFileOptions::default(),
            )
            .expect("start");
            out.write_all(xml.as_bytes()).expect("write");
        } else {
            out.raw_copy_file(raw).expect("copy");
        }
    }
    out.finish().expect("finish").into_inner()
}

fn para(runs: &str) -> String {
    format!(
        r#"<hp:p id="1" paraPrIDRef="0" styleIDRef="0" pageBreak="0" columnBreak="0" merged="0">{runs}</hp:p>"#
    )
}

fn run(shape: u32, t: &str) -> String {
    format!(r#"<hp:run charPrIDRef="{shape}"><hp:t>{t}</hp:t></hp:run>"#)
}

fn text(t: &str) -> String {
    para(&run(0, t))
}

/// `(row, col, row_span, col_span, body)` cells → a table hosted by its own paragraph.
fn table(rows: usize, cols: usize, cells: &[(usize, usize, usize, usize, String)]) -> String {
    let mut trs = String::new();
    for r in 0..rows {
        trs.push_str("<hp:tr>");
        for (_, c, rs, cs, body) in cells.iter().filter(|x| x.0 == r) {
            trs.push_str(&format!(
                r#"<hp:tc borderFillIDRef="1"><hp:subList>{body}</hp:subList><hp:cellAddr colAddr="{c}" rowAddr="{r}"/><hp:cellSpan colSpan="{cs}" rowSpan="{rs}"/><hp:cellSz width="{}" height="{}"/></hp:tc>"#,
                12000 * cs,
                2000 * rs
            ));
        }
        trs.push_str("</hp:tr>");
    }
    para(&format!(
        r#"<hp:run charPrIDRef="0"><hp:tbl id="9" rowCnt="{rows}" colCnt="{cols}" borderFillIDRef="1" noAdjust="0"><hp:sz width="{}" height="{}"/><hp:pos treatAsChar="1"/><hp:outMargin left="0" right="0" top="0" bottom="0"/><hp:inMargin left="510" right="510" top="141" bottom="141"/>{trs}</hp:tbl><hp:t></hp:t></hp:run>"#,
        12000 * cols,
        2000 * rows
    ))
}

fn open(bytes: &[u8]) -> Session {
    let mut s = Session::default();
    open_bytes(&mut s, bytes, "t.hwpx").expect("open");
    s
}

fn doc(s: &Session) -> &SemanticDoc {
    s.doc.as_ref().expect("doc").doc()
}

fn call(s: &mut Session, intent: Value) -> Value {
    outcome_to_json(&apply_intent_json(s, &intent).unwrap_or_else(|e| panic!("{intent}: {e}")))
}

fn find(s: &mut Session, query: &str) -> Vec<Value> {
    call(
        s,
        json!({"intent":"Find","query":query,"case_sensitive":true,"whole_word":false}),
    )["matches"]
        .as_array()
        .expect("matches")
        .clone()
}

fn replace(s: &mut Session, query: &str, with: &str, all: bool) -> Value {
    call(
        s,
        json!({"intent":"Replace","query":query,"replacement":with,"case_sensitive":true,"whole_word":false,"all":all}),
    )
}

/// The characters the match addresses, read the way an editor reads a cell: `blockRunsPath`, split at "\n".
fn text_at(s: &Session, m: &Value) -> String {
    let path: Vec<CellStep> = serde_json::from_value(m["path"].clone()).expect("path");
    let addrs: Vec<_> = path
        .iter()
        .map(|p| hwp_session::CellAddrDto {
            block: p.block,
            row: p.row,
            col: p.col,
        })
        .collect();
    let cell: String = hwp_session::block_runs_path(doc(s), 0, &addrs)
        .iter()
        .map(|r| r.text.as_str())
        .collect();
    let line = cell
        .split('\n')
        .nth(m["para"].as_u64().expect("para") as usize)
        .expect("line");
    line.chars()
        .skip(m["start"].as_u64().unwrap() as usize)
        .take(m["len"].as_u64().unwrap() as usize)
        .collect()
}

/// A body paragraph, a 3×2 table with a merged cell and a nested table, and a 1×1 frame around a table.
fn sample() -> Vec<u8> {
    let nested = table(
        1,
        2,
        &[
            (0, 0, 1, 1, text("안쪽 찾기")),
            (0, 1, 1, 1, text("찾기 둘 찾기")),
        ],
    );
    let framed = table(
        2,
        1,
        &[(0, 0, 1, 1, text("틀 찾기")), (1, 0, 1, 1, text("틀 아래"))],
    );
    let grid = table(
        3,
        2,
        &[
            (0, 0, 2, 1, text("병합 찾기")),
            (
                0,
                1,
                1,
                1,
                text("첫 줄<hp:lineBreak/>둘째 찾기") + &text("셋째 찾기"),
            ),
            (1, 1, 1, 1, text("앞") + &nested + &text("뒤 찾기")),
            (2, 0, 1, 2, text("없음")),
        ],
    );
    document(
        &(text("본문 찾기") + &grid + &table(1, 1, &[(0, 0, 1, 1, framed)]) + &text("끝 찾기")),
    )
}

#[test]
fn every_cell_is_searched_and_every_match_points_at_its_text() {
    let mut s = open(&sample());
    let found = find(&mut s, "찾기");
    let at: Vec<(u64, usize, u64, u64)> = found
        .iter()
        .map(|m| {
            (
                m["block"].as_u64().unwrap(),
                m["path"].as_array().map_or(0, Vec::len),
                m["para"].as_u64().unwrap_or(0),
                m["start"].as_u64().unwrap(),
            )
        })
        .collect();
    let (body, grid, frame, end) = (at[0].0, at[1].0, at[8].0, at[9].0);
    assert!(body < grid && grid < frame && frame < end);
    assert_eq!(
        at,
        vec![
            (body, 0, 0, 3),
            (grid, 1, 0, 3), // the merged cell, once
            (grid, 1, 1, 3), // after a forced line break
            (grid, 1, 2, 3), // the next paragraph
            (grid, 2, 0, 3), // the nested table …
            (grid, 2, 0, 0),
            (grid, 2, 0, 5),
            (grid, 1, 2, 2), // … then the text after it (its host paragraph is a line too)
            (frame, 1, 0, 2),
            (end, 0, 0, 2),
        ]
    );
    for m in found.iter().filter(|m| m.get("path").is_some()) {
        assert_eq!(text_at(&s, m), "찾기", "{m}");
        assert_eq!(m["node"], 0);
        assert_eq!(m["path"][0]["block"], m["block"]);
        // The address an editor highlights with.
        let first = &m["path"][0];
        let caret = call(
            &mut s,
            json!({"intent":"CaretRectCell","section":0,"block":first["block"],"row":first["row"],"col":first["col"],"para":m["para"],"offset":m["start"],"path":m["path"]}),
        );
        assert!(caret["caret"].is_object(), "no caret for {m}");
    }
    // A body match looks as it always did.
    assert_eq!(
        found[0].as_object().unwrap().keys().collect::<Vec<_>>(),
        ["block", "len", "node", "section", "start"]
    );
}

#[test]
fn replace_all_reaches_every_cell_as_one_undo_step() {
    let mut s = open(&sample());
    let before = doc(&s).plain_text();
    // A replacement with a line break in it renumbers the cell's lines — every match must still land.
    let out = replace(&mut s, "찾기", "바\n꿈", true);
    assert_eq!(out["replaced"], 10);
    assert!(out.get("skipped").is_none());
    assert!(find(&mut s, "찾기").is_empty());
    assert_eq!(doc(&s).plain_text(), before.replace("찾기", "바\n꿈"));
    let saved = export_bytes(&s).expect("save");
    let again = open(&saved);
    assert_eq!(doc(&s).plain_text(), doc(&again).plain_text());
    assert_eq!(
        hwp_session::render_svg(doc(&s)),
        hwp_session::render_svg(doc(&again))
    );
    call(&mut s, json!({"intent":"Undo"}));
    assert_eq!(doc(&s).plain_text(), before);
}

#[test]
fn a_replacement_keeps_the_formats_and_elements_around_it() {
    let link = |body: &str| {
        format!(
            r#"<hp:run charPrIDRef="0"><hp:ctrl><hp:fieldBegin id="5" type="HYPERLINK" name="" editable="1" dirty="0" zorder="-1" fieldid="5"/></hp:ctrl></hp:run>{body}<hp:run charPrIDRef="0"><hp:ctrl><hp:fieldEnd beginIDRef="5" fieldid="5"/></hp:ctrl></hp:run>"#
        )
    };
    let compose = r#"<hp:compose circleType="CHAR" charSz="-3" composeType="OVERLAP" charPrCnt="0" composeText="1"/>"#;
    let body = para(
        &(run(1, "가 ")
            + &format!(r#"<hp:run charPrIDRef="2">{compose}<hp:t>옛</hp:t></hp:run>"#)
            + &run(3, "말 ")
            + &link(&run(4, "옛말"))
            + &run(5, " 끝")),
    );
    let bytes = document(&table(1, 1, &[(0, 0, 1, 1, body)]));
    let mut s = open(&bytes);
    let looks = |s: &Session| -> Vec<(String, usize)> {
        let Block::Table(t) = doc(s).sections[0]
            .blocks
            .iter()
            .find(|b| matches!(b, Block::Table(_)))
            .expect("table")
        else {
            unreachable!()
        };
        let mut out: Vec<(String, usize)> = Vec::new();
        for b in &t.cells[0].blocks {
            let Block::Paragraph(p) = b else { continue };
            for r in &p.runs {
                for i in &r.content {
                    if let Inline::Text(t) = i {
                        if !t.is_empty() {
                            out.push((t.clone(), r.char_shape));
                        }
                    }
                }
            }
        }
        out
    };
    let old = looks(&s);
    let shape = |t: &str| old.iter().find(|(x, _)| x == t).expect(t).1;
    let out = replace(&mut s, "옛말", "새말씀", true);
    assert_eq!(out["replaced"], 2);
    let want = vec![
        ("가 ".to_string(), shape("가 ")),
        ("새말씀".into(), shape("옛")), // the first replaced character's format
        (" ".into(), shape("말 ")),
        ("새말씀".into(), shape("옛말")),
        (" 끝".into(), shape(" 끝")),
    ];
    assert_eq!(looks(&s), want);
    let saved = export_bytes(&s).expect("save");
    let xml = section0(&saved);
    for part in [
        compose,
        r#"type="HYPERLINK""#,
        r#"<hp:fieldEnd beginIDRef="5" fieldid="5"/>"#,
    ] {
        assert_eq!(xml.matches(part).count(), 1, "{part}: {xml}");
    }
    // The link still wraps its word.
    let (a, b) = (
        xml.find("fieldBegin").unwrap(),
        xml.find("<hp:fieldEnd").unwrap(),
    );
    assert!(xml[a..b].contains("새말씀"), "{xml}");
    let reopened: Vec<String> = looks(&open(&saved)).into_iter().map(|(t, _)| t).collect();
    assert_eq!(
        reopened,
        want.into_iter().map(|(t, _)| t).collect::<Vec<_>>()
    );
}

/// Something visible between the letters: found, left alone, counted.
#[test]
fn a_match_around_a_visible_element_is_found_and_skipped() {
    let compose = r#"<hp:compose circleType="CHAR" charSz="-3" composeType="OVERLAP" charPrCnt="0" composeText="1"/>"#;
    let split = para(&format!(
        r#"<hp:run charPrIDRef="0"><hp:t>찾</hp:t>{compose}<hp:t>기</hp:t></hp:run>"#
    ));
    let bytes = document(&table(
        1,
        2,
        &[(0, 0, 1, 1, split), (0, 1, 1, 1, text("찾기"))],
    ));
    let mut s = open(&bytes);
    assert_eq!(find(&mut s, "찾기").len(), 2);
    // "The first" is the first that can be replaced.
    let out = replace(&mut s, "찾기", "바꿈", false);
    assert_eq!((&out["replaced"], &out["skipped"]), (&json!(1), &json!(1)));
    let out = replace(&mut s, "찾기", "바꿈", true);
    assert_eq!((&out["replaced"], &out["skipped"]), (&json!(0), &json!(1)));
    let xml = section0(&export_bytes(&s).expect("save"));
    assert!(
        xml.contains(&format!("찾</hp:t>{compose}<hp:t>기")),
        "{xml}"
    );
    assert!(xml.contains("바꿈"), "{xml}");
}

/// Every public corpus document: whatever Find returns for a cell reads back as the query.
#[test]
fn corpus_matches_read_back_as_the_query() {
    let root = format!("{}/../..", env!("CARGO_MANIFEST_DIR"));
    let mut seen = 0;
    for dir in [
        "corpus/hwpx",
        "corpus/hwpxlib_corpus/reader_writer",
        "benchmarks",
    ] {
        for f in std::fs::read_dir(format!("{root}/{dir}")).expect("dir") {
            let path = f.expect("entry").path();
            if path.extension().is_none_or(|e| e != "hwpx") {
                continue;
            }
            let mut s = Session::default();
            if open_bytes(&mut s, &std::fs::read(&path).expect("read"), "c.hwpx").is_err() {
                continue;
            }
            for query in ["사업", "1", "이", "a"] {
                for m in find(&mut s, query) {
                    if m.get("path").is_some() && m["section"] == 0 {
                        assert_eq!(text_at(&s, &m), query, "{path:?} {m}");
                        seen += 1;
                    }
                }
            }
        }
    }
    assert!(seen > 300, "only {seen} cell matches in the corpus");
}
