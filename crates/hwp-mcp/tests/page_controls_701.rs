//! #701 · #360 — page numbers, headers and footers put on, replaced and taken off by a command: shown as they
//! reopen, one of each in the file, nothing else touched.

use hwp_mcp::{apply_intent_json, export_bytes, open_bytes, Session};
use hwp_model::prelude::*;
use serde_json::{json, Value};

const DOCS: [&str; 5] = [
    "hwpx/FormattingShowcase.hwpx",
    "hwpx/Skeleton.hwpx",
    "hwpxlib_corpus/reader_writer/HeaderFooter.hwpx",
    "hwpxlib_corpus/reader_writer/PageFunctions.hwpx",
    "hwpxlib_corpus/reader_writer/MultiColumn.hwpx",
];

fn open_as(bytes: &[u8], name: &str) -> Session {
    let mut s = Session::default();
    open_bytes(&mut s, bytes, name).expect("open");
    s
}

fn open(bytes: &[u8]) -> Session {
    open_as(bytes, "t.hwpx")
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

fn run(s: &mut Session, v: Value) {
    apply_intent_json(s, &v).unwrap_or_else(|e| panic!("{v}: {e}"));
}

fn corpus(name: &str) -> Vec<u8> {
    std::fs::read(format!(
        "{}/../../corpus/{name}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .expect("corpus file")
}

/// Every section's XML, one after another.
fn body(bytes: &[u8]) -> String {
    use std::io::Read;
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).expect("zip");
    let mut out = String::new();
    for k in 0.. {
        let Ok(mut part) = zip.by_name(&format!("Contents/section{k}.xml")) else {
            break;
        };
        part.read_to_string(&mut out).expect("utf-8");
    }
    out
}

fn controls(bytes: &[u8]) -> usize {
    body(bytes).matches("<hp:pageNum ").count()
}

fn sections(s: &Session) -> usize {
    doc(s).sections.len()
}

/// The text on page `p`, in drawing order.
fn text_on(s: &Session, p: usize) -> String {
    pages(s)[p]
        .split("<text ")
        .skip(1)
        .filter_map(|t| t.split_once('>')?.1.split('<').next())
        .collect()
}

#[test]
fn a_page_number_is_shown_as_it_reopens_and_there_is_one() {
    for name in DOCS {
        let bytes = corpus(name);
        for (position, format, dash, start, shown) in [
            ("bottom_center", "digit", json!(null), json!(null), "-1-"),
            ("top_right", "roman_upper", json!(false), json!(4), "IV"),
            (
                "outside_bottom",
                "latin_lower",
                json!(true),
                json!(3),
                "-c-",
            ),
        ] {
            let mut s = open(&bytes);
            // Twice: the second takes the place of the first.
            run(
                &mut s,
                json!({"intent":"SetPageNumber","position":"top_left","start":9}),
            );
            run(
                &mut s,
                json!({"intent":"SetPageNumber","position":position,"format":format,"dash":dash,"start":start}),
            );
            let first = if start.is_null() {
                shown.replace('1', "9")
            } else {
                shown.to_string()
            };
            let saved = save(&s);
            let again = open(&saved);
            assert!(
                pages(&s) == pages(&again),
                "{name} {position}: drawn differently once reopened"
            );
            assert_eq!(controls(&saved), sections(&s), "{name} {position}");
            for s in [&s, &again] {
                assert!(
                    text_on(s, 0).contains(&first),
                    "{name} {position}: {}",
                    text_on(s, 0)
                );
            }

            run(&mut s, json!({"intent":"RemovePageNumber"}));
            let saved = save(&s);
            assert_eq!(controls(&saved), 0, "{name}");
            assert!(pages(&s) == pages(&open(&saved)), "{name}: taken off");
        }
    }
}

/// The control is all that is added; one undo takes it back.
#[test]
fn nothing_else_in_the_file_changes() {
    for name in DOCS {
        let bytes = corpus(name);
        let mut s = open(&bytes);
        let before = body(&bytes);
        if before.contains("<hp:pageNum ") {
            continue;
        }
        run(
            &mut s,
            json!({"intent":"SetPageNumber","section":0,"position":"bottom_right"}),
        );
        let after = body(&save(&s));
        let added = r#"<hp:ctrl><hp:pageNum pos="BOTTOM_RIGHT" formatType="DIGIT" sideChar="-"/></hp:ctrl>"#;
        assert_eq!(after.replace(added, ""), before, "{name}");
        assert!(s.doc.as_mut().expect("doc").undo());
        assert!(save(&s) == save(&open(&bytes)), "{name}: undone");
    }
}

#[test]
fn headers_and_footers_are_written_replaced_and_taken_away() {
    for name in DOCS {
        let bytes = corpus(name);
        let count = |b: &[u8], tag: &str| body(b).matches(&format!("<hp:{tag} ")).count();
        for (kind, other) in [("header", "footer"), ("footer", "header")] {
            let mut s = open(&bytes);
            let others = count(&bytes, other);
            for text in ["먼저", "머리말 글\n둘째 줄"] {
                run(
                    &mut s,
                    json!({"intent":"SetHeaderFooter","kind":kind,"align":"right","runs":[{"text":text,"bold":true}]}),
                );
            }
            let saved = save(&s);
            let again = open(&saved);
            assert_eq!(count(&saved, kind), sections(&s), "{name} {kind}");
            assert_eq!(
                count(&saved, other),
                others,
                "{name} {kind}: the other kind stays"
            );
            assert!(
                pages(&s) == pages(&again),
                "{name} {kind}: drawn differently once reopened"
            );
            for s in [&s, &again] {
                let text = text_on(s, 0);
                assert!(
                    text.contains("머리말글") && text.contains("둘째줄"),
                    "{name} {kind}: {text}"
                );
                assert!(!text.contains("먼저"), "{name} {kind}");
            }

            run(&mut s, json!({"intent":"RemoveHeaderFooter","kind":kind}));
            let saved = save(&s);
            assert_eq!(count(&saved, kind), 0, "{name} {kind}");
            assert!(
                pages(&s) == pages(&open(&saved)),
                "{name} {kind}: taken away"
            );
        }
    }
}

#[test]
fn odd_and_even_pages_have_their_own() {
    let mut s = open(&corpus(DOCS[0]));
    for (apply, text) in [("odd", "홀수"), ("even", "짝수")] {
        run(
            &mut s,
            json!({"intent":"SetHeaderFooter","kind":"header","apply":apply,"runs":[{"text":text}]}),
        );
    }
    let again = open(&save(&s));
    for s in [&s, &again] {
        assert!(text_on(s, 0).contains("홀수") && !text_on(s, 0).contains("짝수"));
    }
    run(
        &mut s,
        json!({"intent":"RemoveHeaderFooter","kind":"header","apply":"odd"}),
    );
    assert_eq!(doc(&s).sections[0].decorations.len(), 1);
    // One for every page takes the place of both.
    run(
        &mut s,
        json!({"intent":"SetHeaderFooter","kind":"header","runs":[{"text":"모든 쪽"}]}),
    );
    assert_eq!(doc(&s).sections[0].decorations.len(), 1);
    let e = apply_intent_json(
        &mut s,
        &json!({"intent":"SetHeaderFooter","kind":"header","apply":"odd","runs":[{"text":"홀수"}]}),
    )
    .err()
    .expect("refused");
    assert!(e.contains("invalid target:"), "{e}");
}

/// A section that counts on from the one before it: the number is in the file, not on our pages yet — and a host
/// can ask, before the save as after it.
#[test]
fn a_host_can_ask_which_sections_show_their_number() {
    let ask = |s: &mut Session| {
        hwp_mcp::outcome_to_json(
            &apply_intent_json(s, &json!({"intent":"PageNumbers"}))
                .unwrap_or_else(|e| panic!("{e}")),
        )
    };
    let mut s = open(&corpus("hwpx/Skeleton.hwpx"));
    assert_eq!(ask(&mut s), json!({"kind":"pageNumbers","sections":[]}));
    let second = doc(&s).sections[0].clone();
    s.doc.as_mut().expect("doc").doc_mut().sections.push(second);

    run(
        &mut s,
        json!({"intent":"SetPageNumber","position":"bottom_center","start":1}),
    );
    let look = |section: usize, shown: bool| {
        json!({"section":section,"shown":shown,"position":"bottom_center","format":"digit","dash":true,
            "reason": if shown { json!(null) } else { json!("page-number.continues-previous-section") }})
    };
    assert_eq!(
        ask(&mut s)["sections"],
        json!([look(0, true), look(1, false)])
    );
    assert_eq!(controls(&save(&s)), 2, "both are in the file");
    let again = ask(&mut open(&save(&s)));
    let shown: Vec<_> = again["sections"]
        .as_array()
        .expect("list")
        .iter()
        .map(|x| (x["shown"].clone(), x["reason"].clone()))
        .collect();
    assert_eq!(
        shown,
        [
            (json!(true), json!(null)),
            (
                json!(false),
                json!("page-number.continues-previous-section")
            )
        ]
    );

    // With a first number of its own the second section shows it too.
    run(
        &mut s,
        json!({"intent":"SetPageNumber","section":1,"position":"bottom_center","start":5}),
    );
    assert_eq!(
        ask(&mut s)["sections"],
        json!([look(0, true), look(1, true)])
    );
}
