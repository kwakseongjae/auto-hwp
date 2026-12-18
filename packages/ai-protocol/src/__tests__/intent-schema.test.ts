import { describe, expect, it } from "vitest";
import {
  buildAgentSystemPrompt, buildSystemPrompt, DEFAULT_ALLOWED_INTENTS,
  STRUCTURAL_ALLOWED_INTENTS, validateResponse,
} from "../index";

const policy = { allowedIntents: STRUCTURAL_ALLOWED_INTENTS };
const table = { section: 0, index: 1 };
const step = { block: 1, row: 0, col: 1 };
const cell = { intent: "SetTableCellRuns", ...table, row: 0, col: 0, runs: [{ text: "A" }] };
const structural = [
  { intent: "TableDeleteRows", ...table, at: 0, count: 1, path: [step] },
  { intent: "TableInsertCols", ...table, at: 2, count: 2 },
  { intent: "TableDeleteCols", ...table, at: 1, count: 1 },
  { intent: "SetTableRowHeights", ...table, heights: [0, 2400] },
  { intent: "SetTableProps", ...table, page_break: "cell", repeat_header: true },
  { intent: "SetParagraphShape", section: 0, block: 3, align: "distribute_space", line_spacing_pct: 150 },
  { intent: "SetParagraphRuns", section: 0, block: 3, runs: [{ text: "x", highlight: null }] },
  { intent: "TableMergeCells", ...table, r0: 0, c0: 0, r1: 1, c1: 2 },
  { intent: "TableSplitCell", ...table, row: 0, col: 0 },
];

describe("generated Intent v0 AI contract", () => {
  it("freezes the ordered 19 and shares the opt-in set across both prompts and validation", () => {
    expect(DEFAULT_ALLOWED_INTENTS).toEqual([
      "SetTableCell", "SetTableCellRuns", "SetParagraphText", "SetCellRangeShade", "SetCellRangeFmt",
      "ApplyContent", "InsertTableAt", "InsertParagraphAt", "InsertImage", "InsertChartAt", "TableInsertRows",
      "TableAppendRow", "DeleteBlock", "MoveBlock", "MoveImage", "Replace", "SetCharFmt", "SetTableColWidths",
      "SetPageMargins",
    ]);
    expect(STRUCTURAL_ALLOWED_INTENTS).toEqual([...DEFAULT_ALLOWED_INTENTS, ...structural.map(x => x.intent)]);
    expect(validateResponse(structural)).toEqual([]);
    expect(validateResponse(structural, policy)).toEqual(structural);
    for (const build of [buildSystemPrompt, buildAgentSystemPrompt]) {
      const prompt = build(policy);
      for (const { intent } of structural) {
        expect(build()).not.toContain("# " + intent + " —");
        expect(prompt).toContain("# " + intent + " —");
      }
      expect(prompt).not.toContain("no engine op");
      expect(prompt).toContain("DESTRUCTIVE. Explicit request only");
      expect(prompt).toContain('TablePageBreakArg = "none"|"table"|"cell"');
      expect(prompt).toContain("expect?: Expected|null");
    }
  });

  it("drops names outside the generated vocabulary even if requested", () => {
    const opts = { allowedIntents: ["TableSplitCell", "Export", "constructor"] };
    expect(validateResponse([...structural, { intent: "Export", path: "x" }, { intent: "constructor" }], opts))
      .toEqual([structural[structural.length - 1]]);
    expect(buildSystemPrompt(opts)).not.toContain("InsertTableAt");
  });

  it("describes and validates nested paths, rich table options and paragraph references", () => {
    const prompt = buildSystemPrompt();
    for (const part of ["path?: CellStep[]", "border?: TableBorderSpec", "col_widths?: number[]",
      "header_row?: boolean", "treat_as_char?: boolean", "para_like?: BlockRef", "margin_left_pt?: number"]) {
      expect(prompt).toContain(part);
    }
    const commands = [
      { ...cell, intent_version: 0, path: [step, step], precondition: {
        revision: 42, target_id: "id", expect: { text: "", digest: "digest" },
      } },
      { intent: "InsertTableAt", ...table, rows: [[{}, { bold: true }]], header_row: true,
        treat_as_char: false, border: { type: "solid", width_mm: 0.1 }, col_widths: [1, 2] },
      { intent: "InsertParagraphAt", section: 0, runs: [{ highlight: null }], para_like: { section: 0, block: 2 } },
    ];
    expect(validateResponse(JSON.stringify(commands))).toEqual(commands);
  });

  it("reports a field path for each schema violation and retains valid siblings", () => {
    const bad = [
      { ...cell, runs: [{ text: "x", bld: true }] },
      { ...cell, intent_version: 1 }, { ...cell, intent_version: null },
      { ...cell, precondition: { revision: -1 } }, { ...cell, precondition: { target_id: 2 } },
      { ...cell, precondition: { expect: { tex: "" } } },
      { ...cell, precondition: { expect: { rows: 3.5 } } },
      { ...cell, runs: [{ size_pt: Infinity }] }, { ...cell, runs: [{ bold: "true" }] },
      { ...cell, path: [{ ...step, bad: 0 }] }, { ...cell, path: [{ block: 0 }] },
      { ...cell, col: -1 }, { ...cell, section: 2 ** 32 }, { ...cell, typo: true },
      { intent: "SetTableProps", ...table, path: [step], page_break: null },
      { intent: "SetParagraphShape", section: 0, block: 0, precondition: { revision: 1 } },
      { ...structural[0], count: 0 }, { ...structural[3], heights: [-1] },
      { ...structural[3], heights: [2 ** 31] }, { ...structural[4], page_break: "CELL" },
      { ...structural[5], align: "middle" }, { ...structural[5], line_spacing_pct: 0 },
      { ...structural[7], r0: null }, { ...structural[8], col: 1.5 },
      { intent: "Replace", query: "x", replacement: "y" },
      { intent: "SetCharFmt", section: 0, block: 1, cell: [0], bold: true },
      { intent: "InsertTableAt", ...table, rows: [[{ bold: null }]] },
      { intent: "InsertChartAt", ...table, chart: { type: "other", categories: [], series: [] } },
      { intent: "InsertParagraphAt", section: 0, runs: [], para: null },
      JSON.parse('{"intent":"DeleteBlock","index":0,"section":0,"__proto__":{}}'),
    ];
    const reasons: string[] = [];
    expect(validateResponse([cell, ...bad], { ...policy, onDrop: r => reasons.push(r) })).toEqual([cell]);
    expect(reasons).toHaveLength(bad.length);
    expect(reasons[0]).toContain("SetTableCellRuns.runs[0].bld (unknown)");
    expect(reasons.join(" ")).toContain("Replace.all (missing)");
  });
});
