//! #690 — editing a table cell must not lose what the cell holds besides text.
//!
//! Every kind of element, put into a cell in every place it can sit, survives a text edit of that cell
//! byte for byte (or the edit is refused by name and nothing changes), and the edited document shows what
//! the saved file reopens as. The elements come from the public corpus files; the document is synthesized.

use hwp_hwpx::package::Package;
use hwp_mcp::{apply_intent, apply_intent_json, export_bytes, open_bytes, Intent, Session};
use hwp_model::prelude::*;
use hwp_ops::RunSpec;
use serde_json::{json, Value};
use std::io::{Cursor, Write};

const SKELETON: &[u8] = include_bytes!("../../../corpus/hwpx/Skeleton.hwpx");

fn section0(bytes: &[u8]) -> String {
    let pkg = Package::open(bytes).expect("open package");
    String::from_utf8(pkg.read_part("Contents/section0.xml").expect("section0")).expect("utf8")
}

fn corpus(name: &str) -> String {
    let path = format!("{}/../../corpus/{name}", env!("CARGO_MANIFEST_DIR"));
    section0(&std::fs::read(path).expect("corpus file"))
}

/// The first `<hp:{tag} …>…</hp:{tag}>` of a corpus file.
fn sample(file: &str, tag: &str) -> String {
    let xml = corpus(file);
    let a = xml.find(&format!("<hp:{tag} ")).expect("sample element");
    let close = format!("</hp:{tag}>");
    let b = xml[a..].find(&close).expect("sample end") + a + close.len();
    xml[a..b].to_string()
}

