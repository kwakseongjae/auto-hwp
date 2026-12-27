import path from "node:path";
import { expect, test, type Page } from "@playwright/test";

// 확인란 글머리표 — 셀과 본문의 ☐ 를 실제 포인터로 누르면 ☑ 가 되고, 다시 누르면 꺼지고, 실행취소 한 번에 돌아온다.
// 옆의 글자나 보통 글머리표를 누르면 아무것도 켜지지 않는다.
const FORM = path.resolve(process.cwd(), "../../crates/hwp-mcp/tests/fixtures/tick-boxes.hwpx");
const MOD = process.platform === "darwin" ? "Meta" : "Control";

/** 그려진 글자 하나의 가운데, 화면 좌표로(그려진 차례). */
const spots = (page: Page, chars: string) =>
  page.evaluate((chars) => {
    const found: { ch: string; x: number; y: number }[] = [];
    for (const t of document.querySelectorAll('.hw-sheet[data-page="0"] svg text')) {
      const ch = t.textContent ?? "";
      if (ch === "" || !chars.includes(ch)) continue;
      const r = t.getBoundingClientRect();
      found.push({ ch, x: r.x + r.width / 2, y: r.y + r.height / 2 });
    }
    return found;
  }, chars);
const marks = async (page: Page) => (await spots(page, "☐☑")).map((s) => s.ch).join("");

test("☐ 를 누르면 ☑ 가 되고, 다시 누르거나 되돌리면 꺼진다", async ({ page }) => {
  await page.goto("/");
  await page.locator('[data-testid="file-input"]').setInputFiles(FORM);
  await expect(page.locator(".hw-sheet svg").first()).toBeVisible({ timeout: 60_000 });
  await expect.poll(() => marks(page)).toBe("☐☐☐");

  for (let i = 0; i < 3; i++) {
    const want = [..."☐☐☐"].map((ch, at) => (at === i ? "☑" : ch)).join("");
    const box = (await spots(page, "☐☑"))[i];
    await page.mouse.click(box.x, box.y);
    await expect.poll(() => marks(page), `${i} 켜기`).toBe(want);
    await page.waitForTimeout(600); // 이어 누른 두 번이 두 번 누르기로 묶이지 않게
    await page.mouse.click(box.x, box.y);
    await expect.poll(() => marks(page), `${i} 끄기`).toBe("☐☐☐");
    await page.keyboard.press(`${MOD}+z`);
    await expect.poll(() => marks(page), `${i} 되돌리기`).toBe(want);
    await page.keyboard.press(`${MOD}+z`);
    await expect.poll(() => marks(page), `${i} 두 번 되돌리기`).toBe("☐☐☐");
  }

  for (const spot of await spots(page, "동항●")) {
    await page.mouse.click(spot.x, spot.y);
    await page.waitForTimeout(600);
    expect(await marks(page), spot.ch).toBe("☐☐☐");
  }
});
