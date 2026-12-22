//! #479 — 중첩 표 셀 편집 · 중첩 블록 삭제가 HWPX 저장(`toHwpx`)에 반영되는가.
//!
//! 증상(수정 전):
//! 1. 바깥 표의 한 칸 안에 든 중첩 표의 칸을 고친 뒤, 같은 바깥 표의 다른 칸을 고치고
//!    내보내면 중첩 표 편집이 사라진다(`build_table_patch` 가 `c.dirty` 인 바깥 칸만 고쳐
//!    중첩 내용만 dirty 인 바깥 칸을 건너뜀).
//! 2. `DeleteNestedBlock` 으로 칸 안 표를 지우고 내보내면 다시 열 때 되살아난다
//!    (`delete_nested_block` 이 `sec.dirty` 를 찍지 않고, `patch_cell_xml` 도 남은 블록만
//!    보아 본문 변경을 놓침).
//!
//! 모든 픽스처는 `Skeleton.hwpx` 위에 XML 을 합성해 만든다(외부 문서 의존 없음).

use hwp_hwpx::package::Package;
use hwp_hwpx::parse::parse_semantic;
use hwp_mcp::{apply_intent, export_bytes, open_bytes, Intent, Session};
use hwp_model::prelude::*;
use hwp_ops::{CellStep, RunSpec};
use std::io::{Cursor, Write};

const SKELETON: &[u8] = include_bytes!("../../../corpus/hwpx/Skeleton.hwpx");

fn section0_xml(bytes: &[u8]) -> String {
    let pkg = Package::open(bytes).expect("open hwpx package");
    String::from_utf8(pkg.read_part("Contents/section0.xml").expect("section0")).expect("utf8")
}

fn header_xml(bytes: &[u8]) -> String {
    let pkg = Package::open(bytes).expect("open hwpx package");
    String::from_utf8(pkg.read_part("Contents/header.xml").expect("header")).expect("utf8")
}

fn repackage_parts(base: &[u8], new_header: Option<&str>, new_sec0: Option<&str>) -> Vec<u8> {
    let mut zin = zip::ZipArchive::new(Cursor::new(base.to_vec())).expect("zip open");
    let names: Vec<String> = (0..zin.len())
        .map(|i| zin.by_index(i).expect("entry").name().to_string())
        .collect();
    let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    for (i, name) in names.iter().enumerate() {
        if name == "Contents/header.xml" {
            if let Some(h) = new_header {
                out.start_file(name, opts).expect("start header");
                out.write_all(h.as_bytes()).expect("write header");
                continue;
            }
        } else if name == "Contents/section0.xml" {
            if let Some(s) = new_sec0 {
                out.start_file(name, opts).expect("start section0");
                out.write_all(s.as_bytes()).expect("write section0");
                continue;
            }
        }
        let raw = zin.by_index_raw(i).expect("raw entry");
        out.raw_copy_file(raw).expect("raw copy");
    }
    out.finish().expect("finish zip").into_inner()
}

fn repackage_section0(base: &[u8], new_sec0: &str) -> Vec<u8> {
    repackage_parts(base, None, Some(new_sec0))
}

fn inject_into_skeleton(body_xml: &str) -> Vec<u8> {
    let base = section0_xml(SKELETON);
    let close = base.rfind("</hs:sec>").expect("skeleton </hs:sec>");
    let mut sec = String::with_capacity(base.len() + body_xml.len());
    sec.push_str(&base[..close]);
    sec.push_str(body_xml);
    sec.push_str(&base[close..]);
    repackage_section0(SKELETON, &sec)
}

fn para_xml(id: u64, text: &str, with_lineseg: bool, width: i32) -> String {
    let ls = if with_lineseg {
        format!(
            r#"<hp:linesegarray><hp:lineseg textpos="0" vertpos="0" vertsize="1000" horzpos="0" horzsize="{}"/></hp:linesegarray>"#,
            (width - 1020).max(1000)
        )
    } else {
        String::new()
    };
    format!(
        r#"<hp:p id="{id}" paraPrIDRef="0" styleIDRef="0" pageBreak="0" columnBreak="0" merged="0"><hp:run charPrIDRef="0"><hp:t>{text}</hp:t></hp:run>{ls}</hp:p>"#
    )
}

fn cell_xml(row: usize, col: usize, width: i32, height: i32, bf: &str, sublist: &str) -> String {
    format!(
        r#"<hp:tc name="" header="0" hasMargin="0" protect="0" editable="0" dirty="0" borderFillIDRef="{bf}"><hp:subList id="" textDirection="HORIZONTAL" lineWrap="BREAK" vertAlign="CENTER" linkListIDRef="0" linkListNextIDRef="0" textWidth="0" textHeight="0" hasTextRef="0" hasNumRef="0">{sublist}</hp:subList><hp:cellAddr colAddr="{col}" rowAddr="{row}"/><hp:cellSpan colSpan="1" rowSpan="1"/><hp:cellSz width="{width}" height="{height}"/><hp:cellMargin left="510" right="510" top="141" bottom="141"/></hp:tc>"#
    )
}

fn table_xml(id: u64, rows: usize, cols: usize, width: i32, height: i32, trs: &str) -> String {
    format!(
        r#"<hp:tbl id="{id}" zOrder="0" numberingType="TABLE" textWrap="TOP_AND_BOTTOM" textFlow="BOTH_SIDES" lock="0" dropcapstyle="None" pageBreak="CELL" repeatHeader="0" rowCnt="{rows}" colCnt="{cols}" cellSpacing="0" borderFillIDRef="1" noAdjust="0"><hp:sz width="{width}" widthRelTo="ABSOLUTE" height="{height}" heightRelTo="ABSOLUTE" protect="0"/><hp:pos treatAsChar="1" affectLSpacing="0" flowWithText="1" allowOverlap="0" holdAnchorAndSO="0" vertRelTo="PARA" horzRelTo="COLUMN" vertAlign="TOP" horzAlign="LEFT" vertOffset="0" horzOffset="0"/><hp:outMargin left="0" right="0" top="0" bottom="0"/><hp:inMargin left="0" right="0" top="0" bottom="0"/>{trs}</hp:tbl>"#
    )
}

