import { chatSidePanel } from "../chatSlot";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterAll, afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { HwpWorkspace } from "../components/HwpWorkspace";
import type { CellHit, CellTextHit, Intent, RunSpec, TableBox, TableGrid } from "../types";
import { MockAdapter } from "./mockAdapter";

// jsdom does no layout — stub getBoundingClientRect to a full A4 box so coords.ts maps clicks to page px.
const origRect = Element.prototype.getBoundingClientRect;
beforeAll(() => {
  Element.prototype.getBoundingClientRect = () =>
    ({ left: 0, top: 0, right: 794, bottom: 1123, width: 794, height: 1123, x: 0, y: 0, toJSON() {} }) as DOMRect;
});
afterAll(() => {
  Element.prototype.getBoundingClientRect = origRect;
});
afterEach(() => {
  vi.restoreAllMocks();
});

// jsdom ships no `navigator.clipboard` (it needs a secure context) — install a spy-able one per test so
// the ⌘C path can be observed. `configurable` so each test re-defines it cleanly.
function stubClipboard(): ReturnType<typeof vi.fn> {
  const writeText = vi.fn(async () => {});
  Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true, writable: true });
  return writeText;
}

function dispatchPaste(text?: string, target: EventTarget = window): ClipboardEvent {
  const e = new Event("paste", { cancelable: true, bubbles: true }) as ClipboardEvent;
  if (text !== undefined) {
    Object.defineProperty(e, "clipboardData", {
      value: { getData: (type: string) => (type === "text/plain" ? text : "") },
    });
  }
  target.dispatchEvent(e);
  return e;
}

const noAi = async () => [] as Intent[];
const doc = { bytes: new Uint8Array([1]), name: "t.hwpx" };
const table: TableBox = { section: 0, block: 1, x: 40, y: 60, w: 300, h: 120, rows: 2, cols: 2, first_row: 0 };
const cell: CellHit = { section: 0, block: 1, row: 1, col: 1, rows: 2, cols: 2, text: "옛 값", x: 190, y: 100, w: 150, h: 40 };
const geom = { w: 794, h: 1123, ml: 90, mt: 90, mr: 90, mb: 90 };

function mount(adapter: MockAdapter, engineCaret = false) {
  return render(
    <HwpWorkspace adapter={adapter} document={doc} onAiRequest={noAi} sidePanel={chatSidePanel({ onAiRequest: noAi })} enableEditing preferEngineCaretEditing={engineCaret} />,
  );
}

async function sheetOf(container: HTMLElement): Promise<HTMLElement> {
  return waitFor(() => {
    const el = container.querySelector('.hw-sheet[data-page="0"]');
    expect(el?.querySelector("svg")).toBeTruthy();
    return el as HTMLElement;
  });
}

/** Put ONE batch on the undo stack through the real edit lane (툴바 표 추가 → InsertTableAt), so a ⌘Z has
 *  something genuine to revert — an empty stack would make every assertion below vacuously "pass". */
async function applyOneEdit(adapter: MockAdapter) {
  fireEvent.click(screen.getByTestId("hw-table-insert"));
  fireEvent.mouseEnter(screen.getByTestId("hw-table-cell-2-2"));
  fireEvent.click(screen.getByTestId("hw-table-cell-2-2"));
  await waitFor(() => expect(adapter.applied.length).toBeGreaterThan(0));
}

// 06x drill: a single click marks the WHOLE table; a synchronous double-click drills into the exact CELL.
function drillCell(sheet: HTMLElement, x: number, y: number) {
  fireEvent.pointerDown(sheet, { clientX: x, clientY: y, button: 0, pointerId: 1 });
  fireEvent.pointerUp(sheet, { clientX: x, clientY: y, button: 0, pointerId: 1 });
  fireEvent.pointerDown(sheet, { clientX: x, clientY: y, button: 0, pointerId: 1 });
  fireEvent.pointerUp(sheet, { clientX: x, clientY: y, button: 0, pointerId: 1 });
}

