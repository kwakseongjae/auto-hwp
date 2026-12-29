// 본문 문단 글자 캐럿 (CARET-GAP §7.4 P2의 UI측 해소) — 순수 헬퍼 + 헤드리스 컨트롤러. DOM 무의존.
//
// ## 왜 셀 캐럿(053)과 다른 길을 가는가 — 엔진 표면 실측
// 053은 `HitTestCell`/`CaretRectCell`(own-render `place.rs` 재구동)로 셀 캐럿을 얻는다. 본문 문단에는
// 그 짝이 **없다**:
//   · `Intent::HitTest`/`CaretRect`(rhwp 글리프 박스, NodeId 주소)는 바이너리 .hwp 문단에 stable_key가
//     없어 `node:null`로 떨어지고(CARET-GAP §2.1), 좌표계도 own-render와 어긋난다(§7.2 — 실측: 본문
//     문단 밴드 위의 점이 rhwp에서는 `in_cell:true`로 나온다). 화면 위에 얹을 수 없는 좌표다.
//   · `PlacedGlyph`에는 provenance가 없다(place.rs 주석) → 엔진이 "이 글리프는 (section,block)의 몇 번째
//     글자"를 알려주는 표면 자체가 없다.
// 대신 **화면에 실제로 그려진 것**을 캐럿 기하의 정본으로 삼는다:
//   · `hitTest`(own_hit_test) → 문단 밴드 `(section, block, x/y/w/h, editable)` = 주소 + 세로 범위,
//   · `pageSvg`(뷰가 주입하는 바로 그 문자열) → 글리프별 `x`/baseline/size,
//   · `blockRuns(section, block)` → 모델 텍스트/스타일,
//   · `SetParagraphRuns` → 런 보존 커밋(평문 variant 금지 — 불변식 5).
// 렌더러는 글리프 1개당 `<text>` 1개를 쓰고 **공백만 건너뛴다**(hwp-render `ch.is_whitespace()`), 그래서
// "밴드 안 글리프 수 == 모델 텍스트의 비공백 문자 수"가 성립하면 정렬은 1:1로 확정된다. 여러 쪽에 나뉜 문단은
// 쪽마다의 밴드를 이어서 센다. 이 등식이 깨지면 캐럿을 **주지 않는다**(018 null 정책 — 틀린 캐럿 금지).
// 벤치마크 4종 실측: 텍스트 있는 본문 문단 밴드 382개 중 379개(99.2%) 정렬 성공, 오정렬 0.
//
// ## 좌표/규약 (셀 캐럿과 동일하게 맞춘 것 — 실측으로 확인)
//   · caret.x   = 그 글자의 advance 박스 왼쪽 = `<text>`의 x (문단 끝은 마지막 글자 x + advance)
//   · caret.top = baseline − height × 0.85 (hwp-typeset `BASELINE_RATIO`)
//   · height    = 그 줄의 최대 글리프 size (실측: cellCaretRect.height / glyph size = 1.000)
// 공백 문자의 x는 그릴 글리프가 없으므로 **관측된 advance로 자가 보정**해 채운다(§`calibrate`).

import type { EngineAdapter } from "./adapter";
import { clampOffset } from "./caret";
import { breakRect, type RangeRect, rectsFromCharBoxes, selRange } from "./caretRange";
import { TypingCoalescer } from "./coalesce";
import { inheritStyleAt, rangeHasStyle, runsText, sliceRuns, spliceRuns, styleRunRange, type ToggleKey } from "./cellCaret";
import { Emitter } from "./events";
import { validFocusAddress, type FocusOffset, type FocusParagraphAddress, type PrepareFocus } from "./focus";
import type { RunStyle } from "./runs";
import type { ApplyBatchOptions, DocSession } from "./session";
import type { BlockHit, CellCaretRect, Intent, RunSpec } from "./types";

/** hwp-typeset `BASELINE_RATIO` — 줄 높이에서 베이스라인이 차지하는 비율(한컴 850/1000 규약). */
const BASELINE_RATIO = 0.85;
/** 폴백 advance 비율(EM 대비): 관측 표본이 없을 때만 쓴다. 전각(한글/한자/가나) vs 반각. */
const FALLBACK_ADV_WIDE = 1.0;
const FALLBACK_ADV_NARROW = 0.5;
/** 폴백 공백 advance 비율 — hwp-typeset의 `SPACE` 상수와 같은 값(EM의 0.3). */
const FALLBACK_SPACE = 0.3;
/** 쪽에 글리프가 하나도 없을 때의 줄 높이(px) — 한글 기본 글자 10pt. */
const FALLBACK_LINE = 40 / 3;
/** 같은 줄로 묶는 baseline 허용 오차(px). SVG는 소수 2자리로 반올림되므로 여유를 조금 준다. */
const BASELINE_EPS = 0.05;

/** 페이지 SVG에서 읽어낸 글리프 하나 — own-render 페이지 px. */
export interface PageGlyph {
  /** advance 박스의 왼쪽 x. */
  x: number;
  /** 베이스라인 y (`<text>`의 y). */
  baseline: number;
  /** 글리프 EM 크기(px). */
  size: number;
  /** 그려진 문자열(보통 1글자; 옛한글은 첫가끝 클러스터 — 어느 쪽이든 모델 문자 1개에 대응). */
  text: string;
  /** 놓인 쪽. 두 쪽에 나뉜 문단을 맞출 때만 적는다. */
  page?: number;
}

/** 모델 문자 1개의 화면 위 자리 — 캐럿 기하의 최소 단위. */
export interface CharBox {
  /** 글자의 advance 박스 왼쪽 x (= 이 글자 앞에 캐럿을 놓을 위치). */
  x: number;
  /** 이 글자의 advance 폭. 비공백은 관측값(다음 글리프와의 차) 우선, 아니면 보정 비율. */
  adv: number;
  /** 이 글자가 놓인 줄의 베이스라인 y. */
  baseline: number;
  /** 이 글자가 놓인 줄의 높이(그 줄 최대 글리프 size) — 캐럿 높이. */
  lineHeight: number;
  /** 0부터 매긴 줄 번호(같은 baseline = 같은 줄). 쪽이 바뀌면 줄도 바뀐다. */
  line: number;
  /** 놓인 쪽. 없으면 부르는 쪽이 준 쪽이다. */
  page?: number;
}

// ── 순수 헬퍼 ────────────────────────────────────────────────────────────────────────────────────

const ATTR_RE = /([\w:.-]+)\s*=\s*"([^"]*)"/g;
const TEXT_RE = /<text\s([^>]*)>([^<]*)<\/text>/g;

/** XML 엔티티 되돌리기 — 렌더러 `esc()`가 쓰는 4종만(그 외는 그대로 나온다). */
function unescapeXml(s: string): string {
  return s.replace(/&quot;/g, '"').replace(/&lt;/g, "<").replace(/&gt;/g, ">").replace(/&amp;/g, "&");
}

/** 페이지 SVG 문자열에서 글리프를 전부 뽑는다(속성 순서에 의존하지 않는 파싱). 좌표는 own-render px —
 *  뷰가 주입하는 바로 그 문자열이므로 화면과 정의상 일치한다. */
export function parsePageGlyphs(svg: string): PageGlyph[] {
  const out: PageGlyph[] = [];
  TEXT_RE.lastIndex = 0;
  let m: RegExpExecArray | null;
  while ((m = TEXT_RE.exec(svg))) {
    const attrs = m[1];
    let x = NaN;
    let y = NaN;
    let size = NaN;
    ATTR_RE.lastIndex = 0;
    let a: RegExpExecArray | null;
    while ((a = ATTR_RE.exec(attrs))) {
      if (a[1] === "x") x = parseFloat(a[2]);
      else if (a[1] === "y") y = parseFloat(a[2]);
      else if (a[1] === "font-size") size = parseFloat(a[2]);
    }
    if (!Number.isFinite(x) || !Number.isFinite(y)) continue;
    out.push({ x, baseline: y, size: Number.isFinite(size) ? size : 0, text: unescapeXml(m[2]) });
  }
  return out;
}

/** 문단 밴드(`hitTest`의 y/h) 안에 baseline이 들어오는 글리프만, 읽기 순서((baseline, x))로.
 *  밴드는 top-level 블록의 세로 띠라 이웃 블록의 글리프를 삼키지 않는다(실측: 오염 0건). */
