//! 상자(1×1 표) 칸 안에 중첩 표가 있을 때, 그 칸의 글을 고친 뒤 HWPX 로 내보내면 중첩 표가
//! 문서 끝에 한 벌 더 생기던 결함의 회귀 가드.
//!
//! 원인: 편집 전에는 칸에 글이 있어 일반 표로 분류되지만(`Table::frame_inner` = None), 글을 비우면
//! 칸에 남는 것이 중첩 표 하나라 "프레임 래퍼"로 분류가 뒤집힌다. 제자리 레인이 `edit_target()`로
//! 깨끗한 내부 표를 골라 건너뛰었고, 덧붙임 레인이 편집된 상자 전체를 섹션 끝에 다시 썼다(원본은
//! 그대로 남음 — 표 +2 · 최상위 표 +1 · 편집은 보이지 않음).
//!
//! 계약(`set_cell_runs_by_path`): 칸의 문단 자리만 새 글로 바뀌고, 중첩 표는 제자리에 그대로 남는다.
//! 편집하지 않은 중첩 표는 원본 바이트 그대로 나가야 한다(round-trip moat).

use hwp_hwpx::parse::parse_semantic;
use hwp_hwpx::serialize::serialize;
use hwp_model::prelude::*;

const BOX_NOTE: &str = "상자 안 설명 글";
const BOX_SOURCE: &str = "상자 아래 출처 글";
const MARKER: &str = "상자칸새글";

fn showcase() -> Vec<u8> {
    let p = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../corpus/hwpx/FormattingShowcase.hwpx"
    );
    std::fs::read(p).expect("read corpus/hwpx/FormattingShowcase.hwpx")
}

fn section0_xml(bytes: &[u8]) -> String {
    let pkg = hwp_hwpx::package::Package::open(bytes).unwrap();
    String::from_utf8(pkg.read_part("Contents/section0.xml").unwrap()).unwrap()
}

/// A plain text paragraph for the box cell (ids above the corpus range; refs reused from it).
fn text_para(id: u32, text: &str) -> String {
    format!(
        "<hp:p id=\"{id}\" paraPrIDRef=\"0\" styleIDRef=\"0\" pageBreak=\"0\" columnBreak=\"0\" merged=\"0\"><hp:run charPrIDRef=\"0\"><hp:t>{text}</hp:t></hp:run></hp:p>"
    )
}

/// Put the section's first top-level `<hp:tbl>` (a 3×3 grid) inside a NEW 1×1 "box" table. With
/// `with_text` the box cell also carries a text paragraph before and after the nested table — a
/// note box that explains the table it holds; without, it is a bare frame wrapper (issue 060
/// shape). Every IDRef is reused from the corpus so the header pools stay valid.
fn wrap_first_table_in_box(sec_xml: &str, with_text: bool) -> String {
    let ti = sec_xml.find("<hp:tbl").expect("a top-level table");
    let ps = sec_xml[..ti].rfind("<hp:p ").expect("table holder <hp:p>");
    let tclose = sec_xml[ti..].find("</hp:tbl>").expect("table close") + ti + "</hp:tbl>".len();
    let pe = sec_xml[tclose..].find("</hp:p>").expect("holder close") + tclose + "</hp:p>".len();
    let holder = &sec_xml[ps..pe];
    let outer_open = concat!(
        "<hp:p id=\"4000000099\" paraPrIDRef=\"3\" styleIDRef=\"0\" pageBreak=\"0\" columnBreak=\"0\" merged=\"0\">",
        "<hp:run charPrIDRef=\"0\">",
        "<hp:tbl id=\"1137199999\" zOrder=\"0\" numberingType=\"TABLE\" textWrap=\"TOP_AND_BOTTOM\" textFlow=\"BOTH_SIDES\" lock=\"0\" dropcapstyle=\"None\" pageBreak=\"CELL\" repeatHeader=\"1\" rowCnt=\"1\" colCnt=\"1\" cellSpacing=\"0\" borderFillIDRef=\"3\" noAdjust=\"0\">",
        "<hp:sz width=\"19029\" widthRelTo=\"ABSOLUTE\" height=\"8657\" heightRelTo=\"ABSOLUTE\" protect=\"0\"/>",
        "<hp:pos treatAsChar=\"0\" affectLSpacing=\"0\" flowWithText=\"1\" allowOverlap=\"0\" holdAnchorAndSO=\"0\" vertRelTo=\"PARA\" horzRelTo=\"COLUMN\" vertAlign=\"TOP\" horzAlign=\"LEFT\" vertOffset=\"0\" horzOffset=\"0\"/>",
        "<hp:outMargin left=\"0\" right=\"0\" top=\"0\" bottom=\"0\"/>",
        "<hp:inMargin left=\"0\" right=\"0\" top=\"0\" bottom=\"0\"/>",
        "<hp:tr>",
        "<hp:tc name=\"\" header=\"0\" hasMargin=\"0\" protect=\"0\" editable=\"0\" dirty=\"0\" borderFillIDRef=\"3\">",
        "<hp:subList id=\"\" textDirection=\"HORIZONTAL\" lineWrap=\"BREAK\" vertAlign=\"CENTER\" linkListIDRef=\"0\" linkListNextIDRef=\"0\" textWidth=\"0\" textHeight=\"0\" hasTextRef=\"0\" hasNumRef=\"0\">",
    );
    let outer_close = concat!(
        "</hp:subList>",
        "<hp:cellAddr colAddr=\"0\" rowAddr=\"0\"/>",
        "<hp:cellSpan colSpan=\"1\" rowSpan=\"1\"/>",
        "<hp:cellSz width=\"19029\" height=\"8657\"/>",
        "<hp:cellMargin left=\"0\" right=\"0\" top=\"0\" bottom=\"0\"/>",
        "</hp:tc></hp:tr></hp:tbl>",
        "<hp:t></hp:t></hp:run></hp:p>",
    );
    let mut out = String::with_capacity(sec_xml.len() + 1600);
    out.push_str(&sec_xml[..ps]);
    out.push_str(outer_open);
    if with_text {
        out.push_str(&text_para(4000000101, BOX_NOTE));
    }
    out.push_str(holder);
    if with_text {
        out.push_str(&text_para(4000000102, BOX_SOURCE));
    }
    out.push_str(outer_close);
    out.push_str(&sec_xml[pe..]);
    out
}

