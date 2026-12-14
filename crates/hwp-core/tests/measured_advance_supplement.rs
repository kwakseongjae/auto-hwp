//! 한컴 실측으로 보충한 근사 전진 폭(`scripts/gen-advance-table.py` 의 `MEASURED_SUPPLEMENT`) — 직접 만든 최소 HWPX 로
//! 「열기 → 문단 줄 나눔」 경로를 지킨다. 【 】(U+3010 · U+3011) 와 고정폭 빈칸(`<hp:fwSpace/>` → U+3000).
//!
//! 한컴은 이 괄호를 반각에 가깝게 그린다(한컴이 만든 PDF 실측: 맑은 고딕 0.508 em · 함초롬바탕 0.500 em). 엔진이 문서
//! 글꼴을 등록하지 않은 채(호스트가 다른 글꼴만 등록 · 근사 표 경로) 이 괄호를 전각(1 em)으로 재면, 한컴이 한 줄에 담는
//! 「【…】」 문단의 끝 어절이 다음 줄로 넘어가 그 아래가 한 줄씩 밀린다. 0.0.24 에서 공백이 0.5 em(#610)이 되면서
//! 드러났다 — 그 전에는 좁게 잰 공백이 넓게 잰 괄호를 메웠다.

use std::io::{Cursor, Write};

use hwp_model::document::{Block, Paragraph, SemanticDoc};
use hwp_model::prelude::{FontMetricsProvider, LineBreakNonLatin};

const FACE: &str = "Unregistered Gothic";

/// 한 문단 · 한 글자 모양(10pt, 문서 글꼴 하나) · 한 문단 모양(어절 단위 — 한컴 HWPX 의 `breakNonLatinWord="BREAK_WORD"`).
fn tiny_hwpx(text: &str) -> Vec<u8> {
    let langs = [
        "HANGUL", "LATIN", "HANJA", "JAPANESE", "OTHER", "SYMBOL", "USER",
    ];
    let fontfaces: String = langs
        .iter()
        .map(|lang| {
            format!(
                r#"<hh:fontface lang="{lang}" fontCnt="1"><hh:font id="0" face="{FACE}" type="TTF" isEmbedded="0"/></hh:fontface>"#
            )
        })
        .collect();
    let per_script = |v: &str| {
        format!(
            r#"hangul="{v}" latin="{v}" hanja="{v}" japanese="{v}" other="{v}" symbol="{v}" user="{v}""#
        )
    };
    let header = format!(
        r##"<hh:head xmlns:hh="http://www.hancom.co.kr/hwpml/2011/head" xmlns:hc="http://www.hancom.co.kr/hwpml/2011/core"><hh:refList><hh:fontfaces itemCnt="7">{fontfaces}</hh:fontfaces><hh:charProperties itemCnt="1"><hh:charPr id="0" height="1000" textColor="#000000" shadeColor="none"><hh:fontRef {r}/><hh:ratio {ratio}/><hh:spacing {zero}/><hh:relSz {ratio}/><hh:offset {zero}/></hh:charPr></hh:charProperties><hh:paraProperties itemCnt="1"><hh:paraPr id="0"><hh:align horizontal="JUSTIFY" vertical="BASELINE"/><hh:breakSetting breakLatinWord="KEEP_WORD" breakNonLatinWord="BREAK_WORD" widowOrphan="0" keepWithNext="0" keepLines="0" pageBreakBefore="0" lineWrap="BREAK"/><hh:margin><hc:intent value="0" unit="HWPUNIT"/><hc:left value="0" unit="HWPUNIT"/><hc:right value="0" unit="HWPUNIT"/><hc:prev value="0" unit="HWPUNIT"/><hc:next value="0" unit="HWPUNIT"/></hh:margin><hh:lineSpacing type="PERCENT" value="160" unit="HWPUNIT"/></hh:paraPr></hh:paraProperties></hh:refList></hh:head>"##,
        r = per_script("0"),
        ratio = per_script("100"),
        zero = per_script("0"),
    );
    let section = format!(
        r#"<hs:sec xmlns:hs="http://www.hancom.co.kr/hwpml/2011/section" xmlns:hp="http://www.hancom.co.kr/hwpml/2011/paragraph"><hp:p id="0" paraPrIDRef="0" styleIDRef="0" pageBreak="0" columnBreak="0" merged="0"><hp:run charPrIDRef="0"><hp:t>{text}</hp:t></hp:run></hp:p></hs:sec>"#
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

fn first_paragraph(doc: &SemanticDoc) -> &Paragraph {
    doc.sections
        .iter()
        .flat_map(|s| s.blocks.iter())
        .find_map(|b| match b {
            Block::Paragraph(p) => Some(p),
            _ => None,
        })
        .expect("본문 문단")
}

/// 열어 본 문서가 시험의 전제(등록되지 않은 문서 글꼴 · 10pt · 어절 단위)를 그대로 싣는지.
fn open_checked(text: &str) -> SemanticDoc {
    let doc = hwp_core::Engine::open(&tiny_hwpx(text)).expect("최소 HWPX 열기");
    let p = first_paragraph(&doc);
    let cs = &doc.char_shapes[p.runs[0].char_shape];
    assert_eq!(cs.font_family.as_deref(), Some(FACE), "문서 글꼴");
    assert_eq!(cs.height, 1000, "10pt");
    assert_eq!(
        doc.para_shapes[p.para_shape].break_non_latin,
        LineBreakNonLatin::KeepWord,
        "한컴 BREAK_WORD = 어절 단위"
    );
    doc
}

// 【(508) + "가나다 라마바 사아자"(9 × 1000 + 2 × 500) + 】(508) = 11,016 HWPUNIT. 전각(1 em)이면 12,000 이라
// 11,500 폭에서 끝 어절 「사아자】」 가 다음 줄로 넘어간다.
const TEXT: &str = "【가나다 라마바 사아자】";
const WIDTH: f64 = 11_500.0;

fn assert_one_line(doc: &SemanticDoc, metrics: &dyn FontMetricsProvider) {
    let lines = hwp_typeset::layout_paragraph(first_paragraph(doc), doc, WIDTH, metrics);
    assert_eq!(lines.len(), 1, "한컴처럼 한 줄: {lines:?}");
    assert!(
        (lines[0].horz_size - 11_016.0).abs() < 1e-6,
        "【 】 = 0.508 em: {}",
        lines[0].horz_size
    );
}

#[test]
fn lenticular_bracket_paragraph_stays_one_line_without_registered_fonts() {
    let doc = open_checked(TEXT);
    assert_one_line(&doc, &hwp_typeset::ApproxFontMetrics);
}

/// 앱과 같은 자리 — 호스트가 다른 글꼴만 등록하고 문서 글꼴은 등록하지 않았다(`substituted` → 근사 표).
#[cfg(feature = "shaper")]
#[test]
fn lenticular_bracket_paragraph_stays_one_line_when_only_another_face_is_registered() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../assets/fonts/NanumGothic-Regular.ttf"
    );
    let Ok(bytes) = std::fs::read(path) else {
        let _ = writeln!(std::io::stderr(), "건너뜀: 번들 글꼴 없음 {path}");
        return;
    };
    let metrics = hwp_typeset::RealFontMetrics::from_registry(&[("NanumGothic".into(), bytes)]);
    assert!(!metrics.has_family(FACE), "문서 글꼴은 등록되지 않았다");
    let doc = open_checked(TEXT);
    assert_one_line(&doc, &metrics);
}

