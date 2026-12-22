//! #690 — for every edit command: apply it, save, open the saved file — the same document. What an editor
//! shows after an edit must be what the file holds.
//!
//! Compared: text and its format, the grid, sizes and fills of every table, pictures, page margins — and the
//! drawn pages, except where the command makes a new table, picture or bare row (the writer gives those the
//! heights and borders they leave open, so they are drawn a little differently once reopened).
//!
//! The commands that do not hold this yet are listed in [`KNOWN_GAPS`] and asserted to still differ, so a
//! fix has to take its line out.

use hwp_mcp::{apply_intent_json, export_bytes, open_bytes, Session};
use hwp_model::prelude::*;
use serde_json::{json, Value};

/// Commands whose result is not in the saved file yet.
const KNOWN_GAPS: &[(&str, &str)] = &[
    ("InsertChartAt", "a new chart is drawn but not written"),
    (
        "SetImageSize / original picture",
        "the original <hp:pic> bytes win",
    ),
    (
        "MoveImage / original picture",
        "a re-inserted original picture",
    ),
    ("MoveBlock", "#413"),
    // Smaller ones: everything is in the file, a line sits elsewhere.
    (
        "SetTableProps / original table",
        "the host line's stored spacing counts only once reopened",
    ),
    (
        "ApplyContent",
        "text given no size takes the document's when saved",
    ),
];

const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";

fn open(bytes: &[u8]) -> Session {
    let mut s = Session::default();
    open_bytes(&mut s, bytes, "t.hwpx").expect("open");
    s
}

fn doc(s: &Session) -> &SemanticDoc {
    s.doc.as_ref().expect("doc").doc()
}

fn pages(s: &Session) -> Vec<String> {
    hwp_session::render_svg(doc(s))
}

/// What the document says, block by block: a hosting paragraph with no text of its own is left out (new
/// tables have none), equal-looking neighbour runs are one.
fn content(doc: &SemanticDoc) -> Vec<String> {
    fn walk(doc: &SemanticDoc, blocks: &[Block], at: &str, out: &mut Vec<String>) {
        for b in blocks {
            match b {
                Block::Paragraph(p) => {
                    let mut runs: Vec<(String, String)> = Vec::new();
                    for r in &p.runs {
                        let c = &doc.char_shapes[r.char_shape];
                        let look = format!(
                            "{} b{} i{} u{} s{} {} {:?} {:?}",
                            c.height,
                            c.bold,
                            c.italic,
                            c.underline,
                            c.strikeout,
                            c.text_color.to_hex(),
                            c.highlight().map(|h| h.to_hex()),
                            c.font_family
                        );
                        for i in &r.content {
                            let (look, text) = match i {
                                Inline::Text(t) if t.is_empty() => continue,
                                Inline::Text(t) => (look.clone(), t.clone()),
                                Inline::Image(m) => {
                                    ("picture".into(), format!("{}x{}", m.width, m.height))
                                }
                                Inline::Chart(c) => {
                                    ("chart".into(), format!("{}x{}", c.width, c.height))
                                }
                                _ => ("other".into(), String::new()),
                            };
                            match runs.last_mut() {
                                Some((l, t)) if *l == look => t.push_str(&text),
                                _ => runs.push((look, text)),
                            }
                        }
                    }
                    if p.is_table_anchor && runs.iter().all(|(_, t)| t.trim().is_empty()) {
                        continue;
                    }
                    let shape = &doc.para_shapes[p.para_shape];
                    out.push(format!("{at}¶ {:?} {runs:?}", shape.align));
                }
                Block::Table(t) => {
                    out.push(format!("{at}▦ {}x{} {:?}", t.rows, t.cols, t.col_widths));
                    let mut cells: Vec<&Cell> = t.cells.iter().filter(|c| c.active).collect();
                    cells.sort_by_key(|c| (c.row, c.col));
                    for c in cells {
                        out.push(format!(
                            "{at}  ({},{}) {}x{} {:?}",
                            c.row,
                            c.col,
                            c.row_span,
                            c.col_span,
                            c.shade_color.map(|s| s.to_hex())
                        ));
                        walk(doc, &c.blocks, &format!("{at}    "), out);
                    }
                }
            }
        }
    }
    let mut out = Vec::new();
    for s in &doc.sections {
        let p = &s.page;
        out.push(format!(
            "page {}x{} {} {} {} {}",
            p.width, p.height, p.margin_top, p.margin_bottom, p.margin_left, p.margin_right
        ));
        walk(doc, &s.blocks, "", &mut out);
    }
    out
}

/// Equal, reading the engine's default alignment (양쪽) of a NEW paragraph as "the document's own default" —
/// which is how the writer takes it (`synth::align_token`).
fn same_content(edited: &[String], reopened: &[String]) -> bool {
    let without_align = |s: &str| {
        let (at, rest) = s.split_once("¶ ").expect("a paragraph line");
        format!("{at}¶ {}", rest.split_once(' ').map_or("", |(_, r)| r))
    };
    edited.len() == reopened.len()
        && edited.iter().zip(reopened).all(|(x, y)| {
            x == y
                || (x.contains("¶ Justify ")
                    && y.contains("¶ ")
                    && without_align(x) == without_align(y))
        })
}

