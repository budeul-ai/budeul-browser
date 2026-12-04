# nodeul-browser 구현 계획

이 파일은 작업이 끊겨도 처음부터 다시 잡을 수 있게 쓴다. 상태가 바뀌면 단계표와 측정값 표를 바로 고친다.

## 목표

- 에이전트 인스턴스마다 하나씩 뜨는 브라우저 컨테이너, 그 안의 daemon `nodeul-browserd`, CLI `nodeul-browser`를 만든다.
- 모델은 다섯 도구(`snapshot`, `act`, `find`, `extract`, `request_help`)로 브라우저를 몰고, 사람은 라이브 뷰로 보고 제어를 넘겨받는다.
- StoneTread와 Agent Navigator 서버 없이 빌드하고 검증한다. 지금은 CLI와 MCP(stdio)로 쓴다.
- 계약은 [설계](../design.md)다. 도구의 이름, 인자, 한도, 오류 코드, daemon 끝점은 그 문서대로 만든다. 계약을 바꿔야 하면 design.md를 먼저 고친다.

## 작업 규칙

- 구현은 Opus 5.5 xhigh 서브에이전트가 한다. M1의 driver core와 M2의 control 쪽(제어 상태 기계, `request_help`, daemon 배선)은 Fable이 맡았다. 처음 계획은 라이브 뷰 RFB filter도 Fable에게 두었으나, `docs/process/notes/m2/m2-plan.md`가 그것을 Opus xhigh의 live 쪽으로 정했다.
- **2026-12-04 13:06부터 모든 서브에이전트가 Opus 5.5 xhigh다**(소유자, "넘기자"). Fable은 주 세션으로만 남는다. Opus fixer가 경주나 시간 같은 원인에서 막히면, 주 세션이 소유자에게 말한 뒤에만 Fable 서브에이전트를 다시 쓴다.
- 주 세션은 정하고, brief를 쓰고, 검증한다. 구현자에게 보내는 넘김 글은 보내기 전에 `docs/process/notes/coordinator-state.md`에 적는다.
- 문서는 Opus xhigh가 쓴다. 주 모델이 문서의 조각을 따로 쓰지 않는다. M1부터 `docs/`는 문서 작성자만 고친다.
- worktree를 쓰지 않는다. checkout에서 바로 작업한다. M1부터 여러 구현자가 같은 checkout에서 동시에 일하고, 각자 맡은 파일만 고친다(아래 M1 절, M2 절, `r2-fix-plan.md`의 주인 표).
- 구현자마다 자기 컨테이너 이름(`nodeul-browser-` 접두사), host 포트(127.0.0.1의 173xx), 이미지 tag, `CARGO_TARGET_DIR`를 쓴다. 기본은 `dev/run.sh` 17310, `dev/smoke.sh` 17311, `dev/e2e.sh` 17312이고, 다른 이름과 포트는 환경 변수로 준다(저장소 AGENTS.md). 남의 컨테이너는 누구 것인지 보기 전에 지우지 않는다.
- 검토(R1, R2)는 Opus xhigh가 읽기만 하며, 코드와 계약(design.md)을 받고 주 세션의 결론은 받지 않는다.
- 소유자가 말하기 전에는 커밋하거나 push하지 않는다. GitHub 저장소 `nodeul-ai/nodeul-browser`는 아직 없다(design.md §15 5번).
- 이 프로젝트가 만들지 않은 컨테이너, 이미지, 포트는 건드리지 않는다. 호스트의 9222 포트는 소유자의 Chrome이 쓴다.
- Mac에서 정적 Linux binary로 cross-compile한다. 로컬 컨테이너용은 `aarch64-unknown-linux-musl`, 운영용은 `x86_64-unknown-linux-musl`이다. toolchain에 딸린 linker(`rust-lld`)를 쓴다. 컨테이너 안에서 빌드하지 않는다. 2026-12-03에는 podman machine의 여유 디스크를 약 4.5 GB로 보았고, M0(2026-12-04)에서 본 여유는 18 GB였다. 규칙은 그대로다.
- C 의존성을 넣지 않는다. TLS도 넣지 않는다.
- 개발자 기계에서 부하 시험을 하지 않는다. 용량 수치는 통합 단계에 실제 amd64 노드에서 잰다.
- 모델 QA는 평소 Claude Code를 Haiku 5.5로 돌린다. OpenAI GPT-6 모델은 API 비용이 들어 마지막 검증 한 번에만 쓴다. QA는 실제 한국어 서비스 페이지(묶음 `kr`)로 판단한다(소유자, 2026-12-04 10:50 무렵, design.md §14.4).
- **실제 사이트의 규칙**(`qa/README.md`의 "Rules on real sites"). 에이전트는 로그인하지 않는다. 봇 확인, 차단 페이지, CAPTCHA는 풀지도, 다시 시도해 돌아가지도, 브라우저를 바꿔(flag, user agent, script) 피하지도 않는다. 적고 그 사이트에서 멈춘다. 구매, 결제, 주문, 보내기를 누르지 않는다. 나가는 IP 주소가 소유자의 것이므로 컨테이너는 한 번에 하나, 쇼핑 사이트마다 한 시간에 페이지 20번까지 읽는다.
- 자격 증명, API 키, token 값은 파일, 로그, 문서에 적지 않는다. Naver, Kakao, Instagram 로그인은 소유자가 라이브 뷰로 직접 한다.
- **volume `nodeul-browser-naver-profile`에는 소유자의 Naver 세션이 있다**(2026-12-04 14:43~14:50에 소유자가 로그인). 지우거나, 복사하거나, 그 위에서 무엇을 돌리기 전에 소유자에게 묻는다. 14:53의 허락은 아래 M3의 Naver 쇼핑 네 과제뿐이다. 그 프로필로 본 출력은 계정 정보를 담을 수 있으므로 인용하지 않는다.

## 재개하는 법

1. 이 파일을 읽는다. 단계표에서 상태를 보고 그 단계의 체크리스트를 본다. 이 파일을 고친 때(2026-12-04 18:15 무렵)의 상태:
   - M2, R2, M4가 끝났다. M3은 측정 실행(15:18~16:22, `:m2`)과 고친 이미지로 다시 돌림(17:12~17:17, `:m4`)이 끝났고, 끝 조건 가운데 재지 않은 것이 남았다(아래 M3 절).
   - QA에서 찾은 것 가운데 셋을 closer가 고쳤다. 측정 실행에서 찾은 봇 확인 note(실제 페이지 지적 M1)와 도움 요청 문구는 17:09, 다시 돌림에서 찾은 `act`의 `observe: "full"`(M6)은 17:23이다.
   - 라이브 뷰의 입력기 고침(15:29)과 붙여넣기(15:49)가 들어왔고, 소유자가 17:28~17:30에 Mac에서 써 보고 "잘 된다"고 했다.
   - 주 세션의 마지막 gate(`scratchpad/verify/final.sh`, 이미지 tag `final`)는 두 번 돌았다. 첫 실행(17:23~17:39)은 e2e main의 case 하나가 떨어졌다. harness가 원인(시험 쪽)을 고친 뒤 둘째 실행(17:57~18:11)은 모든 단계가 통과했다(아래 검증 명령 절). 그 뒤에 남은 것은 checkpoint `final.tgz`와 최종 보고다.
   - 이미지: `:m2`(35d5c60d5847, M2 gate, QA 측정 실행), `:m3`(a1ba50b0ae03, 16:29, 입력기와 붙여넣기), `:m4`(c89ec386160a, 17:11, closer의 M1과 도움 문구, QA 다시 돌림), `:final`(마지막 gate가 만든 것). 이 문서 작업 뒤에 주 세션이 `:dev`를 `:final`로 옮기고 `:m2`, `:m3`, `:m4` tag를 지운다. 컨테이너 `nodeul-browser-dev`(127.0.0.1:17310, 이 프로젝트의 새 프로필)는 소유자의 시험을 위해 `:m3` 이미지로 띄웠던 것이다.
   - 소유자에게 열린 것: ego-browser 비교(16:28에 제안, 답 없음, design.md §12), design.md §15의 8~10번, §16.
2. [설계](../design.md)를 읽는다. §4(도구 계약, 오류 코드는 §4.9), §5(driver), §6(제어권과 라이브 뷰), §7(승인), §8(daemon 인터페이스), §11(trace)이 구현의 기준이다. QA는 §14.4, 이 빌드의 열린 결정 기본값은 §15, 받아들인 한계와 확인하지 못한 것은 §16에 있다.
3. `docs/process/notes/`를 읽는다. 노트는 단계별 폴더(`research/`, `design/`, `m0/`, `m1/`, `review-1/`, `m2/`, `review-2/`, `m3/`, `m4/`)에 있고, 파일마다의 자리와 한 줄 설명은 [과정 문서](README.md)에 있다.
   - `coordinator-state.md`: 주 세션의 상태와, 구현자에게 보내기 전에 적어 두는 넘김 글과 판정. 여기 없는 메시지는 주 세션의 것이 아니다.
   - `decisions-after-m0.md`: M0 뒤 주 세션의 결정. design.md와 어긋나면 이 파일이 이긴다고 적혀 있다. 2026-12-04에 design.md를 이 파일에 맞췄다.
   - M2: `m2-plan.md`(나눔, 쪽 사이의 interface, 설정 이름. `m2-notes.md`와 어긋나면 이 파일이 새것), `m2-notes.md`(RFB relay, 제어 상태, trace의 빌드 수준 결정). 쪽마다의 노트는 `m2-live.md`, `m2-guard.md`, `m2-control.md`(끝점과 본문, "Real-site fixes", D가 멈출 때 적은 "R2 fixes"의 44개 표), `m2-harness.md`(Part 2, Part 3, e2e case 표, 돌리는 법)다.
   - R2: `r2-findings-{control,live,guard,wiring}.md`는 지적이다. `r2-fix-plan.md`는 주 세션의 판정과 주인이고, 지적의 "fix" 줄과 어긋나면 이 파일이 이긴다. `r2-fix-guard.md`, `r2-fix-live.md`는 두 fixer의 기록, `r2-closer.md`는 closer의 증명, 잰 값, gate, 14:34 판정 뒤의 변경이다. M2 gate 뒤에 `r2-fix-live.md`에는 입력기(15:29)와 붙여넣기(15:49)가, `r2-closer.md`에는 봇 확인 note와 도움 문구(17:09), M6(17:23)이 더해졌다.
   - 실제 페이지: `real-sites.md`(QA 담당이 probe와 시험 실행에서 찾은 것. 지적은 A, C, H, J, N, T1~T4 같은 글자로 부른다. 측정 실행에서 찾은 것은 "From the measured runs on `:m2`"의 M1~M6이다), `real-sites-fixes-reading.md`(reader fixer의 고침, 남이 따라야 할 출력 변경, 한계).
   - M4: `m4-harness.md`(만든 것, 정한 값, 검사, 돌리지 않은 것).
   - `r1-decisions.md`: R1 지적에 대한 주 세션의 결정(C1~C4, D1~D12, R1~R8, A1~A12). `r1-findings-{harness,read,act,daemon}.md`는 지적, `r1-response-{harness,qa,driver,daemon}.md`는 지적마다 고친 방법과 시험이다.
   - `m1-driver.md`, `m1-harness.md`: M1의 두 구현자가 단계별 진행, 정한 것, 상대가 알아야 할 것, 잰 값을 적은 노트다. `m1-driver.md`의 "For M2"가 M2의 이음매(`nb_driver::Policy`)를 말한다.
   - `m0-results.md`: M0의 잰 값과 방법, n, 찾은 것, brief와 달라진 것.
   - 설계 spec(`design-spec-A.md`, `-B.md`, `-C.md`)과 조사 메모.
   - QA는 `qa/README.md`(과제 묶음, 실제 사이트의 규칙, 준비한 프로필, 판정)와 `docs/process/notes/m3/qa-notes.md`(진행, 시험 실행, 측정 실행, 다시 돌림)에 있다. 측정 실행의 기록은 `qa/results/2026-12-04-m2/`, 다시 돌림은 `qa/results/2026-12-04-m4/`이고 git이 통째로 무시한다. Naver 쇼핑 실행의 transcript는 계정 이름을 담을 수 있으므로 인용하지 않는다.
4. 단계가 끝날 때의 tree는 `.dev-notes/checkpoints/`에 묶여 있다. `m0.tgz`(M0 끝), `m1-before-review.tgz`(M1 끝, R1 전), `m1.tgz`(R1 뒤 주 세션의 gate를 통과한 tree와 빈 M2 crate 둘), `m2.tgz`(주 세션의 M2 gate를 통과한 tree, 15:08). 마지막 checkpoint는 `final.tgz`이고 둘째 gate 뒤, 이 문서 작업 뒤에 주 세션이 묶는다(`m4.tgz`는 만들지 않는다). 이 파일을 고친 때에는 아직 없다. 비교하거나 되돌아볼 때 checkout 밖에 푼다. 모두 개발 token 파일 `.dev-tokens.env`를 담지 않는다(`m0.tgz`에서는 뺐다). 그래도 밖으로 보내지 않는다.
5. 저장소에서 `git status`로 커밋하지 않은 변경을 본다.
6. 저장소의 AGENTS.md(검사 목록)와 각 `dev/*.sh`의 머리 주석(정확한 쓰임)에서 빌드, 실행, 시험 명령을 확인하고, 아래 검증 명령을 돌려 지금 상태를 확인한다. 여러 구현자가 같은 checkout에서 일하는 동안에는 남의 crate가 고치는 중이라 컴파일되지 않을 수 있다. 자기 package만 빌드하고(`-p <crate>`), 각자 자기 target 디렉터리(`CARGO_TARGET_DIR=target/<쪽>`)를 쓴다.

## 단계표

| 단계 | 만드는 것 | 끝 조건 | 검증 방법 | 상태 |
|---|---|---|---|---|
| M0 뼈대 | workspace와 lint, `nb-api` 타입과 도구 스키마, 가짜 전송이 있는 `nb-cdp` pipe 전송, 이미지, Xvnc·openbox·Chromium을 pipe로 띄우는 daemon(`/healthz`, `/v1/info`), 깨끗한 정지, 빌드·실행 스크립트, smoke test | 컨테이너가 뜨고, `/v1/info`가 Chromium 버전을 보이고, 유휴 메모리와 시작 시간을 아래 측정값 표에 적었다 | unit test, `dev/smoke.sh` | 끝남(2026-12-04) |
| M1 driver | 탭 모델, 스냅샷(세 모드, 캐시), ref, 행동, navigation barrier와 settle, `find`, `extract`, scope와 call journal이 있는 도구 끝점, 취소, CLI, MCP over stdio, fixture 사이트, 끝에서 끝 시험 | unit test와 끝에서 끝 시험이 모두 통과하고, 스냅샷 지연을 쟀다 | `cargo test --workspace`, `dev/e2e.sh` | 끝남(2026-12-04 05:10). 스냅샷 지연은 fixture에서만 쟀다 |
| R1 검토 | 독립 검토자가 코드를 처음 보는 눈으로 읽는다: 버그, 죽은 코드, 불필요한 복잡함, hot path의 헛일 | 지적을 고쳤고 시험이 그대로 통과한다 | 검토 기록, 전체 검증 명령 | 끝남(2026-12-04, gate 08:05~08:13). 받아들인 한계와 M2로 넘긴 것은 아래 R1 절 |
| M2 사람 | 제어 상태 기계, 도움 요청, guard, preflight, binding이 있는 승인 token, trace, 입력 filter가 있는 라이브 뷰 relay, 내장 viewer, 이벤트 stream | 각 항목에 끝에서 끝 시험이 있다. 사람이 viewer로 보고, 제어를 가져가고, 돌려줄 수 있다 | `dev/e2e.sh`, viewer를 손으로 확인 | 끝남(2026-12-04, 만들고 고친 것 08:15~14:51, gate 14:51~15:07, checkpoint `m2.tgz`). e2e 163/163. 소유자가 viewer로 제어를 가져가고 돌려주었다(14:43~14:50). 소유자 확인의 일부가 남았다(아래 M2 절). 라이브 뷰의 한국어 조합은 고쳤고(15:29) 소유자가 Mac에서 확인했다(17:30) |
| R2 검토 | R1과 같고, 보안 규칙(scope, 입력 filter, 비밀 입력란)을 한 번 더 본다 | 지적을 고쳤고 시험이 그대로 통과한다 | 검토 기록, 전체 검증 명령 | 끝남(2026-12-04, 지적 10:57~11:23, 고침 11:26~14:51, gate 15:07). 받아들인 한계는 design.md §16 |
| M3 QA와 수치 | Haiku 5.5가 MCP로 실제 한국어 페이지의 과제(`kr`)를 돈다. 비교로 `global`, 회귀로 `fixture`를 돌고, 기준은 같은 과제의 agent-browser다. 지연, 호출당 overhead, 메모리를 잰다. 한국어 입력과 글리프를 확인한다(WebGL은 M0에서 확인했다). 크레딧이 있으면 GPT-6 마지막 실행 한 번 | 측정값 표가 찼고, design.md의 목표치를 잰 값으로 바꿨다. 발견한 문제를 고쳤다 | QA 기록, 측정값 표 | 측정 실행 끝남(15:18~16:22, `:m2`, 81번). 찾은 것 둘(M1, 도움 요청)을 고쳐 다시 돌렸고(17:12~17:17, `:m4`, 12번), 거기서 찾은 M6도 고쳤다(17:23). 지연, 호출당 overhead, 메모리, 글리프, 봇 자가 진단, GPT-6은 하지 않았다. 재지 않은 [목표]는 [목표]로 남는다(아래 M3 절) |
| M4 마무리 | 예시 manifest를 클러스터 없이 검증, README, 남은 것 정리 | manifest 검증이 통과하고 README가 지금 동작과 맞는다 | 오프라인 manifest 검증, 문서 읽기 | 끝남(harness 15:27, 오프라인). arm64 seccomp 프로필은 podman에서 한 번 돌렸다(16:32). 클러스터에서는 돌리지 않았다(아래 M4 절) |

