//! Optional v0 edit envelope. IDs are opaque snapshot identifiers, scoped to one open document.
use super::{Intent, Session, Snapshot};
use hwp_model::prelude::*;
use hwp_ops::{resolve_cell, CellStep};
use serde::{Deserialize, Serialize};

#[derive(Debug, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "intent-schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Precondition {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revision: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expect: Option<Expected>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "intent-schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Expected {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rows: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cols: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub digest: Option<String>,
}

// Serialization only. Deserialization always strips the envelope BEFORE deny_unknown_fields.
pub struct GuardedIntent {
    pub(super) command: Box<Intent>,
    pub(super) precondition: Precondition,
}

impl Serialize for GuardedIntent {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        use serde::ser::Error;
        let mut value = serde_json::to_value(&self.command).map_err(S::Error::custom)?;
        value["precondition"] =
            serde_json::to_value(&self.precondition).map_err(S::Error::custom)?;
        value.serialize(serializer)
    }
}

const MISSING: &str = "precondition target_id: target not found";

fn dense_cell(t: &Table, row: usize, col: usize) -> Option<&Cell> {
    if t.rows.checked_mul(t.cols)? != t.cells.len() || row >= t.rows || col >= t.cols {
        return None;
    }
    let cell = &t.cells[row * t.cols + col];
    (cell.active && (cell.row, cell.col, cell.row_span, cell.col_span) == (row, col, 1, 1))
        .then_some(cell)
}

// An inclusive rectangle. Fast-path regular, dense tables without assuming that every
// table is row-major. Sparse grids can have a merged origin above or left of the range.
fn rectangle(h: &mut Snapshot, t: &Table, (r0, c0, r1, c1): (usize, usize, usize, usize)) {
    let (top, bottom) = (r0.min(r1), r0.max(r1).min(t.rows.saturating_sub(1)));
    let (left, right) = (c0.min(c1), c0.max(c1).min(t.cols.saturating_sub(1)));
    h.add((top, left, bottom, right));
    let positions = || (top..=bottom).flat_map(|r| (left..=right).map(move |c| (r, c)));
    if t.rows > 0 && t.cols > 0 && positions().all(|(r, c)| dense_cell(t, r, c).is_some()) {
        for (r, c) in positions() {
            h.cell(&t.cells[r * t.cols + c]);
        }
    } else {
        for cell in &t.cells {
            if cell.active
                && cell.row <= bottom
                && cell.col <= right
                && cell.row.saturating_add(cell.row_span.max(1)) > top
                && cell.col.saturating_add(cell.col_span.max(1)) > left
            {
                h.cell(cell);
            }
        }
    }
}

fn table_snapshot(h: &mut Snapshot, block: &Block, t: &Table, cmd: &Intent) {
    use Intent::*;
    h.table_props(t);
    let rows = t.rows.saturating_sub(1);
    let cols = t.cols.saturating_sub(1);
    let rect = match cmd {
        SetCellRangeFmt { r0, c0, r1, c1, .. }
        | SetCellRangeShade { r0, c0, r1, c1, .. }
        | TableMergeCells { r0, c0, r1, c1, .. } => (*r0, *c0, *r1, *c1),
        SetTableCellShade { sel, row, col, .. } => match sel.as_str() {
            "all" => (0, 0, rows, cols),
            "row" => (*row, 0, *row, cols),
            "col" => (0, *col, rows, *col),
            _ => (*row, *col, *row, *col),
        },
        TableDeleteRows { at, count, .. } => {
            (*at, 0, at.saturating_add(count.saturating_sub(1)), cols)
        }
        TableDeleteCols { at, count, .. } => {
            (0, *at, rows, at.saturating_add(count.saturating_sub(1)))
        }
        // Insertions copy the neighbouring template. Include the insertion boundary,
        // not every cell in a table that grows with each command.
        TableInsertRows { at, .. } => {
            h.add(t.row_heights.get(at.saturating_sub(1)));
            (at.saturating_sub(1), 0, *at, cols)
        }
        TableAppendRow { .. } => {
            h.add(t.row_heights.last());
            (rows, 0, rows, cols)
        }
        TableInsertCols { at, .. } => {
            h.add(t.col_widths.get(at.saturating_sub(1)));
            (0, at.saturating_sub(1), rows, *at)
        }
        SetTableColWidths { .. } => return h.add(&t.col_widths),
        SetTableRowHeights { .. } => return h.add((&t.row_heights, t.fixed_row_heights)),
        SetTableProps { .. } => return,
        // An InspectIntent can also point a paragraph command at a table.
        // Only dispatch validates the target kind. Keep inspection panic-free.
        _ => return h.block(block),
    };
    rectangle(h, t, rect);
}

