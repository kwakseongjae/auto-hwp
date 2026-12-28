//! 중첩 표와 바깥 표 편집이 같은 세션에서 겹칠 때의 상호작용 회귀 가드.
//!
//! 검수 지적 1(지오메트리 · 행 삭제 · 바깥 칸 문단 글자 서식)이 중첩 표 경로 편집과
//! 겹쳐도 바깥 편집과 중첩 표 편집이 모두 파일에 남고 표가 복제되지 않음을 확인한다.

use hwp_hwpx::parse::parse_semantic;
use hwp_mcp::{apply_intent, export_bytes, open_bytes, Intent, Session};
use hwp_model::prelude::*;

const BOX_NOTE: &str = "상자 안 설명 글";
const BOX_SOURCE: &str = "상자 아래 출처 글";
const ROW2_TEXT: &str = "바깥 둘째 행 글";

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

fn text_para(id: u32, text: &str) -> String {
    format!(
        "<hp:p id=\"{id}\" paraPrIDRef=\"0\" styleIDRef=\"0\" pageBreak=\"0\" columnBreak=\"0\" merged=\"0\"><hp:run charPrIDRef=\"0\"><hp:t>{text}</hp:t></hp:run></hp:p>"
    )
}

fn first_table_holder_range(sec_xml: &str) -> (usize, usize) {
    let ti = sec_xml.find("<hp:tbl").expect("a top-level table");
    let ps = sec_xml[..ti].rfind("<hp:p ").expect("table holder <hp:p>");
    let tclose = sec_xml[ti..].find("</hp:tbl>").expect("table close") + ti + "</hp:tbl>".len();
    let pe = sec_xml[tclose..].find("</hp:p>").expect("holder close") + tclose + "</hp:p>".len();
    (ps, pe)
}

/// 1×1 상자 표 칸 안에 첫째 최상위 표(3×3)를 넣고, 앞뒤로 글 문단을 둔다.
fn wrap_first_table_in_box(sec_xml: &str) -> String {
    let (ps, pe) = first_table_holder_range(sec_xml);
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
    out.push_str(&text_para(4000000101, BOX_NOTE));
    out.push_str(holder);
    out.push_str(&text_para(4000000102, BOX_SOURCE));
    out.push_str(outer_close);
    out.push_str(&sec_xml[pe..]);
    out
}

