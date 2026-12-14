//! #637 — 아래쪽 쪽 번호의 세로 자리. 직접 만든 최소 HWPX(A4 · 아래쪽 가운데 「- N -」)로 「열기 → 쪽 배치」 경로를 지킨다.
//!
//! 한컴은 아래쪽 쪽 번호의 기준선을 **쪽 높이 − 아래 여백** 에서 약 0.25 em 위에 둔다(한컴 PDF 실측 — 아래 여백 10mm ·
//! 꼬리말 15mm 구역과 그 반대 구역 모두). 꼬리말 띠 가운데에 두면 아래 여백이 꼬리말보다 작은 구역에서 번호가 약 22pt 위로 뜬다.

use std::io::{Cursor, Write};

use hwp_typeset::{ApproxFontMetrics, PlacedGlyphOrigin};

const HEIGHT: i32 = 84_186; // A4 세로(HWPUNIT)

fn tiny_hwpx(bottom: i32, footer: i32) -> Vec<u8> {
    let per_script = |v: &str| {
        format!(
            r#"hangul="{v}" latin="{v}" hanja="{v}" japanese="{v}" other="{v}" symbol="{v}" user="{v}""#
        )
    };
    let header = format!(
        r##"<hh:head xmlns:hh="http://www.hancom.co.kr/hwpml/2011/head" xmlns:hc="http://www.hancom.co.kr/hwpml/2011/core"><hh:refList><hh:charProperties itemCnt="1"><hh:charPr id="0" height="1000" textColor="#000000" shadeColor="none"><hh:ratio {ratio}/><hh:spacing {zero}/></hh:charPr></hh:charProperties><hh:paraProperties itemCnt="1"><hh:paraPr id="0"><hh:align horizontal="JUSTIFY" vertical="BASELINE"/><hh:lineSpacing type="PERCENT" value="160" unit="HWPUNIT"/></hh:paraPr></hh:paraProperties></hh:refList></hh:head>"##,
        ratio = per_script("100"),
        zero = per_script("0"),
    );
    let section = format!(
        r#"<hs:sec xmlns:hs="http://www.hancom.co.kr/hwpml/2011/section" xmlns:hp="http://www.hancom.co.kr/hwpml/2011/paragraph"><hp:p id="0" paraPrIDRef="0" styleIDRef="0" pageBreak="0" columnBreak="0" merged="0"><hp:run charPrIDRef="0"><hp:secPr textDirection="HORIZONTAL"><hp:pagePr landscape="WIDELY" width="59528" height="{HEIGHT}" gutterType="LEFT_ONLY"><hp:margin header="4252" footer="{footer}" gutter="0" left="5669" right="5669" top="2834" bottom="{bottom}"/></hp:pagePr></hp:secPr><hp:ctrl><hp:pageNum pos="BOTTOM_CENTER" formatType="DIGIT" sideChar="-"/></hp:ctrl></hp:run><hp:run charPrIDRef="0"><hp:t>본문 한 줄</hp:t></hp:run></hp:p></hs:sec>"#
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
        zw.write_all(section.as_bytes()).unwrap();
        zw.finish().unwrap();
    }
    buf
}

/// 첫 쪽 번호 글자들의 (글, 기준선).
fn page_number_on_first_page(bottom: i32, footer: i32) -> (String, f64) {
    let doc = hwp_core::Engine::open(&tiny_hwpx(bottom, footer)).expect("최소 HWPX 열기");
    let page = &doc.sections[0].page;
    assert_eq!(
        (page.height, page.margin_bottom, page.margin_footer),
        (HEIGHT, bottom, footer),
        "용지 · 여백을 그대로 읽는다"
    );
    assert!(
        doc.sections[0].page_number.is_some(),
        "쪽 번호 제어를 읽는다"
    );
    let placed = hwp_typeset::place_doc(&doc, &ApproxFontMetrics);
    let glyphs: Vec<_> = placed.pages[0]
        .glyphs
        .iter()
        .filter(|g| g.origin == PlacedGlyphOrigin::PageDecoration)
        .collect();
    assert!(!glyphs.is_empty(), "쪽 번호를 그린다");
    let text: String = glyphs.iter().map(|g| g.ch).collect();
    let baseline = glyphs[0].baseline;
    assert!(
        glyphs.iter().all(|g| (g.baseline - baseline).abs() < 1e-9),
        "한 줄"
    );
    (text, baseline)
}

#[test]
fn bottom_page_number_sits_a_quarter_em_above_the_bottom_margin_line() {
    // (아래 여백, 꼬리말): 10mm · 15mm(전에 약 22pt 위로 뜨던 구역) 와 15mm · 10mm(전에도 1pt 안이던 구역).
    for (bottom, footer) in [(2_834, 4_252), (4_252, 2_834), (2_834, 2_834)] {
        let (text, baseline) = page_number_on_first_page(bottom, footer);
        assert_eq!(text, "- 1 -");
        let expected = (HEIGHT - bottom) as f64 - 250.0; // 10pt 번호의 0.25 em
        assert!(
            (baseline - expected).abs() < 1e-6,
            "아래 여백 {bottom} · 꼬리말 {footer}: 기준선 {baseline} ≠ {expected}"
        );
    }
}
