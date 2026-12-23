//! Editing the text of a table cell keeps each line's own paragraph shape (alignment, indents, spacing) on that line,
//! on screen and in the saved file: put a line in, take one out, join two, paste several. Every line of every
//! cell of the sample files, and one cell whose lines all look different.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use hwp_mcp::{apply_intent_json, export_bytes, open_bytes, Session};
use hwp_model::prelude::*;
use hwp_ops::{resolve_cell, CellStep};
use serde_json::{json, Value};

fn open(bytes: &[u8]) -> Session {
    let mut s = Session::default();
    open_bytes(&mut s, bytes, "t.hwpx").expect("open");
    s
}

fn doc(s: &Session) -> &SemanticDoc {
    s.doc.as_ref().expect("doc").doc()
}

/// Each line of the cell as `(its text, the shape of its paragraph)`.
fn lines(s: &Session, path: &[CellStep]) -> Vec<(String, String)> {
    let d = doc(s);
    let mut out = Vec::new();
    for b in &resolve_cell(d, 0, path).expect("cell").blocks {
        let Block::Paragraph(p) = b else { continue };
        let inlines = p.runs.iter().flat_map(|r| &r.content);
        let text: String = inlines
            .filter_map(|i| match i {
                Inline::Text(t) => Some(t.as_str()),
                _ => None,
            })
            .collect();
        let look = &d.para_shapes[p.para_shape];
        let mut hash = DefaultHasher::new();
        format!("{look:?}").hash(&mut hash);
        let shape = format!("{:?} {:x}", look.align, hash.finish());
        out.extend(text.split('\n').map(|l| (l.to_string(), shape.clone())));
    }
    out
}

fn wire(path: &[CellStep]) -> Value {
    path.iter()
        .map(|s| json!({"block": s.block, "row": s.row, "col": s.col}))
        .collect()
}

/// Write the cell the way the caret does: its whole text, lines parted by "\n".
fn write(s: &mut Session, path: &[CellStep], texts: &[String]) -> std::result::Result<(), String> {
    let leaf = path.last().expect("a step");
    let intent = json!({"intent":"SetTableCellRuns","section":0,"index":path[0].block,"path":wire(path),
        "row":leaf.row,"col":leaf.col,"runs":[{"text":texts.join("\n")}]});
    apply_intent_json(s, &intent).map(drop)
}

/// Every cell, tables inside cells included.
fn cells(doc: &SemanticDoc) -> Vec<Vec<CellStep>> {
    fn walk(blocks: &[Block], at: &[CellStep], out: &mut Vec<Vec<CellStep>>) {
        for (block, b) in blocks.iter().enumerate() {
            let Block::Table(t) = b else { continue };
            for c in t.edit_target().cells.iter().filter(|c| c.active) {
                let mut path = at.to_vec();
                path.push(CellStep {
                    block,
                    row: c.row,
                    col: c.col,
                });
                walk(&c.blocks, &path, out);
                out.push(path);
            }
        }
    }
    let mut out = Vec::new();
    walk(&doc.sections[0].blocks, &[], &mut out);
    out
}

/// Every edit of `was` that touches one place, with the lines it should leave.
/// `holds` = the cell holds tables or pictures: a line that carries one stays, blank, when its text goes,
/// and text typed into a blank one may become a line after it (#690).
fn edits(was: &[(String, String)], holds: bool) -> Vec<(String, Vec<(String, String)>)> {
    let mut out = Vec::new();
    let line = |text: &str, like: usize| (text.to_string(), was[like].1.clone());
    for k in 0..was.len() {
        let mut put = |what: &str, range: std::ops::Range<usize>, with: Vec<(String, String)>| {
            let mut want = was.to_vec();
            want.splice(range, with);
            out.push((format!("{what} {k}"), want));
        };
        put("a line after", k + 1..k + 1, vec![line("새 줄", k)]);
        put(
            "two lines after",
            k + 1..k + 1,
            vec![line("새 줄", k), line("또 새 줄", k)],
        );
        if holds && was[k].0.trim().is_empty() {
            continue;
        }
        put(
            "typing in",
            k..k + 1,
            vec![line(&format!("{}가", was[k].0), k)],
        );
        let (a, b) = was[k]
            .0
            .split_at(was[k].0.char_indices().nth(1).map_or(0, |(i, _)| i));
        let pasted = [format!("{a}첫"), "둘".into(), format!("셋{b}")];
        put(
            "a paste of three lines into",
            k..k + 1,
            pasted.iter().map(|t| line(t, k)).collect(),
        );
        if k + 1 == was.len() || holds {
            continue;
        }
        // Which of two equal lines went cannot be told from the text.
        if was[k].0 != was[k + 1].0 && (k == 0 || was[k - 1].0 != was[k].0) {
            put("no line", k..k + 1, vec![]);
        }
        if !was[k].0.trim().is_empty() && !was[k + 1].0.trim().is_empty() {
            put(
                "one line of two at",
                k..k + 2,
                vec![line(&format!("{}{}", was[k].0, was[k + 1].0), k)],
            );
        }
    }
    out
}

