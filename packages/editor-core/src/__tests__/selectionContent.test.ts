import { describe, expect, it } from "vitest";
import { createEditorCore } from "../core";
import { coreMessagesKoKR } from "../messages";
import { deleteSelection, readSelection } from "../selectionContent";
import type { Anchor, CellTextHit, Intent, RunSpec, Selection, TableGrid } from "../types";
import { MockAdapter } from "./mockAdapter";

const why = coreMessagesKoKR.selection;

/** 선택 표시 하나 — 화면 자리는 읽기 · 지우기에 쓰이지 않는다. */
function mark(anchor: Partial<Anchor> & Pick<Anchor, "kind" | "block">, kind: Selection["mark"]["kind"] = "paragraph"): Selection {
  return {
    mark: { page: 0, box: { x: 0, y: 0, w: 1, h: 1 }, label: "", kind },
    anchor: { section: 0, label: "", page: 0, ...anchor },
  };
}

const TEXT: Record<string, RunSpec[]> = {
  "0": [{ text: "첫 " }, { text: "문단", bold: true, color: "#FF0000" }],
  "1": [{ text: "둘째" }],
  "4:0,0": [{ text: "A", font: "x';}</style><script>" }],
  "4:0,2": [{ text: "C" }],
  "4:1,0": [{ text: "여러" }, { text: "\n" }, { text: "문단" }],
  "4:1,1": [{ text: "탭\t포함" }],
};
const GRID: TableGrid = {
  section: 0,
  block: 4,
  rows: 2,
  cols: 3,
  cells: [
    { row: 0, col: 0, text: "A", col_span: 2 }, // (0,1) 은 병합으로 덮여 cells 에 없다
    { row: 0, col: 2, text: "C" },
    { row: 1, col: 0, text: "여러\n문단" },
    { row: 1, col: 1, text: "탭\t포함" },
    { row: 1, col: 2, text: "" },
  ],
};

async function open(marks: Selection[], fail?: string) {
  const adapter = new MockAdapter({
    runs: (_s, block, row, col) => TEXT[row == null ? `${block}` : `${block}:${row},${col}`] ?? [],
    runsPath: [{ text: "안쪽" }],
    grid: GRID,
  });
  const batches: Intent[][] = [];
  const core = createEditorCore(adapter);
  await core.session.open(new Uint8Array(), "t.hwpx");
  core.session.applyBatch = async (intents) => {
    if (fail) throw new Error(fail);
    batches.push(intents);
    return intents.length;
  };
  core.selection.select(marks);
  return { core, batches };
}

describe("고른 글 읽기", () => {
  it("문단 여럿은 줄바꿈으로, 서식은 HTML 과 런으로", async () => {
    const { core } = await open([mark({ kind: "paragraph", block: 0 }), mark({ kind: "paragraph", block: 9 }), mark({ kind: "paragraph", block: 1 })]);
    const got = await readSelection(core);
    expect(got?.text).toBe("첫 문단\n둘째"); // 빈 문단은 빈 줄을 만들지 않는다
    expect(got?.html).toBe('<p>첫 <span style="font-weight:bold;color:#FF0000">문단</span></p><p>둘째</p>');
    expect(got?.parts).toEqual([
      { kind: "text", runs: TEXT["0"] },
      { kind: "text", runs: TEXT["1"] },
    ]);
  });

  it("표는 탭 · 줄바꿈으로 — 덮인 자리는 비고 셀 안의 줄바꿈 · 탭은 공백이 된다", async () => {
    const { core } = await open([mark({ kind: "table", block: 4 }, "table")]);
    const got = await readSelection(core);
    expect(got?.text).toBe("A\t\tC\n여러 문단\t탭 포함\t");
    expect(got?.html).toContain('<tr><td colspan="2">');
    expect(got?.html).toContain("<td>여러<br>문단</td>");
  });

  it("셀 범위는 그 셀만 — 병합은 범위 끝에서 잘린다", async () => {
    const { core } = await open([mark({ kind: "range", block: 4, rows: [0, 1], cols: [0, 0] }, "cell")]);
    const got = await readSelection(core);
    expect(got?.text).toBe("A\n여러 문단");
    expect(got?.parts[0]).toMatchObject({ kind: "cells", rows: 2, cols: 1, cells: [{ row: 0, col: 0, colSpan: 1 }, { row: 1, col: 0 }] });
  });

  it("문서의 글꼴 이름이 HTML 을 깨지 못한다", async () => {
    const { core } = await open([mark({ kind: "cell", block: 4, rows: [0, 0], cols: [0, 0] }, "cell")]);
    const html = (await readSelection(core))!.html;
    expect(html).not.toContain("<script>");
    expect(html).toBe("<span style=\"font-family:'x&lt;/style&gt;&lt;script&gt;'\">A</span>");
  });

  it("중첩 표는 바깥 표의 글을 대신 주지 않는다", async () => {
    const nested = mark({ kind: "table", block: 4, path: [{ block: 4, row: 0, col: 0 }], nestedBlock: 1 }, "table");
    const { core } = await open([nested]);
    await expect(readSelection(core)).resolves.toBeNull();
  });

  it("빈 셀 · 그림 · 아무것도 고르지 않음은 null", async () => {
    for (const marks of [[], [mark({ kind: "cell", block: 4, rows: [1, 1], cols: [2, 2] }, "cell")], [mark({ kind: "paragraph", block: 0 }, "image")]]) {
      const { core } = await open(marks);
      await expect(readSelection(core)).resolves.toBeNull();
    }
  });
});