export function glyphsInBand(glyphs: PageGlyph[], band: { y: number; h: number }): PageGlyph[] {
  return glyphs
    .filter((g) => g.baseline > band.y && g.baseline <= band.y + band.h + 0.5)
    .sort((a, b) => a.baseline - b.baseline || a.x - b.x);
}

/** 전각(한 EM을 다 쓰는) 문자인가 — advance 보정 표본을 폭 계열별로 나누기 위한 최소 분류. */
function isWide(ch: string): boolean {
  const c = ch.codePointAt(0) ?? 0;
  return (
    (c >= 0x1100 && c <= 0x11ff) || // 한글 자모
    (c >= 0x2e80 && c <= 0xa4cf) || // CJK 부수 ~ 이(Yi)
    (c >= 0xac00 && c <= 0xd7a3) || // 한글 음절
    (c >= 0xf900 && c <= 0xfaff) || // CJK 호환 한자
    (c >= 0xfe30 && c <= 0xfe4f) ||
    (c >= 0xff00 && c <= 0xff60) || // 전각 형태
    (c >= 0xffe0 && c <= 0xffe6)
  );
}

function median(xs: number[]): number | null {
  if (xs.length === 0) return null;
  const s = [...xs].sort((a, b) => a - b);
  return s[(s.length - 1) >> 1];
}

const isWs = (ch: string) => /\s/.test(ch);

/** 관측된 글리프 간격에서 advance 비율을 **자가 보정**한다. 폰트가 주입되면(웹 셸의 NanumGothic) 엔진
 *  metrics가 통째로 바뀌므로 상수를 박으면 틀린다 — 같은 줄의 인접 글리프 간격에서 직접 뽑는다.
 *  · 사이에 공백이 0개인 쌍 → 그 글자의 advance 표본(전각/반각별)
 *  · 사이에 공백이 k개인 쌍 → (간격 − 글자 advance) / k = 공백 advance 표본 */
function calibrate(text: string, glyphs: PageGlyph[], modelIdx: number[], lineOf: number[]) {
  const wide: number[] = [];
  const narrow: number[] = [];
  const pairs: { gap: number; k: number; ch: string; size: number }[] = [];
  for (let i = 0; i + 1 < glyphs.length; i++) {
    if (lineOf[i] !== lineOf[i + 1]) continue; // 줄이 바뀌면 x 간격은 advance가 아니다
    const size = glyphs[i].size || glyphs[i + 1].size;
    if (!(size > 0)) continue;
    const gap = glyphs[i + 1].x - glyphs[i].x;
    if (!(gap > 0)) continue;
    const k = modelIdx[i + 1] - modelIdx[i] - 1; // 사이에 낀 공백 문자 수
    const ch = text[modelIdx[i]];
    if (k === 0) (isWide(ch) ? wide : narrow).push(gap / size);
    else pairs.push({ gap, k, ch, size });
  }
  const advWide = median(wide) ?? FALLBACK_ADV_WIDE;
  const advNarrow = median(narrow) ?? FALLBACK_ADV_NARROW;
  const advRatio = (ch: string) => (isWide(ch) ? advWide : advNarrow);
  const spaceSamples = pairs
    .map((p) => (p.gap - advRatio(p.ch) * p.size) / (p.k * p.size))
    .filter((r) => r > 0.02 && r < 1.5);
  const spaceRatio = median(spaceSamples) ?? FALLBACK_SPACE;
  return { advRatio, spaceRatio };
}

/** 모델 텍스트 ↔ 밴드 글리프 1:1 정렬 → 문자별 화면 자리. 정렬 불가면 **null**(018: 틀린 캐럿보다 무캐럿).
 *  불가 조건: 글리프 수 ≠ 비공백 문자 수(문단이 페이지 경계에서 쪼개졌거나 렌더 규약이 바뀐 경우). */
export function alignCharBoxes(text: string, glyphs: PageGlyph[]): CharBox[] | null {
  if (glyphs.length === 0 || text.length === 0) return null;
  const modelIdx: number[] = []; // 글리프 k ↔ 모델 문자 인덱스
  for (let i = 0; i < text.length; i++) if (!isWs(text[i])) modelIdx.push(i);
  if (modelIdx.length !== glyphs.length) return null;

  // 줄 번호 매기기(정렬된 baseline이 바뀌는 지점이 줄 경계) + 줄 높이 = 그 줄 최대 글리프 size.
  const lineOf: number[] = [];
  const lineBaseline: number[] = [];
  const lineHeight: number[] = [];
  const linePage: (number | undefined)[] = [];
  for (let k = 0; k < glyphs.length; k++) {
    const g = glyphs[k];
    const last = lineBaseline.length - 1;
    if (k === 0 || g.page !== linePage[last] || Math.abs(g.baseline - lineBaseline[last]) > BASELINE_EPS) {
      lineBaseline.push(g.baseline);
      lineHeight.push(g.size);
      linePage.push(g.page);
    } else if (g.size > lineHeight[lineHeight.length - 1]) {
      lineHeight[lineHeight.length - 1] = g.size;
    }
    lineOf.push(lineBaseline.length - 1);
  }

  const { advRatio, spaceRatio } = calibrate(text, glyphs, modelIdx, lineOf);
  const boxes: CharBox[] = new Array(text.length);
  const put = (i: number, x: number, adv: number, line: number) => {
    boxes[i] = { x, adv, baseline: lineBaseline[line], lineHeight: lineHeight[line], line };
    if (linePage[line] !== undefined) boxes[i].page = linePage[line];
  };

  // 글리프를 따라가며 커서를 전진시킨다. 비공백은 글리프 x로 **스냅**(정확), 공백은 보정 advance로 채운다.
  let cursor = glyphs[0].x;
  let prevSize = glyphs[0].size || 1;
  let k = 0; // 다음 글리프
  for (let i = 0; i < text.length; i++) {
    const ch = text[i];
    if (k < glyphs.length && modelIdx[k] === i) {
      const g = glyphs[k];
      const line = lineOf[k];
      const size = g.size || prevSize;
      // 다음 글리프가 같은 줄이고 사이에 공백이 없으면 그 간격이 이 글자의 실제 advance다.
      const next = k + 1 < glyphs.length && lineOf[k + 1] === line && modelIdx[k + 1] === i + 1 ? glyphs[k + 1] : null;
      const adv = next ? next.x - g.x : advRatio(ch) * size;
      put(i, g.x, adv, line);
      cursor = g.x + adv;
      prevSize = size;
      k++;
      continue;
    }
    // 공백: 그릴 글리프가 없다.
    //  · 문단 선두 공백(아직 글리프를 하나도 안 지남) → 첫 글리프 x에서 **왼쪽으로 역산**(들여쓰기 자리).
    //  · 그 외(줄 끝의 줄바꿈 공백 포함) → 직전 글자의 오른쪽 끝(cursor)부터 채운다. 줄바꿈에서 먹힌
    //    공백을 다음 줄 왼쪽 여백에 그리면 캐럿이 본문 밖으로 튀므로, 앞 줄 끝에 붙이는 쪽이 옳다.
    const line = k === 0 ? lineOf[0] : lineOf[k - 1];
    const size = (k < glyphs.length ? glyphs[k].size : 0) || prevSize;
    const spaceAdv = spaceRatio * size;
    if (k === 0) {
      let n = 0;
      for (let j = i; j < text.length && modelIdx[0] !== j; j++) n++;
      let x = glyphs[0].x - n * spaceAdv;
      for (let j = 0; j < n; j++, i++) {
        put(i, x, spaceAdv, line);
        x += spaceAdv;
      }
      i--; // 바깥 for 루프의 i++ 보정 — 다음 회차가 첫 글리프의 문자에서 시작하도록
      cursor = glyphs[0].x;
      continue;
    }
    put(i, cursor, spaceAdv, line);
    cursor += spaceAdv;
  }
  // 방어: 한 글자라도 자리를 못 받았으면(있어선 안 될 경로) 캐럿을 만들지 않는다 — 018.
  for (const b of boxes) if (!b) return null;
  return boxes;
}

/** 글리프가 **하나도 없는** 문단(빈 문단 / 공백만 있는 문단 / Enter 로 갓 생긴 문단)의 문자 박스.
 *  근거는 밴드뿐이다: 줄 왼쪽 = `band.x`, 줄 높이 = `band.h`(그 문단이 차지한 한 줄). 실제 글자가 하나라도
 *  생기면 다음 `resolve`에서 글리프 정렬(정확한 경로)로 자동 승격된다 — 이 박스는 "빈 줄에 캐럿을 세우는"
 *  최소 근사일 뿐이고, 그래서 폭(adv)은 0이다. */
