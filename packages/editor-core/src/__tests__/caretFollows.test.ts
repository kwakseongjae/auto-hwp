// #715 — 정렬 · 글자 크기 · 실행취소처럼 밖에서 온 편집 뒤에도 캐럿과 고른 글의 칠이 글과 함께 옮겨 간다.
import { describe, expect, it } from "vitest";
import { runsText } from "../cellCaret";
import { createEditorCore } from "../core";
import type { BlockHit, Intent, RunSpec } from "../types";
import { MockAdapter } from "./mockAdapter";

const CH = 10;
const say = (text: string): RunSpec[] => text.split("\n").flatMap((t, i) => (i > 0 ? [{ text: "\n" }, { text: t }] : [{ text: t }]));
const OUTSIDE = { intent: "SetParagraphShape", section: 0, block: 1, align: "center" } as Intent;
type Spot = [number, number, number];
/** 줄 선 일이 다 끝나게 */
const settle = async () => {
  for (let i = 0; i < 50; i += 1) await Promise.resolve();
};

/** 글자 폭 10 · 줄 높이 20. `x` 는 글이 시작하는 자리(정렬이 바꾼다). */
async function openCell(text: string) {
  const doc = { runs: say(text) as RunSpec[] | null, x: 100, held: undefined as number | undefined };
  const lines = () => runsText(doc.runs!).split("\n");
  const rect = (para: number, offset: number) => ({ page: 0, x: doc.x + offset * CH, top: 40 + para * 20, height: 14 });
  const adapter = new MockAdapter({
    runs: () => {
      if (!doc.runs) throw new Error("no such cell");
      return doc.runs;
    },
    cellCaret: (_s, _b, _r, _c, para, offset) => (doc.runs && offset <= (lines()[para]?.length ?? -1) ? rect(para, offset) : null),
    cellText: (_page, x, y) => {
      const para = Math.min(Math.max(0, Math.floor((y - 40) / 20)), lines().length - 1);
      const para_len = doc.held ?? lines()[para].length;
      const offset = Math.min(Math.max(0, Math.round((x - doc.x) / CH)), para_len);
      return { section: 0, block: 1, row: 0, col: 0, para, offset, para_len, caret: rect(para, offset) };
    },
    blocks: [],
  });
  const core = createEditorCore(adapter);
  await core.session.open(new Uint8Array(), "t.hwpx");
  const seen: { x: number; following: boolean }[] = [];
  core.caret.onChange((s) => s && seen.push({ x: s.rect.x, following: core.caret.following }));
  const at = (para: number, offset: number): Spot => [0, doc.x + offset * CH, 45 + para * 20];
  /** 밖에서 온 편집 하나 — 캐럿이 따라갈 때까지 기다린다. */
  const edit = async (change: () => void) => {
    change();
    await core.session.applyBatch([OUTSIDE]);
    await core.caret.readRange();
  };
  return { core, doc, at, edit, seen };
}

