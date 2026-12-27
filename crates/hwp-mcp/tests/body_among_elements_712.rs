//! #712 — a body paragraph whose text shares a run with something else (the title line that carries the page-number
//! control), or has something between its letters (a footnote, a drawing): its text is edited like any other, and
//! everything beside it is saved byte for byte in its place. Every such paragraph of the sample files.

use hwp_mcp::{apply_intent_json, export_bytes, open_bytes, Session};
use hwp_model::prelude::*;
use serde_json::{json, Value};
use std::io::Read;

fn open(bytes: &[u8]) -> Session {
    let mut s = Session::default();
    open_bytes(&mut s, bytes, "t.hwpx").expect("open");
    s
}

fn doc(s: &Session) -> &SemanticDoc {
    s.doc.as_ref().expect("doc").doc()
}

fn para(s: &Session, block: usize) -> &Paragraph {
    match &doc(s).sections[0].blocks[block] {
        Block::Paragraph(p) => p,
        Block::Table(_) => panic!("block {block} is a table"),
    }
}

fn text(s: &Session, block: usize) -> String {
    let inlines = para(s, block).runs.iter().flat_map(|r| &r.content);
    inlines
        .filter_map(|i| match i {
            Inline::Text(t) => Some(t.as_str()),
            _ => None,
        })
        .collect()
}

/// The section as saved, without the line-layout cache.
fn section(bytes: &[u8]) -> String {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).expect("zip");
    let mut xml = String::new();
    let mut part = zip.by_name("Contents/section0.xml").expect("section");
    part.read_to_string(&mut xml).expect("utf8");
    xml
}

/// The paragraph's runs with the characters `[at, at + del)` replaced by `put`, in the look of the text before it.
fn edited(s: &Session, block: usize, at: usize, del: usize, put: &str) -> Vec<Value> {
    let runs = serde_json::to_value(hwp_session::block_runs(doc(s), 0, block, None, None));
    let runs = runs.expect("runs");
    let mut out = Vec::new();
    let (mut pos, mut put) = (0, Some(put));
    for run in runs.as_array().expect("a list") {
        let mut t = String::new();
        for c in run["text"].as_str().expect("text").chars() {
            if pos == at {
                t.push_str(put.take().unwrap_or_default());
            }
            if !(at..at + del).contains(&pos) {
                t.push(c);
            }
            pos += 1;
        }
        if pos == at {
            t.push_str(put.take().unwrap_or_default());
        }
        let mut run = run.clone();
        run["text"] = json!(t);
        out.push(run);
    }
    out
}

fn write(s: &mut Session, block: usize, runs: &[Value]) -> std::result::Result<(), String> {
    let intent = json!({"intent":"SetParagraphRuns","section":0,"block":block,"runs":runs});
    apply_intent_json(s, &intent).map(drop)
}

/// How many characters stand before each element of the paragraph.
fn places(s: &Session, block: usize) -> Vec<usize> {
    let elements = para(s, block).source.iter().flat_map(|x| &x.elements);
    elements.map(|e| e.at).collect()
}

/// The blocks whose text is edited around elements.
fn mixed(s: &Session) -> Vec<usize> {
    let blocks = doc(s).sections[0].blocks.iter().enumerate();
    blocks
        .filter(|(_, b)| {
            matches!(b, Block::Paragraph(p) if p.source.as_ref().is_some_and(|x| x.edits_around_elements()))
        })
        .map(|(i, _)| i)
        .collect()
}

