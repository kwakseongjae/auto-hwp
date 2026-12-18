//! Optional v0 edit envelope. IDs are opaque snapshot identifiers, scoped to one open document.
use super::{evidence_hash, Intent, Session};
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

fn snapshot(target: &impl std::fmt::Debug) -> Expected {
    Expected {
        digest: Some(evidence_hash(format!("{target:?}").as_bytes())),
        ..Expected::default()
    }
}

fn block_value(block: &Block, unwrap_frame: bool) -> Expected {
    let mut value = snapshot(block);
    match block {
        Block::Paragraph(p) => {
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
            let t = if unwrap_frame { t.edit_target() } else { t };
            value.rows = Some(t.rows);
            value.cols = Some(t.cols);
        }
    }
    value
}

const MISSING: &str = "precondition target_id: target not found";

fn target(doc: &SemanticDoc, cmd: &Intent) -> std::result::Result<(String, Expected), String> {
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
            format!("block:{s}:{path:?}:{i}"),
            block_value(
                b,
                !matches!(
                    cmd,
                    SetTableProps { .. }
                        | DeleteBlock { .. }
                        | DeleteNestedBlock { .. }
                        | MoveBlock { .. }
                ),
            ),
        ))
    };
    let cell_at = |s: usize, path: &[CellStep]| {
        let c = resolve_cell(doc, s, path).ok_or(MISSING)?;
        let mut value = snapshot(c);
        value.text = Some(hwp_session::cell_plain_text(c));
        Ok::<_, String>((format!("cell:{s}:{path:?}"), value))
    };
    match cmd {
        ApplyContent { .. } | ApplyEditScript { .. } | Replace { .. } => {
            Ok(("document".into(), snapshot(doc)))
        }
        InsertText { node, .. } | DeleteBack { node, .. } => {
            let b = doc
                .sections
                .iter()
                .flat_map(|s| &s.blocks)
                .find(|b| matches!(b, Block::Paragraph(p) if p.id == Some(NodeId(*node))))
                .ok_or(MISSING)?;
            Ok((format!("node:{node}"), block_value(b, false)))
        }
        SetPageMargins { section, .. } => Ok((
            format!("page:{section}"),
            snapshot(&section_at(*section)?.page),
        )),
        InsertTableAt { section, index, .. }
        | InsertParagraphAt { section, index, .. }
        | InsertChartAt { section, index, .. }
        | InsertImage {
            section,
            block: index,
            ..
        } => {
            let s = section_at(*section)?;
            Ok((format!("insert:{section}:{index:?}"), snapshot(s)))
        }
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
    let (address, expect) = target(live.doc(), cmd)?;
    let key = format!("{:?}:{address}:{:?}", session.document_id, expect.digest);
    Ok(Precondition {
        revision: Some(live.revision()),
        target_id: Some(evidence_hash(key.as_bytes())),
        expect: Some(expect),
    })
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
            let current = inspect(session, &self.command)?;
            if guard.target_id.is_some() && guard.target_id != current.target_id {
                return Err("precondition target_id mismatch".into());
            }
            if let Some(expected) = guard.expect {
                let actual = current.expect.ok_or(MISSING)?;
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
