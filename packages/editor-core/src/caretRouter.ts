// 캐럿 라우터 — 표 셀 캐럿(053)과 본문 문단 캐럿을 **하나의 표면**으로 합친다.
//
// 왜 필요한가: 캐럿을 그리는 오버레이(CaretLayer)와 IME 조합 표면(ImeCompositionLayer), 그리고 타이핑
// keydown은 "지금 캐럿이 어디 있고 무엇에 커밋하는가"만 알면 된다. 그 분기를 UI 세 곳에 복제하는 대신
// 여기 한 곳에 둔다(오버레이는 여전히 store를 직접 구독 — props로 흘려받지 않는다).
//
// 불변식: 두 캐럿은 **동시에 살 수 없다**. 한쪽이 잡히면 다른 쪽은 즉시 해제된다(한 문서에 캐럿 하나).

import type { BodyCaretController } from "./bodyCaret";
import type { RangeRect } from "./caretRange";
import type { CellCaretController, ToggleKey } from "./cellCaret";
import { Emitter } from "./events";
import { collectFocusTargets, type FocusCellAddress, type FocusOffset, type FocusOrder, type FocusParagraphAddress, type FocusTarget, type PrepareFocus } from "./focus";
import type { EngineAdapter } from "./adapter";
import type { DocSession } from "./session";
import type { RunStyle } from "./runs";
import type { CellAddr, CellCaretRect, RunSpec } from "./types";

/** 어느 편집 표면의 캐럿인가 — 방향키 경계 동작이 갈린다(셀은 셀 이동으로 강등, 본문은 줄 이동). */
export type CaretKind = "cell" | "body";

/** 지금 살아 있는 캐럿의 UI 계약: 그릴 기하 + 경계 판정에 필요한 오프셋/길이 + 출처. */
/** 글자 범위의 모델 주소. `anchor` = 고르기 시작한 끝, `focus` = 캐럿이 선 끝 — 문서에서 앞선 쪽이 어느 쪽인지는 정해져 있지
 *  않다. `para` 는 셀 글의 줄 순번, `offset` 은 그 줄 · 문단 안의 글자 자리(`blockRuns` 와 같은 셈). */
export type TextSelection =
  | {
      kind: "cell";
      section: number;
      block: number;
      row: number;
      col: number;
      path?: CellAddr[];
      anchor: { para: number; offset: number };
      focus: { para: number; offset: number };
      ranged: boolean;
    }
  | { kind: "body"; section: number; anchor: { block: number; offset: number }; focus: { block: number; offset: number }; ranged: boolean };

export interface ActiveCaret {
  kind: CaretKind;
  rect: CellCaretRect;
  offset: number;
  paraLen: number;
  /** 선택 범위의 고정단(anchor) — `offset`(focus)과 같으면 범위 없음. 두 캐럿 공통 규약. */
  selAnchor: number;
  /** 고른 글이 있는가. 두 끝이 다른 문단이면 `offset` 과 `selAnchor` 가 같아도 참이다 — 둘을 비교하지 말고 이것을 본다. */
  ranged: boolean;
  /** 선택 범위의 줄별 하이라이트(범위가 없으면 빈 배열) — 오버레이가 ref 로 그대로 그린다. */
  rects: RangeRect[];
}

/// CaretRouter — 두 컨트롤러의 상태를 합쳐 하나의 `onChange` 스트림으로 내보내고, 명령(이동/입력/삭제)을
/// 살아 있는 쪽으로 라우팅한다. 자체 상태는 파생값뿐이라 진실은 항상 각 컨트롤러에 있다.
export class CaretRouter {
  private active: CaretKind | null = null;
  private state: ActiveCaret | null = null;
  /** 마우스 텍스트 드래그를 실제로 소유한 캐럿 종류. null이면 기존 블록/마퀴 레인 소유. */
  private dragging: CaretKind | null = null;
  /** controller hit-test가 늦게 끝나도 이미 끝난 포인터 세션을 다시 소유하지 못하게 한다. */
  private dragGeneration = 0;
  private changed = new Emitter<ActiveCaret | null>();
  private commandChain: Promise<unknown> = Promise.resolve();
  private focusVersion = 0;
  private focusCancelVersion = 0;
  private focusTargets: (FocusOrder & { version: number }) | null = null;