fn holder_para(id: u64, tbl: &str) -> String {
    format!(
        r#"<hp:p id="{id}" paraPrIDRef="0" styleIDRef="0" pageBreak="0" columnBreak="0" merged="0"><hp:run charPrIDRef="0">{tbl}<hp:t></hp:t></hp:run></hp:p>"#
    )
}

/// 2×2 바깥 표의 (1,1) 칸에 글 문단 + 2×2 중첩 표를 넣은 합성 HWPX.
/// `host_bf` 로 호스트 칸의 `borderFillIDRef` 를 지정한다.
fn nested_1level_fixture_with_host_bf(
    with_lineseg: bool,
    host_has_para: bool,
    host_bf: &str,
) -> Vec<u8> {
    let inner_trs = format!(
        "<hp:tr>{}{}</hp:tr><hp:tr>{}{}</hp:tr>",
        cell_xml(
            0,
            0,
            4000,
            1200,
            "1",
            &para_xml(301, "IN-00", with_lineseg, 4000)
        ),
        cell_xml(
            0,
            1,
            4000,
            1200,
            "1",
            &para_xml(302, "IN-01", with_lineseg, 4000)
        ),
        cell_xml(
            1,
            0,
            4000,
            1200,
            "1",
            &para_xml(303, "IN-10", with_lineseg, 4000)
        ),
        cell_xml(
            1,
            1,
            4000,
            1200,
            "1",
            &para_xml(304, "IN-11", with_lineseg, 4000)
        ),
    );
    let inner_tbl = table_xml(201, 2, 2, 8000, 2400, &inner_trs);
    let host_sublist = if host_has_para {
        format!(
            "{}{}",
            para_xml(250, "HOST-PARA", with_lineseg, 10000),
            holder_para(251, &inner_tbl)
        )
    } else {
        holder_para(251, &inner_tbl)
    };
    let outer_trs = format!(
        "<hp:tr>{}{}</hp:tr><hp:tr>{}{}</hp:tr>",
        cell_xml(
            0,
            0,
            10000,
            1500,
            "1",
            &para_xml(210, "OUTER-00", with_lineseg, 10000)
        ),
        cell_xml(
            0,
            1,
            10000,
            1500,
            "1",
            &para_xml(211, "OUTER-01", with_lineseg, 10000)
        ),
        cell_xml(
            1,
            0,
            10000,
            3500,
            "1",
            &para_xml(212, "OUTER-10", with_lineseg, 10000)
        ),
        cell_xml(1, 1, 10000, 3500, host_bf, &host_sublist),
    );
    let outer_tbl = table_xml(200, 2, 2, 20000, 5000, &outer_trs);
    inject_into_skeleton(&holder_para(199, &outer_tbl))
}

/// 2×2 바깥 표의 (1,1) 칸에 글 문단 + 2×2 중첩 표를 넣은 합성 HWPX.
fn nested_1level_fixture(with_lineseg: bool, host_has_para: bool) -> Vec<u8> {
    nested_1level_fixture_with_host_bf(with_lineseg, host_has_para, "2")
}

/// 음영(`faceColor="#D9E8FF"`, `id="3"`)이 있는 호스트 칸 픽스처.
/// `breakCellSeparateLine="1"` 과 `hatchColor="#999999"` 를 함께 두어 합성 borderFill 과
/// 구분되도록 한다(재포인팅이 일어나면 `borderFillIDRef` 가 `"3"` 에서 새 ID 로 바뀐다).
fn nested_1level_shaded_host_fixture(with_lineseg: bool, host_has_para: bool) -> Vec<u8> {
    let base = nested_1level_fixture_with_host_bf(with_lineseg, host_has_para, "3");
    let h0 = header_xml(&base);
    let shaded_bf = r##"<hh:borderFill id="3" threeD="0" shadow="0" centerLine="NONE" breakCellSeparateLine="1"><hh:slash type="NONE" Crooked="0" isCounter="0"/><hh:backSlash type="NONE" Crooked="0" isCounter="0"/><hh:leftBorder type="SOLID" width="0.12 mm" color="#000000"/><hh:rightBorder type="SOLID" width="0.12 mm" color="#000000"/><hh:topBorder type="SOLID" width="0.12 mm" color="#000000"/><hh:bottomBorder type="SOLID" width="0.12 mm" color="#000000"/><hh:diagonal type="SOLID" width="0.1 mm" color="#000000"/><hc:fillBrush><hc:winBrush faceColor="#D9E8FF" hatchColor="#999999" alpha="0"/></hc:fillBrush></hh:borderFill>"##;
    let h1 = h0
        .replacen(
            r#"<hh:borderFills itemCnt="2">"#,
            r#"<hh:borderFills itemCnt="3">"#,
            1,
        )
        .replacen(
            "</hh:borderFills>",
            &format!("{shaded_bf}</hh:borderFills>"),
            1,
        );
    assert_ne!(h0, h1, "header.xml must include injected shaded borderFill");
    repackage_parts(&base, Some(&h1), None)
}

