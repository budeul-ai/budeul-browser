# 설계 문서에서 옮긴 경위

이 파일은 2026-12-04에 `docs/design.md`에서 옮긴 과정 기록이다. 설계 문서는 지금의 계약과 결정, 그 이유만 남긴다. 결정이 어느 단계나 검토에서 나왔는지, 누가 확인했는지, 단계마다의 앞 값, gate 실행의 기록은 여기에 모았다. 아래의 단계 이름(M0~M4), 검토(R1, R2), 결정 번호(C1, D3, A12 등), 지적 번호, 역할 이름(주 세션, closer, fixer, 구현자, harness, QA 담당)은 그때의 기록을 그대로 따른다. 노트 파일의 자리는 [과정 문서](../README.md)에 있다.

절 번호는 지금 `docs/design.md`의 절 번호다. 옮긴 글은 문장을 거의 그대로 두었고, fixture 페이지 이름은 일반 이름으로 바꾸었다.

## 1. 옮긴 글

### 머리말 (design.md가 반영한 범위)

design.md의 머리말은 2026-12-04에 이렇게 적었다: 같은 날 M0의 결과와 그 뒤 주 세션의 결정을, 이어서 M1과 R1 검토가 만든 것을, 그다음 M2(사람과 제어권, 승인, 라이브 뷰, trace), R2 검토와 그 수정, 실제 한국어 서비스 페이지에서 찾아 고친 것, 실제 페이지로 옮긴 QA, 주 세션의 M2 gate를, 마지막으로 M3의 측정 QA와 그 뒤의 고침(봇 확인 문구, 도움 요청 문구, `act`의 `observe: "full"`), M4(예시 manifest, seccomp 프로필, `dev/live.sh`), 라이브 뷰의 한국어 입력과 붙여넣기, 주 세션의 마지막 gate를 반영했다(18:12까지의 기록과 마지막 gate의 두 log).

### 표기 (결정 번호의 체계)

design.md는 한때 결정의 출처를 번호로 가리켰다. 날짜가 붙은 [결정]은 M0에서 정했거나, M0 뒤, R1 뒤, M2와 R2 동안 주 세션이 정했거나 받아들인 것이다(`m0/m0-results.md`, `design/decisions-after-m0.md`, `review-1/r1-decisions.md`, `review-2/r2-fix-plan.md`, `coordinator-state.md`). R1 결정은 그 파일의 번호(C1, D3, A12 등)로 가리켰다. R2 항목은 "R2"를 앞에 붙여 `m2-control.md` "R2 fixes"의 이름(R2 C1, R2 W2, R2 B3 등)으로, guard 판정은 `r2-fix-plan.md`의 번호(R2 guard 판정 2)로, 네 검토 보고서(`r2-findings-{control,live,guard,wiring}.md`)의 지적은 그 번호(R2 live 지적 3)로 가리켰다. "실제 페이지 지적 X"는 `m3/real-sites.md`의 글자(A, C, H, J, N, T1~T4, 측정 실행의 M1~M6)다. [목표] 가운데 M3에서 잰 것은 잰 값으로 바꾸었다. 아래 절들의 괄호 속 번호는 이 체계를 따른다.

### §4.2 프레임 줄

R1 때에는 막 넣은 다른 사이트 프레임(Chromium 156이 부모 프로세스의 빈 문서로 두는 것)이 표시 없는 `iframe` 줄이 됐다. M2에서 control 구현자가 막 넣은 프레임과 처음부터 느린 프레임도 ` [still loading]`으로 끝나게 했다(Chromium 156). 프레임 줄의 결정은 R1 결정 C2(URL 규칙에 걸린 프레임)와 C3(다른 문서로 가는 중)이다.

### §4.3 도구 설명의 길이

`request_help`의 설명은 도움 문구를 고칠 때(M3 측정 실행 뒤, closer) 408자에서 473자가 됐다.

### §4.3 끝까지 돌지 않은 단계의 글

처음 결정(D1)은 `secret_field`로 막힌 단계의 글만 `<hidden>`으로 한다고 했다. 구현이 끝까지 돌지 않은 모든 `fill`, `type`, `dialog`로 넓게 잡았고, 주 세션이 받아들였다.

### §4.3 누르기 직전의 확인

누르기 직전의 hit test는 R2 guard 판정 13과 14:34의 주 세션 판정에서 나왔고 closer가 넣었다. 고치기 전 시험은 guard fixture의 hover 메뉴와 움직이는 덮개였다. 판정을 넣은 뒤 closer의 e2e는 새 컨테이너에서 main 153/153이었다(주 세션 기록, 14:51).

### §4.8 journal의 범위

설계 spec(A)은 모든 호출을 journal에 남긴다고 했다. M0 뒤 `act`(와 뒤에 `request_help`)만 남기기로 했다.

### §4.9 오류 코드가 늘어난 차례

처음 정한 20개에 M0이 셋(`invalid_argument`, `unauthorized`, `forbidden`), M0 뒤의 결정이 `call_conflict`를, M2가 `denied_by_policy`와 `wrong_state`를, R2가 `bot_check`와 `busy`를 더해 28개가 됐다(2026-12-04). R1 뒤에 문장을 표와 맞췄다(D5).

