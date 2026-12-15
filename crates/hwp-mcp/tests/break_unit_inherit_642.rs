//! #642 — 문단 모양 명세로 넣은 문단은 명세에 없는 한글 · 라틴 줄 나눔 단위를 문서의 기준 문단 모양(원본 header 의 첫
//! `<hh:paraPr>` — HWPX 쓰개가 합성 모양의 바탕으로 복제하는 요소)에서 물려받는다.
//!
//! 증상(고치기 전, 0.0.24 · 0.0.25): #610 부터 쓰개가 합성 paraPr 에 모양의 줄 나눔 단위를 찍는데, 명세로 만든 모양은 모델
//! 기본값(어절)이라 `breakNonLatinWord="KEEP_WORD"`(한컴 = 글자 단위) 양식에 넣은 문단이 `BREAK_WORD` 한 속성만 다른 새
//! paraPr 를 얻었다. header 의 문단 모양 수가 늘고, 한컴은 넣은 문단만 어절 단위로 줄을 바꿨다.

use std::io::{Cursor, Write};

use hwp_mcp::{apply_intent, export_bytes, open_bytes, Intent, Session};
use hwp_model::prelude::*;

/// 문단 모양 하나(`breakNonLatinWord` = `non_latin` · 양쪽 정렬 · 여백 0 · 줄 간격 160%)와 본문 문단 하나만 있는 최소 HWPX.
fn tiny_hwpx(non_latin: &str) -> Vec<u8> {
    let langs = [
        "HANGUL", "LATIN", "HANJA", "JAPANESE", "OTHER", "SYMBOL", "USER",
    ];
    let fontfaces: String = langs
        .iter()
        .map(|lang| {
            format!(
                r#"<hh:fontface lang="{lang}" fontCnt="1"><hh:font id="0" face="Test Gothic" type="TTF" isEmbedded="0"/></hh:fontface>"#
            )
        })
        .collect();
    let per_script = |v: &str| {
        format!(
            r#"hangul="{v}" latin="{v}" hanja="{v}" japanese="{v}" other="{v}" symbol="{v}" user="{v}""#
        )
    };
    let header = format!(
        r##"<hh:head xmlns:hh="http://www.hancom.co.kr/hwpml/2011/head" xmlns:hc="http://www.hancom.co.kr/hwpml/2011/core"><hh:refList><hh:fontfaces itemCnt="7">{fontfaces}</hh:fontfaces><hh:charProperties itemCnt="1"><hh:charPr id="0" height="1000" textColor="#000000" shadeColor="none"><hh:fontRef {r}/><hh:ratio {ratio}/><hh:spacing {zero}/><hh:relSz {ratio}/><hh:offset {zero}/></hh:charPr></hh:charProperties><hh:paraProperties itemCnt="1"><hh:paraPr id="0"><hh:align horizontal="JUSTIFY" vertical="BASELINE"/><hh:breakSetting breakLatinWord="KEEP_WORD" breakNonLatinWord="{non_latin}" widowOrphan="0" keepWithNext="0" keepLines="0" pageBreakBefore="0" lineWrap="BREAK"/><hh:margin><hc:intent value="0" unit="HWPUNIT"/><hc:left value="0" unit="HWPUNIT"/><hc:right value="0" unit="HWPUNIT"/><hc:prev value="0" unit="HWPUNIT"/><hc:next value="0" unit="HWPUNIT"/></hh:margin><hh:lineSpacing type="PERCENT" value="160" unit="HWPUNIT"/></hh:paraPr></hh:paraProperties></hh:refList></hh:head>"##,
        r = per_script("0"),
        ratio = per_script("100"),
        zero = per_script("0"),
    );
    let section = r#"<hs:sec xmlns:hs="http://www.hancom.co.kr/hwpml/2011/section" xmlns:hp="http://www.hancom.co.kr/hwpml/2011/paragraph"><hp:p id="0" paraPrIDRef="0" styleIDRef="0" pageBreak="0" columnBreak="0" merged="0"><hp:run charPrIDRef="0"><hp:t>본문 문단</hp:t></hp:run></hp:p></hs:sec>"#;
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

fn part(bytes: &[u8], name: &str) -> String {
    let pkg = hwp_hwpx::package::Package::open(bytes).unwrap();
    String::from_utf8(pkg.read_part(name).unwrap()).unwrap()
}

/// 넣은 문단(`marker` 를 담은 `<hp:p>`)의 `paraPrIDRef`.
fn para_ref_of(section: &str, marker: &str) -> String {
    let at = section
        .find(marker)
        .unwrap_or_else(|| panic!("{marker} 없음"));
    let start = section[..at].rfind("<hp:p ").expect("감싸는 <hp:p>");
    let tag = &section[start..start + section[start..].find('>').unwrap()];
    let key = " paraPrIDRef=\"";
    let i = tag.find(key).expect("paraPrIDRef") + key.len();
    tag[i..i + tag[i..].find('"').unwrap()].to_string()
}

fn para_count(header: &str) -> String {
    let key = "<hh:paraProperties itemCnt=\"";
    let i = header.find(key).expect("paraProperties") + key.len();
    header[i..i + header[i..].find('"').unwrap()].to_string()
}

/// `non_latin` 양식에 `para` 명세로 문단 하나를 넣고 → (넣은 문단의 IR 줄 나눔 단위, 내보낸 header, 내보낸 section).
fn insert(non_latin: &str, para: hwp_ops::ParaSpec) -> (LineBreakNonLatin, String, String) {
    let mut s = Session::default();
    open_bytes(&mut s, &tiny_hwpx(non_latin), "f.hwpx").expect("열기");
    apply_intent(
        &mut s,
        Intent::InsertParagraphAt {
            section: 0,
            index: Some(1),
            runs: vec![hwp_ops::RunSpec {
                text: "INSERTMARK".into(),
                ..Default::default()
            }],
            para,
            para_like: None,
        },
    )
    .expect("넣기");
    let doc = s.doc.as_ref().unwrap().doc();
    let Block::Paragraph(p) = &doc.sections[0].blocks[1] else {
        panic!("넣은 블록이 문단이 아니다");
    };
    let unit = doc.para_shapes[p.para_shape].break_non_latin;
    let out = export_bytes(&s).expect("내보내기");
    (
        unit,
        part(&out, "Contents/header.xml"),
        part(&out, "Contents/section0.xml"),
    )
}

/// 양식의 기준 모양과 같은 명세(양쪽 정렬 · 줄 간격 160% · 여백 0).
fn same_as_base() -> hwp_ops::ParaSpec {
    hwp_ops::ParaSpec {
        align: Some("justify".into()),
        line_spacing_pct: Some(160),
        indent_pt: Some(0.0),
        margin_left_pt: Some(0.0),
        ..Default::default()
    }
}

#[test]
fn spec_equal_to_a_keep_word_base_reuses_the_original_para_pr() {
    let (unit, header, section) = insert("KEEP_WORD", same_as_base());
    assert_eq!(
        unit,
        LineBreakNonLatin::BreakWord,
        "명세에 없는 한글 줄 나눔 단위는 기준 모양(KEEP_WORD = 글자)을 물려받는다 — 엔진 조판이 읽는 값"
    );
    assert_eq!(para_count(&header), "1", "새 paraPr 를 만들지 않는다");
    assert!(
        !header.contains("breakNonLatinWord=\"BREAK_WORD\""),
        "어절 단위 paraPr 가 생기지 않는다"
    );
    assert_eq!(
        para_ref_of(&section, "INSERTMARK"),
        "0",
        "원본 모양 id 를 그대로 쓴다"
    );
}

#[test]
fn spec_that_differs_keeps_the_base_break_unit_on_the_new_para_pr() {
    let spec = hwp_ops::ParaSpec {
        align: Some("center".into()),
        ..same_as_base()
    };
    let (unit, header, section) = insert("KEEP_WORD", spec);
    assert_eq!(unit, LineBreakNonLatin::BreakWord);
    assert_eq!(para_count(&header), "2", "가운데 정렬은 새 paraPr 다");
    let id = para_ref_of(&section, "INSERTMARK");
    assert_ne!(id, "0");
    let el = hwp_hwpx::synth::para_pr_by_id(&header, &id).expect("새 paraPr");
    assert!(el.contains("horizontal=\"CENTER\""), "{el}");
    assert!(
        el.contains("breakNonLatinWord=\"KEEP_WORD\""),
        "새 paraPr 도 양식의 한글 줄 나눔 단위(글자)를 지닌다: {el}"
    );
}

#[test]
fn spec_equal_to_a_break_word_base_reuses_the_original_para_pr() {
    let (unit, header, section) = insert("BREAK_WORD", same_as_base());
    assert_eq!(unit, LineBreakNonLatin::KeepWord, "BREAK_WORD = 어절");
    assert_eq!(para_count(&header), "1");
    assert!(!header.contains("breakNonLatinWord=\"KEEP_WORD\""));
    assert_eq!(para_ref_of(&section, "INSERTMARK"), "0");
}
