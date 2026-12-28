//! Tick boxes (확인란 글머리표): a paragraph whose head is a checkable bullet shows ☐ and holds no text of its own. The
//! box is drawn, a click on it finds the paragraph that owns it, and `SetParagraphShape { checked }` turns it to ☑ in
//! the saved file.

use std::io::{Cursor, Write};

use hwp_hwpx::package::Package;
use hwp_mcp::{apply_intent_json, export_bytes, open_bytes, Session};
use hwp_model::prelude::*;
use hwp_session::{paragraph_shapes, tick_box_at_placed, TickBoxDto, HWPUNIT_PER_PX};
use hwp_typeset::{PlacedGlyph, PlacedGlyphOrigin};
use serde_json::{json, Value};

const HEAD: &str = "Contents/header.xml";
const BULLETS: &str = r#"<hh:bullets itemCnt="2"><hh:bullet id="1" char="☐" useImage="0" checkedChar="☑"><hh:paraHead level="0" align="LEFT" useInstWidth="0" autoIndent="1" widthAdjust="0" textOffsetType="PERCENT" textOffset="50" numFormat="DIGIT" charPrIDRef="4294967295" checkable="1"/></hh:bullet><hh:bullet id="2" char="●" useImage="0"><hh:paraHead level="0" align="LEFT" useInstWidth="0" autoIndent="1" widthAdjust="0" textOffsetType="PERCENT" textOffset="50" numFormat="DIGIT" charPrIDRef="4294967295" checkable="0"/></hh:bullet></hh:bullets>"#;

fn para_pr(id: usize, align: &str, heading: &str) -> String {
    format!(
        r#"<hh:paraPr id="{id}" tabPrIDRef="0" condense="0" fontLineHeight="0" snapToGrid="1" suppressLineNumbers="0" checked="0"><hh:align horizontal="{align}" vertical="BASELINE"/>{heading}<hh:breakSetting breakLatinWord="KEEP_WORD" breakNonLatinWord="KEEP_WORD" widowOrphan="0" keepWithNext="0" keepLines="0" pageBreakBefore="0" lineWrap="BREAK"/><hh:margin><hc:intent value="0" unit="HWPUNIT"/><hc:left value="0" unit="HWPUNIT"/><hc:right value="0" unit="HWPUNIT"/><hc:prev value="0" unit="HWPUNIT"/><hc:next value="0" unit="HWPUNIT"/></hh:margin><hh:lineSpacing type="PERCENT" value="160" unit="HWPUNIT"/></hh:paraPr>"#
    )
}

fn p(shape: usize, char_pr: usize, text: &str) -> String {
    format!(
        r#"<hp:p id="0" paraPrIDRef="{shape}" styleIDRef="0" pageBreak="0" columnBreak="0" merged="0"><hp:run charPrIDRef="{char_pr}"><hp:t>{text}</hp:t></hp:run></hp:p>"#
    )
}

fn cell(col: usize, width: usize, body: &str) -> String {
    format!(
        r#"<hp:tc name="" header="0" hasMargin="0" protect="0" editable="0" dirty="0" borderFillIDRef="1"><hp:subList id="" textDirection="HORIZONTAL" lineWrap="BREAK" vertAlign="CENTER" linkListIDRef="0" linkListNextIDRef="0" textWidth="0" textHeight="0" hasTextRef="0" hasNumRef="0">{body}</hp:subList><hp:cellAddr colAddr="{col}" rowAddr="0"/><hp:cellSpan colSpan="1" rowSpan="1"/><hp:cellSz width="{width}" height="2400"/><hp:cellMargin left="141" right="141" top="141" bottom="141"/></hp:tc>"#
    )
}