describe("키보드 기본기 — ⌘Z / ⌘⇧Z 실행취소·재실행", () => {
  it("중첩 표 Backspace는 바깥 표가 아닌 자식 블록을 지우고, 즉시 ⌘Z도 삭제 커밋 뒤 실행된다", async () => {
    let releaseApply!: () => void;
    const gate = new Promise<void>((resolve) => { releaseApply = resolve; });
    const nestedTable: TableBox = {
      ...table,
      path: [{ block: 1, row: 0, col: 0 }],
      self_block: 2,
    };
    const adapter = new MockAdapter({ table: nestedTable, pageGeom: geom, pages: 1, applyGate: () => gate });
    const { container } = mount(adapter);
    const sheet = await sheetOf(container);

    fireEvent.pointerDown(sheet, { clientX: 100, clientY: 100, button: 0, pointerId: 1 });
    fireEvent.pointerUp(sheet, { clientX: 100, clientY: 100, button: 0, pointerId: 1 });
    await waitFor(() => expect(container.querySelector(".hw-mark-table")).toBeTruthy());

    fireEvent.keyDown(window, { key: "Backspace" });
    fireEvent.keyDown(window, { key: "z", metaKey: true });
    await new Promise((r) => setTimeout(r, 0));
    expect(adapter.undos).toBe(0); // delete is still in flight; undo waits instead of observing empty

    releaseApply();
    await waitFor(() => expect(adapter.applied[0]).toEqual({
      intent: "DeleteNestedBlock",
      section: 0,
      path: [{ block: 1, row: 0, col: 0 }],
      index: 2,
    }));
    await waitFor(() => expect(adapter.undos).toBe(1));
    expect(adapter.applied.some((i) => i.intent === "DeleteBlock")).toBe(false);
  });

  it("표 삭제로 Design→Vibe 탭이 돌아와도 작성창이 포커스를 훔치지 않아 ⌘Z가 바로 동작한다", async () => {
    const nestedTable: TableBox = {
      ...table,
      path: [{ block: 1, row: 0, col: 0 }],
      self_block: 2,
    };
    const adapter = new MockAdapter({ table: nestedTable, pageGeom: geom, pages: 1 });
    const { container } = mount(adapter);
    const sheet = await sheetOf(container);
    const composer = container.querySelector("textarea.hw-textarea") as HTMLTextAreaElement;

    fireEvent.pointerDown(sheet, { clientX: 100, clientY: 100, button: 0, pointerId: 1 });
    fireEvent.pointerUp(sheet, { clientX: 100, clientY: 100, button: 0, pointerId: 1 });
    await waitFor(() => expect(container.querySelector(".hw-mark-table")).toBeTruthy());
    fireEvent.keyDown(window, { key: "Backspace" });
    await waitFor(() => expect(adapter.applied[0]?.intent).toBe("DeleteNestedBlock"));
    await new Promise((r) => setTimeout(r, 20)); // panel tab effect + focus RAF
    expect(document.activeElement).not.toBe(composer);

    fireEvent.keyDown(window, { key: "z", metaKey: true });
    await waitFor(() => expect(adapter.undos).toBe(1));
  });

  it("⌘Z 는 툴바 ↶ 버튼과 같은 레인으로 실행취소한다", async () => {
    const adapter = new MockAdapter({ table, pageGeom: geom, pages: 1 });
    const { container } = mount(adapter);
    await sheetOf(container);
    await applyOneEdit(adapter);

    fireEvent.keyDown(window, { key: "z", metaKey: true });
    await waitFor(() => expect(adapter.undos).toBe(1));
    await waitFor(() => expect(screen.getByText("실행취소")).toBeTruthy());
  });

  it("Ctrl+Z 도 같다 (윈도우/리눅스)", async () => {
    const adapter = new MockAdapter({ table, pageGeom: geom, pages: 1 });
    const { container } = mount(adapter);
    await sheetOf(container);
    await applyOneEdit(adapter);

    fireEvent.keyDown(window, { key: "z", ctrlKey: true });
    await waitFor(() => expect(adapter.undos).toBe(1));
  });

  it("⌘⇧Z 와 ⌘Y 는 재실행 — 되돌린 배치를 다시 올린다", async () => {
    const adapter = new MockAdapter({ table, pageGeom: geom, pages: 1 });
    const { container } = mount(adapter);
    await sheetOf(container);
    await applyOneEdit(adapter);

    fireEvent.keyDown(window, { key: "z", metaKey: true });
    await waitFor(() => expect(adapter.undos).toBe(1));
    // ⌘⇧Z (맥/한글 관례)
    fireEvent.keyDown(window, { key: "Z", metaKey: true, shiftKey: true });
    await waitFor(() => expect(adapter.redos).toBe(1));
    // ⌘Y (윈도우 관례) — 다시 취소한 뒤 재실행되는지
    fireEvent.keyDown(window, { key: "z", metaKey: true });
    await waitFor(() => expect(adapter.undos).toBe(2));
    fireEvent.keyDown(window, { key: "y", metaKey: true });
    await waitFor(() => expect(adapter.redos).toBe(2));
  });

  it("⌥/Alt 조합은 우리 것이 아니다 (⌥⌘Z 는 무시)", async () => {
    const adapter = new MockAdapter({ table, pageGeom: geom, pages: 1 });
    const { container } = mount(adapter);
    await sheetOf(container);
    await applyOneEdit(adapter);

    fireEvent.keyDown(window, { key: "z", metaKey: true, altKey: true });
    await new Promise((r) => setTimeout(r, 0));
    expect(adapter.undos).toBe(0);
  });

  it("가드 실증 — 채팅 작성창(텍스트 입력 표면)에 포커스가 있으면 가로채지 않는다", async () => {
    const adapter = new MockAdapter({ table, pageGeom: geom, pages: 1 });
    const { container } = mount(adapter);
    await sheetOf(container);
    await applyOneEdit(adapter);

    // 작성창 안에서의 ⌘Z 는 브라우저 기본 실행취소(그 textarea 의 입력 되돌리기)여야 한다.
    const composer = container.querySelector("textarea.hw-textarea") as HTMLTextAreaElement;
    expect(composer).toBeTruthy();
    composer.focus();
    fireEvent.keyDown(composer, { key: "z", metaKey: true });
    await new Promise((r) => setTimeout(r, 0));
    expect(adapter.undos).toBe(0); // 문서 undo 는 일어나지 않았다

    // 양성 대조 — 리스너 자체는 살아 있다: 포커스를 문서로 되돌리면 같은 키가 실행취소를 한다.
    composer.blur();
    fireEvent.keyDown(window, { key: "z", metaKey: true });
    await waitFor(() => expect(adapter.undos).toBe(1));
  });

  it("가드 실증 — 제자리 셀 에디터(contentEditable)가 열려 있으면 가로채지 않는다", async () => {
    const adapter = new MockAdapter({ table, cell, runs: [{ text: "옛 값" }], pageGeom: geom, pages: 1 });
    const { container } = mount(adapter);
    const sheet = await sheetOf(container);
    await applyOneEdit(adapter);

    drillCell(sheet, 200, 100);
    await waitFor(() => expect(container.querySelector(".hw-mark-cell")).toBeTruthy());
    fireEvent.keyDown(window, { key: "Enter" }); // 036: 셀 선택 + Enter = 제자리 편집
    const ed = await screen.findByTestId("hw-inplace-editor");

    fireEvent.keyDown(ed, { key: "z", metaKey: true });
    await new Promise((r) => setTimeout(r, 0));
    // 미커밋 편집이 문서 undo 의 리플로우로 사라지면 안 된다 (규율 6) — 엔진은 건드리지 않는다.
    expect(adapter.undos).toBe(0);
    expect(screen.queryByTestId("hw-inplace-editor")).toBeTruthy();
  });

  // caret-undo 증상 1: "지웠는데 안 지워지고 ⌘Z 도 무반응"의 절반은 실은 "커밋된 편집이 없어 되돌릴 게
  // 없다"였다. 침묵하면 사용자는 ⌘Z 가 고장났다고 읽는다 — 빈 스택을 정직하게 알린다.
  it("되돌릴 편집이 없으면 ⌘Z 는 침묵하지 않고 그 사실을 알린다", async () => {
    const adapter = new MockAdapter({ table, pageGeom: geom, pages: 1 });
    const { container } = mount(adapter);
    await sheetOf(container);

    fireEvent.keyDown(window, { key: "z", metaKey: true });
    await waitFor(() => expect(screen.getByText("되돌릴 편집이 없습니다")).toBeTruthy());
    expect(adapter.undos).toBe(0); // 엔진은 건드리지 않는다
  });

  it("문서가 없으면 ⌘Z 는 브라우저 기본 실행취소에 양보한다", async () => {
    const adapter = new MockAdapter({ table, pageGeom: geom, pages: 1 });
    render(<HwpWorkspace adapter={adapter} document={null} onAiRequest={noAi} sidePanel={chatSidePanel({ onAiRequest: noAi })} enableEditing />);
    const e = new KeyboardEvent("keydown", { key: "z", metaKey: true, cancelable: true, bubbles: true });
    window.dispatchEvent(e);
    await new Promise((r) => setTimeout(r, 0));
    expect(e.defaultPrevented).toBe(false); // preventDefault 조차 하지 않는다
    expect(adapter.undos).toBe(0);
  });
});