### §5.1 Runtime.enable

설계는 DOM 변경 카운터에 observer 스크립트만 있으면 된다고 보았다. M1에서 binding 때문에 `Runtime.enable`이 필요해졌고, R1 결정 C4로 이번 빌드에 두었다. M3에서 `navigator.webdriver`와 함께 봇 자가 진단 페이지로 재기로 했으나 재지 않았다.

### §5.1 시작 순서

M0에서 daemon이 기다리는 새 target마다 `Runtime.runIfWaitingForDebugger`를 보내게 만들었고(시작 205에서 245 ms), M1의 탭 모델이 이 일을 넘겨받았다.

### §5.5 한국어 입력의 결정 경위

M0 뒤의 결정은 M1에서 재고, 틀린 값으로 끝나는 입력란에서만 `Input.imeSetComposition` 길로 가는 것이었다. M1의 측정(한국어 입력 fixture) 뒤에 조합 글은 늘 그 길로 가기로 했다.

### §6.4 live token을 싣는 곳

M2는 live token을 주소에 실었다. R2 live 지적 3으로 subprotocol로 바꿨다.

### §6.5 viewer의 첫 확인과 입력기 문제의 발견

viewer는 M2 live 구현자가 만들고 R2 live fixer가 고쳤다. 확인: live 구현자가 컨테이너 안의 Chromium으로 페이지를 열었다(M2). 주 세션이 Claude 앱의 브라우저 pane에서 viewer token으로 열었다(14:42). 소유자가 controller 링크로 열어 14:43에 제어를 가져가고 14:50에 "Hand back"으로 돌려주었다(7분 7초, 주 세션 기록 14:51).

찾은 것: 사람이 입력기로 조합한 한국어가 낱자모로 닿았다. 그동안 소유자가 macOS의 Chrome에서 한국어 입력기로 원격 주소창에 친 검색어가 Google 주소에 세 음절이 아니라 낱자모 아홉으로 들어 있었다(주 세션, 상태와 log만 보고). 구현자의 확인은 완성된 음절을 keysym으로 보냈고, e2e가 RFB로 치는 키는 모두 ASCII라서 이것을 보지 못했다. 15:09에 live fixer에게 보냈고 15:29에 고쳤다(`r2-fix-live.md`의 "15:09 addition"). 그 전의 viewer는 noVNC의 canvas에 focus를 주었다.

### §6.5 소유자의 시험

소유자가 17:28에 자기 Mac의 기본 브라우저에서 `dev/live.sh`로 `nodeul-browser-dev`(이미지 `:m3`, 입력기 고침과 붙여넣기가 들어 있다)의 라이브 뷰를 열고, 17:29:11~17:30:21 제어를 쥐었다가 돌려주었다. "잘 된다"는 17:30의 답이다. 입력의 증거는 주 세션이 보았다: 탭이 Naver 검색에 있었고 검색어가 조합된 음절이었다. 앞 빌드에서는 같은 길에서 낱자모가 남았다.

### §6.5 붙여넣기의 발견

15:29에 주 세션이 `ime.js`를 읽다가 내장 viewer에 붙여넣기가 아예 없다는 것을 찾았다(`rfb.clipboardPasteFrom`을 부르는 곳이 없었다). live fixer가 15:49에 넣었다(`r2-fix-live.md`의 "15:29 addition").

### §7.2 guard 표의 앞 값

guard 구현자의 자기 표 `crates/nb-guard/tests/table.rs`로 잰 값. M2 표 230행: precision 104/105, recall 104/107. R2 표 312행에서 고치기 전 코드는 109/116, 109/164였고 고친 코드는 158/159, 158/162다(설계에는 고친 값만 남겼다).

### §7.2 guard 비용의 앞 값

R2 guard 판정 20으로 고치기 전의 비용(같은 조건: release 빌드, Apple silicon, 200,000번, 3회): 판단하지 않는 click `검색` 15.3–15.7 µs, 8개 `fill` 묶음 13.0–13.2 µs. 고친 뒤는 8.4–8.6 µs, 0.04 µs다.

### §7.3 승인 끝점

M2에서 만든 승인 끝점이 설계 처음의 [해석]을 대신했다.

### §7.4 preflight의 한계를 받아들인 때

preflight가 ref의 요소를 판단하고 `act`가 누름이 닿는 요소를 판단하는 차이는 R2 G8로 나왔고, 주 세션이 14:34에 한계로 받아들였다. 가운데에 "삭제하기" 버튼이 든 카드의 예는 closer가 Chromium에서 확인했다.

### §7.6 승인 사실의 두 단계

`GuardedStep`은 M2에서 만들었고, `BoundFacts`(프레임 origin, 링크 주소, form, popup을 연 페이지, modal 질문, 고른 항목, 보내는 값)는 R2에서 더했다.

### §7.6 지금 화면 끝점

`GET /v1/screenshot`을 사람이 쥔 동안 409로 거절하는 것은 주 세션이 14:34에 판정했다.

### §8.2 healthz와 readyz

설계 처음의 [해석]은 `/healthz` 하나가 Chromium이 붙어 있을 때만 성공하는 것이었다. M0 뒤에 둘로 나눴다(`decisions-after-m0.md`).