/// Body block 1 = a ticked line of text; then a table whose first cell is one box and whose third has a line of text
/// and a box in 14pt under it; then a paragraph with an ordinary bullet.
fn form() -> Vec<u8> {
    let tick = r#"<hh:heading type="BULLET" idRef="1" level="0"/>"#;
    let dot = r#"<hh:heading type="BULLET" idRef="2" level="0"/>"#;
    let per_script = |v: &str| {
        format!(
            r#"hangul="{v}" latin="{v}" hanja="{v}" japanese="{v}" other="{v}" symbol="{v}" user="{v}""#
        )
    };
    let char_pr = |id: usize, height: usize| {
        format!(
            r##"<hh:charPr id="{id}" height="{height}" textColor="#000000" shadeColor="none" useFontSpace="0" useKerning="0" symMark="NONE" borderFillIDRef="1"><hh:fontRef {z}/><hh:ratio {f}/><hh:spacing {z}/><hh:relSz {f}/><hh:offset {z}/></hh:charPr>"##,
            z = per_script("0"),
            f = per_script("100"),
        )
    };
    let fonts: String = [
        "HANGUL", "LATIN", "HANJA", "JAPANESE", "OTHER", "SYMBOL", "USER",
    ]
    .iter()
    .map(|lang| {
        format!(
            r#"<hh:fontface lang="{lang}" fontCnt="1"><hh:font id="0" face="Test Gothic" type="TTF" isEmbedded="0"/></hh:fontface>"#
        )
    })
    .collect();
    let shapes = [
        para_pr(0, "JUSTIFY", ""),
        para_pr(1, "RIGHT", tick),
        para_pr(2, "CENTER", tick),
        para_pr(3, "LEFT", tick),
        para_pr(4, "LEFT", dot),
    ]
    .concat();
    let header = format!(
        r##"<hh:head xmlns:hh="http://www.hancom.co.kr/hwpml/2011/head" xmlns:hc="http://www.hancom.co.kr/hwpml/2011/core" version="1.4" secCnt="1"><hh:refList><hh:fontfaces itemCnt="7">{fonts}</hh:fontfaces><hh:borderFills itemCnt="1"><hh:borderFill id="1" threeD="0" shadow="0" centerLine="NONE" breakCellSeparateLine="0"><hh:leftBorder type="SOLID" width="0.12 mm" color="#000000"/><hh:rightBorder type="SOLID" width="0.12 mm" color="#000000"/><hh:topBorder type="SOLID" width="0.12 mm" color="#000000"/><hh:bottomBorder type="SOLID" width="0.12 mm" color="#000000"/></hh:borderFill></hh:borderFills><hh:charProperties itemCnt="2">{c0}{c1}</hh:charProperties>{BULLETS}<hh:paraProperties itemCnt="5">{shapes}</hh:paraProperties></hh:refList></hh:head>"##,
        c0 = char_pr(0, 1000),
        c1 = char_pr(1, 1400),
    );
    let cells = [
        cell(0, 1800, &p(1, 0, "")),
        cell(1, 8000, &p(0, 0, "항목")),
        cell(2, 8000, &[p(0, 0, "가"), p(2, 1, "")].concat()),
    ]
    .concat();
    let table = format!(
        r#"<hp:p id="0" paraPrIDRef="0" styleIDRef="0" pageBreak="0" columnBreak="0" merged="0"><hp:run charPrIDRef="0"><hp:tbl id="9" zOrder="0" numberingType="TABLE" textWrap="TOP_AND_BOTTOM" textFlow="BOTH_SIDES" lock="0" dropcapstyle="None" pageBreak="CELL" repeatHeader="0" rowCnt="1" colCnt="3" cellSpacing="0" borderFillIDRef="1" noAdjust="0"><hp:sz width="17800" widthRelTo="ABSOLUTE" height="2400" heightRelTo="ABSOLUTE" protect="0"/><hp:pos treatAsChar="1" affectLSpacing="0" flowWithText="1" allowOverlap="0" holdAnchorAndSO="0" vertRelTo="PARA" horzRelTo="COLUMN" vertAlign="TOP" horzAlign="LEFT" vertOffset="0" horzOffset="0"/><hp:outMargin left="0" right="0" top="0" bottom="0"/><hp:inMargin left="141" right="141" top="141" bottom="141"/><hp:tr>{cells}</hp:tr></hp:tbl><hp:t/></hp:run></hp:p>"#
    );
    let section = format!(
        r#"<hs:sec xmlns:hs="http://www.hancom.co.kr/hwpml/2011/section" xmlns:hp="http://www.hancom.co.kr/hwpml/2011/paragraph">{}{}{table}{}</hs:sec>"#,
        p(0, 0, "본문 문단"),
        p(3, 0, "동의합니다"),
        p(4, 0, "보통 글머리표"),
    );
    let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, body) in [
        ("mimetype", "application/hwp+zip"),
        (HEAD, header.as_str()),
        ("Contents/section0.xml", section.as_str()),
    ] {
        let stored: zip::write::FileOptions<()> = zip::write::FileOptions::default()
            .compression_method(zip::CompressionMethod::Stored)
            .last_modified_time(zip::DateTime::default());
        out.start_file(name, stored).unwrap();
        out.write_all(body.as_bytes()).unwrap();
    }
    out.finish().unwrap().into_inner()
}

/// `apps/hwp-lab/e2e/tick-box.spec.ts` opens this form in a browser. `UPDATE_FIXTURES=1` writes it again.
#[test]
fn the_browser_check_opens_this_form() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/tick-boxes.hwpx"
    );
    if std::env::var_os("UPDATE_FIXTURES").is_some() {
        std::fs::write(path, form()).expect("write the fixture");
    }
    let kept = std::fs::read(path).expect("the fixture");
    assert!(
        kept == form(),
        "UPDATE_FIXTURES=1 cargo test -p hwp-mcp --test tick_boxes"
    );
}

fn open(bytes: &[u8]) -> Session {
    let mut s = Session::default();
    open_bytes(&mut s, bytes, "t.hwpx").expect("open");
    s
}

fn doc(s: &Session) -> &SemanticDoc {
    s.doc.as_ref().expect("doc").doc()
}

