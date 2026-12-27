//! 「크기 고정」 표(`<hp:sz protect="1">`) — 한글은 행을 내용만큼 키우지 않고 저장된 높이로 그린다. 칸에 남은 빈 문단이
//! 그 높이를 넘어도 그대로다. 고정하지 않은 같은 표는 빈 문단까지 세어 자란다(그래서 「빈 문단은 세지 않는다」 가 아니다).
//! 다만 우리 줄 쌓기로 글이 칸 밖에 놓이면 그 행은 늘린다 — 고정 표라고 쓴 글을 지우지 않는다.

use std::io::{Cursor, Write};

use hwp_model::prelude::*;
use hwp_typeset::{block_pages, place_doc, ApproxFontMetrics, NaiveLayout};

const ROW: i32 = 1_680;

fn hwpx(section_xml: &str) -> Vec<u8> {
    let header = r##"<hh:head xmlns:hh="http://www.hancom.co.kr/hwpml/2011/head"><hh:refList><hh:charProperties itemCnt="1"><hh:charPr id="0" height="1000" textColor="#000000" shadeColor="none"/></hh:charProperties><hh:paraProperties itemCnt="1"><hh:paraPr id="0"><hh:align horizontal="LEFT" vertical="BASELINE"/><hh:lineSpacing type="PERCENT" value="160" unit="HWPUNIT"/></hh:paraPr></hh:paraProperties></hh:refList></hh:head>"##;
    let mut buf = Vec::new();
    {
        let mut zw = zip::ZipWriter::new(Cursor::new(&mut buf));
        let stored: zip::write::FileOptions<()> =
            zip::write::FileOptions::default().compression_method(zip::CompressionMethod::Stored);
        let parts = [
            ("mimetype", "application/hwp+zip"),
            ("Contents/header.xml", header),
            ("Contents/section0.xml", section_xml),
        ];
        for (name, body) in parts {
            zw.start_file(name, stored).unwrap();
            zw.write_all(body.as_bytes()).unwrap();
        }
        zw.finish().unwrap();
    }
    buf
}

/// 두 행짜리 표 하나와 뒤따르는 문단. 첫 행의 칸은 `paras` 문단들, 둘째 행은 한 줄이다. 저장 높이는 행마다 [`ROW`].
fn table_doc(protect: u8, no_adjust: u8, paras: &[&str]) -> SemanticDoc {
    let cell = |row: usize, paras: &[&str]| {
        let body: String = paras
            .iter()
            .map(|t| {
                format!(
                    r#"<hp:p id="0" paraPrIDRef="0"><hp:run charPrIDRef="0"><hp:t>{t}</hp:t></hp:run></hp:p>"#
                )
            })
            .collect();
        format!(
            r#"<hp:tr><hp:tc header="0" borderFillIDRef="0"><hp:subList vertAlign="CENTER">{body}</hp:subList><hp:cellAddr colAddr="0" rowAddr="{row}"/><hp:cellSpan colSpan="1" rowSpan="1"/><hp:cellSz width="48000" height="{ROW}"/><hp:cellMargin left="283" right="283" top="141" bottom="141"/></hp:tc></hp:tr>"#
        )
    };
    let xml = format!(
        r#"<hs:sec xmlns:hs="http://www.hancom.co.kr/hwpml/2011/section" xmlns:hp="http://www.hancom.co.kr/hwpml/2011/paragraph"><hp:p id="1" paraPrIDRef="0"><hp:run charPrIDRef="0"><hp:secPr textDirection="HORIZONTAL"><hp:pagePr landscape="WIDELY" width="59528" height="84186" gutterType="LEFT_ONLY"><hp:margin header="2835" footer="2835" gutter="0" left="4251" right="4251" top="2834" bottom="2834"/></hp:pagePr></hp:secPr><hp:tbl id="1" zOrder="0" textWrap="TOP_AND_BOTTOM" pageBreak="CELL" repeatHeader="0" rowCnt="2" colCnt="1" noAdjust="{no_adjust}"><hp:sz width="48000" widthRelTo="ABSOLUTE" height="{h}" heightRelTo="ABSOLUTE" protect="{protect}"/><hp:pos treatAsChar="1" vertRelTo="PARA" horzRelTo="PARA" vertAlign="TOP" horzAlign="LEFT" vertOffset="0" horzOffset="0"/><hp:outMargin left="0" right="0" top="0" bottom="0"/>{first}{second}</hp:tbl><hp:t></hp:t></hp:run></hp:p><hp:p id="2" paraPrIDRef="0"><hp:run charPrIDRef="0"><hp:t>끝</hp:t></hp:run></hp:p></hs:sec>"#,
        h = 2 * ROW,
        first = cell(0, paras),
        second = cell(1, &["둘째"]),
    );
    hwp_core::Engine::open(&hwpx(&xml)).expect("open")
}