### §8.2 cancel

`{}`로 모두 취소하는 것과 같은 `call_id`를 기다리는 다른 요청의 규칙(D9)은 M1에서 정했다. M1의 구현은 모든 단계를 이미 돈 호출도 취소했다고 답했고, 뒤에 `cancelled`에서 뺐다.

### §8.2 request_help와 이벤트 stream

M2 전까지 `POST /v1/tools/request_help`는 404였다(D11). M2에서 만들었다(§4.6). 이벤트 stream도 M2에서 만들었다.

### §8.5 STRICT_ORIGINS의 기본을 적은 곳

`m2-control.md`의 설정 표는 `STRICT_ORIGINS`의 기본을 "the guard's list"라 적었다. 코드에서 이 변수는 내장 목록에 host를 더할 뿐이고 기본은 없음이다. 설계는 코드를 따른다.

### §8.5 ALLOW_PRIVATE

`NODEUL_BROWSER_ALLOW_PRIVATE`는 M0 뒤에 정했고(loopback과 사설 주소를 열었다), R1에서 없애고 `NODEUL_BROWSER_ALLOW_LOOPBACK`으로 바꿨다.

### §8.6 URL 규칙

M0 뒤의 결정은 loopback, 사설, link-local 주소를 `NODEUL_BROWSER_ALLOW_PRIVATE=1`이 아니면 거절하는 것이었다. R1이 그것을 지금 규칙으로 바꿨다(`decisions-after-m0.md`의 R1 harness 절, C2, A11).

### §8.7 CLI 한도

M1의 CLI 한도(도구 150초, `request_help` 11분)는 차례 기다리기를 세지 않았다. 지금은 도구 250초, `request_help`는 한도 없음이다.

### §9.1 python3

설계 spec C §C2는 "Python 없음"이었다. openbox의 의존성으로 python3가 따라온 것은 M0에서 알았고, M4에서 이미지를 줄일 후보로 적었다.

### §9.1 X display와 파일 권한

X display의 쿠키와 umask 077은 R1 뒤에 정했다(D1, D2). daemon fixer가 dev 컨테이너에서 확인했다.

### §9.2 관리 정책의 수

M0에서 chrome://policy가 15개 정책을 모두 적용했다고 보였다. `NewTabPageLocation`이 16번째였고, R2 live 지적 1, 2로 넷을 더해 20개가 되었다(live fixer). 그때 `dev/smoke.sh`는 56개 검사로 늘었다(정책, 막힌 주소, 전체 화면 포함).

### §9.3 정지 예산

처음 설계는 `Browser.close` 뒤 최대 10초였다. R1 검토는 돌거나 기다리는 호출과 멈춘 client가 정지를 그보다 길게 끄는 것을 찾았고, 지금의 순서와 상한(D8)이 되었다. 확인은 daemon fixer가 dev 컨테이너에서 했다.

### §10 예시 manifest를 만든 때

예시 manifest는 M4에서 harness가 만들었다(`m4-harness.md`). 주 세션이 15:27에 StatefulSet, Service, NetworkPolicy, 인스턴스 kustomization, `dev/live.sh`, README를 읽고 `dev/k8s-check.sh`를 돌렸다.

### §10 seccomp 판정

주 세션이 15:19에 위 표의 seccomp 행이 맞다고 판정했다. 15:09의 M4 넘김 글이 "기본 seccomp 프로필"이라 한 것은 틀렸다고 했다.

### §10 seccomp 프로필을 돌려 본 것

주 세션이 16:32에 이미지 `:m3`로 arm64 프로필을 podman에서 한 번 돌렸다.

### §11 trace

trace는 M2에서 만들고(`m2-control.md`) R2에서 고쳤다(W2 그림을 찍지 않는 때, W3 줄의 크기, W5 앞 그림 다시 쓰기, W6 요청 경로 밖). 확인은 closer가 Chromium에서 했다.

### §12 성능 표의 측정자

§12의 M1 값은 driver 구현자가, R1 전후 값은 R1에서 다시 부른 같은 구현자(driver fixer)가 쟀다. 주 세션은 시간 측정을 되풀이하지 않았다. 방법과 다른 값은 구현 계획의 측정값 표에 있다.

### §12 trace 비용의 빌드별 값

closer가 R2를 마친 빌드에서 잰 값(끔/켬 320/363, 362/405.5 ms)과 M2 빌드의 값(315, 360.5, 355, 401.5 ms)을 견주었다. 묶음의 +7 ms는 실제 사이트 finding J의 `Process` 키 쌍과 단계마다의 봇 확인에서 온다(둘을 나누어 재지는 않았다). click이 finding D의 12:48 빌드(315.5 ms)보다 4.5 ms 느린 것은 마우스가 간 뒤의 다시 보기와 스크립트 `reveal`이다.

### §12 ego-browser 비교 제안

같은 `kr` 과제 여덟을 소유자의 Mac에서 ego-browser로 돌려 비교하자는 제안을 주 세션이 16:28에 했고, 답이 없었다(17:31 기록. 다시 묻지 않았다).

### §14.1 구성의 변화