fn check(path: &std::path::Path, most: usize) -> (usize, usize, usize) {
    let name = path.display();
    let bytes = std::fs::read(path).expect("sample");
    let mut s = Session::default();
    if open_bytes(&mut s, &bytes, "t.hwpx").is_err() {
        return (0, 0, 0); // a deliberately broken sample
    }
    let original = section(&bytes);
    let blocks = mixed(&s);
    let (mut done, mut refused) = (0, 0);
    let step = blocks.len().div_ceil(most).max(1);
    for &block in blocks.iter().step_by(step) {
        let was = text(&s, block);
        let n = was.chars().count();
        let elements: Vec<String> = {
            let src = para(&s, block).source.as_ref().expect("source");
            src.elements
                .iter()
                .map(|e| original[e.span.0..e.span.1].to_string())
                .collect()
        };
        let stood = places(&s, block);
        for (at, del, put) in [
            (0, 0, "앞"),
            (n / 2, 0, "가운데"),
            (n, 0, "뒤"),
            (n - 1, 1, ""),
            (n / 2, 1, "바"),
            (0, n, "모두 새 글"),
        ] {
            let what = format!("{name} block {block}: {at}+{del} {put:?} in {was:?}");
            let runs = edited(&s, block, at, del, put);
            let want: String = runs.iter().filter_map(|r| r["text"].as_str()).collect();
            if let Err(e) = write(&mut s, block, &runs) {
                assert!(e.contains("invalid target"), "{what}: {e}");
                assert!(del > 1, "{what}: {e}");
                assert_eq!(text(&s, block), was);
                refused += 1;
                continue;
            }
            assert_eq!(text(&s, block), want, "{what}");
            // Each element is still between the letters it was between.
            for (was, now) in stood.iter().zip(places(&s, block)) {
                let shifted = was + put.chars().count() - del.min(*was);
                match (*was < at, *was > at + del) {
                    (true, _) => assert_eq!(now, *was, "{what}"),
                    (_, true) => assert_eq!(now, shifted, "{what}"),
                    _ => {}
                }
            }
            let saved = export_bytes(&s).expect("save");
            let xml = section(&saved);
            for e in &elements {
                assert!(
                    xml.contains(e.as_str()),
                    "{what}: lost {}",
                    &e[..e.len().min(80)]
                );
            }
            let again = open(&saved);
            assert_eq!(text(&again, block), want, "{what}: saved");
            if !para(&again, block)
                .source
                .as_ref()
                .is_some_and(|x| x.simple)
                && !want.trim().is_empty()
            {
                assert_eq!(
                    places(&again, block),
                    places(&s, block),
                    "{what}: moved in the file"
                );
            }
            // Reopened, its runs may be told apart now; either way it can be edited on.
            let src = para(&again, block).source.as_ref().expect("source");
            assert!(
                src.simple
                    || src.text_zone.is_some()
                    || src.edits_around_elements()
                    || want.trim().is_empty(),
                "{what}: locked when reopened"
            );
            let pages = |s: &Session| hwp_session::render_svg(doc(s));
            assert!(
                pages(&again) == pages(&s),
                "{what}: drawn otherwise reopened"
            );
            assert!(s.doc.as_mut().expect("doc").undo(), "{what}");
            done += 1;
        }
    }
    (blocks.len(), done, refused)
}

#[test]
fn text_mixed_with_elements_is_edited_and_saved_around_them() {
    let (mut paras, mut done, mut refused) = (0, 0, 0);
    let mut dirs = vec![concat!(env!("CARGO_MANIFEST_DIR"), "/../../corpus").into()];
    let mut files: Vec<std::path::PathBuf> = Vec::new();
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(dir).expect("corpus").flatten() {
            let path = entry.path();
            if path.is_dir() {
                dirs.push(path);
            } else if path.extension().is_some_and(|e| e == "hwpx")
                && entry.metadata().is_ok_and(|m| m.len() < 1_000_000)
            {
                files.push(path);
            }
        }
    }
    files.sort();
    for path in &files {
        let (p, d, r) = check(path, 6);
        if p > 0 {
            let name = path.file_name().expect("name").to_string_lossy();
            eprintln!("{name}: {p} paragraphs, {d} edits, {r} refused");
        }
        paras += p;
        done += d;
        refused += r;
    }
    assert!(paras > 5 && done > 30, "{paras} {done} {refused}");
}