fn block_value(block: &Block, cmd: &Intent, text: bool, digest: bool) -> Expected {
    use Intent::*;
    let mut value = Expected::default();
    match block {
        Block::Paragraph(p) if text => {
            value.text = Some(
                p.runs
                    .iter()
                    .flat_map(|r| &r.content)
                    .filter_map(|i| match i {
                        Inline::Text(text) => Some(text.as_str()),
                        _ => None,
                    })
                    .collect(),
            );
        }
        Block::Table(t) => {
            let whole = matches!(
                cmd,
                DeleteBlock { .. } | DeleteNestedBlock { .. } | MoveBlock { .. }
            );
            let t = if whole || matches!(cmd, SetTableProps { .. }) {
                t
            } else {
                t.edit_target()
            };
            value.rows = Some(t.rows);
            value.cols = Some(t.cols);
            if !whole {
                value.digest =
                    digest.then(|| Snapshot::digest(|h| table_snapshot(h, block, t, cmd)));
                return value;
            }
        }
        _ => {}
    }
    value.digest = digest.then(|| Snapshot::digest(|h| h.block(block)));
    value
}

fn path_id(path: &[CellStep], digest: bool) -> String {
    if !digest {
        return String::new();
    }
    Snapshot::digest(|h| {
        for step in path {
            h.add((step.block, step.row, step.col));
        }
    })
}