  constructor(
    private cell: CellCaretController,
    private body: BodyCaretController,
    private adapter?: EngineAdapter,
    private session?: DocSession,
  ) {
    session?.onLayoutInvalidated(() => this.focusVersion++);
    session?.onDocChange(() => this.focusVersion++);
    this.cell.onChange((s) =>
      this.absorb(
        "cell",
        s && {
          kind: "cell" as const,
          rect: s.rect,
          offset: s.anchor.offset,
          paraLen: s.anchor.paraLen,
          selAnchor: s.anchor.selAnchor,
          ranged: s.anchor.selPara !== undefined || s.anchor.selAnchor !== s.anchor.offset,
          rects: s.rects,
        },
      ),
    );
    this.body.onChange((s) =>
      this.absorb(
        "body",
        s && {
          kind: "body" as const,
          rect: s.rect,
          offset: s.anchor.offset,
          paraLen: s.anchor.paraLen,
          selAnchor: s.anchor.selAnchor,
          ranged: s.anchor.selBlock !== undefined || s.anchor.selAnchor !== s.anchor.offset,
          rects: s.rects,
        },
      ),
    );
  }

  /** 어느 한쪽이라도 답할 수 있으면 캐럿 기능이 켜진 것이다(018: 없는 메서드 = 기능 off). */
  get supported(): boolean {
    return this.cell.supported || this.body.supported;
  }

  get(): ActiveCaret | null {
    return this.state;
  }

  /** `onChange` 가 밖에서 온 편집을 따라 자리만 옮긴 것을 알리는 중인가(#715). 이때 입력 초점을 가져오면 사용자가 누르고 있던
   *  단추에서 초점을 뺏는다. */
  get following(): boolean {
    return this.cell.following || this.body.following;
  }

  /** 지금 글자 범위의 주소(캐럿만 있으면 두 끝이 같다). 캐럿이 없으면 `null`. */
  selection(): TextSelection | null {
    const cell = this.active === "cell" ? this.cell.get()?.anchor : null;
    if (cell) {
      const { section, block, row, col, path, para, offset, selAnchor, selPara } = cell;
      return {
        kind: "cell", section, block, row, col, ...(path ? { path: path.map((p) => ({ ...p })) } : {}),
        anchor: { para: selPara ?? para, offset: selAnchor }, focus: { para, offset }, ranged: this.state!.ranged,
      };
    }
    const body = this.active === "body" ? this.body.get()?.anchor : null;
    if (!body) return null;
    const { section, block, offset, selAnchor, selBlock } = body;
    return { kind: "body", section, anchor: { block: selBlock ?? block, offset: selAnchor }, focus: { block, offset }, ranged: this.state!.ranged };
  }

  onChange(l: (s: ActiveCaret | null) => void): () => void {
    return this.changed.on(l);
  }

  /** 두 캐럿 모두 해제(Escape / 문서 교체 / 이미지 선택 등). */
  clear(): void {
    this.focusVersion++;
    this.focusCancelVersion++;
    this.endDrag();
    this.cell.clear();
    this.body.clear();
  }

  /** 클릭 해소 순서: **셀 먼저**(표 안이 우선 — 기존 053 동작 무회귀), 셀이 아니면 본문 문단.
   *  `extend`(Shift+클릭)는 같은 셀 안, 또는 이어진 본문 문단 사이에서 범위가 되고, 그 밖이면 새 캐럿이다. */
  async clickAt(page: number, x: number, y: number, extend = false): Promise<ActiveCaret | null> {
    this.focusVersion++;
    this.focusCancelVersion++;
    this.endDrag();
    const inCell = await this.cell.clickAt(page, x, y, extend);
    if (inCell) return this.state;
    // #368 — a click on READ-ONLY text (cell or paragraph) dismisses whatever caret is alive, so the
    // next keystroke can never leak into the previously focused target.
    if (this.cell.lastClickVetoed) {
      this.clear();
      return null;
    }
    const inBody = await this.body.clickAt(page, x, y, extend);
    if (!inBody && this.body.lastClickVetoed) this.clear();
    return inBody ? this.state : null;
  }

