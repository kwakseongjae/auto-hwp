//! HwpFormIR v1 (#661). Read-only projection of body tables, including frame
//! wrappers. Addresses are zero-based paths in this snapshot, not edit targets
//! (the edit lane may unwrap a frame). Geometry is HWPUNIT unless suffixed Px.
//! Four-sided arrays are left, right, top, bottom. Script arrays follow ScriptClass.
mod views;

use hwp_hwpx::parse::form;
use hwp_model::prelude::*;
use serde::Serialize;
use std::collections::{BTreeMap, HashMap};

#[cfg_attr(feature = "form-schema", derive(schemars::JsonSchema))]
#[derive(Debug, PartialEq, Serialize)]
pub struct HwpFormIR {
    #[cfg_attr(feature = "form-schema", schemars(range(min = 1, max = 1)))]
    pub version: u8,
    pub sections: Vec<FormSection>,
    pub styles: Styles,
}

#[cfg_attr(feature = "form-schema", derive(schemars::JsonSchema))]
#[derive(Debug, PartialEq, Serialize)]
pub struct FormSection {
    pub section: usize,
    pub page: Page,
    pub tables: Vec<FormTable>,
}

#[cfg_attr(feature = "form-schema", derive(schemars::JsonSchema))]
#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Page {
    pub width: i32,
    pub height: i32,
    pub margins: [i32; 4],
    pub header: i32,
    pub footer: i32,
    pub gutter: i32,
    pub landscape: bool,
    pub columns: u8,
}

#[cfg_attr(feature = "form-schema", derive(schemars::JsonSchema))]
#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FormTable {
    /// s{section}/b{block} followed by /r{row}c{col}/b{block} for each descent.
    pub id: String,
    pub rows: usize,
    pub cols: usize,
    pub column_widths: Vec<i32>,
    pub row_heights: Vec<RowHeight>,
    pub props: TableProps,
    /// grid[r][c] resolves to cells[index] directly or via the covering origin.
    pub grid: Vec<Vec<Slot>>,
    /// Active origins in model order, including empty cells.
    pub cells: Vec<FormCell>,
}

#[cfg_attr(feature = "form-schema", derive(schemars::JsonSchema))]
#[derive(Debug, PartialEq, Serialize)]
pub struct RowHeight {
    pub height: Option<i32>,
    /// Declared mode, not a promise that layout will clip overflowing ink.
    pub fixed: bool,
}

#[cfg_attr(feature = "form-schema", derive(schemars::JsonSchema))]
#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TableProps {
    pub border_fill_ref: Option<u64>,
    pub borders: Borders,
    pub padding: Option<[i32; 4]>,
    pub cell_spacing: Option<i32>,
    pub page_break: String,
    pub repeat_header: bool,
    pub treat_as_char: Option<bool>,
    pub has_caption: bool,
}

#[cfg_attr(feature = "form-schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Slot {
    Active(usize),
    Covered([usize; 2]),
}

#[cfg_attr(feature = "form-schema", derive(schemars::JsonSchema))]
#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FormCell {
    pub row: usize,
    pub col: usize,
    pub row_span: usize,
    pub col_span: usize,
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub header: bool,
    /// Index in styles.cells (resolved cell formatting, not a source pool ID).
    pub format_ref: usize,
    pub blocks: Vec<CellBlock>,
}

#[cfg_attr(feature = "form-schema", derive(schemars::JsonSchema))]
#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum CellBlock {
    Paragraph(FormParagraph),
    Table(Box<FormTable>),
}

#[cfg_attr(feature = "form-schema", derive(schemars::JsonSchema))]
#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FormParagraph {
    pub style_ref: String,
    pub runs: Vec<FormRun>,
}

#[cfg_attr(feature = "form-schema", derive(schemars::JsonSchema))]
#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FormRun {
    pub style_ref: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub marks: Vec<Mark>,
}

#[cfg_attr(feature = "form-schema", derive(schemars::JsonSchema))]
#[derive(Debug, PartialEq, Serialize)]
pub struct Mark {
    pub kind: &'static str,
    /// Unicode scalar offset in this run's text. Objects consume no characters.
    pub at: usize,
}

/// Original HWPX pool IDs as decimal keys. A live-only shape in a document
/// with XML pools has a separate "live:" namespace to prevent ID collisions.
#[cfg_attr(feature = "form-schema", derive(schemars::JsonSchema))]
#[derive(Default, Debug, PartialEq, Serialize)]
pub struct Styles {
    pub paragraphs: BTreeMap<String, ParagraphStyle>,
    pub characters: BTreeMap<String, CharacterStyle>,
    pub cells: Vec<CellFormat>,
}

