//! #360 — a `.hwp` saved as HWPX keeps its page numbers: the look, the restarts and the hidden pages.
#![cfg(feature = "rhwp")]

use hwp_mcp::{apply_intent_json, export_bytes, open_bytes, Session};
use hwp_model::prelude::*;
use serde_json::json;

fn open(bytes: &[u8], name: &str) -> Session {
    let mut s = Session::default();
    open_bytes(&mut s, bytes, name).expect("open");
    s
}

fn doc(s: &Session) -> &SemanticDoc {
    s.doc.as_ref().expect("doc").doc()
}

fn save(s: &Session) -> Vec<u8> {
    export_bytes(s).expect("save")
}

#[test]
fn a_converted_hwp_keeps_its_page_numbers() {
    let mut numbered = 0;
    for name in ["benchmark.hwp", "benchmark1.hwp", "benchmark2.hwp"] {
        let path = format!("{}/../../benchmarks/{name}", env!("CARGO_MANIFEST_DIR"));
        let s = open(&std::fs::read(path).expect("benchmark"), name);
        let look =
            |s: &Session| -> Vec<_> { doc(s).sections.iter().map(|x| x.page_number).collect() };
        let again = open(&save(&s), "t.hwpx");
        assert_eq!(look(&s), look(&again), "{name}");
        numbered += look(&s).iter().flatten().count();
        let marks = |s: &Session| -> Vec<PageNumberMark> {
            fn walk(blocks: &[Block], out: &mut Vec<PageNumberMark>) {
                for b in blocks {
                    match b {
                        Block::Paragraph(p) => out.extend(&p.page_number_marks),
                        Block::Table(t) => t.cells.iter().for_each(|c| walk(&c.blocks, out)),
                    }
                }
            }
            let mut out = Vec::new();
            doc(s)
                .sections
                .iter()
                .for_each(|x| walk(&x.blocks, &mut out));
            out
        };
        assert_eq!(marks(&s), marks(&again), "{name}");
    }
    assert!(numbered > 0, "a benchmark with page numbers");
}

#[test]
fn a_page_number_can_be_put_on_a_hwp() {
    let path = format!(
        "{}/../../benchmarks/benchmark.hwp",
        env!("CARGO_MANIFEST_DIR")
    );
    let mut s = open(&std::fs::read(path).expect("benchmark"), "benchmark.hwp");
    apply_intent_json(
        &mut s,
        &json!({"intent":"SetPageNumber","position":"top_right","format":"roman_lower","start":2}),
    )
    .expect("page number");
    let again = open(&save(&s), "t.hwpx");
    let look = doc(&again).sections[0].page_number.expect("a page number");
    assert_eq!(
        (look.position, look.format),
        (PageNumberPosition::TopRight, PageNumberFormat::RomanLower)
    );
    assert!(hwp_session::render_svg(doc(&s))[0].contains(">i</text>"));
    assert!(hwp_session::render_svg(doc(&again))[0].contains(">i</text>"));
}