`dev/`는 설계 spec의 배치에는 없고 구현 계획의 스크립트가 들어갔다. `nb-live`와 `nb-guard`는 M2를 시작할 때 빈 crate로 더했다(2026-12-04). 처음 배치는 라이브 뷰 relay와 승인을 `nb-daemon`에 두었다. 나눔은 `m2/m2-plan.md`에 있다. 그때 `docs/`에는 `design.md`와 `implementation-plan.md`가 있었다.

### §14.3 e2e와 gate 실행의 기록

M2 뒤에 harness가 `dev/e2e.sh`를 세 단계로 만들었다(`m2-harness.md` "Part 3"). 아래는 설계 문서에 있던 실행마다의 기록이다. 그때의 fixture 폴더 이름과 page 이름은 뒤에 fixture가 주제별 폴더로 옮겨지며 바뀌었다.

- **[결정, 2026-12-04] M2 뒤의 e2e**(harness, `m2-harness.md` "Part 3"). `dev/e2e.sh`는 세 단계로 돈다. main(153개), restart(4개. 재시작이 제어 상태, 승인, token을 잊는지 본다), settings(6개. 짧은 도움과 idle 한도, guard 정책 같은 설정으로 띄운다). 모두 163개다. M3 뒤에 closer가 main에 셋을 더해(봇 확인 note와 도움 문구에 둘, M6에 하나) 마지막 gate의 tree는 main 156개, 모두 166개다. M2와 R2가 더한 경우는 제어와 도움 요청, 승인과 preflight, 라이브 뷰(RFB 3.8 client로 controller와 viewer, 클립보드, token 운반, 연결 수, 만료와 취소), Chromium 정책, R2 고침, 실제 페이지에서 뽑은 fixture를 본다. R2 고침의 fixture와 실제 페이지에서 뽑은 fixture(`fixtures/real/`)가 더해졌다. fixture 서버의 `/challenge?status=403|429|503`은 Cloudflare가 확인하는 동안의 응답(`cf-mitigated: challenge`)을 흉내 낸다. `dev/smoke.sh`는 56개 검사다.
- 기록된 마지막 결과(2026-12-04):
  - harness, 13:43의 tree: 162/163(main 152/153, restart 4/4, settings 6/6). 떨어진 하나는 hover 메뉴 경우였다. closer가 원인(R2 B4의 스크롤이 일부 보이는 대상도 움직였다)을 고친 뒤 20/20이다. smoke 56/56.
  - closer, R2를 마친 tree: `cargo test --workspace` 559개 통과, main 152/153, restart 4/4, settings 6/6. 떨어진 하나는 긴 실행 뒤의 `live::the_clipboard_goes_in_and_never_out`이었고 새 컨테이너에서 10/10이다. 14:34 판정을 넣은 뒤 새 컨테이너에서 main 153/153이다.
  - 주 세션의 gate(`m2.sh`, 14:51~15:07: fmt, taplo, clippy, test, deny, shellcheck, 두 musl 빌드, e2e, smoke): 모두 통과. `cargo test --workspace --no-fail-fast` 559개, e2e main 153/153(578초), restart 4/4, settings 6/6, smoke 통과. gate가 남긴 것은 없다. 이 tree를 `.dev-notes/checkpoints/m2.tgz`로 묶었고, gate가 만든 이미지를 `localhost/nodeul-browser:m2`로 tag했다(15:08).
  - closer, M1과 도움 문구를 넣은 tree(17:09): `cargo test --workspace` 563개, 자기 이미지에서 e2e 155 + 4 + 6 = 165/165. smoke는 돌리지 않았다. M6을 넣은 뒤(17:23): `cargo test --workspace` 566개, 새 e2e case 하나. e2e 전체는 돌리지 않았다.
  - 주 세션의 마지막 gate, 첫 실행(`scratchpad/verify/final.sh`, 17:23:47~17:39, 이미지 tag `final`, `final.log`): M4, 입력기, 붙여넣기, M1, 도움 문구, M6이 든 tree다. fmt, taplo, clippy `-D warnings` 통과. `cargo test --workspace --no-fail-fast` 566개 통과, ignored 166(e2e main 156, restart 4, settings 6). viewer의 Node 시험 23/23. `cargo deny check` 통과. `shellcheck -x dev/*.sh qa/run.sh` 통과. `dev/k8s-check.sh` "all checks passed". 두 musl 빌드(크기는 구현 계획의 측정값). **e2e main 155/156**: `live::a_controller_clicks_and_types_through_the_live_view_and_nobody_else_can`이 `crates/nb-e2e/src/session.rs:363`에서 panic했다(결과 글의 "X,Y"에서 y 좌표를 읽는 줄. log에는 panic의 글이 없다). restart 4/4, settings 6/6. smoke "all checks passed". gate가 남긴 컨테이너, volume, secret은 없다(일부러 둔 `nodeul-browser-dev`와 소유자의 volume과 secret만 남았다).
  - 첫 실행의 실패 원인(harness가 재현함, `m4-harness.md`의 마지막 절): 새 탭에서 Chromium이 창의 자리를 페이지에 알리기 전에 script가 돌 수 있다. 화면 점을 한 번만 계산한 라이브 뷰 fixture 페이지가 틀린 점(`0,-455`)을 두었고 시험 helper가 그것을 한 번만 읽었다. 라이브 뷰, 로그인 도움, 전체 화면 fixture 페이지 셋이 다시 계산하고, `Session::page_when`이 200 ms마다 10초까지 다시 읽게 고쳤다. 같은 한 번 읽기를 다른 case 넷에서도 뺐다. 고친 case는 새 컨테이너에서 20/20이었다. 도구의 잘못이 아니다(창의 자리는 `load` 때 있고, daemon은 그 뒤에 navigation이 끝났다고 알린다). 관찰 자체는 §16이다.
  - 주 세션의 마지막 gate, 둘째 실행(같은 script, 17:57~18:11, 이미지 tag `final`, `final2.log`): 모든 단계 rc 0. fmt, taplo, clippy `-D warnings`, `cargo deny check`, `shellcheck -x`, `dev/k8s-check.sh` 통과. `cargo test --workspace --no-fail-fast` 567개 통과, 실패 0, ignored 166(e2e case). viewer의 Node 시험 23/23. 두 musl 빌드는 첫 실행과 같은 크기. **e2e main 156/156(588초), restart 4/4, settings 6/6, 모두 166/166.** smoke "all checks passed". gate가 남긴 것은 없다. 이 tree를 `.dev-notes/checkpoints/final.tgz`로 묶고 이미지는 `localhost/nodeul-browser:final`이다(주 세션, 이 문서 작업 뒤).

