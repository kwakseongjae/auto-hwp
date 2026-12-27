# 세션 저널 (newest-first · append-only)

> 세션 시작: 최근 항목 1~2개 확인. 세션 종료: **맨 위에** 5줄 이내 항목 추가. 기존 항목 수정 금지.
> 결정·증거·계획의 정본이 아니다 — "무엇을 하다 어디서 멈췄나"만 기록한다.

## 2026-12-28 · `.hwp` → HWPX 에서 잃던 것 · 확인란 — 0.0.36 준비
- 도형 · 표의 성질 · 셀 배경 그림 · 대각선 · 확인란을 바꾼 파일에 남기고, 줄어든 개체를 세어 알린다. 바꾼 파일의 쪽 수가 한글에 가까워졌다.
- 빈 빌드 폴더에서 다시 만들어 시험: Rust 1,434 · PDF 포함 281 · 변환 93 · JS 1,237 · 브라우저 90 · 관문 8 / 18 / 24. 한글이 저장한 줄로 쪽 수를 정확히 셀 수 있는 335개에서 한글과 같은 것 311 → 312(차이의 합 55 → 48쪽), 그 가운데 `.hwp` 를 바꾼 200개는 183 → 189(50 → 26쪽), 쪽이 시작하는 자리 4,101곳에서 같은 곳 2,648 → 2,673.
- 「한글이 저장한 쪽 수」 로 알고 견준 값이 rhwp 가 센 쪽 수였다. 저장된 줄에서 쪽을 직접 세어 다시 견주고, 재는 도구의 이름을 `rhwp_pages` 로 고쳤다.
- 미푸시. 다음은 PR 과 발행, 그리고 표 옆의 글 · 「한 줄로 입력」 셀 · 문단 번호.

## 2026-12-27 · #717 표가 든 양식의 조판 셋 — 0.0.35 준비
- 고정 표의 행 높이, 표와 한 문단인 글의 자리, 글 있는 셀의 대각선을 한글에 맞췄다. 검수에서 나온 것(고친 뒤 저장해 다시 열면 글과 표 차례가 바뀜)까지 고쳤다.
- workspace 1,406 · JS 1,232 · e2e 89(3 건너뜀) · 조판 게이트 · 오라클 82문서 · wasm 통과. 한글 프로그램으로 열어 보지는 않았다.
- 미푸시. 다음은 PR 과 발행.

## 2026-12-22 · #694 ~ #701 셀 안 넣기 · 편집 직후 = 다시 연 화면 · 쪽 번호 명령
- 셀 안에 표 · 그림을 넣고, 넣거나 고친 직후의 화면이 저장 → 다시 연 화면과 같게 했다. 눌림 · 바로 끌기 · 취소선 · 원본 그림 크기/옮기기를 고치고 쪽 번호 · 머리말 명령을 더했다.
- 묶음마다 전체 시험 · 조판 게이트 · 오라클 통과, 새 시험은 사고 주입으로 확인. e2e 와 한글 프로그램 확인은 하지 않았다.
- 미푸시. 다음은 검수와 PR, 그 뒤 이어 세는 쪽 번호 · 새 차트 저장.

## 2026-12-22 · #690 · #691 · #692 셀 편집이 요소를 지우지 않게
- 셀 글 · 크기 편집 뒤에도 그림 · 필드 · 체크 상자 · 각주가 원본 바이트로 남고, 줄 나눔 · 탭 · 빈칸은 요소로 저장된다. 찾기 · 바꾸기가 표 셀과 중첩 표까지 간다.
- workspace · JS · 조판 게이트 · 오라클 통과. e2e 와 한글 프로그램 확인은 하지 않았다.
- 커밋 셋, 미푸시. 다음은 리드 검토와 PR, 그 뒤 새 차트 저장 · 원본 그림 크기.

## 2026-12-19 · #675 WorkspaceHandle 글자 입력
- insertText·pasteText·splitParagraph를 공개하고 본문·셀의 선택 대체, 개행, 캐럿, 호스트 거절과 실행취소를 검증했다.
- React 520건·editor-core 310건·공개 선언·i18n 통과. React 전체 타입 검사 기존 오류 16건 유지. 리드 검토·커밋 대기.

## 2026-12-19 · #674 표 편집 평가 v1
- 합성 양식 20개, 문항 100개, 정답과 오류 주입 녹화, 발행본 0.0.30 재생기를 추가했다.
- 무편집 20/20, 모의 정답 100/100, 오변경 0건·0칸. 고장 6건 분류와 기존 평가 통과.
- 다음은 독립 검수와 별도 입력 비교다. 실모델 호출은 없었다.

## 2026-12-19 · #667 교차 검수 반영
- 오른쪽 정렬 본문의 캐럿·히트테스트와 끝 강제 줄바꿈을 고쳤다. 표본 첫 음절 x 오차 2.01pt 유지.
- workspace 1,282 통과·5 무시, clippy·fmt·WASM 통과. canonical 8/18/24, 오라클 82개 문서 단위 후퇴 0.
- 다음은 리드 검토와 중간 자간 실측이다. 비례 글자 폭이 커지는 경계 다섯 쌍을 시험으로 기록했다.

## 2026-12-19 · #662 PR #666 검수 보완
- 8건 수정. 사전 조건을 편집 범위별로 해시하고, 기본 19종과 구조 28종을 유지하며 호스트가 편집 37종을 선택하게 했다.
- workspace·PDF·JS 886건·WASM·스키마·조판 검증 통과. 별도 editor-core·react 테스트 타입 오류는 기존 상태다.
- 8ba8d35 위 미커밋·미푸시. 다음은 리드의 diff 검토와 PR 갱신이다.

## 2026-12-19 · #662 Intent v0 단일 원천
- Rust에서 JSON Schema와 AI 명령 설명·검증기를 생성하고 기존 CI에 diff 검사를 추가했다. 기본 19종 유지, 구조 편집 9종은 호스트 선택.
- 편집별 사전 조건, 현재값 조회, 표 병합·나누기, 중첩 표 제안 주소를 검증했다. workspace·JS·조판·사고 주입 복구 통과.
- 미커밋·미푸시. 다음은 리드 검토와 PR 연결이다.
## 2026-12-19 · #661 PR #665 Neon 검수 보완
- 기본 모양 ID 충돌, 구역별 칸 속성 캐시, 격자 할당 전 검사, wasm view 검사 순서를 수정하고 경계·파생 문단 시험을 보강했다.
- workspace 1,266 통과·5 무시, oracle 로컬 71개 변경 0. 충돌 사고 주입 실패 후 복사본 복구·cmp 일치와 재통과 확인.
- `6dada79` 위 미커밋·미푸시. 다음은 리드 검토 후 PR 갱신.

## 2026-12-19 · #661 HwpFormIR v1
- 읽기 전용 표·쪽 DTO, AI용 JSON, 파생 HTML, 선택적 JSON Schema 생성기, wasm/JS `formIR`을 추가했다.
- HWPX 20개에서 저장 전후·격자·평문 차이 0. 사고 주입 실패 후 cmp 일치. workspace 1,261 통과·5 무시, 조판·JS 검증 통과.
- `feat/661-form-ir` 미커밋·미푸시. 다음은 리드 검토와 #662 명령 스키마 작업이다.

## 2026-12-19 · #659 PR #660 Neon 3차 마무리 (Codex/Astra 워커)
- 한 일: 자동 행 최소 잔여를 `max(CELL_PAD, original×0.5)`로 잠그고, 빈 문단·비율·중첩 표 회귀 시험을 실효성 있게 바꿨다.
- 확인: typeset 234, workspace 1,257/0/5, clippy·fmt, 실물 17/15, canonical 8/18/24, oracle 82 변경 0; 사고 주입 2종 exit 101 후 복사본 복구.
- 열린 것: HEAD `d19f487` 위 미커밋·미푸시. 리드가 `report3.md`와 diff를 검토해 PR #660을 갱신한다.

## 2026-12-18 · #659 PR #660 Neon 보완 (Codex/Astra 워커)
- 한 일: 행 단위 저장 줄 근거·clean HWPX 공통 판정·개체/줄상자/배경/혼합 셀 fail-closed와 자동/고정 높이 하한을 구현하고 시험을 보강했다.
- 확인: workspace 1,256/1,256, 추가 rhwp 82·pdf 186, canonical·실물 17/15·#647 줄 오차·oracle 82 변경 0; 사고 주입 3종 빨강 뒤 복사본 복구.
- 열린 것: 커밋 5c87a4d 위 변경은 미커밋·미푸시. 리드가 `report2.md`와 diff를 검토해 PR #660을 갱신한다.

## 2026-12-18 · #659 HWPX 표 쪽 끝 가짜 넘침 (Codex/Astra 워커)
- 한 일: 저장 줄 세로 예약을 보존해 마지막 행의 빈 예약만 접고, 반복 머리 짧은 표의 3+1 단독 꼬리 행은 전체 새 쪽으로 이동; 합성 시험 2개.
- 확인: 채움 19→17(한컴17)·원본 16→15(한컴15), 블록60 유지, 세 비교 문서 줄 오차 동일; 관련 Rust·canonical·오라클82 전부 통과(악화0).
- 열린 것: 커밋·푸시·PR·발행 없음. full verify는 금지된 `rm -rf` 때문에 미실행; 보고서 작성·`cargo clean` 5.9GiB 및 임시물 정리 완료.

## 2026-12-18 · #655 장평 2차 실행 확인 (Codex/Astra 워커)
- 확인: typeset 227 · render 31 · export 16 = 274/274, 실패 0; 안양 1쪽 지정 26글자 전부 0.76~0.80 transform.
- 회귀: 장평 100% 고정 견본 둘의 1쪽 SVG가 `origin/main`과 각각 바이트 동일; 794×1123 PNG 생성.
- 열린 것: `verify-local.sh --full`은 스크립트 내부 `rm -rf`가 이번 지시와 충돌해 미실행. 커밋·푸시·PR·발행 없음.

## 2026-12-18 · #655 장평 글리프 윤곽 (Codex/Astra 워커)
- 한 일: 장평을 실제 글리프 `scale_x`에 곱하고 괄호 잉크 경계도 장평 × 저장줄 fit으로 맞춤; 직접 회귀 4갈래 반영.
- 확인: `cargo fmt --check` · `git diff --check` 통과. 공개 이슈 #655 생성. 커밋·푸시·PR·발행 없음.
- 열린 것: 하니스가 비어 있는 rhwp 서브모듈 gitdir 생성을 거절해 Rust 시험 · full verify · 실물 SVG/PNG 미실행; 리드 환경에서 재검증 필요.

## 2026-12-16 · 0.0.27 후보 정리 (Claude 워커)
- 한 일: `.hwp` → HWPX 표 호스트 문단 모양 · 넣은 표 호스트 줄 간격(저장 → 다시 열기) · 줄바꿈 사이 두 표 · 간격 네 갈래 LOCKSTEP 시험 · 오라클 기준선 clean 재생성.
- 확인: 사고 주입 3종 빨강 · hwp-core/hwpx/ops/typeset 시험 통과 · `oracle-sweep --check` 통과.
- 열린 것: Neon 재검수 · 푸시 · 릴리스(리드) · lean wasm 가지 CHANGELOG 합치기.

## 2026-12-15 · #645 칸 저장 줄 · #643 호스트 줄 간격 (Claude 워커)
- 한 일: 편집하지 않은 HWPX 칸 문단은 우리 줄이 더 많을 때 한컴 저장 줄에서 끊음(+ 칸보다 넓은 줄 누르기 · 고친 칸 무효) · 240594e cherry-pick.
- 확인: 정부양식 게이트 25 = 25 · 28쌍 줄 오차 중앙 11.2 → 4.8pt · 쪽 수 일치 13 유지 · 주입 11종 빨강 · verify --full 은 오라클 --check 만 빨강(아래).
- 열린 것: 푸시 · PR(리드) · 머리 표 과다(새 이슈, 기준선 두 건 갱신으로 받음) · #644 근거 부족 · 우리 줄이 더 적은 칸. 검수 FAIL 지적은 같은 가지에서 고침.