#[cfg_attr(feature = "form-schema", derive(schemars::JsonSchema))]
#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ParagraphStyle {
    pub align: String,
    pub line_spacing_type: String,
    pub line_spacing: i32,
    pub zero_line_spacing: bool,
    pub margins: [i32; 4],
    pub indent: i32,
    pub keep_with_next: bool,
    pub keep_lines: bool,
    pub widow_orphan: bool,
    pub heading: Option<Heading>,
}

#[cfg_attr(feature = "form-schema", derive(schemars::JsonSchema))]
#[derive(Debug, PartialEq, Serialize)]
pub struct Heading {
    pub kind: String,
    pub id: u64,
    pub level: Option<u64>,
}

#[cfg_attr(feature = "form-schema", derive(schemars::JsonSchema))]
#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CharacterStyle {
    pub size: i32,
    pub font_family: Option<String>,
    pub fonts: Vec<Option<String>>,
    pub width_pct: [u8; 7],
    pub spacing_pct: [i8; 7],
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikeout: bool,
    pub color: String,
    pub superscript: bool,
    pub subscript: bool,
}

#[cfg_attr(feature = "form-schema", derive(schemars::JsonSchema))]
#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CellFormat {
    pub border_fill_ref: Option<u64>,
    pub borders: Borders,
    pub has_border: bool,
    pub background: Option<String>,
    pub background_image: bool,
    pub padding: Option<[i32; 4]>,
    pub vertical_align: Option<String>,
}

pub type Borders = [Option<Edge>; 4];

#[cfg_attr(feature = "form-schema", derive(schemars::JsonSchema))]
#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Edge {
    pub color: String,
    pub style: String,
    pub width_px: f64,
}

fn borders(edges: [Option<CellEdge>; 4]) -> Borders {
    edges.map(|edge| {
        edge.map(|e| Edge {
            color: e.color.to_hex(),
            style: format!("{:?}", e.style),
            width_px: e.width_px,
        })
    })
}

fn style_id<T>(
    pool: &BTreeMap<usize, u64>,
    header: &BTreeMap<u64, T>,
    index: usize,
    original: Option<&str>,
) -> String {
    if pool.is_empty() {
        return index.to_string();
    }
    if let Some(id) = pool.get(&index) {
        return id.to_string();
    }
    // Index 0 can mean an unresolved source ref or a reset to the default
    // shape. A stale ref after a reset must not shadow a real XML style.
    if index == 0 {
        if let Some(id) = original.and_then(|id| id.trim().parse::<u64>().ok()) {
            // The parser interns only referenced entries from the full header.
            if !header.contains_key(&id) && !pool.values().any(|&v| v == id) {
                return id.to_string();
            }
        }
    }
    format!("live:{index}")
}

struct Projection<'a> {
    doc: &'a SemanticDoc,
    headings: BTreeMap<u64, form::Heading>,
    styles: Styles,
    formats: HashMap<Vec<u8>, usize>,
    cell_attrs: HashMap<Option<(usize, usize)>, form::CellAttrs>,
    remaining_slots: usize,
}