fn target(
    doc: &SemanticDoc,
    cmd: &Intent,
    text: bool,
    digest: bool,
) -> std::result::Result<(String, Expected), String> {
    use Intent::*;
    let section_at = |s: usize| doc.sections.get(s).ok_or(MISSING);
    let block_at = |s: usize, i: usize, path: &[CellStep]| {
        let blocks = if path.is_empty() {
            &section_at(s)?.blocks
        } else {
            &resolve_cell(doc, s, path).ok_or(MISSING)?.blocks
        };
        let b = blocks.get(i).ok_or(MISSING)?;
        Ok::<_, String>((
            format!("block:{s}:{}:{i}", path_id(path, digest)),
            block_value(b, cmd, text, digest),
        ))
    };
    let cell_at = |s: usize, path: &[CellStep]| {
        let direct = match path {
            [step] => match section_at(s)?.blocks.get(step.block) {
                Some(Block::Table(t)) => dense_cell(t.edit_target(), step.row, step.col),
                _ => None,
            },
            _ => None,
        };
        let c = direct
            .or_else(|| resolve_cell(doc, s, path))
            .ok_or(MISSING)?;
        let value = Expected {
            text: text.then(|| hwp_session::cell_plain_text(c)),
            digest: digest.then(|| Snapshot::digest(|h| h.cell(c))),
            ..Expected::default()
        };
        Ok::<_, String>((format!("cell:{s}:{}", path_id(path, digest)), value))
    };
    let insert_at = |section: usize, index: Option<usize>| {
        let s = section_at(section)?;
        let at = index.unwrap_or(s.blocks.len());
        if at > s.blocks.len() {
            return Err(MISSING.to_string());
        }
        let value = Expected {
            digest: digest.then(|| {
                Snapshot::digest(|h| {
                    h.add(("insert", at));
                    h.page(&s.page);
                    // Immediate neighbours only. An adjacent table is a placement anchor.
                    for b in
                        &s.blocks[at.saturating_sub(1)..at.saturating_add(1).min(s.blocks.len())]
                    {
                        match b {
                            Block::Table(t) => h.table_props(t),
                            _ => h.block(b),
                        }
                    }
                })
            }),
            ..Expected::default()
        };
        Ok((format!("insert:{section}:{at}"), value))
    };
    // An insert into a cell: what it lands between, in that cell.
    let insert_in = |section: usize, path: &[CellStep], index: Option<usize>| {
        let blocks = &resolve_cell(doc, section, path).ok_or(MISSING)?.blocks;
        let at = index.unwrap_or(blocks.len());
        if at > blocks.len() {
            return Err(MISSING.to_string());
        }
        let value = Expected {
            digest: digest.then(|| {
                Snapshot::digest(|h| {
                    h.add(("insert", at));
                    for b in &blocks[at.saturating_sub(1)..at.saturating_add(1).min(blocks.len())] {
                        match b {
                            Block::Table(t) => h.table_props(t),
                            _ => h.block(b),
                        }
                    }
                })
            }),
            ..Expected::default()
        };
        Ok((
            format!("insert:{section}:{}:{at}", path_id(path, digest)),
            value,
        ))
    };
    match cmd {
        ApplyContent { .. } => insert_at(0, None),
        ApplyEditScript { .. } | Replace { .. } => Ok((
            "document".into(),
            Expected {
                digest: digest.then(|| Snapshot::digest(|h| h.document(doc))),
                ..Expected::default()
            },
        )),
        InsertText { node, .. } | DeleteBack { node, .. } => {
            // Matches hwp_ops::with_simple_para: caret NodeIds are top-level only.
            let b = doc
                .sections
                .iter()
                .flat_map(|s| &s.blocks)
                .find(|b| matches!(b, Block::Paragraph(p) if p.id == Some(NodeId(*node))))
                .ok_or(MISSING)?;
            Ok((format!("node:{node}"), block_value(b, cmd, text, digest)))
        }
        SetPageMargins { section, .. } => {
            let page = &section_at(*section)?.page;
            Ok((
                format!("page:{section}"),
                Expected {
                    digest: digest.then(|| Snapshot::digest(|h| h.page(page))),
                    ..Expected::default()
                },
            ))
        }
        // What the pages of these sections carry above and below the text now.
        SetPageNumber { section, .. }
        | RemovePageNumber { section }
        | SetHeaderFooter { section, .. }
        | RemoveHeaderFooter { section, .. } => {
            let sections = match section {
                Some(s) => std::slice::from_ref(section_at(*s)?),
                None => &doc.sections[..],
            };
            Ok((
                format!("page-controls:{}", section.map_or(-1, |s| s as i64)),
                Expected {
                    digest: digest.then(|| {
                        Snapshot::digest(|h| {
                            for s in sections {
                                h.add(format!("{:?}{:?}", s.page_number, s.page_number_off));
                                for d in &s.decorations {
                                    h.add(format!("{:?}{:?}", d.kind, d.apply));
                                    d.blocks.iter().for_each(|b| h.block(b));
                                }
                            }
                        })
                    }),
                    ..Expected::default()
                },
            ))
        }
        InsertTableAt {
            section,
            index,
            path: Some(path),
            ..
        } if !path.is_empty() => insert_in(*section, path, *index),
        InsertTableAt { section, index, .. }
        | InsertParagraphAt { section, index, .. }
        | InsertChartAt { section, index, .. } => insert_at(*section, *index),
        InsertImage {
            section,
            block,
            index,
            path,
            ..
        } => match path.as_deref().filter(|p| !p.is_empty()) {
            Some(path) => {
                let end = resolve_cell(doc, *section, path)
                    .ok_or(MISSING)?
                    .blocks
                    .len();
                insert_in(
                    *section,
                    path,
                    index.or_else(|| block.map(|i| i.saturating_add(1).min(end))),
                )
            }
            None => {
                let end = section_at(*section)?.blocks.len();
                insert_at(
                    *section,
                    index.or_else(|| block.map(|i| i.saturating_add(1).min(end))),
                )
            }
        },
        SetParagraphShape {
            section,
            path: Some(path),
            para: Some(para),
            ..
        } if !path.is_empty() => block_at(*section, *para, path),
        SetTableCellRuns {
            section,
            path: Some(path),
            ..
        } if path.len() >= 2 => cell_at(*section, path),
        SetTableCell {
            section,
            index,
            row,
            col,
            ..
        }
        | SetTableCellRuns {
            section,
            index,
            row,
            col,
            ..
        }
        | TableSplitCell {
            section,
            index,
            row,
            col,
        }
        | SetCharFmt {
            section,
            block: index,
            cell: Some((row, col)),
            ..
        }
        | SetRunCharFmt {
            section,
            block: index,
            cell: Some((row, col)),
            ..
        } => cell_at(
            *section,
            &[CellStep {
                block: *index,
                row: *row,
                col: *col,
            }],
        ),
        TableDeleteRows {
            section,
            index,
            path,
            ..
        }
        | TableInsertCols {
            section,
            index,
            path,
            ..
        }
        | TableDeleteCols {
            section,
            index,
            path,
            ..
        }
        | SetTableProps {
            section,
            index,
            path,
            ..
        } => block_at(*section, *index, path.as_deref().unwrap_or_default()),
        DeleteNestedBlock {
            section,
            index,
            path,
        } => block_at(*section, *index, path),
        SetCellRangeFmt {
            section,
            index,
            r0,
            c0,
            r1,
            c1,
            ..
        }
        | SetCellRangeShade {
            section,
            index,
            r0,
            c0,
            r1,
            c1,
            ..
        }
        | TableMergeCells {
            section,
            index,
            r0,
            c0,
            r1,
            c1,
        } => {
            let (id, value) = block_at(*section, *index, &[])?;
            Ok((format!("{id}:{r0}:{c0}:{r1}:{c1}"), value))
        }
        SetTableCellShade {
            section,
            index,
            sel,
            row,
            col,
            ..
        } => {
            let (id, value) = block_at(*section, *index, &[])?;
            Ok((format!("{id}:{sel}:{row}:{col}"), value))
        }
        SetParagraphText { section, block, .. }
        | SetParagraphRuns { section, block, .. }
        | SetCharFmt { section, block, .. }
        | SetRunCharFmt { section, block, .. }
        | SplitParagraph { section, block, .. }
        | MergeParagraph { section, block, .. }
        | SetParagraphShape { section, block, .. }
        | MoveBlock {
            section,
            from: block,
            ..
        }
        | MoveImage {
            section,
            from: block,
            ..
        }
        | SetImageSize {
            section,
            index: block,
            ..
        }
        | DeleteBlock {
            section,
            index: block,
        }
        | TableInsertRows {
            section,
            index: block,
            ..
        }
        | TableAppendRow {
            section,
            index: block,
        }
        | SetTableColWidths {
            section,
            index: block,
            ..
        }
        | SetTableRowHeights {
            section,
            index: block,
            ..
        } => block_at(*section, *block, &[]),
        _ => Err("precondition requires an edit intent".into()),
    }
}