/// 2단 중첩 합성 HWPX: 바깥 2×2 → (1,1) → 중간 2×2 → (1,1) → 안쪽 2×2.
fn nested_2level_fixture() -> Vec<u8> {
    let deep_trs = format!(
        "<hp:tr>{}{}</hp:tr><hp:tr>{}{}</hp:tr>",
        cell_xml(
            0,
            0,
            2000,
            1000,
            "1",
            &para_xml(501, "DEEP-00", false, 2000)
        ),
        cell_xml(
            0,
            1,
            2000,
            1000,
            "1",
            &para_xml(502, "DEEP-01", false, 2000)
        ),
        cell_xml(
            1,
            0,
            2000,
            1000,
            "1",
            &para_xml(503, "DEEP-10", false, 2000)
        ),
        cell_xml(
            1,
            1,
            2000,
            1000,
            "1",
            &para_xml(504, "DEEP-11", false, 2000)
        ),
    );
    let deep_tbl = table_xml(402, 2, 2, 4000, 2000, &deep_trs);
    let mid_host_sublist = format!(
        "{}{}",
        para_xml(450, "MID-HOST", false, 5000),
        holder_para(451, &deep_tbl)
    );
    let mid_trs = format!(
        "<hp:tr>{}{}</hp:tr><hp:tr>{}{}</hp:tr>",
        cell_xml(0, 0, 5000, 1200, "1", &para_xml(410, "MID-00", false, 5000)),
        cell_xml(0, 1, 5000, 1200, "1", &para_xml(411, "MID-01", false, 5000)),
        cell_xml(1, 0, 5000, 2600, "1", &para_xml(412, "MID-10", false, 5000)),
        cell_xml(1, 1, 5000, 2600, "1", &mid_host_sublist),
    );
    let mid_tbl = table_xml(401, 2, 2, 10000, 3800, &mid_trs);
    let outer_host_sublist = format!(
        "{}{}",
        para_xml(350, "OUTER-HOST", false, 12000),
        holder_para(351, &mid_tbl)
    );
    let outer_trs = format!(
        "<hp:tr>{}{}</hp:tr><hp:tr>{}{}</hp:tr>",
        cell_xml(
            0,
            0,
            12000,
            1500,
            "1",
            &para_xml(310, "OUTER-00", false, 12000)
        ),
        cell_xml(
            0,
            1,
            12000,
            1500,
            "1",
            &para_xml(311, "OUTER-01", false, 12000)
        ),
        cell_xml(
            1,
            0,
            12000,
            4500,
            "1",
            &para_xml(312, "OUTER-10", false, 12000)
        ),
        cell_xml(1, 1, 12000, 4500, "1", &outer_host_sublist),
    );
    let outer_tbl = table_xml(400, 2, 2, 24000, 6000, &outer_trs);
    inject_into_skeleton(&holder_para(299, &outer_tbl))
}

fn open(bytes: &[u8]) -> Session {
    let mut s = Session::default();
    open_bytes(&mut s, bytes, "synthetic-479.hwpx").expect("open hwpx");
    s
}

fn reopen(s: &Session) -> (Vec<u8>, Session) {
    let bytes = export_bytes(s).expect("export_bytes");
    assert!(
        hwp_hwpx::export::validate_open_safety(&bytes).ok,
        "exported hwpx must be open-safe"
    );
    assert!(
        hwp_hwpx::export::validate_synthesis_safety(&bytes).ok,
        "exported hwpx must be synthesis-safe"
    );
    let s2 = open(&bytes);
    (bytes, s2)
}

fn outer_block(s: &Session) -> usize {
    s.doc.as_ref().unwrap().doc().sections[0]
        .blocks
        .iter()
        .position(|b| matches!(b, Block::Table(_)))
        .expect("outer table block")
}

fn step(block: usize, row: usize, col: usize) -> CellStep {
    CellStep { block, row, col }
}

fn runs_text(s: &Session, path: &[CellStep]) -> String {
    let dto: Vec<hwp_session::CellAddrDto> = path
        .iter()
        .map(|st| hwp_session::CellAddrDto {
            block: st.block,
            row: st.row,
            col: st.col,
        })
        .collect();
    hwp_session::block_runs_path(s.doc.as_ref().unwrap().doc(), 0, &dto)
        .into_iter()
        .map(|r| r.text)
        .collect()
}

fn set_cell(s: &mut Session, path: &[CellStep], text: &str) {
    let first = &path[0];
    let last = path.last().unwrap();
    apply_intent(
        s,
        Intent::SetTableCellRuns {
            section: 0,
            index: first.block,
            row: last.row,
            col: last.col,
            runs: vec![RunSpec {
                text: text.into(),
                ..Default::default()
            }],
            path: (path.len() >= 2).then(|| path.to_vec()),
            unwrap_fields: None,
        },
    )
    .expect("SetTableCellRuns applies");
}

fn delete_nested(s: &mut Session, path: &[CellStep], index: usize) {
    apply_intent(
        s,
        Intent::DeleteNestedBlock {
            section: 0,
            path: path.to_vec(),
            index,
        },
    )
    .expect("DeleteNestedBlock applies");
}

fn find_nested_table_idx(s: &Session, parent_path: &[CellStep]) -> usize {
    let doc = s.doc.as_ref().unwrap().doc();
    let mut blocks = &doc.sections[0].blocks;
    for (i, st) in parent_path.iter().enumerate() {
        let Block::Table(t) = &blocks[st.block] else {
            panic!("step {i} not a table");
        };
        let cell = t
            .cells
            .iter()
            .find(|c| c.active && c.row == st.row && c.col == st.col)
            .expect("active cell");
        blocks = &cell.blocks;
    }
    blocks
        .iter()
        .position(|b| matches!(b, Block::Table(_)))
        .expect("nested table block index")
}

#[test]
fn nested_cell_edit_then_outer_sibling_cell_edit_both_survive_export() {
    let src = nested_1level_fixture(false, true);
    let mut s = open(&src);
    let bi = outer_block(&s);
    let nbi = find_nested_table_idx(&s, &[step(bi, 1, 1)]);
    let nested_00 = [step(bi, 1, 1), step(nbi, 0, 0)];
    let nested_01 = [step(bi, 1, 1), step(nbi, 0, 1)];
    let outer_01 = [step(bi, 0, 1)];
    let outer_00 = [step(bi, 0, 0)];

    // Untouched cell spans before edit (round-trip moat check).
    let orig_xml = section0_xml(&src);
    let untouched_outer_xml = {
        let doc = s.doc.as_ref().unwrap().doc();
        let Block::Table(t) = &doc.sections[0].blocks[bi] else {
            unreachable!()
        };
        let (a, b) = t
            .cells
            .iter()
            .find(|c| c.row == 0 && c.col == 0)
            .unwrap()
            .src_span
            .unwrap();
        orig_xml[a..b].to_string()
    };

    // ① 중첩 표 셀 편집 → ② 같은 바깥 표의 다른 셀 편집
    set_cell(&mut s, &nested_00, "NESTED-EDITED");
    set_cell(&mut s, &outer_01, "OUTER-EDITED");

    assert_eq!(runs_text(&s, &nested_00), "NESTED-EDITED");
    assert_eq!(runs_text(&s, &outer_01), "OUTER-EDITED");

    let (out, s2) = reopen(&s);
    assert_eq!(
        runs_text(&s2, &nested_00),
        "NESTED-EDITED",
        "nested cell edit must survive after editing another outer cell"
    );
    assert_eq!(
        runs_text(&s2, &outer_01),
        "OUTER-EDITED",
        "outer sibling cell edit must survive"
    );
    assert_eq!(runs_text(&s2, &outer_00), "OUTER-00");
    assert_eq!(runs_text(&s2, &nested_01), "IN-01");
    assert_eq!(
        runs_text(&s2, &[step(bi, 1, 1)]),
        runs_text(&s, &[step(bi, 1, 1)])
    );
    assert_eq!(runs_text(&s2, &[step(bi, 1, 1)]).trim(), "HOST-PARA");

    let out_xml = section0_xml(&out);
    assert_eq!(
        out_xml.matches("<hp:tbl ").count(),
        2,
        "no table duplication"
    );
    assert!(
        out_xml.contains(&untouched_outer_xml),
        "untouched outer cell stays byte-verbatim"
    );
}

