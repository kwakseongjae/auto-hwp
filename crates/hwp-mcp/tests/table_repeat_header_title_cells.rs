//! OWPML `repeatHeader` repeats the 제목 행 — rows of 제목 셀 (`<hp:tc header>`). A source table keeps
//! both attributes as written through every save lane, and the render reading
//! ([`Table::repeats_first_row`]) follows the cells live:
//!
//! - a column-width edit (`geometry_edited` → the whole-table re-emit) used to write `repeatHeader="1"`
//!   and `header="1"` on the first row of ANY table — a plain first row became a repeating title row
//!   after save, and a `repeatHeader="0"` table started repeating;
//! - deleting the title row (`TableDeleteRows at=0`) must stop the repeat at once (the next row is not a
//!   title row), and keep it when the next row is one too.
//!
//! Synthetic minimal HWPX — no corpus document.

use std::io::{Cursor, Write};

use hwp_hwpx::package::Package;
use hwp_hwpx::parse::parse_semantic;
use hwp_mcp::{apply_intent, export_bytes, open_bytes, Intent, Session};
use hwp_model::prelude::*;

fn build_hwpx(section_xml: &str) -> Vec<u8> {
    let header = r##"<hh:head xmlns:hh="http://www.hancom.co.kr/hwpml/2011/head" xmlns:hc="http://www.hancom.co.kr/hwpml/2011/core"><hh:refList><hh:charProperties itemCnt="1"><hh:charPr id="0" height="1000" textColor="#000000" shadeColor="none"/></hh:charProperties><hh:paraProperties itemCnt="1"><hh:paraPr id="0"><hh:align horizontal="LEFT" vertical="BASELINE"/><hh:lineSpacing type="PERCENT" value="160" unit="HWPUNIT"/></hh:paraPr></hh:paraProperties></hh:refList></hh:head>"##;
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

/// One 3-row × 2-column table. `rows[r][c]` = that cell's `header` attribute; cell text `칸{r}{c}`.
fn table_doc(repeat: &str, rows: [[&str; 2]; 3]) -> Vec<u8> {
    let trs: String = (0..3)
        .map(|r| {
            let tcs: String = (0..2)
                .map(|c| {
                    let h = rows[r][c];
                    format!(
                        r#"<hp:tc name="" header="{h}" hasMargin="0" protect="0" editable="0" dirty="0" borderFillIDRef="0"><hp:subList><hp:p paraPrIDRef="0"><hp:run charPrIDRef="0"><hp:t>칸{r}{c}</hp:t></hp:run></hp:p></hp:subList><hp:cellAddr colAddr="{c}" rowAddr="{r}"/><hp:cellSpan colSpan="1" rowSpan="1"/><hp:cellSz width="20000" height="1500"/><hp:cellMargin left="283" right="283" top="141" bottom="141"/></hp:tc>"#
                    )
                })
                .collect();
            format!("<hp:tr>{tcs}</hp:tr>")
        })
        .collect();
    build_hwpx(&format!(
        r#"<hs:sec xmlns:hs="http://www.hancom.co.kr/hwpml/2011/section" xmlns:hp="http://www.hancom.co.kr/hwpml/2011/paragraph"><hp:p id="1" paraPrIDRef="0"><hp:run charPrIDRef="0"><hp:secPr textDirection="HORIZONTAL"><hp:pagePr landscape="WIDELY" width="59528" height="84186" gutterType="LEFT_ONLY"><hp:margin header="2835" footer="2835" gutter="0" left="4251" right="4251" top="2834" bottom="2834"/></hp:pagePr></hp:secPr><hp:tbl id="10" zOrder="0" numberingType="TABLE" textWrap="TOP_AND_BOTTOM" textFlow="BOTH_SIDES" lock="0" dropcapstyle="None" pageBreak="CELL" repeatHeader="{repeat}" rowCnt="3" colCnt="2" cellSpacing="0" borderFillIDRef="0" noAdjust="0"><hp:sz width="40000" widthRelTo="ABSOLUTE" height="4500" heightRelTo="ABSOLUTE" protect="0"/><hp:pos treatAsChar="1" affectLSpacing="0" flowWithText="1" allowOverlap="0" holdAnchorAndSO="0" vertRelTo="PARA" horzRelTo="PARA" vertAlign="TOP" horzAlign="LEFT" vertOffset="0" horzOffset="0"/><hp:outMargin left="0" right="0" top="0" bottom="0"/><hp:inMargin left="283" right="283" top="141" bottom="141"/>{trs}</hp:tbl><hp:t/></hp:run></hp:p></hs:sec>"#
    ))
}

fn open(bytes: &[u8]) -> Session {
    let mut s = Session::default();
    open_bytes(&mut s, bytes, "t.hwpx").expect("open");
    s
}

fn table_index(d: &SemanticDoc) -> usize {
    d.sections[0]
        .blocks
        .iter()
        .position(|b| matches!(b, Block::Table(_)))
        .expect("table block")
}

fn table(d: &SemanticDoc) -> &Table {
    match &d.sections[0].blocks[table_index(d)] {
        Block::Table(t) => t,
        _ => unreachable!(),
    }
}

fn doc(s: &Session) -> &SemanticDoc {
    s.doc.as_ref().unwrap().doc()
}

fn attr<'a>(s: &'a str, name: &str) -> &'a str {
    let k = format!(" {name}=\"");
    let i = s.find(&k).unwrap_or_else(|| panic!("{name} in {s:.160}")) + k.len();
    &s[i..i + s[i..].find('"').unwrap()]
}

