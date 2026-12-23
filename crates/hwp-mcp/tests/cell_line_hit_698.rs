//! #698 — clicking anywhere on a line of cell text puts the caret in that line, also right under a table that
//! stands in the same cell.

use hwp_mcp::{apply_intent_json, open_bytes, Session};
use hwp_model::prelude::*;
use hwp_session::CellAddrDto;
use serde_json::json;

fn open(bytes: &[u8]) -> Session {
    let mut s = Session::default();
    open_bytes(&mut s, bytes, "t.hwpx").expect("open");
    s
}

fn doc(s: &Session) -> &SemanticDoc {
    s.doc.as_ref().expect("doc").doc()
}

/// (block, row, col) steps down to a cell.
type Path = Vec<(usize, usize, usize)>;

/// The path of every cell, tables inside cells included, with the text of its lines.
fn cells(blocks: &[Block], at: &[(usize, usize, usize)], out: &mut Vec<(Path, Vec<String>)>) {
    for (i, b) in blocks.iter().enumerate() {
        let Block::Table(t) = b else { continue };
        let t = if at.is_empty() { t.edit_target() } else { t };
        for c in t.cells.iter().filter(|c| c.active) {
            let mut path = at.to_vec();
            path.push((i, c.row, c.col));
            let lines = hwp_session::cell_plain_text(c);
            out.push((
                path.clone(),
                lines.split('\n').map(str::to_string).collect(),
            ));
            cells(&c.blocks, &path, out);
        }
    }
}

/// Every line of cell text a click misses: its place, and where the click went.
fn missed(s: &Session, parts: &[f64]) -> (usize, Vec<String>) {
    let doc = doc(s);
    let fonts = hwp_session::own_render_fonts();
    let placed = hwp_session::place(doc, &[]);
    let (mut tried, mut out) = (0, Vec::new());
    for (section, sec) in doc.sections.iter().enumerate() {
        let mut all = Vec::new();
        cells(&sec.blocks, &[], &mut all);
        for (path, lines) in all {
            let addr: Vec<CellAddrDto> = path
                .iter()
                .map(|&(block, row, col)| CellAddrDto { block, row, col })
                .collect();
            for (para, text) in lines
                .iter()
                .enumerate()
                .filter(|(_, t)| !t.trim().is_empty())
            {
                let Some(caret) = hwp_session::cell_caret_rect_path_placed(
                    doc,
                    &placed,
                    fonts.as_ref(),
                    section,
                    &addr,
                    para,
                    0,
                ) else {
                    continue;
                };
                for part in parts {
                    tried += 1;
                    let hit = hwp_session::cell_text_hit_placed(
                        doc,
                        &placed,
                        fonts.as_ref(),
                        caret.page,
                        caret.x + 1.0,
                        caret.top + caret.height * part,
                    );
                    if hit.as_ref().map(|h| h.para) != Some(para) {
                        out.push(format!(
                            "{path:?} line {para} {text:.12} at {part}: {:?}",
                            hit.map(|h| h.para)
                        ));
                    }
                }
            }
        }
    }
    (tried, out)
}

fn corpus(name: &str) -> Vec<u8> {
    std::fs::read(format!(
        "{}/../../corpus/{name}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .expect("corpus file")
}

/// A guide box above the text of a cell: the line right under it is all that line's.
#[test]
fn the_line_under_a_table_in_a_cell_takes_its_clicks() {
    let mut s = open(&corpus("hwpx/FormattingShowcase.hwpx"));
    let path = json!([{"block":6,"row":1,"col":2}]);
    apply_intent_json(
        &mut s,
        &json!({"intent":"InsertTableAt","section":0,"index":0,"path":path,"rows":[[{"text":"안내"}]],"col_widths":[1.0]}),
    )
    .expect("insert");
    let (tried, bad) = missed(&s, &[0.05, 0.25, 0.5, 0.75, 0.95]);
    assert!(tried >= 30, "{tried}");
    assert!(bad.is_empty(), "{bad:#?}");

    // Above the box, still on its line: the paragraph that holds it.
    let at = [
        CellAddrDto {
            block: 6,
            row: 1,
            col: 2,
        },
        CellAddrDto {
            block: 0,
            row: 0,
            col: 0,
        },
    ];
    let fonts = hwp_session::own_render_fonts();
    let placed = hwp_session::place(doc(&s), &[]);
    let inside =
        hwp_session::cell_caret_rect_path_placed(doc(&s), &placed, fonts.as_ref(), 0, &at, 0, 0)
            .expect("a caret in the box");
    let boxed = placed.pages[inside.page as usize]
        .tables
        .iter()
        .min_by(|a, b| (a.w * a.h).total_cmp(&(b.w * b.h)))
        .expect("the box");
    let hit = hwp_session::cell_text_hit(doc(&s), inside.page, inside.x, boxed.y / 75.0 - 1.0)
        .expect("a hit");
    assert_eq!(
        (hit.row, hit.col, hit.para, hit.para_len),
        (Some(1), Some(2), 0, 0)
    );
}

/// Tables inside cells as Hangul wrote them.
#[test]
fn the_middle_of_every_cell_line_is_that_line() {
    for name in [
        "hwpx/FormattingShowcase.hwpx",
        "hwpxlib_corpus/error/20230818/test.hwpx",
    ] {
        let (tried, bad) = missed(&open(&corpus(name)), &[0.5]);
        assert!(tried >= 5, "{name}: {tried}");
        assert!(bad.is_empty(), "{name}: {bad:#?}");
    }
}