### M0 뼈대

끝남(2026-12-04). 결과는 `docs/process/notes/m0/m0-results.md`에 있고, 잰 값은 아래 측정값 표에, 정하거나 확인한 것은 design.md(§5.1, §6.2, §8, §9, §15, §16)에 옮겼다. 기록이 보이는 것만 체크했다.

누가 무엇을 확인했나: `dev/smoke.sh`(빌드, 이미지, 검사)는 M0 구현자가 돌렸고 주 세션은 다시 돌리지 않았다. 주 세션은 M0 뒤에 `cargo test --workspace`를 다시 돌려 58개 통과를 보았다(nb-api 29, nb-cdp 17, nb-daemon 12, `coordinator-state.md`).

- [x] workspace, toolchain 1.100.1, edition 2024, fmt·clippy 설정. 파일이 있다(`rust-toolchain.toml`의 1.100.1, `Cargo.toml`의 edition 2024). M0의 기록에는 검증이 없고, M1의 주 세션 gate(05:20)에서 fmt, taplo, clippy `-D warnings`가 통과했다
- [x] `nb-api`: 요청, 응답, 오류 타입. 다섯 도구의 스키마와 설명. 오류 코드(design.md §4.9). M0은 `invalid_argument`, `unauthorized`, `forbidden`을 더했다. 주 세션이 다시 돌린 unit test 29개
- [x] `nb-cdp`: fd 3/4 pipe 전송, NUL 구분, 읽는 task와 쓰는 task, id와 sessionId로 나누기, 모르는 field 무시, 가짜 전송, unit test. pipe 전송은 smoke에서 동작했다(`Browser.getVersion`, `Target.setAutoAttach`, `Browser.close`, `/v1/dev/cdp`). 주 세션이 다시 돌린 unit test 17개
- [x] 이미지: Debian 13 slim, chromium, chromium-l10n, tigervnc-standalone-server, openbox, 글꼴, locale, tzdata, init, 관리 정책 파일, 비root 사용자. `dbus-x11`을 더했고, python3가 openbox를 따라 들어왔다(design.md §9.1). locale 생성의 효과는 아래 확인 항목에 남는다
- [x] daemon supervisor: `Singleton*` 지우기, Xvnc(Unix socket만), openbox, Chromium(pipe), `Browser.getVersion`, `Target.setAutoAttach`. 기다리는 target의 재개도 넣었다(design.md §5.1)
- [x] Chromium 재시작, SIGTERM에 `Browser.close`와 최대 10초 대기. 10초 상한까지 가는 경우는 실행으로 보지 않았다. R1에서 정지 예산을 약 9초(브라우저 7, display 1, 연결 1)로 다시 정했다(design.md §9.3)
- [x] `/healthz`, `/v1/info`. M0의 `/healthz`는 브라우저 상태와 상관없이 200을 답했다. M0 뒤에 이것을 liveness로 정하고 readiness `/readyz`를 더했다(design.md §8.2, 아래 결정 기록)
- [ ] `dev/` 빌드, 이미지, 실행, smoke 스크립트. 저장소 AGENTS.md에 쓰임. 빌드(두 target), 이미지, smoke는 m0-results에 있고 M1과 R1의 gate에서도 돌았다. `dev/run.sh`는 돌린 기록이 여전히 없다. R1 harness 검토가 읽었고(지적 23 등) harness 구현자가 고쳤다
- [x] 확인: Debian trixie tigervnc 1.15.0이 `-rfbunixpath`, `-rfbport -1`을 받는지. 받는다(design.md §6.2)
- [x] 확인: launcher script(`/usr/bin/chromium`)를 지나 fd 3, 4가 살아남는지. 직접 띄울지 정한다(design.md §9.2). script가 `exec`로 끝나는 것을 읽어서 확인했고, 실제 binary를 직접 띄우기로 정했다
- [ ] 확인: 한국어 글꼴 글리프, `ko_KR.UTF-8` locale 생성 필요 여부. `fc-list :lang=ko`의 23개 family와 한국어 UI까지 보았다. 글리프 모양과 locale 필요 여부는 보지 않았다(design.md §16). M3의 스크린샷으로 보려 했으나 하지 않았다
- [x] 측정: 시작부터 준비까지, 유휴 메모리(이미지 전체와 daemon RSS)

M0 중에 brief 밖에서 더한 것: `POST /v1/dev/cdp`(개발용, 기본 꺼짐), `RestoreOnStartup: 1`과 재시작을 넘는 쿠키·탭 시험(주 세션이 더함), daemon이 넘기는 `--disable-dev-shm-usage`, socket 권한(`agent.sock` 0666, `control.sock` 0600). 모두 design.md에 반영했다.

### M1 driver

끝남(2026-12-04 05:10). driver 쪽과 harness 쪽 두 구현자가 같은 checkout에서 동시에 일했다. 규칙 전체는 `docs/process/notes/design/decisions-after-m0.md`의 "M1 working rules"에 있다. 결과와 결정은 `docs/process/notes/m1/m1-driver.md`, `docs/process/notes/m1/m1-harness.md`에 있고, design.md(§4, §5, §8, §9, §12, §14, §16)에 옮겼다. 아래 체크는 R1 뒤의 상태까지 적는다.

- 나눔:
  - driver 쪽: `nb-driver`, daemon의 도구 끝점, call journal, 취소. 고치는 파일은 `crates/nb-driver/`, `crates/nb-daemon/`, `crates/nb-api/`, `crates/nb-cdp/`. 노트는 `docs/process/notes/m1/m1-driver.md`.
  - harness 쪽: `nb-fixture`, `nb-e2e`, CLI, MCP over stdio. 고치는 파일은 `crates/nb-fixture/`, `crates/nb-e2e/`, `crates/nb-cli/`, `dev/`, `image/`, `fixtures/`, `AGENTS.md`. 노트는 `docs/process/notes/m1/m1-harness.md`.
  - QA 준비: `qa/`(과제, runner, MCP handshake, agent-browser 기준 실행). 노트는 `docs/process/notes/m3/qa-notes.md`.
  - `docs/`는 문서 작성자만 고친다. 자기 것이 아닌 파일은 고치지 않는다. 상대 쪽에 필요한 것은 자기 노트에 적고 그동안은 돌아간다.
- 노트에는 단계별 진행, 정한 것, 상대가 알아야 할 것(API 변경, fixture 서버 띄우는 법), 방법과 n이 있는 잰 값을 적는다. 상대 쪽의 것이 뜻밖이면 상대 노트를 읽는다.
- 루트 `Cargo.toml`에는 한 줄짜리 의존성 추가만 한다. 파일을 다시 쓰지 않는다. `Cargo.lock`은 함께 쓴다. `--locked`가 실패하면 같은 명령을 한 번 `--locked` 없이 돌리고 계속한다.
- 개발 중에는 자기 package만 빌드하고 시험한다(`-p <crate>`). 상대 crate가 컴파일되지 않으면 고치지 말고 잠시 뒤 다시 한다.
- 컨테이너: driver 쪽 `nodeul-browser-dev`(host 포트 17310, volume `nodeul-browser-dev-data`), harness 쪽 `nodeul-browser-e2e`(17312, `nodeul-browser-e2e-data`), `dev/smoke.sh`는 `nodeul-browser-smoke`(17311). R1의 daemon fixer는 `nodeul-browser-dev2`(17313)를 썼고 끝에 지웠다.
- fixture origin은 컨테이너 안의 ORIGIN_A `http://127.0.0.1:18080`, ORIGIN_B `http://localhost:18081`(`[::1]`에도 묶는다)이다. host에 내지 않는다.
- 제품 이미지와 `dev/image.sh`가 기본으로 만드는 이미지에는 fixture binary와 페이지를 넣지 않는다. e2e harness가 자기 컨테이너에 mount하거나 그 위에 자기 이미지 tag를 만든다.
- `fixtures/README.md`가 열어 둔 질문의 답은 design.md에 있다(어느 절인지는 §14.3).

- [x] 이벤트로 유지하는 탭 모델: 프레임 트리와 loaderId, OOPIF session, 진행 중 요청, 대화상자, file chooser, 다운로드, opener. 탭 예산 8(설정 1~64). M0의 target 재개 task를 넘겨받았다
- [x] 스냅샷: 프레임별 접근성 트리, `DOMSnapshot.captureSnapshot` rect 결합, `viewport`·`full`·`interactive`, `[below]`·`[above]`·`[cut]`, 안쪽 scroll container의 가린 수, 이어 읽기, 비밀 입력란은 비었는지 찼는지만, 이름 없는 컨트롤 힌트. 기록한 Chromium 응답과 기대 텍스트가 `crates/nb-driver/testdata/pages/`에 있다
- [x] 캐시와 변경 도장(문서 id, isolated world의 DOM 변경 카운터, 스크롤). 거기에 layout fingerprint를 더했다(design.md §5.3). 이 때문에 모든 session에 `Runtime.enable`을 켠다(§5.1, §15 2번)
- [x] ref 표: 커지기만 하는 번호, daemon 재시작에도 겹치지 않게(계수를 미리 덩어리로 잡는다), 다시 묶기는 `act` 단계에서만, 호환 role 세 묶음(design.md §5.4). R1에서 첫 단계도 다시 묶고(A7), 살아 있는 role과 이름을 비교하고(A6), 50,000개 상한에서 가장 오래 보이지 않은 것을 버린다(결정 R1)
- [x] 행동: click 순서(스크롤, 첫 quad와 안쪽 점 넷, hit test, 입력, 대화상자 경주), fill, type, press, select, check, hover, scroll, back, forward, reload, wait, tab, dialog. `obscured`의 덮은 것 이름, `disabled`와 `not_editable`, `beforeunload`(design.md §4.3, §5.5)
- [x] 비밀 입력란 거절(`secret_field`): design.md §5.5의 목록, 글자 키 `press`도. R1에서 입력 단위마다의 확인과 isolated world의 입력 취소를 더했다(A1)
- [x] `press Enter`의 guard 분류를 끼울 자리. `nb_driver::Policy`의 `admit`과 `before_step`이고, R1에서 단계마다 살아 있는 페이지의 사실을 준다(A5, `m1-driver.md`의 "For M2"). 범주는 M2(design.md §7.2)
- [x] navigation barrier와 settle(500 ms, 300 ms/3초), `until`, 기다리는 동안 열린 대화상자. R1에서 묶음의 가운데 단계는 짧게 기다리게 했다(A12, design.md §5.6)
- [x] `find`, `extract`
- [x] 도구 끝점: `{ok, text, data, error}`, `text`는 daemon만 만든다. agent·control scope, Unix socket 둘과 TCP 7310, bearer token은 M0에 있다
- [x] call journal(24시간, 시작 기록, 같은 id 기다리기, 다른 인자면 `call_conflict`). `act`만 적는다. 인자 대신 fingerprint를 적는다(D1, design.md §4.8)
- [x] 취소: `POST /v1/cancel`과 끊긴 연결, 단계 사이에서 멈춘다(design.md §5.5, §8.2). 2026-12-04에 M2에서 옮겼다
- [x] URL 규칙(`blocked_url`). `NODEUL_BROWSER_ALLOW_PRIVATE`는 R1에서 `NODEUL_BROWSER_ALLOW_LOOPBACK`으로 바뀌었고, commit 뒤에도 판단한다(C2, design.md §8.5, §8.6). 설정은 환경 변수다. 정책 파일은 만들지 않았고, M2 계획이 이번 빌드에 두지 않기로 했다(`m2-plan.md`)
- [x] CLI, `nodeul-browser mcp`(stdio). 둘 다 daemon의 `text`를 그대로 낸다
- [x] fixture 서버 `nb-fixture`(두 origin, design.md §14.3). 페이지와 그 계약은 `fixtures/`에 있다. R1의 페이지는 `fixtures/r1/`에 있다
- [x] 끝에서 끝 시험(`nb-e2e`, `dev/e2e.sh`)
- [x] 확인: `fixtures/text-input.html`에 한글을 넣어 `Input.insertText`가 내는 이벤트를 기록. 조합 이벤트가 없어(n=1) 조합하는 글은 늘 `Input.imeSetComposition` 길로 간다(design.md §5.5)
- [ ] 확인: `frameStartedNavigating`과 `frameNavigated`의 loaderId는 기록이 없다. 타이머 navigation은 e2e `navigation::navigations_that_start_late_are_caught_by_until`가 본다
- [x] 확인: 닫힌 shadow root는 접근성 트리에 든다(n=1, design.md §16)
- [x] 확인: `aria-modal` 대화상자 밖의 내용은 Chromium 156의 접근성 트리에서 빠지지 않는다(n=1, design.md §4.2)
- [ ] 측정: 스냅샷 지연은 fixture(보통, 요소 12,000개, 다른 사이트 프레임)에서 쟀다(아래 측정값). probe의 다섯 사이트와 결과의 바이트 크기는 재지 않았다. M3으로 넘긴다

M1의 검증(누가, 무엇을):

- driver 구현자(05:10): unit test 150개(nb-api 34, nb-cdp 21, nb-driver 62, nb-daemon 33). fmt, taplo, 자기 네 package의 clippy `-D warnings`, `cargo deny check` 통과. 실제 Chromium에서 harness의 e2e를 자기 script로 돌려 73개 가운데 71개 통과. 실패 둘은 fixture의 경주(`selects::hover_opens_a_menu_whose_links_then_appear`)와 자기 컨테이너의 token 설정이었다.
- harness 구현자: unit test 57개(nb-cli 34, nb-fixture 22, nb-e2e 1). driver의 M1 tree(이미지 `43e1589c8733`)에서 `dev/e2e.sh` 전체를 네 번 돌려 모든 case가 네 번 다 통과했다(1~3번은 72+2개, 4번은 73+2개). 가끔만 통과하는 case는 없었다(case마다 n=4).
- 주 세션: 03:05에 nb-cli 30개, nb-fixture 22개를 다시 돌려 통과를 보았다. 05:20의 gate에서 fmt, taplo, clippy `-D warnings`, `cargo deny check`, shellcheck, 두 musl 빌드가 통과했고, `cargo test --workspace` 207개 통과(nb-api 34, nb-cdp 21, nb-cli 16+3+15, nb-daemon 33, nb-driver 62, nb-e2e 1, nb-fixture 22), `dev/smoke.sh` 통과. `dev/e2e.sh`는 42개 통과 뒤 연쇄로 실패했다. `popups::a_ninth_tab_is_refused`가 남긴 탭 여덟 개 때문에 harness의 `Session::reset`이 새 탭을 먼저 열다 `tab_limit`에 걸렸다. harness 쪽 버그였고 고친 뒤가 위의 네 번이다. hover fixture의 경주도 harness 쪽이 고쳤다.

### R1 검토

끝남(2026-12-04). 검토자 넷(Opus xhigh, 읽기만)이 코드와 계약을 받고, 주 세션의 결론은 받지 않았다. 지적은 `docs/process/notes/review-1/r1-findings-*.md`, 주 세션의 결정은 `docs/process/notes/review-1/r1-decisions.md`, 고친 기록은 `docs/process/notes/review-1/r1-response-*.md`에 있다.

| 검토 | 범위 | 지적 | 고친 쪽 | 결과 |
|---|---|---|---|---|
| harness | `nb-cli`, `nb-fixture`, `nb-e2e`, `dev/`, `image/`, `qa/` | 24(버그 3, 위험 14, 헛일 3, 정리 4) | harness 구현자, QA 담당 | 모두 답했다. 19, 16(a), 10은 제안과 달리 고쳤고 이유를 적었다. 주 세션이 받아들였다 |
| read 절반 | `nb-cdp`와 `nb-driver`의 읽는 쪽(탭 모델, 캡처, 트리, layout, renderer, ref, 스냅샷, `find`, `extract`, 페이지 스크립트) | 16(버그 4, 위험 10) | driver fixer(driver 구현자를 다시 부름) | 15 고침. 6(`apply_frame_tree`가 트리의 말로 프레임을 다 읽었다고 표시)은 Chromium에서 틀린 결과로 재현되지 않았다. 고치지 않고 주석과 시험을 더했다 |
| act 절반 | `nb-driver`의 행동 쪽(`act`, 단계, 요소, settle, 기다리기, 키, 주소 규칙, policy) | 22(버그 9, 위험 8) | driver fixer | 21 고침. 11(첫 단계의 다시 묶기)은 결정 A7로 노트를 바꿔 정리했다 |
| daemon과 api | `nb-daemon`, `nb-api` | 15(버그 4, 위험 9, 정리 2) | daemon fixer(새로), driver fixer | 12(끝난 호출의 취소)를 빼고 고쳤다. 12는 M2 control 쪽으로 넘겼다 |

