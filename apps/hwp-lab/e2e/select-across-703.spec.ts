import path from "node:path";
import { expect, test, type Page } from "@playwright/test";

// 이슈 703 — 글자 고르기가 문단을 건넌다. 본문과 셀에서 실제 포인터로 끌어 복사 · 덮어 치기 · 굵게 · 지우기를 하고,
// 저마다 실행취소 한 번에 돌아오는지 본다. 셀 경계를 넘으면 셀 고르기로 바뀌고, 돌아오면 글자 고르기로 돌아온다.
const DOC = path.resolve(process.cwd(), "..", "..", "corpus", "hwpx", "FormattingShowcase.hwpx");
const MOD = process.platform === "darwin" ? "Meta" : "Control";

async function open(page: Page) {
  await page.goto("/");
  await page.locator('[data-testid="file-input"]').setInputFiles(DOC);
  await expect(page.locator(".hw-sheet svg").first()).toBeVisible({ timeout: 60_000 });
  await page.waitForTimeout(500);
}

interface Line {
  text: string;
  glyphs: { x: number; right: number; y: number }[];
}

/** 첫 쪽에 그려진 줄들 — 같은 높이의 글리프끼리, 화면 좌표로. */
const lines = (page: Page): Promise<Line[]> =>
  page.evaluate(() => {
    const rows = new Map<string, { ch: string; x: number; right: number; y: number }[]>();
    for (const t of document.querySelectorAll<SVGTextElement>('.hw-sheet[data-page="0"] svg text')) {
      const r = t.getBoundingClientRect();
      const key = t.getAttribute("y")!;
      rows.set(key, [...(rows.get(key) ?? []), { ch: t.textContent!, x: r.left, right: r.right, y: r.top + r.height / 2 }]);
    }
    return [...rows.values()].map((gs) => {
      gs.sort((a, b) => a.x - b.x);
      return { text: gs.map((g) => g.ch).join(""), glyphs: gs.map(({ x, right, y }) => ({ x, right, y })) };
    });
  });
const drawn = async (page: Page) => (await lines(page)).map((l) => l.text).join("\n");

async function drag(page: Page, from: { x: number; y: number }, ...to: { x: number; y: number }[]) {
  await page.mouse.move(from.x, from.y);
  await page.mouse.down();
  for (const p of to) await page.mouse.move(p.x, p.y, { steps: 6 });
  await page.waitForTimeout(150);
}

/** ⌘C 가 쓴 평문. */
async function copied(page: Page): Promise<string> {
  await page.evaluate(() => navigator.clipboard.writeText("-"));
  await page.keyboard.press(`${MOD}+c`);
  await expect.poll(() => page.evaluate(() => navigator.clipboard.readText())).not.toBe("-");
  return page.evaluate(() => navigator.clipboard.readText());
}

test.beforeEach(async ({ context }) => {
  await context.grantPermissions(["clipboard-read", "clipboard-write"]);
});