/// The saved `<hp:tbl repeatHeader>` and each `칸{r}{c}` cell's `header`, row-major.
fn saved_attrs(bytes: &[u8]) -> (String, Vec<String>) {
    let pkg = Package::open(bytes).unwrap();
    let section =
        String::from_utf8_lossy(&pkg.read_part("Contents/section0.xml").unwrap()).into_owned();
    let tbl = &section[section.find("<hp:tbl ").unwrap()..];
    let repeat = attr(&tbl[..tbl.find('>').unwrap()], "repeatHeader").to_string();
    let headers = (0..3)
        .flat_map(|r| (0..2).map(move |c| format!("칸{r}{c}")))
        .map(|text| {
            let p = tbl.find(&text).unwrap_or_else(|| panic!("{text}"));
            attr(&tbl[tbl[..p].rfind("<hp:tc ").unwrap()..p], "header").to_string()
        })
        .collect();
    (repeat, headers)
}

#[test]
fn a_whole_table_re_emit_writes_the_title_cells_and_the_property_as_parsed() {
    for (repeat, rows) in [
        ("1", [["0", "0"], ["0", "0"], ["0", "0"]]), // asks for a repeat, no title row
        ("1", [["1", "1"], ["0", "0"], ["0", "0"]]), // a title row
        ("1", [["0", "1"], ["0", "0"], ["0", "0"]]), // one title cell in the first row
        ("0", [["1", "1"], ["0", "0"], ["0", "0"]]), // title cells, the repeat off
    ] {
        let original = table_doc(repeat, rows);
        let before = parse_semantic(&original).unwrap();
        let mut s = open(&original);
        let index = table_index(doc(&s));
        // A column-width edit marks `geometry_edited` — the per-cell patch steps aside and the whole
        // table is re-emitted.
        apply_intent(
            &mut s,
            Intent::SetTableColWidths {
                section: 0,
                index,
                widths: vec![15000, 25000],
            },
        )
        .expect("col widths");
        assert!(table(doc(&s)).geometry_edited);
        let saved = export_bytes(&s).expect("export");
        let (saved_repeat, saved_headers) = saved_attrs(&saved);
        assert_eq!(saved_repeat, repeat, "{repeat} {rows:?}");
        let want: Vec<String> = rows.iter().flatten().map(|h| h.to_string()).collect();
        assert_eq!(saved_headers, want, "{repeat} {rows:?}");
        // Same render reading before and after the save.
        let after = parse_semantic(&saved).unwrap();
        assert_eq!(
            table(&after).repeats_first_row(),
            table(&before).repeats_first_row(),
            "{repeat} {rows:?}"
        );
    }
}