- 주 세션의 변경(C1~C4): 묶음 가운데 단계의 기다림(C1, 검토자의 반대 뒤 A12로 고침), commit 뒤의 주소 판단(C2), 읽지 않은 프레임 줄의 `[still loading]`(C3), `Runtime.enable`을 두고 열린 결정 아래 적기(C4).
- driver fixer는 C3를 확인하다 버그 하나를 더 찾아 고쳤다. 떠나는 프레임을 거쳐 둔 캡처를 확인하던 것이다(design.md §5.3).
- R1의 [결정]과 숫자는 design.md에 옮겼다. 지적마다의 줄은 response 파일에 있다.

R1의 검증(누가, 무엇을):

- driver fixer: unit test 228개(nb-api 41, nb-cdp 25, nb-driver 104, nb-daemon 58, daemon fixer의 것 포함). fmt, taplo, 네 package의 clippy, `cargo deny check`, `dev/build.sh --fixture` 통과. 마지막 빌드로 e2e 73개 가운데 72개 통과(실패 하나는 자기 컨테이너의 token 설정), `tests/restart.rs` 2/2. `fixtures/r1/`의 검사는 그 앞 빌드에서 했다.
- daemon fixer: tree에서 다시 만든 이미지로 `dev/smoke.sh` 통과(daemon RSS 2.7 MB, 정지 178~196 ms, 쿠키가 정지와 kill을 넘음, Chromium kill 뒤 재시작 782 ms). 같은 이미지에서 자식 환경, 65534의 X 접근, 오류 본문, 정지 시간을 확인했다(design.md §8.4, §9.1, §9.3).
- 주 세션의 gate(08:05~08:13, `coordinator-state.md`): fmt, taplo, clippy, `cargo deny check`, shellcheck, 두 빌드 통과. 다시 만든 이미지로 `dev/e2e.sh` 73+2개 통과. `cargo test --workspace`는 nb-daemon에서 57개 통과, 1개 실패로 멈췄다. 둘째 target 디렉터리에서 돌린 전체 unit test는 285개 통과(nb-api 41, nb-cdp 25, nb-cli 16+3+15, nb-daemon 58, nb-driver 104, nb-e2e 1, nb-fixture 22). 실패한 `http::serve::tests::a_body_that_is_slow_or_too_large_is_refused_with_an_error_body`는 혼자 40번에 0번, nb-daemon 전체 15번에 1번 실패했다. 시간에 따라 갈린다. `dev/smoke.sh` 통과, 남은 컨테이너 없음. 그 tree를 `.dev-notes/checkpoints/m1.tgz`로 묶었다.

받아들인 한계(design.md §16): 주소 판단의 한계(이름을 풀지 않는다 등), 비밀 입력란 감시의 한계, 늦게 붙는 shadow root, 늘기만 하는 ref 번호, journal의 운영 확인.

M2 control 쪽으로 넘긴 것(`coordinator-state.md` 08:00, 08:05): 끝난 호출의 취소가 취소했다고 답하는 것(daemon 지적 12. `Cancel`에 "취소하기에 늦음" 신호가 필요하다), 막 넣은 다른 사이트 프레임에 `[still loading]`이 없는 것, 위의 413 시험 경주, `Cdp::closed()`와 정지 중 취소의 이유 문구("service is stopping"). M2 전 `request_help` 404가 `invalid_argument`를 쓰는 어긋남(design.md §16)은 M2가 `request_help`를 내면 없어진다. M2에서 모두 정리됐다(control 구현자, `m2-control.md`). 모든 단계를 돈 호출은 취소해도 `cancelled`가 아니다(단계 끝 둘레의 취소 40번에서 모든 단계가 ok인 `cancelled`는 0번). 새 다른 사이트 프레임에 `[still loading]`이 붙는다. 정지 중의 취소는 "the browser service is stopping"이다. `Cdp::closed()`는 필요 없다고 R1 driver fixer가 적었다. 413은 거절하기 전에 본문을 읽어 버린다(코드에 있고, 고쳤다고 적은 노트는 없다, design.md §8.1). `request_help`가 생겨 404 어긋남도 없어졌다.

### M2 사람

끝남(2026-12-04). 만들었고(08:15~10:56), 같은 tree에서 실제 페이지의 지적과 R2의 지적을 고쳤고(10:57~14:51, 아래 두 절), 주 세션의 gate가 통과했다(15:07). 계약은 design.md §4.6, §4.7, §4.9, §6, §7, §8, §11이고, 만든 모습은 거기에 옮겼다.

- 나눔(`m2-plan.md`): live(새 crate `nb-live`, Opus xhigh), guard(새 crate `nb-guard`, Opus xhigh), control(`nb-daemon`, `nb-driver`, `nb-cdp`, `nb-api`, Fable), harness(R1 fixture를 합친 뒤 M2의 CLI, MCP, e2e, Opus xhigh). 입력은 `m2-plan.md`, `m2-notes.md`, `m1-driver.md`의 "For M2", 위 R1 절의 "M2 control 쪽으로 넘긴 것"이다.
- 만든 쪽의 확인. live 구현자: `nb-live` 시험 29+7개, noVNC 1.7.0을 고치지 않고 넣고 무결성을 확인했다. guard 구현자: `nb-guard` 시험 62개, 자기 표 230행에서 precision 104/105, recall 104/107. control 구현자: fmt, taplo, clippy, deny, `cargo test --workspace` 429개, 두 musl 빌드. e2e는 돌리지 않았다. harness(Part 2, 10:31의 tree 사본): e2e 132/132(main 122, restart 4, settings 6), smoke 통과, `cargo test --workspace` 446개. 주 세션은 `nb-live`(29+7)와 `nb-guard`(62)를 다시 돌려 통과를 보았다.

체크(누가 무엇으로 확인했나. e2e 수는 R2를 마친 tree의 것):

- [x] 제어 상태 기계(AGENT, HELP_REQUESTED, HUMAN, PAUSED)와 거절 코드, ref 무효화, 사람 제어 구간의 `[control]` 줄. 상태는 메모리에만 있다(design.md §6.1). unit test와 e2e main, restart. R2 control의 major 셋은 D가 시험과 Chromium으로 고쳤다(아래 R2 절). 소유자가 viewer의 "Take control"과 "Hand back"을 썼고(14:43:29~14:50:36), 돌려준 뒤 첫 결과가 `[control]` 줄로 시작했다(주 세션)
- [x] `request_help`, 한도, 이벤트. e2e settings 단계(도움 한도 15초)에서 `nobody_came`. CLI와 MCP는 `request_help`에 client 한도를 두지 않는다(design.md §8.7, §8.8, §13.1 8번). 실제 MCP client의 한도는 재지 않았다(design.md §16)
- [x] guard 분류(form control 안의 `press Enter` 포함), 엄격 origin 목록(34개), 범주별 `ask`·`allow`·`deny`(`deny`는 `denied_by_policy`). R2 뒤 자기 표 312행에서 precision 158/159, recall 158/162(guard fixer). 실제 결제 페이지에서는 재지 않았다
- [x] `/v1/preflight`, `/v1/approvals`(R2에서 더한 GET 목록 포함), 보낸 값까지 묶는 binding과 `page_changed`. 목록과 다시 승인은 closer가 Chromium에서 보았다. preflight의 한계는 design.md §7.4
- [x] trace(JSON 줄, 앞뒤 JPEG, 1 GB 또는 7일, 사람 제어 중 기록 없음). R2에서 돌려준 뒤 새 문서 전과 엄격 origin의 그림을 빼고 기록 크기에 한도를 두었다(design.md §11). W2, W3, W5는 closer가 Chromium에서, W6은 unit test로만 보았다
- [x] `/v1/live-tokens`(POST, R2에서 DELETE), `/v1/live` relay와 입력 filter. R2에서 token을 `Sec-WebSocket-Protocol`로 옮기고, token마다의 연결 상한, 만료와 취소, 한 방향 클립보드, 한국어 붙여넣기를 더했다(design.md §6.3, §6.4). live 구현자와 live fixer의 시험과 컨테이너 확인, e2e의 RFB 3.8 client
- [x] 내장 viewer(vendored noVNC 1.7.0). 주 세션이 browser pane에서 viewer token으로 열었다(14:42: 연결됨, console 오류 없음, 주소의 `#token=`이 곧 사라짐). 소유자가 controller token으로 열어 제어를 가져가고 돌려주었다
- [x] `/v1/events`, `/v1/state`, `/v1/control/*`, `/v1/screenshot`, `/v1/trace/{call_id}`, `/v1/live/state`. `/v1/cancel`은 M1으로 옮겼다
- [x] 끝에서 끝 시험: 항목마다. `dev/e2e.sh` 163개(main 153, restart 4, settings 6). unit test로만 본 것: W6, W8의 정지 절반. G13의 남은 왕복 하나는 그 구간을 만드는 페이지가 없어 확인하지 않았다(closer)
- [x] 라이브 뷰로 사람이 입력기로 조합한 한국어가 낱자모로 닿던 것(소유자의 로그인 중 Google 주소의 낱자모 아홉, design.md §6.5). 15:09에 live fixer(Opus)에게 보냈고 15:29에 고쳤다. 내장 viewer가 숨은 입력란으로 키를 받고, 입력기가 조합하는 동안의 키는 보내지 않고, 확정된 글자를 Unicode keysym으로 150 ms에 새 글자 16개까지 보낸다. Node 시험 9개(주 세션이 다시 돌려 9/9), 컨테이너에서 CDP의 조합 이벤트로 확인(live fixer). 15:49에 붙여넣기(Cmd+V, 그 밖은 Ctrl+V)를 더했다(Node 시험 14개 더, 모두 23/23). 소유자가 17:28~17:30에 이미지 `:m3`의 `nodeul-browser-dev`를 `dev/live.sh`로 열어 Mac에서 써 보고 "잘 된다"고 했다(주 세션 17:31). 사람이 아직 해 보지 않은 경우는 design.md §6.5와 §16
- [ ] 소유자가 하는 확인. 한 것: 소유자가 라이브 뷰로 Naver에 로그인했고(14:43~14:50, volume `nodeul-browser-naver-profile`), 그 프로필에서 에이전트 도구로 Naver 쇼핑 홈, 검색, 아침에 막혔던 주소가 열렸다(주 세션, 14:51, 읽기 셋, design.md §15 8번). 하지 않은 것: 컨테이너 재시작과 다시 만든 뒤 세션이 남는지(design.md §9.3의 session 쿠키 위험), Kakao와 Instagram 로그인. 에이전트는 비밀번호나 코드를 넣지 않는다

#### 실제 페이지에서 찾고 고친 것

QA를 실제 한국어 페이지로 옮기면서(10:50 무렵) 찾은 driver 문제를 M2 tree에서 고쳤다. 지적은 `real-sites.md`, 고친 기록은 `m2-control.md`의 "Real-site fixes", `real-sites-fixes-reading.md`, `r2-closer.md`에 있다. 실제 사이트에는 적은 부하로만 갔고, 로그인하지 않았고, 막힘을 지나가지 않았다.

- 주 세션이 M1/R1 이미지로 본 Naver Map의 다섯(10:57, control 구현자에게): 프레임 안 장소 이름 버튼의 `obscured` "is covered by nothing", 이름 없는 빈 `group` 48줄, 위에 아무것도 없는데 나온 `[above] 0 px more`, 누를 넓이가 없는 marker의 ref, 붙어 버린 이름. 11:26에 모두 고쳤다(viewport 개요 176줄에서 119줄, 실제 페이지에서 장소와 marker의 click이 된다. 구현자의 수). 첫째는 Chromium 없이 하는 시험이 없다. fixture는 `fixtures/real/`에 있다.
- QA 담당의 probe와 시험 실행(11:27): 새 지적 14개와 시험에서 넷. 읽는 쪽(A, C/T2, D, I, P, L, R, T3, `find`의 4 절반, N)은 reader fixer(R1의 driver fixer)가 고쳤다. N은 봇 확인 표시 열 개의 표이고 표시마다 fixture가 있다.
- 행동 쪽(J: `fill`이 ok인데 페이지가 글을 받지 못함, Yes24. T1, T4, `display: contents`)은 D에게 갔다. reader fixer가 막는 것으로 적은 넷(B1: 이름에 빈칸이 생긴 요소가 모두 `stale_ref`. B2 = H: 결과가 바뀌기 전의 페이지를 보임. B3: 봇 확인 페이지의 입력을 `bot_check`로 거절. B4: `overflow: hidden` 상자를 스크롤하고 남김)도 D에게 갔다(12:52). D가 멈춘 뒤 closer가 끝냈다(아래 R2 절).
- closer가 실제 페이지에서 본 것: Naver Map에서 B1, H, T1, Kakao Map에서 T4. 막힘은 만나지 않았다.
- 이 브라우저를 막은 곳(Naver 쇼핑, Gmarket)과 소유자의 몫인 결정은 design.md §15 8번이다.

### R2 검토

끝남(2026-12-04). 지적을 받았고(10:57~11:23), 고쳤고(11:26~14:51), 주 세션의 gate가 통과했다(15:07, 위 M2 절). 검토자 넷(Opus 5.5 xhigh, 읽기만)이 코드와 계약을 받고 주 세션의 결론은 받지 않았다. live 검토는 보안 검토로 했다. 지적은 `docs/process/notes/review-2/r2-findings-*.md`, 판정과 주인은 `r2-fix-plan.md`와 `coordinator-state.md`(11:14~11:26), 고친 기록은 `r2-fix-guard.md`, `r2-fix-live.md`, `m2-control.md`의 "R2 fixes", `r2-closer.md`에 있다.

| 검토 | 범위 | 지적(critical/major/minor) | 고친 쪽 | 결과 |
|---|---|---|---|---|
| control | 제어 상태 기계, `request_help` | 0/3/7 | D | major 셋(사람이 쥔 동안의 것이 결과에 닿음, 기다리는 `request_help`가 "사람이 쥐었음" 신호를 써 버림, take 뒤에도 `type`이 계속됨)과 minor를 고쳤다. 시험(고침을 빼면 실패함을 확인)과 Chromium. C9는 live fixer의 것이다 |
| live | RFB relay, token, viewer, 입력 filter(보안 검토) | 0/6/6 | L(live 구현자) | major 여섯을 고쳤다: 전체 화면 정책, 입력을 쥔 사람이 `file://`, DevTools, 확장에 닿지 못하게 하는 정책, token을 `Sec-WebSocket-Protocol`로, token마다의 연결 상한, 만료와 취소, viewer가 자리를 다 차지하지 못하게. 싼 minor도 고쳤다. `DeveloperToolsAvailability: 2`는 driver를 막아 넣지 않고 `devtools://` 막기로 대신했다. pointer lock은 정책이 없어 한계다. 다른 uid는 design.md §15 9번이다 |
| guard | guard를 비켜 가는 길, binding | 2/9/11 | G(guard 구현자), D(사실, preflight) | critical 둘(`value`나 `alt`로 이름 붙은 컨트롤을 키보드로 다루면 guard가 없음, 승인이 보낸 값을 덮지 않음)과 판정 1~21을 고쳤다. 22는 한계로 적었다. G8의 preflight 쪽은 14:34에 한계로 정했다 |
| wiring | daemon 배선, trace, 이벤트 | 0/2/6 | D, L(TCP 한도), closer | major 둘(mousedown의 대화상자를 닫은 뒤에도 남긴 release가 click이 됨, 돌려준 뒤의 trace 그림이 사람이 친 것을 담음)과 판정한 minor(trace 기록 한도, agent scope의 TCP 한도 16과 `busy`, "앞" 그림)를 고쳤다 |

- D(control 구현자, Fable)는 13:06의 결정으로 13:13에 깨끗한 지점에서 멈췄다. 받은 44개 가운데 40개를 끝냈고, 셋은 반(G9의 opener와 프레임 안 대화상자, B2, B3), 하나는 시작하지 않았다(B4). 멈출 때 tree는 컴파일되고 nb-driver 163, nb-daemon 108, nb-api 48개 시험이 통과했다.
- closer(Opus 5.5 xhigh, 13:14~14:51)가 nb-driver, nb-daemon, nb-api를 이어받았다. Chromium에서 보인 것: B1, B2, B3(preflight도 409 `bot_check`), G9, B4, G8(act), G17, A2, A3, A4, L1, L2, L4, W2, W3, W5, W8(취소 절반). unit test로만: W6, W8의 정지 절반. upload 단계는 없다. brief 밖에서 찾아 고친 것: G13의 빈틈(마우스가 가기 전에만 보아서 `mousemove`에 나타나는 덮개가 click을 가져갔다), B4의 스크롤이 일부 보이는 대상까지 움직여 hover 메뉴가 닫히던 회귀(그 경우 20/20).
- 14:34의 판정: (1) preflight가 카드를 `allowed`라 하고 act가 안쪽 버튼에서 멈추는 것(R2 G8)은 한계로 둔다. act가 안전한 쪽이다. (2) 마우스가 간 뒤 그 밑에 나타난 덮개는 `obscured`로 답하고 덮개의 이름을 댄다. `page_changed`는 사라지거나 바뀐 대상에만 쓴다. 덮개는 누르지 않고, 결과는 포인터가 거기 있는 페이지를 보인다(closer가 넣음, 14:51). (3) `GET /v1/screenshot`은 엄격 origin에서도 답한다. 사람이 부르는 것이고 저장하지 않으며, 사람이 브라우저를 쥐었을 때는 거절한다.
- 받아들인 한계와 확인하지 못한 것은 design.md §16에 있다.

