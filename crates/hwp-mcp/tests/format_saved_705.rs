//! #705 — what a formatting command shows is what the saved file holds: for every command, on the body, in table
//! cells and in headers, the pages drawn right after the edit are the pages drawn from the saved and reopened
//! document. Over the public HWPX samples, and over one whose character shapes leave out every optional child.

use std::io::{Cursor, Read, Write};

use hwp_mcp::{apply_intent_json, export_bytes, open_bytes, Session};
use hwp_model::prelude::*;
use serde_json::{json, Value};

fn root(rel: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(rel)
}

fn open(bytes: &[u8]) -> Option<Session> {
    let mut s = Session::default();
    open_bytes(&mut s, bytes, "t.hwpx").ok()?;
    Some(s)
}

fn doc(s: &Session) -> &SemanticDoc {
    s.doc.as_ref().expect("doc").doc()
}

fn pages(s: &Session) -> Vec<String> {
    hwp_session::render_svg(doc(s))
}

/// Every way a run of text can look.
fn looks() -> Vec<(&'static str, Value)> {
    vec![
        ("bold", json!({"bold": true})),
        ("not bold", json!({"bold": false})),
        ("italic", json!({"italic": true})),
        ("underline", json!({"underline": true})),
        ("strike", json!({"strike": true})),
        ("size", json!({"size_pt": 17})),
        ("color", json!({"color": "#C00000"})),
        ("highlight", json!({"highlight": "#FFFF00"})),
        ("font", json!({"font": "바탕"})),
        (
            "all",
            json!({"bold": true, "italic": true, "underline": true, "strike": true, "size_pt": 9,
            "color": "#0000C0", "highlight": "#00FF00", "font": "돋움"}),
        ),
    ]
}

fn run(look: &Value) -> Value {
    let mut r = look.clone();
    r["text"] = json!("글자 Abc 12");
    json!([r])
}

/// The commands to try on this document: one body paragraph and one cell per character shape in use, the table
/// commands on the first tables, and a header.
fn commands(d: &SemanticDoc) -> Vec<(String, Value)> {
    let mut out: Vec<(String, Value)> = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    let shape = |blocks: &[Block]| {
        blocks.iter().find_map(|b| match b {
            Block::Paragraph(p) => p.runs.first().map(|r| r.char_shape),
            Block::Table(_) => None,
        })
    };
    let mut tables = 0;
    for (block, b) in d.sections[0].blocks.iter().enumerate() {
        match b {
            Block::Paragraph(_) => {
                let Some(cs) = shape(std::slice::from_ref(b)) else {
                    continue;
                };
                if !seen.insert((false, cs)) || seen.len() > 12 {
                    continue;
                }
                for (name, look) in looks() {
                    out.push((format!("body {block} {name}"),
                        json!({"intent":"SetParagraphRuns","section":0,"block":block,"runs":run(&look)})));
                }
                out.push((format!("body {block} fmt"),
                    json!({"intent":"SetCharFmt","section":0,"block":block,"bold":true,"italic":true,"size_pt":15,"font":"바탕"})));
                for (name, more) in [
                    ("align", json!({"align":"right"})),
                    ("spacing", json!({"line_spacing_pct":210})),
                ] {
                    let mut v = json!({"intent":"SetParagraphShape","section":0,"block":block});
                    v.as_object_mut()
                        .unwrap()
                        .extend(more.as_object().unwrap().clone());
                    out.push((format!("body {block} {name}"), v));
                }
            }
            Block::Table(t) => {
                for c in t.edit_target().cells.iter().filter(|c| c.active) {
                    let Some(cs) = shape(&c.blocks) else { continue };
                    if !seen.insert((true, cs)) || seen.len() > 24 {
                        continue;
                    }
                    let (row, col) = (c.row, c.col);
                    let at = format!("cell {block} {row},{col}");
                    for (name, look) in looks() {
                        out.push((format!("{at} {name}"),
                            json!({"intent":"SetTableCellRuns","section":0,"index":block,"row":row,"col":col,"runs":run(&look)})));
                    }
                    out.push((format!("{at} fmt"), json!({"intent":"SetCellRangeFmt","section":0,"index":block,
                        "r0":row,"c0":col,"r1":row,"c1":col,"bold":true,"italic":true,"size_pt":14,"font":"돋움","color":"#C00000","align":"center"})));
                    out.push((
                        format!("{at} shade"),
                        json!({"intent":"SetCellRangeShade","section":0,"index":block,
                        "r0":row,"c0":col,"r1":row,"c1":col,"shade":"#FFE0A0"}),
                    ));
                }
                tables += 1;
                if tables <= 2 {
                    let t = t.edit_target();
                    out.push((
                        format!("table {block} widths"),
                        json!({"intent":"SetTableColWidths","section":0,"index":block,
                        "widths":(0..t.cols).map(|c| 100 + 40 * (c % 3)).collect::<Vec<_>>()}),
                    ));
                    out.push((
                        format!("table {block} heights"),
                        json!({"intent":"SetTableRowHeights","section":0,"index":block,
                        "heights":(0..t.rows).map(|r| 2400 + 600 * (r % 2)).collect::<Vec<_>>()}),
                    ));
                }
            }
        }
    }
    for (name, look) in looks() {
        out.push((
            format!("header {name}"),
            json!({"intent":"SetHeaderFooter","kind":"header","runs":run(&look)}),
        ));
    }
    out.push(("margins".into(), json!({"intent":"SetPageMargins","section":0,"left_mm":25,"right_mm":22,"top_mm":21,"bottom_mm":18})));
    out.push((
        "page number".into(),
        json!({"intent":"SetPageNumber","position":"bottom_right"}),
    ));
    out
}