  /** #507 — current model address, with no page geometry or selection-range internals. */
  getTarget(): FocusTarget | null {
    if (this.active === "cell") {
      const a = this.cell.get()!.anchor;
      return { kind: "cell", section: a.section, block: a.block, row: a.row, col: a.col, para: a.para,
        ...(a.path ? { path: a.path.map((p) => ({ ...p })) } : {}) };
    }
    const a = this.active === "body" ? this.body.get()?.anchor : null;
    return a ? { kind: "paragraph", section: a.section, block: a.block } : null;
  }

  focusCell(addr: FocusCellAddress, offset: FocusOffset = 0, prepare?: PrepareFocus): Promise<boolean> {
    return this.enqueueFocus((ready) => this.focusTarget({ kind: "cell", ...addr }, offset, ready), prepare);
  }

  focusParagraph(addr: FocusParagraphAddress, offset: FocusOffset = 0, prepare?: PrepareFocus): Promise<boolean> {
    return this.enqueueFocus((ready) => this.focusTarget({ kind: "paragraph", ...addr }, offset, ready), prepare);
  }

  /** No-caret navigation starts at the first/last candidate for forward/backward direction. */
  focusNext(direction: 1 | -1 = 1, opts: { wrap?: boolean; navigate?: (current: FocusTarget | null) => FocusTarget | null } = {}, prepare?: PrepareFocus): Promise<boolean> {
    return this.enqueueFocus(async (ready) => {
      if (!this.adapter || !this.session || (direction !== 1 && direction !== -1)) return false;
      if (opts.navigate) {
        const target = opts.navigate(this.getTarget());
        return target ? this.focusTarget(target, 0, ready) : false;
      }
      if (this.focusTargets?.version !== this.focusVersion) {
        const version = this.focusVersion;
        const order = await collectFocusTargets(this.adapter, this.session.pages);
        if (version !== this.focusVersion) return false;
        this.focusTargets = { version, ...order };
      }
      const { targets, compare } = this.focusTargets;
      const current = this.getTarget();
      const ordered = direction === 1 ? targets : [...targets].reverse();
      const after = current ? ordered.filter((t) => compare(t, current) * direction > 0) : ordered;
      const candidates = opts.wrap && current
        ? [...after, ...ordered.filter((t) => compare(t, current) * direction <= 0)]
        : after;
      for (const target of candidates) {
        if (await this.focusTarget(target, 0, ready)) return true;
      }
      return false;
    }, prepare);
  }

  private async focusTarget(target: FocusTarget, offset: FocusOffset, ready: PrepareFocus): Promise<boolean> {
    return !!(target.kind === "cell"
      ? await this.cell.focusAt(target, offset, ready)
      : await this.body.focusAt(target, offset, ready));
  }

  private enqueueFocus(fn: (ready: PrepareFocus) => Promise<boolean>, prepare?: PrepareFocus): Promise<boolean> {
    const cancel = this.focusCancelVersion;
    return this.enqueueCommand(async () => {
      if (cancel !== this.focusCancelVersion || !this.session?.getMeta()?.editable) return false;
      // Preceding typing may have invalidated layout. Start the geometry snapshot only after that
      // command has settled; subsequent layout/click/clear changes still invalidate this request.
      const version = this.focusVersion;
      const ready: PrepareFocus = async (rect) => version === this.focusVersion
        && (!prepare || await prepare(rect)) && version === this.focusVersion;
      try { return await fn(ready); } catch { return false; }
    });
  }

  private enqueueCommand<T>(fn: () => Promise<T>): Promise<T> {
    const result = this.commandChain.then(fn);
    this.commandChain = result.catch(() => undefined);
    return result;
  }

  /** #368 — re-check the live caret against the host's edit policy (dynamic predicates). */
  revalidate(): void {
    this.cell.revalidate();
    this.body.revalidate();
  }

