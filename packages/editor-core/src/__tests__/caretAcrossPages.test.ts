// 쪽 끝을 넘는 글쓰기의 캐럿. 캐럿을 잃으면 그 뒤에 친 글이 갈 곳을 잃으므로, 어디서 넘어가든 캐럿이 남아야 한다.
//  · 「빈 줄 감추기」 가 켜진 구역 — 쪽 끝에 안 들어가는 빈 문단은 쪽마다 둘까지 높이 0 으로 그 쪽에 남는다.
//  · 이어 치거나 붙여 넣은 글이 길어져 한 문단이 여러 쪽에 나뉜다.
import { describe, expect, it } from "vitest";
import { runsText } from "../cellCaret";
import { createEditorCore } from "../core";
import type { BlockHit, Intent, RunSpec } from "../types";
import { MockAdapter } from "./mockAdapter";

const [LINES, WRAP] = [3, 5]; // 한 쪽에 세 줄, 한 줄에 다섯 글자
const [TOP, LINE, SIZE] = [40, 20, 12];
const FOOT = TOP + LINES * LINE;
type Step = Intent & { block: number; at: number; runs: RunSpec[] };
type Placed = { page: number; hit: BlockHit; rows: { y: number; text: string }[] };

/** 글을 줄과 쪽으로 나눠 놓는 작은 문서. 찬 쪽에 온 문단은 앞 쪽에 띠 조각을 남긴 채 다음 쪽으로 간다. */
class PagedDoc extends MockAdapter {
  history: string[][] = [];
  constructor(public texts: string[], private hides: boolean) {
    super({ blocks: [], runs: [], pages: 9 });
  }
  private place(): Placed[] {
    let [page, line, hidden] = [0, 0, 0];
    return this.texts.flatMap((text, block) => {
      const at = (y: number, h: number, rows: Placed["rows"] = []): Placed => ({ page, hit: { section: 0, block, kind: "paragraph", x: 100, y, w: 500, h, text, editable: true }, rows });
      if (this.hides && line === LINES && text === "" && hidden < 2) return (hidden++, [at(FOOT, 0)]);
      const out: Placed[] = [];
      const lines = text === "" ? [""] : text.match(new RegExp(`.{1,${WRAP}}`, "gu"))!;
      while (lines.length > 0) {
        const rows = lines.splice(0, LINES - line).map((t, k) => ({ y: TOP + (line + k) * LINE, text: t }));
        out.push(rows.length > 0 ? at(rows[0].y, rows.length * LINE, rows) : at(FOOT, 6));
        line += rows.length;
        if (lines.length > 0) [page, line, hidden] = [page + 1, 0, 0];
      }
      return out;
    });
  }
  override async blocksInRect(page: number): Promise<BlockHit[]> {
    return this.place().filter((b) => b.page === page).map((b) => b.hit);
  }
  override async hitTest(page: number, _x: number, y: number): Promise<BlockHit | null> {
    return (await this.blocksInRect(page)).find((h) => y >= h.y && y < h.y + h.h) ?? null;
  }
  override async pageSvg(page: number): Promise<string> {
    const rows = this.place().filter((b) => b.page === page).flatMap((b) => b.rows);
    return rows.flatMap((r) => [...r.text].map((ch, k) => (ch === " " ? "" : `<text x="${100 + k * SIZE}" y="${r.y + 15}" font-size="${SIZE}">${ch}</text>`))).join("");
  }
  override async blockRuns(_s: number, block: number): Promise<RunSpec[]> {
    return [{ text: this.texts[block] }];
  }
  async applyIntents(intents: Intent[]) {
    this.history.push([...this.texts]);
    for (const i of intents as Step[]) {
      const text = this.texts[i.block];
      if (i.intent === "SetParagraphRuns") this.texts[i.block] = runsText(i.runs);
      else if (i.intent === "SplitParagraph") this.texts.splice(i.block, 1, text.slice(0, i.at), text.slice(i.at));
      else if (i.intent === "MergeParagraph") this.texts.splice(i.block - 1, 2, this.texts[i.block - 1] + text);
      else throw new Error(i.intent);
    }
    return { applied: intents.length, pages: 9, changed: true, joined: false };
  }
  override async undo(): Promise<boolean> {
    const prev = this.history.pop();
    if (prev) this.texts = prev;
    return !!prev;
  }
}