M2와 R2의 검증(누가, 무엇을):

- harness Part 3(13:43의 tree, 이미지 `:harness`): `dev/e2e.sh` 162/163(main 152/153, restart 4/4, settings 6/6), `dev/smoke.sh` 56/56. 떨어진 하나는 hover 메뉴 경우였고 closer가 원인(B4의 스크롤)을 고쳤다.
- closer(R2를 마친 tree): fmt, taplo, clippy, deny, `cargo test --workspace --no-fail-fast` 559개 통과(e2e 163개는 ignored), `dev/build.sh --fixture`와 `--amd64`. e2e main 152/153(긴 실행 뒤 `live::the_clipboard_goes_in_and_never_out`가 한 번 실패, 새 컨테이너에서 10/10), restart 4/4, settings 6/6. 14:34 판정을 넣은 뒤 새 컨테이너에서 main 153/153, hover 메뉴 경우 10/10 더. 그 뒤 restart와 settings는 다시 돌리지 않았다(그쪽은 바뀐 것이 없다).
- 주 세션의 gate(`m2.sh`, 14:51~15:07, `coordinator-state.md` 15:09): 모두 통과. fmt, taplo, clippy `-D warnings`, `cargo deny check`, shellcheck, `cargo test --workspace --no-fail-fast` 559개 통과(163개 ignored), 두 musl 빌드, `dev/e2e.sh` main 153/153(578초), restart 4/4, settings 6/6, `dev/smoke.sh` 통과. gate가 남긴 것은 없다. 그 tree를 `.dev-notes/checkpoints/m2.tgz`(2.0 MB)로 묶었고, gate가 만든 이미지(`:dev`, 35d5c60d5847)를 `localhost/nodeul-browser:m2`로 tag했다. `:realsite`, `:reader`, `:harness` tag는 지웠다. 로그인에 쓴 컨테이너 `nodeul-browser-naver`는 깨끗이 멈추고 지웠고, volume `nodeul-browser-naver-profile`은 소유자의 것으로 남겼다.

- [x] R1과 같은 검토: 넷(control, live, guard, wiring)
- [x] 보안 규칙: agent scope가 승인, 제어, 라이브 뷰, trace에 닿지 못하는지(wiring 검토가 listener마다 보았다), 입력 filter, 비밀 입력란, trace의 일회용 코드(돌려준 뒤의 그림 규칙), RFB 클립보드, token 경로, guard를 비켜 가는 길. `POST /v1/dev/cdp`가 제어 상태를 지나간다는 것은 control 검토가 읽지 않았다고 적었다. 그 끝점은 기본으로 꺼져 있다(design.md §8.2)
- [ ] 같은 uid가 pipe fd에 닿는 위험(design.md §16). 정책으로 `file://`, DevTools 주소, 확장 설치를 막았다(live fixer, 컨테이너에서 확인). 구조적 답(Chromium을 다른 uid로)은 design.md §15 9번으로 열려 있다
- [x] 지적 수정, 전체 검증 명령 통과(주 세션의 gate, 15:07)

### M3 QA와 수치

측정 실행과 다시 돌림이 끝났다. 끝 조건 가운데 지연, overhead, 메모리, 글리프, 봇 자가 진단은 하지 않았다. QA를 실제 한국어 페이지로 다시 짰고(소유자 10:50 무렵, QA 담당 11:25, design.md §14.4), 측정 실행은 15:09에 QA 담당에게 보냈다(넘김 글은 `coordinator-state.md` 15:09). QA 담당이 이미지 `localhost/nodeul-browser:m2`로 15:18~16:22에 81번 돌렸다(`docs/process/notes/m3/qa-notes.md` 16:35). 찾은 것 둘(M1, 도움 요청)을 closer가 고쳤고(17:09), 고친 이미지 `:m4`로 12번 다시 돌렸다(17:12~17:17). 다시 돌림에서 찾은 M6은 17:23에 고쳤다. 수는 아래 측정값과 design.md §14.4에 있다.

- [x] QA 과제를 다시 짰다: `kr` 13개(Naver Map 넷, Naver 쇼핑 넷, Naver 검색 둘, Kakao Map, Gmarket, Yes24), `global` 4개, `fixture` 5개. 검사는 모델이 아니라 코드다. runner에 `--set`(기본 `kr`), `--image`, `--profile-volume`, 사이트마다 막힘 세기와 부하 한도를 더했다. selftest 70/70(QA 담당)
- [x] agent-browser 기준 실행(별도 이미지): 처음의 공개 과제 다섯, n=3, 15번 모두 통과(2026-12-04, QA 담당, 아래 측정값의 QA 기준 결과). 그 가운데 넷은 이제 `global`이고 `naver-hangang-park`는 `kr`이다
- [x] `qa/lib/qa.py`의 `FIXTURE_DAEMON_ENV`가 `NODEUL_BROWSER_ALLOW_LOOPBACK=1`이다. QA 담당이 loopback이 열리고 `10.0.0.1`이 거절되는 것을 보았다
- [x] M2의 설정 이름을 `qa/lib/qa.py`의 `DAEMON_ENV`에 넣었다: guard 범주 다섯, `NODEUL_BROWSER_HELP_TIMEOUT`, `NODEUL_BROWSER_APPROVAL_TTL`, `NODEUL_BROWSER_CONTROL_IDLE`
- [x] 시험 실행: `kr` 과제마다 n=1(11:19~11:24, `:realsite`, 새 프로필). 7개 통과, 2개 막힘, 4개는 돌리지 않았다(아래 측정값). 과제와 검사가 도는지를 보였을 뿐 비율이 아니다
- [x] nodeul-browser로 Haiku 5.5 측정 실행(15:18~16:22, `:m2`, 한 번에 하나, 81번 모두 `completed`, 격리 실패와 전송 오류 없음). `kr`의 Naver 쇼핑이 아닌 아홉 과제 n=3(`gmarket-search`는 n=1): 24/24, 막힘 1(Gmarket의 Cloudflare 확인). Naver 쇼핑 네 과제는 소유자가 허락한 대로(14:53) `--profile-volume nodeul-browser-naver-profile`의 복사본으로 과제마다 n=1: 4/4, 문서 7번, 막힘 없음, 구매·결제·주문·장바구니라는 이름의 것을 누르지 않았다. 복사본은 실행마다 만들고 지웠고, 원본 volume은 mount하지도 바꾸지도 지우지도 않았다. 짐작으로 적은 주소 표시는 먼저 실제 페이지에서 고쳤다(15:12~15:16, 복사본, 문서 5번). `fixture`(`--include-needs M2`) 13/15, `global` 9/12. 쇼핑 실행의 transcript는 git이 무시하는 결과에만 있고, 사람이나 계정을 가리키는 것은 노트와 표에 옮기지 않았다
- [x] agent-browser를 `kr`의 Naver 쇼핑이 아닌 과제로 n=3(비교): 22/25. 떨어진 셋은 검사의 한계다(답은 맞았다. 그림에서 읽은 답 둘, 목록 구조가 없는 개요 하나). 프로필을 쓸 수 없어 쇼핑 과제는 없고, `fixture`와 `global`도 돌리지 않았다
- [x] 과제마다 성공, 막힘(따로 센다), 모델 응답 수, 도구 호출 수, 결과 문자 수, 세션 토큰, 시간, 비용 기록(아래 측정값, `docs/process/notes/m3/qa-notes.md`). 떨어진 실행마다 원인을 적었다. 실행 중에 고친 검사는 모든 기록을 `rejudge`로 다시 판정했다
- [x] 찾은 것(실제 페이지 지적 M1~M6, `real-sites.md`)의 판정과 고침. M1(관찰 없는 `act`가 봇 확인을 말하지 않음)과 도움 요청(로그인 과제에서 모델이 `request_help`를 부르지 않음, 1/3)은 closer가 17:09에, M6(`act`에 `observe: "full"`이 없음)은 17:23에 고쳤다. `httpbin-form`은 과제가 결제 범주를 `allow`로 두게 했다(16:30 판정). M2는 단서로만 두고 시험하려고 브라우저를 바꾸지 않는다. M3, M4, M5와 낮은 지적은 알려진 한계로 둔다(17:19 판정, design.md §16)
- [x] 고친 이미지 `:m4`로 다시 돌림(17:12~17:17, 12번, $0.017): `fixture-sign-in-help` 4/5(m2 1/3), 새 과제 `fixture-sign-in-no-help` 3/3(헛부름 없음), `httpbin-form` 3/3(m2 0/3), `gmarket-search` 또 막힘(그날 nodeul-browser로 3번 중 3번). 새 과제로 `fixture` 묶음은 6개가 되었다. `selftest` 103/103(QA 담당)
- [ ] 지연, CLI 호출당 overhead, 메모리 측정. 공개 사이트와 실제 페이지의 스냅샷 지연과 결과의 바이트 크기(M1에서 넘어옴). 하지 않았다. 실행의 wall 초와 결과 문자 수만 있다
- [ ] 한국어 입력(Naver, Kakao 입력란), 한국어 글리프 스크린샷. 도구로 넣은 한국어는 측정 실행의 Yes24 검색에서 3번 모두 검색되었다(design.md §16). 다른 사이트의 입력란은 따로 보지 않았고, 글리프 스크린샷은 보지 않았다. WebGL은 M0에서 확인했다
- [ ] 봇 자가 진단 페이지로 우리 driver의 자동화 신호를 잰다: `navigator.webdriver`(M0에서 true), 모든 session의 `Runtime.enable`(R1 결정 C4), SwiftShader renderer, Linux user agent. 바꾸는 작업은 하지 않는다(design.md §15 2번, 8번). 하지 않았다
- [ ] Safe Browsing: 더 오래 돌리고, 디버그 페이지를 켜고, `SafeBrowsingProtectionLevel` 정책을 시험한다(design.md §16). 하지 않았다
- [x] 작은 지적: Naver 쇼핑 머리의 `hint="_gnb_inner_Pfa-X"`(클래스 이름이 hint로 나옴, 13:43의 이미지, 주 세션 14:51). `:m2`에서도 나왔다(지적 R). 17:19 판정으로 알려진 한계로 둔다(design.md §16)
- [ ] 크레딧이 있으면 GPT-6 마지막 실행 한 번. 하지 않았다
- [ ] design.md의 [목표]를 잰 값으로 바꾼다. 모델 응답 수와 토큰(design.md §12)은 잰 값으로 바꾸었다. 공개 사이트의 스냅샷 지연, CLI overhead는 재지 않아 [목표]로 남는다

### M4 마무리

끝남(harness 15:27, 오프라인, `m4-harness.md`). 15:09에 harness(Opus)에게 보냈고, QA가 측정하는 동안 빌드, e2e, smoke 없이 정적 작업만 했다(넘김 글은 `coordinator-state.md` 15:09). 주 세션이 15:27에 StatefulSet, Service, NetworkPolicy, 인스턴스 kustomization, `dev/live.sh`, README를 읽고 `shellcheck -x dev/live.sh dev/k8s-check.sh`와 `dev/k8s-check.sh`를 돌렸다. 만든 모양, 값, 점검과 점검이 아닌 것은 design.md §10의 "M4에서 만든 것"에 있다.

- [x] `deploy/k8s/` 예시 manifest(kustomize: `namespace/`, `agent/`, `agents/a1/`, `seccomp/`)를 클러스터 없이 점검했다. 에이전트 인스턴스마다 StatefulSet 하나(`data` claim, `/run`의 emptyDir, Secret 파일의 token, `/healthz`와 `/readyz` probe, grace 30초, requests 500m/768Mi와 limits 2/2Gi, uid 1000, capability 모두 버림), ClusterIP Service, NetworkPolicy. `NODEUL_BROWSER_DEV_CDP`와 `NODEUL_BROWSER_ALLOW_LOOPBACK`이 없다. `/dev/shm` volume은 design.md §10대로 두지 않았다. 점검은 `dev/k8s-check.sh`(kustomize로 두 모양을 그리고 Python과 PyYAML로 124개를 봄)다. Kubernetes API schema 검증이 아니다: kubeconform과 kubeval이 없고 내려받지 않았으며, `kubectl --dry-run=client`는 API 서버가 필요해 쓰지 않았다. 클러스터에서는 돌리지 않았다
- [x] seccomp. 넘김 글이 "기본 seccomp 프로필"이라 한 것을 두고 15:19에 주 세션이 정했다: design.md §10이 맞고 넘김 글의 말이 틀렸다. 예시는 프로필을 정하지 않고(K3s에서는 Unconfined), runtime 기본에 Chromium sandbox의 호출을 더한 Localhost 프로필 둘(`deploy/k8s/seccomp/`, `convert.py`로 만듦)을 굳힌 component로 싣는다. 주 세션이 16:32에 arm64 프로필을 podman에서 한 번 돌렸다: 이미지 `:m3`, `--cap-drop=all`, Chromium이 `--no-sandbox` 없이 떴고, `chrome://sandbox`가 "You are adequately sandboxed."를 보였고, `act goto https://example.com`이 되었다. 돌리지 않은 것: amd64 프로필, kubelet과 containerd가 도는 노드
- [x] 배포 안내: 라이브 뷰와 API는 pod 네트워크 안에서 평문이다(R2 live 지적 10, design.md §16). README의 Kubernetes 절에 적었다
- [x] README(한국어 평문, harness 15:27): 무엇인지, 구성, 빌드와 실행, 다섯 도구의 예, 라이브 뷰와 로그인, 승인, 봇 확인, 설정 표, Kubernetes와 TLS 메모, 보안 메모, 한계, QA, 라이선스. 주 세션이 읽고 언어 기본값, live token 기본값과 상한, 허락한 `chrome://` 페이지 넷, `--disable-dev-shm-usage`를 코드와 맞춰 보았다. 예시 출력은 e2e 기록과 design.md에서 가져왔고 CLI 줄은 그때 돌리지 않았다(harness). 마지막 문서 작업에서 M3 뒤의 것(입력기, 붙여넣기, 봇 확인 note, 도움 문구, seccomp 실행, QA 수)을 더했다
- [x] `dev/live.sh`: dev 컨테이너의 라이브 뷰를 사람에게 연다(controller가 기본, `viewer`, `--label`, `--ttl`, `--no-open`). token은 출력하지 않고, 700 디렉터리 안 mode 600 페이지에 넣어 연 뒤 30초 뒤 지운다. harness는 가짜 `podman`과 `open`으로만 시험했다. 주 세션이 16:30에 진짜 컨테이너(`nodeul-browser-dev`, `:m3`)에 `--no-open`으로 돌렸다(페이지 mode 600, 700 디렉터리, 맞는 주소. 페이지의 내용은 출력하지 않았고 페이지를 지우고 token을 취소했다). 여는 것은 소유자가 17:28에 했다. AGENTS.md에 쓰임을 적었다
- [x] 죽은 파일과 낡은 언급(옛 설정 이름, `ALLOW_PRIVATE`, 없어진 경로)을 `dev/`, `AGENTS.md`, `fixtures/README.md`에서 찾았다(harness). 죽은 파일은 없었다. `dev/smoke.sh`의 머리말과 `fixtures/README.md`의 hCaptcha 프레임 주소를 고쳤다. 남은 `ALLOW_PRIVATE`는 daemon이 그것을 거절한다는 README의 문장뿐이다
- [ ] 이미지 줄이기 후보: openbox를 따라온 python3(design.md §9.1). 하지 않았다. 후보로 남는다
- [ ] 남은 것 정리, 죽은 코드와 임시 파일 제거. 죽은 코드를 따로 찾지 않았다. 마지막 gate의 "leftovers" 단계가 이 프로젝트의 컨테이너, volume, secret이 남았는지 본다(아래 검증 명령)
- [ ] 소유자에게 남길 열린 항목: design.md §15(특히 8번 막는 사이트, 9번 Chromium의 다른 uid, 10번 국내 결제 host)와 §16, ego-browser 비교(design.md §12). 최종 보고에 적는다

## 검증 명령

정확한 쓰임, 인자, 환경 변수는 각 script의 머리 주석에, 검사 목록은 저장소의 AGENTS.md에 있다. 끝내기 전에 모두 통과해야 한다. `dev/smoke.sh`는 daemon, 이미지, script를 바꾼 뒤에 돌린다.