  /** 고칠 수 있는 글 위에서 시작한 마우스 드래그를 텍스트 레인이 소유한다(#699 — 캐럿이 없어도).
   *  캐럿은 실제로 끌리기 시작할 때 옮겨진다. 순서는 `clickAt` 과 같다: 셀 먼저, 아니면 본문 문단. */
  async beginDragAt(page: number, x: number, y: number): Promise<boolean> {
    this.endDrag();
    const generation = this.dragGeneration;
    let kind: CaretKind | null = (await this.cell.beginDragAt(page, x, y)) ? "cell" : null;
    if (generation !== this.dragGeneration) return false;
    if (!kind) kind = (await this.body.beginDragAt(page, x, y)) ? "body" : null;
    if (generation !== this.dragGeneration) return false;
    this.dragging = kind;
    return kind !== null;
  }

  /** 텍스트 드래그 focus 이동. 본문은 이웃 문단으로, 셀은 그 셀의 다른 문단으로 이어진다(#703). 표 · 그림 · 고칠 수
   *  없는 문단 앞에서는 멈춘다. `"cells"` = 시작 셀을 벗어나 글자 범위를 거뒀다 — 호출자가 셀 고르기로 잇고
   *  `dragTo` 를 계속 부르면, 시작 셀로 돌아왔을 때 `true` 와 함께 글자 범위가 돌아온다. */
  async dragTo(page: number, x: number, y: number): Promise<boolean | "cells"> {
    if (this.dragging === "cell") return this.cell.dragTo(page, x, y);
    if (this.dragging === "body") return this.body.dragTo(page, x, y);
    return false;
  }

  /** 드래그 소유권만 종료하고 만들어진 범위는 유지한다. */
  endDrag(): void {
    this.dragGeneration++;
    this.cell.endDrag();
    this.body.endDrag();
    this.dragging = null;
  }

  /** 좌우 이동(문단/셀 문단 안). 살아 있는 캐럿이 없으면 no-op. */
  async move(delta: number): Promise<void> {
    return this.enqueueCommand(async () => {
      if (this.active === "cell") await this.cell.move(delta);
      else if (this.active === "body") await this.body.move(delta);
    });
  }

  /** Shift+←/→ — 두 캐럿 공통(같은 `{anchor, focus}` 규약). */
  async extend(delta: number): Promise<void> {
    return this.enqueueCommand(async () => {
      if (this.active === "cell") await this.cell.extend(delta);
      else if (this.active === "body") await this.body.extend(delta);
    });
  }

  /** Shift+↑/↓ — 줄 단위 범위 확장. 처리했으면 true. */
  async extendLine(delta: number): Promise<boolean> {
    return this.enqueueCommand(async () => {
      if (this.active === "cell") await this.cell.extendLine(delta);
      else if (this.active === "body") await this.body.extendLine(delta);
      else return false;
      return true;
    });
  }

  /** ⌘A — 셀 안이면 그 셀 전체, 본문이면 본문 전체. 본문은 표 · 그림이나 고칠 수 없는 문단을 건너지 않는다:
   *  `"part"` = 그래서 일부만 골랐다. 캐럿이 없으면 `null`(호출자가 브라우저 기본동작에 양보). */
  async selectAll(): Promise<"all" | "part" | null> {
    return this.enqueueCommand(async () => {
      if (this.active === "cell") return this.cell.selectAll();
      if (this.active === "body") return this.body.selectAll();
      return null;
    });
  }

  /** ⌘B/⌘I — 선택 **범위에만** 서식 토글(범위 없으면 false). 셀=SetTableCellRuns / 본문=SetParagraphRuns. */
  async toggleStyle(key: ToggleKey): Promise<boolean> {
    return this.enqueueCommand(async () => {
      if (this.active === "cell") return this.cell.toggleStyle(key);
      if (this.active === "body") return this.body.toggleStyle(key);
      return false;
    });
  }

  /** Enter — **본문 캐럿 전용** 문단 분리(`SplitParagraph`). 셀의 Enter 는 기존대로 "\n" 삽입이라
   *  호출자가 `insertText("\n")` 을 쓴다(다문단 셀 처리가 이미 있다). 처리했으면 true. */
  async splitParagraph(): Promise<boolean> {
    return this.enqueueCommand(async () => {
      if (this.active !== "body") return false;
      return this.body.splitParagraph();
    });
  }

