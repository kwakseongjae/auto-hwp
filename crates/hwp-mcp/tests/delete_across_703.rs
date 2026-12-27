//! #703 — a text range that crosses body paragraphs, deleted the way the caret sends it: the ends are trimmed, the
//! paragraphs between removed, and the last one merged into the first. Every run of up to four paragraphs in the
//! sample files, the section's first paragraph (which carries the page setup) included.

use hwp_mcp::{apply_intents_json_with, export_bytes, open_bytes, BatchOptions, Session};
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

fn save(s: &Session) -> Vec<u8> {
    export_bytes(s).expect("save")
}

/// All or nothing, one undo — what `applyIntents` does.
fn apply(s: &mut Session, batch: &[Value]) -> std::result::Result<(), String> {
    let opts = BatchOptions {
        atomic: true,
        ..Default::default()
    };
    apply_intents_json_with(s, batch, &opts)
        .map(drop)
        .map_err(|(_, e)| e)
}

/// Each block as its text, tables as their count of cells.
fn blocks(s: &Session) -> Vec<String> {
    let text = |p: &Paragraph| -> String {
        let inlines = p.runs.iter().flat_map(|r| &r.content);
        inlines
            .map(|i| match i {
                Inline::Text(t) => t.clone(),
                _ => "\u{fffc}".into(),
            })
            .collect()
    };
    doc(s).sections[0]
        .blocks
        .iter()
        .map(|b| match b {
            Block::Paragraph(p) => text(p),
            Block::Table(t) => format!("<table {}>", t.cells.len()),
        })
        .collect()
}

fn runs(text: &str) -> Value {
    json!([{ "text": text }])
}

#[test]
fn a_range_across_paragraphs_is_deleted_and_saved() {
    let (mut merged, mut firsts, mut refused) = (0, 0, Vec::new());
    for name in ["Skeleton", "FormattingShowcase", "form-01", "footnote-01"] {
        let path = format!(
            "{}/../../corpus/hwpx/{name}.hwpx",
            env!("CARGO_MANIFEST_DIR")
        );
        let mut s = open(&std::fs::read(path).expect("corpus"));
        if blocks(&s).len() < 2 {
            // One paragraph: press Enter first, as in a new document.
            let typed = [
                json!({"intent":"SetParagraphRuns","section":0,"block":0,"runs":runs("첫 문단")}),
                json!({"intent":"SplitParagraph","section":0,"block":0,"at":2}),
            ];
            if apply(&mut s, &typed).is_err() {
                refused.push(format!("{name}: Enter in the first paragraph"));
                continue;
            }
        }
        let before = blocks(&s);
        let bytes = save(&s);
        let page = format!("{:?}", doc(&s).sections[0].page);
        for lo in 0..before.len() {
            for hi in lo + 1..before.len().min(lo + 4) {
                if before[lo..=hi].iter().any(|t| t.starts_with("<table")) {
                    break;
                }
                let head: String = before[lo].chars().take(1).collect();
                let tail: String = before[hi].chars().skip(1).collect();
                let mut batch = vec![
                    json!({"intent":"SetParagraphRuns","section":0,"block":lo,"runs":runs(&format!("{head}새"))}),
                    json!({"intent":"SetParagraphRuns","section":0,"block":hi,"runs":runs(&tail)}),
                ];
                batch.extend(
                    (lo + 1..hi)
                        .rev()
                        .map(|b| json!({"intent":"DeleteBlock","section":0,"index":b})),
                );
                batch.push(json!({"intent":"MergeParagraph","section":0,"block":lo + 1}));
                let at = format!("{name} {lo}..={hi}");
                if let Err(e) = apply(&mut s, &batch) {
                    assert_eq!(blocks(&s), before, "{at}: a refusal changes nothing");
                    refused.push(format!("{at}: {e}"));
                    continue;
                }
                let mut want = before.clone();
                want.splice(lo..=hi, [format!("{head}새{tail}")]);
                // What stands beside the text of the two ends (a field's marks, a drawing) stays with them (#712).
                let bare = |s: &Session| -> Vec<String> {
                    let all = blocks(s).into_iter();
                    all.map(|t| t.replace('\u{fffc}', "")).collect()
                };
                let want: Vec<String> = want.iter().map(|t| t.replace('\u{fffc}', "")).collect();
                assert_eq!(bare(&s), want, "{at}");
                let again = open(&save(&s));
                assert_eq!(blocks(&again), blocks(&s), "{at}: saved");
                assert_eq!(
                    format!("{:?}", doc(&again).sections[0].page),
                    page,
                    "{at}: the page setup stays"
                );
                assert!(s.doc.as_mut().expect("doc").undo(), "{at}");
                assert!(save(&s) == bytes, "{at}: one undo");
                merged += 1;
                firsts += usize::from(lo == 0);
            }
        }
    }
    assert!(
        firsts > 0 && merged > 40,
        "{merged} ranges, {firsts} from the first paragraph; refused: {refused:#?}"
    );
}
