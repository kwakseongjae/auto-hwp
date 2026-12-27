//! 글과 글자처럼 취급 표를 함께 품은 문단 — 표가 글 옆에 들어가지 않으면 한글은 글 줄을 먼저 놓고 표를 다음 줄에 싣는다
//! (저장 줄: 글 줄 `vertpos`, 표 줄 `vertpos + vertsize + spacing`). 예전에는 표를 먼저 놓고 글을 그 아래에 그렸다.
//! 블록 순서(`[표, 호스트]`)는 그대로 두고 조판 차례만 바꾼다.

use std::io::{Cursor, Write};

use hwp_model::prelude::*;
use hwp_typeset::{block_pages, place_doc, section_flow_order, ApproxFontMetrics, NaiveLayout};

const EM: f64 = 1_000.0;
/// 160 % 줄 간격의 한 줄.
const LINE: f64 = 1_600.0;
const TABLE_H: i32 = 5_000;
/// 표 바깥 여백(위 · 아래 각각).
const OUT: i32 = 140;
/// 본문 폭 = 59,528 − 2 × 4,251.
const WIDE: i32 = 50_900;

fn hwpx(body: &str) -> SemanticDoc {
    let header = r##"<hh:head xmlns:hh="http://www.hancom.co.kr/hwpml/2011/head" xmlns:hc="http://www.hancom.co.kr/hwpml/2011/core"><hh:refList><hh:charProperties itemCnt="1"><hh:charPr id="0" height="1000" textColor="#000000" shadeColor="none"/></hh:charProperties><hh:paraProperties itemCnt="2"><hh:paraPr id="0"><hh:align horizontal="LEFT" vertical="BASELINE"/><hh:lineSpacing type="PERCENT" value="160" unit="HWPUNIT"/></hh:paraPr><hh:paraPr id="1"><hh:align horizontal="LEFT" vertical="BASELINE"/><hh:margin><hc:intent value="0" unit="HWPUNIT"/><hc:left value="0" unit="HWPUNIT"/><hc:right value="0" unit="HWPUNIT"/><hc:prev value="0" unit="HWPUNIT"/><hc:next value="700" unit="HWPUNIT"/></hh:margin><hh:lineSpacing type="PERCENT" value="160" unit="HWPUNIT"/></hh:paraPr></hh:paraProperties></hh:refList></hh:head>"##;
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

fn table(width: i32, cell: &str) -> String {
    format!(
        r#"<hp:tbl id="1" zOrder="0" textWrap="TOP_AND_BOTTOM" pageBreak="CELL" repeatHeader="0" rowCnt="1" colCnt="1" noAdjust="0"><hp:sz width="{width}" widthRelTo="ABSOLUTE" height="{TABLE_H}" heightRelTo="ABSOLUTE" protect="0"/><hp:pos treatAsChar="1" vertRelTo="PARA" horzRelTo="PARA" vertAlign="TOP" horzAlign="LEFT" vertOffset="0" horzOffset="0"/><hp:outMargin left="{OUT}" right="{OUT}" top="{OUT}" bottom="{OUT}"/><hp:tr><hp:tc header="0" hasMargin="1" borderFillIDRef="0"><hp:subList vertAlign="TOP">{cell}</hp:subList><hp:cellAddr colAddr="0" rowAddr="0"/><hp:cellSpan colSpan="1" rowSpan="1"/><hp:cellSz width="{width}" height="{TABLE_H}"/><hp:cellMargin left="0" right="0" top="0" bottom="0"/></hp:tc></hp:tr></hp:tbl>"#
    )
}

fn plain_cell(text: &str) -> String {
    format!(r#"<hp:p paraPrIDRef="0"><hp:run charPrIDRef="0"><hp:t>{text}</hp:t></hp:run></hp:p>"#)
}

/// 한 문단: 표 앞의 글 · 표 · 표 뒤의 글, 그리고 저장된 줄 `(textpos, vertpos, vertsize, spacing)`.
fn host(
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

struct Seen {
    first: f64,
    text: f64,
    table: f64,
    end: f64,
}

/// 첫 문단 · 글(`mark`)의 기준선, 표 위 끝, 끝 문단의 기준선 — 모두 1쪽. 세 조판 걸음의 쪽 수도 맞춘다.
fn seen(doc: &SemanticDoc, mark: char) -> Seen {
    let placed = place_doc(doc, &ApproxFontMetrics);
    let naive = NaiveLayout.layout(doc, &ApproxFontMetrics).unwrap();
    assert_eq!(placed.pages.len(), 1);
    assert_eq!(naive.pages.len(), 1, "LOCKSTEP");
    let page = &placed.pages[0];
    let baseline = |ch: char| {
        let glyph = page.glyphs.iter().find(|g| g.ch == ch);
        glyph.unwrap_or_else(|| panic!("{ch} is drawn")).baseline
    };
    Seen {
        first: baseline('첫'),
        text: baseline(mark),
        table: page.tables[0].y,
        end: baseline('끝'),
    }
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1.0
}

/// 글 한 줄 → 표 줄(표 + 바깥 여백 + 줄 간격) → 다음 문단.
fn assert_text_then_table(seen: &Seen) {
    let ascent = seen.first - f64::from(2_834 + 2_835);
    assert!(
        near(seen.text - seen.first, LINE),
        "글은 다음 줄: {}",
        seen.text - seen.first
    );
    let text_top = seen.text - ascent;
    assert!(
        near(seen.table - text_top, LINE + f64::from(OUT)),
        "{}",
        seen.table - text_top
    );
    let table_line = f64::from(TABLE_H + 2 * OUT) + (LINE - EM);
    assert!(
        near(seen.end - seen.text, LINE + table_line),
        "{}",
        seen.end - seen.text
    );
}

#[test]
fn text_before_a_wide_table_is_laid_above_it() {
    let lines = [(0, 1_600, 1_000, 600), (4, 3_200, TABLE_H + 2 * OUT, 600)];
    for lines in [&lines[..], &[]] {
        // 저장 줄이 없으면(고친 뒤 저장한 문단) 폭으로 같은 답을 낸다.
        let doc = hwpx(&host(
            0,
            "(단위)",
            &table(WIDE, &plain_cell("칸")),
            "",
            lines,
        ));
        // 저장된 호스트 줄이 하나도 없는 문서는 표 줄의 간격을 셈하지 않는다(#647).
        if lines.is_empty() {
            assert!(seen(&doc, '단').text < seen(&doc, '단').table);
        } else {
            assert_text_then_table(&seen(&doc, '단'));
        }
        assert_eq!(section_flow_order(&doc.sections[0]), vec![0, 2, 1, 3]);
        assert!(
            matches!(doc.sections[0].blocks[1], Block::Table(_)),
            "블록 순서는 그대로"
        );
    }
}

/// `글<hp:lineBreak/>[표]` — 강제 줄바꿈 다음의 빈 줄이 표가 앉는 줄이다. 그 줄을 따로 세지 않는다.
#[test]
fn the_line_after_a_forced_break_is_the_tables() {
    let lines = [(0, 1_600, 1_000, 600), (5, 3_200, TABLE_H + 2 * OUT, 600)];
    let tbl = table(30_000, &plain_cell("칸"));
    for before in ["(단위)<hp:lineBreak/>", "(단위)<hp:lineBreak/>  "] {
        assert_text_then_table(&seen(&hwpx(&host(0, before, &tbl, "", &lines)), '단'));
        // 폭이 좁은 표라도 줄바꿈이 있으면 다음 줄이다.
        let unstored = hwpx(&host(0, before, &tbl, "", &[]));
        assert_eq!(section_flow_order(&unstored.sections[0]), vec![0, 2, 1, 3]);
    }
}

#[test]
fn a_table_that_may_share_the_texts_line_keeps_its_order() {
    let narrow = table(10_000, &plain_cell("칸"));
    for lines in [&[(0, 1_600, TABLE_H + 2 * OUT, 600)][..], &[]] {
        let doc = hwpx(&host(0, "(단위)", &narrow, "", lines));
        assert_eq!(section_flow_order(&doc.sections[0]), vec![0, 1, 2, 3]);
    }
    // 표 앞뒤에 다 글이 있으면 갈라 놓지 않는다.
    let lines = [
        (0, 1_600, 1_000, 600),
        (4, 3_200, TABLE_H, 600),
        (12, 9_000, 1_000, 600),
    ];
    let doc = hwpx(&host(
        0,
        "앞글",
        &table(WIDE, &plain_cell("칸")),
        "뒷글",
        &lines,
    ));
    assert_eq!(section_flow_order(&doc.sections[0]), vec![0, 1, 2, 3]);
}

/// 표 다음 줄의 글: 표 줄도 줄 간격을 갖는다.
#[test]
fn text_after_a_table_starts_past_the_table_lines_spacing() {
    let lines = [(0, 1_600, TABLE_H + 2 * OUT, 600), (8, 7_480, 1_000, 600)];
    let doc = hwpx(&host(
        0,
        "",
        &table(WIDE, &plain_cell("칸")),
        "주석",
        &lines,
    ));
    let seen = seen(&doc, '주');
    let table_line = f64::from(TABLE_H + 2 * OUT) + (LINE - EM);
    assert!(
        near(seen.text - seen.first, LINE + table_line),
        "{}",
        seen.text - seen.first
    );
    assert!(near(seen.end - seen.text, LINE));
}

/// 문단 아래 간격은 문단 끝, 곧 표 다음이다.
#[test]
fn the_paragraphs_space_after_follows_the_table() {
    let lines = [(0, 1_600, 1_000, 600), (4, 3_200, TABLE_H + 2 * OUT, 600)];
    let tbl = table(WIDE, &plain_cell("칸"));
    let without = seen(&hwpx(&host(0, "(단위)", &tbl, "", &lines)), '단');
    let spaced = hwpx(&host(1, "(단위)", &tbl, "", &lines));
    let gap = spaced
        .para_shapes
        .iter()
        .map(|s| s.space_after)
        .max()
        .unwrap_or(0);
    assert!(gap > 0);
    let with = seen(&spaced, '단');
    assert!(near(with.table, without.table));
    assert!(near(with.end - without.end, f64::from(gap)));
}

/// 쪽 나누기 앞에서: 글과 표가 함께 다음 쪽으로 간다.
#[test]
fn a_page_break_before_the_host_goes_before_its_text() {
    let lines = [(0, 0, 1_000, 600), (4, 1_600, TABLE_H + 2 * OUT, 600)];
    let body = host(0, "(단위)", &table(WIDE, &plain_cell("칸")), "", &lines).replacen(
        "<hp:p id=\"1\"",
        "<hp:p id=\"1\" pageBreak=\"1\"",
        1,
    );
    let doc = hwpx(&body);
    assert_eq!(
        block_pages(&doc, &ApproxFontMetrics),
        vec![vec![0, 1, 1, 1]]
    );
    assert_eq!(
        NaiveLayout
            .layout(&doc, &ApproxFontMetrics)
            .unwrap()
            .pages
            .len(),
        2
    );
    assert_eq!(place_doc(&doc, &ApproxFontMetrics).pages.len(), 2);
}

/// 칸 안에서도 같다 — 칸 글 아래에 안쪽 표가 앉고, 행은 둘을 다 담는다.
#[test]
fn cell_text_before_a_nested_table_is_laid_above_it() {
    let lines = [(0, 0, 1_000, 600), (3, 1_600, TABLE_H + 2 * OUT, 600)];
    for lines in [&lines[..], &[]] {
        let inner = host(0, "제목줄", &table(19_800, &plain_cell("속")), "", lines);
        let doc = hwpx(&host(0, "", &table(20_000, &inner), "", &[]));
        let placed = place_doc(&doc, &ApproxFontMetrics);
        let page = &placed.pages[0];
        let outer = page
            .tables
            .iter()
            .find(|t| t.ancestors.is_empty())
            .expect("outer");
        let nested = page
            .tables
            .iter()
            .find(|t| !t.ancestors.is_empty())
            .expect("nested");
        let pad = hwp_model::document::CELL_PAD_DEFAULT / 2.0; // 칸 위쪽 여백
        let title = page.glyphs.iter().find(|g| g.ch == '제').expect("title");
        assert!(
            title.baseline < nested.y,
            "{} · {}",
            title.baseline,
            nested.y
        );
        assert!(
            near(nested.y - outer.y, pad + LINE + f64::from(OUT)),
            "{} · 행 {}",
            nested.y - outer.y,
            outer.h
        );
        assert!(nested.y + nested.h <= outer.y + outer.h + 1.0);
        let Block::Table(t) = &doc.sections[0].blocks[1] else {
            panic!("outer table");
        };
        assert_eq!(
            hwp_typeset::cell_flow_order(&t.cells[0].blocks, &doc),
            vec![1, 0]
        );
    }
}
