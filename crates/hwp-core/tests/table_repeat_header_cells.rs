//! OWPML `<hp:tbl repeatHeader="1">` repeats the table's 제목 행 — the rows whose cells are 제목 셀
//! (`<hp:tc header="1">`). A table that asks for the repeat while its first row holds no title cell
//! repeats nothing in Hangul: when a tall row continues on the next page, the first row is NOT redrawn
//! at the top of that page. The engine used to redraw the first row whenever `repeatHeader="1"`.
//!
//! Synthetic minimal HWPX (no corpus document): one 2-row table whose second row holds enough
//! paragraphs to continue on the next page (`pageBreak="CELL"`).

use std::io::{Cursor, Write};

use hwp_model::prelude::*;
use hwp_typeset::{place_doc, ApproxFontMetrics, NaiveLayout, PlacedDoc};

fn build_hwpx(section_xml: &str) -> Vec<u8> {
    let per_script = |v: &str| {
        format!(
            r#"hangul="{v}" latin="{v}" hanja="{v}" japanese="{v}" other="{v}" symbol="{v}" user="{v}""#
        )
    };
    let header = format!(
        r##"<hh:head xmlns:hh="http://www.hancom.co.kr/hwpml/2011/head" xmlns:hc="http://www.hancom.co.kr/hwpml/2011/core"><hh:refList><hh:charProperties itemCnt="1"><hh:charPr id="0" height="1000" textColor="#000000" shadeColor="none"><hh:ratio {ratio}/><hh:spacing {zero}/></hh:charPr></hh:charProperties><hh:paraProperties itemCnt="1"><hh:paraPr id="0"><hh:align horizontal="LEFT" vertical="BASELINE"/><hh:lineSpacing type="PERCENT" value="160" unit="HWPUNIT"/></hh:paraPr></hh:paraProperties></hh:refList></hh:head>"##,
        ratio = per_script("100"),
        zero = per_script("0"),
    );
    let mut buf = Vec::new();
    {
        let mut zw = zip::ZipWriter::new(Cursor::new(&mut buf));
        let stored: zip::write::FileOptions<()> =
            zip::write::FileOptions::default().compression_method(zip::CompressionMethod::Stored);
        let deflate: zip::write::FileOptions<()> =
            zip::write::FileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        zw.start_file("mimetype", stored).unwrap();
        zw.write_all(b"application/hwp+zip").unwrap();
        zw.start_file("Contents/header.xml", deflate).unwrap();
        zw.write_all(header.as_bytes()).unwrap();
        zw.start_file("Contents/section0.xml", deflate).unwrap();
        zw.write_all(section_xml.as_bytes()).unwrap();
        zw.finish().unwrap();
    }
    buf
}

/// A 2-row table: row 0 = one short line (`머리`), row 1 = `lines` paragraphs (`본문`) — tall enough to
/// continue on the next page. `header` is the row-0 cell's `header` attribute (`None` = absent).
fn section(header: Option<&str>, lines: usize) -> String {
    let attr = header
        .map(|v| format!(r#" header="{v}""#))
        .unwrap_or_default();
    let body: String = (0..lines)
        .map(|i| {
            format!(
                r#"<hp:p paraPrIDRef="0"><hp:run charPrIDRef="0"><hp:t>본문{i}</hp:t></hp:run></hp:p>"#
            )
        })
        .collect();
    format!(
        r#"<hs:sec xmlns:hs="http://www.hancom.co.kr/hwpml/2011/section" xmlns:hp="http://www.hancom.co.kr/hwpml/2011/paragraph"><hp:p id="1" paraPrIDRef="0"><hp:run charPrIDRef="0"><hp:secPr textDirection="HORIZONTAL"><hp:pagePr landscape="WIDELY" width="59528" height="84186" gutterType="LEFT_ONLY"><hp:margin header="2835" footer="2835" gutter="0" left="4251" right="4251" top="2834" bottom="2834"/></hp:pagePr></hp:secPr><hp:tbl id="10" zOrder="0" textWrap="TOP_AND_BOTTOM" textFlow="BOTH_SIDES" pageBreak="CELL" repeatHeader="1" rowCnt="2" colCnt="1" noAdjust="0"><hp:sz width="48000" widthRelTo="ABSOLUTE" height="4000" heightRelTo="ABSOLUTE" protect="0"/><hp:pos treatAsChar="1" affectLSpacing="0" flowWithText="1" allowOverlap="0" holdAnchorAndSO="0" vertRelTo="PARA" horzRelTo="PARA" vertAlign="TOP" horzAlign="LEFT" vertOffset="0" horzOffset="0"/><hp:outMargin left="0" right="0" top="0" bottom="0"/><hp:tr><hp:tc{attr} borderFillIDRef="0"><hp:subList><hp:p paraPrIDRef="0"><hp:run charPrIDRef="0"><hp:t>머리</hp:t></hp:run></hp:p></hp:subList><hp:cellAddr colAddr="0" rowAddr="0"/><hp:cellSpan colSpan="1" rowSpan="1"/><hp:cellSz width="48000" height="2000"/><hp:cellMargin left="283" right="283" top="141" bottom="141"/></hp:tc></hp:tr><hp:tr><hp:tc header="0" borderFillIDRef="0"><hp:subList>{body}</hp:subList><hp:cellAddr colAddr="0" rowAddr="1"/><hp:cellSpan colSpan="1" rowSpan="1"/><hp:cellSz width="48000" height="2000"/><hp:cellMargin left="283" right="283" top="141" bottom="141"/></hp:tc></hp:tr></hp:tbl><hp:t/></hp:run></hp:p></hs:sec>"#
    )
}

/// Pages on which the row-0 text (`머`) is drawn.
fn pages_with_first_row(placed: &PlacedDoc) -> Vec<usize> {
    placed
        .pages
        .iter()
        .enumerate()
        .filter(|(_, page)| page.glyphs.iter().any(|g| g.ch == '머'))
        .map(|(i, _)| i)
        .collect()
}

fn lay_out(header: Option<&str>) -> (usize, Vec<usize>) {
    let doc =
        hwp_core::Engine::open(&build_hwpx(&section(header, 120))).expect("open synthetic hwpx");
    let placed = place_doc(&doc, &ApproxFontMetrics);
    let naive = NaiveLayout.layout(&doc, &ApproxFontMetrics).unwrap();
    assert_eq!(placed.pages.len(), naive.pages.len(), "LOCKSTEP");
    (placed.pages.len(), pages_with_first_row(&placed))
}

#[test]
fn a_title_cell_first_row_repeats_on_every_continuation_page() {
    let (pages, with_first_row) = lay_out(Some("1"));
    assert!(
        pages >= 2,
        "the tall row continues on the next page ({pages} pages)"
    );
    assert_eq!(with_first_row, (0..pages).collect::<Vec<_>>());
}

#[test]
fn a_first_row_without_a_title_cell_is_drawn_once() {
    for header in [Some("0"), None] {
        let (pages, with_first_row) = lay_out(header);
        assert!(
            pages >= 2,
            "the tall row continues on the next page ({pages} pages)"
        );
        assert_eq!(
            with_first_row,
            vec![0],
            "header={header:?}: no repeat on continuation pages"
        );
    }
}
