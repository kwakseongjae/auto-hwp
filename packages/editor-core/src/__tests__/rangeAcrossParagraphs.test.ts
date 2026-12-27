// #703 — 문단을 건너는 글자 고르기. 명령을 실제로 적용하는 작은 문서로 「고른 글 = 지워진 글 = 되돌아온 글」 을 본다.
import { describe, expect, it } from "vitest";
import { runsText, spliceRuns } from "../cellCaret";
import { createEditorCore } from "../core";
import type { EditTarget } from "../editPolicy";
import { coreMessagesKoKR } from "../messages";
import { deleteSelection, readSelection } from "../selectionContent";
import type { BlockHit, CellHit, CellTextHit, Intent, RunSpec } from "../types";
import { MockAdapter } from "./mockAdapter";

const PER_PAGE = 4;
const CH = 10;
type Block = RunSpec[] | "표";
type LiveIntent = Intent & { block: number; index: number; at: number; runs: RunSpec[] };

/** 문단 하나 = 한 줄(높이 20), 글자 폭 10, 한 쪽에 블록 넷. */
class LiveDoc extends MockAdapter {
  history: Block[][] = [];
  constructor(public blocks: Block[], private split: number[] = []) {
    super({ blocks: [], runs: [], pages: 3 });
  }
  texts = () => this.blocks.map((b) => (b === "표" ? b : runsText(b)));
  private band = (i: number): BlockHit => {
    const b = this.blocks[i];
    return { section: 0, block: i, kind: b === "표" ? "table" : "paragraph", x: 100, y: 40 + (i % PER_PAGE) * 20, w: 500, h: 20, text: b === "표" ? "" : runsText(b), editable: b !== "표" };
  };
  override async blocksInRect(page: number): Promise<BlockHit[]> {
    return this.blocks.map((_, i) => i).filter((i) => Math.floor(i / PER_PAGE) === page).map(this.band);
  }
  override async hitTest(page: number, _x: number, y: number): Promise<BlockHit | null> {
    const here = await this.blocksInRect(page);
    return here.find((h) => y < h.y + h.h) ?? here[here.length - 1] ?? null;
  }
  override async pageSvg(page: number): Promise<string> {
    const line = (h: BlockHit) => [...(h.text ?? "")].map((ch, k) => `<text x="${100 + k * CH}" y="${h.y + 15}" font-size="${CH}">${ch}</text>`);
    // 쪽을 걸친 문단은 글리프가 모자란다 — 그 문단에는 글자 자리가 없다.
    return (await this.blocksInRect(page)).flatMap((h) => (this.split.includes(h.block) ? line(h).slice(1) : line(h))).join("");
  }
  override async blockRuns(_s: number, block: number): Promise<RunSpec[]> {
    const b = this.blocks[block];
    if (!b || b === "표") throw new Error("not a paragraph");
    return b;
  }
  async applyIntents(intents: Intent[]) {
    const next = this.blocks.map((b) => b);
    for (const i of intents as LiveIntent[]) {
      const para = (at: number) => {
        const b = next[at];
        if (!b || b === "표") throw new Error(`${i.intent}: block ${at} is not a paragraph`);
        return b;
      };
      if (i.intent === "SetParagraphRuns") (para(i.block), (next[i.block] = i.runs));
      else if (i.intent === "DeleteBlock") (para(i.index), next.splice(i.index, 1));
      else if (i.intent === "MergeParagraph") {
        const joined = [...para(i.block - 1), ...para(i.block)].filter((r) => r.text !== "");
        next.splice(i.block - 1, 2, joined);
      } else throw new Error(i.intent);
    }
    this.applied.push(...intents);
    this.history.push(this.blocks);
    this.blocks = next;
    return { applied: intents.length, pages: 3, changed: true, joined: false };
  }
  override async undo(): Promise<boolean> {
    const prev = this.history.pop();
    if (prev) this.blocks = prev;
    return !!prev;
  }
}

const say = (...texts: string[]): Block[] => texts.map((t) => (t === "표" ? "표" : [{ text: t }]));
/** (블록, 오프셋) 의 화면 자리. */
const at = (block: number, offset: number): [number, number, number] => [Math.floor(block / PER_PAGE), 100 + offset * CH + 1, 45 + (block % PER_PAGE) * 20];

async function open(doc: MockAdapter) {
  const core = createEditorCore(doc);
  await core.session.open(new Uint8Array(), "t.hwpx");
  return core;
}
type Core = Awaited<ReturnType<typeof open>>;