describe("키보드 기본기 — ⌘C 복사", () => {
  it("선택한 셀의 평문을 클립보드에 넣는다", async () => {
    const writeText = stubClipboard();
    const adapter = new MockAdapter({ table, cell, pageGeom: geom, pages: 1 });
    const { container } = mount(adapter);
    const sheet = await sheetOf(container);

    drillCell(sheet, 200, 100);
    await waitFor(() => expect(container.querySelector(".hw-mark-cell")).toBeTruthy());

    fireEvent.keyDown(window, { key: "c", metaKey: true });
    await waitFor(() => expect(writeText).toHaveBeenCalledWith("옛 값"));
  });

  it("표 선택은 셀을 탭·줄바꿈으로 이어 붙인다 (스프레드시트 붙여넣기)", async () => {
    const writeText = stubClipboard();
    const adapter = new MockAdapter({ table, cell, pageGeom: geom, pages: 1 });
    // tableGrid 는 OPTIONAL 메서드 — 이 테스트에서만 있는 백엔드처럼 붙인다 (WasmAdapter 패리티).
    const grid: TableGrid = {
      section: 0,
      block: 1,
      rows: 2,
      cols: 2,
      cells: [
        { row: 0, col: 0, text: "항목" },
        { row: 0, col: 1, text: "값" },
        { row: 1, col: 0, text: "합계" },
        { row: 1, col: 1, text: "1,000" },
      ],
    };
    (adapter as unknown as { tableGrid: () => Promise<TableGrid> }).tableGrid = async () => grid;
    const { container } = mount(adapter);
    const sheet = await sheetOf(container);

    // 단일 클릭 = 표 전체 마크 (드릴 아님).
    fireEvent.pointerDown(sheet, { clientX: 100, clientY: 100, button: 0, pointerId: 1 });
    fireEvent.pointerUp(sheet, { clientX: 100, clientY: 100, button: 0, pointerId: 1 });
    await waitFor(() => expect(container.querySelector(".hw-mark-table")).toBeTruthy());

    fireEvent.keyDown(window, { key: "c", metaKey: true });
    await waitFor(() => expect(writeText).toHaveBeenCalledWith("항목\t값\n합계\t1,000"));
  });

  it("선택이 없으면 no-op — 클립보드를 건드리지 않고 기본 복사에 양보한다", async () => {
    const writeText = stubClipboard();
    const adapter = new MockAdapter({ table, pageGeom: geom, pages: 1 });
    const { container } = mount(adapter);
    await sheetOf(container);

    const e = new KeyboardEvent("keydown", { key: "c", metaKey: true, cancelable: true, bubbles: true });
    window.dispatchEvent(e);
    await new Promise((r) => setTimeout(r, 0));
    expect(writeText).not.toHaveBeenCalled();
    expect(e.defaultPrevented).toBe(false);
  });

  it("가드 실증 — 텍스트 입력 표면에서는 ⌘C 를 가로채지 않는다 (선택이 있어도)", async () => {
    const writeText = stubClipboard();
    const adapter = new MockAdapter({ table, cell, pageGeom: geom, pages: 1 });
    const { container } = mount(adapter);
    const sheet = await sheetOf(container);
    drillCell(sheet, 200, 100);
    await waitFor(() => expect(container.querySelector(".hw-mark-cell")).toBeTruthy());

    const composer = container.querySelector("textarea.hw-textarea") as HTMLTextAreaElement;
    composer.focus();
    fireEvent.keyDown(composer, { key: "c", metaKey: true });
    await new Promise((r) => setTimeout(r, 0));
    expect(writeText).not.toHaveBeenCalled(); // 작성창의 선택 텍스트가 복사되어야 한다

    // 양성 대조 — 문서로 포커스를 돌리면 같은 키가 셀을 복사한다.
    composer.blur();
    fireEvent.keyDown(window, { key: "c", metaKey: true });
    await waitFor(() => expect(writeText).toHaveBeenCalledWith("옛 값"));
  });
});