describe("고른 글 지우기", () => {
  it("문단을 걸쳐 고르면 뒤에서부터 한 묶음으로 지운다", async () => {
    const { core, batches } = await open([mark({ kind: "paragraph", block: 0 }), mark({ kind: "table", block: 4 }, "table"), mark({ kind: "paragraph", block: 1 })]);
    await expect(deleteSelection(core, why)).resolves.toEqual({ ok: true });
    expect(batches).toEqual([[4, 1, 0].map((index) => ({ intent: "DeleteBlock", section: 0, index }))]);
    expect(core.selection.getSelection()).toEqual([]);
  });

  it("셀은 글만 비운다 — 빈 셀은 건드리지 않고, 두 번 고른 셀은 한 번만", async () => {
    const { core, batches } = await open([
      mark({ kind: "range", block: 4, rows: [0, 1], cols: [1, 2] }, "cell"),
      mark({ kind: "cell", block: 4, rows: [0, 0], cols: [2, 2] }, "cell"),
      mark({ kind: "cell", block: 4, rows: [0, 0], cols: [0, 0], path: [{ block: 4, row: 0, col: 0 }, { block: 1, row: 2, col: 3 }] }, "cell"),
    ]);
    await expect(deleteSelection(core, why)).resolves.toEqual({ ok: true });
    expect(batches).toHaveLength(1);
    expect(batches[0].map((i) => [i.intent, i.row, i.col, "path" in i])).toEqual([
      ["SetTableCellRuns", 0, 2, false],
      ["SetTableCellRuns", 1, 1, false],
      ["SetTableCellRuns", 2, 3, true],
    ]);
  });

  it("지울 것이 없거나 거절되면 까닭을 값으로 준다", async () => {
    const empty = await open([mark({ kind: "cell", block: 4, rows: [1, 1], cols: [2, 2] }, "cell")]);
    await expect(deleteSelection(empty.core, why)).resolves.toEqual({ ok: false, code: "empty", reason: why.empty });
    const picture = await open([mark({ kind: "paragraph", block: 0 }, "image")]);
    await expect(deleteSelection(picture.core, why)).resolves.toMatchObject({ ok: false, code: "not-text" });
    const refused = await open([mark({ kind: "paragraph", block: 0 })], "structural paragraph");
    await expect(deleteSelection(refused.core, why)).resolves.toMatchObject({ ok: false, code: "refused", reason: "지우지 못했습니다: structural paragraph" });
    expect(refused.core.selection.getSelection()).toHaveLength(1);
  });

  it("편집 정책이 막으면 어디가 막혔는지 준다", async () => {
    const adapter = new MockAdapter({ runs: TEXT["0"] });
    const core = createEditorCore(adapter);
    await core.session.open(new Uint8Array(), "t.hwpx");
    core.setEditPolicy({ editable: (t) => t.kind !== "block" });
    core.selection.select([mark({ kind: "paragraph", block: 0 })]);
    await expect(deleteSelection(core, why)).resolves.toMatchObject({ ok: false, code: "locked", target: { block: 0, intent: "DeleteBlock" } });
    expect(adapter.applied).toEqual([]);
  });
});

describe("글자 캐럿의 범위", () => {
  // 두 문단짜리 셀 「가나 / 다라마」 의 둘째 문단에 캐럿.
  async function caretInSecondLine() {
    const adapter = new MockAdapter({
      runs: [{ text: "가나" }, { text: "\n" }, { text: "다라", bold: true }, { text: "마" }],
      cellText: (page): CellTextHit => ({ section: 0, block: 4, row: 0, col: 0, para: 1, offset: 0, para_len: 3, caret: { page, x: 0, top: 0, height: 10 } }),
      cellCaret: (_s, _b, _r, _c, _p, offset) => ({ page: 0, x: offset * 10, top: 0, height: 10 }),
    });
    const core = createEditorCore(adapter);
    await core.session.open(new Uint8Array(), "t.hwpx");
    core.selection.select([mark({ kind: "table", block: 4 }, "table")]);
    await core.caret.clickAt(0, 1, 1);
    return { core, adapter };
  }

  it("범위가 표 선택보다 먼저다 — 고른 글자만 읽고 지운다", async () => {
    const { core, adapter } = await caretInSecondLine();
    await core.caret.extend(3);
    expect((await readSelection(core))?.parts).toEqual([{ kind: "text", runs: [{ text: "다라", bold: true }, { text: "마" }] }]);
    await core.caret.extend(-1);
    expect((await readSelection(core))?.text).toBe("다라");
    await expect(deleteSelection(core, why)).resolves.toEqual({ ok: true });
    expect(adapter.applied).toHaveLength(1);
    expect(adapter.applied[0].runs).toEqual([{ text: "가나" }, { text: "\n" }, { text: "마" }]);
  });

  it("커서만 있으면 고른 글이 없다 — 표도, 커서 앞 글자도 지우지 않는다", async () => {
    const { core, adapter } = await caretInSecondLine();
    await expect(readSelection(core)).resolves.toBeNull();
    await expect(deleteSelection(core, why)).resolves.toMatchObject({ ok: false, code: "no-selection" });
    expect(adapter.applied).toEqual([]);
  });
});