#[test]
fn outer_sibling_cell_edit_then_nested_cell_edit_both_survive_export() {
    let src = nested_1level_fixture(false, true);
    let mut s = open(&src);
    let bi = outer_block(&s);
    let nbi = find_nested_table_idx(&s, &[step(bi, 1, 1)]);
    let nested_00 = [step(bi, 1, 1), step(nbi, 0, 0)];
    let outer_01 = [step(bi, 0, 1)];

    // 순서를 바꾼 경우: 바깥 표 다른 셀 먼저, 중첩 표 셀 나중
    set_cell(&mut s, &outer_01, "OUTER-FIRST");
    set_cell(&mut s, &nested_00, "NESTED-SECOND");

    let (out, s2) = reopen(&s);
    assert_eq!(runs_text(&s2, &outer_01), "OUTER-FIRST");
    assert_eq!(runs_text(&s2, &nested_00), "NESTED-SECOND");
    assert_eq!(section0_xml(&out).matches("<hp:tbl ").count(), 2);
}

#[test]
fn two_level_nested_cell_edits_and_outer_edits_survive_export() {
    let src = nested_2level_fixture();

    // Case A: 2단 중첩 셀만 편집
    {
        let mut s = open(&src);
        let bi = outer_block(&s);
        let mid_idx = find_nested_table_idx(&s, &[step(bi, 1, 1)]);
        let deep_idx = find_nested_table_idx(&s, &[step(bi, 1, 1), step(mid_idx, 1, 1)]);
        let deep_00 = [step(bi, 1, 1), step(mid_idx, 1, 1), step(deep_idx, 0, 0)];

        set_cell(&mut s, &deep_00, "DEEP-ONLY");
        let (out, s2) = reopen(&s);
        assert_eq!(runs_text(&s2, &deep_00), "DEEP-ONLY");
        assert_eq!(
            runs_text(
                &s2,
                &[step(bi, 1, 1), step(mid_idx, 1, 1), step(deep_idx, 0, 1)]
            ),
            "DEEP-01"
        );
        assert_eq!(section0_xml(&out).matches("<hp:tbl ").count(), 3);
    }

    // Case B: 2단 중첩 → 1단 중첩 → 바깥 표 순으로 모두 편집
    {
        let mut s = open(&src);
        let bi = outer_block(&s);
        let mid_idx = find_nested_table_idx(&s, &[step(bi, 1, 1)]);
        let deep_idx = find_nested_table_idx(&s, &[step(bi, 1, 1), step(mid_idx, 1, 1)]);
        let deep_00 = [step(bi, 1, 1), step(mid_idx, 1, 1), step(deep_idx, 0, 0)];
        let mid_01 = [step(bi, 1, 1), step(mid_idx, 0, 1)];
        let outer_00 = [step(bi, 0, 0)];

        set_cell(&mut s, &deep_00, "DEEP-A");
        set_cell(&mut s, &mid_01, "MID-A");
        set_cell(&mut s, &outer_00, "OUTER-A");

        let (out, s2) = reopen(&s);
        assert_eq!(runs_text(&s2, &deep_00), "DEEP-A");
        assert_eq!(runs_text(&s2, &mid_01), "MID-A");
        assert_eq!(runs_text(&s2, &outer_00), "OUTER-A");
        assert_eq!(runs_text(&s2, &[step(bi, 0, 1)]), "OUTER-01");
        assert_eq!(
            runs_text(&s2, &[step(bi, 1, 1)]),
            runs_text(&s, &[step(bi, 1, 1)])
        );
        assert_eq!(runs_text(&s2, &[step(bi, 1, 1)]).trim(), "OUTER-HOST");
        assert_eq!(
            runs_text(&s2, &[step(bi, 1, 1), step(mid_idx, 1, 1)]).trim(),
            "MID-HOST"
        );
        assert_eq!(section0_xml(&out).matches("<hp:tbl ").count(), 3);
    }

    // Case C: 바깥 표 → 2단 중첩 순 (중간 표는 무편집)
    {
        let mut s = open(&src);
        let bi = outer_block(&s);
        let mid_idx = find_nested_table_idx(&s, &[step(bi, 1, 1)]);
        let deep_idx = find_nested_table_idx(&s, &[step(bi, 1, 1), step(mid_idx, 1, 1)]);
        let deep_10 = [step(bi, 1, 1), step(mid_idx, 1, 1), step(deep_idx, 1, 0)];
        let outer_01 = [step(bi, 0, 1)];

        set_cell(&mut s, &outer_01, "OUTER-C");
        set_cell(&mut s, &deep_10, "DEEP-C");

        let (out, s2) = reopen(&s);
        assert_eq!(runs_text(&s2, &outer_01), "OUTER-C");
        assert_eq!(runs_text(&s2, &deep_10), "DEEP-C");
        assert_eq!(section0_xml(&out).matches("<hp:tbl ").count(), 3);
    }
}