fn field(id: u32, kind: &str, text: &str) -> (String, String, String) {
    (
        format!(
            r#"<hp:ctrl><hp:fieldBegin id="{id}" type="{kind}" name="이름" editable="1" dirty="0" zorder="-1" fieldid="{id}"><hp:parameters cnt="1" name=""><hp:stringParam name="Command">https://example.org/</hp:stringParam></hp:parameters></hp:fieldBegin></hp:ctrl>"#
        ),
        text.to_string(),
        format!(r#"<hp:ctrl><hp:fieldEnd beginIDRef="{id}" fieldid="{id}"/></hp:ctrl>"#),
    )
}

struct Element {
    name: &'static str,
    /// Its pieces in document order: XML and the text between them (a field wraps its text).
    pieces: Vec<Piece>,
    /// The reader sees something at its place, so replacing the text on both sides at once is refused.
    visible: bool,
}

#[derive(Clone)]
enum Piece {
    Xml(String),
    Text(String),
}

fn elements() -> Vec<Element> {
    let one = |name, xml, visible| Element {
        name,
        pieces: vec![Piece::Xml(xml)],
        visible,
    };
    let range = |name, (a, text, b): (String, String, String)| Element {
        name,
        pieces: vec![Piece::Xml(a), Piece::Text(text), Piece::Xml(b)],
        visible: false,
    };
    let rw = |f: &str| format!("hwpxlib_corpus/reader_writer/{f}.hwpx");
    let memo = r#"<hp:ctrl><hp:fieldBegin id="31" type="MEMO" name="" editable="1" dirty="0" zorder="-1" fieldid="31"><hp:subList id="" textDirection="HORIZONTAL" lineWrap="BREAK" vertAlign="TOP"><hp:p id="0" paraPrIDRef="0" styleIDRef="0" pageBreak="0" columnBreak="0" merged="0"><hp:run charPrIDRef="0"><hp:t>메모 글</hp:t></hp:run></hp:p></hp:subList></hp:fieldBegin></hp:ctrl>"#;
    vec![
        // The eleven of the capability report …
        one("rect", sample(&rw("SimpleRectangle"), "rect"), true),
        one("ellipse", sample(&rw("SimpleEllipse"), "ellipse"), true),
        one("equation", sample(&rw("SimpleEquation"), "equation"), true),
        one("dutmal", sample(&rw("SimpleDutmal"), "dutmal"), true),
        one("compose", sample(&rw("SimpleCompose"), "compose"), true),
        one("comboBox", sample(&rw("SimpleComboBox"), "comboBox"), true),
        one("textart", sample(&rw("SimpleTextArt"), "textart"), true),
        range("click-here", field(11, "CLICK_HERE", "안내")),
        one("bookmark", r#"<hp:ctrl><hp:bookmark name="표시"/></hp:ctrl>"#.into(), false),
        range("formula", field(12, "FORMULA", "10")),
        one(
            "pageNum",
            r#"<hp:ctrl><hp:pageNum pos="BOTTOM_CENTER" formatType="DIGIT" sideChar="-"/></hp:ctrl>"#.into(),
            false,
        ),
        // … and the rest a form's cell holds.
        one("pic", sample(&rw("SimplePicture"), "pic"), true),
        one("checkBtn", sample(&rw("SimpleButtons"), "checkBtn"), true),
        one(
            "footNote",
            format!("<hp:ctrl>{}</hp:ctrl>", sample("hwpx/footnote-01.hwpx", "footNote")),
            true,
        ),
        range("hyperlink", field(13, "HYPERLINK", "누리집")),
        range(
            "memo",
            (memo.into(), "메모 달린 글".into(), r#"<hp:ctrl><hp:fieldEnd beginIDRef="31" fieldid="31"/></hp:ctrl>"#.into()),
        ),
    ]
}

/// Where the element sits relative to the cell's text `앞글` · `뒷글`.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Place {
    /// `<hp:run>E<hp:t>앞글뒷글</hp:t></hp:run>`
    HeadOfRun,
    /// `<hp:run><hp:t>앞글</hp:t>E<hp:t>뒷글</hp:t></hp:run>`
    MidRun,
    /// `<hp:run><hp:t>앞글뒷글</hp:t></hp:run><hp:run>E</hp:run>`
    OwnRun,
    /// `<hp:p>E</hp:p><hp:p>앞글뒷글</hp:p>`
    ParagraphBefore,
    /// `<hp:p>앞글뒷글</hp:p><hp:p>E</hp:p>`
    ParagraphAfter,
    /// `<hp:p>E</hp:p>`
    Alone,
}

const PLACES: [Place; 6] = [
    Place::HeadOfRun,
    Place::MidRun,
    Place::OwnRun,
    Place::ParagraphBefore,
    Place::ParagraphAfter,
    Place::Alone,
];

fn para(id: u32, runs: &str) -> String {
    format!(
        r#"<hp:p id="{id}" paraPrIDRef="0" styleIDRef="0" pageBreak="0" columnBreak="0" merged="0">{runs}<hp:linesegarray><hp:lineseg textpos="0" vertpos="0" vertsize="1000" textheight="1000" baseline="850" spacing="600" horzpos="0" horzsize="18980" flags="393216"/></hp:linesegarray></hp:p>"#
    )
}

fn text_run(t: &str) -> String {
    format!(r#"<hp:run charPrIDRef="0"><hp:t>{t}</hp:t></hp:run>"#)
}

fn cell_body(e: &Element, place: Place) -> String {
    let inner: String = e
        .pieces
        .iter()
        .map(|p| match p {
            Piece::Xml(x) => x.clone(),
            Piece::Text(t) => format!("<hp:t>{t}</hp:t>"),
        })
        .collect();
    let run = |x: &str| format!(r#"<hp:run charPrIDRef="1">{x}</hp:run>"#);
    match place {
        Place::HeadOfRun => para(1, &run(&format!("{inner}<hp:t>앞글뒷글</hp:t>"))),
        Place::MidRun => para(
            1,
            &run(&format!("<hp:t>앞글</hp:t>{inner}<hp:t>뒷글</hp:t>")),
        ),
        Place::OwnRun => para(1, &format!("{}{}", text_run("앞글뒷글"), run(&inner))),
        Place::ParagraphBefore => para(1, &run(&inner)) + &para(2, &text_run("앞글뒷글")),
        Place::ParagraphAfter => para(1, &text_run("앞글뒷글")) + &para(2, &run(&inner)),
        Place::Alone => para(1, &run(&inner)),
    }
}

/// A 2×2 table on the skeleton: the cell under test at (0,0), plain cells around it.
fn document(cell00: &str) -> Vec<u8> {
    document_with(cell00, &para(9, &text_run("이웃")))
}

fn document_with(cell00: &str, cell01: &str) -> Vec<u8> {
    let tc = |r: usize, c: usize, body: &str| {
        format!(
            r#"<hp:tc name="" header="0" hasMargin="0" protect="0" editable="0" dirty="0" borderFillIDRef="1"><hp:subList id="" textDirection="HORIZONTAL" lineWrap="BREAK" vertAlign="CENTER" linkListIDRef="0" linkListNextIDRef="0" textWidth="0" textHeight="0" hasTextRef="0" hasNumRef="0">{body}</hp:subList><hp:cellAddr colAddr="{c}" rowAddr="{r}"/><hp:cellSpan colSpan="1" rowSpan="1"/><hp:cellSz width="20000" height="3000"/><hp:cellMargin left="510" right="510" top="141" bottom="141"/></hp:tc>"#
        )
    };
    let plain = |r, c| tc(r, c, &para(9, &text_run("이웃")));
    let table = format!(
        r#"<hp:tbl id="900" zOrder="0" numberingType="TABLE" textWrap="TOP_AND_BOTTOM" textFlow="BOTH_SIDES" lock="0" dropcapstyle="None" pageBreak="CELL" repeatHeader="0" rowCnt="2" colCnt="2" cellSpacing="0" borderFillIDRef="1" noAdjust="0"><hp:sz width="40000" widthRelTo="ABSOLUTE" height="6000" heightRelTo="ABSOLUTE" protect="0"/><hp:pos treatAsChar="1" affectLSpacing="0" flowWithText="1" allowOverlap="0" holdAnchorAndSO="0" vertRelTo="PARA" horzRelTo="COLUMN" vertAlign="TOP" horzAlign="LEFT" vertOffset="0" horzOffset="0"/><hp:outMargin left="0" right="0" top="0" bottom="0"/><hp:inMargin left="510" right="510" top="141" bottom="141"/><hp:tr>{}{}</hp:tr><hp:tr>{}{}</hp:tr></hp:tbl>"#,
        tc(0, 0, cell00),
        tc(0, 1, cell01),
        plain(1, 0),
        plain(1, 1)
    );
    with_section(
        &(para(
            800,
            &format!(r#"<hp:run charPrIDRef="0">{table}<hp:t></hp:t></hp:run>"#),
        ) + &para(801, &text_run("본문"))),
    )
}

fn with_section(body: &str) -> Vec<u8> {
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

fn open(bytes: &[u8]) -> Session {
    let mut s = Session::default();
    open_bytes(&mut s, bytes, "t.hwpx").expect("open");
    s
}

fn doc(s: &Session) -> &SemanticDoc {
    s.doc.as_ref().expect("doc").doc()
}

fn table_at(s: &Session) -> usize {
    doc(s).sections[0]
        .blocks
        .iter()
        .position(|b| matches!(b, Block::Table(_)))
        .expect("table")
}

fn runs(text: &str) -> Vec<RunSpec> {
    vec![RunSpec {
        text: text.into(),
        ..Default::default()
    }]
}

fn cell_text(s: &Session, row: usize, col: usize) -> String {
    hwp_session::block_runs(doc(s), 0, table_at(s), Some(row), Some(col))
        .iter()
        .map(|r| r.text.as_str())
        .collect()
}

fn set_cell(
    s: &mut Session,
    row: usize,
    col: usize,
    text: &str,
) -> std::result::Result<(), String> {
    let index = table_at(s);
    apply_intent(
        s,
        Intent::SetTableCellRuns {
            section: 0,
            index,
            row,
            col,
            runs: runs(text),
            path: None,
            unwrap_fields: None,
        },
    )
    .map(|_| ())
}

fn strip_lineseg(xml: &str) -> String {
    let mut out = String::new();
    let mut rest = xml;
    while let Some(a) = rest.find("<hp:linesegarray>") {
        out.push_str(&rest[..a]);
        let end = "</hp:linesegarray>";
        rest = &rest[a + rest[a..].find(end).expect("lineseg end") + end.len()..];
    }
    out + rest
}

/// Every piece of the element is in the saved section exactly once, and the file reopens showing what the
/// edited document shows.
fn assert_kept(s: &Session, e: &Element, what: &str) {
    let saved = assert_bytes_kept(s, e, what);
    assert_reopens_same(s, &saved, what);
}

fn assert_bytes_kept(s: &Session, e: &Element, what: &str) -> Vec<u8> {
    let saved = export_bytes(s).expect("save");
    let xml = strip_lineseg(&section0(&saved));
    for piece in &e.pieces {
        if let Piece::Xml(x) = piece {
            assert_eq!(
                xml.matches(&strip_lineseg(x)).count(),
                1,
                "{what}: element bytes changed\n{xml}"
            );
        }
    }
    saved
}

fn assert_reopens_same(s: &Session, saved: &[u8], what: &str) {
    let again = open(saved);
    assert_eq!(
        doc(s).plain_text(),
        doc(&again).plain_text(),
        "{what}: text"
    );
    assert_eq!(
        hwp_session::render_svg(doc(s)),
        hwp_session::render_svg(doc(&again)),
        "{what}: the saved file shows something else"
    );
}

fn each(mut f: impl FnMut(&Element, Place, &str, &[u8])) {
    for e in elements() {
        for place in PLACES {
            let bytes = document(&cell_body(&e, place));
            f(&e, place, &format!("{} / {place:?}", e.name), &bytes);
        }
    }
}

#[test]
fn adding_a_character_keeps_every_element() {
    each(|e, _, what, bytes| {
        let mut s = open(bytes);
        let text = format!("{}가", cell_text(&s, 0, 0));
        set_cell(&mut s, 0, 0, &text).unwrap_or_else(|x| panic!("{what}: {x}"));
        assert_eq!(cell_text(&s, 0, 0), text, "{what}");
        assert_kept(&s, e, what);
        // A second edit of the same cell addresses the same elements.
        let text = format!("{text}나");
        set_cell(&mut s, 0, 0, &text).unwrap_or_else(|x| panic!("{what}: {x}"));
        assert_eq!(cell_text(&s, 0, 0), text, "{what}");
        assert_kept(&s, e, what);
    });
}

#[test]
fn replacing_the_whole_text_keeps_the_element_or_is_refused_by_name() {
    let mut refused = Vec::new();
    each(|e, place, what, bytes| {
        let mut s = open(bytes);
        let before = format!("{:?}", doc(&s).sections[0].blocks);
        match set_cell(&mut s, 0, 0, "새 값") {
            Ok(()) => {
                let text = cell_text(&s, 0, 0);
                assert!(text.contains("새 값"), "{what}: {text:?}");
                assert!(
                    !text.contains("앞글") && !text.contains("뒷글"),
                    "{what}: {text:?}"
                );
                assert_kept(&s, e, what);
            }
            Err(x) => {
                assert!(
                    x.starts_with("invalid target: SetTableCell: <"),
                    "{what}: {x}"
                );
                assert_eq!(
                    before,
                    format!("{:?}", doc(&s).sections[0].blocks),
                    "{what}"
                );
                assert!(e.visible && place == Place::MidRun, "{what}: refused — {x}");
                refused.push(e.name);
            }
        }
    });
    // Text on both sides of something visible, replaced at once: there is no place left to put it.
    let visible: Vec<_> = elements()
        .iter()
        .filter(|e| e.visible)
        .map(|e| e.name)
        .collect();
    assert_eq!(refused, visible);
}

/// Elements side by side, nothing between them — in one run, in runs of their own, at the paragraph's start.
#[test]
fn neighbouring_elements_all_stay() {
    let all = elements();
    let xml = |name: &str| {
        let Piece::Xml(x) = &all.iter().find(|e| e.name == name).unwrap().pieces[0] else {
            unreachable!()
        };
        x.clone()
    };
    let e = Element {
        name: "neighbours",
        pieces: ["checkBtn", "compose", "pageNum", "dutmal"]
            .map(|n| Piece::Xml(xml(n)))
            .into(),
        visible: true,
    };
    for place in PLACES {
        let mut s = open(&document(&cell_body(&e, place)));
        for _ in 0..2 {
            let text = format!("{}가", cell_text(&s, 0, 0));
            set_cell(&mut s, 0, 0, &text).unwrap_or_else(|x| panic!("{place:?}: {x}"));
            assert_kept(&s, &e, &format!("{place:?}"));
        }
    }
}

/// Only blanks on one side of it (a check box set off by spaces before its label): the new text takes the
/// place of the text, on that side.
#[test]
fn an_element_beside_blanks_stays_on_its_side_of_the_new_text() {
    let e = elements()
        .into_iter()
        .find(|e| e.name == "checkBtn")
        .unwrap();
    let Piece::Xml(x) = &e.pieces[0] else {
        unreachable!()
    };
    for (body, before) in [
        (format!("<hp:t> </hp:t>{x}<hp:t> 동의</hp:t>"), true),
        (format!("<hp:t>동의 </hp:t>{x}<hp:t> </hp:t>"), false),
    ] {
        let run = format!(r#"<hp:run charPrIDRef="1">{body}</hp:run>"#);
        let mut s = open(&document(&para(1, &run)));
        set_cell(&mut s, 0, 0, "새 값").expect("edit");
        assert_kept(&s, &e, &body);
        let xml = section0(&export_bytes(&s).expect("save"));
        let (at, text) = (
            xml.find("<hp:checkBtn").unwrap(),
            xml.find("새 값").unwrap(),
        );
        assert_eq!(at < text, before, "{xml}");
    }
}

/// A link or a formula around the old text is not around the new one when the write says so — and only then.
/// Every other field, and the pictures and marks beside it, stay.
#[test]
fn a_cell_write_can_take_links_and_formulas_apart() {
    let all = elements();
    let xml_of = |name: &str| -> Vec<String> {
        let e = all.iter().find(|e| e.name == name).unwrap();
        e.pieces
            .iter()
            .filter_map(|p| match p {
                Piece::Xml(x) => Some(x.clone()),
                Piece::Text(_) => None,
            })
            .collect()
    };
    let run = |inner: &str| format!(r#"<hp:run charPrIDRef="1">{inner}</hp:run>"#);
    let wrap = |name: &str, text: &str| {
        let x = xml_of(name);
        format!("{}<hp:t>{text}</hp:t>{}", x[0], x[1])
    };
    let check = xml_of("checkBtn").remove(0);
    // A link, a click-here field with a formula inside it, and a check box.
    let click = xml_of("click-here");
    let body = para(1, &run(&wrap("hyperlink", "옛 주소")))
        + &para(
            2,
            &run(&format!(
                "{}{}{}",
                click[0],
                wrap("formula", "10"),
                click[1]
            )),
        )
        + &para(3, &run(&format!("{check}<hp:t>동의</hp:t>")));
    let bytes = document(&body);
    let write = |fields: Value| {
        let mut s = open(&bytes);
        let mut intent = json!({"intent":"SetTableCellRuns","section":0,"index":table_at(&s),"row":0,"col":0,"runs":[{"text":"새 주소\n20\n동의함"}]});
        if !fields.is_null() {
            intent["unwrap_fields"] = fields;
        }
        let out = apply_intent_json(&mut s, &intent).map(|_| ());
        (s, out)
    };
    let kept = |s: &Session, name: &str| {
        let saved = export_bytes(s).expect("save");
        assert_reopens_same(s, &saved, name);
        let xml = section0(&saved);
        let n: Vec<usize> = xml_of(name)
            .iter()
            .map(|x| xml.matches(&strip_lineseg(x)).count())
            .collect();
        assert!(
            n.iter().all(|c| *c == n[0]),
            "{name}: half a field {n:?} — {xml}"
        );
        n[0] == 1
    };
    for (fields, link, formula) in [
        (Value::Null, true, true),
        (json!([]), true, true),
        (json!(["hyperlink"]), false, true),
        (json!(["formula"]), true, false),
        (json!(["hyperlink", "formula"]), false, false),
    ] {
        let (mut s, out) = write(fields.clone());
        out.unwrap_or_else(|e| panic!("{fields}: {e}"));
        assert_eq!(cell_text(&s, 0, 0), "새 주소\n20\n동의함");
        assert_eq!(kept(&s, "hyperlink"), link, "{fields}");
        assert_eq!(kept(&s, "formula"), formula, "{fields}");
        assert!(kept(&s, "click-here") && kept(&s, "checkBtn"), "{fields}");
        // One undo step brings back both the text and the fields.
        apply_intent(&mut s, Intent::Undo).expect("undo");
        assert_eq!(cell_text(&s, 0, 0), "옛 주소\n10\n동의");
        assert!(kept(&s, "hyperlink") && kept(&s, "formula"));
    }
    let (_, out) = write(json!(["bookmark"]));
    assert!(out.is_err(), "a field kind it does not know is an error");
}

/// The way to take an element OUT of a cell (a form's sample picture): delete the paragraph that holds it.
#[test]
fn deleting_the_paragraph_of_an_element_takes_it_out() {
    for e in elements() {
        let mut s = open(&document(&cell_body(&e, Place::ParagraphBefore)));
        let block = table_at(&s);
        let index = {
            let Block::Table(t) = &doc(&s).sections[0].blocks[block] else {
                unreachable!()
            };
            t.cells[0]
                .blocks
                .iter()
                .position(|b| {
                    matches!(b, Block::Paragraph(p) if p.cell_source.as_ref().is_some_and(|c| !c.elements.is_empty()))
                })
                .expect("the element's paragraph")
        };
        let cell = hwp_ops::CellStep {
            block,
            row: 0,
            col: 0,
        };
        apply_intent(
            &mut s,
            Intent::DeleteNestedBlock {
                section: 0,
                path: vec![cell],
                index,
            },
        )
        .unwrap_or_else(|x| panic!("{}: {x}", e.name));
        let xml = section0(&export_bytes(&s).expect("save"));
        for piece in &e.pieces {
            if let Piece::Xml(x) = piece {
                assert!(!xml.contains(x.as_str()), "{}: still there", e.name);
            }
        }
        assert!(xml.contains("앞글뒷글"), "{}: {xml}", e.name);
    }
}

#[test]
fn clearing_or_adding_lines_keeps_every_element() {
    each(|e, _, what, bytes| {
        for text in ["", "한 줄\n두 줄\n세 줄\n네 줄"] {
            let mut s = open(bytes);
            match set_cell(&mut s, 0, 0, text) {
                Ok(()) => assert_kept(&s, e, &format!("{what} ← {text:?}")),
                Err(x) => assert!(x.starts_with("invalid target: "), "{what}: {x}"),
            }
        }
    });
}

/// Everything that is not a text edit of that cell: its size, its look, its neighbours, its table.
#[test]
fn edits_around_the_text_keep_every_element() {
    type Edit = (&'static str, fn(usize) -> Intent);
    let edits: Vec<Edit> = vec![
        ("SetTableColWidths", |index| Intent::SetTableColWidths {
            section: 0,
            index,
            widths: vec![15000, 25000],
        }),
        ("SetTableRowHeights", |index| Intent::SetTableRowHeights {
            section: 0,
            index,
            heights: vec![5000, 4000],
        }),
        ("SetCellRangeFmt", |index| Intent::SetCellRangeFmt {
            section: 0,
            index,
            r0: 0,
            c0: 0,
            r1: 1,
            c1: 1,
            bold: Some(true),
            italic: None,
            size_pt: Some(12.0),
            font: None,
            color: Some("#112233".into()),
            align: Some("center".into()),
        }),
        ("SetTableCellShade", |index| Intent::SetCellRangeShade {
            section: 0,
            index,
            r0: 0,
            c0: 0,
            r1: 0,
            c1: 0,
            shade: Some("#DDEEFF".into()),
        }),
        ("TableAppendRow", |index| Intent::TableAppendRow {
            section: 0,
            index,
        }),
        ("TableInsertCols", |index| Intent::TableInsertCols {
            section: 0,
            index,
            at: 1,
            count: 1,
            path: None,
        }),
        ("TableDeleteRows", |index| Intent::TableDeleteRows {
            section: 0,
            index,
            at: 1,
            count: 1,
            path: None,
        }),
    ];
    each(|e, _, what, bytes| {
        for (name, edit) in &edits {
            let mut s = open(bytes);
            let intent = edit(table_at(&s));
            apply_intent(&mut s, intent).unwrap_or_else(|x| panic!("{what} {name}: {x}"));
            // The skeleton's only border is none, which the reader draws as a default grid until one cell
            // gets a fill of its own — so a shaded table is compared by its bytes alone.
            let check = |s: &Session, what: &str| {
                if *name == "SetTableCellShade" {
                    assert_bytes_kept(s, e, what);
                } else {
                    assert_kept(s, e, what);
                }
            };
            check(&s, &format!("{what} {name}"));
            // … and the text edit still finds them afterwards.
            let text = format!("{}가", cell_text(&s, 0, 0));
            set_cell(&mut s, 0, 0, &text).unwrap_or_else(|x| panic!("{what} {name}: {x}"));
            check(&s, &format!("{what} {name} + text"));
        }
        let mut s = open(bytes);
        set_cell(&mut s, 0, 1, "옆").expect("neighbour");
        assert_kept(&s, e, &format!("{what} neighbour"));
    });
}

/// Merging takes only empty cells away — a check box the model has no type for is not empty.
#[test]
fn merging_does_not_swallow_an_element() {
    for e in elements() {
        let only: Vec<Piece> = e
            .pieces
            .iter()
            .filter(|p| matches!(p, Piece::Xml(_)))
            .cloned()
            .collect();
        let e = Element { pieces: only, ..e };
        let mut s = open(&document(&cell_body(&e, Place::Alone)));
        set_cell(&mut s, 0, 1, "").expect("empty the neighbour");
        let index = table_at(&s);
        let merge = |r0, c0, r1, c1| Intent::TableMergeCells {
            section: 0,
            index,
            r0,
            c0,
            r1,
            c1,
        };
        apply_intent(&mut s, merge(0, 0, 0, 1)).expect("the element's cell is the one that stays");
        assert_kept(&s, &e, e.name);
        // On the side the merge takes away it is not an empty cell.
        let mut s = open(&document_with(
            &para(9, &text_run("이웃")),
            &cell_body(&e, Place::Alone),
        ));
        let before = section0(&export_bytes(&s).expect("save"));
        let err = apply_intent(&mut s, merge(0, 0, 0, 1)).err();
        assert!(
            err.is_some_and(|x| x.contains("non-empty cell")),
            "{}: swallowed",
            e.name
        );
        assert_eq!(before, section0(&export_bytes(&s).expect("save")));
    }
}

/// The text of a text box in the cell reads as lines of the cell, but it belongs to the box.
#[test]
fn text_box_text_is_not_editable_as_cell_text() {
    let rect = elements().into_iter().find(|e| e.name == "rect").unwrap();
    let bytes = document(&cell_body(&rect, Place::OwnRun));
    let s0 = open(&bytes);
    let text = cell_text(&s0, 0, 0);
    assert!(text.contains("ABC"), "{text:?}");
    let mut s = open(&bytes);
    let err = set_cell(&mut s, 0, 0, &text.replace("ABC", "XYZ")).unwrap_err();
    assert!(
        err.starts_with("invalid target: SetTableCell: text inside a text box"),
        "{err}"
    );
}

/// #343 — a nested table keeps its character formats when the cell around it is edited.
#[test]
fn a_nested_table_keeps_its_formats_when_the_outer_cell_is_edited() {
    let inner = r#"<hp:tbl id="77" rowCnt="1" colCnt="1" borderFillIDRef="1"><hp:sz width="9000" height="1000"/><hp:pos treatAsChar="1"/><hp:outMargin left="0" right="0" top="0" bottom="0"/><hp:inMargin left="0" right="0" top="0" bottom="0"/><hp:tr><hp:tc borderFillIDRef="1"><hp:subList><hp:p id="5" paraPrIDRef="0" styleIDRef="0"><hp:run charPrIDRef="3"><hp:t>등록/출원</hp:t></hp:run></hp:p></hp:subList><hp:cellAddr colAddr="0" rowAddr="0"/><hp:cellSpan colSpan="1" rowSpan="1"/><hp:cellSz width="9000" height="1000"/></hp:tc></hp:tr></hp:tbl>"#;
    let host = para(1, &text_run("구분"))
        + &para(
            2,
            &format!(r#"<hp:run charPrIDRef="0">{inner}<hp:t>표 뒤 글</hp:t></hp:run>"#),
        );
    let bytes = document(&host);
    for text in ["값", "값\n새 뒤 글", ""] {
        let mut s = open(&bytes);
        set_cell(&mut s, 0, 0, text).expect("edit");
        let saved = export_bytes(&s).expect("save");
        assert!(
            section0(&saved).contains(inner),
            "{text:?}: nested table bytes"
        );
        // (The table's own host paragraph is written without text, so it reopens as one more empty line of
        // the cell's text — the page is the same.)
        assert_eq!(
            hwp_session::render_svg(doc(&s)),
            hwp_session::render_svg(doc(&open(&saved))),
            "{text:?}"
        );
    }
}
