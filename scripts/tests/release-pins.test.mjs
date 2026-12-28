import assert from "node:assert/strict";
import { cpSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

import { PACKAGES, releasePinProblems } from "../check-release-pins.mjs";

const ROOT = path.join(path.dirname(fileURLToPath(import.meta.url)), "../..");
const FILES = [
  ...PACKAGES.flatMap((name) => [`packages/${name}/package.json`, `packages/${name}/package-lock.json`]),
  "packages/engine/cdn.js",
  "docs/launch/STATUS.json",
  "README.md",
  "README.en.md",
  "CHANGELOG.md",
];

/** 저장소의 진짜 파일을 옮긴 뒤 한 자리만 바꿔 본다. */
function withCopy(change, check) {
  const dir = mkdtempSync(path.join(tmpdir(), "release-pins-"));
  try {
    for (const file of FILES) {
      mkdirSync(path.dirname(path.join(dir, file)), { recursive: true });
      cpSync(path.join(ROOT, file), path.join(dir, file));
    }
    change?.(dir);
    check(releasePinProblems(dir));
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

const rewrite = (dir, file, from, to) => {
  const at = path.join(dir, file);
  const before = readFileSync(at, "utf8");
  const after = before.replace(from, () => to);
  assert.notEqual(after, before, `${file} 에서 바꿀 곳을 못 찾음`);
  writeFileSync(at, after);
};

test("저장소의 버전 자리는 모두 같다", () => {
  assert.deepEqual(releasePinProblems(ROOT), []);
});

test("엔진 CDN 핀만 옛 버전이면 잡는다(0.0.37 에서 실제로 난 일)", () => {
  withCopy(
    (dir) => rewrite(dir, "packages/engine/cdn.js", /ENGINE_VERSION = ['"][^'"]+['"]/, "ENGINE_VERSION = '0.0.1'"),
    (problems) => {
      assert.equal(problems.length, 1);
      assert.match(problems[0], /cdn\.js ENGINE_VERSION: 0\.0\.1/);
    },
  );
});

test("한 패키지 · 잠금 파일 · 문서만 뒤처져도 잡는다", () => {
  const stale = [
    ["packages/react/package.json", /"version": "[^"]+"/, '"version": "0.0.1"'],
    ["packages/editor-core/package-lock.json", /"version": "[^"]+"/, '"version": "0.0.1"'],
    ["docs/launch/STATUS.json", /"stable_npm_version": "[^"]+"/, '"stable_npm_version": "0.0.1"'],
    ["README.md", /@auto-hwp\/react@\d+\.\d+\.\d+/, "@auto-hwp/react@0.0.1"],
  ];
  for (const [file, from, to] of stale) {
    withCopy(
      (dir) => rewrite(dir, file, from, to),
      (problems) => assert.ok(problems.some((line) => line.startsWith(file)), `${file} 를 놓침`),
    );
  }
});