describe("키보드 기본기 — ⌘X 오려 두기 · 끌어 고른 글의 ⌘C", () => {
  // 셀 글 「가나다라」 — 캐럿이 서고, 선택 표시는 그 셀 전체다.
  const adapterWithRange = () =>
    new MockAdapter({
      table,
      cell: { ...cell, row: 0, col: 0, text: "가나다라" },
      hit: () => null,
      cellText: (page, x): CellTextHit | null =>
        x >= 100 && x <= 300
          ? { section: 0, block: 1, row: 0, col: 0, para: 0, offset: 0, para_len: 4, caret: { page, x: 100, top: 80, height: 13 } }
          : null,
      cellCaret: (_s, _b, _r, _c, _p, offset) => ({ page: 0, x: 100 + offset * 10, top: 80, height: 13 }),
      runs: [{ text: "가나" }, { text: "다라", bold: true }],
      pageGeom: geom,
      pages: 1,
    });

  async function caretInCell(container: HTMLElement) {
    drillCell(await sheetOf(container), 150, 85);
    await waitFor(() => expect(container.querySelector(".hw-caret")).toBeTruthy());
    expect(container.querySelector(".hw-mark-cell")).toBeTruthy();
  }

  async function selectFirstThree(container: HTMLElement) {
    await caretInCell(container);
    for (let i = 0; i < 3; i++) fireEvent.keyDown(window, { key: "ArrowRight", shiftKey: true });
  }

  it("끌어 고른 글만 복사한다 — 선택 표시된 셀 전체가 아니라", async () => {
    const writeText = stubClipboard();
    const { container } = mount(adapterWithRange(), true);
    await selectFirstThree(container);
    fireEvent.keyDown(window, { key: "c", metaKey: true });
    await waitFor(() => expect(writeText).toHaveBeenCalledWith("가나다"));
  });

  it("⌘X 는 고른 글을 클립보드에 쓴 뒤 그 글만 지우고, ⌘Z 한 번에 돌아온다", async () => {
    const writeText = stubClipboard();
    const adapter = adapterWithRange();
    const { container } = mount(adapter, true);
    await selectFirstThree(container);
    fireEvent.keyDown(window, { key: "x", metaKey: true });
    await waitFor(() => expect(adapter.applied).toHaveLength(1));
    expect(writeText).toHaveBeenCalledWith("가나다");
    expect(adapter.applied[0]).toMatchObject({ intent: "SetTableCellRuns", index: 1, row: 0, col: 0, runs: [{ text: "라", bold: true }] });
    fireEvent.keyDown(window, { key: "z", metaKey: true });
    await waitFor(() => expect(adapter.undos).toBe(1));
  });

  it("클립보드에 쓰지 못하면 지우지 않는다", async () => {
    const writeText = stubClipboard();
    writeText.mockRejectedValue(new Error("denied"));
    const adapter = adapterWithRange();
    const { container } = mount(adapter, true);
    await selectFirstThree(container);
    fireEvent.keyDown(window, { key: "x", metaKey: true });
    await waitFor(() => expect(writeText).toHaveBeenCalled());
    await new Promise((r) => setTimeout(r, 0));
    expect(adapter.applied).toHaveLength(0);
  });

  it("커서만 있으면 ⌘X 는 아무것도 지우지 않는다(셀이 선택 표시돼 있어도)", async () => {
    const writeText = stubClipboard();
    const adapter = adapterWithRange();
    const { container } = mount(adapter, true);
    await caretInCell(container);
    fireEvent.keyDown(window, { key: "x", metaKey: true });
    await new Promise((r) => setTimeout(r, 20));
    expect(writeText).not.toHaveBeenCalled();
    expect(adapter.applied).toHaveLength(0);
  });
});

