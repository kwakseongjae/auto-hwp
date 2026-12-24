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

fn ir_text_run(text: &str) -> Run {
    Run {
        char_shape: 0,
        char_ref: None,
        content: vec![Inline::Text(text.into())],
    }
}

fn ir_simple_table(
    height: i32,
    width: i32,
    label: &str,
    src_span: (usize, usize),
    in_host_line: bool,
    para_anchor_vert_offset: Option<i32>,
) -> Block {
    let para = Paragraph {
        para_shape: 0,
        runs: vec![ir_text_run(label)],
        ..Paragraph::default()
    };
    let cell = Cell {
        row: 0,
        col: 0,
        blocks: vec![Block::Paragraph(para)],
        width: Some(width),
        padding: Some([283, 283, 141, 141]),
        ..Cell::default()
    };
    Block::Table(Table {
        rows: 1,
        cols: 1,
        cells: vec![cell],
        col_widths: vec![width],
        row_heights: vec![height],
        outer_margin_top: 141,
        outer_margin_bottom: 141,
        outer_margin_left: 141,
        outer_margin_right: 141,
        in_host_line,
        para_anchor_vert_offset,
        src_span: Some(src_span),
        ..Table::default()
    })
}

fn ir_multi_column_doc(
    column_break_before_host: bool,
    big_height: i32,
    big_vert_offset: i32,
) -> SemanticDoc {
    let lead = Paragraph {
        para_shape: 0,
        runs: vec![ir_text_run("다단 시작")],
        column_layout_before: Some(ColumnLayout {
            widths: vec![24_000, 24_000],
            gaps: vec![2_000],
            ..ColumnLayout::default()
        }),
        ..Paragraph::default()
    };
    let mut blocks = vec![Block::Paragraph(lead)];
    if column_break_before_host {
        blocks.push(Block::Paragraph(Paragraph {
            para_shape: 0,
            runs: vec![ir_text_run("둘째 단")],
            column_break_before: true,
            ..Paragraph::default()
        }));
    }
    // Emitted in XML order: anchored table first, inline table second, enclosing host paragraph last.
    blocks.push(ir_simple_table(
        big_height,
        22_000,
        "큰표",
        (10, 20),
        false,
        Some(big_vert_offset),
    ));
    blocks.push(ir_simple_table(3_000, 22_000, "머리", (20, 30), true, None));
    blocks.push(Block::Paragraph(Paragraph {
        para_shape: 0,
        is_table_anchor: true,
        source: Some(ParaSource {
            span: (0, 40),
            para_pr: None,
            style: None,
            id: None,
            simple: false,
            shape_edit_runs: None,
            elements: Vec::new(),
            elements_edited: false,
            text_zone: None,
        }),
        ..Paragraph::default()
    }));
    SemanticDoc {
        char_shapes: vec![CharShape {
            height: 1_000,
            ..CharShape::default()
        }],
        para_shapes: vec![ParaShape::default()],
        sections: vec![Section {
            page: PageSetup {
                width: PAGE_W,
                height: PAGE_H,
                margin_left: MARGIN_LR,
                margin_right: MARGIN_LR,
                margin_top: MARGIN_TB,
                margin_bottom: MARGIN_TB,
                margin_header: MARGIN_HF,
                margin_footer: MARGIN_HF,
                ..PageSetup::default()
            },
            blocks,
            ..Section::default()
        }],
        ..SemanticDoc::default()
    }
}