export function emptyParaBoxes(band: { x: number; y: number; h: number }, count = 1): CharBox[] {
  if (!(band.h > 0)) return [];
  const box: CharBox = { x: band.x, adv: 0, baseline: band.y + band.h * BASELINE_RATIO, lineHeight: band.h, line: 0 };
  // 모델 글자 수만큼(공백만 있는 문단) 같은 자리를 복제한다 — 오프셋 클램프와 커밋 좌표가 모델과 어긋나지
  // 않게. 어차피 폭이 0이라 캐럿은 한 자리에 머문다(보이지 않는 공백 위에서 정직한 동작).
  return Array.from({ length: Math.max(1, count) }, () => ({ ...box }));
}

/** 띠의 높이가 이보다 작으면 줄이 없는 것이다 — 엔진이 쪽 끝에 감춘 빈 문단은 높이 0 으로 온다. */
const MIN_LINE = 1;

/** The band to stand in for a blank paragraph the engine keeps hidden at the foot of a page (구역 설정 「빈 줄 감추기」):
 *  it has a place but no height, so it borrows the size of the last glyph above it. The page's layout is untouched, and
 *  the first typed character moves the paragraph to the next page. */
function hiddenLineBand(band: BlockHit, glyphs: PageGlyph[]): { x: number; y: number; h: number } {
  let above: PageGlyph | null = null;
  for (const g of glyphs) {
    if (g.size > 0 && g.baseline <= band.y + BASELINE_EPS && (!above || g.baseline >= above.baseline)) above = g;
  }
  return { x: band.x, y: band.y, h: above?.size ?? FALLBACK_LINE };
}

/** 오프셋 → 캐럿 사각형. `offset == 길이`(문단 끝)는 마지막 글자의 오른쪽 끝. 셀 캐럿과 동일 규약:
 *  past-end는 **클램프**되어 사각형을 돌려준다(null 아님). 박스가 없으면 null. */
export function bodyCaretRectAt(boxes: CharBox[], offset: number, page: number): CellCaretRect | null {
  if (boxes.length === 0) return null;
  const o = clampOffset(offset, boxes.length);
  const b = o < boxes.length ? boxes[o] : boxes[boxes.length - 1];
  const x = o < boxes.length ? b.x : b.x + b.adv;
  return { page: b.page ?? page, x, top: b.baseline - b.lineHeight * BASELINE_RATIO, height: b.lineHeight };
}

/** 문단 위의 점 → 오프셋. 두 쪽에 나뉜 문단이면 그 쪽에 놓인 글자만 본다. 문단이 없는 쪽이면 가까운 끝.
 *  `own` = 쪽을 적지 않은 상자의 쪽. */
function offsetOnPage(boxes: CharBox[], own: number, page: number, x: number, y: number): number {
  const at = boxes.findIndex((b) => (b.page ?? own) === page);
  if (at < 0) return page < (boxes[0]?.page ?? own) ? 0 : boxes.length;
  return at + bodyOffsetAtPoint(boxes.filter((b) => (b.page ?? own) === page), x, y);
}

/** 줄 하나 안에서 x에 가장 가까운 글자 경계. 글자 중앙보다 왼쪽이면 그 앞, 아니면 뒤. */
function offsetInLine(boxes: CharBox[], line: number, x: number): number {
  let first = -1;
  let last = -1;
  for (let i = 0; i < boxes.length; i++) {
    if (boxes[i].line !== line) continue;
    if (first < 0) first = i;
    last = i;
  }
  if (first < 0) return 0;
  for (let i = first; i <= last; i++) {
    const b = boxes[i];
    if (x < b.x + b.adv / 2) return i;
  }
  return last + 1;
}

/** 페이지 px 클릭 → 문단 안 글자 오프셋. 줄은 y가 든 줄, 없으면 **가장 가까운** 줄(`block_at`의 근접
 *  스냅 규칙과 같은 정신). 줄 안에서는 글자 경계로 스냅한다. */
export function bodyOffsetAtPoint(boxes: CharBox[], x: number, y: number): number {
  if (boxes.length === 0) return 0;
  const lines = new Map<number, CharBox>();
  for (const b of boxes) if (!lines.has(b.line)) lines.set(b.line, b);
  let best = -1;
  let bestDist = Infinity;
  for (const [line, b] of lines) {
    const top = b.baseline - b.lineHeight * BASELINE_RATIO;
    if (y >= top && y <= top + b.lineHeight) return offsetInLine(boxes, line, x);
    const d = y < top ? top - y : y - (top + b.lineHeight);
    if (d < bestDist) {
      bestDist = d;
      best = line;
    }
  }
  return offsetInLine(boxes, best, x);
}

/** 위/아래 방향키: 같은 x를 유지한 채 이웃 줄로. 이동할 줄이 없으면 오프셋 그대로(클램프). */
export function bodyLineMove(boxes: CharBox[], offset: number, delta: number): number {
  if (boxes.length === 0) return 0;
  const o = clampOffset(offset, boxes.length);
  const cur = o < boxes.length ? boxes[o] : boxes[boxes.length - 1];
  const x = o < boxes.length ? cur.x : cur.x + cur.adv;
  const target = cur.line + delta;
  if (!boxes.some((b) => b.line === target)) return o;
  return offsetInLine(boxes, target, x);
}

// ── 컨트롤러 ──────────────────────────────────────────────────────────────────────────────────────

/** 본문 캐럿의 모델 절반: 문단 주소 + 그 안의 오프셋. (셀 캐럿의 `CellCaretAnchor` 대응) */
export interface BodyCaretAnchor {
  section: number;
  block: number;
  /** 문단 텍스트 안의 char 오프셋, `0..=paraLen`. 선택의 **이동단**(focus). */
  offset: number;
  /** 선택 범위의 **고정단**(anchor) — 셀 캐럿과 같은 규약(caretRange.ts). `offset` 과 같으면 범위 없음. */
  selAnchor: number;
  /** 고정단이 선 문단의 블록(#703). `block` 과 같으면 적지 않는다 — 그때는 `selAnchor` 만으로 범위가 정해진다. */
  selBlock?: number;
  /** 문단의 char 수 — 캐럿 이동의 클램프 한계. */
  paraLen: number;
}

/** 살아 있는 본문 캐럿: 모델 앵커 + 기하(own-render 페이지 px + 그 페이지). */
export interface BodyCaretState {
  anchor: BodyCaretAnchor;
  rect: CellCaretRect;
  /** 선택 범위의 줄별 하이라이트(범위가 없으면 빈 배열). */
  rects: RangeRect[];
}

/** 문단 하나 안의 자리. */
interface BodyPoint {
  block: number;
  offset: number;
}

/** 문단이 한 쪽에 남긴 띠. */
interface PageBand {
  page: number;
  hit: BlockHit;
}

/** 문단 하나의 글자 자리. `page` 는 첫 글자(빈 문단이면 그 줄)의 쪽이고, 글자마다의 쪽은 상자에 있다. */
interface ParaGeometry {
  page: number;
  boxes: CharBox[];
  text: string;
}

/** 범위가 지나는 문단 하나. */
interface RangePara {
  block: number;
  page: number;
  len: number;
  /** 글자 자리. 글자를 맞추지 못한 문단은 `null` 이다 — 범위가 지나갈 수는 있어도 끝이 설 수는 없다. */
  boxes: CharBox[] | null;
  /** 이 문단의 띠(쪽마다 하나). */
  bands: PageBand[];
}

const isRanged = (a: BodyCaretAnchor): boolean => a.selBlock !== undefined || a.selAnchor !== a.offset;

/** 범위를 접어 `offset` 에 선 앵커. */
function collapsed(a: BodyCaretAnchor, offset: number): BodyCaretAnchor {
  const { selBlock: _, ...rest } = a;
  return { ...rest, offset, selAnchor: offset };
}

/** 고른 범위의 두 끝, 문서 순서로. */
function ends(a: BodyCaretAnchor): { lo: BodyPoint; hi: BodyPoint } {
  const fixed = { block: a.selBlock ?? a.block, offset: a.selAnchor };
  const focus = { block: a.block, offset: a.offset };
  const forward = fixed.block < focus.block || (fixed.block === focus.block && fixed.offset <= focus.offset);
  return forward ? { lo: fixed, hi: focus } : { lo: focus, hi: fixed };
}