/// 2×1 바깥 표: (0,0) 칸에 첫째 최상위 표(3×3)를 중첩하고, (1,0) 칸에 글 문단을 둔다.
fn wrap_first_table_in_two_row_outer(sec_xml: &str) -> String {
    let (ps, pe) = first_table_holder_range(sec_xml);
    let holder = &sec_xml[ps..pe];
    let row0_open = concat!(
        "<hp:p id=\"4000000099\" paraPrIDRef=\"3\" styleIDRef=\"0\" pageBreak=\"0\" columnBreak=\"0\" merged=\"0\">",
        "<hp:run charPrIDRef=\"0\">",
        "<hp:tbl id=\"1137199999\" zOrder=\"0\" numberingType=\"TABLE\" textWrap=\"TOP_AND_BOTTOM\" textFlow=\"BOTH_SIDES\" lock=\"0\" dropcapstyle=\"None\" pageBreak=\"CELL\" repeatHeader=\"1\" rowCnt=\"2\" colCnt=\"1\" cellSpacing=\"0\" borderFillIDRef=\"3\" noAdjust=\"0\">",
        "<hp:sz width=\"19029\" widthRelTo=\"ABSOLUTE\" height=\"11657\" heightRelTo=\"ABSOLUTE\" protect=\"0\"/>",
        "<hp:pos treatAsChar=\"0\" affectLSpacing=\"0\" flowWithText=\"1\" allowOverlap=\"0\" holdAnchorAndSO=\"0\" vertRelTo=\"PARA\" horzRelTo=\"COLUMN\" vertAlign=\"TOP\" horzAlign=\"LEFT\" vertOffset=\"0\" horzOffset=\"0\"/>",
        "<hp:outMargin left=\"0\" right=\"0\" top=\"0\" bottom=\"0\"/>",
        "<hp:inMargin left=\"0\" right=\"0\" top=\"0\" bottom=\"0\"/>",
        "<hp:tr>",
        "<hp:tc name=\"\" header=\"0\" hasMargin=\"0\" protect=\"0\" editable=\"0\" dirty=\"0\" borderFillIDRef=\"3\">",
        "<hp:subList id=\"\" textDirection=\"HORIZONTAL\" lineWrap=\"BREAK\" vertAlign=\"CENTER\" linkListIDRef=\"0\" linkListNextIDRef=\"0\" textWidth=\"0\" textHeight=\"0\" hasTextRef=\"0\" hasNumRef=\"0\">",
    );
    let between_rows = concat!(
        "</hp:subList>",
        "<hp:cellAddr colAddr=\"0\" rowAddr=\"0\"/>",
        "<hp:cellSpan colSpan=\"1\" rowSpan=\"1\"/>",
        "<hp:cellSz width=\"19029\" height=\"8657\"/>",
        "<hp:cellMargin left=\"0\" right=\"0\" top=\"0\" bottom=\"0\"/>",
        "</hp:tc></hp:tr>",
        "<hp:tr>",
        "<hp:tc name=\"\" header=\"0\" hasMargin=\"0\" protect=\"0\" editable=\"0\" dirty=\"0\" borderFillIDRef=\"3\">",
        "<hp:subList id=\"\" textDirection=\"HORIZONTAL\" lineWrap=\"BREAK\" vertAlign=\"CENTER\" linkListIDRef=\"0\" linkListNextIDRef=\"0\" textWidth=\"0\" textHeight=\"0\" hasTextRef=\"0\" hasNumRef=\"0\">",
    );
    let row1_close = concat!(
        "</hp:subList>",
        "<hp:cellAddr colAddr=\"0\" rowAddr=\"1\"/>",
        "<hp:cellSpan colSpan=\"1\" rowSpan=\"1\"/>",
        "<hp:cellSz width=\"19029\" height=\"3000\"/>",
        "<hp:cellMargin left=\"0\" right=\"0\" top=\"0\" bottom=\"0\"/>",
        "</hp:tc></hp:tr></hp:tbl>",
        "<hp:t></hp:t></hp:run></hp:p>",
    );
    let mut out = String::with_capacity(sec_xml.len() + 2000);
    out.push_str(&sec_xml[..ps]);
    out.push_str(row0_open);
    out.push_str(holder);
    out.push_str(between_rows);
    out.push_str(&text_para(4000000103, ROW2_TEXT));
    out.push_str(row1_close);
    out.push_str(&sec_xml[pe..]);
    out
}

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

fn box_fixture() -> Vec<u8> {
    let src = showcase();
    let sec = wrap_first_table_in_box(&section0_xml(&src));
    repackage_section0(&src, &sec)
}

fn two_row_outer_fixture() -> Vec<u8> {
    let src = showcase();
    let sec = wrap_first_table_in_two_row_outer(&section0_xml(&src));
    repackage_section0(&src, &sec)
}

/// 중첩 표를 직접 품은 최상위 표의 블록 인덱스.
fn outer_index(doc: &SemanticDoc) -> usize {
    doc.sections[0]
        .blocks
        .iter()
        .position(|b| {
            matches!(b, Block::Table(t)
                if t.cells.iter().any(|c| c.blocks.iter().any(|b| matches!(b, Block::Table(_)))))
        })
        .expect("outer table holding a nested table exists")
}

fn outer_of(doc: &SemanticDoc) -> &Table {
    let Block::Table(t) = &doc.sections[0].blocks[outer_index(doc)] else {
        unreachable!()
    };
    t
}

fn nested_block_index(t: &Table) -> usize {
    t.cells[0]
        .blocks
        .iter()
        .position(|b| matches!(b, Block::Table(_)))
        .expect("nested table block index in (0,0)")
}

fn nested_tables(doc: &SemanticDoc) -> Vec<&Table> {
    outer_of(doc).cells[0]
        .blocks
        .iter()
        .filter_map(|b| match b {
            Block::Table(t) => Some(t),
            Block::Paragraph(_) => None,
        })
        .collect()
}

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

fn runs(json: &str) -> Vec<hwp_ops::RunSpec> {
    serde_json::from_str(json).unwrap()
}

fn edit_and_export(src: &[u8], intents: Vec<Intent>) -> Vec<u8> {
    let mut session = Session::default();
    open_bytes(&mut session, src, "nested-table-edit-interplay.hwpx").expect("open");
    for it in intents {
        apply_intent(&mut session, it).expect("intent applies");
    }
    export_bytes(&session).expect("export")
}