#[test]
fn deleting_the_title_row_moves_the_repeat_with_the_cells() {
    let delete_first_row = |rows: [[&str; 2]; 3]| {
        let mut s = open(&table_doc("1", rows));
        assert!(table(doc(&s)).repeats_first_row());
        let index = table_index(doc(&s));
        apply_intent(
            &mut s,
            Intent::TableDeleteRows {
                section: 0,
                index,
                at: 0,
                count: 1,
                path: None,
            },
        )
        .expect("delete row 0");
        let live = table(doc(&s)).repeats_first_row();
        let saved = parse_semantic(&export_bytes(&s).expect("export")).unwrap();
        assert_eq!(table(&saved).repeats_first_row(), live, "saved = live");
        live
    };
    assert!(
        !delete_first_row([["1", "1"], ["0", "0"], ["0", "0"]]),
        "the next row is not a title row — no repeat"
    );
    assert!(
        delete_first_row([["1", "1"], ["1", "1"], ["0", "0"]]),
        "the next row is a title row too — it repeats"
    );
}

/// Active cells' `(row, col, 제목 셀)`, row-major.
fn headers(t: &Table) -> Vec<(usize, usize, bool)> {
    let mut v: Vec<_> = t
        .cells
        .iter()
        .filter(|c| c.active)
        .map(|c| (c.row, c.col, c.header))
        .collect();
    v.sort();
    v
}

#[test]
fn inserted_rows_take_the_title_flag_of_the_row_they_copy() {
    // `TableInsertRows` lends each new cell the look of the template row (the row above; row 0 at the
    // top) and the structural re-emit writes the template's `<hp:tc>` — its `header` too. The live
    // flags must be the same, or the screen and the saved file disagree until reopen.
    let insert = |rows: [[&str; 2]; 3], at: usize| {
        let mut s = open(&table_doc("1", rows));
        let index = table_index(doc(&s));
        apply_intent(
            &mut s,
            Intent::TableInsertRows {
                section: 0,
                index,
                at,
                count: 1,
                cols: 2,
            },
        )
        .expect("insert row");
        let live = table(doc(&s));
        let (flags, repeat) = (headers(live), live.repeats_first_row());
        let saved = parse_semantic(&export_bytes(&s).expect("export")).unwrap();
        assert_eq!(headers(table(&saved)), flags, "saved = live (at {at})");
        assert_eq!(table(&saved).repeats_first_row(), repeat, "at {at}");
        (flags, repeat)
    };
    let row_flags = |flags: &[(usize, usize, bool)], r: usize| {
        flags
            .iter()
            .filter(|(row, _, _)| *row == r)
            .map(|(_, _, h)| *h)
            .collect::<Vec<_>>()
    };
    // On top of the title row: the new first row copies it — still a title row, still repeats.
    let (flags, repeat) = insert([["1", "1"], ["0", "0"], ["0", "0"]], 0);
    assert!(repeat);
    assert_eq!(row_flags(&flags, 0), [true, true]);
    assert_eq!(
        row_flags(&flags, 1),
        [true, true],
        "the old title row moved down"
    );
    // Between two title rows: the copy of the title row above is a title row.
    let (flags, repeat) = insert([["1", "1"], ["1", "1"], ["0", "0"]], 1);
    assert!(repeat);
    assert_eq!(row_flags(&flags, 1), [true, true]);
    // Under the title row of a one-title-row table: the copy is a title row as well (the row above).
    let (flags, _) = insert([["1", "1"], ["0", "0"], ["0", "0"]], 1);
    assert_eq!(row_flags(&flags, 1), [true, true]);
    // Below a body row: a body row.
    let (flags, _) = insert([["1", "1"], ["0", "0"], ["0", "0"]], 2);
    assert_eq!(row_flags(&flags, 2), [false, false]);
    // A plain first row stays plain — nothing repeats.
    let (flags, repeat) = insert([["0", "0"], ["0", "0"], ["0", "0"]], 0);
    assert!(!repeat);
    assert_eq!(row_flags(&flags, 0), [false, false]);
}
