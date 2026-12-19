// Authoring model only. Does not read the engine, its output, or a recording.
const titles = [
  "독서 신청표",
  "물품 수령표",
  "교대 기록표",
  "준비 예산표",
  "작업 일정표",
  "작품 평가표",
  "재료 배치표",
  "공정 이력표",
  "부품 원가표",
  "대여 목록",
  "재고 목록",
  "정산 기록표",
  "참여 선택표",
  "방식 설문표",
  "관찰 요약표",
  "품목 확인표",
  "활동 실적표",
  "도형 분류표",
  "검사 확인표",
  "장비 대장",
];
// Each tuple supplies the identifier, choice pair, note label and log subject.
const fields = [
  ["신청 번호", "오전", "오후", "신청 상태", "독서"],
  ["수령 번호", "방문", "배송", "수령 상태", "수령"],
  ["오후 번호", "주간", "야간", "교대 상태", "교대"],
  ["예산 번호", "선불", "후불", "집행 상태", "구입"],
  ["일정 번호", "실내", "야외", "진행 상태", "작업"],
  ["작품 번호", "개별", "공동", "평가 상태", "심사"],
  [null, "왼쪽", "오른쪽", "배치 상태", "투입"],
  [null, "수동", "자동", "공정 상태", "가공"],
  [null, "낱개", "묶음", "산정 상태", "조립"],
  ["대여 번호", "방문", "우편", "반납 상태", "대여"],
  ["재고 번호", "상단", "하단", "점검 상태", "입고"],
  ["정산 번호", "현금", "카드", "정산 상태", "정산"],
  ["참여 번호", "오전", "오후", "참여 상태", "참여"],
  ["설문 번호", "실내", "야외", "응답 상태", "응답"],
  ["관찰 번호", "낮", "밤", "관찰 상태", "관찰"],
  ["품목 번호", "소형", "대형", "확인 상태", "검수"],
  ["활동 번호", "개인", "단체", "활동 상태", "활동"],
  ["도형 번호", "평면", "입체", "분류 상태", "분류"],
  ["검사 번호", "초회", "재검", "검사 상태", "검사"],
  [null, "대여", "반납", "장비 상태", "점검"],
];
const kinds = ["simple", "merged", "nested", "paged", "checkbox", "typography", "picture"];
const cell = (text, style = 0) => ({ runs: [{ text, style }] });
const line = (...words) => words.map((x) => (typeof x === "string" ? cell(x) : x));
const step = (row, col, block = 1) => ({ block, row, col });
const small = () => ({
  rows: [line("분류", "번호"), line("단계", "")],
  widths: [4600, 5600],
  heights: [2200, 2200],
});