fn check(s: &mut Session, path: &[CellStep], name: &str) -> (usize, usize) {
    let was = lines(s, path);
    let blocks = &resolve_cell(doc(s), 0, path).expect("cell").blocks;
    let holds = blocks.iter().any(|b| match b {
        Block::Table(_) => true,
        Block::Paragraph(p) => p
            .cell_source
            .as_ref()
            .is_some_and(|c| !c.elements.is_empty()),
    });
    let (mut done, mut refused) = (0, 0);
    if was.len() < 2 || was.iter().all(|(t, _)| t.trim().is_empty()) {
        return (0, 0); // no text to tell the lines by
    }
    if was.iter().all(|(_, shape)| *shape == was[0].1) && !holds {
        return (0, 0); // nothing to mix up
    }
    for (what, want) in edits(&was, holds) {
        let at = format!("{name} {path:?}: {what}");
        let texts: Vec<String> = want.iter().map(|(t, _)| t.clone()).collect();
        // The edit must leave a line of text as it was, or it is another text (#642).
        if !texts
            .iter()
            .any(|t| !t.trim().is_empty() && was.iter().any(|(w, _)| w == t))
        {
            continue;
        }
        if write(s, path, &texts).is_err() {
            refused += 1; // text beside a picture, inside a text box, …
            continue;
        }

        assert_eq!(lines(s, path), want, "{at}");
        // Saving and opening is the slow half: every fourth edit.
        if done % 4 == 0 {
            let saved = export_bytes(s).expect("save");
            assert_eq!(lines(&open(&saved), path), want, "{at}: saved");
        }
        assert!(s.doc.as_mut().expect("doc").undo(), "{at}");
        done += 1;
    }
    (done, refused)
}

const SHOWCASE: &str = "corpus/hwpx/FormattingShowcase.hwpx";

fn read(rel: &str) -> Vec<u8> {
    std::fs::read(format!("{}/../../{rel}", env!("CARGO_MANIFEST_DIR"))).expect("sample file")
}

#[test]
fn lines_that_all_look_different_keep_their_look() {
    let mut s = open(&read(SHOWCASE));
    let path = cells(doc(&s)).remove(0);
    let texts = ["가", "나나", "", "다다다", "라"].map(String::from);
    write(&mut s, &path, &texts).expect("write");
    for (para, (align, spacing)) in [
        ("left", 110),
        ("right", 120),
        ("center", 130),
        ("justify", 140),
        ("right", 150),
    ]
    .into_iter()
    .enumerate()
    {
        let shape = json!({"intent":"SetParagraphShape","section":0,"block":path[0].block,"path":wire(&path),
            "para":para,"align":align,"line_spacing_pct":spacing});
        apply_intent_json(&mut s, &shape).expect("shape");
    }
    let (done, refused) = check(&mut s, &path, SHOWCASE);
    assert!(done >= 26 && refused == 0, "{done} {refused}");
}

#[test]
fn every_line_of_the_sample_files_keeps_its_look() {
    let (mut done, mut refused) = (0, 0);
    for name in [
        SHOWCASE,
        "corpus/hwpx/form-01.hwpx",
        "corpus/hwpx/footnote-01.hwpx",
        "corpus/hwpxlib_corpus/error/20230818/test.hwpx",
        "corpus/hwpxlib_corpus/error/20241104/mot.hwpx",
        "corpus/hwpxlib_corpus/error/20251107/test.hwpx",
        "benchmarks/benchmark1.hwpx",
    ] {
        let mut s = open(&read(name));
        for path in cells(doc(&s)) {
            let (d, r) = check(&mut s, &path, name);
            done += d;
            refused += r;
        }
    }
    eprintln!("{done} edits, {refused} refused");
    assert!(done > 300, "{done} edits, {refused} refused");
}
