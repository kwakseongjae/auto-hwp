//! Anchored `TOP_AND_BOTTOM` (`treatAsChar="0"`, `vertRelTo="PARA"`, `vertOffset > 0`) tables
//! sharing a host paragraph with inline content (another `treatAsChar="1"` table or visible text).
//!
//! In Hancom OWPML, an anchored `<hp:tbl treatAsChar="0">` appears earlier in the host `<hp:p>`'s
//! `<hp:run>` than the inline content, but its vertical offset (`vertOffset`) places it BELOW the
//! host paragraph's inline line. Layout must place the inline content first at `para_top` and start
//! the anchored table at `max(para_top + vertOffset, inline_bottom)` without changing `Section.blocks`
//! or `Cell.blocks` indices (preserving round-trip spans and table addressing).

use std::io::{Cursor, Write};

use hwp_model::prelude::*;
use hwp_typeset::{
    block_pages, body_box, cell_caret_rect, cell_text_hit, place_doc, ApproxFontMetrics,
    NaiveLayout, PlacedDoc,
};

const PAGE_W: i32 = 59_528;
const PAGE_H: i32 = 84_186;
const MARGIN_LR: i32 = 4_251;
const MARGIN_TB: i32 = 2_834;
const MARGIN_HF: i32 = 2_835;