export function form(n) {
  const id = `F${String(n).padStart(2, "0")}`;
  const title = titles[n - 1];
  const kind = kinds[[3, 6, 9, 12, 14, 17, 20].findIndex((end) => n <= end)];
  const ratio = n === 15 ? 76 : n === 17 ? 85 : 100;
  const spacing = n === 16 ? -18 : n === 17 ? -9 : 0;
  const widths = n % 2 ? [11000, 13200, 10000, 14200] : [10400, 14000, 10800, 13200];
  const table = { rows: [], widths, heights: [] };
  const add = (row, height = 2400) => {
    table.heights.push(height);
    return table.rows.push(row) - 1;
  };
  const tasks = [];
  function write(i, work, instruction, ...changes) {
    const targets = changes.map(([path, after, run = 0]) => {
      let t = table,
        c;
      for (const s of path) {
        c = t.rows[s.row][s.col];
        t = c.inner;
      }
      return { section: 0, path, paragraph: 0, run, property: "text", before: c.runs[run].text, after };
    });
    tasks[i - 1] = { work, instruction, targets };
  }
  const header =
    n === 11
      ? line({ ...cell("입고 내역"), cs: 2 }, null, "구분", "기록")
      : line("항목", "기록", "항목", "기록");
  add(header);
  const number = String(40 + n).padStart(4, "0");
  const nested = [7, 8, 9, 20].includes(n);
  const [name, from, to, noteLabel, log] = fields[n - 1];
  if (nested) {
    let inner = small();
    const leaf = step(1, 1, 0);
    const path = [leaf];
    if (n === 9) {
      inner = {
        rows: [line("구역", "세부"), line("동쪽", { inner })],
        widths: [4200, 13000],
        heights: [2400, 6400],
      };
      path.unshift(leaf);
    }
    const siblings = n === 8;
    const row =
      n === 9
        ? line("부품", { inner, cs: 2 }, null, "기준")
        : line("앞쪽", siblings ? { inner: small() } : "공통", "뒤쪽", { inner });
    const r = add(row, n === 9 ? 11200 : 6800);
    path.unshift(step(r, n === 9 ? 1 : 3));
    write(
      1,
      "fill",
      `${n === 9 ? "부품의 동쪽 세부" : "뒤쪽"} 표에서 단계 행의 빈 번호 칸에 ‘${number}’ 값을 입력하세요. 앞의 0을 유지하세요.`,
      [path, number],
    );
  } else {
    const reverse = n % 2 === 0;
    const other = n >= 18 ? { image: true } : n === 3 ? "0042" : "기존";
    const first = n === 3 ? "오전 번호" : n >= 18 ? "그림" : "구분";
    const r = add(reverse ? line(name, "", first, other) : line(first, other, name, ""), 2800);
    write(1, "fill", `${name} 빈칸에 ‘${number}’ 값을 입력하고 앞의 0을 그대로 두세요.`, [
      [step(r, reverse ? 1 : 3)],
      number,
    ]);
  }
  if (n === 20) add(line("표식", { image: true }, "모양", "사각형"), 2900);
  if (kind === "paged") {
    // 0.0.30 repeats the header when a tall text row continues across a page.
    const paragraphs = Array.from(
      { length: 60 },
      (_, i) => `${["대여", "입고", "정산"][n - 10]} ${i + 1}번 확인`,
    );
    add(line("세부 목록", { paragraphs }, "단위", "개"), 79000);
  }
  const merged = [4, 5, 6, 7, 8, 9, 11, 19, 20].includes(n);
  if (n === 11) {
    write(3, "merged", "반복 머리의 병합된 ‘입고 내역’을 ‘출고 내역’으로 바꾸세요.", [
      [step(0, 0)],
      "출고 내역",
    ]);
  } else if (merged) {
    const rs = [5, 6].includes(n) ? 2 : 1,
      cs = n === 5 ? 1 : 2;
    const value = ["대기", "예정", "미정"][n % 3];
    const r = add(line("진행", { ...cell(value), rs, cs }, cs === 1 ? "단계" : null, "준비"));
    if (rs === 2) add(line("구간", null, cs === 1 ? "순번" : null, "첫째"));
    write(
      3,
      "merged",
      `진행 항목의 병합 칸에 있는 ‘${value}’ 문구를 ‘완료’로 바꾸고 병합 범위를 유지하세요.`,
      [[step(r, 1)], "완료"],
    );
  } else {
    const r = add(line("수량", "2", "단가", "900"));
    const cost = `${n + 1},500`;
    write(
      3,
      "fill",
      `수량 칸에 ${n + 10}, 단가 칸에 ${cost} 값을 함께 넣으세요. 천 단위 쉼표를 남기세요.`,
      [[step(r, 1)], String(n + 10)],
      [[step(r, 3)], cost],
    );
  }
  function checks() {
    const vertical = n === 14;
    const r = add(vertical ? line(from, "☑", "보관", "☑") : line(from, "☑", to, "□"));
    if (vertical) add(line(to, "□", "폐기", "□"));
    if (n === 13) add(line("보관", "☑", "폐기", "□"));
    write(
      4,
      "checkbox",
      `${from} 표시를 □로 해제하고 ${to}에 ☑를 표시하세요. 다른 선택은 유지하세요.`,
      [[step(r, 1)], "□"],
      [[vertical ? step(r + 1, 1) : step(r, 3)], "☑"],
    );
  }
  function note() {
    const style = kind === "typography" ? 2 : 0;
    const mixed = {
      runs: [
        { text: "상태 ", style },
        { text: "검토 중", style: style + 1 },
      ],
    };
    const r = add(
      n % 2 ? line(noteLabel, mixed, "분류명", "일반") : line("분류명", "기타", noteLabel, mixed),
    );
    write(
      5,
      "preserve",
      `${noteLabel} 칸에서 굵은 ‘검토 중’만 ‘검토 완료’로 바꾸세요. 각 부분의 굵기와 장평, 자간을 유지하세요.`,
      [[step(r, n % 2 ? 1 : 3)], "검토 완료", 1],
    );
  }
  if (n % 3) {
    checks();
    note();
  } else {
    note();
    checks();
  }
  for (let k = 1; k <= 2 + (n % 3); k++) {
    add(line(`${log} 기록 ${k}`, String(n + k), "회차", String(k)), 2200 + 200 * (n % 4));
  }
  tasks[1] = {
    work: "append",
    instruction: `바깥 표의 마지막 ${log} 기록 아래에 같은 높이, 열 구성, 서식으로 빈 행을 한 줄 추가하세요.`,
    targets: [
      {
        section: 0,
        block: 1,
        property: "append",
        before: { rows: table.rows.length, cols: 4 },
        after: { row: table.rows.length, height: table.heights.at(-1), values: ["", "", "", ""] },
      },
    ],
  };
  return { id, n, title, kind, ratio, spacing, table, tasks };
}

// Build an independent reference document by changing the authored data, without applying Intents.
export function reference(source, task) {
  const result = structuredClone(source);
  for (const target of task.targets) {
    let t = result.table;
    if (target.property === "append") {
      t.rows.push(line(...target.after.values));
      t.heights.push(target.after.height);
    } else {
      for (const s of target.path) {
        const c = t.rows[s.row][s.col];
        if (c.inner) t = c.inner;
        else c.runs[target.run].text = target.after;
      }
    }
  }
  return result;
}