impl Projection<'_> {
    fn paragraph(&mut self, p: &Paragraph) -> FormParagraph {
        let doc = self.doc;
        let style_ref = style_id(
            &doc.hwpx_pool_para_ids,
            &doc.header_pools.para,
            p.para_shape,
            p.para_ref.as_deref(),
        );
        self.styles
            .paragraphs
            .entry(style_ref.clone())
            .or_insert_with(|| {
                let s = doc
                    .para_shapes
                    .get(p.para_shape)
                    .cloned()
                    .unwrap_or_default();
                let base = doc
                    .para_shape_derived
                    .get(&p.para_shape)
                    .map_or(p.para_shape, |d| d.base);
                let heading = doc
                    .hwpx_pool_para_ids
                    .get(&base)
                    .and_then(|id| self.headings.get(id))
                    .map(|h| Heading {
                        kind: h.kind.clone(),
                        id: h.id,
                        level: h.level,
                    })
                    .or_else(|| {
                        (s.numbering_id != 0).then(|| Heading {
                            kind: "NUMBER".into(),
                            id: s.numbering_id.into(),
                            level: None,
                        })
                    });
                ParagraphStyle {
                    align: format!("{:?}", s.align),
                    line_spacing_type: format!("{:?}", s.line_spacing_type),
                    line_spacing: s.line_spacing_value,
                    zero_line_spacing: s.zero_line_spacing,
                    margins: [s.left_margin, s.right_margin, s.space_before, s.space_after],
                    indent: s.indent,
                    keep_with_next: s.keep_with_next,
                    keep_lines: s.keep_lines,
                    widow_orphan: s.widow_orphan,
                    heading,
                }
            });
        FormParagraph {
            style_ref,
            runs: p.runs.iter().map(|r| self.run(r)).collect(),
        }
    }

    fn run(&mut self, run: &Run) -> FormRun {
        let doc = self.doc;
        let style_ref = style_id(
            &doc.hwpx_pool_char_ids,
            &doc.header_pools.char,
            run.char_shape,
            run.char_ref.as_deref(),
        );
        self.styles
            .characters
            .entry(style_ref.clone())
            .or_insert_with(|| {
                let s = doc
                    .char_shapes
                    .get(run.char_shape)
                    .cloned()
                    .unwrap_or_default();
                CharacterStyle {
                    size: s.height,
                    font_family: s.font_family,
                    fonts: s.fonts,
                    width_pct: s.ratio.0.map(|v| if v == 0 { 100 } else { v }),
                    spacing_pct: s.spacing.0,
                    bold: s.bold,
                    italic: s.italic,
                    underline: s.underline,
                    strikeout: s.strikeout,
                    color: s.text_color.to_hex(),
                    superscript: s.superscript,
                    subscript: s.subscript,
                }
            });
        let mut text = String::new();
        let mut marks = Vec::new();
        let mut at = 0;
        for inline in &run.content {
            match inline {
                Inline::Text(s) => {
                    for ch in s.chars() {
                        if "□■☐☑☒❏❑▣✔✓\u{10A04}".contains(ch) {
                            marks.push(Mark {
                                kind: "checkbox",
                                at,
                            });
                        }
                        at += 1;
                    }
                    text.push_str(s);
                }
                Inline::Image(_) => marks.push(Mark { kind: "image", at }),
                Inline::Equation(_) => marks.push(Mark {
                    kind: "equation",
                    at,
                }),
                _ => {}
            }
        }
        FormRun {
            style_ref,
            text,
            marks,
        }
    }

    fn table(
        &mut self,
        section: &Section,
        t: &Table,
        id: String,
        depth: usize,
    ) -> Result<FormTable> {
        let invalid = || Error::Other(format!("invalid form grid at {id}"));
        let (rows, cols) = (t.rows, t.cols);
        if rows == 0 || cols == 0 || depth > 8 {
            return Err(invalid());
        }
        // Reject hostile dimensions before allocating a dense view (including
        // the cumulative cost of nested tables).
        let budget = || Error::Other(format!("form slot budget exceeded at {id}"));
        let slots = rows.checked_mul(cols).ok_or_else(budget)?;
        self.remaining_slots = self.remaining_slots.checked_sub(slots).ok_or_else(budget)?;

        // Reject sparse or out-of-bounds grids before allocating even the row
        // metadata. Equal area alone cannot rule out an overlap masking a hole.
        let active = t
            .cells
            .iter()
            .filter(|c| c.active)
            .map(|c| (c, c.row_span.max(1), c.col_span.max(1)));
        let mut area = 0usize;
        for (c, height, width) in active.clone() {
            if c.row.checked_add(height).is_none_or(|end| end > rows)
                || c.col.checked_add(width).is_none_or(|end| end > cols)
            {
                return Err(invalid());
            }
            area = height
                .checked_mul(width)
                .and_then(|n| area.checked_add(n))
                .ok_or_else(invalid)?;
            if area > slots {
                return Err(Error::Other(format!("overlap in grid at {id}")));
            }
        }
        if area < slots {
            return Err(Error::Other(format!("hole in grid at {id}")));
        }
        let mut grid = vec![vec![None; cols]; rows];
        let mut cells = Vec::new();
        let row_heights: Vec<_> = (0..rows)
            .map(|r| {
                let height = t
                    .row_heights
                    .get(r)
                    .or_else(|| t.stored_row_heights.get(r))
                    .copied();
                RowHeight {
                    height,
                    fixed: t.fixed_row_heights && height.is_some_and(|h| h > 0),
                }
            })
            .collect();
        for (c, row_span, col_span) in active {
            let (row, col) = (c.row, c.col);
            let (bottom, right) = (row + row_span, col + col_span);
            for line in &mut grid[row..bottom] {
                for slot in &mut line[col..right] {
                    if slot.replace(Slot::Covered([row, col])).is_some() {
                        return Err(Error::Other(format!("overlap at {id}/r{row}c{col}")));
                    }
                }
            }
            grid[row][col] = Some(Slot::Active(cells.len()));
            let attrs = self
                .cell_attrs
                .entry(c.src_span.or(c.template_span))
                .or_insert_with(|| form::cell_attrs(section, c));
            let (header, source_height) = (attrs.header, attrs.height);
            let format = CellFormat {
                border_fill_ref: attrs.border_fill,
                borders: borders(c.borders),
                has_border: c.has_border,
                background: c.shade_color.map(|color| color.to_hex()),
                background_image: c.fill_image.is_some(),
                padding: c.padding.or(t.padding),
                vertical_align: attrs.vertical_align.clone(),
            };
            let key = serde_json::to_vec(&format).map_err(|e| Error::Serialize(e.to_string()))?;
            let format_ref = *self.formats.entry(key).or_insert_with(|| {
                self.styles.cells.push(format);
                self.styles.cells.len() - 1
            });
            let mut blocks = Vec::new();
            for (i, b) in c.blocks.iter().enumerate() {
                blocks.push(match b {
                    Block::Paragraph(p) => CellBlock::Paragraph(self.paragraph(p)),
                    Block::Table(nested) => CellBlock::Table(Box::new(self.table(
                        section,
                        nested,
                        format!("{id}/r{row}c{col}/b{i}"),
                        depth + 1,
                    )?)),
                });
            }
            let width = if t.col_widths_edited { None } else { c.width }.or_else(|| {
                t.col_widths
                    .get(col..right)?
                    .iter()
                    .try_fold(0i32, |a, &b| a.checked_add(b))
            });
            let height = if t.row_heights_edited || t.structure_edited {
                None
            } else {
                source_height
            }
            .or_else(|| {
                row_heights[row..bottom]
                    .iter()
                    .try_fold(0i32, |a, h| a.checked_add(h.height?))
            });
            cells.push(FormCell {
                row,
                col,
                row_span,
                col_span,
                width,
                height,
                header,
                format_ref,
                blocks,
            });
        }
        let grid = grid
            .into_iter()
            .map(|r| r.into_iter().collect::<Option<Vec<_>>>())
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| Error::Other(format!("hole in grid at {id}")))?;
        let attrs = form::table_attrs(section, t);
        let props = &t.props_override;
        Ok(FormTable {
            id,
            rows,
            cols,
            column_widths: t.col_widths.clone(),
            row_heights,
            grid,
            cells,
            props: TableProps {
                border_fill_ref: attrs.border_fill,
                borders: borders(t.borders),
                padding: t.padding,
                cell_spacing: attrs.spacing,
                page_break: props
                    .page_break
                    .map(|v| v.token().to_owned())
                    .or(attrs.page_break)
                    .unwrap_or_else(|| {
                        if t.keep_together {
                            "NONE"
                        } else if t.split_over_tall_cells {
                            "CELL"
                        } else {
                            "TABLE"
                        }
                        .into()
                    }),
                // The property as written (`repeatHeader`) — a parsed table without a title cell in
                // its first row keeps `repeatHeader="1"` but renders no repeat (`repeat_first_row`).
                repeat_header: props.repeat_header.unwrap_or(
                    attrs.repeat_header.unwrap_or(t.repeat_first_row) && !t.repeat_header_off,
                ),
                treat_as_char: props
                    .treat_as_char
                    .or(t.treat_as_char)
                    .or(attrs.treat_as_char),
                has_caption: t.caption.is_some(),
            },
        })
    }
}