describe("셀", () => {
  it("정렬이 바뀌면 캐럿이 글과 함께 옮겨 가고, 이어 치는 자리는 그대로다", async () => {
    const { core, doc, at, edit, seen } = await openCell("가나다\n라마");
    await core.caret.clickAt(...at(1, 1));
    await edit(() => (doc.x = 160));
    expect(core.caret.get()).toMatchObject({ rect: { x: 170, top: 60 }, offset: 1, ranged: false });
    expect(seen.map((s) => s.following)).toEqual([false, true]);
    expect(core.caret.following).toBe(false);
  });

  it("고른 글의 칠도 줄마다 새 자리로 — 고른 것은 그대로다", async () => {
    const { core, doc, at, edit } = await openCell("가나다\n라마");
    await core.caret.clickAt(...at(0, 1));
    await core.caret.clickAt(...at(1, 2), true);
    const [before, chosen] = [core.caret.get()!.rects, core.caret.selection()];
    expect(chosen).toMatchObject({ ranged: true });
    await edit(() => (doc.x = 160));
    expect(core.caret.selection()).toEqual(chosen);
    expect(core.caret.get()!.rects).toEqual(before.map((r) => ({ ...r, x: r.x + 60 })));
  });

  it("글이 줄었으면 두 끝을 새 길이에 맞춘다", async () => {
    const { core, doc, at, edit } = await openCell("가나다라\n마바사");
    await core.caret.clickAt(...at(0, 1));
    await core.caret.clickAt(...at(1, 3), true);
    await edit(() => (doc.runs = say("가나다라\n마")));
    expect(core.caret.selection()).toMatchObject({ anchor: { para: 0, offset: 1 }, focus: { para: 1, offset: 1 } });
    await edit(() => (doc.runs = say("")));
    expect(core.caret.selection()).toMatchObject({ anchor: { para: 0, offset: 0 }, focus: { para: 0, offset: 0 }, ranged: false });
  });

  it("되돌려 줄었던 글이 다시 실행으로 돌아오면 캐럿도 원래 자리로 간다", async () => {
    const { core, doc, at, edit } = await openCell("하나");
    await core.caret.clickAt(...at(0, 2));
    await edit(() => (doc.runs = say("")));
    expect(core.caret.get()!.offset).toBe(0);
    await edit(() => (doc.runs = say("하나")));
    expect(core.caret.get()!.offset).toBe(2);
    // 사이에 캐럿을 옮겼으면 옮긴 자리가 이긴다
    await edit(() => (doc.runs = say("하")));
    await core.caret.move(-1);
    await edit(() => (doc.runs = say("하나")));
    expect(core.caret.get()!.offset).toBe(0);
  });

  it("호스트가 묶어 둔 줄은 그대로 묶이고, 글이 는 줄은 새 끝까지 갈 수 있다", async () => {
    const { core, doc, at, edit } = await openCell("안내 글");
    doc.held = 0;
    await core.caret.clickAt(...at(0, 0));
    await edit(() => (doc.x = 160));
    expect(core.caret.get()!.paraLen).toBe(0);
    doc.held = undefined;
    await edit(() => (doc.runs = say("더 긴 안내 글")));
    expect(core.caret.get()!.paraLen).toBe(8);
  });

  it("그 셀이 없어졌으면 캐럿도 사라진다", async () => {
    const { core, doc, at, edit } = await openCell("가");
    await core.caret.clickAt(...at(0, 1));
    await edit(() => (doc.runs = null));
    expect(core.caret.get()).toBeNull();
  });

  it("따라가는 사이에 캐럿이 풀렸으면 되살리지 않고, 잇단 편집은 마지막 자리로 한 번만 간다", async () => {
    const { core, doc, at, seen } = await openCell("가나다");
    await core.caret.clickAt(...at(0, 1));
    doc.x = 160;
    await core.session.applyBatch([OUTSIDE]);
    core.caret.clear();
    await settle();
    expect(core.caret.get()).toBeNull();

    await core.caret.clickAt(...at(0, 1));
    seen.length = 0;
    const edits = [200, 240].map((x) => ((doc.x = x), core.session.applyBatch([OUTSIDE])));
    await Promise.all(edits);
    await core.caret.readRange();
    expect(seen).toEqual([{ x: 250, following: true }]);
  });

  it("제가 친 글자 뒤에는 한 번만 알린다", async () => {
    const { core, at, seen } = await openCell("가나다");
    await core.caret.clickAt(...at(0, 1));
    seen.length = 0;
    await core.caret.insertText("라");
    await core.caret.readRange();
    expect(seen).toEqual([{ x: 120, following: false }]);
  });
});

/** 문단 하나 = 한 줄. `x` 는 글이 시작하는 자리다. */
class Page extends MockAdapter {
  x = 100;
  constructor(public texts: string[]) {
    super({ blocks: [], runs: [], pages: 1 });
  }
  override async blocksInRect(): Promise<BlockHit[]> {
    return this.texts.map((text, block) => ({ section: 0, block, kind: "paragraph", x: 100, y: 40 + block * 20, w: 500, h: 20, text, editable: true }));
  }
  override async hitTest(_page: number, _x: number, y: number): Promise<BlockHit | null> {
    return (await this.blocksInRect()).find((h) => y < h.y + h.h) ?? null;
  }
  override async pageSvg(): Promise<string> {
    const glyph = (ch: string, k: number, y: number) => `<text x="${this.x + k * CH}" y="${y + 15}" font-size="${CH}">${ch}</text>`;
    return (await this.blocksInRect()).flatMap((h) => [...(h.text ?? "")].map((ch, k) => glyph(ch, k, h.y))).join("");
  }
  override async blockRuns(_s: number, block: number): Promise<RunSpec[]> {
    return [{ text: this.texts[block] }];
  }
}