#[test]
fn nested_and_outer_edits_after_undo_export_consistently() {
    let src = nested_1level_fixture(false, true);
    let pristine_xml = section0_xml(&export_bytes(&open(&src)).expect("pristine export"));

    // 중첩 편집 → 바깥 편집 → Undo 1회: 중첩 편집만 남고 바깥은 원복
    {
        let mut s = open(&src);
        let bi = outer_block(&s);
        let nbi = find_nested_table_idx(&s, &[step(bi, 1, 1)]);
        let nested_00 = [step(bi, 1, 1), step(nbi, 0, 0)];
        let outer_01 = [step(bi, 0, 1)];

        set_cell(&mut s, &nested_00, "KEEP-NESTED");
        set_cell(&mut s, &outer_01, "REVERT-OUTER");
        apply_intent(&mut s, Intent::Undo).expect("undo outer");

        let (_, s2) = reopen(&s);
        assert_eq!(runs_text(&s2, &nested_00), "KEEP-NESTED");
        assert_eq!(runs_text(&s2, &outer_01), "OUTER-01");

        apply_intent(&mut s, Intent::Undo).expect("undo nested");
        let (out_all_undone, _) = reopen(&s);
        assert_eq!(
            section0_xml(&out_all_undone),
            pristine_xml,
            "full undo restores byte-identical section XML"
        );
    }

    // 바깥 편집 → 중첩 편집 → Undo 1회: 바깥 편집만 남고 중첩은 원복
    {
        let mut s = open(&src);
        let bi = outer_block(&s);
        let nbi = find_nested_table_idx(&s, &[step(bi, 1, 1)]);
        let nested_00 = [step(bi, 1, 1), step(nbi, 0, 0)];
        let outer_01 = [step(bi, 0, 1)];

        set_cell(&mut s, &outer_01, "KEEP-OUTER");
        set_cell(&mut s, &nested_00, "REVERT-NESTED");
        apply_intent(&mut s, Intent::Undo).expect("undo nested");

        let (_, s2) = reopen(&s);
        assert_eq!(runs_text(&s2, &outer_01), "KEEP-OUTER");
        assert_eq!(runs_text(&s2, &nested_00), "IN-00");
    }

    // 2단 중첩 → 바깥 편집 → Undo 1회
    {
        let src2 = nested_2level_fixture();
        let pristine2 = section0_xml(&export_bytes(&open(&src2)).expect("pristine2"));
        let mut s = open(&src2);
        let bi = outer_block(&s);
        let mid_idx = find_nested_table_idx(&s, &[step(bi, 1, 1)]);
        let deep_idx = find_nested_table_idx(&s, &[step(bi, 1, 1), step(mid_idx, 1, 1)]);
        let deep_00 = [step(bi, 1, 1), step(mid_idx, 1, 1), step(deep_idx, 0, 0)];
        let outer_00 = [step(bi, 0, 0)];

        set_cell(&mut s, &deep_00, "DEEP-KEEP");
        set_cell(&mut s, &outer_00, "OUTER-DROP");
        apply_intent(&mut s, Intent::Undo).expect("undo outer");

        let (_, s2) = reopen(&s);
        assert_eq!(runs_text(&s2, &deep_00), "DEEP-KEEP");
        assert_eq!(runs_text(&s2, &outer_00), "OUTER-00");

        apply_intent(&mut s, Intent::Undo).expect("undo deep");
        let (out2, _) = reopen(&s);
        assert_eq!(section0_xml(&out2), pristine2);
    }
}

#[test]
fn delete_nested_block_table_stays_gone_after_export_and_reopen() {
    // Subcase A: 글 문단과 함께 든 중첩 표만 삭제(다른 편집 없음)
    {
        let src = nested_1level_fixture(false, true);
        let pristine_xml = section0_xml(&export_bytes(&open(&src)).expect("pristine"));
        let mut s = open(&src);
        let bi = outer_block(&s);
        let nbi = find_nested_table_idx(&s, &[step(bi, 1, 1)]);

        delete_nested(&mut s, &[step(bi, 1, 1)], nbi);

        let (out, s2) = reopen(&s);
        let after = parse_semantic(&out).expect("reparse");
        assert_eq!(
            section0_xml(&out).matches("<hp:tbl ").count(),
            1,
            "deleted nested table must not reappear on reopen"
        );
        assert!(!after.plain_text().contains("IN-00"));
        assert_eq!(
            runs_text(&s2, &[step(bi, 1, 1)]),
            runs_text(&s, &[step(bi, 1, 1)])
        );
        assert_eq!(runs_text(&s2, &[step(bi, 1, 1)]).trim(), "HOST-PARA");
        assert_eq!(runs_text(&s2, &[step(bi, 0, 0)]), "OUTER-00");

        // Undo 뒤 원본 바이트 복원
        apply_intent(&mut s, Intent::Undo).expect("undo delete");
        let (restored, _) = reopen(&s);
        assert_eq!(section0_xml(&restored), pristine_xml);
    }

    // Subcase B: 칸에 중첩 표만 단독으로 있을 때 삭제 (남은 블록 0개 → 빈 <hp:p> 생성)
    {
        let src = nested_1level_fixture(false, false);
        let mut s = open(&src);
        let bi = outer_block(&s);
        let nbi = find_nested_table_idx(&s, &[step(bi, 1, 1)]);

        delete_nested(&mut s, &[step(bi, 1, 1)], nbi);

        let (out, s2) = reopen(&s);
        assert_eq!(
            section0_xml(&out).matches("<hp:tbl ").count(),
            1,
            "sole nested table deleted cleanly"
        );
        assert_eq!(runs_text(&s2, &[step(bi, 1, 1)]), "");
        assert_eq!(runs_text(&s2, &[step(bi, 0, 0)]), "OUTER-00");
    }

    // Subcase C: 2단 중첩 표 삭제 + 바깥 표 다른 셀 편집 공존
    {
        let src = nested_2level_fixture();
        let mut s = open(&src);
        let bi = outer_block(&s);
        let mid_idx = find_nested_table_idx(&s, &[step(bi, 1, 1)]);
        let deep_idx = find_nested_table_idx(&s, &[step(bi, 1, 1), step(mid_idx, 1, 1)]);

        delete_nested(&mut s, &[step(bi, 1, 1), step(mid_idx, 1, 1)], deep_idx);
        set_cell(&mut s, &[step(bi, 0, 0)], "OUTER-AFTER-DEL");

        let (out, s2) = reopen(&s);
        let after = parse_semantic(&out).expect("reparse");
        assert_eq!(
            section0_xml(&out).matches("<hp:tbl ").count(),
            2,
            "deep nested table deleted while outer + mid remain"
        );
        assert!(!after.plain_text().contains("DEEP-00"));
        assert_eq!(runs_text(&s2, &[step(bi, 0, 0)]), "OUTER-AFTER-DEL");
        assert_eq!(
            runs_text(&s2, &[step(bi, 1, 1), step(mid_idx, 1, 1)]).trim(),
            "MID-HOST"
        );
    }
}