pub(super) fn inspect(
    session: &Session,
    cmd: &Intent,
) -> std::result::Result<Precondition, String> {
    let live = session.doc.as_ref().ok_or("no document open")?;
    let (address, expect) = target(live.doc(), cmd, true, true)?;
    Ok(Precondition {
        revision: Some(live.revision()),
        target_id: Some(target_id(session, &address, &expect)),
        expect: Some(expect),
    })
}

fn target_id(session: &Session, address: &str, value: &Expected) -> String {
    Snapshot::digest(|h| h.add((&session.document_id, address, &value.digest)))
}

impl GuardedIntent {
    pub(super) fn check(
        self,
        session: &Session,
        revision: u64,
    ) -> std::result::Result<Intent, String> {
        let guard = self.precondition;
        if let Some(wanted) = guard.revision {
            if revision != wanted {
                return Err(format!(
                    "precondition revision mismatch: expected {wanted}, current {revision}"
                ));
            }
        }
        if guard.target_id.is_some() || guard.expect.is_some() {
            let live = session.doc.as_ref().ok_or("no document open")?;
            let text = guard.expect.as_ref().is_some_and(|e| e.text.is_some());
            let digest = guard.target_id.is_some()
                || guard.expect.as_ref().is_some_and(|e| e.digest.is_some());
            let (address, actual) = target(live.doc(), &self.command, text, digest)?;
            if let Some(id) = guard.target_id {
                if id != target_id(session, &address, &actual) {
                    return Err("precondition target_id mismatch".into());
                }
            }
            if let Some(expected) = guard.expect {
                for (field, mismatch) in [
                    (
                        "text",
                        expected.text.is_some() && expected.text != actual.text,
                    ),
                    (
                        "rows",
                        expected.rows.is_some() && expected.rows != actual.rows,
                    ),
                    (
                        "cols",
                        expected.cols.is_some() && expected.cols != actual.cols,
                    ),
                    (
                        "digest",
                        expected.digest.is_some() && expected.digest != actual.digest,
                    ),
                ] {
                    if mismatch {
                        return Err(format!("precondition expect.{field} mismatch"));
                    }
                }
            }
        }
        Ok(*self.command)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snapshot::HASHED_BYTES;
    use serde_json::json;

    #[test]
    fn guarded_appends_hash_only_the_boundary_and_text_checks_skip_hashing() {
        let mut doc = SemanticDoc::default();
        doc.sections.push(Section::default());
        let append = crate::deserialize_intent(&json!({
            "intent":"InsertParagraphAt", "section":0, "runs":[]
        }))
        .unwrap();
        let mut first_size = None;
        for _ in 0..256 {
            doc.sections[0]
                .blocks
                .push(Block::Paragraph(Paragraph::default()));
            HASHED_BYTES.with(|n| n.set(0));
            let (_, value) = target(&doc, &append, false, true).unwrap();
            assert!(value.digest.is_some());
            let size = HASHED_BYTES.with(|n| n.get());
            assert!(size > 0);
            assert_eq!(size, *first_size.get_or_insert(size));
        }
        let session = Session {
            doc: Some(hwp_ops::EditSession::new(doc)),
            ..Session::default()
        };
        let Intent::Guarded(guard) = crate::deserialize_intent(&json!({
            "intent":"SetParagraphText","section":0,"block":0,"text":"replacement",
            "precondition":{"expect":{"text":""}}
        }))
        .unwrap() else {
            panic!()
        };
        HASHED_BYTES.with(|n| n.set(0));
        guard.check(&session, 0).unwrap();
        assert_eq!(HASHED_BYTES.with(|n| n.get()), 0);
    }
}
