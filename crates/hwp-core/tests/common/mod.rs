//! 글과 글자처럼 취급 표를 함께 품은 문단을 만드는 작은 HWPX.
#![allow(dead_code)]

use std::io::{Cursor, Write};

use hwp_model::prelude::*;

pub const EM: f64 = 1_000.0;
/// 160 % 줄 간격의 한 줄.
pub const LINE: f64 = 1_600.0;
pub const TABLE_H: i32 = 5_000;
/// 표 바깥 여백(위 · 아래 각각).
pub const OUT: i32 = 140;
/// 본문 폭 = 59,528 − 2 × 4,251.
pub const WIDE: i32 = 50_900;

pub fn hwpx(body: &str) -> SemanticDoc {
    let header = r##"<hh:head xmlns:hh="http://www.hancom.co.kr/hwpml/2011/head" xmlns:hc="http://www.hancom.co.kr/hwpml/2011/core"><hh:refList><hh:charProperties itemCnt="1"><hh:charPr id="0" height="1000" textColor="#000000" shadeColor="none"></hh:charPr></hh:charProperties><hh:paraProperties itemCnt="2"><hh:paraPr id="0"><hh:align horizontal="LEFT" vertical="BASELINE"/><hh:lineSpacing type="PERCENT" value="160" unit="HWPUNIT"/></hh:paraPr><hh:paraPr id="1"><hh:align horizontal="LEFT" vertical="BASELINE"/><hh:margin><hc:intent value="0" unit="HWPUNIT"/><hc:left value="0" unit="HWPUNIT"/><hc:right value="0" unit="HWPUNIT"/><hc:prev value="0" unit="HWPUNIT"/><hc:next value="700" unit="HWPUNIT"/></hh:margin><hh:lineSpacing type="PERCENT" value="160" unit="HWPUNIT"/></hh:paraPr></hh:paraProperties></hh:refList></hh:head>"##;
    let section = format!(
        r#"<hs:sec xmlns:hs="http://www.hancom.co.kr/hwpml/2011/section" xmlns:hp="http://www.hancom.co.kr/hwpml/2011/paragraph"><hp:p id="0" paraPrIDRef="0"><hp:run charPrIDRef="0"><hp:secPr textDirection="HORIZONTAL"><hp:pagePr landscape="WIDELY" width="59528" height="84186" gutterType="LEFT_ONLY"><hp:margin header="2835" footer="2835" gutter="0" left="4251" right="4251" top="2834" bottom="2834"/></hp:pagePr></hp:secPr><hp:t>첫</hp:t></hp:run></hp:p>{body}<hp:p id="9" paraPrIDRef="0"><hp:run charPrIDRef="0"><hp:t>끝</hp:t></hp:run></hp:p></hs:sec>"#
    );
    let mut buf = Vec::new();
    {
        let mut zw = zip::ZipWriter::new(Cursor::new(&mut buf));
        let stored: zip::write::FileOptions<()> =
            zip::write::FileOptions::default().compression_method(zip::CompressionMethod::Stored);
        for (name, part) in [
            ("mimetype", "application/hwp+zip"),
            ("Contents/header.xml", header),
            ("Contents/section0.xml", section.as_str()),
        ] {
            zw.start_file(name, stored).unwrap();
            zw.write_all(part.as_bytes()).unwrap();
        }
        zw.finish().unwrap();
    }
    hwp_core::Engine::open(&buf).expect("open")
}

pub fn table(width: i32, cell: &str) -> String {
    format!(
        r#"<hp:tbl id="1" zOrder="0" textWrap="TOP_AND_BOTTOM" pageBreak="CELL" repeatHeader="0" rowCnt="1" colCnt="1" noAdjust="0"><hp:sz width="{width}" widthRelTo="ABSOLUTE" height="{TABLE_H}" heightRelTo="ABSOLUTE" protect="0"/><hp:pos treatAsChar="1" vertRelTo="PARA" horzRelTo="PARA" vertAlign="TOP" horzAlign="LEFT" vertOffset="0" horzOffset="0"/><hp:outMargin left="{OUT}" right="{OUT}" top="{OUT}" bottom="{OUT}"/><hp:tr><hp:tc header="0" hasMargin="1" borderFillIDRef="0"><hp:subList vertAlign="TOP">{cell}</hp:subList><hp:cellAddr colAddr="0" rowAddr="0"/><hp:cellSpan colSpan="1" rowSpan="1"/><hp:cellSz width="{width}" height="{TABLE_H}"/><hp:cellMargin left="0" right="0" top="0" bottom="0"/></hp:tc></hp:tr></hp:tbl>"#
    )
}

pub fn plain_cell(text: &str) -> String {
    format!(r#"<hp:p paraPrIDRef="0"><hp:run charPrIDRef="0"><hp:t>{text}</hp:t></hp:run></hp:p>"#)
}

/// 한 문단: 표 앞의 글 · 표 · 표 뒤의 글, 그리고 저장된 줄 `(textpos, vertpos, vertsize, spacing)`.
pub fn host(
    shape: u8,
    before: &str,
    table: &str,
    after: &str,
    lines: &[(u32, i32, i32, i32)],
) -> String {
    let segs: String = lines
        .iter()
        .map(|(pos, y, h, gap)| {
            format!(
                r#"<hp:lineseg textpos="{pos}" vertpos="{y}" vertsize="{h}" textheight="{h}" baseline="{h}" spacing="{gap}" horzpos="0" horzsize="51026" flags="393216"/>"#
            )
        })
        .collect();
    let segs = if segs.is_empty() {
        segs
    } else {
        format!("<hp:linesegarray>{segs}</hp:linesegarray>")
    };
    format!(
        r#"<hp:p id="1" paraPrIDRef="{shape}"><hp:run charPrIDRef="0"><hp:t>{before}</hp:t>{table}<hp:t>{after}</hp:t></hp:run>{segs}</hp:p>"#
    )
}

pub fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1.0
}

/// 저장된 호스트 줄을 가진 다른 표 — 문서에 저장 줄이 남아 있어야 고친 문단의 표 줄 간격을 셈한다(#647).
pub fn other_table() -> String {
    host(
        0,
        "",
        &table(WIDE, &plain_cell("다른")),
        "",
        &[(0, 0, TABLE_H + 2 * OUT, 600)],
    )
}

/// 그려진 글자와 표의 자리. 고친 문서와 저장해 다시 연 문서가 같아야 한다.
pub fn drawn(doc: &SemanticDoc) -> Vec<(usize, i64, i64, String)> {
    let placed = hwp_typeset::place_doc(doc, &hwp_typeset::ApproxFontMetrics);
    let mut out = Vec::new();
    for (p, page) in placed.pages.iter().enumerate() {
        for g in &page.glyphs {
            out.push((
                p,
                g.baseline.round() as i64,
                g.x.round() as i64,
                g.ch.to_string(),
            ));
        }
        for t in &page.tables {
            out.push((
                p,
                t.y.round() as i64,
                t.x.round() as i64,
                format!("[{}]", t.h.round()),
            ));
        }
    }
    out.sort();
    out
}

pub fn assert_reopens_as_edited(what: &str, doc: &SemanticDoc) {
    let saved = hwp_core::serialize_hwpx(doc).expect("save");
    let reopened = hwp_core::Engine::open(&saved).expect("reopen");
    assert_eq!(drawn(doc), drawn(&reopened), "{what}");
}
