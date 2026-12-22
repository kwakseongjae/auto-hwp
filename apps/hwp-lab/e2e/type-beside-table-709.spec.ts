import { readFileSync } from "node:fs";
import path from "node:path";
import { expect, test, type Page } from "@playwright/test";

// #709 — 표를 품은 셀에 한 글자씩 치면 친 차례대로 한 줄에 들어간다. 전에는 글자마다 앞줄로 들어갔다.
const root = path.resolve(process.cwd(), "../..");
const SHOWCASE = path.join(root, "corpus/hwpx/FormattingShowcase.hwpx");
const CELL = { section: 0, block: 6, row: 2, col: 0 };

/** 글 없이 작은 표만 든 셀. 옆 셀이 높아서 표 아래에 누를 자리가 있다. 셀의 자리(쪽 안 px)도 준다. */
async function fixture() {
  const { HwpDoc, initEngineSync } = await import("@auto-hwp/engine");
  initEngineSync({ module: readFileSync(path.join(root, "packages/engine/pkg/hwp_wasm_bg.wasm")) });
  const doc = HwpDoc.open(new Uint8Array(readFileSync(SHOWCASE)), "t.hwpx");
  const text = (col: number, t: string) =>
    doc.applyIntent({ intent: "SetTableCellRuns", section: 0, index: 6, row: 2, col, runs: [{ text: t }] });
  text(0, "");
  text(1, Array(10).fill("옆").join("\n"));
  const { block, row, col } = CELL;
  doc.applyIntent({ intent: "InsertTableAt", section: 0, index: 0, path: [{ block, row, col }], rows: [[{ text: "속" }]] });
  doc.applyIntent({ intent: "DeleteNestedBlock", section: 0, path: [{ block, row, col }], index: 2 }); // 셀에 있던 빈 줄
  const bytes = doc.toHwpx();
  const saved = HwpDoc.open(bytes, "t.hwpx");
  const box = saved.cellBoxes(0).find((b) => b.path.length === 1 && b.block === block && b.row === row && b.col === col)!;
  return { bytes, box, page: saved.pageGeometry(0)! };
}

async function lineTexts(page: Page) {
  return page.evaluate(() => {
    const rows = new Map<number, string>();
    for (const el of document.querySelectorAll(".hw-pages text")) {
      const y = Math.round(el.getBoundingClientRect().bottom);
      rows.set(y, (rows.get(y) ?? "") + (el.textContent ?? ""));
    }
    return [...rows.values()].join("\n");
  });
}

test("표를 품은 셀에 친 글자는 친 차례대로 한 줄에 들어간다", async ({ page }) => {
  const { bytes, box, page: geom } = await fixture();
  await page.goto("/");
  const file = { name: "t.hwpx", mimeType: "application/octet-stream", buffer: Buffer.from(bytes) };
  await page.locator('[data-testid="file-input"]').setInputFiles(file);
  const sheet = page.locator('.hw-sheet[data-page="0"]');
  await expect(sheet.locator("svg").first()).toBeVisible({ timeout: 60_000 });

  const at = async () => {
    const r = (await sheet.boundingBox())!;
    const k = r.width / geom.w;
    return { x: r.x + (box.x + box.w / 2) * k, y: r.y + (box.y + box.h - 12) * k };
  };
  let p = await at();
  await page.mouse.move(p.x, 300);
  await page.mouse.wheel(0, Math.max(0, p.y - 400));
  await page.waitForTimeout(500);
  p = await at();
  await page.mouse.dblclick(p.x, p.y);
  const caret = page.locator(".hw-caret");
  if ((await caret.count()) === 0) {
    await page.waitForTimeout(500);
    await page.mouse.click(p.x, p.y);
  }
  await expect(caret).toHaveCount(1, { timeout: 10_000 });

  await page.keyboard.type("QXZ", { delay: 400 });
  await expect.poll(() => lineTexts(page), { timeout: 30_000 }).toContain("QXZ");
});
