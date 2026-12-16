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

// 5) cdn.js 의 default 객체는 이름 있는 내보내기와 같은 목록이어야 한다 — 빠지면 타입(cdn.d.ts)은 통과하고 런타임에서 TypeError
{
  const cdn = await import(pathToFileURL(path.join(engineRoot, "cdn.js")).href);
  const named = Object.keys(cdn).filter((k) => k !== "default").sort();
  const inDefault = Object.keys(cdn.default).sort();
  const missing = named.filter((k) => !inDefault.includes(k));
  if (missing.length) fail(`cdn.js default 내보내기에 빠진 것: ${missing.join(", ")}`);
}

// 4) 이진 .hwp(HWP5)는 lean 에서 열리지 않는다 — 인스턴스를 망가뜨리지 않고(trap 아님) 코드 needs_rhwp 로 거절하고, 이어서 HWPX 가 열려야 한다
{
  const hwp5 = new Uint8Array(512);
  hwp5.set([0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1]);
  let refused = null;
  try {
    leanMod.HwpDoc.open(hwp5, "a.hwp");
  } catch (e) {
    refused = e;
  }
  if (!refused) fail("lean 이 이진 .hwp 를 열었어요 — HWP5 읽기가 남아 있어요");
  if (refused.code !== "needs_rhwp") fail(`lean 의 .hwp 거절 코드가 needs_rhwp 가 아니에요: ${refused.code}`);
  if (leanMod.isTrapError(refused)) fail("lean 의 .hwp 거절이 wasm trap 이에요 — 인스턴스가 오염돼요");
}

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