async function drag(core: Core, from: [number, number, number], ...to: [number, number, number][]) {
  expect(await core.caret.beginDragAt(...from)).toBe(true);
  let last;
  for (const p of to) last = await core.caret.dragTo(...p);
  core.caret.endDrag();
  return last;
}
const text = async (core: Core) => (await readSelection(core))?.text ?? null;

describe("본문 — 여러 문단을 끌어 고르기", () => {
  it("모든 두 자리 사이를 어느 쪽으로 끌어도 고른 글만 지워지고 한 번에 되돌아온다", async () => {
    const lines = ["가나다", "", "라마", "바사아", "자차"]; // 다섯째는 다음 쪽
    const all = lines.join("\n");
    const spots = lines.flatMap((l, b) => Array.from({ length: l.length + 1 }, (_, o) => [b, o] as const));
    const global = ([b, o]: readonly [number, number]) => lines.slice(0, b).join("\n").length + (b > 0 ? 1 : 0) + o;
    for (const p of spots) {
      for (const q of spots) {
        const [lo, hi] = [global(p), global(q)].sort((x, y) => x - y);
        if (lo === hi) continue;
        const doc = new LiveDoc(say(...lines));
        const core = await open(doc);
        await drag(core, at(...p), at(...q));
        const label = `${p} → ${q}`;
        expect(core.caret.get(), label).toMatchObject({ ranged: true, offset: q[1] });
        const got = (await core.caret.readRange())!;
        expect(runsText(got), label).toBe(all.slice(lo, hi));
        await expect(deleteSelection(core, coreMessagesKoKR.selection), label).resolves.toEqual({ ok: true });
        expect(doc.texts().join("\n"), label).toBe(all.slice(0, lo) + all.slice(hi));
        const [b, o] = global(p) < global(q) ? p : q;
        expect(core.caret.getTarget(), label).toMatchObject({ block: b });
        expect(core.caret.get(), label).toMatchObject({ ranged: false, offset: o });
        expect(doc.history, label).toHaveLength(1);
        await core.session.undo();
        expect(doc.texts(), label).toEqual(lines);
      }
    }
  });

  it("골라진 줄마다 표시가 서고, 빈 문단과 줄 끝에도 보인다", async () => {
    const core = await open(new LiveDoc(say("가나다", "", "라마")));
    await drag(core, at(0, 1), at(2, 1));
    expect(core.caret.get()!.rects.map((r) => [r.x, r.width, r.top])).toEqual([
      [110, 20, 46.5], // 나다
      [130, 3, 46.5], // 줄 끝
      [100, 6, 60], // 빈 문단
      [100, 10, 86.5], // 라
    ]);
  });

  it("치면 덮어쓰고, 붙여넣은 글과 Enter 도 한 번에 되돌아온다", async () => {
    const run = async (act: (core: Core) => Promise<unknown>) => {
      const doc = new LiveDoc([[{ text: "가나" }, { text: "다", bold: true }], [{ text: "사이" }], [{ text: "라마", italic: true }]]);
      const core = await open(doc);
      await drag(core, at(2, 1), at(0, 1));
      await act(core);
      const out = doc.blocks;
      expect(doc.history).toHaveLength(1);
      const caret = { ...core.caret.getTarget(), offset: core.caret.get()!.offset };
      await core.session.undo();
      expect(doc.texts()).toEqual(["가나다", "사이", "라마"]);
      return { out, caret };
    };
    expect(await run((c) => c.caret.insertText("새"))).toEqual({ out: [[{ text: "가새" }, { text: "마", italic: true }]], caret: { kind: "paragraph", section: 0, block: 0, offset: 2 } });
    expect(await run((c) => c.caret.deleteBack())).toEqual({ out: [[{ text: "가" }, { text: "마", italic: true }]], caret: { kind: "paragraph", section: 0, block: 0, offset: 1 } });
    expect(await run((c) => c.caret.pasteText("붙인글"))).toMatchObject({ out: [[{ text: "가붙인글" }, { text: "마", italic: true }]] });
    expect(await run((c) => c.caret.splitParagraph())).toEqual({ out: [[{ text: "가" }], [{ text: "마", italic: true }]], caret: { kind: "paragraph", section: 0, block: 1, offset: 0 } });
  });

  it("굵게는 고른 부분에만 걸리고 고른 것이 남아, 다시 누르면 풀린다", async () => {
    const doc = new LiveDoc(say("가나", "", "다라"));
    const core = await open(doc);
    await drag(core, at(0, 1), at(2, 1));
    expect(await core.caret.toggleStyle("bold")).toBe(true);
    expect(doc.blocks).toEqual([[{ text: "가" }, { text: "나", bold: true }], [{ text: "" }], [{ text: "다", bold: true }, { text: "라" }]]);
    expect(doc.history).toHaveLength(1);
    expect(await text(core)).toBe("나\n\n다");
    await core.caret.toggleStyle("bold");
    expect(doc.blocks[2]).toEqual([{ text: "다", bold: false }, { text: "라" }]);
  });

  it("표를 만나면 그 앞에서 멈추고, 고칠 수 없는 문단도 건너지 않는다", async () => {
    const doc = new LiveDoc(say("가나", "다라", "표", "마바"));
    const core = await open(doc);
    await drag(core, at(0, 1), at(3, 1));
    expect(await text(core)).toBe("나\n다라");
    await drag(core, at(3, 1), at(0, 0));
    expect(await text(core)).toBe("마");
    core.setEditPolicy({ editable: (t) => !(t.kind === "paragraph" && t.block === 1) });
    await drag(core, at(0, 1), at(1, 1));
    expect(await text(core)).toBe("나");
  });

  it("쪽을 걸친 문단은 끝이 되지 않지만 지나갈 수 있고, 함께 지워진다", async () => {
    const doc = new LiveDoc(say("가나", "다라", "마바"), [1]);
    const core = await open(doc);
    await drag(core, at(0, 1), at(1, 1));
    expect(await text(core)).toBe("나");
    await drag(core, at(0, 1), at(2, 1));
    expect(await text(core)).toBe("나\n다라\n마");
    expect(core.caret.get()!.rects).toContainEqual({ page: 0, x: 100, top: 60, width: 500, height: 20 }); // 띠로 표시
    await core.caret.deleteBack();
    expect(doc.texts()).toEqual(["가바"]);
  });

  it("앞 쪽에 빈 띠 조각을 남기고 다음 쪽으로 밀린 문단에도 커서가 남는다", async () => {
    // 넷째 블록이 1쪽 끝에 걸려 글은 2쪽에 있다 — 1쪽의 띠는 비어 있고 얇다.
    const doc = new LiveDoc(say("가", "나", "다", "라", "마", "바"));
    const { blocksInRect } = doc;
    doc.blocksInRect = async (page) => {
      const own = await blocksInRect.call(doc, page);
      return page === 0 ? [...own, { ...own[0], block: 4, y: 120, h: 9 }] : own;
    };
    const core = await open(doc);
    await core.caret.clickAt(...at(4, 1));
    expect(await core.caret.insertText("새")).toBe(true);
    expect(core.caret.get()).toMatchObject({ offset: 2, rect: { page: 1 } });
    await drag(core, at(3, 0), at(5, 1));
    expect(await text(core)).toBe("라\n마새\n바");
    expect(core.caret.get()!.rects.map((r) => r.page)).toEqual([0, 0, 1, 1, 1]);
  });

  it("Shift+방향키로 문단을 넘고 되돌아오며, 방향키는 가까운 끝으로 접는다", async () => {
    const core = await open(new LiveDoc(say("가나", "다라마", "바")));
    await core.caret.clickAt(...at(0, 1));
    for (let i = 0; i < 3; i++) await core.caret.extend(1);
    expect(await text(core)).toBe("나\n다");
    for (let i = 0; i < 3; i++) await core.caret.extend(-1);
    expect(core.caret.get()).toMatchObject({ ranged: false, offset: 1 });
    await core.caret.extendLine(1);
    expect(await text(core)).toBe("나\n다");
    await core.caret.extendLine(1);
    expect(await text(core)).toBe("나\n다라마\n바");
    await core.caret.move(1);
    expect(core.caret.getTarget()).toMatchObject({ block: 2 });
    for (let i = 0; i < 2; i++) await core.caret.extendLine(-1);
    await core.caret.move(-1);
    expect(core.caret.getTarget()).toMatchObject({ block: 0 });
  });

  it("두 끝의 오프셋이 같아도 고른 글이 있다", async () => {
    const doc = new LiveDoc(say("가나", "다라"));
    const core = await open(doc);
    await core.caret.clickAt(...at(0, 1));
    await core.caret.clickAt(...at(1, 1), true); // Shift+클릭
    expect(core.caret.get()).toMatchObject({ offset: 1, selAnchor: 1, ranged: true });
    expect(await core.caret.deleteRange()).toBe(true);
    expect(doc.texts()).toEqual(["가라"]);
  });

  it("⌘A 는 본문 전체를 고르고, 막히면 갈 수 있는 데까지 고른 뒤 일부라고 알린다", async () => {
    const doc = new LiveDoc(say("가나", "", "다라", "마", "바사"));
    const core = await open(doc);
    expect(await core.caret.selectAll()).toBeNull(); // 커서가 없다
    await core.caret.clickAt(...at(2, 1));
    expect(await core.caret.selectAll()).toBe("all");
    expect(await text(core)).toBe("가나\n\n다라\n마\n바사");
    await core.caret.insertText("새");
    expect(doc.texts()).toEqual(["새"]);
    await core.session.undo();

    const cut = await open(new LiveDoc(say("가", "표", "나", "다", "표", "라")));
    await cut.caret.clickAt(...at(3, 0));
    expect(await cut.caret.selectAll()).toBe("part");
    expect(await text(cut)).toBe("나\n다");
  });

  it("엔진이 거절하면 아무것도 바뀌지 않고 고른 것도 남는다", async () => {
    const doc = new LiveDoc(say("가나", "다라"));
    const core = await open(doc);
    await drag(core, at(0, 1), at(1, 1));
    doc.applyIntents = async () => { throw new Error("거절"); };
    await expect(deleteSelection(core, coreMessagesKoKR.selection)).resolves.toMatchObject({ ok: false, code: "refused" });
    expect(await text(core)).toBe("나\n다");
  });
});