/// Build a snapshot. Every grid must be fully covered exactly once. Invalid
/// dimensions, overlaps, holes and excessive expansion fail the whole read.
pub fn read(doc: &SemanticDoc) -> Result<HwpFormIR> {
    let mut projection = Projection {
        doc,
        headings: form::headings(doc),
        styles: Styles::default(),
        formats: HashMap::new(),
        cell_attrs: HashMap::new(),
        remaining_slots: 1_000_000,
    };
    let mut sections = Vec::new();
    for (section, sec) in doc.sections.iter().enumerate() {
        // Span offsets address this section's XML, including shared templates.
        projection.cell_attrs.clear();
        let p = &sec.page;
        let page = Page {
            width: p.width,
            height: p.height,
            margins: [p.margin_left, p.margin_right, p.margin_top, p.margin_bottom],
            header: p.margin_header,
            footer: p.margin_footer,
            gutter: p.margin_gutter,
            landscape: p.landscape,
            columns: p.columns,
        };
        let mut tables = Vec::new();
        for (block, b) in sec.blocks.iter().enumerate() {
            if let Block::Table(t) = b {
                tables.push(projection.table(sec, t, format!("s{section}/b{block}"), 1)?);
            }
        }
        sections.push(FormSection {
            section,
            page,
            tables,
        });
    }
    Ok(HwpFormIR {
        version: 1,
        sections,
        styles: projection.styles,
    })
}