/// BodyCaretController — 본문 문단 캐럿의 헤드리스 절반. 셀 캐럿(053)과 같은 계약:
///  1. null 정책(018) — 텍스트 밖 클릭/정렬 실패/주소 미해소는 전부 `null`, throw 없음.
///  2. 클램프 — 오프셋은 항상 `[0, paraLen]`.
///  3. 커밋은 오직 `SetParagraphRuns`(런 보존 variant — 불변식 5), 키 하나 = undo 하나,
///     `DocSession.applyBatch` 경유(레이아웃 무효화/undo 장부 일관).
/// 모든 비동기 진입점은 CHAIN되어 빠른 연타에서도 순서가 보장된다.
export class BodyCaretController {
  private state: BodyCaretState | null = null;
  /** #369 — groups consecutive keystrokes into word-level undo steps. */
  private typing = new TypingCoalescer();
  /** #368 — the last `clickAt` landed on a body paragraph the host's edit policy refuses. */
  lastClickVetoed = false;
  private changed = new Emitter<BodyCaretState | null>();
  private chain: Promise<unknown> = Promise.resolve();
  /** 마우스 글자 드래그가 이 문단을 소유하는 동안 true. 포인터 이동은 React state 없이 여기로 온다. */
  private dragging = false;
  /** #699 — 살아 있는 캐럿 밖에서 누른 드래그의 시작 자리와 그 문단의 기하. 끌리기 전에는 아무것도 바꾸지 않는다. */
  private pressed: { anchor: BodyCaretAnchor; boxes: CharBox[]; page: number } | null = null;
  /** `endDrag()` 뒤 늦게 돌아온 hit-test가 dragging=true를 부활시키지 못하게 하는 취소 세대. */
  private dragGeneration = 0;
  /** 현재 문단의 문자 박스 캐시 — 방향키 이동은 이걸로 즉답(엔진 왕복 0). 커밋 때 갱신된다. */
  private boxes: CharBox[] | null = null;
  private page = 0;
  private focusVersion = 0;
  /** 가장 새 `dragTo` — 밀린 포인터 자리는 건너뛰고 마지막 자리만 푼다. */
  private dragSeq = 0;
  /** 문단을 건너는 범위가 지나는 문단들(블록 → 기하). 범위가 한 문단이면 비어 있다. */
  private paras = new Map<number, RangePara>();
  /** 쪽의 띠와 문단의 기하 메모 — 끄는 동안 포인터마다 다시 묻지 않게. 레이아웃이 바뀌면 버린다. */
  private bandMemo = new Map<number, BlockHit[]>();
  private paraMemo = new Map<string, RangePara | null>();
  private glyphMemo = new Map<number, PageGlyph[]>();
  /** 제 편집을 보내는 동안 true — 끝나면 제가 다시 세우므로 따라가지 않는다. */
  private committing = false;
  /** 글이 줄어 끌려 온 캐럿의 원래 자리 — 다시 실행으로 글이 돌아오면 캐럿도 돌아간다. */
  private wish: { on: BodyCaretAnchor; want: BodyCaretAnchor } | null = null;
  /** 밖에서 온 편집을 따라 다시 세운 자리를 알리는 동안 true — 듣는 쪽이 입력 초점을 가져오지 않게(#715). */
  following = false;

  constructor(
    private adapter: EngineAdapter,
    private session: DocSession,
  ) {
    this.session.onLayoutInvalidated(() => {
      this.focusVersion++;
      this.bandMemo.clear();
      this.paraMemo.clear();
      this.glyphMemo.clear();
      if (!this.committing && this.state) this.follow();
    });
  }

  /** 밖에서 온 편집(제안 확정 · 실행취소 · 정렬 · 글자 크기) 뒤에 캐럿과 고른 범위를 글이 옮겨 간 자리에 다시 세운다(#715).
   *  글이 줄었으면 두 끝을 새 길이에 맞추고, 그 문단이 없어졌으면 캐럿도 사라진다. */
  private follow(): void {
    const version = this.focusVersion;
    // 기다리는 사이 캐럿이 풀렸거나(문서 교체 · Escape) 더 새 편집이 왔다 — 되살리지도 지우지도 않는다
    const stale = () => version !== this.focusVersion;
    void this.enqueue(async () => {
      const a = this.state?.anchor;
      if (!a || stale()) return;
      const want = this.wish?.on === a ? this.wish.want : a;
      await this.resettle(want, stale);
      const now = this.state?.anchor;
      this.wish = now && !stale() ? { on: now, want } : null;
    });
  }

  /** 두 끝을 그대로 두고 기하만 다시 잡는다. `stale` 을 주면 밖에서 온 편집을 따라가는 것이다. */
  private async resettle(a: BodyCaretAnchor, stale?: () => boolean): Promise<void> {
    if (a.selBlock === undefined) return this.reanchor(a.section, a.block, a.offset, a.selAnchor, stale);
    const fixed = { block: a.selBlock, offset: a.selAnchor };
    if (!(await this.stretch(a.section, fixed, a.block, () => a.offset, this.page, true, stale))) this.clear(true);
  }

  private async commit(batch: Intent[], options?: ApplyBatchOptions): Promise<void> {
    this.committing = true;
    try {
      await this.session.applyBatch(batch, options);
    } finally {
      this.committing = false;
    }
  }

  /** 이 백엔드가 본문 캐럿을 답할 수 있는가(018: 없는 메서드 = 기능 off). */
  get supported(): boolean {
    // `hitTest`/`pageSvg`는 EngineAdapter 필수 멤버라 선택적인 `blockRuns` 유무가 곧 지원 여부다.
    return !!this.adapter.blockRuns;
  }

  get(): BodyCaretState | null {
    return this.state;
  }

  onChange(l: (s: BodyCaretState | null) => void): () => void {
    return this.changed.on(l);
  }

  /** 캐럿 제거(Escape / 포커스 상실 / 문서 교체). 실제로 지워질 때만 emit. */
  clear(following = false): void {
    this.focusVersion++;
    this.dragGeneration++;
    this.dragging = false;
    this.pressed = null;
    this.boxes = null;
    this.paras.clear();
    this.bandMemo.clear();
    this.paraMemo.clear();
    this.glyphMemo.clear();
    if (this.state) {
      this.state = null;
      this.following = following;
      this.changed.emit(null);
      this.following = false;
    }
  }

  /** #368 — drop the caret when the host's edit policy no longer allows its paragraph. */
  revalidate(): void {
    this.paraMemo.clear();
    const a = this.state?.anchor;
    if (a && !this.session.canEdit({ kind: "paragraph", section: a.section, block: a.block, intent: "SetParagraphRuns" })) this.clear();
  }

  private enqueue<T>(fn: () => Promise<T>): Promise<T> {
    const p = this.chain.then(fn);
    this.chain = p.catch(() => undefined);
    return p;
  }

  /** #507 — find a model paragraph's own-render band and resolve its existing glyph lane. No state
   *  changes until geometry and shell preparation both succeed (including empty paragraphs). */
  focusAt(addr: FocusParagraphAddress, offset: FocusOffset = 0, prepare?: PrepareFocus): Promise<BodyCaretState | null> {
    if (!validFocusAddress(addr) || !this.supported || !this.adapter.blocksInRect) return Promise.resolve(null);
    return this.enqueue(async () => {
      const version = this.focusVersion;
      const target = { kind: "paragraph" as const, section: addr.section, block: addr.block, intent: "SetParagraphRuns" };
      if (!this.session.canEdit(target)) return null;
      // 문단은 여러 쪽에 띠를 남길 수 있다 — 잇달은 쪽의 띠를 모두 모아 맞춘다.
      const bands: PageBand[] = [];
      for (let page = 0; page < this.session.pages; page++) {
        const hits = await this.adapter.blocksInRect!(page, 0, 0, 1e6, 1e6);
        const own = hits.filter((b) => b.section === addr.section && b.block === addr.block && b.kind === "paragraph" && b.editable);
        if (own.length === 0 && bands.length > 0) break;
        bands.push(...own.map((hit) => ({ page, hit })));
      }
      const geo = await this.resolve(bands);
      if (!geo) return null;
      const at = offset === "end" ? geo.text.length : clampOffset(offset, geo.text.length);
      const rect = bodyCaretRectAt(geo.boxes, at, geo.page);
      if (!rect || (prepare && !(await prepare(rect))) || version !== this.focusVersion || !this.session.canEdit(target)) return null;
      this.endDrag();
      this.typing.reset();
      this.boxes = geo.boxes;
      this.page = geo.page;
      this.emit({ section: addr.section, block: addr.block, offset: at, selAnchor: at, paraLen: geo.text.length });
      return this.state;
    });
  }

