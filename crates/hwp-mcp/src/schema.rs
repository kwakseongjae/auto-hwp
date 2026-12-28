//! Build-time only. The schema describes the v0 envelope, including constraints that serde
//! represents as strings or machine integers. Never pull the generator into the wasm runtime.
use super::{proposal_intent_allowed, Intent, Precondition, INTENT_VERSION};
use serde_json::{json, Value};

// Policy order and usage guidance only. Field names, types, and optionality come from the derives.
const DEFAULT: &[(&str, &str)] = &[
    ("SetTableCell", "replace a cell with a single plain run"),
    ("SetTableCellRuns", "replace a cell with styled runs. For a nested leaf use a full descending path (outer to inner)"),
    ("SetParagraphText", "replace a simple paragraph's text"),
    ("SetCellRangeShade", "fill an inclusive rectangle, null clears the background"),
    ("SetCellRangeFmt", "patch character formatting and alignment over an inclusive rectangle"),
    ("ApplyContent", "append AiContent JSON encoded as a string at the document end. Prefer positioned inserts"),
    ("InsertTableAt", "insert a table at a block index (omitted = end). List only uncovered cells. Use {} for an empty cell. Column widths are ratios. With path the table goes inside that cell, index counts the cell's blocks"),
    ("InsertParagraphAt", "insert a styled paragraph at a block index (omitted = end). Choose para_like or para, or omit both to inherit"),
    ("InsertImage", "insert AFTER the block (omitted = end), or AT index. With path the picture goes inside that cell. Use supplied base64 PNG/JPEG bytes only, no data URL. NEVER fabricate data_b64. Dimensions in HWPUNIT"),
    ("InsertChartAt", "insert an AI-generated DATA CHART (bar/pie/line). Dimensions in px. One value per category, pie uses the FIRST series only"),
    ("TableInsertRows", "insert empty rows before the given offset (row count = end). Supply the current column count"),
    ("TableAppendRow", "append one empty row matching the last row, extending vertical merges that cover it"),
    ("DeleteBlock", "delete the block at (section, index). DESTRUCTIVE. Explicit user request only"),
    ("MoveBlock", "move a block to a block index (length = end)"),
    ("MoveImage", "move an image preserving its dimensions in HWPUNIT"),
    ("Replace", "find and replace in simple body paragraphs and table cells, all five fields required. Set all to true for every match, false for the first. Preserve untouched runs"),
    ("SetCharFmt", "patch paragraph or cell runs, preserving unnamed attributes. Cell is [row,col]"),
    ("SetTableColWidths", "set positive relative ratios, one per column"),
    ("SetPageMargins", "replace all four section margins in mm"),
    ("SetPageNumber", "put a page number on every page, replacing the current one. Omit section for the whole document. Omit start to keep counting as it is"),
    ("RemovePageNumber", "take the page number off. Omit section for the whole document"),
    ("SetHeaderFooter", "write the header or footer text, replacing the current one. Omit section for the whole document"),
    ("RemoveHeaderFooter", "DESTRUCTIVE. Explicit request only. Take away the header or footer"),
];

const STRUCTURAL: &[(&str, &str)] = &[
    ("TableDeleteRows", "DESTRUCTIVE. Explicit request only. Delete count rows from the given offset, leave at least one"),
    ("TableInsertCols", "insert empty columns before the given offset (column count = end), preserving total width"),
    ("TableDeleteCols", "DESTRUCTIVE. Explicit request only. Delete count columns from the given offset, leave at least one"),
    ("SetTableRowHeights", "one minimum height per row in HWPUNIT, 0 = content-sized"),
    ("SetTableProps", "patch at least one table property. For a nested table, path reaches the parent cell"),
    ("SetParagraphShape", "patch at least one paragraph property. Line spacing is a positive percentage. checked ticks or clears a paragraph's tick box. For a paragraph in a cell give path and para together"),
    ("SetParagraphRuns", "replace a paragraph with styled runs"),
    ("TableMergeCells", "merge an inclusive rectangle of unit cells. Only the top left may contain content"),
    ("TableSplitCell", "split a merged origin into unit cells. Content stays at the top left"),
];

// Never enabled by either preset. A host must explicitly supply the name and edit context.
const HOST_ONLY: &[(&str, &str)] = &[
    (
        "ApplyEditScript",
        "apply a host-supplied edit script encoded as a JSON string in a proposal",
    ),
    (
        "InsertText",
        "insert at a host-provided character offset and top-level paragraph node",
    ),
    (
        "DeleteBack",
        "delete the character before the supplied offset in a top-level paragraph node",
    ),
    ("SetImageSize", "resize an image in HWPUNIT"),
    (
        "SetRunCharFmt",
        "patch bold or italic on a supplied character range [start,end). Never guess offsets",
    ),
    (
        "SplitParagraph",
        "split a body paragraph at the supplied character offset",
    ),
    (
        "MergeParagraph",
        "join a body paragraph to the previous paragraph",
    ),
    (
        "SetTableCellShade",
        "shade a cell, row, column or entire table. Use sel cell, row, col or all",
    ),
    (
        "DeleteNestedBlock",
        "DESTRUCTIVE. Explicit request only. Delete a block inside the cell at path",
    ),
];