fn corpus(name: &str) -> Vec<u8> {
    std::fs::read(format!(
        "{}/../../corpus/{name}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .expect("corpus file")
}

fn cases() -> Vec<(&'static str, &'static str, Vec<Value>)> {
    const DOC: &str = "hwpx/FormattingShowcase.hwpx";
    const PIC: &str = "hwpxlib_corpus/reader_writer/SimplePicture.hwpx";
    // A new table at block 3; the document's own table is block 6.
    let new = json!({"intent":"InsertTableAt","section":0,"index":3,"rows":[[{"text":"가"},{"text":"나"}],[{"text":"다"},{"text":"라"}],[{"text":""},{"text":""}]],"header_row":true,"treat_as_char":false});
    let picture = json!({"intent":"InsertImage","section":0,"block":2,"data_b64":PNG,"width":10000,"height":8000});
    let mut out = Vec::new();
    // Every table command, on a new table and on the document's own (with two cells to merge).
    let table = |i: usize,
                 cols: usize,
                 [r0, c0, r1, c1]: [usize; 4]|
     -> Vec<(&'static str, Vec<Value>)> {
        let merge = json!({"intent":"TableMergeCells","section":0,"index":i,"r0":r0,"c0":c0,"r1":r1,"c1":c1});
        vec![
            (
                "SetTableCell",
                vec![
                    json!({"intent":"SetTableCell","section":0,"index":i,"row":0,"col":0,"text":"새 글"}),
                ],
            ),
            (
                "SetTableCellRuns",
                vec![
                    json!({"intent":"SetTableCellRuns","section":0,"index":i,"row":1,"col":0,"runs":[{"text":"새","bold":true,"color":"#FF0000","size_pt":14.0},{"text":" 글\n둘째 줄"}]}),
                ],
            ),
            (
                "TableInsertRows",
                vec![
                    json!({"intent":"TableInsertRows","section":0,"index":i,"at":1,"count":1,"cols":cols}),
                ],
            ),
            (
                "TableAppendRow",
                vec![json!({"intent":"TableAppendRow","section":0,"index":i})],
            ),
            (
                "TableDeleteRows",
                vec![json!({"intent":"TableDeleteRows","section":0,"index":i,"at":1,"count":1})],
            ),
            (
                "TableInsertCols",
                vec![json!({"intent":"TableInsertCols","section":0,"index":i,"at":1,"count":1})],
            ),
            (
                "TableDeleteCols",
                vec![json!({"intent":"TableDeleteCols","section":0,"index":i,"at":1,"count":1})],
            ),
            (
                "TableMergeCells",
                vec![
                    json!({"intent":"SetTableCell","section":0,"index":i,"row":r1,"col":c1,"text":""}),
                    merge.clone(),
                ],
            ),
            (
                "TableSplitCell",
                vec![
                    json!({"intent":"SetTableCell","section":0,"index":i,"row":r1,"col":c1,"text":""}),
                    merge,
                    json!({"intent":"TableSplitCell","section":0,"index":i,"row":r0,"col":c0}),
                ],
            ),
            (
                "SetTableRowHeights",
                vec![
                    json!({"intent":"SetTableRowHeights","section":0,"index":i,"heights":[4000,5000,4500]}),
                ],
            ),
            (
                "SetTableCellShade",
                vec![
                    json!({"intent":"SetTableCellShade","section":0,"index":i,"sel":"col","row":0,"col":0,"shade":"#DDEEFF"}),
                ],
            ),
            (
                "SetCellRangeShade",
                vec![
                    json!({"intent":"SetCellRangeShade","section":0,"index":i,"r0":0,"c0":0,"r1":1,"c1":1,"shade":"#DDEEFF"}),
                ],
            ),
            (
                "SetCellRangeFmt",
                vec![
                    json!({"intent":"SetCellRangeFmt","section":0,"index":i,"r0":0,"c0":0,"r1":1,"c1":1,"align":"right","bold":true,"color":"#0000FF","size_pt":12.0}),
                ],
            ),
            (
                "SetTableProps",
                vec![json!({"intent":"SetTableProps","section":0,"index":i,"treat_as_char":true})],
            ),
            (
                "DeleteBlock / table",
                vec![json!({"intent":"DeleteBlock","section":0,"index":i})],
            ),
        ]
    };
    for (name, intents) in table(3, 2, [2, 0, 2, 1]) {
        if name == "DeleteBlock / table" {
            continue; // inserted and deleted again: nothing to compare
        }
        let mut all = vec![new.clone()];
        all.extend(intents);
        out.push((name, DOC, all));
    }
    out.extend(table(6, 3, [0, 2, 1, 2]).into_iter().map(|(n, i)| {
        let n = if n == "SetTableProps" {
            "SetTableProps / original table"
        } else {
            n
        };
        (n, DOC, i)
    }));
    out.push(("InsertTableAt", DOC, vec![new.clone()]));
    out.push((
        "SetTableColWidths",
        DOC,
        vec![
            new,
            json!({"intent":"SetTableColWidths","section":0,"index":3,"widths":[8000,20000]}),
        ],
    ));
    out.push((
        "SetTableColWidths",
        DOC,
        vec![json!({"intent":"SetTableColWidths","section":0,"index":6,"widths":[9000,9000,9000]})],
    ));
    for (name, intent) in [
        (
            "SetParagraphText",
            json!({"intent":"SetParagraphText","section":0,"block":2,"text":"새 글"}),
        ),
        (
            "SetParagraphRuns",
            json!({"intent":"SetParagraphRuns","section":0,"block":2,"runs":[{"text":"새 글","underline":true,"highlight":"#FFFF00","font":"맑은 고딕"}]}),
        ),
        (
            "SetParagraphRuns / line break",
            json!({"intent":"SetParagraphRuns","section":0,"block":2,"runs":[{"text":"가\n나\t다"}]}),
        ),
        (
            "SetCharFmt",
            json!({"intent":"SetCharFmt","section":0,"block":2,"size_pt":15.0}),
        ),
        (
            "SetRunCharFmt",
            json!({"intent":"SetRunCharFmt","section":0,"block":2,"start":0,"end":3,"bold":true}),
        ),
        (
            "SetParagraphShape",
            json!({"intent":"SetParagraphShape","section":0,"block":2,"align":"right","line_spacing_pct":200}),
        ),
        (
            "SplitParagraph",
            json!({"intent":"SplitParagraph","section":0,"block":2,"at":5}),
        ),
        (
            "MergeParagraph",
            json!({"intent":"MergeParagraph","section":0,"block":3}),
        ),
        (
            "InsertParagraphAt",
            json!({"intent":"InsertParagraphAt","section":0,"index":2,"runs":[{"text":"끼움"}]}),
        ),
        (
            "DeleteBlock",
            json!({"intent":"DeleteBlock","section":0,"index":2}),
        ),
        (
            "MoveBlock",
            json!({"intent":"MoveBlock","section":0,"from":1,"to":4}),
        ),
        (
            "Replace",
            json!({"intent":"Replace","query":"문서","replacement":"파일","case_sensitive":false,"whole_word":false,"all":true}),
        ),
        (
            "SetPageMargins",
            json!({"intent":"SetPageMargins","section":0,"top_mm":40.0,"bottom_mm":20.0,"left_mm":20.0,"right_mm":20.0}),
        ),
        ("InsertImage", picture.clone()),
        (
            "InsertChartAt",
            json!({"intent":"InsertChartAt","section":0,"index":3,"chart":{"type":"bar","title":"매출","categories":["가","나"],"series":[{"name":"A","values":[1.0,2.0]}]}}),
        ),
        (
            "ApplyContent",
            json!({"intent":"ApplyContent","json":"{\"blocks\":[{\"type\":\"paragraph\",\"runs\":[{\"text\":\"추가\"}]}]}"}),
        ),
    ] {
        out.push((name, DOC, vec![intent]));
    }
    out.push((
        "SetImageSize / new picture",
        DOC,
        vec![
            picture,
            json!({"intent":"SetImageSize","section":0,"index":3,"width":20000,"height":16000}),
        ],
    ));
    out.push((
        "SetImageSize / original picture",
        PIC,
        vec![json!({"intent":"SetImageSize","section":0,"index":0,"width":9000,"height":9000})],
    ));
    out.push((
        "MoveImage / original picture",
        PIC,
        vec![
            json!({"intent":"InsertParagraphAt","section":0,"index":1,"runs":[{"text":"뒤"}]}),
            json!({"intent":"MoveImage","section":0,"from":0,"to":2,"width":9000,"height":9000}),
        ],
    ));
    out
}

#[test]
fn every_edit_command_reopens_the_same() {
    let mut wrong = Vec::new();
    for (n, (name, file, intents)) in cases().into_iter().enumerate() {
        let mut s = open(&corpus(file));
        let before = pages(&s);
        for i in &intents {
            apply_intent_json(&mut s, i).unwrap_or_else(|e| panic!("{name}: {e}\n{i}"));
        }
        let edited = pages(&s);
        let saved = export_bytes(&s).expect("save");
        let again = open(&saved);
        let made = intents.iter().any(|i| {
            matches!(
                i["intent"].as_str(),
                Some("InsertTableAt" | "InsertImage" | "TableInsertRows")
            )
        });
        let (a, b) = (content(doc(&s)), content(doc(&again)));
        let same = same_content(&a, &b) && (made || edited == pages(&again));
        let gap = KNOWN_GAPS.iter().any(|(g, _)| *g == name);
        assert!(
            gap || edited != before,
            "{name} (#{n}) changed nothing on the page"
        );
        if same == gap {
            wrong.push(format!("{name} (#{n}): same={same}, listed as a gap={gap}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}