#[test]
fn nested_cell_edit_and_same_host_cell_para_edit_both_survive_export() {
    let src = nested_1level_fixture(false, true);

    for host_first in [false, true] {
        let mut s = open(&src);
        let bi = outer_block(&s);
        let nbi = find_nested_table_idx(&s, &[step(bi, 1, 1)]);
        let nested_00 = [step(bi, 1, 1), step(nbi, 0, 0)];
        let host = [step(bi, 1, 1)];

        if host_first {
            set_cell(&mut s, &host, "HOST-UPDATED");
            set_cell(&mut s, &nested_00, "NESTED-UPDATED");
        } else {
            set_cell(&mut s, &nested_00, "NESTED-UPDATED");
            set_cell(&mut s, &host, "HOST-UPDATED");
        }

        let (out, s2) = reopen(&s);
        assert_eq!(
            runs_text(&s2, &host).trim(),
            "HOST-UPDATED",
            "host_first={host_first}: host para survives"
        );
        assert_eq!(
            runs_text(&s2, &nested_00),
            "NESTED-UPDATED",
            "host_first={host_first}: nested cell survives"
        );
        assert_eq!(section0_xml(&out).matches("<hp:tbl ").count(), 2);
    }
}

#[test]
fn nested_edits_and_deletes_match_stored_lines_between_memory_and_reopen() {
    fn stored_map(doc: &SemanticDoc) -> Vec<(String, bool)> {
        fn walk(blocks: &[Block], prefix: &str, out: &mut Vec<(String, bool)>) {
            for (bi, b) in blocks.iter().enumerate() {
                match b {
                    Block::Paragraph(p) => {
                        let txt: String = p
                            .runs
                            .iter()
                            .flat_map(|r| &r.content)
                            .filter_map(|i| match i {
                                Inline::Text(t) => Some(t.as_str()),
                                _ => None,
                            })
                            .collect();
                        if !txt.is_empty() {
                            out.push((format!("{prefix}/{bi}:{txt}"), !p.stored_lines.is_empty()));
                        }
                    }
                    Block::Table(t) => {
                        for c in &t.cells {
                            walk(
                                &c.blocks,
                                &format!("{prefix}/{bi}[{},{}]", c.row, c.col),
                                out,
                            );
                        }
                    }
                }
            }
        }
        let mut out = Vec::new();
        walk(&doc.sections[0].blocks, "", &mut out);
        out.sort();
        out
    }

    let src = nested_1level_fixture(true, true);

    // 1) 중첩 표 셀만 편집: 그 중첩 셀만 저장 줄 해제, 바깥·형제·호스트 문단 저장 줄은 유지
    {
        let mut s = open(&src);
        let bi = outer_block(&s);
        let nbi = find_nested_table_idx(&s, &[step(bi, 1, 1)]);
        set_cell(&mut s, &[step(bi, 1, 1), step(nbi, 0, 0)], "NEW-IN");
        let mem = stored_map(s.doc.as_ref().unwrap().doc());
        let (_, s2) = reopen(&s);
        let re = stored_map(s2.doc.as_ref().unwrap().doc());
        assert_eq!(mem, re, "nested-only edit: memory == reopen stored lines");
        assert_eq!(
            mem.iter().filter(|(_, k)| *k).count(),
            7,
            "7 of 8 paragraphs keep stored lines"
        );
    }

    // 2) 중첩 표 셀 + 바깥 표 다른 셀 편집: 두 편집 셀만 저장 줄 해제
    {
        let mut s = open(&src);
        let bi = outer_block(&s);
        let nbi = find_nested_table_idx(&s, &[step(bi, 1, 1)]);
        set_cell(&mut s, &[step(bi, 1, 1), step(nbi, 0, 0)], "NEW-IN");
        set_cell(&mut s, &[step(bi, 0, 1)], "NEW-OUT");
        let mem = stored_map(s.doc.as_ref().unwrap().doc());
        let (_, s2) = reopen(&s);
        let re = stored_map(s2.doc.as_ref().unwrap().doc());
        assert_eq!(
            mem, re,
            "nested + outer edit: memory == reopen stored lines"
        );
        assert_eq!(
            mem.iter().filter(|(_, k)| *k).count(),
            6,
            "6 of 8 paragraphs keep stored lines"
        );
    }

    // 3) DeleteNestedBlock 으로 중첩 표 삭제: 호스트 칸의 남은 문단은 저장 줄 해제, 다른 바깥 칸은 유지
    {
        let mut s = open(&src);
        let bi = outer_block(&s);
        let nbi = find_nested_table_idx(&s, &[step(bi, 1, 1)]);
        delete_nested(&mut s, &[step(bi, 1, 1)], nbi);
        let mem = stored_map(s.doc.as_ref().unwrap().doc());
        let (_, s2) = reopen(&s);
        let re = stored_map(s2.doc.as_ref().unwrap().doc());
        assert_eq!(mem, re, "DeleteNestedBlock: memory == reopen stored lines");
        assert_eq!(
            mem.iter().filter(|(_, k)| *k).count(),
            3,
            "3 untouched outer cells keep stored lines, host para drops its stored lines"
        );
    }
}

