//! #700 — a strikeout set by a command shows on the page, in the body and in a table cell, and after a reopen.

use hwp_mcp::{apply_intent_json, export_bytes, open_bytes, Session};
use serde_json::json;

fn open(bytes: &[u8]) -> Session {
    let mut s = Session::default();
    open_bytes(&mut s, bytes, "t.hwpx").expect("open");
    s
}

fn lines(s: &Session) -> usize {
    hwp_session::render_svg(s.doc.as_ref().expect("doc").doc())
        .iter()
        .map(|p| p.matches("<line").count())
        .sum()
}

#[test]
fn a_strikeout_is_drawn_and_taken_away() {
    let bytes = std::fs::read(format!(
        "{}/../../corpus/hwpx/FormattingShowcase.hwpx",
        env!("CARGO_MANIFEST_DIR")
    ))
    .expect("corpus file");
    let runs = |strike: bool| json!([{"text":"지운 글","strike":strike}]);
    let body =
        |strike| json!({"intent":"SetParagraphRuns","section":0,"block":2,"runs":runs(strike)});
    let cell = |strike| json!({"intent":"SetTableCellRuns","section":0,"index":6,"row":1,"col":2,"runs":runs(strike)});
    for (on, off) in [(body(true), body(false)), (cell(true), cell(false))] {
        let mut s = open(&bytes);
        apply_intent_json(&mut s, &off).expect("plain");
        let plain = lines(&s);
        apply_intent_json(&mut s, &on).expect("strike");
        assert_eq!(lines(&s), plain + 1, "{on}");
        let mut again = open(&export_bytes(&s).expect("save"));
        assert_eq!(lines(&again), plain + 1, "reopened, {on}");
        apply_intent_json(&mut again, &off).expect("plain again");
        assert_eq!(lines(&again), plain, "{off}");
    }
}
