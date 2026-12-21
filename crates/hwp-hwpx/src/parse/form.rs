//! Read source-only form attributes without changing the model or the writer.
//! Table and cell spans (including nested ones) address the section's original XML.
use super::{attr_i32, attr_str, attr_u64, Event, Package, Reader, SOURCE_PART_TAG};
use hwp_model::prelude::*;
use std::collections::BTreeMap;

#[derive(Default)]
pub struct TableAttrs {
    pub border_fill: Option<u64>,
    pub spacing: Option<i32>,
    pub page_break: Option<String>,
    pub treat_as_char: Option<bool>,
    /// `<hp:tbl repeatHeader>` as written — the table property, independent of whether a title cell
    /// makes it repeat anything ([`Table::repeat_first_row`] is the render reading).
    pub repeat_header: Option<bool>,
}

#[derive(Default)]
pub struct CellAttrs {
    pub border_fill: Option<u64>,
    pub vertical_align: Option<String>,
    pub height: Option<i32>,
    pub header: bool,
}

fn source(section: &Section, span: Option<(usize, usize)>) -> Option<&[u8]> {
    let (start, end) = span?;
    section.provenance.raw.as_deref()?.get(start..end)
}

/// Only direct children belong to this object. In particular a picture's pos
/// or a nested table's cellSz must never supply the parent's attributes.
fn children(xml: &[u8], mut visit: impl FnMut(usize, &super::BytesStart) -> bool) {
    let mut reader = Reader::from_reader(xml);
    let mut depth = 0;
    while let Ok(event) = reader.read_event() {
        match &event {
            Event::Start(e) | Event::Empty(e) => {
                if depth <= 1 && !visit(depth, e) {
                    break;
                }
                if matches!(event, Event::Start(_)) {
                    depth += 1;
                }
            }
            Event::End(_) if depth > 1 => depth -= 1,
            Event::End(_) | Event::Eof => break,
            _ => {}
        }
    }
}

pub fn table_attrs(section: &Section, table: &Table) -> TableAttrs {
    let mut a = TableAttrs::default();
    if let Some(xml) = source(section, table.src_span) {
        children(xml, |depth, e| {
            match (depth, e.local_name().as_ref()) {
                (0, b"tbl") => {
                    a.border_fill = attr_u64(e, b"borderFillIDRef");
                    a.spacing = attr_i32(e, b"cellSpacing");
                    a.page_break = attr_str(e, b"pageBreak");
                    a.repeat_header = attr_i32(e, b"repeatHeader").map(|n| n != 0);
                }
                (1, b"pos") => {
                    a.treat_as_char = attr_i32(e, b"treatAsChar").map(|n| n != 0);
                    return false;
                }
                (1, b"tr") => return false,
                _ => {}
            }
            true
        });
    }
    a
}

pub fn cell_attrs(section: &Section, cell: &Cell) -> CellAttrs {
    let mut a = CellAttrs::default();
    if let Some(xml) = source(section, cell.src_span.or(cell.template_span)) {
        children(xml, |depth, e| {
            match (depth, e.local_name().as_ref()) {
                (0, b"tc") => {
                    a.border_fill = attr_u64(e, b"borderFillIDRef");
                    a.header = attr_i32(e, b"header") == Some(1);
                }
                (1, b"subList") => a.vertical_align = attr_str(e, b"vertAlign"),
                (1, b"cellSz") => a.height = attr_i32(e, b"height"),
                _ => {}
            }
            true
        });
    }
    a
}

pub struct Heading {
    pub kind: String,
    pub id: u64,
    pub level: Option<u64>,
}

/// Keyed by original paraPr ID. Never infer a list from a text prefix.
pub fn headings(doc: &SemanticDoc) -> BTreeMap<u64, Heading> {
    let mut result = BTreeMap::new();
    let Some(header) = doc
        .passthrough
        .parts
        .iter()
        .find(|p| p.tag == SOURCE_PART_TAG)
        .and_then(|p| Package::open(&p.bytes).ok())
        .and_then(|pkg| pkg.read_header())
    else {
        return result;
    };
    let mut reader = Reader::from_reader(header.as_slice());
    let mut para = None;
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) if e.local_name().as_ref() == b"paraPr" => {
                para = attr_u64(&e, b"id")
            }
            Ok(Event::End(e)) if e.local_name().as_ref() == b"paraPr" => para = None,
            Ok(Event::Empty(e) | Event::Start(e)) if e.local_name().as_ref() == b"heading" => {
                if let (Some(key), Some(kind)) = (para, attr_str(&e, b"type")) {
                    if kind != "NONE" {
                        result.insert(
                            key,
                            Heading {
                                kind,
                                id: attr_u64(&e, b"idRef").unwrap_or(0),
                                level: attr_u64(&e, b"level"),
                            },
                        );
                    }
                }
            }
            Err(_) | Ok(Event::Eof) => break,
            _ => {}
        }
    }
    result
}
