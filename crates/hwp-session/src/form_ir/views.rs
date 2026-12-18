//! Both views derive from the same snapshot, without re-reading the document.
use super::*;
use std::fmt::Write;

#[derive(Serialize)]
struct CompactSection<'a> {
    section: usize,
    page: &'a Page,
    tables: Vec<CompactTable<'a>>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CompactTable<'a> {
    id: &'a str,
    rows: usize,
    cols: usize,
    column_widths: &'a [i32],
    row_heights: &'a [RowHeight],
    props: &'a TableProps,
    cells: Vec<CompactCell<'a>>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CompactCell<'a> {
    at: [usize; 2],
    #[serde(skip_serializing_if = "Option::is_none")]
    span: Option<[usize; 2]>,
    format_ref: usize,
    blocks: Vec<CompactBlock<'a>>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
enum CompactBlock<'a> {
    P(&'a str, Vec<CompactRun<'a>>),
    Table(Box<CompactTable<'a>>),
}

#[derive(Serialize)]
struct CompactRun<'a>(
    &'a str,
    &'a str,
    #[serde(skip_serializing_if = "Vec::is_empty")] &'a Vec<Mark>,
);

fn compact(table: &FormTable) -> CompactTable<'_> {
    let cells = table
        .cells
        .iter()
        .map(|c| CompactCell {
            at: [c.row, c.col],
            span: (c.row_span != 1 || c.col_span != 1).then_some([c.row_span, c.col_span]),
            format_ref: c.format_ref,
            blocks: c
                .blocks
                .iter()
                .map(|b| match b {
                    CellBlock::Paragraph(p) => CompactBlock::P(
                        &p.style_ref,
                        p.runs
                            .iter()
                            .map(|r| CompactRun(&r.style_ref, &r.text, &r.marks))
                            .collect(),
                    ),
                    CellBlock::Table(t) => CompactBlock::Table(Box::new(compact(t))),
                })
                .collect(),
        })
        .collect();
    CompactTable {
        id: &table.id,
        rows: table.rows,
        cols: table.cols,
        column_widths: &table.column_widths,
        row_heights: &table.row_heights,
        props: &table.props,
        cells,
    }
}

impl HwpFormIR {
    /// Origins only: at=[row,col], span=[rowSpan,colSpan] (default 1×1).
    /// p=[paragraphRef, [[characterRef,text,marks?],…]]. Exact per-cell
    /// measurements and individual header flags remain in the full DTO.
    pub fn ai_json(&self) -> serde_json::Result<String> {
        #[derive(Serialize)]
        struct Compact<'a> {
            version: u8,
            sections: Vec<CompactSection<'a>>,
            styles: &'a Styles,
        }
        serde_json::to_string(&Compact {
            version: self.version,
            sections: self
                .sections
                .iter()
                .map(|s| CompactSection {
                    section: s.section,
                    page: &s.page,
                    tables: s.tables.iter().map(compact).collect(),
                })
                .collect(),
            styles: &self.styles,
        })
    }

    /// Structural HTML fragment. No embedded resources, raw XML or active content.
    pub fn html(&self) -> String {
        let mut out = String::new();
        for s in &self.sections {
            for table in &s.tables {
                table_html(table, &mut out);
            }
        }
        out
    }
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn table_html(table: &FormTable, out: &mut String) {
    write!(out, r#"<table data-id="{}">"#, escape(&table.id)).unwrap();
    for row in &table.grid {
        out.push_str("<tr>");
        for slot in row {
            let Slot::Active(index) = *slot else { continue };
            let c = &table.cells[index];
            write!(out, r#"<td data-row="{}" data-col="{}" data-format-ref="{}" rowspan="{}" colspan="{}">"#,
                c.row,c.col,c.format_ref,c.row_span,c.col_span).unwrap();
            for block in &c.blocks {
                match block {
                    CellBlock::Paragraph(p) => {
                        write!(out, r#"<p data-style-ref="{}">"#, escape(&p.style_ref)).unwrap();
                        for r in &p.runs {
                            write!(
                                out,
                                r#"<span data-style-ref="{}">{}</span>"#,
                                escape(&r.style_ref),
                                escape(&r.text)
                            )
                            .unwrap();
                        }
                        out.push_str("</p>");
                    }
                    CellBlock::Table(t) => table_html(t, out),
                }
            }
            out.push_str("</td>");
        }
        out.push_str("</tr>");
    }
    out.push_str("</table>");
}
