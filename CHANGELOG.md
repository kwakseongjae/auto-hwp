# Changelog

auto-hwp(오토한글)의 **사용자 가시 변경**을 기록한다. 대상은 npm 패키지 4종
(`@auto-hwp/engine` · `@auto-hwp/editor-core` · `@auto-hwp/ai-protocol` · `@auto-hwp/react`),
`auto-hwp` CLI, 그리고 공개 데모다. 내부 리팩터·문서·CI는 사용자에게 보이는 결과가 있을 때만 적는다.

형식은 [Keep a Changelog](https://keepachangelog.com/ko/1.1.0/)를 따르되, 아래 정책 때문에
`파괴 변경` 카테고리를 하나 더 쓴다. 각 항목은 한국어가 정본이고 영어 한 줄을 병기한다.

## 버저닝 정책 (0.x)

- 이 프로젝트는 [유의적 버저닝](https://semver.org/lang/ko/)을 따르지만 **아직 0.x다.**
  0.x 동안에는 **patch·minor 어느 자리가 올라가도 파괴 변경이 있을 수 있다.**
  1.0 이전에 "minor는 안전하다"는 semver의 보장은 적용되지 않는다.
- 대신 **모든 파괴 변경은 예외 없이 이 파일의 해당 릴리스 `파괴 변경` 절에 기록한다.**
  마이그레이션 방법을 같은 줄에 적는 것을 규칙으로 한다. 여기에 없는 파괴 변경은 결함이다.
- **안정 축 — Intent 스키마 v0는 다르다.** `docs/INTENT-SCHEMA.md`가 동결한 Intent JSON 표면은
  0.x 전체에 걸쳐 **additive-only**다: 필드 추가는 `Option<T>`(생략 가능)로만 하고, 의미 변경·필드
  삭제·필수화는 `intent_version` 범프로만 한다. 디코더는 `deny_unknown_fields`라 **알 수 없는
  intent 태그나 오타 필드를 조용히 무시하지 않고 하드 에러로 거부**한다(에이전트가 오타를 "성공"으로
  오인하는 것을 막기 위해). 즉 **TypeScript SDK 표면은 0.x 동안 불안정하고, Intent 계약은 안정이다.**
  - **예외 1건 (#481, 2026-10-23 메인테이너 결정)**: 0.1.0 동결 전, 버그로 확정된 생략값 의미 변경
    (`RunSpec` 에서 생략한 글자 속성 = 「끔」 → 「바꾸는 자리의 값을 물려받기」)은 `intent_version` 범프 없이
    해당 릴리스 `파괴 변경` 절에 기록했다. 근거는 RFC #496 §9.
- npm 패키지 4종은 **한 버전으로 함께 올린다**(버전 동기). `@auto-hwp/react`는 발행 시점의 형제
  패키지 버전을 읽어 `^<버전>`으로 요구한다.
- **Rust 워크스페이스(`auto-hwp` CLI 포함)는 별도 릴리스가 없다.** `Cargo.toml`의
  `workspace.package.version`은 `0.0.1`에 머물러 있고 crates.io 발행도 없다 — CLI는 소스에서
  빌드해 쓴다. 그래서 CLI 변경도 npm 릴리스 절에 함께 적되 이 사실을 명시한다.

*(EN — Versioning: this project is pre-1.0. During 0.x any version bump may contain breaking changes;
every one of them is recorded in this file with a migration note. The exception is the Intent JSON
schema (v0), which is additive-only and rejects unknown intents/fields with a hard error. The four npm
packages are released in lockstep. One recorded exception (#481): before the 0.1.0 freeze, a confirmed-bug change to
what an omitted RunSpec field means was logged under Breaking without an `intent_version` bump.)*

---

## [Unreleased]

## [0.0.39] — 2026-12-29

4패키지(`@auto-hwp/engine` · `editor-core` · `ai-protocol` · `react`) lockstep. 쪽을 넘겨 쓸 때 커서를 잃지 않게 한다. 조판 · 쪽 수 · 파일은 0.0.38 과 같다. / The caret is kept when writing runs over a page break. Layout, page counts and files are the same as 0.0.38.

### 고침 (Fixed)

- **쪽을 넘겨 써도 커서가 남는다.** 이어 치거나 긴 글을 붙여 한 문단이 다음 쪽으로 나뉘면 커서가 사라져, 그 뒤에 친 글이 들어가지 않았다. 이제 글자마다 제 쪽을 알아 커서가 다음 쪽의 맞는 자리에 선다. 나뉜 문단을 눌러 서기 · 끌어 고르기 · ↑↓ 도 된다. / The caret
  survives when typing or pasting splits a paragraph over pages; what was typed after that used to be dropped. Clicking, dragging and ↑↓ work across the split too.
- **쪽의 마지막 줄에서 Enter 를 눌러도 커서가 남는다.** 「빈 줄 감추기」 가 켜진 문서는 쪽 끝에 안 들어가는 빈 문단을 한글처럼 높이 없이 그 쪽에 둔다. 커서가 그 문단에 서지 못해, 이어 친 글이 들어가지 않았다. 이제 바로 위 글자 크기의 커서가 서고, 글자를 치면 문단이
  다음 쪽 첫 줄로 간다. `focusParagraph` 도 그 문단에 선다. 쪽 수와 그림은 그대로다. / So does Enter on the last line of a page: in sections that hide empty lines the new blank paragraph has no height there, and the caret was lost.

## [0.0.38] — 2026-12-29

4패키지(`@auto-hwp/engine` · `editor-core` · `ai-protocol` · `react`) lockstep. 셀의 세로 「위 정렬」 과, 표 둘레의 세로 자리 셋을 한글에 맞춘다. 줄 나눔 · 글자 폭은 0.0.37 과 같다. / Cells aligned to the top
start at the top, and three vertical gaps around tables follow Hangul. Line breaks and glyph widths are the same as 0.0.37.

### 고침 (Fixed)

- **셀의 세로 「위 정렬」** — 파일에 위 정렬로 적힌 셀의 글이 늘 가운데에 놓였다. 셀의 위 여백 바로 아래에서 시작하고, 커서와
  눌러서 잡히는 자리도 같다. 아래 정렬은 아직 가운데로 그린다. / Top-aligned cells start below their top padding (text,
  caret and clicks). Bottom-aligned cells are still drawn centred.
- **한 문단에 표가 둘일 때의 간격** — 나란히 들어가지 않는 두 표 사이에 그 문단의 줄 간격을 둔다. 지금까지는 마지막 표 뒤에만
  있어 아래 내용이 그만큼 올라갔다. / Two tables of one paragraph on separate lines keep its line spacing between them.
- **쪽 맨 위 표의 바깥 여백** — 글자처럼 취급한 표가 쪽 맨 위에 오면 위 바깥 여백이 사라졌다. 이제 남는다(여백을 두면 그 쪽에
  들어가지 않는 표는 그대로). / An in-line table at the top of a page keeps its outer top margin.
- **표 바로 뒤의 빈 문단** — 표의 여백과 줄 간격으로 쪽이 찬 뒤에 온 빈 문단은, 글이 이어지면 다음 쪽 첫 줄이 된다. 뒤가 쪽
  나누기이거나 문서 끝이면 예전처럼 앞 쪽에 남는다. / An empty paragraph right behind a table that filled its page is the
  first line of the next page when text follows it.

## [0.0.37] — 2026-12-28

4패키지(`@auto-hwp/engine` · `editor-core` · `ai-protocol` · `react`) lockstep. 표의 열 너비를 끌어 바꾼 뒤 저장해도 표의 폭이 그대로 남는다. 다른 동작은 0.0.36 과 같다. / Resizing a table column no longer shrinks the saved table.
Everything else is the same as 0.0.36.

### 고침 (Fixed)

- **열 너비를 끌어도 표의 폭이 남는다.** `SetTableColWidths` 가 받는 비율(편집기는 합이 약 1,000 인 수를 보낸다)이 그대로 열의 폭으로 저장돼, 저장한 HWPX 를 한글에서 열면 표가 3.5 mm 로 보였다. 화면은 표를 본문 폭으로 늘려 그려서 드러나지 않았다. 이제 표가 가진
  폭(없으면 본문 폭)을 비율대로 나눈다. **0.0.36 까지의 판으로 열 너비를 바꿔 저장한 파일은 표의 폭이 이미 줄어 있다** — 그 파일은 한글에서 표 폭을 다시 정한다. / Resizing a column keeps the width of the table. The ratios were saved as the widths themselves, so the table opened 3.5 mm
  wide in Hangul; files saved that way before keep the narrow table.

## [0.0.36] — 2026-12-28

4패키지(`@auto-hwp/engine` · `editor-core` · `ai-protocol` · `react`) lockstep. `.hwp` 를 HWPX 로 바꿀 때 도형 · 표의 성질 · 셀 배경 그림 · 확인란이 남는다. 확인란은 화면에 그리고 눌러서 켠다. `.hwpx` 를 여는 화면과 PDF 도
표의 줄과 행 높이가 한글에 더 가깝다. / Converting `.hwp` to HWPX keeps shapes, table properties, picture-filled cells and tick boxes. Tick boxes are drawn and can be clicked. Lines and row heights of tables in `.hwpx` are closer to
Hangul on screen and in PDF.

### 파괴 변경 (Breaking)

- **`.hwp` 를 바꾼 HWPX 의 문단 차례가 달라질 수 있다.** 글과 한 문단에 있던 표, 한 문단에 있던 표 여럿을 따로 떼지 않고 원래 문단에 둔다. 0.0.35 로 바꾼 파일에서 얻은 블록 주소(`section` · `block`)를 새로 바꾼 파일에 쓰지 말고 다시 찾는다. /
  Block addresses taken from a file converted by 0.0.35 may not fit the same document converted again: tables now stay in the paragraph they share.
- **0.0.35 까지로 바꿔 둔 HWPX 는 원본 `.hwp` 를 다시 바꾼다.** 그 파일에는 표를 실은 문단의 줄 간격과 글자 크기가 기본값(160% · 10pt)으로 적혀 있다. 0.0.36 은 표 아래 간격을 그 값으로 셈하므로, 표가 쪽을 꽉 채우는 문서는 쪽이 늘 수 있다. / Convert
  the original `.hwp` again if you keep files made by 0.0.35 or older: the paragraph that holds a table carries default line spacing and size (160%, 10pt) in them, and 0.0.36 uses those for the gap below the table, so pages may be added.
- **Rust 구조체에 필드가 늘었다.** `Table`(`flow_placement` · `host_offset` · `page_break` · `page_foot_height`) · `Cell.attrs` · `Paragraph.line_records` · `ParaShape.bullet` · `ParaShapePatch.checked` · `CellDiagonal.rays` · `BorderFillDef.image` ·
  `ShapeRef`(`group_box` · `markup`). `BreakReason` 에 `KeepWithNext` 가 늘었다. 구조체 리터럴로 만드는 코드는 기본값을 적는다. 고정 안내문 `HWP5_CONVERSION_NOTICE` 는 없앴다 — 문서마다 센 결과(`conversion_losses`)를 쓴다. / Rust only: new fields on these structs;
  `HWP5_CONVERSION_NOTICE` is gone, use `conversion_losses`.
- **`auto-hwp layout-check --json` 의 `oracle_pages` 가 `rhwp_pages` 가 됐다.** 한글의 쪽 수가 아니라 rhwp 가 다시 센 쪽 수다. 한글이 나눈 자리와 견주려면 `--page-starts` 를 쓴다. / The field was rhwp's own page count, not Hangul's; use `--page-starts` to compare with
  Hangul.

### 추가 (Added)

- **확인란(☐ ↔ ☑)을 그리고, 누르면 켜고 끈다.** 양식의 고르는 네모는 글자가 아니라 문단의 글머리표라서 그려지지 않았다. `SetParagraphShape.checked` · `tickBoxAt` · `EditController.toggleTickBoxAt` 이 늘었고 되돌리기는 한 번이다. / Tick-box
  bullets are drawn and toggled by a click, as one undo step.
- **편집 정책이 확인란만 허락할 수 있다.** `checked` 하나만 바꾸는 명령의 `EditTarget` 에 `tick: true` 가 실린다. / An edit policy can allow ticking alone.
- **`auto-hwp convert` 가 바꾸면서 줄어든 개체를 종류마다 적는다.** `--fail-on-loss` 를 주면 하나라도 줄 때 실패로 끝난다. / `convert` lists what the converted file has fewer of; `--fail-on-loss` makes that an error.

### `.hwp` → HWPX 에 남는 것 (Conversion)

- **도형.** 글상자 · 선 · 타원 · 다각형 · 묶음이 제 크기 · 자리 · 선 · 채움 · 글과 함께 남는다. 전에는 모두 사라졌다. / Text boxes, lines, ellipses, polygons and groups are kept.
- **표의 성질.** 제목 셀과 「제목 줄 자동 반복」, 쪽 경계에서 나누는 방식, 표의 자리, 셀의 정렬 · 글자 방향 · 필드 이름 · 보호를 옮긴다. 전에는 모든 표의 첫 행이 쪽마다 되풀이되어 쪽이 늘었다. / Title cells, row repeat, page-break mode,
  placement and cell properties. Every table used to repeat its first row on each page.
- **문단의 쪽 나눔 표시.** 「다음 문단과 함께」 · 「문단 보호」 · 「외톨이줄 보호」 · 「문단 앞에서 항상 쪽 나눔」 을 옮긴다. / Keep with next, keep lines together, widow and orphan control, and page break before.
- **셀 배경 그림 · 대각선 · 점선과 파선.** 배경 그림은 `.hwpx` 를 열 때도 그린다. / Picture-filled cells (now drawn from `.hwpx` too), cell diagonals, and dotted versus dashed lines.

### 화면이 달라지는 것 (Rendering)

한글이 저장한 줄로 쪽 수를 정확히 셀 수 있는 문서 335개 가운데 한글과 쪽 수가 같은 것은 0.0.35 의 311개에서 312개가 됐다(차이의 합 55 → 48쪽). 그 가운데 `.hwp` 를 HWPX 로 바꾼 200개는 183개에서 189개가 됐다(50 → 26쪽). / Of 335 documents whose
stored lines give Hangul's page count exactly, 312 match (311 in 0.0.35); of the 200 converted from `.hwp`, 189 match (183). The differences add up to 48 pages (55) and 26 pages (50).

- **「다음 문단과 함께」 를 따른다.** 다음 문단의 첫 줄이 들어갈 자리가 없으면 제목이나 표 이름이 함께 다음 쪽으로 간다. 다음이 「문단 보호」 문단이면 문단 전체를, 글자처럼 취급한 표면 표 전체를 본다. / "Keep with next" is followed: a heading or caption moves to the next page
  with the first line of what comes after it, or with the whole table when the table is treated as a character.
- **표를 실은 줄 아래의 간격을 한글과 같게 둔다.** 저장된 줄 기록이 없는 문서에서는 이 간격이 빠져 있었다. / The gap below the line a table stands in is no longer dropped in files without stored lines.
- **셀 글의 줄이 한글이 끊은 자리에 더 자주 맞는다.** 고정폭 빈칸이나 줄 나눔이 든 문단도 저장된 줄을 따른다. / Cell text with fixed-width blanks or forced breaks follows Hangul's stored lines.
- **셀을 촘촘히 합친 표가 저장된 높이보다 커지지 않는다.** / Tables with many merged cells no longer grow past their stored height.
- **쪽 끝에서 한글이 낮춰 그린 한 행 표를 다음 쪽으로 보내지 않는다.** 글이 다 보일 때만 낮춘다. / A one-row table Hangul lowered at the foot of a page stays there when all its text shows.

### 알려진 것 (Known issues)

- 셀 하나에 쪽보다 큰 그림이 여러 장 쌓인 문서는 그림을 쪽마다 나눠 그리지 못해, 첫 그림 뒤가 화면과 PDF 에서 잘린다. 저장한 파일에는 모두 남는다. / Several page-high pictures stacked in one cell are cut after the first page on screen
  and in PDF; the saved file has them all.
- 시험지 · 보도자료 몇 건은 0.0.35 보다 한 쪽 늘거나 준다(`.hwp` 를 바로 열 때도, 바꾼 파일도). / A few exam papers and press releases gain or lose a page over 0.0.35, opened directly or converted.
- 켠 확인란을 한컴 웹은 빈 네모로 그린다(화면도 PDF 도). 파일에는 켜진 채 남아 있다. / Hancom's web app draws a ticked box as empty, on screen and in its PDF; the file keeps it ticked.
- 글자처럼 취급한 표가 쪽 끝에 걸리면 행마다 나눈다. 한글은 통째로 다음 쪽으로 보낸다. 「다음 문단과 함께」 로 묶인 표만 한글과 같다. / A table treated as a character is still cut between rows at the foot of a page, unless a "keep with next" paragraph leads it; Hangul
  moves it whole.
- 글자처럼 취급한 좁은 표 오른쪽에 글이 있으면 그 글을 표 아래 한 줄로 놓는다. 「한 줄로 입력」 셀의 글은 줄을 좁히지 않고 나눈다. / Text to the right of a narrow table in the same line is laid out below it, and text of a "fit in one line" cell wraps.
- 한 표가 수천 행인 문서는 쪽을 나누는 데 몇 분이 걸린다(0.0.35 도 같다). / A table with thousands of rows takes minutes to paginate, as in 0.0.35.
- 「다음 문단과 함께」 는 단이 하나인 구역에서만 따른다. 「문단 보호」 는 그 묶음의 다음 문단에서만 보고, 「외톨이줄 보호」 는 아직 따르지 않는다. / "Keep with next" is followed in one-column sections only, "keep lines together" only for the paragraph after such a
  run, and widow and orphan control not yet.
- `.hwp` 를 바꿀 때 문단 번호 · 개요 번호 · 누름틀 · 계산식 · 글자 겹침 · 곡선 · 연결선은 아직 남지 않는다. 구역마다 머리말 · 꼬리말은 종류별로 하나만 남는다. `convert` 가 이것을 적는다. / Paragraph and outline numbers, click-here
  fields, formulas, overlapped characters, curves and connectors are not carried yet, nor a second header or footer of the same kind in a section. `convert` reports them.

## [0.0.35] — 2026-12-28

4패키지(`@auto-hwp/engine` · `editor-core` · `ai-protocol` · `react`) lockstep. 표가 든 HWPX 양식이 한글이 그리는 모양에 더 가깝다: 크기를 고정한 표의 행 높이, 표와 한 문단인 글의 자리, 글이 있는 셀의 대각선. 화면과
PDF 가 함께 바뀐다. HWPX 로 저장하는 방식은 그대로다. / HWPX forms with tables are laid out closer to Hangul: rows of size-locked tables, text that shares a paragraph with a table, and diagonals in cells with text. Screen and PDF
change together; how HWPX is saved does not.

### 파괴 변경 (Breaking)

- **`Table.size_locked` · `Table.below_host_text` · `Paragraph.table_on_last_line` 필드가 늘었다 (#717).** 구조체 리터럴로 만드는 Rust 코드는 `false` 를 적는다. *(EN — Breaking, Rust only: new boolean fields on `Table` and `Paragraph`.)*

### 화면이 달라지는 것 (Rendering)

- **「크기 고정」 표의 행이 빈 문단 때문에 커지지 않는다 (#717).** 한글은 크기를 고정한 표의 행을 적힌 높이대로 두는데, 셀에 남은 빈 문단까지 세어 행을 키우고 있었다. 글이 가려질 때는 전처럼 행이 커진다. 고정하지 않은 표는
  그대로다. / Rows of a size-locked table keep their declared height past blank paragraphs; they still grow when text would be hidden.
- **표와 같은 문단에 있는 글이 표 위 줄에 놓인다 (#717).** 「(단위: …)」처럼 글 다음 줄에 표가 서는 문단을 표부터 그리고 있었다. 본문과 셀 안이 같다. 쪽 수가 줄어드는 문서가 있다. 블록의 차례와 주소는 바뀌지 않는다. / Text that
  shares a paragraph with a table on its next line is laid above that table, in the body and in cells. Block order and addresses stay as they were.
- **글이 있는 셀에도 대각선을 그린다 (#717).** 표 모서리의 「행 이름 \\ 열 이름」 셀이 그렇다. 전에는 빈 셀에만 그렸다. / A cell's diagonal is drawn under its text too, not only in empty cells.

## [0.0.34] — 2026-12-24

4패키지(`@auto-hwp/engine` · `editor-core` · `ai-protocol` · `react`) lockstep. 글자 고르기가 문단을 건너고, 표시 · 개체와 한데 묶인 문단도 고칠 수 있고, 문단의 정렬 · 줄 간격을 읽을 수 있다. **올리기 전에 파괴 변경을 먼저 읽는다**:
⌘A 가 고르는 넓이와, 고른 글이 있는지 보는 법이 바뀌었다. / Read the breaking changes first: ⌘A selects more, and a live text range is now told by `ActiveCaret.ranged`.

### 파괴 변경 (Breaking)

- **`ParaSource.elements` · `elements_edited` 필드가 늘었다 (#712).** 구조체 리터럴로 만드는 Rust 코드는 빈 목록과 `false` 를 적는다. *(EN — Breaking, Rust only: new fields on `ParaSource`.)*
- **⌘A(Ctrl+A)가 셀 전체 · 본문 전체를 고른다 (#703).** 전에는 커서가 선 문단 하나였다. 본문은 표 · 그림이나 고칠 수 없는 문단을 건너지 않고, 일부만 골랐으면 알림으로 말한다. 마이그레이션: 문단
  하나만 고르던 동작에 기대던 호스트는 제 단축키로 막거나 바꾼다. editor-core 의 `CaretRouter.selectAll()` 은 `"all"` · `"part"` · `null`, `CellCaretController` · `BodyCaretController` 의 것은 그 범위를
  고른다. *(EN — Breaking: ⌘A selects the whole cell, or the whole body up to the nearest table, picture or locked paragraph — it used to select one paragraph. `CaretRouter.selectAll()` resolves to
  `"all"`, `"part"` or `null`.)*
- **고른 글이 있는지는 `ActiveCaret.ranged` 로 본다 (#703).** 두 끝이 다른 문단이면 `offset` 과 `selAnchor` 가 같아도 고른 글이 있다. 마이그레이션: `caret.selAnchor !== caret.offset` 을
  `caret.ranged` 로 바꾼다. 셀 · 본문 캐럿의 앵커에는 `selPara` · `selBlock` 이 늘었다(두 끝이 다른 문단일 때만). `CaretRouter.dragTo` 는 시작 셀을 벗어나면 `"cells"` 를 준다.
  *(EN — Breaking, TypeScript: test `ActiveCaret.ranged` instead of comparing `selAnchor` with `offset`; `CaretRouter.dragTo` may resolve to `"cells"`.)*
- **편집 정책에 여러 명령이 한 묶음으로 온다 (#703).** 문단을 건너 고른 글을 지우거나 덮어쓰면 `editable` · `onBeforeApply` 가 `SetParagraphRuns` · `DeleteBlock` · `MergeParagraph` 를 함께 본다.
  하나라도 거절하면 아무것도 바뀌지 않는다. *(EN — Breaking: an edit across paragraphs reaches the policy as one batch of these intents.)*
- **`editable` 이 셀의 줄 하나를 묻기도 한다 (#703).** 글자 범위를 고르는 동안 `{ kind: "cell", …, para }` 로 부른다. `false` 면 범위가 그 줄 앞에서 멈춘다 — 셀 안에 인쇄된 제목이 ⌘A 와 지우기에 함께 지워지지 않게 한다. 마이그레이션: 셀 안에 지키는 줄이 있는 호스트는
  `para` 가 있을 때 그 줄을 답한다. `para` 를 보지 않는 호스트는 전처럼 셀 전체로 답한다. *(EN — Breaking: while a text range grows, `editable` is also asked about single lines of a cell (`para`); return `false` to keep a printed line out of ⌘A and
  of a drag. Hosts that ignore `para` answer for the whole cell, as before.)*
- **`Table.frame: Option<bool>` 필드가 늘었다 (#710).** 구조체 리터럴로 만드는 Rust 코드는 `None` 을 적는다. *(EN — Breaking, Rust only: new field `Table.frame`.)*

### 추가 (Added)

- **`paragraphShapes` — 문단의 정렬과 줄 간격을 읽는다 (#715).** `SetParagraphShape` 가 받는 낱말 그대로(`align` · `line_spacing_pct`) 돌려준다. 셀이면 그 안의 문단마다 하나씩, `blockRuns` 가 이어 붙이는 순서로 준다. 표 안의 표는
  `paragraphShapesPath` 로 읽는다. 고친 문단에는 고치기 전 값이 `original` 에 함께 온다. `shape` 는 그 모양의 번호라, 같은 번호끼리는 같은 모양이다. 줄 간격이 비율이 아니면(고정 · 여백만 · 최소) `line_spacing_pct` 는 `null` 이다. / Read a paragraph's alignment and line spacing in the words
  `SetParagraphShape` takes: one entry per paragraph of a cell, with the shape before the edit in `original`.
- **본문에서 표시 · 개체와 글이 한데 묶인 문단도 고친다 (#712).** 쪽 번호 제어를 품은 첫 제목 줄, 각주 · 도형 · 누름틀이 글 사이에 낀 문단이 그렇다. 글만 다시 쓰고 나머지는 원본 바이트 그대로 제자리에 둔다. Enter 로 나누고 Backspace 로 합치는 것도 된다. 눈에 보이는 요소의 앞뒤 글을
  한꺼번에 바꾸는 편집과, 요소보다 앞에서 나누는 것은 `invalid target: …` 으로 거절한다. 표가 낀 문단은 아직 고칠 수 없다. / Body paragraphs whose text shares a run with something else, or has something between its letters, can be edited, split and joined; everything
  beside the text is saved byte for byte.
- **`WorkspaceHandle.getTextSelection()` — 고른 글자 범위의 두 끝을 바로 읽는다 (#703).** 셀은 줄 순번과 글자 자리, 본문은 블록과 글자 자리다. `subscribe` 의 `selection` 이 글자 범위가 바뀔 때도 온다(한 프레임에 한 번까지). React 없이는 `CaretRouter.selection()`.
  / Read the address of the live text range synchronously; `subscribe` reports `selection` when it changes.
- **글자 고르기가 문단을 건넌다 (#703).** 본문의 이어진 문단들과 셀 안의 여러 줄을 끌기 · Shift+방향키 · Shift+클릭으로 고르고, 복사 · 오려 두기 · 덮어 치기 ·
  붙여넣기 · 굵게/기울임/밑줄 · 지우기(Backspace · Delete) · Enter 를 실행취소 한 번으로 한다. 셀에서 끌어 이웃 셀로 나가면 셀 고르기가 되고, 돌아오면 다시 글자 고르기다. 쪽 끝에 끌고 있으면 화면이 따라
  내려간다. 표 · 그림 · 고칠 수 없는 문단 앞에서는 멈춘다. ⌘A(와 `selectAll()`)는 셀 안이면 그 셀 전체, 본문이면 본문 전체를 고르고, 막혀서 일부만 골랐으면 그렇게 알린다. 새 명령은 없다: 본문의 지우기는 `SetParagraphRuns` · `DeleteBlock` · `MergeParagraph` 한 묶음이다.
  / Text selection crosses paragraphs, in the body and inside a cell; every edit on it is one undo step. Dragging into another cell selects cells.

### 고침 (Fixed)

- **밖에서 온 편집 뒤에 캐럿과 고른 글의 칠이 글을 따라간다 (#715).** 정렬 · 줄 간격 · 글자 크기를 바꾸거나 실행을 취소하거나 제안을 확정하면 글은 옮겨 가는데 캐럿과 파란 칠은 옛 자리에 남았고, 본문에서는 그 뒤의 화살표도 옛 자리에서 셌다.
  이제 고른 두 끝을 그대로 두고 새 자리에 다시 세운다. 글이 줄었으면 새 길이에 맞추고, 그 문단이나 셀이 없어졌으면 캐럿도 사라진다. 이때 입력 초점은 옮기지 않는다. `CaretRouter.following` 이 그런 알림인지 말해 준다. / The caret and the selection highlight follow the text after an edit from
  outside (alignment, font size, undo, an accepted proposal). Focus stays where it was; `CaretRouter.following` tells such an update apart.
- **HWPX 의 숨은 설명이 본문으로 읽히지 않는다 (#707).** 숨은 설명 안의 문단이 화면에 빈 줄로 나오고, 거기에 쓴 글은 새 본문 문단으로 저장됐다. 이제 화면에 나오지 않고 저장본에 그대로 남는다. 숨은 설명이 든 문서는
  그 뒤 블록 번호가 설명의 문단 수만큼 앞당겨지므로, 블록 주소를 저장해 둔 호스트는 다시 읽는다. *(EN — Paragraphs inside a HWPX hidden comment are no longer read as body text; they stay in the saved
  file. In such a document the block numbers after the comment move down by its paragraph count.)*
- **표를 품은 1×1 셀의 글을 모두 지우고 다시 써도 안쪽 표의 글을 덮어쓰지 않는다 (#710).** 글이 비는 순간 그 셀의 주소가 안쪽 표의 첫 셀로 바뀌어, 다음에 쓴 글이 그 셀에 들어가고 바깥 셀은 화면에서 사라졌다. 이제 문서를 연 뒤 셀의 주소는
  편집으로 바뀌지 않는다. 빈 1×1 셀에 표를 넣거나 안쪽 표를 한 행으로 줄일 때도 같다. 글을 비운 채 저장해 다시 열면 전처럼 안쪽 표로 읽는다. / Emptying a 1×1 cell that holds a table no longer sends the next write into that table: a
  cell keeps its address while the document is open.

## [0.0.33] — 2026-12-23

4패키지(`@auto-hwp/engine` · `editor-core` · `ai-protocol` · `react`) lockstep. 셀을 고쳐도 원본이 남고, 편집 직후의 화면이 저장해서 다시 연 화면과 같게 했다. **올리기 전에 파괴 변경을 먼저 읽는다**: 셀에 글을 써도 그림이 남고,
거절하는 명령이 생겼고, 표 옆에 넣은 블록의 순번이 달라진다. / Read the breaking changes first: cell writes keep pictures, some edits are now refused, and a block inserted next to a table may get another number.

### 파괴 변경 (Breaking)

- **셀의 글을 바꿔도 그 셀의 그림 · 체크 상자 · 필드 · 각주가 남는다 (#690).** 전에는 `SetTableCell` · `SetTableCellRuns` 가 글과 함께 지웠다. 견본 그림이 든 셀에 글을 쓰면 이제 그림이 글 곁에 남는다. 마이그레이션: 셀 글을 써서 그림을
  지우던 호스트는 그 그림의 문단을 `DeleteNestedBlock` 으로 지운다. *(EN — Breaking: writing a cell's text keeps the pictures, check boxes, fields and notes in that cell; it used to delete them. To drop a sample picture,
  delete its paragraph with `DeleteNestedBlock`.)*
- **표 셀의 글 편집이 이제 거절될 수 있다 (#690).** `SetTableCell` · `SetTableCellRuns` 의 새 글이 그림 · 체크 상자 · 수식 · 각주처럼
  눈에 보이는 요소의 **앞뒤 글을 한꺼번에** 바꾸면 `invalid target: SetTableCell: <요소 이름> …` 으로 거절하고 문서는 그대로 둔다(wasm 코드
  `invalid_target`). 셀 안 글상자 · 그림 캡션의 글을 셀 글로 고치는 것도 같다. 전에는 성공하면서 그 요소를 지웠다. 그 밖의 편집은 요소를
  남기고 성공한다. 마이그레이션: 요소 한쪽의 글만 바꾸는 명령으로 나누거나, 원자 묶음 안에서는 이 오류를 처리한다.
  *(EN — Breaking: a cell text edit is refused with `invalid target: …` when it replaces the text on both sides of a visible element at
  once, or changes the text of a text box / caption inside the cell. Before, it succeeded and dropped the element. Split the edit, or handle
  the error.)*
- **표와 그 표를 품은 문단 사이에 넣은 블록은 그 문단 뒤로 간다 (#696).** HWPX 의 본문 표는 자기를 품은 문단 바로 앞 블록이다. `InsertTableAt` ·
  `InsertImage` · `InsertParagraphAt` · `InsertChartAt` 에 그 사이 자리(표 순번 + 1)를 주면 저장본에서는 늘 그 문단 뒤에 놓였는데, 이제 편집
  직후의 문서도 같다. 마이그레이션: 넣은 블록의 순번을 `index` 로 짐작하지 말고 넣은 뒤의 문서에서 찾는다.
  *(EN — Breaking: a block inserted between a parsed table and the paragraph that holds it lands after that paragraph, where the saved file has
  always put it. Look the new block up instead of assuming `index`.)*
- **`Find` 결과에 표 셀에서 찾은 것이 함께 온다 (#692).** 셀에서 찾은 것은 `path`(셀 경로) · `para`(셀 글의 줄 순번)를 갖고 `node` 가 0이다. 본문에서
  찾은 것의 꼴은 그대로다. `Replace` 도 셀 글을 바꾼다. 마이그레이션: `node` 로 자리를 찾던 호스트는 `path` 가 있으면 셀 캐럿(`CaretRectCell`)으로
  찾는다(`FindController.locate` 는 이미 그렇게 한다). 본문만 바꾸려면 `Find` 결과에서 `path` 없는 것만 골라 문단 명령으로 바꾼다.
  Rust 크레이트: `find::Match` 에 `path` · `para`, `Outcome::Replaced` 에 `skipped`, `FindMatch` 에 `path` · `para`, `Op::ReplaceCellText` 가 늘었다.
  *(EN — Breaking: `Find` also returns matches in table cells — they carry `path` and `para`, and `node` is 0 — and `Replace` changes them.
  Hosts that locate a match by `node` use the cell caret when `path` is present. Body matches are unchanged.)*
- **글이나 표와 한 문단에 있는 그림은 `MoveImage` 가 거절한다 (#697).** 전에는 문단을 통째로 지우고 그림만 넣어서 곁의 글이 사라졌다. `invalid target: MoveImage: …` 로
  거절하고 문서는 그대로다. Rust: `ImageRef.source_xml` 필드와 `Op::MoveImage` 가 늘었다. *(EN — Breaking: `MoveImage` refuses a picture whose paragraph holds
  anything else — it used to delete that text. Rust: new `ImageRef.source_xml` and `Op::MoveImage`.)*
- **`TableMergeCells` 가 요소만 든 셀을 빈 셀로 보지 않는다 (#690).** 체크 상자 · 글자 겹침처럼 모델에 형이 없는 것만 든 셀을 삼키는 합치기는
  `non-empty cell outside top left` 로 거절한다. 전에는 요소가 함께 없어졌다. 마이그레이션: 그 셀이 왼쪽 위가 되게 합친다.
  *(EN — Breaking: merging no longer treats a cell holding only an unmodeled element as empty.)*
- **편집 정책의 `DeleteNestedBlock` 대상이 그 셀을 품은 본문 표가 됐다 (#695).** 전에는 셀 안의 블록 순번을 본문 블록 순번으로 알려서 다른 블록의 규칙이
  걸렸다. 이제 `{ kind: "block", block: <본문 표>, path: <셀> }` 이다. 마이그레이션: `block` 으로 고르던 정책은 본문 표 순번으로 본다.
  *(EN — Breaking: `intentTargets` reports `DeleteNestedBlock` at the top-level table that holds the cell, with `path`, instead of using the in-cell
  block number as a body block number.)*
- **AI 기본 허용 목록이 19개에서 23개가 됐다 (#701).** `DEFAULT_ALLOWED_INTENTS` 에 `SetPageNumber` · `RemovePageNumber` · `SetHeaderFooter` · `RemoveHeaderFooter` 가
  더해졌다. 막으려면 `allowedIntents` 로 목록을 직접 준다. Rust: `Section.page_number_edit` · `removed_decorations` 필드와 `Op` · `Intent` 변형이 늘었다.
  *(EN — Breaking: four more intents in the AI default preset; pass `allowedIntents` to pin a list. Rust: new `Section` fields and `Op`/`Intent` variants.)*
- **`CoreMessages.selection` 이 늘었다.** 고른 글을 지우지 못한 까닭의 문장이다. 마이그레이션: `EditorCore.setMessages` 에 전체 카탈로그를 직접 만들어 주는
  호스트만 `selection` 을 더한다(`coreMessagesKoKR.selection` 을 그대로 써도 된다). `HwpWorkspace` 의 `messages` 는 일부만 덮으므로 고칠 것이 없다.
  *(EN — Breaking, TypeScript: `CoreMessages` has a new required `selection` group. Only hosts passing a full catalog to `EditorCore.setMessages` add it.)*

Rust 크레이트를 직접 쓰는 코드에만 해당하는 것:

- **`Paragraph.not_a_line: bool` 필드가 늘었다 (#709).** 구조체 리터럴로 만드는 Rust 코드는 `false` 를 적는다. 셀의 줄을 세는 코드는 `Cell::lines()` 를 쓴다. *(EN — Breaking, Rust only: new field `Paragraph.not_a_line`; code that
  counts a cell's lines uses `Cell::lines()`.)*
- **`Cell.borders_recovered: bool` 필드가 늘었다 (#705).** 구조체 리터럴로 만드는 Rust 코드는 `false` 를 적는다. *(EN — Breaking, Rust only: new field `Cell.borders_recovered`.)*
- **`Paragraph.cell_source: Option<CellParaSource>` 필드가 늘었다 (#690).** 셀 문단이 원본 구역 XML 의 어디에서 왔고 글 말고 무엇을 품는지다.
  저장 · 편집용이라 조판 · 화면은 보지 않는다. 마이그레이션: `Paragraph` 를 구조체 리터럴로 만드는 Rust 코드는 `cell_source: None` 을 적거나
  `..Default::default()` 를 쓴다. Rust 크레이트 전용.
  *(EN — Breaking: new field `Paragraph.cell_source` (export provenance of a table-cell paragraph). Struct-literal constructors add
  `cell_source: None`. Rust only.)*
- **`Table.holder_char_shape: Option<usize>` 필드가 늘었다 (#696).** 구조체 리터럴로 만드는 Rust 코드는 `None` 을 적는다.
  *(EN — Breaking, Rust only: new field `Table.holder_char_shape`.)*
- **`Intent::InsertTableAt.path` · `InsertImage.path` · `InsertImage.index` · `SetParagraphShape.path` · `.para` 필드와 `Op::InsertTableInCell` ·
  `InsertImageInCell` · `SetCellParagraphShape` 가 늘었다 (#695 · #490).** JSON 은 그대로다. Rust 에서 리터럴로 만들거나 `Op` 를 빠짐없이 `match` 하는 코드만
  고친다. *(EN — Breaking, Rust only: new optional intent fields and three `Op` variants. The JSON wire is unchanged.)*

### 화면이 달라지는 것 (Rendering)

고치지 않은 문서를 열기만 해도 그림이 달라지는 변경이다. 둘 다 본문의 자리를 건드리지 않아 쪽 나눔은 그대로다.

- **머리말 · 꼬리말이 있는 HWPX 문서 (#701).** 제 글자 크기 · 글꼴 · 굵기 · 정렬로 그린다. 전에는 기본 모양으로 왼쪽에 그렸다. / HWPX documents with headers or
  footers: drawn with their own formatting instead of the default one at the left.
- **취소선이 걸린 글이 있는 문서 (#700).** 취소선을 그린다. / Documents with struck-out text: the line is now drawn.

### 추가 (Added)

- **고른 글 읽기 · 지우기, 그리고 ⌘X.** `WorkspaceHandle.readSelection()` 은 고른 글을 평문 · HTML · 서식 있는 조각(표는 행 · 열 · 병합)으로 준다.
  `deleteSelection()` 은 같은 것을 실행취소 한 번으로 지우고, 지우지 못하면 던지지 않고 까닭(`code` · `reason`)을 준다. 끌어 고른 글자가 표 · 문단
  선택 표시보다 먼저고, 커서만 있으면 고른 것이 없다. `selectAll()` 은 ⌘A 처럼 커서가 선 문단의 글을 고른다. 내장 ⌘X(Ctrl+X)는 클립보드에 쓴 뒤에만 지운다. React 없이는 `editor-core` 의 `readSelection` ·
  `deleteSelection` 을 쓴다. / Read and delete the selection from the handle (plain text, HTML, styled parts; a refusal is a value), plus ⌘X and `selectAll()`.
- **`PageNumbers` — 구역마다 쪽 번호의 꼴과, 화면에 보이는지를 묻는 읽기 명령 (#701).** 보이지 않으면 까닭(`reason`)을 준다. / A read-only command: each section's page
  number and whether our pages show it.
- **쪽 번호 · 머리말 · 꼬리말을 넣고 바꾸고 지우는 명령 (#701).** `SetPageNumber`(위치 · 모양 · 줄표 · 시작 번호) · `RemovePageNumber` · `SetHeaderFooter` ·
  `RemoveHeaderFooter`. 구역을 적지 않으면 문서 전체다. AI 스키마에도 있다. 메뉴는 더하지 않았다. / Commands to set, replace and remove page numbers, headers and
  footers.
- **표 셀 안에 표 · 그림을 넣는다 (#695).** `InsertTableAt` · `InsertImage` 의 `path` 가 셀을 가리키면 그 셀 안에 넣는다. 빈 `path` 는 본문으로 보지 않고 거절한다. 표는 셀 안쪽 폭에 맞고, 셀에 있던
  것은 원본 바이트로 남는다. `InsertImage.index` 로 맨 앞에도 넣는다. TS 도우미 `insertTable` · `insertImage` 는 마지막 인자로 `path` 를 받는다. 메뉴는 더하지 않았다.
  / Tables and pictures can be inserted inside a table cell (`path`); no new UI.
- **표 셀 안 문단의 줄 간격 · 정렬 · 나눔 (#490).** `SetParagraphShape` 가 `path` + `para` 를 받는다. / `SetParagraphShape` reaches a paragraph in a table cell.
- **찾기 · 바꾸기가 표 셀과 중첩 표까지 간다 (#692).** 병합 셀 · 1×1 틀 안의 표도 읽는 순서대로 찾고, 바꾼 글은 그 자리 글자 모양을 따르며 같은
  문단의 다른 런과 요소는 그대로다. 전체가 되돌리기 한 번이다. 찾은 글자 사이에 눈에 보이는 요소가 있거나 셀 안 글상자의 글이면 바꾸지 않고
  그 수를 `skipped`(`ReplaceResult.skipped`)로 알린다. 찾기 막대의 표시도 셀 안의 자리를 가리킨다. / Find and replace reach table cells and
  nested tables; matches that cannot be replaced are counted in `skipped`.

- **`SetTableCellRuns.unwrap_fields` — 셀 글을 쓰면서 링크 · 계산식을 벗긴다 (#690).** `["hyperlink", "formula"]` 중 적은 종류만 표시를 걷고 글은
  남긴다. 생략하면 지금처럼 모두 남긴다. Rust 크레이트: `Op::UnwrapCellFields` · `CellField` 가 늘고 `Intent::SetTableCellRuns` 에 필드가 늘었다.
  / Optional `unwrap_fields` on `SetTableCellRuns` removes link and/or formula markers around the text being written; omitted, every field stays.

### 고침 (Fixed)

- **표나 그림을 품은 셀에 친 글이 친 차례대로 들어간다 (#709).** 「가나다」 를 치면 「다」 「나」 「가」 가 세 줄로 들어가던 것이다. 새 글에 줄이 없는 표 · 그림의 문단을 빈 줄로 세어서, 쓴 글과 바로 읽은 글이 달랐다. 이제 셀 글을
  쓰면 읽은 글도 같고, 셀 상자의 `paragraph_blocks` · 캐럿 · 클릭 · 찾기도 같은 줄을 센다. 저장한 파일을 다시 열면 그 문단은 전처럼 빈 줄로 읽힌다. 표 · 그림과 한 문단에 있던 줄바꿈은 그 줄의 글이 없어지면 함께 없어진다. / Text typed into a cell that
  holds a table or a picture stays in order: a cell now reads back exactly the text that was written.
- **다음 쪽으로 밀린 문단에서 커서가 사라지지 않는다 (#703).** 글을 치거나 Enter 를 누르다 문단이 다음 쪽으로 넘어가면 커서가 없어져 그 뒤에 친 글이 들어가지 않았다. / The caret no longer
  disappears when the paragraph being typed moves to the next page.
- **화면에 보이는 서식이 저장본에도 있다 (#705).** 서식 명령마다 「편집 직후 화면 = 저장하고 다시 연 화면」 을 공개 HWPX 견본 전부에서 시험한다. 그러면서 고친 것:
  - 글자 모양에 밑줄 · 취소선 · 장평 같은 요소가 없는 문서에서 새로 준 굵게 · 기울임 · 밑줄 · 취소선이 저장되지 않았다(본문 · 셀 · 머리말).
  - `SetCharFmt` · `SetCellRangeFmt` 로 서식을 바꾸면 저장본의 자간 · 장평이 문서 첫 글자 모양의 것으로 바뀔 수 있었다.
  - 선이 없는 표를 기본 선으로 그려 보이는 문서에서 셀 하나를 칠하거나 고치면, 다시 열었을 때 나머지 셀의 선이 모두 사라졌다.
  - 표를 담은 문단의 줄 간격이나 글을 바꿔도 화면에서는 표 아래 간격이 그대로였다.
  / What a formatting command shows is what the saved file holds, checked for every command over the public samples.
- **묶음 개체 안의 그림은 크기 바꾸기를 거절한다 (#706).** 전에는 화면에서만 바뀌고 저장되지 않았다. `invalid target: SetImageSize: …` 이고 문서는 그대로다. / `SetImageSize` refuses a picture inside
  a grouped object instead of resizing it on screen only.
- **표 셀에 줄을 넣거나 지워도 정렬 · 들여쓰기 · 줄 간격이 제 줄에 남는다 (#704).** 전에는 줄의 순번으로 모양을 나눠 줘서 새로 친 줄이 다른 줄의 정렬을 받고 원래 줄은 제 정렬을 잃었다. 저장본에도
  남았다. 이제 글이 그대로인 줄은 제 모양을 지키고, 새 줄은 바로 앞 줄을 따른다. 그대로인 줄이 하나도 없으면(다른 글로 채우기) 전과 같다. 중첩 표를 품은 빈 줄이 고칠 때마다 하나씩 늘던 것도 고쳤다.
  / Editing a table cell keeps each line's paragraph shape on that line; replacing the whole text follows the old slot rule.
- **⌘C 가 끌어 고른 글만 복사한다.** 전에는 글자를 끌어 골라도 그 자리의 선택 표시(표 전체 · 셀 전체 · 문단 전체)를 복사했다. 서식이 있는 HTML 도 함께
  쓴다. 중첩 표를 고르고 복사하면 바깥 표의 글이 들어가던 것도 고쳤다(중첩 표를 통째로 복사하는 것은 아직 안 된다). / ⌘C copies the dragged text instead of the
  whole marked table, cell or paragraph, and puts HTML on the clipboard too.
- **HWPX 에서 읽은 그림의 크기 바꾸기 · 옮기기가 저장된다 (#697).** 전에는 화면만 바뀌고 파일에는 원래 그림이 남거나(크기) 새 그림으로 바뀌었다(옮기기). 자르기 · 효과 · 배치는
  원본 그대로다. / Resizing and moving a picture of the file is saved, keeping its crop, effects and placement.
- **`.hwp` 를 HWPX 로 바꿀 때 쪽 번호가 남는다 (#360).** 쪽 번호 위치 · 새 번호 · 쪽 번호 감추기를 쓴다. / Converting `.hwp` to HWPX keeps page numbers.
- **HWPX 머리말 · 꼬리말을 제 글자 크기 · 굵기 · 정렬로 그린다 (#701).** 전에는 문단 · 글자 모양을 풀지 않아 기본 모양으로 왼쪽에 그렸다. / HWPX headers and
  footers are drawn with their own formatting.
- **취소선이 화면과 PDF 에 그려진다 (#700).** 전에는 문서에만 들어가고 그려지지 않았다. HWPX 의 `<hh:strikeout shape="3D">` 는 한/글이 취소선이 없는 글자에 적는
  자리표시 값이라 취소선으로 읽지 않는다. / Strikeouts are drawn; Hangul's `3D` placeholder is no longer read as one.
- **커서를 두지 않고 글을 바로 끌어도 골라진다 (#699).** 커서가 없거나 다른 문단 · 다른 셀에 있어도, 고칠 수 있는 글 위에서 끌면 누른 자리부터 고른다. 누르기만 한
  동안은 커서가 그대로고, 여백에서 시작한 끌기는 지금처럼 상자 고르기다. `core.caret.beginDragAt` 은 이제 캐럿이 없어도 `true` 를 돌려줄 수 있고, 캐럿은 첫
  `dragTo` 에 옮긴다. / Dragging over text selects it right away, without placing the caret first.
- **셀 안에서 표 바로 아래 줄을 누르면 그 줄에 커서가 간다 (#698).** 표만 담은 빈 문단의 눌리는 띠가 바로 아래 줄을 덮어서 커서가 윗줄로 갔다. 이제 그 띠는 표가 선
  줄이다. 줄 간격이 100 % 아래라 두 줄이 겹치면 가운데가 가까운 줄을 고른다. 커서가 그려지는 자리는 그대로다. / Clicking the line right under a table inside
  a cell puts the caret in that line.
- **표 셀을 고친 직후의 행 높이 · 쪽 나눔이 저장 → 다시 연 화면과 같다 (#694).** 높이가 고정된 표에서 고친 셀의 행을 내용 높이까지 무조건 키우지 않고, 다시 열
  때처럼 글이 넘칠 때만 키운다. 표를 고쳤다고 다른 셀의 저장된 쪽 나눔 정보를 버리지 않는다. 셀 글을 지우거나 줄여도 안쪽 표는 담는 문단을
  지킨다. / After a cell edit, row heights and page splits match the reopened file.
- **새 표 · 그림 · 행을 넣은 직후의 화면이 저장 → 다시 연 화면과 같다 (#696).** 전에는 행 높이 · 셀 여백 · 테두리 · 그림 문단의 모양을 비워 두고
  그렸다가 저장할 때 기본값을 채워서, 다시 열면 쪽 나눔이 달라지기도 했다. 이제 넣는 순간 정한다. 저장한 새 그림의 문단은 구역 마지막 문단의
  모양 대신 새 표의 호스트 문단과 같은 모양을 쓴다. `TableInsertRows` 의 새 행은 위 행의 테두리 · 채움 · 글자 모양을 화면에서도 따른다. / Right after
  inserting a table, picture or rows the document is drawn as the saved file reopens; row heights, margins, lines and shapes are decided at the insert.
- **표 셀을 고쳐도 그 셀의 그림 · 필드(링크 · 누름틀 · 계산식 · 메모) · 각주 · 책갈피 · 쪽 번호 제어 · 수식 · 도형 · 덧말 · 글자 겹침 · 양식 개체가
  저장본에 원본 바이트 그대로 남는다 (#690).** 글 편집뿐 아니라 셀 서식 · 음영 · 이웃 셀 편집에서도 같다. 고친 셀 문단은 원래 여는 태그(스타일 · id)도
  지킨다. / Editing a table cell keeps every non-text element of the cell byte for byte in the saved file.
- **열 너비 · 행 높이 편집이 표를 새로 쓰지 않는다 (#690 · #343).** 셀 크기 속성만 바꿔서, 셀 안의 요소 · 표의 배치 · 테두리 · 안쪽 표의 글자 모양이
  그대로다. 다시 연 문서의 화면도 고친 화면과 같다. / Column-width and row-height edits patch only the size attributes instead of
  re-emitting the table.
- **고친 문단 · 셀의 줄 나눔 · 탭 · 고정폭/묶음 빈칸을 요소로 저장한다 (#691).** 전에는 `<hp:t>` 안의 줄바꿈 · 탭 글자로 적었다. 고치지 않은 자리의 탭은
  너비 · 채움까지 원본 그대로이고, `.hwp` 를 HWPX 로 바꿀 때와 새로 넣는 글도 요소로 쓴다. 원본이 글자로 적은 전각 빈칸(U+3000)은 글자로 둔다.
  (`.hwp` 를 바꾼 HWPX 를 다시 열면 고정폭 빈칸이 이제 U+2007 이 아니라 HWPX 읽개의 U+3000 으로 읽힌다 — 폭 · 줄 나눔은 같다.)
  셀을 읽은 그대로(또는 몇 줄만 고쳐) 되돌려 써도 줄 나눔이 문단을 둘로 나누지 않는다. / Edited text is saved with `<hp:lineBreak/>` · `<hp:tab …/>` ·
  `<hp:fwSpace/>` · `<hp:nbSpace/>` elements instead of raw characters; untouched tabs keep their width and leader, and a forced line break in a
  cell no longer splits its paragraph.

---

## [0.0.32] — 2026-12-21

4패키지(`@auto-hwp/engine` · `editor-core` · `ai-protocol` · `react`) lockstep. 고침 둘(#479 · #683). JS 표면과 그리기 IR 스키마(3)는 그대로다.
파괴 변경은 Rust 크레이트를 구조체 리터럴로 쓰는 코드에만 있다(필드 둘).

### 파괴 변경 (Breaking)

- **`Cell.content_edited: bool` (#479) · `Table.para_anchor_vert_offset: Option<HwpUnit>` (#683) 필드가 늘었다.** 앞의 것은 편집 상태
  표시, 뒤의 것은 그리기 전용(직렬화 안 함)이라 저장 파일 · JS 표면은 그대로다. 마이그레이션: `Cell` · `Table` 을 구조체 리터럴로
  만드는 Rust 코드는 `content_edited: false` · `para_anchor_vert_offset: None` 을 적거나 `..Default::default()` 를 쓴다. Rust 크레이트 전용.
  *(EN — Breaking: new fields `Cell.content_edited` (edit state) and `Table.para_anchor_vert_offset` (render-only, never serialized);
  struct-literal constructors add `content_edited: false` / `para_anchor_vert_offset: None` or use `..Default::default()`. Rust only.)*

### 추가 (Added)

- Rust: `hwp_typeset::section_flow_order` · `cell_flow_order`(구역 · 칸 블록을 조판이 놓는 순서) · `Cell::any_dirty` · `own_dirty` ·
  `content_dirty`(칸 편집 상태 판정)를 공개했다. / Rust: public layout-order helpers and cell edit-state predicates.

### 고침 (Fixed)

- **칸 안에 든 표(중첩 표)의 편집 · 지우기가 HWPX 저장에 남는다 (#479).** 중첩 표의 칸을 고친 뒤 같은 바깥 표의 다른 칸을 고치면
  `toHwpx()` 로 저장한 파일에서 중첩 표 편집이 사라졌고, `DeleteNestedBlock` 으로 지운 중첩 표는 다시 열면 되살아났다. 이제 바뀐
  중첩 표만 제자리에서 다시 쓰고(고치지 않은 칸 · 이웃 중첩 표 · 그 표를 품은 칸의 채움은 원본 바이트 그대로), 지운 중첩 블록은 저장 뒤에도
  지워진 채로 남는다. 그 표를 품은 칸의 테두리 · 채움 참조(`borderFillIDRef`)는 바뀌지 않는다. 알려진 한계: 같은 칸의 문단과 중첩 표의
  칸을 함께 고치면 중첩 표를 통째로 다시 쓴다(내용은 남고 원본 바이트 보존은 안 된다).
  *(EN — Fixed: edits to cells of a nested table and nested-block deletions now survive `toHwpx()`. Only the changed nested table is
  rewritten in place; untouched cells, sibling nested tables and the host cell's fill stay byte-identical.)*

- **문단 기준 세로 위치가 있는 HWPX 표를 한컴처럼 호스트 문단의 다른 내용 뒤에 놓는다 (#683).** 위아래 배치(`textWrap="TOP_AND_BOTTOM"`) ·
  `vertRelTo="PARA"` · 양수 `vertOffset` 인 표는 XML 에서 같은 문단의 다른 내용보다 앞에 적혀 있어도 한컴이 세로 위치대로 그 아래에
  놓는다. 지금까지는 XML 순서대로 놓아, 본문에서는 여러 쪽짜리 표가 같은 문단의 글자처럼 취급한 머리 표보다 먼저 와 머리 표를 표 끝까지
  밀어냈고, 칸 안에서는 표가 칸 제목 글 위에 그려지고 캐럿 · 클릭도 그 순서를 따랐다. 이제 본문은 같은 호스트 문단에 글자처럼 취급한 표가
  함께 있을 때, 칸 안은 세로 위치가 문단의 줄 높이 이상일 때 앞 내용을 먼저 놓고 표를 `문단 위 + vertOffset` 과 앞 내용 끝 가운데 더
  아래에서 시작한다. 쪽 나눔 · 다단 · 칸 높이 · 캐럿과 클릭 · `exportHtml` 이 같은 순서를 쓰고, 저장 순서와 블록 주소는 그대로다.
  본문에서 글만 든 호스트 문단은 예전 순서를 지킨다 — 한 쪽보다 짧은 행을 쪽 끝에서 나누는 조판이 아직 없어 바꾸면 쪽 수가 늘기 때문이며,
  그 작업과 함께 맞춘다. 조판 오라클 82문서 후퇴 0.
  *(EN — Fixed: HWPX tables anchored to their paragraph with a positive vertical offset now lay out after the host paragraph's inline table
  (body) or text (inside cells), as Hancom does. Pagination, columns, cell height, caret/hit-testing and `exportHtml` share the order;
  saved order and block addresses are unchanged. Text-only host paragraphs in the body keep the old order for now. No regression on the
  82-document typeset oracle.)*

---

## [0.0.31] — 2026-12-19

4패키지(`@auto-hwp/engine` · `editor-core` · `ai-protocol` · `react`) lockstep. **파괴 변경으로 기록할 것 없음** — 더하기 하나(#675).

### 추가

- **@auto-hwp/react (#675)** — `WorkspaceHandle`에 `insertText`·`pasteText`·`splitParagraph`를 추가했다.
  본문과 표 셀에서 캐럿 입력과 선택 대체를 지원한다. 본문 문단은 `splitParagraph()`로 나누고 셀 안에서는
  `insertText("\n")`으로 줄을 바꾼다. 한 줄만 허용하는 셀은 호스트가 줄바꿈을 공백으로 바꾼 뒤 붙여넣는다.
  *(EN — WorkspaceHandle now supports typing, plain-text paste and body paragraph splitting through the existing caret commands.)*

---

## [0.0.30] — 2026-12-19

4패키지(`@auto-hwp/engine` · `editor-core` · `ai-protocol` · `react`) lockstep. **파괴 변경으로 기록할 것 없음** — 더하기 둘(#661 · #662)과
고침 하나(#667). 그리기 IR 스키마(3)는 그대로다. 편집 명령은 기본 허용 19종과 `precondition` 생략 시 동작이 그대로이고,
`@auto-hwp/ai-protocol` 의 응답 검증기가 Rust 생성본으로 바뀌어 잘못된 필드를 `onDrop` 으로 알린다.

### 추가

- **Intent v0 (#662)** — 편집마다 `precondition`으로 revision·대상 ID·현재 값을 검사할 수 있다.
  호스트는 `InspectIntent`로 조건을 읽는다. `TableMergeCells`와 `TableSplitCell`을 추가했다.
  `@auto-hwp/ai-protocol`은 Rust에서 생성한 명령 설명과 응답 검증기를 쓰고 잘못된 필드를 `onDrop`으로 알린다.
  기본 19종은 유지한다. 행·열, 표·문단 서식, 병합·나누기 9종을 더 쓰려면
  [구조 편집 정책](docs/INTENT-SCHEMA.md#7-ai-정책과-생성물-검사) `STRUCTURAL_ALLOWED_INTENTS`를 선택한다.
  호스트가 `allowedIntents`에 직접 이름을 지정하면 두 프리셋 밖의 9종을 포함한 편집 37종에서 선택할 수 있다.
  *(EN — Optional edit preconditions, typed cell merge/split and Rust-generated AI signatures and validation. The presets allow 19 or 28 edits. Hosts can select from all 37 edits.)*

- #661 읽기 전용 `HwpDoc.formIR()`로 병합·중첩 표와 칸별 서식을 JSON 또는 HTML로 읽을 수 있다. / Read merged and nested tables with cell styles as HwpFormIR v1 JSON or derived HTML.

### 고침 (Fixed)

- **큰 음수 자간 + 장평 축소 런의 글자 간격을 한컴대로 (#667).** 장평 100% 미만과 큰 음수 자간(예: 15pt · 80% · −31%)이 함께인 런은
  자간을 글자 크기가 아니라 장평을 적용한 글자 폭 기준으로 줄여 글리프가 겹치지 않는다(한컴 PDF 표본 다섯과 일치). 비례 폭 글자는
  그 글자의 스크립트 슬롯 장평 × (1 + 자간) ≤ 0.75 일 때만이고, ㎡(U+33A1)는 전각으로 본다. 오른쪽 정렬 문단은 끝 공백 · 마지막 음수
  간격을 정렬 폭에서 빼고, 본문 캐럿 · 히트는 정렬을 타지 않는 실제 전진 폭을 쓴다. 조판 오라클 82문서 단위 후퇴 0.
  *(EN — Fixed: runs with condensed width and large negative letter spacing now tighten by the scaled glyph width, matching Hancom and
  removing glyph overlap; right-aligned body carets and hit-testing use the true advance. No document-level regression on the 82-document oracle.)*

---

## [0.0.29] — 2026-12-19

4패키지(`@auto-hwp/engine` · `editor-core` · `ai-protocol` · `react`) lockstep. **파괴 변경 없음** — JS · Rust 표면과 그리기 IR 스키마(3)가
그대로다. 고침 하나(#659): HWPX 표가 쪽 끝에서 한컴보다 한 행씩 밀려 쪽 수가 늘던 것.

### 고침 (Fixed)

- **HWPX 표의 쪽 끝 빈 예약과 단독 꼬리 행을 한컴대로 처리한다 (#659).** 깨끗한(편집 안 된) HWPX 표의 쪽 끝 마지막 행은 저장 줄(`linesegarray`)
  근거로 아래쪽 빈 예약 높이만큼 줄여 그 쪽에 남기고, 꼬리 행 하나만 다음 쪽으로 넘어가는 표는 한컴처럼 통째로 다음 쪽에서 시작한다.
  줄이는 것은 본문 높이 3% 이내 · 잘리는 자리에 글 · 개체 잉크가 없을 때뿐이며, 근거가 모자라거나(저장 줄 없음 · 개체 · 중첩 표 · 배경 그림 ·
  원본 쪽 분할 · 편집된 표 · 캡션) 자동 높이 행이 원래 높이의 절반 아래로 줄어야 하면 원래 높이를 쓴다. 쪽 끝에 걸리지 않는 표의
  조판은 바뀌지 않는다(조판 오라클 82문서 변화 0).
  *(EN — Fixed: at a page end, a clean HWPX table's last row now drops its blank bottom reserve using stored line evidence, and a table
  whose lone tail row would spill to the next page moves there whole, as Hancom does. Trimming is limited to 3% of the body height with no
  ink in the clipped area and fails closed otherwise; the typesetting oracle shows no change on its 82 documents.)*

---

## [0.0.28] — 2026-12-18

4패키지(`@auto-hwp/engine` · `editor-core` · `ai-protocol` · `react`) lockstep. **파괴 변경 없음** — JS · Rust 표면과 그리기 IR 스키마(3)가
그대로다. 고침 하나(#655): 장평이 100% 보다 좁은 글자가 자체 렌더(SVG · PDF)에서 서로 겹쳐 그려지지 않는다.

### 고침 (Fixed)

- **장평(`hh:ratio`)을 그리는 글리프 윤곽에도 적용한다 (#655).** 장평은 줄바꿈 폭과 글자 간격에는 이미 들어갔지만
  `PlacedGlyph.scale_x` 에는 빠져 있어, 좁은 간격 위에 100% 폭 윤곽이 놓였다(좁은 표 머리글 + 음수 자간에서 두드러짐). 이제
  `scale_x = 대체 글꼴 보정 × 장평 × 저장 줄 fit` 이고 음수 자간은 그대로 다음 글자 간격에만 들어간다. 전각 괄호 잉크 보정도 줄어든 잉크
  경계로 계산한다. 장평 100% 문서의 그림은 바뀌지 않는다(SVG 바이트 동일). HWPX · HWP 저장 결과는 원래대로 장평 값을 보존한다.
  그리기 명령의 글자 가로 배율을 직접 쓰는 호스트는 장평을 따로 곱하지 않아야 한다(이제 배율에 들어 있다).
  *(EN — Fixed: character width ratio is now applied to the drawn glyph outline via `PlacedGlyph.scale_x`, not only to advances and
  line breaking; documents at 100% ratio render byte-identically. Hosts reading the glyph scale from draw commands must not apply the
  ratio again.)*

---

## [0.0.27] — 2026-12-16

4패키지(`@auto-hwp/engine` · `editor-core` · `ai-protocol` · `react`) lockstep. **JS 표면의 파괴 변경은 없다** — 아래 파괴 변경은 Rust 크레이트 전용(그리기 · 조판 전용 필드)이고 그리기 IR 스키마(3)는 그대로다. 새로 `@auto-hwp/engine/lean`(HWPX 전용 가벼운 엔진)이 생겼고, 표 머리 · 나란한 표 · 호스트 줄 간격 조판과 `.hwp` → HWPX 변환의 표 호스트 문단 모양이 한컴에 가까워졌다.

### 파괴 변경 (Breaking)

- **`Paragraph.stored_lines: Vec<StoredLine>` · `LineSeg.from_stored: bool` · `Table.lines_reflowed: bool` 필드가 늘었다 (#645).** 셋 다
  그리기 · 조판 전용이라 저장 파일 · JS 표면은 그대로다. 마이그레이션: `Paragraph` · `LineSeg` · `Table` 을 구조체 리터럴로 만드는 Rust
  코드는 `stored_lines: Vec::new()` · `from_stored: false` · `lines_reflowed: false` 를 적거나 `..Default::default()` 를 쓴다. Rust 크레이트 전용.
  *(EN — Breaking: new render-only fields `Paragraph.stored_lines`, `LineSeg.from_stored` and `Table.lines_reflowed`; struct-literal
  constructors add `stored_lines: Vec::new()` / `from_stored: false` / `lines_reflowed: false` or use `..Default::default()`. Rust only.)*

- **`Table.shares_host_line` · `in_host_line` · `host_line_stored: bool` · `host_line_lead: String` 필드가 늘었다 (#647).** 그리기
  전용(직렬화 · JSX 동등성 밖). `Table` 을 구조체 리터럴로 만드는 Rust 코드는 앞 셋을 `false`, 마지막을 `String::new()` 로 적거나
  `..Default::default()` 를 쓴다. Rust 크레이트 전용.
  *(EN — Breaking: new render-only fields `Table.shares_host_line`, `in_host_line`, `host_line_stored`, `host_line_lead`; struct-literal
  constructors add them as `false` / `String::new()` or use `..Default::default()`. Rust only.)*

### 추가 (Added)

- **`@auto-hwp/engine/lean` — HWPX 전용 가벼운 엔진.** HWP5(이진 .hwp) 읽기를 뺀 같은 엔진으로 wasm 이 8.9MB → 3.8MB(기본의 44%, brotli 약 1.1MB)다. HWPX 만 여는 곳(브라우저 편집 · 채우기)은 `import … from "@auto-hwp/engine/lean"` 한 줄로 바꾸면 되고 API · 쪽 그림 · 편집 결과는 같다(발행 전 `scripts/verify-lean.mjs` 가 같은 문서의 모든 쪽 SVG 를 바이트로 대조한다). 이진 .hwp 를 열면 실패한다 — 그런 곳은 기본 엔진을 쓴다. 기본 엔진은 그대로다. (Added `@auto-hwp/engine/lean`: HWPX-only build, 44% of the wasm size, identical output.)

### 바뀜 (Changed)

- **편집하지 않은 HWPX 칸 문단은 한컴이 저장한 줄이 더 적으면 그 줄에서 끊는다 (#645).** 이 엔진의 글자 폭이 한컴보다 넓어
  한컴이 한 줄로 저장한 칸 글(예: 좁은 칸의 8글자 이름)을 두 줄로 나누면, 고정 높이(`noAdjust="1"`) 행이 #613 바닥값 규칙에 따라
  자라 표 · 쪽이 한컴보다 길어졌다. 이제 HWPX 파서가 칸 안 **글만 든** 문단의 저장 줄(`<hp:lineseg>` `textpos` · `horzpos` · `horzsize`)을
  싣고, 조판(`layout_paragraph` — 예약 · 그리기 · 캐럿 · 가려짐 판정이 모두 이 함수를 지난다)이 우리 줄바꿈이 **더 많은 줄**을 낼 때만
  저장 줄에서 끊는다. 조건: 문단을 고치지 않음 · 저장 줄 폭이 우리 줄 폭과 20 % 안 · 탭 · 개체 · 강제 줄바꿈 없음 · 시작이 0 에서
  오름. 우리 폭으로 칸보다 넓은 저장 줄은 칸 폭에 맞게 가로로 눌러 그린다(최소 0.75 배 — 그보다 더 눌러야 하면 믿지 않는다).
  편집 뒤 저장 줄을 버리는 규칙은 한 곳(`hwp_model::document::drop_stale_stored_lines`)이고, HWPX 쓰개가 어느 칸의
  `<hp:linesegarray>` 를 남길지도 같은 규칙으로 정한다 — 저장하고 다시 연 문서가 저장 전과 같게 놓인다. 표의 칸 폭이 바뀔 수
  있으면(열 너비 · 열 넣기 · 열 지우기 · 쪽 너비/여백) 그 표의 저장 줄을 모두 버리고 저장 때 그 표의 `<hp:linesegarray>` 를 뺀다
  (`Table::lines_reflowed` · `widths_reflowed`). 칸 안 표의 칸 폭이 바뀌어도 쓰개처럼 그 본문 표 전체의 저장 줄을 버린다. 칸 내용을 고치면 그 칸의 문단과 편집이 든 안쪽 표만, 쓰개가 표를 통째로 다시 쓰는
  편집(행 높이 · 칸 밖 글자 모양 등)이면 그 표 전체를 버린다. 음영만 바꾼 칸 · 다른 칸 · 손대지 않은 안쪽 표는 그대로다.
  첫 줄 양수 들여쓰기가 있으면 누를 몫은 그 줄의 좁아진 칸으로 잰다. 우리 줄바꿈이 더 적은 쪽은 그대로다. 조판 오라클(`layout-check` 칸 줄 수)은 계속 이 엔진의 줄바꿈만
  잰다(`layout_paragraph_live` · `layout_cell_paragraph_live`). 실측(저장소 · 비공개 HWPX 87건 + 한컴 PDF 18쌍, 대조한 칸 문단 16,757개):
  우리 줄이 더 많은 86개 가운데 80개가 저장 줄을 쓴다(나머지 6개는 탭 · 인라인 제어 글자가 든 문단). 한컴 PDF 에서 읽히는 저장 한 줄
  문단은 PDF 에서도 한 줄이고, 저장 두 줄 문단 셋은 PDF 의 둘째 줄이 저장 `textpos` 에서 시작한다. 우리 줄이 더 적은 195개(176개가
  hwpxlib 오류 표본)는 그대로다.
  *(EN — Changed: an unedited plain-text HWPX table-cell paragraph now breaks at Hangul's stored lines when this engine's greedy break
  would make more lines at the same wrap width (stored width within 20 %, no tab/object/forced break), so a fixed-height row keeps
  Hangul's height instead of growing (#613 floor). A stored line wider than its box is drawn squeezed to it (at least 0.75×). Edits drop stored lines by one rule
  (`drop_stale_stored_lines`) that the HWPX writer also follows for `<hp:linesegarray>`, so a saved and reopened document lays out the
  same; width changes (column widths, column insert/delete, page width/margins) drop a whole table's. The cell-lineseg oracle keeps measuring the live breaker
  (`layout_paragraph_live` / `layout_cell_paragraph_live`).)*
- **한컴이 저장한 본문 표 호스트 줄의 간격을 표 뒤에 남긴다 — 표가 많은 HWPX 문서의 줄 위치 · 쪽 나눔이 달라진다 (#643).**
  한컴은 본문 표를 그 표만 품은 호스트 문단의 줄 하나에 싣고, 다음 블록을 `그 줄 위치 + 줄 높이(표 + 바깥 위 · 아래 여백) + 줄 간격`에
  놓는다(저장 줄 `<hp:lineseg spacing>`, 다음 블록이 다른 표여도). HWPX 파서는 이 간격을 버려 표마다(16pt · 160% 면 9.6pt) 줄이 한컴보다
  위로 쌓였다. 이제 표를 제 줄에 싣는(`treatAsChar="1"`) 빈 호스트 문단의 저장 줄 간격을 `Table::source_anchor_spacing_after` 로
  싣는다 — .hwp 가 저장 줄 증거로 싣는 같은 칸이라 조판 세 걸음이 이미 표 뒤에 더한다. 위아래 배치 표 · 저장 줄이 없는 파일(변환 · 합성) ·
  칸 안 호스트(#613 칸 규칙)는 그대로다. 한컴 PDF 28쌍(`--skip-visual`, 0.0.25 → 이 변경만 → #645 와 함께): 줄 세로 오차
  중앙값 11.2 → 5.4 → 4.8pt · 2pt 안 15.6 → 27.8 → 30.2% · 쪽 나눔까지 일치 6 → 8 → 8 · 쪽 수 일치 13 → 12 → 13 · 같은 쪽에서 짝지은 줄
  4,915 → 4,534 → 4,902. 이 변경만으로는 한컴 PDF 쌍 중 같은 양식의 원본 · 채운 견본 두 문서가 한 쪽씩 늘어(16 → 17 · 20 → 21, 한컴 15 · 20) 멀어졌는데, 칸 줄바꿈이 한컴보다 많아 자란
  행을 빠진 간격이 가리고 있었기 때문이다 — #645 가 그 행을 한컴 높이로 되돌린다.
  *(EN — Changed: the HWPX parser now keeps Hangul's stored line spacing of an empty top-level host paragraph whose table sits in its line
  (`treatAsChar="1"`) as `Table::source_anchor_spacing_after`, the same field the .hwp lift fills from stored-line evidence, so the
  typesetter leaves that gap after the table as Hangul does. Wrap-around tables, files without stored lines and cell hosts are unchanged.)*

### 고침 (Fixed)

- **편집으로 넣은 표(`InsertTableAt` · `SetTableProps` 글자처럼 취급 켜기)의 표 아래 간격이 저장 → 다시 열기 뒤와 같다 (#647).** 다시 열면 파서가 글자처럼 취급 표를 호스트 줄에 실린 표(저장 줄 없음)로 읽어 호스트 문단 모양으로 줄 간격을 셈하는데, 메모리의 새 표는 그 표지가 없어 0 이라 쪽 높이가 갈렸다. 메모리 표에도 같은 표지를 달고, 뒤따르는 호스트 앵커가 없어도 표 자신의 문단 모양으로 같은 값을 낸다. 알려진 한계: 한컴이 저장한 떠 있는 표를 글자처럼 취급으로 켜는 편집은, 그 호스트 문단에 이미 있는 저장 줄을 쓰개가 지우지 않아 다시 열면 저장 간격이 되살아날 수 있다(후속). *(EN — Fixed: the gap below an inline table inserted by an edit op now matches the reopened file.)*

- **`<hp:lineBreak/>` 로 나뉜 두 표는 한 줄에 나란히 놓지 않는다 (#647).** 표 사이 글에 강제 줄바꿈이 있으면 뒤 표는 다음 줄이다. *(EN — Fixed: tables separated by a forced line break are no longer laid side by side.)*

- **`.hwp` → HWPX 변환에서 표를 감싸는 문단이 원래 문단 모양을 지킨다.** 표만 품은 문단을 변환하면 표마다 감싸는 문단의 모양(정렬 · 줄 간격 · 문단 간격 · 여백)이 바탕 모양(0번)으로 바뀌었다. 이제 원래 문단의 모양이 그대로 간다(본문 · 칸 안 · 머리말 · 캡션). 표 넣기 편집으로 만든 표는 제 모양을 지킨다. *(EN — Fixed: converting `.hwp` to HWPX no longer resets the paragraph shape (alignment, line/paragraph spacing, margins) of paragraphs that host tables to the default shape.)*

- **`hp:switch` 없이 적은 문단 여백 · 고정 줄 간격을 2배 단위로 읽는다 (#647).** 한컴은 `hp:case`(2016 HwpUnitChar)에 실값 V 를,
  레거시 `hp:default` 에 HWP5 이진과 같은 2V 를 적는다. `hp:switch` 없이 `<hh:margin>` 만 둔 파일(한컴이 아닌 도구가 만든 HWPX)도
  2V 인데 실값으로 읽어 문단 간격 · 들여쓰기 · 좌우 여백 · 고정 줄 간격이 두 배였다(비공개 보도자료 한 건: `next="600"` 문단 다음
  문단이 한컴 저장 줄로 300 아래). 상류 rhwp 와 같은 규칙. 실값으로 읽는 것은 `HwpUnitChar` 이름공간을 요구하는 `hp:case` 안뿐이다.
  비율(PERCENT)은 그대로. 새 문단 모양을 만들 때 바탕이 `hp:switch` 없는 고정 줄 간격이면 그것도 반으로 읽는다(아니면 2배로 적혔다).
  *(EN — Fixed: paragraph margins and non-percent line spacing written outside `hp:switch` (legacy 2× unit, as in `hp:default`)
  are halved, matching Hangul and upstream rhwp.)*
- **본문 표 호스트 줄의 음수 저장 간격도 적용한다 (#647).** 비율 100 % 아래 호스트 줄(예: 60 %)의 간격은 음수(글자 크기 × (비율 − 1))
  라 한컴은 다음 블록을 표 아래 여백 안에서 시작한다. #643 은 양수만 실었다. .hwp 경로가 싣던 음수 간격도 이제 적용된다
  (`table_after_advance` — 조판 세 걸음 한 함수). 간격이 커도 커서는 쪽 맨 위(0) 아래로 돌아가지 않는다(다음 블록이 쪽 맨 위로 읽혀
  위 여백 · 쪽 넘김 판정이 꺼지지 않게). 캡션이 있는 표 뒤의 음수 간격은 0 으로 둔다(캡션 위로 끌어올릴 한컴 근거가 없다). 1×1 틀로
  감싼 표는 예전처럼 벗긴 안쪽 표의 아래 여백 · 저장 간격을 쓴다.
  *(EN — Fixed: a negative stored host-line spacing after a body table is applied too; the cursor never rewinds to the page top, a
  captioned table keeps it at 0, and a 1×1 frame uses its inner table's margin and spacing.)*
- **칸의 마지막 문단 아래 간격은 칸 높이에 넣지 않는다 (#647).** 한컴 양식 · 공공 문서에서 마지막 문단에 아래 간격이 있고 높이가
  내용으로 정해지는 13칸이 모두 「마지막 줄 아래 + 칸 위아래 여백」 과 같았다. 더하면 그 행이 간격만큼 자랐다.
  *(EN — Fixed: a cell's last paragraph's space-after no longer adds to the row height.)*
- **한 문단에 든 글자처럼 취급 표들을 그 줄에 나란히 놓는다 (#647).** 한컴은 그 표들을 줄 하나에 가로로 늘어놓고(합친 폭이 본문 폭
  안일 때) 줄 높이를 가장 큰 「표 + 바깥 위 · 아래 여백」 으로 둔다. 우리는 세로로 쌓아 쪽이 길어졌다. HWPX 파서가 둘째 표부터
  `Table::shares_host_line` 을 적고, 조판 세 걸음이 한 상태(`LineTables`)로 같이 민다. 묶인 표는 제 폭으로 조판한다. 캡션 · 틀 ·
  떠 있는 표 · 폭 초과 · 다단 흐름은 예전처럼 쌓는다. 표 사이 글(대개 빈칸)은 한컴처럼 그 폭만큼 띄운다 — 파서가 뒤 표에
  `Table::host_line_lead` 로 싣고, 폭은 호스트 문단 글자 모양으로 줄 나누기와 같은 어림을 쓴다. 묶을지는 표 상자만으로 정하고(글 폭
  어림 차이로 줄이 풀리지 않게) 글이 남는 폭을 넘으면 줄 끝에 맞춘다 — 쪽 나눔은 바뀌지 않는다(코퍼스 116건 `layout-check` 같음).
  둘째 표가 줄 위에 안 들어가 줄이 풀리면 그 표는 줄 왼쪽에 쌓이고(앞 표 다음 자리에 그려 오른쪽 여백을 넘던 것), 줄 첫 표가 통째로
  다음 쪽으로 넘어가면 뒤 표도 그 쪽 맨 위에서 나란히 놓인다. 앞 표가 묶이지 못한(캡션 · 틀) 줄은 묶지 않고, 호스트는 글 · 개체 없이
  표만 품은 문단만 본다.
  *(EN — Fixed: inline tables hosted by one paragraph are laid side by side on its line when they fit the body width, with the text
  between them (usually spaces) as a horizontal gap.)*
- **저장 줄 없는 표 호스트 줄의 간격을 문단 모양으로 셈한다 (#647).** 한컴은 호스트 줄 다음 블록을 `vertpos + vertsize + spacing` 에
  두고 spacing 은 `글자 크기 × (비율 − 1)` 이다. 호스트 문단에 저장 줄이 없으면(한컴이 아닌 도구가 남기지 않은 구역 정의 문단 · 변환된
  양식의 일부 문단) 0 이었다. HWPX 파서가 `Table::in_host_line` · `Table::host_line_stored` 를 적고, 조판이 저장 간격이 없을 때 문단
  모양으로 셈한다(`host_line_spacing`). 글자 크기는 호스트 런 가운데 가장 큰 것이다. 문서에 저장된 호스트 줄이 하나라도 있을 때만 —
  통째로 저장 줄이 없는 변환 · 합성 파일은 한컴 PDF 근거가 없어 그대로다. 글자처럼 취급을 끄는 편집(`SetTableProps`)은 이 표지와 바로 뒤
  표의 줄 함께 쓰기도 지워 다시 연 파일과 같게 둔다.
  *(EN — Fixed: an inline table's host line without a stored line now takes Hangul's spacing `size × (ratio − 1)` from the host
  paragraph shape, in documents that store host lines elsewhere.)*
- #647 다섯 고침의 실측(저장소 · 비공개 · 앱 양식 HWPX 중복 뺀 116건 · 한컴 PDF 28쌍 · 조판 오라클 82건): 앞의 넷은 28쌍 · 오라클에 닿지
  않는다. 마지막(저장 줄 없는 호스트 줄)은 116건 중 5건을 바꾸고, 28쌍 쪽 수 일치 13 → 16 · 쪽 나눔까지 일치 8 → 9 · 짝지은 줄
  4,902 → 5,010 · 줄 세로 오차 중앙값 4.8 → 2.6pt · 2pt 안 30.2 → 39.1%. 비공개 보도자료 한 건 5 → 4쪽(한컴 4) · 앱 양식 원본 20건 중 셋이
  한컴 쪽 수로(7 → 6 · 11 → 12 · 8 → 9). 「쪽 맨 위 호스트 줄 표의 위 여백」 도 쟀으나 28쌍 쪽 수 일치 13 → 11 로 나빠져 넣지 않았다.
- 조판 오라클 기준선(82건)을 다시 찍었다: 나빠진 문서 0건, 바뀐 8건(공공 문서)이 모두 개선(쪽 수 일치 59 → 61 · 쪽 격차 9 → 7). 단 이 갱신에는 #647 의 효과만 있는 것이 아니다 — 앞서 부분 갱신(`50c4baa`)에서 빠졌던 공공 문서가 이번 환경에서 한꺼번에 다시 재어진 몫(`.hwp` 문서의 본문 줄 정확 상승 등)이 섞여 있다. 그 몫은 #647 로 돌리지 않는다.

---

## [0.0.26] — 2026-12-16

4패키지(`@auto-hwp/engine` · `editor-core` · `ai-protocol` · `react`) lockstep. **파괴 변경 없음** — JS · Rust 표면과 그리기 IR 스키마(3)가
그대로다. 고침 하나(#642): 문단 모양 명세로 넣은 문단의 한글 · 라틴 줄 나눔 단위를 원본 양식에서 물려받아, 그런 문단을 넣어 저장한
HWPX 를 한컴으로 열 때 줄바꿈 방식이 원본과 같아진다. 그렇게 넣은 문단은 이 엔진에서도 원본과 같은 단위로 줄을 바꿔 줄 수가 달라질
수 있다(넣지 않은 문단 · 원본 조판은 그대로).

### 고침 (Fixed)

- **문단 모양 명세로 넣은 문단이 원본 양식의 한글 줄 나눔 단위를 잃지 않는다 (#642).** 0.0.24 부터 HWPX 쓰개가 합성 문단 모양에
  줄 나눔 단위를 적는데, 명세(정렬 · 줄 간격 · 들여쓰기 · 여백)로 만든 모양은 모델 기본값(어절)이라
  `breakNonLatinWord="KEEP_WORD"`(한컴 = 글자 단위) 양식에 넣은 문단이 그 한 속성만 다른 새 `hh:paraPr` 를 얻고 한컴에서 어절 단위로
  줄을 바꿨다. 명세에 없는 `break_latin` · `break_non_latin` 은 이제 문서의 기준 문단 모양(원본 header 에서 id 가 가장 작은
  `hh:paraPr` — 한컴 파일은 첫 요소 `id="0"` 이고, 쓰개가 합성 모양의 바탕으로 복제하는 것)에서 물려받는다. 기준 모양과 같은 명세는 원래 모양 id 를 다시 쓴다(`InsertParagraphAt` ·
  `AppendRichParagraph` · 새 표 칸). `SetTableCellRuns` 가 새 줄 i 에 칸의 원래 i번째 문단 모양을 주는 동작은 그대로이며
  `docs/INTENT-SCHEMA.md` 에 적었다.
  *(EN — Fixed: a paragraph inserted from a paragraph-shape spec inherits the line-break units it does not name from the document's
  base paraPr, so it no longer gets a new paraPr differing only in `breakNonLatinWord`, and a spec equal to the base reuses its id.
  `SetTableCellRuns` keeps giving line i the cell's original i-th paragraph shape; now documented.)*

---

## [0.0.25] — 2026-12-14

4패키지(`@auto-hwp/engine` · `editor-core` · `ai-protocol` · `react`) lockstep. JS 표면의 타입은 그대로이고, 파괴 변경은 그리기 IR
(`PaintOp::Glyph.ink_dx` · `PAINT_SCHEMA_VERSION` 2 → 3) 하나로 Rust 크레이트 전용이다. **그리기 IR 스키마가 3 으로 올랐으므로 `PaintOp` 를
직접 읽는 소비자는 `ink_dx` 를 무시(`..`)하거나 `x + ink_dx` 에 그리도록 갱신한다.** 조판이 바뀌어(근사 글자 폭 표의 【 】 · 고정폭 빈칸 ·
아래쪽 쪽 번호 자리) 쪽 수 · 줄바꿈 · 그려지는 모양이 달라지는 문서가 있다.

### 파괴 변경 (Breaking)

- **`PaintOp::Glyph.ink_dx: f64` 필드가 늘고 `PAINT_SCHEMA_VERSION` 이 `2` → `3` 으로 올랐다 (#638).**
  근사 표가 줄인 전각 여는 괄호(【 「)를 명조 대체 글꼴로 그리면 글리프 잉크가 칸 오른쪽에 있어 다음 글자 위에 겹친다. 그리는 원점만
  칸 안으로 당기는 거리(`0.0` = 그대로 · 음수 = 왼쪽)를 그리기 IR 이 전달한다. 잉크가 `칸 × 장평 + min(자간, 0) × em` 안에 들도록 당기되
  칸 시작은 넘지 않는다(잉크가 그 경계보다 넓은 장평 · 자간 조합 — 예: 장평 90% · 자간 −17% — 에서는 약 0.04 em 남는다).
  `x` 는 논리 칸 왼쪽 그대로라 캐럿 · 히트 · 선택 · 밑줄 · 음영 · 줄 나눔은 바뀌지 않고, SVG 는 `<text x>` 를 그대로 두고
  `transform` 으로만 옮긴다. `PlacedGlyph.ink_dx: f64` 와 글꼴 능력 `FontMetricsProvider::drawn_ink_x`(기본 `None` = 당기지 않음)도
  함께 늘었다. 마이그레이션: `PaintOp::Glyph` 소비자는 `ink_dx` 를 무시(`..`)하면 이전 자리에 그리고, `x + ink_dx` 에 그리면 겹침이
  사라진다. `PaintOp::Glyph` · `PlacedGlyph` 를 직접 만드는 코드는 `ink_dx: 0.0` 을 명시한다. Rust 크레이트 전용.
  *(EN — Breaking: new `PaintOp::Glyph.ink_dx: f64` (plus `PlacedGlyph.ink_dx` and the defaulted `FontMetricsProvider::drawn_ink_x`)
  and `PAINT_SCHEMA_VERSION` bump `2 → 3`: a drawing-only origin offset that pulls a substituted serif face's narrowed opening
  bracket ink toward `slot × ratio + min(spacing, 0) × em` without crossing the slot start. `x` stays the logical advance-box edge, so carets, hit-testing,
  selection, underline, shading and line breaks are unchanged; the SVG keeps `<text x>` and moves the glyph via `transform`.
  Consumers can ignore `ink_dx` (`..`) for the previous position; constructors set `ink_dx: 0.0`. Rust only.)*

### 바뀜 (Changed)

- **근사 글자 폭 표에 【 】 와 고정폭 빈칸의 한컴 실측을 보탰다 — 이 글자가 든 문서의 줄바꿈 · 쪽 수가 달라질 수 있다.**
  0.0.24 의 실측 표(#610)는 【 】(U+3010 · U+3011)를 전각 1.0em 으로, 고정폭 빈칸(HWPX `<hp:fwSpace/>` → U+3000 · .hwp → U+2007)을
  1.0em · 0.5em 으로 쟀다. 한컴은 【 】 를 약 0.51em(맑은 고딕 0.508 · 함초롬바탕 0.500), 고정폭 빈칸을 글꼴과 상관없이 약 0.24em 으로
  둔다(한컴이 만든 PDF 실측). 공백이 0.5em 이 된 뒤로 넓게 잰 이 글자들이 한컴이 한 줄에 담는 「【…】」 안내 문단 · 「⎵- …」 목차 칸을
  두 줄로 넘겨, 그 아래 줄이 한 줄씩 밀리거나 쪽이 하나 늘었다. 대체 · 근사 경로(`substituted: true`)만 바뀌고, 호스트가 문서 글꼴을
  등록한 경로는 그대로다. 글(U+3000 · U+2007)은 바뀌지 않는다 — 글에 직접 적은 U+3000 도 같은 폭이 된다.
  *(EN — Changed: the approximate advance table adds Hancom-measured widths for 【 】 (~0.51em, was 1.0em) and the fixed-width space
  (HWPX `<hp:fwSpace/>` → U+3000, .hwp → U+2007; ~0.24em, was 1.0em / 0.5em). With 0.0.24's 0.5em space these over-wide glyphs wrapped lines
  Hancom keeps on one line, pushing later lines down or adding a page. Substituted/approximate path only; text is unchanged — a literal
  U+3000 typed into text now takes the same width.)*

### 고침 (Fixed)

- **아래쪽 쪽 번호가 아래 여백이 꼬리말보다 작은 구역에서 한컴보다 약 22pt 위에 놓이던 것을 고쳤다 (#637).**
  쪽 번호를 꼬리말 띠 가운데에 두던 것을, 한컴처럼 아래 여백 선(쪽 높이 − 아래 여백)에서 글자 크기의 0.25 배 위를 기준선으로
  둔다. 한컴 PDF 11쌍(한컴독스 · 데스크톱 · Mac 인쇄)에서 번호 기준선 차이가 최대 22.7pt → 1pt 안이 됐다. 쪽 SVG · PDF 가 같다.
  본문 조판 · 쪽 수는 바뀌지 않는다. 위쪽 쪽 번호 · 머리말 · 꼬리말 내용의 자리는 그대로다.
  *(EN — Fixed: bottom page numbers now sit 0.25 em above the bottom-margin line (page height − bottom margin) like Hancom, instead of
  centred in the footer band, which floated them ~22pt high when the bottom margin is smaller than the footer. Within 1pt of Hancom
  across 11 PDF pairs; SVG and PDF alike. Body layout and page counts are unchanged.)*

---

## [0.0.24] — 2026-12-11

4패키지(`@auto-hwp/engine` · `editor-core` · `ai-protocol` · `react`) lockstep. JS 표면의 타입은 그대로이고, JS 에서 보이는 파괴 변경은
`tableCellFits` 의 `fixed` · `overflow` 의미(저장 줄 없는 HWPX `noAdjust="1"` 표) 하나다. 나머지 파괴 변경은 Rust 크레이트 전용이다.
조판이 바뀌어(고정 높이 칸의 바닥값 · 칸 안 표 호스트 줄 · 근사 글자 폭 · 줄 나눔 기준 · 칸 안 문단 간격) 쪽 수 · 줄바꿈 · 그려지는
모양이 달라지는 문서가 있다.

### 파괴 변경 (Breaking)

- **`FontMetricsProvider::drawn_advance` 에 `drawn_font: Option<&str>` 인자가 늘었다 (#618).**
  실제로 그려지는 번들 면(`PlacedGlyph.font`)으로 전진 폭을 재기 위함이다. 마이그레이션: `drawn_advance` 를 직접 구현하거나
  호출하는 코드는 `font` 다음 자리에 `drawn_font: Option<&str>` 를 받거나 넘긴다. Rust 크레이트 전용.
  *(EN — Breaking: `FontMetricsProvider::drawn_advance` now takes `drawn_font: Option<&str>` after `font` so advances are
  measured on the actual drawn face; custom implementers and callers add the `drawn_font` parameter. Rust only.)*

- **`PaintOp::Glyph.scale_x: f64` 필드가 늘고 `PAINT_SCHEMA_VERSION` 이 `1` → `2` 로 올랐다 (#618).**
  대체 글꼴 경로에서 칸보다 넓은 글리프의 가로 압축 비율(`1.0` = 무변환 · `[0.70, 1.0)` = 글자 왼쪽 `x` 기준 압축)을
  그리기 IR 이 전달한다. `PlacedGlyph.scale_x: f64` · `PlacedPage.glyph_scale_floor_hits: usize` 도 함께 늘었다.
  마이그레이션: `PaintSink` 등 `PaintOp::Glyph` 소비자는 `scale_x` 를 무시(`..`)하면 이전 동작 그대로이며, `PaintOp::Glyph` ·
  `PlacedGlyph` 를 직접 만드는 코드는 `scale_x: 1.0` 을 명시한다. Rust 크레이트 전용.
  *(EN — Breaking: new `PaintOp::Glyph.scale_x: f64` field (plus `PlacedGlyph.scale_x`, `PlacedPage.glyph_scale_floor_hits`)
  and `PAINT_SCHEMA_VERSION` bump `1 → 2` for drawing-only horizontal glyph compression on substituted faces; `PaintSink`
  implementers can ignore `scale_x` (`..`) for the previous unscaled behavior, and constructors set `scale_x: 1.0`. Rust only.)*

- **`tableCellFits` 의 `fixed` · `overflow` 의미가 저장 줄 없는 `noAdjust="1"` HWPX 표에서 바뀌었다 (#613).**
  이제 저장 줄 범위(`Cell::stored_line_extent`)가 없고 행 높이를 편집하지 않은 HWPX `<hp:tbl noAdjust="1">` 표는
  선언 높이를 바닥값으로 읽어 그리는 줄이 가려질 행은 내용만큼 자라므로, `fixed` 가 `false` 를 돌려주고 `overflow` 는 그리는 줄 ·
  개체 · 안쪽 표가 칸 밖으로 나가는지로 바뀐다(배치 뒤에는 보통 `false` — 빈 줄 · 간격만 넘치면 `false`),
  `height` · `available_height` · `line_capacity` 도 자란 행 기준으로 계산된다. 정확값 고정(`fixed: true`)과 넘침
  판정(`overflow: true`)은 `.hwp` 저장 줄 표와 사용자가 `SetTableRowHeights` 로 행 높이를 직접 편집한 고정 표에만
  남는다(`SetTableRowHeights` 는 `SetTableColWidths` 뒤에 불러도 행을 묶는다 — `Table::row_heights_edited`). 마이그레이션: HWPX `noAdjust="1"` 표의 칸 길이 맞춤에 `fixed` · `overflow` 를 쓰던 호스트는 행이 내용에 맞춰
  자라는 동작을 전제로 분기를 갱신한다(고정 상한이 필요하면 `SetTableRowHeights` 로 행 높이를 고정한다).
  *(EN — Breaking: for unedited HWPX `<hp:tbl noAdjust="1">` tables without stored line extents, `tableCellFits` now reports `fixed: false` and `overflow: false` (with `height`/`available_height`/`line_capacity` reflecting the grown row) because rows grow as a floor matching Hancom PDF; only `.hwp` stored-line tables and explicitly row-height-edited fixed tables report `fixed: true` and clip overflow. Hosts using `fixed`/`overflow` to cap cell text length should adjust or pin row heights via `SetTableRowHeights`.)*

- **`Table.row_heights_edited: bool` 공개 필드가 늘었다 (#613).** 행 높이를 `SetTableRowHeights` 로 직접 고친 표를 열 너비 편집과
  따로 기록한다(렌더 IR 전용 — 저장하지 않는다). 마이그레이션: `Table` 을 구조체 리터럴로 만드는 코드는 `row_heights_edited: false` 를
  적거나 `..Default::default()` 를 쓴다. Rust 크레이트 전용.
  *(EN — Breaking: new public field `Table.row_heights_edited: bool` (render-IR only, never serialized) recording an explicit
  `SetTableRowHeights` edit independently of column-width edits; code building `Table` with a struct literal adds
  `row_heights_edited: false` or uses `..Default::default()`. Rust only.)*

- **`FontKey.substituted` 필드가 늘었다 (#610).** 이 키의 글꼴 이름이 호스트가 등록한 실제 글꼴이 아닌지(대체 · 근사)를 나타낸다
  (기본 `true`). 마이그레이션: `FontKey` 를 직접 만드는 코드는 `substituted` 를 명시한다(호스트 등록 글꼴이면 `false`, 대체 · 근사면
  `true`). Rust 크레이트 전용.
  *(EN — Breaking: new public field `FontKey.substituted` (default `true`), marking whether the family is a substitute/fallback
  rather than an exact host-registered face; code constructing `FontKey` sets `substituted` explicitly. Rust only.)*

### 바뀜 (Changed)

- **대체 글꼴 경로에서 칸보다 넓은 글리프를 칸에 맞게 가로로 줄여 그린다 (#618).**
  호스트에 실제 글꼴이 없어 대체 글꼴(예: NanumGothic)로 그릴 때 한컴 실측 칸 폭(쌍점 0.215em · 숫자 0.55em 등)보다
  대체 글꼴 글리프가 넓어 이웃 글자와 겹치던 현상을 줄인다. 비전각(`!is_full_width`) 대체 글리프의 실제 전진 폭(`drawn_advance`)이
  조판 칸 폭보다 크면 글자 왼쪽 `x` 를 고정한 채 가로 비율 `(slot / real).max(0.70)` 으로 SVG(`transform`)와 PDF(CTM)에
  압축해 그린다. 면은 그리기 쪽과 같은 선택 함수(`bundled_face`)로 고른다. 하한은 `0.70` 이며 조판(쪽 수 · 줄바꿈 · 글자 `x` · 캐럿 · 밑줄), 한글 · 전각, 호스트 등록 글꼴(`substituted: false`),
  HTML 내보내기는 변하지 않는다.
  *(EN — Changed: on substituted faces, non-full-width glyphs wider than their measured layout slot are horizontally scaled
  to `(slot / real).max(0.70)` about their left edge `x` in SVG (`transform`) and PDF (CTM) to mimic narrower Hancom glyphs
  and prevent neighbor overlap; the bundled face is chosen via the same `bundled_face` selector as drawing; layout (page count,
  line breaks, glyph `x`, carets, underlines), full-width/Hangul glyphs, registered faces (`substituted: false`), and HTML export
  are unchanged.)*

- **고정 높이(`<hp:tbl noAdjust="1">`) 칸의 선언 높이를 바닥값으로 읽어 쪽 수 · 줄 위치가 달라지고 글이 더는 잘리지 않는다 (#613).**
  전에는 HWPX `noAdjust="1"` 표의 저장 행 높이를 정확값으로 고정해 내용이 넘치면 칸 경계에서 잘라 냈다. 한컴 PDF 18쌍(칸
  798개) 실측에서 한컴은 내용이 들어가면 선언 높이(±1pt)를 유지하고 넘치면 내용만큼 행을 키우므로(`noAdjust` 0 · 1 공통),
  이제 저장 줄 범위(`Cell::stored_line_extent`)가 없고 행 높이를 직접 편집하지 않은 `noAdjust="1"` 표는 선언 높이를
  바닥값으로 적용한다: 선언 높이에서 그리는 줄(또는 안쪽 표)이 칸 밖으로 밀릴 때만 그 행을 내용만큼 키우고, 넘친 것이 빈 줄 ·
  문단 간격 · 여백뿐이면 선언 높이 그대로 둔다(선언 높이는 저장할 때의 한컴 조판이고, 우리 칸 내용 높이는 고치지 않은 칸에서
  한컴보다 큰 경우가 많아 그것으로 키우면 `.hwp` → HWPX 변환본이 한 쪽 늘었다). 선언 높이를 먼저 깔고 세로 병합 칸은 덮는 행의
  합이 모자랄 때만 부족분을 더한다. 자란 행의 `clipped_cell_text` 신호는 0 이다. `.hwp` 표(저장 줄 범위 보유 — `Table::grow_fixed_rows`
  담당)와 사용자가 행 높이를 직접 편집한 표(`geometry_edited`, `SetTableRowHeights`)는 기존 정확값 규칙을 유지한다.
  *(EN — Changed: unedited HWPX `<hp:tbl noAdjust="1">` tables without stored line extents now treat declared row heights as a floor (growing when content overflows, matching 18 measured Hancom PDF pairs / 798 cells) instead of exact clipping: a row grows to its content only where a painting line (or nested table) would otherwise fall outside the declared box — blank overflow keeps the declared height, and declared floors apply before row-spanning shortfall. Page counts and line positions may change and overflowing cell text is no longer clipped (`clipped_cell_text` = 0). Tables with `Cell::stored_line_extent` (`.hwp`) or explicit row-height edits (`geometry_edited`) keep exact row heights.)*

- **바닥값 표는 잘라 내지 않고, 밑줄만 있는 빈칸 줄 · 칸 아래로 나가는 글자처럼 취급 개체도 그리는 줄로 센다 (#613).**
  저장 줄 없는 HWPX `noAdjust="1"` 표는 칸 밖으로 나가는 내용을 더는 잘라 내지 않는다(잘라 내기는 `.hwp` 저장 줄 표 · 행 높이를
  직접 고친 표에만). 행을 키울지 고르는 판정은 그리는 쪽과 같은 시작 자리(칸보다 짧은 내용은 가운데)에서 재고, 밑줄 · 음영만 있는
  빈칸 줄과 기준선은 칸 안이어도 아래가 칸 밖으로 나가는 그림 · 수식 · 차트 · 사각형 줄도 그리는 줄로 센다. 반복 머리 행이 쪽 높이
  이상으로 자라면 이어지는 쪽에서 되풀이하지 않는다(되풀이하면 뒤 행이 1 HWPUNIT 조각으로 쪼개져 쪽이 폭증했다).
  *(EN — Changed: declared-floor HWPX `noAdjust="1"` tables no longer clip (clipping stays for `.hwp` stored-line tables and explicit
  row-height edits); the grow test starts where the placer starts (centered when shorter than the box), and underlined/shaded
  blank lines and inline-object/rectangle lines whose bottom passes the box count as ink. A repeated header row as tall as the page
  is not repeated (it split later rows into 1-HWPUNIT slices).)*

- **HWPX 칸 안의 표 호스트 문단을 한 줄로 세어, 안쪽 표가 있는 칸의 높이 · 쪽 수가 한컴에 가까워진다 (#613).**
  전에는 칸 안 `[표, 표만 품은 빈 호스트 문단]` 을 표 다음의 빈 글 줄(글자 크기 + 줄 간격)로 따로 세고 표의 바깥 위 · 아래
  여백은 세지 않았다. 한컴이 저장한 칸 줄은 호스트 문단에 줄을 하나만 건다 — 공개 코퍼스와 한컴 원본 양식의 칸 안 호스트 줄
  45개 전부 높이 = 표 높이 + 바깥 위 · 아래 여백, 다음 문단이 있는 21개 전부 다음 줄 위치 = 호스트 줄 + 줄 간격(= (비율 − 1) ×
  호스트 글자 크기). 이제 그 규칙대로 세고(다음 문단이 없으면 줄 간격도 없다) 안쪽 표는 바깥 위 여백만큼 내려 그린다. 예약 ·
  그리기 · 캐럿이 같은 공식을 쓴다. 한컴 PDF 16쌍에서 쪽 수 일치 3 → 5(바닥값 변경 뒤 기준), 조판 오라클 82건에서
  `hwpxlib_corpus/error/20230728/test.hwpx` 가 40 → 39쪽으로 오라클과 일치한다. `.hwp` 경로(호스트가 표 앞에 오는 블록 순서)는
  그대로다(HWPX 출처의 호스트만 이 규칙을 탄다). 그림 · 수식 · 차트 · 도형을 함께 품은 호스트 문단은 예전처럼 제 줄을 그린다.
  *(EN — Changed: in HWPX table cells, a nested table and its empty host paragraph now take ONE host line — table height +
  outer top/bottom margins, plus (ratio − 1) × the host font size only when a paragraph follows — as Hancom's stored cell lines
  show (45/45 host lines, 21/21 next-line positions), instead of the table followed by a separate empty text line without
  margins. Cell heights and page counts move toward Hancom; reserve, placement and caret walk share one formula. `.hwp` paths are
  unchanged.)*

- **문단의 줄 나눔 기준(어절/글자 · 라틴 단어/글자)을 읽고 적용하며 줄 끝 공백을 매달아, 쪽 수 · 줄바꿈이 달라질 수 있다 (#610).**
  전에는 HWPX 파서 · HWP5 자체 파서 · HWP5 rhwp lift 어느 경로도 `ParaShape.break_latin` · `break_non_latin` 을 채우지 않아
  조판이 한글을 항상 글자 단위로, 라틴을 항상 단어 단위로 끊었고 줄 끝 공백 때문에 낱말이 일찍 넘어가기도 했다. 이제 세 경로 모두
  문단의 줄 나눔 기준을 읽어 보존(HWPX 합성 `paraPr` 왕복 포함)하고 `layout_paragraph` 가 이를 적용한다(`LineBreakNonLatin::KeepWord`
  어절 단위 · `BreakWord` 글자 단위, `LineBreakLatin::KeepWord`/`BreakWord`, 줄 끝 공백 매달기; `Hyphenation` 은 하이픈 넣기를
  구현하지 않아 `KeepWord` 로 다룬다). 한컴 PDF 실측 기준 줄 끝 위치 일치율 개선(상한 실험 91.8 → 94.7% · 늦게 끊김 556 → 191)과
  표 셀 줄 수 정합(`benchmark1` 826 → 837/839 · `benchmark2` 1042 → 1050/1059)이 이유다. **편집 화면에서 보이는 변화**: 줄 경계의
  공백은 이제 다음 줄 머리가 아니라 앞 줄 끝에 놓이므로, 그 공백의 캐럿(`body_caret_rect`)도 앞 줄 끝에 그려진다.
  *(EN — Changed: HWPX, own HWP5, and rhwp-lift parsers now populate `ParaShape::{break_latin, break_non_latin}` (preserved through
  HWPX `paraPr` synthesis) and `layout_paragraph` honors word- vs character-level breaking for both Hangul and Latin plus trailing-space
  hanging (`Hyphenation` falls back to `KeepWord`), improving line-end parity against Hancom PDFs and cell linesegs; page counts and line
  breaks may change.)*

- **근사 글자 폭이 한컴 PDF 실측 표로 바뀌어 쪽 수 · 줄바꿈이 달라질 수 있다 (#610).** 전에는 공백을 0.3em, 한글 · 전각 밖 글자를
  일괄 0.5em 으로 잡아 한컴과 줄당 글자 수가 어긋났다(공백은 좁고 마침표 · 쉼표 · 괄호는 넓음). 이제 호스트가 실제 글꼴을 등록하지
  않은 대체 · 근사 경로(`ApproxFontMetrics` 와 `RealFontMetrics` 의 `substituted: true`)는 한컴이 만든 PDF 27쌍 실측 표(공백 · 탭
  0.5em, 마침표 0.22em, 괄호 약 0.30em, 숫자 약 0.55em 등; 한글 · 한자 · 전각 기호는 1.0em)를 쓴다. 호스트가 실제 글꼴을 등록한
  경우(`substituted: false`)는 기존처럼 글꼴 파일의 메트릭을 따른다.
  *(EN — Changed: approximate glyph advance widths now use a table measured from 27 Hancom-produced PDFs (0.5em space/tab, 0.22em
  period, ~0.30em parentheses, ~0.55em digits; 1.0em Hangul/Hanja/full-width) instead of flat 0.3em/0.5em constants, so page counts
  and line breaks may change when no exact host font is registered. Exact host-registered faces (`substituted: false`) continue to
  use real font metrics.)*

### 고침 (Fixed)

- **표 칸 안 문단 사이에 앞 문단의 줄 간격을 남긴다 (#596).** 칸 안에서는 문단마다 마지막 줄의 줄 간격을 깎아, 문단 사이 간격이
  글자 크기만큼(100%)으로 붙었다(줄 간격 150% 문단 둘이 겹쳐 보임). 한글이 저장한 칸 줄은 다음 문단 첫 줄을 앞 줄 `vertpos + vertsize +
  spacing` 에 둔다 — 이제 그 간격을 남기고 칸의 마지막 줄 뒤만 깎는다(행 예약 · 그리기 · 캐럿 · `tableCellFits` 모두). 문단 뒤에 칸 안
  표가 오면 그대로 깎는다. 자동 높이 행은 그만큼 커질 수 있고, 저장 높이가 작게 들어간 고정 높이 칸은 마지막 줄이 잘릴 수 있다
  (`.hwp` 원본에서 다시 변환하면 #537 이 행을 한글 저장 줄만큼 키운다). 공개 게이트 `.hwp` 문서의 쪽 수는 그대로이고, 칸 줄 캐시가
  없는 손실 변환본 `benchmark1.hwpx` 는 30 → 32쪽이 된다.
  *(EN — Fixed: inside a table cell, a paragraph followed by another paragraph keeps its last line's line-spacing leading as the gap,
  as Hangul stores it; only the cell's last line drops it. Auto-height rows may grow; fixed rows saved too small may clip their last line.)*

- **상자(1×1) 칸의 글을 비우거나 바꿔도 칸 안 표를 구역 끝에 다시 쓰지 않는다 (#607).** 1×1 상자 칸에 칸 안 표와 글이 함께 있을 때
  칸 글을 비우면, 저장한 HWPX 에서 상자 전체가 구역 끝에 한 번 더 붙었다(원래 자리는 편집 전 그대로). 이제 다시 쓸 표를 고친 자리로
  고르고, 편집하지 않은 칸 안 표는 원본 바이트 그대로 둔다.
  *(EN — Fixed: emptying or replacing the text of a 1×1 box cell that also holds a nested table no longer appends a copy of the
  whole box at the end of the section on HWPX save; the rewritten table is chosen by where the edit happened and untouched nested
  tables keep their original bytes.)*

- **PDF 읽기(`pdfin` 기능)가 아주 깊게 중첩된 객체에서 프로세스를 멈추지 않는다 (#628).** `lopdf` 를 0.42 로 올렸다
  (GHSA-6fj4-rcr3-r7rr — 0.41 은 약 1만 겹 배열에서 스택이 넘쳐 프로세스가 중단됐다). 소스에서 `--features pdfin` 으로 빌드한
  CLI 만 해당하고, npm 패키지에는 들어 있지 않다.
  *(EN — Fixed: the opt-in PDF reader (`pdfin` feature) now uses `lopdf` 0.42, so a deeply nested object returns an error instead
  of aborting the process (GHSA-6fj4-rcr3-r7rr). Applies to the CLI built from source with `--features pdfin`; not in the npm
  packages.)*

---

## [0.0.23] — 2026-11-26

4패키지(`@auto-hwp/engine` · `editor-core` · `ai-protocol` · `react`) lockstep. 아래 파괴 변경은 Rust 크레이트 · CLI 증거(schema 5)
전용이다 — npm 패키지 4종의 JS 표면은 그대로다. 조판이 바뀌어(쪽 번호 · 표 캡션 · 떠 있는 도형 · 고정 높이 행 · 빈 줄 감추기) 쪽 수와
그려지는 모양이 달라지는 문서가 있다.

### 파괴 변경 (Breaking)

- **`UndrawnShape::TableCaption` 변형이 늘었다 (#543).** 배치하지 않는 표 캡션(옆 — 왼 · 오른 — 캡션, 글 앞 · 글 뒤로 띄운
  표의 캡션, 칸 안 표의 캡션)이 있으면 그 표가 시작하는 쪽의 `PlacedPage.undrawn_shapes` 에 이 이유로 한 건 실린다(`(section, block)`
  = 표 블록 · 칸 안이면 바깥 표 블록). 마이그레이션: `UndrawnShape` 를 빠짐없이 `match` 하는 코드는 이 팔을 더한다. Rust 크레이트 전용.
  *(EN — Breaking: new `UndrawnShape::TableCaption` variant for a table caption that is not laid out (side caption, caption of a
  floating or nested table); exhaustive matches add an arm. Rust only.)*

- **`UndrawnShape::FloatingTableRows` 변형이 늘었다 (#544).** 글 앞 · 글 뒤로 띄운 표의 행 가운데 보이지 않는 것(흐름이 다음 쪽을
  만들지 않아 이을 곳이 없음 · 종이 아래로 넘침)이 있으면 그 표가 마지막으로 닿은 쪽의 `PlacedPage.undrawn_shapes` 에 이 이유로
  한 건 실린다(`(section, block)` = 표 블록). 마이그레이션: `UndrawnShape` 를 빠짐없이 `match` 하는 코드는 이 팔을 더한다. Rust 크레이트 전용.
  *(EN — Breaking: new `UndrawnShape::FloatingTableRows` variant for rows of a floating table no one sees; exhaustive matches add an arm. Rust only.)*

- **`BreakReason::FloatingObject` 변형이 늘었다 (#542).** 떠 있는 「자리 차지」 도형이 남은 자리에 안 들어가 다음 쪽 맨 위로 간
  쪽 넘김이다. 마이그레이션: `BreakReason` 을 빠짐없이 `match` 하는 코드는 이 팔을 더한다. Rust 크레이트 전용.
  *(EN — Breaking: new `BreakReason::FloatingObject` variant; exhaustive matches add an arm. Rust only.)*

- **`PlacedPage.undrawn_shapes` 필드가 늘었다 (#558).** 쪽이 품었지만 그리지 않은 도형과 그 이유(`UndrawnShape`)다.
  마이그레이션: `PlacedPage` 를 직접 만드는 코드는 빈 목록을 채운다. Rust 크레이트 전용.
  *(EN — Breaking: new public field `PlacedPage.undrawn_shapes`; code building `PlacedPage` fills an empty list. Rust only.)*

- **`ParaShape.zero_line_spacing` 필드가 늘었다 (#557).** HWPX 머리말이 퍼센트 0 을 명시했는지다(값 없는 0 과 가른다).
  마이그레이션: `ParaShape` 를 필드를 다 적어 만드는 코드는 `false` 를 채운다. 프로젝트 JSON 의 문단 모양에는 켜졌을 때만
  `zero_line_spacing: true` 가 실린다(생략 = 아님). Rust 크레이트 전용.
  *(EN — Breaking: new public field `ParaShape.zero_line_spacing`; exhaustive builders fill `false`. The project JSON paragraph shape
  carries `zero_line_spacing: true` only when set. Rust only.)*

- **`LineSeg.font_size` 필드가 늘었다 (#556).** 개체가 줄 높이를 정한 퍼센트 줄에서만 그 줄의 글자 크기이고, 그 밖에는 0 이다.
  마이그레이션: `LineSeg` 를 직접 만드는 코드는 `font_size: 0.0` 을 채운다. 줄 진행은 이제 `hwp_typeset::line_advance` 로 잰다(공개됨,
  `line_spacing_ratio` 도). Rust 크레이트 전용 — npm 패키지 · CLI 는 그대로다.
  *(EN — Breaking: new public field `LineSeg.font_size`; code building `LineSeg` fills `0.0`. `hwp_typeset::line_advance` and
  `line_spacing_ratio` are now public. Rust only.)*

- **`auto-hwp export-pdf --visual-regions` 증거가 schema 4 → 5 (#534).** 쪽 객체에 `clipped_cell_text` 목록이 늘었다(아래 「추가」).
  마이그레이션: 필드를 엄격하게 검사하는 도구는 `schema_version: 5` 와 이 필드를 받아들인다. 저장소의 `scripts/pdf-visual-check.py` 는
  이제 5 만 받으므로 schema 4 증거는 같은 CLI 로 다시 만든다. Rust 쪽은 `PlacedPage.clipped_cells` · `PdfPageVisualEvidence.clipped_cell_text`
  · `PdfExport.notices`(#528)가 늘어 구조체를 직접 만드는 코드는 새 필드를 채운다. CLI · Rust 크레이트 전용 — npm 패키지는 그대로다.
  *(EN — Breaking: `--visual-regions` evidence moves from schema 4 to 5 with a new per-page `clipped_cell_text` list. Strict readers
  must accept version 5 and the field; the bundled comparator accepts only 5, so regenerate older evidence. New public fields on
  `PlacedPage`, `PdfPageVisualEvidence` and `PdfExport` (`notices`) must be filled by code that builds those structs. CLI and Rust only.)*

### 고침 (Fixed)

- **구역 설정 「빈 줄 감추기」가 켜진 구역은 쪽 끝에 안 들어가는 빈 줄을 그 쪽에 남긴다 (#541).** 한글은 이 설정이 켜진 구역에서
  쪽 끝에 안 들어가는 빈 문단(공백만 있는 문단 포함)을 다음 쪽으로 넘기지 않고 그 쪽에 높이 0 으로 남긴다 — 쪽마다 둘까지, 셋째부터는
  넘긴다. 우리는 늘 넘겨서 다음 쪽이 빈 줄로 시작하고 쪽 나눔이 한글과 어긋났다. 표 · 개체 · 쪽 번호 표지를 품은 문단, 쪽 나누기로
  시작하는 문단, 다단 구역은 그대로다. 공개 코퍼스의 설정이 켜진 HWPX 하나는 한글이 저장한 줄 배치와 같은 줄에서 시작하는 쪽이
  68 가운데 37 → 43 으로 늘고, 쪽 수는 74 → 72 가 됐다(한글은 76 — 우리가 이미 한글보다 먼저 쪽을 채우는 곳이 남아 총 쪽 수는
  멀어진다. 조판 오라클 기준선을 이 값으로 고쳤다).
  *(EN — Fixed: in a section with "hide empty line" on, an empty paragraph that does not fit at the page bottom stays on that page
  with zero height (two per page; the third moves on), as Hancom lays it out. Paragraphs hosting tables, objects or page-number
  controls, paragraphs starting with a page break, and multi-column sections are unchanged.)*
- **구역 설정 「빈 줄 감추기」를 읽고, `.hwp` → HWPX 변환에 그대로 쓴다 (#589).** HWPX `<hp:visibility hideFirstEmptyLine>` ·
  HWP5 구역 정의 속성 비트 19 를 읽어 구역 쪽 설정에 둔다. 전에는 읽지 않았고, 변환은 늘 「끔」(`"0"`)으로 써서 켜진 `.hwp` 를 변환해
  한글에서 열면 쪽 끝 빈 줄 배치가 원본과 달랐다. 조판은 아직 이 값을 쓰지 않는다(#541) — 쪽 수는 그대로다.
  *(EN — Fixed: the section setting "hide empty line" is read (HWPX `hideFirstEmptyLine`, HWP5 section attribute bit 19) and kept by
  `.hwp` → HWPX conversion, which always wrote "0". Layout does not use it yet.)*
- **`.hwp` → HWPX 변환에서 표 바깥 여백 0 을 0 으로 쓴다.** `.hwp` 는 표 바깥 여백을 늘 적으므로 네 방향 0 도 실제 값인데, 쓰개가
  이것을 「모름」으로 보고 예전 283 을 써서 다시 연 표가 위 · 아래 283 씩 커졌다(쪽이 밀릴 수 있다). 이제 `.hwp` 읽개가 담은 표는 실제
  값을 쓰고, 편집기로 넣은 표 · JSX 를 거친 표 · 바깥 여백 속성이 없는 HWPX 표는 그대로 283 이다.
  *(EN — Fixed: converting `.hwp` to HWPX keeps a table's all-zero outer margin as 0 instead of the legacy 283; tables without
  captured margins still get 283.)*
- **`.hwp` 의 고정 높이 행이 한글이 저장한 줄보다 낮으면 행을 키워 글을 다 그린다 (#537).** 한글이 저장한 칸 높이가 그 칸에 한글 자신이
  저장한 줄보다 작은 경우가 있는데, 한글은 행을 키워 다 그리고 이 엔진은 저장 높이에서 잘랐다(표 아래 내용이 수십 pt 올라가고 글이
  사라짐). 이제 고치지 않은 칸은 저장된 줄 + 칸 위 · 아래 여백이 저장 높이보다 크면 그만큼, 저장 줄이 낡은 칸은 조판한 내용만큼 행을
  키운다 — 칸이나 칸 안 무엇이든(서식 포함) 고친 칸, 그리고 열 너비를 고친 표의 모든 칸. 행 높이만 고친 표는 저장 줄을 그대로 쓴다.
  그 밖의 고정 행은 지금처럼 정확값이다(#247). `.hwp` → HWPX 변환도 저장 줄로 키운 높이로 써서 다시 연 문서가 같다.
  - 쪽 수가 바뀌는 문서: 공개 tac-img-02 63 → 65쪽(오라클 66), 비공개 3문서 +1쪽. 게이트 문서(8 · 18 · 24 · 6)는 그대로이고, 칸 안에서
    잘린 줄은 127문서 합계 784 → 517 이다. ⚠️ 판단 기준은 한글이 저장한 줄이다 — 한글 PDF 와 행마다 맞춰 보지는 않았다.
  - 글자처럼 취급 표는 저장 줄로 키운 합이 한글이 저장한 표 개체 높이(한글이 그린 높이 — 여러 쪽에 걸치는 표는 그 합)를 넘지 않는다 —
    개체 높이가 저장 행 합 이상이고 모든 행에 저장 높이가 있을 때(내용으로 정하는 행이 있으면 변환이 그 행을 잴 수 없어 쓰지 않는다).
    두 양식의 그런 표 69개 중 68개에서 키운 높이가 개체 높이와 같았고, 한 표는 900 더 키워 한 쪽을 더 만들었다. ⚠️ 가정: 파일에는 표
    전체 높이만 있어, 줄이는 양은 키운 행마다 키운 양의 비율로 나눈다(표 전체 · 쪽 나눔은 한글과 같고, 행 하나의 높이는 한글과 대조하지
    않았다). 비율은 저장한 그대로의 표로 정해 칸 하나를 고쳐도 다른 행은 그대로이고, 고친 칸의 조판 내용은 그 위에 얹는다. ⚠️ 개체
    높이는 한글 데스크톱이 저장한 값이라, 개체 높이가 저장 행 합과 같은 표는 저장 줄이 넘쳐도 키우지 않는다.
  - 동작 변화: 편집으로 넘친 고정 칸이 잘리지 않고 행이 늘어난다(HWPX `noAdjust="1"` 표의 고친 칸도). `tableCellFits` 의 `overflow` 는
    키운 행 기준이라 넘침이 줄어든다. 1×1 틀 안 표의 행 높이를 고치면 바깥 칸은 고친 칸이 되어 조판 내용으로 잰다.
  *(EN — Fixed: a `.hwp` fixed-height row whose stored lines exceed its stored height now grows to them (unedited cells: stored lines +
  vertical padding; cells whose stored lines are stale — edited, or after a column-width edit — laid-out content; a row-height
  edit keeps them); conversion to HWPX writes the grown heights. Checked against Hangul's stored lines, not row by row against a
  Hangul PDF.)*
- **쪽 수 세기(`NaiveLayout` — 쪽 수 API · 레이아웃 오라클의 우리 쪽 수)가 그리기(`place_doc`)와 갈리던 두 자리를 고쳤다 (#537).**
  ① 구역의 마지막 쪽에 표의 행만 있으면(앞 쪽에서 넘어온 행 · 쪽보다 큰 행) 다음 구역을 같은 쪽에 이어 세었다. ② 왼 · 오른
  여백이 있는 문단을 본문 폭 그대로 줄 나눠 줄을 적게 셌다. 이제 그리기와 같은 판정 · 같은 폭이다. 공개 · 비공개 127문서의
  쪽 수는 그대로이고, 행 높이를 키운 표가 있는 문서에서 갈리던 쪽 수가 같아진다.
  *(EN — Fixed: the page counter (`NaiveLayout`, behind the page-count API and the oracle's own page count) disagreed with
  placement in two places — a section after a page holding only table rows, and paragraphs with left/right margins wrapped at
  the full body width. Both now follow placement; corpus page counts are unchanged.)*
- **HWPX 표 캡션을 읽고 그린다 (#543).** HWPX 파서가 `<hp:caption>` 을 본문 흐름 밖으로 떼어 낸 뒤 버려(이슈 80 격리), 같은 서식이
  `.hwp` 로는 캡션이 그려지고 HWPX 로는 빠졌다. 이제 `side` · `gap` · `width` · `lastWidth` · `fullSz` 와 캡션 문단을 `Table.caption`
  으로 읽고(.hwp 리프트와 같은 값 대응 · 본문 흐름 격리는 그대로), `.hwp` 가 이미 타는 위 · 아래 캡션 흐름으로 그린다. 캡션 높이 ·
  간격을 예약하므로 그런 문서는 쪽 나눔이 바뀐다: 공개 코퍼스 재난안전 문서(위 캡션 10개, 캡션 글 325자가 이제 모두 그려짐) 73 → 74쪽
  (오라클 76 · 다른 프로그램 PDF 75), 비공개 코퍼스 1문서 21 → 22쪽(오라클 23). 다른 문서 · `.hwp` · 게이트 문서는 그대로다.
  - 1×1 틀 표가 안쪽 표로 올려 그려질 때 틀의 캡션이 두 형식 모두 알림 없이 빠지던 것도 고쳤다 — 캡션이 올려진 표와 함께 간다.
    안쪽 표도 캡션을 가지면 안쪽 캡션을 그리고 틀의 캡션은 아래 알림으로 알린다.
  - 표 캡션 안의 그림 · 수식이 자기 캡션을 가질 때 그 글이 표 캡션 자리를 차지하던 경우가 없게 했다 — 표 캡션은 늘 표 자신의 글이다.
  - 캡션 블록의 높이는 줄 높이의 합이다 — 마지막 줄의 줄 간격은 쓰지 않는다(`.hwp` · HWPX 모두). 공개 · 비공개 코퍼스에서 저장 줄이
    있는 캡션 30개(.hwp 17 · HWPX 13 · 위 24 · 아래 6) 모두 한글이 이렇게 저장한다. 전에는 캡션마다 줄 간격만큼(1,300 줄이면 780) 표를
    아래로 밀었다. 쪽 안 자리만 바뀌고, 코퍼스 문서의 쪽 나눔 · 게이트 문서 쪽 수(8 · 18 · 24)는 그대로다.
  - 배치하지 않는 캡션(옆 캡션 · 떠 있는 표 · 칸 안 표)은 PDF 알림(`kind: "table-caption"` · `code: "table-caption-not-drawn"`)과
    `auto-hwp export-pdf` 경고로 알린다(코퍼스에는 0개).
  *(EN — Fixed: HWPX table captions are now read into `Table.caption` (they were isolated from the body flow and then dropped) and
  drawn through the same top/bottom caption flow `.hwp` uses. Pages change where captions take room: a public sample goes 73 → 74
  (oracle 76). A 1×1 frame table's caption is no longer lost when the frame is promoted. Captions not laid out (side captions, captions
  of floating or nested tables) are reported as a `table-caption` PDF notice and an `export-pdf` warning.)*
- **HWPX 로 쓸 때 표 캡션이 빠지던 것을 고쳤다 (#543).** `.hwp` → HWPX 변환과, 열 너비 · 행 높이를 고쳐 표를 통째로 다시 쓰는
  저장이 `<hp:caption>` 을 쓰지 않아 결과 파일에서 캡션이 사라졌다. 이제 `Table.caption` 을 OWPML 자리(바깥 여백 다음 · 안 여백 앞)에
  `side` · `fullSz` · `width` · `gap` · `lastWidth` 와 캡션 문단으로 쓰고, 다시 열면 같은 캡션이다. 고치지 않은 표 · 칸 글만 고친 표는
  전처럼 원본 바이트 그대로다.
  *(EN — Fixed: converting `.hwp` to HWPX, or saving a table rewritten after a column/row edit, no longer drops its caption — it is
  written as `<hp:caption>` and reads back the same.)*
  - 캡션 안에 표가 있는 표의 행 · 열 구조를 고쳐 저장하면 저장 XML 이 깨져 다시 열 때 그 구역이 통째로 비던 것도 고쳤다(전부터 있던 결함 —
    구조 다시 쓰기가 캡션 안 표의 첫 행을 표 자신의 첫 행으로 잡았다).

- **글 앞 · 글 뒤로 띄운 표가 흐름 높이를 쓰지 않는다 (#544).** 한글은 그런 표(`textWrap="IN_FRONT_OF_TEXT"` ·
  `"BEHIND_TEXT"`, 글자처럼 취급 아님)가 없는 것처럼 글을 흘리고, 표만 품은 호스트 문단도 보통 빈 줄 하나를 쓴다. 엔진은 표를 흐름
  블록으로 놓아 표 높이만큼 뒤 문단을 밀었다(공개 코퍼스 `프로젝트 계획서.hwpx` 4쪽 → 이제 2쪽, 오라클 2쪽 · 다른 공개 문서 재난안전은
  73쪽 그대로). 이제 HWPX 파서도 표 자신의 `<hp:pos>` 를 `Table::float_placement` 로 읽고(.hwp 와 같다 · 음수 오프셋 포함), 조판은 그
  표를 호스트 문단 위 기준 자리에 그린다(가로 · 세로 기준 · 정렬 · 오프셋은 떠 있는 도형과 같은 규칙). 앵커 아래 본문에 안 들어가는 행은
  흐름이 만든 다음 쪽 맨 위에서 잇는다 — 한글이 저장한 표 크기가 첫 쪽에 들어가는 행의 합과 같다(14×9 표: 행 0~9 = 66,284 · **표본 1개**).
  ⚠️ 근거가 얇다: 공개 · 비공개 코퍼스(HWPX 86 · .hwp 40)에 이런 표는 **2문서 3개**(모두 글 앞)이고, 규칙은 한글 저장 줄이 있는
  **1문서**와 다른 프로그램 PDF 측정 **1문서**에서 왔다. **글 뒤 표는 표본 0** — 같은 규칙으로 가정한다. 아직 하지 않는 것: 글 앞 · 뒤
  겹침 순서(표는 글 아래에 칠해진다) · 이어지는 조각의 자리(본문 맨 위로 가정) · 호스트 빈 줄의 캐럿 · 위아래 · 어울림 표의 오프셋(#568).
  저장 줄 오라클은 그 문서의 우리 쪽 수(4 → 2)만 바뀌어 다시 만들었다. 공개 · 비공개 코퍼스의 다른 문서는 쪽 시작이 그대로다.
  *(EN — Fixed: tables floating in front of / behind the text no longer take flow height; their host paragraph keeps its ordinary
  line, and the table is drawn at its `<hp:pos>` against that paragraph (same placement rule as floating shapes). The HWPX parser now
  fills `Table::float_placement` from the table's own `<hp:pos>`, as the .hwp lift does. Rows that do not fit below the anchor continue
  at the top of the following pages the flow made (one sample). A public sample goes from 4 to 2 pages (oracle 2). Evidence is thin:
  three such tables in two documents; no behind-text sample. Not yet: in-front/behind paint order, continuation position (assumed
  body top), a caret on the host's blank line, offsets of top-and-bottom/square tables.)*

- **`.hwp` 의 글 앞 · 글 뒤로 띄운 표도 이제 흐름 높이를 쓰지 않는다 (#544).** `.hwp` 리프트는 전부터 그런 표의
  `float_placement` 를 채웠지만(내보내기 전용) 조판이 읽지 않았다. 이제 HWPX 와 같은 규칙으로 놓인다. 공개 · 비공개 `.hwp` 코퍼스(40개)에는
  그런 표가 0개라 바뀐 문서는 없다.
  *(EN — Fixed: floating (in front of / behind text) tables in `.hwp` files now take no flow height either; the lift already filled
  `float_placement`. No such table exists in the 40-file `.hwp` corpus.)*

- **떠 있는 표의 보이지 않는 행을 알린다 (#544).** 떠 있는 표는 쪽을 더하지 않으므로, 흐름이 다음 쪽을 만들지 않으면 이을 행이 그려지지
  않고, `keep_together` 표 · 쪽보다 높은 행은 종이 아래로 넘친다. 이제 조용히 넘기지 않는다: PDF 내보내기 알림(`kind: "floating-table"` ·
  `code: "floating-table-rows-not-drawn"`, 쪽마다 한 건)과 `auto-hwp export-pdf` 경고 한 줄. 공개 코퍼스 두 문서는 알림이 없다.
  *(EN — Fixed: a floating table's rows that no one sees (no following page to continue on, or past the paper edge) are reported as a PDF
  notice `floating-table` / `floating-table-rows-not-drawn` and an `export-pdf` warning, instead of vanishing silently.)*

- **글 앞 · 글 뒤로 띄운 표를 고쳐 저장하면 인라인 표로 바뀌어 써지던 것을 고쳤다 (#544).** 파싱한 그런 표를 통째로 다시 쓸 때(열 너비 ·
  행 높이 편집) `treatAsChar="1"` · `textWrap="TOP_AND_BOTTOM"` 으로 써져, 다시 열면 흐름 안 표가 됐다. 이제 떠 있는 배치(`textWrap` ·
  기준 · 오프셋 · `zOrder`)가 남는다. 고치지 않은 저장은 바이트 그대로다.
  *(EN — Fixed: rewriting an edited floating (in front of / behind text) table on save turned it into an inline table; its floating
  placement is now kept. Unedited saves stay byte-identical.)*

- **줄 간격 0% 를 0 으로 조판한다 (#557).** HWPX 머리말이 명시한 퍼센트 0 을 엔진은 「값 없음」으로 보고 160% 로 조판했다.
  한글은 0% 그대로 다음 줄을 같은 자리에 놓는다(출처 줄 · 빈 줄에 쓰인다). 칸 안 0% 문단은 줄 상자 하나를 차지한다(한글 저장과 같다).
  `.hwp` 경로는 그대로다.
  *(EN — Fixed: an explicit 0% line spacing in an HWPX header now lays out as 0% — the next line starts at the same spot, as in
  Hangul — instead of the 160% default. A 0% paragraph in a table cell still takes one line box. `.hwp` is unchanged.)*

- **퍼센트 줄 간격 문단에서 그림 · 개체가 줄 높이를 정하면, 줄 간격을 글자 크기 기준으로 더한다 (#556).** 엔진은 줄 높이 전체에
  비율을 곱해, 큰 그림이 있는 줄 뒤가 크게 벌어졌다(148% 줄의 29,196 높이 그림 → 엔진 43,210 · 한글 29,916). 한글이 저장한 줄은
  간격 = (비율 − 1) × 그 줄의 글자 크기다(공개 코퍼스 28줄 모두). 칸 안 마지막 줄의 행간 빼기도 같은 규칙이다. 그런 줄이 있는 문서는
  쪽 나눔이 달라진다. 다른 줄 간격 종류(고정 · 최소 · 줄 사이)는 그대로다.
  *(EN — Fixed: a percent-spaced line whose height an inline picture or object sets now advances its height + (ratio − 1) × font
  size, as Hangul stores it, instead of height × ratio. Documents with such lines paginate differently.)*

- **HWPX 빈 문단의 줄 높이를 그 문단 글자 크기로 잡는다.** 한글이 저장한 빈 문단은 대부분 자기 닫힘 런 `<hp:run charPrIDRef="N"/>`
  하나뿐인데, 파서가 이것을 런으로 만들지 않아 빈 줄이 늘 기본 10pt 높이였다. 이제 그 런의 글자 모양으로 잰다(열고 닫는 꼴 · `.hwp`
  와 같다). 공개 코퍼스에서 저장 줄이 있는 빈 문단 1,364개 모두 한글의 줄 높이가 그 글자 크기와 같다. 빈 줄이 많은 문서는 쪽 나눔이
  달라진다: 한컴으로 만든 PDF 와 짝지은 28쌍(쪽 수를 비교할 수 있는 26쌍) 중 쪽 수가 맞는 쌍이 10 → 12. 저장 줄
  오라클(`corpus/typeset-oracle.json`)은 이 수정으로 네 문서의 쪽 수가 바뀌어 다시 만들었다(근거는 그 커밋 본문).
  **편집 결과도 달라진다.** 빈 HWPX 문단이나 빈 칸에 글을 넣으면, 이제 이웃 문단이나 기본 글자 모양이 아니라 그 문단 · 칸
  **자기 글자 모양**을 받는다. `.hwp` 와 같아졌고, `docs/INTENT-SCHEMA.md` 의 기준 run 규칙(문단은 자기 첫 run, 칸은 첫 문단의
  첫 run)대로이며, 한글에서 빈 줄에 타자할 때와 같다. 그래서 글자 크기가 작은 간격용 빈 칸(예: 5pt 빈 행)을 채우면 그 크기의
  글이 된다 — 그런 칸을 채울 때는 글자 모양을 함께 정한다.
  *(EN — Fixed: HWPX blank paragraphs whose only run is self-closing (`<hp:run charPrIDRef="N"/>`, the usual Hancom form) were sized at
  the 10pt default; they now take that run's character size, like the paired form and `.hwp`. Pagination of blank-heavy documents
  changes: page-count matches against 28 Hancom-made PDFs (26 comparable) go from 10 to 12. The stored-layout oracle baseline was
  regenerated. Editing changes too: text typed into a blank HWPX paragraph or empty cell now takes that paragraph's / cell's own
  character shape (as `.hwp` and the INTENT-SCHEMA base-run rule), not a neighbour's or the default — filling a small spacer cell
  (e.g. a 5pt blank row) yields 5pt text unless a shape is given.)*
- **`auto-hwp view` · `verify-convert` 가 여러 쪽을 한 HTML 에 넣을 때 둘째 쪽부터 내용 일부가 잘려 보이던 것을 고쳤다.**
  rhwp 의 쪽 SVG 는 잘라내기(`cell-clip-N` · `body-clip-N`) · 무늬 · 화살표 id 를 쪽마다 1부터 다시 매긴다. 한 HTML 안에서는 id 이름공간이
  하나라 뒤쪽 쪽의 `url(#cell-clip-1)` 이 1쪽의 잘라내기 사각형을 가리켜, 그 범위 밖의 머리 줄 · 상자가 보이지 않았다. 이제 쪽마다(그리고
  `verify-convert` 의 두 열마다) id 범위를 나눈다. `view` 는 문서를 한 번만 파싱해 모든 쪽을 그린다. CLI 전용 — Rust 워크스페이스는 별도
  릴리스가 없고 npm 패키지에는 영향이 없다.
  *(EN — Fixed: `auto-hwp view` / `verify-convert` inlined every page SVG into one HTML document while rhwp restarts clip/pattern/marker
  ids per page, so later pages resolved `url(#cell-clip-N)` to page 1's clip rect and lost content. Ids are now scoped per page (and per
  column); `view` parses the document once. CLI only; no npm package change.)*
- **자체 조판(SVG · PDF)에 쪽 번호가 빠지거나 틀리던 것을 고쳤다.** 한컴이 「- N -」을 찍는 11문서 중 우리는 1문서에만 찍었다.
  - HWPX: `<hp:pageNum>`(쪽 번호 위치) · `<hp:newNum numType="PAGE">`(새 번호로 시작) · `<hp:pageHiding hidePageNum="1">`(현재 쪽만
    감추기)를 읽는다.
  - HWP5: 문서 전체가 자체 엄격 파서로 읽혀야만 쪽 번호를 붙이던 조건을 「쪽 번호 전용 자체 추출」로 바꿨다. 쪽 번호와 무관한 레코드
    (글머리표 확장 · 그림 채우기 등) 때문에 빠지던 문서에도 붙는다.
  - 새 번호 · 감추기는 그 제어가 **놓인 쪽**에서 효력을 낸다(한컴 규칙: 감춘 쪽도 번호는 센다). 쪽 나눔 · 본문 위치는 바뀌지 않는다.
  - 읽을 수 없거나 규칙을 확인하지 못한 꼴(모르는 위치 · 형식, 머리말 안의 제어, 앞 구역에서 이어 세는 둘째 구역 등)은 틀린 번호 대신
    그 구역의 쪽 번호를 그리지 않고, 이유를 PDF 내보내기 알림(`PdfExport.notices`, `kind: "page-number"`)과 CLI 경고로 남긴다. 알림은 그리지 못한 개체를 뜻하는
    진단(`diagnostics`)과 따로 있어, 진단을 보는 인쇄 · 검증 관문의 동작은 바뀌지 않는다.
  - 줄표가 있는 쪽 번호를 한컴처럼 띄워 찍는다(「-1-」 → 「- 1 -」, 줄표와 숫자 사이 반 칸).
  *(EN — Fixed: own-typeset SVG/PDF missed or misnumbered page numbers. HWPX page-number position / page restart / hide-on-this-page
  controls are read; HWP5 page numbers no longer depend on the whole document passing the strict parser. Restarts and hides apply on
  the page that holds the control; pagination is unchanged. Unsupported shapes turn that section's numbers off instead of guessing and
  report why (a `page-number` entry in the new report-only `PdfExport.notices`, kept apart from capability `diagnostics` so print and
  verification gates are unchanged; CLI warning). Dash-wrapped numbers are spaced like Hancom: `- 1 -`.)*

### 추가 (Added)

- **`hwp_rhwp::page_start_alignment_for_lifted` (#541).** 이미 리프트한 `.hwp` 문서(예: 구역 설정을 바꾼 것)를 `.hwp` 의 앵커 순서로
  한글이 저장한 쪽 시작과 맞댄다 — `page_start_alignment` 는 바이트에서 직접 리프트하고, `page_start_alignment_for_doc` 은 HWPX 파서의
  순서다. Rust 크레이트 전용(`rhwp` 기능, 꺼지면 `CapabilityUnavailable`).
  *(EN — Added: `hwp_rhwp::page_start_alignment_for_lifted` aligns an already-lifted `.hwp` document's page starts with the stored
  layout, in the lift's anchor order. Rust only, behind `rhwp`.)*
- **본문의 떠 있는 글상자(`rect`)를 `<hp:pos>` 자리에 그리고, 문단 기준 「자리 차지」 도형은 흐름을 민다 (#542 의 3단계).**
  떠 있는 `rect`(글 앞 · 글 뒤 · 문단 기준 위아래)는 앵커 문단이 놓인 쪽에, 가로 종이 · 쪽 · 단 · 문단 · 세로 종이 · 쪽 · 문단 기준으로
  채움 · 테두리 · 글상자 본문을 그린다 — 흐름 · 쪽 나눔은 움직이지 않는다. 어울림 · 종이/쪽 기준 위아래는 한글이 글을 좁히거나 미는
  흐름이 아직 없어 그리면 글 위에 겹치므로, 그리지 않고 알린다. 문단 기준 위아래(`TOP_AND_BOTTOM` · `PARA`) 도형은 종류와
  상관없이 [오프셋, 오프셋 + 바깥 위 + 높이 + 바깥 아래] 띠를 차지한다: 띠에 걸린 글 줄은 띠 아래로 내려가고, 빈 문단의 줄은 띠에 흡수되고,
  띠가 남은 자리에 안 들어가면 도형은 다음 쪽 맨 위로 간다. ⚠️ 이 규칙은 **같은 배치의 떠 있는 표에서 세운 규칙을 도형에 가정한 것**이다 — 공개
  코퍼스의 문단 기준 위아래 도형 표본은 1개(문서 마지막 문단이라 미는 것이 보이지 않음)뿐이다. 표는 한글이 저장한 줄 배치(lineseg)로
  서로 다른 31개 중 18개를 줄 단위로 맞춰 18개 모두 일치했고, 1개는 여러 쪽에 걸친 표라(37행 · 행 높이 합 298,147 · 저장된 `sz` 높이
  31,502) 도형 규칙과 무관하고, 12개는 대조하지 않았다(쪽에서 나뉘거나 마지막 문단). 띠가 남은 자리에 안 들어갈 때의 규칙은 표 하나의 저장 값에서 온, 저장 표본으로 확인하지 못한 가정이다(그 판단은 문단의 줄을
  놓기 전에 하므로, 호스트 글 줄이 먼저 쪽을 넘기면 도형은 그 뒤로 한 쪽 더 간다 — 역시 표본 없음). 그리기 자리의 가정 셋도 공개 표본이 없다:
  RIGHT/BOTTOM 정렬(먼 쪽에서 안으로 오프셋), `PAGE` 기준 = 본문 상자, 떠 있는 도형의 바깥 여백(상자 앞에 더함). 공개 코퍼스에서 이 규칙으로 쪽 나눔이 바뀐 문서는 없다. 그리지 못하는 떠 있는 도형(묶음 · 타원
  등 · 모르는 자리 기준 · 흐름이 없는 배치)만 `floating-shape-not-drawn` 알림으로 남는다. 아직 하지 않는 것: 종이 · 쪽 기준 위아래와 어울림의 흐름(줄 밀기 ·
  좁히기)과 그리기, 떠 있는 그림 · 표의 자리. **알려진 차이**: 겹침 순서를 따르지 않는다 — 글 앞에 채운 상자도 채움이 글자 아래에
  그려져 글을 가리지 못하고, 겹친 글상자끼리는 글이 겹쳐 보인다. 음수 오프셋(부호 없는 32비트로 쓴 값)은 이제 음수로 읽는다.
  라이브러리: `hwp_typeset::floating_flow_band` · `float_band_plan` · `FloatBand` · `FloatBandPlan`(조판 걸음과 캐럿이 함께 쓰는 계획).
  *(EN — Added: floating text-box rectangles in front of / behind the text or paragraph-relative top-and-bottom are drawn at their
  `<hp:pos>` (paper / page / column / paragraph), without moving the flow; square-wrap and paper/page-relative top-and-bottom ones
  stay undrawn and reported until their text flow exists. A paragraph-relative top-and-bottom floating shape of any kind now takes its band: text lines it overlaps go below it,
  an empty host line is absorbed, and a band that does not fit moves to the next page top. The rule is ASSUMED for shapes
  from Hangul's stored line layout of the same placement on tables (31 distinct tables: 18 checked line by line, all agree; 1
  runs over several pages and does not bear on shapes; 12 unchecked — the corpus has one such shape, on a last paragraph); the next-page
  rule rests on one table sample. Drawing assumes, without a public sample, RIGHT/BOTTOM offsets measured inward, `PAGE` = the body box
  and outer margins added before the box. No
  public document paginates differently. Undrawable floating shapes still raise `floating-shape-not-drawn`. Not yet: paper/page-relative
  top-and-bottom and square wrap flow, floating pictures/tables. Known difference: z-order is not followed (a filled box in front of
  the text does not hide it). Negative offsets written as unsigned 32-bit now read negative. Library: `hwp_typeset::floating_flow_band`,
  `float_band_plan`, `FloatBand`, `FloatBandPlan`.)*

- **본문의 글자처럼 취급 글상자(`rect`)를 자체 조판 · 쪽 SVG · PDF 에 그린다 (#558, #542 의 2단계).** 채움 · 테두리 · 글상자 본문
  (세로 정렬)을 그린다. 글자처럼 취급 도형은 모든 종류가 줄 자리를 갖는다 — 한글이 저장한 호스트 줄 높이가 도형 높이다(공개 코퍼스
  21줄 모두). 그런 도형이 있는 문서는 쪽 나눔이 달라진다. 아직 그리지 않는 도형(묶음 개체 · 타원 등 · 떠 있는 도형 · 본문에 표가 든
  글상자)은 PDF 알림 `text-box`(`PdfExport.notices`, 쪽마다 이유별 한 건)와 CLI 경고 한 줄로 알린다. 알림 범위는 **본문 문단의
  도형**이다 — 표 칸 안의 도형과 글상자 본문 안의 떠 있는 도형은 아직 알림 없이 빠지고, 웹(wasm) PDF 내보내기는 알림을 넘기지 않는다.
  편집기 캐럿은 도형 뒤 글자도 모델 글자 번호로 짚는다(여러 줄 문단 포함). 라이브러리: `hwp_typeset::inline_object_slot`(어떤 인라인이 줄 칸을
  갖는지 — `layout_paragraph` 와 캐럿이 함께 쓰는 규칙)을 공개한다.
  *(EN — Added: inline (treat-as-char) text-box rectangles are drawn — fill, outline and body with its vertical alignment. Every
  inline shape now takes its line space, as Hangul stores it, so such documents paginate differently. Shapes of body paragraphs
  that are not drawn yet are reported as `text-box` notices and one CLI warning; shapes inside table cells or floating inside a
  text box are still dropped without a notice, and the wasm PDF export does not pass notices on. `hwp_typeset::inline_object_slot` is
  now public — the one rule for which inline takes a line slot.)*

- **`auto-hwp layout-check --page-starts` — 쪽이 어디서 시작하는지를 파일에 저장된 줄 배치와 맞댄다 (#559).** 쪽 수는 우연히 맞을 수 있다(여기서
  한 쪽 더, 저기서 한 쪽 덜). 본문 줄이 이어지는 자리마다 「저장 배치가 여기서 쪽을 넘기는가 · 우리도 넘기는가」를 보고, 같은 줄에서 넘긴 수 ·
  최대 어긋남(쪽) · 처음 어긋난 저장 쪽을 낸다(`--json` 이면 파일마다 JSON, 한 파일이면 어긋난 자리 목록). 저장 쪽 나눔은 쪽 나누기 ·
  구역 나누기, 본문 위쪽으로 되돌아간 줄 위치, 남은 높이에 안 들어가는 표로 센다 — 쪽을 넘는 표는 양쪽 다 한 번으로 센다. 다단 문서는
  재지 않는다. 라이브러리: `hwp_rhwp::page_start_alignment(_for_doc)` · `hwp_typeset::block_line_pages`(`--features rhwp`).
  *(EN — Added: `layout-check --page-starts` compares where pages start in our flow with the layout stored in the file
  (page-break events per body line: matched breaks, largest drift in pages, first drifting stored page). Multi-column documents are
  skipped. Library: `hwp_rhwp::page_start_alignment(_for_doc)`, `hwp_typeset::block_line_pages`.)*

- **`hwp_rhwp::scope_svg_ids(svg, prefix)` · `hwp_rhwp::render_document_svgs(bytes, scope)`.** 앞의 것은 조각이 정의한 id 와 태그 안 참조
  (`url(#X)` · `href="#X"` · `xlink:href="#X"`)에만 접두를 붙인다(정의 안 된 참조 · data URI · `data-id` · 글자 데이터는 그대로). 뒤의 것은
  한 번 파싱으로 모든 쪽을 그려 `{scope}p{N}-` 로 범위를 나눈다(`--features rhwp`, 패닉은 오류로 바뀐다). 여러 쪽 SVG 를 한 문서에 넣는 호스트
  (예: MCP 로 쪽을 이어 붙이는 경우)는 이 둘 중 하나를 거치면 같은 충돌을 피한다. Rust 크레이트 공개 함수 — crates.io 발행은 없다.
  *(EN — Added: `scope_svg_ids` prefixes ids a fragment defines and their in-tag references; `render_document_svgs` renders every page
  from one parse with per-page id scopes. Use either when inlining several page SVGs into one document.)*
- **`hwp_model::document::PageNumberMark` · `Paragraph::page_number_marks`.** 쪽 번호 표지(보이기 시작 · 새 번호 · 이 쪽 감추기)를
  제어가 놓인 문단(본문 · 표 칸)에 담는다. 기본은 빈 목록이라 기존 문서 · 직렬화 결과는 그대로다. HWPX 저장은 원본 제어를 바이트 그대로
  남기고, JSX 투영은 이 필드를 싣지 않는다(쪽 나누기 · 표 앵커와 같은 부류). Rust 크레이트 공개 타입 — crates.io 발행은 없다.
  *(EN — Added: page-number marks on the paragraph that holds the control; empty by default. Not carried by the JSX projection.)*
- **`hwp_hwp5::OwnHwp5Parser::page_numbers(bytes)`.** 쪽 번호 제어만 읽는 자체 추출. 받는 자리는 최상위 문단과 그 문단이 품은 표의 칸
  두 가지이고, 그 밖의 자리 · 값은 그 구역을 끄고 이유를 남긴다. 오류는 문서를 받지 않을 때(배포용 · 암호 문서, 한도 초과, 구역 번호
  불연속, CFB · 압축 · 레코드를 엄격하게 읽지 못함)이고, 그때는 번호가 없는 첫 구역 하나에만 이유를 단다(문서 단위 알림 한 건).
  *(EN — Added: page-number-only owned HWP5 extraction; two accepted sites, anything else turns that section off with a reason.)*
- **`PageNumberFacts` · `PageNumberOff` · `Section::page_number_off` · `PlacedDoc::page_number_off`.** 쪽 번호를 켤지 끌지 정하는 한 규칙
  (`PageNumberFacts::resolve`, HWPX · HWP5 공용)과 끈 이유. Rust 크레이트 공개 타입 — crates.io 발행은 없다.
  *(EN — Added: one shared on/off rule for page numbers and the reason a section's numbers are off.)*
- **고정 높이 칸에 들어가지 않아 그리지 않은 내용을 알린다 (#534).** 칸 높이가 고정된 표에서 내용이 칸보다 길면 엔진은 칸 아래로 넘친
  줄 · 중첩 표를 그리지 않는다(쪽 수 · 칸 크기는 그대로). 이제 그 사실이 남는다: `auto-hwp export-pdf` 가 쪽마다 경고 한 줄
  (`cell-text-clipped`)을 내고, PDF 내보내기 알림(`PdfExport.notices`, 진단과 따로 — 인쇄 · 검증 관문은 그대로)에 같은 이름의 항목이 생기며, `--visual-regions` 증거가 schema 5 가 되어 쪽마다
  `clipped_cell_text`(칸 상자 · 그리지 않은 줄 수 · 중첩 표 수 — 글자 · 칸 주소는 싣지 않는다)를 싣는다. 쪽보다 긴 칸을 나눠 다음 쪽으로
  이어 그리는 행은 거기서 그려지므로 세지 않는다. 칸 아래로 넘친 빈 줄도 잃은 것이 없으므로 세지 않는다. `scripts/pdf-visual-check.py` 는 schema 5 만 받고 이 목록을 개수로만 보고한다(점수에 넣지 않는다).
  schema 4 증거를 읽던 도구는 새 필드를 받아들이도록 고쳐야 한다. Rust 쪽은 `PlacedPage.clipped_cells`(`PlacedClippedCell`) ·
  `PdfPageVisualEvidence.clipped_cell_text` 가 늘었다. CLI · Rust 크레이트 전용 — npm 패키지에는 영향이 없다.
  *(EN — Added: content left undrawn because it did not fit a fixed-height table cell is now reported — a per-page `cell-text-clipped`
  CLI warning and report-only PDF export notice (not a capability diagnostic), and `--visual-regions` schema 5 with a content-free per-page `clipped_cell_text` list (cell box,
  undrawn line and nested-table counts). A row continued on the next page and blank overflow lines are not included. The comparator accepts only schema 5 and
  reports the list as counts, never scores. CLI and Rust crates only; no npm package change.)*

---

## [0.0.22] — 2026-11-05

4패키지(`@auto-hwp/engine` · `editor-core` · `ai-protocol` · `react`) lockstep. 파괴 변경 없음.

### 추가 (Added)

- **주소로 캐럿 지정 · 편집 가능 자리 이동 (#507)** — `WorkspaceHandle.focusCell(addr, offset?)` · `focusParagraph(addr, offset?)` ·
  `focusNext(direction?, { wrap? })`가 `Promise<boolean>`을 반환한다. 정책이 허용하고 기하 · 쪽 준비가 성공한 뒤 캐럿을 옮겨 스크롤하고
  IME 입력 면에 포커스를 준다. 거절/실패는 기존 캐럿 · 선택을 보존한다. 중첩 칸 `path` · 칸 안 `para` · 오프셋 `"end"` 지원.
  `cellBoxes`의 선택 필드 `paragraph_blocks`로 칸 안 문단 · 중첩 표의 원래 블록 순서를 보존한다.
  `tabNavigation`(기본 끔)으로 Tab / Shift+Tab 이동을 켜고, `onTabNavigate`로 호스트 순서를 지정하거나 `null`로 막는다. IME 조합 중에는 가로채지 않는다.
  *(EN — Added: programmatic cell/paragraph caret focus and reading-order navigation, with opt-in Tab navigation, host order callbacks, nested paths,
  policy checks, scroll and IME focus. Failed focus preserves the current caret and selection.)*

---

## [0.0.21] — 2026-10-28

4패키지(`@auto-hwp/engine` · `editor-core` · `ai-protocol` · `react`) lockstep. 파괴 변경 없음.

### 추가 (Added)

- **편집 가능 영역 표시 — `HwpWorkspace` 의 `showEditableRegions` · `regionClass` (#511).** 호스트의 편집 정책(`editable`)이 참인 표 칸 · 빈
  문단을 엔진 오버레이 층(`.hw-region`)에 옅게 그린다(기본 끔). `true` = 칸 + 빈 문단, `"cells"` · `"emptyParagraphs"` · `"all"` 또는 그 배열로 범위를
  고른다. 순수 표시 층(`pointer-events:none`)이라 클릭 · 캐럿을 막지 않고, 측정은 쪽 그림이 그려진 뒤 비동기이며 문서(`refreshToken`) · 정책이 바뀌면
  다시 잰다(낡은 결과는 버림, 결과 전에는 이전 영역 유지). `regionClass(region)` 으로 영역마다 클래스를 덧붙이거나 `null` 로 그리지 않는다. 색은 CSS
  변수 `--hw-region-*`. 어댑터에 선택 메서드 `cellBoxes(page)` 가 더해졌다 — 그 쪽에 놓인 모든 칸(중첩 표 포함)의 주소 · 칸 글 · own-render px
  사각형(`WasmAdapter` · `@auto-hwp/engine` `HwpDoc.cellBoxes`; `TauriAdapter` 는 생략 → 칸 표시만 빠진다).
  *(EN — Added: `showEditableRegions` / `regionClass` on `HwpWorkspace` draw the cells and empty paragraphs your `editable` policy allows in an engine
  overlay layer; pointer-events:none, async, versioned. New optional adapter method `cellBoxes(page)`.)*

---

## [0.0.20] — 2026-10-27

4패키지(`@auto-hwp/engine` · `editor-core` · `ai-protocol` · `react`) lockstep. 파괴 변경 없음.

### 고침 (Fixed)

- **자기 닫힘 `<hp:run/>` 만 있는 빈 문단이 편집 불가(`editable:false`)로 읽히던 것을 고쳤다 (#506).** 한컴이 빈 간격 문단에 쓰는
  `<hp:run charPrIDRef="40"/>` 를 HWPX 파서가 구조 자식으로 보아 그 문단을 non-simple 로 만들었고, `hitTest` 가 `editable:false` 로 답해
  눌러도 글 캐럿이 서지 않았다. 이제 빈 런은 구조가 아니다 — 런은 만들지 않으므로 조판 · 쪽 수는 그대로다. 진짜 구조(`<hp:ctrl/>` ·
  그림 · 표)는 계속 non-simple.
  *(EN — Fixed: HWPX paragraphs holding only a self-closing `<hp:run/>` (blank spacer lines) were read as non-simple and reported
  `editable:false`, so clicking them placed no caret. Empty runs are no longer treated as structure; layout is unchanged.)*

---

## [0.0.19] — 2026-10-26

4패키지(`@auto-hwp/engine` · `editor-core` · `ai-protocol` · `react`) lockstep. 글자 속성 생략값의 의미가 바뀐다(#481, 파괴 변경 — 마이그레이션은 아래) · 배치 속성 Intent 3종이 더해진다(#483).

### 파괴 변경 (Breaking)

- **`SetParagraphRuns` · `SetTableCellRuns` 의 `RunSpec` 에서 생략한 굵게 · 기울임 · 밑줄 · 취소선 · 음영은 「끔」이 아니라 바꾸는
  자리의 값을 물려받는다 (#481).** 마이그레이션: 끄려면 `false` 를, 음영을 지우려면 `highlight: null` 을 적는다. SDK 편집기(본문 ·
  칸 캐럿, 칸 안 편집기, 서식 리본, `inheritRuns`)는 이미 그렇게 보낸다. `blockRuns` 로 읽은 run 을 고쳐 되돌리는 호스트는 그대로
  동작한다(읽은 run 이 끈 속성을 `false` 로 가진다). 넣기 Intent(`InsertParagraphAt` 등)는 바뀌지 않았다.
  *(EN — On SetParagraphRuns/SetTableCellRuns an omitted bold/italic/underline/strike/highlight now keeps the replaced text's value
  instead of meaning "off". Migration: send `false` (or `highlight: null`) to turn one off — the SDK editors already do, and runs read
  with `blockRuns` already carry their `false`s. Insert intents are unchanged.)*

### 추가

- **배치 속성 Intent(#483)** — 양식을 채운 뒤 쪽 배치를 맞추려고 내보낸 XML 을 고칠 필요가 없다.
  - `SetParagraphShape` — 본문 문단 하나의 다음 문단과 함께 · 외톨이줄 보호 · 문단 앞에서 쪽 나눔 · 정렬 · 줄 간격.
    그 문단이 쓰던 문단 모양을 통째로 복제해 요청한 속성만 바꾼다(번호 · 탭 · 테두리 그대로, 같은 모양을 쓰던 다른 문단은 그대로).
  - `InsertParagraphAt.para_like` — 새 문단이 기존 본문 문단의 문단 모양 참조를 그대로 쓴다(새 paraPr 없음).
  - `SetTableProps` — 이미 있는 표(칸 안 표는 `path`)의 글자처럼 취급 · 쪽 경계 나눔(`none`/`table`/`cell`) · 제목 행 반복.
    그 세 속성만 바뀐다.
  - 편집기 레인(제안 → 커밋)과 일괄 레인(`applyIntents`, 원자 묶음 포함)이 같은 XML 을 낸다. 엔진 오류 코드에 `invalid_target` 이
    더해졌다(주소는 맞는데 문단 · 표가 아닌 대상). 조판은 아직 `keep_with_next` · `widow_orphan` 을 읽지 않는다.
  *(EN — Placement Intents: `SetParagraphShape` (keep-with-next, widow/orphan control, page break before, align, line
  spacing — on one body paragraph, cloning its original paraPr), `InsertParagraphAt.para_like` (reuse an existing
  paragraph's shape reference) and `SetTableProps` (treat-as-char, page-break `none`/`table`/`cell`, repeat header; nested
  tables via `path`). The editor and batch lanes export identical XML. New engine error code `invalid_target`.)*

### 고침

- **`RunSpec` 에서 생략한 글자 속성이 바꾸는 자리의 글자 모양을 물려받는다 (#481).** 지금까지는 「크기만」 주면 굵게가 꺼지고,
  「굵게만」 주면 크기 · 글꼴이 바뀌었다(메모리는 `null`, 파일은 헤더 첫 글자 모양의 11pt). 기준은 그 문단 · 칸에서 글자가 있는 첫
  run 이고, 없으면 §6.9 이웃 규칙을 따른다. 메모리(`blockRuns`)와 내보낸 파일이 같은 값을 가진다. 파일은 기준 run 의 원래
  `<hh:charPr>` 를 복제해 다른 속성만 고친다(장평 · 자간 · 계열별 글꼴 등은 원래 그대로, 값이 같으면 원래 id). 글자 색은 생략하면
  지금처럼 검정이다. `size_pt` · `font` 의 `null` 은 생략과 같다. 서식을 하나도 적지 않은 run 은 보이는 모양이 그대로이고, 파일은
  헤더 첫 글자 모양 대신 기준 run 의 글자 모양을 복제한다.
  *(EN — Omitted RunSpec fields now inherit the replaced text's character shape (its first text run), in memory and in the exported file
  alike: the file clones that run's own charPr and patches only what differs. Color left out stays black; `null` size/font = omitted.)*

---

## [0.0.18] — 2026-10-23

### 추가

- **작업 공간 핸들(#482)** — `HwpWorkspace` 의 `handleRef` 가 마운트된 동안 같은 객체인 `WorkspaceHandle` 을 준다:
  `getZoom` · `setZoom`(정확한 배율) · `fit("width" | "page")` · `getPage` · `scrollToPage` · `undo` · `redo` · `canUndo` · `canRedo` ·
  `toggleStyle`(⌘B/⌘I/⌘U 와 같은 레인) · `getSelectionFormat` · `subscribe`(zoom · page · history · selection, 확정 뒤 한 번).
  사이드 패널 api 에도 `handle` 로 실린다. 자기 크롬을 그리는 호스트가 숨은 DOM 을 읽거나 단축키를 흉내 낼 필요가 없다.
  *(EN — `handleRef` gives a `WorkspaceHandle` that keeps its identity while mounted: zoom · fit · page · undo/redo · style toggles ·
  selection format · `subscribe`, so a host can draw its own chrome without reading hidden DOM or synthesizing shortcuts.)*
- **`chrome` prop(#482)** — `{ toolbar, outline, statusBar }` 를 `false` 로 주면 그 크롬을 그리지 않는다(기본 전부 켬).
  *(EN — `chrome={{ toolbar, outline, statusBar }}`: `false` stops drawing that chrome; all shown by default.)*
- **선택 서식(#482)** — `WorkspaceDesignSelection.format` 에 `underline` · `highlight`(글자 배경) · `mixed`(run 마다 다른 필드)가 붙는다
  (타입은 선택 필드 — 객체를 직접 만드는 호스트 코드는 그대로 컴파일된다).
  *(EN — the selection format also reports `underline`, `highlight` (character shade) and `mixed`; the new fields are optional.)*
- **`HwpPageView` 핸들(#482)** — `handleRef` 로 `scrollToPage(page)` · `getPageSize(page)`.
  *(EN — `HwpPageView` `handleRef`: `scrollToPage(page)` · `getPageSize(page)`.)*
- **`onReady` · `useWorkspaceState`(#482)** — `onReady(handle)` 는 마운트마다 한 번 같은 핸들로 불린다(`onReady={setHandle}` 처럼 핸들을
  상태에 받는 호스트용 — 렌더마다 새 함수여도, StrictMode 개발 모드에서도 한 번). react 층 훅 `useWorkspaceState(handle)` 는
  `{ zoom, page, pageCount, canUndo, canRedo, format }` 을 주고, 보이는 값이 바뀔 때만 그 컴포넌트를 다시 그린다.
  *(EN — `onReady(handle)` fires once per mount with the same handle; the React-layer hook `useWorkspaceState(handle)` returns
  `{ zoom, page, pageCount, canUndo, canRedo, format }` and re-renders only when a shown value changes.)*

### 고침

- `jumpToPage`(문서 구조 · 사이드 패널)가 문서 전체에서 쪽을 찾아, 같은 화면에 쪽 보기가 하나 더 있으면 그쪽을 스크롤할 수 있었다 —
  이제 그 작업 공간 캔버스 안에서만 찾는다(#482).
  *(EN — `jumpToPage` now scrolls only its own workspace canvas, not another page view on the same screen.)*
- 문서를 연 직후 상태 막대의 지금 쪽이 마지막 쪽(「8 / 8쪽」)으로 보이던 것 — 쪽이 배치되기 전에 한 번만 계산했다.
  쪽 열의 크기가 바뀔 때도 다시 계산한다(#482).
  *(EN — right after opening, the status bar showed the last page as current; the page is now recomputed when the page column resizes.)*

---

## [0.0.17] — 2026-10-14

4패키지(`@auto-hwp/engine` · `editor-core` · `ai-protocol` · `react`) lockstep 패치. HWP5(`.hwp`) 문서를 HWPX 로 내보낼 때 생기던
배치 오류 두 건을 고쳤다 — 문단 여백 · 간격이 두 배로 나가던 문제(#466)와 글 앞/뒤로 띄운 표가 본문 줄로 들어가 쪽이 늘던 문제(#467).
Intent · SDK 표면은 그대로다(필드 추가 · 변경 없음).

### 고침

- **HWP5 문단 여백 · 들여쓰기 · 문단 위/아래 간격 · 비-퍼센트 줄 간격이 HWPX 에서 2배로 나가던 문제 (#466).** HWP5 `ParaShape` 는 이
  값들을 HWPUNIT 의 2배로 저장하는데, 읽기 단계가 HWPX 입력만 반으로 줄여 `.hwp` 문서는 IR 에 2배 값이 들어갔고 내보내기가 그 값을
  `hp:case` 에 그대로 썼다(한컴독스에서 별지 서식 날짜 줄이 한 글자씩 꺾임). 이제 출처와 상관없이 IR 은 HWPUNIT 이다. 퍼센트 줄 간격은
  그대로다. 편집으로 합성한 문단 모양도 줄 간격 **종류**(고정 · 최소 · 여백만)를 보존한다 — 전에는 값이 있으면 늘 `PERCENT` 로 써서
  고정 1560 이 「1560%」가 될 수 있었다.
  *(EN — HWP5 paragraph margins, indent, spacing before/after and non-percent line spacing are stored at 2× HWPUNIT; they are now
  halved for every source, so HWP5 → HWPX no longer doubles them. Synthesized paraPr keeps the line-spacing type instead of forcing PERCENT.)*
- **글 앞/뒤로 띄운 표의 배치를 HWPX 내보내기에 보존 (#467).** 내보내기가 모든 표를 `treatAsChar="1"` · `TOP_AND_BOTTOM` · 오프셋 0 으로
  써서, 띄운 직인 상자(기안문 별지 제1호서식) 같은 표가 본문 칸 안의 한 줄로 들어가 빈 둘째 쪽이 생겼다. 이제 글 앞으로 · 글 뒤로 띄운
  표는 `zOrder` · `textWrap` · `<hp:pos>`(기준 · 정렬 · 오프셋)를 원본대로 쓴다(한컴독스 실측 1쪽 = 원본). 그 밖의 표 출력은 바이트 그대로다.
  *(EN — Tables floating in front of / behind text now keep their `zOrder`, `textWrap` and `<hp:pos>` offsets in HWPX export instead of
  being emitted inline, which had pushed content onto an extra page. Other tables are emitted byte-identically.)*

---

## [0.0.16] — 2026-10-10

4패키지(`@auto-hwp/engine` · `editor-core` · `ai-protocol` · `react`) lockstep 패치. 표 행 붙이기 · 넣기 뒤 HWPX 내보내기가 표를 통째로
다시 만들던 문제(#457)를 고쳤다 — 원본 행 높이 · 세로 병합 · 표 제목 · 점선 유지. Intent 표면은 그대로다(필드 추가 · 변경 없음) —
`TableAppendRow` 의 병합 늘림 · `TableInsertRows` 의 가로지르는 병합 늘림은 아래 「바뀜」.

### 바뀜

- **`TableAppendRow` — 마지막 행을 덮는 세로 병합은 붙인 행까지 늘어난다 (#457).** 반복 행 묶음 왼쪽에 세로로 병합한 묶음 제목 칸
  (예: 「정부/공공기관 창업지원사업 수료 이력*」)처럼 마지막 행에서 끝나는 병합은 `rowSpan` 이 늘어 새 행을 덮는다. 전에는 그 열에 빈
  칸을 새로 만들어 묶음 제목 아래가 갈라졌다. 기본 동작이다(끄는 옵션 없음). 새 행은 마지막 행의 칸을 그대로 본뜬다 — 열 구성 ·
  테두리 · 음영 · 대각선 · 칸 모양 · 행 높이(글은 비움).
  *(EN — `TableAppendRow` now extends a vertical merge that covers the last row over the new row instead of creating a blank
  cell under it; the new row replicates the last row's cells — layout, borders, shade, diagonal, cell shape, height — with empty text.)*
- **`TableInsertRows` — 넣는 자리를 가로지르는 세로 병합은 새 행까지 늘어난다 (#457).** 그 열에는 새 칸을 만들지 않는다(전에는 병합과
  겹친 칸이 생겼다). 새 칸은 바로 위 행(맨 위에 넣으면 첫 행) 칸의 모양 · 높이를 따른다. `cols` 칸 계약은 그대로다 — 위 행에서 끝나기만
  하는 병합은 늘리지 않는다.
  *(EN — `TableInsertRows` extends a vertical merge crossing the insertion row over the new rows (no overlapping cell);
  new cells borrow the look and height of the cell above. The `cols`-cells contract is unchanged.)*

### 고침

- **행을 붙이거나 넣은 표를 HWPX 로 내보내면 표가 통째로 다시 만들어지던 문제 (#457).** `TableAppendRow` · `TableInsertRows` 뒤 내보내기가
  #442 구조 경로를 타지 않아 표 전체를 새로 썼다 — 원본 행 높이가 22pt 대체값으로 바뀌고(한/글 실측 47.5→31.5pt 등), 표 제목
  (`<hp:caption>`)이 사라지고, 붙인 행 위 선이 원본 점선 대신 실선이 됐다. 그 뒤 붙인 행을 지워도 바뀐 높이가 남았다. 이제 원본 칸
  `<hp:tc>` · 표 제목 · 바깥 속성은 바이트 그대로 두고, 새 칸은 기준 칸의 `<hp:tc>` 를 복제하며(높이 · 테두리 포함), 표 · 병합 칸의
  높이는 **원본 값 ± 붙이거나 지운 행 높이**로 쓴다. 붙이기 → 지우기 왕복(같은 세션, 저장 → 다시 열기 둘 다)은 원본 표 XML 과 같다.
  행 지우기(#442)도 표 높이를 원본 기준으로 고치고, 옮기기만 한 칸은 다시 만들지 않는다(파서가 채운 음영으로 칸 테두리 채우기를
  합성 채우기로 바꾸던 것 — 점선 등 — 도 함께 막힘).
  *(EN — Exporting a table after `TableAppendRow`/`TableInsertRows` no longer re-emits the whole table (row heights reset to a
  22pt fallback, caption lost, dotted lines turned solid). Original cells, the caption and outer props stay byte-verbatim; new
  cells clone their template cell's `<hp:tc>`; table/merge heights are written as original ± the rows added/removed, so
  append → delete round-trips to the original table XML.)*

---

## [0.0.15] — 2026-10-10

4패키지(`@auto-hwp/engine` · `editor-core` · `ai-protocol` · `react`) lockstep 패치. 표 편집 API — 행 지우기 · 열 넣기/지우기(#442),
넣은 표를 담는 문단 모양(#440), 표 읽기 · 넣기 옵션 빈칸(#441). Intent 는 추가만 했다(새 동사 3개 · `InsertTableAt.treat_as_char`) —
`CellSpec.text` 의 줄바꿈 처리가 바뀌었다(아래 「바뀜」).

### 추가 (Added)

- **표 행 지우기 · 열 넣기 · 열 지우기 Intent — `TableDeleteRows` · `TableInsertCols` · `TableDeleteCols` (#442, R-04).**
  `{section, index, at, count, path?}`. 지우는 범위를 가로지르는 병합은 줄고, 범위 안에서 시작한 병합은 내용을 지킨 채
  `at` 으로 옮긴다. 열 넣기/지우기는 표 너비를 그대로 두고 열 너비를 비율로 다시 나눈다. 실행취소 한 칸. HWPX 내보내기는
  원본 칸 XML 을 그대로 두고 `cellAddr` · `cellSpan` · `cellSz` · `rowCnt` · `colCnt` 만 고친다 — 표 위치(글자처럼 취급 · 정렬) ·
  칸 이름 · 세로 정렬이 남는다. 사람용 편집 동사라 AI 프롬프트 허용목록에는 넣지 않았다.
  *(EN — New `TableDeleteRows` / `TableInsertCols` / `TableDeleteCols` intents. Merges crossing a deleted range
  shrink; column edits keep the table width. The HWPX export keeps every original `<hp:tc>` and rewrites only the
  addresses, spans, sizes and row/column counts.)*

- **표 API 빈칸 (#441).** ① `InsertTableAt.treat_as_char`(선택) — `false` 면 HWPX `treatAsChar="0"` 문단 기준 표라 한/글이 행 경계에서
  쪽을 나눈다(생략 = 지금처럼 글자처럼 취급). ② `tableGrid` 칸에 `row_span` · `col_span` · `fill`(`#RRGGBB`/null) · `width`(HWPUNIT/null),
  표에 `col_widths` — 칸 음영 · 열 너비를 XML 을 직접 읽지 않고 되읽는다. ③ `docProfile` 에 `tables_truncated`(표 목록은 AI 예산 때문에
  20개에서 멈춘다), 새 `tableBlocks()` — 모든 최상위 표의 `{section, block, rows, cols}`.
  *(EN — `InsertTableAt.treat_as_char` option; `tableGrid` now reports spans, cell fill and width plus the table's
  `col_widths`; `docProfile.tables_truncated` and a new uncapped `tableBlocks()` read.)*

### 바뀜

- **`CellSpec.text` 의 줄바꿈은 칸 안 새 문단이다 (#441).** `"줄1\n줄2"` 가 칸 문단 두 개가 된다(`\r\n` 도). 전에는 한 `<hp:t>` 안에
  줄바꿈 글자로 들어가 한/글에서 줄이 나뉘지 않을 수 있었다. `InsertTableAt` · `TableInsertRows` · 리치 표 공통.
  *(EN — A line break in `CellSpec.text` now starts a new paragraph in the cell instead of a raw newline inside one run.)*

### 고침

- **`InsertTableAt` 표를 담는 문단의 문단 모양이 다른 편집에 따라 바뀌던 문제 (#440).** 담는 문단은 모양이 없어 HWPX 내보내기가
  구역의 마지막 `paraPrIDRef` 를 썼고, 넣은 자리 뒤의 표 칸을 고치면 앞 문단 모양(예: 「다음 문단과 함께」)으로 바뀌어 한/글에서 표가
  다음 쪽으로 밀렸다. 이제 담는 문단은 넣을 때 정한 **문서 기본 문단 모양(`paraPr id="0"`)** 을 쓴다(「다음 문단과 함께」 · 「쪽 나누기
  앞」 이 켜져 있으면 끈 사본). 저장 → 다시 열면 넣은 표 뒤에 담는 문단 블록이 생기는 것(#439)은 파싱한 모든 표와 같은 모델이라
  그대로 두고 문서화했다 — 빈 문단이 더 생기지 않고 쪽 수가 같음을 테스트로 고정했다.
  *(EN — The paragraph holding an `InsertTableAt` table now gets the document's default paragraph shape (paraPr 0,
  without keep-with-next / page-break-before) at insert time instead of the section's last `paraPrIDRef`, which
  changed with unrelated edits. After save → reopen the holder shows up as the table's anchor block, like every
  parsed table (#439, documented).)*

---

## [0.0.14] — 2026-10-07

4패키지(`@auto-hwp/engine` · `editor-core` · `ai-protocol` · `react`) lockstep 패치. `InsertTableAt` 새 표의 칸 서식 후속(#419 A-3). Intent 표면은 그대로다 —
새 표 칸 글의 색 기본값(이웃 색 → 기본 검정)과 칸 문단 모양이 바뀌었다(아래 「바뀜」 · 「고침」).

### 바뀜

- **`InsertTableAt` 새 표 칸 글은 이웃 문단의 글자 색을 따르지 않는다 (#431).** #419(A-3)의 「글꼴 · 크기 · 색 상속」에서
  **색을 뺐다** — 칸 글은 글꼴 · 크기만 이웃 본문을 따르고 색은 문서 기본 본문 색(검정)이다. 색 있는 제목 · 강조 줄 다음에 넣은 표가
  통째로 그 색이 되던 동작이 바뀐다. 강조(굵게 · 기울임 · 밑줄 · 취소선 · 음영)는 전처럼 따르지 않는다. 칸 색이 필요하면 표를 넣은 뒤
  `SetTableCellRuns` 의 run `color` 로 지정한다.
  *(EN — New `InsertTableAt` table cells inherit only the neighbouring body paragraph's font face and size; their text
  color is now the document's default body color (black) instead of the neighbour's color.)*

### 고침

- **`InsertTableAt` 새 표의 칸 문단이 이웃 본문 문단의 문단 모양(위 · 아래 간격)을 쓰던 문제 (#430).**
  칸 문단이 엔진 기본 문단 모양이라 HWPX 내보내기가 구역의 본문 `paraPrIDRef`(예: 위 12pt · 아래 3pt)로 썼고,
  한/글이 칸 안에서도 위 간격을 적용해 칸이 늘고 글이 아래 선에 붙었다. 이제 새 표 칸 문단은 **칸용 문단 모양**을 쓴다 —
  문서에 이미 있는 표 칸 문단 모양(간격 · 들여쓰기 · 번호 없음, 왼쪽/양쪽 정렬) 중 가장 많이 쓰인 것을 그대로 참조하고,
  없으면 위 · 아래 간격 0 · 본문과 같은 줄 간격(퍼센트, 없으면 160%)으로 하나 만든다. 문단 모양은 여전히 상속하지 않는다.
  *(EN — Cells of a table inserted with `InsertTableAt` no longer pick up the neighbouring body paragraph's
  spacing in the HWPX export; they reuse the document's own plain table-cell paragraph shape, or a synthesized
  one with zero spacing and the body's line spacing.)*

---

## [0.0.13] — 2026-10-06

호스트 앱이 서술 영역에 **사용자 표**와 **글자 음영(형광)** 을 넣을 수 있게 하는 엔진 선행 lockstep 패치 릴리스다. Intent 는 선택 필드만
늘었다(`InsertTableAt` 의 `border` · `col_widths` · `header_row`) — 파괴 변경은 없다. 새 표의 칸 글자 모양 · 머리 행 반복 기본값이
바뀌었다(아래 「변경」). 처음부터 합성한 HWPX 는 이제 내장 바탕의 작성자 · 작성일을 싣지 않는다(#421).

### 추가 (Added)

- **Intent `InsertTableAt` — 표 서식 지정(#419, additive).** `border`(`{type,width_mm,color}` — 모든 칸 변 + 외곽),
  `col_widths`(열 너비 비율 → 본문 폭으로 환산), `header_row`(머리 행 반복, 생략 = 켬 · `false` = 끔)를 선택 필드로 받는다.
  잘못된 값은 오류이고 문서는 바뀌지 않으며, 모르는 키는 거부한다.
  *(EN — `InsertTableAt` gains optional `border`, `col_widths` (ratios) and `header_row`; additive, strict.)*

### 변경 (Changed)

- **엔진: `InsertTableAt` 칸 글이 이웃 본문 문단의 글꼴 · 크기 · 색을 따른다(#419).** 전에는 엔진 기본(10pt)이라 큰 본문 사이에
  넣은 표만 작은 글씨였다. 강조(굵게 · 기울임 · 밑줄 · 취소선 · 음영)는 따르지 않는다 — 굵게는 `CellSpec.bold` 로만.
  새 표는 화면에서도 머리 행을 반복한다(HWPX 내보내기는 원래 `repeatHeader="1"` 이었다).
  *(EN — Engine: `InsertTableAt` cell text now inherits the nearest body paragraph's face/size/color (not its emphasis);
  new tables repeat their header row in the render too, matching the export.)*

### 수정 (Fixed)

- **엔진: 처음부터 합성한 HWPX(`.hwp → .hwpx` 변환 등)가 내장 바탕의 작성자 · 작성일을 싣던 문제(#421).** `content.hpf` 의
  `creator` · `lastsaveby` 가 바탕 파일을 저장한 계정 이름, `CreatedDate` · `ModifiedDate` · `date` 가 바탕을 만든 날이었다 — 변환한
  모든 문서가 같은 작성자 · 작성일을 가졌다. 이제 이 값들을 비운다(빈 `<opf:meta/>`). HWPX 입력 문서의 메타데이터는 그대로다.
  *(EN — Engine: from-scratch HWPX (e.g. `.hwp` → `.hwpx`) no longer carries the built-in template's author and dates in
  `content.hpf`; those entries are now empty. HWPX input keeps its own metadata.)*
- **엔진: `InsertTableAt` 으로 넣은 표가 `toHwpx` 에서 구역 끝으로 나가던 문제(#409).** HWPX 직렬화기의 앵커 레인이 새
  **문단**만 원본 바이트의 제자리에 끼우고, 원본 스팬이 없는 새 **표**는 구역 끝 append 로 보냈다 — 편집기에서는 제자리였지만
  내려받은 파일을 다시 열면 표가 문서 끝에 있었다(`MoveBlock` 으로 옮긴 뒤에도). 이제 새 표도 이웃 문단의 원본 스팬에 앵커한다.
  기존 표 바로 뒤에 넣은 블록은 그 표를 담은 호스트 문단 **뒤**에 앵커한다(전에는 표 앞 문단 끝에 붙어 순서가 뒤집혔다).
  *(EN — Engine: a table inserted with `InsertTableAt` (or such a table moved with `MoveBlock`) now serializes at its block
  position in `toHwpx` instead of the section end.)*
- **엔진: `blockRuns` 가 글자 배경(`highlight`)을 늘 `null` 로 돌려주던 문제(#410).** 쓰기(`RunSpec.highlight` → charPr
  `shadeColor`)와 다시 열기 파싱은 됐지만 읽기가 값을 하드코딩해 버렸다 — 값으로 되읽어 다시 저장하면 형광이 사라졌다. 이제 run
  글자 모양의 `shadeColor` 를 `#RRGGBB` 로 돌려준다(없음 · 흰색은 `null`). 원본 문서에 이미 있던 글자 음영도 읽힌다.
  *(EN — Engine: `blockRuns` now reports each run's text background (`highlight`) from its charPr `shadeColor`, so it
  round-trips with `RunSpec.highlight`.)*
- **엔진: 글자 배경(글자 음영)이 화면(SVG) · PDF 에 그려지지 않던 문제(#415).** 조판이 칸 음영만 칠하고 run 의
  `shadeColor` 는 읽지 않았다. 이제 이어진 음영 구간마다 글자 상자 뒤에 그 색 상자 하나를 기존 `PaintOp::Rect` 로 칠한다
  (칸 음영 위 · 테두리와 글자 아래). 흰색은 칠하지 않는다(바이너리 HWP 의 「음영 없음」 기본값). paint 스키마 · 조판(줄바꿈 ·
  쪽 수) 변경 없음, 글자 음영이 없는 문서는 출력 동일.
  *(EN — Engine: a run's text background (charPr `shadeColor`) is now painted behind its glyphs in SVG and PDF via the
  existing filled `PaintOp::Rect`; white counts as none; no layout change.)*
- **엔진: 표가 없는 문서에 넣은 표가 한/글에서 선 없이 나가던 문제(#417).** 새 표의 테두리를 「문서 첫 표의 borderFill」에서
  빌리는데, 표가 없으면 header 의 가장 큰 borderFill(대개 쪽 · 글자 테두리용 선없음)으로 넘어가 표와 칸 음영이 선 없이 저장됐다.
  이제 빌릴 표가 없으면 기본 표 테두리(네 변 실선 0.12 mm 검정) borderFill 을 합성해 쓰고, 칸 음영도 그것을 복제해 합성한다.
  표가 있는 문서 · 표를 내보내지 않는 편집은 출력 동일.
  *(EN — Engine: a table exported into a document that had no table now gets a synthesized thin-solid borderFill (and
  shaded cells clone it) instead of borrowing an unrelated no-line fill.)*
- **엔진: 새 표(`InsertTableAt` · `AppendRichTable`)가 HWPX 로 폭 n HWPUNIT(≈0)의 표로 나가던 문제(#419).** 모델의 열 너비
  `[1; n]` 비율을 내보내기가 실제 폭으로 썼다. 이제 새 표의 열 너비는 본문 폭을 나눈 실제 HWPUNIT 이다(화면은 그대로).
  *(EN — Engine: new tables now export real column widths spanning the text width instead of `n` HWPUNIT.)*

---

## [0.0.12] — 2026-10-06

호스트 앱(관리자 한글 편집기)에서 직접 타이핑하며 나온 입력 문제를 고치는 lockstep 패치 릴리스다. API 변경은 없다 —
조합 미리보기 배경을 바꾸는 CSS 변수 `--hw-ime-preview-bg` 가 하나 늘었을 뿐이다(기본 흰색).

### 수정 (Fixed)

- **`HwpWorkspace`: 글자 캐럿 위 Backspace / Enter 가 문단 삭제 · 빈 줄 삽입까지 함께 실행되던 문제(#401).**
  본문 클릭은 문단 선택과 글자 캐럿을 함께 세우는데, 「키보드 블록 편집」(선택 블록 위 Enter = 아래 빈 줄, ⌫ · Delete = 블록 삭제)이
  캐럿을 확인하지 않아 타이핑 중 ⌫ 가 글자 대신 문단을 지웠고, Enter 는 빈 문단을 두 개 만든 뒤 이어진 ⌫ 가 앞 문단을 지웠다.
  이제 글자 캐럿이 살아 있으면 블록 편집은 양보한다 — ⌫ 는 한 글자(맨 앞이면 앞 문단과 병합), Enter 는 문단 분리 하나다.
  *(EN — `HwpWorkspace`: with a live text caret, Backspace/Enter no longer also delete the selected paragraph / insert a blank line.)*
- **`HwpWorkspace`: 한글 조합 미리보기가 주변 글자보다 크게 보이고, 줄 중간에서는 뒤 글자와 겹쳐 보이던 문제(#403).**
  미리보기가 런의 원래 글꼴 이름(예: `휴먼명조`)을 그대로 써 설치되지 않은 글꼴 대신 브라우저 기본 글꼴로 그려졌다. 이제 캐럿 줄의
  **렌더된 글자**(페이지 SVG)에서 글꼴 · 크기 · 기준선을 가져와 같은 모양으로 그린다. 미리보기 배경은 불투명(`--hw-ime-preview-bg`,
  기본 흰색 + 파란 틴트)이라 줄 중간 조합이 뒤 글자를 가린다(확정되면 줄이 다시 흐른다).
  *(EN — `HwpWorkspace`: the IME composition preview now copies face/size/baseline from the rendered glyph on the caret line and
  has an opaque background, so it no longer looks larger than its neighbours or overlaps the text after a mid-line caret.)*
- **엔진: 밑줄 글자가 화면(SVG) · PDF 에 밑줄 없이 그려지던 문제(#405).** 조판은 글자마다 밑줄 여부를 실었지만 paint 변환이
  그 값을 버려, ⌘U 로 넣은 밑줄도 원본 문서의 밑줄도 보이지 않았다(HWPX 내보내기에는 들어갔다). 이제 이어진 밑줄 구간(사이 공백 포함)마다
  기준선 아래 선 하나를 기존 `PaintOp::Line` 으로 그린다 — paint 스키마 · 조판(쪽 수 · 줄바꿈) 변경 없음, 밑줄 없는 문서는 출력 동일.
  *(EN — Engine: underlined text now paints its rule in SVG and PDF (one `PaintOp::Line` per contiguous underlined stretch); no
  paint-schema or layout change.)*

---

## [0.0.11] — 2026-10-05

제안 확정 검증(#393)과 밑줄 단축키(#384)를 고치는 lockstep 패치 릴리스다. API 변경은 없다 — 검증 보고서 `advisories` 에
`layout-lockstep-mismatch-preexisting` 코드가 하나 늘었을 뿐이다(문자열 배열, 추가만).

### 수정 (Fixed)

- **제안 확정(`ProposeIntents` → `CommitProposal`)이 편집 전부터 있던 조판 쪽 수 불일치로 모든 편집을 막던 문제(#393).**
  검증이 편집 **전** 문서의 `place_doc` ↔ `NaiveLayout` 쪽 수 차이만으로도 `layout-lockstep-mismatch` 를 구조 실패로 넣어,
  원래 두 조판 결과가 다른 문서에서는 칸 글 한 글자 제안도 확정되지 않았다(같은 편집을 `applyIntents` 로 보내면 적용됐다).
  이제 **편집이 만든 차이**만 본다 — 편집 전 · 뒤 차이(부호 포함)가 같으면 `advisories` 에
  `layout-lockstep-mismatch-preexisting` 을 남기고 확정을 허용한다. 편집이 불일치를 새로 만들거나 크기 · 방향을 바꾸면 그대로 막는다.
  *(EN — Proposal verification now blocks only a layout-lockstep page-count mismatch the edit itself introduces or changes;
  an identical pre-existing mismatch is reported as the `layout-lockstep-mismatch-preexisting` advisory instead.)*
- **`HwpWorkspace`: ⌘U / Ctrl+U 밑줄 단축키가 동작하지 않던 문제(#384).** ⌘B · ⌘I 와 같은 규칙(살아 있는 글자 캐럿 위에서만)으로
  선택 범위를 밑줄로 토글한다. 서식 리본을 숨긴 구성(`formatSurface="inspector"`)에서도 밑줄을 넣을 수 있다.
  *(EN — `HwpWorkspace`: ⌘U / Ctrl+U now toggles underline on the caret selection, like ⌘B / ⌘I.)*

---

## [0.0.10] — 2026-10-04

0.0.9 회귀(#387)를 고치는 lockstep 패치 릴리스다. API 변경은 없다.

### 수정 (Fixed)

- **HWPX 내보내기: 새로 내보내는 문단 · run 이 값이 같은 다른 모양 id 로 바뀌던 문제(#387 — 0.0.9 회귀, #356 후속).**
  파서가 header 풀의 문단 · 글자 모양을 **값**으로 합쳐 인덱스를 매겼는데, 그 값에는 `<hh:heading>`(글머리표 · 번호 ·
  개요 수준) · `condense` · `snapToGrid` · `align@vertical` · `breakSetting`(`lineWrap` · `widowOrphan` · `keepWithNext` …) ·
  `autoSpacing` · 글자 `symMark` · `useKerning` · `<hh:shadow>` 등이 없다. 그래서 0.0.9 에서 다시 쓴 표 칸 · 나눈 꼬리 ·
  이웃 모양을 물려받은 삽입 문단이 「글머리표 ☐ + 오른쪽 정렬」 대신 「글머리표 없음 + 오른쪽 정렬」 같은 쌍둥이 id 로
  나갔다(한컴에서 선택지 앞 ☐ 가 사라짐). 이제 원본 모양은 **원래 id 마다** 따로 인덱스를 받고(`SemanticDoc::
  hwpx_pool_{para,char}_ids`), 새로 내보내는 내용은 자기 원래 id 를 그대로 쓴다. 편집하지 않은 문단의 바이트는 그대로다.
  *(EN — HWPX export: newly emitted paragraphs/runs (rebuilt table cells, split tails, inherited inserts) no longer swap
  to an equal-valued twin header id that differs in un-modeled attributes such as bullets/numbering; pool shapes are now
  keyed by their original id.)*

---

## [0.0.9] — 2026-10-03

양식 채우기 · 편집 호스트를 위한 lockstep 릴리스다. 호스트가 편집 가능 영역을 정하고(#368), 편집기 어댑터로 원자 일괄 적용 ·
측정 · 실행취소 한도를 쓸 수 있으며(#371 · #372), 연속 입력이 단어 단위로 실행취소된다(#369). HWPX 내보내기에서 새 문단의
모양 id(#356) · 나눈 꼬리의 글자 모양(#380) · 병합 뒤 남던 문단(#379)을 고쳤다.

### 추가 (Added)

- **원자적 일괄 적용 `HwpDoc.applyIntents(intents, { atomic: true })`(#371).** 묶음 전체가 실행취소 1칸이고 재조판은
  1회다. 중간에 실패하면 문서 · 실행취소 · 다시 실행 스택이 묶음 전과 같다(리비전만 앞으로 간다). 옵션 없는
  `applyIntents(intents)` 는 그대로(비원자, Intent 마다 1칸). Rust: `hwp_mcp::apply_intents_with` · `EditSession::begin_group`.
  *(EN — atomic, single-undo-unit batches; the option-less call is unchanged.)*
- **어댑터 기능 대등성(#371).** `EngineAdapter` 에 선택 메서드 `applyIntents`(원자 · 재조판 1회) · `tableCellFits` ·
  `pageUsage` · `setUndoLimits` · `undoStats` 와 `toHwpx(options?)` 를 더했고 `WasmAdapter` 가 구현한다. 편집기를 쓰는
  호스트가 같은 문서를 채우기용 `HwpDoc` 으로 한 번 더 열 필요가 없다. `DocSession` 에 `cellFits` · `pageUsage` ·
  `setUndoLimits` 가 생겼다.
  *(EN — adapter parity: batch/measurement/undo-limit methods and `toHwpx(options)` on `EngineAdapter`/`WasmAdapter`.)*
- **실행취소 메모리 설정(#372).** `HwpDoc.setUndoLimits(depth, budgetBytes)` · `undoStats()`. 줄이면 오래된 스냅숏부터
  즉시 버린다. 기본값(50개 · 128MiB)은 그대로다.
  *(EN — host-settable engine undo depth/byte budget and stats.)*

- **호스트가 정하는 편집 가능 영역 + Intent 거부 훅(#368).** `HwpWorkspace` 의 `editable(target)` · `onBeforeApply(intents)`
  (headless: `createEditorCore(adapter, { session: { editPolicy } })` · `core.setEditPolicy`). 대상은 `cell` · `paragraph` ·
  `block` · `document` 로 타입이 있다. 읽기 전용 대상에는 캐럿이 놓이지 않고 살아 있던 캐럿도 해제된다(다음 글자가 이전
  칸으로 새지 않는다). 칸 · 문단 편집기가 열리지 않고, 열 너비 · 행 높이 · 여백 · 그림 손잡이가 숨는다. 정책에 걸린
  Intent 는 엔진에 닿기 전에 `EditVetoedError`(`code: "edit_vetoed"`)로 거절되고 실행취소 스택은 그대로다 — 화면에는
  실패가 아니라 「읽기 전용」 안내가 뜬다. 판정이 바뀌면 `core.invalidateEditability()`. 찾아 바꾸기 · 제안 커밋도 같은 정책을 탄다.
  *(EN — host-defined editable regions + intent veto: read-only targets get no caret, no editor, no structural handles,
  and their Intents are refused before reaching the engine.)*

### 변경 (Changed)

- **`DocSession.applyBatch` 가 어댑터의 원자 일괄 경로를 쓴다(#371).** `WasmAdapter` 에서는 묶음마다 엔진 호출 ·
  재조판 · 스냅숏이 1개다(전에는 Intent 수만큼). 실패하면 엔진이 되돌리므로 JS 쪽 되감기가 없다. `applyIntents` 가
  없는 어댑터(TauriAdapter 등)는 예전 경로(하나씩 + 실패 시 되감기)를 그대로 쓴다.
  *(EN — `applyBatch` uses the adapter's atomic batch lane when available: one engine call/reflow/snapshot per batch.)*
- **연속 입력이 단어 단위로 실행취소된다(#369).** 같은 칸 · 문단에 이어서 친 글자는 한 실행취소 단계로 묶이고, 공백으로
  시작하는 새 단어 · 캐럿 이동 · 다른 편집 · 1초 넘는 멈춤에서 새 단계가 시작된다(「ab c」 → ⌘Z 1회에 「 c」, 2회에
  「ab」). 엔진에서도 한 단계 = 스냅숏 1개다. 호스트는 `applyBatch(intents, { coalesceKey })` 와 `TypingCoalescer` 로 같은
  묶음을 쓸 수 있고, `createEditorCore(adapter, { session: { coalesceWindowMs } })` 로 멈춤 기준을 바꾼다.
  *(EN — consecutive typing undoes word by word instead of keystroke by keystroke.)*

### 수정 (Fixed)

- **새 문단의 문단 · 글자 모양 id 를 원래 것으로 내보낸다(#356).** HWPX 를 열어 새로 내보내는 문단(`SplitParagraph` 꼬리,
  이웃 모양을 물려받는 `InsertParagraphAt`, 다시 쓴 칸 문단 · 늘린 행)의 `paraPrIDRef` 가 그 구역의 마지막 값으로, run 의
  `charPrIDRef` 가 기본 글자 모양으로 떨어져 한컴에서 정렬 · 줄 간격 · 글자 모양이 달라 보였다. 이제 같은 값을 가진 원래
  header id 를 쓴다. 편집하지 않은 문단의 바이트는 그대로다.
  *(EN — newly emitted paragraphs/runs keep their original paraPr/charPr ids instead of the section's last/default ones.)*
- **`SplitParagraph` 꼬리 문단의 글자 모양(굵게 · 색)이 내보내기에서 사라지지 않는다(#380).**
  *(EN — the tail of a split paragraph keeps its bold/colour in HWPX export.)*
- **`MergeParagraph` 뒤 HWPX 내보내기에 합쳐진 문단이 다시 나타나지 않는다(#379).** 합쳐져 사라진 문단이 `DeleteBlock`
  처럼 원본 스팬 묘비를 남긴다 — 다시 열면 중복 문단이 생기고 뒤 문단이 한 칸씩 밀리던 문제.
  *(EN — merged-away paragraphs no longer reappear in HWPX export.)*

### 파괴 변경 (Breaking)

- 없음. 새 API 는 전부 선택(optional)이고 옵션 없는 `HwpDoc.applyIntents(intents)` 의미는 그대로다. 동작 변화: 웹 편집기의
  ⌘Z 가 연속 입력을 글자가 아니라 단어 단위로 되돌린다(위 「변경」). (CLI 는 여전히 소스 빌드 — Rust 워크스페이스 버전 변경 없음)

*(EN — Lockstep 0.0.9: host edit policy, atomic batches/adapter parity/undo limits, word-level undo, and three HWPX
export fixes (#356, #379, #380). No breaking API changes.)*

---

## [0.0.8] — 2026-10-01

여러 구역(section)을 가진 `.hwp` 를 `.hwpx` 로 바꿀 때 한컴에서 둘째 구역이 사라지거나 표가 오른쪽 쪽 끝에서 잘리던
변환 결함 두 건을 고친 lockstep 릴리스다. 단일 구역이면서 머리말/꼬리말이 없는 변환과 HWPX 입력 왕복은 바이트 그대로다.

### 수정 (Fixed)

- **다중 구역 변환본의 `header.xml` `secCnt` 를 구역 수로 쓴다(#357).** 단일 구역 씨앗의 `secCnt="1"` 이 그대로 나가
  한컴이 둘째 구역부터 버렸다. 구역 파트를 덧붙일 때만 `<hh:head secCnt>` 를 다시 쓰고, `validate_synthesis_safety` 가
  불일치를 막는 오류로 잡는다.
  *(EN — multi-section `.hwp` → `.hwpx` conversions now declare the real section count in `header.xml`; Hancom
  no longer drops every section after the first.)*
- **본문 중간에서 다시 정의한 머리말/꼬리말이 구역 첫 문단에 중복되지 않는다(#358).** 변환기가 구역 안의 모든
  머리말/꼬리말 정의를 첫 문단에 두 벌씩, 그것도 `secPr` 와 `colPr` 사이에 끼워 한컴이 기본 여백으로 그렸다(표 오른쪽
  잘림). 구역마다 (종류 × 적용 쪽) 첫 정의만 남기고 한컴 순서(`secPr → colPr → 머리말/꼬리말`)로 넣는다. 자체 렌더의
  이중 칠도 함께 사라진다. 중간 재정의의 위치 보존 · 쪽 번호 위치 · 스텁 `linesegarray` 는 #360.
  *(EN — mid-section header/footer redefinitions are no longer duplicated into the section's first paragraph, and
  header/footer ctrls follow the column ctrl as Hancom writes them; fixes right-edge clipping in Hancom.)*

### 파괴 변경 (Breaking)

- 없음. (CLI 는 여전히 소스 빌드 — Rust 워크스페이스 버전 변경 없음)

*(EN — Lockstep 0.0.8: two `.hwp` → `.hwpx` multi-section conversion fixes (#357, #358). No API changes, no
breaking changes.)*

---

## [0.0.7] — 2026-09-30

0.0.6 발행 직후 호스트 앱의 양식 채우기에서 드러난 속도 회귀 · 넘침 · 삭제 반영 문제를 고치고, 양식을 채우는
호출자를 위한 API 네 가지(`applyIntents` · `tableCellFits` · `pageUsage` · `toHwpx({ hwpRowHeights })`)를
더한 lockstep 릴리스다. 새 API 는 모두 additive 이고 파괴 변경은 없다.

### 수정 (Fixed)

- **HWPX 내보내기가 `DeleteBlock` 을 반영한다(#342).** HWPX 원본에서 지운 문단 · 표가 `toHwpx()` 로
  다시 열면 되살아나던 문제를 고쳤다. `DeleteBlock` 이 원본 스팬을 묘비로 남기고 직렬화기가 그 바이트를
  잘라낸다(지우지 않은 블록은 바이트 동일). 표만 지우면 그 표만 품던 호스트 문단도 파일에서 빠진다(모델의
  0줄 앵커와 같은 배치). 살아 있는 표를 품은 호스트 문단을 지우는 것은 파일에서 무시되고(사용자 콘텐츠
  보존), 구역 첫 문단(`secPr`)을 지우면 쪽 설정 런이 다음 문단으로 옮겨 간다.
  *(EN — HWPX export now honors `DeleteBlock`: deleted paragraphs/tables no longer reappear on reopen;
  untouched blocks stay byte-identical.)*
- **0.0.6 조판 속도 회귀 해소(#350).** #216(글꼴 실현 레지스트리)부터 글자마다 글꼴 이름을 정규화 ·
  분류하고 진척 캐시를 문자열 SipHash 로 찾아, 문서 전체 조판이 0.0.5 보다 약 4배 느려졌다(르노 양식
  shaper 기준 3.7 → 17.4 ms). 글꼴 키를 런 × 문자군마다 한 번만 풀고, 등록 글꼴이 없으면 정규화를
  건너뛰고, 이름 분류를 메모하고, 진척 캐시를 할당 없는 2단 Fx 해시로 바꿔 2.5 ms 로 되돌렸다. 조판 결과는
  바이트 동일(게이트 · 골든 그대로). wasm 편집 1건당 29.8 → 6.4 ms(0.0.5: 5.9).
  *(EN — fixed the 0.0.6 ~4× typesetting slowdown introduced with the font registry; output unchanged.)*
- **고정 높이 칸(`noAdjust="1"`)의 넘친 글을 아래 행 위에 겹쳐 그리지 않는다(#347).** 한컴처럼 칸 경계에서
  자른다(줄 단위 — 기준선이 칸 안에 있는 줄만 그린다). SVG · PDF 공통, 예약 높이 · 쪽 수는 그대로다.
  *(EN — Overflowing text in a fixed-height table row is clipped at the cell box instead of being painted
  over the next row.)*

### 추가 (Added)

- **`HwpDoc.applyIntents(intents[])`(#350).** 편집 여러 개를 같은 op-bus 로 적용하되 문서 재조판은 끝에 한
  번만 한다(`applyIntent` 는 `pages` 를 알려 주려고 편집마다 재조판). 결과 `{kind:"Batch", applied, pages}`.
  원자적이지 않다 — 첫 실패에서 `{code:"batch_failed", message:"intent[i]: …"}` 를 던지고 앞선 편집은 남는다.
  르노 양식 133건: 한 건씩 3,960 ms(0.0.6) → 일괄 103 ms. Rust: `hwp_mcp::apply_intents(_json)`.
  *(EN — batch edits with one reflow; additive.)*
- **`HwpDoc.tableCellFits(section, block)` · `pageUsage()`(#347).** 칸별 수용량 · 넘침 신호(`CellFit`:
  칸 크기 · 글 폭 · 쓸 수 있는 높이 · 현재 내용 높이 · 줄 수 · 줄 간격 · 줄 수용량 · 줄당 한글 글자 수 ·
  `fixed` · `overflow`)와 쪽별 본문 사용 높이. 길이는 자체 렌더 px. 워커 경로에서도 부를 수 있다.
  *(EN — per-cell fit/overflow report and per-page body usage, additive.)*
- **`toHwpx({ hwpRowHeights: "exact" | "auto" })`(엔진) · `serialize_hwpx_with`(hwp-core) (#351).** 0.0.6(#275)부터
  `.hwp` 에서 온 표는 저장된 행 높이를 정확값으로 보고 `noAdjust="1"` 로 내보낸다(쪽 수 왕복 보존). 양식을
  긴 글로 채우는 호출자는 `"auto"` 로 예전처럼 `noAdjust="0"`(한컴에서 행이 자람)을 고를 수 있다. HWPX
  입력의 표는 어느 쪽이든 원래 값을 유지한다. 언제 무엇이 쓰이는지는 `packages/engine/README.md` 표.
  *(EN — export option to write `.hwp`-origin tables with `noAdjust="0"` (rows grow) instead of the 0.0.6
  default `noAdjust="1"`.)*

### 파괴 변경 (Breaking)

- 없음. `toHwpx()` 를 인자 없이 부르면 0.0.6 과 같은 결과(`hwpRowHeights: "exact"`)다. (CLI 는 여전히 소스 빌드 —
  Rust 워크스페이스 버전 변경 없음)

*(EN — Lockstep 0.0.7: fixes the 0.0.6 typesetting slowdown, clips overflow in fixed-height cells, honors
`DeleteBlock` in HWPX export, and adds `applyIntents`, `tableCellFits`, `pageUsage` and
`toHwpx({ hwpRowHeights })`. All additive; no breaking changes.)*

---

## [0.0.6] — 2026-09-30

0.0.5 이후 main 에 쌓인 조판 · 렌더 · HWP5/HWPX 정확도 수정과 진단 도구를 한 번에 발행하는 lockstep 릴리스다.
직접적인 계기는 호스트 앱의 양식 채우기에서 드러난 글자 모양 결함 두 건(#339 · #341)이다. 파괴 변경은 없다.

### 수정 (Fixed)

- **`.hwp` 글자 모양 경계 8글자 밀림(#339).** 인라인 컨트롤 뒤 글자 모양 경계를 `char_offsets` 로 찾아,
  파란 안내 문구의 앞 8글자가 검정으로 읽히던 문제를 고쳤다.
- **합성 charPr 가 굵게 · 기울임 · 색을 물려받던 문제(#341).** 칸에 새로 쓴 글이 첫 charPr 의 서식을
  상속해 전부 굵은 기울임으로 나오던 것을 막았다.
- 조판 · 렌더 정확도 다수: 표 셀 세로 여백 HWP 기본값(#283), 문단 글자 크기 strut(#285), `.hwp` 행높이
  정확값(#275), 백지 쪽 · 강제 개쪽 · 빈 줄 쪽 넘김(#306 · #310 · #316), 줄수 채점 용지 상자(#320),
  원문자 폴백(#289), 명조 번들 OFL 우선(#291), 고정폭 빈칸 줄바꿈(#248), 긴 표 칸의 쪽 넘김(#206) 등.
- 문서 열기가 오래 걸릴 때 대기 사유와 빠져나갈 길을 보여 준다(#328).

### 추가 (Added)

- `layout-check` 진단: 셀 문단 폭 자료(#293), `--pages` 쪽별 사용 높이 · 밀림 사유(#295 · #297 · #300),
  `--rendered` 저장 캐시 없는 문서 측정(#322).
- 한컴 심볼 PUA 를 표준 유니코드로 변환(#255), export-html 표 폭을 문서에서 가져옴(#252),
  결정적 폰트 실현 레지스트리(#216), PDF 의미 시각 진단(#214), AI 제안 커밋 전 검증 · 리비전 결합
  트랜잭션(#208 · #209, additive).

### 파괴 변경 (Breaking)

- 없음. (CLI 는 여전히 소스 빌드 — Rust 워크스페이스 버전 변경 없음)

*(EN — Lockstep 0.0.6: layout/render and HWP5/HWPX fidelity fixes accumulated since 0.0.5, including
the char-shape boundary shift (#339) and synthetic charPr inheriting bold/italic/color (#341). No breaking changes.)*

---

## [0.0.5] — 2026-08-13

0.0.4 이후의 additive SDK·Intent 확장과 편집 안정성 수정 릴리스다. npm 패키지 네 종을 lockstep으로
발행한다. 파괴 변경은 없다.

### 추가 (Added)

- **실험적 HWP5 텍스트 재저장 레인(공개 지원 제외).** `hwp-mcp`의 `rhwp` feature에서 원본 바이트를
  보존하는 텍스트 전용 `hwp_export_capability`/`export_hwp`를 추가했다. 구조·서식·이미지 편집은 출력
  없이 거부한다. 한/글 또는 한컴독스 실물 수용 증거가 끝나기 전에는 공식 지원 기능으로 주장하지 않는다.
- **`@auto-hwp/react` — 호스트 툴바 확장과 의존성 없는 아이콘 세트.** `toolbarItems`로 제품 고유
  액션을 전역 툴바에 넣고, SDK와 같은 글리프를 `icons` 네임스페이스로 재사용할 수 있다.
- **정밀 선택과 적용 전 고스트 프리뷰.** `@auto-hwp/editor-core`의 `rangeLabel`/`rangeText`,
  `intentGhost*`와 React `RowHeadOverlay`/`GhostPreviewOverlay`를 공개했다. 행 머리 및 Shift 범위 선택과
  제안이 덮어쓸 위치의 반투명 미리보기를 같은 주소 계약으로 제공한다.
- **PDF 미리보기 표면.** `PdfPreviewDialog`를 공개하고 데모 다운로드 경로가 저장 전에 결과를 검토할 수
  있게 했다.
- **AI 결과 진단과 문단 run 문맥.** `DocProfile`/`ParaRun`, `EditFailureReason`, 응답의 optional
  `reason`/`message`, 완결된 JSON 항목만 복구하는 `salvageJsonArrayItems`를 additive로 추가했다.

### 수정 (Fixed)

- **Vercel 배포 경로 단일화.** 모든 브랜치의 자동 Git 빌드를 끄고 Rust·wasm을 선행 생성하는 수동
  `--prebuilt` workflow만 허용해, 지원하지 않는 preview 빌드가 PR 신호를 오염시키지 않게 했다.
- **GitHub Actions 런타임.** CI·배포·발행 workflow의 checkout을 Node 24 기반 v6로 올려 Node 20
  강제 전환 경고와 향후 중단 위험을 제거했다.
- **런칭 의존성 보안.** demo worker의 `undici` 7.29.0, lab의 `nanoid` 3.3.17, Tauri UI의
  `postcss` 8.5.23을 override/lockfile에 고정하고 각 npm/pnpm audit 0건을 확인했다. Tauri는 2.11.5로
  갱신했고, GitHub 재평가에서 새로 열린 High advisory를 닫기 위해 잠금파일의 `quinn-proto`도
  0.11.15로 올렸다.
- **`DocSession.applyBatch` 원자성.** 중간 Intent가 실패하면 앞서 적용된 op까지 롤백하고 refresh하여
  “실패했는데 일부만 남는” 고아 편집을 막는다.
- **패널/편집 UX 회귀.** 패널 접기 뒤 채팅 상태를 보존하고, 탭 라벨 정렬·행/칸 선택·undo 안내와
  PDF 화면 동일 경로를 보강했다.
- **중첩 표 삭제와 즉시 undo.** 셀 안의 예시 표를 선택해 Backspace/Delete할 때 바깥 양식 표 전체가
  사라지지 않고 선택한 자식 블록만 삭제된다. 삭제 직후 다른 곳을 클릭하지 않아도 Command/Ctrl+Z가
  복구하며, 이를 위해 additive `DeleteNestedBlock` Intent와 중첩 블록 주소 DTO를 공개했다.

### 변경 (Changed)

- **공개 데모 AI 모델 GLM 5.2 → GPT-5.6 Luna(OpenRouter).** 실제 6,082-token 문맥 청구는 요청당
  약 **$0.0124**로 초기 표면 단가 추정($0.0005)이 틀렸음을 확인했다. 공개 런칭 전 Vercel 경로의
  전체 일일 기본 한도를 **400회**(IP당 20회)로 다시 켰다. Upstash 미구성 시 인스턴스별 best-effort라는
  한계도 개인정보 안내와 런칭 게이트에 공개한다.
  *(EN — the demo model moved to GPT-5.6 Luna. A real 6,082-token request billed about $0.0124,
  invalidating the earlier $0.0005 estimate; the Vercel demo now defaults to a 400-request global cap
  plus 20 per IP. Without Upstash the global counter is per-instance best effort.)*

---

## [0.0.4] — 2026-07-30

라이선스 정리 릴리스 — 코드 변경 없음(0.0.3과 기능 동일).

### 변경 (Changed)

- **라이선스 `MIT OR Apache-2.0` → `Apache-2.0` 단일화.** 루트 `LICENSE-APACHE`가 `LICENSE`로
  바뀌고 `LICENSE-MIT`은 삭제됐다. npm 패키지 4종의 `license` 필드가 `Apache-2.0`이며, **이번
  발행부터 tarball에 `LICENSE` 파일을 동봉한다**(0.0.1~0.0.3 tarball에는 라이선스 파일이 없었고
  발행 시점 라이선스 표기를 그대로 유지한다). (`5905efd`)
  *(EN — License simplified to `Apache-2.0`; starting with this release the tarballs bundle the
  `LICENSE` file. Already-published 0.0.1–0.0.3 keep the license they shipped with.)*

---

## [0.0.3] — 2026-07-30

파괴 변경 없음 — 전부 additive. 기존 마운트 코드는 무수정으로 동작한다.

### 추가 (Added)

- **`@auto-hwp/engine/cdn` 서브패스** — wasm/워커 기본 URL이 jsDelivr로, **설치된 패키지 자신의
  버전에 pin**된다(`latest` 아님 — JS↔wasm 버전 불일치 차단). 이제 wasm 파일 복사·번들러 설정
  없이 `npm i` 만으로 렌더가 뜬다. 명시 URL 지정은 오버라이드로 계속 동작. (`0756f32`)
  *(EN — new `/cdn` subpath: wasm/worker default URLs point to jsDelivr, pinned to the installed
  package's own version. Explicit URLs still override.)*
- **다운로드 진행률** — `WasmAdapter`/engine 로더에 `onProgress` 콜백(수신 바이트 기반, 단조 증가
  실측). 데모 랜딩은 idle prefetch로 샘플 클릭 시 컴파일 완료 상태. (`0756f32`)
- **`@auto-hwp/react` i18n 주입 계약(이슈 077)** — `HwpWorkspaceProps.messages`에 typed catalog
  `WorkspaceMessages`를 DeepPartial로 주입(미지정 키는 한국어 기본값 폴백). 하드코딩 한글 365건을
  카탈로그로 이관(누락 0 독립 검증), 신규 bare literal은 AST 게이트가 차단. `@auto-hwp/editor-core`
  의 사용자 노출 문구도 같은 계약. (`11bd3de`)
  *(EN — inject a typed message catalog via `messages` prop; unspecified keys fall back to Korean.)*

### 수정 (Fixed)

- **HWPX 구조 문단 텍스트 편집 개방** — 섹션 첫 문단(대개 제목)·개체 품은 문단에서 타이핑이
  거부되던 것. 파서가 문단별 편집 가능 텍스트 창(`text_zone`)을 산출하고 ops/직렬화가 그 창만
  교체(secPr·개체 런 보존, 무편집 왕복 byte-verbatim 불변). (`c8d1ffb`)
- **HWPX 명시적 쪽나누기 소실(이슈 080)** — `pageBreak` 문단·표 앞 강제 개쪽이 조판에 반영되지
  않아 정부 양식류 쪽수가 어긋나던 것 + noAdjust 표 행높이 과다 예약. bizinfo-mss 붙임1이 한컴과
  **25==25** 일치(게이트 신설). `.hwp` 경로는 구조적으로 무영향. (`1f18305`)
- **HWPX 수식 실렌더** — HWPX로 저장/재개봉 시 수식이 회색 스텁 박스로 나오던 것 → `.hwp` 쌍둥이와
  동일한 실렌더(표본 44/44). (`6b3b66f`)

### 변경 (Changed)

- **자기 호스팅 파일 목록 4→5개** — `/cdn` 도입으로 `cdn.js`가 추가됐다. 자기 호스팅(오프라인/CSP)
  구성은 EMBED-GUIDE §2.2의 갱신된 5파일 목록을 따를 것(구 4파일 목록대로면 워커 로드 404).
  *(EN — self-hosting now requires 5 files including `cdn.js`; see EMBED-GUIDE §2.2.)*

### 데모 사이트 (npm 미포함)

충실도 공개 벤치마크 `/bench`(수치+재현 커맨드, `989d03d`) · 벌크 생성 워커화(대량 배치 중 UI
비블로킹·검수 lazy, `43a9463`) · 벌크 샘플 원클릭 체험·drag&drop·키 매칭 진단·PII 고지(`b60bde9`) ·
OG/파비콘/공유 카드(`e8bc7ee`) · README 편집 루프 GIF·quickstart·비교표(`1daf003`).

---

## [0.0.2] — 2026-07-29

npm 4종 발행 완료(publish.yml dry_run→실발행, publish:safe 경유). 발행 직후 fresh 디렉토리에서
`@auto-hwp/react` **단독** `npm i` → 형제 패키지 전이 해석 → import 성공을 실측했다(0.0.1의
`file:` 의존 결함 재발 없음 — react@0.0.2 dependencies는 `^0.0.2` 실버전).

*(EN — Published 2026-07-29. Verified post-publish: standalone `npm i @auto-hwp/react` in a fresh
directory resolves sibling packages from the registry and imports cleanly.)*

### 파괴 변경 (Breaking)

- **`@auto-hwp/react` — `HwpWorkspace`가 더 이상 채팅 UI를 렌더하지 않는다.** 워크스페이스는
  **문서 표면만**(페이지·선택·오버레이·수동 편집) 소유하고, 오른쪽 패널은 호스트가 조립한다.
  새 prop `sidePanel?: (api: WorkspaceSidePanel) => ReactNode`를 주면 그 자리에 호스트 패널이
  마운트되고, 생략하면 순수 에디터(뷰어 + 수동 편집)가 된다. 우리 채팅은 제품 계약이 아니라 데모용
  참조 구현이라는 판단. — *마이그레이션*: 기존 채팅을 그대로 쓰려면
  `sidePanel={workspacePanel({ onAiRequest, isMock, notice })}` 한 줄. (`79b81dd`)
  *(EN — `HwpWorkspace` no longer renders the chat UI. It owns the document surface only; the right
  panel is a host-supplied `sidePanel` slot. Restore the old layout with `workspacePanel(...)`.)*

- **`@auto-hwp/react` — `onAiRequest` 계약 변경: 워크스페이스가 더 이상 직접 호출하지 않는다.**
  콜백은 `WorkspaceSidePanel`을 통해 패널에 **전달만** 되고, 실제 호출은 패널이 한다.
  따라서 `sidePanel`을 주지 않으면 `onAiRequest`는 **한 번도 호출되지 않는다**(예외·경고 없이 조용히).
  0.0.1에서 `onAiRequest`만 넘겨 채팅이 동작하던 호스트는 반드시 패널을 배선해야 한다. (`79b81dd`)
  *(EN — `onAiRequest` is now handed to the side panel instead of being invoked by the workspace.
  Without a `sidePanel` it is never called — silently. Wire a panel to keep AI editing.)*

- **`@auto-hwp/react` — 채팅 전용 prop `isMock` · `aiNotice` 제거.** 패널의 관심사로 이동했다.
  — *마이그레이션*: `workspacePanel({ onAiRequest, isMock, notice })`의 같은 이름 옵션으로 옮긴다
  (`aiNotice` → `notice`). (`79b81dd`)
  *(EN — Removed the chat-only `isMock`/`aiNotice` props; pass them to `workspacePanel()` instead
  (`aiNotice` is renamed `notice`).)*

### 추가 (Added)

- **`@auto-hwp/react` — 공개 패널 조립 API: `workspacePanel()` · `WorkspacePanel` ·
  `WorkspacePanelFrame`.** 프레임은 배치만 담당하는 셸로 `rail | bottom | modal | unstyled` 프리셋과
  `open` / `onOpenChange` 제어형·비제어형 상태를 지원하며, children이 임의라서 React portal로
  워크스페이스 **밖** 제품 셸에 같은 `WorkspaceSidePanel` API를 연결할 수 있다. 기존
  `chatSidePanel`은 `workspacePanel`의 별칭으로 남는다(하위호환 유지). (`00be7a7`)
  *(EN — Public panel-assembly API: `workspacePanel()`, `WorkspacePanel`, and a placement-only
  `WorkspacePanelFrame` (rail/bottom/modal/unstyled, controlled or uncontrolled). `chatSidePanel`
  stays as an alias.)*

- **`@auto-hwp/react` — 디자인 인스펙터 표면.** `DesignPanel` 컴포넌트와,
  `WorkspaceSidePanel`의 optional 확장 4종 — `designSelection`(현재 단일 선택의 종류·라벨·페이지·
  own-render px 박스·서식 스냅샷), `applyDesign(patch)`, `designFonts`, `textEditing`. 전부 optional이라
  기존 패널 구현은 손대지 않아도 된다. (`00be7a7`)
  *(EN — `DesignPanel` plus four optional `WorkspaceSidePanel` fields for a host-owned Figma-style
  inspector. All optional — existing panels keep working untouched.)*

- **`@auto-hwp/react` — 새 prop 3종.** `brand`(전역 툴바 제품 라벨),
  `preferEngineCaretEditing`(own-render SVG 위에 엔진 글리프 캐럿으로 편집 — **기본 `false`**로 기존
  계약 보존), `formatSurface: "ribbon" | "inspector"`(**기본 `"ribbon"`** — 기존 두 번째 툴바 행 유지).
  (`00be7a7`)
  *(EN — Three new props: `brand`, `preferEngineCaretEditing` (default `false`), and
  `formatSurface` (default `"ribbon"`) — both defaults preserve the 0.0.1 behaviour.)*

- **`@auto-hwp/react` — 키보드 기본기: ⌘Z/Ctrl+Z 실행취소, ⌘⇧Z·⌘Y 재실행, ⌘C 선택 복사.**
  툴바 버튼과 같은 레인(`core.session.undo/redo`)이라 새 op·새 상태가 없다. 텍스트 입력 표면과 IME
  조합 중에는 가로채지 않고, 제자리 편집기가 열려 있으면 미커밋 텍스트를 지키기 위해 문서 단위
  undo를 막는다. ⌘C는 표/범위를 **TSV**(탭=열, 줄바꿈=행)로 복사해 스프레드시트에 격자로 붙는다.
  ⌘V는 대응 op가 없어 **범위 밖**이다(반쪽 기능 금지). (`ca664af`)
  *(EN — ⌘Z / ⌘⇧Z / ⌘Y undo-redo and ⌘C copy (tables/ranges as TSV). Never intercepted while typing
  or composing (IME). ⌘V is deliberately out of scope — no matching op yet.)*

- **`@auto-hwp/engine` — 본문 문단 캐럿 API 2종.** `bodyTextHit(page, x, y)`는 own-render px 클릭을
  편집 가능한 `(section, block, offset)`으로 해석하고, `bodyCaretRect(page, section, block, offset)`은
  그 위치의 zero-width 캐럿 사각형을 돌려준다. 둘 다 캐시된 PlacedGlyph 스트림에서 나오며 SVG 마크업이나
  rhwp 좌표를 쓰지 않는다. 새 `Outcome` variant `hitBody` / `caretBody`. (`e0b38f5`)
  *(EN — Two body-paragraph caret APIs, `bodyTextHit` and `bodyCaretRect` (own-render px), served from
  the cached glyph stream. Adds the `hitBody` / `caretBody` outcomes.)*

- **Intent 스키마 v0 (additive) — `SplitParagraph` · `MergeParagraph`.**
  `SplitParagraph{section, block, at}`은 캐럿 위치에서 문단을 둘로 나눈다. **머리가 정체성을
  유지**하고(NodeId·원본 바이트 스팬·문단모양 그대로 → 무편집 왕복의 바이트 보존 유지) 꼬리만
  `block+1`에 새로 삽입된다. `MergeParagraph{section, block}`은 그 정확한 역연산이다. 둘 다 구조
  문단(이미지/필드/복합)과 표 앵커 문단은 거부한다. **AI 화이트리스트
  (`DEFAULT_ALLOWED_INTENTS`)는 바뀌지 않았다** — 캐럿 상대 오프셋은 모델이 알 수 없으므로 수동
  편집 전용으로 둔다. (`26c0de5`, `docs/INTENT-SCHEMA.md`)
  *(EN — Two additive intents, `SplitParagraph` / `MergeParagraph` (exact inverses). The head keeps its
  identity so byte-verbatim round-trips survive. Not added to the AI allowlist — manual caret editing only.)*

- **`@auto-hwp/ai-protocol` (additive) — `Anchor.path?`** (중첩 셀 하강 경로,
  `{block,row,col}` 배열)과 `RequestLimits`의 optional 상한 4종 `maxAnchorLabel` · `maxAnchorText` ·
  `maxAnchorPath` · `maxAnchorsJson`. 기존 요청은 그대로 파싱된다. (`c080c3a`)
  *(EN — Additive `Anchor.path?` for nested cells plus four optional anchor caps in `RequestLimits`.
  Existing requests parse unchanged.)*

- **`auto-hwp` CLI (소스 빌드 — crates.io 미발행) — 벌크 채움 2단 서브커맨드 `inspect` / `fill`.**
  `inspect`가 양식에서 라벨→값칸 fill-map 초안(`autohwp.fillmap.v1`)을 유도하고(모호한 것은 표시), 사람이 pin으로 확정한 뒤 `fill`이
  명단(JSON 또는 단순 CSV)을 **결정론으로**(LLM 0콜) 적용해 인원별 HWPX + `output.zip` +
  `report.json`을 낸다. 재개봉 검증(값 존재 + 쪽수 == 무편집 왕복 기준선)을 거치고, 문제 행은 기본
  `needsReview`로 보고하며 `--strict`면 스킵한다 — **조용한 빈칸은 금지**. (`f94c4ed`, 이슈 073)
  *(EN — New CLI subcommands `inspect` / `fill`: derive a fill-map draft, pin it, then deterministically
  (zero LLM calls) produce one HWPX per row plus a zip and a per-row report. Never silently blank.)*

### 변경 (Changed)

- **`@auto-hwp/engine` — 발행 wasm에 `wasm-opt -Oz` 다이어트가 실제로 적용된다.** 0.0.1을 발행한
  CI는 apt의 binaryen 108을 쓰는데 이것이 최신 rustc wasm에서 실패했고, 빌드 스크립트가
  `stdio: ignore`였던 탓에 **조용히 미적용인 채로 발행**됐다(그래서 0.0.1의
  `dist.unpackedSize`가 12,292,723 B다). 공식 릴리스 119로 교체해 근본 해소. 참고로 현재 로컬
  `packages/engine/pkg/hwp_wasm_bg.wasm`은 7,728,658 B다. (`77b2ae6`)
  *(EN — `wasm-opt -Oz` now actually runs for published builds; in 0.0.1 the apt binaryen 108 failed
  silently and shipped an unoptimized binary (0.0.1 unpacked size 12,292,723 B; current local wasm is
  7,728,658 B).)*

- **`@auto-hwp/react` — 발행 파이프라인을 `publish:safe` / `pack:safe`로 교체.** 소스 매니페스트는
  로컬 개발을 위해 `file:` 링크를 유지하고, 새 래퍼(`scripts/with-publish-deps.mjs`)가
  빌드 → `file:` → `^<실버전>` 치환 → **lifecycle을 끈** `npm pack`/`publish` → `finally` 복원을
  **한 프로세스에서 소유**한다. `npm publish`·`npm pack` 직접 호출은 `prepack`
  (`scripts/require-safe-pack.mjs`)이 즉시 실패시킨다. 아래 0.0.1 결함의 근본 수정이다. (`332e250`)
  *(EN — Publishing now goes through `publish:safe` / `pack:safe`, which owns build → dep rewrite →
  lifecycle-disabled npm → restore-in-`finally` in one process. Direct `npm publish`/`npm pack` is
  hard-blocked. This is the root fix for the 0.0.1 defect below.)*

- **`@auto-hwp/ai-protocol` — LLM user turn 조립이 프롬프트 인젝션에 대해 닫힌다.** 앵커를
  `<document-content>` 펜스 **안으로** 옮기고, 문서 파생 텍스트(docContext·앵커 라벨/본문·첨부
  이름/MIME/본문)의 `<`·`>`를 이스케이프한다. `<attachment>`의 메타데이터+본문은 하나의 escaped
  JSON 값이 된다. 앵커 텍스트나 파일명이 DATA 펜스를 닫고 새 지시로 위장하는 경로를 막는다.
  ⚠️ **조립된 프롬프트 바이트가 달라진다** — 프롬프트 문자열을 스냅샷 테스트하는 호스트는 갱신이
  필요하다(공개 타입·함수 시그니처는 그대로). (`c080c3a`)
  *(EN — Anchors moved inside the `<document-content>` fence and all document-derived text is
  `<`/`>`-escaped, so anchor text or filenames can no longer close a DATA fence and pose as
  instructions. The assembled prompt bytes change — update prompt snapshot tests.)*

### 수정 (Fixed)

- **`@auto-hwp/engine` (HWPX 파서) — 안 읽는 속성 때문에 서로 다른 글자모양이 하나로 뭉개지던 것.**
  같은 문서를 `.hwp`로 열면 조판 충실도 99.2%인데 `.hwpx`로 열면 86.9%로 떨어졌다. 원인은 값 기준
  dedup(`intern_shape`)이라 **안 읽는 필드가 많을수록 서로 다른 `charPr`이 병합**되는 것 —
  benchmark1에서 214개가 87개(41%)로 붕괴했다(rhwp로 같은 파일을 읽으면 214가 그대로). 장평·스크립트별
  글꼴 등 미독 속성을 복원하고 rhwp 파리티 오라클을 붙였다. (`8142b83`)
  *(EN — HWPX character/paragraph properties the parser never read caused value-based shape dedup to
  collapse distinct `charPr`s (214 → 87), dropping `.hwpx` layout fidelity to 86.9% vs 99.2% for the
  same `.hwp`. Properties restored, with an rhwp parity oracle.)*

- **`@auto-hwp/engine` (HWPX 파서) — 구조 갭 3종.** ① 섹션 순서를 `content.hpf`의 `<opf:spine>`에서
  읽는다(`section*.xml`을 **사전식** 정렬하던 탓에 섹션이 10개를 넘으면 `section10`이 `section2` 앞에
  왔다 — spine 부재 시 숫자 순 폴백, spine이 빠뜨린 섹션은 뒤에 붙여 콘텐츠 삭제 없음),
  ② 머리말/각주가 본문으로 누출되던 것, ③ 표 세로 회계 이중 오차. (`59f784e`)
  *(EN — Three HWPX structural gaps: section order now comes from the `content.hpf` spine (lexical
  sorting put `section10` before `section2`), header/footnote text no longer leaks into the body, and a
  double-count in table vertical accounting is fixed.)*

- **`@auto-hwp/engine` (HWPX 파서) — 수식이 렌더에서 통째로 사라지던 것.** `.hwp`는 rhwp lift가
  수식/필드를 의미 노드로 승격하는데 `.hwpx` 자체 파서는 폴백에서 **내용을 버려** 스텁 박스조차
  그려지지 않았다. `<hp:equation>` → `Inline::Equation`, 필드도 IR 노드로 회수. (`9229604`)
  *(EN — Equations were dropped entirely by the HWPX parser (not even a stub box rendered). Equations
  and fields are now lifted into IR nodes.)*

- **`@auto-hwp/engine` (조판) — HWPX 입력의 쪽수 과소 계산 4갈래.** 본문 상자·병합셀·ragged 표·행높이
  바닥이 각각 원인이었고 `.hwp` 경로에서는 서로 상쇄돼 숨어 있었다. (`047fc14`, 이슈 074)
  *(EN — Four separate causes of HWPX page undercount (body boxes, merged cells, ragged tables, row-height
  floor) — they cancelled out on the `.hwp` path and stayed hidden.)*

- **`@auto-hwp/engine` (HWPX 직렬화) — 우리가 쓴 세로 문서가 외부 리더에서 가로로 리플로되던 것.**
  `synth.rs`가 `pagePr`의 landscape 토큰을 직관대로(가로=`WIDELY`) 썼는데 OWPML 실제 관례는 반대다
  (한컴 저작 세로 HWPX 26/29건이 `landscape="WIDELY"`이고 H2Orestart도 `NARROWLY`를 가로로 읽는다).
  우리 파서는 토큰을 무시하고 치수로 방향을 유도하므로 자체 왕복·게이트에는 보이지 않던
  **외부 리더 전용** 결함이었다 — 한글/LibreOffice에서 세로 2쪽이 가로 6쪽이 됐다. (`5f21179`)
  *(EN — Our vertical HWPX output reflowed to landscape in Hancom/LibreOffice: the `pagePr` landscape
  token was serialized inverted vs the real OWPML convention. Invisible to our own round-trip because
  our parser derives orientation from dimensions, not the token.)*

- **`@auto-hwp/engine` (HWPX 직렬화) — 원본 문단 삽입·Enter 분리 저장 시 새 문단이 섹션 끝
  append로 문서 순서가 깨지던 것.** `serialize.rs` 앵커 레인(placeholder 2단)으로 수리 — 새 문단이
  원본 문단 사이 제자리에 직렬화된다. (`c3fe608`)
  *(EN — Newly inserted or Enter-split paragraphs were appended at the end of the section, breaking
  document order on save. Fixed with a two-pass placeholder anchor lane in `serialize.rs`.)*

- **`@auto-hwp/engine` (조판) — 표 셀 조판이 실 `inMargin` 대신 근사치를 쓰던 것.** `layout-check`에
  셀 lineseg 오라클(`--cells`)을 붙이고 입력을 production HWPX parser로 열어 한컴 stored lineseg와
  대조하도록 바꾸자 드러났다 — HWPX 5종에서 ±1쪽 오차. 쪽수 게이트에 24==24가 추가된다. (`8240acc`)
  *(EN — Table cells were laid out with an approximated inset instead of the real `inMargin` — ±1 page
  on five HWPX documents. Found by a new cell-lineseg oracle (`layout-check --cells`) that now reads
  input through the production HWPX parser.)*

- **`@auto-hwp/engine` (렌더/조판) — 셀 배경 image brush 누락 + 빈 spacer 행높이 붕괴.** 셀
  borderFill의 래스터 배경이 그려지지 않았고, 장식용 빈 문단 행의 높이가 바닥값으로 눌렸다.
  쪽수 게이트에 6==6이 추가된다. 실물 대조 벤치는 저작권 때문에 `corpus/private` 로컬 전용이며,
  부재 시 테스트·비교 스크립트가 missing-oracle로 정직하게 건너뛴다. (`0a231f3`)
  *(EN — Cell background image brushes were never painted and decorative empty spacer rows collapsed to
  the height floor. Adds a 6==6 page gate. The real-world comparison corpus stays local
  (`corpus/private`); tests skip honestly as missing-oracle when it is absent.)*

### 지원 중단 예고 (Deprecated)

- **`@auto-hwp/react`** — `FormatToolbar` · `FloatingToolbar`를 `@deprecated`로 명시했다.
  `HwpWorkspace`는 이들을 더 이상 렌더하지 않는다(서식은 상시 `FormatRibbon`으로 이동). 자체 chrome을
  만든 호스트를 위해 **export는 유지**하며, 제거는 major에서만 한다. `CellTextPopover`(이슈 032부터
  deprecated)도 같은 정책임을 주석에 명시했다. (`00be7a7`)
  *(EN — `FormatToolbar` and `FloatingToolbar` are marked `@deprecated` — `HwpWorkspace` no longer
  renders them. Exports stay for hosts with custom chrome; removal only in a major.)*

### 데모 사이트 (npm 미포함)

아래는 GitHub Pages 데모(`apps/hwp-lab`)와 그 AI 프록시 Worker의 변경이다. **npm 패키지에는 들어가지
않는다** — 버전이 아니라 배포 시점에 반영된다.

- **`/bulk` 웹 벌크 채움 신설** — 양식 + 명단 → N부 HWPX, **100% 클라이언트·LLM 0콜 결정론**.
  라벨→값칸을 지정·네이밍하는 필드 스튜디오, 3단계 명단 온보딩(AI 프롬프트 제공 + 형식 예시),
  명단 4형식, 검수 캐러셀, `.hwp` 변환 리플로 경고와 HWPX 보존 배지(포맷 정직 고지).
  (`dbf6e27`, `e4b5c5b`, `d1ad5c5`, `ede936f`, `2160b6c`, 이슈 073)
- **`/bulk` 첫 화면 재설계 + 체험 경로** — 파일 없이 눌러보는 **샘플 원클릭 체험**, 드래그드롭 업로드,
  **행 격리**(한 행 실패가 나머지를 죽이지 않음), **키 매칭 진단**(매칭·미매칭 키 표시), 그리고 AI로
  명단을 만들 때 개인정보가 외부 서비스로 나간다는 **PII 고지**. (`b60bde9`, 이슈 073)
- **정적 데모의 AI 경로** — Cloudflare Worker를 경유한 OpenRouter 연결. 모델은 Gemini Flash-Lite로
  시작했다가 Worker 리전이 Cloudflare에서 차단되어 GLM 5.2로 전환했다. (`27060b3`, `80baf1e`)
- **첫 AI 호출 동의 게이트** — 문서 내용이 외부 모델로 나가기 전 명시적 동의를 받는다. 위 AI 프록시
  경로(`27060b3`, 2026-07-25 배포)가 생기면서 라이브 카피("문서는 브라우저 밖으로 나가지 않습니다")와
  실동작이 어긋났고, 그 수정이다. (`2e96329` — **아직 미배포이므로 라이브에는 여전히 모순이 남아 있다**)
- **다크 스튜디오 셸 + 디자인 인스펙터 배치** — 편집 화면이 `formatSurface="inspector"`로 서식을
  우측 인스펙터 한 곳에 모으고, 상단은 문서/삽입/내보내기 전역 도구만 남긴다. (`2e96329`)
- **OG/트위터 카드 · 파비콘 4종 · 가치제안 description** — 데모 링크가 SNS/메신저에서 맨 URL로만
  보이던 것을 해소. 정적 export 경로 안정화를 위한 `trailingSlash` 포함. (`e8bc7ee`)
- **랜딩 리디자인** — 다크 브랜드, 모바일 레이아웃, 실렌더 합성 배너.
  (`b1a37c8`, `5ae7d4c`, `fe2fa89`, `b9952b4`, `87ad6ab`)

*(EN — Demo-only changes (GitHub Pages app + AI proxy Worker), not part of any npm package: the new
`/bulk` bulk-fill studio (fully client-side, zero LLM calls) plus its redesigned entry screen —
one-click sample run, drag-and-drop, per-row isolation, key-matching diagnostics and a PII notice; an
OpenRouter path via a Cloudflare Worker; a first-call consent gate before any document text leaves the
browser (still undeployed, so the live site still contradicts its own privacy copy); a dark studio shell
with the design inspector; OG/Twitter cards and favicons; and a landing redesign.)*

---

## [0.0.1] — 2026-07-22

`@auto-hwp` 스코프 **첫 npm 발행**. 4종 모두 같은 날 같은 분에 올라갔다
(engine · editor-core · ai-protocol · react, `2026-07-22T10:01Z`). (`aacd1a9` 시점의 트리)

> **2026-07-29 deprecate 완료** — 아래 결함 때문에 4종 전부 레지스트리에서 deprecated 처리했다
> (react: "broken file: deps", engine: "wasm-opt not applied"). `>=0.0.2`를 쓰라.

*(EN — First npm publish of all four `@auto-hwp` packages, 2026-07-22. All four 0.0.1 releases were
deprecated on 2026-07-29 in favor of >=0.0.2.)*

### 알려진 결함 (Known issues)

- **🔴 `@auto-hwp/react@0.0.1`은 단독으로 설치할 수 없다 — `file:` 의존이 그대로 발행됐다.**

  ```console
  $ npm view @auto-hwp/react@0.0.1 dependencies
  {
    '@auto-hwp/editor-core': 'file:../editor-core',
    '@auto-hwp/engine': 'file:../engine'
  }
  ```

  두 의존이 레지스트리 버전이 아니라 **로컬 파일 경로**(모노레포 형제 디렉터리)를 가리킨다.
  발행 tarball에는 그 디렉터리가 들어 있지 않고 소비자 머신에도 없으므로, `npm i @auto-hwp/react`
  단독 설치로는 두 의존을 가져올 수 없다. 이 결함은 0.0.2에서 수정된다(위 `publish:safe` 항목).

  *원인*: 이 저장소는 루트 pnpm workspace가 없고 패키지별 독립 `package-lock.json`을 쓰는 npm
  구성이라, 소스 매니페스트는 로컬 심링크를 위해 `file:`을 유지하고 npm의 `prepack`/`postpack`
  lifecycle이 발행 직전에 `^<실버전>`으로 갈아끼우는 방식이었다. 그 치환이 발행 tarball에
  반영되지 않았다. (`postpack`은 npm이 pack 도중 실패하면 실행 보장이 없어서, 이 lifecycle 의존
  자체가 안전하지 않다 — 그래서 0.0.2는 래퍼 프로세스가 전 과정을 소유한다.)

  *영향 범위*: **`@auto-hwp/react`만 해당한다.** `@auto-hwp/engine@0.0.1` ·
  `@auto-hwp/editor-core@0.0.1` · `@auto-hwp/ai-protocol@0.0.1`은 `dependencies`가 **비어 있어**
  (`npm view … dependencies` → 출력 없음) 단독 설치·사용에 문제가 없다. 즉 **engine 직접 사용
  경로는 0.0.1에서도 동작한다.** React 컴포넌트가 필요하면 0.0.2를 기다리는 것이 맞다.

  *(EN — 🔴 `@auto-hwp/react@0.0.1` shipped its two workspace dependencies as `file:` links pointing at
  the publisher's local paths, so a standalone `npm i @auto-hwp/react` cannot resolve them. The
  `prepack`/`postpack` rewrite of `file:` → `^version` never made it into the published tarball. Only
  `react` is affected — `engine`, `editor-core` and `ai-protocol` have no dependencies at all and work
  standalone, so the engine-only path is usable on 0.0.1. Fixed in 0.0.2.)*

- **`@auto-hwp/engine@0.0.1`의 wasm은 `wasm-opt` 다이어트가 적용되지 않은 채 발행됐다.**
  발행 CI의 binaryen 108이 최신 rustc wasm에서 실패했는데 오류가 삼켜졌다. 동작에는 문제가 없고
  **다운로드 크기만 손해**다(`dist.unpackedSize` 12,292,723 B). 0.0.2에서 수정.
  *(EN — The 0.0.1 wasm shipped without the `wasm-opt -Oz` diet (a silently failing binaryen in CI).
  Functionally fine, just larger than necessary. Fixed in 0.0.2.)*

---

> 릴리스 비교 링크는 아직 없다 — 이 저장소에는 릴리스 태그가 하나도 없어서(`git tag -l` 0건)
> Keep a Changelog의 diff 링크를 정직하게 걸 수 없다. 0.0.2 발행 때 `v0.0.2` 태그를 만들고
> 그때부터 링크를 붙인다.
>
> *(EN — No release-comparison links yet: the repository has zero tags, so a Keep a Changelog diff link
> would be fabricated. Tag `v0.0.2` at publish time and start linking from there.)*