async function open(texts: string[], hides = true) {
  const doc = new PagedDoc(texts, hides);
  const core = createEditorCore(doc);
  await core.session.open(new Uint8Array([1]));
  return { doc, core, caret: core.caret, body: core.bodyCaret, rect: () => core.bodyCaret.get()?.rect };
}
/** 글자 `n` 번째(0부터) 앞에 선 캐럿의 자리 — 쪽의 첫 줄부터 이어진 문단일 때. */
const spot = (n: number, fromLine = 0) => {
  const line = Math.floor(n / WRAP) + fromLine;
  return { page: Math.floor(line / LINES), x: 100 + (n % WRAP) * SIZE, top: TOP + (line % LINES) * LINE + 15 - SIZE * 0.85 };
};
const near = (r: { page: number; x: number; top: number } | undefined, want: { page: number; x: number; top: number }) => {
  expect(r?.page).toBe(want.page);
  expect(r!.x).toBeCloseTo(want.x, 6);
  expect(r!.top).toBeCloseTo(want.top, 6);
};

describe("쪽 끝에 감춰진 빈 문단의 캐럿", () => {
  it("쪽의 마지막 줄에서 Enter 를 눌러도 캐럿이 남고, 친 글이 다음 쪽 첫 줄로 간다", async () => {
    const { doc, caret, rect } = await open(["가", "나", "다", "라"]);
    expect(await caret.focusParagraph({ section: 0, block: 2 }, "end")).toBe(true);
    await caret.splitParagraph();
    expect(rect()).toMatchObject({ page: 0, x: 100, height: SIZE }); // 높이는 바로 위 글자의 크기
    expect(rect()!.top).toBeCloseTo(FOOT, 6);
    expect(await caret.insertText("새")).toBe(true);
    expect(doc.texts).toEqual(["가", "나", "다", "새", "라"]);
    expect(rect()).toMatchObject({ page: 1, x: 100 + SIZE });
  });

  it.each([[true, [0, 0, 1, 1]], [false, [1, 1, 1, 2]]])("Enter 를 이어 눌러도 문단마다 캐럿이 선다 (빈 줄 감추기 %s)", async (hides, want) => {
    const { doc, caret, rect } = await open(["가", "나", "다", "라"], hides);
    await caret.focusParagraph({ section: 0, block: 2 }, "end");
    const pages: (number | undefined)[] = [];
    for (let n = 0; n < 4; n++) {
      expect(await caret.splitParagraph()).toBe(true);
      pages.push(rect()?.page);
    }
    expect(pages).toEqual(want);
    expect(doc.texts).toEqual(["가", "나", "다", "", "", "", "", "라"]);
  });

  it("주소로도 설 수 있고, 다음 쪽으로 밀린 빈 문단은 앞 쪽의 띠 조각이 아니라 제 줄에 선다", async () => {
    const { doc, caret, rect } = await open(["가", "나", "다", "", "", "", "라"]);
    expect(await caret.focusParagraph({ section: 0, block: 4 })).toBe(true);
    expect(rect()).toMatchObject({ page: 0, height: SIZE });
    expect(await caret.focusParagraph({ section: 0, block: 5 })).toBe(true);
    expect(rect()).toMatchObject({ page: 1, top: TOP, height: LINE });
    await caret.focusParagraph({ section: 0, block: 3 });
    expect(await caret.insertText("새")).toBe(true);
    expect(doc.texts[3]).toBe("새");
  });

  it("감춰진 문단에서 Backspace 는 앞 문단의 끝으로 돌아간다", async () => {
    const { doc, body, caret } = await open(["가", "나", "다", "라"]);
    await caret.focusParagraph({ section: 0, block: 2 }, "end");
    await caret.splitParagraph();
    expect(await caret.deleteBack()).toBe(true);
    expect(doc.texts).toEqual(["가", "나", "다", "라"]);
    expect(body.get()!.anchor).toMatchObject({ block: 2, offset: 1 });
  });

  it("쪽에 글자가 하나도 없으면 10pt 줄로 선다", async () => {
    const { caret, rect } = await open(["", "", "", ""]);
    expect(await caret.focusParagraph({ section: 0, block: 3 })).toBe(true);
    expect(rect()!.height).toBeCloseTo(40 / 3, 6);
  });
});