describe("본문", () => {
  const spot = (page: Page, block: number, offset: number): Spot => [0, page.x + offset * CH + 1, 45 + block * 20];
  const open = async (...texts: string[]) => {
    const page = new Page(texts);
    const core = createEditorCore(page);
    await core.session.open(new Uint8Array(), "t.hwpx");
    const edit = async (change: () => void) => {
      change();
      await core.session.applyBatch([OUTSIDE]);
      await core.caret.readRange();
    };
    return { page, core, edit };
  };

  it("캐럿이 글과 함께 옮겨 가고, 그 뒤의 화살표도 새 자리에서 센다", async () => {
    const { page, core, edit } = await open("가나다", "라마");
    await core.caret.clickAt(...spot(page, 0, 1));
    const { x } = core.caret.get()!.rect;
    await edit(() => (page.x = 160));
    expect(core.caret.get()).toMatchObject({ rect: { x: x + 60 }, offset: 1 });
    await core.caret.move(1);
    expect(core.caret.get()).toMatchObject({ rect: { x: x + 70 }, offset: 2 });
  });

  it("문단을 건넌 범위도 고른 그대로 새 자리에 칠한다", async () => {
    const { page, core, edit } = await open("가나다", "라마바");
    await core.caret.clickAt(...spot(page, 0, 1));
    await core.caret.clickAt(...spot(page, 1, 2), true);
    const [before, chosen] = [core.caret.get()!.rects, core.caret.selection()];
    expect(chosen).toMatchObject({ ranged: true, anchor: { block: 0, offset: 1 }, focus: { block: 1, offset: 2 } });
    await edit(() => (page.x = 160));
    expect(core.caret.selection()).toEqual(chosen);
    expect(core.caret.get()!.rects).toEqual(before.map((r) => ({ ...r, x: r.x + 60 })));
  });

  it("글이 줄었으면 새 길이에 맞추고, 문단이 없어졌으면 사라진다", async () => {
    const { page, core, edit } = await open("가나다", "라마바");
    await core.caret.clickAt(...spot(page, 1, 3));
    await edit(() => (page.texts = ["가나다", "라"]));
    expect(core.caret.get()).toMatchObject({ offset: 1, paraLen: 1 });
    const gone: boolean[] = [];
    core.caret.onChange((s) => !s && gone.push(core.caret.following));
    await edit(() => (page.texts = ["가나다"]));
    expect(core.caret.get()).toBeNull();
    // 저절로 사라졌다고 알린다 — 듣는 쪽이 문단 표시도 함께 푼다
    expect(gone).toEqual([true]);
  });

  it("되돌려 줄었던 글이 다시 실행으로 돌아오면 캐럿도 원래 자리로 간다", async () => {
    const { page, core, edit } = await open("하나", "라마바");
    await core.caret.clickAt(...spot(page, 0, 2));
    await edit(() => (page.texts = ["하", "라마바"]));
    expect(core.caret.get()!.offset).toBe(1);
    await edit(() => (page.texts = ["하나", "라마바"]));
    expect(core.caret.get()!.offset).toBe(2);
  });

  it("따라가는 사이에 캐럿이 풀렸으면 되살리지 않는다", async () => {
    const { page, core } = await open("가나다", "라마바");
    for (const range of [false, true]) {
      await core.caret.clickAt(...spot(page, 0, 1));
      if (range) await core.caret.clickAt(...spot(page, 1, 2), true);
      await core.session.applyBatch([OUTSIDE]);
      core.caret.clear();
      await settle();
      expect(core.caret.get()).toBeNull();
    }
  });
});
