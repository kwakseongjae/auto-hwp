//! #707 — a hidden comment is not part of the body: the paragraph that holds it is the section's first block, a line
//! written after it is saved in its place, and the comment's bytes stay in the file.

use hwp_mcp::{apply_intents_json, export_bytes, open_bytes, Session};
use hwp_model::prelude::*;
use serde_json::json;
use std::io::Read;

fn open(bytes: &[u8]) -> Session {
    let mut s = Session::default();
    open_bytes(&mut s, bytes, "t.hwpx").expect("open");
    s
}

fn text(p: &Paragraph) -> String {
    let inlines = p.runs.iter().flat_map(|r| &r.content);
    inlines
        .filter_map(|i| match i {
            Inline::Text(t) => Some(t.as_str()),
            _ => None,
        })
        .collect()
}

fn texts(s: &Session) -> Vec<String> {
    let blocks = &s.doc.as_ref().expect("doc").doc().sections[0].blocks;
    blocks
        .iter()
        .map(|b| match b {
            Block::Paragraph(p) => text(p),
            Block::Table(t) => format!("<table {}>", t.cells.len()),
        })
        .collect()
}

fn comment(bytes: &[u8]) -> String {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).expect("zip");
    let mut xml = String::new();
    let mut part = zip.by_name("Contents/section0.xml").expect("section");
    part.read_to_string(&mut xml).expect("utf8");
    assert_eq!(xml.matches("<hp:hiddenComment>").count(), 1);
    let from = xml.find("<hp:hiddenComment>").expect("comment");
    let to = xml.find("</hp:hiddenComment>").expect("comment end");
    xml[from..to].to_string()
}

#[test]
fn a_hidden_comment_is_no_block_and_stays_in_the_saved_file() {
    let bytes = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../corpus/hwpxlib_corpus/error/20230413/test.hwpx"
    ))
    .expect("sample");
    let mut s = open(&bytes);
    let mut want = texts(&s);
    assert_eq!(want[0], "서울특별시 강남구 공고 제2023-745호");

    let edit = json!([{ "intent": "SetParagraphRuns", "section": 0, "block": 1, "runs": [{ "text": "고친 줄" }] }]);
    apply_intents_json(&mut s, edit.as_array().expect("batch")).expect("edit");
    want[1] = "고친 줄".into();
    let saved = export_bytes(&s).expect("save");
    assert_eq!(texts(&open(&saved)), want);
    assert_eq!(comment(&saved), comment(&bytes));
}