/// Multi-column section constructed directly in IR (setting both `column_layout_before` and
/// `para_anchor_vert_offset`, since the HWPX parser does not yet emit `column_layout_before`)
/// genuinely enters `layout_columns`, `place_doc_columns`, and `block_pages_columns` and keeps all
/// three paths in LOCKSTEP:
/// 1. Same-column case: inline table lands above the anchored table in column 0.
/// 2. Cross-page deferred overflow in column 1: inline table lands in column 1 of page 0, while
///    the anchored table's `vertOffset` pushes it onto page 1 across all three multi-column walks.
#[test]
fn multi_column_mixed_host_stays_in_lockstep() {
    // 1. Same-column ordering in column 0.
    let same_col = ir_multi_column_doc(false, 6_000, 7_306);
    let placed = place_doc(&same_col, &ApproxFontMetrics);
    let naive = NaiveLayout.layout(&same_col, &ApproxFontMetrics).unwrap();
    let bp = block_pages(&same_col, &ApproxFontMetrics);
    assert_eq!(placed.pages.len(), 1);
    assert_eq!(placed.pages.len(), naive.pages.len(), "LOCKSTEP same-col");
    let (hp, hy, _) = first_top_table_box(&placed, 2).expect("hdr");
    let (ap, ay, _) = first_top_table_box(&placed, 1).expect("big");
    assert_eq!((hp, ap), (0, 0));
    assert!(hy < ay, "hdr ({hy}) above big ({ay}) in column 0");
    assert_eq!((bp[0][1], bp[0][2]), (0, 0));

    // 2. Column-1 deferred overflow onto page 2 — exercises `flow_plan` + `AnchorOrigin` in all
    //    three multi-column walks (`layout_columns`, `place_doc_columns`, `block_pages_columns`).
    let overflow = ir_multi_column_doc(true, 20_000, 60_000);
    let placed = place_doc(&overflow, &ApproxFontMetrics);
    let naive = NaiveLayout.layout(&overflow, &ApproxFontMetrics).unwrap();
    let bp = block_pages(&overflow, &ApproxFontMetrics);
    let (body_x, _, _, _) = body_box(&overflow.sections[0].page);
    // Blocks: [0: lead, 1: col2 para, 2: big_tbl (deferred), 3: hdr_tbl (inline), 4: host_p]
    let hdr_placed = placed.pages[0]
        .tables
        .iter()
        .find(|t| t.ancestors.is_empty() && t.block == 3)
        .expect("hdr placed in page 0 col 1");
    assert!(
        hdr_placed.x > body_x + 24_000.0,
        "hdr ({}) must sit in column 1 (body_x={body_x}), proving multi-column path ran",
        hdr_placed.x
    );
    assert_eq!(
        placed.pages.len(),
        2,
        "place_doc_columns overflows to page 2"
    );
    assert_eq!(naive.pages.len(), 2, "layout_columns LOCKSTEP to page 2");
    let (big_page, _, _) = first_top_table_box(&placed, 2).expect("big placed");
    assert_eq!(big_page, 1, "deferred big_tbl lands on page 2");
    assert_eq!(bp[0][3], 0, "block_pages_columns: hdr on page 1");
    assert_eq!(bp[0][2], 1, "block_pages_columns: deferred big on page 2");
}