fn head(bytes: &[u8]) -> String {
    let pkg = Package::open(bytes).unwrap();
    String::from_utf8(pkg.read_part(HEAD).unwrap()).unwrap()
}

/// The marks on the first page, in reading order.
fn marks(s: &Session) -> Vec<PlacedGlyph> {
    let placed = hwp_session::place(doc(s), &[]);
    let mut marks: Vec<_> = placed.pages[0]
        .glyphs
        .iter()
        .filter(|g| g.origin == PlacedGlyphOrigin::GeneratedMarker)
        .cloned()
        .collect();
    marks.sort_by(|a, b| (a.baseline, a.x).partial_cmp(&(b.baseline, b.x)).unwrap());
    marks
}

fn chars(s: &Session) -> String {
    marks(s).iter().map(|g| g.ch).collect()
}

fn box_under(s: &Session, mark: &PlacedGlyph) -> Option<TickBoxDto> {
    let fonts = hwp_session::own_render_fonts_with(&[]);
    let placed = hwp_session::place(doc(s), &[]);
    let (x, y) = (mark.x + mark.size / 2.0, mark.baseline - mark.size / 3.0);
    tick_box_at_placed(
        doc(s),
        &placed,
        fonts.as_ref(),
        0,
        x / HWPUNIT_PER_PX,
        y / HWPUNIT_PER_PX,
    )
}

fn set(tick: &TickBoxDto, checked: bool) -> Value {
    json!({
        "intent": "SetParagraphShape", "section": tick.section, "block": tick.block,
        "path": tick.path, "para": tick.para, "checked": checked,
    })
}

#[test]
fn a_mark_is_drawn_before_its_paragraph_in_the_body_and_in_a_cell() {
    let s = open(&form());
    let marks = marks(&s);
    assert_eq!(chars(&s), "☐☐☐●");
    // The size of the paragraph's own text, also where the paragraph is empty.
    assert_eq!(
        marks.iter().map(|m| m.size).collect::<Vec<_>>(),
        [1000.0, 1000.0, 1400.0, 1000.0]
    );
    let placed = hwp_session::place(doc(&s), &[]);
    let text_x = |ch: char| {
        placed.pages[0]
            .glyphs
            .iter()
            .find(|g| g.ch == ch)
            .expect("glyph")
            .x
    };
    // The text of the paragraph starts after the mark and the half-em gap.
    assert!(
        text_x('동') >= marks[0].x + 1000.0,
        "{} {}",
        text_x('동'),
        marks[0].x
    );
    assert!(text_x('통') > marks[3].x + 1000.0);
    // A mark is no text of the document.
    let fonts = hwp_session::own_render_fonts_with(&[]);
    let caret = hwp_session::body_caret_rect_placed(doc(&s), &placed, fonts.as_ref(), 0, 0, 1, 0);
    assert!((caret.expect("caret").x * HWPUNIT_PER_PX - text_x('동')).abs() < 1.0);
}

#[test]
fn a_click_ticks_the_box_it_is_on_and_the_file_keeps_it() {
    let original = form();
    for (i, expect) in ["☑☐☐●", "☐☑☐●", "☐☐☑●"].into_iter().enumerate() {
        let mut s = open(&original);
        let tick = box_under(&s, &marks(&s)[i]).expect("a box under the click");
        assert!(!tick.checked);
        apply_intent_json(&mut s, &set(&tick, true)).expect("tick");
        assert_eq!(chars(&s), expect);
        assert!(box_under(&s, &marks(&s)[i]).expect("box").checked);

        let saved = export_bytes(&s).expect("export");
        let header = head(&saved);
        assert!(header.contains(BULLETS), "the marks are not rewritten");
        assert_eq!(header.matches(r#"checked="1""#).count(), 1);
        assert_eq!(header.matches("<hh:paraPr ").count(), 6, "one shape added");
        let mut again = open(&saved);
        assert_eq!(chars(&again), expect, "after reopening");

        // Off again: nothing of the ticked shape is left on the page.
        let tick = box_under(&again, &marks(&again)[i]).expect("box");
        apply_intent_json(&mut again, &set(&tick, false)).expect("clear");
        assert_eq!(chars(&again), "☐☐☐●");
    }
}

#[test]
fn only_a_tick_box_is_ticked() {
    let mut s = open(&form());
    // The ordinary bullet is not a box.
    let all = marks(&s);
    assert_eq!(box_under(&s, &all[3]), None);
    let before = export_bytes(&s).expect("export");
    for block in [0, 4] {
        let refused = apply_intent_json(
            &mut s,
            &json!({"intent": "SetParagraphShape", "section": 0, "block": block, "checked": true}),
        );
        assert!(refused.err().expect("refused").contains("tick box"));
    }
    assert_eq!(export_bytes(&s).expect("export"), before);
    let read = |block| {
        paragraph_shapes(doc(&s), 0, block, None, None)[0]
            .shape
            .checked
    };
    assert_eq!(read(0), None);
    assert_eq!(read(1), Some(false));
    assert_eq!(read(4), None);
}