/** 1×2 표. 첫 셀은 글 세 줄, 둘째 셀은 한 줄. 줄 높이 20, 글자 폭 10. */
class LiveTable extends MockAdapter {
  cells: RunSpec[][] = [[{ text: "가나" }, { text: "\n" }, { text: "\n" }, { text: "다라", bold: true }], [{ text: "옆" }]];
  constructor() {
    super({ runs: [], cellText: null, cellCaret: null, cell: null, pages: 1 });
  }
  private col = (x: number) => (x < 250 ? 0 : 1);
  private lines = (col: number) => runsText(this.cells[col]).split("\n");
  private rect = (col: number, para: number, offset: number) => ({ page: 0, x: 100 + col * 200 + offset * CH, top: 40 + para * 20, height: 14 });
  override async hitTestCellText(_p: number, x: number, y: number): Promise<CellTextHit | null> {
    if (y < 40 || y > 140) return null;
    const col = this.col(x);
    const lines = this.lines(col);
    const para = Math.min(lines.length - 1, Math.floor((y - 40) / 20));
    const offset = Math.max(0, Math.min(lines[para].length, Math.round((x - 100 - col * 200) / CH)));
    return { section: 0, block: 0, row: 0, col, para, offset, para_len: lines[para].length, caret: this.rect(col, para, offset) };
  }
  override async caretRectCell(_s: number, _b: number, _r: number, col: number, para: number, offset: number) {
    return this.rect(col, para, offset);
  }
  override async blockRuns(_s: number, _b: number, _r?: number, col = 0): Promise<RunSpec[]> {
    return this.cells[col];
  }
  override async tableCellAt(page: number, x: number, y: number): Promise<CellHit | null> {
    if (y < 40 || y > 140) return null;
    const col = this.col(x);
    return { section: 0, block: 0, row: 0, col, rows: 1, cols: 2, text: "", x: 100 + col * 200, y: 40, w: 200, h: 100, page } as unknown as CellHit;
  }
  override async applyIntent(i: Intent) {
    this.cells = this.cells.map((c, k) => (k === i.col ? (i.runs as RunSpec[]) : c));
    return super.applyIntent(i);
  }
}
const cellAt = (col: number, para: number, offset: number): [number, number, number] => [0, 101 + col * 200 + offset * CH, 45 + para * 20];