  /** 한 문단의 띠(쪽마다 하나) + 모델 텍스트 + 페이지 SVG를 읽어 문자 박스를 만든다. 여러 쪽에 나뉜 문단은 띠마다의
   *  글리프를 쪽 차례로 이어 맞춘다. 정렬 실패 = null(018).
   *  **글리프가 없는 문단**(빈 문단 / Enter 로 갓 생긴 문단)은 띠 하나로 빈 줄 박스를 만든다 — 그래야 Enter 뒤에도
   *  캐럿이 남는다(글자가 생기는 순간 글리프 정렬로 승격). 다음 쪽으로 밀린 빈 문단은 앞 쪽에 빈 띠 한 조각을
   *  남기므로 가장 큰 띠를 쓴다. */
  private async resolve(bands: PageBand[]): Promise<ParaGeometry | null> {
    if (bands.length === 0) return null;
    const { section, block } = bands[0].hit;
    const text = runsText(await this.adapter.blockRuns!(section, block));
    if (text.trim().length === 0) {
      const { page, hit } = bands.reduce((a, b) => (b.hit.h > a.hit.h ? b : a));
      const line = hit.h > MIN_LINE ? hit : hiddenLineBand(hit, await this.glyphsOf(page));
      return { page, boxes: emptyParaBoxes(line, text.length), text };
    }
    const glyphs: PageGlyph[] = [];
    for (const { page, hit } of [...bands].sort((a, b) => a.page - b.page)) {
      for (const g of glyphsInBand(await this.glyphsOf(page), hit)) glyphs.push({ ...g, page });
    }
    const boxes = alignCharBoxes(text, glyphs);
    return boxes && { page: boxes[0].page!, boxes, text };
  }

  private async glyphsOf(page: number): Promise<PageGlyph[]> {
    let glyphs = this.glyphMemo.get(page);
    if (!glyphs) this.glyphMemo.set(page, (glyphs = parsePageGlyphs(await this.adapter.pageSvg(page))));
    return glyphs;
  }

  /** 찾은 띠에, 그 문단이 앞뒤 쪽에 이어 남긴 띠를 더한다(긴 문단은 세 쪽을 넘기도 한다). */
  private async spread(found: PageBand[]): Promise<PageBand[]> {
    if (!this.adapter.blocksInRect || found.length === 0) return found;
    const { section, block } = found[0].hit;
    const out = [...found];
    const pages = found.map((b) => b.page);
    for (const [start, step] of [[Math.min(...pages), -1], [Math.max(...pages), 1]]) {
      for (let page = start + step; page >= 0 && page < this.session.pages; page += step) {
        const more = (await this.bandsOf(page)).filter((h) => h.section === section && h.block === block && h.kind === "paragraph");
        if (more.length === 0) break;
        out.push(...more.map((hit) => ({ page, hit })));
      }
    }
    return out;
  }

  /** 편집 가능한 **본문 문단** 밴드만 통과시킨다. 표/그림/구조 문단은 이 캐럿의 대상이 아니다.
   *  `own_hit_test`는 빈 곳을 눌러도 가장 가까운 밴드를 돌려주므로(근접 스냅), 클릭 y가 밴드 **안**일
   *  때만 캐럿을 준다 — 여백 클릭이 엉뚱한 문단에 캐럿을 남기지 않게. */
  private bandFor(hit: BlockHit | null, y: number): BlockHit | null {
    if (!hit || hit.kind !== "paragraph" || !hit.editable) return null;
    if (y < hit.y || y > hit.y + hit.h) return null;
    return hit;
  }

  /** 페이지 로컬 px 클릭 → 본문 캐럿. 본문 텍스트가 아니면 `null`(+ 캐럿 해제).
   *  `extend`(Shift+클릭)는 고정단을 유지해 범위를 만든다. 다른 문단이면 사이의 문단이 모두 고칠 수 있는
   *  본문일 때만 잇고(#703), 아니면 새 캐럿이다. */
  clickAt(page: number, x: number, y: number, extend = false): Promise<BodyCaretState | null> {
    if (!this.supported) return Promise.resolve(null);
    return this.enqueue(async () => {
      this.lastClickVetoed = false;
      const band = this.bandFor((await this.adapter.hitTest(page, x, y)) ?? null, y);
      if (!band) {
        this.clear();
        return null;
      }
      if (!this.session.canEdit({ kind: "paragraph", section: band.section, block: band.block, intent: "SetParagraphRuns" })) {
        this.lastClickVetoed = true; // #368 — read-only paragraph: no caret, and drop the old one
        this.clear();
        return null;
      }
      const geo = await this.resolve(await this.spread([{ page, hit: band }]));
      if (!geo) {
        this.clear();
        return null;
      }
      const prev = extend && this.state?.anchor.section === band.section ? this.state.anchor : undefined;
      const offset = offsetOnPage(geo.boxes, geo.page, page, x, y);
      const fixed = prev && { block: prev.selBlock ?? prev.block, offset: prev.selAnchor };
      if (fixed && fixed.block !== band.block && (await this.stretch(band.section, fixed, band.block, () => offset, page, true))) {
        return this.state;
      }
      const same = fixed?.block === band.block;
      this.boxes = geo.boxes;
      this.page = geo.page;
      this.emit({
        section: band.section,
        block: band.block,
        offset,
        selAnchor: same ? clampOffset(fixed!.offset, geo.text.length) : offset,
        paraLen: geo.text.length,
      });
      return this.state;
    });
  }

  /** 마우스 텍스트 드래그 시작. 시작점이 새 `{anchor, focus}`의 anchor가 된다. 살아 있는 캐럿과 같은 문단
   *  밴드면 기존 범위를 바로 접고, 다른 문단이면(#699 — 캐럿이 없을 때도) 누른 자리만 적어 두었다가 첫
   *  `dragTo` 에 캐럿을 옮긴다. 문단 상자 밖(여백)에서 누르면 소유하지 않는다 — 상자 고르기의 자리다. */
  beginDragAt(page: number, x: number, y: number): Promise<boolean> {
    if (!this.supported) return Promise.resolve(false);
    const generation = ++this.dragGeneration;
    this.dragging = false;
    this.pressed = null;
    return this.enqueue(async () => {
      const band = this.bandFor((await this.adapter.hitTest(page, x, y)) ?? null, y);
      if (generation !== this.dragGeneration || !band) return false;
      const a = this.state?.anchor;
      if (!a || !this.boxes?.some((b) => (b.page ?? this.page) === page) || band.section !== a.section || band.block !== a.block) {
        const { section, block } = band;
        if (!this.session.canEdit({ kind: "paragraph", section, block, intent: "SetParagraphRuns" })) return false;
        const geo = await this.resolve(await this.spread([{ page, hit: band }]));
        if (generation !== this.dragGeneration || !geo) return false;
        // 밴드의 가로가 글보다 좁게 오는 백엔드도 있다 — 글자 상자까지 합쳐 잰다.
        const left = Math.min(band.x, ...geo.boxes.map((b) => b.x));
        const right = Math.max(band.x + band.w, ...geo.boxes.map((b) => b.x + b.adv));
        if (x < left || x > right) return false;
        const at = offsetOnPage(geo.boxes, geo.page, page, x, y);
        this.pressed = { anchor: { section, block, offset: at, selAnchor: at, paraLen: geo.text.length }, boxes: geo.boxes, page: geo.page };
        this.dragging = true;
        return true;
      }
      this.dragging = true;
      this.emit(collapsed(a, offsetOnPage(this.boxes, this.page, page, x, y)));
      return true;
    });
  }

