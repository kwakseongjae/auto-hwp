//! #642 — `SetTableCellRuns` 의 문단 모양은 **자리 짝**이다: `"\n"` 으로 나눈 i번째 줄은 칸의 원래 i번째 문단 모양을
//! 받고, 원래 문단보다 많은 줄은 첫 문단의 모양을 받는다. 머리 줄(가운데 정렬 등) 자리에 본문 줄이 오면 그 모양을 그대로 받는다
//! — 엔진은 줄의 뜻을 모른다. 본문 모양을 바꾸려면 호출자가 명시한다(정렬은 `SetCellRangeFmt { align }`). 이 짝을 바꾸면
//! 모든 채움 결과가 바뀌므로 이 시험으로 고정한다.

use std::io::{Cursor, Write};

use hwp_mcp::{apply_intent, export_bytes, open_bytes, Intent, Session};
use hwp_model::prelude::*;

/// 문단 모양 둘(0 = 왼쪽 정렬 · 1 = 가운데 정렬 — 둘 다 모델 기본값(양쪽)과 달라 기본값으로 떨어지면 드러난다)과, `[본문(0), 머리(1)]` 두 문단을 품은 1 × 1 표 하나.
fn tiny_hwpx() -> Vec<u8> {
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
    let para_pr = |id: u32, align: &str| {
        format!(
            r#"<hh:paraPr id="{id}"><hh:align horizontal="{align}" vertical="BASELINE"/><hh:breakSetting breakLatinWord="KEEP_WORD" breakNonLatinWord="BREAK_WORD" widowOrphan="0" keepWithNext="0" keepLines="0" pageBreakBefore="0" lineWrap="BREAK"/><hh:margin><hc:intent value="0" unit="HWPUNIT"/><hc:left value="0" unit="HWPUNIT"/><hc:right value="0" unit="HWPUNIT"/><hc:prev value="0" unit="HWPUNIT"/><hc:next value="0" unit="HWPUNIT"/></hh:margin><hh:lineSpacing type="PERCENT" value="160" unit="HWPUNIT"/></hh:paraPr>"#
        )
    };
    let header = format!(
        r##"<hh:head xmlns:hh="http://www.hancom.co.kr/hwpml/2011/head" xmlns:hc="http://www.hancom.co.kr/hwpml/2011/core"><hh:refList><hh:fontfaces itemCnt="7">{fontfaces}</hh:fontfaces><hh:charProperties itemCnt="1"><hh:charPr id="0" height="1000" textColor="#000000" shadeColor="none"><hh:fontRef {r}/><hh:ratio {ratio}/><hh:spacing {zero}/><hh:relSz {ratio}/><hh:offset {zero}/></hh:charPr></hh:charProperties><hh:paraProperties itemCnt="2">{p0}{p1}</hh:paraProperties></hh:refList></hh:head>"##,
        r = per_script("0"),
        ratio = per_script("100"),
        zero = per_script("0"),
        p0 = para_pr(0, "LEFT"),
        p1 = para_pr(1, "CENTER"),
    );
    let cell_para = |pr: u32, text: &str| {
        format!(
            r#"<hp:p id="0" paraPrIDRef="{pr}" styleIDRef="0" pageBreak="0" columnBreak="0" merged="0"><hp:run charPrIDRef="0"><hp:t>{text}</hp:t></hp:run></hp:p>"#
        )
    };
    let section = format!(
        r#"<hs:sec xmlns:hs="http://www.hancom.co.kr/hwpml/2011/section" xmlns:hp="http://www.hancom.co.kr/hwpml/2011/paragraph"><hp:p id="0" paraPrIDRef="0" styleIDRef="0" pageBreak="0" columnBreak="0" merged="0"><hp:run charPrIDRef="0"><hp:tbl id="1" rowCnt="1" colCnt="1" cellSpacing="0" borderFillIDRef="0" noAdjust="0"><hp:sz width="40000" widthRelTo="ABSOLUTE" height="3000" heightRelTo="ABSOLUTE" protect="0"/><hp:pos treatAsChar="1" affectLSpacing="0" flowWithText="1" allowOverlap="0" holdAnchorAndSO="0" vertRelTo="PARA" horzRelTo="PARA" vertAlign="TOP" horzAlign="LEFT" vertOffset="0" horzOffset="0"/><hp:tr><hp:tc name="" header="0" hasMargin="0" protect="0" editable="0" dirty="0" borderFillIDRef="0"><hp:subList id="" textDirection="HORIZONTAL" lineWrap="BREAK" vertAlign="TOP">{}{}</hp:subList><hp:cellAddr colAddr="0" rowAddr="0"/><hp:cellSpan colSpan="1" rowSpan="1"/><hp:cellSz width="40000" height="3000"/></hp:tc></hp:tr></hp:tbl><hp:t/></hp:run></hp:p></hs:sec>"#,
        cell_para(0, "본문 자리"),
        cell_para(1, "머리 자리"),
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

fn section0(bytes: &[u8]) -> String {
    let pkg = hwp_hwpx::package::Package::open(bytes).unwrap();
    String::from_utf8(pkg.read_part("Contents/section0.xml").unwrap()).unwrap()
}

/// `marker` 를 담은 `<hp:p>` 의 `paraPrIDRef`.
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

#[test]
fn rewritten_cell_lines_take_the_shape_of_the_old_paragraph_in_the_same_slot() {
    let mut s = Session::default();
    open_bytes(&mut s, &tiny_hwpx(), "f.hwpx").expect("열기");
    let doc = s.doc.as_ref().unwrap().doc();
    let table = doc.sections[0]
        .blocks
        .iter()
        .position(|b| matches!(b, Block::Table(_)))
        .expect("표");
    let old: Vec<HorizontalAlign> = match &doc.sections[0].blocks[table] {
        Block::Table(t) => t.cells[0]
            .blocks
            .iter()
            .filter_map(|b| match b {
                Block::Paragraph(p) => Some(doc.para_shapes[p.para_shape].align),
                _ => None,
            })
            .collect(),
        _ => unreachable!(),
    };
    assert_eq!(
        old,
        [HorizontalAlign::Left, HorizontalAlign::Center],
        "전제: [본문, 머리]"
    );

    // 본문 줄 셋. 둘째 줄은 원래 머리 줄 자리, 셋째 줄은 원래 문단이 없는 자리다.
    apply_intent(
        &mut s,
        Intent::SetTableCellRuns {
            section: 0,
            index: table,
            row: 0,
            col: 0,
            runs: vec![hwp_ops::RunSpec {
                text: "LINEONE\nLINETWO\nLINETHREE".into(),
                ..Default::default()
            }],
            path: None,
            unwrap_fields: None,
        },
    )
    .expect("칸 다시 쓰기");

    let doc = s.doc.as_ref().unwrap().doc();
    let now: Vec<HorizontalAlign> = match &doc.sections[0].blocks[table] {
        Block::Table(t) => t.cells[0]
            .blocks
            .iter()
            .filter_map(|b| match b {
                Block::Paragraph(p) => Some(doc.para_shapes[p.para_shape].align),
                _ => None,
            })
            .collect(),
        _ => unreachable!(),
    };
    assert_eq!(
        now,
        [
            HorizontalAlign::Left,
            HorizontalAlign::Center,
            HorizontalAlign::Left
        ],
        "줄 i = 원래 i번째 문단 모양 · 넘친 줄 = 첫 문단 모양"
    );

    // 내보낸 파일도 같은 원래 모양 id 를 쓴다.
    let xml = section0(&export_bytes(&s).expect("내보내기"));
    let refs: Vec<String> = ["LINEONE", "LINETWO", "LINETHREE"]
        .iter()
        .map(|m| para_ref_of(&xml, m))
        .collect();
    assert_eq!(refs, ["0", "1", "0"]);
}
