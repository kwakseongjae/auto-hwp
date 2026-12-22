//! #610: HWP5 lift (`hwp-rhwp`) · HWPX 재방출/재읽기 (`hwp-hwpx`) · HWPX rhwp lift 경로가
//! 같은 문서에서 같은 `(break_latin, break_non_latin)` 값을 읽는지 잠근다.
#![cfg(feature = "rhwp")]

use hwp_model::prelude::*;

fn collect_nonempty_para_breaks(
    doc: &SemanticDoc,
) -> Vec<(String, LineBreakLatin, LineBreakNonLatin)> {
    fn para_text(p: &Paragraph) -> String {
        let mut s = String::new();
        for run in &p.runs {
            for inl in &run.content {
                if let Inline::Text(t) = inl {
                    s.push_str(t);
                }
            }
        }
        s
    }
    fn walk(
        blocks: &[Block],
        doc: &SemanticDoc,
        out: &mut Vec<(String, LineBreakLatin, LineBreakNonLatin)>,
    ) {
        for block in blocks {
            match block {
                Block::Paragraph(p) => {
                    let text = para_text(p);
                    if text.trim().is_empty() {
                        continue;
                    }
                    let ps = doc.para_shapes.get(p.para_shape);
                    out.push((
                        text,
                        ps.map(|s| s.break_latin).unwrap_or_default(),
                        ps.map(|s| s.break_non_latin).unwrap_or_default(),
                    ));
                }
                Block::Table(t) => {
                    for cell in &t.cells {
                        walk(&cell.blocks, doc, out);
                    }
                }
            }
        }
    }
    let mut out = Vec::new();
    for sec in &doc.sections {
        walk(&sec.blocks, doc, &mut out);
    }
    out
}

#[test]
fn hwp5_lift_to_hwpx_roundtrip_preserves_break_settings() {
    let path = format!(
        "{}/../../benchmarks/benchmark.hwp",
        env!("CARGO_MANIFEST_DIR")
    );
    let bytes = std::fs::read(&path).expect("read benchmark.hwp");

    let orig = hwp_rhwp::RhwpEngine::new()
        .parse(&bytes, SourceFormat::Hwp5)
        .expect("rhwp parse benchmark.hwp");
    // #691 — the converter writes the fixed-width blank as `<hp:fwSpace/>`; the two readers spell that one
    // character differently (U+2007 from .hwp, U+3000 from HWPX).
    let orig_breaks: Vec<_> = collect_nonempty_para_breaks(&orig)
        .into_iter()
        .map(|(text, latin, non_latin)| (text.replace('\u{2007}', "\u{3000}"), latin, non_latin))
        .collect();
    assert!(
        orig_breaks
            .iter()
            .any(|(_, _, n)| *n == LineBreakNonLatin::KeepWord)
            && orig_breaks
                .iter()
                .any(|(_, _, n)| *n == LineBreakNonLatin::BreakWord),
        "benchmark.hwp must exercise both KeepWord and BreakWord non-Latin break settings"
    );

    let hwpx = hwp_hwpx::serialize::serialize(&orig).expect("serialize to HWPX");
    let via_hwpx = hwp_hwpx::HwpxParser::new()
        .parse(&hwpx, SourceFormat::Hwpx)
        .expect("hwp-hwpx parse roundtrip");
    let hwpx_breaks = collect_nonempty_para_breaks(&via_hwpx);

    assert_eq!(orig_breaks.len(), hwpx_breaks.len());
    assert_eq!(
        orig_breaks, hwpx_breaks,
        "HWP5 lift → HWPX serialize → HWPX parse must preserve every paragraph's break settings"
    );
}

#[test]
fn hwpx_parser_and_rhwp_lift_agree_on_break_settings() {
    for rel in [
        "../../corpus/hwpx/footnote-01.hwpx",
        "../../corpus/hwpx/Skeleton.hwpx",
    ] {
        let path = format!("{}/{rel}", env!("CARGO_MANIFEST_DIR"));
        let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("read {path}: {e}"));

        let via_hwpx = hwp_hwpx::HwpxParser::new()
            .parse(&bytes, SourceFormat::Hwpx)
            .expect("hwp-hwpx parse");
        let via_rhwp = hwp_rhwp::RhwpEngine::new()
            .parse(&bytes, SourceFormat::Hwpx)
            .expect("rhwp parse");

        // 헤더 풀 전체 비교 (paraPr id 기준): Skeleton · footnote-01 모두 KEEP_WORD 와 BREAK_WORD 가 섞여 있다.
        let mut saw_keep = false;
        let mut saw_break = false;
        for (id, hwpx_ps) in &via_hwpx.header_pools.para {
            if hwpx_ps.break_non_latin == LineBreakNonLatin::KeepWord {
                saw_keep = true;
            } else {
                saw_break = true;
            }
            let rhwp_ps = via_rhwp
                .header_pools
                .para
                .get(id)
                .unwrap_or_else(|| panic!("{rel}: missing paraPr id={id} in rhwp pool"));
            assert_eq!(
                (hwpx_ps.break_latin, hwpx_ps.break_non_latin),
                (rhwp_ps.break_latin, rhwp_ps.break_non_latin),
                "{rel}: paraPr id={id} mismatch between hwp-hwpx and hwp-rhwp"
            );
        }
        assert!(
            saw_keep && saw_break,
            "{rel}: expected both KeepWord and BreakWord in header pool"
        );
    }
}
