// verify-lean.mjs — lean 변형(HWPX 전용) 발행 전 게이트.
//  1) 크기 한도: lean wasm 은 기본의 60% 이하(= rhwp 가 실제로 빠졌다) · 절대 5MB 이하
//  2) 같은 쪽 그림: 같은 HWPX 를 기본 · lean 에서 열어 모든 쪽 SVG 가 바이트 같다, 같은 편집 뒤에도 같다
//  3) lean 에서 HwpDoc.open 이 있다
// 사용: node packages/engine/scripts/verify-lean.mjs   (먼저 build-wasm.mjs 로 pkg · pkg-lean 을 만든다)
import { readFileSync, readdirSync } from "node:fs";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const engineRoot = path.join(here, "..");
const repoRoot = path.join(engineRoot, "..", "..");
const fail = (msg) => {
  console.error(`[verify-lean] ${msg}`);
  process.exit(1);
};

const fullBytes = readFileSync(path.join(engineRoot, "pkg", "hwp_wasm_bg.wasm"));
const leanBytes = readFileSync(path.join(engineRoot, "pkg-lean", "hwp_wasm_bg.wasm"));
if (leanBytes.length > fullBytes.length * 0.6)
  fail(`lean ${leanBytes.length} B 가 기본 ${fullBytes.length} B 의 60% 를 넘어요 — HWP5 읽기가 안 빠졌어요`);
if (leanBytes.length > 5 * 1024 * 1024) fail(`lean ${leanBytes.length} B 가 5MB 를 넘어요`);

const mainMod = await import(pathToFileURL(path.join(engineRoot, "index.js")).href);
const leanMod = await import(pathToFileURL(path.join(engineRoot, "lean.js")).href);
mainMod.initEngineSync({ module: fullBytes });
leanMod.initEngineSync({ module: leanBytes });
if (typeof leanMod.HwpDoc?.open !== "function") fail("lean 에 HwpDoc.open 이 없어요");

const fixtureDir = path.join(repoRoot, "corpus/hwpxlib_corpus/reader_writer");
const fixtures = [
  path.join(repoRoot, "crates/hwp-mcp/tests/fixtures/lockstep-preexisting-393.hwpx"),
  ...readdirSync(fixtureDir)
    .filter((n) => n.endsWith(".hwpx"))
    .slice(0, 6)
    .map((n) => path.join(fixtureDir, n)),
];
const pagesOf = (doc) => Array.from({ length: doc.pageCount() }, (_, i) => doc.renderPageSvg(i));
let compared = 0;
for (const file of fixtures) {
  const bytes = new Uint8Array(readFileSync(file));
  const a = mainMod.HwpDoc.open(bytes, "a.hwpx");
  const b = leanMod.HwpDoc.open(bytes, "a.hwpx");
  const pa = pagesOf(a);
  const pb = pagesOf(b);
  if (pa.length !== pb.length || pa.some((svg, i) => svg !== pb[i]))
    fail(`${path.basename(file)}: 쪽 그림이 달라요`);
  // 같은 편집 — 첫 글 문단 하나를 바꿔 본다(되는 문서에서만)
  for (let block = 0; block < 40; block++) {
    const intent = { intent: "SetParagraphRuns", section: 0, block, runs: [{ text: "lean 확인" }] };
    try {
      a.applyIntent(intent);
    } catch {
      continue;
    }
    try {
      b.applyIntent(intent);
    } catch {
      fail(`${path.basename(file)}: 기본은 되는 편집이 lean 에서 실패해요`);
    }
    const ea = pagesOf(a);
    const eb = pagesOf(b);
    if (ea.length !== eb.length || ea.some((svg, i) => svg !== eb[i]))
      fail(`${path.basename(file)}: 편집 뒤 쪽 그림이 달라요`);
    break;
  }
  a.free();
  b.free();
  compared += 1;
}
console.log(
  `[verify-lean] OK — ${compared}개 문서 쪽 그림 같음, lean ${Math.round(leanBytes.length / 1024)} KB = 기본의 ${Math.round((leanBytes.length / fullBytes.length) * 100)}%`,
);