/// The caret stands at every character of such a paragraph, and a click there comes back to it.
#[test]
fn the_caret_reaches_every_character_beside_the_elements() {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../corpus/");
    let (mut stood, mut lines) = (0, 0);
    for name in [
        "hwpx/footnote-01.hwpx",
        "hwpxlib_corpus/error/20230413/test.hwpx",
        "hwpxlib_corpus/error/20241104/mot.hwpx",
        "hwpxlib_corpus/tool/textextractor/RectInPara.hwpx",
    ] {
        let s = open(&std::fs::read(format!("{root}{name}")).expect("sample"));
        let d = doc(&s);
        let fonts = hwp_session::own_render_fonts();
        let placed = hwp_session::place(d, &[]);
        for block in mixed(&s) {
            let n = text(&s, block).chars().count();
            lines += 1;
            for offset in 0..=n {
                let at = |page| {
                    hwp_session::body_caret_rect_placed(
                        d,
                        &placed,
                        fonts.as_ref(),
                        page,
                        0,
                        block,
                        offset,
                    )
                };
                let caret = (0..placed.pages.len() as u32).find_map(at);
                let caret =
                    caret.unwrap_or_else(|| panic!("{name} block {block}: no caret at {offset}"));
                stood += 1;
                let (x, y) = (caret.x, caret.y + caret.h / 2.0);
                let hit =
                    hwp_session::body_text_hit_placed(d, &placed, fonts.as_ref(), caret.page, x, y);
                let hit = hit.unwrap_or_else(|| panic!("{name} block {block}: no hit at {offset}"));
                assert_eq!((hit.block, hit.para_len), (block, n), "{name}: {offset}");
                // A line's end and the next line's start are one offset; an element has a width of its own.
                assert!(
                    hit.offset.abs_diff(offset) <= 1,
                    "{name} {block}: {offset} -> {}",
                    hit.offset
                );
            }
        }
    }
    assert!(lines > 8 && stood > 300, "{lines} {stood}");
}