### §14.4 QA의 방향

QA를 실제 한국어 페이지로 판단하기로 한 것은 소유자가 2026-12-04 10:50 무렵 정했다(주 세션의 "QA rebase brief"). 진행과 결과는 `m3/qa-notes.md`에 있다.

### §14.4 Gmarket

nodeul-browser가 막힌 세 번은 시험 실행 11:2x, 측정 실행 15:31, 다시 돌림 17:16이고, agent-browser가 막히지 않은 것은 15:52다. 실제 페이지 지적 M2.

### §14.4 httpbin-form

`httpbin-form` 과제는 M2의 guard보다 오래됐다. 16:30에 판정해 과제에서 payment를 `allow`로 돌렸다.

### §14.4 다시 돌림의 이미지

다시 돌림은 이미지 `:m4`로, 측정 실행은 `:m2`로 했다. `:m4`에는 봇 확인 문구와 도움 요청 문구의 고침이 들었다.

### §14.4 다시 돌림에서 본 것

`act`의 `observe: "full"`은 실제 페이지 지적 M6으로 17:23에 고쳤다. `gmarket-search`가 스냅샷 없이 멈춘 것은 지적 M1이 `:m4`에서 고쳐진 것을 보였다.

### §14.4 어긴 규칙

Yes24의 읽기 규칙을 어긴 것은 주 세션이 16:30에 소유자에게 알릴 것으로 적었다.

### §14.4 처음 과제

실제 페이지로 옮기기 전의 처음 과제: probe의 공개 과제 다섯(HN, ko.wikipedia, Naver, GitHub, httpbin), fixture 과제(여러 단계 양식, 긴 페이지 아래쪽 찾기, popup 흐름, 승인이 필요한 결제 막힘, 도움 요청).

### §14.4 모델 응답을 세는 법

처음의 "모델 턴"은 CLI의 `num_turns`였고, 매번 도구 호출 수 더하기 1이었다. R1에서 assistant 메시지 수로 바꿨다.

### §14.4 기준 결과

기준 결과(QA 담당)의 처음 표는 03:22에 만들었고, 03:51에 저장한 transcript로 모델 응답 열을 다시 셌다(다시 돌리지 않음, `m3/qa-notes.md`).

### §14.4 시험 실행

측정 실행 전의 시험 실행이다. 실제 페이지 지적 J(Yes24의 `fill`)가 여기서 나왔다.

- **시험 실행**(QA 담당, `:realsite` 이미지, 새 프로필, Haiku 5.5 medium, 과제마다 n=1, 11:19–11:24). 과제와 검사가 도는지를 보이고 비율이 아니다. 7개 통과(Naver Map 넷, 환율, Kakao Map, Yes24. Yes24는 `fill`이 두 번 실패한 뒤 통과했고 이것이 실제 페이지 지적 J다), 2개 막힘(Gmarket의 Cloudflare 확인, Naver 쇼핑의 "쇼핑 서비스 접속이 일시적으로 제한되었습니다"), 4개는 돌리지 않았다(Naver 쇼핑의 부하, `naver-hangang-park`). 9번 모두 격리 검사를 통과했다.

### §15 2행의 경위

`navigator.webdriver`가 pipe에서 true인 것은 M0에서 찾았다. `Runtime.enable`은 M1에서 더했고, R1 결정 C4로 이번 빌드에 두고 `navigator.webdriver`와 함께 이 질문 아래 적었다. 둘 다 봇 자가 진단 페이지로 재기로 했으나 재지 않았다. 선택지 가운데 debugging port와 `AutomationControlled` flag는 M0이 본 것이고, `Runtime.enable`을 없애는 관찰자는 M1 뒤에 더했다. 처음 행은 "우리 driver가 보이는 신호는 QA에서 잰다"였다.