/// 첫 행의 그려진 높이. 세 조판 걸음이 같은 답을 내는지도 본다.
fn first_row(doc: &SemanticDoc) -> f64 {
    let placed = place_doc(doc, &ApproxFontMetrics);
    let naive = NaiveLayout.layout(doc, &ApproxFontMetrics).unwrap();
    assert_eq!(placed.pages.len(), naive.pages.len(), "LOCKSTEP");
    assert_eq!(block_pages(doc, &ApproxFontMetrics)[0].len(), 3);
    let table = &placed.pages[0].tables[0];
    let second = placed.pages[0]
        .glyphs
        .iter()
        .find(|g| g.ch == '둘')
        .expect("second row text");
    // 둘째 행은 늘 선언 높이에 한 줄이 가운데로 놓인다 — 표 높이에서 그 행을 빼면 첫 행이다.
    assert!(second.baseline > table.y && second.baseline < table.y + table.h);
    table.h - f64::from(ROW)
}

#[test]
fn a_size_locked_row_keeps_its_height_past_blank_paragraphs() {
    for no_adjust in [0, 1] {
        let doc = table_doc(1, no_adjust, &["코드", "", ""]);
        assert_eq!(first_row(&doc), f64::from(ROW), "noAdjust={no_adjust}");
    }
}

#[test]
fn an_unlocked_row_still_grows_for_the_same_blank_paragraphs() {
    let doc = table_doc(0, 0, &["코드", "", ""]);
    assert!(
        first_row(&doc) > 2.0 * f64::from(ROW),
        "세 줄(1,600씩)과 안쪽 여백: {}",
        first_row(&doc)
    );
}

#[test]
fn a_size_locked_row_grows_when_text_would_fall_outside_it() {
    let doc = table_doc(1, 0, &["코드", "둘", "셋"]);
    assert!(
        first_row(&doc) > 2.0 * f64::from(ROW),
        "{}",
        first_row(&doc)
    );
}

/// 칸을 고치고 저장했다 다시 열어도 고정 표시가 남아 같은 높이다.
#[test]
fn the_lock_survives_an_edit_and_a_save() {
    let mut doc = table_doc(1, 0, &["코드", ""]);
    hwp_ops::apply(
        &mut doc,
        &hwp_ops::Op::SetTableCell {
            section: 0,
            index: 0,
            row: 1,
            col: 0,
            runs: vec![hwp_ops::RunSpec {
                text: "둘째 줄을 고침".into(),
                ..Default::default()
            }],
        },
    )
    .expect("edit the second row");
    let reopened =
        hwp_core::Engine::open(&hwp_core::serialize_hwpx(&doc).expect("save")).expect("reopen");
    for d in [&doc, &reopened] {
        let Block::Table(t) = &d.sections[0].blocks[0] else {
            panic!("table block");
        };
        assert!(t.size_locked);
        assert_eq!(first_row(d), f64::from(ROW));
    }
}