describe("표 셀 — 셀 안의 여러 문단과 셀 경계", () => {
  it("모든 두 자리 사이를 고르고 지우고 덮어쓴다 — 명령은 셀 글 쓰기 하나다", async () => {
    const lines = ["가나", "", "다라"];
    const all = lines.join("\n");
    const spots = lines.flatMap((l, p) => Array.from({ length: l.length + 1 }, (_, o) => [p, o] as const));
    const global = ([p, o]: readonly [number, number]) => lines.slice(0, p).join("\n").length + (p > 0 ? 1 : 0) + o;
    for (const p of spots) {
      for (const q of spots) {
        const [lo, hi] = [global(p), global(q)].sort((x, y) => x - y);
        if (lo === hi) continue;
        for (const insert of ["", "새"]) {
          const doc = new LiveTable();
          const core = await open(doc);
          await drag(core, cellAt(0, ...p), cellAt(0, ...q));
          expect(runsText((await core.caret.readRange())!)).toBe(all.slice(lo, hi));
          await (insert ? core.caret.insertText(insert) : core.caret.deleteRange());
          expect(doc.cells[0]).toEqual(spliceRuns(new LiveTable().cells[0], hi, hi - lo, insert));
          expect(doc.applied.map((i) => i.intent)).toEqual(["SetTableCellRuns"]);
        }
      }
    }
  });

  it("줄 끝과 빈 줄에도 표시가 서고, Shift+방향키가 문단을 넘는다", async () => {
    const core = await open(new LiveTable());
    await core.caret.clickAt(...cellAt(0, 0, 1));
    await core.caret.extendLine(1);
    expect(await text(core)).toBe("나\n"); // 빈 줄의 앞
    await core.caret.extend(1);
    await core.caret.extend(1);
    expect(await text(core)).toBe("나\n\n다");
    expect(core.caret.get()!.rects.map((r) => [r.x, r.top])).toEqual([[110, 40], [120, 40], [100, 60], [100, 80]]);
    await core.caret.extendLine(1);
    expect(await text(core)).toBe("나\n\n다라"); // 더 아랫줄이 없으면 셀 글의 끝까지
    await core.caret.move(-1);
    expect(core.caret.getTarget()).toMatchObject({ para: 0 });
    expect(core.caret.get()).toMatchObject({ offset: 1, ranged: false });
  });

  it("⌘A 는 셀의 글 전체를 고른다", async () => {
    const doc = new LiveTable();
    const core = await open(doc);
    await core.caret.clickAt(...cellAt(0, 0, 1));
    expect(await core.caret.selectAll()).toBe("all");
    expect(await text(core)).toBe("가나\n\n다라");
    await core.caret.deleteRange();
    expect(doc.cells).toEqual([[{ text: "" }], [{ text: "옆" }]]);
  });

  // 호스트가 안내 글만 든 셀의 캐럿을 맨 앞에 묶어 둔다: 클릭에 길이 0 을 돌려준다.
  it("호스트가 묶어 둔 캐럿에서는 범위도 그 길이를 넘지 않아, 친 글이 안내 글 사이에 섞이지 않는다", async () => {
    class Held extends LiveTable {
      override async hitTestCellText(p: number, x: number, y: number) {
        const hit = await super.hitTestCellText(p, x, y);
        return hit && { ...hit, para: 0, offset: 0, para_len: 0, caret: { page: 0, x: 100, top: 40, height: 14 } };
      }
    }
    const held = (core: Core) => expect(core.caret.selection()).toMatchObject({ focus: { para: 0, offset: 0 }, ranged: false });
    for (const go of [
      (c: Core) => c.caret.extend(1),
      (c: Core) => c.caret.extendLine(1),
      (c: Core) => c.caret.extendLine(-1),
      (c: Core) => c.caret.selectAll(),
      (c: Core) => c.caret.moveToLineEnd("end"),
      (c: Core) => c.caret.clickAt(...cellAt(0, 2, 2), true),
      (c: Core) => drag(c, cellAt(0, 0, 0), cellAt(0, 2, 2)),
    ]) {
      const doc = new Held();
      const core = await open(doc);
      await core.caret.clickAt(...cellAt(0, 0, 1));
      for (let i = 0; i < 3; i++) await go(core);
      held(core);
      await core.caret.insertText("1");
      await core.caret.insertText("2");
      expect(runsText(doc.cells[0])).toBe("12가나\n\n다라");
      // 친 뒤에는 묶이지 않는다.
      await core.caret.extend(-1);
      expect(await text(core)).toBe("2");
    }
  });

  it("편집 정책이 막은 줄은 건너지 않는다 — 셀 안의 인쇄된 제목이 함께 지워지지 않게", async () => {
    const lines = ["제목1", "답1", "답2", "제목2", "답3"];
    const locked = (t: string) => t.startsWith("제목");
    const make = async () => {
      const doc = new LiveTable();
      doc.cells[0] = [{ text: lines.join("\n") }];
      const editable = (t: EditTarget) => t.kind !== "cell" || t.para === undefined || !locked(runsText(doc.cells[t.col]).split("\n")[t.para]);
      const core = createEditorCore(doc, { session: { editPolicy: { editable } } });
      await core.session.open(new Uint8Array(), "t.hwpx");
      return { doc, core };
    };
    for (const [from, want] of [[1, "답1\n답2"], [2, "답1\n답2"], [4, "답3"]] as const) {
      for (const go of [
        (c: Core) => c.caret.selectAll(),
        async (c: Core) => {
          await c.caret.clickAt(...cellAt(0, from === 4 ? 4 : 1, 0));
          for (let i = 0; i < 30; i++) await c.caret.extend(1);
          return "part";
        },
        async (c: Core) => {
          const [a, b] = from === 4 ? [cellAt(0, 4, 2), cellAt(0, 0, 0)] : [cellAt(0, 1, 0), cellAt(0, 4, 2)];
          await drag(c, a, b);
          return "part";
        },
        async (c: Core) => {
          const [a, b] = from === 4 ? [cellAt(0, 4, 2), cellAt(0, 0, 0)] : [cellAt(0, 1, 0), cellAt(0, 4, 2)];
          await c.caret.clickAt(...a);
          await c.caret.clickAt(...b, true);
          return "part";
        },
      ]) {
        const { doc, core } = await make();
        await core.caret.clickAt(...cellAt(0, from, 1));
        expect(await go(core)).toBe("part");
        expect(await text(core)).toBe(want);
        await core.caret.insertText("X");
        const left = runsText(doc.cells[0]).split("\n");
        expect(left.filter(locked)).toEqual(["제목1", "제목2"]);
        expect(left).toContain("X");
      }
    }
  });

  it("고른 범위의 주소를 바로 준다 — 시작한 끝과 캐럿이 선 끝", async () => {
    const core = await open(new LiveTable());
    expect(core.caret.selection()).toBeNull();
    await core.caret.clickAt(...cellAt(0, 0, 1));
    const cell = { kind: "cell", section: 0, block: 0, row: 0, col: 0 };
    expect(core.caret.selection()).toEqual({ ...cell, anchor: { para: 0, offset: 1 }, focus: { para: 0, offset: 1 }, ranged: false });
    await drag(core, cellAt(0, 2, 1), cellAt(0, 0, 1));
    expect(core.caret.selection()).toEqual({ ...cell, anchor: { para: 2, offset: 1 }, focus: { para: 0, offset: 1 }, ranged: true });

    const body = await open(new LiveDoc(say("가나", "다라")));
    await drag(body, at(0, 1), at(1, 2));
    expect(body.caret.selection()).toEqual({ kind: "body", section: 0, anchor: { block: 0, offset: 1 }, focus: { block: 1, offset: 2 }, ranged: true });
  });

  it("이웃 셀로 나가면 셀 고르기로 넘기고, 돌아오면 누른 자리부터 글자를 고른다", async () => {
    const doc = new LiveTable();
    const core = await open(doc);
    const [from, over] = [cellAt(0, 0, 1), cellAt(1, 0, 1)];
    expect(await core.caret.beginDragAt(...from)).toBe(true);
    expect(await core.caret.dragTo(...cellAt(0, 2, 1))).toBe(true);
    expect(await core.caret.dragTo(...over)).toBe("cells");
    expect(core.caret.get()).toBeNull();
    const point = ([page, x, y]: [number, number, number]) => ({ page, x, y });
    await core.selection.extendCellsFrom(point(from), point(over));
    expect(core.selection.getAnchors()).toMatchObject([{ kind: "range", rows: [0, 0], cols: [0, 1] }]);
    expect(await core.caret.dragTo(0, 350, 300)).toBe("cells"); // 셀 밖의 빈 곳 — 셀 고르기를 이어 간다
    expect(await core.caret.dragTo(...cellAt(0, 2, 1))).toBe(true);
    await core.selection.extendCellsFrom(point(from), point(from));
    expect(core.selection.getAnchors()).toMatchObject([{ kind: "cell", cols: [0, 0] }]);
    expect(await text(core)).toBe("나\n\n다");
  });
});