fn build_hwpx(section_xml: &str) -> Vec<u8> {
    let per_script = |v: &str| {
        format!(
            r#"hangul="{v}" latin="{v}" hanja="{v}" japanese="{v}" other="{v}" symbol="{v}" user="{v}""#
        )
    };
    let header = format!(
        r##"<hh:head xmlns:hh="http://www.hancom.co.kr/hwpml/2011/head" xmlns:hc="http://www.hancom.co.kr/hwpml/2011/core"><hh:refList><hh:charProperties itemCnt="2"><hh:charPr id="0" height="1000" textColor="#000000" shadeColor="none"><hh:ratio {ratio}/><hh:spacing {zero}/></hh:charPr><hh:charPr id="1" height="1400" textColor="#000000" shadeColor="none"><hh:ratio {ratio}/><hh:spacing {zero}/></hh:charPr></hh:charProperties><hh:paraProperties itemCnt="1"><hh:paraPr id="0"><hh:align horizontal="LEFT" vertical="BASELINE"/><hh:lineSpacing type="PERCENT" value="160" unit="HWPUNIT"/></hh:paraPr></hh:paraProperties></hh:refList></hh:head>"##,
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

fn sec_pr_xml() -> String {
    format!(
        r#"<hp:secPr textDirection="HORIZONTAL"><hp:pagePr landscape="WIDELY" width="{PAGE_W}" height="{PAGE_H}" gutterType="LEFT_ONLY"><hp:margin header="{MARGIN_HF}" footer="{MARGIN_HF}" gutter="0" left="{MARGIN_LR}" right="{MARGIN_LR}" top="{MARGIN_TB}" bottom="{MARGIN_TB}"/></hp:pagePr></hp:secPr>"#
    )
}

fn simple_table_xml(
    id: u32,
    treat_as_char: u8,
    vert_offset: i32,
    out_margin: i32,
    rows: &[(i32, &str)],
) -> String {
    let total_h: i32 = rows.iter().map(|(h, _)| *h).sum();
    let mut trs = String::new();
    for (ri, (h, label)) in rows.iter().enumerate() {
        trs.push_str(&format!(
            r#"<hp:tr><hp:tc header="0" borderFillIDRef="0"><hp:subList><hp:p paraPrIDRef="0"><hp:run charPrIDRef="0"><hp:t>{label}</hp:t></hp:run></hp:p></hp:subList><hp:cellAddr colAddr="0" rowAddr="{ri}"/><hp:cellSpan colSpan="1" rowSpan="1"/><hp:cellSz width="48000" height="{h}"/><hp:cellMargin left="283" right="283" top="141" bottom="141"/></hp:tc></hp:tr>"#
        ));
    }
    format!(
        r#"<hp:tbl id="{id}" zOrder="0" textWrap="TOP_AND_BOTTOM" textFlow="BOTH_SIDES" pageBreak="CELL" repeatHeader="1" rowCnt="{}" colCnt="1" noAdjust="1"><hp:sz width="48000" widthRelTo="ABSOLUTE" height="{total_h}" heightRelTo="ABSOLUTE" protect="0"/><hp:pos treatAsChar="{treat_as_char}" affectLSpacing="0" flowWithText="1" allowOverlap="0" holdAnchorAndSO="0" vertRelTo="PARA" horzRelTo="PARA" vertAlign="TOP" horzAlign="LEFT" vertOffset="{vert_offset}" horzOffset="0"/><hp:outMargin left="{out_margin}" right="{out_margin}" top="{out_margin}" bottom="{out_margin}"/>{trs}</hp:tbl>"#,
        rows.len()
    )
}

fn first_glyph_y(placed: &PlacedDoc, ch: char) -> Option<(usize, f64)> {
    for (pi, pg) in placed.pages.iter().enumerate() {
        if let Some(g) = pg.glyphs.iter().find(|g| g.ch == ch) {
            return Some((pi, g.baseline));
        }
    }
    None
}

fn first_top_table_box(placed: &PlacedDoc, block: usize) -> Option<(usize, f64, f64)> {
    for (pi, pg) in placed.pages.iter().enumerate() {
        if let Some(t) = pg
            .tables
            .iter()
            .find(|t| t.ancestors.is_empty() && t.block == block)
        {
            return Some((pi, t.y, t.h));
        }
    }
    None
}

/// Synthetic reproduction of a host paragraph carrying an anchored multi-row table
/// (`treatAsChar="0"`, `textWrap="TOP_AND_BOTTOM"`, `vertRelTo="PARA"`, `vertOffset="7306"`)
/// BEFORE an inline summary/header table (`treatAsChar="1"`, height `5960`, `outMargin="283"`).
#[test]
fn anchored_para_table_sits_below_inline_table_in_same_host_paragraph() {
    let page1_tbl = simple_table_xml(100, 1, 0, 141, &[(68_000, "일쪽표")]);
    let title_tbl = simple_table_xml(101, 1, 0, 283, &[(4_251, "제목상자")]);
    let big_tbl = simple_table_xml(
        102,
        0,
        7_306,
        141,
        &[(29_246, "일항"), (41_940, "이항"), (59_923, "삼항")],
    );
    let header_tbl = simple_table_xml(103, 1, 0, 283, &[(2_980, "갑열"), (2_980, "을열")]);
    let sec_xml = format!(
        r#"<hs:sec xmlns:hs="http://www.hancom.co.kr/hwpml/2011/section" xmlns:hp="http://www.hancom.co.kr/hwpml/2011/paragraph">
          <hp:p id="1" paraPrIDRef="0"><hp:run charPrIDRef="0">{sec_pr}{page1_tbl}<hp:t/></hp:run></hp:p>
          <hp:p id="2" paraPrIDRef="0" pageBreak="1"><hp:run charPrIDRef="0"><hp:t>머리글</hp:t></hp:run><hp:linesegarray><hp:lineseg textpos="0" vertpos="0" vertsize="1000" textheight="1000" baseline="850" spacing="600" horzpos="0" horzsize="51024" flags="393216"/></hp:linesegarray></hp:p>
          <hp:p id="3" paraPrIDRef="0"><hp:run charPrIDRef="0">{title_tbl}<hp:t/></hp:run><hp:linesegarray><hp:lineseg textpos="0" vertpos="1600" vertsize="4817" textheight="4817" baseline="4094" spacing="300" horzpos="0" horzsize="51024" flags="393216"/></hp:linesegarray></hp:p>
          <hp:p id="4" paraPrIDRef="0"><hp:run charPrIDRef="0">{big_tbl}{header_tbl}<hp:t/></hp:run><hp:linesegarray><hp:lineseg textpos="0" vertpos="6717" vertsize="6526" textheight="6526" baseline="5547" spacing="900" horzpos="0" horzsize="51024" flags="393216"/></hp:linesegarray></hp:p>
        </hs:sec>"#,
        sec_pr = sec_pr_xml(),
    );

    let doc = hwp_core::Engine::open(&build_hwpx(&sec_xml)).expect("open synthetic hwpx");
    let sec = &doc.sections[0];

    // IR block order stays XML-order (big table before header table), preserving spans & indices.
    let big_idx = sec
        .blocks
        .iter()
        .position(|b| matches!(b, Block::Table(t) if t.rows == 3))
        .expect("big table");
    let header_idx = sec
        .blocks
        .iter()
        .position(|b| matches!(b, Block::Table(t) if t.rows == 2))
        .expect("header table");
    assert!(big_idx < header_idx, "IR preserves XML table order");

    let placed = place_doc(&doc, &ApproxFontMetrics);
    let naive = NaiveLayout.layout(&doc, &ApproxFontMetrics).unwrap();
    let bp = block_pages(&doc, &ApproxFontMetrics);
    assert_eq!(placed.pages.len(), naive.pages.len(), "LOCKSTEP");

    let (_, mt, _, _) = body_box(&sec.page);
    let (hdr_page, hdr_y, _) = first_top_table_box(&placed, header_idx).expect("header placed");
    let (big_page, big_y, _) = first_top_table_box(&placed, big_idx).expect("big placed");

    // Header table must land on page 2 (0-based index 1) ABOVE the big table.
    assert_eq!(hdr_page, 1, "header table must be on page 2");
    assert_eq!(big_page, 1, "big table must start on page 2");
    assert!(
        hdr_y < big_y,
        "header table ({hdr_y}) must sit ABOVE big table ({big_y})"
    );
    // Exact Hancom vertOffset geometry: para_top = hdr_y - 283; big_y = para_top + 7306 + 141.
    let para_top = hdr_y - 283.0;
    let expected_big_y = para_top + 7_306.0 + 141.0;
    assert!(
        (big_y - expected_big_y).abs() <= 1.0,
        "big table y={big_y} expected {expected_big_y} (para_top={para_top}, mt={mt})"
    );
    assert_eq!(bp[0][header_idx], 1, "block_pages header on page 2");
    assert_eq!(bp[0][big_idx], 1, "block_pages big starts on page 2");
}

/// Mixed host paragraph holding an anchored `TOP_AND_BOTTOM` table (`vertOffset > 0`), an inline
/// `treatAsChar="1"` table, AND visible host text: the inline table and host text lay out first,
/// and the anchored table starts below both (`max(para_top + vertOffset, inline_bottom)`).
#[test]
fn anchored_para_table_sits_below_inline_table_and_host_text() {
    let anchored = simple_table_xml(200, 0, 7_500, 141, &[(4_000, "본표")]);
    let inline = simple_table_xml(201, 1, 0, 283, &[(3_000, "머리")]);
    let sec_xml = format!(
        r#"<hs:sec xmlns:hs="http://www.hancom.co.kr/hwpml/2011/section" xmlns:hp="http://www.hancom.co.kr/hwpml/2011/paragraph">
          <hp:p id="1" paraPrIDRef="0"><hp:run charPrIDRef="0">{sec_pr}</hp:run><hp:run charPrIDRef="1">{anchored}{inline}<hp:t>표제</hp:t></hp:run></hp:p>
        </hs:sec>"#,
        sec_pr = sec_pr_xml(),
    );
    let doc = hwp_core::Engine::open(&build_hwpx(&sec_xml)).expect("open");
    let placed = place_doc(&doc, &ApproxFontMetrics);
    let naive = NaiveLayout.layout(&doc, &ApproxFontMetrics).unwrap();
    let bp = block_pages(&doc, &ApproxFontMetrics);
    assert_eq!(placed.pages.len(), naive.pages.len(), "LOCKSTEP");
    let (tp, ty) = first_glyph_y(&placed, '표').expect("heading glyph");
    let (ip, iy, _) = first_top_table_box(&placed, 1).expect("inline table box");
    let (ap, ay, _) = first_top_table_box(&placed, 0).expect("anchored table box");
    assert_eq!((tp, ip, ap), (0, 0, 0));
    assert!(
        iy < ty,
        "inline table ({iy}) above trailing host text ({ty})"
    );
    assert!(ty < ay, "host text ({ty}) above anchored table ({ay})");
    assert_eq!((bp[0][0], bp[0][1]), (0, 0));
}

/// Nested `treatAsChar="0" TOP_AND_BOTTOM vertRelTo="PARA" vertOffset="1630"` table inside a table
/// cell paragraph with visible text `"기준"`: text paints ABOVE the nested table, and cell caret +
/// click-hit match the painted text position.
#[test]
fn nested_anchored_table_sits_below_cell_paragraph_text_and_caret_agrees() {
    let nested = simple_table_xml(301, 0, 1_630, 283, &[(3_000, "내부")]);
    let sec_xml = format!(
        r#"<hs:sec xmlns:hs="http://www.hancom.co.kr/hwpml/2011/section" xmlns:hp="http://www.hancom.co.kr/hwpml/2011/paragraph">
          <hp:p id="1" paraPrIDRef="0"><hp:run charPrIDRef="0">{sec_pr}
            <hp:tbl id="300" zOrder="0" textWrap="TOP_AND_BOTTOM" textFlow="BOTH_SIDES" pageBreak="CELL" repeatHeader="1" rowCnt="1" colCnt="1" noAdjust="1">
              <hp:sz width="48000" widthRelTo="ABSOLUTE" height="12000" heightRelTo="ABSOLUTE" protect="0"/>
              <hp:pos treatAsChar="1" affectLSpacing="0" flowWithText="1" allowOverlap="0" holdAnchorAndSO="0" vertRelTo="PARA" horzRelTo="PARA" vertAlign="TOP" horzAlign="LEFT" vertOffset="0" horzOffset="0"/>
              <hp:outMargin left="141" right="141" top="141" bottom="141"/>
              <hp:tr><hp:tc header="0" borderFillIDRef="0">
                <hp:subList>
                  <hp:p paraPrIDRef="0"><hp:run charPrIDRef="0">{nested}<hp:t>기준</hp:t></hp:run></hp:p>
                </hp:subList>
                <hp:cellAddr colAddr="0" rowAddr="0"/><hp:cellSpan colSpan="1" rowSpan="1"/>
                <hp:cellSz width="48000" height="12000"/><hp:cellMargin left="283" right="283" top="141" bottom="141"/>
              </hp:tc></hp:tr>
            </hp:tbl><hp:t/>
          </hp:run></hp:p>
        </hs:sec>"#,
        sec_pr = sec_pr_xml(),
    );

    let doc = hwp_core::Engine::open(&build_hwpx(&sec_xml)).expect("open nested");
    let placed = place_doc(&doc, &ApproxFontMetrics);
    let (_, text_y) = first_glyph_y(&placed, '기').expect("caption glyph");
    let nested_tbl = placed.pages[0]
        .tables
        .iter()
        .find(|t| !t.ancestors.is_empty())
        .expect("nested placed table");
    assert!(
        text_y < nested_tbl.y,
        "cell text ({text_y}) must paint ABOVE nested anchored table ({})",
        nested_tbl.y
    );

    // Caret and click-hit on "기준" (cell paragraph 0) must sit ABOVE the nested table too.
    let caret =
        cell_caret_rect(&doc, &placed, &ApproxFontMetrics, 0, 0, 0, 0, 0, 0).expect("cell caret");
    assert!(
        caret.top < nested_tbl.y,
        "caret ({}) must sit above nested table ({})",
        caret.top,
        nested_tbl.y
    );
    let hit = cell_text_hit(
        &doc,
        &placed,
        &ApproxFontMetrics,
        0,
        caret.x + 100.0,
        caret.top + caret.height * 0.5,
    )
    .expect("cell text hit");
    assert_eq!((hit.row, hit.col, hit.para), (0, 0, 0));
}

/// Forced `pageBreak="1"` on a host paragraph owning `[anchored(voff=7306), inline(tac=1)]` must
/// hoist to the first block in flow order (the inline table), keeping both tables together on page 2.
#[test]
fn forced_page_break_on_mixed_host_hoists_before_inline_table() {
    let big_tbl = simple_table_xml(401, 0, 7_306, 141, &[(6_000, "큰표")]);
    let hdr_tbl = simple_table_xml(402, 1, 0, 283, &[(3_000, "머리")]);
    let sec_xml = format!(
        r#"<hs:sec xmlns:hs="http://www.hancom.co.kr/hwpml/2011/section" xmlns:hp="http://www.hancom.co.kr/hwpml/2011/paragraph">
          <hp:p id="1" paraPrIDRef="0"><hp:run charPrIDRef="0">{sec_pr}<hp:t>첫쪽</hp:t></hp:run></hp:p>
          <hp:p id="2" paraPrIDRef="0" pageBreak="1"><hp:run charPrIDRef="0">{big_tbl}{hdr_tbl}<hp:t/></hp:run></hp:p>
        </hs:sec>"#,
        sec_pr = sec_pr_xml(),
    );
    let doc = hwp_core::Engine::open(&build_hwpx(&sec_xml)).expect("open");
    let placed = place_doc(&doc, &ApproxFontMetrics);
    let naive = NaiveLayout.layout(&doc, &ApproxFontMetrics).unwrap();
    let bp = block_pages(&doc, &ApproxFontMetrics);
    assert_eq!(placed.pages.len(), 2, "two pages");
    assert_eq!(placed.pages.len(), naive.pages.len(), "LOCKSTEP");
    // Block 1 = big_tbl, Block 2 = hdr_tbl (in XML order); both land on page 2 (index 1) with hdr above big.
    let (hp, hy, _) = first_top_table_box(&placed, 2).expect("hdr");
    let (bp_big, by, _) = first_top_table_box(&placed, 1).expect("big");
    assert_eq!((hp, bp_big), (1, 1));
    assert!(hy < by, "hdr ({hy}) above big ({by}) on page 2");
    assert_eq!((bp[0][1], bp[0][2]), (1, 1));
}

/// Nested `treatAsChar="0" TOP_AND_BOTTOM vertRelTo="PARA"` table inside a cell whose `vertOffset`
/// is smaller than the host text's line height stays above the text (no spurious deferral).
#[test]
fn nested_anchored_table_with_small_offset_stays_before_cell_text() {
    let nested = simple_table_xml(305, 0, 100, 283, &[(3_000, "내부")]);
    let sec_xml = format!(
        r#"<hs:sec xmlns:hs="http://www.hancom.co.kr/hwpml/2011/section" xmlns:hp="http://www.hancom.co.kr/hwpml/2011/paragraph">
          <hp:p id="1" paraPrIDRef="0"><hp:run charPrIDRef="0">{sec_pr}
            <hp:tbl id="304" zOrder="0" textWrap="TOP_AND_BOTTOM" textFlow="BOTH_SIDES" pageBreak="CELL" repeatHeader="1" rowCnt="1" colCnt="1" noAdjust="1">
              <hp:sz width="48000" widthRelTo="ABSOLUTE" height="12000" heightRelTo="ABSOLUTE" protect="0"/>
              <hp:pos treatAsChar="1" affectLSpacing="0" flowWithText="1" allowOverlap="0" holdAnchorAndSO="0" vertRelTo="PARA" horzRelTo="PARA" vertAlign="TOP" horzAlign="LEFT" vertOffset="0" horzOffset="0"/>
              <hp:outMargin left="141" right="141" top="141" bottom="141"/>
              <hp:tr><hp:tc header="0" borderFillIDRef="0">
                <hp:subList>
                  <hp:p paraPrIDRef="0"><hp:run charPrIDRef="1">{nested}<hp:t>뒤글</hp:t></hp:run></hp:p>
                </hp:subList>
                <hp:cellAddr colAddr="0" rowAddr="0"/><hp:cellSpan colSpan="1" rowSpan="1"/>
                <hp:cellSz width="48000" height="12000"/><hp:cellMargin left="283" right="283" top="141" bottom="141"/>
              </hp:tc></hp:tr>
            </hp:tbl><hp:t/>
          </hp:run></hp:p>
        </hs:sec>"#,
        sec_pr = sec_pr_xml(),
    );
    let doc = hwp_core::Engine::open(&build_hwpx(&sec_xml)).expect("open nested overlap");
    let placed = place_doc(&doc, &ApproxFontMetrics);
    let (_, text_y) = first_glyph_y(&placed, '뒤').expect("text glyph");
    let nested_tbl = placed.pages[0]
        .tables
        .iter()
        .find(|t| !t.ancestors.is_empty())
        .expect("nested table");
    assert!(
        nested_tbl.y < text_y,
        "small offset (100 < 1400) keeps nested table ({}) above text ({text_y})",
        nested_tbl.y
    );
}

/// Multi-column section with a mixed inline+anchored host paragraph stays in LOCKSTEP across
/// `place_doc`, `NaiveLayout`, and `block_pages`, placing the inline table above the anchored table.
#[test]
fn multi_column_mixed_host_stays_in_lockstep() {
    let big_tbl = simple_table_xml(501, 0, 7_306, 141, &[(6_000, "큰표")]);
    let hdr_tbl = simple_table_xml(502, 1, 0, 283, &[(3_000, "머리")]);
    let sec_xml = format!(
        r#"<hs:sec xmlns:hs="http://www.hancom.co.kr/hwpml/2011/section" xmlns:hp="http://www.hancom.co.kr/hwpml/2011/paragraph">
          <hp:p id="1" paraPrIDRef="0"><hp:run charPrIDRef="0">{sec_pr}<hp:ctrl><hp:colPr id="" type="NEWSPAPER" layout="LEFT" colCount="2" sameSz="1" sameGap="1134"/></hp:ctrl><hp:t>다단 시작</hp:t></hp:run></hp:p>
          <hp:p id="2" paraPrIDRef="0"><hp:run charPrIDRef="0">{big_tbl}{hdr_tbl}<hp:t/></hp:run></hp:p>
        </hs:sec>"#,
        sec_pr = sec_pr_xml(),
    );
    let doc = hwp_core::Engine::open(&build_hwpx(&sec_xml)).expect("open multi-column");
    let placed = place_doc(&doc, &ApproxFontMetrics);
    let naive = NaiveLayout.layout(&doc, &ApproxFontMetrics).unwrap();
    let bp = block_pages(&doc, &ApproxFontMetrics);
    assert_eq!(
        placed.pages.len(),
        naive.pages.len(),
        "multi-column LOCKSTEP"
    );
    let (hp, hy, _) = first_top_table_box(&placed, 2).expect("hdr");
    let (ap, ay, _) = first_top_table_box(&placed, 1).expect("big");
    assert_eq!((hp, ap), (0, 0));
    assert!(hy < ay, "hdr ({hy}) above big ({ay}) in column 0");
    assert_eq!((bp[0][1], bp[0][2]), (0, 0));
}
