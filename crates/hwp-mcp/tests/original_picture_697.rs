//! #697 — a picture of the file, resized or moved: saved, and still the file's picture (crop, effects, placement).

use hwp_mcp::{apply_intent_json, export_bytes, open_bytes, Session};
use hwp_model::prelude::*;
use serde_json::{json, Value};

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

fn run(s: &mut Session, v: Value) {
    apply_intent_json(s, &v).unwrap_or_else(|e| panic!("{v}: {e}"));
}

fn document() -> Vec<u8> {
    std::fs::read(format!(
        "{}/../../corpus/hwpxlib_corpus/reader_writer/SimplePicture.hwpx",
        env!("CARGO_MANIFEST_DIR")
    ))
    .expect("corpus file")
}

/// The one `<hp:pic>` of the saved file.
fn picture(bytes: &[u8]) -> String {
    use std::io::Read;
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).expect("zip");
    let mut xml = String::new();
    zip.by_name("Contents/section0.xml")
        .expect("section")
        .read_to_string(&mut xml)
        .expect("utf-8");
    assert_eq!(xml.matches("<hp:pic ").count(), 1, "one picture");
    let (a, b) = (
        xml.find("<hp:pic ").expect("open"),
        xml.find("</hp:pic>").expect("close"),
    );
    xml[a..b].to_string()
}

/// The picture without what a resize may change.
fn rest(pic: &str) -> String {
    pic.split_inclusive('>')
        .filter(|t| {
            ![
                "<hp:sz ",
                "<hp:curSz ",
                "<hp:rotationInfo ",
                "<hc:scaMatrix ",
            ]
            .iter()
            .any(|open| t.starts_with(open))
        })
        .collect()
}

/// Where the picture is, and its size.
fn at(s: &Session) -> (usize, i32, i32) {
    doc(s).sections[0]
        .blocks
        .iter()
        .enumerate()
        .find_map(|(i, b)| match b {
            Block::Paragraph(p) => p
                .runs
                .iter()
                .flat_map(|r| &r.content)
                .find_map(|x| match x {
                    Inline::Image(im) => Some((i, im.width, im.height)),
                    _ => None,
                }),
            Block::Table(_) => None,
        })
        .expect("a picture")
}

#[test]
fn a_resized_picture_is_saved_and_keeps_the_rest_of_itself() {
    let bytes = document();
    let original = picture(&bytes);
    let mut s = open(&bytes);
    let (block, w, h) = at(&s);
    run(
        &mut s,
        json!({"intent":"SetImageSize","section":0,"index":block,"width":w / 2,"height":h * 2}),
    );
    let saved = save(&s);
    let again = open(&saved);
    assert_eq!(at(&again), (block, w / 2, h * 2));
    assert!(pages(&s) == pages(&again));
    let pic = picture(&saved);
    assert_eq!(rest(&pic), rest(&original));
    assert!(
        pic.contains(&format!(
            r#"<hp:curSz width="{}" height="{}"/>"#,
            w / 2,
            h * 2
        )),
        "{pic}"
    );
    // 1.468637 × 1/2 and 1.468619 × 2.
    assert!(
        pic.contains(r#"e1="0.734319""#) && pic.contains(r#"e5="2.937238""#),
        "{pic}"
    );

    assert!(s.doc.as_mut().expect("doc").undo());
    assert!(save(&s) == save(&open(&bytes)));
}

#[test]
fn a_moved_picture_is_saved_where_it_went() {
    let bytes = document();
    let original = picture(&bytes);
    let mut s = open(&bytes);
    for text in ["앞", "뒤"] {
        run(
            &mut s,
            json!({"intent":"InsertParagraphAt","section":0,"index":null,"runs":[{"text":text}]}),
        );
    }
    let (from, w, h) = at(&s);
    let len = doc(&s).sections[0].blocks.len();
    run(
        &mut s,
        json!({"intent":"MoveImage","section":0,"from":from,"to":len,"width":w,"height":h}),
    );
    assert_eq!(at(&s), (len - 1, w, h));
    let saved = save(&s);
    let again = open(&saved);
    assert_eq!(at(&again), (len - 1, w, h));
    assert!(pages(&s) == pages(&again));
    assert_eq!(picture(&saved), original, "the file's own picture");

    // Back between the two, smaller.
    run(
        &mut s,
        json!({"intent":"MoveImage","section":0,"from":len - 1,"to":1,"width":w / 2,"height":h / 2}),
    );
    let saved = save(&s);
    let again = open(&saved);
    assert_eq!(at(&again), (1, w / 2, h / 2));
    assert!(pages(&s) == pages(&again));
    assert_eq!(rest(&picture(&saved)), rest(&original));
}

/// Moving the picture used to take the text of its paragraph away.
#[test]
fn a_picture_beside_text_is_not_moved_out_of_it() {
    let mut s = open(&document());
    let (block, w, h) = at(&s);
    if let Some(Block::Paragraph(p)) = s.doc.as_mut().expect("doc").doc_mut().sections[0]
        .blocks
        .get_mut(block)
    {
        p.runs.push(Run {
            content: vec![Inline::Text("곁의 글".into())],
            ..Default::default()
        });
    }
    let e = apply_intent_json(
        &mut s,
        &json!({"intent":"MoveImage","section":0,"from":block,"to":block + 1,"width":w,"height":h}),
    )
    .err()
    .expect("refused");
    assert!(e.starts_with("invalid target:"), "{e}");
    assert_eq!(at(&s), (block, w, h));
}

/// #706 — a picture inside a grouped object has no size of its own in the file.
#[test]
fn a_picture_of_a_group_is_refused_not_resized_on_screen_only() {
    let path = "corpus/hwpxlib_corpus/reader_writer/SimpleContainer.hwpx";
    let bytes =
        std::fs::read(format!("{}/../../{path}", env!("CARGO_MANIFEST_DIR"))).expect("corpus file");
    let mut s = open(&bytes);
    let before = (pages(&s), save(&s));
    let resize = json!({"intent":"SetImageSize","section":0,"index":0,"width":5000,"height":4000});
    let e = apply_intent_json(&mut s, &resize).err().expect("refused");
    assert!(e.starts_with("invalid target: SetImageSize:"), "{e}");
    assert!((pages(&s), save(&s)) == before, "nothing changed");
}
