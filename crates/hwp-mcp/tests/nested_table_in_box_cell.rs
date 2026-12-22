//! 상자(1×1 표) 칸 안 중첩 표 — Intent 레인(공유 `apply_intent` → `export_bytes`) 끝까지의 회귀 가드.
//! wasm/데스크톱 셸이 쓰는 그 경로로, 칸 글을 고치거나 비우는 편집 명령 여럿과 그 반대 방향의
//! 분류 뒤집힘(프레임의 내부 표를 한 줄로 줄임)에서 표가 문서 끝에 한 벌 더 생기지 않아야 한다.
//! 모델 수준 시험과 원인 설명은 `crates/hwp-hwpx/tests/nested_table_in_box_cell.rs`.

use hwp_hwpx::parse::parse_semantic;
use hwp_mcp::{apply_intent, export_bytes, open_bytes, Intent, Session};
use hwp_model::prelude::*;

const BOX_NOTE: &str = "상자 안 설명 글";
const BOX_SOURCE: &str = "상자 아래 출처 글";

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

fn runs(json: &str) -> Vec<hwp_ops::RunSpec> {
    serde_json::from_str(json).unwrap()
}

/// Open `src`, apply `intents` in order, export.
fn edit_and_export(src: &[u8], intents: Vec<Intent>) -> Vec<u8> {
    let mut session = Session::default();
    open_bytes(&mut session, src, "nested-table-in-box-cell.hwpx").expect("open");
    for it in intents {
        apply_intent(&mut session, it).expect("intent applies");
    }
    export_bytes(&session).expect("export")
}

/// Table counts (section XML `<hp:tbl` · top-level) and the box cell's nested-table count.
fn shape(bytes: &[u8]) -> (usize, usize, usize) {
    let doc = parse_semantic(bytes).unwrap();
    (
        section0_xml(bytes).matches("<hp:tbl ").count(),
        top_level_tables(&doc),
        nested_tables(&doc).len(),
    )
}

/// 칸 글을 고치는 편집 명령 여럿 — 빈 run · 공백 run · 빈 runs · 글 run · SetTableCell 빈 글/글.
/// 어느 것도 표 수를 늘리지 않고, 중첩 표는 한 번(원본 바이트 그대로) 남으며, 상자의 옛 글은 사라진다.
#[test]
fn box_cell_text_edits_never_duplicate_the_nested_table() {
    let src = box_fixture(true);
    let before = parse_semantic(&src).unwrap();
    let bi = box_index(&before);
    let original_nested = nested_table_bytes(&src);
    let base = shape(&src);
    assert_eq!(base.2, 1, "fixture: one nested table in the box cell");

    let cell_runs = |json: &str| Intent::SetTableCellRuns {
        section: 0,
        index: bi,
        row: 0,
        col: 0,
        runs: runs(json),
        path: None,
        unwrap_fields: None,
    };
    let set_cell = |text: &str| Intent::SetTableCell {
        section: 0,
        index: bi,
        row: 0,
        col: 0,
        text: text.into(),
    };
    let cases: Vec<(&str, Intent, Option<&str>)> = vec![
        (
            "SetTableCellRuns 빈 run",
            cell_runs(r#"[{"text":""}]"#),
            None,
        ),
        (
            "SetTableCellRuns 공백 run",
            cell_runs(r#"[{"text":" "}]"#),
            None,
        ),
        ("SetTableCellRuns 빈 runs", cell_runs("[]"), None),
        (
            "SetTableCellRuns 글 run",
            cell_runs(r#"[{"text":"상자칸새글"}]"#),
            Some("상자칸새글"),
        ),
        ("SetTableCell 빈 글", set_cell(""), None),
        (
            "SetTableCell 글",
            set_cell("상자칸새글"),
            Some("상자칸새글"),
        ),
    ];
    for (name, intent, marker) in cases {
        let out = edit_and_export(&src, vec![intent]);
        assert_eq!(shape(&out), base, "{name}: table counts unchanged");
        let after = parse_semantic(&out).unwrap();
        assert_eq!(box_index(&after), bi, "{name}: box stays at its anchor");
        assert_eq!(
            section0_xml(&out).matches(original_nested.as_str()).count(),
            1,
            "{name}: the nested table is written once, byte-verbatim"
        );
        let text = after.plain_text();
        assert!(
            !text.contains(BOX_NOTE) && !text.contains(BOX_SOURCE),
            "{name}: the box cell's old text is gone"
        );
        if let Some(m) = marker {
            assert_eq!(text.matches(m).count(), 1, "{name}: new text once");
            assert!(
                box_cell_text(&after).contains(m),
                "{name}: new text in the box cell"
            );
        }
        assert!(
            hwp_hwpx::export::validate_open_safety(&out).ok,
            "{name}: open-safe"
        );
    }
}

/// 반대 방향: 글 없는 프레임(상자 칸에 중첩 표 하나뿐)의 내부 표를 한 줄로 줄이면 분류가 다시 일반
/// 표로 뒤집힌다. 그래도 줄 삭제는 제자리에 반영되고 표가 끝에 덧붙지 않아야 한다.
#[test]
fn shrinking_a_frame_inner_table_to_one_row_does_not_duplicate() {
    let src = box_fixture(false);
    let before = parse_semantic(&src).unwrap();
    let bi = box_index(&before);
    assert!(
        box_of(&before).frame_inner().is_some(),
        "fixture: a bare frame"
    );
    let base = shape(&src);

    let out = edit_and_export(
        &src,
        vec![Intent::TableDeleteRows {
            section: 0,
            index: bi,
            at: 1,
            count: 2,
            path: None,
        }],
    );
    assert_eq!(shape(&out), base, "table counts unchanged");
    let after = parse_semantic(&out).unwrap();
    assert_eq!(box_index(&after), bi, "box stays at its anchor");
    assert_eq!(
        nested_tables(&after)[0].rows,
        1,
        "the row deletion reached the file"
    );
    assert!(hwp_hwpx::export::validate_open_safety(&out).ok, "open-safe");
}