fn shape(bytes: &[u8]) -> (usize, usize, usize) {
    let doc = parse_semantic(bytes).unwrap();
    (
        section0_xml(bytes).matches("<hp:tbl ").count(),
        top_level_tables(&doc),
        nested_tables(&doc).len(),
    )
}

/// 바깥 표 `<hp:tbl …>…</hp:tbl>` 조각 안 첫 번째 `<hp:sz …/>` 태그 문자열.
fn outer_sz_tag(bytes: &[u8]) -> String {
    let doc = parse_semantic(bytes).unwrap();
    let (s0, e0) = outer_of(&doc).src_span.expect("outer table span");
    let xml = section0_xml(bytes);
    let tbl = &xml[s0..e0];
    let i = tbl.find("<hp:sz ").expect("outer <hp:sz>");
    let j = i + tbl[i..].find('>').expect("close >") + 1;
    tbl[i..j].to_string()
}

/// [검수 지적 1 · 상] 1×1 상자에서 중첩 표 칸을 경로로 편집한 뒤 바깥 상자 열 너비 변경:
/// 바깥 표의 폭과 중첩 표 칸 편집이 모두 저장 결과에 남아야 한다.
#[test]
fn nested_cell_edit_then_outer_col_widths_survives() {
    let src = box_fixture();
    let before = parse_semantic(&src).unwrap();
    let bi = outer_index(&before);
    let nbi = nested_block_index(outer_of(&before));
    let base = shape(&src);

    // 열이 하나면 비율이 폭을 바꾸지 않는다 — 표를 다시 쓰는 길은 같다.
    let width = outer_of(&before).own_width().expect("outer width");
    let out = edit_and_export(
        &src,
        vec![
            Intent::SetTableCellRuns {
                section: 0,
                index: bi,
                row: 0,
                col: 0,
                runs: runs(r#"[{"text":"중첩너비공존"}]"#),
                path: Some(vec![
                    hwp_ops::CellStep {
                        block: bi,
                        row: 0,
                        col: 0,
                    },
                    hwp_ops::CellStep {
                        block: nbi,
                        row: 0,
                        col: 0,
                    },
                ]),
                unwrap_fields: None,
            },
            Intent::SetTableColWidths {
                section: 0,
                index: bi,
                widths: vec![24_000],
            },
        ],
    );

    assert_eq!(shape(&out), base, "table counts unchanged (no duplication)");
    let sz = outer_sz_tag(&out);
    assert!(
        sz.contains(&format!("width=\"{width}\"")),
        "the outer table keeps its width: got {sz}"
    );
    let after = parse_semantic(&out).unwrap();
    assert_eq!(
        outer_of(&after).col_widths,
        vec![width],
        "outer col_widths round-tripped"
    );
    assert_eq!(
        after.plain_text().matches("중첩너비공존").count(),
        1,
        "nested cell edit survived once"
    );
    assert!(hwp_hwpx::export::validate_open_safety(&out).ok, "open-safe");
    assert!(
        hwp_hwpx::export::validate_synthesis_safety(&out).ok,
        "synthesis-safe"
    );
}

/// [검수 지적 1 · 상] 1×1 상자에서 중첩 표 칸을 경로로 편집한 뒤 바깥 상자 행 높이 변경:
/// 바깥 표 `<hp:sz height>` 와 중첩 표 칸 편집이 모두 저장 결과에 남아야 한다.
#[test]
fn nested_cell_edit_then_outer_row_heights_survives() {
    let src = box_fixture();
    let before = parse_semantic(&src).unwrap();
    let bi = outer_index(&before);
    let nbi = nested_block_index(outer_of(&before));
    let base = shape(&src);

    let new_height = 12_000;
    let out = edit_and_export(
        &src,
        vec![
            Intent::SetTableCellRuns {
                section: 0,
                index: bi,
                row: 0,
                col: 0,
                runs: runs(r#"[{"text":"중첩높이공존"}]"#),
                path: Some(vec![
                    hwp_ops::CellStep {
                        block: bi,
                        row: 0,
                        col: 0,
                    },
                    hwp_ops::CellStep {
                        block: nbi,
                        row: 0,
                        col: 0,
                    },
                ]),
                unwrap_fields: None,
            },
            Intent::SetTableRowHeights {
                section: 0,
                index: bi,
                heights: vec![new_height],
            },
        ],
    );

    assert_eq!(shape(&out), base, "table counts unchanged (no duplication)");
    let sz = outer_sz_tag(&out);
    assert!(
        sz.contains(&format!("height=\"{new_height}\"")),
        "outer table <hp:sz height> must reflect SetTableRowHeights: got {sz}"
    );
    let after = parse_semantic(&out).unwrap();
    assert_eq!(
        after.plain_text().matches("중첩높이공존").count(),
        1,
        "nested cell edit survived once"
    );
    assert!(hwp_hwpx::export::validate_open_safety(&out).ok, "open-safe");
    assert!(
        hwp_hwpx::export::validate_synthesis_safety(&out).ok,
        "synthesis-safe"
    );
}

/// [지적 1-1] 2×1 바깥 표의 (0,0) 칸에 중첩 표가 있고 (1,0) 칸에 글이 있을 때,
/// 중첩 표 칸을 편집한 뒤 바깥 1행을 삭제하면 삭제(남은 행 수=1)와 중첩 표 편집이 모두 반영되어야 한다.
#[test]
fn nested_cell_edit_then_outer_delete_row_reflects_both() {
    let src = two_row_outer_fixture();
    let before = parse_semantic(&src).unwrap();
    let bi = outer_index(&before);
    assert_eq!(outer_of(&before).rows, 2, "precondition: 2x1 outer table");
    let nbi = nested_block_index(outer_of(&before));
    let base = shape(&src);

    let out = edit_and_export(
        &src,
        vec![
            Intent::SetTableCellRuns {
                section: 0,
                index: bi,
                row: 0,
                col: 0,
                runs: runs(r#"[{"text":"중첩행삭제공존"}]"#),
                path: Some(vec![
                    hwp_ops::CellStep {
                        block: bi,
                        row: 0,
                        col: 0,
                    },
                    hwp_ops::CellStep {
                        block: nbi,
                        row: 0,
                        col: 0,
                    },
                ]),
                unwrap_fields: None,
            },
            Intent::TableDeleteRows {
                section: 0,
                index: bi,
                at: 1,
                count: 1,
                path: None,
            },
        ],
    );

    assert_eq!(shape(&out), base, "table counts unchanged (no duplication)");
    let after = parse_semantic(&out).unwrap();
    assert_eq!(
        outer_of(&after).rows,
        1,
        "outer row 1 deletion must reach the file"
    );
    assert!(
        !after.plain_text().contains(ROW2_TEXT),
        "deleted row 1 text must be gone"
    );
    assert_eq!(
        after.plain_text().matches("중첩행삭제공존").count(),
        1,
        "nested cell edit inside surviving row 0 must reach the file"
    );
    assert!(hwp_hwpx::export::validate_open_safety(&out).ok, "open-safe");
    assert!(
        hwp_hwpx::export::validate_synthesis_safety(&out).ok,
        "synthesis-safe"
    );
}

/// [지적 1-1 대조] 2×1 바깥 표에서 중첩 표는 건드리지 않고 바깥 1행만 삭제하면
/// 남은 행 수는 1이고, 편집하지 않은 중첩 표는 원본 바이트 그대로 한 번 남는다.
#[test]
fn outer_delete_row_keeps_untouched_nested_table_verbatim() {
    let src = two_row_outer_fixture();
    let before = parse_semantic(&src).unwrap();
    let bi = outer_index(&before);
    let original_nested = nested_table_bytes(&src);
    let base = shape(&src);

    let out = edit_and_export(
        &src,
        vec![Intent::TableDeleteRows {
            section: 0,
            index: bi,
            at: 1,
            count: 1,
            path: None,
        }],
    );

    assert_eq!(shape(&out), base, "table counts unchanged (no duplication)");
    let after = parse_semantic(&out).unwrap();
    assert_eq!(outer_of(&after).rows, 1, "outer row 1 deleted");
    assert_eq!(
        section0_xml(&out).matches(original_nested.as_str()).count(),
        1,
        "untouched nested table stays byte-verbatim once"
    );
    assert!(hwp_hwpx::export::validate_open_safety(&out).ok, "open-safe");
    assert!(
        hwp_hwpx::export::validate_synthesis_safety(&out).ok,
        "synthesis-safe"
    );
}

/// [지적 1-3] 1×1 상자 칸 글 문단에 SetCharFmt / SetRunCharFmt 로 글자 서식을 바꾸고
/// 중첩 표 칸도 함께 편집했을 때 서식 변경과 중첩 표 편집이 모두 파일에 남아야 한다.
#[test]
fn outer_cell_char_fmt_and_nested_cell_edit_both_survive() {
    let src = box_fixture();
    let before = parse_semantic(&src).unwrap();
    let bi = outer_index(&before);
    let nbi = nested_block_index(outer_of(&before));
    let base = shape(&src);

    let first_para_bold = |doc: &SemanticDoc| -> bool {
        let Block::Paragraph(p) = &outer_of(doc).cells[0].blocks[0] else {
            panic!("expected leading text paragraph in box cell");
        };
        p.runs
            .iter()
            .any(|r| doc.char_shapes.get(r.char_shape).is_some_and(|s| s.bold))
    };
    assert!(
        !first_para_bold(&before),
        "precondition: box note paragraph starts non-bold"
    );

    // Case 1: SetCharFmt (whole cell paragraphs bold) + nested cell edit
    let out_full = edit_and_export(
        &src,
        vec![
            Intent::SetCharFmt {
                section: 0,
                block: bi,
                cell: Some((0, 0)),
                bold: Some(true),
                italic: None,
                size_pt: None,
                font: None,
            },
            Intent::SetTableCellRuns {
                section: 0,
                index: bi,
                row: 0,
                col: 0,
                runs: runs(r#"[{"text":"중첩서식공존"}]"#),
                path: Some(vec![
                    hwp_ops::CellStep {
                        block: bi,
                        row: 0,
                        col: 0,
                    },
                    hwp_ops::CellStep {
                        block: nbi,
                        row: 0,
                        col: 0,
                    },
                ]),
                unwrap_fields: None,
            },
        ],
    );
    assert_eq!(shape(&out_full), base, "SetCharFmt: table counts unchanged");
    let after_full = parse_semantic(&out_full).unwrap();
    assert!(
        first_para_bold(&after_full),
        "SetCharFmt bold on outer box paragraph must survive in exported HWPX"
    );
    assert_eq!(
        after_full.plain_text().matches("중첩서식공존").count(),
        1,
        "SetCharFmt: nested cell edit survived once"
    );
    assert!(
        hwp_hwpx::export::validate_open_safety(&out_full).ok,
        "SetCharFmt: open-safe"
    );
    assert!(
        hwp_hwpx::export::validate_synthesis_safety(&out_full).ok,
        "SetCharFmt: synthesis-safe"
    );

    // Case 2: SetRunCharFmt (range bold+italic) + nested cell edit
    let out_range = edit_and_export(
        &src,
        vec![
            Intent::SetRunCharFmt {
                section: 0,
                block: bi,
                cell: Some((0, 0)),
                start: 0,
                end: 2,
                bold: Some(true),
                italic: Some(true),
            },
            Intent::SetTableCellRuns {
                section: 0,
                index: bi,
                row: 0,
                col: 0,
                runs: runs(r#"[{"text":"중첩부분서식공존"}]"#),
                path: Some(vec![
                    hwp_ops::CellStep {
                        block: bi,
                        row: 0,
                        col: 0,
                    },
                    hwp_ops::CellStep {
                        block: nbi,
                        row: 0,
                        col: 0,
                    },
                ]),
                unwrap_fields: None,
            },
        ],
    );
    assert_eq!(
        shape(&out_range),
        base,
        "SetRunCharFmt: table counts unchanged"
    );
    let after_range = parse_semantic(&out_range).unwrap();
    assert!(
        first_para_bold(&after_range),
        "SetRunCharFmt bold on outer box paragraph must survive in exported HWPX"
    );
    assert_eq!(
        after_range.plain_text().matches("중첩부분서식공존").count(),
        1,
        "SetRunCharFmt: nested cell edit survived once"
    );
    assert!(
        hwp_hwpx::export::validate_open_safety(&out_range).ok,
        "SetRunCharFmt: open-safe"
    );
    assert!(
        hwp_hwpx::export::validate_synthesis_safety(&out_range).ok,
        "SetRunCharFmt: synthesis-safe"
    );
}