/// Intentional rule split (section body vs table cell):
/// A text-only host paragraph (visible text + anchored `TOP_AND_BOTTOM` `vertRelTo="PARA"` table
/// with `vertOffset > 0`, and NO inline `treatAsChar="1"` table) keeps the legacy `table → text`
/// order at **section level** (to preserve the locked public oracle page-count baseline until
/// mid-row cell splitting lands), whereas the same structure inside a **table cell** defers the
/// table below the text (`nested_anchored_table_sits_below_cell_paragraph_text_and_caret_agrees`).
#[test]
fn section_text_only_host_keeps_legacy_table_before_text_order() {
    let anchored = simple_table_xml(601, 0, 2_500, 141, &[(4_000, "본표")]);
    let sec_xml = format!(
        r#"<hs:sec xmlns:hs="http://www.hancom.co.kr/hwpml/2011/section" xmlns:hp="http://www.hancom.co.kr/hwpml/2011/paragraph">
          <hp:p id="1" paraPrIDRef="0"><hp:run charPrIDRef="0">{sec_pr}{anchored}<hp:t>문단글</hp:t></hp:run></hp:p>
        </hs:sec>"#,
        sec_pr = sec_pr_xml(),
    );
    let doc = hwp_core::Engine::open(&build_hwpx(&sec_xml)).expect("open text-only host");
    let Block::Table(t) = &doc.sections[0].blocks[0] else {
        panic!("expected table at block 0");
    };
    assert_eq!(t.para_anchor_vert_offset, Some(2_500));

    let placed = place_doc(&doc, &ApproxFontMetrics);
    let naive = NaiveLayout.layout(&doc, &ApproxFontMetrics).unwrap();
    assert_eq!(placed.pages.len(), naive.pages.len(), "LOCKSTEP");
    let (tp, tbl_y, _) = first_top_table_box(&placed, 0).expect("anchored table");
    let (gp, text_y) = first_glyph_y(&placed, '문').expect("host text glyph");
    assert_eq!((tp, gp), (0, 0));
    assert!(
        tbl_y < text_y,
        "section text-only host must stay table ({tbl_y}) before text ({text_y}) until mid-row split lands"
    );
    assert_eq!(
        hwp_typeset::section_flow_order(&doc.sections[0]),
        vec![0, 1],
        "section_flow_order leaves text-only host in XML order"
    );
}