fn bounds(node: &mut Value) {
    match node {
        Value::Object(obj) => {
            let limits = match obj.get("format").and_then(Value::as_str) {
                Some("int32") => Some((i32::MIN as i64, i32::MAX as i64)),
                Some("uint32") => Some((0, u32::MAX as i64)),
                // AI clients must be able to round-trip the number through JS and the wasm target.
                Some("uint") => Some((0, u32::MAX as i64)),
                Some("uint64") => Some((0, (1_i64 << 53) - 1)),
                _ => None,
            };
            if let Some((min, max)) = limits {
                obj.entry("minimum").or_insert(json!(min));
                obj.entry("maximum").or_insert(json!(max));
            }
            for v in obj.values_mut() {
                bounds(v);
            }
        }
        Value::Array(items) => items.iter_mut().for_each(bounds),
        _ => {}
    }
}

/// JSON Schema draft 7 for the portable Intent surface, with AI policy metadata.
pub fn intent_schema() -> Value {
    let mut generator = schemars::gen::SchemaGenerator::default();
    let guard = generator.subschema_for::<Option<Precondition>>();
    let mut schema = json!(generator.root_schema_for::<Intent>());
    bounds(&mut schema);
    // These strings accept aliases and case variations in v0. Recommend canonical
    // spellings to the model without turning the recommendations into a closed enum.
    let align = json!([
        "left",
        "center",
        "right",
        "justify",
        "distribute",
        "distribute_space"
    ]);
    let defs = &mut schema["definitions"];
    defs["ParaSpec"]["properties"]["align"]["examples"] = align.clone();
    defs["TableBorderSpec"]["properties"]["type"]["examples"] =
        json!(["solid", "dash", "dot", "double", "none"]);
    defs["ParaSpec"]["properties"]["line_spacing_pct"]["minimum"] = json!(1);
    for span in ["col_span", "row_span"] {
        defs["CellSpec"]["properties"][span]["minimum"] = json!(1);
    }
    for variant in schema["oneOf"].as_array_mut().unwrap() {
        let name = variant["properties"]["intent"]["enum"][0]
            .as_str()
            .unwrap()
            .to_owned();
        let props = &mut variant["properties"];
        props["intent_version"] = json!({"type":"integer","minimum":0,"maximum":INTENT_VERSION});
        if proposal_intent_allowed(&name) {
            props["precondition"] = json!(guard);
        }
        match name.as_str() {
            "TableInsertRows" | "TableInsertCols" | "TableDeleteRows" | "TableDeleteCols" => {
                props["count"]["minimum"] = json!(1);
                if name == "TableInsertRows" {
                    props["cols"]["minimum"] = json!(1);
                }
            }
            "SetCellRangeFmt" => props["align"]["examples"] = align.clone(),
            "SetTableColWidths" => props["widths"]["items"]["minimum"] = json!(1),
            "SetTableRowHeights" => props["heights"]["items"]["minimum"] = json!(0),
            "SetParagraphShape" => props["line_spacing_pct"]["minimum"] = json!(1),
            "SetPageNumber" => {
                props["start"]["minimum"] = json!(1);
                props["start"]["maximum"] = json!(u16::MAX);
            }
            _ => {}
        }
        // A placement patch must name at least one non-null attribute. Derive its
        // candidate set from the variant, excluding the envelope and address.
        if matches!(name.as_str(), "SetTableProps" | "SetParagraphShape") {
            let alternatives: Vec<_> = props
                .as_object()
                .unwrap()
                .keys()
                .filter(|key| {
                    !matches!(
                        key.as_str(),
                        "intent"
                            | "intent_version"
                            | "precondition"
                            | "section"
                            | "index"
                            | "block"
                            | "path"
                            | "para"
                    )
                })
                .map(|key| json!({"required":[key], "properties":{(key):{"not":{"type":"null"}}}}))
                .collect();
            variant["anyOf"] = Value::Array(alternatives);
        }
    }
    // Strict AI objects even where a legacy nested serde type tolerates extra keys.
    schema["definitions"]["CellStep"]["additionalProperties"] = json!(false);
    schema["definitions"]["ChartSpec"]["properties"]["type"]["enum"] =
        json!(["bar", "pie", "line"]);
    schema["x-ai"] = json!({"default":DEFAULT, "structural":STRUCTURAL, "host_only":HOST_ONLY});
    schema
}