/// The section's first line is where the page setup lives: its text and the setup are both edited, in either order.
#[test]
fn the_title_line_and_the_page_setup_are_edited_together() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../corpus/hwpxlib_corpus/error/20230413/test.hwpx"
    );
    let bytes = std::fs::read(path).expect("sample");
    let setup = [
        json!({"intent":"SetPageMargins","section":0,"left_mm":25,"right_mm":22,"top_mm":21,"bottom_mm":18}),
        json!({"intent":"SetPageNumber","section":0,"position":"top_right"}),
        json!({"intent":"SetHeaderFooter","section":0,"kind":"header","runs":[{"text":"머리말"}]}),
        json!({"intent":"SetParagraphShape","section":0,"block":0,"align":"right"}),
    ];
    for text_first in [true, false] {
        let mut s = open(&bytes);
        assert_eq!(mixed(&s), [0]);
        let runs = edited(&s, 0, 2, 3, "새");
        if text_first {
            write(&mut s, 0, &runs).expect("text");
        }
        for i in &setup {
            apply_intent_json(&mut s, i).unwrap_or_else(|e| panic!("{i}: {e}"));
        }
        if !text_first {
            write(&mut s, 0, &runs).expect("text");
        }
        let saved = export_bytes(&s).expect("save");
        let again = open(&saved);
        assert_eq!(text(&again, 0), text(&s, 0));
        assert!(text(&s, 0).starts_with("서울새"));
        let pages = |s: &Session| hwp_session::render_svg(doc(s));
        assert!(pages(&again) == pages(&s), "text first: {text_first}");
        let xml = section(&saved);
        for (what, n) in [
            ("<hp:secPr", 1),
            ("<hp:hiddenComment>", 1),
            ("<hp:pageNum ", 1),
            ("<hp:header ", 1),
        ] {
            assert_eq!(
                xml.matches(what).count(),
                n,
                "{what}, text first: {text_first}"
            );
        }
        assert!(xml.contains(r#"pos="TOP_RIGHT""#));
    }
}

/// Enter and Backspace on such paragraphs, and on their neighbours: nothing beside the text is lost, and the file is
/// drawn as the screen was.
#[test]
fn such_paragraphs_are_split_and_joined() {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../corpus/");
    let (mut split, mut joined, mut refused) = (0, 0, 0);
    for name in [
        "hwpx/footnote-01.hwpx",
        "hwpxlib_corpus/error/20230413/test.hwpx",
        "hwpxlib_corpus/error/20230818/test.hwpx",
        "hwpxlib_corpus/error/20241104/mot.hwpx",
        "hwpxlib_corpus/error/20240919/테스트문서.hwpx",
        "hwpxlib_corpus/tool/textextractor/RectInPara.hwpx",
    ] {
        let bytes = std::fs::read(format!("{root}{name}")).expect("sample");
        let mut s = open(&bytes);
        let count = |xml: &str| {
            let names = [
                "<hp:secPr",
                "<hp:pageNum ",
                "<hp:footNote ",
                "<hp:rect ",
                "<hp:hiddenComment>",
                "<hp:colPr ",
                "<hp:newNum ",
            ];
            names.map(|n| xml.matches(n).count())
        };
        let had = count(&section(&bytes));
        let whole = |s: &Session| -> Vec<String> {
            let blocks = doc(s).sections[0].blocks.iter().enumerate();
            blocks
                .filter(|(_, b)| matches!(b, Block::Paragraph(_)))
                .map(|(i, _)| text(s, i))
                .collect()
        };
        let was = whole(&s);
        let mut spots = Vec::new();
        for block in mixed(&s) {
            let n = text(&s, block).chars().count();
            spots
                .extend([0, 1, n / 2, n].map(
                    |at| json!({"intent":"SplitParagraph","section":0,"block":block,"at":at}),
                ));
            spots.extend(
                [block, block + 1]
                    .map(|b| json!({"intent":"MergeParagraph","section":0,"block":b})),
            );
        }
        for intent in spots {
            let what = format!("{name}: {intent}");
            let block = intent["block"].as_u64().expect("block") as usize;
            // Joined: the elements of the first paragraph, then the second's after the first's text.
            let both = (intent["intent"] == "MergeParagraph" && block > 0).then(|| {
                let is_para = |b: usize| {
                    matches!(doc(&s).sections[0].blocks.get(b), Some(Block::Paragraph(_)))
                };
                let len = if is_para(block - 1) {
                    text(&s, block - 1).chars().count()
                } else {
                    0
                };
                let of = |b: usize| {
                    if is_para(b) {
                        places(&s, b)
                    } else {
                        Vec::new()
                    }
                };
                let next = of(block).into_iter().map(|at| at + len);
                of(block - 1).into_iter().chain(next).collect::<Vec<_>>()
            });
            if let Err(e) = apply_intent_json(&mut s, &intent) {
                assert_eq!(whole(&s), was, "{what}: {e}");
                refused += 1;
                continue;
            }
            let now = whole(&s);
            assert_eq!(now.concat(), was.concat(), "{what}");
            assert_ne!(now.len(), was.len(), "{what}");
            if let Some(both) = both {
                assert_eq!(places(&s, block - 1), both, "{what}");
            }
            let saved = export_bytes(&s).expect("save");
            assert_eq!(count(&section(&saved)), had, "{what}");
            let again = open(&saved);
            assert_eq!(whole(&again), now, "{what}: saved");
            let pages = |s: &Session| hwp_session::render_svg(doc(s));
            assert!(
                pages(&again) == pages(&s),
                "{what}: drawn otherwise reopened"
            );
            assert!(s.doc.as_mut().expect("doc").undo(), "{what}");
            assert_eq!(whole(&s), was, "{what}: undone");
            match intent["intent"] == "SplitParagraph" {
                true => split += 1,
                false => joined += 1,
            }
        }
    }
    eprintln!("{split} split, {joined} joined, {refused} refused");
    assert!(split > 20 && joined > 8, "{split} {joined} {refused}");
}