test("본문: 두 문단에 걸쳐 끌어 복사 · 덮어 치기 · 굵게 · 지우기, 저마다 실행취소 한 번", async ({ page }) => {
  await open(page);
  const before = await drawn(page);
  const all = await lines(page);
  const at = all.findIndex((l, i) => /^-/.test(l.text) && /^-/.test(all[i + 1]?.text ?? ""));
  expect(at, "이어진 본문 두 줄").toBeGreaterThanOrEqual(0);
  const [first, second] = [all[at], all[at + 1]];
  const [from, to] = [first.glyphs[2], second.glyphs[2]];
  const select = async () => {
    await drag(page, { x: from.x + 1, y: from.y }, { x: to.x + 1, y: to.y });
    await page.mouse.up();
    await expect.poll(() => page.locator('.hw-selrange-box').count()).toBeGreaterThan(1);
  };
  const undoOnce = async () => {
    await page.keyboard.press(`${MOD}+z`);
    await expect.poll(() => drawn(page)).toBe(before);
  };

  await select();
  const text = await copied(page);
  expect(text.replace(/ /g, "")).toBe(`${first.text.slice(2)}\n${second.text.slice(0, 2)}`);

  await page.keyboard.type("Q");
  const joined = `${first.text.slice(0, 2)}Q${second.text.slice(2)}`;
  await expect.poll(async () => (await lines(page)).map((l) => l.text)).toContain(joined);
  await undoOnce();

  await select();
  await page.keyboard.press("Backspace");
  await expect.poll(async () => (await lines(page)).map((l) => l.text)).toContain(first.text.slice(0, 2) + second.text.slice(2));
  await undoOnce();

  // ⌘A 는 본문 전체 — 이 문서는 표에서 멈춘다.
  await page.keyboard.press(`${MOD}+a`);
  await expect(page.locator(".hw-status")).toContainText("앞까지만 골랐습니다");
  expect((await copied(page)).split("\n").length).toBeGreaterThan(4);

  await select();
  const svg = () => page.locator('.hw-sheet[data-page="0"] svg').first().innerHTML();
  const plain = await svg();
  await page.keyboard.press(`${MOD}+b`);
  await expect.poll(svg).not.toBe(plain);
  expect(await drawn(page)).toBe(before);
  expect((await copied(page)).replace(/ /g, "")).toBe(text.replace(/ /g, "")); // 고른 것이 남는다
  await page.keyboard.press(`${MOD}+z`);
  await expect.poll(svg).toBe(plain);
});

test("셀: 여러 줄을 끌어 덮어 치고, 이웃 셀로 나가면 셀 고르기 · 돌아오면 글자 고르기", async ({ page }) => {
  await open(page);
  // 표의 끝 행에 5 · 4 가 나란하다. 5 의 셀에 두 줄을 친다.
  const row = (await lines(page)).find((l) => l.text === "54")!;
  const first = row.glyphs[0];
  await page.mouse.click(first.x + 1, first.y);
  await page.waitForTimeout(500);
  await page.mouse.dblclick(first.x + 1, first.y);
  await expect(page.locator(".hw-caret")).toBeVisible();
  await page.keyboard.press("End");
  await page.keyboard.type("AB");
  await page.keyboard.press("Enter");
  await page.keyboard.type("CD");
  await expect.poll(async () => (await lines(page)).some((l) => l.text.includes("CD"))).toBe(true);
  const typed = await drawn(page);

  await page.keyboard.press(`${MOD}+a`); // ⌘A 는 이 셀 전체
  expect(await copied(page)).toBe("5AB\nCD");

  const find = async (ch: string) => (await lines(page)).flatMap((l) => l.glyphs.map((g, i) => ({ ...g, ch: l.text[i] }))).find((g) => g.ch === ch)!;
  const [a, d, next] = [await find("A"), await find("D"), await find("4")];
  const press = { x: a.x + 1, y: a.y };
  const inside = { x: d.x + 1, y: d.y };
  const outside = { x: next.x + 1, y: next.y };
  await page.waitForTimeout(500); // 앞 타이핑의 마우스 연타 판정이 끝난 뒤에

  await drag(page, press, inside, outside);
  await expect(page.locator(".hw-mark-range")).toHaveCount(1);
  await expect(page.locator(".hw-caret")).toHaveCount(0);
  await page.mouse.move(inside.x, inside.y, { steps: 6 }); // 돌아온다
  await expect(page.locator(".hw-caret")).toBeVisible();
  await expect(page.locator(".hw-mark-range")).toHaveCount(0);
  await page.mouse.up();
  await page.waitForTimeout(300);
  expect(await copied(page)).toBe("AB\nC");
  await page.keyboard.type("Z");
  await expect.poll(async () => (await lines(page)).some((l) => l.text.includes("5ZD"))).toBe(true);
  await page.keyboard.press(`${MOD}+z`);
  await expect.poll(() => drawn(page)).toBe(typed);

  await page.waitForTimeout(500);
  await drag(page, press, outside);
  await page.mouse.up();
  await page.waitForTimeout(500);
  await expect(page.locator(".hw-mark-range")).toHaveCount(1); // 놓은 뒤에도 셀 고르기가 남는다
});
