//! Structural re-emission uses the active origins, column grid and stored row heights.
//! Verify the entire rectangle before changing it. Undo is the normal EditSession snapshot.
use super::{empty_cell_body, is_simple_para, template_of_cell};
use hwp_model::prelude::*;
use std::collections::HashSet;

const MAX_AREA: usize = 65_536;

fn overlaps(c: &Cell, r0: usize, c0: usize, r1: usize, c1: usize) -> bool {
    c.active
        && c.row <= r1
        && c.col <= c1
        && c.row.saturating_add(c.row_span.max(1)) > r0
        && c.col.saturating_add(c.col_span.max(1)) > c0
}

fn empty(c: &Cell) -> bool {
    c.fill_image.is_none()
        && c.blocks.iter().all(|b| {
            let Block::Paragraph(p) = b else { return false };
            is_simple_para(p)
                // #690 — a check box, a field, … the model has no type for: merging would drop it.
                && p.cell_source.as_ref().is_none_or(|s| s.elements.is_empty())
                && p.page_number_marks.is_empty()
                && p.runs
                    .iter()
                    .flat_map(|r| &r.content)
                    .all(|i| matches!(i, Inline::Text(s) if s.is_empty()))
        })
}

fn changed(t: &mut Table) {
    t.structure_edited = true;
    t.lines_reflowed = true;
    t.dirty.mark();
}

pub(super) fn merge(t: &mut Table, r0: usize, c0: usize, r1: usize, c1: usize) -> Result<()> {
    if r0 > r1 || c0 > c1 || r1 >= t.rows || c1 >= t.cols {
        return Err(Error::Other("TableMergeCells: invalid rectangle".into()));
    }
    let (rows, cols) = (r1 - r0 + 1, c1 - c0 + 1);
    let area = rows.saturating_mul(cols);
    if !(2..=MAX_AREA).contains(&area) {
        return Err(Error::Other(
            "TableMergeCells: expected 2..65536 cells".into(),
        ));
    }
    let mut seen = HashSet::new();
    for cell in t.cells.iter().filter(|c| overlaps(c, r0, c0, r1, c1)) {
        if cell.row_span != 1 || cell.col_span != 1 || !seen.insert((cell.row, cell.col)) {
            return Err(Error::Other(
                "TableMergeCells: existing span or duplicate cell".into(),
            ));
        }
        if (cell.row, cell.col) != (r0, c0) && !empty(cell) {
            return Err(Error::Other(
                "TableMergeCells: non-empty cell outside top left".into(),
            ));
        }
    }
    if seen.len() != area {
        return Err(Error::Other("TableMergeCells: incomplete rectangle".into()));
    }
    t.cells.retain_mut(|c| {
        if (c.row, c.col) == (r0, c0) && c.active {
            c.row_span = rows;
            c.col_span = cols;
            c.width = None;
            c.height_delta = 0;
            c.stored_line_extent = None;
            true
        } else {
            !(r0..=r1).contains(&c.row) || !(c0..=c1).contains(&c.col)
        }
    });
    changed(t);
    Ok(())
}

pub(super) fn split(t: &mut Table, row: usize, col: usize) -> Result<()> {
    let origin = t
        .cells
        .iter()
        .find(|c| c.active && (c.row, c.col) == (row, col))
        .ok_or_else(|| Error::Other("TableSplitCell: expected active origin".into()))?;
    let (rows, cols) = (origin.row_span, origin.col_span);
    if rows == 0
        || cols == 0
        || !(2..=MAX_AREA).contains(&rows.saturating_mul(cols))
        || row.checked_add(rows).is_none_or(|n| n > t.rows)
        || col.checked_add(cols).is_none_or(|n| n > t.cols)
        || t.cells
            .iter()
            .filter(|c| overlaps(c, row, col, row + rows - 1, col + cols - 1))
            .count()
            != 1
    {
        return Err(Error::Other(
            "TableSplitCell: expected a valid merged cell (2..65536 slots)".into(),
        ));
    }
    let template = Cell {
        blocks: empty_cell_body(origin),
        src_span: None,
        template_span: template_of_cell(origin),
        source_page_segments: 0,
        stored_line_extent: None,
        height_delta: 0,
        width: None,
        fill_image: None,
        diagonal: None,
        row_span: 1,
        col_span: 1,
        dirty: Dirty(true),
        ..origin.clone()
    };
    t.cells.retain_mut(|c| {
        if c.active && (c.row, c.col) == (row, col) {
            c.row_span = 1;
            c.col_span = 1;
            c.width = None;
            c.height_delta = 0;
            c.stored_line_extent = None;
        }
        c.active || !(row..row + rows).contains(&c.row) || !(col..col + cols).contains(&c.col)
    });
    for r in row..row + rows {
        for k in col..col + cols {
            if (r, k) != (row, col) {
                t.cells.push(Cell {
                    row: r,
                    col: k,
                    ..template.clone()
                });
            }
        }
    }
    t.cells.sort_by_key(|c| (c.row, c.col));
    changed(t);
    Ok(())
}