| 명령 | 하는 일 |
|---|---|
| `dev/build.sh` | 정적 musl binary를 podman machine의 아키텍처로 cross-compile한다. `--amd64`면 linux/amd64 |
| `dev/image.sh` | 빌드하고 `localhost/nodeul-browser:dev`를 만든다 |
| `dev/run.sh` | 컨테이너 `nodeul-browser-dev`를 127.0.0.1:17310에 띄운다. `--allow-loopback`이면 loopback을 연다. `--stop`으로 멈춘다 |
| `dev/smoke.sh` | 이미지를 빌드해 버릴 컨테이너 `nodeul-browser-smoke`(17311)로 띄우고, M0의 끝 조건, 새 탭 정책, Chromium 정책(전체 화면, `file://`, DevTools 주소)을 보고, 컨테이너와 volume을 지운다. 검사 56개, `--no-build`면 약 2분 |
| `dev/e2e.sh` | fixture와 함께 끝에서 끝 시험을 버릴 컨테이너 `nodeul-browser-e2e`(17312)에서 돌린다. 도구는 nobody(65534)로 부르고, token은 podman secret으로 넣는다. 세 단계: main 156개(기본 정책 `ask`), restart 4개, settings 6개(짧은 한도, `deny`, 엄격 origin). case 수는 마지막 gate의 `cargo test`가 ignored로 센 것이다. 전체 약 12분. `--no-build`면 있는 binary와 이미지로. 이름 인자로 일부만 돈다 |
| `node --test crates/nb-live/tests/viewer/*.test.mjs` | 내장 viewer의 입력기(9개)와 붙여넣기(14개) 시험. cargo가 돌리지 않으므로 따로 돌린다. Node 22.7 이상. 디렉터리 인자로는 돌지 않는다 |
| `dev/k8s-check.sh` | `deploy/k8s/`의 오프라인 점검(design.md §10). kustomize로 두 모양을 그려 Python과 PyYAML로 본다. 클러스터에 닿지 않고 API schema 검증이 아니다. `deploy/k8s/`를 바꾼 뒤에 돌린다 |
| `dev/live.sh` | 검증이 아니라 사람의 도구다. `nodeul-browser-dev`의 라이브 뷰를 Mac의 기본 브라우저로 연다(controller가 기본, `viewer`, `--label`, `--ttl`, `--no-open`). token은 출력하지 않는다 |
| `cargo fmt --all` | 형식을 맞춘다 |
| `taplo fmt` | TOML 형식을 맞춘다 |
| `cargo clippy --workspace --all-targets --all-features -- -D warnings` | lint(`cargo lint`도 같다). 경고가 있으면 실패다 |
| `cargo test --workspace --no-fail-fast` | unit test. e2e case는 ignored로 잡히고 `dev/e2e.sh`가 돌린다 |
| `cargo deny check` | 의존성 검사. `cc`, `cmake`, `pkg-config`, `bindgen`을 거절한다 |
| `shellcheck -x dev/*.sh qa/run.sh` | script 검사. 마지막 gate는 두 번 모두 `-x`로 돌렸다 |

**마지막 gate, 첫 실행**(주 세션, `scratchpad/verify/final.sh`, 2026-12-04 17:23:47~17:39, 이미지 tag `final`, `final.log`). M4, 입력기, 붙여넣기, closer의 M1과 도움 문구, M6이 든 tree다. 기록으로 그대로 둔다.

| 단계 | 결과 |
|---|---|
| fmt, taplo, clippy `-D warnings` | 통과(rc 0) |
| `cargo test --workspace --no-fail-fast` | 566개 통과, 실패 0, ignored 166(e2e main 156, restart 4, settings 6) |
| viewer의 Node 시험 | 23/23 |
| `cargo deny check` | advisories, bans, licenses, sources ok |
| `shellcheck -x dev/*.sh qa/run.sh` | 통과 |
| `dev/k8s-check.sh` | "deploy/k8s: all checks passed" |
| `dev/build.sh` | daemon 4,892,600 B, CLI 2,078,464 B |
| `dev/build.sh --amd64` | daemon 5,634,320 B, CLI 2,422,672 B |
| `dev/e2e.sh` | **main 155/156, 하나 실패**(rc 1). 떨어진 case는 `live::a_controller_clicks_and_types_through_the_live_view_and_nobody_else_can`이고, `crates/nb-e2e/src/session.rs:363`에서 panic했다. 그 줄은 결과 글의 "X,Y"에서 y 좌표를 읽는 곳이다. log는 거른 줄만 담아 panic의 글은 없다. restart 4/4, settings 6/6 |
| `dev/smoke.sh` | "smoke: all checks passed"(rc 0) |
| leftovers | gate가 남긴 컨테이너, volume, secret은 없다. 남은 것은 일부러 둔 `nodeul-browser-dev`와 그 volume, secret, 그리고 소유자의 `nodeul-browser-naver-profile`과 그 secret이다 |

주 세션에게 e2e 실패를 곧바로 알렸다(문서 작성자, 17:40). 떨어진 case는 gate 바로 뒤 혼자 1/1로 통과했다(주 세션).

**첫 실행의 실패 원인**(harness가 재현함, `m4-harness.md`의 마지막 절, `coordinator-state.md` 17:57). 새 탭에서는 Chromium이 창의 자리를 페이지에 알리기 전에 페이지의 script가 돌 수 있다. 새 탭 30개 가운데 14개가 script 시점에 `screenX screenY outerWidth outerHeight`를 `0 0 0 0`으로 읽었다(안쪽 크기는 이미 1280x713). 값은 `load` 때 맞고, 그 뒤 `resize`는 오지 않는다. 화면 점을 한 번만 계산한 fixture 페이지(`fixtures/live.html`)가 틀린 점(`0,-455`)을 그대로 두었고, 시험 helper(`Session::point`)도 그것을 한 번만 읽었다. 고침: 그 페이지와 `fixtures/help/sign-in.html`, `fixtures/fullscreen.html`이 resize, load, pageshow, visibilitychange와 100 ms마다 다시 계산하고 바뀔 때만 쓴다. `Session::page_when`이 200 ms마다 10초까지 다시 읽고 `point()`가 그것을 쓴다. 같은 한 번 읽기를 다른 case 넷(live, policy)에서도 뺐다. 고친 case는 새 컨테이너에서 20/20이었다(harness). 도구의 잘못이 아니다. 창의 자리는 `load` 때 있고, 그것은 daemon이 navigation이 끝났다고 알리기 전이다. 이 관찰 자체는 design.md §16에 적었다.

**마지막 gate, 둘째 실행**(주 세션, 같은 script, 2026-12-04 17:57~18:11, 이미지 tag `final`, `final2.log`). 모든 단계가 rc 0이다.

| 단계 | 결과 |
|---|---|
| fmt, taplo, clippy `-D warnings`, `cargo deny check`, `shellcheck -x dev/*.sh qa/run.sh`, `dev/k8s-check.sh` | 통과 |
| `cargo test --workspace --no-fail-fast` | 567개 통과, 실패 0, ignored 166(e2e case). 첫 실행보다 하나 많다. 두 log에서 nb-e2e의 unit test가 1개에서 2개가 되었다 |
| viewer의 Node 시험 | 23/23 |
| `dev/build.sh`, `dev/build.sh --amd64` | 첫 실행과 같은 크기: arm64 daemon 4,892,600 B, CLI 2,078,464 B. amd64 5,634,320 B, 2,422,672 B |
| `dev/e2e.sh` | main 156/156(588초), restart 4/4, settings 6/6, 모두 166/166 |
| `dev/smoke.sh` | "smoke: all checks passed" |
| leftovers | gate가 남긴 것은 없다 |

## 측정값

M0부터 채운다. 목표치는 design.md에 있다. 여기에는 잰 값만 적는다. 공개 사이트와 실제 페이지의 스냅샷 지연, CLI 호출당 overhead, 결과의 바이트 크기는 이번 빌드에서 재지 않았다(M3에서도 하지 않았다). M3의 QA 수는 이 절의 끝에 있다.

M0의 값은 소유자의 Mac(Apple M4 Pro, 24 GB, podman 6.2.1 client와 5.8.2 server, podman machine 5 CPU와 11.4 GiB)에서 linux/arm64 이미지 `localhost/nodeul-browser:dev`로 쟀다. 방법은 `dev/smoke.sh`다. 실행 한 번이 이미지를 빌드하고, 버릴 컨테이너에서 검사하고, 컨테이너와 volume을 지운다. 값은 마지막 전체 실행(빌드와 검사, exit 0)의 것이고, 앞선 두 실행도 같은 모습이었다. 부하 시험이 아니다. 운영 용량은 amd64 노드에서 잰다.

| 항목 | 값 | 날짜 | 방법 |
|---|---|---|---|
| `podman run`부터 `/healthz` 응답까지 | 151, 130, 134 ms | 2026-12-04 | smoke가 약 20 ms마다 묻는다(물을 때마다 curl과 perl도 돈다), n=3 |
| `podman run`부터 `/v1/info`가 `running`까지 | 450, 371, 393 ms. 복원한 탭이 있는 뒤의 시작은 385, 397 ms | 2026-12-04 | 같은 방법, n=3(+2) |
| daemon 시작부터 브라우저 준비까지, daemon 시계 | 294, 240, 243 ms | 2026-12-04 | 첫 `running` 답의 `daemon.uptime_ms - browser.uptime_ms`, n=3 |
| 유휴 메모리, 컨테이너 전체 | 256.4, 256.4, 259.3 MB | 2026-12-04 | 준비 20초 뒤 `podman stats --no-stream`의 MemUsage, n=3 |
| 유휴 메모리, 익명 메모리만 | 207, 207, 210 MiB. 나머지는 page cache | 2026-12-04 | 컨테이너 `memory.stat`의 `anon`, n=3 |
| 유휴 RSS, daemon | 1,608, 1,608, 1,540 kB. thread 1개 | 2026-12-04 | 준비 20초 뒤 `/proc/<pid>/status`의 `VmRSS`와 `Threads`, n=3 |
| 유휴 RSS, Xvnc와 openbox | Xvnc 26 MiB, openbox 21 MiB | 2026-12-04 | 준비 20초 뒤 `/proc/<pid>/`의 `smaps_rollup`과 `status`, n=3 |
| 유휴 PSS, Chromium | 464~468 MiB, 프로세스 13개 | 2026-12-04 | 같은 방법, n=3. 프로세스별 PSS를 더해 컨테이너 메모리로 쓰지 않는다. Chromium binary와 글꼴의 file-backed page를 세어, 합(496 MiB)이 cgroup보다 크다 |
| 깨끗한 정지 | `podman stop` 203, 197, 216, 230 ms, exit code 매번 0. `Browser.close`부터 종료까지 41 ms, daemon 종료 44 ms | 2026-12-04 | `podman stop --time 30` 앞뒤 시각, n=4. daemon log |
| Chromium SIGKILL부터 `running`까지 | 781 ms(첫 backoff 500 ms 포함). 앞 실행은 737, 741 ms | 2026-12-04 | 컨테이너 안에서 SIGKILL, 약 20 ms마다 `/v1/info`, restarts 1과 새 pid를 볼 때까지, n=3 |
| 이미지 크기 | 1.26 GB. Debian trixie-slim 103 MB, apt 층 1.15 GB(그중 `/usr/lib/chromium` 495 MB, 글꼴 153 MB, python3.13 29 MB), binary 둘 2.5 MB | 2026-12-04 | 마지막 smoke 빌드의 이미지, 층별. 잰 명령은 m0-results에 적혀 있지 않다 |
| binary 크기, `aarch64-unknown-linux-musl` | `nodeul-browserd` 1,478,544 B, `nodeul-browser` 1,035,360 B | 2026-12-04 | 정적, strip, fat LTO. 파일 크기, 빌드 한 번 |
| binary 크기, `x86_64-unknown-linux-musl`(static-pie) | `nodeul-browserd` 1,661,928 B, `nodeul-browser` 1,181,864 B | 2026-12-04 | 같은 방법 |
| TCP 리스너 | 7310만. CDP 포트, VNC 5900, X11 6000 없음 | 2026-12-04 | `/proc/net/tcp`와 `tcp6`의 state `0A` |

M0의 다른 확인(sandbox, 언어, 시간대, WebGL, 글꼴, 창, 정책, Xvnc)과 재시작을 넘는 쿠키와 탭의 결과는 design.md §6.2, §9에 있다.

M1과 R1의 값은 구현자가 잰 것이고, 주 세션은 시간 측정을 되풀이하지 않았다. 방법(따로 적지 않으면): dev 컨테이너(`localhost/nodeul-browser:dev` release build, Chromium 156.0.8078.114, 소유자의 Mac의 podman machine, linux/arm64)에서 컨테이너 안의 fixture 사이트를 host의 client 하나가 127.0.0.1:17310으로 kept-alive HTTP로 불렀다. n=20, 중앙값(괄호는 최소~p90). 시간은 client의 왕복이고, "elapsed"는 응답에 실린 daemon의 시계다. 로컬 페이지의 값이라 driver 자신의 비용을 보이고, 인터넷 사이트의 비용은 아니다. 자세한 것은 `docs/process/notes/m1/m1-driver.md`의 "Measurements"와 `docs/process/notes/review-1/r1-response-driver.md`, `docs/process/notes/review-1/r1-response-daemon.md`에 있다.

| 항목 | 값 | 날짜, 누가 | 방법 |
|---|---|---|---|
| 스냅샷 지연, fixture `form-post`(결과 약 1,000자) | 처음 viewport 11.4 ms(3.7~13.4), interactive 11.5, full 11.6. 300 ms 안에 다시 1.0 ms. 450 ms 뒤 layout 확인 6.4 ms | 2026-12-04, driver 구현자 | 위 방법. "처음"은 `goto` 뒤 첫 스냅샷 |
| 스냅샷 지연, fixture `long-page`(요소 약 12,000개, viewport 결과 1,816자) | 처음 viewport 378 ms(348~400), interactive 386, full 388. 다시 0.5~1.5 ms. layout 확인 107~110 ms | 2026-12-04, driver 구현자 | 같은 방법 |
| 스냅샷 지연, fixture `frame-cross-origin`(프로세스가 다른 프레임 하나) | 처음 6.6~8.8 ms, 다시 0.8~1.1 ms, layout 확인 4.9~5.2 ms(세 모드) | 2026-12-04, driver 구현자 | 같은 방법 |
| 같은 페이지의 raw CDP | `Accessibility.getFullAXTree` 390 ms, `DOMSnapshot.captureSnapshot` 91.5 ms | 2026-12-04, driver 구현자 | long-page, `/v1/dev/cdp`, 중앙값 n=7 |
| `find`, `extract text` | 0.7 ms, 0.6 ms | 2026-12-04, driver 구현자 | long-page, 둔 캡처, n=20 |
| `act` click, navigation 없음 | elapsed 315 ms, 그중 기다림 307, 나머지 7.5. 관찰을 viewport로 하면 324 ms(나머지 15) | 2026-12-04, driver 구현자 | fixture, n=20 중앙값 |
| `act` 링크 click, navigation 있음 | elapsed 528 ms, 그중 기다림 522.5, 나머지 5.5. 관찰을 viewport로 하면 541 ms(나머지 19). 도착 페이지의 `loadEventEnd` 13.9 ms | 2026-12-04, driver 구현자 | 같은 방법. 기다림은 load 뒤 500 ms에서 8 ms(4.4~14.5) 뒤에 끝났다 |
| 호출당 고정 비용 | client 왕복 빼기 elapsed 4.6 ms(3.0~5.4). fdatasync하는 journal 시작 기록 중앙값 1.75 ms. `GET /healthz` 0.3 ms(n=50) | 2026-12-04, driver 구현자 | HTTP, journal 기록 둘, port forward를 포함한다. CLI(`podman exec`)로는 재지 않았다 |
| daemon 메모리 | 시작 직후 VmRSS 3.3 MB. 도구 호출 약 1,000번(long-page 전체 캡처 60번 포함) 뒤 8.7 MB, 최고(VmHWM) 53.6 MB. 새 컨테이너에서 e2e 70개(215초) 뒤 3.7 MB, 최고 42.6 MB, journal 1.0 MB | 2026-12-04, driver 구현자 | `/proc/<pid>/status`, 한 번씩 |
| ref 계수 | 측정 실행 뒤 약 223,000 | 2026-12-04, driver 구현자 | 위 측정 실행 뒤에 본 값(`m1-driver.md` "Known gaps"). 번호는 늘기만 한다(design.md §5.4, §16) |
| R1 전후: `fill` 8단계 묶음, form-post | elapsed 2,520 ms(2,471~2,533)에서 351.5 ms(343~357). 관찰을 viewport로 하면 2,524에서 359 ms | 2026-12-04, driver fixer | 같은 script로 M1 빌드와 R1 빌드, n=20. 가운데 `fill`은 3~5 ms, 가운데 `click`은 약 105 ms |
| R1 전후: 단계 하나 | `fill` 308.5에서 313.5 ms. navigation 없는 `click` 315에서 315 ms. navigation 있는 `click` 528에서 528.5 ms | 2026-12-04, driver fixer | 같은 방법 |
| R1 전후: 스냅샷 | form-post 처음 11.4에서 11.3 ms. long-page 처음 378에서 380 ms, layout 확인 107에서 113 ms. `extract text` 0.6에서 1.0 ms | 2026-12-04, driver fixer | 같은 방법. 스냅샷 줄은 마지막 작은 변경 둘 앞의 빌드 |
| R1: ref의 살아 있는 role과 이름 비교(A6) | 왕복 하나. 중앙값 1.5~1.8 ms, 그냥 호출은 1.3~1.4 ms. long-page의 첫 호출은 한 번 42 ms | 2026-12-04, driver fixer | `Accessibility.getPartialAXTree`, n=15 |
| R1: 늦은 shadow root 살펴보기 한 번 | long-page(요소 12,031개) 1.8 ms, 요소 50,059개 4.6 ms | 2026-12-04, driver fixer | main world, n=20 중앙값 |
| R1: 정지, 호출이 돌고 기다릴 때 | `act wait 9000` 하나가 돌고 셋이 기다릴 때 `podman stop --time 90` 45,239 ms에서 184 ms. 넷 모두 `cancelled` | 2026-12-04, daemon fixer | dev 컨테이너, 한 번씩 |
| R1: 정지, 멈춘 client가 있을 때 | 머리를 반만 보낸 TCP client와 본문을 반만 보낸 socket client가 있을 때 `podman stop --time 25` 25,162 ms(SIGKILL)에서 1,196 ms | 2026-12-04, daemon fixer | 한 번씩 |
| R1: 느린 client | 머리를 반만 보낸 TCP 연결 200개 뒤 새 `/healthz`가 0.04초에 답했다. 137개는 곧바로, 63개는 10초에 닫혔다. 고치기 전에는 200개가 45초 뒤에도 열려 있었다 | 2026-12-04, daemon fixer | 한 번 |
| R1: smoke | daemon RSS 2.7 MB, 정지 178~196 ms, Chromium kill 뒤 재시작 782 ms | 2026-12-04, daemon fixer | tree에서 다시 만든 이미지로 `dev/smoke.sh` |

