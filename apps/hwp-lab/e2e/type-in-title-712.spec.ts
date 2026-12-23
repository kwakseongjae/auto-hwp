import path from "node:path";
import { expect, test } from "@playwright/test";

// #712 — 문서의 첫 제목 줄은 구역 정의 · 쪽 번호 제어와 한 문단이다. 전에는 눌러도 캐럿이 서지 않았다.
const TITLE = path.resolve(process.cwd(), "../../corpus/hwpxlib_corpus/error/20230413/test.hwpx");
const MOD = process.platform === "darwin" ? "Meta" : "Control";

test("쪽 번호 제어를 품은 제목 줄에 치고, 나누고, 되돌린다", async ({ page }) => {
  await page.goto("/");
  await page.locator('[data-testid="file-input"]').setInputFiles(TITLE);
  const sheet = page.locator('.hw-sheet[data-page="0"]');
  await expect(sheet.locator("svg").first()).toBeVisible({ timeout: 60_000 });
  const pages = page.locator(".hw-pages");
  await expect(pages).toContainText("강남구");

  const spot = await page.evaluate(() => {
    const glyphs = [...document.querySelectorAll('.hw-sheet[data-page="0"] text')];
    const at = glyphs.map((g) => (g.textContent ?? "").slice(0, 1)).join("").indexOf("강남구");
    const r = glyphs[at].getBoundingClientRect();
    return { x: r.x + 1, y: r.y + r.height / 2 };
  });
  await page.mouse.click(spot.x, spot.y);
  await expect(page.locator(".hw-caret")).toHaveCount(1, { timeout: 10_000 });
  await page.keyboard.type("QX", { delay: 300 });
  await expect(pages).toContainText("QX강남구", { timeout: 30_000 });
  await page.keyboard.press("Enter");
  await page.keyboard.type("Z", { delay: 300 });
  await expect(pages).toContainText("Z강남구", { timeout: 30_000 });
  await page.keyboard.press("Backspace");
  await page.keyboard.press("Backspace"); // 다시 한 줄로
  await expect(pages).toContainText("QX강남구", { timeout: 30_000 });
  for (let i = 0; i < 6; i++) {
    await page.keyboard.press(`${MOD}+z`);
    await page.waitForTimeout(300);
  }
  await expect(pages).not.toContainText("QX", { timeout: 30_000 });
  await expect(pages).toContainText("강남구");
});
