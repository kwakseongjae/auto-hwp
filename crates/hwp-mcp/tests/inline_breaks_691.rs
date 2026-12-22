//! #691 — a forced line break, a tab, the fixed-width blank and the non-breaking blank are ELEMENTS in
//! HWPX. The model holds them as characters; saving an edited paragraph or cell writes the elements back,
//! and a tab nobody touched keeps its own width and leader.

use hwp_hwpx::package::Package;
use hwp_mcp::{apply_intent_json, export_bytes, open_bytes, Session};
use hwp_model::prelude::*;
use serde_json::{json, Value};
use std::io::{Cursor, Write};

const SKELETON: &[u8] = include_bytes!("../../../corpus/hwpx/Skeleton.hwpx");
const TAB: &str = r#"<hp:tab width="21196" leader="3" type="2"/>"#;

fn section0(bytes: &[u8]) -> String {
    let pkg = Package::open(bytes).expect("open package");
    String::from_utf8(pkg.read_part("Contents/section0.xml").expect("section0")).expect("utf8")
}

/// The skeleton with `edit` applied to its section XML.
fn document(edit: impl Fn(&str) -> String) -> Vec<u8> {
    let xml = edit(&section0(SKELETON));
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

/// `차례⇥3⏎가 나 다` — one of each.
fn rich() -> String {
    format!("차례{TAB}3<hp:lineBreak/>가<hp:fwSpace/>나<hp:nbSpace/>다")
}
const RICH: &str = "차례\t3\n가\u{3000}나\u{A0}다";

fn para(body: &str) -> String {
    format!(
        r#"<hp:p id="1" paraPrIDRef="0" styleIDRef="0" pageBreak="0" columnBreak="0" merged="0">{body}</hp:p>"#
    )
}

fn run(t: &str) -> String {
    format!(r#"<hp:run charPrIDRef="0"><hp:t>{t}</hp:t></hp:run>"#)
}

fn table(cell: &str) -> String {
    para(&format!(
        r#"<hp:run charPrIDRef="0"><hp:tbl id="9" rowCnt="1" colCnt="1" borderFillIDRef="1" noAdjust="0"><hp:sz width="40000" height="3000"/><hp:pos treatAsChar="1"/><hp:outMargin left="0" right="0" top="0" bottom="0"/><hp:inMargin left="510" right="510" top="141" bottom="141"/><hp:tr><hp:tc borderFillIDRef="1"><hp:subList>{cell}</hp:subList><hp:cellAddr colAddr="0" rowAddr="0"/><hp:cellSpan colSpan="1" rowSpan="1"/><hp:cellSz width="40000" height="3000"/></hp:tc></hp:tr></hp:tbl><hp:t></hp:t></hp:run>"#
    ))
}

fn appended(body: &str) -> Vec<u8> {
    document(|xml| {
        let at = xml.rfind("</hs:sec>").expect("section end");
        format!("{}{body}{}", &xml[..at], &xml[at..])
    })
}

fn open(bytes: &[u8]) -> Session {
    let mut s = Session::default();
    open_bytes(&mut s, bytes, "t.hwpx").expect("open");
    s
}

fn doc(s: &Session) -> &SemanticDoc {
    s.doc.as_ref().expect("doc").doc()
}

/// Apply, save, reopen: the same text and pages. Returns the saved section.
fn edited(bytes: &[u8], intents: &[Value]) -> String {
    let mut s = open(bytes);
    for i in intents {
        apply_intent_json(&mut s, i).unwrap_or_else(|e| panic!("{i}: {e}"));
    }
    let saved = export_bytes(&s).expect("save");
    let again = open(&saved);
    assert_eq!(
        doc(&s).plain_text(),
        doc(&again).plain_text(),
        "{intents:?}"
    );
    assert_eq!(
        hwp_session::render_svg(doc(&s)),
        hwp_session::render_svg(doc(&again)),
        "{intents:?}"
    );
    section0(&saved)
}

/// The paragraph holding `text`, or (`""`) the table.
fn block_of(bytes: &[u8], text: &str) -> usize {
    let s = open(bytes);
    let at = doc(&s).sections[0]
        .blocks
        .iter()
        .position(|b| match b {
            Block::Paragraph(p) if !text.is_empty() => p
                .runs
                .iter()
                .flat_map(|r| &r.content)
                .any(|i| matches!(i, Inline::Text(t) if t.contains(text))),
            b => text.is_empty() && matches!(b, Block::Table(_)),
        })
        .expect("block");
    at
}

#[test]
fn an_edited_body_paragraph_keeps_the_elements() {
    let bytes = appended(&para(&run(&rich())));
    let block = block_of(&bytes, "차례");
    let set =
        |text: &str| json!({"intent":"SetParagraphText","section":0,"block":block,"text":text});
    let xml = edited(&bytes, &[set(&format!("{RICH}라"))]);
    assert!(xml.contains(&format!("{}라", rich())), "{xml}");
    // Text changed around them: still elements, the tab still its own.
    let xml = edited(&bytes, &[set("목차\t4\n바\u{3000}사\u{A0}아")]);
    assert!(
        xml.contains(&format!(
            "목차{TAB}4<hp:lineBreak/>바<hp:fwSpace/>사<hp:nbSpace/>아"
        )),
        "{xml}"
    );
    // A format edit rewrites the runs too.
    let bold =
        json!({"intent":"SetRunCharFmt","section":0,"block":block,"start":1,"end":5,"bold":true});
    let xml = edited(&bytes, &[bold]);
    for part in [TAB, "<hp:lineBreak/>", "<hp:fwSpace/>", "<hp:nbSpace/>"] {
        assert_eq!(xml.matches(part).count(), 1, "{part}: {xml}");
    }
    // Replacing text beside them.
    let replace = json!({"intent":"Replace","query":"차례","replacement":"목록","case_sensitive":true,"whole_word":false,"all":true});
    let xml = edited(&bytes, &[replace]);
    assert!(xml.contains(&rich().replace("차례", "목록")), "{xml}");
    // Split: the second half is a new paragraph.
    let split = json!({"intent":"SplitParagraph","section":0,"block":block,"at":2});
    let xml = edited(&bytes, &[split]);
    for part in [
        "<hp:tab ",
        "<hp:lineBreak/>",
        "<hp:fwSpace/>",
        "<hp:nbSpace/>",
    ] {
        assert_eq!(xml.matches(part).count(), 1, "{part}: {xml}");
    }
}

/// The section's first paragraph hosts `<hp:secPr>`: only its text runs are rewritten.
#[test]
fn the_sections_first_paragraph_keeps_the_elements() {
    let bytes = document(|xml| {
        let at = xml
            .find("<hp:linesegarray")
            .expect("the first paragraph's line cache");
        format!("{}{}{}", &xml[..at], run(&rich()), &xml[at..])
    });
    let block = block_of(&bytes, "차례");
    let text = format!("{RICH}라");
    let xml = edited(
        &bytes,
        &[json!({"intent":"SetParagraphText","section":0,"block":block,"text":text})],
    );
    assert!(xml.contains("<hp:secPr"), "{xml}");
    assert!(xml.contains(&format!("{}라", rich())), "{xml}");
}

#[test]
fn an_edited_cell_keeps_the_elements_and_its_paragraphs() {
    let cell = para(&run("앞")) + &para(&run(&rich())) + &para(&run("뒤"));
    let bytes = appended(&table(&cell));
    let index = block_of(&bytes, "");
    let set = |text: String| json!({"intent":"SetTableCellRuns","section":0,"index":index,"row":0,"col":0,"runs":[{"text":text}]});
    let cell_paras = |xml: &str| {
        let a = xml.find("<hp:tc ").expect("cell");
        xml[a..xml.find("</hp:tc>").expect("cell end")]
            .matches("<hp:p ")
            .count()
    };
    // What the cell reads as, written back with one more character: the forced line break stays inside
    // its paragraph.
    let xml = edited(&bytes, &[set(format!("앞\n{RICH}라\n뒤"))]);
    assert!(xml.contains(&format!("{}라", rich())), "{xml}");
    assert_eq!(cell_paras(&xml), 3, "{xml}");
    // A new line after it is a paragraph of its own …
    let xml = edited(&bytes, &[set(format!("앞\n{RICH}\n새 줄\n뒤"))]);
    assert!(xml.contains(&rich()), "{xml}");
    assert_eq!(cell_paras(&xml), 4, "{xml}");
    // … and one inside it belongs to it.
    let xml = edited(
        &bytes,
        &[set(
            "앞\n차례\t3\n새 줄\n가\u{3000}나\u{A0}다\n뒤".to_string()
        )],
    );
    assert!(
        xml.contains(&rich().replace("<hp:lineBreak/>", "<hp:lineBreak/>새 줄<hp:lineBreak/>")),
        "{xml}"
    );
    assert_eq!(cell_paras(&xml), 3, "{xml}");
    // Widths and formats leave the text alone.
    let xml = edited(
        &bytes,
        &[json!({"intent":"SetTableColWidths","section":0,"index":index,"widths":[30000]})],
    );
    assert!(xml.contains(&rich()), "{xml}");
}

/// #642 — which paragraph shape a new line takes is a rule every fill relies on: line i takes the shape of
/// the cell's i-th paragraph, further lines the first one's. A forced line break in the text that is being
/// replaced does not change that; only an edit of this text (a line of it stayed) keeps each line its own.
#[test]
fn replacing_the_text_of_a_cell_with_a_line_break_follows_the_slot_rule() {
    let shaped = |shape: u32, t: &str| {
        run(t).replacen("<hp:run", &format!(r#"<hp:p id="1" paraPrIDRef="{shape}" styleIDRef="0" pageBreak="0" columnBreak="0" merged="0"><hp:run"#), 1) + "</hp:p>"
    };
    let cell = shaped(2, "안내<hp:lineBreak/>둘째") + &shaped(3, "셋째");
    let bytes = appended(&table(&cell));
    let index = block_of(&bytes, "");
    let after = |text: &str| -> Vec<(String, String)> {
        let set = json!({"intent":"SetTableCellRuns","section":0,"index":index,"row":0,"col":0,"runs":[{"text":text}]});
        let xml = edited(&bytes, &[set]);
        let cell = &xml[xml.find("<hp:tc ").unwrap()..xml.find("</hp:tc>").unwrap()];
        cell.split("<hp:p ")
            .skip(1)
            .map(|p| {
                let shape = p.split("paraPrIDRef=\"").nth(1).unwrap();
                let t = p[p.find("<hp:t>").unwrap() + 6..]
                    .split("</hp:t>")
                    .next()
                    .unwrap();
                (shape[..shape.find('"').unwrap()].to_string(), t.to_string())
            })
            .collect()
    };
    let p = |shape: &str, t: &str| (shape.to_string(), t.to_string());
    assert_eq!(after("하나"), [p("2", "하나")]);
    assert_eq!(after("하나\n둘"), [p("2", "하나"), p("3", "둘")]);
    assert_eq!(
        after("하나\n둘\n셋\n넷"),
        [p("2", "하나"), p("3", "둘"), p("2", "셋"), p("2", "넷")]
    );
    assert_eq!(
        after("하나\n둘\n셋"),
        [p("2", "하나"), p("3", "둘"), p("2", "셋")]
    );
    // Line for line with a line that stayed, and beside a line that stayed.
    assert_eq!(
        after("하나\n둘째\n셋"),
        [p("2", "하나<hp:lineBreak/>둘째"), p("3", "셋")]
    );
    assert_eq!(
        after("안내\n둘\n셋째\n넷"),
        [
            p("2", "안내<hp:lineBreak/>둘"),
            p("3", "셋째"),
            p("3", "넷") // #704 — a line put into this text looks like the one before it
        ]
    );
}

#[test]
fn new_text_is_written_with_elements() {
    let bytes = appended(&para(&run("본문")));
    let xml = edited(
        &bytes,
        &[
            json!({"intent":"InsertParagraphAt","section":0,"index":1,"runs":[{"text":"가\n나\t다\u{A0}라"}]}),
        ],
    );
    assert!(
        xml.contains(
            r#"가<hp:lineBreak/>나<hp:tab width="4000" leader="0" type="1"/>다<hp:nbSpace/>라"#
        ),
        "{xml}"
    );
    // A full-width space the author typed is a character, and stays one.
    let xml = edited(
        &bytes,
        &[
            json!({"intent":"InsertParagraphAt","section":0,"index":1,"runs":[{"text":"가\u{3000}나"}]}),
        ],
    );
    assert!(
        xml.contains("가\u{3000}나") && !xml.contains("fwSpace"),
        "{xml}"
    );
}

/// A document with no HWPX behind it (a `.hwp` being converted): the fixed-width blank arrives as U+2007.
#[test]
fn a_converted_document_gets_the_elements() {
    let text = "가\n나\t다\u{A0}라\u{2007}마";
    let paragraph = |text: &str| {
        Block::Paragraph(Paragraph {
            runs: vec![Run {
                content: vec![Inline::Text(text.into())],
                ..Default::default()
            }],
            ..Default::default()
        })
    };
    let table = Block::Table(Table {
        rows: 1,
        cols: 1,
        cells: vec![Cell {
            active: true,
            blocks: vec![paragraph(text)],
            ..Default::default()
        }],
        ..Default::default()
    });
    let doc = SemanticDoc {
        char_shapes: vec![CharShape::default()],
        para_shapes: vec![ParaShape::default()],
        sections: vec![Section {
            blocks: vec![paragraph(text), table],
            ..Default::default()
        }],
        ..Default::default()
    };
    let xml = section0(&hwp_hwpx::serialize::serialize(&doc).expect("serialize"));
    let written = r#"가<hp:lineBreak/>나<hp:tab width="4000" leader="0" type="1"/>다<hp:nbSpace/>라<hp:fwSpace/>마"#;
    assert_eq!(xml.matches(written).count(), 2, "{xml}");
}