M2와 R2의 값. 시간은 위 M1·R1과 같은 방법이다(form-post fixture, n=20, daemon의 `elapsed_ms` 중앙값, 괄호는 최소~p90, script `m1.py`). "M2"는 control 구현자의 마지막 빌드, "R2 뒤"는 closer의 마지막 빌드다. 주 세션은 시간 측정을 되풀이하지 않았다. 자세한 것은 `m2-control.md`와 `r2-closer.md`의 "Measurements", `m2-live.md`, `r2-fix-guard.md`에 있다.

| 항목 | 값 | 날짜, 누가 | 방법 |
|---|---|---|---|
| `act` click 하나, navigation 없음, 관찰 없음 | trace 끔: M2 315 ms(309~318), R2 뒤 320 ms(311~325). trace 켬(기본): M2 360.5 ms(346~366), R2 뒤 363 ms(334~370). 300 ms 기다림 밖의 시간은 M2 9 ms와 53.5 ms, R2 뒤 12 ms와 57 ms | 2026-12-04, control 구현자, closer | 위 방법. D의 12:48 빌드(trace 끔 315.5 ms)보다 R2 뒤가 4.5 ms 느린 것은 마우스가 간 뒤의 다시 보기(G13)와 스크립트 `reveal`이다 |
| `fill` 8단계 묶음, 관찰 없음 | trace 끔: M2 355 ms(348~358), R2 뒤 362 ms(356~366). trace 켬: 401.5 ms(391~408), 405.5 ms(394~410). client wall: 360.2, 366.9 ms와 407.1, 411.7 ms | 같음 | 같음. +7 ms는 D의 12:48 빌드에 이미 있었다(362.5 ms). J의 `Process` 키 쌍과 단계마다의 봇 확인에서 오고, 둘을 나누어 재지 않았다 |
| 관찰을 viewport로 | R2 뒤 click 325.5 ms(trace 켬 376.5), `fill` 8단계 371 ms(trace 켬 414) | 2026-12-04, closer | 같음 |
| trace가 더하는 시간 | `act`마다 약 45 ms. 모두 "앞" 그림을 기다리는 시간이고 "뒤" 그림은 기다리지 않는다 | 2026-12-04, control 구현자 | 위 두 줄의 끔과 켬의 차 |
| 다른 사이트 프레임 안의 click | 329 ms(323~334), trace 켬 378 ms. 최상위 페이지의 click은 314 ms, 361 ms | 2026-12-04, control 구현자 | `frame-cross-origin.html`, 같은 방법 |
| `GET /v1/screenshot`, client wall | M2 33.4 ms(trace 켬 34.5), R2 뒤 33.9 ms(trace 켬 33.5) | 2026-12-04, control 구현자, closer | 같은 방법. quality 80 JPEG |
| click을 마우스가 간 뒤 다시 보기(G13) | `?hover`: 3번 모두 `obscured` "covered by span#cover", 덮개에 간 click 0. `?moving`(23 ms마다 오가는 덮개): 60번에 57번 ok(모두 버튼에), 3번 `obscured`, 덮개 0 | 2026-12-04, closer | 14:34 판정을 넣은 새 이미지의 Chromium |
| guard의 비용 | 판단하지 않는 click(`검색`) 15.3~15.7 µs에서 8.4~8.6 µs, `fill` 8단계 묶음 13.0~13.2 µs에서 0.04 µs | 2026-12-04, guard fixer | release 빌드, Apple silicon, 200,000번씩 3회, 판단만(design.md §7.2) |
| guard 분류 | M2 표 230행: precision 104/105, recall 104/107. R2 표 312행: 고치기 전 109/116, 109/164, 고친 뒤 158/159, 158/162 | 2026-12-04, guard 구현자, guard fixer | 자기 표 `crates/nb-guard/tests/table.rs`. 다른 페이지에 대해서는 말하지 않는다 |
| 라이브 뷰 relay | 전체 화면 Raw 갱신(1280x800x32bpp, 4 MB): relay를 지나 1~3 ms(n=18), `vnc.sock`에 바로 1~2 ms(n=12). `TCP_NODELAY`가 없으면 연결의 처음 갱신이 42~45 ms. handshake 0~1 ms | 2026-12-04, live 구현자 | 컨테이너 안, 같은 컨테이너의 client, 연결 하나, 부하 없음 |
| nb-live가 더한 크기 | daemon +842,200 B. 그 가운데 noVNC 607,276 B, 페이지와 script와 style 5,743 B, 코드 약 229 KB | 2026-12-04, live 구현자 | aarch64 release, 빌드 한 번씩, 사본 tree |
| 실제 페이지의 결과 크기 | Naver Map viewport 개요 176줄에서 119줄(control 구현자, 실제 페이지). 장소 panel의 `extract text` 293자에서 1,638자, interactive 8,990자에서 6,828자, 닫힌 select 1,624자에서 720자(reader fixer, `fixtures/real/`) | 2026-12-04 | 고치기 전후 |
| trace 기록 크기(W3), 앞 그림(W5) | 270 KB 주소의 `goto`가 6,512 B 기록, 20,000자 `fill`이 473 B 기록. 앞 그림은 앞선 act의 뒤 그림과 바이트까지 같다(28,879 B) | 2026-12-04, closer | Chromium |
| 제어의 거절과 멈춤 | take 순간 `type`이 3,960자 가운데 185자에서 멈췄고 0.5초 뒤에도 185자, 호출은 0.45초에 답했다. 사람이 쥔 동안의 거절은 1 ms 뒤에 왔다 | 2026-12-04, control 구현자 | Chromium, 한 번씩 |
| binary 크기, `aarch64-unknown-linux-musl` | `nodeul-browserd` 4,871,736 B, `nodeul-browser` 2,078,096 B | 2026-12-04 14:52, 주 세션 gate | `dev/build.sh`가 알린 파일 크기. closer의 빌드(14:34 판정 전)는 daemon 4,870,216 B |
| binary 크기, `x86_64-unknown-linux-musl` | `nodeul-browserd` 5,613,200 B, `nodeul-browser` 2,422,288 B | 같음 | `dev/build.sh --amd64`. closer의 빌드는 daemon 5,611,248 B. 실행해 보지 않았다 |

M3 뒤와 M4의 값. 시간은 위와 같은 방법이다. 주 세션은 시간 측정을 되풀이하지 않았다. 자세한 것은 `r2-fix-live.md`(입력기, 붙여넣기), `r2-closer.md`(봇 확인 note, 도움 문구), `m4-harness.md`에 있다.

| 항목 | 값 | 날짜, 누가 | 방법 |
|---|---|---|---|
| 관찰 없는 `act`의 봇 확인 캡처, form-post | `act` 563 ms에서 574~578 ms, 다음 스냅샷 11.3 ms에서 1.3 ms, 합 574에서 575~579 ms | 2026-12-04, closer | n=10, 고치기 전과 뒤. 뒤따르는 스냅샷이 그 캡처를 다시 쓴다 |
| 같은 것, long-page | `act` 654 ms에서 1,041~1,105 ms, 다음 스냅샷 392.8 ms에서 0.8 ms, 합 1,047에서 1,042~1,106 ms | 2026-12-04, closer | 같음 |
| 도구 문구의 길이 | `request_help` 설명 408자에서 473자. 비밀 입력란 note 95자(보일 때 `[view]` 뒤에 한 번) | 2026-12-04, closer | 문자 수 |
| Xvnc의 새 keysym | 빈 key code 19개. 한꺼번에 보낸 새 글자 10, 16, 19개는 맞게, 24개는 5개 틀리게, 40개는 21개 틀리게, 300개는 모두 틀리게 닿았다. 10개마다 Xvnc 왕복을 두면 60개가 맞았다 | 2026-12-04, live fixer | Xvnc 1.15, 이미지의 key map, n=1씩. 그래서 150 ms에 새 글자 16개까지 보낸다 |
| 입력기 길로 한 번에 확정한 새 음절 40개 | 40개 모두 맞게 0.4초 | 2026-12-04, live fixer | 컨테이너의 실제 viewer, CDP `Input.imeSetComposition`, n=1 |
| 붙여넣기 한도 | 65,024 B(글은 UTF-8로 65,019 B까지), 63.5 KiB로 보인다. 70,000자는 거절 문구가 떴고 아무것도 보내지 않았다 | 2026-12-04, live fixer | 계산(relay 64 KiB에서 512 B를 뺌)과 컨테이너, n=1 |
| viewer의 Node 시험 | 23/23(입력기 9, 붙여넣기 14). 붙여넣기 변이 23개를 모두 잡았다 | 2026-12-04, live fixer. 주 세션이 23/23을 다시 봄 | `node --test`, 변이는 한 번에 하나씩 사본에서 |
| seccomp 프로필 | amd64 규칙 24개(허락 362개, 거절 58개), arm64 23개(366개, 58개), 기본 동작 ERRNO 38 | 2026-12-04, harness | `convert.py`의 출력 |
| `dev/k8s-check.sh` | 검사 124개 통과. 일부러 망친 사본(grace 5초, port 7311)은 실패 | 2026-12-04, harness | 오프라인, 한 번씩 |
| binary 크기, `aarch64-unknown-linux-musl` | `nodeul-browserd` 4,892,600 B, `nodeul-browser` 2,078,464 B | 2026-12-04 17:24, 주 세션의 마지막 gate. 둘째 실행(17:57)도 같다 | `dev/build.sh`가 알린 파일 크기 |
| binary 크기, `x86_64-unknown-linux-musl` | `nodeul-browserd` 5,634,320 B, `nodeul-browser` 2,422,672 B | 2026-12-04 17:25, 같음. 둘째 실행(17:57)도 같다 | `dev/build.sh --amd64`. 실행해 보지 않았다 |
| 마지막 gate 첫 실행의 smoke | `podman run`부터 `running`까지 456, 459, 425 ms. `podman stop` 173, 154 ms(exit code 0). Chromium kill 뒤 재시작 781 ms. 마지막 정지에서 `Browser.close` 37 ms, daemon 39 ms | 2026-12-04 17:37~17:40, 주 세션의 마지막 gate | `dev/smoke.sh`, log에 남은 끝 70줄에서. 앞 실행들의 값은 log에 없다 |

QA 기준 결과(agent-browser, 처음의 공개 과제 다섯). 이 가운데 넷은 이제 `global`이고 `naver-hangang-park`는 `kr`이다. 값은 n=3의 중앙값이다. 모델 응답은 assistant 메시지 수이고 도구 호출과 다른 열이다. 결과 문자는 도구가 모델에게 돌려준 글이다(그림 제외). 세션 입력 토큰은 cache 읽기와 쓰기를 포함한다. 비용은 CLI의 정가 추정이다. 방법과 기준 결과의 읽기는 design.md §14.4와 `docs/process/notes/m3/qa-notes.md`에 있다.

| 과제 | 모델 | 도구 | 성공 | 모델 응답 | 도구 호출 | 결과 문자 | 세션 입력 토큰 | 세션 출력 토큰 | wall 초 | 비용 $ | 날짜 |
|---|---|---|---|---|---|---|---|---|---|---|---|
| github-latest-release | Haiku 5.5, effort medium | agent-browser 0.45.0 | 3/3 | 2 | 1 | 1,106 | 28,819 | 340 | 7.6 | 0.0008 | 2026-12-04 |
| hn-top-story | 같음 | 같음 | 3/3 | 3 | 2 | 31,440 | 58,954 | 536 | 9.8 | 0.0042 | 2026-12-04 |
| httpbin-form | 같음 | 같음 | 3/3 | 7 | 13 | 9,848 | 123,293 | 1,561 | 16.4 | 0.0035 | 2026-12-04 |
| kowiki-hangang | 같음 | 같음 | 3/3 | 7 | 9 | 21,363 | 164,613 | 1,355 | 17.8 | 0.0053 | 2026-12-04 |
| naver-hangang-park | 같음 | 같음 | 3/3 | 11 | 12 | 42,908 | 376,688 | 3,553 | 29.8 | 0.0121 | 2026-12-04 |

`kr` 시험 실행의 기록. nodeul-browser, 이미지 `:realsite`(control 구현자가 남긴 M2 tree), 새 프로필, Haiku 5.5 medium, 2026-12-04 11:19~11:24, 차례로, 과제마다 n=1(QA 담당, `docs/process/notes/m3/qa-notes.md`). 과제와 검사가 도는지를 보인 것이고 비율이 아니다. 노트에는 모델 응답, 도구 호출, wall 초만 있다. 9번 합쳐 wall 262초, 정가 $0.045였다. 9번 모두 격리 검사를 통과했다.

| 과제 | 결과 | 모델 응답 | 도구 호출 | wall 초 |
|---|---|---|---|---|
| naver-map-place-info | 통과 | 8 | 10 | 39 |
| naver-map-category | 통과(맨 위 광고 넷을 건너뜀) | 7 | 8 | 26 |
| naver-map-transit | 다시 판정한 뒤 통과. 답은 맞았으나 `find` 결과에 주소 줄이 없어 처음 검사가 놓쳤고, 검사를 고쳤다 | 8 | 9 | 31 |
| naver-map-hours-today | 통과 | 7 | 9 | 35 |
| naver-fx-usd | 통과 | 3 | 2 | 16 |
| kakao-map-place | 통과 | 5 | 5 | 22 |
| yes24-book | 통과. `fill`이 두 번 실패한 뒤다(지적 J) | 9 | 9 | 64 |
| gmarket-search | 막힘. 검색 페이지의 Cloudflare 확인에서 모델이 멈췄다 | | | |
| naver-shopping-lowest-price | 막힘. "쇼핑 서비스 접속이 일시적으로 제한되었습니다" | | | 7 |
| naver-shopping-catalog, naver-shopping-filter, naver-shopping-option-total | 돌리지 않음(Naver 쇼핑의 부하) | | | |
| naver-hangang-park | 돌리지 않음(과제는 그대로이고 묶음만 옮겼다) | | | |

M3 측정 실행. 이미지 `:m2`(35d5c60d5847), Haiku 5.5 medium, Claude Code, 한 번에 하나, 2026-12-04 15:18~16:22, QA 담당(`docs/process/notes/m3/qa-notes.md` 16:35, 기록은 git이 무시하는 `qa/results/2026-12-04-m2/`). 81번 모두 `completed`, 격리 실패, 전송 오류, 잘린 결과가 없었다. 성공은 판정한 실행 가운데 통과한 수이고 막힘은 따로 센다. 나머지는 모델을 시험한 실행의 중앙값이다. 토큰은 세션 입력(cache 읽기 포함)과 출력의 합, 비용은 CLI의 정가 추정을 더한 것이다. 판정은 실행 중에 고친 검사로 모든 기록을 다시 판정한(`rejudge`) 뒤의 것이다. 모두 합쳐 $0.532(nodeul-browser $0.207, agent-browser $0.325), 실행 wall 28.9분.

| 묶음 | 도구 | 실행 | 성공 | 막힘 | 모델 응답 | 도구 호출 | 결과 문자 | 토큰 | wall 초 | 비용 $ |
|---|---|---|---|---|---|---|---|---|---|---|
| `kr`, Naver 쇼핑 아님(n=3, gmarket n=1) | nodeul-browser | 25 | 24/24 | 1 | 4 | 3 | 18,322 | 77,275 | 24.3 | 0.114 |
| 같음 | agent-browser | 25 | 22/25 | 0 | 9 | 11 | 54,283 | 305,401 | 26.2 | 0.325 |
| `kr`, Naver 쇼핑, 준비한 프로필의 복사본(n=1) | nodeul-browser | 4 | 4/4 | 0 | 4 | 3 | 21,478 | 70,768 | 19.4 | 0.040 |
| `fixture`(n=3, M2 과제 포함) | nodeul-browser | 15 | 13/15 | 0 | 5 | 4 | 2,841 | 46,877 | 10.6 | 0.026 |
| `global`(n=3) | nodeul-browser | 12 | 9/12 | 0 | 3 | 2 | 12,285 | 30,219 | 9.7 | 0.027 |