### §15 8행의 경위

Naver 쇼핑의 막힘과 영수증 CAPTCHA는 주 세션의 probe(요청 둘)에서, Gmarket은 QA probe와 시험 실행에서 보았다. 로그인한 프로필의 읽기 셋은 주 세션이 14:51에 했고, 측정 실행의 Naver 쇼핑 과제는 16:17~16:22에 돌았다. Gmarket 차이(실제 페이지 지적 M2)는 처음에 n=2 대 1로 적었고, 다시 돌림 뒤에는 3 대 1이다. 브라우저를 바꾸지 않기로 한 것은 주 세션이 16:30에 정했다.

### §16 고친 행

설계의 §16에 "고침"으로 남아 있던 세 행이다. 지금의 동작은 본문(§4.2, §8.2, §8.1)에 있다.

| 막 넣은 다른 사이트의 프레임은 서버가 답할 때까지 부모 프로세스에 빈 문서로 남아, `[still loading]` 없이 내용 없는 `iframe` 줄로 읽힌다 | 고침(M2) | control 구현자가 `[still loading]`을 붙였다(§4.2) |
| 이미 끝난 호출을 `POST /v1/cancel`로 취소하면 취소했다고 답한다(daemon 지적 12) | 고침(M2) | 모든 단계를 돈 호출은 `cancelled`에 들지 않는다(§8.2) |
| nb-daemon 시험 `a_body_that_is_slow_or_too_large_is_refused_with_an_error_body`가 가끔 실패한다. 읽지 않은 본문이 있는 연결을 닫으면 413 답이 reset으로 사라진다. 혼자 40번은 0번, nb-daemon 전체 15번 가운데 1번 실패했다(주 세션) | 고침(코드) | 거절하기 전에 본문을 256 KiB, 1초까지 읽어 버린다(§8.1, `serve.rs`). 고쳤다고 적은 노트는 없고 코드가 그렇다. 되풀이해 재지는 않았다 |

남은 빈틈 행의 상태는 "받아들인 한계(R2 control)"였다.

### §16 입력기 행

이 행은 처음에 "사람이 입력기로 조합해 라이브 뷰로 친 한국어가 낱자모로 닿았다"였고, 상태는 "고침(15:29, live fixer). 소유자가 Mac에서 확인(17:30)"이었다.

### §16 Ctrl+V

붙여넣기를 넣기 전에는 Windows와 Linux viewer의 Ctrl+V가 원격에 Ctrl+V를 보내 원격의 클립보드를 붙였다(live fixer가 바꿈).

### §16 창 크기 0x0

harness가 2026-12-04 17:57에 fixture에서 보았다. 마지막 gate 첫 실행의 e2e 실패가 이것이었다(시험 쪽을 고침).

### §16 실제 페이지 고침의 범위

원래 행: "읽는 쪽 고침은 기록한 페이지와 fixture로만 시험했다. closer는 Naver Map에서 B1, H, T1을, Kakao Map에서 T4를 보았다. T1의 Enter와 그 뒤 검색은 보내지 않았고 Kakao의 popup 탭은 더 읽지 않았다. 실제 사이트에서 본 봇 확인은 Gmarket의 Cloudflare 페이지 하나다. 측정 실행(`:m2`)에서 1(Naver Map 12번에 한 번도 없음), J(Yes24 3번 모두 검색), N, C/T2, I는 고쳐진 것으로 보였다. 다른 지적은 다시 나오지 않아 판단하지 않았다(`real-sites.md`)." 관찰 없는 `act`의 캡처 비용과 비밀 입력란 note는 17:09에 받아들였다.

### §16 낮은 실제 페이지 지적

Gmarket 행은 실제 페이지 지적 M2(주 세션 16:30, 17:19), 쇼핑 페이지 구조는 M3과 M4, 준비한 프로필의 탭은 M5, 이름 없는 버튼과 힌트와 깨진 글자는 F, R, K였다. 모두 17:19에 판정했다. R의 CSS module 클래스 이름은 `:m2`에서도 나왔고, K는 읽는 쪽 fixer가 보았다.

### §17 출처 목록

설계 문서의 §17에 있던 내부 노트 목록이다. 노트의 경로는 `docs/process/notes/` 아래 단계별 폴더다. "이번에 따른 곳"의 낮은 실제 페이지 지적 G, L, Q, T4는 코드에서 이미 고쳐 §16에 넣지 않았다.

