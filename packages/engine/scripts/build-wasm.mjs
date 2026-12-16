// build-wasm.mjs — @auto-hwp/engine 발행 빌드 훅 (issue 063 블로커 2).
//
// pkg/ 는 gitignore 이므로 `npm pack`/`npm publish` 직전 이 스크립트가 wasm 아티팩트를 재생성해야
// tarball 이 "빈 채" 발행되지 않는다(빈 tarball 위험). 레시피는 AGENTS.md 함정 top6 + verify-local.sh
// --full 의 wasm 재빌드 블록을 **그대로** 재현한다:
//   1) cargo build -p hwp-wasm --profile wasm-size --target wasm32-unknown-unknown  (크기 전용 프로필)
//   2) wasm-bindgen --target web --out-dir packages/engine/pkg  <release>/hwp_wasm.wasm
//   3) wasm-opt -Oz (있으면; 다이어트는 게이트가 아니라 최적화 — 실패 시 미적용 경고만)
//   4) pkg/hwp_wasm_bg.wasm 가 존재하고 자명하지 않은 크기(>1MiB)인지 검증(빈 tarball 방지)
//
// 툴체인(cargo/wasm-bindgen)이 없는 JS 전용 환경에서는: 이미 유효한 pkg 가 있으면 그것을 쓰고(발행이
// 아닌 로컬 pack 검증을 막지 않음), 없으면 레시피를 안내하며 하드 실패한다(조용한 빈 번들 금지).
import { execFileSync } from "node:child_process";
import { existsSync, readFileSync, rmSync, renameSync, statSync, writeFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const engineRoot = path.join(__dirname, "..");
const repoRoot = path.join(engineRoot, "..", "..");
const pkgWasm = path.join(engineRoot, "pkg", "hwp_wasm_bg.wasm");
const MIN_WASM_BYTES = 1024 * 1024; // 1MiB — 실제 엔진은 ~9MiB. 이보다 작으면 빌드 실패로 간주.

function have(bin) {
  try {
    execFileSync("command", ["-v", bin], { stdio: "ignore", shell: "/bin/bash" });
    return true;
  } catch {
    return false;
  }
}

function run(cmd, args) {
  console.log(`[build-wasm] $ ${cmd} ${args.join(" ")}`);
  execFileSync(cmd, args, { cwd: repoRoot, stdio: "inherit" });
}

// W6.1 — the CDN default pins to cdn.js's ENGINE_VERSION. If that constant ever drifts from
// package.json, a published build would fetch ANOTHER version's wasm: the glue/binary pair breaks
// (link error, or new Intents rejected as "unknown variant" — the 스테일 wasm 함정 institutionalized).
// So this is a HARD gate on every pack/publish, not a warning.
function assertVersionPin() {
  const declared = JSON.parse(readFileSync(path.join(engineRoot, "package.json"), "utf8")).version;
  const src = readFileSync(path.join(engineRoot, "cdn.js"), "utf8");
  const m = src.match(/export const ENGINE_VERSION = ['"]([^'"]+)['"]/);
  if (!m) {
    console.error("\n[build-wasm] cdn.js 에서 ENGINE_VERSION 을 찾지 못했습니다 — CDN 기본값 핀이 깨졌습니다.\n");
    process.exit(1);
  }
  if (m[1] !== declared) {
    console.error(
      `\n[build-wasm] 버전 핀 불일치: cdn.js ENGINE_VERSION='${m[1]}' vs package.json version='${declared}'.\n` +
        `발행하면 JS 는 @${m[1]} 의 wasm 을 받아옵니다(스테일 wasm). cdn.js 의 ENGINE_VERSION 을 '${declared}' 로 맞추세요.\n`,
    );
    process.exit(1);
  }
  console.log(`[build-wasm] CDN 버전 핀 OK (@auto-hwp/engine@${declared})`);
}

// W6.2 — WASM_BYTES 는 "이 버전으로 발행되는 wasm 의 비압축 크기"이며 압축 전송 시 진행률 분모로만
// 쓰인다(오차는 진행바 기울기뿐 — 기능 게이트가 아니다). 그래서 경고만 하고 빌드는 막지 않는다.
function checkWasmBytes() {
  const actual = statSync(pkgWasm).size;
  const m = readFileSync(path.join(engineRoot, "cdn.js"), "utf8").match(/export const WASM_BYTES = (\d+)/);
  if (!m) return;
  const declared = Number(m[1]);
  const drift = Math.abs(actual - declared) / declared;
  if (drift > 0.02) {
    console.warn(
      `[build-wasm] cdn.js WASM_BYTES=${declared} ≠ 실제 ${actual} (${(drift * 100).toFixed(1)}% 차이) — ` +
        `진행률 분모 추정치가 어긋납니다. 발행 전 ${actual} 로 갱신하세요.`,
    );
  }
}

function assertWasm() {
  if (!existsSync(pkgWasm)) {
    console.error(`\n[build-wasm] 산출물이 없습니다: ${pkgWasm}\n빌드가 실패했거나 실행되지 않았습니다.\n`);
    process.exit(1);
  }
  const bytes = statSync(pkgWasm).size;
  if (bytes < MIN_WASM_BYTES) {
    console.error(`\n[build-wasm] wasm 이 비정상적으로 작습니다(${bytes} bytes < ${MIN_WASM_BYTES}). 빈 tarball 위험 — 중단.\n`);
    process.exit(1);
  }
  console.log(`[build-wasm] pkg/hwp_wasm_bg.wasm OK (${Math.round(bytes / 1024)} KB)`);
}

const leanWasmPath = path.join(engineRoot, "pkg-lean", "hwp_wasm_bg.wasm");
function generateLeanEntries() {
  // lean 진입점 — 같은 JS 를 글루 · 기본 wasm 주소만 바꿔 생성한다(손으로 복사하면 어긋난다)
  const swap = (src, pairs) =>
    pairs.reduce((out, [from, to]) => {
      if (!out.includes(from)) {
        console.error(`[build-wasm] lean 생성 실패 — ${from} 를 찾지 못했습니다.`);
        process.exit(1);
      }
      return out.replace(from, to);
    }, src);
  writeFileSync(
    path.join(engineRoot, "lean.js"),
    swap(readFileSync(path.join(engineRoot, "index.js"), "utf8"), [
      ["from './pkg/hwp_wasm.js'", "from './pkg-lean/hwp_wasm.js'"],
      [
        "import { resolveWasmInput } from './cdn.js';",
        "import { resolveWasmInput as resolveFull, defaultLeanWasmUrl } from './cdn.js';\nconst resolveWasmInput = (input, options) => resolveFull(input ?? defaultLeanWasmUrl(), options);",
      ],
    ]),
  );
  writeFileSync(
    path.join(engineRoot, "lean-worker.js"),
    swap(readFileSync(path.join(engineRoot, "worker.js"), "utf8"), [["from './index.js'", "from './lean.js'"]]),
  );
}

assertVersionPin(); // CDN 기본값 핀은 툴체인 유무와 무관하게 항상 검사한다

const toolchain = have("cargo") && have("wasm-bindgen");

if (!toolchain) {
  if (existsSync(pkgWasm) && statSync(pkgWasm).size >= MIN_WASM_BYTES) {
    console.warn("[build-wasm] cargo/wasm-bindgen 미설치 — 기존 pkg 로 진행합니다(재빌드 생략).");
    assertWasm();
    checkWasmBytes();
    // lean 변형도 같다 — 산출물이 없으면 lean 이 빠진 tarball 이 조용히 만들어지므로 여기서 멈춘다. 진입점 JS 는 툴체인 없이도 생성한다
    if (!existsSync(leanWasmPath) || statSync(leanWasmPath).size < MIN_WASM_BYTES) {
      console.error(
        `\n[build-wasm] pkg-lean/hwp_wasm_bg.wasm 이 없거나 비정상입니다(${leanWasmPath}) — lean 이 빠진 발행을 막습니다. 툴체인을 설치해 다시 빌드하세요.\n`,
      );
      process.exit(1);
    }
    generateLeanEntries();
    process.exit(0);
  }
  console.error(
    "\n[build-wasm] cargo 또는 wasm-bindgen 이 없고 유효한 pkg 도 없습니다. 레시피(레포 루트에서):\n" +
      '  export PATH="$HOME/.cargo/bin:$PATH"\n' +
      "  cargo build -q -p hwp-wasm --profile wasm-size --target wasm32-unknown-unknown\n" +
      "  wasm-bindgen --target web --out-dir packages/engine/pkg \\\n" +
      "    target/wasm32-unknown-unknown/wasm-size/hwp_wasm.wasm\n" +
      "  # (선택) wasm-opt -Oz packages/engine/pkg/hwp_wasm_bg.wasm -o packages/engine/pkg/hwp_wasm_bg.wasm\n" +
      "  # wasm-bindgen CLI 버전은 crates/hwp-wasm/Cargo.toml 의 =0.2.125 와 정확히 일치해야 합니다.\n",
  );
  process.exit(1);
}

// 1) release wasm
run("cargo", ["build", "-q", "-p", "hwp-wasm", "--profile", "wasm-size", "--target", "wasm32-unknown-unknown"]);
// 2) wasm-bindgen glue (--target web)
run("wasm-bindgen", [
  "--target",
  "web",
  "--out-dir",
  "packages/engine/pkg",
  "target/wasm32-unknown-unknown/wasm-size/hwp_wasm.wasm",
]);
// 3) wasm-opt -Oz — 동작하는 binaryen 후보만 채택, 전부 실패하면 미적용(기능 동일).
// #364: `--all-features` 를 주면 binaryen 이 GC · stringref 같은 제안 단계 기능으로 다시 써서 Node(20 · 22 · 24)가 못 연다
// (119: `invalid value type 'stringref'`, 132: `unknown import kind 0x7f`). 기능은 rustc 가 남긴 target_features 를 따르게
// 하고(기본값), 최적화 결과를 **Node 에서 컴파일해 본 뒤에만** 채택한다 — 종료 코드 0 은 열린다는 뜻이 아니다.
let opted = false;
for (const wo of ["wasm-opt", "/opt/homebrew/bin/wasm-opt", "/usr/local/bin/wasm-opt"]) {
  try {
    execFileSync(wo, ["-Oz", pkgWasm, "-o", `${pkgWasm}.opt`], { stdio: "ignore" });
    new WebAssembly.Module(readFileSync(`${pkgWasm}.opt`)); // 못 열면 던진다 → 다음 후보 / 미적용
    renameSync(`${pkgWasm}.opt`, pkgWasm);
    console.log(`[build-wasm] wasm-opt -Oz 적용 → ${Math.round(statSync(pkgWasm).size / 1024)} KB`);
    opted = true;
    break;
  } catch {
    try {
      rmSync(`${pkgWasm}.opt`, { force: true });
    } catch {
      /* noop */
    }
  }
}
if (!opted) console.warn("[build-wasm] wasm-opt 미적용(동작하는 binaryen 없음) — 기능은 동일, 크기만 큼.");

// 4) 빈 tarball 방지 검증 + 진행률 분모 상수 점검
assertWasm();
checkWasmBytes();

// 5) lean 변형 — HWPX 전용(HWP5 읽기 · rhwp 뺌). `@auto-hwp/engine/lean` 로 내보낸다. 조판 · 편집 코드는 같고 `hwp-wasm` 의 기능 스위치만 다르다
//    (`--no-default-features` → hwp5 꺼짐). 같은 문서 · 같은 편집이면 쪽 그림이 같아야 한다 — `verify-lean.mjs` 가 막는다.
//    cargo 산출물 경로가 같아 기본 `pkg/` 를 먼저 끝낸 뒤 만든다
const leanDir = path.join(engineRoot, "pkg-lean");
const leanWasm = path.join(leanDir, "hwp_wasm_bg.wasm");
run("cargo", ["build", "-q", "-p", "hwp-wasm", "--profile", "wasm-size", "--target", "wasm32-unknown-unknown", "--no-default-features"]);
run("wasm-bindgen", ["--target", "web", "--out-dir", "packages/engine/pkg-lean", "target/wasm32-unknown-unknown/wasm-size/hwp_wasm.wasm"]);
for (const wo of ["wasm-opt", "/opt/homebrew/bin/wasm-opt", "/usr/local/bin/wasm-opt"]) {
  try {
    execFileSync(wo, ["-Oz", leanWasm, "-o", `${leanWasm}.opt`], { stdio: "ignore" });
    new WebAssembly.Module(readFileSync(`${leanWasm}.opt`));
    renameSync(`${leanWasm}.opt`, leanWasm);
    break;
  } catch {
    rmSync(`${leanWasm}.opt`, { force: true });
  }
}
generateLeanEntries();
console.log(`[build-wasm] lean 변형 OK (${Math.round(statSync(leanWasm).size / 1024)} KB — 기본의 ${Math.round((statSync(leanWasm).size / statSync(pkgWasm).size) * 100)}%)`);
run("node", ["packages/engine/scripts/verify-lean.mjs"]);