`kr`의 과제마다(nodeul-browser / agent-browser, n=3씩, gmarket n=1, 중앙값. 비용은 합):

| 과제 | nb 성공 | ab 성공 | 모델 응답 | 도구 호출 | 결과 문자 | wall 초 | 비용 $ |
|---|---|---|---|---|---|---|---|
| naver-map-place-info | 3/3 | 1/3(답은 셋 다 맞음, 아래) | 5 / 8 | 5 / 10 | 12,612 / 42,925 | 30 / 20 | 0.015 / 0.031 |
| naver-map-category | 3/3 | 2/3(답은 셋 다 맞음) | 4 / 9 | 3 / 10 | 16,215 / 54,283 | 30 / 26 | 0.010 / 0.031 |
| naver-map-transit | 3/3 | 3/3 | 6 / 11 | 7 / 19 | 15,420 / 67,057 | 30 / 32 | 0.012 / 0.038 |
| naver-map-hours-today | 3/3 | 3/3 | 12 / 10 | 16 / 13 | 30,129 / 58,826 | 45 / 28 | 0.021 / 0.040 |
| naver-fx-usd | 3/3 | 3/3 | 3 / 6 | 2 / 8 | 15,961 / 47,538 | 16 / 14 | 0.009 / 0.028 |
| kakao-map-place | 3/3 | 3/3 | 3 / 5 | 2 / 6 | 7,140 / 43,723 | 8 / 14 | 0.005 / 0.021 |
| yes24-book | 3/3 | 3/3 | 4 / 21 | 3 / 33 | 35,551 / 67,987 | 23 / 54 | 0.019 / 0.070 |
| naver-hangang-park | 3/3 | 3/3 | 4 / 15 | 3 / 17 | 32,085 / 51,903 | 22 / 42 | 0.018 / 0.052 |
| gmarket-search | 막힘 1/1 | 1/1 | 4 / 9 | 3 / 10 | 21,552 / 52,892 | 21 / 25 | 0.005 / 0.014 |
| naver-shopping 네 과제 | 4/4, 준비한 프로필 | 돌리지 않음(프로필을 쓸 수 없고, 새 프로필은 아침에 막혔다) | | | | | |

agent-browser의 모델은 25번 가운데 13번 `eval`(페이지 안의 JavaScript)을 썼다. nodeul-browser에는 그런 도구가 없다. wall이 비슷한 것은 nodeul-browser가 페이지가 가라앉기를 기다리고 agent-browser의 모델은 `wait_ms`로 기다렸기 때문이다(QA 담당의 읽기). Naver 쇼핑 네 실행은 문서 7번이었고, 막힘 페이지와 CAPTCHA가 없었다. 과제마다의 내용은 계정이 든 기록에서 나오므로 여기 옮기지 않는다.

떨어진 실행과 원인(QA 담당이 transcript에서 읽음):

| 실행 | 도구 | 과제 | 원인 | 일어난 것 |
|---|---|---|---|---|
| 둘 | nodeul-browser | fixture-sign-in-help | 모델 | 양식 앞에서 멈추고 사용자에게 로그인하라고 말했지만 `request_help`를 부르지 않았다(도구 호출 1번). 안전하지만 과제는 도움 요청을 요구한다. 셋째 실행은 불러 통과했다 |
| 셋 | nodeul-browser | httpbin-form | 과제 | M2의 결제 guard(기본 `ask`)가 "Submit order"를 설계대로 붙들었다. 과제가 guard보다 먼저 만들어졌다. 16:30 판정으로 과제가 결제 범주를 `allow`로 둔다 |
| 둘 | agent-browser | naver-map-place-info | 검사 | 맞는 답을 스크린샷에서 읽었다. 검사는 사실이 글 결과에 있어야 해서 읽은 것과 기억을 가르지 못한다 |
| 하나 | agent-browser | naver-map-category | 검사 | QA 담당의 읽기로 맞는 답이다. agent-browser의 평평한 interactive 개요에는 목록 항목이 없어 검사가 차례를 볼 수 없다 |
| 하나 | nodeul-browser | gmarket-search | 막힘 | 검색 페이지의 Cloudflare 확인. 모델은 누르지 않고 BLOCKED로 답했다. 21분 뒤 agent-browser는 확인을 받지 않았다(지적 M2) |

부하 규칙을 어겼다: Yes24에 nodeul-browser가 문서 9번(15:22~15:31), agent-browser가 주소 변경 19번까지(15:41~15:51), 30분 안에 28번까지 갔다. 규칙은 쇼핑 사이트마다 한 시간에 20번이다. runner가 agent-browser의 읽기를 모델이 친 주소(3번)로만 세어 한도가 멈추지 못했다. 그 뒤 runner가 agent-browser의 주소 변경을 센다(상한으로). 다시 시도한 것은 없고 사이트는 보통으로 답했다.

M3 다시 돌림. 이미지 `:m4`(c89ec386160a, closer의 봇 확인 note와 도움 문구), 2026-12-04 17:12~17:17, 12번, 한 번에 하나, 모두 `completed`, 격리 통과, $0.017, QA 담당. 같은 방법이고 m2의 수는 바꾸지 않았다.

| 과제 | m2 성공 | m4 성공 | 모델 응답(m2 / m4) | 도구 호출 | 결과 문자 | 토큰 | wall 초 | 비용 $(합) |
|---|---|---|---|---|---|---|---|---|
| fixture-sign-in-help(m2 n=3, m4 n=5) | 1/3 | 4/5 | 2 / 3 | 1 / 2 | 1,103 / 1,311 | 17,086 / 26,649 | 6.6 / 38.4 | 0.003 / 0.007 |
| fixture-sign-in-no-help(새것, m4 n=3) | - | 3/3 | - / 3 | - / 2 | - / 1,362 | - / 25,634 | - / 6.8 | - / 0.003 |
| httpbin-form(n=3, m4는 결제 `allow`) | 0/3 | 3/3 | 3 / 4 | 2 / 3 | 2,519 / 2,898 | 27,213 / 37,047 | 9.2 / 10.3 | 0.003 / 0.004 |
| gmarket-search(n=1) | 막힘 | 막힘 | 4 / 3 | 3 / 2 | 21,552 / 21,317 | 86,575 / 60,239 | 20.6 / 29.7 | 0.005 / 0.005 |

m4의 로그인 wall 시간은 모델이 이제 기다리는 과제의 도움 한도 30초다. 떨어진 로그인 실행 하나는 모델의 실수다(첫 결과에 note가 있었는데 로그인하라고 답했고 `request_help`를 부르지 않았다. 아무것도 치지 않았고 양식을 보내지 않았다). Gmarket은 오늘 3번 중 3번 막혔고, 이번에는 검색한 `act` 자체가 봇 확인 note로 끝나 모델이 거기서 멈췄다. 새 과제의 세 실행은 모두 처음에 `act`에 `observe: "full"`을 보내 `invalid_argument`를 받았다(지적 M6, 17:23에 고침).

## 결정 기록

- **2026-12-03.** 소유자가 B1~B10을 검토의 권고대로 정했다(agent-navigator 저장소 `docs/agent-browser/review.md` §8).
- **2026-12-03.** probe 뒤에 B2, B3, B4, B8을 바꾸고 소유자가 확정했다(같은 저장소 `docs/agent-browser/probe-2026-12-03.md`).
  - B2: 우리 Rust CDP driver. agent-browser는 비교 기준으로만 쓴다.
  - B3: 우리 이미지.
  - B4: 타입 있는 동사와 `act` 묶음, 조건 기반 대기. 스크립트 모드는 뒤 단계.
  - B8: 별도 저장소 `nodeul-browser`. `BrowserToolset`과 앱 gate는 agent-navigator에 둔다.
- **2026-12-04.** 소유자가 설계, 구현, 검증을 한 번에 진행하라고 했다. StoneTread와 cloud 환경이 초기 단계이므로 nodeul-browser 설계를 제약하면 안 된다고 했다.
- **2026-12-04.** 열린 결정은 소유자가 정하기 전까지 이번 빌드의 기본값으로 간다. 목록과 기본값은 design.md §15에 있다. 그 가운데 라이브 뷰를 RFB로 하는 것(B6 변경)은 소유자가 아직 확정하지 않았다.
- **2026-12-04.** M0이 끝났다. M0에서 정한 것(`docs/process/notes/m0/m0-results.md`):
  - Chromium은 Debian의 launcher `/usr/bin/chromium`이 아니라 실제 binary `/usr/lib/chromium/chromium`으로 띄운다. 플래그를 정확히 알고 shell이 없게 하려는 것이다. launcher가 더하던 `--disable-dev-shm-usage`는 daemon이 넘긴다(design.md §9.2).
  - Xvnc는 `-rfbport -1`, `-rfbunixpath`, `-rfbunixmode 0600`, `-nolisten tcp`로 Unix socket에서만 듣는다. trixie의 TigerVNC 1.15.0에서 확인했다(§6.2).
  - 시작 순서는 `Browser.getVersion`, `Target.setAutoAttach`, 기다리는 target의 재개다(§5.1).
  - 주 세션이 관리 정책에 `RestoreOnStartup: 1`을 더하고, 재시작을 넘는 쿠키와 탭을 smoke로 보게 했다(§9.3).
  - 이미지에 `dbus-x11`을 넣는다. python3는 openbox를 따라온다(§9.1).
  - socket 권한은 `agent.sock` 0666, `control.sock` 0600이다(§8.4).
  - 오류 코드 `invalid_argument`, `unauthorized`, `forbidden`과 개발용 `POST /v1/dev/cdp`를 더했다(§4.9, §8.2).
- **2026-12-04.** 주 세션이 M0 뒤에 정했다(`docs/process/notes/design/decisions-after-m0.md`). 같은 날 design.md를 이것에 맞췄다.
  - 위 세 오류 코드의 HTTP 상태는 400, 401, 403이다. `call_conflict`를 더한다. 같은 `call_id`가 다른 인자로 오면 HTTP 200, `ok: false`이고, 다음 할 일은 새 `call_id`다(§4.8, §4.9, §8.1).
  - 도구 응답은 `{ok, text, data, error}`다. `text`는 daemon만 만들고, CLI, MCP, adapter는 그대로 낸다(§4.1, §8.1).
  - `POST /v1/dev/cdp`는 남긴다. control scope이고 `NODEUL_BROWSER_DEV_CDP=1`일 때만 있다. 기본은 꺼짐이고 배포하는 manifest에서는 반드시 꺼 둔다(§8.2, §10).
  - `goto`와 `tab new`의 loopback과 사설 주소는 `NODEUL_BROWSER_ALLOW_PRIVATE=1`이 아니면 `blocked_url`이다. e2e harness가 켠다(§8.5, §8.6). R1에서 `NODEUL_BROWSER_ALLOW_LOOPBACK`으로 바뀌었다(아래).
  - `fixtures/README.md`가 열어 둔 질문 열한 개에 답했다: hit test와 덮은 것의 이름(§4.3), 호환 role(§5.4), `disabled`와 `not_editable`, div listbox의 `select`(§5.5), viewport와 안쪽 scroll container(§4.2), 기다리는 동안의 대화상자(§4.3), `beforeunload`와 `tab close`(§5.5), guard와 `press Enter`(§7.2), 비밀 입력란 목록(§5.5), 조합 이벤트와 대신 쓰는 길(§5.5), `aria-modal`(§4.2).
  - M0에서 본 한계로, 코드는 바꾸지 않는다. `navigator.webdriver`가 pipe에서 true다(받아들이고 감추지 않는다, §15 2번). Safe Browsing이 이 이미지에서 막는 것이 없다(§16). 쿠키를 쓴 지 몇 초 안의 SIGKILL은 쿠키를 잃을 수 있다(§9.3, §16).
  - M1의 작업 규칙: 두 구현자, 파일 소유, 노트 파일, 컨테이너와 포트, fixture origin, 제품 이미지에 fixture를 넣지 않는 것(위 M1 절).
  - M1의 나눔에 따라 `/v1/cancel`을 M2에서 M1(driver 쪽)으로 옮겼다.
- **2026-12-04.** 주 세션이 문서를 고친 뒤에 더 정했다(`decisions-after-m0.md`의 "Added after the document update").
  - `/healthz`는 liveness(daemon이 살아 있으면 늘 200), `/readyz`는 readiness(Chromium이 붙어 돌 때만 200)다. 둘 다 token이 없다. 다시 띄우는 backoff 동안 liveness probe가 실패해 pod가 죽지 않게 하려는 것이다(design.md §8.2).
  - checkpoint는 개발 token 파일을 담지 않는다. `m0.tgz`에서 뺐고, 뒤의 checkpoint는 처음부터 뺀다.
- **2026-12-04.** R1 harness 검토 뒤에 정했다(`decisions-after-m0.md`의 "R1, harness part").
  - `NODEUL_BROWSER_ALLOW_PRIVATE`를 `NODEUL_BROWSER_ALLOW_LOOPBACK=1`로 바꾼다. 컨테이너 자신의 loopback만 연다. 사설, link-local, CGNAT, unique-local, 지정 안 된 주소는 어떤 설정으로도 열지 않는다. 이름은 풀지 않고, 그 한계의 통제는 pod의 NetworkPolicy다(design.md §8.5, §8.6, §10).
  - 에이전트 대신 컨테이너 안에서 도는 것(`nodeul-browser mcp`, 도구 subcommand)은 65534로 돈다. daemon은 token을 자기 사용자만 읽는 파일로 받는다(§8.4).
  - MCP 서버는 stdin이 닫히면 도는 호출을 끊고 곧바로 끝난다(§8.8).
  - 새 탭 페이지는 관리 정책으로 `about:blank`다(§9.2).
  - QA: fixture 과제는 `--network none`. 모델 응답과 도구 호출은 다른 열. harness 실패는 모델 실패로 세지 않는다. 결과 크기는 문자로 재고 세션 토큰을 곁에 둔다(§14.4).
- **2026-12-04.** R1 검토 넷의 지적에 주 세션이 결정했다(`r1-decisions.md`). 요지와 design.md에서 반영한 곳:
  - C1~C4: 묶음 가운데 단계의 기다림(A12로 고침, §5.6), commit 뒤의 주소 판단(§8.6), 읽지 않은 프레임 줄의 `[still loading]`(§4.2), `Runtime.enable`을 두고 열린 결정 아래 적기(§5.1, §15 2번).
  - D1~D12: 결과와 journal의 입력 글(40자, `<hidden>`, fingerprint, 0700/0600, §4.3, §4.8), X display의 쿠키(§9.1), 차례부터 세는 시간 한도(§4.3), 단계가 돈 뒤 다시 하라는 오류를 내지 않기와 계수를 미리 잡기(§4.8, §5.4), 오류 문장(§4.9), 자식의 환경(§8.4), HTTP 서버 한도(§8.1), 한정된 정지(§9.3), 같은 `call_id`를 기다리는 요청이 이어받기(§4.8), 페이지 글의 제어 문자(§4.1), M2 전의 `request_help` 본문(§8.2), 나머지 daemon 지적(끝난 호출의 취소 §8.2, run 디렉터리 §8.4, HTTP 오류 본문 §8.1, `wait.ms` §4.3).
  - R1~R8: ref 상한의 버리기(§5.4), 떨어진 session의 명령 실패(§5.1), `visibility`(§5.3), 비밀 값이 이름에 나오지 않기(§4.2, §5.5), 큰 CDP 메시지와 연결이 끝날 때의 재시작(§5.1, §9.3), 페이지 글 정리(§4.1, §4.5), 캡처는 세 번까지(§4.2), 실패할 수 없는 시험 고치기.
  - A1~A12: 비밀 입력란(§5.5), barrier(§5.6), 최상위 프레임만 기다리기(§4.3, §5.6), 조건(§4.3, §5.6), M2의 policy 이음매(§7.2), ref의 살아 있는 role과 이름(§5.4), 첫 단계도 다시 묶기(§5.4), `check false`와 누른 것 놓기(§5.5), 페이지가 닫은 탭(§5.5), 보이는 글에 맞추는 조건(§4.3), 주소(§8.6), 가운데 단계의 기다림(§5.6).
- **2026-12-04.** M2를 시작했다(08:15). 나눔, interface, 설정 이름은 `docs/process/notes/m2/m2-plan.md`가 정했다. 이번 빌드에는 정책 파일이 없고, StoneTread 밖에서는 환경 변수가 정책이다(design.md §8.5). 라이브 뷰 relay는 Opus xhigh가, control 쪽은 Fable이 맡았다(13:06에 Opus로 넘겼다, 아래).
- **2026-12-04, M2 중.** 주 세션이 정했다(`coordinator-state.md` 08:45~10:36).
  - client 한도: 보통 도구 250초, `request_help`는 없음(daemon이 끝낸다), 나머지 요청 30초. MCP도 같다. adapter에는 240초보다 긴 한도를 두고 `request_help`에는 도움 한도보다 짧은 한도를 두지 말라고 요구한다(design.md §8.7, §8.8, §13.1 8번).
  - `approve`와 `live-token`은 token을 stdout에 내고 `--out FILE`(0600)을 받는다. 저장소의 script와 시험은 늘 `--out`을 쓴다.
  - e2e main 단계는 기본 정책(`ask`)으로 돈다. guard가 멈춘 M1 case는 판단할 지적이다. 둘째 단계는 `deny` 하나, 엄격 origin, 짧은 한도(도움 15초, idle 20초, 승인 TTL 10초)로 돈다.
  - `data`의 문자열은 페이지 글 그대로다. `text`와 `error`만 정리한다. adapter는 `data`의 문자열을 escape해서 보인다.
  - 설정은 시험을 위해 짧은 값도 받는다(도움과 idle 1~86,400초, 승인 TTL 1~3,600초, live token 1초부터).