  /** 위/아래 줄 이동 — **본문 캐럿 전용**(셀은 036 셀 이동으로 강등되는 기존 동작을 지킨다).
   *  처리했으면 true(호출자가 기본동작을 막는다), 아니면 false(호출자가 셀 이동으로 넘긴다). */
  async moveLine(delta: number): Promise<boolean> {
    return this.enqueueCommand(async () => {
      if (this.active !== "body") return false;
      await this.body.moveLine(delta);
      return true;
    });
  }

  /** Home/End — 셀은 현재 시각 줄의 처음/끝(leaf 줄정보, issue #48). 본문은 v1로 문단
   *  처음/끝으로 이동한다 — 시각 줄 경계 이동은 #52 후속. */
  async moveToLineEnd(which: "start" | "end"): Promise<boolean> {
    return this.enqueueCommand(async () => {
      if (this.active === "cell") return !!(await this.cell.moveToLineEnd(which));
      if (this.active === "body") {
        const a = this.body.get()?.anchor;
        if (!a) return false;
        await this.body.move(which === "start" ? -a.offset : a.paraLen - a.offset);
        return true;
      }
      return false;
    });
  }

  async insertText(text: string): Promise<boolean> {
    return this.enqueueCommand(async () => {
      if (this.active === "cell") return this.cell.insertText(text);
      if (this.active === "body") return this.body.insertText(text);
      return false;
    });
  }

  /** 평문 붙여넣기. 셀/본문 모두 개행을 bare run separator로 보존하며, 각각
   *  SetTableCellRuns / SetParagraphRuns 한 번으로 커밋된다(한 paste = 한 engine undo). */
  async pasteText(text: string): Promise<boolean> {
    const normalized = text.replace(/\r\n?/g, "\n");
    return this.enqueueCommand(async () => {
      if (this.active === "cell") return this.cell.insertText(normalized);
      if (this.active === "body") return this.body.pasteText(normalized);
      return false;
    });
  }

  async deleteBack(): Promise<boolean> {
    return this.enqueueCommand(async () => {
      if (this.active === "cell") return this.cell.deleteBack();
      if (this.active === "body") return this.body.deleteBack();
      return false;
    });
  }

  /** 고른 글자 범위의 런(서식 포함), 범위가 없으면 null. 앞서 친 글이 다 들어간 뒤에 읽는다. */
  async readRange(): Promise<RunSpec[] | null> {
    return this.enqueueCommand(async () => {
      if (this.active === "cell") return this.cell.readRange();
      if (this.active === "body") return this.body.readRange();
      return null;
    });
  }

  /** 고른 글자 범위만 지운다. 범위가 없으면 false 이고 아무것도 지우지 않는다. */
  async deleteRange(): Promise<boolean> {
    return this.enqueueCommand(async () => {
      if (this.active === "cell") return this.cell.deleteRange();
      if (this.active === "body") return this.body.deleteRange();
      return false;
    });
  }

  /** 캐럿 자리의 런 스타일(059 IME 미리보기). 읽기 전용 — 캐럿을 건드리지 않는다. */
  async styleAtCaret(): Promise<RunStyle | null> {
    if (this.active === "cell") return this.cell.styleAtCaret();
    if (this.active === "body") return this.body.styleAtCaret();
    return null;
  }

  /** 한쪽 컨트롤러의 상태 변화를 흡수한다. 비활성 쪽의 `null`은 **무시**(상호 배제 해제가 살아 있는
   *  캐럿을 지우지 못하게 — 플리커/유실 방지). */
  private absorb(kind: CaretKind, next: ActiveCaret | null): void {
    if (next) {
      const other = this.active && this.active !== kind ? this.active : null;
      this.active = kind;
      this.state = next;
      if (other) (other === "cell" ? this.cell : this.body).clear(); // 상호 배제 (그 clear는 위 규칙으로 무시된다)
      this.changed.emit(this.state);
      return;
    }
    if (this.active !== kind) return;
    this.active = null;
    this.state = null;
    this.changed.emit(null);
  }
}
