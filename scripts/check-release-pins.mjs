#!/usr/bin/env node
// 버전을 적는 자리들이 서로 같은지 본다. 빌드 없이 파일만 읽어 1초 안에 끝난다.
//
// 까닭: 0.0.37 에서 packages/engine/cdn.js 의 ENGINE_VERSION 만 0.0.36 으로 남았는데, PR 검사는 엔진 wasm 을
// 빌드하지 않아 초록이었고 합친 뒤 e2e · 발행 · 데모 배포가 모두 멈췄다. 이 확인을 PR 검사의 맨 앞에 둔다.
import { readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

export const PACKAGES = ["engine", "editor-core", "ai-protocol", "react"];

/** 어긋난 자리마다 한 줄. 빈 배열이면 모두 같다. */
export function releasePinProblems(root) {
  const read = (p) => readFileSync(path.join(root, p), "utf8");
  const json = (p) => JSON.parse(read(p));
  const version = json("packages/engine/package.json").version;
  const problems = [];
  const same = (where, found) => {
    if (found !== version) problems.push(`${where}: ${found ?? "없음"} (기준 ${version})`);
  };

  for (const name of PACKAGES) {
    same(`packages/${name}/package.json`, json(`packages/${name}/package.json`).version);
    const lock = json(`packages/${name}/package-lock.json`);
    same(`packages/${name}/package-lock.json`, lock.version);
    same(`packages/${name}/package-lock.json packages[""]`, lock.packages?.[""]?.version);
  }
  same(
    "packages/engine/cdn.js ENGINE_VERSION",
    read("packages/engine/cdn.js").match(/export const ENGINE_VERSION = ['"]([^'"]+)['"]/)?.[1],
  );
  same("docs/launch/STATUS.json stable_npm_version", json("docs/launch/STATUS.json").stable_npm_version);
  for (const readme of ["README.md", "README.en.md"]) {
    const pins = [...read(readme).matchAll(/@auto-hwp\/[a-z-]+@(\d+\.\d+\.\d+)/g)].map((m) => m[1]);
    if (pins.length === 0) problems.push(`${readme}: 설치 명령의 버전을 찾지 못함`);
    for (const pin of new Set(pins)) same(`${readme} 설치 명령`, pin);
  }
  if (!read("CHANGELOG.md").includes(`## [${version}]`)) problems.push(`CHANGELOG.md: [${version}] 절이 없음`);
  return problems;
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const problems = releasePinProblems(path.join(path.dirname(fileURLToPath(import.meta.url)), ".."));
  if (problems.length > 0) {
    console.error(`버전이 어긋난 자리 ${problems.length}곳\n- ${problems.join("\n- ")}`);
    process.exit(1);
  }
  console.log("버전을 적는 자리가 모두 같아요");
}