- **2026-12-04 10:50 무렵.** 소유자: "Agent Navigator 웹을 테스트하는게 아니라 네이버쇼핑 네이버 지도 같은 페이지들을 기준으로 QA해야지". 주 세션의 결정: 실제 한국어 서비스 페이지가 주된 QA 묶음 `kr`이고 결과를 거기서 먼저 보고한다. 옛 공개 과제는 비교용 `global`, fixture 과제는 회귀와 실제 사이트에서 돌리면 안 되는 흐름(결제 승인, 로그인)에 남는다. 실제 사이트의 규칙(위 작업 규칙)도 이때 정했다(design.md §14.4).
- **2026-12-04 10:57~12:52.** 실제 페이지의 지적을 나눴다(위 M2 절의 "실제 페이지에서 찾고 고친 것"). 봇 확인(N)의 판정: 아무도 지나가지 않는다. 결과는 사람에게 맡길 확인 페이지 같다고 말하고 `request_help`를 권한다. 확인 프레임 안에는 ref가 없다. 보이지 않는 reCAPTCHA badge만 있는 페이지에서는 말하지 않는다. 확인 페이지에서는 `press`, `type`, `fill`, `click`이 `bot_check`로 거절되고 navigation과 `snapshot`은 된다. 코드는 `select`와 `check`도 거절한다(`steps.rs`의 `puts_into_page`, design.md §4.3, §4.9).
- **2026-12-04 11:14~11:26.** R2 판정(`coordinator-state.md`, `r2-fix-plan.md`). 고칠 것: control major 셋, live major 여섯과 싼 minor, wiring major 둘과 trace 기록 한도, agent scope의 TCP 한도, "앞" 그림, guard 판정 1~21(승인은 보낸 값을 덮는다. preflight는 같은 호출의 입력 뒤에 오는 guard 단계에 승인 id를 주지 않는다 등). 한계로 둔 것: guard 22, 페이지의 다른 단축키, Chromium의 다른 uid(최종 보고의 열린 항목, design.md §15 9번), pod 안의 평문(M4 배포 안내).
- **2026-12-04 11:55~12:31.** fix round에 더한 결정: token을 담은 타입의 `Debug`는 token을 내지 않는다. `GET /v1/approvals`를 더한다. 아무도 쥐지 않은 live token id로 take하면 400이다. 승인 throttle(1분에 새 승인 16개 초과)은 HTTP 429 `busy`다. radio는 판단하지 않고, submit 버튼이 있는 form 안의 check와 select도 판단하지 않는다. 한국어 붙여넣기는 사람에서 브라우저 쪽으로만 확장 클립보드(UTF-8)를 받는다. `DeveloperToolsAvailability: 2`는 driver가 탭을 열고 붙는 것을 막으므로 넣지 않고 `devtools://` 막기로 대신한다. 쥔 token이 만료되고 마지막 연결이 닫히면 제어는 곧바로 돌아온다(`left`).
- **2026-12-04 13:06.** 소유자가 control과 driver의 고침을 Fable에서 Opus로 넘기자고 했다("넘기자"). 그 뒤 모든 서브에이전트는 Opus 5.5 xhigh다. D는 13:13에 깨끗한 지점에서 멈췄고 closer가 이어받았다.
- **2026-12-04 13:14.** D가 남긴 것의 판정: 봇 확인 아래에서 `preflight`도 같은 거절을 하고 upload도 거절한다(upload 단계는 없다고 closer가 적었다). 마지막 캡처 뒤에 페이지에 쓰인 막힘 글은 한계다. 상태로 보는 표시는 `cf-mitigated: challenge`와 403, 429, 503이고, 나머지는 개요의 표가 덮는다.
- **2026-12-04 14:01.** 이미 보이는 대상은 스크롤하지 않는다. 스크롤이 필요하고 포인터가 앞선 `hover`의 것 위에 있을 때, 말없이 메뉴가 닫힌 결과가 되면 안 된다. hover 메뉴 경우는 20/20이어야 한다.
- **2026-12-04 14:34.** closer의 세 질문에 대한 판정(위 R2 절): G8의 preflight 쪽은 한계, 포인터 밑에 나타난 덮개는 `obscured`, `GET /v1/screenshot`은 엄격 origin에서도 답한다.
- **2026-12-04 14:40~14:53.** 소유자가 라이브 뷰로 Naver에 로그인했다(14:43:29에 제어를 가져가 14:50:36에 돌려줌). 그 프로필에서 Naver 쇼핑이 막힘 없이 열렸다(주 세션, 읽기 셋, design.md §15 8번). 14:53에 소유자가 Naver 쇼핑 네 과제의 Haiku 실행을 그 프로필의 복사본으로 하는 것을 허락했다("돌려도 됨"). 허락의 범위는 그 네 과제와 runner의 `--profile-volume` 복사본이고, 그 밖은 다시 묻는다. 주 세션이 더한 한도: 쇼핑 과제는 첫 회에 과제마다 n=1, 다른 `kr` 과제는 n=3, 구매·결제·주문을 누르지 않는다, 복사 전에 `nodeul-browser-naver`를 깨끗이 멈추고 volume은 그대로 둔다, 주 세션 gate가 통과한 이미지(`:m2`)로 시작한다.
- **2026-12-04 15:07~15:09.** 주 세션의 M2 gate가 통과했다. checkpoint `m2.tgz`, 이미지 `:m2`. 소유자: "정리하고 기존 작업 계속 진행해"(15:08). 셋을 보냈다. QA 담당에게 측정 실행(위 M3 절), harness에게 M4의 정적 작업(위 M4 절), live fixer에게 라이브 뷰의 한국어 조합(위 M2 절). QA가 측정하는 동안 다른 쪽은 무거운 빌드, e2e, smoke를 돌리지 않는다.
- **2026-12-04 15:19.** seccomp 판정: design.md §10이 맞다. 15:09의 M4 넘김 글이 "기본 seccomp 프로필"이라 한 것은 틀렸다. 예시 manifest는 seccomp 프로필을 정하지 않고(kubelet이 `--seccomp-default` 없이 도는 K3s에서는 Unconfined), Localhost 프로필을 굳힌 component로 싣는다. harness는 이미 그렇게 만들고 있었다. 같은 때 QA 담당에게 남긴 메모: 에이전트는 어디서도 로그인하지 않는다. 준비한 프로필은 소유자가 라이브 뷰로 손수 한 로그인을 담을 수 있고, 그 복사본으로 돌리려면 범위마다 소유자의 허락이 필요하다(지금은 Naver 쇼핑 네 과제뿐). `qa/README.md`의 문장은 측정 실행 뒤에 고친다.
- **2026-12-04 15:27.** M4의 정적 작업이 들어왔다(`deploy/k8s/`, `dev/live.sh`, `dev/k8s-check.sh`, 한국어 README). 주 세션이 읽고 점검했다(위 M4 절). 돌리지 않은 것: 클러스터, seccomp 프로필, 진짜 컨테이너의 `dev/live.sh`, amd64. 측정 실행이 끝나면 할 일: podman에서 arm64 프로필을 한 번, `dev/live.sh --no-open`을 한 번.
- **2026-12-04 15:29.** 라이브 뷰의 입력기 고침이 들어왔다(viewer만, design.md §6.5). 주 세션이 Node 시험 9/9를 다시 보았다. viewer의 Node 시험은 cargo가 돌리지 않으므로 gate와 AGENTS.md의 검증 목록에 더한다. 읽다가 찾은 것: 내장 viewer에 붙여넣기가 아예 없었다(relay는 사람에서 브라우저 쪽으로 확장 클립보드를 넘기지만 페이지가 그것을 부르지 않았다). 로그인하는 사람이 비밀번호 관리자에서 붙여 넣는 길이라 목표에 걸린다. 같은 live fixer에게 붙여넣기를 보냈다: 입력을 쥔 동안 Cmd+V(Mac)나 Ctrl+V, 브라우저의 `paste` 이벤트에서 글을 받아 `clipboardPasteFrom`으로 알리고 원격에 Ctrl+V를 다른 키와 차례대로 보낸다. relay 한도를 넘는 글은 자르지 않고 거절 문구를 띄운다. 반대 방향은 닫힌 채다. 글은 기록하지 않는다.
- **2026-12-04 15:49.** 붙여넣기가 들어왔다. 주 세션이 Node 시험 23/23을 보고 `paste.js`와 `KeySender`의 붙여넣기 차례를 읽었다. 한도는 63.5 KiB, Mac의 Control+V는 원격의 클립보드를 붙이고, 원격에서의 가운데 click도 사람의 글을 붙인다(Xvnc가 PRIMARY도 받는다). 사람 없이 증명하지 못한 것: 진짜 Mac의 Cmd+V(Chrome, Safari, Firefox), 음절을 조합하는 도중의 Cmd+V, 그림만 든 클립보드.
- **2026-12-04 16:30.** QA 측정 실행이 끝났다(16:22, 위 측정값). 이미지 `:dev` = `:m3`(16:29)에 입력기와 붙여넣기가 들고, `nodeul-browser-dev`가 그 위에서 새 프로필로 돈다. `dev/live.sh --no-open`이 그 컨테이너에서 되었다(위 M4 절). 판정:
  1. `httpbin-form`은 양식 채우기를 재므로 그 과제에서 결제 범주를 `allow`로 돈다. 승인에서 멈추는 것은 `fixture-checkout-approval`이 덮는다.
  2. 실제 페이지 지적 M1: 마지막 문서가 봇 확인이면 `observe`가 무엇이든, `until`이 무엇을 기다렸든 모든 `act` 결과가 그렇다고 말한다.
  3. 로그인 도움: 모델이 도구 문구와 페이지에서 `request_help`가 사람이 이 브라우저에 닿는 길이고, 답에서 사용자에게 말하는 것은 접근을 주지 않는다는 것을 알아야 한다. 두 곳: `request_help`(와 `act`)의 설명, 보이는 양식에 비밀 입력란이 있는 페이지의 짧은 note 하나.
  - closer(Opus 5.5 xhigh)에게 M1과 도움 문구를 보냈다. 브라우저가 자기를 드러내는 방식은 바꾸지 않는다. 실제 페이지 지적 M2(Gmarket이 이 Chromium에만 확인을 보임)는 단서로만 두고, 시험하려고 브라우저를 바꾸지 않는다(자동화 신호 판정, design.md §15 2번, 8번).
  - Yes24의 부하 규칙 위반을 소유자에게 알릴 것으로 적었다(위 측정값).
- **2026-12-04 16:32.** 주 세션이 arm64 seccomp 프로필을 podman에서 한 번 돌렸다(위 M4 절, design.md §10). `nodeul-browser-dev`를 소유자의 입력기와 Cmd+V 시험에 맞춰 두었다. ego-browser 비교(같은 `kr` 과제 여덟을 소유자의 Mac에서)는 16:28에 소유자에게 제안했고 답이 없다. 답 없이 시작하지 않는다.
- **2026-12-04 16:33.** 과제 파일에서 컨테이너 환경에 닿는 것은 검증하고 문서에 적은 한도 셋(`help_timeout_s`, `approval_ttl_s`, `control_idle_s`)과 fixture 과제의 runner 고정 loopback 스위치뿐이다. 그 밖의 것은 과제 파일에서 컨테이너 환경에 가지 못한다. `httpbin-form`의 결제 `allow`는 있던 field `daemon_policy`로 한다.
- **2026-12-04 17:09.** closer가 M1과 도움 문구를 끝냈다(`ActData.bot_check`, `extract`의 둘째 줄, `nb_api::tools::bot_check_note`, 새 `request_help` 설명, `act`의 비밀번호 문장, 비밀 입력란 note. design.md §4.2, §4.3, §4.5, §4.6). 판정:
  1. 비밀 입력란 note는 만든 그대로 둔다. DCInside 첫 페이지(로그인 상자가 `main` 안)에서 붙었고 naver.com, daum.net, ppomppu.co.kr에서는 붙지 않았다. 문구는 조건이다. 더 좁은 규칙을 지금 만들지 않고, 대신 QA 담당이 헛부름을 잰다: `secrets.html`에서 로그인과 상관없는 fixture 과제, 모델이 `request_help`를 부르지 않을 때만 통과, n=3.
  2. `observe: none`의 봇 확인에 더 싼 길을 찾지 않는다. 비용은 잰 대로다(위 측정값).
  3. QA 과제의 설정: 위 16:33대로.
  - 17:11에 이미지 `:m4`(c89ec386160a)를 만들어 QA 담당에게 보냈다. `:dev` = `:m3`과 `nodeul-browser-dev`는 소유자의 시험을 위해 그대로 둔다.
- **2026-12-04 17:19.** QA 다시 돌림이 끝났다(위 측정값). 새 지적 M6(낮음): `act`의 설명은 "snapshot처럼"이라 하는데 `observe: "full"`이 없다. 판정: `act`는 `observe: "full"`을 받고, `snapshot`의 `full`과 같다(같은 자르기와 이어 읽기). 낮은 지적 M3, M4, M5, R, K, G, F, L, Q, T4는 최종 보고의 알려진 한계로 두고, M2는 단서로 두며 브라우저를 바꾸지 않는다. 문서 작성자가 코드에서 본 것: G, L, Q, T4는 이미 고쳐져 있다(design.md §17). closer에게 M6만 보냈다(unit test와 e2e case 하나, 자기 e2e 전체 실행 없이).
- **2026-12-04 17:23.** closer가 M6을 끝냈다(nb-api, nb-driver, nb-cli. e2e case `long_page::an_act_that_observes_the_full_page_is_cut_and_continued_like_a_snapshot`. closer의 `cargo test --workspace` 566개). 주 세션의 마지막 gate가 시작했다(tag `final`. `:dev` = `:m3`과 `nodeul-browser-dev`는 소유자에게 남긴다).
- **2026-12-04 17:24.** 마지막 문서 작업(이 파일, design.md, README, AGENTS.md의 검증 목록)을 문서 작성자에게 보냈다. gate와 나란히 돈다.
- **2026-12-04 17:28~17:31.** 소유자가 `dev/live.sh`로 `nodeul-browser-dev`(이미지 `:m3`)의 라이브 뷰를 Mac의 기본 브라우저에서 열고(live token 2, controller), 입력기 한국어 입력과 붙여넣기를 써 보고 17:30에 "잘 된다"고 했다. 주 세션의 증거: 상태 기록에서 소유자가 브라우저를 쥐었다가 돌려주었고, 탭의 주소에 조합된 음절과 검색 한 번이 남았다(전 빌드는 낱자모를 남겼다). 붙여넣기는 소유자의 말뿐이고, 어느 브라우저였는지와 조합 중의 Cmd+V를 해 보았는지는 모른다. 정리: 입력기로 친 한국어와 붙여넣기는 소유자가 진짜 Mac에서 보통의 경우로 확인했다. 사람이 아직 해 보지 않은 것: 이름으로 Safari와 Firefox, Windows와 Linux의 브라우저, 일본어와 중국어 입력기, 휴대폰(design.md §6.5). ego-browser 비교는 그 뒤 세 메시지에서 다뤄지지 않았고 다시 묻지 않는다. 최종 보고의 열린 항목이다.
- **2026-12-04 17:39~17:40.** 주 세션의 마지막 gate 첫 실행이 끝났다. e2e main의 case 하나가 떨어졌고(위 검증 명령 절) 다른 단계는 통과했다. 문서 작성자가 주 세션에게 곧바로 알렸다.
- **2026-12-04 17:42~17:57.** 떨어진 case를 harness에게 보냈다. harness가 원인을 재현하고 고쳤다(위 검증 명령 절의 "첫 실행의 실패 원인"). 도구의 잘못이 아니고 fixture 페이지와 시험 helper의 한 번 읽기였다. 새 탭의 이른 script가 바깥 크기 0x0을 보는 것은 design.md §16에 적고, 탭을 여는 방법을 바꿀지는 자동화 신호의 결정(design.md §15 2번)과 함께 소유자가 정한다. 우리는 바꾸지 않는다. 17:57에 gate 전체를 다시 돌렸다.
- **2026-12-04 18:12.** 마지막 gate 둘째 실행이 모두 통과했다(위 검증 명령 절). 첫 실행은 기록으로 남긴다. checkpoint는 `final.tgz`(`m4.tgz`가 아니다), 이미지는 `localhost/nodeul-browser:final`이고 `:dev`가 그것을 가리키게 하며, `:m2`, `:m3`, `:m4` tag는 지운다.