/// Repackage `src` with a new `Contents/section0.xml`; every other part is copied byte-verbatim.
fn repackage_section0(src: &[u8], new_sec: &str) -> Vec<u8> {
    use std::io::{Cursor, Write};
    let mut zin = zip::ZipArchive::new(Cursor::new(src.to_vec())).unwrap();
    let names: Vec<String> = (0..zin.len())
        .map(|i| zin.by_index(i).unwrap().name().to_string())
        .collect();
    let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (i, name) in names.iter().enumerate() {
        if name == "Contents/section0.xml" {
            out.start_file(
                name,
                zip::write::SimpleFileOptions::default()
                    .compression_method(zip::CompressionMethod::Deflated),
            )
            .unwrap();
            out.write_all(new_sec.as_bytes()).unwrap();
        } else {
            let raw = zin.by_index_raw(i).unwrap();
            out.raw_copy_file(raw).unwrap();
        }
    }
    out.finish().unwrap().into_inner()
}

fn box_fixture(with_text: bool) -> Vec<u8> {
    let src = showcase();
    let sec = wrap_first_table_in_box(&section0_xml(&src), with_text);
    repackage_section0(&src, &sec)
}

/// Block index of the 1×1 box table (the only top-level 1×1 holding a nested table).
fn box_index(doc: &SemanticDoc) -> usize {
    doc.sections[0]
        .blocks
        .iter()
        .position(|b| {
            matches!(b, Block::Table(t) if t.rows == 1 && t.cols == 1
                && t.cells.iter().any(|c| c.blocks.iter().any(|b| matches!(b, Block::Table(_)))))
        })
        .expect("the box table exists")
}

fn box_of(doc: &SemanticDoc) -> &Table {
    let Block::Table(t) = &doc.sections[0].blocks[box_index(doc)] else {
        unreachable!()
    };
    t
}

/// The nested tables directly inside the box cell.
fn nested_tables(doc: &SemanticDoc) -> Vec<&Table> {
    box_of(doc).cells[0]
        .blocks
        .iter()
        .filter_map(|b| match b {
            Block::Table(t) => Some(t),
            Block::Paragraph(_) => None,
        })
        .collect()
}

/// The ORIGINAL bytes of the nested table (`<hp:tbl>…</hp:tbl>`) in the fixture.
fn nested_table_bytes(src: &[u8]) -> String {
    let doc = parse_semantic(src).unwrap();
    let (a, z) = nested_tables(&doc)[0].src_span.expect("nested table span");
    section0_xml(src)[a..z].to_string()
}

fn top_level_tables(doc: &SemanticDoc) -> usize {
    doc.sections[0]
        .blocks
        .iter()
        .filter(|b| matches!(b, Block::Table(_)))
        .count()
}

/// Text of the box cell's own paragraphs (the nested table's text excluded).
fn box_cell_text(doc: &SemanticDoc) -> String {
    let paras: Vec<Block> = box_of(doc).cells[0]
        .blocks
        .iter()
        .filter(|b| matches!(b, Block::Paragraph(_)))
        .cloned()
        .collect();
    let mut s = SemanticDoc::default();
    s.sections.push(Section {
        blocks: paras,
        ..Default::default()
    });
    s.plain_text()
}