describe("여러 쪽에 나뉜 문단의 캐럿", () => {
  const LONG = [..."가나다라마바사아자차카타파하거너더러머버서어저처커터퍼허고노도로모보소오조초코토포호구누두루무부"].join("");

  it.each([true, false])("이어 치다가 문단이 다음 쪽으로 나뉘어도 친 글이 모두 들어간다 (빈 줄 감추기 %s)", async (hides) => {
    const { doc, core, caret, body, rect } = await open(["앞", "", "뒤"], hides);
    await caret.focusParagraph({ section: 0, block: 1 });
    for (let n = 0; n < 34; n++) {
      expect(await caret.insertText(LONG[n]), `${n + 1}번째 글자`).toBe(true);
      expect(body.get()!.anchor).toMatchObject({ block: 1, offset: n + 1 });
    }
    expect(doc.texts).toEqual(["앞", LONG.slice(0, 34), "뒤"]);
    near(rect(), spot(34, 1)); // 앞 문단이 한 줄을 쓴다
    expect(rect()!.page).toBe(2);
    while (core.session.canUndo()) await core.session.undo();
    expect(doc.texts).toEqual(["앞", "", "뒤"]);
  });

  it("긴 글을 붙여 세 쪽을 넘긴 뒤에도 이어 쳐진다", async () => {
    const { doc, caret, rect } = await open(["앞", "", "뒤"]);
    await caret.focusParagraph({ section: 0, block: 1 });
    expect(await caret.pasteText(LONG)).toBe(true);
    near(rect(), { ...spot(LONG.length - 1, 1), x: spot(LONG.length - 1, 1).x + SIZE });
    expect(rect()!.page).toBeGreaterThan(2);
    expect(await caret.insertText("끝")).toBe(true);
    expect(doc.texts[1]).toBe(LONG + "끝");
  });

  it("문단 가운데에 치면 쪽 경계의 글자도 제자리에 선다", async () => {
    const { doc, caret, body, rect } = await open([LONG]);
    for (const n of [14, 15, 16, 29, 30]) {
      expect(await caret.focusParagraph({ section: 0, block: 0 }, n)).toBe(true);
      near(rect(), spot(n));
    }
    await caret.focusParagraph({ section: 0, block: 0 }, 15);
    expect(await caret.insertText("새")).toBe(true);
    expect(doc.texts[0]).toBe(LONG.slice(0, 15) + "새" + LONG.slice(15));
    expect(body.get()!.anchor.offset).toBe(16);
    near(rect(), spot(16));
  });

  it("나뉜 문단의 어느 쪽을 눌러도 그 글자에 서고, ↓ 는 다음 쪽 첫 줄로 간다", async () => {
    const { caret, body, rect } = await open([LONG]);
    await caret.clickAt(1, spot(17).x + 1, TOP + 5);
    expect(body.get()!.anchor).toMatchObject({ block: 0, offset: 17 });
    near(rect(), spot(17));
    await caret.clickAt(0, spot(12).x + 1, TOP + 2 * LINE + 5);
    expect(body.get()!.anchor.offset).toBe(12);
    await body.moveLine(1);
    near(rect(), spot(17));
  });

  it("쪽을 건너 고른 범위는 쪽마다 칠해지고, 치면 그 범위가 바뀐다", async () => {
    const { doc, caret, body } = await open([LONG]);
    await caret.focusParagraph({ section: 0, block: 0 }, 13);
    await body.extend(4);
    expect(body.get()!.rects.map((r) => [r.page, Math.round(r.width / SIZE)])).toEqual([[0, 2], [1, 2]]);
    expect(await caret.insertText("새")).toBe(true);
    expect(doc.texts[0]).toBe(LONG.slice(0, 13) + "새" + LONG.slice(17));
  });

  it("끌기는 쪽을 넘어 이어지고, 다음 문단까지 고른다", async () => {
    const { body } = await open([LONG, "뒤문단"]);
    expect(await body.beginDragAt(0, spot(3).x + 1, TOP + 5)).toBe(true);
    await body.dragTo(1, spot(17).x + 1, TOP + 5);
    expect(body.get()!.anchor).toMatchObject({ block: 0, selAnchor: 3, offset: 17 });
    const at = Math.ceil(LONG.length / WRAP);
    await body.dragTo(Math.floor(at / LINES), 100 + 2 * SIZE + 1, TOP + (at % LINES) * LINE + 5);
    body.endDrag();
    expect(body.get()!.anchor).toMatchObject({ block: 1, selBlock: 0, selAnchor: 3, offset: 2 });
  });
});