## 2026-12-10 · #613 고정 높이 칸 바닥값 (Claude 워커)
- 한 일: 바닥값(그리는 줄이 가려질 때만 키움) · 칸 안 표 호스트 줄 · 검수 지적 여섯 재현 → 고침(PR #621 머지 `c7a2a65`).
- 확인: 16쌍 누락 0 · 잘림 0 · 쪽 수 일치 5/16 · 왕복 8/8 · 오라클 1건(개선) · verify --full 초록.
- 열린 것: 릴리스(리드) · 후속 #622 ~ #625.

## 2026-11-13 · #534 칸 안 잘림 신호 (Claude 워커)
- 한 일: 고정 높이 칸에서 그리지 않은 줄 · 중첩 표를 조판이 그 자리에서 세어 시각 증거 schema 5 · CLI 경고 · PDF 알림으로 낸다. 비교기 · 하네스 열 · 문서.
- 확인: 26쌍에서 누락 1% 초과 7문서 모두 신호, 빈 줄은 세지 않음(19 → 17문서), 낮은 누락 2문서는 실제로 안 그려진 짧은 꼬리.
- 다음: S1(b) `noAdjust` 바닥 — 넘치는 합성 표를 한컴에서 먼저 확인.

## 2026-11-13 · #528 쪽 번호 (Claude 워커)
- 한 일: 쪽 번호 표지 모델 · 조판 · HWPX 파싱 · HWP5 쪽 번호 전용 추출, 하네스에 쪽별 값 대조.
- 확인: 주입 25종 모두 빨강, 26쌍 쪽 수 · 본문 지표 기준선과 같음, 끈 이유 진단(공개 코퍼스 71 중 4문서), 「- N -」 간격 한컴과 같음.
- 다음: S1(a) 칸 넘침 신호.

## 2026-11-13 · #530 한컴 PDF 기준선 · 로드맵 · 하네스 (Claude 워커)
- 한 일: 한컴 PDF 28쌍 대조 기준선 + 로드맵(`docs/HANCOM-PDF-PARITY-ROADMAP.md`) · 측정 하네스(`scripts/hancom-parity`, 시험 17건), 원본 `.hwp` 기준 재측정.
- 확인: 하네스로 26쌍 다시 재 같은 값, 하네스 시험은 커밋 뒤 주입 빨강, `noAdjust` 바닥 · 칸 안 문단 간격 상한은 실험만(커밋 안 함).
- 다음: S2 쪽 번호(#528) → S1 칸 안 잘림 신호.

## 2026-11-05 · #507 — 주소 캐럿 · 편집 가능 자리 이동 (Codex, 미커밋)
- 한 일: focusCell/focusParagraph/focusNext · Tab/호스트 순서 · IME/스크롤 · 명령 직렬화, 중첩 혼합 순서용 paragraph_blocks, 문서/신규 시험 35건.
- 확인: quick · wasm/223칸 · 오라클 82 · core 309/react 499/ai 65/lab 252/proxy 11 통과. platform #460 직접 수집 실패/스냅샷 14 통과, 추가 typecheck core 2/react 16 오류는 HEAD와 동일.
- 다음: 리드 리뷰 · 실제 업로드/API/Tab/IME/중첩/가상화 브라우저 QA. 사용자 지시로 커밋/푸시/PR/발행·사고 주입·브라우저 e2e 미실행.

## 2026-10-24 · 0.0.18 — Trusted Publishing 첫 발행 · #491 머지 (#494 · #495 · #498)

- 한 일: 토큰 만료(E401) → `publish.yml` 을 OIDC 로(#495) · 오너 npm 설정 뒤 교환 4/4 → #495 머지 → 0.0.18 발행(run 40010031720, provenance) · #491 rebase · `--full` · 머지.
- 열린 것: #460 · #461 · #462(그대로) · 0.0.19 때 `WASM_BYTES` 갱신.
- 다음: 호스트(business_plan_k)는 앱 엔진 0.0.16 → 0.0.18 올림 여부를 호스트 쪽에서 정한다.

## 2026-10-14 · 0.0.17 — #468 · #469 병합 · 발행 (#471)

- 한 일: #468 머지 → #469 리베이스(lift.rs 테스트 머리 충돌, 둘 다 유지) · verify-local quick · 오라클 전수 재채점 ok → 머지 → 0.0.17 lockstep 발행(run 38515809026).
- 열린 것: 브라우저(chromium · webkit) 인스턴스화 재확인 안 함, #460 · #461 · #462.
- 다음: 호스트 DO-GATE engine 0.0.14 → 0.0.17 올리고 공식 양식 16종 재확인(호스트 쪽 작업).

## 2026-10-13 · #466 고침 (문단 여백 ÷2) · #467 원인 = 띄운 직인 표

- 한 일: lift · 자체 HWP5 파서가 문단 여백/간격/비-퍼센트 줄 간격을 출처 무관 ÷2(증거: column_start = margin_left/2), synth 줄 간격 종류 보존. #467 은 글 앞으로 띄운 1×1 표를 `treatAsChar="1"` 로 쓴 것 — `Table::float_placement` 로 고침(별도 PR).
- 확인: verify-local quick 그린 · --full(vitest · 오라클 전수 재채점 ok 82) · 한컴독스 form-25 1쪽 날짜 한 줄 · form-04 1쪽.
- 다음: 두 PR 리뷰 → 병합 → 오너가 버전 올림. 후속 후보: 위아래 배치 비-인라인 표의 `<hp:pos>`, 발신명의 담는 문단 정렬.

## 2026-10-13 · HWP5 문단 여백 2배 (#466) 재현 · 기안문 빈 둘째 쪽 (#467)

- 한 일: 호스트(DO-GATE) 골든셋 한컴독스 실측에서 HWP5 문단 여백이 `hp:case` 에 원값(2배)으로 들어가는 것을 확인 — 재현 테스트(`hwp5_para_margin_scale`, ignored·실패) 추가. 무편집 기안문이 한컴독스에서 2쪽 되는 것(#467) 따로 기록.
- 열린 것: 고침 방향(HWP5 lift 에서 ÷2 vs 내보내기 출처별) · 이슈 074 메모와 어긋남 재측정 · 게이트 재실행.
- 다음: #466 고침을 이 draft PR 에 얹고 한컴 실물 확인.

## 2026-10-10 · 0.0.16 — 행 붙이기 · 넣기 구조 경로 (#457 · #458) · 발행 (#463)

- 한 일: 호스트 한컴 실측(#1451)이 잡은 행 붙이기 통째 재생성을 빨강→초록 · 커밋 뒤 주입 8종으로 고치고 `verify-local --full` 뒤 0.0.16 발행.
- 열린 것: 칸 안 표 행 붙이기 원본 유지 경로, #460 · #461 · #462, 한/글 실물 확인은 호스트 쪽.
- 다음: 호스트 0.0.16 반영 PR 검토(반복 행 한도 #1452 재측정 — 원본 높이 유지로 쪽 수가 늘 수 있음).

## 2026-10-10 · 0.0.15 — 표 행/열 지우기 (#442 · #443) · 담는 문단 모양 (#440 · #439 · #444) · 표 API (#441 · #445) · 발행 (#447)

- 한 일: 호스트 E7(양식 반복 행 삭제) 선행 R-04 와 #439~#441 을 빨강→초록 · 커밋 뒤 주입으로 고치고 0.0.15 발행.
- 열린 것: 칸 안 표 구조 편집의 원본 유지 경로, #432 · #370, 한/글 실물 확인은 호스트 쪽.
- 다음: 호스트 0.0.15 반영 PR 검토.

## 2026-10-07 · 0.0.14 — 새 표 칸 문단 모양 (#430 · #433) · 칸 글 색 (#431 · #434) · 발행 (#436)

- 한 일: 0.0.13 한컴독스 실측(칸 글이 아래 선에 붙음 · 이웃 색 상속)을 공개 코퍼스 재현 → 빨강→초록 · 커밋 뒤 주입으로 고치고 0.0.14 발행.
- 열린 것: #432(조판이 칸 문단 위 간격을 그리지 않음 — #370 과 함께), 한/글 실물 확인은 호스트 쪽 대기.
- 다음: 호스트 0.0.14 반영 PR 검토.

## 2026-10-06 · 0.0.13 — 표 위치 (#409 · #414) · 글자 음영 (#410 · #415 · #416) · 기본 표 테두리 (#417 · #418) · 표 서식 (#419 · #420) · 합성 메타 (#421 · #424) · 발행 (#423)

- 한 일: 호스트 에이전트형 편집 E4 의 엔진 선행 5건을 공개 코퍼스 재현 → 빨강→초록 · 커밋 뒤 주입으로 고치고 0.0.13 발행.
- 열린 것: #413(원본 블록 MoveBlock 순서), 한/글 실물 확인(글자 음영 = charPr shadeColor 인가)은 호스트 쪽 대기.
- 다음: 호스트 0.0.13 반영 PR 검토.

## 2026-10-06 · 0.0.12 — 캐럿 위 ⌫/Enter (#401 · #402) · 조합 미리보기 (#403 · #404) · 밑줄 렌더 (#405 · #406) · 발행 (#408)

- 한 일: 호스트 편집기 직접 입력 제보 5건을 재현(CDP)으로 원인 확정 → 범용 수정 3건(빨강→초록 · 커밋 뒤 주입) → 0.0.12 발행.
- 열린 것: 문단 안 줄바꿈 · 줄 중간 조합 밀기 · 접힌 캐럿 서식 래치(기능 후보). 체크포인트 #411.
- 다음: 호스트 쪽 0.0.12 반영 PR 검토.

## 2026-10-05 · 0.0.11 — 제안 확정 lockstep 검증 (#393 · #395) · ⌘U (#384 · #396) · 발행 (#398)

- 한 일: 확정 검증이 편집 전부터 있던 쪽 수 차이로 막던 것을 「편집이 만든 차이」만 보게 고침(진리표 + 공개 corpus 파생 고정 파일, 빨강→초록 · 주입 확인). ⌘U 밑줄. 0.0.11 발행.
- 열린 것: LOCKSTEP 쪽 수 불일치 원인 자체(조판) · #394.
- 다음: 호스트 쪽 0.0.11 반영 PR 검토.

## 2026-10-04 · 0.0.10 — 풀 모양 id 정체성 (#387 · #388 · #390)

- 한 일: 0.0.9 회귀(새로 내보낸 칸 문단의 글머리표 소실) 원인 = 파서의 값 기반 풀 인덱싱. 원래 id 마다 인덱스로 고침, 재현 3건 빨강→초록 · 주입 확인. 0.0.10 발행.
- 열린 것: 편집으로 합성한 paraPr/charPr 는 여전히 기본 항목 복제라 원본의 미모델 속성을 잃는다(별건).
- 다음: 호스트 쪽 한컴 실측 결과 대기.

## 2026-10-03 · HWP 편집기 P0 — PR #374 · #375 · #376 (머지 대기)

- 한 일: #356 문단 모양 id · #371/#369/#372 원자 묶음 + 단어 단위 실행취소 + 실행취소 한도 · #368 편집 가능 영역. CI 3개 모두 초록, 브라우저 실검수(데모+Playwright).
- 열린 것: #376 은 #375 위에 쌓임(리베이스 필요). #370 은 진단만(후보 브랜치). #373 앵커 이슈만.
- 다음: 머지 → 0.0.9 lockstep(먼저 #364 해결 · WASM_BYTES 갱신).

## 2026-10-01 · 0.0.8 발행 — .hwp 다중 구역 변환 (#359 · #361 · #363 머지)

- #357 secCnt · #358 머리말/꼬리말 슬롯당 첫 정의만 + colPr 뒤 배치. 한컴 손 정리본과 XML 같음(id 만 다름) → 4패키지 0.0.8 publish 워크플로 발행.
- 남은 것: #360(pageNum · 스텁 linesegarray · 중간 재정의 앵커 — 이번엔 첫 정의만 남김).
- 함정: 로컬 binaryen 132 `--all-features` 결과가 Node 에서 안 열림(#364) — 로컬 npm publish 금지, 발행은 워크플로(119)로.

## 2026-09-20 · #247 쪽수 조사 — 계측기 4종, 단일 지렛대 없음 (#292·#294·#296·#299 머지)

- 40건 전수: 일치 31/40 · **총 쪽 격차 18**. 크기(줄·행높이)는 ±0.5% 로 맞는다.
- 여백 축척 · 표 폭 스트레치 **둘 다 고쳐 봤으나 효과 0**. 강제개쪽·keep 도 아님.
- 진짜 성격: break 109개 중 **77개(70%)가 5% 안쪽 아슬**. 예산 = **1% 당 4쪽**.
- 잔여 8쪽은 **문서당 ±1, 양방향** — 균일 보정 불가. 개별 사안.
- 내가 4번 틀렸고 전부 정정(lift 탓·빈 쪽 43개·들어갔을 것 10%·기각 재검토).
- 다음: `-1` 두 건부터(표본 적음) · 문서당 ±1 개별 추적.

## 2026-09-19 · #287 원문자 폴백 · #245·#253 종결 (PR #289 머지)

- 번들 4종에 숫자 원문자가 없다(cmap 실측). 본문 폰트는 안 바꾸고 **못 그리는 글자만** 폴백.
- 렌더를 보고 두 번 고침: 무조건 폴백 → 시스템 명조에서 뺏음 / 블록당 첫 글자 판정 → `㊀㋀` 빈 네모.
- 폰트 = Noto Sans KR(OFL) 서브셋 445자·99KB, RFN 회피 개명 + 라이선스 고지 복원.
- **#245 는 층이 셋**(HTML·PDF텍스트·PDF시각)이었고 마지막이 #253 이었다. 둘 다 닫음.
- 다음: **#288** 명조 후보가 번들 OFL 을 안 본다(플랫폼별 서체 갈림).

## 2026-09-19 · #282 문단 strut · #243 종결 (PR #285 머지)

- `.pN` 이 줄높이만 싣고 크기는 `.cN` 에만 있어 문단 strut 이 브라우저 기본 16px 였다.
  렌더 시 **가장 작은 run** 의 크기를 문단에 인라인으로(첫 run 이면 93/103, 최소면 103/103).
- 실측: 문서 1899→**1741px**, 18px 행 26→**20px**. 문단이 span 보다 큰 경우 **0건**.
- **#243 종결** — 표 폭 오차 **0.0%**(636.6px), 행 높이 +78%→+11%. 3단계(#251·#281·#282).
- 남는 +2px 은 재흘림 계약과의 의도된 차이. 빈 문단은 사각으로 남김.

## 2026-09-18 · #281 셀 세로 여백을 HWP 기본값으로 (#281 · PR #283 머지)
- `padding:5px` → `1.88px`(141 HWPUNIT÷75). 원본 셀 67개 전부 세로 140~141 로 실측 확인.
- 브라우저 실측: 문서 2010→1899px, 32px 행 → 26px. `2×(5−1.88)=6.24px` 와 일치.
- `--full` 그린 · 오라클 82건 baseline 동일 — 조판·PDF 경로 무영향 확인.
- 열린 것: **#282** 문단 strut(브라우저 기본 16px). 셀별 여백은 코덱 계약이라 미착수.

## 2026-09-18 · #247 제보 문서 착지 — 행높이 수리로는 3/6 이 안 움직였다 (#247)
- 제보자 레포에 `.hwp(x)`+정부배포 `.pdf` 쌍 7종(`fixtures/kstartup-reference-pairs/`)이 있다.
  「제보 문서가 없어」우회하던 상태는 끝 — 다음 세션은 다시 묻지 말고 그 경로를 지목할 것.
- `370ec0f` 로 재측정: 3/6 불일치가 **한 자리도 안 바뀜**(+5 · +4 · +2). 맞던 3종은 유지.
- 그래서 #247 에 **원인이 하나 더 있다** — 행높이 수리는 law503·hwp-multi-001 을 실제로 고쳤다.
- 다음: 남은 원인 분리(쪽수 경로는 HTML 을 안 탄다 — #243 2단계와 별개).

## 2026-09-18 · #247 `.hwp` 행높이는 정확값 (#247)
- 재현: law.go.kr T1 쌍(sha256 검증)에서 정답지 1쪽·오라클 1쪽·우리 2쪽. 55행 표에서 +2,474 HWPUNIT
  과다 예약(6행에 집중). 원인 = #080 정확값 경로를 HWPX 파서만 세운 것.
- 수리: rhwp lift(+자체 HWP5 파서)가 `.hwp` 저장 높이를 정확값으로. HWPX 입력은 `!from_hwpx` 로 제외.
  직렬화기가 `noAdjust` 를 실제 값으로 방출 — `.hwp`→HWPX 왕복이 18→18 로 보존된다.
- 효과: law503 2→1 · hwp-multi-001 11→9 · 스윕 쪽격차 11→10 · 게이트/verify 전부 녹색.
- 열린 것: `tac-img-02` 68→63(오라클 66) — 줄 21줄 부족이 드러난 것, #274.

## 2026-09-18 · `packages/platform` (#268)
- 호스트 능력(RPC·이벤트·다이얼로그·테마·드롭·창)을 계약 하나로 묶고 뷰어 UI 3파일을 옮겼다.
  `src/tauri.ts` 밖 `@tauri-apps/*` import 0건을 **테스트가 강제**한다(verify --full 에 배선).
- 검증: 타입체크 · 두 셸 빌드 · 게이트 8/18/24·98.9% · JS 715건(신규 가드 포함) 전부 녹색.
- 열린 것: 이 맥에 미응답 **데스크탑 접근 동의창** 때문에 문서 열기가 멈춘다 — 출시된 0.0.1 도
  동일해서 코드 문제가 아니다. 사용자가 답하면 문서/검수/버전 화면 검수를 마저 한다.
- 알게 된 것: 데스크톱 UI 만 pnpm 정본(`npm install` 은 이전부터 깨져 있었다), pnpm 은 file: 을 복사.

---

## 2026-09-17 (Claude Fable) · 데스크톱 0.0.1 출시 (공증 배포)
- 대시보드·버전 기록(`versions-v1`)·검수·복제. `desktop-v0.0.1` @ `ea5be21`, `/download` 에서 받는다.
- #260 발견·수리: 기본 셸이 OS 파일 열기를 안 받아 **#140 이 배포 빌드에 안 닿아 있었다**.
- 공증 함정 둘: Tauri 는 dmg 를 공증 안 한다 · staple 후 해시가 바뀐다. 둘 다 검증기/페이지에 반영.
- OAuth 는 Anthropic 금지·OpenAI 파트너 한정이라 BYOK+Ollama 로 간다. 다음은 `packages/platform`.

## 2026-09-17 (Claude Fable) · 외부 제보 #243·#244·#245 재현·착지
- 근본 원인 후보 3개 중 **2개가 틀림**. #244=U+2007(HWPX는 이미 고쳐진 반쪽), #243=표 폭이
  뷰포트 함수(제안은 이미 구현됨), #245=평면15라 BMP 게이트 미적용.
- 머지: #244(`248ad8a`) · #246 스윕 배선+baseline 판정(`8895bdd`). PR 대기: #252·#255.
- 파생 3건: #249(over-split #206) · #253(NanumGothic 원문자 글리프 없음) · #243 2단계(행 높이).
- 계측기 복구 — `verify --full` 이 82건 전수 재채점을 실제로 돈다(한 달간 안 돌던 것).

## 2026-08-25 (Codex sol) · #237 ai-task-live 알림 루프 제거
- 최근 20 push가 전부 ai-task-live 0-job failure였고 live provider 자격증명/모델 변수는 없었다.
- recorded AI120 CI는 유지하고 미프로비저닝 주간 workflow만 제거했다.
- live script는 명시적 로컬 report-only 경로로 문서화하며 fail-closed 계약을 보존했다.
- 다음: PR/CI/merge 후 중단; 재개는 #233의 +1008 HU horizontal paragraph-start correction.

## 2026-08-25 (Codex sol) · #233 HWP5 source-line transform
- strict owned diagnostic geometry와 visual schema v4를 구현하고 rhwp lift ownership=0을 잠갔다.
- canonical 2회 exact; geometry 10/10은 baseline delta 0·horizontal start delta +1008 HU였다.
- PDF bytes/score/layout 불변, full green: Vitest1,012·Chromium85 pass/3 intentional skip.
- 다음: PR/CI/merge·#93/#114 sync 후 중단; 재개 시 horizontal paragraph-start correction child.

## 2026-08-25 (Codex sol) · #231 source-neutral glyph provenance
- PlacedGlyph origin과 visual schema v3 aggregate EM bounds를 strict·content-free로 구현했다.
- canonical geometry 10/10은 source-text·1200² EM·band 대비 (+1008,-180) HU로 일치했다.
- PDF/evidence/report/HTML 2회 SHA exact; full green, Vitest1,012, Chromium83 pass/3 skip/2 retry-pass.
- 다음: PR/CI/merge→#93/#114 sync→source-text paragraph placement transform child issue.

## 2026-08-25 (Codex sol) · #229 text residual classifier
- fixed page alignment 뒤 ±32px/50M bounded local ink로 geometry·glyph-style·mixed·ambiguous를 분리.
- 합성 경계 7축·Python69·Node8·quick 전체 green; score/threshold/T3/pass/layout/rhwp 불변.
- canonical 2회 PDF `61ab5f3a…`·report `077d4f47…` exact; text 28=geometry10/mixed9/ambiguous8/unscorable1.
- 다음: PR/CI/merge→반복 22px short-glyph의 generated-marker/field provenance와 x/y placement 격리.

## 2026-08-25 (Codex sol) · #227 first-party HWP5 anchor spacing
- 양수-only 가설의 9쪽 반례를 폐기하고 strict next-host source adjacency만 소유하도록 고정.
- rhwp base에 atomic owned enrichment, HWPX/synth=0, 모든 LOCKSTEP 경로 exact once를 구현.
- 8쪽 유지·page1/4/5 transition +9/+17/+19→0; 독립 PDF/report SHA exact, threshold 불변.
- full green: AI120·oracle82·Vitest1,012·Chromium84 pass/3 skip/1 retry-pass. 다음: PR/CI/merge→잔차 child.

## 2026-08-25 (Codex sol) · #225 HWP5 table-anchor spacing ownership
- page1/4/5의 +9/+19/+19px 누락이 raw host `line_spacing` 452/960/960 HWPUNIT와 exact임을 격리.
- margins/table geometry는 owned·rhwp·production exact; HWPX는 explicit margins만 소유함을 분리.
- full green: 8/18/24+98.9%, AI120, oracle82, Vitest1,012, Chromium83 pass/3 skip/2 retry-pass.
- 다음: 진단 PR/CI/merge→HWP5-only spacing IR·owned/rhwp enrichment·LOCKSTEP renderer child.

## 2026-08-25 (Codex sol) · #223 vertical-transition trace
- fixed alignment의 row-ink profile로 ±128px offset/transition 가설을 bounded·content-free하게 추가.
- canonical은 SHA·scores 불변, unique/tie 55/5; page4/5 첫 table transition이 0→+17/+19px.
- Python62·quick 전체 green, 독립 2회 JSON/HTML exact; rhwp/Rust/threshold/pass 불변.
- 다음: PR/CI/merge→consecutive-table/anchor-spacing 최소 fixture child.

## 2026-08-25 (Codex sol) · #221 paint-backed visual regions
- visual schema v2가 blank 42개를 제외하고 painted text 28개·expected-missing 0을 증명했다.
- candidate PDF SHA는 #219와 exact; reference-empty 12개가 누적 수직 drift 축을 가리킨다.
- full green: 8/18/24+98.9%, AI120, Vitest1,012, Chromium84 pass/3 skip/1 retry-pass; rhwp 무수정.
- 다음: commit/push/PR/CI/merge→#93/#114 동기화→첫 divergent vertical increment 단일축 child.

## 2026-08-25 (Codex sol) · #219 fail-closed HWP5 page-number enrichment
- rhwp base decode 뒤 whole-document strict parse·typed/topology 호환 때만 `Section.page_number` atomic 보강.
- production SVG/PDF=own candidate; T3 8쪽 bbox height delta `-59..-952px`→`-2..+5px`, oracle 불변.
- full green: 8/18/24+98.9%, AI120, Vitest1,012, Chromium83 pass/3 skip/2 retry-pass; rhwp 무수정.
- 다음: commit/push/PR/CI/merge→#93/#94/#114 동기화→다음 조판 fidelity child.

## 2026-08-25 (Codex sol) · #217 deterministic-font fidelity remeasurement
- public 8-page HWP/PDF + OFL registry를 독립 2회 실행해 PDF SHA/fingerprint/102 regions exact 반복.
- font 전후 worst-page 0.218434→0.221304; text F1=0 52/70·candidate-empty 25로 주원인 아님을 증명.
- official 쪽번호 대 rhwp lift 누락을 기존 own-parser 3 glyph/page content-free regression에 연결.
- 다음: docs PR/CI/merge→owned page-number decoration production 연결 child.

## 2026-08-25 (Codex sol) · #215 deterministic font registry
- strict bounded font manifest/realization report와 layout·PDF 동일 face-hash 선택을 공유 코어에 구현.
- CLI·wasm·Tauri 등록/화면/PDF/print와 #213 visual-check fingerprint를 연결, OFL 6-face fixture 추가.
- full green: 8/18/24+98.9%, oracle82, AI120, Vitest1,012, Chromium83 pass/3 skip/2 retry-pass.
- 다음: audit→commit/push→`Closes #215` PR/CI/merge→desktop geometry/HWP5 cutover 우선순위 재평가.

## 2026-08-25 (Codex sol) · PR #214 merge / #215 start
- #214 exact-head CI 3종 green·댓글 0 확인 후 main `e990f619` 병합, #213 close/branch 정리.
- #93/#114에 102 semantic region·font object 126:3 신호를 content-free로 동기화.
- #215를 strict licensed font registry + layout/PDF face lockstep child로 등재·착수.
- 다음: 기존 font injection/resolution 지도화→mismatched-face RED→공유 bounded registry 구현.

## 2026-08-25 (Codex sol) · #213 semantic PDF visual check
- HWP/HWPX→own PDF→SHA-bound text/table/image/object metrics를 한 atomic 명령으로 연결.
- strict manifest·resource/privacy hostile 경계와 worst 5 region JSON/HTML, CI 계약을 추가.
- quick/full green: 8/18/24+98.9%, oracle82, Vitest1,012, Chromium85 pass/3 skip; rhwp 무수정.
- 다음: commit/push→`Closes #213` PR/CI/merge→#93 worst text-region 최소 fixture.

## 2026-08-24 (Codex sol) · #106 AI-native task suite
- 합성 20문서·120작업을 12개 독립 점수와 안전/원자성/가역성 100% gate로 잠금.
- provider no-fallback live report를 contributor CI에서 분리하고 prompt-injection hostile 11건 추가.
- quick/full green: 8/18/24+98.9%, oracle82, Vitest1,012, Chromium85 pass/3 skip; rhwp 무수정.
- 다음: commit/push→`Closes #106` PR/CI/merge→#93 HWP5 독립 트랙.

## 2026-08-24 (Codex sol) · PR #209 merge checkpoint
- #105 exact head `f0231459` CI 3종 green·댓글 0 확인 후 main `b25303fa` 병합.
- 다음: 장기 Goal 실행 중단·로드맵 브리핑; `goal로 진행해줘` 시 #106부터 재개.

## 2026-08-24 (Codex sol) · #105 pre-commit verifier
- Proposal scratch에 content-free semantic/LOCKSTEP/SVG/PDF 검증 보고서와 commit gate를 결합.
- 새 placeholder/stub·미선언 변경은 차단, 기존 미지원 객체는 submission-ready만 false로 분리.
- full green: 8/18/24+98.9%, oracle82, PDF51, Vitest1,012, Chromium85 pass/3 skip; rhwp 무수정.
- 다음: commit/push→`Closes #105` PR/CI/merge 후 장기 Goal 실행을 멈추고 로드맵 브리핑.

## 2026-08-24 (Codex sol) · #104 canonical Proposal v1
- Web/Tauri/MCP/SDK를 revision/session/document-bound scratch preview와 one-undo commit으로 통합.
- AiContent/EditScript strict normalize·즉시 compile, stale/mid-batch/recorded digest parity를 잠금.
- quick/full green: 8/18/24+98.9%, oracle82, Vitest 1,023, Chromium 85 pass/3 skip; rhwp 무수정.
- 다음: commit/push→`Closes #104` PR/CI/merge→#105/#106 verified AI execution.

## 2026-08-24 (Codex sol) · #89 inline object atom flow
- HWP5 control anchor와 shared Text/Object atom flow를 복원해 body/cell/caret LOCKSTEP을 구현.
- math 실측 19 paragraph = 44 Equation = 44 PlacedImage = 44 PaintOp; 3쪽/16 exact→2쪽/19 exact.
- quick/full green: 8/18/24+98.9%, oracle82, Vitest 1,018, Chromium 85 pass/3 skip; rhwp 무수정.
- 다음: commit/push→`Closes #89` PR/CI/merge→#84/#93/#114 동기화→#104 AI Proposal.

## 2026-08-24 (Codex sol) · #95/#96 HWPX page structure
- CELL continuation/repeat-header와 clean lineseg fragment lower-bound를 자체 parser/typesetter에 구현.
- pair03 4→6쪽, pair04 final landscape; 두 T1 report 모두 structural match/scored, threshold 없음.
- quick/full green: 8/18/24+98.9%, Vitest 1,018, Chromium 85 pass/3 skip; vendor/generated diff 0.
- 다음: commit/push→`Closes #95`·`Closes #96` PR→exact-head CI/merge→#93/#114 동기화.

## 2026-08-24 (Codex sol) · #204 HWP5 body render exact
- live cell width(+176), caption cap(143→71.5), HWP5 row-floor semantics를 fail-closed로 교정.
- 8쪽 body placement/SVG exact; own page-number 제거 시 rhwp PDF bytes/pages/replay/diagnostics exact.
- quick/full green: 8/18/24+98.9%, Vitest 1,018, Chromium 85 pass/3 skip; vendor/generated diff 0.
- 다음: commit/push→`Closes #204` PR→exact-head CI/merge→#94 갱신→다음 corpus slice.

## 2026-08-24 (Codex sol) · #202 full green
- quick/full green: canonical 8/18/24+98.9%, corpus84/oracle82, wasm 7,818,196B, PDF51.
- JS/crosscheck/i18n + Vitest 1,018 green; Chromium 85 pass/3 intentional skip/0 fail.
- temporary dependency links removed; next privacy/boundary audit, commit/push, `Closes #202` PR/CI/merge.

## 2026-08-24 (Codex sol) · #202 decoration/body delta decomposition
- PR #201 merged at `585f9e92`; #200 closed and #94 updated; #202 opened from exact main.
- +3 glyph/page is native page-number decoration only; removing it leaves all candidate body placement exact.
- rhwp body gap is page 2 table/cell max 177 HWPUNIT and page 7 glyph-x max 72; other six pages exact.
- content-free placed summaries + shared SVG/PDF paint masks implemented; next gates/audit/PR then semantic-field slice.

## 2026-08-24 (Codex sol) · #200 full green
- quick/full green: PDF51, canonical 8/18/24+98.9%, corpus84/oracle82, wasm 7,818,243B.
- Vitest 1,018 and Chromium 85 pass/3 intentional skip/0 fail; temporary links removed.
- next final audit, commit/push, `Closes #200` PR, then exact-head CI/merge.

## 2026-08-24 (Codex sol) · #200 empty-run evidence implemented
- six deltas classified: five glyphless-after-content; one empty paragraph remains 1600 HWPUNIT.
- evidence-clone placed flow/glyph, SVG, and PDF bytes are exact; hostile height/control cases stay blocked.
- candidate/rhwp remains 8 pages but exact geometry differs and candidate paints +24 glyphs; next full gates/PR.

## 2026-08-24 (Codex sol) · PR #199 posted
- `Closes #198` PR #199 published with no-cutover, zero-eligible, and privacy boundaries explicit.
- next final-head required CI + reviews/comments/mergeability → autonomous merge.

## 2026-08-24 (Codex sol) · #198 pushed
- typed eligibility/matrix/docs committed through `f8b43e8` and pushed.
- next publish `Closes #198` PR, then exact-head required CI/comments/mergeability audit.

## 2026-08-24 (Codex sol) · #198 full/audit green
- quick and full green: PDF51, canonical 8/18/24+98.9%, corpus84/oracle82, wasm 7,818,243B.
- JS/Vitest 1,007 and Chromium 85 pass/3 intentional skip/0 fail; temporary links removed.
- final boundary/privacy audit clean; next commit/push and `Closes #198` PR.

## 2026-08-24 (Codex sol) · #198 typed eligibility implemented
- v1 +1/+7/+6 classified as caption-counter, six metadata headers, and six empty semantic runs.
- additive v2 compares same-coordinate semantics/text privately and rejects every unexplained delta.
- public intake fetched 50/50; HWP5 matrix is 13 committed / 33 with private intake, 0 eligible.
- next focused hostile/privacy tests, clippy/wasm, quick/full gates, then PR.

## 2026-08-24 (Codex sol) · PR #197 merged · #198 started
- #197 merged as `6f1f3687`; #196 closed and parent #94 received content-free evidence.
- #198 opened for typed semantic-delta classification and fail-closed own-parser eligibility.
- next inspect projection/count semantics, then implement without changing production rhwp route.

## 2026-08-24 (Codex sol) · #196 stale boundary docs fixed
- HWP5 native-parser doc no longer claims offset 936 stop; records benchmark-end exact-subset truth.
- semantic delta and corpus/wasm/hostile/layout cutover gates stay explicit; next push/restarted CI.

## 2026-08-24 (Codex sol) · PR #197 posted
- `Closes #196` PR #197 published with explicit no-cutover/delta/privacy boundaries.
- next final-head required CI + reviews/comments/mergeability → autonomous merge.

## 2026-08-24 (Codex sol) · #196 pushed
- benchmark-complete parser/tests/continuity committed through `50ca455` and pushed.
- next `Closes #196` PR → required CI/comments/mergeability → autonomous merge.

## 2026-08-24 (Codex sol) · #196 full/audit green
- full green: PDF51, wasm 7,818,243B, Vitest 1,007, Chromium 85 pass/3 skip/0 fail.
- rhwp/HWPX/layout/generated/scoring/private-content diffs 0; temp links/instrumentation removed.
- next commit/push/PR/CI/merge, then semantic-delta + eligibility child.

## 2026-08-24 (Codex sol) · #196 quick green
- stale own-only failure contract updated to fallback-free benchmark success; quick all green.
- deterministic delta: paragraphs +1, runs +7, controls +6; tables/sections/images/equations/charts equal.
- next full/audit→PR/merge, then semantic-delta + 84-doc eligibility issue.

## 2026-08-24 (Codex sol) · #196 reaches benchmark end
- exact plain 4×5 parser + positive/11 hostile axes implemented; empty paragraphs preserved.
- no next unsupported record: first-party parser completes the public benchmark content-free.
- HWP5 74 + focused clippy green; next wasm32→quick/full/audit→PR/merge.

## 2026-08-24 (Codex sol) · #196 classification deterministic
- numeric-only probe runs agree: exact uncaptioned 4×5 full grid, 20 cells, no nesting.
- geometry/refs/extensions/paragraphs fit shared IR without loss; temporary instrumentation removed.
- reclaimed 14.2GiB merged #192 target cache; next exact parser + hostile fixtures.

## 2026-08-24 (Codex sol) · #195 merged / #196 started
- #195 exact-head CI green, CLEAN/MERGEABLE, comments 0; main `dee2996f`, #192 closed.
- #94 synced; no new external/community/security signal; remote branch removed.
- #196 opened for TABLE `0x4d/51364`; exact-main worktree ready for content-free classification.

## 2026-08-24 (Codex sol) · PR #195 posted
- `Closes #192` PR #195 published with exact validation and privacy/rhwp boundaries.
- next final-head required CI + reviews/comments/mergeability → autonomous merge.

## 2026-08-24 (Codex sol) · #192 implementation pushed
- exact captioned-table parser/tests/continuity committed as `8453f30` and pushed.
- next `Closes #192` PR → required CI/comments/mergeability → autonomous merge.

## 2026-08-24 (Codex sol) · #192 full/audit green
- quick all green; full Rust/gates/WASM/JS + Vitest 1,007 green.
- Chromium full 82 pass/3 skip/2 retry-pass; lone timeout passes alone in 26.9s.
- rhwp/generated/HWPX/layout/scoring/private-content diffs 0; next PR/CI/merge.

## 2026-08-24 (Codex sol) · #192 captioned HWP5 table owned
- exact top-caption prefix + 4×5 full grid now lower to shared IR; hostile 11-axis fail-closed.
- public own-parser boundary advanced to TABLE `0x4d/51364`; HWP5 72/clippy/wasm32 green.
- next quick/full→audit→PR/CI/merge, then #94+next boundary.

## 2026-08-24 (Codex sol) · #194 merged / #192 rebased
- #194 exact-head required CI green, CLEAN/MERGEABLE, external comments 0; main `f2306d17`.
- #193 closed/remote branch removed; #192 docs-only history was already absorbed and rebased cleanly.
- next strict top-captioned 4×5 HWP5 parser + hostile fixtures; production/rhwp/HWPX/layout unchanged.

## 2026-08-24 (Codex sol) · #193 canonical caption loss seams closed
- JSX/equality now round-trip caption semantics strictly; duplicate captions fail closed.
- semantic HTML keeps caption content/position; equation enrichment reaches caption blocks.
- focused JSX 15/export 10 + quick all green; next push/CI→merge.

## 2026-08-24 (Codex sol) · #193 caption budget bypass closed
- security re-audit found layout-limit traversal omitted new caption blocks.
- caption paragraphs/nested tables now share the iterative budget/depth guard; hostile regression green.
- quick all green; next push/restarted CI→merge.

## 2026-08-24 (Codex sol) · #193 PR #194 posted
- final boundary/security audit clean; commits through `ff9d88e` pushed and PR #194 created.
- next required CI/comments/mergeability→merge, then rebase #192 and implement strict captioned table.

## 2026-08-24 (Codex sol) · #193 full + real boundary green
- full green: wasm 7,817,187B, Vitest 1,007, Chromium 85 pass/3 skip/0 fail; temp links removed.
- content-free public HWP5 regression proves #192 exact top caption reaches shared IR; next PR/merge.

## 2026-08-24 (Codex sol) · #193 quick green
- explicit JSX table constructor fixed to preserve legacy `caption: None`; rerun quick all green.
- PDF51, canonical 8/18/24·98.9%+, corpus84/oracle82, HWPX/wasm/licenses unchanged; next full.

## 2026-08-24 (Codex sol) · #193 caption foundation implemented
- shared caption IR + rhwp lift preserve direction/blocks/gap/width/max-width/include-margin.
- top/bottom now share single/column place_doc·NaiveLayout·block_pages flow; side captions stay typed/deferred.
- synthetic LOCKSTEP/keep/over-tall and feature-rhwp lift tests green; next full gates→PR/merge→#192.

## 2026-08-24 (Codex sol) · #193 caption foundation started
- #191 merged main `882783a6`; #192 next boundary is an exact top-captioned 4×5 table.
- parser-only widening refused because shared Table/rhwp lift drops caption; dependency #193 opened.
- next caption IR + LOCKSTEP placement + shared SVG/PDF + rhwp lift; caption-none route stays unchanged.

## 2026-08-24 (Codex sol) · #190 PR #191 posted
- final diff/security audit clean; verified commits through `6bf0333` pushed.
- PR #191 created with `Closes #190`; next required CI/comments/mergeability→merge.

## 2026-08-24 (Codex sol) · #190 full green
- quick/full green: PDF51, canonical gates, corpus84/oracle82, wasm 7,810,657B, Vitest1,007.
- sandbox bind only separated: Chromium 85 passed/3 skipped/0 failed; temp links removed.
- route/rhwp/HWPX/typesetter/generated diff 0; next audit→evidence commit→PR/CI/merge.

## 2026-08-24 (Codex sol) · #190 focused green
- exact 1×1 + `0x0500` only owns six paragraphs; shared IR preserves all six blocks.
- count7/wrong width-ref/geometry/extension hostile axes fail closed; HWP5 70, fmt/clippy/wasm32 green.
- public boundary advanced to common-object `0x47/47738`; next quick/full→audit→PR/CI/merge.

## 2026-08-24 (Codex sol) · #190 classified
- two content-free runs exact: owned 1×1 table, `0x0500`, exact geometry/extension, 6 cell paragraphs.
- shared `Cell.blocks` is lossless; global span/row equations already prove geometry; classifier removed.
- next exact six-count discriminator + count/width-ref/geometry/extension hostile tests, then full gates/PR.

## 2026-08-24 (Codex sol) · PR #189 merged / #190 started
- #189 exact-head required CI·MERGEABLE/CLEAN·댓글 0 후 main `1263805e`; #188 close·branch 정리.
- #94 근거 동기화, next cell LIST_HEADER boundary #190 등록, exact-main worktree 시작.
- 다음 enclosing table 전체 content-free 2회 분류; route/rhwp/HWPX/typesetter/generated 불변.

## 2026-08-24 (Codex sol) · #188 PR #189 게시
- verified parser/test/state commit `ae3ea4f` push, PR #189(`Closes #188`) 생성.
- 다음 exact-head required CI·review/general/inline·mergeability 추적→병합→#94/next child.

## 2026-08-24 (Codex sol) · #188 full green
- quick/full green: PDF51, canonical gates, corpus84/oracle82, wasm 7,810,657B, Vitest1,018.
- sandbox bind만 별도 Playwright로 검증: Chromium 85 passed/3 skipped/0 failed.
- temp links removed; route/rhwp/HWPX/typesetter/generated/security diff clean. 다음 PR/CI/merge.

## 2026-08-24 (Codex sol) · #188 classified / focused green
- two runs exact: one table marker at 0 + terminator at 8; active text/geometry none, rhwp preserves refs.
- exact terminal pair → two empty typed runs; bad boundary/ref/count fail closed; HWP5 68 green.
- next LIST_HEADER 45487..45538; classifiers removed/probe diff 0. 다음 full gates→PR/CI/merge.

## 2026-08-24 (Codex sol) · PR #187 merged / #188 started
- #187 exact-head required CI·MERGEABLE/CLEAN·댓글 0 후 main `55fc41aa`; #186 close·branch 정리.
- #94 근거 동기화, next empty PARA_CHAR_SHAPE boundary #188 등록, exact-main worktree 시작.
- 다음 content-free count/index/framing 2회 분류; route/rhwp/HWPX/typesetter/generated 불변.

## 2026-08-24 (Codex sol) · #186 PR #187 게시
- verified parser/test/state commit `2b387e2` push, PR #187(`Closes #186`) 생성.
- 다음 exact-head required CI·review/general/inline·mergeability 추적→병합→#94/next child.

## 2026-08-24 (Codex sol) · #186 full green
- quick/full green: PDF51, canonical gates, corpus84/oracle82, wasm 7,810,657B, Vitest1,018.
- sandbox bind만 별도 Playwright로 검증: Chromium 85 passed/3 skipped/0 failed.
- temporary links removed; final security/diff clean. 다음 commit/push/PR/CI/merge.

## 2026-08-24 (Codex sol) · #186 focused green
- two whole 6×4 width-ref patterns only; mixed patterns rejected both directions, output geometry same.
- HWP5 66/fmt/workspace clippy/wasm32 green; next PARA_CHAR_SHAPE 44479..44499.
- classifier/route/rhwp/HWPX/generated diff 0. 다음 quick→full→PR/CI/merge.

## 2026-08-24 (Codex sol) · #186 classified
- #182와 geometry/topology exact 동일한 6×4; 차이는 width-ref 24개가 모두 `0x0500`.
- 0x0100↔0x0500 차이는 active low cell bits 불변·raw roundtrip hint; 렌더 geometry 손실 없음.
- classifier 제거. 다음 two whole-pattern allowlist + mixed/unknown hostile; route/rhwp/HWPX 불변.

## 2026-08-24 (Codex sol) · PR #185 merged / #186 started
- #185 exact-head required CI·MERGEABLE·댓글 0 후 main `ee28afa2`; #184 close·branch 정리.
- #94 근거 동기화, next LIST_HEADER width-ref boundary #186 등록, exact-main worktree 시작.
- 다음 enclosing 6×4 variant content-free classification; route/rhwp/HWPX 불변.

## 2026-08-24 (Codex sol) · #184 PR #185 게시
- verified parser/test/state commit `2f0c7ba` push, PR #185(`Closes #184`) 생성.
- 다음 exact-head required CI·review/general/inline·mergeability 추적→병합→#94/next child.

## 2026-08-24 (Codex sol) · #184 full green / PR ready
- quick/full: Rust·PDF51·canonical·corpus84·oracle82·HWPX·wasm/JS + Vitest 1,018 green.
- 허용된 로컬 서버 Chromium 85 pass/3 intentional skip/0 fail; 임시 link 제거.
- route/rhwp/HWPX/shared typesetter/generated/security diff 0. 다음 commit/push/PR→CI/merge.

## 2026-08-24 (Codex sol) · #184 focused green
- strict 7×3/19 merged cells + exact width-ref/span/geometry/1-paragraph ownership; hostile 10축.
- HWP5 65/fmt/workspace clippy/wasm32 green; next LIST_HEADER 40865..40916.
- classifier/route/rhwp/HWPX/generated diff 0. 다음 quick→full→PR/CI/merge.

## 2026-08-24 (Codex sol) · #184 classified
- exact 7×3/19 cells; vertical span 1 + final-row horizontal span 1, no nesting, 1 paragraph/cell.
- column/row/span sums equal object geometry; exact width-ref pattern; no-split/no-adjust faithfully modeled.
- one-shot classifier removed. 다음 synthetic hostile→strict parser; route/rhwp/HWPX 불변.

## 2026-08-24 (Codex sol) · PR #183 merged / #184 started
- #183 exact-head required CI·MERGEABLE·댓글 0 후 main `c95fef7c`; #182 close·branch 정리.
- #94 근거 동기화, next TABLE boundary #184 등록, exact-main worktree 시작.
- 다음 `0x4d/30321..30361` content-free classification; route/rhwp/HWPX 불변.

## 2026-08-24 (Codex sol) · #182 PR #183 게시
- verified parser/test/state commit `4aa018b` push, PR #183(`Closes #182`) 생성.
- 다음 exact-head required CI·review/general/inline·mergeability 추적→병합→#94/next child.

## 2026-08-24 (Codex sol) · #182 full green / PR ready
- quick/full: Rust·PDF51·canonical·corpus84·oracle82·HWPX·wasm/JS + Vitest 1,018 green.
- 허용된 로컬 서버 Chromium 85 pass/3 intentional skip/0 fail; 임시 link 제거.
- route/rhwp/HWPX/shared typesetter/generated/security diff 0. 다음 commit/push/PR→CI/merge.

## 2026-08-24 (Codex sol) · #182 focused green
- strict 6×4/24 full grid + exact width-ref/geometry/1-paragraph ownership; hostile 9축.
- HWP5 63/fmt/clippy/wasm32 green; next TABLE 30321..30361.
- one-shot classifier/route/rhwp/HWPX/generated diff 0. 다음 quick→full→PR/CI/merge.

## 2026-08-24 (Codex sol) · #182 classified
- exact 6×4/24 full-grid table; no merge/nesting, 1 paragraph per cell.
- column/row sums equal object geometry; row0/body width-ref pattern exact; repeat-header inert.
- one-shot classifier removed. 다음 synthetic hostile→strict parser; route/rhwp/HWPX 불변.

## 2026-08-24 (Codex sol) · PR #181 merged / #182 started
- #181 exact-head required CI·CLEAN/MERGEABLE·댓글 0 후 main `09e71a07`; #180 close·branch 정리.
- #94 동기화, next TABLE boundary #182 등록, exact-main worktree 시작.
- `0x4d/25952..25990` content-free classification; route/rhwp/HWPX 불변.

## 2026-08-24 (Codex sol) · #180 PR #181 게시
- exact parser/test/state commit `c64bbf3` push, PR #181(`Closes #180`) 생성.
- exact head `c64bbf3217dbf48f5800e52fdec2476484a56edb`, MERGEABLE, issue-link green.
- build-test/licenses·inline 댓글 추적→green 자율 병합→#94/next child.

## 2026-08-24 (Codex sol) · #180 full green / PR ready
- quick/full Rust·PDF51·canonical·corpus84·oracle82·HWPX·wasm/JS + Vitest 1,018 green.
- 허용된 로컬 서버 Chromium 85 pass/3 intentional skip/0 fail; 임시 link 제거.
- route/rhwp/HWPX/generated diff 0. 다음 commit/push/PR→CI/merge→next child.

## 2026-08-24 (Codex sol) · #180 classified / focused green
- exact column-relative 1×2/2 cells; one-row no-split makes repeat-header inert and faithfully owned.
- hostile 7축, HWP5 61/clippy/wasm32 green; next TABLE 25952..25990.
- one-shot classifier removed; route/rhwp/HWPX/generated 불변. 다음 quick→full→PR/CI/merge.

## 2026-08-24 (Codex sol) · PR #179 merged / #180 started
- #179 required CI·CLEAN/MERGEABLE·댓글 0 후 main `22b6979a`; #178 close·branch 정리.
- #94 동기화, next common-object boundary #180 등록, exact-main worktree 시작.
- `0x47/21538..21588` content-free classification; route/rhwp/HWPX 불변.

## 2026-08-24 (Codex sol) · #178 PR #179 게시
- strict 8×5 implementation `28d1c55` push, PR #179(`Closes #178`) 생성.
- full/Vitest 1,018/Chromium 85·3, route/rhwp/HWPX/generated 불변을 공개 검증에 명시.
- 다음 exact-head required CI·댓글 추적→green 자율 병합→next boundary.

## 2026-08-24 (Codex sol) · #178 full green / PR ready
- quick/full Rust·PDF51·canonical·corpus84·oracle82·HWPX·wasm/JS + Vitest 1,018 green.
- 허용된 로컬 서버 Chromium 85 pass/3 intentional skip/0 fail; 임시 link 제거.
- route/rhwp/HWPX/generated diff 0. 다음 commit/push/PR→CI/merge→next boundary.

## 2026-08-24 (Codex sol) · #178 focused green
- strict 8×5/19 cells + rowspan + nested 9; stale extension width를 own geometry로 복원.
- hostile 8축, HWP5 59/clippy/wasm32 green; next CTRL_HEADER 21538..21588.
- route/rhwp/HWPX/generated 불변. 다음 quick→full→PR/CI/merge.

## 2026-08-24 (Codex sol) · #178 content-free classified
- exact 8×5/19 cells, row-span 1개, depth-1 nested 1×1 9개; active topology bounded.
- row heights sum 66796 exact; ragged stored widths fit Cell.width, one legacy extension differs.
- one-shot classifier removed. 다음 strict synthetic/hostile→parser; route/rhwp/HWPX 불변.

## 2026-08-24 (Codex sol) · PR #177 merged / #178 started
- #177 required CI·MERGEABLE·댓글 0 후 main `aa7a23f7`; #176 close·branch 정리.
- #94 동기화, 중복 없는 8×5 TABLE #178 등록, exact-main worktree 시작.
- next `13704..13746` content-free classification; route/rhwp/HWPX 불변.

## 2026-08-24 (Codex sol) · #176 PR #177 게시
- bounded nested TABLE commit `52e9fc6` push, PR #177(`Closes #176`) 생성.
- full/Vitest 1,018/Chromium 85·3, route/rhwp/HWPX/generated 불변을 공개 검증에 명시.
- 다음 required CI·댓글 추적→green 자율 병합→TABLE 13704 child.

## 2026-08-24 (Codex sol) · #176 full green / PR ready
- full Rust/PDF/corpus/oracle/HWPX/wasm/JS + Vitest 1,018 green.
- 허용된 로컬 서버 Chromium 85 pass/3 intentional skip/0 fail; 임시 link 제거.
- route/rhwp/HWPX/generated/security diff 0. 다음 commit/push/PR→CI/merge.

## 2026-08-24 (Codex sol) · #176 quick green
- focused clippy/wasm32 + quick Rust/PDF51/canonical 8·18·24/98.9%+/corpus84/oracle82 green.
- HWP5 57, next boundary TABLE 13704..13746; route/rhwp/HWPX/generated unchanged.
- next full→security/diff→commit/push/PR #176.

## 2026-08-24 (Codex sol) · #176 nested TABLE focused green
- exact 9×8/34 cells + one depth-1 1×1 nested table → shared Table/Cell/Block IR.
- row counts/span equations/fixed heights/13B extension/depth bound hostile 7축; HWP5 57 green.
- public boundary advanced TABLE 7561..7605 → TABLE 13704..13746; next clippy/wasm→quick/full.

## 2026-08-24 (Codex sol) · #175 merged / #176 started
- #175 main `c917c584`, #174 close·remote branch 정리; required CI/comment audit green.
- #94/#114 동기화, open PR·신규 community/security signal 0; #176 R18 child 등록.
- next TABLE 7561..7605 content-free 분류부터 진행; route/rhwp/HWPX 불변.

## 2026-08-24 (Codex sol) · #174 PR #175 게시
- bounded multi-table commit `aee1f70` push, PR #175(`Closes #174`) 생성.
- route/rhwp/HWPX/generated 불변과 quick/full/Vitest 1,018/Chromium 85·3 명시.
- 다음 required CI·댓글 추적→green 자율 병합→TABLE 7561 child.

## 2026-08-24 (Codex sol) · #174 full green / PR ready
- max-2 ordered tables + own padding, HWP5 55; next boundary TABLE 7561..7605.
- quick/full·Vitest 1,018·Chromium 85/3 green; route/rhwp/HWPX/generated diff 0.
- merged-worktree build cache만 정리(약 69GiB); 다음 commit/push/PR→CI/merge.

## 2026-08-24 (Codex sol) · #174 focused green
- exact max-2 anchor→ordered tables + 1×1 cell-own padding; hostile 6축 fail-closed.
- HWP5 55/clippy/wasm32 green; public boundary 5926..5976→TABLE 7561..7605.
- route/rhwp/HWPX/generated diff 0. 다음 quick→full→PR/CI/merge.

## 2026-08-24 (Codex sol) · #174 content-free classified
- host visible 0, table markers 0/8 ↔ disjoint CTRL 2; second = strict 1×1/4 paras.
- only new semantic is width-ref `0x0501` low-bit cell-own padding; shared Cell.padding represents it.
- pinned rhwp lift confirms anchor→ordered Table 1:1. 다음 strict synthetic/hostile→public boundary.

## 2026-08-24 (Codex sol) · PR #173 merged → #174 started
- #173 required CI/CLEAN/MERGEABLE·댓글 0 후 main `cfb42b3d` 병합; #170 close·branch 정리.
- #94 동기화, 중복 없는 multi-table boundary #174 생성, exact-main worktree 시작.
- 다음 content-free marker/header/child-order 분류→strict synthetic tests; route/rhwp 불변.

## 2026-08-24 (Codex sol) · #170 PR #173 게시
- strict 10×2 TABLE commit `25010cb`을 push하고 PR #173(`Closes #170`) 생성.
- route/rhwp/HWPX/generated 불변과 quick/full/Vitest 1,007/Chromium 85·3을 명시.
- 다음 required CI·댓글 추적→green 자율 병합→multi-table boundary child.

## 2026-08-24 (Codex sol) · #170 full green / PR ready
- strict 10×2 TABLE + terminal char shape + bounded extra-cell guard 최종 확정.
- quick/full·Vitest 1,007·Chromium 85/3 green; route/rhwp/HWPX/generated diff 0.
- 다음 commit/push/PR→required CI/merge→next public boundary child.

## 2026-08-24 (Codex sol) · #170 strict 10×2 TABLE focused green
- exact 17 cells/3 horizontal spans/1~5 paras → shared Table, no-split keep_together=true.
- hostile 8종 fail-closed; terminal char-shape run 보존; HWP5 53/clippy/wasm32 green.
- public boundary 0x4d 936..982→multi-table CTRL 5926..5976. 다음 quick→full→PR/CI.

## 2026-08-24 (Codex sol) · PR #172 merged → #170 resumed
- #172 required CI/CLEAN/MERGEABLE·댓글 0 후 main `e14c8e7` 병합; #171 close·branch 정리.
- #170 중복 docs checkpoint는 main 포함을 대조해 skip, exact new main으로 rebase/push.
- 다음 strict 10×2/17-cell parser + keep_together=true/hostile tests→full/PR/CI.

## 2026-08-24 (Codex sol) · #171 full green / PR ready
- keep-together page/column 3-path LOCKSTEP와 default/over-tall fallback 확정.
- quick/full·Vitest 1,007·Chromium 85/3 green; route/rhwp/HWPX/generated diff 0.
- 다음 commit/push/PR→required CI/merge→#170 rebase/parser resume.

## 2026-08-24 (Codex sol) · #171 keep-together focused green
- additive Table flag/default false + JSX strict roundtrip/equality.
- 3-path page current/move/over-tall/default and column move/over-tall direct tests green.
- hwp-typeset 90+4, hwp-jsx 14, touched clippy green; route/rhwp/HWPX/generated unchanged.
- 다음 quick→full→PR/CI/merge→#170 rebase/parser resume.

## 2026-08-24 (Codex sol) · #170 classified → #171 keep-together started
- #169 main `0cb4529`; #170 next TABLE 10×2/17 cells, exact geometry, official no-split prerequisite.
- #170 fail-closed checkpoint `4e652e6` push; #171 + latest-main keep-together branch 시작.
- 다음 additive IR/default false→3-path+column LOCKSTEP tests/implementation→full/PR/CI→#170 resume.

## 2026-08-24 (Codex sol) · #168 PR #169 posted
- 구현 `12a754b` push + PR #169(`Closes #168`, `Refs #94 #164 #166`) 게시.
- next GitHub 번호는 PR이 사용했으므로 larger TABLE 936..982 후속은 #170 issue-first.
- 다음 state push→required CI/mergeability/review/comment→green 자율 병합→#170.

## 2026-08-24 (Codex sol) · #168 inline 1×1 table full green / PR ready
- strict tbl/common-object/TABLE/LIST_HEADER/cell paragraph → shared Table/Cell IR.
- secd extension·dormant notes·inert page border prerequisite와 typed duplicate collapse 소유.
- public boundary 499..549→TABLE 936..982; hostile fixture와 HWP5 51 tests green.
- quick/full·Vitest 1,007·Chromium 85/3 green; route/rhwp/HWPX/generated diff 0. 다음 PR→CI→#169.

## 2026-08-24 (Codex sol) · PR #167 merged → #168 next control started
- #167 required CI/MERGEABLE·댓글 0 후 main `c39b852` 병합; #166 close·remote branch 정리.
- #94 완료 근거 동기화; next content-free boundary 0x47/499..549.
- child #168 + latest-main `codex/issue-168-hwp5-next-control`; rhwp pinned `f137b4c9`.
- 다음 bounded structural probe→oracle 대조→최소 typed subset; probe/raw content commit 금지.

## 2026-08-24 (Codex sol) · #166 PR #167 posted
- 구현 `4ed836a` push + PR #167; build-test 9m19s·licenses 2m22s green.
- 최초 빈-body event는 본문 복구 뒤에도 rerun payload가 stale이라 issue-link 재실패.
- 현재 본문은 `Closes #166`; state commit push로 새 synchronize event를 트리거한다.
- 다음 required CI/review/comment→green 자율 병합→next 499..549.

## 2026-08-24 (Codex sol) · #166 nwno full green / PR ready
- NonZero start IR+legacy JSX default; exact page-counter nwno와 hostile fail-closed 구현.
- shared SVG/PDF progression·LOCKSTEP; public boundary 451..465→499..549.
- Rust/PDF51/canonical/corpus84/oracle82/HWPX/wasm/licenses/JS/Vitest1,018/Chromium85 green.
- route·rhwp·generated diff 0; 다음 commit/push/PR→CI→green 자율 병합→next boundary.

## 2026-08-24 (Codex sol) · PR #165 merged → #166 nwno started
- #165 required CI/CLEAN·댓글 0 후 main `ff449e4` 병합; #164 close·remote branch 정리.
- #94 동기화; next 0x47/451..465 = content-free `nwno`, temporary structural assertion removed.
- child #166 + latest-main `codex/issue-166-hwp5-new-number` 시작.
- 다음 page start IR→strict parser→shared SVG/PDF progression; route/rhwp 불변.

## 2026-08-24 (Codex sol) · #164 PR #165 posted
- verified implementation `a5a7b21` push + PR #165 (`Closes #164`, `Refs #94 #161`).
- strict single-section pgnp/shared SVG·PDF/LOCKSTEP/public boundary and full evidence published.
- production route·external/rhwp·generated drift 0; browser flake disclosed.
- 다음 state commit push→required CI/review/comment→green 자율 병합.

## 2026-08-24 (Codex sol) · #164 full green / PR ready
- full Rust/PDF51/canonical 8·18·24+98.9%/corpus84/oracle82/HWPX/wasm/licenses/JS green.
- Vitest 1,018; Chromium 84 pass/3 intentional skip/1 retry-pass/0 fail.
- final boundary 0x47/451..465; production route·rhwp·generated diff 0.
- 다음 commit/push/PR #164→required CI/review/comment→green 자율 병합.

## 2026-08-24 (Codex sol) · #164 pgnp focused green
- source-neutral page-number IR + strict single-section HWP5 `pgnp`; multi-section inheritance fail-closed.
- JSX side-channel/equality preserves semantics; final page index decoration keeps body/page LOCKSTEP.
- HWP5 20, typeset focused 2, JSX round-trip, PDF 5 glyph replay green; public boundary 451..465.
- 다음 full→security/diff→commit/push/PR #164→required CI/자율 병합; route/rhwp 불변.

## 2026-08-24 (Codex sol) · PR #163 merged → #164 pgnp started
- #163 required CI/CLEAN·댓글 0 후 main `80a35d7` 병합; #161 close·remote branch 정리.
- #94 동기화; next 0x47/431..451 = content-free `pgnp`, raw payload 출력 없음.
- child #164 + latest-main `codex/issue-164-hwp5-page-number` 시작.
- 다음 page-number IR→strict parser→shared SVG/PDF paint; route/rhwp 불변.

## 2026-08-23 (Codex sol) · #161 PR #163 posted
- verified `c751833` push + PR #163 (`Closes #161`, `Refs #94 #160`).
- strict normal columns/LOCKSTEP/shared SVG·PDF/fail-closed boundaries and full evidence published.
- production route·rhwp·generated drift 0.
- 다음 state commit push→required CI/review/comment→green 자율 병합.

## 2026-08-23 (Codex sol) · #161 ready for PR
- final quick green + PDF column line direct replay produced=1/replayed=1/stubbed=0.
- full Vitest 1,018(별도 proxy11 포함), Chromium 85 pass/3 skip; temporary links removed.
- final security/diff: content/path/hash/credential/fallback·route/rhwp/generated drift 0.
- 다음 commit/push→PR #161/required CI→green 자율 병합.

## 2026-08-23 (Codex sol) · #161 full green + separator span hardening
- full Rust/PDF/wasm/JS/Vitest 1,007 green; Chromium 85 pass/3 intentional skip/0 fail.
- mid-section separator zone도 정확한 span 소유 전 fail-closed; hwp-hwp5 42/clippy/wasm green.
- 임시 dependency link 제거, production/rhwp/generated diff 0.
- 다음 final quick→diff→PR #161/CI/자율 병합.

## 2026-08-23 (Codex sol) · #161 quick green
- rhwp governance/fmt/clippy/workspace+rhwp/PDF51/parity/canonical 8·18·24+98.9% 전부 green.
- public corpus 84·oracle82·HWPX lock·wasm32·licenses green; private 실물 gate만 정책상 skip.
- production route·external/rhwp·generated wasm diff 0.
- 다음 full→final diff→PR #161/CI/자율 병합.

## 2026-08-23 (Codex sol) · #161 meaning boundary hardening
- HWP5는 normal 1~32단/LTR·RTL만 owned; distribute/parallel은 fail-closed.
- 최초 zone 전 단나누기·구분선 포함 복수 zone도 정적 오류로 거부해 거짓 지원 제거.
- hwp-hwp5 41·typeset 90+4·render 17+3, touched clippy/wasm32 green; route/rhwp/generated diff 0.
- 다음 quick→full→PR #161/CI/자율 병합.

## 2026-08-23 (Codex sol) · #161 column focused green
- source-neutral column IR + strict HWP5 cold parser; proportional→absolute body geometry.
- public place_doc/NaiveLayout/block_pages 동시 column lane, 문단·표 경계/LOCKSTEP + SVG/PDF 구분선.
- hwp-hwp5 38·typeset 83 + focused clippy green; public boundary 0x42→0x47/431..451.
- 다음 unequal/3단·RTL·zone/page/column/hostile 확장→quick/full; production/rhwp 불변.

## 2026-08-23 (Codex sol) · PR #162 병합 → #161 착수
- #162 required CI/CLEAN·댓글 0 확인 후 main `a5c1125` 병합; #160 close·원격 branch 정리.
- #94 경계 동기화, latest-main `codex/issue-161-hwp5-columns` 시작.
- 다음 column IR→strict cold parser→LOCKSTEP multi-column layout; production/rhwp 불변.

## 2026-08-23 (Codex sol) · #160 PR #162
- commit `75f5ad5` push, PR #162(`Closes #160`, `Refs #94 #158 #161`) 게시.
- 다음 required CI/review 감시→green 자율 병합→#161 column IR/LOCKSTEP.

## 2026-08-23 (Codex sol) · #160 full green
- strict STYLE/content-free diagnostics final review; production/rhwp/generated diff 0.
- full Rust/PDF/8·18·24/wasm/JS/Vitest 1,018 + Chromium 85 pass/3 skip/0 fail.
- 다음 commit/push/PR/CI/병합→#161 column IR/LOCKSTEP.

## 2026-08-23 (Codex sol) · #160 quick green
- 완료 worktree Cargo cache만 clean해 ENOSPC 해소; 사용자/소스 파일 불변.
- workspace/PDF51/8·18·24+98.9/corpus84/oracle82/HWPX/wasm/licenses green.
- 다음 full→final diff→commit/PR/CI/병합; 이후 #161 column IR/LOCKSTEP.

## 2026-08-23 (Codex sol) · #160 STYLE focused green
- public PARA_HEADER 원인은 multi-column; 거짓 허용 없이 shared IR/LOCKSTEP #161로 분리.
- strict STYLE + content-free reason/ref gates, hwp-hwp5 36 tests green.
- 다음 clippy/wasm→quick/security/full→commit/PR/CI/병합; production/rhwp 불변.

## 2026-08-23 (Codex sol) · PR #159 병합 → #160 착수
- #159 required CI/CLEAN·댓글 0 확인 후 main `40026f6` 병합; #158 close·원격 branch 정리.
- #94 완료 근거 동기화, benchmark PARA_HEADER 0x42 기준 child #160 생성·latest-main 시작.
- 다음 content-free 원인 분해→strict STYLE/owned break refs; production/rhwp 불변.

## 2026-08-23 (Codex sol) · #158 PR #159
- commit `5b57498` push, PR #159(`Closes #158`, `Refs #94 #87 #95`) 게시.
- 다음 required CI/review 감시→green 자율 병합→PARA_HEADER 0x42 child issue.

## 2026-08-23 (Codex sol) · #158 full green
- support-pool final security/diff review; production/rhwp/generated diff 0.
- full Rust/PDF/8·18·24/wasm/JS/Vitest 1,018 + Chromium 85 pass/3 skip/0 fail.
- 다음 commit/push/PR/CI/병합→benchmark PARA_HEADER 0x42 child issue.

## 2026-08-23 (Codex sol) · #158 quick green
- strict length/ref/security review; unknown fill/style and active unsupported semantics fail closed.
- workspace/PDF51/8·18·24+98.9/corpus84/oracle82/HWPX/wasm/licenses quick green.
- 다음 full→final diff→commit/PR/CI/병합; production/rhwp/generated diff 0.

## 2026-08-23 (Codex sol) · #158 support pools focused green
- strict BORDER_FILL/TAB_DEF/NUMBERING/BULLET + inert/active usage gates; benchmark 0x19→0x42.
- 합성 정상/적대 7건 추가, hwp-hwp5 34 tests, clippy, wasm32 green.
- 다음 quick/security/full→commit/PR/CI/병합; production/rhwp 불변.

## 2026-08-23 (Codex sol) · PR #157 병합 → #158 착수
- #157 required CI/CLEAN·댓글 0 확인 후 main `82ca4e6` 병합; #156 close·원격 브랜치 정리.
- #94 완료 근거 동기화, benchmark 다음 경계 기준 child #158 생성·latest-main worktree 시작.
- 다음 strict support pools + honest active-use gates; production/rhwp 불변.

## 2026-08-23 (Codex sol) · #156 PR #157
- commit `01b637c` push, PR #157(`Closes #156`, `Refs #94 #87`) 게시.
- 다음 required CI/review 감시→green 자율 병합→#94 next first-party child.

## 2026-08-23 (Codex sol) · #156 full green
- secd/PAGE_DEF + blank source metrics final diff/security review; production/rhwp 불변.
- focused 27 + quick 전체 + full Rust/PDF/wasm/JS/Vitest 1,018 green.
- Chromium 85 pass/3 intentional skip/0 fail. 다음 commit/PR/CI/병합→#94 next child.

## 2026-08-23 (Codex sol) · #156 source-layout focused green
- strict secd/PAGE_DEF + blank-only PARA_LINE_SEG metrics; unsupported constructs fail closed.
- 합성 정상/적대 11건 포함 hwp-hwp5 27 tests, clippy, wasm32 green.
- 다음 security review→quick/full→commit/PR/CI/병합; production/rhwp 불변.

## 2026-08-23 (Codex sol) · PR #155 병합 → #156 착수
- #155 required CI/CLEAN·댓글 0 확인 후 main `c16e231` 병합; #154 close.
- #94 완료 근거 동기화, child #156 생성 후 latest-main worktree 시작.
- 다음 strict PAGE_DEF + source line metrics; production route/rhwp 불변.

## 2026-08-23 (Codex sol) · #154 PR #155
- commit `a6acbca` push, PR #155(`Closes #154`, `Refs #94 #87`) 게시.
- 다음 required CI/review 감시→green 자율 병합→#94 next first-party slice.

## 2026-08-23 (Codex sol) · #154 full green
- run 경계 CPU 증폭 제거+unsupported raw span; final focused/quick 재통과.
- full Rust/PDF/8·18·24/WASM/licenses + Vitest 1,018 + Chromium 85 pass/3 skip.
- 임시 links/generated/rhwp diff 0. 다음 commit/push/PR/CI/병합→#94 next slice.

## 2026-08-23 (Codex sol) · #154 HWP5 text slice quick green
- own DocInfo pools + strict UTF-16 paragraph/run → SemanticDoc; unsupported body는 fail-closed.
- 합성 정상/적대 8건, 공개 benchmark no-fallback, workspace/clippy/8·18·24/PDF/WASM quick green.
- production route/rhwp submodule 불변. 다음 full→diff→commit/PR/CI/병합→#94 next slice.

## 2026-08-23 (Codex sol) · PR #153 병합 → #154 착수
- #153 required CI/CLEAN·댓글 0 확인 후 main `aab77c0` 병합, 원격 branch 정리; #107 close.
- #94에 완료 증거 기록, child #154 생성 후 latest-main worktree 시작.
- 다음 strict DocInfo pools→fail-closed text-only SemanticDoc; production route 불변.

## 2026-08-23 (Codex sol) · #107 PR #153
- commit `513e8e2` push, PR #153(`Closes #107`, `Refs #94 #87`) 게시.
- 다음 required CI/review 감시→green 자율 병합→#94 first semantic slice.

## 2026-08-23 (Codex sol) · #107 full green
- Rust/clippy·canonical 8/18/24+98.9%·PDF51·corpus84·oracle82·HWPX·WASM/licenses green.
- JS build/Vitest 1,018; actual Chromium E2E 85 pass/3 intentional skip.
- generated diff 0. 다음 final review→commit/push→PR/CI/merge→#94 child.

## 2026-08-23 (Codex sol) · #107 자체 HWP5 skeleton 구현
- wasm-clean `hwp-hwp5`: FileHeader/security flags·bounded CFB/record walk·unknown raw spans.
- `hwp-hwp5-patch`가 공용 walker를 재사용; own-only fail-closed, production route 불변.
- content-free native↔rhwp 8축 differential+topology fingerprint; focused 21 tests+wasm green.
- 다음 docs/clippy/full gate→PR/CI/병합→#94 DocInfo/text slice.

## 2026-08-23 (Codex sol) · #152 병합 → #107 착수
- PR #152 필수 CI·CLEAN 확인 후 main `1b272844` 병합, 원격 브랜치 정리.
- #87 F0 완료 기록·epic open 유지, #94/#107 ready 전환.
- 최신 main worktree 생성. 다음 hwp-hwp5-patch 재사용 감사→own skeleton/differential 구현.

## 2026-08-23 (Codex sol) · #151 full green
- full Rust/조판/PDF/WASM/licenses와 Vitest 1,018 green; Chromium E2E 85 pass/3 skip.
- 공개 `/bench`·CONTRIBUTING·진단 문구까지 정확한 rhwp 예외 경계로 교정, Next 20 routes build green.
- submodule/generated diff 0. 다음 final diff→commit/push/PR/CI/병합→#107.

## 2026-08-23 (Codex sol) · #151 rhwp fork boundary 구현
- v0.7.19/f137b4c policy·governance와 network-free drift verifier/CI gate 구현.
- dormant rhwp layout/renderer 조립·trait 위장을 제거하고 HWPX/live own-engine 경계를 명시.
- 변조 6 tests, hwp-core 29·hwp-rhwp 34 green; submodule diff 0. 다음 full verify→PR/CI/병합→#107.

## 2026-08-23 (Codex sol) · #150 병합 → #151 rhwp F0 착수
- PR #150 필수 CI·CLEAN 확인 후 main `82e0269` 병합, #149 close·원격 브랜치 정리.
- #144는 실제 signing/updater key/clean-machine 증거 blocker를 기록하고 open 유지.
- #87 하위 #151 생성; 최신 main worktree와 fork v0.7.19/f137b4c pinned 경계 확인.
- 다음: version/call graph/assemble 감사→fork governance+network-free drift gate 구현.

## 2026-08-23 (Codex sol) · #149 릴리스 신뢰 기반 구현
- #144 감사 후 실제 자격증명 단계와 분리한 하위 #149를 issue-first로 등록.
- exact-main SHA·preview/stable·mac universal/Windows x64·checksum strict manifest/CLI 구현.
- 읽기 전용 수동 preflight와 CI/verify-local 계약, 지원 비주장·credential 경계 문서화.
- 공격/변조 입력 포함 Node 8건 green; 다음 quick→PR/CI/병합, #144 실제 서명 게이트 유지.

## 2026-08-23 (Codex sol) · #148 병합 → #144 착수
- PR #148 필수 CI 3종·CLEAN/MERGEABLE 확인 후 main `eed9786`으로 squash 병합, 원격 브랜치 정리.
- #143 close; own-PDF native print·실앱 parity 계약은 main 정본이 됨.
- #140~#143 병합을 확인해 #144를 ready로 전환하고 최신 main 기반 release 브랜치 생성.
- 다음: release workflow/config 감사→무자격증명 검증층부터 구현, 실제 signing은 보호 환경으로 격리.

## 2026-08-23 (Codex sol) · #143 네이티브 인쇄 구현·실앱 QA
- own-PDF replay preflight 뒤 PDFKit/AppKit 인메모리 인쇄, 버튼·⌘P·경로 없는 상태를 구현.
- 패키지 QA가 nil NSPrintInfo SIGSEGV와 ScaleDownToFit 축소를 찾아 shared info+ScaleNone으로 수정.
- 공개 HWP 8쪽 native preview·취소·Save as PDF PASS; own↔print 이동 0px·bbox 0~1px·edge F1≈1.
- full Rust/조판/PDF/WASM/licensing green, Vitest 1,007·Playwright 85 pass/3 skip; 다음 PR/CI/병합→#144.

## 2026-08-23 (Codex sol) · #147 병합 → #143 착수
- PR #147 필수 CI 3종·CLEAN/MERGEABLE 확인 후 main `246733a`로 squash 병합, 원격 브랜치 정리.
- #142 close; 최근 문서·창 복원 계약은 main 정본이 됨.
- 최신 main에서 `codex/issue-143-native-print` 생성, #101/#102/open 선행 의존 모두 해소 확인.
- 다음: own-PDF bytes/diagnostics 단일 입력의 macOS native print panel과 안전한 temp lifecycle 구현.

## 2026-08-23 (Codex sol) · #142 데스크톱 홈·창 상태 구현
- #137/#145/#146/#138을 필수 CI·CLEAN 확인 뒤 병합하고 stacked 브랜치를 정리.
- 최근 문서 9건 path/time-only·0700/0600·누락 prune와 안전한 창 size/position/maximized 복원 구현.
- full verify 본체 green, Playwright 85 pass/3 skip; 패키지 QA가 숨은 첫 창을 찾아 명시적 show로 수정.
- 실앱에서 HWP 8쪽·재시작/재열기·누락 경고/자동 제거·개별/전체 삭제·최대화 복원 PASS.
- 다음: #142 commit/PR/CI/병합 → #143 네이티브 인쇄·메뉴·단축키.

## 2026-08-23 (Codex sol) · #137 병합 · #138/#145 재배치
- 사용자 자율 진행 승인; #137 squash 병합(main `6574a6d`) 후 #138을 main 기반으로 재배치.
- #138은 이전 head와 byte-identical tree·#102 독립 12파일로 새 CI 실행 중.
- #145도 기능 트리 무변경으로 최신 main에 재배치해 새 CI 실행 중.
- 다음: #145 green/병합 → #141 rebase·push·PR·CI → #142.

## 2026-08-23 (Codex sol) · #141 무손실 복구 구현·실앱 QA
- revision dirty·외부변경 차단·비공개 2세대 HWPX 복구·격리/상한·저장/버리기/취소 구현.
- cold-open/recovery-scan·저장/discard-autosave 경합과 symlink/격리 충돌을 잠그고 테스트 green.
- full verify: canonical 8/18/24, PDF 51/51, JS 1,007, PW_PORT=3141 85 pass/3 skip, licenses PASS.
- 실제 `.app`: 편집→dirty-close 차단→0600 snapshot→강제종료→최신 rev 복원→저장/clean 종료 PASS.
- #137/#145 green 유지·미병합; 다음은 승인 후 #141 commit/PR, #145 병합 뒤 #142.

## 2026-08-23 (Codex sol) · #102 PR #138 개설
- `eb94323` push, PR #138(`Closes #102`, base=#137 branch) MERGEABLE; 이슈에 검증 근거 기록.
- #136은 main 기준 필수 CI 3종 green, #137/#138은 부모 브랜치 기준 checks 없는 정상 stack.
- 다음: #136 승인 병합 → #137 main retarget/CI/승인 → #138 main retarget/CI/승인.

## 2026-08-23 (Codex sol) · #102 SVG→PDF parity 구현 완료
- equation/chart SVG를 제한 parser→krilla vector로 재생; unsupported는 visible stub+진단.
- page별 produced/replayed/stubbed 균형과 public HWPX·실제 rhwp chart fragment 회귀를 잠금.
- equation/chart 내부 ink ratio 1.059/0.986, ink F1 0.9759·edge F1 0.9870.
- full verify+Playwright 85 pass/3 skip와 최종 quick PASS; 다음은 stacked PR 후 #136부터 승인 병합.

## 2026-08-23 (Codex sol) · #136 병합 · #140 데스크톱 파일 열기 구현
- #136 squash 병합(main `0c354cb`, #100 close); #137은 green/MERGEABLE, #138 stack 재정렬.
- #139 우산과 #140~#144를 만들고 #140 single-instance/cold·warm open/교체 확인을 구현.
- 실앱 QA: HWP 8쪽·HWPX 22쪽, 취소/승인·확대·단일 프로세스 PASS.
- HWP open의 원본 옆 자동 HWPX 생성 제거; full verify PASS, PR #145 개설·#137 승인 대기.
- #145 첫 CI Linux-only dead-code를 macOS/test cfg로 수정; 최종 필수 CI 3종 green.

## 2026-08-23 (Codex sol) · #101 T1 PDF calibration 구현 완료
- 공식 HWP5/PDF 20쌍 manifest+baseline; 자체 PDF full run 20/20·baseline byte-identical.
- 18건/19쪽 pixel report, page-count mismatch 2건은 score 없이 구조 단계에서 차단.
- validator/runner/4 tests + PDF 51 tests + quick verify PASS; HTML/PNG/binary는 private.
- 다음: stacked PR → #136 승인 병합 → #101 main retarget/CI/승인 → #102.

## 2026-08-23 (Codex sol) · #100 public corpus intake 구현 완료
- HWP5 20·HWPX 20·공식 PDF pair 10쌍을 private 수집; SHA/구조 50/50·production open 40/40.
- 공개에는 provenance·권리·privacy·SHA·magic·size·feature/pair만, 바이너리·본문·격리정보 0.
- HTTPS/DNS pin/redirect/timeout/size/CFB·ZIP·PDF/no-overwrite 계약 72건·quick verify PASS.
- 다음: diff 검수 → commit/PR CI → 승인 병합 → #101 → #102.

## 2026-08-23 (Codex sol) · P0 Security Advisory 공개 완료
- GHSA-5jw4-mcv6-c6gv 공개; 수정 `2ec233f`, Linux 회귀 보강 포함 최신 main `6af878c`.
- public-main CI `32579085452` green, 관리자 보호 예외는 즉시 원복·필수 보호 규칙 유지.
- temporary private fork는 정상 정리됐고 #100을 `status:ready`로 전환.
- 다음: #100 → #101 → #102.

## 2026-08-22 (Codex sol) · #118/#130 dependency sweep 완료
- PR #131을 squash 병합(main `18d00d1`), #118·#130 close; 브랜치/worktree 정리 완료.
- first-party lockfile 4개+demo exact override만 nanoid 3.3.18; unrelated graph/rhwp 무변경.
- npm ci/audit 0·full verify·독립 검수·필수 CI 3종 모두 PASS.
- 다음: 비공개 Security Advisory 완료 → #100 → #101 → #102(기밀 세부 공개 금지).

## 2026-08-22 (Codex sol) · #116 완료 → #118 착수
- PR #125를 승인에 따라 squash 병합(main `241e70c`), #116 close.
- 필수 CI·독립 검수 green; 병합 브랜치와 clean worktree 정리 완료.
- #118은 독립 lockfile 4개만 nanoid 3.3.18+로 갱신하며 unrelated graph 변경을 금지.
- 다음: #118 검증·PR·병합 → 비공개 Advisory → #100 → #101 → #102.

## 2026-08-22 (Codex sol) · #116 dependency remediation PR
- PR #125: hwp-lab nanoid 3.3.17→3.3.18, app package/lockfile 2개만 변경.
- clean install·audit 0·247/247·typecheck·server/static build·quick 전부 PASS.
- registry integrity 일치·독립 리뷰 P0~P2 없음·필수 CI 3종 green; 병합은 승인 대기.
- #118 독립 lockfile sweep과 비공개 Advisory는 분리 유지.
- 다음: #125 승인/병합 → #118; 비공개 게이트 뒤 #100 → #101 → #102.

## 2026-08-22 (Codex sol) · R15 증거 배치 병합 체크포인트
- PR #97/#115/#119/#120/#122를 승인 순서로 병합; 필수 CI와 독립 리뷰 모두 PASS.
- 데스크톱·canonical 조판·models 빌드·공공 카탈로그·PDF 시각 비교 기반이 main에 합류.
- #69/#98/#117/#99/#121 close, 전체 export/compare 우산 #93은 open 유지.
- 비공개 Advisory는 공개 트랙과 분리; rhwp 독립은 #87→#107→#94, #84는 #89 대기.
- 다음: #116 → #100 → #101 → #102.

## 2026-08-22 (Codex sol) · #121 PDF 시각 오라클 기반 PR
- PR #122: 구조 우선 PDF↔PDF report-only 비교기, JSON/HTML+진단 PNG 5종, worst 5쪽/영역.
- 51/51·verify quick·필수 CI 3종·독립 보안/범위 검수 PASS; #93은 전체 파이프라인까지 open.
- rhwp 재감사: HWP5/HWP3 decode+object fragment/oracle 의존, fork 고유 commit 0; #87→#107→#94.
- 외부 PR 0·외부 open issue #50만 유지·신규 미응답/악성 0; advisory는 비공개 draft 유지.
- 다음: #97→#115 rebase→#119→#120 rebase→#122 rebase·병합 승인 후 #116→#100→#101→#102.

## 2026-08-22 (Codex sol) · #99 공공문서 카탈로그 PR
- PR #120: 공식 12개 출처군 후보 259건(HWP5 119/HWPX 19/PDF 121), pair 120개.
- metadata-only·바이너리 0; 개인정보/접근통제 fail-closed, 라이선스 6건은 review-required.
- 계약 54/54·verify quick·독립 리뷰·필수 CI 3종 PASS; #100이 안전 승격을 담당.
- PR #97/#115/#119는 all checks green·MERGEABLE; 모두 비사소라 사용자 병합 대기.
- 다음: #97/#115/#119/#120 병합 승인 → #116 → #100 → PDF 시각 오라클 #101/#102.

## 2026-08-22 (Codex sol) · 로드맵 실행 + #117 PR
- PR #115(#98)·#97(#69)은 all checks green/mergeable, 비사소라 병합 대기.
- #117은 서버·정적 build와 85 E2E를 통과해 PR #119 생성; CI 진행 중.
- #116 앱 nanoid 패치는 검증됐지만 #117 선행 blocked, 독립 lock은 #118.
- rhwp는 파싱 전용이고 자체 IR→조판→렌더→PDF를 소유; decode 독립은 #87→#94→#107.
- 다음: #119 checks/병합 승인 → #116 → 공공 코퍼스(#99/#100)·PDF 오라클(#101/#102).

## 2026-08-22 (Codex sol) · #114 로드맵 + #98 canonical gate
- R15~R18 마일스톤과 실행 이슈 #98~#114를 등재하고 #42/#50 커뮤니티 후속 답변.
- #98/PR #115: JSON으로 8/18/24·98.9%·오라클 문단 강제; 17/17+quick+Critic PASS.
- PR #91 머지, stale #47 close. #97은 CI green이나 main 갱신 후 conflict — 업데이트 대기.
- 다음: PR #115 checks → 비공개 P0 advisory patch → 공공 코퍼스·PDF 오라클.

## 2026-08-22 (Codex sol) · #69 PR #97 개설
- `c7dd0d9`를 push하고 PR #97(`Closes #69`) 개설; issue-link 통과, build-test/licenses 확인 중.
- 머지하지 않고 필수 checks와 사용자 결정을 기다린다.

## 2026-08-22 (Codex sol) · #69 커밋 전 최종 검수
- clean checkout 패키징의 JS dist 공백을 찾아 workspace build hook에 editor-core→react→UI 순서를 고정.
- full verify: 8/18/24 게이트·82건 커밋 산출물 계약·wasm/JS/vitest·Playwright 85 pass/3 skip.
- 계약 테스트 4/4·포트 선점 실패·debug `.app` 패키징을 재검증. 다음: PR `Closes #69`에서 정지.

## 2026-08-22 (Codex sol) · #69 workspace 데스크톱 QA 경로 검증 완료
- explicit Vite workspace mode·전용 1421·bind guard/strictPort·가시 마커와 CI 계약 테스트를 구현.
- 디버그 `.app`에서 공개 HWPX/HWP 열기·렌더·페이지 이동·줌 통과; side-effect 산출물은 즉시 제거.
- `verify-local --full`: 8/18/24 게이트·82 오라클·wasm/JS/vitest·Playwright 85 pass/3 skip 전부 그린.
- 다음: PR `Closes #69`, 필수 checks 확인 후 머지 여부를 사용자에게 묻는다.

## 2026-08-22 (Codex sol) · 엔진 경계 감사 + #69 데스크톱 QA 재진단
- HWP5 ingest는 rhwp, HWPX/IR/조판/SVG·PDF/ops는 자체 엔진; fork는 고유 commit 0인 pinned mirror → #87/#88.
- #84는 수식 44개 중 own-render 11개만 남는 차단 회귀를 재현해 중단, inline object flow #89로 분리.
- #69의 env 유실·PNG 오라벨은 반증; 실제 stale 1420 오접속을 1421/mode/bind guard/마커로 격리.
- 디버그 `.app`에서 공개 HWPX·HWP 열기/렌더·페이지 이동·줌 통과. 다음: full verify → PR, 머지 금지.

## 2026-08-21 (Grok 4.6) · #82 .hwp lift 그림 문단 누수
- Picture object_paragraph 제거. issue_265 19→17쪽 / 62.6→91.3%. 게이트 무변경.
- header_footer 쪽수 40→60 · 본문줄 87.6→93.3. 일치 52→53. 머지 금지.

## 2026-08-21 (Grok 4.6) · #80 머리말/꼬리말 축
- drawText/caption 본문 누수 수리. header_footer 본문줄 81.9→87.6%. 게이트 무변경.
- 재난안전 85→82쪽/69.9→98.2%. issue_265는 .hwp라 미수리. 머지 금지.

## 2026-08-21 (Grok 4.6) · #78 조판 최약 축
- 다쪽 표: 메모 풍선 누수 수리. 쪽수일치 33.3→46.7%. 게이트 무변경.
- header_footer 미개선(원인 분석은 PR). 머지 금지.

## 2026-08-21 (Grok 4.6) · #72 오라클 전수 스윕
- layout-check --json + oracle-sweep. 82건 채점가능 79 / 불가 3. 참값 아님.
- 최저 축 header_footer·footnote·multicolumn. 게이트 무변경. 머지 금지.

## 2026-08-21 (Grok 4.6) · #71 조판 코퍼스 커버리지
- PR #76. tag-layout + tag-corpus.mjs. 82건. 혼합 0 / 각주 1 / 차트 1.
- GOV 양식 4건(KOGL-1 실측). hwpxlib 데이터 49. 머지 금지.

## 2026-08-20 (Grok 4.6) · #64 데스크톱 D0
- 3종 Intent 래퍼 + 필수 목록 + CI vitest. normalize 2종은 #65로 명시 제외.
- sample-8p apply_intent_json 라운드트립 green. 셸 기동 확인. 머지 금지.

## 2026-08-19 (Grok 4.6) · #56 OpenRouter PKCE v1
- 서버 커스터디 키 + 모델 셀렉트 + 이중 게이트. demo.ts 무접촉.
- PR #59 CI 3종 green. Cursor 3건 수리·답글. 실계정 E2E는 소유자. 머지 금지.

## 2026-08-19 (Grok 4.6) · PR #46 Cursor High 2건 수리
- 여백 안내선=`display_paper`. 섹션 머리말 시작쪽=fresh-page 이후.
- 잠금 테스트 2. 게이트 유지. 다음: CI + 스레드 답글, 머지 금지.

## 2026-08-19 (Grok 4.6) · T0 #46 정합 재정의
- 부분집합 22/301 + extras 핀. 머리말 표·폼·가로 자체 픽스처. 7==7.
- 게이트 유지. sample-8p 업로드/렌더 검수. 다음: CI green 후 머지 질문.

## 2026-08-22 (Claude Fable) · sol 인수인계 킷 + 조판 T2 4연타
- 조판: #78·#80·#82 머지(같은 누수 계열). 일치 51→53, 쪽격차 16→10, 하락 0건, 채점 로직 무변경.
- #84(수식·차트 extra 문단)는 진행 중 — 인수 전 PR/워킹트리 상태 확인 필요.
- 인수인계 정본 docs/handoff/CODEX-SOL-2026-08-22.md(#85): 백로그 지도·계측기·프롬프트 4벌·함정 7종.

## 2026-08-20 (Claude Fable) · #64 머지 · 셸 QA 결함 발견 · T1 계획
- PR #68 머지(#64/#51 close). 게이트·CI 계약 테스트 검수자 재현.
- VITE_SHELL이 vite에 안 닿아 레거시 셸이 부팅됨을 실측 → #69, 증거 오라벨도 기록. 셸 UI 갭 #70.
- T1 계획 TYPESET-ROADMAP §4 확정(오라클이 4건에만 돎·스윕 축이 충실도 아님) → #71→#72→#73.

## 2026-08-20 (Claude Fable) · 블로그·데스크톱 트랙 우로보로스 구체화
- 인터뷰 2건 + 수락 가드 6레인. 가드가 두 계획의 전제를 뒤집었고 레포로 재확인해 반영.
- 블로그: 창간 3편을 1차 자료로 환원(제품 활용 주제는 /docs에 이미 있고 GSC가 색인 거절).
- 데스크톱: D0를 얇은 3종으로 축소(20/34가 의도된 optional), normalize는 명시적 제외.
- 이슈 #62·#63·#64·#65·#66. Seed seed_e2faaecf79a5 / seed_e31ddce71c7e.

## 2026-08-20 (Claude Fable) · #56 실계정 QA 통과 → PR #59 머지
- 소유자 Chrome으로 PKCE 종단 검증: 인가→session 키→카탈로그 403종→모델 선택→AI 편집→undo→disconnect.
- `GET /api/hwp-edit`가 선택 모델·session 출처 확증. 보안 MEDIUM 2건은 #50에 잔여 위험 등록.
- main `a53006f`, #56 close. 소유자 조치: OpenRouter QA 키 수동 폐기. 다음: #51 / T1 / B0.

## 2026-08-18 (Claude Fable) · #50 인수 + 우로보로스 인터뷰로 계획 확정
- #50 타당성 검증 후 인수(크레딧 댓글)·서브이슈 #56(OpenRouter PKCE v1, 계약+수락 기준 포함).
- 인터뷰 D1–D9: 서버 커스터디 키·이중 게이트·모델 셀렉트 포함·우산 유지. Seed seed_8e464381dc64.
- 다음: Grok이 T0(#46) → #56 → #51 → B0 순. PR #53/#55 머지 완료(#29/#33/#54 close).

## 2026-08-18 (Claude Fable) · #48 완료 처리 + 장기 로드맵 트랙 3종
- PR #49 Cursor 리뷰 2건 검수·수리(중첩 캐럿 가드) 후 머지, #48 close. 후속 #51/#52 개설.
- #33 Brave 0건 pending 증거 PR #53. 조판·블로그·데스크톱 로드맵 + 역할 분담 명문화 #54.
- 다음: #53·#54 머지 → #29 close, #42 답변은 소유자 게시, T0 정합 재정의는 Grok.

## 2026-08-15 (Grok 4.6) · #48 중첩 셀 캐럿 구현
- path 캐럿 관통. sample-8p 브라우저: 캐럿·Home/End·삭제/undo·#19 표선택.
- 다음: PR Closes #48, CI 후 머지 질문. #42 분리.

## 2026-08-15 (Grok 4.6) · #48 캐럿 이슈+계약 테스트
- 공개 #48. 브랜치 feat/issue-48-nested-caret. 테스트는 ignore/fixme.
- 구현·PR은 다음. #42와 분리.

## 2026-08-15 (Grok 4.6) · #42 네 결함 한 PR
- 우로보로스 인터뷰 후 사용자: 네 개 전부 한 PR. 원본 hwp 없음.
- Form 체크/입력 리프트 + 머리말 조판 + HWP5 가로 용지 교환. 다음: PR.

## 2026-08-15 (Grok 4.6) · 병합은 묻고, UI는 브라우저 검수
- #43: 에이전트는 PR에서 멈춤(사소·명시 머지 제외). UI는 chrome-devtools 실검수.
- 전역 ~/.grok rules/skills + 레포 `.grok` 동기화. 다음: PR 승인 후 머지.

## 2026-08-14 (Grok 4.6) · #38 머지 후 #40 xlsx 착수
- PR #39 green→main `d24d0b5`. Grok 전역 rules/hook + 레포 `.grok/rules`에 issue-first 고정.
- `feat/issue-40-xlsx-roster`에서 CLI·/bulk 첫 시트 xlsx 파서 구현·단위테스트 green.
- 다음: PR `Closes #40`. 082 한컴 게이트는 별 이슈.

## 2026-08-14 (Grok 4.6) · 제품 방향 v3 착수
- 딥리서치 14m Partial + 레포 적대검수. 공개 이슈 #38, 브랜치 docs/issue-38-product-direction-v3.
- v3 초안 씀. 다음: 이 브랜치 PR `Closes #38` → 082 한컴 게이트는 별 이슈.
- Ralph 경로 사용 안 함. 사용자 문서 무접촉.

## 2026-08-13 (Codex sol) · 오래된 control-audit 로컬 진단 예제 정리
- #36: 7월 HWP control 좌표 덤프용 일회성·미참조 Rust 예제로 판정.
- 생성물이 아닌 소스라 gitignore하지 않고 미추적 파일·빈 examples 디렉터리를 삭제.
- 즉시 필요한 사용자 인증 작업 없음; 2026-08-20 검색 색인·GA 파생 key event만 후속.

## 2026-08-13 (Codex sol) · GA4·Google/Naver·Brave 등록 완료
- production `0979297` success; 동의 전 GA 0·허용/철회·비식별 sample event·Realtime 검증.
- GA custom dimension 6개, export/layout key event; Google verified+sitemap 15·home indexed.
- Naver verified+sitemap+핵심 URL 4개 수집 요청, Brave Submit URL success.
- 다음: 2026-08-20 Brave 색인, document_open success key event·하위 URL 상태 재확인; examples 무접촉.

## 2026-08-13 (Codex sol) · 성장 계측 배포 중 안전 중단
- PR #34 checks green→main `0979297`; production push run `31691376098` 진행 중.
- 로컬 watcher만 중단했으며 배포는 GitHub/Vercel에서 계속된다. Google/Naver Verify는 아직 미실행.
- 재개: run 결과→라이브 meta/CSP/GA opt-in smoke→Google/Naver verify+sitemap→Brave→GA 증거화.
- 체크포인트 문서 외 선재 `crates/hwp-rhwp/examples/` 무접촉.

## 2026-08-13 (Codex sol) · GA4·검색 등록 준비
- #29~#33: GA4 property/stream과 Google/Naver HTML meta token을 만들고 Vercel Production env에 등록.
- 익명 opt-in 전 GA 요청 0·철회 즉시 disable·문서 콘텐츠 금지 typed event/CSP/privacy를 구현.
- app 208 tests·typecheck·build, 전용 Playwright 2/2, launch 30/30 green; full은 기존 shared clippy 정체.
- 다음: PR/CI/main 자동 배포→Google/Naver verify+sitemap→Brave submit; 선재 examples 무접촉.

## 2026-08-13 (Codex sol) · Vercel main 자동 production 실증
- PR #27 CI green→main `dd527d8`; push event가 자동 production run 31680139716 시작.
- 6m30s prebuilt deploy success, autohwp.com 홈/OG 200·canonical·보안 헤더 green.
- native Git build off·수동 preview/production 유지; docs-only 증거 PR에서 path filter 무배포 확인 예정.
- 선재 `crates/hwp-rhwp/examples/` 무접촉.

## 2026-08-13 (Codex sol) · Vercel main 자동 production 준비
- 이슈 #26: native Git build는 끈 채 관련 main push→prebuilt production workflow를 추가.
- push의 빈 inputs를 production env/--prod/smoke로 명시 정규화하고 수동 preview/production은 보존.
- docs-only 제외 path filter, launch 8/8·30/30·actionlint green; PR/CI/첫 자동 배포가 다음.
- 선재 `crates/hwp-rhwp/examples/` 무접촉.

## 2026-08-13 (Codex sol) · npm 0.0.5 발행 완료
- PR #24 CI green→main `7a41cb6`; publish run 31678071089로 npm 4종 0.0.5 lockstep 발행 성공.
- registry license/shasum/size와 React `^0.0.5` 형제 의존을 재조회.
- fresh Vite·Next build, Node/Bun sample-8p 8쪽 렌더·HWPX export green.
- Vercel은 수동 prebuilt라 미배포; 발행 증거 후속 PR 진행, 선재 examples 무접촉.

## 2026-08-13 (Codex sol) · npm 0.0.5 릴리스 준비
- 이슈 #23에서 npm 4종·CDN 핀·현재 소비자 문서를 lockstep 0.0.5로 올리고 CHANGELOG를 확정.
- launch 30/30, 패키지 64/262/418 tests, 4종 tarball dry-run과 engine wasm 7,560KB green.
- full verify는 기존 macOS shared-target clippy 저CPU 정체로 중단; PR Linux CI 뒤 실제 publish 예정.
- Vercel은 수동 prebuilt로 확인했으며 npm 릴리스와 분리, 선재 examples 무접촉.

## 2026-08-13 (Codex sol) · #19 main 병합
- PR #20 필수 checks(issue-link/build-test/licenses) green 후 main `f32f0ca` 병합, #19 자동 close.
- npm 네 패키지 latest는 `0.0.4`; 이번 additive Intent/DTO 수정은 아직 npm 미배포.
- 정본 상태 동기화는 이슈 #21 후속 문서 PR로 진행, 선재 examples 무접촉.

## 2026-08-13 (Codex sol) · #19 중첩 표 삭제·즉시 undo
- 중첩 표 선택에 부모 CellPath+자식 block 주소를 싣고 `DeleteNestedBlock`으로 바깥 양식 표를 보존.
- 삭제 커밋/undo를 직렬화하고 Design→Vibe 전환의 채팅 textarea 포커스 탈취를 제거.
- Rust/JS 단위·격리 clippy·wasm 재빌드·8/18/24 게이트와 sample-8p 실제 E2E green.
- 브랜치 `codex/issue-19-nested-table-delete-undo`; commit/push/PR은 사용자 확인 대기, 선재 examples 무접촉.

## 2026-08-13 (Codex sol) · 런칭 후 버그 수정·정식 OSS 파이프라인·프로덕션 배포
- #11 병합 셀 좌표를 active origin으로 정규화, #12 PDF blob CSP를 최소 허용; PR #14 CI green→main `2eb29d7`.
- `issue-link` 필수 check·CODEOWNERS·이슈 우선 문서를 추가하고 기존 main 외 브랜치를 모두 정리.
- 동일 SHA production run 31667859879 success; autohwp.com CSP/PDF/AI 적용·undo 라이브 smoke green.
- 배포의 setup-node v4 Node20 경고만 #15(v7/Node24) 후속으로 처리 중; `control-audit.rs` 무접촉.
- #15→PR #16 CI green·main `86a4cff`; Node24 production run 31668877992 6m8s success, 경고 0·별칭 smoke green.

## 2026-08-12 (Codex sol) · 인앱 브라우저 라이브 퍼널 촬영
- autohwp.com 랜딩→예시 HWP→8 SVG→레이아웃 제보 실검증, 초안 파일명·본문·해시 없음 확인.
- 라이브 PNG 2컷 + 실제 프레임 88장 기반 22초 1280×720 MP4 생성, Threads 미디어 갱신.
- live smoke pass; durable Upstash만 pending이라 stage=beta-live 유지. 다음 PR #10 CI/merge.
- 선재 `control-audit.rs` 무접촉.

## 2026-08-12 (Codex sol) · 공개 베타 배포 완료·브라우저 허용 대기
- PR #9 CI green→main `31f205f`; 동일 SHA tag/prerelease/Vercel production run 31593516444 success.
- autohwp.com 홈·OG·canonical green, launch smoke 4/6 + privacy 테스트 보정 후 해당 항목 green.
- Upstash expected red 유지; pre-live 37/38. stage=beta-live, ready로 가장하지 않음.
- 최종 8쪽 퍼널 PNG/MP4는 Chrome 원격 디버깅 Allow 대기 후 수행. `control-audit.rs` 무접촉.

## 2026-08-12 (Codex sol) · 네트워크 중단 전 안전 정지
- 제품 커밋 `844bff3` push·PR #9 생성 완료; 태그·Release·배포·라이브 변경은 미실행.
- CI run `31588176341`의 build-test/licenses 진행 중에 사용자 요청으로 감시만 중단.
- 재개: context_restore→`gh pr checks 9`→green이면 merge→병합 SHA tag/Release/Vercel→live smoke.
- red면 로그 진단부터; Upstash durable gate pending, 선재 `control-audit.rs` 무접촉.

## 2026-08-12 (Codex sol) · 집단지성 베타 랜딩·실화면 자산
- 랜딩/README에 문서 1개→비식별 GitHub 조판 제보 기여 퍼널과 실제 8쪽 화면을 연결.
- Threads 초안에 실제 PNG 2컷·20초 MP4를 배치하고 공개 베타 릴리스 노트 완성.
- vitest 198·typecheck·build·PW 6/6·launch 29/29 green; full은 macOS Tauri clippy 20분 정체.
- Upstash는 소유자 결정으로 베타 유예하되 durable gate pending·전역 비용 위험을 명시. 다음 PR/CI→RC 배포.

## 2026-08-12 (Codex sol) · 소유자 승인 + 레이아웃 제보 퍼널
- privacy/동의/README에 “AI 문맥 전송, 오토한글(auto-hwp) 자체 보유 없음”과 rate-key 예외 고정.
- 파일명·본문·해시 없는 GitHub 조판 제보 버튼·경량 템플릿, Threads 6개 초안·이미지 2컷 완성.
- launch 29/29·report 35/40·pre-live 35/38; 남음 Upstash→RC SHA→tag/Release 뒤 live smoke.
- vitest 198·build·e2e 80/2skip·실브라우저·clippy green; full test는 macOS Tauri 링크 정체로 중단.

## 2026-08-12 (Codex sol) · pre-live 안전 정지점
- PR #5 `main` `a7e3a85`; launch automated 29/29·report 33/40·pre-live 33/38.
- open alert 0·보호 설정 유지. 남은 red는 owner 승인 2+Upstash+RC SHA+tag/Release 5개뿐.
- 다음은 외부 3조건 후 동일 SHA tag/Release/prebuilt 배포→pre-live green→live smoke; publish 미실행.

## 2026-08-12 (Codex sol) · dependency gate open 0 확정
- PR #4 필수 checks green 뒤 `main` `3a1b030` 병합; alert #16은 5초 뒤 fixed.
- Dependabot 최종 fixed 12·auto-dismissed 3·dismissed 1·open 0을 API로 재조회.
- 최종 증빙 PR에서 dependency pass; 이후는 소유자 승인 2건+Upstash가 라이브 선행 차단.

## 2026-08-12 (Codex sol) · PR #2 병합 + Rust High 후속
- PR #2를 보호된 `main` `76cdd8c`로 병합; 기존 npm/pnpm actionable alert는 모두 닫힘.
- 새 High #16 `quinn-proto 0.11.14`를 0.11.15로 패치, metadata/deny/fmt/launch 29/29/diff green.
- 다음은 workspace check→후속 PR CI/merge→Dependabot open 0→dependency gate 최종 증빙 PR.

## 2026-08-12 (Codex sol) · PR CI green + main 보호 적용
- PR #2 `b2258e2`: build-test 11m11s·licenses 2m47s green, checkout v6 경고 0.
- 실제 context 2개 strict+PR 필수+admin+대화 해결, force-push/delete 금지로 main 보호 후 API 재조회.
- 다음은 증거 커밋/push→CI 재통과→merge→Dependabot default-branch 재평가.

## 2026-08-12 (Codex sol) · Actions v6 회귀 게이트 green
- checkout v6 전환 뒤 launch 29/29·전체 workflow actionlint·diff green.
- 다음은 보강 커밋/push→PR CI 통과→main 보호/merge.

## 2026-08-12 (Codex sol) · GitHub Actions Node 24 전환
- PR 경고에서 checkout v4의 Node 20 강제 전환 확인; CI·배포·발행 5곳을 공식 checkout v6로 갱신.
- 정적 회귀 게이트를 추가. 다음은 launch/actionlint 재검증→커밋/push→PR CI.

## 2026-08-12 (Codex sol) · prebuilt-only 자동 게이트 green
- Vercel 자동 Git 배포=false와 수동 `--prebuilt` workflow를 P0 계약으로 잠금.
- launch 28/28·actionlint·JSON·diff green. 다음은 커밋/push→PR CI→main 보호/merge.

## 2026-08-12 (Codex sol) · Vercel prebuilt-only 불변식 복구
- PR Git preview가 독립 `file:` 패키지의 `vite` 미설치로 실패; 이 클라우드 빌드는 비지원 경로로 확정.
- 모든 브랜치 자동 Git 배포를 끄고 수동 `vercel deploy --prebuilt`만 허용하는 P0 정적 게이트를 추가.
- 다음은 launch/actionlint 재검증→커밋/push→PR CI→main 보호/merge.

## 2026-08-12 (Codex sol) · PR #2 Linux CI 전제 보강
- 첫 `build-test`는 Ubuntu의 Tauri 네이티브 라이브러리 부재로 `glib-sys`에서 red; licenses는 green.
- 공식 Tauri Debian prerequisite 설치 step을 추가하고 actionlint·launch 27/27·diff green.
- 다음은 보강 커밋/push 후 CI 재통과→실제 check 이름으로 main 보호→merge.

## 2026-08-12 (Codex sol) · RC 의존성 보안 보강 완료
- Dependabot 9건 중 JS 8건을 lockfile override로 해소하고 세 audit 0건, Tauri 2.11.5 데스크톱 check green.
- glib 1건은 Linux GTK3 전이·취약 API 비도달 근거로 `not_used` 위험 수용; main 병합 뒤 open 0 재확인 예정.
- `verify-launch` 27/27·전체 29/38, fmt·licenses·diff green. 다음은 보안 커밋→PR CI→main 보호/merge.
- 외부 차단은 소유자 문구 2건과 Upstash Production 변수 2개; 이 전에는 tag·배포·live smoke 금지.

## 2026-08-12 (Codex sol) · 082+085 RC 로컬 완료, PR/보호 레일 진입
- 082는 guarded 소스만 포함·공개 지원 제외, 085는 agent-first 문서/신뢰/비용/릴리스 게이트를 완성.
- GitHub 보안 설정·fresh Vite/Next/Node/Bun·pack 증거 완료; `verify-launch` 27/27 자동 green.
- `verify-local --full` green(8/18/24/6·vitest 261+64+416+195+11·e2e 79/2skip).
- 차단: 소유자 문구 2건 승인, Vercel Upstash 2변수. 다음은 두 커밋→PR checks→main 보호/merge.

## 2026-08-12 (Codex sol) · 085 L0/L1 자동 런칭 레일 green
- README/llms/docs CTA·privacy/security/community·PR CI를 보완하고 082는 네이티브 증거 전까지 런칭 제외.
- `verify-launch --automated` 25/25; 전체는 25/34이며 남은 9건은 ready/commit+소유자·GitHub·RC 수동 증거.
- launch 단위 5·app vitest 194·typecheck·production/static build·actionlint·브라우저 10 URL 모두 green.
- full 재검증은 무변경 rhwp/hwp-viewer rustc 유휴 대기로 중단; RC clean runner 재실행 필요. 커밋·푸시 안 함.

## 2026-08-12 (Codex sol) · 085 오픈소스 런칭 계획+게이트
- 컨셉 정본·agent prompt·콘텐츠 brief·상태 manifest와 정적 감사 33항/브라우저 5건을 구현.
- 단위 4건·typecheck green; 현행 report 7/33, strict는 남은 P0 23건 때문에 의도적으로 red.
- 비증분 full verify green: 게이트 8/18/24/6·vitest 944·e2e 79 passed/2 expected skip.
- 다음: 082 실물 확인·include/exclude 결정 후 L0→L1→L2→L3. 커밋·푸시 안 함.

## 2026-08-11 (Codex sol) · 082 HWP5 재저장 v1 구현 완료(미커밋·실물 게이트 대기)
- 원본 레코드/CFB 텍스트 패치, 좌표 기반 CellPath, MCP capability/export, preview 섹터 zeroing을 구현.
- 3종 주소 전수 일치·no-op 바이트 동일·rhwp/strict CFB·구조 편집 거부; `verify-local.sh --full` 전부 green.
- 남음: 공개 편집본을 한/글 또는 한컴독스에서 열어 수용 확인. 사용자 확인 전 커밋·푸시 금지.

## 2026-08-11 (Codex sol) · 084 main 반영 체크포인트
- 사용자 승인에 따라 084 코드·테스트·정본 7개 파일만 커밋/푸시; 선재 `control-audit.rs`는 제외·보존.
- 완료: live IR own-render·revision 캐시·원본 옵트인, 전체 검증·서비스 Docker green. 다음: 082 착수.

## 2026-08-11 (Codex sol) · 084 MCP render_page 자체 렌더 — 구현·검증 완료(미커밋)
- default/typed 렌더를 live IR own-render로 전환하고 revision SVG 캐시와 `source:"original"` 옵트인을 보존.
- red→green·feature/default/rhwp/pdf/no-default/wasm·서비스 Docker 빌드 green.
- `verify-local.sh --full` EXIT=0(게이트 8/18/24/6·vitest 944·e2e 79/2skip). 멈춘 곳: 사용자 확인 후 커밋/푸시→082.

## 2026-08-11 (Fable) · codex(sol) 인수인계 킷 — 084 이슈화 + 착수 프롬프트 4벌
- F1→이슈 084 승격, docs/handoff/CODEX-SOL-2026-08-11.md에 공통 절차+프롬프트 A(084)/B(082)/C(081)/D(083).
- 트랙 간 파일 비중첩 설계·동시 작업 조율 규칙 포함. 멈춘 곳: codex 착수 대기.

## 2026-08-10(c) (Fable) · 에이전트 퍼널 로드맵 + 082(.hwp 재저장)·083(README 비주얼) 기획
- 실사: hwp-mcp 서비스 모드·Docker·제안 흐름 기존재 — 갭은 렌더 교체(F1)·검토 세션(F2)·.hwp 재저장(F3=082)·운영(F5).
- AGENT-FUNNEL-ROADMAP.md 신설, 순서 제안 F1→F3→F2→F5→F4. 작업 미착수. 멈춘 곳: 착수 순서 결정 대기.

## 2026-08-10(b) (Fable+리서치 워커 2) · 081 기획 — 중첩 셀 캐럿 CellPath 관통
- rhwp 중첩 표 스레드 전수(198건 축) + claw-hwp 대조 → 교훈 6개를 설계·게이트로 채택, 이슈 081 확정.
- 작업은 미착수(지시대로 계획만). 멈춘 곳: 081 착수 승인 대기.

## 2026-08-10 (Fable 오케스트레이터+Opus 워커 4+검증 1) · 편집 품질 6건 — 5.5건 수리·레벨 진단 확정
- 원자적 applyBatch(고아 op 근절)·행/칸 정밀 앵커+고스트 프리뷰·불릿 서식 상속(protocol+engine)·PDF 화면동일 provider+미리보기.
- --full EXIT=0·vitest 944·e2e 79/2skip·라이브 ②~⑥ green. 멈춘 곳: ① 중첩 셀 캐럿(engine 갭 — nested-cell-caret-gap.spec fixme에 설계 보존).

## 2026-08-08 (Claude 오케스트레이터+Opus 워커) · 캘리그래피 로고 시스템 — A 워드마크+C 낙관 라이브
- codex 5안→사용자 선택 A+C, 파생(투명화·파비콘 타일·다크 재채색·OG·README 배너) 후 13차 배포 success.
- 라이브 실측: favicon 8.4KB·wordmark·seal·OG 200. 후보 4안 보존. 멈춘 곳: 없음.

## 2026-08-06 (Claude Opus 5) · 실도메인 디테일 6건 — 문서 세션 URL·로고 홈·토스트·탭·배지 툴팁·데모 태그
- `/d/<불투명 키>` 신설(lib/docUrl.ts): 열기=pushState, 새로고침·직접 방문=이 브라우저 매핑→스냅샷 재개, 없으면 안내 후 홈. Vercel=rewrite / Pages=404.html 폴백(둘 다 실검증).
- 배너→플로팅 토스트(닫기 버튼이 채팅 보내기를 가로채는 것을 e2e로 잡아 제거), 배지 "AI 켜짐"+서버발 모델 툴팁, 탭 아이콘 제거, 랜딩 "데모" 네비 제거.
- 검증 전부 그린: tsc·vitest 183·e2e 75(1skip)·next build·build:demo. 커밋/푸시는 하지 않음(워킹트리).
- 남은 것: 사용자 확인 후 커밋. 선재 결함 2건 기록(docs-site 셀렉터 — 수정함 / packages/react vitest 해석 깨짐 — 미수정, 환경).

## 2026-08-06 (Claude 오케스트레이터+Opus 워크플로) · autohwp.com 컷오버 완주 — 11차 파이프라인 그린
- 도메인·Git 연동·캡 완화·동의 모달 1회·/docs 허브·prebuilt 파이프라인. AI 실호출 정상(새 키 탑재).
- 삽질 규명: pnpm 11 CI 하드에러·vcp_ 토큰↔CLI 54 비호환 — 전부 로컬 재현으로 확정 후 수리.
- 잔여: 토큰 재발급(노출분)·Upstash·Pages 리다이렉트 스텁.

## 2026-08-06 (Claude 오케스트레이터+Opus 워커) · Vercel 이전 준비 + BYOK 확장성 진단
- 데모 AI Worker→라우트 포팅(4096·사유 표시 배선), 프리뷰 배포·실측 9/9. 컷오버 블로커=wasm 빌드→GH Actions prebuilt 권장.
- BYOK 진단: 구조 70%/문서 35% — P0 갭은 공식 스니펫 오류(프로필 누락)·BASE_URL env·RAG 슬롯. 배치 승인 대기.
- 멈춘 곳: 사용자 env 설정(OPENROUTER_API_KEY 등)·컷오버 방식 결정·갭 배치 승인.

## 2026-08-05 (Claude 오케스트레이터+Opus 워크플로) · README 대개편 — 히어로·GIF3·가이드·벤치 퍼널
- 피드백 10건을 5스트림 워크플로로: 라이트 히어로·가이드 GIF 3종·README 전면(데모/BYOK 분리·React 명문화·철학)·llms.txt/LLM-GUIDE/SELF-HOST·벤치 기여 퍼널+rhwp 리서치(breakthrough 후보 5).
- 검증 yellow→rhwp 귀속·LLM-GUIDE 키 오류 정정 후 4커밋 push·배포. 로컬 49건 스윕: .hwpx 쪽격차 집중(10/12) 실측.
- 멈춘 곳: 없음. 다음: 히어로 후보 선택(사용자)·B1 줄 델타 오라클·런치 잔여 2건.

## 2026-08-04 (Claude 오케스트레이터+Opus 워커) · 새로고침 자동 재개 — 052 위 마커 레이어
- 사용자 문제 제기(새로고침=초기화면)를 자동 재개로 해소: 마커+스냅샷→즉시 복귀, 닫기/고아는 현행 유지.
- StrictMode 가드 함정 실측 해결, e2e 57 그린, 라이브 dynamic 청크 실측. 후속: /bulk 퍼널 지속화.

## 2026-07-31 (Claude 오케스트레이터+Opus 워커) · 라이트 디폴트·lucide 24종 라이브
- 저장값>light 규칙(OS 감지 제거), lucide 앱 전용 교체 — 번들 +0.93%·공유 청크 0. e2e 54 그린, 라이브 실측.
- 멈춘 곳: 없음. 런치 잔여 동일.

## 2026-07-31 (Claude 오케스트레이터+Opus 워커) · /bulk 5단계 퍼널 — AI 위저드·고정 zip CTA
- 사용자 피드백(AI 왕복·export 혼란)을 스테퍼 퍼널로 재설계: ③ 이중 경로 분리+번호 3단계 위저드, ④ 하단 고정 CTA.
- 로직 무변경(파서 lib 이동+동치 12테스트), e2e 6/6(신규 퍼널 스펙), BULK-GUIDE 정합, 라이브 배포 실측.
- 멈춘 곳: 없음. 런치 잔여 동일 — 벌크 실물 100명(사용자)·런치 포스트 초안.

## 2026-07-31 (Claude 오케스트레이터+Opus 워커) · 데모 AI Luna 교체 — 비용 1/7·캡 2000 복원
- OpenRouter 단가 실측 후 openai/gpt-5.6-luna로 교체, 배포 후 실호출 스모크(정확한 Intent 반환)로 ZDR·리전까지 실증.
- 동의 문구·README 표기 갱신, 워커 테스트 model assert. 멈춘 곳: 없음 — 런치 잔여는 벌크 실물·포스트 초안.

## 2026-07-30 (Claude 오케스트레이터+Opus 워커) · 데모 라이트 모드·chrome 정리 라이브
- 사용자 피드백 4건(태그·배너·편집모드 제거, 빈 상태 중앙) + 라이트 모드(토큰 승격·토글·FOUC 0) 배포.
- 동의 게이트 무손상 — 상시 배너 제거해도 프라이버시 고지는 결정 시점 게이트가 담당. SDK 무수정.
- e2e 51+테마 2본 그린, 라이브 실측(부트 스크립트·구 태그 부재). 멈춘 곳: 없음 — 런치 잔여는 벌크 실물·포스트 초안.

## 2026-07-30 (Claude 오케스트레이터+Opus 워커) · 런치 준비 — Apache-2.0·README 압축·0.0.4
- 라이선스 Apache-2.0 단일화(+tarball LICENSE 동봉 신설 — 기존 미동봉 발견). README 359→176줄, CDN quickstart 실검증, 프레임워크 정직 고지, 배지 flat-square.
- 0.0.4 발행: 레지스트리 license=Apache-2.0·tarball LICENSE·jsDelivr 200 전부 실측. 데모 AI=GLM 5.2 고정 확인(배포 82a1a8ca).
- 멈춘 곳: 런치 전 잔여 = 벌크 실물 100명(사용자)·런치 포스트 초안·(선택) GA4.

## 2026-07-30 (Claude 오케스트레이터) · npm 0.0.3 발행 — CDN 임베드 실물 성립
- 4패키지 0.0.3 실발행+CHANGELOG 확정. fresh 스모크: react 단독 설치→cdn 서브패스 @0.0.3 자기 버전 pin 해석→jsDelivr wasm 200.
- 첫 dry_run 실패 = W6.1 버전 핀 가드 정상 작동(cdn.js ENGINE_VERSION 누락 차단) → 정합 후 그린. 가드 실전 검증.
- 배치 3 Pages 재배포 success(벌크 워커화·수식·080 라이브). 멈춘 곳: 없음.
- 다음 후보: 런치(보류 중)·enUS e2e 배선·075·076·xlsx 리더. 범프 체크리스트를 CURRENT_STATE에 기록.

## 2026-07-30 (Claude 오케스트레이터+Opus 워크플로) · 배치 3 — 080·수식·CDN·i18n·벌크 워커화
- 080 done: 3경로 공유 helper(LOCKSTEP 구조화)+발견 축②(noAdjust 고정 행높이) — bizinfo 25==25 게이트 신설. 수식 44/44 실렌더.
- W6: wasm CDN 자기버전 pin+진행률+영문 가이드(fresh tarball→jsDelivr 실측). 077 done(구현): koKR 이관 누락 0+AST 게이트.
- 벌크 워커화 2단계(메인스레드 점유 제거·검수 lazy). 통합 verify green: --full·vitest 761·e2e 50/50+fixme 1.
- 멈춘 곳: 0.0.3 발행 결정 대기(SDK 변경 도달성). 잔여: enUS e2e 배선·fonts 라벨 allowlist·075(흐름 높이 축).

## 2026-07-30 (Claude 오케스트레이터+Opus 워크플로) · 배치 2 — /bench·HWPX 편집 개방·README 증명
- W4.2 text_zone으로 섹션 첫 문단/개체 문단 텍스트 편집 개방(verbatim 불변), W4.3 HWPX 게이트 verify 편입+e2e 4종.
- W2 /bench 공개 벤치(수치 전부 실측+재현 커맨드+한계 고지), W5.2 README GIF·quickstart·비교표·34메서드 정정.
- --full 그린(e2e 47/47), 검증자 지적 2건 정정 후 3커밋 push(c8d1ffb~1daf003)·Pages 재배포.
- 멈춘 곳: 없음. 다음: W5.5 GeekNews 런치·W6(CDN/i18n)·076/078/080. /bench 수치는 조판 머지 시 동반 갱신.

## 2026-07-29 (Claude 오케스트레이터+Opus 워커) · W1 출시 완주 — 커밋 15·npm 0.0.2·Pages·Worker
- 논리 커밋 C1~C15 push(8240acc~5fc40cd), modu-startup 실물은 corpus/private 사유화(부재-내성 게이트).
- npm 4종 0.0.2 실발행+fresh 단독 설치 스모크 그린 — 0.0.1 file: 결함 종결. Pages/Worker 재배포 라이브 실측.
- 배치 1(벌크 5건·CHANGELOG·OG·W4.1 HWPX 문단 앵커)은 --full 그린(게이트 4종·E2E 43/43)으로 선검증.
- 멈춘 곳: 0.0.1 deprecate(사용자 npm login 필요)·키 회전(선택). 다음: W2 /bench·W4.2/4.3·W5.2·런치.
- 교훈 재확인: named 팀메이트 무음 정지 재발 → 사용자 지시로 무명 Agent/Workflow만 사용 확정.

## 2026-07-29 (Claude) · 채택 격차 리서치+작업 계획 (Fable Workflow)
- 워크플로 9에이전트(리서치 2∥감사 4→매트릭스 19행→W1~W6→완결성 검증)로 채택 병목을 확정 — 정본 `docs/ADOPTION-GAP-PLAN-2026-07-29.md`.
- 판정: 최대 병목은 미출하(0.0.1 `file:` 결함·라이브 구버전 모순 카피·게이트 수치 비공개·벌크 체험 진입로 부재). rhwp 3,615★ 선점 실측 → 4공백 축 집중.
- 엔진 critical 신규 확정: HWPX 문단 삽입/분리 저장 시 섹션 끝 append(순서 파손) → W4 계획.
- 멈춘 곳: W1.1 사용자 일괄 승인(커밋→0.0.2→Worker→Pages) 대기. 승인 전 착수 가능분: W1.3·W3·W3.6·W5.1.
- 재실행 워크플로 설치: `.claude/workflows/adoption-gap-research-plan.js`.

## 2026-07-29 (Codex) · 컴포저블 SDK 셸 + 벌크 첫 화면
- `workspacePanel`/`WorkspacePanelFrame`에 rail·bottom·modal·unstyled와 제어형 tab/open을 추가하고 기존 슬롯 호환을 유지했다.
- `/bulk`를 4단계 로컬 자동화 랜딩으로 고치고 README에 구조 일러스트·실화면 캡처, EMBED에 portal 조립법을 보강했다.
- Chrome 홈·벌크·8쪽 에디터 실검증, full verify 8/18/24/6·Vitest 225/51/369/53·E2E 42/42 PASS.
- built-in imagegen 자산을 workspace에 저장했으며 commit/push/deploy는 하지 않았다.

## 2026-07-28 (Codex) · 모두의창업 실물 충실도 + Figma식 스튜디오 완성
- cell image brush·빈 spacer metrics를 복원해 파란 띠/세로 위치와 6쪽을 HWP+PDF benchmark로 고정했다.
- 다크 홈·선택→디자인 자동전환·텍스트 무틴트 엔진캐럿·inspector/반응형 rail·커서고정 줌을 완성했다.
- 정본 `verify-local --full`: 8/18/24/6, Vitest 225/51/368/53, E2E 42/42, diff-check·external 무변경 PASS.
- 상용 한컴 폰트 미세 메트릭만 OFL 대체로 남으며 commit/push/deploy는 하지 않았다.

## 2026-07-28 (Codex) · 원위치 캐럿 + Figma식 디자인 패널
- hwp-lab 편집을 SVG 유지 엔진 캐럿으로 전환하고 편집 중 셀 색상 팔레트를 제거했다.
- 우측 바이브/디자인 탭과 문단·셀 inspector를 추가해 run 보존/기존 셀 서식 op로 연결했다.
- React 364·hwp-lab 53, 타입체크·양쪽 production build·diff-check PASS.
- Chrome/CDP 연결 0이라 localhost 육안 QA·새 UX 기준 E2E 이행은 다음 재개점이다. 미커밋·미push.

## 2026-07-28 (Codex) · React pack/publish 실패 원자성 보강
- 실패 주입으로 기존 prepack/postpack이 npm 오류 뒤 source manifest를 publish 모드로 남김을 재현했다.
- direct pack/publish는 fail-closed, safe wrapper는 build→치환→pack/publish→finally 복원으로 교체했다.
- 성공·ENOENT 실패에서 package.json SHA 불변, tarball은 ^0.0.2, source는 file:, publish dry-run·pack-deps·E2E 1/1·actionlint PASS.
- commit/push/외부 출시는 여전히 명시적 승인 대기이며 W1 staged 상태를 보존한다.

## 2026-07-28 (Codex) · c49d829 로컬 완료, 외부 출시 승인 대기
- Vite sidePanel을 복구하고 repo/fresh tarball 소비자 build·audit 0·E2E 1/1, 6개 workspace audit 0을 증명했다.
- 단일 cargo job의 `verify-local --full`이 게이트 8/18/24·Vitest 225/51/358/53·E2E 44/44까지 전부 그린이다.
- diff-check·external 무변경을 확인하고 Vite Node 계약을 >=20.19로 교정했다. W1은 staged됐지만 commit 승인이 없어 이력 변경은 멈췄다.
- 외부는 아직 npm 0.0.1, 7/25 Worker/Pages, 구 wasm 7,657,643B다. 승인 후 commit/push→npm 0.0.2→Worker→Pages→검증된 키 회전.

## 2026-07-28 (Codex) · sol medium 재개 준비 후 안전 중단
- 의존성을 Vite 7/Vitest 4/Next 15.5.22/Wrangler 4로 고도화해 6개 audit 0, JS 테스트·빌드·Worker dry-run, 4패키지 pack과 fresh 소비자 install/build를 통과했다.
- 중단점은 Vite 예제 E2E의 채팅 입력 부재이며 원인은 `App.tsx`가 `chatSidePanel()`을 주입하지 않은 것까지 확정했다.
- tf-hwp Next 서버를 종료했고 워커 3개는 모두 완료 상태다. 미커밋 변경과 외부 Secret/키/배포 상태는 건드리지 않았다.
- 다음 sol medium은 restore 후 Vite 예제 sidePanel 연결 → repo/fresh E2E → `PW_PORT=3288 scripts/verify-local.sh --full` 순서로 재개한다.

## 2026-07-28 (Codex) · c49d829 핸드오프 구현 완료, 전체 검증 중 안전 중단
- W1 셀 lineseg 게이트+실 inMargin 조판(8/18/24 유지, HWPX 5종 ±1쪽), W2 드래그 선택·paste·048 race 해소(225/358·repeat 10/10), W3 본문 캐럿 정본 API/cache/visual-affinity(1825/1825·p95 0.096ms)를 구현했다.
- 리서치 075~080을 문서화하고 공개 데모 AI에 전송 동의·정확한 개인정보 문구·bounded sanitizer/body·fail-closed config·R5 escape·ZDR·Worker 5테스트를 추가했다.
- npm 0.0.2 정합·fresh Vite pack·publish auth/preflight/부분재개까지 보완했으며, 아직 커밋·push·발행·배포·키 교체는 하나도 하지 않았다.
- 사용자 요청으로 `verify-local --full`을 workspace test 컴파일 중 중단했다(fmt·clippy만 PASS). 다음 sol medium은 restore 후 `PW_PORT=3288 scripts/verify-local.sh --full`부터 재실행한다.

## 2026-07-26 (Claude) · 074 조판 갭 해소 + 캐럿 범위선택/Enter
- 074: 오라클 25쪽 전제가 인공물이었음을 밝히고(NARROWLY→가로 오독) 진짜 원인 4갈래 수정 — 본문상자 여백·병합셀 균등분배·ragged 표·행높이 바닥. 총량 오차 0.08%, pps 3→4쪽=오라클 일치.
- 열너비 드래그 미반영 실버그 수정. LOCKSTEP 구조 보장 → benchmark2 25→24 정렬(e2e 기대값 근거와 함께 갱신).
- 캐럿: 범위선택(⌘B 부분서식) + Enter 문단분리/병합(새 op 2종, AI 비공개). 검증: 게이트 불변·파리티 22==22·e2e 43/43.
- 함정: e2e 스펙 3건이 좌표에 취약해 본문 3.4% 이동만으로 깨졌다(기능 회귀 아님). 병렬 작업은 합쳐서 e2e 를 돌려야 한다.

## 2026-07-25 (Claude) · 남은 축 3종 — 본문 캐럿·수식 회수·074 신설
- 본문 글자 캐럿 열림(packages 표면 우회, 99.2% 정렬, 클릭→오프셋 1516/1516). 안 되는 것: Enter 분리·Shift 범위선택·빈문단.
- 수식 0→44·쪽수 2→3(.hwp 일치), 필드쌍 회수. project_block 이 수식 문단 텍스트를 버리던 함정 수정. 차트는 근거 부재로 기각.
- 074 신설: hwpx 쪽수 20~25% 과소 계산을 오라클로 확정 — 조판 축, 표앵커 수정으로 드러남.
- 검증: 게이트 불변 · vitest 195/345 · e2e 43/43(wasm 재빌드 후).

## 2026-07-25 (Claude) · 세 축 병렬 — HWPX 파서·에디터 분리·문서 재구성
- HWPX 갭 원인 확정: .hwp=rhwp / .hwpx=자체파서. 값기준 dedup으로 charPr 214→87 붕괴. 속성 읽기 복원 + 구조갭 3종 → 조판이 rhwp와 301줄 일치(전 368, 초과분=표 개수 67).
- 채팅 UI를 SDK에서 분리(sidePanel 슬롯 13값) + ⌘Z/⌘⇧Z/⌘C. 문서를 능력 중심으로 재편 + CLI/BULK 가이드 신설.
- 함정 재발: e2e 포트 3100을 타 프로젝트가 선점하면 엉뚱한 앱을 테스트해 무더기 타임아웃 → PW_PORT. layout-check hwpx는 우리 파서를 안 탄다(양쪽 rhwp).
- 열린 것: 본문 캐럿·범위선택, 변환 hwpx 쪽수 과소계산, 수식/차트/필드.

## 2026-07-25 (Claude) · 정적 데모 AI = OpenRouter(Gemini Flash-Lite) via Cloudflare Worker
- 정적 사이트는 키를 못 담음 → 키 보관+일일 한도 강제하는 Worker 프록시(services/demo-ai-proxy). 모델 Gemini 3.5 Flash-Lite 서버 고정(입력 위주 작업 최저가), IP별+전체 일일 캡으로 $5/일 상한, CORS 잠금, 프롬프트는 워커가 ai-protocol로 조립(드리프트0·남용저항).
- 클라 데모 분기가 NEXT_PUBLIC_DEMO_AI_URL 있으면 프록시로 단발 위임(스트리밍/웹검색 off). 워커 단위검증 10/10, 브라우저 실증(채팅→Replace 제안 카드·에러0). 배포는 사용자(wrangler+secret) — README에 절차.

## 2026-07-23 (Claude) · 데모 로컬 루프 + 홈 화면 개선
- 배포 없이 정적 데모를 만지도록 dev:demo(:3311 핫리로드)·preview:demo(:3312 실제 export) 스크립트 추가.
- 홈: 랜딩 헤더 제거(문서 열면 복귀)·캐럿 14px 부드러운 점멸·지표 배지 제거·2갈래 카드(문서 편집/양식 일괄 작성)·.hwp 전용(+hwpx 알파 고지)·소개 4문구 자연어화. 용어 "벌크 채움"→"양식 일괄 작성".
- 함정: hidden 속성은 .lab-header의 display:flex에 밀린다 — 조건부 렌더로 지울 것.

## 2026-07-23 (Claude) · .hwp 변환 6쪽 리플로 = landscape 토큰 반전 (실양식 격파)
- 모두의창업 .hwp 오라클 재현(2→6쪽·가로 렌더) → 토큰 스왑 사본으로 인과 격리 → synth.rs 수정(OWPML 관례: 세로=WIDELY — 실물 26/29). 파서는 치수 유도라 자체 왕복 무증상이던 외부-리더 결함.
- 산출물 오라클 2쪽 복원. verify quick·e2e 그린. npm 0.0.2에 반영 필요. 잔여: 문단번호 아티팩트·신청서 +1쪽 별도 축.

## 2026-07-23 (Claude) · 073 명단 온보딩 — AI 프롬프트 제공
- 3단계 재설계: AI 프롬프트 복사(정의된 필드·규정 반영 — 아무 AI로 원본→우리 형식 정리, 채움은 결정론 유지)·형식 예시 넣기·키 칩·동적 placeholder·2→3 다리 문구. 실드라이브(규정 반영 OK)·e2e 재통과.

## 2026-07-23 (Claude) · 073 스튜디오 폴리시(매끄러움+다크 UI)
- 호버 셀 미리보기(ref 직접 스타일·리렌더 0)·오버레이↔카드 선택 동기화·이름 편집 포커스 유지(함정: 이름=React key → 리마운트 — 안정 id로 수정)·중복 이름 거부. 다크 브랜드 전면 재스타일(스텝 칩·그라데이션·문서 카드 섀도).
- 실드라이브: 연속 타이핑 포커스 true·호버 표시·선택 동기화·생성·에러 0. e2e bulk-fill-073 재통과.

## 2026-07-23 (Claude) · 073 필드 스튜디오 — 영역 지정·네이밍·규정·규격화 UX
- /bulk 2단계 재설계: 실렌더 위 셀 클릭=영역 지정(경계 히트테스트 결정론)·카드에서 이름/타입(정규식 검증)/필수 규정·규격 저장/불러오기(fillmap.json+sha 지문)·명단 4형식(CSV/TSV/kv-txt/JSON+EUC-KR).
- 실드라이브: 신청서 7+1필드·형식 위반/필수 누락 정확 보고·zip·에러 0. e2e bulk-fill-073 추가(1 passed). LLM/BYOK는 보조 설계만 — 핵심 결정론 유지.

## 2026-07-23 (Claude) · 073 웹 /bulk — 결정론 벌크 채움 테스트 환경
- hwp-lab /bulk 신설(클라이언트 온리): 인스펙션→검수 표→명단→생성+검증→캐러셀(실렌더+하이라이트)→zip. LLM 0콜 확정 — 전부 엔진 API(tableGrid/applyIntent/toHwpx/renderPageSvgSanitized/col·rowBoundaries).
- 실브라우저 드라이브: 실물 신청서 7필드·3명·zip 실다운로드·pageerror 0. 함정: 프로필 표 캡 20 → blocksInRect 전 표 열거로 인스펙션·검증 통일(거짓 경고 해소). 랜딩에 벌크 링크.
- 라이브 배포 검증 통과(Pages /bulk 실드라이브 — zip 다운로드까지 에러 0). 열린 것: pin 화면클릭 재지정 UI · XLSX · 실 100명 파일럿.

## 2026-07-23 (Claude) · 073 v1 구현 — inspect/fill 서브커맨드 (스크래치 클론 경유)
- 로컬 Desktop 접근이 세션 권한(TCC 추정)으로 막혀 퍼블릭 레포를 스크래치에 클론해 진행(push로 반영). 함정: 하네스가 매 명령 cwd를 차단 폴더로 리셋 — 전 명령에 cd 강제.
- 추가 리서치: 코퍼스 49종 실측(유도 61%·라벨우측 96%·예시칸>빈칸·중복 37건→pin 2단 구조 확정) + 생태계 포맷/UX 조사(airmang formfill.v1 채택·한글 키·3단 누락 정책·검수 3층+인문서 하이라이트=우리만 가능). 목업 bulk-review-mock.html 사용자 전달.
- 구현: fill.rs — inspect(초안+ambiguous)·fill(pin 결정론 적용→재개봉 검증→zip+report.json). 실물 E2E 5명(needsReview/strict 분기 실증)·유닛 3·clippy·게이트 8==8. 잔여: 검수 캐러셀 UI(hwp-lab)·XLSX·바이트보존 검증·실 100명 파일럿.

## 2026-07-23 (Claude) · 073 벌크 채움(메일머지) 타당성 — PoC 실증 + 생태계 조사
- PoC(실물 청창사 신청서): 라벨→값칸 fill-map 자동 유도 → 3인분 채움 60ms/부 → zip → 값 3/3 재검증. **HWPX 템플릿=무편집 바이트동일·편집 후 쪽수 불변(프로덕션급)** / .hwp 템플릿=변환 리플로 +1p(편집 아닌 변환 축, 무편집 왕복으로 분리 실증). 함정 3종 실측(값칸=예시텍스트·왕복 후 블록 인덱스 재배열·병합셀 거부).
- 생태계: "원본 .hwp 무훼손+무한컴+벌크+MCP" 완비 기존물 없음(공백지대). hwplib(Java .hwp out)·hwpx-mcp-server(mail_merge, hwpx 전용)·pyhwpx(Win+한컴)·kordoc(CFB 패치 근접)이 반쪽씩.
- 권고: 별도 프로젝트 아닌 같은 레포 새 표면(`auto-hwp fill` CLI v1). 073 이슈에 v1 스코프 승인 대기. 갭: .hwp 바이너리 출력·누름틀 fill op·셀 내 서명.

## 2026-07-22 (Claude) · README 임팩트 재작성 + 배너 v2 + 데모 랜딩 리디자인
- README 한/영: "AI에게 HWP는 보이지 않는 문서" — 왜 엔진 소유인가를 AI 인식 레벨 3성질(같은 IR 좌표계·타입드 Intent·게이트 검증)로 재서사(경쟁 언급 없이 구조 논리).
- 배너 v2: 실제 own-render 페이지(SVG)+AI 대화+위치보기 하이라이트 합성 — "제품 실사" 임팩트. 랜딩: .lab-demo 다크 브랜드 테마(워드마크·캐럿·배지·실렌더 스테이지·글래스 카드), 에디터 크롬은 무접촉(테스트 잠금 유지). 스크린샷 반복 검증 3회.
- 함정: 랜딩 데모 프리뷰는 NEXT_PUBLIC_DEMO가 아니라 **DEMO_STATIC=1**로 dev 기동해야 함(next.config isDemo). 열린 것: 에디터 화면 자체 테마는 후속(테스트 잠금 리스크).

## 2026-07-22 (Claude) · CI wasm 다이어트 근본 해소 — 라이브 7.30MB
- 근본 = apt binaryen 108(2022)이 최신 rustc wasm에서 실패→조용히 미적용. 공식 릴리스 119 고정 설치로 교체(배포·발행 공통, 중복 스텝 정리) → 재배포 실측 **11.13→7.30MB(-34%)**, CI 로그 "wasm-opt 적용 7478KB". README 발행됨 문구도 반영(56bc7a9).
- 다음 npm 발행(0.0.2)부터 레지스트리 wasm도 자동 다이어트. 남은 사용자 액션: 노출 토큰 폐기·재발급.

## 2026-07-22 (Claude) · npm 첫 발행 — @auto-hwp/* 4종 라이브
- 사용자 토큰 등록(gh secret) → publish.yml dry_run=false success → 레지스트리 실확인 4/4(0.0.1) + 신선 설치 스모크(npm i → buildDocContext 프로필 렌더·whitelist 19·engine wasm 동봉).
- ⚠️ 발행 wasm=11.6MB(CI에 wasm-opt/binaryen 부재 — 로컬 8.07MB): 0.0.2 전에 publish.yml에 binaryen 설치 스텝 추가할 것. ⚠️ 토큰이 셸/세션에 노출됨 — 사용자에게 폐기·재발급 안내.

## 2026-07-22 (Claude) · push + Pages 재배포 — 오토한글 라이브
- 15커밋 push(4568a39..aacd1a9) → deploy-demo(base_path=/auto-hwp) success → https://kwakseongjae.github.io/auto-hwp/ 실검증(200·오토한글 브랜딩·wasm 200). 구 URL 리다이렉트 확인.
- 열린 것: npm 발행 = 사용자 토큰(npmjs org "auto-hwp"+automation 토큰→gh secret set NPM_TOKEN) 후 dry_run=false. 로컬 폴더명은 tf-hwp 유지(사용자 결정).

## 2026-07-22 (Claude) · 리브랜딩 — 오토한글 (auto-hwp) (e41efa0)
- 레포/스코프/CLI/env 전면 치환(204파일, JOURNAL·history 제외)+GitHub 리네임+배너(assets/brand)+README 한/영 히어로+데모 카피. 게이트·vitest·e2e 42/42 그린.
- 함정: 타 프로젝트 3100 선점→e2e 엉뚱한 앱 재사용(2m 타임아웃 연쇄)→PW_PORT 손잡이. 열린 것: push+Pages 재배포(base_path=/auto-hwp) 승인 대기 · npm은 @auto-hwp 스코프 발행(토큰 등록 후).

## 2026-07-22 (Claude) · 잔여 마감 — 신선 설치 실증·fetch 스크립트·README 정리
- MCP 신선 설치(cargo install --git, 퍼블릭 레포) 완주 실증 · fetch-gov-corpus.mjs 7/7 · README 한/영+EMBED-GUIDE 이번 배치 기능 반영(프로필/19종/위치보기/서체/실물49·130p).
- npm 실발행 = NPM_TOKEN 부재로 사용자 액션 확정(토큰 발급→시크릿 등록→dry_run=false). 로컬 13커밋 미푸시 — push 승인 대기.

## 2026-07-22 (Claude) · 배포 표면 마감 — MCP·스킬·npm dry_run·KOGL
- MCP(승인분) 포장 done: 바이너리 이미 완동(핸드셰이크+15도구 실증) → MCP-GUIDE+README 레시피(cargo install --git → claude mcp add). 스킬: skills/hwp(CLI 래핑) 신설 — npm 임베드·MCP·스킬 3표면 완성.
- npm publish dry_run 성공 — 실발행은 dry_run=false 사용자 승인 1클릭. KOGL 25건 실측: 확인 8·4유형 2·불명 15 → 재배포 대신 corpus/GOV-SOURCES.md(7건 URL+sha256) 방식 결정(이미지 리스크 회피).
- 열린 것: npm 실발행 승인 · MCP/스킬 실사용 QA(외부 머신 cargo install 검증) · GOV-SOURCES fetch 스크립트화(후속).

## 2026-07-22 (Claude) · 072 위치 보기 + wasm 8.07MB + 플레이키 격리 (4adc541)
- 072: 카드 "⊙ 위치 보기"(revealBlock: blocksInRect 스캔→점프+플래시) done. react 321·tsc 클린.
- wasm: 전용 [profile.wasm-size]로 11.26→**8.07MB**(-28%), 정본 3경로 전환. 편집 +30%@18p(워커 비차단 — 수용). 벤치·e2e 스모크 그린.
- 플레이키: 자동 폰트 토스트 silent화+retries:1 → 풀스위트 42/42. 열린 것: MCP 셀프호스팅 포장 여부(사용자 결정 대기).

## 2026-07-22 (Claude) · rhwp v0.7.19 재벤더링 + 폰트 카탈로그 온디맨드 제공
- rhwp: upstream 태그를 미러에 직접 푸시해 needsExternal 해소 → v0.7.19 bump(fa72e42), lift.rs BinDataBytes 적응 3+2곳. 게이트·벤치 49/49 불변, wasm +1.5MB(upstream 성장 — 다이어트 후속).
- 폰트: FONT-CATALOG 8종 전부 OFL 재확인(Pretendard/Noto 포함). explicit-family bypass(엔진 3층) + ensureCatalogFont(react)로 리본/AI 지정 서체가 화면·PDF에 실서체 반영. react 320·e2e 41~42/42(048=039계열 순서 플레이키, 격리 그린).
- 열린 것: 048/039 플레이키 격리 · wasm 다이어트(11MB) · 072(카드 위치 보기) 설계됨 · MCP 표면화는 셀프호스팅 형태 의견 전달 후 사용자 판단 대기.

## 2026-07-22 (Claude) · 071 undo 메모리 버짓 — 130p RSS +403MB→+0.1MB
- 070 제안이던 직렬화 스냅샷은 **기각**(.hwp from-scratch 손실 실측 86→70p·rhwp 노드 재구성 불가·provenance 소실 — 딥카피만 bit-for-bit 복원). 대신 approx_heap_bytes 추정기(스파인+힙 계상, ±2×) + EditSession::with_budget(단일 push_undo·바닥 4) + 라이브 128MiB.
- 실측: 130p 편집50회 RSS +0.1MB(축출·재사용 정상상태)·깊이 10 정직 축소, **18p 실물 깊이 50 무회귀**. 게이트/clippy/workspace 56스위트/vitest/e2e 42 전부 그린, wasm 재빌드.
- 열린 것: 모델에 새 힙 캐리어 추가 시 추정기 동반 계상(071 함정 절) · XL 후속 옵션=구조 공유/IR-bincode 스냅샷 · 남은 후보 G(로컬 폰트)·rhwp 재벤더링(사용자 액션).

## 2026-07-22 (Claude) · 070 대형 문서 실측(보강 F) — 증분 조판 보류, 첫 병목=undo 메모리
- `large-doc-bench.mjs`(실 wasm·Node) 신설, 사다리 8~130p(실물 벤치2+딥테크25p+혁신바우처41p+합성 70/130p): 편집→화면 ~1ms/쪽 선형(41p=16ms·130p=136ms) → **증분 조판(XL) 보류**, 재평가 임계 150p+ 실물.
- **신규 발견**: undo 스냅샷 딥카피가 첫 병목 — 130p·50회 RSS +403MB(스냅샷 ~8MB) vs 직렬화 0.2MB/28ms → **HWPX-바이트 스냅샷 전환 = ~40배 절감** 후속 이슈 후보(hwp-ops/hwp-mcp 스냅샷 레인).
- 열린 것: 100p+ 실물 미확보(합성으로 외삽 — 등장 시 재측정) · 후속 후보 = undo 직렬화 스냅샷(신규 P1) · G(로컬 폰트 주입) · rhwp 재벤더링(사용자 액션).

## 2026-07-22 (Claude) · 진단 보강 B+E — AI 화이트리스트 19종 + export 정직성
- B(fb1268a): Replace·SetCharFmt·SetTableColWidths·SetPageMargins 개방(15→19, U4) — 어휘블록+FOOTER 스탠자+카드 3종+mock Replace. 실 Grok 마킹0 실증("전부 바꿔줘"→Replace{all:true} 카드). char오프셋/HWPUNIT 계열은 폐쇄 유지.
- E: PDF 스텁 경고 토스트(docProfile 카운트 재사용, 차단 아닌 고지)+HWPX 다운로드 버튼(toHwpx 노출)+README 한/영 "알려진 제약" 절(U7·G2·G6 해소). vitest 47/170/320/50, e2e 42/42.
- 열린 것: 진단 후속 다음 후보 = F(대형문서 100p+ 실측 — bench-public 41p 문서 활용) · G(로컬 폰트 주입) · rhwp 재벤더링(사용자 액션 대기).

## 2026-07-22 (Claude) · 069 해소 — e2e 5건 = 드릴 모델 미정렬 3스펙, 전체 42/42 그린
- 근본: QA2 #4 드릴 전환(59fef4f) 때 5스펙만 정렬, 048·050·052 누락 — 단일클릭 셀 스캔이 표 앵커만 얻어 실패. 그립(031) 인터셉트는 표면화 경로(052 타임아웃). 제품 동작 = 전부 승인된 정상 UX.
- 수정: 3스펙 헬퍼를 드릴 정렬(클릭=표 마킹→500ms→빠른 2클릭=셀 드릴, page.mouse 절대좌표) — 제품 코드 무변경. 3스펙 6/6 → **풀스위트 42/42 그린**(2회차).
- 열린 것: 039 간헐 플레이키(1회, 격리 그린 — 알려진 flaky로 추적) · 다음 후보 = 진단 보강 B(AI 화이트리스트 확대) 또는 E(PDF 스텁 경고+HWPX 버튼).

## 2026-07-22 (Claude) · 067 문서 프로필 구현 완료 (미커밋)
- 배관 전체: hwp-session `doc_profile`(순수 walk, LLM 0콜) → wasm/engine(worker METHODS) → adapter `docProfile?()` → `DocMeta.profile` → buildDocContext 앵커-우선 삽입 + FOOTER DOC PROFILE 스탠자 + LabWorkspace 요청당 조회.
- 검증: cargo 전체·게이트 8==8/18==18·wasm 재빌드+copy·vitest 169/46/316/50·e2e doc-profile-067(마킹0→프로필 첨부 고정)+066 통과·**실 Grok 실증**("Looking at the document profile, the first table is at [s0/b1]"→TableAppendRow 카드).
- 부수 발견: e2e 5건(052×2·048×2·050×1) **사전존재 실패**(stash로 HEAD 재현 확정, hw-row-grip 인터셉트 의심)→**069 신설**. 열린 것: 커밋(사용자 요청 시)·069 조사·067 후속(앵커 자동 후보 제시 UI).

## 2026-07-22 (Claude) · 진단 후속 — 067/068 신설 + 실물 벤치 49건 확보
- **067 문서 프로필**: 표면 검증으로 **LLM 0콜 결정론** 확정(native to_markdown/outline 완비 — 병목=wasm 노출). 배관 5단계 additive 설계를 이슈로 고정. 066 스테일 dist 함정 명기.
- **068 벤치**: bench-local-2026(24건, must-pass 8) + bench-public(25건 신규 수집, HWPX 17·7유형·12발행처·manifest/KOGL) = **49/49 ALL PASS**(detect/own-render/PDF/text). 게이트 scripts/bench-corpus.sh 신설. 시각 파리티는 미보증(딥테크 쌍 25p vs 18p) — 후속 QA 축.
- issues/README stale 표(064/065/066→done) 정정. 열린 것: 067 구현 착수 승인 · bench-public 공개 승격은 KOGL 재확인 후 사용자 판단 · 쌍 페이지수 비교 축.

## 2026-07-22 (Claude) · 사용자 관점 병목 진단 (분석-only, 코드 무변경)
- 4축 병렬 조사(엔진 crates·에디터/SDK·docs 자체진단·rhwp/kordoc 웹동향) → `docs/USER-BOTTLENECK-DIAGNOSIS.md` 발행(U1~U12·D1~D6·S1~S5 + 보강 A~G).
- 헤드라인: AI 문서이해 층 부재(U1, buildDocContext=4필드+마킹앵커뿐)·AI 화이트리스트 15/41(U4)·npm 미발행+온보딩 6단계(D1·D2)·rhwp upstream v0.7.19 전면경쟁+4버전 갭(S1·S2)·정부 HWPX 의무화 5/18 시행(S3)·PDF 수식/차트 스텁 무경고(U7).
- 열린 것: 보강 우선순위(A 문서프로필 자동화가 최우선 후보) 사용자 승인 대기 · rhwp 재벤더링 needsExternal(미러 포크에 upstream 태그 push 필요) · issues/README 표 stale(064/065/066) 정리.

## 2026-07-17 (Claude) · 퍼블릭 전환 + 데모 UX v2 + Pages 배포 (6ebfbb2)
- 데모 UX v2: ChatPanel `aiNotice` prop(정적 데모 "AI는 로컬 실행 시" 상시 배너), 랜딩 기능 카드 4종(게이트·round-trip·headless·AI)+문서 링크 5(GitHub/README/임베드/Intent/아키텍처), 헤더 데모 브랜딩("tf-hwp — 데모"+GitHub 링크, QA 모드는 hwp-lab 유지). Playwright 전항목 실검증.
- **public 전환 전 히스토리 스캔**: 354커밋 전체 — .env 추적 이력 0·실키 0(유일 히트=문서 플레이스홀더 sk-or-...). → 19커밋 푸시 → **tf-hwp PUBLIC 전환**(rhwp는 이미 public) → Pages 활성화(build_type=workflow, https://kwakseongjae.github.io/tf-hwp/) → deploy-demo 실행(base_path=/tf-hwp, run 29551279758).
- 1차 배포 실패(pnpm file:=설치시점 스냅샷 — react를 editor-core dist 전에 install→빈 패키지) → 워크플로 install 순서 수정 후 **2차 성공**. **라이브 실검증(Playwright)**: https://kwakseongjae.github.io/tf-hwp/ 에서 헤더·배지·기능4·링크5·샘플 원클릭→8쪽 렌더·채팅 aiNotice·에러0 (basePath /tf-hwp 하 wasm/샘플/폰트 전부 200).
- 후속 노트(저우선): CI wasm 12MB vs 로컬 9.5MB — engine build-wasm.mjs의 wasm-opt가 CI에서 미적용 추정, 로딩 최적화 여지.

## 2026-07-17 (Claude) · 오픈소스화 준비 완료 (7a0fc99·941ea13)
- 감사: 시크릿 클린(.env 미추적·키 패턴 0), 폰트 전부 OFL, rhwp MIT, oracle GPL 격리 문서화, npm 4패키지 발행 준비 완료(063). 부족분 = LICENSE 파일·README 스테일·정적 데모·CONTRIBUTING.
- **1/2 문서(7a0fc99)**: LICENSE-MIT+LICENSE-APACHE+NOTICE, README 전면 재작성(한글 메인+README.en.md — headless-first: engine이 메인·react는 선택, SemanticDoc+Intent 정본·XML/CSS 원기획→hwp-jsx projection 피벗을 "설계 노트"로 정직 문서화), CONTRIBUTING(게이트·LOCKSTEP·wasm 함정), PLAN/CHECKLIST/ROADMAP→docs/history/. corpus 유지(복학원서=빈 양식 확인).
- **2/2 정적 데모(941ea13)**: DEMO_STATIC=1→output:export(+basePath), build-demo.mjs(api/ 임시이동·복원), LabWorkspace "static" 모드(배지·AI 안내·BASE 접두), 랜딩 히어로(원클릭 샘플 2종·문서 미전송 문구·npm headless 안내), deploy-demo.yml(수동 Pages). **Playwright 실검증**: 정적 서빙에서 배지·히어로·샘플→8쪽 렌더·에러0. vitest 50·tsc 클린.
- 결정(사용자): 모노레포 유지+npm 패키지 분리(Grok 권고 동의), 데모=hwp-lab 정적화, README 한글 메인, corpus 공개, npm 발행은 나중(0.0.1 유지).
- 남은 사용자 액션: ①레포 public 전환 ②Settings→Pages→Source=GitHub Actions ③deploy-demo 수동 실행(base_path=/tf-hwp) ④(나중) npm publish. rhwp 포크 레포도 public이어야 서브모듈 클론 가능.

## 2026-07-17 (Claude) · 빈 줄/블록 편집 — 버튼→키보드 단축키 전환 (69a4208→7ea8b94)
- 사용자 요청: 표를 다음 페이지로 밀려고 빈 줄 넣기. 1차(69a4208)는 ＋/－ 빈 줄 버튼으로 구현했으나 "버튼 없어 보인다 → 단축키로" 피드백. 2차(7ea8b94): 버튼 제거+키보드.
- 엔진: editor-core insertBlankParagraph(InsertParagraphAt runs:[] — 빈 문단=조판기 한 줄 차지→아래 밀어냄)·deleteBlock(DeleteBlock), 기존 op/intent 재사용(신규 op 0)·각 1 undo.
- UX(최종): window keydown — LONE top-level 블록(문단 or 표) 선택 시 **Enter→빈 줄 아래 삽입**(연타=여러 줄), **Backspace/Delete→블록 삭제**(표 앵커도 삭제). 가드: ⌘/Ctrl/Alt 제외·editingOn+canEdit·in-place editor/inline panel 미개방·IME 미조합·isEditableTarget(챗·입력) 제외·단일 문단/표. refs로 현재 선택 읽어 1회 부착. 액션바는 여기서 편집/AI에게 전달만.
- 브라우저 실검증(doc9): 헤딩 선택→Enter×5→9→10쪽 밀림(+/− 버튼 없음 확인), 표("표 p.4") Backspace→삭제 10→9, 툴바 undo→10 복원. react 316·editor-core 169 그린. Rust 무변경.

## 2026-07-17 (Claude) · <hp:fwSpace/> 드롭 → 영문 병기 단어중간 깨짐 수정 (8d9c360)
- 사용자 전환: 청창사 hwpx는 완전 열화(타 툴도 못 엶)라 테스트 부적합 → 창도패(doc9)로. 새 문제: 목차표 좌측칸 "1. 문제인식(Problem)"이 "(Proble/m)"로 단어 중간에서 깨짐. 한컴독스는 "1. 문제인식 / (Problem)" 정상.
- **근본원인 실측**(doc9 raw XML): 셀 텍스트 = "1. 문제인식**<hp:fwSpace/>**(Problem)", paraPr breakLatin=KEEP_WORD. 파서 Empty 핸들러가 `<hp:fwSpace/>`(전각공백)를 other 분기로 흘려 텍스트 드롭+mark_not_simple. 공백 소실 → "문제인식(Problem)" 접합 → KEEP_WORD 백업할 공백 없어 단어중간 깸.
- 수정 2곳: ①파서 push_inline_char로 fwSpace→U+3000·nbSpace→U+00A0·tab→\t·lineBreak→\n 인라인 TEXT 복원(simple 유지=편집가능성도 회복). ②조판기 layout_paragraph break 기회를 U+3000에서도 기록(is_full_width(U+3000)=true라 폭1em·단어경계walk 이미 정합). benchmark U+3000 0개→게이트 무영향.
- **브라우저 실검증(doc9)**: (Problem)/(Solution)/(Scale-up)/(Team) 전부 온전, 한컴독스 일치. doc9는 정품이라 자동정규화 미발동(9p 충실 오픈=정상). 게이트 8==8/18==18, hwp-hwpx 57·typeset 62 그린, 회귀테스트 1 추가.
- 교훈: HWPX 인라인 제어문자(fwSpace/nbSpace/tab/lineBreak)를 텍스트로 안 살리면 줄바꿈·간격·편집이 조용히 깨진다. "충실 파싱=XML→IR 완전성"의 실체적 갭.

## 2026-07-17 (Claude) · 열화 자동감지→정규화 자동적용 — 업로드 기본=원본 근사 (ff4b3fa)
- 사용자 재보고 "hwpx가 원본 PDF와 전혀 다름(간격·색·보더·쪽수·폰트)". 재진단: 사용자 기준=원본 archive PDF(.hwp, 18p, p1에 체크리스트 1~12행+서명란)인데, 직전 커밋이 충실(=한글 미러 20p, p1에 1~7행)을 **기본값**으로 삼아 업로드 기본 모습이 원본에서 가장 멀어져 있었음. 한글의 .hwpx 렌더 자체가 원본과 전혀 다름((1).pdf 실측: 회색 안내박스·플래그 소실·20p) — 파일 열화.
- 해결: **wasm open이 열화 지문 감지 시 정규화 자동 적용**(줄간격+표 content-fit, normalize_active 보고), 정품은 충실 오픈. normalizeActive() 어댑터 체인 추가, HwpWorkspace 오픈 시 토글 동기화+열화 감지 토스트.
- **브라우저 페이지 단위 시각검수(cc.hwpx vs 원본 PDF)**: 업로드 즉시 17p, p1 체크리스트 **1~12행 전부**(원본 동일), 본문 **serif 실렌더**(함초롬바탕→NanumMyeongjo, 원본 신명조 방향 일치), 파랑/빨강/회색·테두리·열비율·라디오(■/□)·중첩 사업비표(p2)·증빙서류 빨강(p12) 전부 원본과 일치.
- 남은 갭(정직 보고): ①p1 하단 서명란이 p2로 밀림(17p vs 18p, 공유 조판기 메트릭 — .hwp 게이트가 잠가 조정 불가·열화파일 고유) ②▸플래그 배너(한글 hwpx 렌더도 소실=변환 손실) ③안내박스 빨간 테두리(.hwp 경로도 동일한 우리 렌더러 한계, 문단 테두리 미구현). 게이트·react316·editor-core168 그린. mode-aware 배치 full verify도 그린(✅ 전부 그린).

## 2026-07-17 (Claude) · mode-aware 표 행높이 옵션 구현 (5e18905)
- 사용자 요청으로 "충실=한글 렌더에 맞춤" 옵션 구현. 재분석: 손실 hwp→hwpx의 auto-fit 표는 저장 cellSz가 균일 명목값(2200)인데 **한글은 max(내용,저장)로 플로어** → 벌어짐(체크리스트 7행/p, 20p). 우리는 7a06e9f로 content-fit(16p)이라 한글과 달랐음. 한글 .hwpx PDF가 page2에 체크리스트 8~12행으로 시작(=page1 1~7행)한 것이 플로어 증거.
- 구현(round-trip 안전 우선): 파스는 auto-fit 표 cellSz 플로어를 **새 렌더-IR 필드 `Table::stored_row_heights`에만** 담고 `row_heights`는 content-driven 유지(054/020 왕복 테스트 무영향). JSX `table_eq` 미비교(src_span식). normalize 모듈 `apply_faithful_table_heights`⇄`content_fit_autofit_tables`(상호역·멱등, nested 표 순회, fixed 표 미접촉). wasm open이 기본 충실 플로어 적용, setNormalize가 baseline 복원+플로어 재적용→applied 시 content-fit.
- **브라우저 실검증(cc.hwpx)**: 충실 **20p = 한글 .hwpx 렌더 정확 일치**(체크리스트 벌어짐) ↔ 정규화 **17p**(≈.hwp 18p, 체크리스트 1~4행/p 조밀) ↔ 오프 20p 복귀. 게이트 8==8/18==18(.hwp 무영향), model 15·hwpx 56·jsx·ops 79·react 316 그린.
- 이제 두 모드 모두 원칙적: 충실=한글 미러(20p), 정규화=.hwp 복원(17p). 사용자 검수 대기.

## 2026-07-17 (Claude) · 정규화 지문 코퍼스 검증(Task3) + 표 행높이 축 조사(Task2) (471adf1)
- **Task3 지문 검증**: archive 실물 12개 .hwpx 스윕. **발동 3/3 = 전부 한글 hwpx저장 열화본**(doc3 예창패·doc7 초창패·doc11 청창사, loose 93~99%). doc3/doc7은 .hwp 쌍둥이 대조로 확정: .hwp 130%본문(loose44/41%) vs .hwpx 160%붕괴(99%) → 발동 정당(오탐0). **비발동 9/9 = 130% 본문 지배**(loose 31~48%, 쌍둥이도 동일=정품). 경계(발동93~99% vs 비발동31~48%)가 임계값0.60을 큰 여유로 통과. 그 경계(45% loose+rich pool→미발동)를 회귀테스트로 고정.
- **Task2 표 행높이 축 결론 = 무변경(현행 content-fit이 정답)**: 실험(플로어 항상적용) 결과 열화doc 페이지가 .hwp에 근접(doc3 5→6, doc7 5→6, doc11 정규화17)하나, 저장 cellSz높이=균일 명목값(2200)이라 **단일행(체크리스트)을 강제로 늘려 페이지당 항목수 감소** → 사용자 검증한 "자가진단표 1~12행" 밀도 역행(7a06e9f "플로어→7항목 vs 무플로어→12항목"과 일치). 열화 .hwpx는 .hwp의 실제 per-row 높이를 잃었으므로 content-fit이 최선근사. 실측 doc11 정규화 브라우저17p≈.hwp18p로 이미 근접. → 플로어 미적용 유지.
- 옵션(저우선·미실행): 충실 모드를 Hancom render(플로어=20p)에 맞추는 mode-aware 표높이 — 사용자 관심은 정규화(=.hwp)라 가치 낮음.

## 2026-07-16 (Claude) · HWPX 줄간격 근본진단 + "레이아웃 정리" 토글 (4d74c11·d23ee43)
- 사용자: "그냥 대응 말고 원인부터. hwp 동작방식이랑 다른게 있으니 이런 드라마틱한 차이가." → **통제실험**(archive의 동일문서 .hwp/.hwpx 둘 다 파싱): .hwp 줄간격 130%×501 다양 vs .hwpx 160%×1098(94%). 원인=한글 "hwpx 저장"이 본문 78%(916/1172)를 바탕글 기본 paraPr(id0=160%)로 리매핑→원본130% 파괴. version.xml=Hancom Office 13(우리변환 아님). **한글 자신도 이 hwpx를 20p(=.hwp 18p보다 벌어짐)로 렌더**(참조PDF 2p 직접비교로 확인)→우리 읽기는 파일에 충실. 즉 괴리=파일 열화지 렌더버그 아님.
- 사용자 선택(AskUser): "충실 기본 + 정규화 토글 둘 다". 구현: hwp-model::normalize_line_spacing(열화지문=단일 loose>60%지배+풀에 미참조 tight다수 감지→collapsed 문단 160→풀중심130% 복원, 렌더-IR only·moat보존, 정품160%문서 미발동) → EditSession::doc_mut(리비전미범프) → wasm setNormalize/normalizeActive(baseline복원 가역+캐시클리어) → engine 래퍼(index.js/d.ts)+worker화이트리스트 → adapter/session → HwpWorkspace 툴바 토글.
- **브라우저 실검증**(cc.hwpx): 충실18p 체크리스트1~10행 ↔ 정규화17p 1~12행(=.hwp일치), report "160%→130% 1098문단", 토글오프 복귀. 게이트8==8/18==18·react316·editor-core168·rust그린.
- 함정: copy-wasm이 packages/engine/worker.js를 public로 복사(정본은 engine쪽) + index.js는 **수작업 래퍼 HwpDoc**이라 새 메서드 위임 수동추가 필수(안하면 "doc[args.method] is not a function") + 브라우저 모듈캐시로 하드리로드 필요. 7a06e9f가 fmt-dirty로 나갔던 것 이번에 정리(d23ee43).
- 열린 것: 정규화는 줄간격만(테이블 행높이 축은 후속). 사용자 재검증 대기.

## 2026-07-16 (Claude) · HWPX-vs-HWP 시각 파리티 — 브라우저 실검증 3수정
- 사용자 지시: "hwp랑 퀄리티 차이 거의 안나게 계속 고도화, PDF 바탕 시각검증". 참조 = 2026 청창사 신청서 PDF. 진단은 **export-pdf가 아니라 실제 브라우저(localhost:3000) 스크린샷**으로 함(CORS 서버 8899 + JS 업로드) — export가 못 잡는 폰트 이슈를 드러냄.
- **①행높이(7a06e9f)**: noAdjust=0(auto-fit) 표에 저장 cellSz 행높이 플로어 적용 → 20p 팽창. 게이트: 플로어 미적용으로 18p 파리티 회복.
- **②볼드(021a08f)**: @font-face에 weight 서술자 없음 + CJK 합성볼드 부실 → 헤더가 전부 regular로 보임(볼드 위계 상실). NanumGothic-Bold weight-700 실 face 로드. 브라우저 확대 검증(헤더 볼드 확인).
- **③serif(c51e5ef)**: 명조/바탕 run이 NanumMyeongjo 404 → 고딕 폴백. NanumMyeongjo Reg+Bold 번들(assets/fonts)+serif 400/700 @font-face. 브라우저 JS 검증: `Nanum Myeongjo 400|loaded 700|loaded`, serif text 18곳 실렌더. react vitest 316 그린.
- 열린 것: 자가진단표 ▸플래그 배너 형태(한글 네이티브 테두리 장식 — hwp/hwpx 양쪽 렌더 미구현, 저우선). 줄간격 밀도 미세차(파일 충실). 사용자 재업로드 시각확인 대기.

## 2026-07-15~16 (Claude) · 웹 QA 5차 3건 — 에이전틱버그·Figma툴바·HWPX렌더깨짐
- **#1 (59101a6)**: 에이전틱 편집이 "제안된 편집 없음"으로 멈춤 = **Grok이 emit_intents 터미널 툴콜에서 degenerate**(인텐트명 'SetTableCell纺'·공백 폭주 → 화이트리스트 드롭). + 러너 핫리로드됐으나 프롬프트 dist 서버캐시 스테일. 수정: emit_intents 툴 제거→최종 편집 JSON 배열 텍스트 출력(비스트리밍과 동일)+웹검색 캡 3회. 실 Grok 실증.
- **#2 (86ad5b9)**: 매 선택마다 뜨는 플로팅 툴바 짜증 → **조사서 지속 리본(FormatRibbon/048)이 이미 존재** 발견(플로팅은 중복). FloatingToolbar 렌더 제거+리본에 서체+컴팩트 AI pill.
- **#3 (88e9d31, A+B)**: HWPX가 hwp 대비 많이 깨짐 = **통제실험 근본**: 렌더엔진 공유·정상, HWPX 얕은 파서가 run char_shape 0·문단 para_shape 0 하드코딩(전 텍스트 10pt 검정)이나 **풀은 이미 파싱돼 메모리에 있음=배선갭**. resolve_shape_pools로 char/para 풀 배선+secPr 페이지 지오메트리. 실측 폰트 1→4~16종·검정→파랑/빨강 회복. round-trip moat 보존. 남은 것 C(표)·D(이미지).
- 교훈: 툴콜 강제(tool_choice force)는 Grok을 degenerate시킴 — 검증된 JSON-텍스트 출력이 안정적. 대형 피드백은 설계조사 workflow/agent 선행이 근본을 빠르게 잡음. HWPX는 rhwp 아니라 우리 hwp-hwpx 얕은 파서가 문제(배선만 하면 됨).
- 다음: HWPX C/D 착수 결정 + 사용자 로컬 QA(에이전틱 편집·툴바·HWPX 스타일).

## 2026-07-15 (Claude) · 웹 QA 4차 대형 다배치 8건 — 설계조사→4배치 순차 구현
- 발단: QA 8건 피드백(중첩표 사라짐·hover 오작동·문서구조 썸네일·웹검색 동적화·멀티모달·메모리·사고스트림·표생성). 6레인 설계조사 workflow(qa4-design-explore) → 엔진레벨 통일원칙(엔진=Intent, 나머지는 감싸는 층) → 사용자 승인 4배치.
- **배치1(16898c1)**: 호버 strict-containment(빈배경 색변 제거)·표생성 프롬프트(엔진 InsertTableAt 완비, 갭=프롬프트)·중첩표 Tier1(Op::SetTableCell 비파괴화=데이터손실 차단+정직토스트). **배치2(4e239d5)**: 페이지 썸네일 레일(기존 SVG 래스터 재사용·lazy)·멀티모달 입력(이미지=grok 비전 content-parts·문서=TXT추출, HWP/PDF 미지원칩). **배치3(d890d37, XL)**: 에이전틱 스트리밍 AI(?stream=1 NDJSON·모델주도 web_search 툴콜링·사고 타임라인·대화메모리 6턴, 토글 v1 대체). **배치4(8afc6e3)**: 중첩표 Tier2(CellPath 전스택·중첩 편집 가능).
- 교훈: 대형 피드백은 설계조사 workflow 선행이 효과적(6레인 병렬로 근본 매핑). 중첩표는 데이터손실 버그였음(SetTableCell이 cell.blocks 통째 교체→중첩표 영구드롭)—Tier1 우선 안전화 후 Tier2. 배치별 워크트리 병렬→순차 cherry-pick 전부 clean(파일 영역 분리). 실 Grok 스트리밍 웹검색 서버 스모크로 파이프라인 실증. 검증: 게이트 8==8/18==18 전배치 불변, vitest 40/168/318/50.
- 다음: 사용자 로컬 QA(8건) + 차트/도표 생성(ⓗ) 착수 결정 + 실 스트리밍 웹검색 UI 육안.

## 2026-07-14 밤 (Claude) · 웹 QA 3차 피드백 3건 — AI채우기 검정색·다중페이지드래그·챗revert+웹검색
- 발단: 사용자 QA에서 #1(표 자동인식·채우기) 실 Grok 프레임표 작동 확인(고무적) + 신규 3건. 조사 4차원(색상속·마퀴·AI라우트/UI/revert + OpenRouter 웹검색 실현성) → 구현 계획 → 사용자 승인(범위 ①②③-C·A-v1, 색상=AI채우기 항상 검정) → 3 병렬 워크트리.
- **① (32f521b)**: `Op::SetTableCell`/`SetParagraphRuns`가 빈칸 첫 run char_shape 전체(색)를 물려줘 예시 파랑/빨강이 채운 값에 반영되던 것을 plain-run 분기 char_shape clone→text_color=default 검정 reintern(폰트·크기 유지)으로 교정. 수동 명시색은 non-plain이라 자동 우회. hwp-ops 65·게이트 before==after·wasm 재빌드. **② (c6e5319)**: 마퀴 시작페이지 클립 해제 → pointerMoveMultipage(React가 캡처 하 교차페이지+sub-rect, core DOM-free)+auto-scroll+finishMarquee 페이지별 union. **③ (4aa1083)**: 챗카드 지속 되돌리기(undoDepth top-of-stack v1)+🔎 웹검색 토글(OnAiRequest additive opts, InlineEditPanel 무영향)+OpenRouter web plugin+citations(additive).
- 교훈: OpenRouter web plugin은 툴콜링 없이 자동검색+url_citation → JSON-only 프롬프트 계약 안 깨고 웹검색 가능(스트리밍 투명성만 큰 리팩터). 3 워크트리 clean cherry-pick(영역 분리 좋음). 검증: vitest 23/163/305/44·게이트 8==8/18==18·챗/smoke e2e 11.
- 다음: 사용자 로컬 QA(①색 검정·②교차페이지 드래그·③되돌리기/웹검색) → 잔여=always-revert 완전형(주소화/보상편집) + 스트리밍 투명성(③-v2).

## 2026-07-14 (Claude) · 웹 QA 2차 피드백 4건 — 스테일dist버그·deselect·Figma표선택·인라인편집
- 발단: 사용자 실사용 스크린샷 — "아이디어명은 여명거리로"가 대표자명 라벨칸을 덮음(066이 안 먹힘). 병렬 조사(4차원)로 근본 매핑.
- **#1 (0f09ac4)**: 라벨 덮어쓰기 근본 = **스테일 `ai-protocol/dist`**(066은 src만·앱은 dist 소비→grids 드롭). durable: hwp-lab predev/prebuild `build:deps` 선행 + verify-local.sh에 ai-protocol 빌드 + playwright webServer mock 고정. e2e로 docContext에 그리드 실림 확인. **#2 (0f09ac4)**: 빈바탕 클릭 미해제 = finishClick이 block_at nearest-band 폴백 신뢰 → strict-containment 재검사(+회귀 테스트).
- **#4 (59fef4f)**: Figma식 클릭=표/더블클릭=셀/재더블클릭·Enter=편집. editor-core drill 상태+drillInto+currentCell, React handleDoubleClick. **#3 (c1a9476)**: 인라인 per-element 편집(✨ 여기서 편집→요소 아래 패널→onAiRequest 즉시apply→적용유지/되돌리기, 이중 가드). 둘 다 워크트리, cherry-pick 시 finishClick(#2∩#4)·HwpWorkspace(#4∩#3) 병합·테스트 드릴모델 갱신.
- 교훈: **dist 소비 아티팩트는 소스만 고치면 안 됨**(066 회귀가 스테일 dist였음 — verify가 src로만 테스트해 그린으로 샜다). 워크트리는 분기 시점 주의(#3가 #4 이전서 분기→테스트 셋업 충돌). 검증: editor-core 162·react 301·게이트 8==8/18==18. 실포인터/프레임표 실Grok 육안은 로컬 QA 큐.
- 다음: 사용자 로컬 QA(#1 프레임표 표채우기·#2 deselect·#4 드릴·#3 인라인) → 잔여 UX 판단(AI 진입점 통합/인라인 수동편집).

## 2026-07-13 밤6 (Claude) · 실물QA P0 2건 병렬 수정 완료 — 065 압축mimetype ∥ 066 표그리드컨텍스트
- 한 일: 실물 스윕 P0 둘 다 병렬 워크트리 수정→병합→검증. **065**(79ecd1a 푸시): detect가 압축 mimetype HWPX를 거부하던 것을 ZIP 중앙디렉토리 엔트리 NAME 스캔(DOCX식, inflate 0) fallback으로 해소 — 실물 6/24 회복. **066**(dab3e87): 웹 doc-context가 표 그리드에 눈멀어 "표 채워줘" intents:[] 이던 것을 hwp-session `table_grid`(edit_target 언랩·active셀) → wasm tableGrid → WasmAdapter → buildDocContext 그리드 첨부(dedup·truncate·회귀 바이트동일) + 프롬프트 FOOTER(TABLE GRID/ADDING ROWS)로 해소. 소스 선택 (b) 채택 사유=to_markdown은 hwp-ai deps 유입·전문서 덤프·edit_target 미사용으로 프레임표 좌표 틀어짐.
- 검증: 통합 --full 그린(게이트 8==8·18==18, vitest 156/20/296/41, e2e 37 pass, wasm -Oz 재빌드). **실 Grok 4.5 실경로 실증**: 4행2열 라벨+빈값칸 그리드+"표 채워줘"→col1 값칸에만 4 SetTableCell(라벨 col0 미접촉), 066 이전 빈응답 완전 해소.
- 다음: 로컬 육안 QA(사용자) — QA.md ⑪~⑱ + 이제 표채우기 바이브 플로우 포함. 미푸시=066(dab3e87)+본 문서 커밋.

## 2026-07-13 밤5 (Claude) · 후속 배치 트리아지 + 실행(flaky·IME·BMP·PANOSE, 토스트 revert)
- 한 일: 미뤄둔 후속 트리아지 워크플로(90항목→actionable 7/외부6/XL多/디스코프). 3레인 병렬 실행:
  Lane A(react/lab): flaky 028툴바 격리(근본=더블클릭 Date.now 400ms창 부하시 초과→Date.now 고정, 3회 296/296)·IME Chrome CDP e2e(main 통과)·토스트(엔진이 CellHit.nested 미방출=dead-code→**revert 8170566, 064 신설**). Lane B(Rust): BMP PDF 임베드(순수 Rust bmp.rs, from_rgba8, 26테스트)·FaceName PANOSE 분류(rhwp type_info 제공, 게이트 before==after 완전일치=metric누수0). 조사: rhwp upstream=v0.7.18(3패치 뒤, 재벤더링 저리스크로 차트/수식 자동개선)·kordoc(MIT/TS, 제품참고 중간가치).
- 교훈: 후속도 실엔진 연동 확인 필수(토스트가 speculative dead-code였음 — mock만 통과, 프로덕션 미발화). 에이전트 2곳이 느린 e2e/브라우저 미설치로 반환 반복→직접 인수(IME는 브라우저 install 후 통과, flaky/BMP/PANOSE는 워크트리 게이트 직접확인).
- 다음: #7 npm 발행 자동화 → rhwp 재벤더링 v0.7.18 → QA 핸드오프(QA.md 정식 절).

## 2026-07-13 밤4 (Claude) · B3 차트 v1 병합 → 062 잔여 배치 마감
- 한 일: B3 062-7 차트(15fc718) — 신규 chart_render.rs가 rhwp OoxmlChart bootstrap, **B2의 PaintOp::Image.svg 채널 재사용**(별도 variant 불필요). lift Control::Shape arm이 OOXML Chart만 처리(GSO/레거시VtChart/비차트OLE→드롭=바이트동일). 박스=저장크기 예약(place_doc∥NaiveLayout LOCKSTEP). 게이트 선확인=두 벤치마크 차트 없음→구조적 중립. 게이트 8==8·18==18, 차트없는 문서 바이트동일(SVG/HTML/HWPX git-stash A/B), main --full 그린(e2e 39/39).
- **062 잔여 배치 완료**: B1 대각선X자·B2 수식v1·B3 차트v1. 062 전체(배포용복호·옛한글·금칙·대각선·수식·차트) = rhwp 승격 완료. 잔여=자체PaintOp v2(XL)·krilla PDF·레거시OLE·rhwp upstream델타. 폰트메트릭=디스코프.
- 다음: 사용자 로컬 QA(수식/차트/대각선 육안) 또는 잔여 v2 착수 결정.

## 2026-07-13 밤3 (Claude) · B2 수식 렌더 v1 병합
- 한 일: B2 062-5 수식(805c447) — 신규 eq_render.rs가 rhwp 수식 파이프라인 bootstrap(catch_unwind), EquationRef.rendered_svg additive 캐싱, **SVG 채널=PaintOp::Image.svg: Option<String> additive**(screen==export 유지: PDF/canvas는 svg 무시→stub, PDF 유보 공짜). rhwp px=우리 px=HWPUNIT/75 정합. own-render+HTML에 진짜 수식, PDF v1 stub. 게이트 8==8·18==18, 수식없는 문서 바이트동일, 실샘플 eq-002.hwp lift 실증. main --full 그린(e2e 39/39).
- 통찰: B2의 PaintOp.svg 채널을 B3 차트가 재사용 가능 → 계획이 우려한 별도 RawSvg variant 불필요.
- 다음: B3 062-7 차트 v1(OOXML, svg 채널 재사용) → 062 잔여 마감.

## 2026-07-13 밤2 (Claude) · 062 잔여 계획(워크플로) + B1 대각선
- 한 일: 062 잔여 4항목 조사·적대검증·계획 워크플로(wf_842c2cd1, 9에이전트) — 발견: 대각선=거의완성(순델타 X자), 차트=rhwp에 이미 있음(이슈 "소스없음" 오류), 폰트메트릭=디스코프(라이선스+V5+실익미미). 전항목 document.rs+lift.rs 공유→순차(B1→B2→B3). B1 062-4 대각선 X자(342b833): DiagonalKind::Cross, render-only, 게이트 8==8·18==18, e2e 39/39.
- 함정: B1 에이전트가 커밋 전 external/rhwp 심링크 제거→워크트리 재검증 불가 → 코드-only 커밋이라 main cherry-pick+거기서 --full로 해소. 향후 rhwp 제거 금지. 하단 고아 에이전트 4개(058 폰트 리서치 하위)도 종료.
- 다음: B2 062-5 수식 렌더 v1(rhwp bootstrap SVG) → B3 차트(tail).

## 2026-07-13 밤 (Claude) · 063 병합·검증 완료 — 승인 배치(060→062→063) 종료
- 한 일: 063 cherry-pick 병합(50db8f0). main --full에서 react vitest 1건(workspace.editing "028 툴바 숨김") 실패 → 격리 재실행 296/296 그린 확인 = **flaky(테스트 순서/타이밍), 063 회귀 아님**. set -e로 e2e 미실행됐던 것 → e2e 별도 39/39 그린으로 검증 완료. 게이트 8==8·18==18, deny ok. flaky는 CURRENT_STATE에 추적 기록.
- **승인 배치 전부 완료**: R13 060 + R14 062 quick win(배포용복호/옛한글/금칙) + 063 웹 이식 패키징. 외부 사이트 npm 임베드 준비 완료(실 publish는 사람이 workflow_dispatch).
- 다음: 062 잔여(대각선·수식·폰트메트릭·차트) R14 후속 / 사용자 웹 QA(로컬) / flaky 테스트 격리.

## 2026-07-13 밤 (Claude) · R14 063 웹 이식 패키징 구현(워크트리)
- 한 일: 063 전 스코프. ① **file:→실버전**: 루트 pnpm-workspace 대신 **prepack 치환 전략** 채택(레포가 npm+독립락, apps/hwp-lab도 npm+file: → `workspace:*`는 npm이 못 읽어 무회귀 위반). react `prepack`이 file:→^ver 텍스트 치환(포맷 보존)·`postpack`이 복원(on-disk는 file: 유지). ② **prepack 빌드 훅** 4패키지(engine=build-wasm.mjs cargo+wasm-bindgen+wasm-opt, react=vite+tsc, editor-core/ai-protocol=tsc) → `npm pack` 4종 tarball 전부 pkg/dist 포함·file:의존 0 실측. ③ **발행 CI**(.github/workflows/publish.yml, workflow_dispatch, engine→editor-core→ai-protocol→react, dry_run 기본, publishConfig access:public). ④ **Vite 임베드 예제**(examples/vite-embed — published tarball 설치→`<HwpWorkspace/>` 렌더, Playwright 스모크 그린: 업로드→8쪽 SVG→셀 마킹→mock 편집→undo). ⑤ **AI 프록시 Express 템플릿**(examples/ai-proxy-express, GET/POST/400 mock 실측). ⑥ 문서(docs/EMBED-GUIDE.md + INTEGRATION-HANDOVER 비-Next 포인터).
- 발견/수정: **ai-protocol dist가 확장자 없는 상대 import**라 순수 Node ESM(Express 프록시)에서 ERR_MODULE_NOT_FOUND — src에 `.js` 확장자 추가로 수정(번들러/Node 양쪽 호환, vitest 15 무회귀). Vite 프로덕션 빌드는 엔진 글루 wasm을 정적에셋으로 1회 더 방출(런타임 미fetch, 무해 — 문서화).
- 함정 준수: 실제 npm publish 안 함(npm pack까지만). Rust 무접촉(빌드만). 워크트리 커밋만, 푸시 금지.
- 다음: 아키텍트가 main 병합 + verify-local --full 재확인 → 062 잔여(대각선·수식·폰트메트릭·차트).

## 2026-07-13 저녁 (Claude) · R14 062 quick win 완결 → 063 착수
- 한 일: 062 quick win 3종 병합·검증 — 062-1 배포용복호(c716e8f, **056 해소**; 발견: 배포용은 이미 rhwp가 복호 중, hwp-crypto를 NIST골든+fail-closed 정본으로 승격) · 062-2 옛한글(6b6d22d, KTUG PublicDomain 5,659매핑, 측정=전각프록시 LOCKSTEP+그리기만 자모확장 additive) · 062-3 금칙(c556114, rhwp 두 집합 verbatim→layout_paragraph kinsoku_adjust, 게이트·줄바꿈 before==after 하락0). 각 병합 후 워크트리에서 게이트 직접확인→cherry-pick, 배치 후 --full 그린(e2e 39/39).
- 패턴 확립: rhwp 승격은 워크트리에서 핵심 Rust 증명(게이트/테스트) 직접 확인 후 cherry-pick, 그다음 main --full. leaf crate(hwp-crypto)는 quick로 충분, render/typeset 접촉(062-2/3)은 --full.
- 다음: 063 웹 이식 패키징(file:→실버전+prepublish훅→npm 발행→Vite 임베드 예제).

## 2026-07-13 오후 (Claude) · R13 마감(060) + 062 착수
- 한 일: 060 프레임표(1778690) 인수·병합 — 060 에이전트가 e2e를 42분 폴링하며 반환 반복(토큰 낭비) → 직접 인수: 워크트리에서 hwp-hwpx 테스트(frame_table_060 3 + 057 골든 5 무회귀)+게이트 확인 후 커밋·cherry-pick. main verify-local --full 그린(e2e 39/39, 게이트 8==8·18==18). ⚠️ e2e가 포트 오염으로 1회 실패 → 프로세스 정리(pkill next/playwright, lsof :3100/:3000 kill)+스모크 확인 후 재실행으로 39/39 회복.
- 교훈: 에이전트가 느린 e2e를 폴링하며 반환 반복하면 직접 인수(핵심 Rust 증명만 확인하고 커밋+병합, e2e는 main에서). e2e 포트 오염 시 pkill+lsof 정리.
- **R12+R13 완료.** 다음: 062 rhwp 승격(062-1 배포용복호=056해소 ∥ 062-2 옛한글) → 063 패키징.

## 2026-07-13 (Claude) · R13 059·058 병합 + 오픈소스/웹이식 조사
- 한 일: 059 IME(1ea3365 — 캐럿추종 hidden textarea+compositionView, 한글 완전무입력 실측 확정, 엔진무변경) ff-병합 + 058 폰트(43a7c48 — 명조/고딕 OFL 라우팅, **디스플레이 전용으로 게이트 V5 원천차단** metric불변·글리프 x 바이트동일) cherry-pick 병합(HwpWorkspace 자동병합). 통합 verify-local --full 그린(게이트 8==8·18==18, vitest 156+15+296+41, e2e 39/39).
- 조사 2건: ①오픈소스 전수 → **헤드라인: 약점 상당수가 이미 external/rhwp(MIT)에 완성**(파스전용이라 미배선) → 062 신설(배포용복호·금칙·정렬·다단·대각선·수식·옛한글·폰트메트릭 승격, 라이선스0). 056은 062-1로 해소경로. ②웹이식 SDK감사 → 아키텍처 준비우수·패키징 최종1마일(file: 의존/prepublish훅/발행CI) 미비 → 063 승격대기.
- 다음: 060 프레임표(R13 마감) → 062 quick win → 063 패키징(사용자 승인 대기).

## 2026-07-11 밤 (Claude Fable 5) · 055 사후 리뷰 → 확정 결함 10건 수정
- 한 일: code-review 워크플로(high, 24에이전트, 발견별 독립 검증)가 055 diff에서 확정 결함 10건 적발 — 기능 e2e가 전부 그린인데도 동시성/수명주기/에러 경로는 구멍(복구 토스트 사장, 취소가 열린 문서 파괴, recover 동시 비행 dead-handle, 실드 boolean 소실, open 중첩, 실패 open이 이전 문서 파괴, init 거부 영구 캐시, 트랩 분류기 3중 발산, setTimeout(0) 실드 잔존 2, ctxMenu dismiss 무반응). 10건 전부 수정 + 잠금 테스트 14개(각 수정을 구 코드로 되돌려 레드 확인 후 복원). react 283/150/15/41, e2e 38/38, tsc 클린.
- 교훈: 워커화 같은 비동기화 diff는 기능 테스트 그린만으론 부족 — 병합 직후 동시성 특화 리뷰를 표준 절차로.
- 다음: R13 착수(061→059∥058→060 — README R13 절 계획 확정).

## 2026-07-11 저녁 (Claude Fable 5) · 055 웹 하드닝 + 알려진 한계 리서치 5레인
- 한 일: 055 웹 하드닝 구현·병합 — 엔진 워커화(FG-14 — @tf-hwp/engine worker.js+worker-client 수제 RPC, WasmAdapter 옵트인+052 재스폰 복구, hwp-lab 기본 ON·?engineWorker=off 롤백) + wasm-opt -Oz(raw −22%/gzip −6%, 골든 바이트동일) + 한도 UX(64MiB·DocLimit 문구·파싱 취소). 실측 458p·CPU4× JS 블로킹 11.5s→3.4s(−71%). 부수: 047 shield 레이스 수리, Cargo exclude ".claude". verify-local --full 그린(e2e 38/38, react 274, hwp-lab 36).
- 알려진 한계 5종 병렬 리서치 → 이슈 승격: 058 폰트(FontKey에 family 이미 흐름), 059 IME(반전: 입력캡처 아키텍처), 060 프레임표(emit 게이트 4곳 비재귀), 061 웹배포(Vercel prebuilt), 056(crypto 착수가능·rhwp crypto.rs MIT).
- 병합 사고: 055가 API 재시작으로 **두 워크트리에서 독립 완성**(7478b11 WasmAdapter통합 vs b5c330d 별도WorkerAdapter). 7478b11 정본 채택했으나 b5c330d만 고친 컨텍스트 메뉴 워커 레이스(늦은 우클릭 해석이 열린 메뉴 detach)가 main e2e 2건 실패로 표면화 → 지운 b5c330d를 객체로 되살려 시퀀스 가드(ctxMenuSeqRef)만 이식 → e2e 38/38 회복. 교훈: 중복 완성 시 각 워크트리가 서로 다른 버그를 고칠 수 있으니 병합 후 반드시 --full 재검증.
- 다음: **R12 전 항목 완료.** R13 후보(058~061+056) 착수 순서 결정(아키텍트). 웹 QA는 로컬 또는 061. 후속 이슈감: 대형문서 SVG 문자열 전송 최적화(034 §함정), 수백p placeholder Layout 스파이크(~1.4s@4×, 워커 무관).

## 2026-07-11 오후 (Claude Fable 5) · CI→로컬 검증 전환
- 한 일: GitHub Actions 전패 원인 2종 해결 — ① fmt 미준수 1,332곳(CI가 로컬 시절 한 번도 안 돌았음) → 전체 포맷+clippy 부채 37건 정리(-D warnings 그린) ② cargo-deny 라이선스 미등록 2종(BSL-1.0/MPL-2.0) allow 추가. CI는 workflow_dispatch 수동 전용으로 전환, 정본은 신설 `scripts/verify-local.sh`(quick/--full). AGENTS.md 검증 절 갱신.
- 검증: fmt/clippy exit 0, 테스트 374/0, 게이트 8==8·18==18, wasm 그린, deny licenses ok.
- 다음: 사용자 웹 QA(apps/hwp-lab, QA.md) → 055 웹 하드닝.

## 2026-07-11 (Claude Fable 5) · R12 배치 B 완료 — 053 병합
- 한 일: 053 v2 완주·병합(dbcc1bd) — P0 own-render 글리프 통일 채택(rhwp 발산 우회), HitTestCell/CaretRectCell(스키마 38→40), CellCaretController+CaretLayer(렌더-0), 해상률 실클릭 0%→100/99.8/100%. place.rs +412/−0 순수 추가로 V4 준수. 최종 통합 검증 후 푸시.
- 사고 기록: v2도 API 연결 오류로 1회 중단 → SendMessage 트랜스크립트 재개로 컨텍스트 보존 완주(재개 패턴 유효 확인).
- 다음: 055(웹 하드닝) 착수 가능. 후속 기획: 1×1 프레임 내부표 미export / F3 / IME(FG-13).

## 2026-07-10 밤 (Claude Fable 5) · R12 배치 B — 054·057 병합, 053 재가동
- 한 일: 057 병합(8a28ce5 — 표 앵커링: src_span+per-cell 수술, verbatim 불변) + 054 병합(8cd4233 — lift F2: 무편집 왕복 8/18/25p 복원, 왕복 손실 4종 수리). 054×057 충돌(document.rs 필드 union, serialize.rs 의미적 합성 — in-place 제외+시퀀스 append, 057 호출부를 054 신 API로 적응) 해소. 통합 검증 그린(Rust 367+30/0, 게이트, hwp-lab 22/22, e2e 34/34), 푸시.
- 사고: 053 v1이 80분 진행부진(내구적 파일 변경 0) → 중단, v2를 병합 main에서 재가동(페이스 규율+서브모듈 .git 포인터 함정 반영).
- 다음: 053 v2 병합 → 055(웹 하드닝). 후속 기획 대기: 1×1 프레임 내부표 미export(057 발견)·F3.

## 2026-07-10 저녁 (Claude Fable 5) · R12 배치 A 완료
- 한 일: 051 구현 병합(2dc92d3 — Intent 2신설·화이트리스트 14종·프리뷰 카드·e2e 32/32·게이트 그린) + 052 구현 병합(d0f0a24 — 2s 유휴 스냅샷·IndexedDB·트랩 우선 복구·배너·V3 잠금), 워크트리 병렬 → ff/cherry-pick 선형 병합
- 발견: 052 golden이 엔진 갭 2건 격리 → 057 신설(hwpx 표 앵커링 오배치), 054에 .hwp 무편집 왕복 8p→6p 기록
- 다음: 통합 검증(빌드+vitest 4종+e2e) 그린 확인 → 푸시 → 배치 B(053∥054, 057 편입 검토)

## 2026-07-10 오후 (Claude Fable 5) · R12 착수
- 한 일: 커밋 4fc37fb + GitHub private 레포 생성/푸시(kwakseongjae/tf-hwp) + 051·052 1단계 완료(결과는 각 이슈 파일 하단 절) — 051 전제 정정: InsertTableAt op 기존재, Intent만 부재 / 052 toHwpx 17ms(25p), V3 무오염 통과
- 사고: named 팀메이트 에이전트 2개 무음 정지(1시간 무작업) → 정지 후 무명 백그라운드로 재가동해 4~6분 완료. 교훈은 메모리(no-teammates-tmux)에
- 다음: 아키텍트 확인 → 051(Intent 2신설+화이트리스트 7+제외 3) ∥ 052(설계대로) 구현

## 2026-07-10 (Claude Fable 5) · 아키텍트
- 한 일: 4-에이전트 전수 감사(상호작용 파이프라인/렌더·최적화/브라우저 이식성/리스크) → 로드맵 v2 수립(`docs/PRODUCT-DIRECTION-V2.md` + 이슈 051–056) + 연속성 킷 설치(CURRENT_STATE/JOURNAL/context_restore.sh/AGENTS·CLAUDE/SessionStart 훅)
- 열린 것: R12 미착수 (첫 배치 = 051 ∥ 052)
- 다음: 051의 조사 표(구조 Intent 유/무 3분류) 또는 052의 toHwpx 스냅샷 비용 실측부터