#[test]
fn outer_host_cell_borderfill_stays_verbatim_when_only_nested_cell_edited() {
    let src = nested_1level_fixture(false, true);
    let orig_xml = section0_xml(&src);
    let mut s = open(&src);
    let bi = outer_block(&s);
    let nbi = find_nested_table_idx(&s, &[step(bi, 1, 1)]);

    // Outer (1,1) carries borderFillIDRef="2" (distinct from "1").
    let host_open_tag = {
        let doc = s.doc.as_ref().unwrap().doc();
        let Block::Table(t) = &doc.sections[0].blocks[bi] else {
            unreachable!()
        };
        let (a, b) = t
            .cells
            .iter()
            .find(|c| c.row == 1 && c.col == 1)
            .unwrap()
            .src_span
            .unwrap();
        let slice = &orig_xml[a..b];
        let end = slice.find('>').unwrap() + 1;
        slice[..end].to_string()
    };
    assert!(host_open_tag.contains(r#"borderFillIDRef="2""#));

    set_cell(&mut s, &[step(bi, 1, 1), step(nbi, 0, 0)], "NESTED-BF");
    set_cell(&mut s, &[step(bi, 0, 1)], "OUTER-BF");

    let (out, s2) = reopen(&s);
    assert_eq!(
        runs_text(&s2, &[step(bi, 1, 1), step(nbi, 0, 0)]),
        "NESTED-BF"
    );
    assert_eq!(runs_text(&s2, &[step(bi, 0, 1)]), "OUTER-BF");
    assert!(
        section0_xml(&out).contains(&host_open_tag),
        "clean outer host cell open tag (borderFillIDRef) must stay byte-verbatim"
    );
}

#[test]
fn nested_cell_edit_and_outer_row_insert_both_survive_export() {
    let src = nested_1level_fixture(false, true);
    let orig_xml = section0_xml(&src);
    let mut s = open(&src);
    let bi = outer_block(&s);
    let nbi = find_nested_table_idx(&s, &[step(bi, 1, 1)]);

    // Snapshot original bytes of the host paragraph and every untouched nested cell before edits.
    let (host_para_xml, untouched_nested_cells) = {
        let doc = s.doc.as_ref().unwrap().doc();
        let Block::Table(t) = &doc.sections[0].blocks[bi] else {
            unreachable!()
        };
        let host = t
            .cells
            .iter()
            .find(|c| c.active && c.row == 1 && c.col == 1)
            .expect("host cell");
        let (ha, hb) = host.src_span.expect("host cell span");
        let host_xml = &orig_xml[ha..hb];
        let p_start = host_xml
            .find(r#"<hp:p id="250""#)
            .expect("host paragraph open tag");
        let p_end = p_start
            + host_xml[p_start..]
                .find("</hp:p>")
                .expect("host para close")
            + "</hp:p>".len();
        let Block::Table(nt) = &host.blocks[nbi] else {
            unreachable!()
        };
        let untouched: Vec<((usize, usize), String)> = nt
            .cells
            .iter()
            .filter(|c| c.active && !(c.row == 0 && c.col == 0))
            .map(|c| {
                let (a, b) = c.src_span.expect("nested cell span");
                ((c.row, c.col), orig_xml[a..b].to_string())
            })
            .collect();
        (host_xml[p_start..p_end].to_string(), untouched)
    };
    assert!(host_para_xml.contains("HOST-PARA"));
    assert_eq!(untouched_nested_cells.len(), 3);

    set_cell(&mut s, &[step(bi, 1, 1), step(nbi, 0, 0)], "NESTED-STRUCT");
    apply_intent(
        &mut s,
        Intent::TableInsertRows {
            section: 0,
            index: bi,
            at: 0,
            count: 1,
            cols: 2,
        },
    )
    .expect("TableInsertRows applies");

    let (out, s2) = reopen(&s);
    let out_xml = section0_xml(&out);
    // Row 0 inserted before old row 0, so the old (1,1) host cell moved to (2,1).
    let nbi2 = find_nested_table_idx(&s2, &[step(bi, 2, 1)]);
    assert_eq!(
        runs_text(&s2, &[step(bi, 2, 1), step(nbi2, 0, 0)]),
        "NESTED-STRUCT",
        "nested edit survives structural outer row insert"
    );
    assert_eq!(runs_text(&s2, &[step(bi, 1, 0)]), "OUTER-00");
    assert_eq!(out_xml.matches("<hp:tbl ").count(), 2);
    let host_para_kept = out_xml.contains(&host_para_xml);
    let altered_nested: Vec<(usize, usize)> = untouched_nested_cells
        .iter()
        .filter(|(_, xml)| !out_xml.contains(xml))
        .map(|(coord, _)| *coord)
        .collect();
    assert!(
        host_para_kept && altered_nested.is_empty(),
        "expected host paragraph and untouched nested cells byte-verbatim across outer row insert + nested edit (host_para_kept={host_para_kept}, altered_nested={altered_nested:?})"
    );
}

#[test]
fn host_cell_shade_and_nested_cell_edit_both_survive_export() {
    let src = nested_1level_fixture(false, true);
    let mut s = open(&src);
    let bi = outer_block(&s);
    let nbi = find_nested_table_idx(&s, &[step(bi, 1, 1)]);
    let nested_00 = [step(bi, 1, 1), step(nbi, 0, 0)];

    apply_intent(
        &mut s,
        Intent::SetTableCellShade {
            section: 0,
            index: bi,
            row: 1,
            col: 1,
            sel: "cell".into(),
            shade: Some("#FFEEAA".into()),
        },
    )
    .expect("SetTableCellShade applies");
    set_cell(&mut s, &nested_00, "SHADE-AND-NESTED");

    let (out, s2) = reopen(&s);
    assert_eq!(runs_text(&s2, &nested_00), "SHADE-AND-NESTED");
    let after = parse_semantic(&out).expect("reparse");
    let Block::Table(t) = &after.sections[0].blocks[bi] else {
        unreachable!()
    };
    let host = t
        .cells
        .iter()
        .find(|c| c.active && c.row == 1 && c.col == 1)
        .expect("host cell");
    assert_eq!(
        host.shade_color,
        Color::from_hex("#FFEEAA"),
        "host cell shade must survive alongside nested edit"
    );
}

#[test]
fn delete_one_of_two_nested_tables_keeps_sibling_nested_table_verbatim() {
    let t1 = table_xml(
        601,
        1,
        1,
        4000,
        1200,
        &format!(
            "<hp:tr>{}</hp:tr>",
            cell_xml(0, 0, 4000, 1200, "1", &para_xml(611, "DEL-ME", false, 4000))
        ),
    );
    let t2 = table_xml(
        602,
        1,
        1,
        4000,
        1200,
        &format!(
            "<hp:tr>{}</hp:tr>",
            cell_xml(
                0,
                0,
                4000,
                1200,
                "1",
                &para_xml(612, "KEEP-ME", false, 4000)
            )
        ),
    );
    let sublist = format!("{}{}", holder_para(603, &t1), holder_para(604, &t2));
    let outer = table_xml(
        600,
        1,
        2,
        16000,
        3000,
        &format!(
            "<hp:tr>{}{}</hp:tr>",
            cell_xml(0, 0, 8000, 3000, "1", &para_xml(605, "LEFT", false, 8000)),
            cell_xml(0, 1, 8000, 3000, "1", &sublist),
        ),
    );
    let src = inject_into_skeleton(&holder_para(599, &outer));
    let mut s = open(&src);
    let bi = outer_block(&s);
    let first_nested = find_nested_table_idx(&s, &[step(bi, 0, 1)]);

    delete_nested(&mut s, &[step(bi, 0, 1)], first_nested);
    set_cell(&mut s, &[step(bi, 0, 0)], "LEFT-EDITED");

    let (out, s2) = reopen(&s);
    let out_xml = section0_xml(&out);
    assert_eq!(
        out_xml.matches("<hp:tbl ").count(),
        2,
        "outer + surviving nested"
    );
    assert!(!out_xml.contains("DEL-ME"), "deleted nested table gone");
    assert!(
        out_xml.contains(&t2),
        "untouched sibling nested table stays byte-verbatim"
    );
    assert_eq!(runs_text(&s2, &[step(bi, 0, 0)]), "LEFT-EDITED");
}

#[test]
fn shaded_host_cell_borderfill_stays_verbatim_when_only_nested_cell_edited() {
    let src = nested_1level_shaded_host_fixture(false, true);
    let orig_xml = section0_xml(&src);

    for with_outer_sibling in [false, true] {
        let mut s = open(&src);
        let bi = outer_block(&s);
        let nbi = find_nested_table_idx(&s, &[step(bi, 1, 1)]);

        // Precondition: parser lifted faceColor="#D9E8FF" into `shade_color` on host cell (1,1).
        let host_open_tag = {
            let doc = s.doc.as_ref().unwrap().doc();
            let Block::Table(t) = &doc.sections[0].blocks[bi] else {
                unreachable!()
            };
            let host = t
                .cells
                .iter()
                .find(|c| c.active && c.row == 1 && c.col == 1)
                .expect("host cell");
            assert_eq!(
                host.shade_color,
                Color::from_hex("#D9E8FF"),
                "fixture host cell must carry a parsed non-none shade_color"
            );
            let (a, b) = host.src_span.expect("host cell span");
            let slice = &orig_xml[a..b];
            let end = slice.find('>').unwrap() + 1;
            slice[..end].to_string()
        };
        assert!(host_open_tag.contains(r#"borderFillIDRef="3""#));

        set_cell(&mut s, &[step(bi, 1, 1), step(nbi, 0, 0)], "NESTED-SHADED");
        if with_outer_sibling {
            set_cell(&mut s, &[step(bi, 0, 1)], "OUTER-SIBLING");
        }

        let (out, s2) = reopen(&s);
        let out_xml = section0_xml(&out);
        assert_eq!(
            runs_text(&s2, &[step(bi, 1, 1), step(nbi, 0, 0)]),
            "NESTED-SHADED"
        );
        if with_outer_sibling {
            assert_eq!(runs_text(&s2, &[step(bi, 0, 1)]), "OUTER-SIBLING");
        }
        assert!(
            out_xml.contains(&host_open_tag),
            "with_outer_sibling={with_outer_sibling}: shaded host cell must keep its original borderFillIDRef=\"3\" verbatim when only nested cell is edited"
        );
        let after = parse_semantic(&out).expect("reparse");
        let Block::Table(t) = &after.sections[0].blocks[bi] else {
            unreachable!()
        };
        let host_after = t
            .cells
            .iter()
            .find(|c| c.active && c.row == 1 && c.col == 1)
            .expect("host cell after reopen");
        assert_eq!(host_after.shade_color, Color::from_hex("#D9E8FF"));
    }
}

#[test]
fn delete_nested_block_in_shaded_host_cell_keeps_borderfill_id_ref() {
    let src = nested_1level_shaded_host_fixture(false, true);
    let orig_xml = section0_xml(&src);
    let mut s = open(&src);
    let bi = outer_block(&s);
    let nbi = find_nested_table_idx(&s, &[step(bi, 1, 1)]);

    let host_open_tag = {
        let doc = s.doc.as_ref().unwrap().doc();
        let Block::Table(t) = &doc.sections[0].blocks[bi] else {
            unreachable!()
        };
        let host = t
            .cells
            .iter()
            .find(|c| c.active && c.row == 1 && c.col == 1)
            .expect("host cell");
        assert_eq!(
            host.shade_color,
            Color::from_hex("#D9E8FF"),
            "fixture host cell must carry a parsed non-none shade_color"
        );
        let (a, b) = host.src_span.expect("host cell span");
        let slice = &orig_xml[a..b];
        let end = slice.find('>').unwrap() + 1;
        slice[..end].to_string()
    };
    assert!(host_open_tag.contains(r#"borderFillIDRef="3""#));

    delete_nested(&mut s, &[step(bi, 1, 1)], nbi);

    let (out, s2) = reopen(&s);
    let out_xml = section0_xml(&out);
    assert_eq!(
        out_xml.matches("<hp:tbl ").count(),
        1,
        "deleted nested table stays gone"
    );
    assert!(!out_xml.contains("IN-00"));
    assert_eq!(runs_text(&s2, &[step(bi, 1, 1)]).trim(), "HOST-PARA");
    assert!(
        out_xml.contains(&host_open_tag),
        "DeleteNestedBlock on a shaded host cell must keep original borderFillIDRef=\"3\" (not repoint to synthesized fill)"
    );
    let after = parse_semantic(&out).expect("reparse");
    let Block::Table(t) = &after.sections[0].blocks[bi] else {
        unreachable!()
    };
    let host_after = t
        .cells
        .iter()
        .find(|c| c.active && c.row == 1 && c.col == 1)
        .expect("host cell after reopen");
    assert_eq!(host_after.shade_color, Color::from_hex("#D9E8FF"));
}
