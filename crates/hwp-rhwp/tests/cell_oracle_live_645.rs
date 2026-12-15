//! #645 — 칸 줄 오라클(`layout_fidelity_for_doc`)은 이 엔진의 줄바꿈만 잰다. 한컴 저장 줄을 믿는 조판
//! (`hwp_typeset::layout_paragraph` — `Paragraph::stored_lines`)으로 재면 저장 줄을 저장 줄과 견줘 점수가 저절로 오른다.
#![cfg(feature = "rhwp")]

use hwp_model::prelude::*;

const FILE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../corpus/hwpxlib_corpus/error/20230728/test.hwpx"
);

fn clear(blocks: &mut [Block]) {
    for block in blocks {
        match block {
            Block::Paragraph(p) => p.stored_lines.clear(),
            Block::Table(t) => {
                for cell in &mut t.cells {
                    clear(&mut cell.blocks);
                }
            }
        }
    }
}

/// 저장 줄을 믿는 문단이 실제로 있는 문서(공개 코퍼스)에서, 저장 줄을 지운 같은 문서와 칸 점수가 같아야 한다.
#[test]
fn the_cell_oracle_scores_the_live_breaker_not_the_stored_lines() {
    let bytes = std::fs::read(FILE).expect("public corpus file");
    let doc = hwp_hwpx::parse::parse_semantic(&bytes).expect("parse");
    let mut bare = doc.clone();
    for section in &mut bare.sections {
        clear(&mut section.blocks);
    }
    let with = hwp_rhwp::layout_fidelity_for_doc(&bytes, &doc).expect("fidelity");
    let without = hwp_rhwp::layout_fidelity_for_doc(&bytes, &bare).expect("fidelity");
    assert!(with.cell_paragraphs > 0);
    assert_eq!(
        (
            with.cell_line_exact,
            with.cell_line_within1,
            with.our_cell_lines
        ),
        (
            without.cell_line_exact,
            without.cell_line_within1,
            without.our_cell_lines
        ),
        "칸 줄 점수가 저장 줄에 따라 달라졌다"
    );
    // 전제: 이 문서에서 조판이 실제로 저장 줄을 쓰는 칸 문단이 있다(그래야 이 시험이 뭔가를 지킨다).
    let (_, _, body_w, _) = hwp_typeset::body_box(&doc.sections[0].page);
    let adopted = doc.sections.iter().flat_map(|s| &s.blocks).any(|b| {
        let Block::Table(t) = b else { return false };
        t.cells.iter().enumerate().any(|(i, c)| {
            let tw = hwp_typeset::table_cell_text_width(t, body_w, i);
            c.blocks.iter().any(|cb| {
                matches!(cb, Block::Paragraph(p)
                    if hwp_typeset::layout_cell_paragraph(p, &doc, tw, &hwp_typeset::ApproxFontMetrics)
                        .iter()
                        .any(|l| l.from_stored))
            })
        })
    });
    assert!(adopted, "전제: 저장 줄을 쓰는 칸 문단");
    // 그리고 우리 줄바꿈이 저장 줄보다 많은 칸이 있다.
    assert!(
        with.our_cell_lines > with.oracle_cell_lines,
        "전제: 우리 줄 {} > 저장 줄 {}",
        with.our_cell_lines,
        with.oracle_cell_lines
    );
}