  /** 소유한 마우스 드래그의 focus를 화면 점으로 옮긴다. 다른 문단에 닿으면 범위가 문단을 건넌다(#703) — 표 ·
   *  그림 · 고칠 수 없는 문단 앞에서는 멈추고, 포인터 밑에 아무 문단도 없으면 지금 문단 안에 클램프된다. */
  dragTo(page: number, x: number, y: number): Promise<boolean> {
    const seq = ++this.dragSeq;
    return this.enqueue(async () => {
      if (this.dragging && seq !== this.dragSeq) return true; // 더 새 자리가 줄에 있다
      if (this.dragging && this.pressed) {
        this.typing.reset();
        this.boxes = this.pressed.boxes;
        this.page = this.pressed.page;
      }
      const a = this.pressed?.anchor ?? this.state?.anchor;
      this.pressed = null;
      if (!this.dragging || !a || !this.boxes) return false;
      const hit = this.adapter.blocksInRect ? await this.adapter.hitTest(page, x, y) : null;
      if (!this.dragging) return false; // 그 사이 끝난 드래그
      const fixed = { block: a.selBlock ?? a.block, offset: a.selAnchor };
      if (hit && hit.section === a.section && (hit.block !== a.block || a.selBlock !== undefined)) {
        const at = (p: RangePara) => offsetOnPage(p.boxes!, p.page, page, x, y);
        if (a !== this.state?.anchor) this.emit(a); // 막 끌리기 시작한 드래그 — 고정단의 기하가 먼저 선다
        await this.stretch(a.section, fixed, hit.block, at, page);
        return true;
      }
      this.emit({ ...a, offset: clampOffset(offsetOnPage(this.boxes, this.page, page, x, y), a.paraLen) });
      return true;
    });
  }

  /** 포인터 종료/취소. 선택 범위는 남기고 드래그 소유권만 놓는다. */
  endDrag(): void {
    this.dragGeneration++;
    this.dragging = false;
    this.pressed = null;
  }

  /** 좌우 방향키: 문단 안에서 `delta`만큼. 기하는 캐시된 박스로 즉답(엔진 왕복 없음).
   *  범위가 살아 있으면 한 칸 움직이는 대신 **가까운 끝으로 접힌다**(워드프로세서 관례). */
  move(delta: number): Promise<BodyCaretState | null> {
    return this.enqueue(async () => {
      const a = this.state?.anchor;
      if (!a || !this.boxes) return null;
      if (delta !== 0 && isRanged(a)) {
        const { lo, hi } = ends(a);
        this.collapseTo(a, delta < 0 ? lo : hi);
        return this.state;
      }
      this.emit(collapsed(a, clampOffset(a.offset + delta, a.paraLen)));
      return this.state;
    });
  }

  /** 위/아래 방향키: 같은 x를 유지한 채 이웃 줄로(한 줄 문단이면 제자리). 범위는 접힌다. */
  moveLine(delta: number): Promise<BodyCaretState | null> {
    return this.enqueue(async () => {
      const a = this.state?.anchor;
      if (!a || !this.boxes) return null;
      this.emit(collapsed(a, bodyLineMove(this.boxes, a.offset, delta)));
      return this.state;
    });
  }

  /** Shift+←/→ — 고정단은 두고 이동단만 옮긴다(범위 확장/축소). 문단 끝에서는 이웃 문단으로 넘어간다. */
  extend(delta: number): Promise<BodyCaretState | null> {
    return this.enqueue(async () => {
      const a = this.state?.anchor;
      if (!a || !this.boxes) return null;
      const offset = a.offset + delta;
      const fixed = { block: a.selBlock ?? a.block, offset: a.selAnchor };
      const over = offset < 0 ? -1 : offset > a.paraLen ? 1 : 0;
      if (over && (await this.stretch(a.section, fixed, a.block + over, (p) => (over > 0 ? 0 : p.len), this.page, true))) return this.state;
      this.emit({ ...a, offset: clampOffset(offset, a.paraLen) });
      return this.state;
    });
  }

  /** Shift+↑/↓ — 줄 단위 범위 확장(같은 x 유지). 첫 줄 · 끝 줄에서는 이웃 문단의 가까운 줄로. */
  extendLine(delta: number): Promise<BodyCaretState | null> {
    return this.enqueue(async () => {
      const a = this.state?.anchor;
      if (!a || !this.boxes) return null;
      const cur = this.boxes[Math.min(a.offset, this.boxes.length - 1)];
      if (!this.boxes.some((b) => b.line === cur.line + delta)) {
        const x = this.state!.rect.x;
        const near = (p: RangePara) => offsetInLine(p.boxes!, delta > 0 ? 0 : p.boxes![p.boxes!.length - 1].line, x);
        const fixed = { block: a.selBlock ?? a.block, offset: a.selAnchor };
        if (await this.stretch(a.section, fixed, a.block + delta, near, this.page, true)) return this.state;
      }
      this.emit({ ...a, offset: bodyLineMove(this.boxes, a.offset, delta) });
      return this.state;
    });
  }

  /** ⌘A — 본문 전체(#703). 표 · 그림이나 고칠 수 없는 문단은 건너지 않으므로 캐럿이 선 자리에서 양쪽으로 갈 수 있는
   *  데까지다. `"all"` = 문서의 글을 다 골랐다, `"part"` = 막혀서 일부만, `null` = 캐럿이 없다. */
  selectAll(): Promise<"all" | "part" | null> {
    return this.enqueue(async () => {
      const a = this.state?.anchor;
      if (!a || !this.boxes) return null;
      if (!this.adapter.blocksInRect) {
        this.emit({ ...collapsed(a, a.paraLen), selAnchor: 0 });
        return "part";
      }
      const last = this.session.pages - 1;
      /** 캐럿에서 `step` 쪽으로 이어진 문단 가운데 끝이 설 수 있는 가장 먼 것. */
      const reach = async (step: 1 | -1): Promise<number> => {
        let far = a.block;
        for (let b = a.block + step; ; b += step) {
          const p = await this.paraAt(a.section, b, 0, last);
          if (!p) return far;
          if (p.boxes) far = b;
        }
      };
      const [from, to] = [await reach(-1), await reach(1)];
      if (!(await this.stretch(a.section, { block: from, offset: 0 }, to, (p) => p.len, this.page, true))) return null;
      const outside = (h: BlockHit) => h.section !== a.section || h.block < from || h.block > to;
      for (let page = 0; page <= last; page++) if ((await this.bandsOf(page)).some(outside)) return "part";
      return "all";
    });
  }

  /** 캐럿에 글자 삽입 — `SetParagraphRuns` 하나 = undo 하나(키 입력 커밋 레인).
   *  범위가 있으면 그 범위를 **대체**한다. */
  insertText(text: string): Promise<boolean> {
    return this.enqueue(() => this.splice(text, 0, true));
  }

  /** 클립보드 평문 붙여넣기. 개행도 run text 안의 bare separator로 포함해 SetParagraphRuns **하나**로
   *  보낸다. `DocSession.applyBatch`는 JS 장부만 한 배치일 뿐 엔진 호출은 N회라 SplitParagraph 연쇄는
   *  중간 실패 시 부분 변경을 남긴다. native atomic multi-op API가 생기기 전에는 구조 분할보다
   *  "붙여넣기 한 번 = engine undo 한 번"을 우선한다. 범위가 살아 있으면 그 범위를 대체한다. */
  pasteText(text: string): Promise<boolean> {
    const normalized = text.replace(/\r\n?/g, "\n");
    if (normalized.length === 0) return Promise.resolve(false);
    return this.enqueue(() => this.splice(normalized, 0));
  }

  /** 백스페이스: 범위가 있으면 범위 삭제, 없으면 캐럿 **앞** 한 글자 삭제.
   *  문단 맨 앞이면 **앞 문단과 병합**(`MergeParagraph`) — 앞이 표/구조 문단이면 엔진이 거절하고 no-op. */
  deleteBack(): Promise<boolean> {
    return this.enqueue(async () => {
      const a = this.state?.anchor;
      if (a && !isRanged(a) && a.offset === 0) return this.mergeBack();
      return this.splice("", 1);
    });
  }

  /** 고른 범위의 런(서식 포함). 범위가 없으면 null. 읽기 전용 — 셀 캐럿과 같은 규약. */
  readRange(): Promise<RunSpec[] | null> {
    return this.enqueue(async () => {
      const a = this.state?.anchor;
      if (!a || !this.supported || !isRanged(a)) return null;
      const parts = (await this.pieces(a)).map((p) => (p.end > p.start ? sliceRuns(p.runs, p.start, p.end) : []));
      return parts.flatMap((runs, i) => (i > 0 ? [{ text: "\n" }, ...runs] : runs));
    });
  }