/// `SetTableProps` toggling `treat_as_char` keeps `para_anchor_vert_offset` in sync with what
/// `serialize_hwpx` saves and re-opening parses back — so in-memory layout order matches the
/// reopened file for both top-level and nested tables in both directions (`0 → 1` and `1 → 0`).
#[test]
fn set_table_props_treat_as_char_layout_matches_reopened_hwpx() {
    // 1. Top-level mixed host: [anchored(tac=0, voff=7306), inline(tac=1)]
    let big_tbl = simple_table_xml(701, 0, 7_306, 141, &[(6_000, "큰표")]);
    let hdr_tbl = simple_table_xml(702, 1, 0, 283, &[(3_000, "머리")]);
    let sec_xml = format!(
        r#"<hs:sec xmlns:hs="http://www.hancom.co.kr/hwpml/2011/section" xmlns:hp="http://www.hancom.co.kr/hwpml/2011/paragraph">
          <hp:p id="1" paraPrIDRef="0"><hp:run charPrIDRef="0">{sec_pr}{big_tbl}{hdr_tbl}<hp:t/></hp:run></hp:p>
        </hs:sec>"#,
        sec_pr = sec_pr_xml(),
    );
    let mut doc = hwp_core::Engine::open(&build_hwpx(&sec_xml)).expect("open top-level");
    let top_order = |d: &SemanticDoc| -> (Option<i32>, bool) {
        let off = match &d.sections[0].blocks[0] {
            Block::Table(t) => t.para_anchor_vert_offset,
            _ => panic!("table 0"),
        };
        let placed = place_doc(d, &ApproxFontMetrics);
        let (_, big_y, _) = first_top_table_box(&placed, 0).expect("big");
        let (_, hdr_y, _) = first_top_table_box(&placed, 1).expect("hdr");
        (off, big_y < hdr_y)
    };
    // Initially deferred: hdr above big (`big_y < hdr_y` is false).
    assert_eq!(top_order(&doc), (Some(7_306), false));

    // Toggle anchored table → treatAsChar="1": clears offset, big now paints above hdr.
    hwp_ops::apply(
        &mut doc,
        &hwp_ops::Op::SetTableProps {
            section: 0,
            index: 0,
            path: None,
            props: TablePropsPatch {
                treat_as_char: Some(true),
                ..Default::default()
            },
        },
    )
    .expect("set treat_as_char=true");
    let reopened = hwp_core::Engine::open(&hwp_core::serialize_hwpx(&doc).expect("save"))
        .expect("reopen true");
    assert_eq!(top_order(&doc), (None, true));
    assert_eq!(
        top_order(&doc),
        top_order(&reopened),
        "top-level 0→1 in-memory vs reopened"
    );

    // Toggle back → treatAsChar="0": restores original XML vertOffset=7306, hdr back above big.
    hwp_ops::apply(
        &mut doc,
        &hwp_ops::Op::SetTableProps {
            section: 0,
            index: 0,
            path: None,
            props: TablePropsPatch {
                treat_as_char: Some(false),
                ..Default::default()
            },
        },
    )
    .expect("set treat_as_char=false");
    let reopened = hwp_core::Engine::open(&hwp_core::serialize_hwpx(&doc).expect("save"))
        .expect("reopen false");
    assert_eq!(top_order(&doc), (Some(7_306), false));
    assert_eq!(
        top_order(&doc),
        top_order(&reopened),
        "top-level 1→0 in-memory vs reopened"
    );

    // 2. Nested table inside a cell: [nested(tac=0, voff=1630), text("기준")]
    let nested = simple_table_xml(704, 0, 1_630, 283, &[(3_000, "내부")]);
    let nested_xml = format!(
        r#"<hs:sec xmlns:hs="http://www.hancom.co.kr/hwpml/2011/section" xmlns:hp="http://www.hancom.co.kr/hwpml/2011/paragraph">
          <hp:p id="1" paraPrIDRef="0"><hp:run charPrIDRef="0">{sec_pr}
            <hp:tbl id="703" zOrder="0" textWrap="TOP_AND_BOTTOM" textFlow="BOTH_SIDES" pageBreak="CELL" repeatHeader="1" rowCnt="1" colCnt="1" noAdjust="1">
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
    let mut nested_doc = hwp_core::Engine::open(&build_hwpx(&nested_xml)).expect("open nested");
    let nested_order = |d: &SemanticDoc| -> (Option<i32>, bool) {
        let Block::Table(outer) = &d.sections[0].blocks[0] else {
            panic!("outer table");
        };
        let off = match &outer.cells[0].blocks[0] {
            Block::Table(inner) => inner.para_anchor_vert_offset,
            _ => panic!("inner table"),
        };
        let placed = place_doc(d, &ApproxFontMetrics);
        let (_, text_y) = first_glyph_y(&placed, '기').expect("caption glyph");
        let inner_y = placed.pages[0]
            .tables
            .iter()
            .find(|t| !t.ancestors.is_empty())
            .expect("nested placed")
            .y;
        (off, inner_y < text_y)
    };
    assert_eq!(nested_order(&nested_doc), (Some(1_630), false));

    let path = Some(vec![hwp_ops::CellStep {
        block: 0,
        row: 0,
        col: 0,
    }]);
    hwp_ops::apply(
        &mut nested_doc,
        &hwp_ops::Op::SetTableProps {
            section: 0,
            index: 0,
            path: path.clone(),
            props: TablePropsPatch {
                treat_as_char: Some(true),
                ..Default::default()
            },
        },
    )
    .expect("nested treat_as_char=true");
    let reopened = hwp_core::Engine::open(&hwp_core::serialize_hwpx(&nested_doc).expect("save"))
        .expect("reopen nested true");
    assert_eq!(nested_order(&nested_doc), (None, true));
    assert_eq!(
        nested_order(&nested_doc),
        nested_order(&reopened),
        "nested 0→1 in-memory vs reopened"
    );

    hwp_ops::apply(
        &mut nested_doc,
        &hwp_ops::Op::SetTableProps {
            section: 0,
            index: 0,
            path,
            props: TablePropsPatch {
                treat_as_char: Some(false),
                ..Default::default()
            },
        },
    )
    .expect("nested treat_as_char=false");
    let reopened = hwp_core::Engine::open(&hwp_core::serialize_hwpx(&nested_doc).expect("save"))
        .expect("reopen nested false");
    assert_eq!(nested_order(&nested_doc), (Some(1_630), false));
    assert_eq!(
        nested_order(&nested_doc),
        nested_order(&reopened),
        "nested 1→0 in-memory vs reopened"
    );
}