/// SetTableCellRuns 와 같은 모델 변이: 칸의 **문단 자리**만 `texts` 로 새로 쓰고(남는 문단 자리는
/// 비움), 중첩 표는 제자리에 둔다. 상자 칸 · 상자 표 · 섹션을 dirty 로 표시한다.
fn set_box_cell_text(doc: &mut SemanticDoc, texts: &[&str]) {
    let bi = box_index(doc);
    let sec = doc.sections.get_mut(0).unwrap();
    let Block::Table(t) = &mut sec.blocks[bi] else {
        unreachable!()
    };
    let cell = &mut t.cells[0];
    let mut rebuilt = texts.iter().map(|s| {
        Block::Paragraph(Paragraph {
            runs: vec![Run {
                char_shape: 0,
                content: vec![Inline::Text((*s).into())],
                ..Default::default()
            }],
            dirty: Dirty(true),
            ..Default::default()
        })
    });
    let mut blocks = Vec::new();
    for b in std::mem::take(&mut cell.blocks) {
        match b {
            Block::Paragraph(_) => blocks.extend(rebuilt.next()),
            other => blocks.push(other),
        }
    }
    blocks.extend(rebuilt);
    cell.blocks = blocks;
    cell.dirty.mark();
    t.dirty.mark();
    sec.dirty.mark();
}

fn assert_one_verbatim_nested_table(src: &[u8], out: &[u8]) {
    let before = parse_semantic(src).unwrap();
    let after = parse_semantic(out).unwrap();
    let (xml0, xml1) = (section0_xml(src), section0_xml(out));
    assert_eq!(
        xml1.matches("<hp:tbl ").count(),
        xml0.matches("<hp:tbl ").count(),
        "table count in the section XML must not grow"
    );
    assert_eq!(
        top_level_tables(&after),
        top_level_tables(&before),
        "no table appended at the section end"
    );
    assert_eq!(
        after.sections[0].blocks.len(),
        before.sections[0].blocks.len(),
        "block count unchanged"
    );
    assert_eq!(
        box_index(&after),
        box_index(&before),
        "the box stays at its anchor"
    );
    let nested = nested_tables(&after);
    assert_eq!(
        nested.len(),
        1,
        "the box cell keeps exactly one nested table"
    );
    assert_eq!(
        (nested[0].rows, nested[0].cols),
        (3, 3),
        "nested grid intact"
    );
    let original = nested_table_bytes(src);
    assert_eq!(
        xml1.matches(original.as_str()).count(),
        1,
        "the untouched nested table is written once, byte-verbatim"
    );
    assert!(
        hwp_hwpx::export::validate_open_safety(out).ok,
        "output is open-safe"
    );
}

/// 재현 본체: 칸 글을 비우면 칸이 "프레임"으로 분류가 뒤집힌다 — 그래도 상자는 제자리에서 다시
/// 쓰이고, 중첩 표는 한 번만(원본 바이트 그대로) 남으며, 칸 글은 비워진다.
#[test]
fn emptying_box_cell_text_keeps_one_nested_table() {
    let src = box_fixture(true);
    let mut doc = parse_semantic(&src).unwrap();
    assert!(
        box_of(&doc).frame_inner().is_none(),
        "precondition: text beside the nested table — a normal box"
    );
    assert!(box_cell_text(&doc).contains(BOX_NOTE));

    set_box_cell_text(&mut doc, &[""]);
    assert!(
        box_of(&doc).frame_inner().is_some(),
        "precondition: the edit flips the box into a frame-shaped table"
    );
    let out = serialize(&doc).unwrap();

    assert_one_verbatim_nested_table(&src, &out);
    let after = parse_semantic(&out).unwrap();
    let text = box_cell_text(&after);
    assert!(
        !text.contains(BOX_NOTE) && !text.contains(BOX_SOURCE),
        "the box cell's own text is cleared, got {text:?}"
    );
    assert!(
        !after.plain_text().contains(BOX_NOTE),
        "the old text is not left anywhere (no stale original)"
    );
}

/// 글이 있는 run 으로 바꿔도 같다(분류는 뒤집히지 않는 경로): 새 글 한 번 · 중첩 표 한 번(원본 바이트).
#[test]
fn replacing_box_cell_text_keeps_one_nested_table() {
    let src = box_fixture(true);
    let mut doc = parse_semantic(&src).unwrap();
    set_box_cell_text(&mut doc, &[MARKER]);
    let out = serialize(&doc).unwrap();

    assert_one_verbatim_nested_table(&src, &out);
    let after = parse_semantic(&out).unwrap();
    assert_eq!(after.plain_text().matches(MARKER).count(), 1);
    assert!(!after.plain_text().contains(BOX_SOURCE));
}

/// 편집 없는 왕복은 여전히 섹션 XML byte-verbatim.
#[test]
fn box_fixture_noedit_export_is_verbatim() {
    let src = box_fixture(true);
    let doc = parse_semantic(&src).unwrap();
    let out = serialize(&doc).unwrap();
    assert_eq!(section0_xml(&out), section0_xml(&src));
}