  /** 고른 범위를 지운다(undo 하나). 범위가 없으면 아무것도 지우지 않고 false. */
  deleteRange(): Promise<boolean> {
    return this.enqueue(async () => {
      const a = this.state?.anchor;
      return !!a && isRanged(a) && this.splice("", 0);
    });
  }

  /** Enter — 캐럿 자리에서 문단을 둘로 나눈다(`SplitParagraph` 하나 = undo 하나). 범위가 있으면 먼저
   *  그 범위를 지우고 나눈다(워드프로세서 관례)… 는 두 번의 커밋이 되므로 v1은 **범위를 지운 뒤 나누는
   *  것을 한 배치**로 보낸다(undo 하나). 커밋 뒤 캐럿은 새 문단의 맨 앞으로 간다. */
  splitParagraph(): Promise<boolean> {
    return this.enqueue(async () => {
      const a = this.state?.anchor;
      if (!a || !this.supported) return false;
      if (a.selBlock !== undefined) return this.replaceAcross(a, null);
      const runs = await this.adapter.blockRuns!(a.section, a.block);
      const text = runsText(runs);
      const { start, end } = selRange(a.selAnchor, a.offset);
      const at = clampOffset(end > start ? start : a.offset, text.length);
      const batch: Intent[] = [];
      if (end > start) {
        // 범위를 먼저 지운다 — 같은 배치라 undo 하나로 둘 다 되돌아간다.
        batch.push({ intent: "SetParagraphRuns", section: a.section, block: a.block, runs: spliceRuns(runs, end, end - start, "") });
      }
      batch.push({ intent: "SplitParagraph", section: a.section, block: a.block, at });
      this.typing.reset();
      await this.commit(batch);
      // 새 문단은 block + 1, 캐럿은 그 맨 앞. 밴드를 다시 찾아 기하를 잡는다(실패하면 캐럿만 사라진다).
      await this.reanchor(a.section, a.block + 1, 0);
      return true;
    });
  }

  /** ⌘B/⌘I 등 — 선택 범위에만 굵게/기울임/밑줄/취소선 토글. 같은 `SetParagraphRuns` 레인(undo 하나). */
  toggleStyle(key: ToggleKey): Promise<boolean> {
    return this.enqueue(async () => {
      const a = this.state?.anchor;
      if (!a || !this.supported) return false;
      const pieces = (isRanged(a) ? await this.pieces(a) : []).filter((p) => p.end > p.start);
      if (pieces.length === 0) return false;
      const on = !pieces.every((p) => rangeHasStyle(p.runs, p.start, p.end, key));
      this.typing.reset();
      await this.commit(
        pieces.map((p) => ({ intent: "SetParagraphRuns", section: a.section, block: p.block, runs: styleRunRange(p.runs, p.start, p.end, key, on) })),
      );
      // 서식은 글자 폭을 바꾼다 → 기하를 다시 잡되 **선택은 유지**한다(연속 ⌘B/⌘I 가 가능하게).
      await this.resettle(a);
      return true;
    });
  }

  /** 캐럿 자리에서 입력/조합될 텍스트가 물려받을 런 스타일(059 IME 미리보기 소스). 읽기 전용. */
  async styleAtCaret(): Promise<RunStyle | null> {
    const a = this.state?.anchor;
    if (!a || !this.supported) return null;
    const runs = await this.adapter.blockRuns!(a.section, a.block);
    return inheritStyleAt(runs, a.offset);
  }

  private emit(anchor: BodyCaretAnchor, following = false): void {
    const rect = this.boxes ? bodyCaretRectAt(this.boxes, anchor.offset, this.page) : null;
    if (!rect) {
      this.clear(following);
      return;
    }
    if (anchor.selBlock === undefined) this.paras.clear();
    const { start, end } = selRange(anchor.selAnchor, anchor.offset);
    const rects = anchor.selBlock !== undefined ? this.rectsAcross(anchor) : rectsFromCharBoxes(this.boxes!, start, end, this.page);
    this.state = { anchor, rect, rects };
    this.following = following;
    this.changed.emit(this.state);
    this.following = false;
  }

  // ── 문단을 건너는 범위(#703) ──────────────────────────────────────────────────────────────────

  /** 쪽 하나의 블록 띠. */
  private async bandsOf(page: number): Promise<BlockHit[]> {
    let bands = this.bandMemo.get(page);
    if (!bands) this.bandMemo.set(page, (bands = await this.adapter.blocksInRect!(page, 0, 0, 1e6, 1e6)));
    return bands;
  }

  /** 범위가 지날 수 있는 문단이면 그 기하, 아니면 `null` — 표 · 그림 · 구조 문단이거나 호스트가 못 고치게 한 문단.
   *  고를 수 있는 것은 지울 수도 있어야 하므로 캐럿이 설 수 있는 문단과 같은 기준이다. */
  private async paraAt(section: number, block: number, from: number, to: number): Promise<RangePara | null> {
    const key = `${section}/${block}`;
    if (this.paraMemo.has(key)) return this.paraMemo.get(key)!;
    let bands: PageBand[] = [];
    for (let page = Math.max(0, from); page <= Math.min(this.session.pages - 1, to); page++) {
      for (const hit of await this.bandsOf(page)) if (hit.section === section && hit.block === block) bands.push({ page, hit });
    }
    if (bands.length === 0) return null; // 이 쪽들에 없을 뿐일 수 있다 — 적어 두지 않는다
    bands = await this.spread(bands);
    let para: RangePara | null = null;
    if (
      bands.every(({ hit }) => hit.kind === "paragraph" && hit.editable) &&
      this.session.canEdit({ kind: "paragraph", section, block, intent: "SetParagraphRuns" })
    ) {
      const geo = await this.resolve(bands);
      const len = geo ? geo.text.length : runsText(await this.adapter.blockRuns!(section, block)).length;
      para = { block, page: geo?.page ?? bands[0].page, len, boxes: geo?.boxes ?? null, bands };
    }
    this.paraMemo.set(key, para);
    return para;
  }

  /** 고정단 `fixed` 에서 `block` 문단의 `at` 자리까지 범위를 잇는다. 사이에 지날 수 없는 블록이 있으면 그 앞에서
   *  멈춘다. `exact` 면 닿지 못할 때 아무것도 바꾸지 않고 `false`. */
  private async stretch(section: number, fixed: BodyPoint, block: number, at: (p: RangePara) => number, page: number, exact = false, stale?: () => boolean): Promise<boolean> {
    if (!this.adapter.blocksInRect) return false;
    const known = [page, this.page, ...[this.boxes, this.paras.get(fixed.block)?.boxes].flatMap((b) => [b?.[0]?.page, b?.[b.length - 1]?.page])].filter((p) => p !== undefined);
    const [from, to] = [Math.min(...known) - 1, Math.max(...known) + 1];
    const step = block < fixed.block ? -1 : 1;
    const paras: RangePara[] = [];
    for (let b = fixed.block; ; b += step) {
      const p = await this.paraAt(section, b, from, to);
      if (!p) break;
      paras.push(p);
      if (b === block) break;
    }
    if (stale?.()) return true;
    // 끝이 설 수 없는 문단(쪽을 걸친 것)이면 그 앞 문단의 끝으로 물러난다.
    while (paras.length > 0 && !paras[paras.length - 1].boxes) paras.pop();
    const last = paras[paras.length - 1];
    if (!last || !paras[0].boxes || (exact && last.block !== block)) return false;
    const offset = last.block === block ? clampOffset(at(last), last.len) : step > 0 ? last.len : 0;
    this.paras = new Map(paras.map((p) => [p.block, p]));
    this.boxes = last.boxes;
    this.page = last.page;
    this.emit({
      section,
      block: last.block,
      offset,
      selAnchor: clampOffset(fixed.offset, paras[0].len),
      ...(last.block !== fixed.block ? { selBlock: fixed.block } : {}),
      paraLen: last.len,
    }, stale !== undefined);
    return true;
  }

  /** 범위를 한쪽 끝의 캐럿으로 접는다. */
  private collapseTo(a: BodyCaretAnchor, to: BodyPoint): void {
    const p = this.paras.get(to.block);
    if (p?.boxes) {
      this.boxes = p.boxes;
      this.page = p.page;
    }
    this.emit(collapsed({ ...a, block: to.block, paraLen: p?.len ?? a.paraLen }, to.offset));
  }