/// `(commands that agreed, commands refused, what differed)`.
fn check(name: &str, bytes: &[u8]) -> (usize, Vec<String>, Vec<String>) {
    let (mut same, mut refused, mut differ) = (0, Vec::new(), Vec::new());
    let Some(mut s) = open(bytes) else {
        return (0, vec![format!("{name}: does not open")], differ);
    };
    let untouched = pages(&s);
    if pages(&open(&export_bytes(&s).expect("save")).expect("reopen")) != untouched {
        return (0, refused, vec![format!("{name}: differs without an edit")]);
    }
    for (what, intent) in commands(doc(&s)) {
        if let Err(e) = apply_intent_json(&mut s, &intent) {
            refused.push(format!("{name}: {what}: {e}"));
            continue;
        }
        let now = pages(&s);
        let saved = pages(&open(&export_bytes(&s).expect("save")).expect("reopen"));
        if now == saved {
            same += 1;
        } else {
            let page = now.iter().zip(&saved).position(|(a, b)| a != b);
            differ.push(format!(
                "{name}: {what}: {} pages, saved {}, first at {page:?}",
                now.len(),
                saved.len()
            ));
        }
        s.doc.as_mut().expect("doc").undo();
    }
    (same, refused, differ)
}

/// The sample with every child of its character shapes gone but the font.
fn bare_char_shapes() -> Vec<u8> {
    let src = std::fs::read(root("corpus/hwpx/FormattingShowcase.hwpx")).expect("sample");
    let mut zip = zip::ZipArchive::new(Cursor::new(src)).expect("zip");
    let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).expect("entry");
        let name = f.name().to_string();
        let mut data = Vec::new();
        f.read_to_end(&mut data).expect("read");
        if name == "Contents/header.xml" {
            let mut xml = String::from_utf8(data).expect("utf-8");
            for child in [
                "ratio",
                "spacing",
                "relSz",
                "offset",
                "underline",
                "strikeout",
                "outline",
                "shadow",
            ] {
                while let Some(at) = xml.find(&format!("<hh:{child} ")) {
                    let end = at + xml[at..].find("/>").expect("an empty element") + 2;
                    xml.replace_range(at..end, "");
                }
            }
            data = xml.into_bytes();
        }
        let how = zip::write::SimpleFileOptions::default().compression_method(f.compression());
        out.start_file(name, how).expect("start");
        out.write_all(&data).expect("write");
    }
    out.finish().expect("finish").into_inner()
}

#[test]
fn every_look_is_saved_for_character_shapes_without_optional_children() {
    let (same, _, differ) = check("bare", &bare_char_shapes());
    assert!(differ.is_empty(), "{differ:#?}");
    assert!(same > 50, "{same}");
}

/// What still differs, and why. An entry that no longer differs must go.
const KNOWN: [(&str, &str); 3] = [
    // The empty paragraph of a hidden comment is read as the body's first block (#707).
    ("20230413/test.hwpx", "body 0 "),
    // A row made lower than its text: 한/글's stored lines hold the text on screen, the saved file drops them (#579).
    ("20241104/mot.hwpx", "table 0 heights"),
    ("20250523/프로젝트 계획서.hwpx", "table 5 heights"),
];

/// Over the samples of up to `limit` bytes, larger ones too with `FORMAT_SAVED_ALL=1` (about four minutes more).
#[test]
fn every_format_command_looks_the_same_saved_in_the_public_samples() {
    let limit = if std::env::var_os("FORMAT_SAVED_ALL").is_some() {
        u64::MAX
    } else {
        1_000_000
    };
    let mut files = Vec::new();
    let mut dirs = vec![root("corpus/hwpx"), root("corpus/hwpxlib_corpus")];
    while let Some(dir) = dirs.pop() {
        for e in std::fs::read_dir(dir).expect("dir").flatten() {
            let p = e.path();
            if p.is_dir() {
                dirs.push(p);
            } else if p.extension().is_some_and(|x| x == "hwpx")
                && e.metadata().expect("size").len() <= limit
            {
                files.push(p);
            }
        }
    }
    let next = std::sync::atomic::AtomicUsize::new(0);
    let work = || {
        let (mut same, mut differ) = (0, Vec::new());
        while let Some(f) = files.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
            let part = |p: &std::path::Path| p.file_name().unwrap().to_string_lossy().to_string();
            let name = format!("{}/{}", part(f.parent().unwrap()), part(f));
            let (s, _, d) = check(&name, &std::fs::read(f).expect("read"));
            same += s;
            differ.extend(d);
        }
        (same, differ)
    };
    let (mut same, mut differ) = (0, Vec::new());
    std::thread::scope(|scope| {
        let threads: Vec<_> = (0..6).map(|_| scope.spawn(work)).collect();
        for t in threads {
            let (s, d) = t.join().expect("thread");
            same += s;
            differ.extend(d);
        }
    });
    let is = |d: &str, (file, what): &(&str, &str)| d.starts_with(&format!("{file}: {what}"));
    let unknown: Vec<&String> = differ
        .iter()
        .filter(|d| !KNOWN.iter().any(|k| is(d, k)))
        .collect();
    assert!(unknown.is_empty(), "{unknown:#?}");
    for k in &KNOWN {
        assert!(
            differ.iter().any(|d| is(d, k)),
            "{k:?} no longer differs: take it off the list"
        );
    }
    assert!(
        files.len() > 40 && same > 1500,
        "{} files, {same} commands",
        files.len()
    );
}