describe("키보드 기본기 — ⌘V 평문 붙여넣기", () => {
  const cellCaretAdapter = () =>
    new MockAdapter({
      hit: () => null,
      cellText: (page, x): CellTextHit | null =>
        x >= 100 && x <= 300
          ? { section: 0, block: 1, row: 0, col: 0, para: 0, offset: 0, para_len: 2, caret: { page, x: 100, top: 40, height: 13 } }
          : null,
      cellCaret: (_s, _b, _r, _c, _p, offset) => ({ page: 0, x: 100 + offset * 10, top: 40, height: 13 }),
      runs: [{ text: "AB", bold: true }],
      pageGeom: geom,
      pages: 1,
    });

  async function activateCellCaret(container: HTMLElement) {
    const sheet = await sheetOf(container);
    fireEvent.pointerDown(sheet, { clientX: 150, clientY: 50, button: 0, buttons: 1, pointerId: 11 });
    fireEvent.pointerUp(sheet, { clientX: 150, clientY: 50, button: 0, buttons: 0, pointerId: 11 });
    await waitFor(() => expect(container.querySelector(".hw-caret")).toBeTruthy());
  }

  it("셀 범위의 여러 줄 붙여넣기는 SetTableCellRuns 하나로 대체한다(개행·스타일 계약 유지)", async () => {
    const adapter = cellCaretAdapter();
    const { container } = mount(adapter);
    await activateCellCaret(container);
    fireEvent.keyDown(window, { key: "ArrowRight", shiftKey: true });
    fireEvent.keyDown(window, { key: "ArrowRight", shiftKey: true }); // "AB" 범위
    await new Promise((r) => setTimeout(r, 0));

    const e = dispatchPaste("X\r\nY");
    expect(e.defaultPrevented).toBe(true);
    await waitFor(() => expect(adapter.applied).toHaveLength(1));
    expect(adapter.applied.every((i) => i.intent === "SetTableCellRuns")).toBe(true); // mutation: 평문 variant 금지
    const intent = adapter.applied[0] as Intent & { runs: RunSpec[] };
    expect(intent).toMatchObject({ intent: "SetTableCellRuns", section: 0, index: 1, row: 0, col: 0 });
    expect(intent.runs.map((r) => r.text).join("")).toBe("X\nY");
    expect(intent.runs.find((r) => r.text === "\n")).toEqual({ text: "\n" }); // 문단 구분자는 bare run
  });

  it("paste 이벤트에 clipboardData가 없으면 정직한 토스트를 내고 문서를 쓰지 않는다", async () => {
    const adapter = cellCaretAdapter();
    const { container } = mount(adapter);
    await activateCellCaret(container);

    const e = dispatchPaste();
    expect(e.defaultPrevented).toBe(true);
    await waitFor(() => expect(screen.getByText(/클립보드 평문을 읽을 수 없습니다/)).toBeTruthy());
    expect(adapter.applied).toHaveLength(0);
  });

  it("캐럿이 없으면 paste 이벤트를 가로채지 않는다", async () => {
    const adapter = new MockAdapter({ hit: () => null, pageGeom: geom, pages: 1 });
    const { container } = mount(adapter);
    await sheetOf(container);

    const e = dispatchPaste("X");
    await new Promise((r) => setTimeout(r, 0));
    expect(e.defaultPrevented).toBe(false);
    expect(adapter.applied).toHaveLength(0);
  });
});
