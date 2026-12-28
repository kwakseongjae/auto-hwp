//! `.hwp` → HWPX keeps every object. The kinds that are still dropped are written down here for each document of the
//! public corpus; a kind that is not listed, or a number that falls further, fails.
#![cfg(feature = "rhwp")]

use hwp_core::{conversion_losses, open_as_hwpx, serialize_hwpx, Loss};

fn corpus() -> Vec<(String, Vec<u8>)> {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
    let mut files: Vec<_> = ["corpus/hwp", "benchmarks"]
        .iter()
        .flat_map(|dir| std::fs::read_dir(format!("{root}/{dir}")).expect("corpus"))
        .map(|entry| entry.expect("entry").path())
        .filter(|path| path.extension().is_some_and(|e| e == "hwp"))
        .collect();
    files.sort();
    files
        .into_iter()
        .map(|path| {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            (name, std::fs::read(path).expect("file"))
        })
        .collect()
}

/// `None` for the one document of the corpus that is not an HWP 5 file.
fn convert(bytes: &[u8]) -> Option<Vec<u8>> {
    let (doc, _) = open_as_hwpx(bytes).ok()?;
    Some(serialize_hwpx(&doc).expect("write"))
}

fn words(losses: &[Loss]) -> String {
    let words: Vec<_> = losses
        .iter()
        .map(|l| format!("{} {}→{}", l.kind, l.before, l.after))
        .collect();
    words.join(", ")
}

#[test]
fn a_conversion_drops_nothing_that_is_not_written_down() {
    const KNOWN: &[(&str, &str)] = &[
        // The caption of a picture or a shape is not written yet.
        ("draw-group.hwp", "글자 7→0, 자동 번호 1→0, 캡션 1→0"),
        // 누름틀 (a click-here field): its text stays, the field does not.
        ("field-01.hwp", "누름틀 11→0"),
        ("hwp-multi-001.hwp", "감추기 4→0"),
        // The number of a numbered paragraph is not text, so it is gone from the page. A header or footer that
        // replaces an earlier one of its section is left out (#358).
        (
            "k-water-rfp.hwp",
            "글자 겹침 3→0, 꼬리말 2→1, 머리말 3→2, 문단 번호 2→0, 새 번호 2→0, 쪽 번호 1→0",
        ),
        (
            "tac-img-02.hwp",
            "감추기 4→3, 계산식 4→0, 문단 번호 184→0, 자동 번호 6→0",
        ),
        ("한셀OLE.hwp", "OLE 개체 1→0"),
    ];
    let (mut wrong, mut converted) = (Vec::new(), 0);
    for (name, bytes) in &corpus() {
        let Some(hwpx) = convert(bytes) else { continue };
        converted += 1;
        let losses = conversion_losses(bytes, &hwpx).expect("count");
        let known = KNOWN.iter().find(|(n, _)| n == name).map_or("", |k| k.1);
        if words(&losses) != known {
            wrong.push(format!("(\"{name}\", \"{}\"),", words(&losses)));
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
    assert!(converted >= 14, "{converted} documents");
}

/// The count sees what is taken away: a shape, a picture and a line of text.
#[test]
fn a_dropped_object_is_a_loss() {
    use hwp_model::prelude::{Block, Inline};
    let (_, bytes) = corpus()
        .into_iter()
        .find(|(name, _)| name == "shape-001.hwp")
        .expect("shape-001.hwp");
    let whole = convert(&bytes).expect("an HWP 5 file");
    let (mut doc, _) = open_as_hwpx(&bytes).expect("open");
    let mut dropped = 0;
    for block in &mut doc.sections[0].blocks {
        let Block::Paragraph(p) = block else { continue };
        for run in &mut p.runs {
            let before = run.content.len();
            run.content.retain(|i| !matches!(i, Inline::Shape(_)));
            dropped += before - run.content.len();
        }
    }
    assert!(dropped > 0, "the document has shapes");
    let without = serialize_hwpx(&doc).expect("write");
    let losses = conversion_losses(&whole, &without).expect("count");
    assert!(!losses.is_empty());
    assert_eq!(conversion_losses(&without, &whole).expect("count"), []);
    assert_eq!(conversion_losses(&whole, &whole).expect("count"), []);
}