- 설계 spec과 조사 메모: 이 저장소의 `docs/process/notes/` 아래 단계별 폴더(파일마다의 자리와 설명은 [과정 문서](../README.md)). `design-spec-A.md`, `design-spec-B.md`, `design-spec-C.md`, `research-cdp.md`, `research-platform.md`, `facts-stonetread.md`, `facts-server-web.md`, `facts-devops.md`.
- M0 결과와 그 뒤의 결정(2026-12-04): 같은 `docs/process/notes/`의 `m0-results.md`(잰 값과 방법, n, 찾은 것, brief와 달라진 것), `decisions-after-m0.md`(주 세션의 결정). 이 문서의 "M0" 값과 날짜 붙은 [결정]은 이 둘에서 왔다.
- M1과 R1(2026-12-04): `m1-driver.md`(driver 쪽의 결정, Chromium 156에서 잰 사실, 측정, 알려진 빈 곳), `m1-harness.md`(fixture, CLI, MCP, e2e 결과표), `r1-findings-{harness,read,act,daemon}.md`(검토 지적), `r1-decisions.md`(주 세션의 결정 C1~C4, D1~D12, R1~R8, A1~A12), `r1-response-{driver,daemon,harness,qa}.md`(지적마다 고친 방법과 시험). QA의 방법과 기준 결과는 저장소의 `docs/process/notes/m3/qa-notes.md`와 `qa/README.md`. 이 문서의 "M1"과 "R1" 값은 이것들에서 왔고, 어긋나면 코드를 따랐다.
- M2의 입력: `m2-notes.md`(RFB relay, 제어 상태, trace의 빌드 수준 결정), `m2-plan.md`(누가 무엇을 만드는지, 설정 이름).
- M2와 R2(2026-12-04): `m2-control.md`(제어, request_help, 이벤트, 승인, trace, 설정, 실제 페이지 고침, "R2 fixes"의 44항목), `m2-guard.md`와 `r2-fix-guard.md`(guard의 결정, 엄격 목록, 한계, 잰 값), `m2-live.md`와 `r2-fix-live.md`(relay, filter, token, viewer, 정책), `m2-harness.md`(CLI, MCP, e2e 결과, "Part 3"), `r2-findings-{control,live,guard,wiring}.md`(검토 지적), `r2-fix-plan.md`(고칠 사람과 guard 판정), `r2-closer.md`(D가 멈춘 뒤 마무리, Chromium 확인, 측정, 확인하지 못한 것), `coordinator-state.md`(주 세션의 판정과 기록. 소유자의 QA 방향, 13:06의 넘김, 14:34의 판정, 14:42 이후의 로그인과 Naver 쇼핑 읽기).
- 실제 페이지(2026-12-04): `real-sites.md`(QA 담당의 probe와 시험 실행에서 찾은 것, 측정 실행의 M1~M6), `real-sites-fixes-reading.md`(읽는 쪽 고침, 기록한 페이지, 실제로 읽은 횟수). QA 묶음과 규칙은 `qa/README.md`, 진행과 측정 결과는 `docs/process/notes/m3/qa-notes.md`(16:35의 측정 실행, 17:20의 다시 돌림). 기록 자체(`qa/results/`)는 git이 무시한다.
- M3 뒤와 M4(2026-12-04): `m4-harness.md`(`deploy/k8s/`, seccomp 프로필, `dev/k8s-check.sh`, `dev/live.sh`, README), `r2-fix-live.md`의 "15:09 addition"(입력기)과 "15:29 addition"(붙여넣기), `r2-closer.md`의 "M1 and the help call"과 "M6", `coordinator-state.md`의 15:19부터 17:31까지(seccomp 판정, podman의 seccomp 시험, `dev/live.sh` 시험, QA 판정, 소유자의 라이브 뷰 시험), 마지막 gate의 두 log(주 세션의 scratchpad `verify/final.log`와 `verify/final2.log`), `coordinator-state.md`의 17:57과 18:12.
- 노트와 코드가 어긋나면 코드를 따랐다. 이번에 따른 곳: `STRICT_ORIGINS`의 기본(§8.5), live token의 운반(§6.4), 다시 승인하기와 `approved_by`의 80자(§7.3), 413(§16), 낮은 실제 페이지 지적 가운데 코드에서 이미 고친 G, L, Q, T4(§16에 넣지 않았다).

## 2. 절마다 지운 출처 표시

설계 문서의 각 절에서 지운 단계 이름, 결정 번호, 지적 번호, 노트 파일 이름이다. 날짜가 붙은 [결정]이 어디서 왔는지 찾을 때 이 목록과 1절의 "표기"를 함께 본다. 검토 문서(agent-navigator의 `review.md`)의 결정 B1~B10은 바깥 출처라 설계 문서에 남겼다.

