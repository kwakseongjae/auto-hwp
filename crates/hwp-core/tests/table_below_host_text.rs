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
        let pad = 0.0; // 위 정렬 칸(`vertAlign="TOP"`)은 제 위 여백(`<hp:cellMargin top="0">`) 바로 아래에서 시작한다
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

/// 저장된 호스트 줄을 가진 다른 표 — 문서에 저장 줄이 남아 있어야 고친 문단의 표 줄 간격을 셈한다(#647).
fn other_table() -> String {
    host(
        0,
        "",
        &table(WIDE, &plain_cell("다른")),
        "",
        &[(0, 0, TABLE_H + 2 * OUT, 600)],
    )
}

/// 그려진 글자와 표의 자리. 고친 문서와 저장해 다시 연 문서가 같아야 한다.
fn drawn(doc: &SemanticDoc) -> Vec<(usize, i64, String)> {
    let placed = place_doc(doc, &ApproxFontMetrics);
    let mut out = Vec::new();
    for (p, page) in placed.pages.iter().enumerate() {
        for g in &page.glyphs {
            out.push((p, g.baseline.round() as i64, g.ch.to_string()));
        }
        for t in &page.tables {
            out.push((p, t.y.round() as i64, format!("[{}]", t.h.round())));
        }
    }
    out.sort();
    out
}

fn assert_reopens_as_edited(what: &str, doc: &SemanticDoc) {
    let saved = hwp_core::serialize_hwpx(doc).expect("save");
    let reopened = hwp_core::Engine::open(&saved).expect("reopen");
    assert_eq!(drawn(doc), drawn(&reopened), "{what}");
}

/// 글과 표를 함께 품은 문단을 고치면 한컴이 저장한 줄이 파일에서 빠진다 — 메모리의 문서도 그 줄 없이 놓아야 다시 연 화면과 같다.
#[test]
fn an_edited_host_looks_as_it_will_reopen() {
    use hwp_ops::Op;
    let above = |width: i32, text: &str, pos: u32| {
        let lines = [(0, 1_600, 1_000, 600), (pos, 3_200, TABLE_H + 2 * OUT, 0)];
        hwpx(&(host(1, text, &table(width, &plain_cell("칸")), "", &lines) + &other_table()))
    };
    let after = || {
        let lines = [(0, 1_600, TABLE_H + 2 * OUT, 600), (8, 7_480, 1_000, 600)];
        hwpx(&(host(0, "", &table(WIDE, &plain_cell("칸")), "주석", &lines) + &other_table()))
    };
    let shape = |line_spacing_pct, align| Op::SetParagraphShape {
        section: 0,
        block: 2,
        patch: ParaShapePatch {
            line_spacing_pct,
            align,
            ..Default::default()
        },
    };
    let ops = [
        ("줄 간격", shape(Some(200), None)),
        ("맞춤", shape(None, Some(HorizontalAlign::Center))),
        (
            "표 지움",
            Op::DeleteBlock {
                section: 0,
                index: 1,
            },
        ),
        (
            "글자처럼 취급 끔",
            Op::SetTableProps {
                section: 0,
                index: 1,
                path: None,
                props: TablePropsPatch {
                    treat_as_char: Some(false),
                    ..Default::default()
                },
            },
        ),
    ];
    for (name, op) in &ops {
        for (kind, mut doc) in [
            ("넓은 표", above(WIDE, "(단위)", 4)),
            // 글이 짧아 저장 줄이 없으면 표가 글 옆에 설 수도 있는 폭
            ("좁은 표", above(47_000, "(단위)", 4)),
            ("강제 줄바꿈", above(30_000, "(단위)<hp:lineBreak/>", 5)),
            (
                "강제 줄바꿈과 빈칸",
                above(30_000, "(단위)<hp:lineBreak/>  ", 5),
            ),
            ("표 다음 글", after()),
        ] {
            hwp_ops::apply(&mut doc, op).expect(name);
            assert_reopens_as_edited(&format!("{name} · {kind}"), &doc);
        }
    }
}

/// 칸을 고치면 그 칸의 저장 줄도 함께 빠진다.
#[test]
fn an_edited_cell_with_a_nested_table_looks_as_it_will_reopen() {
    let lines = [(0, 0, 1_000, 600), (3, 1_600, TABLE_H + 2 * OUT, 600)];
    for width in [19_800, 17_500, 12_000] {
        let inner = host(1, "제목줄", &table(width, &plain_cell("속")), "", &lines);
        let mut doc = hwpx(&(host(0, "", &table(20_000, &inner), "", &[]) + &other_table()));
        hwp_ops::apply(
            &mut doc,
            &hwp_ops::Op::SetTableCell {
                section: 0,
                index: 1,
                row: 0,
                col: 0,
                runs: vec![hwp_ops::RunSpec {
                    text: "고친 제목".into(),
                    ..Default::default()
                }],
            },
        )
        .expect("edit the cell");
        assert_reopens_as_edited(&format!("{width}"), &doc);
    }
}