  private rectsAcross(a: BodyCaretAnchor): RangeRect[] {
    const { lo, hi } = ends(a);
    const out: RangeRect[] = [];
    for (let block = lo.block; block <= hi.block; block++) {
      const p = this.paras.get(block);
      if (!p) continue;
      if (!p.boxes) {
        out.push(...p.bands.map(({ page, hit }) => ({ page, x: hit.x, top: hit.y, width: hit.w, height: hit.h })));
        continue;
      }
      out.push(...rectsFromCharBoxes(p.boxes, block === lo.block ? lo.offset : 0, block === hi.block ? hi.offset : p.len, p.page));
      const tail = block < hi.block ? bodyCaretRectAt(p.boxes, p.len, p.page) : null;
      if (tail) out.push(breakRect(tail)); // 빈 문단도 골라진 것이 보이게
    }
    return out;
  }

  /** 범위가 덮는 문단마다 그 런과 구간. */
  private async pieces(a: BodyCaretAnchor): Promise<{ block: number; runs: RunSpec[]; start: number; end: number }[]> {
    const { lo, hi } = ends(a);
    const out = [];
    for (let block = lo.block; block <= hi.block; block++) {
      const runs = await this.adapter.blockRuns!(a.section, block);
      out.push({ block, runs, start: block === lo.block ? lo.offset : 0, end: block === hi.block ? hi.offset : runsText(runs).length });
    }
    return out;
  }

  /** 문단을 건너는 범위를 `insert` 로 바꾼다 — 한 묶음(undo 하나)이고 하나라도 거절되면 아무것도 바뀌지 않는다.
   *  양 끝 문단에서 고른 글을 지우고, 사이 문단을 없애고, 둘을 합친다(남는 문단은 앞 문단의 모양). `null` = Enter:
   *  합치지 않고 뒤 문단의 맨 앞에 선다. */
  private async replaceAcross(a: BodyCaretAnchor, insert: string | null): Promise<boolean> {
    const { lo, hi } = ends(a);
    const { section } = a;
    const [head, tail] = await Promise.all([this.adapter.blockRuns!(section, lo.block), this.adapter.blockRuns!(section, hi.block)]);
    const headLen = runsText(head).length;
    const batch: Intent[] = [];
    if (lo.offset < headLen || insert) {
      batch.push({ intent: "SetParagraphRuns", section, block: lo.block, runs: spliceRuns(head, headLen, headLen - lo.offset, insert ?? "") });
    }
    if (hi.offset > 0) batch.push({ intent: "SetParagraphRuns", section, block: hi.block, runs: spliceRuns(tail, hi.offset, hi.offset, "") });
    for (let block = hi.block - 1; block > lo.block; block--) batch.push({ intent: "DeleteBlock", section, index: block });
    if (insert !== null) batch.push({ intent: "MergeParagraph", section, block: lo.block + 1 });
    this.typing.reset();
    if (batch.length > 0) await this.commit(batch);
    if (insert === null) await this.reanchor(section, lo.block + 1, 0);
    else await this.reanchor(section, lo.block, lo.offset + insert.length);
    return true;
  }

  /** 커밋 뒤 공용 재앵커: 문단 밴드를 다시 찾고(페이지가 바뀌었을 수 있다) 기하를 새로 만든 뒤 캐럿을
   *  `offset`(고정단은 `selAnchor` ?? offset)에 세운다. 못 찾으면 **편집은 서고 캐럿만 사라진다**(018). */
  private async reanchor(section: number, block: number, offset: number, selAnchor?: number, stale?: () => boolean): Promise<void> {
    const from = this.state?.rect ?? { page: this.page, x: 0, top: 0, height: 1 };
    const geo = await this.resolve(await this.reband(section, block, from));
    if (stale?.()) return;
    if (!geo) {
      this.clear(true);
      return;
    }
    this.boxes = geo.boxes;
    this.page = geo.page;
    const at = clampOffset(offset, geo.text.length);
    this.emit({ section, block, offset: at, selAnchor: clampOffset(selAnchor ?? at, geo.text.length), paraLen: geo.text.length }, stale !== undefined);
  }

  /** 문단 첫머리 Backspace = 앞 문단과 병합(`MergeParagraph`). 앞 블록이 표/그림/구조 문단이면 엔진이
   *  거절하므로 **조용한 no-op**(false) — 캐럿은 그대로 둔다. 병합 뒤 캐럿은 이어붙은 자리에 선다. */
  private async mergeBack(): Promise<boolean> {
    const a = this.state?.anchor;
    if (!a || !this.supported || a.block === 0) return false;
    // 앞 문단의 길이를 미리 읽어 둔다 — 병합 후 캐럿이 설 자리(이어붙은 이음매)다. 앞이 문단이 아니면
    // 여기서 실패하거나 빈 배열이 오고, 어느 쪽이든 아래 커밋이 엔진에서 거절된다.
    let prevLen = 0;
    try {
      prevLen = runsText(await this.adapter.blockRuns!(a.section, a.block - 1)).length;
    } catch {
      return false;
    }
    this.typing.reset();
    try {
      await this.commit([{ intent: "MergeParagraph", section: a.section, block: a.block }]);
    } catch {
      return false; // 엔진의 정직한 거절(표/구조 문단/표 앵커) — 사용자 콘텐츠는 그대로다
    }
    await this.reanchor(a.section, a.block - 1, prevLen);
    return true;
  }

  /** 편집 후 문단 밴드를 다시 찾는다: 커밋으로 문단이 밀려 페이지를 옮겼거나 여러 쪽에 걸쳤을 수 있다(현재/다음/이전).
   *  `blocksInRect`가 있으면 그걸로(정확), 없으면 캐럿 자리 재-히트테스트로 근사. */
  private async reband(section: number, block: number, rect: CellCaretRect): Promise<PageBand[]> {
    const from = rect.page;
    const pages = this.session.pages || from + 1;
    const order = [from, from + 1, from - 1].filter((p) => p >= 0 && p < Math.max(pages, from + 1));
    const own = (h: BlockHit | null) => !!h && h.section === section && h.block === block && h.kind === "paragraph";
    if (this.adapter.blocksInRect) {
      for (const page of order) {
        const found = (await this.bandsOf(page)).filter(own).map((hit) => ({ page, hit }));
        if (found.length > 0) return this.spread(found);
      }
    }
    // blocksInRect가 없거나 아무것도 못 주면 캐럿 자리를 다시 찍어본다(같은 블록이면 채택).
    for (const page of order) {
      const hit = await this.adapter.hitTest(page, rect.x + 1, rect.top + rect.height / 2);
      if (own(hit)) return [{ page, hit: hit! }];
    }
    return [];
  }

  /** 읽기 → splice → `SetParagraphRuns` 커밋 → 재앵커의 공용 레인(insertText/deleteBack).
   *  범위가 살아 있으면 `del` 대신 **그 범위**를 지운다(타이핑 = 대체, Backspace = 범위 삭제). */
  private async splice(insert: string, del: number, typing = false): Promise<boolean> {
    const a = this.state?.anchor;
    if (!a || !this.supported) return false;
    if (a.selBlock !== undefined) return this.replaceAcross(a, insert);
    const runs = await this.adapter.blockRuns!(a.section, a.block);
    const text = runsText(runs);
    const { start, end } = selRange(a.selAnchor, a.offset);
    const ranged = end > start;
    const at = clampOffset(ranged ? end : a.offset, text.length);
    const delChars = ranged ? end - start : del;
    if (delChars > 0 && at === 0) return false; // 지울 게 앞에 없다(문단 병합은 mergeBack 이 맡는다)
    if (delChars === 0 && insert.length === 0) return false;
    const nextRuns = spliceRuns(runs, at, delChars, insert);
    // #369 — plain typing coalesces into word-level undo steps; paste / delete / replace end the run.
    const coalesceKey = typing && !ranged && delChars === 0 ? this.typing.keyFor(`para:${a.section}/${a.block}`, at, insert) : (this.typing.reset(), undefined);
    await this.commit([{ intent: "SetParagraphRuns", section: a.section, block: a.block, runs: nextRuns }], { coalesceKey });
    // 편집은 이미 섰다. 이제 기하만 다시 잡는다 — 실패하면 캐럿만 사라진다(018).
    await this.reanchor(a.section, a.block, Math.max(0, at - delChars) + insert.length);
    return true;
  }

}