- 표기: M0, R1, M2, R2, `m0-results.md`, `decisions-after-m0.md`, `r1-decisions.md`, `r2-fix-plan.md`, `coordinator-state.md`, C1, D3, A12, `m2-control.md`, R2 C1, R2 W2, R2 B3, R2 guard 판정 2, R2 live 지적 3, M3
- 4.1 공통 규칙: D10, R6, M2
- 4.2 `snapshot`: M1, read 지적 8, `m2-control.md`, `real-sites-fixes-reading.md`, R2 B1, 실제 페이지 지적 N, R2 B3, 실제 페이지 지적 M1, R4, R1, C3, C2, M2, R7
- 4.3 `act`: A3, M2, R2, `m2-control.md`, 실제 페이지 지적 H, R2 B2, 실제 페이지 지적 T4, K, R2 C1, C2, R2 guard 판정 10, M3, `r2-closer.md`, M1, 실제 페이지 지적 M6, 실제 페이지 지적 M1, D1, A2
- 한 단계의 규칙: A6, A7, R2, R2 B4, R2 guard 판정 13, M2
- 기다리기: A3, C1, A12, A4, A10
- 한도: D3, D12
- 4.4 `find`: 실제 페이지 지적 D, L
- 4.5 `extract`: 실제 페이지 지적 C, 실제 페이지 지적 M1, R6, read 지적 4
- 4.6 `request_help`: M2, `m2-control.md`, R2, R2 C6
- 4.7 승인이 필요한 단계: M2, R2
- 4.8 같은 호출을 다시 받을 때: R2 C5, R2 W8, D9, D4, D1
- 4.9 오류 코드: M0, M2, R2, R1, D5, A9, A8, R2 G21, C2, R2 guard 판정 13, A1, R2 C4, D12
- 5.1 Chromium과의 연결: M0, C4, M1, M3, R5, R1, R2
- 5.2 이벤트로 유지하는 탭 모델: M1, `m1-driver.md`, A3, act 지적 2
- 5.3 스냅샷 파이프라인: M1, R1, R3, read 지적 10, read 지적 7, M3
- 5.4 ref: M1, R1, A6, A7
- 5.5 행동: R2 B4, M0, M1, 실제 페이지 지적 J, Y, A8, R2 W1, R1, read 지적 10, A1, A5, A9
- 5.6 행동이 navigation을 일으켰는지 알기: A2, A3, C1, A12, 실제 페이지 지적 H, R2 B2, R1, M1
- 6.1 상태 기계: M2, `m2-control.md`, R2, R2 C4, R2 C1, C2, R2 L9, R2 L4
- 6.2 라이브 뷰: X display 전체를 RFB로: M0, R1, D2, M2, R2
- 6.3 relay와 입력 filter: M2, R2, `m2-live.md`, `r2-fix-live.md`, R2 live 지적 8
- 6.4 token: M2, R2, R2 live 지적 3
- 6.5 내장 viewer: M2, R2, M4, `r2-fix-live.md`
- 7.1 범주: M2
- 7.2 best effort와 hard rule: M2, `m2-guard.md`, R2, `r2-fix-guard.md`, A5, `m1-driver.md`, R2 guard 판정 20
- 7.3 StoneTread 없는 흐름: M2, R2 guard 판정 18
- 7.4 StoneTread 흐름: R2 W8, R2 G8
- 7.5 묶기(binding): M2, R2 guard 판정 2, `m2-guard.md`, `r2-fix-guard.md`
- 7.6 사람이 보는 것: M2, R2
- 8.1 HTTP: D12, D7, R1, R2 wiring 지적 4
- 8.2 끝점: M0, `decisions-after-m0.md`, M1, D9, M2, D11
- 8.4 소켓, 포트, token: D6, R1, M0, D12
- 8.5 설정: M2, `m2-control.md`, M0, R1
- 8.6 URL 규칙: M0, R1, `decisions-after-m0.md`, C2, A11
- 8.7 CLI `nodeul-browser`: M1, M2
- 9.1 이미지: M0, C2, M4, R1, D1, D2
- 9.2 Chromium 플래그와 정책: M0, R2 live 지적 1
- 9.3 시작, 충돌, 정지: M0, M1, R5, D8, R1
- 10. Kubernetes 형태 (예시 manifest): M4, `m4-harness.md`
- 11. trace: R2 W2, M2, R2, `m2-control.md`, R2 W3, R2 W5, R2 W6
- 12. 성능과 효율: M1, R1, M3, M0, R2, M2
- 13.3 밖의 조각이 쓸 계약: M0, M4
- 14.1 구성: M2, `implementation-plan.md`, `m2-plan.md`
- 14.2 빌드: M0
- 14.3 테스트: M0, M2, `m2-harness.md`, M3, R2, R2 B4, M1, M4, `m4-harness.md`
- 14.4 모델 QA: `qa-notes.md`, 실제 페이지 지적 J, M2, 실제 페이지 지적 M2, 지적 M6, 지적 M1, R1
- 15. 열린 결정: M0, M1, R1 결정 C4, 실제 페이지 지적 M2, R2 live 지적 2
- 16. 확인하지 못한 것과 위험: M1, M3, 지적 J, `m1-harness.md`, R2 live 지적 2, R1, M0, R2, C4, 지적 M2, R2 W2, M2, daemon 지적 12, R2 G13, R2 G8, M2 결정 18, R2 live 지적 10, M4, `qa-notes.md`, R2 W6, R2 W8, `real-sites.md`, 실제 페이지 지적 M2, 지적 M3, M4, 지적 M5, 지적 F, R, K
- 17. 출처: `research-cdp.md`, `research-platform.md`, `facts-stonetread.md`, `facts-server-web.md`, `facts-devops.md`, M0, `m0-results.md`, `decisions-after-m0.md`, M1, R1, `m1-driver.md`, `m1-harness.md`, `r1-decisions.md`, C1, C4, D1, D12, R8, A1, A12, `qa-notes.md`, M2, `m2-notes.md`, `m2-plan.md`, R2, `m2-control.md`, `m2-guard.md`, `r2-fix-guard.md`, `m2-live.md`, `r2-fix-live.md`, `m2-harness.md`, `r2-fix-plan.md`, `r2-closer.md`, `coordinator-state.md`, `real-sites.md`, `real-sites-fixes-reading.md`, M3, M4, `m4-harness.md`
