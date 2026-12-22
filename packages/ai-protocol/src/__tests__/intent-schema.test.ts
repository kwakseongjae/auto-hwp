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
  it("freezes the ordered 23 and shares the opt-in set across both prompts and validation", () => {
    expect(DEFAULT_ALLOWED_INTENTS).toEqual([
      "SetTableCell", "SetTableCellRuns", "SetParagraphText", "SetCellRangeShade", "SetCellRangeFmt",
      "ApplyContent", "InsertTableAt", "InsertParagraphAt", "InsertImage", "InsertChartAt", "TableInsertRows",
      "TableAppendRow", "DeleteBlock", "MoveBlock", "MoveImage", "Replace", "SetCharFmt", "SetTableColWidths",
      "SetPageMargins", "SetPageNumber", "RemovePageNumber", "SetHeaderFooter", "RemoveHeaderFooter",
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
      expect(prompt).not.toMatch(/intent_version|precondition|Precondition|Expected/);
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
    for (const part of ["\"path\"?: CellStep[]", "\"border\"?: TableBorderSpec", "\"col_widths\"?: number[]",
      "\"header_row\"?: boolean", "\"treat_as_char\"?: boolean", "\"para_like\"?: BlockRef", "\"margin_left_pt\"?: number"]) {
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

describe("host compatibility", () => {
  it("retains the relevant examples for subsets without suggesting excluded edits", () => {
    for (const build of [buildSystemPrompt, buildAgentSystemPrompt]) {
      const prompt = build({ allowedIntents: ["SetTableCell", "SetParagraphText"] });
      for (const text of ["TABLE GRID", "_빈칸_", "ANCHOR SCOPE", "r0 <= row <= r1",
        "불릿/개요 문단 채우기", "줄간격 스페이서", "NEVER write into it", "6–8pt"]) expect(prompt).toContain(text);
      expect(prompt).not.toMatch(/InsertParagraphAt|TableAppendRow|SetCharFmt|InsertChartAt|InsertTableAt/);
      for (const [name, example, excluded] of [
        ["SetTableCellRuns", "emit one SetTableCellRuns", "SetTableCell address"],
        ["SetCellRangeFmt", "ANCHOR SCOPE", "SetCharFmt"],
        ["SetParagraphRuns", "Emit SetParagraphRuns", "SetParagraphText"],
        ["InsertParagraphAt", "줄간격 스페이서", "SetParagraphText"],
        ["InsertTableAt", "표로 만들기", "차트 만들기"],
        ["InsertChartAt", "차트 만들기", "표로 만들기"],
        ["TableInsertRows", "ADDING ROWS", "TableAppendRow"],
        ["SetCharFmt", "CHAR FORMAT", "SetCellRangeFmt"],
        ["SetPageMargins", "PAGE MARGINS", "SetTableColWidths"],
      ]) {
        const subset = build({ allowedIntents: [name] });
        expect(subset).toContain(example);
        expect(subset).not.toContain(excluded);
      }
    }
  });

  it("leads with quoted intent keys and shows canonical spellings without narrowing legacy strings", () => {
    const p = buildSystemPrompt();
    expect(p.match(/^  \{ "intent": "/gm)).toHaveLength(23);
    expect(p).not.toMatch(/intent_version|precondition|Precondition|Expected/);
    expect(p).toContain('ParaAlign = "left"|"center"|"right"'); // SetHeaderFooter.align (#701) names it
    expect(p.match(/"align"\?: "left"\|"center"\|"right"\|"justify"\|"distribute"/g)).toHaveLength(2);
    expect(p).toContain('"type"?: "solid"|"dash"|"dot"|"double"|"none"');
    expect(p).toContain("omit both to inherit");
    const insert = { intent: "InsertTableAt", ...table, rows: [[{ row_span: 1, col_span: 1 }]], border: { type: "DASHED" } };
    const para = { intent: "InsertParagraphAt", section: 0, runs: [], para: { align: "divide", line_spacing_pct: 1 } };
    expect(validateResponse([insert, para, { ...insert, rows: [[{ row_span: 0 }]] },
      { ...insert, rows: [[{ col_span: 0 }]] }, { ...para, para: { line_spacing_pct: 0 } }])).toEqual([insert, para]);
  });

  it("treats optional undefined like JSON omission, while required and unknown keys stay strict", () => {
    const fmt = { intent: "SetCharFmt", section: 0, block: 0, bold: true, italic: undefined };
    const nested = { ...cell, runs: [{ text: "x", size_pt: undefined }], precondition: undefined };
    expect(validateResponse([fmt, nested, { ...fmt, block: undefined }, { ...fmt, typo: undefined },
      { ...cell, runs: undefined }])).toEqual([fmt, nested]);
    expect(validateResponse([{ ...structural[4], page_break: undefined, repeat_header: undefined }], policy)).toEqual([]);
  });

  it("allows the remaining nine edit commands only through explicit host selection", () => {
    const extra = [
      { intent: "ApplyEditScript", json: "{}" }, { intent: "InsertText", node: 1, offset: 0, text: "x" },
      { intent: "DeleteBack", node: 1, offset: 1 }, { intent: "SetImageSize", ...table, width: 100, height: 100 },
      { intent: "SetRunCharFmt", section: 0, block: 1, start: 0, end: 2, bold: true },
      { intent: "SplitParagraph", section: 0, block: 1, at: 1 }, { intent: "MergeParagraph", section: 0, block: 1 },
      { intent: "SetTableCellShade", ...table, sel: "cell", row: 0, col: 0, shade: null },
      { intent: "DeleteNestedBlock", ...table, path: [step] },
    ];
    const opts = { allowedIntents: extra.map(v => v.intent) };
    expect(validateResponse(extra)).toEqual([]);
    expect(validateResponse(extra, policy)).toEqual([]);
    expect(validateResponse([...extra, cell, { ...extra[1], offset: -1 }], opts)).toEqual(extra);
    for (const name of opts.allowedIntents) expect(buildSystemPrompt(opts)).toContain("# " + name + " —");
  });
});