/// 저장 줄이 없을 때의 폭 셈: 한글은 글자 크기만큼 자리를 차지한다 — 표만으로는 줄에 들어가도 글과 함께면 못 들어간다.
#[test]
fn without_stored_lines_the_texts_width_counts() {
    // 본문 폭 51,026 · 글 여덟 자(한글 6 · 괄호 2) = 넉넉히 잡아도 6,100 남짓
    let order = |width: i32| {
        let doc = hwpx(&host(
            0,
            "(단위천만원임)",
            &table(width, &plain_cell("칸")),
            "",
            &[],
        ));
        section_flow_order(&doc.sections[0])
    };
    assert_eq!(order(45_500), vec![0, 2, 1, 3], "글 옆에 못 들어간다");
    assert_eq!(order(40_000), vec![0, 1, 2, 3], "글 옆에 들어갈 수 있다");
}

/// 칸 안에서도 문단 아래 간격은 표 다음이다.
#[test]
fn the_space_after_a_cell_host_follows_the_nested_table() {
    let gap = |shape: u8| {
        let lines = [(0, 0, 1_000, 600), (3, 1_600, TABLE_H + 2 * OUT, 600)];
        let inner = host(
            shape,
            "제목줄",
            &table(19_800, &plain_cell("속")),
            "",
            &lines,
        ) + &plain_cell("뒷줄");
        let doc = hwpx(&host(0, "", &table(20_000, &inner), "", &[]));
        let page = &place_doc(&doc, &ApproxFontMetrics).pages[0];
        let at = |ch: char| {
            page.glyphs
                .iter()
                .find(|g| g.ch == ch)
                .expect("drawn")
                .baseline
        };
        let nested = page
            .tables
            .iter()
            .find(|t| !t.ancestors.is_empty())
            .expect("nested")
            .y;
        let after = doc
            .para_shapes
            .iter()
            .map(|s| s.space_after)
            .max()
            .unwrap_or(0);
        (nested - at('제'), at('뒷') - nested, f64::from(after))
    };
    let (plain, spaced) = (gap(0), gap(1));
    assert!(
        near(plain.0, spaced.0),
        "글과 표 사이는 그대로: {} · {}",
        plain.0,
        spaced.0
    );
    assert!(
        near(spaced.1 - plain.1, spaced.2),
        "표 다음에 간격: {} · {}",
        plain.1,
        spaced.1
    );
}

/// 문단 아래 간격은 한 번, 표 다음에만 든다 — 한 단 · 두 단 모두 쪽 셈 · 놓기 · 쪽 찾기가 같은 답을 낸다.
#[test]
fn every_walk_counts_the_space_after_once() {
    let lines = [(0, 0, 1_000, 600), (4, 1_600, TABLE_H + 2 * OUT, 600)];
    let one = |width: i32| host(1, "(단위)", &table(width, &plain_cell("칸")), "", &lines);
    for (columns, width) in [(1, WIDE), (2, 23_000)] {
        for n in 1..=45 {
            let mut doc = hwpx(&one(width).repeat(n));
            // 단 배치가 있으면 여러 단 걸음을 탄다.
            if let (2.., Block::Paragraph(first)) = (columns, &mut doc.sections[0].blocks[0]) {
                first.column_layout_before = Some(ColumnLayout {
                    widths: vec![width; columns],
                    gaps: vec![2_000; columns - 1],
                    ..Default::default()
                });
            }
            let placed = place_doc(&doc, &ApproxFontMetrics).pages.len();
            let naive = NaiveLayout
                .layout(&doc, &ApproxFontMetrics)
                .unwrap()
                .pages
                .len();
            let last = block_pages(&doc, &ApproxFontMetrics)[0]
                .iter()
                .max()
                .copied()
                .unwrap_or(0);
            assert_eq!(
                (placed, placed),
                (naive, last as usize + 1),
                "{columns}단 × {n}"
            );
        }
    }
}

/// 저장 줄이 없는 문단의 표 줄도 문단의 줄 간격을 갖는다(문서에 저장된 호스트 줄이 있을 때 — #647).
#[test]
fn a_host_without_stored_lines_keeps_the_paragraphs_spacing() {
    let body = host(0, "(단위)", &table(WIDE, &plain_cell("칸")), "", &[])
        + &plain_cell("뒷줄")
        + &other_table();
    let seen = seen(&hwpx(&body), '뒷');
    assert!(near(
        seen.text - (seen.table + f64::from(TABLE_H + OUT)) - (LINE - EM),
        seen.first - f64::from(2_834 + 2_835)
    ));
}

/// 칸 안 안쪽 표 다음의 문단은 표 줄의 줄 간격 아래에서 시작한다.
#[test]
fn the_paragraph_after_a_nested_table_clears_its_lines_spacing() {
    let lines = [(0, 0, 1_000, 600), (3, 1_600, TABLE_H + 2 * OUT, 600)];
    let inner =
        host(0, "제목줄", &table(19_800, &plain_cell("속")), "", &lines) + &plain_cell("뒷줄");
    let doc = hwpx(&host(0, "", &table(20_000, &inner), "", &[]));
    let page = &place_doc(&doc, &ApproxFontMetrics).pages[0];
    let at = |ch: char| {
        page.glyphs
            .iter()
            .find(|g| g.ch == ch)
            .expect("drawn")
            .baseline
    };
    let nested = page
        .tables
        .iter()
        .find(|t| !t.ancestors.is_empty())
        .expect("nested");
    let ascent = at('첫') - f64::from(2_834 + 2_835);
    let gap = at('뒷') - ascent - (nested.y + nested.h + f64::from(OUT));
    assert!(near(gap, LINE - EM), "{gap}");
}
