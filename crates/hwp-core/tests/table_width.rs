//! 표의 폭과 가로 자리.

mod common;

use common::*;
use hwp_model::prelude::*;
use hwp_ops::Op;

/// 한 행에 칸 폭이 `widths` 인 표를 품은 문단.
fn columns(widths: &[i32]) -> String {
    let total: i32 = widths.iter().sum();
    let cells: String = widths
        .iter()
        .enumerate()
        .map(|(col, width)| {
            format!(
                r#"<hp:tc header="0" hasMargin="1" borderFillIDRef="0"><hp:subList vertAlign="TOP">{}</hp:subList><hp:cellAddr colAddr="{col}" rowAddr="0"/><hp:cellSpan colSpan="1" rowSpan="1"/><hp:cellSz width="{width}" height="{TABLE_H}"/><hp:cellMargin left="0" right="0" top="0" bottom="0"/></hp:tc>"#,
                plain_cell("칸")
            )
        })
        .collect();
    let one = table(total, &plain_cell("칸"));
    let (head, rest) = one.split_once("<hp:tr>").expect("a row");
    let (_, tail) = rest.split_once("</hp:tr>").expect("its end");
    let head = head.replace(r#"colCnt="1""#, &format!(r#"colCnt="{}""#, widths.len()));
    host(
        0,
        "",
        &format!("{head}<hp:tr>{cells}</hp:tr>{tail}"),
        "",
        &[],
    )
}

fn first_table(doc: &SemanticDoc) -> (usize, &Table) {
    let found = doc.sections[0]
        .blocks
        .iter()
        .enumerate()
        .find_map(|(i, b)| match b {
            Block::Table(t) => Some((i, t)),
            Block::Paragraph(_) => None,
        });
    found.expect("a table")
}

/// 열을 끌면 편집기는 비율(합 약 1,000)을 보낸다. 그 수가 그대로 표의 폭으로 저장되면 한글에서 표가 3.5 mm 로 열린다.
#[test]
fn a_dragged_column_keeps_the_width_of_the_table() {
    let mut doc = hwpx(&columns(&[6_000, 14_000]));
    let index = first_table(&doc).0;
    let widths = vec![700, 300];
    hwp_ops::apply(
        &mut doc,
        &Op::SetTableColWidths {
            section: 0,
            index,
            widths,
        },
    )
    .expect("drag");
    let saved = hwp_core::serialize_hwpx(&doc).expect("save");
    let reopened = hwp_core::Engine::open(&saved).expect("reopen");
    for doc in [&doc, &reopened] {
        let t = first_table(doc).1;
        assert_eq!(t.own_width(), Some(20_000));
        assert_eq!(t.col_widths, vec![14_000, 6_000]);
    }
    assert_reopens_as_edited("열 너비", &doc);
}