/// 고정폭 빈칸 `<hp:fwSpace/>` — 한컴은 글꼴과 상관없이 약 1/4 em 으로 둔다(한컴 PDF 실측 0.239 em). 읽개가 U+3000 으로 올리는
/// 이 빈칸을 전각(1 em)으로 재면 한컴이 한 줄에 담는 「…⎵(…)」 칸이 두 줄이 되어 표가 커지고 쪽이 는다.
#[test]
fn fixed_width_space_takes_its_measured_quarter_em() {
    // "가나다라마바사아"(8 × 1000) + 고정폭 빈칸(239) + "(자차)"(304 + 2 × 1000 + 301) = 10,844 — 1 em 이면 11,605.
    let doc = hwp_core::Engine::open(&tiny_hwpx(
        "가나다라마바사아</hp:t><hp:fwSpace/><hp:t>(자차)",
    ))
    .expect("최소 HWPX 열기");
    let p = first_paragraph(&doc);
    assert!(
        doc.plain_text().contains("가나다라마바사아\u{3000}(자차)"),
        "읽개는 fwSpace 를 U+3000 으로 싣는다(글은 그대로)"
    );
    let lines = hwp_typeset::layout_paragraph(p, &doc, 11_000.0, &hwp_typeset::ApproxFontMetrics);
    assert_eq!(lines.len(), 1, "한컴처럼 한 줄: {lines:?}");
    assert!(
        (lines[0].horz_size - 10_844.0).abs() < 1e-6,
        "고정폭 빈칸 = 0.239 em: {}",
        lines[0].horz_size
    );
}

/// `.hwp` 의 같은 빈칸(제어 문자 → U+2007) — 읽개가 올리는 글자가 달라도 한컴 실측 폭(0.239 em)이 같다. 근사 표 경로와
/// 호스트가 다른 글꼴만 등록한 `substituted` 경로 둘 다에서 한 줄이다.
#[test]
fn hwp_fixed_width_space_u2007_takes_its_measured_quarter_em() {
    let doc = hwp_core::Engine::open(&tiny_hwpx("가나다라마바사아\u{2007}(자차)"))
        .expect("최소 HWPX 열기");
    let p = first_paragraph(&doc);
    assert!(
        doc.plain_text().contains("가나다라마바사아\u{2007}(자차)"),
        "U+2007 은 그대로 실린다"
    );
    let lines = hwp_typeset::layout_paragraph(p, &doc, 11_000.0, &hwp_typeset::ApproxFontMetrics);
    assert_eq!(lines.len(), 1, "한컴처럼 한 줄: {lines:?}");
    assert!(
        (lines[0].horz_size - 10_844.0).abs() < 1e-6,
        "U+2007 = 0.239 em: {}",
        lines[0].horz_size
    );
}

#[cfg(feature = "shaper")]
#[test]
fn fixed_width_spaces_keep_their_measured_width_when_only_another_face_is_registered() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../assets/fonts/NanumGothic-Regular.ttf"
    );
    let Ok(bytes) = std::fs::read(path) else {
        let _ = writeln!(std::io::stderr(), "건너뜀: 번들 글꼴 없음 {path}");
        return;
    };
    let metrics = hwp_typeset::RealFontMetrics::from_registry(&[("NanumGothic".into(), bytes)]);
    for blank in ['\u{3000}', '\u{2007}'] {
        let text = format!("가나다라마바사아{blank}(자차)");
        let doc = hwp_core::Engine::open(&tiny_hwpx(&text)).expect("최소 HWPX 열기");
        let lines = hwp_typeset::layout_paragraph(first_paragraph(&doc), &doc, 11_000.0, &metrics);
        assert_eq!(lines.len(), 1, "U+{:04X}: 한 줄 {lines:?}", blank as u32);
        assert!(
            (lines[0].horz_size - 10_844.0).abs() < 1e-6,
            "U+{:04X}: {}",
            blank as u32,
            lines[0].horz_size
        );
    }
}
