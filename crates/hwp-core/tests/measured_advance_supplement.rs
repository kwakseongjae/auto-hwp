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

/// HWPX 글에 U+2007 을 직접 적은 경우 — `.hwp` 읽개가 고정폭 빈칸 제어(`0x001f`)를 올리는 바로 그 글자라 한컴 실측 폭
/// (0.239 em)이 같다. 이진 `.hwp` 를 실제로 읽는 길은 아래 `tiny_hwp` 시험들이 지킨다.
#[test]
fn literal_u2007_in_hwpx_text_takes_its_measured_quarter_em() {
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

// ── 이진 `.hwp` 의 고정폭 빈칸 ─────────────────────────────────────────────────────────────────────────────

const TAG_DOCUMENT_PROPERTIES: u16 = 0x10;
const TAG_ID_MAPPINGS: u16 = 0x11;
const TAG_FACE_NAME: u16 = 0x13;
const TAG_CHAR_SHAPE: u16 = 0x15;
const TAG_PARA_SHAPE: u16 = 0x19;
const TAG_PARA_HEADER: u16 = 0x42;
const TAG_PARA_TEXT: u16 = 0x43;
const TAG_PARA_CHAR_SHAPE: u16 = 0x44;
/// 한 단위짜리 고정폭 빈칸 제어(HWP 5.0 글자 표의 코드 31).
const FIXED_WIDTH_SPACE: u16 = 0x001f;

fn push_record(out: &mut Vec<u8>, tag: u16, level: u16, data: &[u8]) {
    assert!(data.len() < 0x0fff);
    let header = ((data.len() as u32) << 20) | ((level as u32) << 10) | tag as u32;
    out.extend_from_slice(&header.to_le_bytes());
    out.extend_from_slice(data);
}

fn utf16_bytes(units: &[u16]) -> Vec<u8> {
    units.iter().flat_map(|unit| unit.to_le_bytes()).collect()
}

/// 최소 이진 `.hwp`(압축 없는 CFB: FileHeader · DocInfo · BodyText/Section0)를 손으로 짓는다 — 한 문단 · 한 글자 모양
/// (10pt, 문서 글꼴 `FACE`, 장평 100 · 자간 0) · 한 문단 모양. `units` 는 본문 UTF-16 그대로라 제어 문자도 그대로 싣는다.
fn tiny_hwp(units: &[u16]) -> Vec<u8> {
    let mut file_header = vec![0; 256];
    file_header[..hwp_hwp5::HWP_SIGNATURE.len()].copy_from_slice(hwp_hwp5::HWP_SIGNATURE);
    file_header[32..36].copy_from_slice(&[0, 0, 0, 5]); // 5.0.0.0, 압축 · 암호 없음

    let mut doc_info = Vec::new();
    let mut properties = vec![0; 26];
    properties[..2].copy_from_slice(&1u16.to_le_bytes()); // 구역 1
    push_record(&mut doc_info, TAG_DOCUMENT_PROPERTIES, 0, &properties);
    // 그림 0 · 글꼴(언어 7칸) 1씩 · 테두리 0 · 글자 모양 1 · 탭 0 · 번호 0 · 글머리 0 · 문단 모양 1 · 스타일 0
    let mappings: Vec<u8> = [0u32, 1, 1, 1, 1, 1, 1, 1, 0, 1, 0, 0, 0, 1, 0]
        .iter()
        .flat_map(|count| count.to_le_bytes())
        .collect();
    push_record(&mut doc_info, TAG_ID_MAPPINGS, 0, &mappings);
    let face: Vec<u16> = FACE.encode_utf16().collect();
    let mut face_name = vec![0]; // 대체 글꼴 · PANOSE · 기본 글꼴 없음
    face_name.extend_from_slice(&(face.len() as u16).to_le_bytes());
    face_name.extend(utf16_bytes(&face));
    for _ in 0..7 {
        push_record(&mut doc_info, TAG_FACE_NAME, 0, &face_name);
    }
    let mut char_shape = Vec::with_capacity(68);
    char_shape.extend([0; 14]); // 언어 7칸의 글꼴 id 0
    char_shape.extend([100; 7]); // 장평
    char_shape.extend([0; 7]); // 자간
    char_shape.extend([100; 7]); // 상대 크기
    char_shape.extend([0; 7]); // 글자 위치
    char_shape.extend_from_slice(&1_000i32.to_le_bytes()); // 10pt
    char_shape.extend_from_slice(&0u32.to_le_bytes()); // 속성
    char_shape.extend_from_slice(&0u16.to_le_bytes()); // 그림자 간격
    char_shape.extend_from_slice(&0u32.to_le_bytes()); // 글자 색
    char_shape.extend_from_slice(&0u32.to_le_bytes()); // 밑줄 색
    char_shape.extend_from_slice(&0x00ff_ffffu32.to_le_bytes()); // 음영 없음
    char_shape.extend_from_slice(&0u32.to_le_bytes()); // 그림자 색
    assert_eq!(char_shape.len(), 68);
    push_record(&mut doc_info, TAG_CHAR_SHAPE, 0, &char_shape);
    let mut para_shape = vec![0; 42];
    para_shape[..4].copy_from_slice(&(1u32 << 2).to_le_bytes()); // 왼쪽 정렬 · 비율 줄 간격
    para_shape[24..28].copy_from_slice(&160i32.to_le_bytes());
    push_record(&mut doc_info, TAG_PARA_SHAPE, 0, &para_shape);

    let mut text = units.to_vec();
    text.push(0x000d); // 문단 끝
    let control_mask: u32 = if units.contains(&FIXED_WIDTH_SPACE) {
        1 << FIXED_WIDTH_SPACE
    } else {
        0
    };
    let mut para_header = Vec::with_capacity(22);
    para_header.extend_from_slice(&(text.len() as u32).to_le_bytes());
    para_header.extend_from_slice(&control_mask.to_le_bytes());
    para_header.extend_from_slice(&0u16.to_le_bytes()); // 문단 모양
    para_header.push(0); // 스타일
    para_header.push(0); // 나누기
    para_header.extend_from_slice(&1u16.to_le_bytes()); // 글자 모양 1개
    para_header.extend_from_slice(&0u16.to_le_bytes()); // 영역 태그
    para_header.extend_from_slice(&0u16.to_le_bytes()); // 줄 정보
    para_header.extend_from_slice(&0u32.to_le_bytes()); // 인스턴스 id
    let mut body = Vec::new();
    push_record(&mut body, TAG_PARA_HEADER, 0, &para_header);
    push_record(&mut body, TAG_PARA_TEXT, 1, &utf16_bytes(&text));
    let mut shape_refs = Vec::new();
    shape_refs.extend_from_slice(&0u32.to_le_bytes());
    shape_refs.extend_from_slice(&0u32.to_le_bytes());
    push_record(&mut body, TAG_PARA_CHAR_SHAPE, 1, &shape_refs);

    let mut compound = cfb::CompoundFile::create(Cursor::new(Vec::new())).unwrap();
    compound
        .create_stream("/FileHeader")
        .unwrap()
        .write_all(&file_header)
        .unwrap();
    compound
        .create_stream("/DocInfo")
        .unwrap()
        .write_all(&doc_info)
        .unwrap();
    compound.create_storage("/BodyText").unwrap();
    compound
        .create_stream("/BodyText/Section0")
        .unwrap()
        .write_all(&body)
        .unwrap();
    compound.into_inner().into_inner()
}

/// "가나다라마바사아" + 고정폭 빈칸 제어 + "(자차)" — 한컴처럼 한 줄(10,844 HWPUNIT, 1 em 이면 11,605).
fn fixed_width_space_hwp() -> Vec<u8> {
    let mut units: Vec<u16> = "가나다라마바사아".encode_utf16().collect();
    units.push(FIXED_WIDTH_SPACE);
    units.extend("(자차)".encode_utf16());
    tiny_hwp(&units)
}

/// 읽은 문서가 `0x001f` 를 U+2007 로 싣고, 그 빈칸이 한컴 실측 폭(0.239 em)을 받아 11,000 폭에서 한 줄인지.
fn assert_fixed_width_space_one_line(doc: &SemanticDoc, reader: &str) {
    assert!(
        doc.plain_text().contains("가나다라마바사아\u{2007}(자차)"),
        "{reader}: 0x001f 는 U+2007 로 실린다: {:?}",
        doc.plain_text()
    );
    let p = first_paragraph(doc);
    assert_eq!(
        doc.char_shapes[p.runs[0].char_shape].height, 1000,
        "{reader}: 10pt"
    );
    let lines = hwp_typeset::layout_paragraph(p, doc, 11_000.0, &hwp_typeset::ApproxFontMetrics);
    assert_eq!(lines.len(), 1, "{reader}: 한컴처럼 한 줄 {lines:?}");
    assert!(
        (lines[0].horz_size - 10_844.0).abs() < 1e-6,
        "{reader}: 고정폭 빈칸 = 0.239 em: {}",
        lines[0].horz_size
    );
}

/// 이진 `.hwp` 의 고정폭 빈칸 제어(`0x001f`) — 자체 읽개(`hwp-hwp5`)가 U+2007 로 올리고 한컴 실측 폭으로 한 줄에 든다.
#[test]
fn hwp_fixed_width_space_control_opens_as_u2007_at_quarter_em_with_the_own_reader() {
    let doc = hwp_core::open_hwp5_own(&fixed_width_space_hwp()).expect("최소 .hwp 열기(자체 읽개)");
    assert_fixed_width_space_one_line(&doc, "자체 읽개");
}

/// 앱이 `.hwp` 를 여는 길(`Engine::open` — 본문은 rhwp 가 읽는다)에서도 같다.
#[cfg(feature = "rhwp")]
#[test]
fn hwp_fixed_width_space_control_opens_as_u2007_at_quarter_em_through_engine_open() {
    let bytes = fixed_width_space_hwp();
    assert_eq!(
        hwp_core::Engine::detect(&bytes),
        hwp_model::types::SourceFormat::Hwp5
    );
    let doc = hwp_core::Engine::open(&bytes).expect("최소 .hwp 열기(Engine::open)");
    assert_fixed_width_space_one_line(&doc, "Engine::open");
}
