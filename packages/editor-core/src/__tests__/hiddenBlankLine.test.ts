// 「빈 줄 감추기」 가 켜진 구역에서 엔진은 쪽 끝에 안 들어가는 빈 문단을 쪽마다 둘까지 높이 0 으로 그 쪽에 남긴다.
// 캐럿은 그 문단에도 서야 한다 — 서지 못하면 Enter 뒤에 친 글이 갈 곳을 잃는다.
import { describe, expect, it } from "vitest";
import { runsText } from "../cellCaret";
import { createEditorCore } from "../core";
import type { BlockHit, Intent, RunSpec } from "../types";
import { MockAdapter } from "./mockAdapter";

const LINES = 3; // 한 쪽에 세 줄
const [TOP, LINE, SIZE] = [40, 20, 12];
const FOOT = TOP + LINES * LINE;
type Step = Intent & { block: number; at: number; runs: RunSpec[] };

/** 문단 하나 = 한 줄. 찬 쪽에 온 빈 문단은 둘까지 감추고, 그다음은 앞 쪽에 띠 조각을 남긴 채 다음 쪽으로 간다. */
class FootDoc extends MockAdapter {
  constructor(public texts: string[]) {
    super({ blocks: [], runs: [], pages: 3 });
  }
  private bands(): { page: number; hit: BlockHit }[] {
    let [page, line, hidden] = [0, 0, 0];
    return this.texts.flatMap((text, block) => {
      const at = (page: number, y: number, h: number) => ({ page, hit: { section: 0, block, kind: "paragraph", x: 100, y, w: 500, h, text, editable: true } as BlockHit });
      const full = line === LINES;
      if (full && text === "" && hidden < 2) return (hidden++, [at(page, FOOT, 0)]);
      const left = full ? [at(page, FOOT, 6)] : [];
      if (full) [page, line, hidden] = [page + 1, 0, 0];
      return [...left, at(page, TOP + line++ * LINE, LINE)];
    });
  }
  override async blocksInRect(page: number): Promise<BlockHit[]> {
    return this.bands().filter((b) => b.page === page).map((b) => b.hit);
  }
  override async pageSvg(page: number): Promise<string> {
    const drawn = (await this.blocksInRect(page)).filter((h) => h.h === LINE);
    return drawn.flatMap((h) => [...h.text!].map((ch, k) => `<text x="${100 + k * SIZE}" y="${h.y + 15}" font-size="${SIZE}">${ch}</text>`)).join("");
  }
  override async blockRuns(_s: number, block: number): Promise<RunSpec[]> {
    return [{ text: this.texts[block] }];
  }
  async applyIntents(intents: Intent[]) {
    for (const i of intents as Step[]) {
      const text = this.texts[i.block];
      if (i.intent === "SetParagraphRuns") this.texts[i.block] = runsText(i.runs);
      else if (i.intent === "SplitParagraph") this.texts.splice(i.block, 1, text.slice(0, i.at), text.slice(i.at));
      else if (i.intent === "MergeParagraph") this.texts.splice(i.block - 1, 2, this.texts[i.block - 1] + text);
      else throw new Error(i.intent);
    }
    return { applied: intents.length, pages: 3, changed: true, joined: false };
  }
}

async function open(...texts: string[]) {
  const doc = new FootDoc(texts);
  const core = createEditorCore(doc);
  await core.session.open(new Uint8Array([1]));
  return { doc, core, caret: core.caret, rect: () => core.bodyCaret.get()?.rect };
}

describe("쪽 끝에 감춰진 빈 문단의 캐럿", () => {
  it("쪽의 마지막 줄에서 Enter 를 눌러도 캐럿이 남고, 친 글이 다음 쪽 첫 줄로 간다", async () => {
    const { doc, caret, rect } = await open("가", "나", "다", "라");
    expect(await caret.focusParagraph({ section: 0, block: 2 }, "end")).toBe(true);
    await caret.splitParagraph();
    expect(rect()).toMatchObject({ page: 0, x: 100, height: SIZE }); // 높이는 바로 위 글자의 크기
    expect(rect()!.top).toBeCloseTo(FOOT, 6);
    expect(await caret.insertText("새")).toBe(true);
    expect(doc.texts).toEqual(["가", "나", "다", "새", "라"]);
    expect(rect()).toMatchObject({ page: 1, x: 100 + SIZE });
  });

  it("Enter 를 이어 눌러도 문단마다 캐럿이 선다 — 셋째부터는 다음 쪽의 진짜 줄에", async () => {
    const { doc, caret, rect } = await open("가", "나", "다", "라");
    await caret.focusParagraph({ section: 0, block: 2 }, "end");
    const pages: (number | undefined)[] = [];
    for (let n = 0; n < 4; n++) {
      expect(await caret.splitParagraph()).toBe(true);
      pages.push(rect()?.page);
    }
    expect(pages).toEqual([0, 0, 1, 1]);
    expect(doc.texts).toEqual(["가", "나", "다", "", "", "", "", "라"]);
  });

  it("주소로도 설 수 있고, 다음 쪽으로 밀린 빈 문단은 앞 쪽의 띠 조각이 아니라 제 줄에 선다", async () => {
    const { doc, caret, rect } = await open("가", "나", "다", "", "", "", "라");
    expect(await caret.focusParagraph({ section: 0, block: 4 })).toBe(true);
    expect(rect()).toMatchObject({ page: 0, height: SIZE });
    expect(await caret.focusParagraph({ section: 0, block: 5 })).toBe(true);
    expect(rect()).toMatchObject({ page: 1, top: TOP, height: LINE });
    await caret.focusParagraph({ section: 0, block: 3 });
    expect(await caret.insertText("새")).toBe(true);
    expect(doc.texts[3]).toBe("새");
  });

  it("감춰진 문단에서 Backspace 는 앞 문단의 끝으로 돌아간다", async () => {
    const { doc, core, caret } = await open("가", "나", "다", "라");
    await caret.focusParagraph({ section: 0, block: 2 }, "end");
    await caret.splitParagraph();
    expect(await caret.deleteBack()).toBe(true);
    expect(doc.texts).toEqual(["가", "나", "다", "라"]);
    expect(core.bodyCaret.get()!.anchor).toMatchObject({ block: 2, offset: 1 });
  });

  it("쪽에 글자가 하나도 없으면 10pt 줄로 선다", async () => {
    const { caret, rect } = await open("", "", "", "");
    expect(await caret.focusParagraph({ section: 0, block: 3 })).toBe(true);
    expect(rect()!.height).toBeCloseTo(40 / 3, 6);
  });
});
