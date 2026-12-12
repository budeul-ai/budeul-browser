# budeul-browser 설계

이 문서는 budeul-browser 구현의 계약이고 자세한 참조다(2026-12-04). 도구의 계약, 규칙, 그리고 [결정] 표시로 남긴 결정과 그 이유를 담는다. 구현은 이 문서와 대조하고, 계약을 바꿔야 하면 이 문서를 먼저 고친다. 최종 구조, 의도, 안전, 잰 성능을 짧게 본 그림은 [아키텍처](architecture.md)에 있다. 만든 과정(계획, 단계별 노트, 검토와 고친 기록, 잰 값 전체, 결정이 나온 경위)은 [과정 문서](process/README.md)에 있다.

배경은 agent-navigator 저장소의 두 문서다. `docs/agent-browser/review.md`(이하 "검토")가 업계 조사와 결정 B1~B10을, `docs/agent-browser/probe-2026-12-03.md`(이하 "probe")가 2026-12-03의 측정을 담는다.

## 표기

- 라벨 없이 출처를 단 문장은 확인한 사실이다. 소스나 문서를 직접 읽었거나 probe에서 잰 것이다. 출처의 줄임말(`[CR]`, `[AB]` 등)은 §17에 있다.
- **[결정]** 이 설계의 선택이다. 이유와 근거를 함께 적는다. **[결정, 2026-12-04]**처럼 날짜가 붙은 것은 그날 정했거나 받아들인 것이다. 결정이 나온 경위는 과정 문서에 있다.
- **[목표]** 아직 재지 않은 목표치다. 잰 값이 아니다.
- **[위험]** 알고 있는 위험이다. 확인 방법과 시점은 §16에 있다.
- **[미확인]** 소스를 읽었지만 실행해서 확인하지 않았거나, 확인하지 못한 것이다.
- **[열림]** 소유자가 정할 질문이다. 이번 빌드는 §15의 기본값으로 간다.
- **[해석]** 설계의 바탕이 정하지 않았거나 서로 어긋난 곳에서 이 문서가 고른 읽기다. 구현은 이 읽기를 따른다.
- **[추론]** 이 문서가 근거에서 끌어낸 결론이다. **[벤더]**는 이득을 보는 쪽이 낸 수치다.
- n은 같은 조건에서 잰 횟수다.

## 1. 한눈에

budeul-browser의 서버 모드는 에이전트 인스턴스마다 하나씩 뜨는 브라우저 컨테이너와 그 안의 daemon, CLI로 구성된다. Rust daemon `budeul-browserd`가 headful Chromium을 띄우고 DevTools pipe로 혼자 조종한다. 모델은 다섯 도구로 페이지를 텍스트로 읽고, 여러 단계를 한 호출에 실행하고, 그 결과와 다음 관찰을 한 번에 받는다. 사람은 같은 화면을 라이브 뷰로 보고, 제어권을 넘겨받아 로그인, 2단계 인증, 결제 확인을 직접 한다. 데스크톱 모드에서는 Budeul 전용 Chromium 창을 호스트에서 직접 연다(§3.4).

목표는 Agent Navigator의 에이전트가 Naver, Kakao, Instagram 로그인을 유지한 채 결제 버튼까지 사람처럼, 빠르게 쓰는 것이다. 빠르다는 것은 모델 턴이 먼저, 토큰이 다음, 밀리초가 마지막이라는 뜻이다.

모양을 정하는 결정:

1. 인스턴스마다 pod 하나, 그 안에 컨테이너 하나. daemon이 X 서버(Xvnc), 창 관리자(openbox), Chromium을 직접 띄운다. 프로필은 volume의 `/data/profile`에 있다. (§3)
2. 우리 Rust CDP driver. Chromium을 `--remote-debugging-pipe`로 띄우고 daemon이 유일한 CDP client다. CDP TCP 포트와 CDP crate는 쓰지 않는다. (§5)
3. 모델이 쓰는 도구는 `snapshot`, `act`, `find`, `extract`, `request_help` 다섯이다. 결과는 모델에게 쓰는 평문이고, 모델은 스크린샷을 받지 않는다. (§4)
4. `act`는 1~20단계를 실행하고, 조건이 맞을 때까지 기다리고, 다음 관찰을 같은 결과에 담는다. 실패한 단계에서 멈추고, 실행하지 않은 단계를 그렇다고 적는다. (§4)
5. 스냅샷은 모든 프레임의 접근성 트리로 만든다. 기본은 viewport 범위와 20,000자 상한이다. 화면 밖은 `find`와 `extract`로 닿는다. 비밀 입력란의 값은 결과에 나오지 않는다. (§4, §5)
6. ref는 문서에 묶이고, 문서가 바뀌면 소리 내어 실패한다. 행동이 navigation을 일으켰는지는 행동마다 여는 barrier로 안다. (§5)
7. 제어권 상태 기계(AGENT, HELP_REQUESTED, HUMAN, PAUSED)가 에이전트 입력과 사람 입력을 가른다. 라이브 뷰는 X display 전체를 RFB로 보낸다. 이 라이브 뷰 방식은 소유자가 아직 확정하지 않았다. (§6)
8. daemon은 페이지 사실을 내고, 정책은 밖에서 정한다. daemon은 승인 token이 그 페이지, 그 대상, 양식이 보내는 값과 맞을 때만 누른다. 에이전트는 비밀번호, 일회용 코드, 카드 입력란에 쓰지 못하고, 봇 확인과 차단 페이지에 입력하지 못한다. 그런 것은 사람이 라이브 뷰로 한다. (§4.2, §7)
9. 권한 범위(scope)는 둘이다. agent scope는 다섯 도구만 부른다. 승인, 제어권 가져오기, 라이브 뷰, trace는 control scope만 한다. 사람 한 명의 라이브 뷰에는 control scope가 만드는 짧은 live token을 쓴다. (§6.4, §8)
10. 브라우저는 독립 실행할 수 있다. 서버 모드에서는 Pod 밖의 MCP 클라이언트가 인증 후 같은 브라우저를 사용할 수 있도록 Streamable HTTP를 제공한다. (§3.5, §8.8)

## 2. 목표, 범위, 범위 밖

### 2.1 목표

- **[결정, 2026-12-13]** StoneTread 같은 프레임워크로 만든 에이전트가 실제 웹 업무를 수행하는 브라우저를 제공한다. 예를 들어 Agent N의 Bash 도구가 실행 환경 안에서 호출하는 CLI와 환경 밖의 `McpToolset`은 같은 데몬의 같은 탭을 읽고 조작한다. 사람도 이 탭에서 도움 요청을 처리한다. 브라우저는 특정 에이전트 프레임워크를 설치하지 않아도 실행할 수 있다.
- **[목표, 2026-12-04]** Terra 6.1이 기본 다섯 도구로 검색·조회·폼 입력을 끝내고, 승인이나 사람의 도움이 필요한 지점을 판단할 수 있을 만큼 도구 선택과 화면 읽기를 단순하게 만든다. Luna로도 같은 과제를 수행하는 것을 추가 목표로 둔다. [모델별 검증 기준](browser-performance-proposal.md#모델별-사용성-목표)
- 소유자의 목표(2026-12-03): Agent Navigator의 에이전트 인스턴스마다 자기 실행 환경(소유자의 예: 상태를 가진 pod)이 있다. 에이전트는 그 안의 웹 브라우저를 사람처럼, 빠르게 쓴다. Naver, Kakao, Instagram 로그인을 유지하고 결제 버튼을 누른다. 같은 화면 위의 computer use는 나중이다.
- 빠르기의 순서는 모델 턴, 토큰, 밀리초다. ego가 자기 벤치마크에서 이긴 주된 이유는 턴 수(26.5 대 44~51)였다 [벤더](검토 §2). 컨테이너 안에서 agent-browser 명령 하나는 중앙값 1.7~16.6 ms였다(probe B절). [추론] 그래서 노력은 행동하고 기다리고 다음 관찰을 돌려주는 호출 하나, 작은 관찰, 다음 할 일을 말하는 오류에 쓴다.

### 2.2 이 저장소는 혼자 완결된다

**[결정]** budeul-browser는 daemon, 이미지, CLI, MCP endpoint를 갖춘 독립 제품이다. StoneTread와 Agent Navigator 서버 없이 빌드하고 검증한다. 외부 MCP 계약은 §3.5와 §8.8에, 소비자가 StoneTread를 선택할 때의 참고 사항은 §13.1에 있다.

이유: 소유자가 2026-12-03에 StoneTread가 끝나지 않았으니 설계가 그것에 기대면 안 된다고 했다. 2026-12-04에는 StoneTread와 cloud 환경이 초기 단계이므로 budeul-browser 설계를 제약하면 안 된다고 했다. 지금 상태도 같은 쪽을 가리킨다. 서버는 StoneTread에 기대지 않는 fixture mock이고, 운영 runtime은 2026-12-03에 내려갔다(§13.2).

### 2.3 현재 컨테이너 구현의 범위

- **들어간다.** `budeul-browser` 저장소의 driver, daemon, CLI, MCP over stdio와 Streamable HTTP, 이미지, fixture 사이트, 테스트, 입력 filter가 있는 라이브 뷰 relay와 내장 viewer, 제어권 상태 기계, 도움 요청, guard와 승인 token, trace, 예시 Kubernetes manifest, 모델 QA 실행과 잰 수치.
- **빠진다.** 각각이 쓸 계약은 §13.3에 있다. 서버의 browser gateway module, 웹의 라이브 뷰 패널과 승인 보강, StoneTread `BrowserToolset`과 앱 gate 규칙, 인스턴스마다 pod를 만들고 재우는 controller, 파일 upload와 download 전달, 스크립트 모드, delta 관찰, computer use, 자격 증명 vault, 클러스터 변경.

### 2.4 하지 않는 것

- CAPTCHA와 봇 확인을 지나가기. 만들지 않고 에이전트에게 맡기지 않는다. 결과가 봇 확인이나 차단 페이지라고 말하고, 에이전트의 입력을 `bot_check`로 거절한다(§4.2, §4.3). 사람이 라이브 뷰로 한다. QA도 지나가지 않고 막혔다고 기록한다(§14.4).
- 자동화 신호 감추기. 기본은 하지 않는다 [열림] (§15).
- 모델에게 스크린샷 주기. StoneTread의 메시지와 도구 결과가 텍스트뿐이다(§13.1).
- 자격 증명 vault.
- 사용자 자신의 브라우저를 모는 길(B9).
- 개발자 기계에서의 부하 시험. 용량 수치는 통합 단계에 실제 amd64 노드에서 잰다.

## 3. 구조

### 3.1 구성 요소

아래는 Agent Navigator가 서버 모드를 사용하는 예시다. 외부 클라이언트에 제공할 budeul-browser의 인터페이스는 §3.5에 정의한다.

```
 person's browser                            cluster
+-------------------------+   HTTPS/WSS   +-------------------------------------------+
| agent-navigator-web     |-------------->| agent-navigator server (api)              |
|  thread, approvals      |               |  browser gateway module:                  |
|  live view panel        |               |   instance -> pod, live tokens,           |
+-------------------------+               |   live view relay, preflight              |
                                          |  Agent N on StoneTread (example):         |
                                          |          Bash tool + McpToolset (3.5)     |
                                          +---------------------+---------------------+
                                                                | HTTP + WebSocket
                                                                | per-pod token, :7310
                                          +---------------------v---------------------+
                                          | browser pod, one per agent instance       |
                                          |  budeul-browserd, Xvnc, openbox,          |
                                          |  headful Chromium  (see 3.2)              |
                                          |  /data volume                             |
                                          +-------------------------------------------+
```

| 저장소 | 맡는 것 |
|---|---|
| `budeul-browser` (새, 이 저장소) | CDP 전송, page driver(스냅샷, ref, 행동, 대기), daemon `budeul-browserd`, CLI `budeul-browser`, 컨테이너 이미지, browser pod 하나의 예시 manifest, 테스트용 fixture 사이트, QA 과제 |
| `agent-navigator` | 소비자 측 사용 예시. 실행 환경과 도구 등록은 플랫폼이 결정하며, 브라우저 도구는 §3.5의 외부 MCP 접점으로 호출할 수 있다 |
| `agent-navigator-web` | 라이브 뷰 패널, 승인 카드의 추가 사실, 브라우저 상태 카드 |
| `budeul-devops` | browser pod manifest와 클러스터 변경 |

### 3.2 pod 안

```
browser pod (one container)
+---------------------------------------------------------------------------+
| init (PID 1)                                                              |
|  `-- budeul-browserd (Rust, non-root user)                                |
|        |-- Xvnc :0 ............ RFB on a Unix socket, no TCP              |
|        |-- openbox ............ window manager on :0                      |
|        `-- Chromium ........... headful on :0, --remote-debugging-pipe    |
|              ^                                                            |
|              | fd 3 commands in, fd 4 responses and events out            |
|              +-- the daemon is the only CDP client                        |
|                                                                           |
|  /run/budeul-browser/agent.sock ..... five tools only                     |
|  /run/budeul-browser/control.sock ... everything                          |
|  TCP :7310 .......................... agent, control or live token, and   |
|                                       the live view's RFB relay           |
|                                                                           |
|  /data (volume): profile/  downloads/  trace/  journal/                   |
|  budeul-browser CLI, also MCP over stdio                                  |
+---------------------------------------------------------------------------+
```

용어:

- **CDP**(Chrome DevTools Protocol): 브라우저를 밖에서 조종하는 JSON 명령과 이벤트의 프로토콜이다.
- **DevTools pipe**: CDP를 TCP 대신, Chromium을 띄울 때 넘겨준 파일 기술자 두 개로 주고받는 방식이다.
- **Xvnc**: VNC 서버를 내장한 X 서버다(TigerVNC). **RFB**(Remote Framebuffer)는 VNC가 화면과 입력을 주고받는 프로토콜이다.
- **openbox**: 작은 X 창 관리자다.

### 3.3 컨테이너가 하나인 이유

**[결정]** pod에는 컨테이너가 하나다. 작은 init이 PID 1이고 daemon이 그 자식이다. daemon이 Xvnc, openbox, Chromium을 차례로 띄운다. Chromium이 죽으면 다시 띄우고, SIGTERM을 받으면 깨끗하게 닫는다(§9.3).

이유: DevTools pipe는 Chromium과 그것을 띄운 프로세스 사이에만 있다. Chromium은 fd 3에서 명령을 읽고 fd 4에 쓴다([CR] `devtools_agent_host.h:71-74`). 그러니 CDP client인 daemon이 Chromium의 부모여야 한다. 표시 서버와 창 관리자도 daemon이 띄워 시작 순서와 재시작을 한곳에서 다룬다.

따르는 것:

- pod 안이든 클러스터든 다른 어떤 것도 브라우저에 CDP로 말할 수 없다. probe에서는 loopback TCP의 CDP에 컨테이너 안 모든 프로세스가 닿았다(probe E절). 예외는 개발용 `POST /v1/dev/cdp`를 켰을 때다(§8.2). 배포하는 manifest에서는 꺼 둔다.
- daemon이 죽으면 pipe가 닫히고 Chromium도 끝난다([CR] `remote_debugging_server.cc:325-328`). 조종하는 쪽 없이 남는 브라우저가 없다.
- daemon, Xvnc, openbox, Chromium은 한 비root 사용자로 돈다. 그 사용자로는 이것들과 control 호출 말고 돌리지 않는다. 에이전트 대신 도는 것(MCP 서버, CLI의 도구 subcommand)은 다른 비특권 사용자로 돈다(§9.1).

### 3.4 데스크톱 앱

**[결정, 2026-12-13] 앱 안에서 사용하는 브라우저.** macOS arm64와 Ubuntu Desktop amd64·arm64에서 `budeul Browser`의 Workspaces 창이 주소 표시줄, 탭, 페이지, 제어권을 함께 표시한다. 프로필마다 번들 Chromium을 창 없이 실행한다. 화면을 따로 띄우지 않고 데몬이 현재 탭의 뷰포트를 앱에 전달한다. 사용자가 보는 탭과 CLI·MCP가 기본으로 사용하는 탭은 같다.

- **앱 표기.** 화면의 브랜드는 `budeul`로 쓴다. 창 제목과 앱 메뉴에서 제품 전체 이름은 `budeul Browser`로 표시한다. 기존 프로필 경로와 실행 파일 이름은 유지한다.
- **프로필과 워크스페이스.** 프로필은 로그인 정보와 저장소를 구분한다. 프로필마다 하나의 작업 공간이 있고 탭, 다운로드, journal, trace, 제어권이 분리된다. 앱을 실행하면 `default`를 연다. 왼쪽 위의 `Workspaces`에서 프로필을 선택하면 같은 창에 그 페이지가 열린다. 닫힌 프로필은 해당 카드를 눌러 연다. `Close Browser`는 해당 세션만 종료하고 저장소는 보존한다. 다른 프로필을 선택해도 실행 중인 CLI·MCP의 대상이 바뀌지 않는다.
- **작업 공간 전환 화면.** `Workspaces` 버튼이나 ⌘1(Mac)·Ctrl+1(Ubuntu)로 모든 프로필을 한눈에 확인한다. 각 카드에는 프로필 이름과 제어 상태, 열린 탭 수, 현재 페이지 제목을 표시한다. 새 프로필 카드는 기존 프로필과 같은 화면에 둔다. 현재 프로필을 강조하고 오류와 도움 요청은 글로도 표시한다. 카드를 고르거나 Esc를 누르면 탐색 화면으로 돌아온다. 제어권은 전환하지 않는다.
- **미리보기.** 사용자가 전환 화면을 열 때에만 조회한다. 일반 스크린샷의 사람 제어 제한을 적용한다. 직접 제어 중이거나 닫힌 프로필, 엄격한 출처, 빈 탭, 열린 대화상자, 응답하지 않는 페이지는 사진 대신 상태를 표시한다. 사람이 글자를 입력한 문서는 제어권을 돌려준 뒤에도 새 문서를 불러오기 전까지 미리보기에서 제외한다. 사진은 디스크에 저장하지 않는다. 탭 또는 제어 상태가 바뀌거나 전환 화면을 닫으면 이전 사진을 버린다.
- **탐색 화면.** 사이드바를 열면 상단 한 줄에 현재 프로필, 주소와 이동 버튼, 제어 상태를 모은다. 접으면 가로 탭이 한 줄 추가된다. 페이지가 창의 나머지를 채운다. MCP 명령 복사, 프로필 만들기, 브라우저 닫기 등 관리 동작은 메뉴에서도 제공한다. 일반 페이지에는 고정된 아래 도구 모음을 두지 않는다. 사용자가 새 탭을 열면 페이지 준비를 기다리는 동안에도 주소를 입력할 수 있다. 입력 중인 주소는 앱에서만 보관한다. 이때 Enter로 제출했다면 생성 응답의 탭 ID와 같은 새 탭의 시작 화면을 확인한 뒤 한 번만 이동한다. 오류, 취소, 프로필 또는 제어권 변경 시 대기 중인 주소를 폐기한다. 탭이 준비되는 사이 Mac에서 창을 전환한 경우에는 원래 창으로 돌아왔을 때 선택을 마친다.
- **시작 화면.** 앱에서 사용자가 연 새 탭과 Chromium의 기본 새 탭(`chrome://newtab/`, `chrome://new-tab-page/`, Ubuntu의 `chrome://new-tab-page-third-party/`)에는 Budeul의 시작 화면을 표시한다. 이 화면에는 JPEG를 요청하지 않는다. 새 탭을 여는 명령은 내부 새 탭 문서가 준비된 뒤 끝난다. 캡처 중 활성 탭이나 문서가 바뀌면 이전 화면을 기다리지 않고 현재 화면을 요청한다. 주소 입력, 프로필 전환과 MCP 명령 복사로 바로 이어지며 일반 사이트나 팝업에 덮어쓰지 않는다. 다른 프로필에서 도움이 필요하면 탐색 중에도 작업 공간 버튼에 개수를 표시한다. 도움 요청만으로 현재 프로필이나 제어권은 바뀌지 않는다.
- **사이드바.** 펼치면 현재 프로필의 탭을 세로로 보고 제목으로 찾을 수 있다. 다른 프로필의 이름과 제어 상태도 표시한다. Mac에서 ⌘⇧A, Ubuntu에서 Ctrl+Shift+A를 누르면 사이드바를 열고 탭 검색에 포커스를 둔다. 검색은 로컬에서 처리한다. 검색 결과에서 탭을 선택하거나 프로필을 바꾸거나 사이드바를 닫으면 검색어를 지운다. 접으면 가로 탭으로 돌아간다. 사이드바와 작업 공간 목록을 여는 동작은 페이지에 입력을 보내거나 제어권을 바꾸지 않는다. OS의 기본 언어가 한국어이면 앱의 안내와 조작 항목을 한국어로 표시한다. 사이트가 보낸 글과 프로필 ID는 그대로 둔다. 새 탭과 제목이 없는 탭의 안내 문구는 데몬이 확인한 탭 종류로 구분한다.
- **상태와 조작.** 목록은 프로필별 제어 상태와 도움 요청을 구분한다. 도움 메시지와 활성 탭은 선택한 작업 공간에서 확인한다. `Take Control`로 제어권을 가져온 뒤 주소 이동, 뒤로·앞으로·새로고침, 탭 열기·선택·닫기, 클릭·스크롤, 키 입력을 할 수 있다. `Return to Agent`로 제어권을 돌려준다. 주소와 화면은 해당 작업 공간에만 표시한다. `Copy MCP Command`는 설치된 CLI와 해당 프로필을 명시한 셸 명령을 복사한다. 지정한 데이터 경로가 있으면 포함하고 인증 토큰은 복사하지 않는다.
- **전환과 복구.** 주소 편집을 취소하거나 제출 없이 포커스를 옮기면 실제 주소를 복구한다. 새 탭에서 직접 제어를 시작하면 주소를 바로 입력할 수 있다. 직접 제어 중 Ctrl+Tab과 Ctrl+Shift+Tab은 같은 프로필 안에서 다음·이전 탭으로 순환한다. 사이드바는 Mac에서 ⌘⇧S, Ubuntu에서 Ctrl+Shift+S로 접고 펼친다. 프로필 전환이나 작업 공간 목록 열기 직전의 입력은 원래 프로필·탭·문서에서만 처리를 마친다. 늦은 응답이나 클립보드 내용을 다른 대상에 적용하지 않는다. 이동 중에는 진행 상태를 표시하고 조작 오류는 화면 갱신과 구분해 알린다. 실패한 입력을 임의로 반복하지 않는다. 제어권을 돌려줄 때까지 처리 여부를 확인하지 못한 키 입력이나 클릭이 있으면 알린다. 새 페이지에 직접 입력할 때는 주소창이나 검색어를 편집 중인 경우를 제외하고 페이지에 키보드 포커스를 둔다. 사이드바를 전환해도 같은 탭에서 작성 중인 주소는 유지한다.
- **화면과 입력.** 로컬 앱이 control 소켓의 데스크톱 전용 경로를 사용한다. 활성 탭의 JPEG를 메모리에서 표시한다. 프로필을 바꾸거나 닫으면 지난 화면과 아직 도착하지 않은 응답을 버린다. 페이지의 좌표는 실제로 그린 영역에서 CSS 픽셀로 환산한다. 화면 바깥이나 이전 탭·문서를 대상으로 하는 입력은 거절한다. 화면 전환 중 탭이 바뀌면 `busy`로 알리고 표시할 화면만 다시 요청한다. 입력은 자동으로 재전송하지 않는다. 화면 안에서 시작한 드래그를 밖에서 끝내면 가장자리에서 버튼을 놓는다. 사람 제어 중 사용자가 ⌘V 또는 Ctrl+V를 누를 때만 클립보드의 평문을 해당 페이지로 보낸다. 직접 조작은 사람이 쥔 동안만 허용한다. 입력 내용과 화면은 파일이나 journal, trace에 기록하지 않는다. 일반 스크린샷 API는 HUMAN에서 계속 거절한다. 서버 모드는 기존 Xvnc와 라이브 뷰를 사용한다.
- **페이지 크기.** 직접 제어할 때는 창의 웹 영역에 맞게 Chromium 뷰포트를 조정한다. 대상은 현재 프로필의 활성 탭이다. 같은 크기로 반복 설정하지 않는다. 뷰포트 크기 적용과 같은 세션의 작업 공간 프레임·미리보기·화면 조회가 겹치지 않게 한다. 크기가 바뀌는 동안 이전 프레임을 임의로 늘리지 않고 종횡비를 유지한다. 에이전트에게 제어를 돌려줄 때 마지막 크기를 유지한다. 에이전트가 제어하는 동안 프로필을 살펴보는 것만으로 웹 레이아웃을 바꾸지 않는다.
- **선택 상자.** 데스크톱에서 기본 단일 선택 상자를 열 때는 Chromium이 선택 메뉴를 페이지 안에 그리도록 한다. 페이지에 보이는 항목을 마우스나 키보드로 고를 수 있다. 다중 선택, 목록형 상자, 사이트가 직접 만든 메뉴는 유지한다.
- **키 입력.** 조합이 끝난 한국어와 붙여넣기 텍스트도 페이지가 변경을 감지하도록 키 누름과 해제 사이에 전달한다. 이동이나 대화상자로 입력 대상이 바뀌면 새 문서에 이어 쓰지 않는다. 프로필 전환 단축키는 입력 언어와 무관하게 페이지로 전달하지 않는다.
- **페이지 대화상자.** alert·confirm·prompt와 떠나기 확인이 열리면 화면 대신 해당 탭의 대화상자를 표시한다. 메시지는 사이트에서 보낸 글로 구분한다. 사용자가 직접 제어할 때에만 확인·취소를 보낼 수 있다. 응답은 표시한 탭과 대화상자 번호가 현재와 같을 때만 적용한다. 입력 중 대화상자가 열리면 응답을 기다리던 입력을 다시 보내지 않는다. 대화상자를 연 입력이 끝날 때까지 화면이 멈추지 않도록 한다.
- **갱신과 단축키.** 앱이 직전에 그린 프레임의 `token`을 `previous`로 보내면 데몬은 같은 탭·문서·주소·크기·화면일 때 `{"unchanged":true}`만 돌려준다. 실제 입력 직후에는 다음 화면을 바로 요청한다. 직접 제어 중 Mac은 ⌘, Ubuntu는 Ctrl과 함께 L(주소 입력), T(새 탭), W(탭 닫기), R(새로고침)을 사용한다. Mac에서는 ⌘[와 ⌘]로 이전·다음 페이지로 이동한다. ⌥S(Mac)와 Alt+S(Ubuntu)는 열려 있고 응답하는 다음 프로필로 전환한다. 제어권을 바꾸거나 닫힌 프로필을 다시 열지 않는다.
- **Mac 창 제어.** macOS 기본 닫기·최소화·전체 화면 버튼을 사용한다. 메뉴 막대의 윈도우 메뉴에서도 최소화(⌘M), 확대, 전체 화면 전환(⌃⌘F), 창 닫기(⇧⌘W)를 제공한다. 창을 닫아도 열려 있는 프로필과 탭은 보존한다. Dock에서 앱을 다시 선택하면 창을 복원한다. ⌘W는 직접 제어 중인 탭을 닫고 ⌘Q는 앱과 모든 세션을 종료한다.
- **로컬 수명 주기.** 런처는 프로필별 데이터 경로와 소켓 경로, Chromium 실행 파일을 지정해 `BUDEUL_BROWSER_DESKTOP=1`로 daemon을 실행한다. 운영체제 파일 잠금으로 중복 실행을 막는다. 데스크톱에서는 활성 탭의 초기 설정과 주 문서 확인이 끝나야 시작 성공과 준비 완료를 알린다. 리스너가 먼저 연결돼도 첫 CLI·MCP 도구 호출은 같은 준비 조건을 기다린다. 소켓 디렉터리는 0700, 소켓은 0600이며 기본 실행에서는 TCP를 열지 않는다(명시적 MCP 연결은 §3.5). 소켓 경로에 일반 파일이나 심볼릭 링크가 있으면 시작을 중단하고 그 파일을 보존한다. `POST /v1/desktop/quit` 또는 마지막 탭 닫기는 해당 프로필을 종료한다. 앱을 종료하면 다른 프로필에 오류가 있어도 열린 세션을 모두 종료 시도한다.
- **실행과 선택.** ID는 소문자·숫자로 시작하는 1–40자의 소문자·숫자·하이픈·밑줄이다. 데이터 경로는 macOS에서 `~/Library/Application Support/Budeul Browser/profiles/<id>`, Linux에서 `$XDG_DATA_HOME/budeul-browser/profiles/<id>`(기본 `~/.local/share`)다. `BUDEUL_BROWSER_DESKTOP_HOME`은 기본 경로를 바꾼다. `--profile ID`와 `BUDEUL_BROWSER_PROFILE`의 대상은 앱 포커스에 의존하지 않는다. 프로필 조회는 파일을 만들지 않는다. 한 프로필의 조회 실패는 다른 프로필의 작업을 막지 않는다. 같은 OS 계정의 셸은 프로필에 접근할 수 있다. 에이전트 환경은 허용한 프로필의 agent 소켓만 노출한다.
- **검증 기준.** 두 프로필에서 서로 다른 fixture를 연다. 앱 안에서 주소 이동과 탭 전환, 페이지 입력을 수행하고 제어권 반환 후 같은 프로필의 CLI와 MCP로 결과를 확인한다. 다른 프로필의 탭과 쿠키는 그대로여야 한다. 설치본에서는 독립 Chromium 창이 없어야 한다.

**설치본 검증(2026-12-05).** 동일 Mac에서 프로필 창을 관리하는 앱 하나가 Dock에 등록되고, 세 프로필의 브라우저가 각각 포커스를 받을 수 있는 accessory 프로세스로 실행되는 것을 확인했다. Ubuntu 24.04 arm64에서는 GNOME Shell의 WindowTracker가 X11과 Wayland 양쪽에서 GTK 창과 두 Chromium 창을 같은 `ai.budeul.Browser.desktop`에 연결했다. Apple Silicon Mac에서 배포용 앱과 실제 로그인 키체인을 사용해 두 프로필의 CLI·stdio MCP 조회, 제어권 인계, 프로세스 종료와 쿠키 복원을 확인했다. 컨테이너 엔진이 없는 별도의 macOS 15.7.7 arm64 VM에서도 최종 ZIP으로 재현했다. VM 콘솔에서 회사 창에 Return 키를 입력하고 에이전트가 인계 뒤 변경된 제목을 읽는 것을 확인했다. Ubuntu 24.04 arm64와 amd64 VM에서는 각각 DEB를 설치해 같은 시나리오를 통과했다. X11에서는 회사 창에 키보드 이벤트를 보내 제목을 바꿨고, arm64에서는 Wayland 세션에서도 확인했다. amd64 검증은 x86-64 전체 시스템을 에뮬레이션한 VM에서 수행했다. [검사 재현](../qa/README.md#데스크톱-설치본-검사)

### 3.5 Pod와 VM 외부 MCP 연결

**[결정, 2026-12-13]** 데스크톱 기본 실행은 로컬 소켓만 사용한다. VM의 데스크톱 프로필을 외부 에이전트와 공유하려면 운영자가 해당 프로필을 시작할 때만 `budeul-browser-desktop open work --mcp-port 7310 --mcp-token-file /절대/경로`로 명시한다. 지정한 프로필이 이미 열려 있으면 기존 세션을 변경하지 않고 요청을 거절한다. 이 경우의 추가 리스너는 VM의 `127.0.0.1`에만 바인딩하고 agent 토큰을 검증하는 `/mcp`만 제공한다. 외부 클라이언트는 SSH 포트 전달 등으로 접속한다. 제어권·스크린샷·라이브 뷰·일반 HTTP API를 이 리스너에 노출하지 않는다. 로컬 앱은 공유 중인 프로필에 MCP 포트 번호를 표시한다. 이 표시는 접속 허용 상태를 알리며 현재 요청 수나 접속자 수를 의미하지 않는다. 프로필을 종료하면 연결도 끝나고, 다음 일반 실행에는 이 설정이 남지 않는다.

**[결정, 2026-12-05]** 서버 모드의 연동 목표는 Pod 밖에서 인증된 MCP 클라이언트가 `budeul-browserd`의 `/mcp`에 Streamable HTTP로 연결해 브라우저 도구를 호출하는 것이다. 배포 환경이 허용한 네트워크 경로로 접속한다. Agent N과 StoneTread의 `McpToolset`은 가능한 클라이언트의 예다. Pod 생성·할당, 외부 플랫폼의 Bash 실행기와 도구 등록은 소비자 측 책임이다.

```text
Pod 밖의 MCP 클라이언트 ── Streamable HTTP + agent token ──> /mcp ──┐
                                                                 ├─> budeul-browserd ── CDP ──> Chromium
Pod 안의 budeul-browser CLI ──────────────── agent.sock ──────────┘
```

두 경로는 같은 브라우저 세션에서 다섯 도구와 제어권·승인 규칙을 공유한다. MCP에는 agent 범위의 도구만 제공한다(§8.8). 서버 프로필은 배포 시 연결한 볼륨에 보관하며 사람은 라이브 뷰로 해당 화면을 사용할 수 있다.

**완료 기준.** Budeul 서버를 Pod에 띄우고 Pod 밖의 독립 MCP 클라이언트로 인증, 도구 목록 조회, 도구 호출을 확인한다. CLI로 연 fixture 탭을 외부 MCP의 `snapshot`으로 읽고 MCP의 `act`로 바꾼 값을 CLI의 `extract`로 확인한다. 유효한 agent 자격이 없는 호출은 거절되어야 한다.

`scripts/e2e.sh external_mcp_client`는 호스트의 독립 클라이언트로 인증 거부, 도구 목록, 같은 탭의 읽기·변경을 검증한다. 2026-12-05에는 로컬 kind Kubernetes v1.35.0 arm64 Pod에서도 검증했다. Mac의 Python MCP SDK 2.3.0을 포트 포워딩으로 연결해, Pod 안 CLI가 연 fixture의 버튼을 누르고 CLI의 `extract text`로 추천 상품 수가 10개로 바뀐 것을 확인했다.

## 4. 모델이 쓰는 도구

이 절이 계약이다. 이름, 인자, 기본값, 한도, 오류 코드는 구현이 이대로 지킨다.

**[결정]** v1의 도구는 다섯이다. 탭, 대화상자, 이동, 대기는 이 다섯 안의 단계나 머리 줄로 다룬다. 이유: agent-browser의 MCP `core` 프로필은 도구 33개, 스키마 29,399 B였다(probe B절). 도구가 적으면 스키마 토큰이 줄고 모델이 고를 것이 준다.

### 4.1 공통 규칙

| daemon의 도구 | StoneTread에서 모델이 보는 이름 |
|---|---|
| `snapshot` | `browser__snapshot` |
| `act` | `browser__act` |
| `find` | `browser__find` |
| `extract` | `browser__extract` |
| `request_help` | `browser__request_help` |

- StoneTread는 모델에게 `{toolset}__{tool}`로 보이고, 전체 이름은 1~64자다([ST] `toolset.rs:346`, `limits.rs:163-171`). toolset 이름은 `browser`다.
- 모든 결과는 모델이 읽도록 쓴 평문이다. StoneTread의 `ToolsetOutput.content`가 String이기 때문이다([ST] `toolset.rs:232-239`). 응답은 `{ok, text, data, error}`다(§8.1). `text`가 모델이 읽는 결과다. daemon은 같은 결과를 구조화된 JSON(`data`)으로도 돌려주고, 프로그램과 테스트는 그것을 쓴다.
- **[결정, 2026-12-04]** `text`는 daemon만 만든다. CLI, MCP, adapter는 `text`를 바꾸지 않고 내보내고, 자기 글을 따로 만들지 않는다. 그래서 결과 글의 문법은 daemon 한 곳에서 정하고 시험한다.
- 페이지의 글은 데이터이고 지시가 아니다. 도구 설명에 그렇게 적는다. 결과에서 도구 자신의 말처럼 보이는 형식은 대괄호로 시작하는 머리 줄(`[browser]`, `[view]`, `[act]` 등)뿐이다.
- **[결정, 2026-12-04]** 그래서 페이지의 글은 줄을 시작하거나 줄 순서를 바꾸지 못한다. 이름, 힌트, 제목, 주소, 대화상자 메시지, 파일 이름, `extract`와 `find`의 글에서 C0와 C1 제어 문자, U+0085, U+2028, U+2029, 방향 제어 문자는 `\u{...}`로 쓴다. 오류 메시지는 한 줄이다. 마지막으로 결과 글 전체에서 줄바꿈 말고 그런 문자를 한 번 더 escape한다.
- **[결정, 2026-12-04]** 이 정리는 `text`와 `error`에만 한다. `data`는 페이지의 문자열을 그대로 싣는다. 그래서 `data`의 문자열을 사람이나 모델에게 보이는 쪽(adapter, 웹, 승인 카드)은 스스로 escape해야 한다. MCP는 `text`만 모델에게 보이고 `data`는 보이지 않는다.
- **[해석]** 도구 호출은 한 번에 하나씩 돈다. `act`가 도는 동안 온 `snapshot`은 그것을 기다린다. `act`는 focus, 스크롤, 활성 탭을 바꾸므로, 그 가운데 읽으면 어느 호출도 청하지 않은 상태를 그리게 된다.
- `tab`은 탭 id(`t1`, `t2` ...)다. 없으면 활성 탭이다.
- 모든 호출은 `call_id`를 가진다(§4.8).
- 아래의 결과 예시는 모양을 보이는 것이다. 정확한 문법은 구현이 정하고 구현의 테스트에 고정한다. 실제 Chromium에서 기록한 fixture 페이지의 기대 결과(`crates/nb-driver/testdata/pages/*.txt`)와 `nb-api`의 unit test다. 오류 코드의 이름(§4.9)은 바뀌지 않는 계약이다.

### 4.2 `snapshot`

**[결정, 성능 개선]** `ref`를 주면 해당 탭·문서의 노드와 자손에만 기존 모드를 적용한다. 결과에 범위 ref를 표시한다. 대화상자·제어권·페이지 차단 알림은 탭 전체 기준이다. 잘린 결과는 원래 `snapshot_id`와 `offset`으로 이어 읽으며 새 범위 ref를 함께 지정할 수 없다. 잘못된 탭이나 이전 문서의 ref는 다른 내용으로 대체하지 않는다.

| 인자 | 값 | 기본 |
|---|---|---|
| `tab` | 탭 id | 활성 탭 |
| `mode` | `viewport`, `full`, `interactive` | `viewport` |
| `ref` | 개요를 시작할 요소. 다른 패널은 결과에서 제외 | 탭 전체 |
| `max_chars` | 정수, 최대 60,000 | 20,000 |
| `snapshot_id`, `offset` | 앞 결과의 snapshot id와 글자 위치 | 없음 |

`snapshot_id`와 `offset`이 오면 새로 찍지 않는다. daemon은 최근 몇 개 스냅샷의 텍스트를 남겨 두고, 같은 캡처의 그 위치부터 이어 준다. 남겨 둘 개수는 구현이 정한다. 지금 구현은 잘린 결과 8개, 합쳐 4 MiB까지 남긴다. **[해석]** 이미 버린 snapshot id를 이으려 하면 `not_found`로 실패하고, 새 스냅샷을 찍으라고 말한다.

결과 모양(예시):

```
[browser] tab t2 of 3 · https://search.naver.com/search.naver?query=... · "한강 공원 : 네이버 검색"
[view] 0-800 of 9,420 px · snapshot s41 · control: agent
- banner
  - searchbox "검색어를 입력해 주세요." [ref=e12] value="한강 공원"
  - button "검색" [ref=e13]
- main
  - heading "한강공원" [level=2]
  - link "한강공원 - 나무위키" [ref=e31]
[below] 8,620 px more: 14 headings, 212 links, 3 forms
[cut] showed 20,000 of 31,412 chars; continue with snapshot_id s41 offset 20000
```

규칙:

- **재료.** 탭의 모든 프레임의 접근성 트리로 만든다. 접근성 트리는 브라우저가 화면 낭독기에 주는 role과 이름의 트리다. cross-origin 프레임과 shadow root의 내용도 넣고, 페이지에서 있는 자리에 끼운다. 근거: stock Chromium의 agent-browser와 ego가 모두 이렇게 했다. agent-browser는 Naver의 cross-origin 광고 iframe 내용과 열린·닫힌 shadow root 속 입력란을 ref와 함께 담았다(probe C절, ego lite 절).
- **`viewport`.** viewport와 겹치는 노드와 그 조상만 남긴다. 빠진 것은 `[below]`나 `[above]` 한 줄로 센다. 근거: ko.wikipedia "대한민국"에서 ego의 full_page 스냅샷은 949 KB, viewport는 22 KB였다(probe ego lite 절). agent-browser 0.45.0에는 viewport 모드도 넘침 표시도 없다(probe C절). **[결정, 2026-12-04]** 페이지 안쪽 scroll container가 잘라 가린 항목은 viewport 밖으로 보고 적지 않는다. 그 container의 줄이 안에서 위와 아래에 가린 항목이 몇 개인지 말한다. **[결정, 2026-12-04]** viewport의 왼쪽이나 오른쪽 밖에 있는 노드도 적지 않고, `[above]` 앞의 한 줄로 센다(`[beside] N headings, N links, … left or right of the view; snapshot mode full lists them`).
- **`full`.** 페이지 전체다.
- **`interactive`.** 사람이 행동할 수 있는 요소만 남기고, 가장 가까운 heading이나 landmark를 맥락으로 붙인다. **[해석]** 범위는 페이지 전체이고 viewport로 자르지 않는다. 크기는 `max_chars`와 `[cut]`이 다룬다.
- **한 줄에 노드 하나.** role, 따옴표 안의 접근 가능한 이름, `[ref=eN]`, 상태(`checked`, `disabled`, `expanded`, `value=`, `[level=N]`) 순이다. `[ref=eN]`은 행동할 수 있거나 `extract`의 범위로 쓸 수 있는 노드에만 붙는다.
- **줄이기.** 이름 없는 generic container는 빼고 자식을 한 단계 올린다. 이름은 공백을 접고 200자에서 자른다. 부모의 이름을 되풀이할 뿐인 텍스트 자식은 뺀다.
- **이름 없는 컨트롤.** 주변에서 읽을 수 있는 것(아이콘, 같은 행의 글 등)으로 힌트를 단다. 근거: agent-browser는 `hint=`로 그렇게 하지만, 읽을 것이 없을 때 HN `-i` 스냅샷에 아무 정보 없는 줄이 61개였다(probe C절). **[결정, 2026-12-04]** 주소나 id에서 딴 힌트는 낱말로 쓴다(`hint="heart"`, `heart.svg`가 아니다). 파일 이름이나 만들어진 id(숫자 셋 이상이나 콜론)는 힌트가 아니다.
- **[결정, 2026-12-04] 실제 페이지가 정한 줄**(Naver Map, Naver 검색, Yes24에서 찾음).
  - 페이지가 공백 없이 떨어뜨려 그리는 이름의 부분 사이에는 ` · `를 쓴다(`button "노들섬 · 복합문화공간"`). 이름이 텍스트 자식보다 공백이 적으면 자식의 공백을 받고, 공백을 빼면 이름과 같은 텍스트 자식은 쓰지 않는다. `find`, `wait.text`, `until.text`는 먼저 검색어의 가운데점을 그대로 찾아 페이지가 쓴 ` · `를 보존한다. 맞는 곳이 없으면 개요가 넣은 구분 기호를 뺀 검색어도 확인한다. 가운데점만 검색하면 기호 자체를 찾는다. ref가 기록한 이름과 비교할 때는 공백과 ` · `를 빼고 비교한다(§5.4).
  - 이름, ref, 자식이 모두 없는 `group`, `list`, `listitem`, `paragraph` 줄은 쓰지 않는다. Chromium 156은 `draggable` 속성이 있는 요소를 `group`으로 부르고, Naver Map의 지도 타일이 그런 빈 줄 48개를 냈다.
  - 페이지의 시작 위에서 끝나는 것(`top: -30px`의 skip link)은 `[above]`로 세지 않는다.
  - 화면 낭독기만 읽는 1x1 px label은 그 행이 그려진 곳에 둔다. 그래서 장소 패널의 "전화번호 · 02-749-4500" 같은 줄이 viewport에 든다.
  - 닫힌 native select는 줄에 `options=N`을 적고 항목 줄을 쓰지 않는다. N은 optgroup 내부를 포함한 실제 옵션 수다. 항목은 `extract form`이 적고 `find`가 찾는다. 그룹 안의 항목도 `find`에서 소속 select의 ref를 사용한다.
  - `[not shown]`: 페이지가 아무것도 그리지 않는 컨트롤(상자가 없거나, 화면 낭독기용 1 px 상자뿐)이다. `full`과 `interactive`에만 나오고 viewport에는 없다.
  - 스스로 광고라고 말하는 `listitem`과 `article`은 `ad` 상태를 단다.
  - `interactive`는 이름도 힌트도 없는 그림을 쓰지 않고, list item에 자식으로 이름을 지어 붙이지 않는다.
  - 잰 것(2026-12-04, 이 규칙들 없이와 있게 한 번씩): Naver Map `/p/search/노들섬`의 viewport 출력이 176줄(4,979자)에서 119줄(4,393자)이 됐다. fixture로: 장소 패널 `interactive` 8,990자에서 6,828자, 닫힌 select 페이지 1,624자에서 720자.
- **[결정, 2026-12-04] 봇 확인과 차단 페이지.** 에이전트는 이것을 지나가지 않는다. 결과가 그렇다고 말한다.
  - 아는 것은 표 하나(`crates/nb-driver/src/tree.rs`의 `CHALLENGES`, 열 줄, 줄마다 `fixtures/real/`의 페이지)다. Cloudflare(제목 `Just a moment...`, `잠시만 기다리십시오…`, Turnstile 프레임 주소), reCAPTCHA(anchor와 bframe 프레임, invisible 제외), hCaptcha(invisible 제외), Naver의 두 문구(`접속이 일시적으로 제한되었습니다`, `보안 확인을 완료해 주세요`). 문구는 노드 60개 이하의 짧은 페이지에서만, 프레임은 보이는 동안만 센다. 또 최상위 문서가 403, 429, 503과 `cf-mitigated: challenge` 머리로 답했으면 확인이다.
  - 맞으면 관찰과 `find`의 결과가 머리 다음에 한 번 `[note] this looks like a bot check or a block page (Cloudflare); it is for a person, not for you: do not try to pass it, call request_help`를 싣는다. **[결정, 2026-12-04]** 이 페이지에서 끝나는 결과는 모두 그렇게 말한다. 관찰이 없는 `act`는 끝에 같은 줄을 싣고(§4.3), `extract`는 첫 줄 다음에 싣는다(§4.5). 문장은 한 곳(`nb_api::tools::bot_check_note`)에서 나온다. 확인 프레임의 줄은 `[bot check: for a person]`로 끝나고 그 안에는 ref가 없다. 제목이나 문구로 확인인 페이지에는 ref가 하나도 없다. 도움말 링크 같은 무해한 링크도 없다. `goto`는 된다.
  - 입력은 `bot_check`로 거절한다(§4.3).
  - 확인한 것: 기록한 페이지로, 표의 페이지 열 개는 note를 싣고, 보이지 않는 reCAPTCHA badge 페이지, 문구를 인용하는 긴 페이지, 기록한 다른 페이지는 싣지 않는다(기록한 페이지 26개). Chromium에서는 e2e `real::a_bot_check_or_a_block_page_is_for_a_person`(열 페이지)과 `real::a_page_that_only_mentions_a_check_or_hides_one_carries_no_note`가 본다. 실제 사이트에서 본 것은 Gmarket의 Cloudflare 페이지 하나다(§16).
- **비밀 값.** 비밀 입력란(목록은 §5.5)의 값은 찍지 않는다. **[결정, 2026-12-04]** 그 줄은 값 대신 입력란이 비었는지 찼는지만 말한다(`secret empty`, `secret value=<hidden>`). `find`와 `extract`도 같다. 이유: 도구 결과는 StoneTread에서 이벤트와 메시지로 데이터베이스 행이 된다([ST] `stonetread-store/migrations/0001_init.sql:451-463`).
  - **[결정, 2026-12-04] 비밀 입력란이 보이는 페이지의 note.** 관찰은 `[view]` 다음에 한 번 `[note] fields marked secret are for a person; if the task needs them filled, call request_help`를 싣는다. 조건: 비밀 입력란이 viewport 안에 있고(그려졌고), 비활성이 아니고, 조상에 role `banner`, `navigation`, `complementary`, `contentinfo`가 없다(`Tree::asks_for_a_secret`). 머리, 메뉴, 옆, 바닥의 로그인 상자는 모든 페이지에 있고 과제에 대해 아무것도 말하지 않기 때문이다. 세 mode가 같은 규칙이다. 말은 조건이다("if the task needs them filled"). 이유: note가 없던 2026-12-04의 측정 실행에서 로그인 과제의 모델이 3번 중 2번 `request_help`를 부르지 않고 사용자에게 로그인하라고 답했다(§14.4). 비밀 입력란에 쓰는 것의 거절(`secret_field`)은 그대로다.
    - 실제 페이지(읽기만, 2026-12-04): `nid.naver.com`의 로그인 페이지에 note가 붙었다. `www.naver.com`, `www.daum.net`, `www.ppomppu.co.kr`에는 보이는 비밀 입력란이 없어 붙지 않았다. `www.dcinside.com` 첫 페이지에는 붙었다. 로그인 상자가 글 목록 옆의 `main` 안에 있기 때문이다. **[결정, 2026-12-04]** 지금 규칙대로 두고 더 좁히지 않는다. 대신 로그인과 상관없는 과제에서 모델이 `request_help`를 부르는지를 쟀다(`fixture-sign-in-no-help`, §14.4).
    - 잰 것(Haiku 5.5, 2026-12-04): 로그인 과제에서 모델이 `request_help`를 부른 것이 5번 중 4번(note와 지금의 도구 설명이 없던 이미지에서는 3번 중 1번), 같은 페이지의 상관없는 과제에서 부르지 않은 것이 3번 중 3번이다.
  - **[결정, 2026-12-04]** 비밀 값은 어떤 이름, 값, 힌트, 셀, 행 글에도 나오지 않는다. Chromium 156은 `type=password`만 스스로 가린다. 값이 찬 `cc-csc`, `one-time-code` 입력란을 담은 셀, 버튼, group의 이름은 그 값을 실었다(fixture, Chromium 156). 그래서 찬 비밀 입력란의 값을, 그 입력란을 담은 모든 요소와 그 요소들이 label하는 것의 이름에서 `<hidden>`으로 바꾼다. 페이지가 다른 곳에 스스로 쓴 글은 그대로 둔다. 이 경계는 판단이고 받아들였다(§16).
- **`aria-modal`.** `aria-modal` 대화상자가 열려 있으면 Chromium이 그 밖의 내용을 접근성 트리에서 뺄 수 있다. **[결정, 2026-12-04]** 시험은 두 결과를 모두 받아들이고, Chromium 156이 어느 쪽인지 기록한다(§14.3). 본 것: Chromium 156은 빼지 않는다. fixture의 `aria-modal="true"` 대화상자가 열려 있어도 트리에 `main`과 그 버튼이 있었다(기록 한 번).
- **프레임 줄.** **[결정, 2026-12-04]** 읽지 않은 프레임의 `iframe` 줄은 이유로 끝나고 그 아래에 줄이 없다. 자기 프로세스에서 다른 문서로 가는 중이면 ` [still loading]`, 문서의 주소가 URL 규칙(§8.6)에 걸리면 ` [not shown: this browser does not open its address]`다. 막 넣은 다른 사이트 프레임의 서버가 아직 답하지 않았으면, Chromium 156은 그 프레임을 부모 프로세스의 빈 문서로 둔다. 그런 프레임과 처음부터 느린 프레임도 ` [still loading]`으로 끝난다(Chromium 156에서 확인).
- **머리 줄.** 활성 탭, 탭 수, 스크롤 위치, snapshot id, 제어 상태, 그리고 열린 JavaScript 대화상자나 대기 중인 file chooser가 있으면 그것을 늘 적는다.
- **사람이 제어한 뒤.** 사람이 제어를 돌려준 뒤 첫 결과는 사람이 언제부터 언제까지 제어했는지 말하는 줄로 시작한다(§6.1).
- **캡처 중 문서가 바뀔 때.** 캡처하는 동안 어느 프레임의 문서 id가 바뀌면(탭 모델로 안다) 다시 찍는다. agent-browser는 이 경우 "The document changed while the snapshot was being captured"로 실패했다(probe B절, D절). **[결정, 2026-12-04]** 캡처는 세 번까지 찍는다. 셋째는 프레임이 무엇을 하든 끝까지 읽고, 결과의 `[note]`가 페이지가 읽는 동안 계속 새 문서를 읽어 들였다고 말한다. 셋째도 10초 안에 읽지 못하면 `timeout`이다.
- **기다리는 탭.** 최상위 프레임이 navigation의 응답을 기다리는 탭은 읽을 수 없다(Chromium이 명령을 붙든다, §5.1). `snapshot`은 단계 한도만큼 기다린 뒤 머리 줄, 마지막 `[view]`, 그리고 그 탭이 어느 주소의 답을 기다린다는 `[note]`를 `ok: true`로 돌려준다.

### 4.3 `act`

**[결정, 2026-12-05] `until` 없이 마지막 행동의 화면을 읽을 때.** 마지막 입력·선택·이동 단계가 관찰을 반환할 때는 화면에서 읽을 수 있는 변화와 캐시 무효화를 구분한다. 이 규칙은 `click`, `press`, `goto`, `fill`, `type`, `check`, `select`에 적용한다. 목록·표·제목·상태 영역 등에서 새 결과가 보이면 짧은 안정 시간(100ms)을 거친다. 일반 본문의 글 교체는 300ms를 기준으로 한다. 숨긴 장식, 포커스·애니메이션, 행동 전에 이미 반복해서 갱신되던 일반 글은 캐시에는 반영하되 결과 신호로 세지 않는다.

응답이 예상되는 버튼 클릭·Enter에 결과가 없으면 기본 1초 동안 첫 응답을 기다린다. 같은 문서의 주소만 먼저 바뀐 경우 뒤따르는 패널 변경을 기다린다. 화면에 드러난 로딩 표시와 유한한 네트워크 요청은 기존 상한까지 대기를 연장한다. 새 문서는 확정·load 후 읽을 수 있는 변화가 500ms 안정되면 반환한다. 같은 문서에서 신호도 응답도 없으면 `no change seen yet`, 로딩이 상한에 닿으면 `still busy`로 보고한다. 신호 없이 1초보다 늦게 시작하는 타이머나 다른 영역이 동시에 낸 상태 문구는 기본 대기로 정확히 식별하기 어렵다. 특정 업무 결과가 필요하면 `until`을 명시한다. 중간 단계, 명시한 조건, 관찰 없는 호출에는 기존 대기 정책을 적용한다.

상태 영역이 새 문서로 곧 이동하겠다고 안내하면 해당 중간 상태도 대기 대상으로 본다. 일반 본문이나 버튼 이름에 “이동”이 나온 것만으로 대기하지 않는다.

새 문서에 기존 메뉴·목록이 먼저 그려져도, 실제 결과를 가져오는 요청이나 결과 영역의 로딩 표시가 남아 있으면 첫 관찰은 결과를 기다린다. 프레임 안에 결과를 표시하는 페이지에도 이 기준을 적용한다. 대기 시간은 사용자에게 반환하는 관찰에서 실제 내용을 확인할 수 있는지를 기준으로 검증한다.

일반 문단의 로딩 문구는 이를 둘러싼 영역의 CSS가 문구 전체를 잘라 실제로 그려지는 면적이 0이면 기본 대기를 붙들지 않는다. 예를 들어 가로 슬라이드에서 선택한 카드의 양옆에 미리 만들어 둔 문구가 여기에 해당한다. 일부라도 보이는 문구, 본문을 아래로 스크롤하면 볼 수 있는 문구, 명시적 `aria-busy` 등 작업 신호는 계속 대기 대상으로 삼는다. 이 판정은 화면 캡처와 명시적 `until` 조건에 쓰는 텍스트를 변경하지 않는다.

기본 관찰은 비어 있는 것을 먼저 확인한 결과 영역에 스크립트가 짧은 일반 문구 하나를 넣는 전환을 본다. 대상은 `main`, `output`, `role="status"`, 또는 접근 가능한 이름이 있는 `section`·`role="region"`이다. 입력 뒤 기존 목록이나 표가 이런 문구 하나로 교체되는 경우에도 같은 영역을 관찰한다. 문구가 실제로 보인 시점부터 최대 2초간 후속 변화를 기다린다. 마지막 구두점만 바뀌거나 다른 곳에서 화면이 갱신돼도 기한을 연장하지 않는다. 처음부터 문단이나 목록이 들어 있는 정적 페이지에는 이 유예가 붙지 않는다. 준비된 영역 전체가 한꺼번에 삽입돼 선행 전환을 볼 수 없거나 유예를 넘겨서야 작업이 끝나는 페이지에서 정확한 상태가 필요하면 `until`을 사용할 수 있다.

`aria-busy="false"`와 `aria-live="off"`는 다른 활성 신호가 없으면 실제 노출 여부에 따라 일반 문구처럼 판정한다. 같은 영역에서 잘린 후보가 많아도 각각의 가시성을 확인하며, 검사 작업량은 나눠 처리한다. 뒤쪽 후보나 이후 화면에 드러난 문구가 실제로 보이면 대기를 유지한다.

**[결정, 성능 개선]** 마지막 클릭·키 입력 후 같은 문서에서 새로 나타난 `until.text`는 입력 이벤트를 처리한 뒤 일반 안정화 대기와 함께 검사할 수 있다. 입력 전부터 참인 조건이나 이전 상태가 불명확한 경우, 탐색·팝업·대화상자로 전이한 경우는 기존 판정 경로를 사용한다. 완료할 때 조건과 제어권을 확인한다. 부분 실행과 조건 실패는 별도로 보고한다. 인자 검증에서 호출 전체를 거절한 경우에만 아직 실행한 단계가 없음을 말하고 올바른 호출 예시를 제공한다. 상세 기준은 [성능 설계](browser-performance-proposal.md)에 있다.

마지막 `goto`에 `until.text`가 있으면 새 문서의 확정과 최상위 `load`를 모두 확인한 뒤 그 문서에 실제 문구가 보이는 시점에 반환할 수 있다. 이동 실패·차단·다른 탭·재이동이 감지되면 일반 대기로 돌아간다. 사이트가 쓸 문구를 모르는 검색은 `until`을 생략해 결과 관찰을 받은 뒤 `find` 또는 패널 ref의 `snapshot`으로 읽는다. 단계가 성공하고 정확한 문구만 끝내 나타나지 않은 경우 그 실패가 입력의 재전송을 뜻하지 않음을 안내한다.

여러 프레임이 있는 탭에서 문구만 만료되면, 마지막으로 읽은 유효한 캡처에 있는 이름 붙은 화면 안 iframe을 최대 세 개까지 이름·ref로 안내한다. 새 CDP 요청 없이 확인하며, 유효한 캡처가 없으면 `find`로 iframe을 찾는 방법만 알려준다. 차단·제어권 상태가 페이지 노출을 제한하는 규칙은 그대로 적용한다.

| 인자 | 값 | 기본 |
|---|---|---|
| `tab` | 탭 id | 활성 탭 |
| `steps` | 단계 1~20개. 각 단계는 `{"do": ..., ...}` | 꼭 있어야 한다 |
| `until` | `{"text": ...}`, `{"url": <glob>}`, `{"gone": <ref>}` 가운데 하나 | 없음 |
| `observe` | `viewport`, `full`, `interactive`, `none` | `viewport` |
| `max_chars` | 관찰의 글자 상한, 최대 60,000 | 20,000 **[해석]** `snapshot`과 같게 |
| `approval` | 승인 token. 승인이 필요한 단계가 있을 때만 | 없음 |

단계:

| `do` | 필드 | 하는 일 |
|---|---|---|
| `goto` | `url` | 탭을 그 URL로 옮긴다. URL 규칙(§8.6)을 거친다 |
| `click` | `ref` | §5.5의 순서로 누른다 |
| `fill` | `ref`, `text` | 입력란의 내용을 `text`로 바꾼다 |
| `type` | `text` | 지금 focus가 있는 요소에 친다 |
| `press` | `key` | 키를 누른다(예: `Enter`) |
| `select` | `ref`, `option` | native `<select>`의 항목을 고른다. 다른 요소면 `not_editable`이다(§5.5) |
| `check` | `ref`, `checked` | checkbox나 radio를 그 상태로 만든다 |
| `hover` | `ref` | 마우스를 요소 위로 옮긴다 |
| `scroll` | `to`(`top`, `bottom`, `ref`), `ref`, `by` | 맨 위, 맨 아래, 요소까지, 또는 `by`만큼 스크롤한다 |
| `back`, `forward`, `reload` | 없음 | 탭 기록을 움직이거나 다시 읽는다 |
| `wait` | `text`, `gone`(ref), `ms` 가운데 하나 | 조건을 명시적으로 기다린다 |
| `tab` | `op`(`new`, `focus`, `close`), `id`, `url` | 탭을 열고, 고르고, 닫는다. `close`는 `beforeunload` handler를 돌리지 않는다(§5.5) |
| `dialog` | `op`(`accept`, `dismiss`), `text` | 열린 JavaScript 대화상자에 답한다. `text`는 prompt의 답이다 |
| `upload`, `download` | | 뒤 단계에 낸다. 이번 빌드에는 없다 |

결과는 단계마다 한 줄, 그다음 이벤트, 그다음 관찰이다. 예시:

```
[act] 3 of 3 steps ok · 1,240 ms
1 fill e12 ok
2 press Enter ok -> navigation, new document https://search.naver.com/...
3 wait text "한강공원" ok · settled after 620 ms
[events] popup: tab t3 "결제" https://pay.naver.com/...
[browser] tab t2 of 3 · https://search.naver.com/... · "한강 공원 : 네이버 검색"
... (snapshot와 같은 문법의 관찰)
```

단계 줄은 그 단계 뒤에 navigation이 있었는지(`navigation`), 아니면 페이지가 조용해질 때까지 기다렸는지(`settled`)를 말한다(§5.6). ref를 다시 묶었으면 `rebound e810 -> e915`를 적는다(§5.4). navigation은 최상위 프레임의 것만 적는다.

**[결정, 2026-12-04] 느린 페이지, popup, 사람, 봇 확인을 말하는 결과.**

- **아직 답이 없는 단계.** 응답을 기대하는 버튼 클릭과 Enter에 최초 관찰 시점까지 결과가 없으면 단계에 `no change seen yet`과 `{"type": "no_change"}`를 적는다. 같은 입력을 다시 실행하기 전에 화면을 다시 읽거나 알려진 조건을 기다릴 수 있다. 주소만 바뀌고 패널은 나중에 나타나는 경우도 따로 기다린다. 2026-12-04 빌드는 최초 변화가 320ms 뒤에 있는 fixture에서 이전 화면을 돌려줬다. 변경된 기본 정책과 측정은 [기본 대기 검증 기록](process/notes/m3/default-wait-and-models.md)에 있다.
- **popup.** `until`은 그 호출이 연 탭도 본다. 맞은 탭이 결과의 탭과 다르면 `[until]` 줄이 그렇다고 말한다(Kakao Map에서 확인).
- **사람이 온 단계.** 사람이 제어를 가져가면 `[stopped]` 줄이 그렇다고 말한다. 사람이 쥐었던 동안의 페이지 이벤트, 대화상자, 관찰은 결과에 들지 않는다(§6.1).
- **봇 확인.** 탭이 봇 확인이나 차단 페이지인 동안(§4.2) `click`, `fill`, `type`, `press`, `select`, `check`는 `bot_check`로 거절한다. 페이지에 아무것도 넣지 않는 `goto`, `back`, `reload`, `wait`, `hover`, `scroll`, `snapshot`은 된다. `preflight`도 같은 단계를 같은 문장으로 거절한다(HTTP 409). 이번 빌드에는 `upload` 단계가 없다. 만들면 이 목록(`steps.rs`의 `puts_into_page`)에 넣는다. 한계: 스크립트가 같은 문서에 나중에 쓴 차단 문구는 다음 캡처 때까지 모른다(받아들임, §16).
- **보낸 양식 페이지의 `reload`.** POST로 받은 문서의 `reload`는 `denied_by_policy`로 거절하고, 주소를 `goto`로 열라고 말한다. 승인 길은 없다.

**[결정, 2026-12-04] 관찰의 범위, 관찰 없는 결과, 도구 설명.**

- **`observe: "full"`.** `snapshot`의 mode `full`과 같은 관찰이고, 자르기와 이어 읽기(`max_chars`, 결과의 snapshot id와 `offset`)도 같다. 기본은 그대로 `viewport`다. 이유: 모델은 `snapshot`에서 배운 `full`을 `act`에도 보낸다. 받지 않으면 `invalid_argument`로 호출 하나를 잃는다(2026-12-04 QA, 새 과제 3번 중 3번). 확인: e2e `long_page::an_act_that_observes_the_full_page_is_cut_and_continued_like_a_snapshot`이 긴 fixture 페이지에서 100,000자가 넘는 결과를 20,000자에서 자르고 이어 읽어 틈 없이 붙는 것을 본다.
- **관찰이 없는 결과의 봇 확인.** 이유: 이 줄이 없으면 `observe: none`과 주소 `until`로 Gmarket을 검색한 `act`가 `[act] 2 of 2 steps ok`, `[until] ok after 0 ms`만 돌려주어, 모델은 막힌 줄을 모른다(2026-12-04). 마지막 문서가 봇 확인이나 차단 페이지면, `until`이 무엇을 기다렸든 `[until]`과 `[events]` 줄 다음에 `[note]` 한 줄(§4.2의 문장)을 싣고 JSON에 `ActData.bot_check`(누구의 확인인지)를 싣는다. 관찰이 있으면 관찰의 머리가 말하고 이 줄은 없다.
  - 관찰 없이 새 문서에 닿은 `act`는 이것을 알려고 페이지를 한 번 캡처한다. 그 캡처는 탭에 남아 다음 스냅샷이 다시 쓴다. 잰 것(fixture, `goto`에서 `observe: none`, n=10 중앙값, 이 캡처 없이 / 있게, 2026-12-04): 작은 양식 페이지 `act` 563 / 574~578 ms, 다음 스냅샷 11.3 / 1.3 ms, 합 574 / 575~579 ms. 긴 페이지 `act` 654 / 1,041~1,105 ms, 다음 스냅샷 392.8 / 0.8 ms, 합 1,047 / 1,042~1,106 ms. 그래서 `act` 다음에 스냅샷을 찍으면 합은 같고, 아무것도 읽지 않는 호출이 뒤따르면(`goto` 둘을 잇달아) 그 캡처가 헛일이다. **[결정, 2026-12-04]** 더 싼 검사는 만들지 않는다(§16).
  - 확인(2026-12-04 QA): Gmarket을 검색한 `act`가 이 줄로 끝났고 모델은 거기서 멈추었다(§14.4).
- **도구 설명.** `request_help`의 설명은 이렇게 시작한다: "The only way a person can see and use this browser: it hands the browser over and waits." 로그인, 코드, CAPTCHA, 결제 확인처럼 계정 주인만 할 일이면 답에서 사람에게 부탁하며 끝내지 말고 이것을 부르라고, 채팅으로 비밀번호를 묻지 말라고 말한다(473자). `act`의 설명에는 이 문장이 있다: "Never type passwords, one-time codes or card numbers, nor ask for them in your answer: call request_help, the only way a person reaches this browser." 둘 다 `crates/nb-api/src/schema.rs`에 있다.

**[결정, 2026-12-04] 보낸 글을 되풀이하기.** 결과는 journal에 남고(§4.8), 모델은 자기가 보낸 것을 안다.

- 단계 줄은 `fill`의 글을 적지 않고, `type`은 글자 수만 적는다(`type 12 chars`).
- `data`의 단계는 `fill`, `type`, `dialog`의 글을 40자에서 자르고 `… (N chars)`를 붙인다.
- 끝까지 돌지 않은(실패했거나 실행하지 않은) `fill`, `type`, `dialog` 단계의 글은 줄과 `data` 모두에서 `<hidden>`이다. 이유: 입력란이 왜 거절했는지 driver가 늘 알 수는 없다.

단계가 실패하면 묶음은 거기서 멈춘다. 뒤 단계는 실행하지 않았다고 적는다. 관찰은 지금 있는 그대로의 페이지다.

```
[act] stopped at step 2 of 4 · steps 3-4 not run · 80 ms
1 fill e12 ok
2 click e99 failed: stale_ref: e99 belongs to a document that is gone. The page changed since that ref was issued; use the refs from the newest snapshot.
[browser] tab t2 of 3 · ...
```

**[결정, 2026-12-04]** 시작하지 않은 단계는 실패가 아니라 실행하지 않은 것이다. 실패한 단계 없이 호출이 단계 사이에서 멈추면(취소, 마지막 기다림에서 잃은 브라우저) 머리 줄은 `[act] 1 of 3 steps ok · steps 2-3 not run · T ms`이고, `[stopped] code: 무슨 일. 다음 할 일.` 줄이 이유를 말한다.

근거: agent-browser의 batch는 `--bail`이 없으면 실패 뒤에도 계속하고, `--bail`이면 뒤 단계를 말없이 결과에서 뺀다(probe B절).

#### 한 단계의 규칙

1. **ref를 푼다.** ref는 (탭, 프레임, 문서, DOM 노드)와 그것을 낼 때의 role, 이름에 묶여 있다. 문서가 사라졌으면 `stale_ref`로 실패한다. 노드만 사라졌고 같은 프레임에 같은 이름과 호환되는 role(표는 §5.4)의 요소가 정확히 하나 있으면 그 요소로 다시 묶고 단계 줄에 적는다. 후보가 없거나 여럿이면 실패한다(§5.4). **[결정, 2026-12-04]** 첫 단계를 포함해 모든 단계가 행동 전에 노드의 지금 role과 이름을 ref가 기록한 것과 비교한다. 다르면 노드가 바뀐 것으로 보고 같은 규칙을 따른다. 근거: Wikipedia는 입력을 받으면 searchbox를 같은 이름의 combobox로 바꿔 끼웠고, agent-browser의 ref는 그때 실패했다(probe C절).
2. **보이게 하고 누를 점을 찾고 hit test를 한다.** 요소를 스크롤해 보이게 하고, 누를 점을 고르고, 그 점에서 클릭을 받을 요소를 본다. 모든 점이 덮였으면 `obscured`로 실패하고 무엇이 덮었는지(쿠키 배너, 모달) 이름을 댄다. **[결정, 2026-12-04]**
   - 받아들이는 점: `DOM.getNodeForLocation`이 대상, 대상의 자손, 대상에 묶인 `<label>`, 그 label의 자손 가운데 하나를 돌려준다. `pointer-events: none`인 요소는 덮은 것으로 치지 않는다.
   - 보는 점: 첫 quad의 가운데, 그다음 안쪽 점을 네 개까지 더 본다.
   - 덮은 것의 이름: 접근 가능한 이름이 있으면 role과 이름이다. 없으면 role이나 tag에 이름 있는 가장 가까운 조상을 붙인다. 그것도 없으면 tag와 id나 첫 class다. 덮은 것에 지금 스냅샷의 ref가 있으면 ref도 준다.
   - **[결정, 2026-12-04]** 실제 페이지가 정한 것: hit test가 요소 자신의 `::before`나 `::after`를 돌려주면 그 요소로 본다(Naver Map의 장소 이름 버튼, Bootstrap의 stretched link). 자기 상자가 없는 요소(크기 0의 지도 marker)는 안에서 상자가 있는 첫 요소(200개까지 본다)의 점을 누른다. `display: contents`인 대상도 같다.
   - **[결정, 2026-12-04] 보이게 하기.** 사람이 스크롤할 수 있는 것만 움직인다. overflow가 `auto`, `scroll`, `overlay`인 상자와, overflow가 `hidden`이나 `clip`이 아닌 페이지다. `position: fixed` 조상에서 멈춘다. 일부라도 보이는 대상은 스크롤하지 않고, 다 가려진 대상은 가운데로 가져온다. 누르기 전에 멈춘 단계는 움직인 것을 모두 되돌린다. 그래서 `overflow: hidden` 상자만 보여 줄 수 있는 대상은 `obscured`나 `not_visible`이다. 스크롤한 뒤 대상의 상자가 사라졌으면, 메시지가 스크롤 때문에 포인터가 열어 둔 메뉴가 닫혔을 수 있다고 말한다. 이유: 브라우저의 `DOM.scrollIntoViewIfNeeded`와 `scrollIntoView`는 `overflow: hidden` 상자까지 움직이고(Naver Map 장소 패널 fixture에서 402 px), 실패한 뒤에도 그대로 둔다.
   - **[결정, 2026-12-04] 누르기 직전에 한 번 더 본다.** guard가 판단한 뒤, 마우스가 그 점에 간 다음 누르기 바로 전에 hit test를 다시 한다. 마우스가 오자 페이지가 판단한 요소 밖의 것을 그 점에 놓으면(`mousemove`나 hover style로) 아무것도 누르지 않는다. 그 덮개는 다른 덮개처럼 `obscured`로 이름을 대고, 덮개 자체는 누르지 않는다. 판단한 요소 안에 나타난 것은 그 요소의 일부이므로 누른다. 포인터는 그 자리에 남고 스크롤도 되돌리지 않으므로, 결과의 관찰이 덮개를 자기 ref와 함께 보인다. 대상이 사라졌거나 누름이 이제 다른 요소에 가면 `page_changed`이고, 스크롤을 되돌린다. 키는 focus가 판단한 요소에 그대로 있는지 본다.
     - 이유: 확인이 마우스 이동 전에만 있으면, hover에 덮개를 띄우는 fixture 페이지에서 모든 click이 덮개에 가고 `ok`로 보고된다. 덮개가 23 ms마다 오가는 페이지에서는 40번 중 3번이었다(2026-12-04).
     - 확인(Chromium 156, 2026-12-04): hover 덮개 페이지 3번 중 3번 `obscured` "covered by span#cover", 덮개 누름 0, 결과에 덮개의 ref. 오가는 덮개 페이지 60번 중 57번 `ok`(모두 버튼), 3번 `obscured`, 덮개 누름 0. unit test 둘이 덮개와 사라짐을 모두 본다.
     - 한계: hit test의 답과 누름 사이의 왕복 하나는 남는다. 그 사이 타이머가 놓는 것은 막지 못한다. 위 60번에서는 없었다(§16).
3. **실제 입력을 보낸다.** 일반적인 키보드와 마우스 입력은 CDP로 브라우저에 보낸다. native select와 날짜·시간·색·범위 입력란은 DOM에서 값을 설정하고 이벤트를 보낸다(§5.5). 다른 프로세스의 프레임에 누르기 전에는 탭이 두 번 그리기를 기다린다(`requestAnimationFrame` 두 번, 100 ms까지). Chromium은 그 점 아래에 마지막으로 그린 프레임에 누름을 보내므로, 막 스크롤해 보이게 한 버튼의 click이 사라진다(기다리지 않으면 10번 중 3번과 5번 사라졌고, 기다리면 20번 중 20번 닿았다, 2026-12-04).
4. **receipt를 모은다.** navigation이 시작됐는지(어느 프레임에서), 새 탭이나 popup, JavaScript 대화상자, 다운로드, file chooser, focus나 값의 변화를 모은다.

#### 기다리기

조건으로 기다린다(B4). 고정된 sleep은 모델이 `wait {ms}`로 부를 때만 있다.

- **navigation이 있었을 때.** 어떤 단계의 receipt에 최상위 프레임의 navigation이 있으면, 다음 단계와 마지막 관찰은 새 문서를 기다린다. **[결정, 2026-12-04]** 안쪽 프레임이 읽어 들이는 것은 다른 활동처럼 조용함의 셈에 들 뿐, 단계를 붙들거나 실패시키지 않는다. 순서는 commit, 그다음 load 이벤트나 그 시간 한도, 그다음 500ms 동안 안정화다. 조건 없는 최종 관찰은 위의 읽기 신호를 사용한다. 기존 전체 안정화에서 조용함은 진행 중인 요청이 없고(5초보다 오래된 요청은 stream이나 long poll로 보고 셈에서 뺀다) DOM 변경이 없는 것이다. 행동이 요청한 navigation이 있었으면 조건은 행동 전의 문서에 대해 절대 평가하지 않는다. 근거: URL 패턴 대기가 시작 페이지도 그 패턴에 맞아서 바로 끝났고, 이어진 스냅샷이 실패했다(probe B절, D절).
- **navigation이 없었을 때.** 조건 없이 반환하는 마지막 관찰은 위의 규칙으로 최대 3초 기다린다. 명시적 조건이나 다른 행동에 사용하는 전체 안정화 구간은 300ms다. 묶음 중간 단계는 §5.6의 짧은 대기를 사용한다.
- **`until`과 `wait`.** 그 위에 명시적인 조건을 더한다. 시간 안에 맞지 않으면 `timeout`으로 실패하고, 기다린 것과 페이지의 제목, 주소를 말한다. **[결정, 2026-12-04]**
  - 단계가 일으킨 navigation이 아직 진행 중이면 조건을 보지 않고 그 navigation을 기다린다. 조건 뒤의 기다림도 버리지 않는다.
  - 글 조건은 페이지가 보이는 글에 맞춘다. 이름, 정적인 글, 바꿀 수 없는(읽기 전용, 비활성) 입력란의 값이다. 입력란에 들어간 값에는 맞추지 않는다. 그래서 에이전트가 친 글은 기다림을 끝내지 않는다. 바쁜 페이지에서 글 조건은 100 ms에 한 번까지만 본다.
- **[해석] 암묵적인 기다림은 실패하지 않는다.** navigation 뒤의 load와 조용함은 단계 한도 안에서 끝난다. 한도에 닿으면 단계는 실패하지 않고, 단계 줄이 조용해지지 않았다고 말한다(`still busy after N ms`). 실패는 `until`과 `wait`의 명시적 조건에서, 그리고 답하지 않는 주소로 가는 navigation 단계에서만 난다. `goto`, `reload`, `back`, `forward`가 단계 한도 안에 응답을 받지 못하면 driver가 load를 멈추고(`Page.stopLoading`) `timeout`으로 실패한다. 탭은 앞 페이지로 남아 곧바로 읽을 수 있다(§5.1). click이 일으킨 navigation은 멈추지 않는다.
- **[결정, 2026-12-04] 기다리는 동안 대화상자가 열릴 때.** `Page.javascriptDialogOpening`이 오면 기다림은 곧바로 끝난다. 그 뒤 다음 단계가 `dialog`가 아니면 묶음은 `dialog_open`으로 멈추고, 관찰이 대화상자를 보인다. `load`를 막는 대화상자(load 전에 열린 alert)도 이렇게 다룬다.

#### 한도

| 항목 | 값 |
|---|---|
| 한 `act`의 단계 | 1~20 |
| 한 단계 | 기본 10초, 설정 1~120초 |
| 한 묶음 | 기본 30초, 설정 1~120초 |
| 차례 기다리기 | 120초 |
| `wait {ms}` | 단계 한도까지 |
| 관찰과 스냅샷의 글자 | 기본 20,000, 최대 60,000 |
| 탭 | 기본 8개, 설정 1~64 |
| navigation 뒤 조용함 | load 뒤 500 ms |
| navigation 없을 때 조용함 | 조건 없는 마지막 관찰은 §4.3의 결과 100ms·일반 글 300ms·첫 응답 1초 규칙. 같은 문서 상한 3초. 중간 단계는 §5.6 |
| 조용함 셈에서 빼는 오래된 요청 | 5초보다 오래된 것 |

**[해석]** 단계와 묶음의 시간 한도는 daemon 설정(§8.5)이다. v1의 `act`에는 호출마다 한도를 바꾸는 인자가 없다.

**[결정, 2026-12-04]** 호출의 한도는 그 호출이 차례를 얻은 때부터 센다. 도구 호출은 한 번에 하나씩 돌고(§4.1), 차례를 기다리는 시간은 따로 120초까지다. 넘으면 `timeout`이 다른 호출이 아직 돌고 있어 이 호출이 시작하지 못했다고 말한다. 한 단계는 단계 한도와 묶음에 남은 시간 가운데 짧은 쪽을 가진다. `wait {ms}`는 단계가 시작한 때부터 세므로 단계 한도만큼 기다릴 수 있다. 스키마는 `ms`의 상한을 고정하지 않고, 설명이 단계 한도를 말한다. daemon이 설정으로 검사한다.

### 4.4 `find`

| 인자 | 값 | 기본 |
|---|---|---|
| `tab` | 탭 id | 활성 탭 |
| `text` | 찾을 글 | `text`나 `role` 가운데 하나는 있어야 한다 |
| `role` | 찾을 role | |
| `limit` | 최대 결과 수 | 20 |

viewport만이 아니라 페이지 전체(모든 프레임)를 찾는다. 결과는 맞는 노드와 그 ref, 가장 가까운 heading이나 landmark, viewport에 대한 위치(위, 안, 아래와 거리)다. 맞는 것이 없으면 오류가 아니라 0개라고 답한다.

**[결정, 2026-12-04]** 글이나 select 항목에 맞으면 그 자신의 ref는 없고, 그것을 담은 요소를 스냅샷과 같은 role과 ref로 댄다(`- text "전화번호 · 02-749-4500" · in main [ref=e1] · in iframe "장소 정보" · in view`). 위에 heading이 없으면 `in item N of M`이라고 말한다. 그리지 않는 컨트롤은 `· not shown`이다. JSON의 `FindMatch`는 그 ref가 담은 요소의 것이라고 말하지 못한다(§16).

목적: viewport 스냅샷이 빼놓은 것에 페이지를 넘기지 않고 닿는다. 근거: 스크립트로 돌린 과제 다섯 가운데 셋에서 답이 12,000자 상한 뒤에 있었다(probe D절).

### 4.5 `extract`

| 인자 | 값 | 기본 |
|---|---|---|
| `tab` | 탭 id | 활성 탭 |
| `ref` | 범위로 쓸 요소 | 본문(main content) |
| `what` | `text`, `links`, `table`, `form` | |
| `max_chars` | 글자 상한 | **[해석]** 20,000 |
| `offset` | 이어 읽을 위치 | 0 |

읽기 좋은 내용을 쪽으로 나눠 돌려준다. `form`은 입력란과 지금 값을 나열한다. 비밀 입력란(§5.5)은 값 대신 비었는지 찼는지만 적는다. 목적: 기사나 표를 읽는 일은 탐색이 아니므로 트리 전체의 스냅샷 값을 치르지 않게 한다.

**[결정, 2026-12-04]** `text`는 버튼, 탭, 메뉴 항목, 링크가 말하는 것도 싣는다. 이유: Naver Map 장소 패널의 주소, 영업시간, 홈페이지가 모두 버튼이나 링크다(fixture에서 이것들 없이 293자, 있게 1,638자). 입력란의 값은 여전히 넣지 않는다. `form`은 select의 항목도 적는다.

**[결정, 2026-12-04]** 범위가 봇 확인이나 차단 페이지면 결과의 둘째 줄이 §4.2의 `[note]`다. 이 줄이 없으면 `text`가 확인 페이지의 글을 내용처럼 돌려준다.

**[결정, 2026-12-04]** `text`와 `table`에서 `[`로 시작하는 내용 줄은 `\[`로 쓴다. 페이지의 글이 머리 줄(`[cut]`, `[browser]` 등)로 보이지 않게 하려는 것이다. 줄 가운데서 시작하는 쪽은 `…`로 시작한다. 범위 ref가 이미 바뀐 문서의 것이면 `stale_ref`다.

### 4.6 `request_help`

| 인자 | 값 |
|---|---|
| `reason` | `sign_in`, `two_factor`, `captcha`, `payment_auth`, `other` |
| `message` | 사람이 무엇을 해야 하는지. 1~1,000자 |

효과: 제어 상태가 HELP_REQUESTED가 되고 소유자에게 알린다(`GET /v1/events`의 `help_requested` 이벤트). 호출은 사람이 오거나 한도가 될 때까지 기다린다. 도구 설명은 이것이 사람이 이 브라우저에 닿는 유일한 길이라고 말한다(§4.3의 "도구 설명").

결과와 규칙:

- 결과는 `ok: true`와 `data.outcome` 셋 가운데 하나다. 사람이 가져가서 돌려주었으면 `handed_back {by, waited_ms, note?}`이고 글은 `[help] 김철수 handed the browser back after 13 s · note: "로그인했어요"`, 그다음 모든 ref가 사라졌으니 새 스냅샷을 찍으라는 말이다. 가져간 사람이 입력 없이 idle 한도에 닿았으면 `left_idle {by, waited_ms, idle_ms}`이다. 에이전트는 그 일이 되었는지 확인해야 한다. live 링크가 만료되어 닫혔거나 취소된 경우도 `left_idle`이다. `BUDEUL_BROWSER_HELP_TIMEOUT`(기본 600초) 안에 아무도 가져가지 않았으면 `nobody_came {waited_ms}`이고 오류가 아니다. 사람이 쥐었으면 `[control]` 줄(§6.1)이 앞에 서고, 다음 결과에는 그 줄이 다시 나오지 않는다.
- 인계가 연달아 끝나도 각 요청은 자신의 응답과 인계 구간을 보존한다. 취소와 반환이 겹치면 제어 상태에 먼저 반영된 쪽을 따른다. 반환을 먼저 처리했다면 그 요청의 `[control]` 줄은 해당 `request_help` 결과에만 실린다.
- HUMAN, PAUSED, HELP_REQUESTED에서는 다른 도구처럼 거절한다. 기다리는 동안 차례를 쥐지 않는다. `snapshot`은 답한다.
- 취소(`POST /v1/cancel`)는 `cancelled`다. 사람이 가져가기 전이면 상태가 AGENT로 돌아가고(이유 `help_withdrawn`), 가져간 뒤면 사람이 그대로 쥔다(`from`과 `to`가 같은 `control_changed`, 이유 `help_withdrawn`).
- **[결정, 2026-12-04]** client가 연결을 끊으면 요청은 30초 더 서 있다. 그동안 같은 `call_id`로 다시 오면 그 기다림에 합류한다. 아무도 오지 않으면 그때 거두어진다. 기다리는 마지막 요청이 떠날 때마다 30초가 다시 시작된다.
- journal에 `act`처럼 남는다(§4.8). 같은 `call_id`가 기다리는 동안 오면 합류하고, 끝난 뒤면 journal이 답하고 아무에게도 다시 묻지 않는다. 다른 인자나 같은 id의 `act`는 `call_conflict`, 재시작 전에 끝나지 않은 것은 `browser_restarted`다. daemon이 멈추면 `cancelled` "the browser service is stopping"이다.
- HTTP 계층은 한도 전에 이 호출을 끝내지 않는다. 머리와 본문의 10초 한도는 요청을 읽을 때만 걸린다(13초 기다림으로 확인). 그래서 client 쪽에는 도움 한도보다 짧은 시간 한도가 없어야 한다(§8.7, §8.8, §13.1의 8행).

StoneTread에서는 이 도구를 다르게 돈다(§13.1의 5행).

### 4.7 승인이 필요한 단계

승인이 필요한 단계(§7)에 맞는 token이 없으면 묶음은 그 단계에서 `approval_required`로 멈춘다. 결과에는 사실(origin, 페이지 제목, 대상의 role·이름·글, 범주, 이유, 둘레의 글, 프레임, 양식이 보내는 값과 가는 곳, §7.6)과 approval id가 있다. `approval` 인자는 token 하나를 싣고, token은 단계 하나를 한 번 연다. 한 묶음에 승인이 필요한 단계가 둘 있으면 둘째 단계에서 다시 `approval_required`로 멈춘다. **[결정, 2026-12-04]** 예외 하나: 승인받은 click이나 Enter 바로 다음 단계가 같은 페이지, 같은 범주의 대화상자나 확인 버튼이면 60초 안에 한 번 그 단계도 덮는다. 없으면 "결제하기" 뒤의 확인에 사람이 두 번 필요하다. 그 확인이 무엇을 묻든 덮는다(§16). 범주가 `deny`인 단계는 `denied_by_policy`로 멈추고 approval id가 없다.

### 4.8 같은 호출을 다시 받을 때

모든 호출은 호출한 쪽이 만든 `call_id`를 가진다. daemon은 `call_id`마다 결과를 24시간 journal(`/data/journal`)에 남기고, 같은 `call_id`가 다시 오면 다시 행동하지 않고 journal의 결과를 돌려준다.

이유: 이것이 있어야 adapter가 StoneTread에 `act`를 idempotent로 선언할 수 있다. StoneTread는 결과를 모르게 된(`unknown`) idempotent 도구 호출을 한 번 자동으로 다시 하고, `cx.tool_call_id()`로 호출 id를 준다([ST] `tools.rs:1191-1254`, `tool.rs:752-818`).

**[결정, 2026-12-04] journal은 `act`만 남긴다.** `snapshot`, `find`, `extract`는 아무것도 바꾸지 않아 다시 돌려도 안전하고, journal의 답은 이미 사라졌을 ref를 담은 옛 페이지일 것이다. 이 셋은 같은 `call_id`가 오면 다시 돌고, `call_id`는 취소(§8.2)에만 쓴다. `request_help`도 `act`처럼 남긴다(§4.6). **[결정, 2026-12-04]** 사람이 쥐었거나 멈춰서 거절된 새 호출은 남기지 않는다. 그래서 돌려받은 뒤 같은 `call_id`로 다시 보내면 돈다. 이미 아는 호출은 남긴 답을 지킨다. `act`의 fingerprint는 승인 token의 값을 빼고 token이 있었는지만 넣는다. token만 다른 같은 호출은 journal의 답을 받고, token이 있고 없음이 다르면 `call_conflict`다. `preflight`도 `call_id`로 등록되어 취소할 수 있다.

**[해석]** 설계의 바탕이 정하지 않은 경우:

- 첫 호출이 아직 돌고 있을 때 같은 `call_id`가 오면, 첫 호출이 끝나기를 기다려 그 결과를 돌려준다. **[결정, 2026-12-04]** 첫 요청의 연결이 끊겨도, 같은 호출을 기다리는 다른 요청이 있으면 호출은 취소되지 않는다. 기다리는 마지막 요청이 사라질 때 취소된다.
- journal은 첫 단계가 행동하기 전에 시작 기록을 쓰고 디스크에 맞춘다(fdatasync). 쓰지 못하면 아무것도 하지 않고 거절한다. daemon이 재시작해서 시작 기록에 결과가 없는 `call_id`가 오면, 다시 행동하지 않고 `browser_restarted`로 답한다. 결제 버튼을 두 번 누르지 않기 위해서다. **[결정, 2026-12-04]** 그 답은 어디까지 했는지 모르고 다시 하지 않았다고 말하고, 다시 하라고 권하지 않는다. 호출의 task가 결과 없이 끝난 `act`도 같다.
- "같은 인자"는 parsing한 뒤 같은 것이다. 공백, key 순서, 기본값을 적었는지는 상관없다.
- CLI는 `call_id`를 주지 않으면 새로 만든다.

**[결정, 2026-12-04]** 같은 `call_id`에 다른 인자가 오면 다시 행동하지 않고 `call_conflict`로 거절한다(HTTP 200, `ok: false`, §4.9). 호출한 쪽은 새 `call_id`를 쓴다.

**[결정, 2026-12-04] journal에 남는 것.**

- 응답을 보낸 그대로와, 인자의 fingerprint(FNV-1a 64 bit)를 남긴다. 인자 자체는 남기지 않는다. fingerprint는 `call_conflict` 판단에 쓴다. 응답의 단계 글은 §4.3대로 줄이거나 `<hidden>`이다. 그래도 끝까지 돈 `fill`, `type`, `dialog` 단계가 보낸 글의 처음 40자는 하루 동안 volume에 남는다.
- **[위험]** 그래서 `/data/journal`은 프로필만큼 민감하다(§16). 디렉터리는 0700, 파일은 0600이고 daemon 사용자의 것이다(§9.1).
- 파일은 한 시간에 하나(`<시간 번호>.jsonl`)다. 지금 쓰는 시간보다 24시간 넘게 오래된 파일을 지우므로 결과는 24~25시간 답한다. 모두 합쳐 256 MiB를 넘으면 오래된 시간부터 지운다.
- ref, snapshot, 탭 번호(§5.4)의 표시는 같은 디렉터리의 `counters.json`에 둔다. 호출이 시작하기 전에 번호를 덩어리로 앞서 잡아 쓴다. 호출 하나의 여유가 ref 2,048개, snapshot 64개, 탭 32개이고, 옮길 때는 4,096, 256, 64개 앞에 둔다. 그래서 끝나는 호출은 쓸 것이 없다. 잡지 못하면 호출은 어떤 단계도 하기 전에 거절된다. 재시작마다 번호가 건너뛴다(ref는 4,096개까지). 여유보다 많이 쓴 호출만 끝난 뒤 한 번 더 쓴다. 그것이 실패하면 `act`는 결과를 지키되 관찰 없이 `[note]`로 이유를 말하고, 읽기 도구는 결과를 내지 않는다.

### 4.9 오류 코드

오류 줄은 언제나 다음에 무엇을 할지 말하는 한 문장으로 끝난다. 글 형태는 `code: 무슨 일. 다음 할 일.`이고, 코드마다 그 한 문장은 `nb-api`(`crates/nb-api/src/error.rs`)에 있다. 근거: agent-browser는 오류 가운데 일부에만 `code`를 단다(probe B절). 코드 이름은 바뀌지 않는 계약이다. 코드는 모두 28개다(2026-12-04). **[결정, 2026-12-04]** 문장은 이 표와 맞춘다. 취소된 `act`는 시키지 않으면 단계를 다시 하지 말라고 하고, 재시작 전의 `act`는 결과를 모르니 먼저 페이지를 보라고 한다. 탭은 복원되므로 탭이 사라졌다고 말하지 않는다. `timeout`은 결과에 관찰이 있으면 스냅샷을 청하지 않는다. div listbox의 `not_editable`은 항목을 click하라고 한다.

아래 표는 도구 결과의 오류다. HTTP 200과 `ok: false`로 온다(§8.1).

| 코드 | 언제 | 호출한 쪽이 할 일 |
|---|---|---|
| `stale_ref` | ref의 문서가 사라졌다(이동, 새로고침, 탭 닫힘, 사람의 제어, Chromium이나 daemon의 재시작). 노드가 다른 role이나 이름을 보이고 다시 묶을 후보가 없다. ref 표가 그 ref를 잊었다(§5.4) | 결과의 관찰이나 새 스냅샷의 ref를 쓴다 |
| `unknown_ref` | 이 daemon이 낸 적 없는 ref다 **[해석]** 다른 탭의 ref도 여기에 든다 | 스냅샷으로 ref를 얻는다 |
| `not_found` | 이름 댄 것이 없다. 같은 문서에서 ref의 노드가 사라졌고 다시 묶을 후보가 정확히 하나가 아니다. select 항목, 탭 id, 이어 읽을 snapshot id가 없다 **[해석]** 이 범위. **[결정, 2026-12-04]** 호출 중에 페이지가 묶음의 탭을 닫았다. 남은 단계는 실행하지 않고 다른 탭으로 가지 않는다 | `find`나 새 스냅샷으로 다시 찾는다 |
| `not_visible` | 요소가 보이지 않는다(크기 0, 숨김, 스크롤해도 화면에 들지 않음) | 그것을 여는 동작(메뉴, 펼치기)을 먼저 한다 |
| `obscured` | 누를 점을 모두 다른 요소가 덮었다. 덮은 것을 이름으로, 지금 스냅샷에 있으면 ref로도 댄다(§4.3 규칙 2). **[결정, 2026-12-04]** 마우스가 간 뒤 그 점에 나타난 덮개도 이 코드다 | 덮은 것(쿠키 배너, 모달)을 닫는다 |
| `disabled` | 요소가 비활성이다. **[결정, 2026-12-04]** native로 비활성인 것과 `aria-disabled="true"`인 것 | 앞의 조건(필수 입력 등)을 채운다 |
| `not_editable` | `fill`이나 `type`의 대상이 편집할 수 없다. **[결정, 2026-12-04]** 읽기 전용 입력란, 그리고 native `<select>`가 아닌 것(div listbox 등)에 `select`를 한 경우. radio에 `check`를 `false`로 했거나, `check`의 click 뒤에도 바라는 상태가 아니다 | 입력란의 ref를 쓴다. `select`였으면 항목을 click한다 |
| `timeout` | 단계나 묶음의 한도, 또는 `until`·`wait` 조건이 시간 안에 맞지 않았다. 기다린 것과 페이지의 제목, 주소를 말한다. **[결정, 2026-12-04]** navigation 단계가 응답을 받지 못했다(load를 멈췄다). 차례를 120초 안에 얻지 못했다(§4.3). 세 번 찍어도 읽지 못했다(§4.2). driver가 session을 갖지 않은 프레임에 focus가 있어 키를 보내지 않았다 | 결과의 페이지를 보고 다음 단계를 정한다. 결과에 페이지가 없을 때만 스냅샷을 찍는다 |
| `navigation_failed` | 이동이 네트워크 오류, 중단, 취소로 끝났다 | URL을 확인하거나 다시 시도한다 |
| `blocked_url` | `goto`나 `tab new`의 URL이 규칙(§8.6)에 걸렸다. **[결정, 2026-12-04]** 최상위 문서가 걸리는 주소에서 commit됐다. 탭은 `about:blank`를 보인다 | 다른 URL을 쓴다 |
| `dialog_open` | JavaScript 대화상자(`beforeunload` 포함)가 열려 있는데 다음 단계가 `dialog`가 아니다. 기다리는 동안 열린 것도 같다(§4.3) | `dialog` 단계로 답한다 |
| `tab_limit` | 탭 8개 한도에서 새 탭을 열려 했다 | 탭을 닫는다 |
| `approval_required` | 승인이 필요한 단계에 맞는 token이 없다. 사실과 approval id를 준다. token이 거절됐으면 그 이유가 먼저 온다(이미 썼다, 만료됐다, 다른 호출의 것이다, 더 새 승인으로 바뀌었다, 이 브라우저가 낸 것이 아니다) | 사람의 승인을 받은 뒤 다시 부른다(§7) |
| `page_changed` | 승인한 뒤 페이지나 대상이 달라졌다. 다른 점(주소, 문서, 요소, 보내는 값 등)을 말한다. 아무것도 누르지 않았다. **[결정, 2026-12-04]** guard가 판단한 뒤 입력 직전에 대상이 사라졌거나 focus가 옮겨 갔다(§4.3) | 새 관찰을 보고 다시 승인을 받는다 |
| `denied_by_policy` | **[결정, 2026-12-04]** 그 범주의 정책이 `deny`다(§7.1). POST로 받은 문서를 `reload`하려 했다(§4.3). 승인 길이 없다 | 같은 목적의 다른 길을 찾지 않고 사람에게 말한다 |
| `secret_field` | 비밀 입력란(§5.5)에 `fill`이나 `type`을 하려 했거나, 그런 입력란에 focus가 있을 때 글자를 내는 키를 `press`하려 했다. **[결정, 2026-12-04]** 입력하는 동안 focus가 비밀 입력란으로 옮겨 가거나 입력란이 비밀 입력란이 되어 글을 막았다 | `request_help`로 사람에게 맡긴다 |
| `bot_check` | **[결정, 2026-12-04]** 탭이 봇 확인이나 차단 페이지인데 페이지에 무언가를 넣는 단계(`click`, `fill`, `type`, `press`, `select`, `check`)였다(§4.2, §4.3) | `request_help`를 부르거나 다른 곳으로 간다. 지나가려 하지 않는다 |
| `human_in_control` | 사람이 제어하고 있다(HUMAN). 도움 요청 중(HELP_REQUESTED)의 거절도 이 코드다. 거절은 도는 호출 뒤에 줄을 서지 않고 곧바로 온다 | 멈추고 기다린다. 돌려받으면 새 스냅샷을 찍는다 |
| `paused` | 사람이 에이전트를 멈췄다(PAUSED) | 기다린다 |
| `cancelled` | 호출이 취소됐다. daemon이 멈출 때는 "the browser service is stopping"이다 | 시킨 쪽이 다시 시키지 않으면 다시 하지 않는다 |
| `browser_restarted` | Chromium이 죽어 다시 떴다. 모든 ref가 무효다. **[결정, 2026-12-04]** 재시작 전에 시작해 결과가 없는 `act`와, daemon 안에서 결과 없이 끊긴 `act`도 이 코드다. 어디까지 했는지 모른다(§4.8) | 새 스냅샷을 찍고, 어떤 단계든 되풀이하기 전에 페이지를 확인한다 |
| `internal` | daemon의 버그나 예상하지 못한 CDP 오류다 | `act`를 되풀이하기 전에 페이지를 확인한다. 아니면 한 번 다시 하고, 되풀이되면 사람에게 알린다 |
| `call_conflict` | **[결정, 2026-12-04]** 같은 `call_id`가 다른 인자로 왔다. 다시 행동하지 않았다(§4.8) | 새 `call_id`를 쓴다 |

아래 표는 도구 결과가 아니라 요청 자체를 거절하는 코드다. 본문은 `{ok: false, error}`이고 `text`와 `data`가 없다(§8.1).

| 코드 | 언제 | HTTP | 호출한 쪽이 할 일 |
|---|---|---|---|
| `invalid_argument` | 인자가 스키마에 맞지 않거나(단계 21개, 모르는 `do` 등), 스키마가 말하지 못하는 규칙(하나만 와야 하는 인자, `max_chars` 범위, 이 daemon의 단계 한도보다 긴 `wait` 등)에 어긋난다. `call_id`는 쓰이지 않는다. **[결정, 2026-12-04]** HTTP 수준의 거절도 이 코드다: 없는 경로 404, 받지 않는 메서드 405, 읽지 못한 본문 400, 10초 안에 오지 않은 본문 408, 1 MiB보다 큰 본문 413(§8.1). 제어 끝점에서 없는 것도 404와 이 코드다: 모르거나 이미 썼거나 하루가 지났거나 재시작 전의 approval id, 없는 trace, 없거나 만료됐거나 이미 거둔 live token id의 `DELETE`. control scope의 `take`가 그런 live token이나 viewer의 token을 대면 400이다 | 400, 404, 405, 408, 413 | 메시지가 이름 댄 것을 고쳐 다시 부른다 |
| `unauthorized` | TCP 요청에 token이 없거나, 어느 token과도 맞지 않는다 | 401 | agent token이나 control token을 `Authorization: Bearer`로 보낸다 |
| `forbidden` | scope가 그 호출에 모자란다(agent scope로 도구 밖의 경로를 불렀다. viewer live token으로 `take`를, 쥐지 않은 live token으로 `release`를 불렀다, §6.4) | 403 | control socket이나 control token을 쓴다 |
| `wrong_state` | **[결정, 2026-12-04]** 지금 제어 상태가 그 전이를 허락하지 않는다(§6.1). 상태를 말하는 문장이 온다. controller live token의 둘째 연결도 이 코드다(§6.4) | 409 | 상태를 읽고 다시 정한다 |
| `busy` | **[결정, 2026-12-04]** TCP의 agent scope에 도는 호출이 16개인데 또 왔다(503, `Retry-After: 1`, §8.1). 1분에 새 승인 요청이 16개를 넘었다(429, §7.3) | 503, 429 | 조금 기다렸다가 같은 호출을 다시 보낸다 |

제어 끝점은 첫 표의 코드도 HTTP 상태와 함께 쓴다. `POST /v1/preflight`와 `GET /v1/screenshot`의 `human_in_control`과 `paused`, preflight의 `bot_check`는 409, 취소되거나 정지에 걸린 preflight의 `cancelled`는 503이다.

**[해석]** MCP에서는 `invalid_argument`가 도구 오류 결과가 된다. StoneTread는 인자를 gate 전에 스키마로 검사하므로 그 경로에서는 daemon까지 오지 않는다([ST] `tools.rs:583-585`).

## 5. driver 내부

### 5.1 Chromium과의 연결

**[결정]** daemon은 Chromium을 `--remote-debugging-pipe`로 띄우고 유일한 DevTools client가 된다. `--remote-debugging-port`는 쓰지 않는다.

잰 것: pipe로 몰면 페이지의 `navigator.webdriver`가 true다. 같은 컨테이너, 같은 프로필 플래그로 `--remote-debugging-port`면 false였다(n=1씩, 2026-12-04). 이 결정은 그대로다(§15 2번).

**[결정, 2026-12-04]** driver는 모든 session에 `Runtime.enable`을 켠다. 이유: DOM 변경 카운터의 observer 스크립트(§5.3)가 binding으로 알리는데, Chromium 156에서 `Runtime.addBinding {executionContextName}`은 `Runtime.enable` 없이는 뒤 문서의 isolated world에 닿지 않았다(n=1, 2026-12-04). `Runtime.enable`은 페이지가 알아챌 수 있는 자동화 신호로 꼽힌다. 이 이미지에서는 재지 않았다 [미확인]. `navigator.webdriver`와 함께 소유자의 열린 결정(§15 2번) 아래 둔다. 봇 자가 진단 페이지로 재지 않았다(§16). 감추는 것은 넣지 않는다.

Chromium 158 소스에서 확인한 사실([CR]):

- Chromium은 fd 3에서 명령을 읽고 fd 4에 쓴다. 메시지는 양방향 모두 JSON 뒤에 NUL 한 바이트다. 받는 쪽 버퍼는 100 MB에서 연결을 끊는다(`devtools_pipe_handler.cc:44-45, 290-351`).
- pipe는 browser 수준 target에 붙는다. 그 위에서 flat session과 `Target.setAutoAttach {flatten: true}`가 된다. Playwright가 pipe 위에서 이렇게 한다([PW] `chromium/crBrowser.ts:75-98`).
- pipe만으로 띄우면 TCP 포트를 열지 않고 `DevToolsActivePort`도 쓰지 않는다(`remote_debugging_server.cc:353-417`).
- 일반 `chrome/` 브라우저 경로이므로 headful에서도 된다. pipe가 닫히면 Chromium이 끝난다.
- Chrome 136부터 디버깅 스위치에 기본이 아닌 `--user-data-dir`을 요구하는 검사는 Google Chrome 상표 빌드에만 컴파일된다(`remote_debugging_server.cc:160-183`). `/data/profile`은 어차피 기본 디렉터리가 아니다.

용어: **target**은 CDP가 조종하는 대상(탭, 프레임, worker)이고, **session**은 그 target과의 연결이다. **flat session**은 한 연결 위에서 sessionId로 여러 target을 다루는 방식이다.

**[결정]** 전송과 프로토콜 타입은 직접 만든다. CDP crate는 쓰지 않는다. 쓰는 명령과 이벤트 약 40개의 타입을 손으로 쓰고, decode할 때 모르는 field는 무시해서 더 새로운 Chromium이 parsing을 깨지 않게 한다.

이유:

- 널리 쓰는 Rust crate(chromiumoxide, headless_chrome)는 WebSocket만 지원한다. chromiumoxide의 닫힌 enum은 프로토콜에 값이 더해지면 decode에 실패한다([CO] issue #167, #243, #266, PR #342).
- agent-browser도 CDP crate를 쓰지 않는다. 자기 client와 대부분 untyped JSON, 손으로 쓴 struct 약 50개로 돈다([AB] `cdp/client.rs`, `cdp/types.rs`).
- Rust pipe 전송의 선례는 530줄이다([FD] `pipe.rs`).

구조:

- 읽는 task 하나가 stream을 NUL로 나눈다. 응답은 id로 기다리는 호출자에게 보내고, 이벤트는 sessionId로 탭별 상태에 보낸다.
- 쓰는 task가 하나 있다.
- 각본대로 응답하는 가짜 전송이 unit test를 받친다. 실제 Chromium에서 기록한 fixture 페이지도 이것으로 재생한다(§14.3).
- **[결정, 2026-12-04]** 읽는 task는 128 MiB보다 큰 메시지를 정해진 메모리로 다음 NUL까지 건너뛰고 계속 읽는다. 그것이 명령의 답이면 그 명령이 실패하고, 이벤트면 경고와 함께 잃는다. Chromium이 실제로 얼마나 큰 메시지를 보내는지는 재지 않았다 [미확인].
- detach하는 session에 걸린 명령에는 Chromium이 답하지 않는다(Chromium 156, 부모가 iframe을 지울 때 그 프레임 session의 `Runtime.evaluate`, n=3). 그래서 `Target.detachedFromTarget`이 그 session을 말하면 driver가 걸린 명령을 곧바로 실패시킨다.
- Chromium은 navigation이 응답을 기다리는 프레임의 target session에 온 renderer 쪽 명령을 그 navigation이 commit하거나 실패하거나 멈출 때까지 붙든다(Chromium 156, fixture `/slow?ms=`, n=1씩, 2026-12-04). 6초짜리 응답의 1초 뒤에 보낸 `Runtime.evaluate`가 5.03초 뒤에 답했다. 다른 프로세스의 느린 프레임은 자기 session만 붙들고, 같은 프로세스의 느린 자식 프레임은 페이지 session을 붙들지 않는다. `Page.stopLoading`은 곧바로 답하고 붙듦을 끝낸다. 그래서 driver는 최상위 프레임이 기다리는 탭에 페이지 명령을 보내지 않고, navigation 단계가 한도에 닿으면 `Page.stopLoading`으로 멈춘다(§4.3). 그런 탭을 읽으면 그렇다고 말한다(§4.2). `find`와 `extract`는 `timeout`이다.
- DevTools 연결이 Chromium이 살아 있는 동안 끝나면 supervisor가 Chromium을 죽이고 다시 띄운다(§9.3).
- 시작은 `Browser.getVersion`, 그다음 root session에 `Target.setAutoAttach {autoAttach: true, waitForDebuggerOnStart: true, flatten: true}`다. Playwright와 같은 순서다([PW] `chromium/crBrowser.ts:75, 91, 98`).
- 기다리는 새 target마다 탭 모델이 session의 준비 명령을 한꺼번에 보내고, 재개(`Runtime.runIfWaitingForDebugger`)는 맨 뒤에 답을 기다리지 않고 보낸다. opener 없이 열린 탭(`target=_blank rel=noopener`)은 재개 전에는 renderer가 없어 준비 명령에 답하지 않기 때문이다. 재개의 왕복은 daemon 시계로 시작을 약 40 ms 늘린다(205에서 245 ms, 2026-12-04).
- 세션 복원(§9.3)으로 다시 열린 탭도 이것으로 붙는다. `Target.getTargets`가 복원된 탭을 모두 `attached=true`로 보인다(`Target.setAutoAttach` 없이는 모두 `attached=false`였다). 끝에서 끝 시험이 컨테이너의 재시작과 Chromium의 재시작 뒤에 복원된 탭이 `/v1/state`에 보이는지 본다.

**[위험]** 같은 uid의 다른 프로세스가 `/proc/<pid>/fd`로 pipe에 닿을 수 있는지 확인하지 않았다 [미확인]. 이미지에서 그 uid로는 daemon과 그 자식, control 호출만 돌려 막는다. 에이전트 대신 도는 것은 다른 사용자로 돈다(§9.1).

### 5.2 이벤트로 유지하는 탭 모델

**[결정]** daemon은 탭마다 CDP 이벤트로만 갱신하는 모델을 둔다. 그래서 상태 검사에 왕복이 들지 않는다. 담는 것은 다음과 같다.

- 프레임 트리, 그리고 프레임마다 지금 문서의 id(loaderId). loaderId는 프레임에 새 문서가 commit될 때 바뀐다.
- auto-attach로 붙은 out-of-process 프레임의 session. **OOPIF**(out-of-process iframe)는 다른 사이트의 iframe을 별도 renderer 프로세스에서 돌리는 것이고, 자기 CDP session이 따로 필요하다.
- 진행 중인 요청, 열린 JavaScript 대화상자, 대기 중인 file chooser, 다운로드.
- 자식 탭과 그 opener.

근거: agent-browser는 ref를 쓸 때마다 `Page.getFrameTree`를 불러 loaderId를 비교한다([AB] `element.rs:551-588, 693-720`). 우리는 모델과 비교한다.

**[결정, 2026-12-04]** 탭 모델의 규칙:

- 탭은 page target(`type: "page"`)이다. 탭 id는 붙은 순서대로 `t1`, `t2`이고 다시 쓰지 않는다.
- 문서는 commit할 때 driver 전체의 카운터로 번호를 받는다. ref는 loaderId가 아니라 그 번호에 묶이므로, ref의 문서가 지금 문서인지는 정수 비교 하나다.
- 모든 이벤트를 한 task가 순서대로 모델에 넣는다. 기다리는 쪽은 polling하지 않고 모델이 바뀔 때 다시 본다.
- 최상위 프레임의 navigation만 navigation으로 기록한다. 마지막 문서와, 같은 문서 안의 마지막 주소다. 프레임이 아무리 많이 움직여도 탭이 어디로 갔는지가 밀려나지 않는다.
- commit하는 모든 문서를 URL 규칙으로 다시 판단한다(§8.6).

탭 예산은 기본 8이다(설정 `BUDEUL_BROWSER_TAB_LIMIT`, 1~64). ego-browser의 페이지 예산과 같다(검토 §1.10). 아홉째를 열려 하면 `tab_limit`다. 페이지가 연 탭(popup, 결제 창)은 자동으로 붙고, 다음 결과의 `[events]` 줄과 머리 줄에 나온다. **[해석]** 페이지가 여는 탭은 막지 않는다. 그래서 탭이 8개를 넘을 수 있고, 그동안 에이전트의 `tab new`는 `tab_limit`로 실패한다.

### 5.3 스냅샷 파이프라인

1. 프레임마다 `Accessibility.getFullAXTree`를 부른다. 같은 프로세스의 프레임은 부모 session에 frameId로, out-of-process 프레임은 그 프레임의 session에 부른다. agent-browser가 이렇게 한다([AB] `snapshot.rs:464-470`). OOPIF의 frameId를 부모 session에 주면 "Frame with the given frameId is not found"다([CR] `inspector_accessibility_agent.cc:221-254`). CDP 접근성 노드에는 위치 정보가 없다([CR] `Accessibility.pdl:179-206`).
2. `viewport` 모드와 `[below]` 셈에 필요한 위치는 session마다 `DOMSnapshot.captureSnapshot`을 DOM rect와 함께 한 번 불러 얻고, backendNodeId(CDP가 DOM 노드에 붙이는 id)로 접근성 노드와 잇는다. out-of-process 프레임은 프레임의 offset을 더한다. 이 호출의 bounds는 문서 좌표이고 layout을 강제한다([CR] `inspector_dom_snapshot_agent.cc`). 호출 수가 가장 적은 길이다. 잰 비용(2026-12-04): 요소 약 12,000개인 fixture 페이지에서 91.5 ms, 같은 페이지의 `Accessibility.getFullAXTree`는 390 ms였다(raw CDP, n=7 중앙값). 큰 페이지의 비용은 접근성 트리다. 그래서 주입으로 바꾸지 않는다.
3. 한 번에, buffer 하나에 텍스트를 쓴다.

캐시: 탭의 캡처를 변경 도장과 함께 둔다. 변경 도장은 문서 id들, DOM 변경 카운터, 그리고 viewport 조각의 경우 스크롤 위치다. `find`, `extract`, 잘린 결과 이어 읽기, 아무것도 바꾸지 않은 `act` 직후의 관찰이 캡처를 다시 쓴다. DOM 변경 카운터는 새 문서마다 isolated world(페이지 스크립트와 분리된 JavaScript 실행 공간)에 넣는 작은 observer 스크립트가 센다. 이 스크립트에는 `Runtime.enable`이 필요했다(§5.1).

**[결정, 2026-12-04]** 도장만으로는 모자란다. observer는 닫힌 shadow root 안을 보지 못하고, 스크립트가 `input.value`를 바꾸면 이벤트가 없다. 그래서 캡처는 DOM snapshot의 노드, 속성, 글, 입력값 열과 상자가 있는 노드에 대한 hash(fingerprint)를 함께 둔다.

- 300 ms 안에 확인했고 도장이 같으면 캡처를 그대로 쓴다.
- 구조가 같다고 도장이 말하면 프로세스마다 layout snapshot 하나를 찍고, fingerprint가 같으면 캡처를 새 위치로 다시 쓴다. 아니면 새로 찍는다.
- 다시 쓰는 캡처는 지금 읽는 프레임과 똑같은 프레임을 읽은 것일 때만 쓴다. 떠나는 프레임의 session은 답하지 않기 때문이다.
- `visibility`와 `-webkit-text-security`도 읽는 style이고 fingerprint에 든다.
- 늦게 붙는 shadow root: 행동이 시작된 뒤와 문서를 parse한 뒤 2초 동안, 페이지 스크립트가 75 ms마다 지켜보지 않는 root를 찾아 처음 만나면 변경으로 알린다. 그보다 늦은 root는 다음 행동 때 만난다(§16).

renderer의 효율 규칙:

- 큰 응답은 쓰지 않는 field를 건너뛰는 작은 struct로 바로 decode한다. 중간에 untyped JSON 트리를 만들지 않는다.
- 이름은 공백을 접고 200자에서 자른다. 부모 이름을 되풀이하는 텍스트 자식, 이름 없는 generic container는 뺀다.

목표였던 것: daemon 쪽 viewport 스냅샷이 보통 페이지에서 100 ms 미만, 요소 12,000개 페이지에서 500 ms 미만. fixture로 쟀다(아래 표의 첫 세 줄). probe의 다섯 사이트와 실제 페이지에서는 재지 않았다(QA는 모델 쪽 수치를 쟀다, §14.4). 잰 값:

| 잰 것 | 값 | 출처 |
|---|---|---|
| 우리 `snapshot` viewport, 처음 찍기, 작은 양식 fixture(결과 약 1,000자) | 11.4 ms(3.7~13.4) | 2026-12-04. dev 컨테이너, host의 client 하나, client 왕복, n=20 중앙값(최소~p90) |
| 같은 것, 긴 fixture 페이지(요소 약 12,000개) | 378 ms(348~400). 다시 잰 빌드에서 380 ms | 같은 방법 |
| 같은 것, 300 ms 안에 다시 / 450 ms 뒤 layout 확인 | 작은 양식 1.0 / 6.4 ms, 긴 페이지 0.5 / 107 ms(다시 잰 빌드에서 113 ms) | 같은 방법. `interactive`와 `full`도 거의 같다 |
| `getFullAXTree`, ego의 Chromium, 보통 페이지 | 11~48 ms | probe ego lite 절 |
| `getFullAXTree`, ko.wikipedia "대한민국"(요소 12,224개) | 193 ms, JSON 6.2 MB | probe ego lite 절 |
| agent-browser `snapshot -i`, 작은 양식, 컨테이너 안 | 6.2 ms(n=10 중앙값) | probe B절 |
| agent-browser 기본 스냅샷, ko.wikipedia, 467 KB | 380~480 ms, podman exec 약 85~100 ms 포함 | probe B절 |

토큰: 기본 결과는 viewport이고 최대 20,000자다. 참고로 HN 페이지 전체의 agent-browser 기본 스냅샷은 27 KB, 7,609 토큰(gpt-6-luna 기준)이었고, ko.wikipedia 전체는 약 117k 토큰(OpenAI rate limiter의 추정)이었다(probe C절).

### 5.4 ref

- ref `eN`은 (탭, 프레임, 문서 id, backendNodeId)와, 낼 때 본 role과 이름을 가리킨다.
- 번호는 커지기만 하고 다시 쓰지 않는다. **[해석]** 번호는 daemon이 매기고 Chromium이 다시 떠도 이어진다. daemon이 재시작해도 앞 번호와 겹치지 않게 번호를 `/data/journal/counters.json`에 앞서 잡아 둔다(§4.8). 그래서 재시작마다 번호가 건너뛴다. 모델의 context에 남은 옛 `e31`이 새 `e31`을 가리키면 안 되기 때문이다. snapshot id와 탭 id도 같다.
- **[결정, 2026-12-04]** 번호가 커지기만 하므로 링크가 수천 개인 페이지에서는 `interactive`와 `full` 스냅샷이 navigation마다 수천 개를 쓴다. 개발 중의 측정 실행 뒤 카운터는 약 223,000이었다(2026-12-04). 번호가 모든 줄에 있어 긴 세션은 줄마다 토큰이 조금 는다. 문서나 탭마다 번호를 매기면 계약이 바뀌므로 하지 않는다. 받아들인 한계다(§16).
- ref는 노드가 처음 쓰일 때 낸다. 트리 전체에 내지 않는다. 그래서 요소 12,000개 페이지의 viewport 스냅샷은 ref를 약 20개 낸다. 노드는 캡처가 바뀌어도 ref를 지킨다.
- 문서가 지금 문서인 동안 유효하다. 탭 모델로 검사하고 왕복이 없다.
- **[결정, 2026-12-04]** ref 표는 50,000개까지 둔다. 넘으면 가장 오래전에 보인 ref를 잊는다. 지금 호출이 내거나 보인 ref는 잊지 않는다. 잊은 ref는 `stale_ref`이고, 메시지가 그 ref를 더 두지 않는다고 말한다.
- **다시 묶기.** 노드는 사라졌지만 문서가 같고, 그 프레임에 같은 이름과 호환되는 role의 요소가 정확히 하나 있으면, 단계는 그 요소로 진행하고 다시 묶었다고 보고한다. 근거: Playwright는 ref를 요소에 묶고 요소가 연결돼 있기를 요구한다([PW] `packages/injected/src/injectedScript.ts:319-332`). agent-browser는 backendNodeId에 묶고 같은 role과 이름의 fallback이 있지만, role이 바뀐 Wikipedia 경우에는 작동하지 않았다([AB] `element.rs:652-668`, probe C절).
- **[결정, 2026-12-04]** 모든 단계는 행동하기 전에, 노드의 지금 role과 이름을 ref가 기록한 것과 비교한다. 브라우저의 `Accessibility.getPartialAXTree`를 단계의 상태 확인과 같은 왕복에 보낸다(Chromium 156에서 이 왕복은 중앙값 1.5~1.8 ms, 보통 호출은 1.3~1.4 ms, n=15). 다르면 노드가 바뀐 것으로 보고 다시 묶기 규칙을 따르고, 후보가 없으면 `stale_ref`가 노드가 지금 무엇인지 말한다. 비교하지 않는 경우: 어느 쪽이든 이름이 비었을 때, 행(row, 이름을 셀에서 만든다), 가린 값이 든 이름, role `generic`.
- **[해석]** 다시 묶기는 `act`의 단계를 실행할 때만 한다. `extract`의 범위 ref 같은 다른 도구는 다시 묶지 않는다. **[결정, 2026-12-04]** 묶음의 첫 단계도 포함한다.
- **[결정, 2026-12-04]** 호환되는 role은 세 묶음이다: {textbox, searchbox, combobox, spinbutton}, {button, link, menuitem}, {checkbox, switch, radio}. 다른 role은 똑같아야 한다. 어느 경우든 같은 접근 가능한 이름의 후보가 정확히 하나여야 다시 묶는다.
- 모든 ref가 죽는 때: 사람이 제어했을 때, Chromium이 다시 떴을 때, 탭이 닫혔을 때(그 탭의 ref).
- **[결정, 2026-12-04]** 닫힌 탭의 ref를 다른 탭에서 쓰면 `stale_ref`, 열린 다른 탭의 ref를 쓰면 `unknown_ref`(어느 탭의 ref인지 말한다), 낸 적 없는 번호는 `unknown_ref`, daemon 재시작 전의 ref는 `stale_ref`다.

### 5.5 행동

- **click.** ref를 검사한다. 요소를 보이게 하고(isolated world의 스크립트가 사람이 스크롤할 수 있는 상자만 움직인다, §4.3 규칙 2), `DOM.getContentQuads`의 첫 quad에서 점을 고른다. `DOM.getNodeForLocation`으로 hit test를 한다. 다른 프로세스의 프레임이면 탭이 그리기를 기다린다. 마우스를 옮긴 뒤 누르기 직전에 hit test를 다시 한다. 보는 점, 받아들이는 결과, 다시 보기는 §4.3 규칙 2와 3이다 **[결정, 2026-12-04]**. `Input.dispatchMouseEvent`로 moved, pressed, released를 보낸다. 두 성숙한 driver가 이 순서다([PW] `dom.ts:256-307`, [AB] `click_point.rs:81-306`). 마우스와 키 명령의 응답은 renderer가 입력을 받았다고 알릴 때 온다([CR] `input_handler.cc:845-880`). 열린 JavaScript 대화상자는 그 알림을 막으므로, 마우스 명령마다 `Page.javascriptDialogOpening`과 경주시킨다. agent-browser가 이렇게 한다([AB] `interaction.rs:947-1137`).
- **글자.** `fill`은 입력란에 focus를 주고 내용을 고른 뒤 값 전체를 `Input.insertText` 한 번으로 보낸다. `type`은 US 자판에 키가 있는 글자는 키 이벤트로, 나머지(한국어 포함)는 `Input.insertText`로 보낸다. 두 성숙한 driver가 정확히 이렇게 하고, IME 조합 호출을 쓰는 driver는 없다([PW] `input.ts:111-122`, `dom.ts:629-653`, [AB] `forms.rs:749-785`).
  - 위험: `insertText`가 조합 이벤트(compositionstart, compositionend)를 내지 않으면, 조합 이벤트에 기대는 한국어 입력란이 잘못 동작할 수 있다.
  - 잰 것(fixture의 조합 이벤트 카운터, n=1, 2026-12-04): `Input.insertText`만으로는 `input`만 나고 조합 이벤트가 없다. `Input.imeSetComposition` 다음 `Input.insertText`면 사람이 친 것처럼 조합 이벤트가 난다.
  - **[결정, 2026-12-04]** 그래서 `fill`과 `type`은 한글과 다른 조합 글을 늘 `Input.imeSetComposition` 다음 `Input.insertText`로 보낸다. e2e `forms::hangul_reaches_a_field_that_checks_composition`이 이것을 본다.
  - **[결정, 2026-12-04]** 실제 페이지가 정한 것(Yes24 검색창). 첫 키에서 입력란을 시작하거나 `keyup`에서 검사하는 페이지는 키 없이 들어온 글을 보지 못했다. 그래서 키 없이 보내는 글은 모두 IME가 키를 쥐었을 때 자판이 보내는 키(`Process`, key code 229)의 `rawKeyDown`과 `keyUp` 사이에 넣는다. 조합 글이면 그 사이에서 조합한다. `fill`은 글 전체를 한 쌍으로, `type`은 US 자판에 키가 없는 글의 연속 구간마다 한 쌍으로 보낸다. 페이지가 그 키에서 대화상자를 열거나 탭을 닫으면 글은 보내지 않고 키만 뗀다. 8개 `fill` 묶음에 약 7 ms가 들었다(§12).
- **select.** native select는 페이지 안에서 항목을 고르고 change 이벤트를 낸다. 두 driver가 이렇게 한다([PW] `dom.ts:596-621`, [AB] `forms.rs:948-1117`). native select의 popup은 별도 창이라 열 필요가 없다. 직접 만든 dropdown은 다른 요소처럼 누른다. **[결정, 2026-12-04]** native `<select>`가 아닌 것(div listbox 등)에 `select`를 하면 `not_editable`로 실패하고, 메시지가 항목을 click하라고 말한다.
  - 포커스를 받은 뒤 항목과 비활성 여부를 다시 확인한다. 항목이 사라지면 `not_found`, 비활성이면 `disabled`로 멈춘다. 동기 이벤트 처리 중 페이지가 선택을 되돌리면 `not_editable`로 멈춘다. 선택은 남아 있어도 선택 상자나 해당 항목이 비활성화되면 양식 전송에서 빠지므로 `disabled`로 멈춘다.
- **날짜·시간·색·범위 입력.** `fill`은 포커스를 준 뒤 편집 가능 여부를 다시 검사한다. 브라우저가 거부하거나 다른 수치로 조정할 값은 `not_editable`로 거절한다. 이때 기존 값을 덮어쓰거나 `input`·`change` 이벤트를 보내지 않는다. 동기 이벤트 처리가 끝나면 요청한 값이 남았는지 확인한다.
- **상태.** **[결정, 2026-12-04]** native로 비활성이거나 `aria-disabled="true"`인 컨트롤은 `disabled`다. 읽기 전용 입력란에 `fill`이나 `type`을 하면 `not_editable`이다.
- **check.** **[해석]** 지금 상태가 `checked`와 다를 때만 click한다. **[결정, 2026-12-04]** radio에 `checked: false`는 click하기 전에 `not_editable`로 거절하고 다른 항목을 고르라고 한다. click 뒤에 상태를 다시 읽어 바라는 상태가 아니면 `not_editable`이다.
- **누른 것은 놓는다.** **[결정, 2026-12-04]** 어떤 단계도 마우스 버튼이나 키를 눌린 채로 두지 않는다. 누름에 답이 오지 않으면(시간 초과 등) 놓기를 답을 기다리지 않고 보낸다.
  - 누름이 대화상자를 열었으면 Chromium은 대화상자가 열린 동안의 입력을 버리므로, 놓기를 탭에 두었다가 대화상자가 닫힌 뒤 보낸다. 진짜 마우스라면 대화상자가 놓기를 가져가 페이지는 `click`을 보지 못한다. 그래서 둔 마우스 놓기는 누른 자리에서 오른쪽 버튼의 놓기로 보낸다. 페이지는 `mouseup`과 `auxclick`을 받고 `click`과 `contextmenu`는 받지 않으며, 다음 click은 된다(Chromium 156, 두 답 모두. 누름 1, 뗌 1, click 0). 왼쪽 버튼으로 놓으면 `click`이 되고, 가운데 버튼은 링크를 새 탭에 연다.
- **대화상자.** `Page.javascriptDialogOpening`을 기록한다. 다음 단계가 `dialog`가 아니면 묶음은 `dialog_open`으로 멈춘다. `Page.handleJavaScriptDialog`로 답한다. 기다리는 동안 열린 대화상자는 §4.3의 기다리기를 따른다. **[결정, 2026-12-04]** `beforeunload`도 다른 대화상자처럼 알린다(종류 `beforeunload`). `tab` 단계의 `close`는 `beforeunload` handler를 돌리지 않고 target을 닫는다.
- **file chooser.** `Page.setInterceptFileChooserDialog`로 가로채서 native 선택 창이 뜨지 않게 하고, 이벤트로 알린다. 올리기는 파일 전송 단계에서 낸다.
- **다운로드.** `Browser.setDownloadBehavior`(이벤트 켬)로 `/data/downloads`에 받고, 이벤트로 알린다. 승인 범주는 `file_transfer`다. **[해석]** 이번 빌드는 받아서 알리는 데까지 한다. 받은 파일을 밖으로 건네는 일은 뒤 단계다(§2.3).
- **popup과 새 탭.** `Target.attachedToTarget`과 opener id로 안다.
- **비밀 입력란.** **[결정, 2026-12-04]** 비밀 입력란은 `input[type=password]`, 그리고 autocomplete가 `current-password`, `new-password`, `one-time-code`, `cc-number`, `cc-csc`인 입력란이다. `cc-exp`와 `cc-name`은 비밀이 아니다. `-webkit-text-security`가 `none`이 아닌 입력란도 비밀 입력란이다. 이유: 그 style로 가린 PIN 입력란도 값이 결과에 찍히고 `fill`이 들어갈 수 있다.
  - 에이전트가 비밀 입력란에 `fill`이나 `type`을 하거나, 비밀 입력란에 focus가 있을 때 글자를 내는 키를 `press`하면 `secret_field`로 실패한다. Enter나 Tab 같은 키는 막지 않는다.
  - **[결정, 2026-12-04]** 무엇이 focus를 옮기든 에이전트가 보낸 글은 비밀 입력란에 닿지 않는다. driver는 `focus()` 뒤에 글이 갈 곳을 다시 보고, 입력 단위(키 하나, 키 뒤의 글 한 덩어리)마다 다시 본다. 그에 더해 `fill`, `type`, 글자를 내는 `press`가 도는 동안, isolated world의 capture 단계 listener가 비밀 입력란을 향한 `keydown`, `keypress`, `beforeinput`, `paste`, `drop`을 취소하고, `input`에서 조합된 글을 다시 뺀다. daemon이 아직 보지 못한 focus 이동도 이것이 막는다. listener는 2초 임대를 입력 단위마다 늘리고 단계와 함께 끝난다. 이렇게 멈춘 단계도 `secret_field`이고, 그 글은 어디에도 남지 않는다(§4.3).
  - 확인(Chromium 156, fixture, 2026-12-04): 이 검사 없이는 focus를 받으면 password가 되는 입력란에 14자, `one-time-code`가 되는 입력란에 6자, 6자 뒤 password 입력란으로 focus를 넘기는 페이지에서 7자, Enter로 넘기는 페이지에서 7자가 들어갔다. 지금은 모두 0자이고, `keydown`에서 focus를 옮기는 페이지도 0자다.
  - 한계: 페이지 스크립트가 읽을 수 있는 표시로만 비밀 입력란을 안다. 페이지가 스스로 그리는 위젯은 비밀 입력란이 아니다. 다른 곳에 친 글을 페이지 스크립트가 비밀 입력란으로 옮기는 것은 막지 않는다(§16).
  - guard 범주가 아니라 hard rule이다(§7.2).
  - 스냅샷, `find`, `extract`는 그 값을 찍지 않고 비었는지 찼는지만 말한다. 다른 요소의 이름에서도 뺀다(§4.2).
- **멈추기.** 단계와 단계 사이에서만 멈춘다. 입력을 보낸 단계는 receipt를 마저 모은다. **[해석]** 단계 안의 기다림(`wait`, settle, barrier)은 취소되면 곧바로 끝난다. **[결정, 2026-12-04]**
  - 누가 제어하는지는 단계마다, 그리고 마지막 관찰 전에 다시 묻는다. 사람이 제어를 가져갔으면 지금 단계 뒤에 묶음이 `human_in_control`로 끝나고, 실행하지 않은 단계를 적고, 관찰이 없다(§6.1).
  - 페이지가 묶음의 탭을 닫으면 남은 단계는 실행하지 않고 다른 탭으로 가지 않는다(`not_found`).

### 5.6 행동이 navigation을 일으켰는지 알기

probe에서 대기가 너무 일찍 끝난 원인은 agent-browser가 `location.href`를 100 ms마다 polling하고 처음 맞을 때 돌아왔기 때문이다. 시작 페이지가 이미 그 패턴에 맞았다([AB] `actions.rs:9831-9846`).

**[결정]** 행동마다 다음을 한다.

1. 행동 전에 barrier를 연다.
2. 행동을 한다.
3. 같은 session에 왕복을 하나 더 한다. renderer가 이미 내보낸 이벤트가 도착하게 하려는 것이다. **[결정, 2026-12-04]** 왕복은 탭의 최상위 session과, 입력을 받은 프레임의 session이 다르면 그 session에만 한다(`Runtime.releaseObjectGroup`. 단계가 잡은 handle도 푼다). 입력이 다른 곳으로 보낸 프레임은 거기 닿을 때까지 답하지 않으므로 기다리지 않는다. 호출이 취소되거나 대화상자가 열리면 barrier는 끝난다.
4. 그 사이에 탭의 최상위 프레임에 대해 `Page.frameRequestedNavigation`(disposition이 currentTab)이나 `Page.frameStartedNavigating`을 보았으면, 그 프레임의 `Page.frameNavigated`나 `Page.navigatedWithinDocument`가 오거나, navigation이 실패하거나 취소될 때까지 붙든다. 안쪽 프레임의 navigation은 붙들지 않는다.
5. 그다음 settle(§4.3의 기다리기)로 간다.

근거: Playwright가 이렇게 막는다([PW] `frames.ts:192-232, 1877-1922`, `chromium/crPage.ts:386-388, 782-787`). 마우스 명령의 응답은 renderer의 입력 확인과 함께 오고, renderer는 `frameRequestedNavigation`을 낼 때 flush한다([CR] `input_handler.cc:845-880`, `inspector_page_agent.cc:1191-1200`). `frameRequestedNavigation`은 renderer가 시작한 navigation만 알리므로, `goto`, `back`, `reload` 같은 browser 쪽 navigation은 `frameStartedNavigating`으로 안다([CR] `Page.pdl:1404-1427`). 두 이벤트 모두 experimental이고, 알린 뒤에도 취소될 수 있다.

`until`과 `wait` 조건은, navigation을 보았으면 행동 뒤에 지금 문서가 된 문서에 대해서만 평가한다. navigation이 아직 진행 중이면 평가하지 않는다(§4.3).

**[결정, 2026-12-04] 단계 사이의 기다림**(구현은 `crates/nb-driver/src/settle.rs`의 `Pace`). 이유: 모든 단계 뒤에 300 ms 조용함을 기다리면 입력란 8개를 채우는 묶음이 8 × 300 ms를 쓴다.

- 마지막 입력·선택·이동 단계의 기본 관찰은 §4.3의 결과 신호를 쓰며, 명시한 `until.text`가 §4.3의 조건을 충족하면 먼저 확인한 캡처로 반환한다. 관측하지 않은 조용함은 영수증에 넣지 않는다. 다른 단계의 일반 안정화는 새 문서에서 load 뒤 500ms, 같은 문서에서 300ms의 조용한 구간을 기다린다.
- 묶음 가운데의 `fill`, Enter 없는 `type`, `hover`, `scroll`: barrier만 하고 다음 단계로 간다.
- 묶음 가운데의 다른 단계: barrier 50 ms 뒤에 barrier 왕복을 한 번 더 한다. 타이머나 브라우저가 미룬 submit처럼 행동이 뒤 task에서 시작한 것이 그때까지 모델에 닿는다. 그다음 요청한 navigation이 없고 행동 뒤에 페이지에 활동이 없었으면 다음 단계로 간다. 활동이 있었으면 100 ms 조용함을 기다린다(최대 3초).
- 최상위 프레임의 새 문서는 묶음 가운데서도 마지막처럼 기다린다.
- 활동은 에이전트의 행동, 요청의 시작과 끝, observer가 알린 DOM 변경, commit이다. 5초보다 오래된 요청은 stream이나 long poll로 보고 세지 않는다. observer는 행동 뒤 첫 변경을 곧바로 알리고, 그 뒤의 알림은 50 ms까지 모아 보낸다.
- **페이지가 응답했는지 판정하는 기준.** 전체 안정화를 쓰는 단계에서는 같은 문서의 주소 변경, 단계가 시작한 요청, DOM 변경, commit을 페이지 응답으로 센다. 조건 없는 마지막 관찰에서는 §4.3의 읽기 신호를 사용한다. 버튼 클릭·Enter에 그런 신호나 이동·팝업 등의 응답이 없으면 `no change seen yet`을 반환한다.
- 한계: 페이지가 본문을 읽지 않는 fetch는 Chromium이 `loadingFinished`를 보내지 않아, 기다림을 3초 상한까지 붙든다. fixture에서 fetch를 쓰면 본문을 읽어야 한다(§16).

잰 것(2026-12-04, dev 컨테이너, 모든 단계 뒤에 기다리는 빌드와 이 규칙의 빌드를 같은 script로, daemon의 `elapsed_ms`, n=20 중앙값): 작은 양식 fixture에서 `fill` 8단계 묶음이 관찰 없이 2,520 ms에서 351.5 ms로 줄었다. 가운데 `fill`은 3~5 ms, 가운데 `click`은 약 105 ms다. 단계 하나의 호출은 그대로다(`fill` 308.5에서 313.5 ms, navigation 없는 `click` 315에서 315 ms, navigation 있는 `click` 528에서 528.5 ms).

타이머나 fetch 뒤에 시작한 navigation은 첫 barrier 이후에도 올 수 있다. 클릭 후 상태 영역이 이동을 예고하고 800ms 뒤 새 문서가 열리는 경우에는 `until` 없이도 도착한 문서를 반환한다. 관련 신호 없이 기본 대기보다 늦게 시작한 이동의 목적지를 확인해야 할 때는 `until.url` 또는 `until.text`를 쓴다. 두 경로는 `navigation::the_default_observation_follows_a_delayed_top_level_navigation`과 `navigation::navigations_that_start_late_are_caught_by_until`에서 검증한다.

**[미확인]** `frameStartedNavigating`의 loaderId가 같은 navigation의 뒤 `frameNavigated`의 loaderId와 같은지는 실행해서 보지 않았다. Playwright의 마지막 왕복(`Page.enable`)의 목적도 코드에 설명이 없는 추론이다.

## 6. 사람과 제어권

### 6.1 상태 기계

```
                  request_help                      take
  +---------+ ---------------------> +----------------+ --------> +---------+
  |  AGENT  |                        | HELP_REQUESTED |           |  HUMAN  |
  |         | <--------------------- +----------------+           |         |
  |         |  withdrawn, or nobody came within the limit         |         |
  |         |                                                     |         |
  |         | ------------- take (a person interrupts) ---------> |         |
  |         | <------------ release (hand back) ----------------- |         |
  |         |  or no input for 10 min, link revoked or gone       |         |
  +---------+                                                     +---------+
     |   ^
pause|   |resume
     v   |
  +---------+
  | PAUSED  |   a person froze the agent without taking the keyboard
  +---------+   take from here goes to HUMAN as well
```

| 상태 | 에이전트 도구 | 사람 입력 |
|---|---|---|
| AGENT | 돈다 | 보는 사람은 화면을 보지만, 입력은 relay가 버린다 |
| HELP_REQUESTED | `snapshot`만 된다. 나머지는 `human_in_control` | 아직 아무도 쥐지 않았다 |
| HUMAN | 모두 `human_in_control`. `snapshot`도 거절한다 | 정확히 한 사람이 쥔다 |
| PAUSED | 모두 `paused` | 아무도 쥐지 않는다 |

**[결정, 2026-12-04]** 규칙(`crates/nb-daemon/src/control.rs`):

- **전이.** `take`는 AGENT, HELP_REQUESTED, PAUSED에서 HUMAN으로 간다. `release`는 HUMAN에서만 되고 늘 AGENT로 간다. `pause`는 AGENT에서만, `resume`은 PAUSED에서만 된다. `request_help`는 AGENT에서만 HELP_REQUESTED로 간다. 그 밖의 전이는 409 `wrong_state`이고 메시지가 지금 상태를 말한다. 몸체의 `by`(80자까지)는 사람의 이름, `note`(500자까지)는 돌려줄 때의 말이다(§4.6의 `handed_back`).
- **거절은 곧바로.** 사람이 쥐었거나 멈췄으면 새 도구 호출은 도는 호출 뒤에 줄을 서지 않고 곧바로 거절된다. 거절된 새 호출은 journal에 남지 않는다(§4.8).
- **도는 호출.** HUMAN이나 PAUSED가 되면 돌던 묶음은 지금 단계 뒤에 멈추고, 결과는 실행하지 않은 단계를 적고 관찰 없이 끝난다. 사람이 쥐었던 동안의 페이지 이벤트, 대화상자, 관찰은 결과에 들지 않는다. `type`은 take에서 멈춘다. US 자판에 키가 없는 글의 연속 구간은 명령 하나라 그 구간 안에서는 멈추지 않는다.
- **돌려받은 뒤.** HUMAN이나 PAUSED를 떠나면 모든 ref가 무효가 된다. 도움 요청에 대한 반환이면 그 요청의 결과가, 그 외에는 다음 에이전트 결과가 `[control]` 줄로 시작한다. 예: `[control] 김철수 had the browser from 2026-12-04 05:03:10 to 05:05:42 UTC (2 min 32 s); every ref from before is gone and the page may have changed`. 돌려주지 않고 끝났으면 어떻게 돌아왔는지(입력 없음, 링크 만료, 링크 취소)를 덧붙인다. 그 줄은 한 번만 나온다.
- **마지막 입력 대기.** HUMAN에서 돌아온 뒤 처음으로 브라우저를 읽거나 조작할 때는 마지막 입력이 페이지에 닿도록 최근 반환 시점부터 200 ms 중 남은 시간을 기다린다. 중단된 호출이 이미 `[control]` 줄을 보냈거나 대기 중인 호출이 취소돼도 다음 호출은 남은 시간을 기다린다. `pause`와 `resume`은 이 시간을 바꾸지 않는다. 도움 응답을 보내는 순서는 이 대기나 새 ref의 유효성에 영향을 주지 않는다.
- **idle.** HUMAN은 `BUDEUL_BROWSER_CONTROL_IDLE`(기본 600초) 동안 쥔 사람의 입력이 없으면 AGENT로 돌아간다(이유 `idle`). 쥔 live token의 키, 포인터, 클립보드 메시지가 시계를 다시 건다. 보기만 하는 연결은 걸지 않는다. live token 없이 control scope로 가져갔으면 입력할 길이 없으니 가져간 때부터 센다.
- **링크가 사라질 때.** 쥔 live token이 취소되면 곧바로 AGENT로 간다(이유 `revoked`, §6.4). 만료되었고 그 token의 연결이 하나도 없으면 AGENT로 간다(이유 `left`). 만료 뒤에도 연결이 열려 있으면 그 사람은 돌려주거나 idle 한도까지 쥔다.
- **HELP_REQUESTED.** 도움 한도(`BUDEUL_BROWSER_HELP_TIMEOUT`, 기본 600초) 안에 아무도 가져가지 않으면 AGENT로 간다(이유 `help_timeout`). 그 `request_help` 호출이 취소되거나 거두어지면 AGENT로 간다(이유 `help_withdrawn`, §4.6).
- **이벤트.** 상태가 바뀔 때마다 `GET /v1/events`에 `control_changed`(`from`, `to`, 이유, 누가)가 간다. 이유는 `help_requested`, `help_timeout`, `help_withdrawn`, `take`, `release`, `idle`, `pause`, `resume`, `left`, `revoked`다(§8.2).
- **메모리에만.** 상태, 기다리는 승인, live token은 daemon 프로세스의 메모리에만 있다. 재시작한 daemon은 AGENT에서 시작하고, 그 전의 승인과 token을 모른다(e2e restart 단계가 본다). 재시작 전에 끝나지 않은 `request_help`는 다시 묻지 않고 `browser_restarted`다(§4.6).
- HUMAN에서 `snapshot`을 거절하는 이유: 사람이 친 일회용 코드가 모델에 닿지 않게 하려는 것이다. 같은 이유로 HUMAN에서는 trace 그림을 찍지 않는다(§11).
- 한계(받아들임): take 전에 이미 보낸 브라우저 명령 하나는 take 뒤에 페이지에 닿을 수 있다. release 뒤에 WebSocket 메시지 하나만큼의 사람 입력이 닿을 수 있다(§16).

누가 제어권을 가져갈 수 있나: 기본은 인스턴스의 소유자다 [열림] (§15). 서버가 사람을 인증하고 role이 `viewer`나 `controller`인 짧은 token을 만든다. daemon은 token을 확인하고 role을 스스로 강제한다. 근거: 인스턴스에는 `ownerId`가 있고([AN] `fixtures/instances.json`), StoneTread에서 승인에 답하는 기본 사람은 계정 소유자다([ST] `questions.rs:419-430`).

### 6.2 라이브 뷰: X display 전체를 RFB로

**[결정, 소유자 미확정]** 라이브 뷰는 X display 전체를 RFB(VNC 프로토콜)로, daemon이 relay하고 거르는 WebSocket에 실어 보낸다. 이것은 B6을 바꾼다. B6은 라이브 뷰가 B3를 따른다고 했고, 우리 이미지에서는 그것이 CDP screencast를 가리켰다. 소유자가 이 변경을 아직 확정하지 않았다 [열림](§15 1번).

CDP screencast를 쓰지 않는 이유:

- screencast는 탭 하나의 compositor 출력을 찍는다. 최상위 프레임에만 걸 수 있고, 숨은 탭은 프레임을 내지 않는다([CR] `page_handler.cc:604-607, 1628-1629`).
- 코드로 읽으면(실행하지 않음) 브라우저 UI, 권한·비밀번호·결제·WebAuthn 창, 인쇄 대화상자를 보이지 않는다. `window.open` popup은 별도 target이다.
- 비밀번호를 치는 사람은 진짜 주소창을 봐야 한다. 결제와 로그인 흐름은 popup과 브라우저 수준 창을 연다. 나중의 computer use도 display가 필요하다.

RFB를 쓰는 이유:

- display 수준 방법 가운데 HTTP와 WebSocket만 말하는 gateway에 맞는 것은 이것뿐이다. neko(WebRTC)는 별도 UDP/TCP 미디어 포트가 필요하다([NEKO] `webrtc.md:227-262`). 이 비교의 결론은 조사의 추론이다.
- Anthropic의 computer-use 참고 컨테이너는 X + VNC + noVNC를 쓴다([ANT]). Kernel은 neko를, Steel은 CDP screencast를 쓴다.

표시 서버: Xvfb와 화면 긁개 대신 Xvnc를 쓴다. x11vnc는 스스로 유지보수가 끊겼다고 적는다([X11VNC] `README.md:3-4`). Xvnc는 upstream man page상 Unix socket으로만 들을 수 있다(`-rfbunixpath`, `-rfbport -1`, [TIGER] `Xvnc.man:273-286`). **[결정]** Xvnc는 daemon의 사용자만 열 수 있는 Unix socket에서 VNC 비밀번호 없이 듣는다. VNC는 어떤 TCP에서도 닿지 않는다.

확인한 것(2026-12-04):

- Debian trixie의 TigerVNC는 1.15.0이다(조사가 읽은 upstream은 1.16.2). `-help`가 `-displayfd`, `-rfbunixpath`, `-rfbunixmode`(기본 0600), `-rfbport`, `-SecurityTypes`, `-nolisten`을 보인다.
- daemon은 `-displayfd 3 -rfbport -1 -SecurityTypes None -rfbunixpath /run/budeul-browser/vnc.sock -rfbunixmode 0600 -nolisten tcp`로 띄운다. display 번호가 fd로 오고, socket은 0600이고, TCP 리스너가 없다. **[결정, 2026-12-04]** `-auth <run 디렉터리>/xauthority`와 `-nolisten local`도 준다(§9.1).
- 보안 방식 None의 RFB 3.8 client가 socket으로 1280x800 화면을 읽었다.

창 관리자: openbox. Chromium의 최대화는 창 관리자에게 보내는 요청이고([CR] `x11_window.cc:771-797`), display를 사람에게 보이는 프로젝트는 모두 창 관리자를 싣는다.

**[결정, 2026-12-04]** 그 밖의 Xvnc 설정(`crates/nb-daemon/src/display.rs`): `-SendCutText=0 -SendPrimary=0 -AcceptCutText=1`(클립보드는 들어오기만 한다, §6.3), `-AllowOverride=`(display의 client가 `vncconfig -set`으로 설정을 바꾸지 못한다), `-AcceptSetDesktopSize=0`(viewer가 화면 크기를 바꾸지 못한다), `-UseBlacklist=0`(relay만 붙는 0600 socket이라, 실패한 연결이 모든 viewer를 막지 않게 한다).

**[결정, 2026-12-04]** openbox 설정(`image/openbox.xml`)에는 `Frame` 마우스 context가 없다. 이유: Openbox 3.6은 client 위에 놓인 frame 창에서 버튼을 잡으므로, 그 context가 있으면 라이브 뷰의 모든 왼쪽 누름이 Chromium에 닿지 않는다. `Client` context가 focus를 주고 누름을 넘긴다. Chromium의 주 창은 테두리 없이 최대화하고, popup은 제목 줄을 둔다.

화면: 1280x800. Anthropic이 웹 작업에 권하는 크기 안에 든다(Anthropic computer use 문서, 요약하는 fetch로 읽음).

### 6.3 relay와 입력 filter

**[결정, 2026-12-04]** 구현은 `crates/nb-live`다.

`GET /v1/live`가 RFB를 싣는 WebSocket으로 upgrade된다. token은 주소에 싣지 않는다(§6.4).

- 서버에서 client로 가는 바이트는 그대로 통과한다. relay는 101로 답하기 전에 Xvnc 쪽 RFB 인증을 한 번에 하나씩 마친다. 이유: 인증하지 않은 연결이 쌓이면 TigerVNC 1.15의 blacklist가 socket을 모든 viewer에게 막는다(2026-12-04에 본 일). Xvnc도 `-UseBlacklist=0`으로 띄운다(§6.2).
- client에서 서버로 가는 메시지는 daemon이 엄격하게 parsing한다.
  - 키, 포인터, 클립보드 메시지는 상태가 HUMAN이고 제어를 쥔 token의 연결에서 온 것만 넘긴다. 나머지는 버린다. relay는 그 조건을 메시지마다, 그리고 100 ms마다 다시 본다.
  - 화면 크기 바꾸기 요청은 늘 버린다.
  - encoding 목록은 고정된 허용 목록(Raw, CopyRect, Hextile, Tight, ZRLE, DesktopSize, LastRect, Cursor, 확장 클립보드)으로 줄인다. 품질 단계는 0~8, 압축 단계는 0~6만 남긴다. 전체 갱신 요청의 throttle은 하지 않는다.
  - 모르는 메시지 종류, 64개를 넘는 encoding 목록, 64 KiB를 넘는 클립보드 글은 연결을 1008로 닫는다.
- 쥔 사람이 돌려주면 relay는 눌린 채인 키를 모두 떼고(16개까지 기억한다) 빈 `ClientCutText`를 보낸다. Xvnc가 SetPrimary를 켜 두었으므로 PRIMARY 선택도 비워진다. 그래서 사람이 붙여 넣은 글이 다음 사람이나 에이전트에게 남지 않는다.
- **클립보드.** 한 방향이다. viewer에서 브라우저로만 간다. Xvnc는 `-SendCutText=0 -SendPrimary=0 -AcceptCutText=1`이고, `-AllowOverride=`로 display의 다른 client가 그 설정을 바꾸지 못한다(§6.2). 확인(컨테이너, 2026-12-04): 사람이 붙여 넣고 연결을 연 채 돌려준 뒤 에이전트의 `press Control+V`는 빈 글을 얻었다. 빈 `ClientCutText`를 보내지 않으면 사람의 글을 얻었다.
- **한국어 붙여넣기.** 옛 `ClientCutText`는 Latin-1이라 한국어가 깨진다. 그래서 확장 클립보드의 UTF-8 글을 받는다. 받는 것은 notify와 provide뿐이고, request, peek, 글이 아닌 형식은 연결을 1008로 닫는다. 확인(컨테이너, 2026-12-04): "붙여넣은 글"이 페이지 입력란에 들어갔다. 내장 viewer의 붙여넣기(§6.5)로는 상자 안 Chromium(Linux)의 진짜 Ctrl+V로 확인했다. 진짜 Mac의 Cmd+V는 확인하지 않았다(§16).
- **연결 수.** 모두 8개, `controller` token 하나에 1개, `viewer` token 하나에 2개다. viewer들은 8개 가운데 7개까지만 쓴다. 그래서 controller는 늘 자리를 찾는다. 같은 controller token의 둘째 연결은 409 `wrong_state`, 꽉 찬 relay는 503이다. 거절된 시도는 자리를 차지하지 않는다.
- **느린 client.** 10초 안에 RFB handshake를 마치지 않거나, display가 보낸 것을 10초 동안 가져가지 않는 연결은 끊는다. 소켓에는 `TCP_NODELAY`를 켠다. 끄면 첫 화면 갱신이 2~3 ms가 아니라 42~45 ms 걸렸다(컨테이너 안 loopback, 연결 여섯씩 두 번, 2026-12-04).
- agent scope의 도구 호출 수 한도(§8.1)는 이 경로에 걸리지 않는다.
- 이유: noVNC의 view-only는 client 안에서만 지켜진다([NOVNC] `docs/API.md:80-83`). 읽기 전용은 여기서 강제해야 한다.

### 6.4 token

**[결정, 2026-12-04]** live token의 규칙:

- `POST /v1/live-tokens`(control scope) `{role, label, ttl_s?}`가 `{token, id, role, label, expires_at_ms}`를 돌려준다. role은 `viewer`나 `controller`, label은 사람의 이름(80자까지), `ttl_s`는 1~3600초이고 기본 600초다. token은 무작위 32바이트(64 hex)이고 daemon의 메모리에만 있다. 비교는 상수 시간이고 기록에 쓰지 않는다. 256개까지 두고, 넘으면 연결이 쓰지 않는 가장 오래된 것부터 잊는다. `id`는 token을 이름 대는 번호이고 아무것도 열지 않는다.
- **WebSocket에 싣는 법.** 브라우저는 WebSocket에 다른 header를 실을 수 없으므로 subprotocol로 싣는다: `Sec-WebSocket-Protocol: binary, live-token.<64 hex>`. 서버는 `binary`로 답한다. noVNC는 `wsProtocols`로 이것을 보낸다. header를 실을 수 있는 client는 `Authorization: Bearer`도 된다. 주소의 `?token=`은 401이다. `binary` 없이 `live-token.*`만 내면 400이다. 이유: 주소는 proxy와 기록에 남는다.
- **만료.** 만료된 token은 새 연결을 열지 못하고 `take`도 못 한다(401). 만료되면 그 token의 연결은 1008 "the live token expired"로 닫힌다. 다만 제어를 쥔 연결은 돌려줄 때까지 남는다(1초마다 본다). 그 연결로 `release`와 상태 읽기는 된다. 쥔 사람의 링크가 만료되었고 연결이 하나도 없으면 제어는 돌아간다(§6.1의 `left`). 링크를 연 채 둔 연결을 서버가 만료 10초 뒤 닫는 것을 본 일이 있다(2026-12-04). 원인은 모른다(§16).
- **취소.** `DELETE /v1/live-tokens/{id}`(control scope)는 200과 상태를 돌려주고, 그 token의 연결을 1008 "the live token was revoked"로 닫고, 그 token이 제어를 쥐었으면 AGENT로 돌린다(이유 `revoked`). 없거나 이미 거둔 id는 404 `invalid_argument`, 숫자가 아니면 400이다.
- **사람이 제어를 가져가는 길.** `POST /v1/control/take`와 `release`는 control token 말고 `controller` live token으로도 부를 수 있다. live token으로 `take`하면 그 token의 label이 쥔 사람이고 그 token의 연결이 입력을 쥔다. control scope는 몸체에 `by`와 `live_token`(id)을 댄다. `live_token`이 viewer의 것이거나 없는 것이면 400이다. viewer token의 `take`와, 쥐지 않은 live token의 `release`는 403 `forbidden`이다. live token은 그 밖의 경로에서 401이다. agent scope는 live와 control 경로 모두 403이다(§8.3).

### 6.5 내장 viewer

웹 앱의 라이브 뷰는 나중에 noVNC(MPL-2.0)로 만든다. 이번 빌드에서는 daemon이 vendored noVNC를 담은 작은 viewer 페이지를 내준다. 다른 것이 하나도 없어도 사람의 흐름(보기, 제어 가져오기, 돌려주기)을 시험할 수 있게 하려는 것이다.

**[결정, 2026-12-04]** viewer 페이지:

- `GET /live/`가 페이지, `GET /live/{file}`이 그 script, style, noVNC다. token은 주소의 fragment(`/live/#token=...`)로 받는다. fragment는 서버로 가지 않는다. 페이지는 읽자마자 주소에서 지운다. 페이지는 `GET /v1/live/state`(live token을 bearer로)로 상태를 읽어 머리 줄에 보인다.
- 응답에는 엄격한 CSP와 referrer policy, ETag(304)가 붙는다. vendored noVNC는 sha256 test가 지킨다. nb-live를 넣어 daemon이 842,200바이트 커졌고 그 가운데 noVNC가 607,276바이트다.
- 페이지에는 "Take control"과 "Hand back" 버튼이 있다. 키는 noVNC의 canvas가 아니라 숨은 text area(`#ime`)로 받는다. 입력기와 붙여넣기는 아래 두 항목이다.
- 확인(2026-12-04): 컨테이너 안의 Chromium과 데스크톱 앱의 브라우저 pane에서 viewer token으로 열었다. 연결되었고, 머리 줄이 "The agent drives; your input is not sent"였고, 원격 Chromium이 보였고, console 오류가 없었고, 주소의 `#token=`이 곧바로 사라졌다. 소유자가 controller 링크로 열어 제어를 가져갔다가 7분 뒤 "Hand back"으로 돌려주었고, 돌려받은 뒤 첫 결과가 `[control]` 줄로 시작했다.
- e2e의 `live::` 경우들은 RFB 3.8 client로 위 규칙을 본다(§14.3).
- **`scripts/live.sh`.** 개발 컨테이너 `budeul-browser-dev`(또는 `BUDEUL_BROWSER_LIVE_NAME`)의 라이브 뷰를 사람에게 연다. 기본은 1시간짜리 controller 링크이고 `viewer`, `--label`, `--ttl`을 받는다. token은 `podman exec … live-token`에서 script의 메모리로, 거기서 개인 임시 디렉터리의 mode 600 페이지로 가고, 그 페이지가 `/live/#token=...`로 넘긴다. 페이지는 연 뒤 30초에 지운다. 64 hex가 아닌 token과 127.0.0.1:173xx에 내지 않은 port는 거절한다. 확인(2026-12-04): 진짜 컨테이너에 PATH 맨 앞의 가짜 `open`으로 돌려, 700 디렉터리 안에 mode 600 페이지가 생기고 그 안에 64 hex token과 `127.0.0.1:17310/live/`가 들어 있고, `open`의 인자에는 token이 없고, 30초 뒤 페이지와 디렉터리가 지워진 것을 보았다(controller 기본과 `viewer --ttl 60`, 둘 다 뒤에 취소함). 소유자가 자기 Mac의 브라우저로 열어 썼다(아래 입력기의 "사람이 해 본 것").

**[결정, 2026-12-04] 입력기: 한국어, 일본어, 중국어**(`crates/nb-live/viewer/ime.js`). viewer 안의 일이고 서버와 wire 형식과는 상관없다.

- **숨은 칸이 필요한 이유.** noVNC의 canvas는 편집할 수 없으므로 사람의 입력기가 거기서 조합하지 않는다. canvas에 focus가 있으면 키를 누를 때마다 그 낱자모가 keysym 하나로 가고, 입력기가 없는 원격 Chromium은 keysym마다 글자 하나를 만든다(낱자모 keysym 하나가 낱자모 하나로 닿는 것을 확인했다).
- **숨은 칸.** 키는 숨은 text area(`#ime`)로 받는다. noVNC의 `Keyboard`가 거기서 키를 읽으므로 평범한 키, 단축키, macOS 키 대응, caps lock은 noVNC 그대로다. `rfb.focusOnClick`은 끄고, 사람이 입력을 쥘 때와 화면을 누를 때마다 그 칸이 focus를 받는다.
- **`ime.js`가 붙드는 것과 치는 것.** `Composer`는 noVNC의 handler보다 먼저 등록되어, 입력기의 키 누름(keyCode 229나 `Process`, `isComposing`, 조합이 도는 동안의 모든 키)을 noVNC에 주지 않는다. 조합이 확정한 글을 친다. 조합 없이 들어온 글(`insertText`: 휴대폰 자판, 이모지 고르개, 받아쓰기)도 친다. 화면을 누르면 먼저 조합 중인 글을 치고 조합을 끝내서, click이 글을 앞지르지 못한다. 돌려줄 때 조합 중인 글은 버린다. 조합하는 동안 그 칸이 마지막으로 누른 자리에 글을 보이고, 입력기의 후보 창도 거기 열린다. 일본어와 중국어도 같은 길이다. 변환에 쓰는 키(Space, Enter, 화살표, 후보 번호)는 사람의 입력기에 남고 보내지 않는다.
- **keysym.** Latin-1은 그대로, 줄바꿈과 tab은 Return과 Tab, 나머지는 Unicode keysym(0x01000000 + code point)이다.
- **속도.** `KeySender`가 모든 키 이벤트를 순서대로 보내되, key map 밖의 keysym은 150 ms마다 16개까지 보낸다. 이유(Xvnc 1.15와 이미지의 key map, n=1씩, 2026-12-04): Xvnc는 그런 keysym에 쓸 빈 key code가 19개이고 가장 오래된 것을 다시 쓴다. 원격 Chromium은 key map을 늦게 읽으므로, 새 글자 19개를 넘는 묶음은 뒤 글자로 바뀌어 나왔다. 한 번에 10, 16, 19개는 맞았고 24개는 5개, 40개는 21개, 300개는 모두 틀렸다. 10개 묶음 사이에 Xvnc 왕복을 두자 60개가 맞았다.
- viewer role과 입력을 쥐지 않은 사람은 여전히 아무것도 보내지 못한다. 키는 `rfb.sendKey`로 가고 noVNC는 `viewOnly`에서 그것을 버리며, 서버의 filter(§6.3)는 그대로다.
- **흉내로 확인한 것.** Node 시험 `crates/nb-live/tests/viewer/ime.test.mjs` 9개가 Chrome이 내는 이벤트 순서를 넣는다("한글"과 macOS의 두 번 Enter, 로마자에서 변환한 "日本", 병음의 "中国", 평범한 키와 Ctrl+C, click 전의 확정, 돌려줄 때 버림, 이모지 `insertText`, Firefox의 늦은 `input`, 가짜 시계의 속도). 시험마다 그 부분을 빼면 실패한다. cargo는 이 시험을 돌리지 않는다(§14.3). 컨테이너(n=1, 2026-12-04): 진짜 viewer 페이지를 상자 안 Chromium의 뒤 탭에 열고, 사람의 입력기를 CDP `Input.imeSetComposition`과 `Input.insertText`로 흉내 냈다. 이 둘은 Chromium의 입력기 경로로 페이지에 진짜 조합 이벤트를 낸다. 원격 입력란이 "한글"을, 이어서 "日本中国"를 받았다. 조합 중의 click은 "가"를 먼저 보냈다. 한 번에 확정한 새 음절 40개가 0.4초에 모두 맞게 닿았다. viewer role은 아무것도 보내지 않았다.
- **사람이 해 본 것.** 소유자가 2026-12-04에 자기 Mac의 기본 브라우저에서 `scripts/live.sh`로 라이브 뷰를 열고, 약 1분 제어를 쥐었다가 돌려주었다. 한국어 입력과 Cmd+V가 되느냐는 물음에 "잘 된다"고 답했다. 입력의 증거: 검색 한 번 뒤 주소의 검색어가 낱자모가 아니라 조합된 음절이었다. 그래서 Mac의 한국어 입력기로 치는 보통의 경우는 소유자가 확인했다. 어느 브라우저였는지는 모른다.
- **사람이 아직 해 보지 않은 것.** 이름으로 Safari와 Firefox, Windows와 Linux의 브라우저, 일본어와 중국어 입력기, 휴대폰. 위 흉내의 이벤트 순서는 문서와 CDP의 것이고 OS 입력기에서 기록한 것이 아니므로, 다른 브라우저에서 다를 수 있는 곳이 남는다: 음절의 첫 키가 keyCode 229로 와야 한다(진짜 key code로 오면 그 낱자모는 전처럼 간다). 음절을 끝낸 Enter나 Space가 확정 뒤에 다시 와야 한다(아니면 사람이 Enter를 두 번 누른다). 후보 창의 자리, 한국어 모드의 단축키(Ctrl+ㅊ), dead key도 보지 않았다.
- 한계는 §16에 있다.

**[결정, 2026-12-04] 붙여넣기**(`viewer/paste.js`). 이유: 로그인하는 사람이 비밀번호 관리자에서 비밀번호를 붙여 넣으므로 목표(§2.1)에 필요하다. relay는 확장 클립보드를 브라우저 쪽으로 넘기고(§6.3), 이 페이지가 사람의 클립보드 글을 noVNC에 건넨다.

- **단축키.** 입력을 쥔 동안 Mac에서는 Cmd+V, 그 밖에서는 Ctrl+V가 사람의 클립보드 글을 원격 브라우저에 붙여 넣는다. Shift는 되고(평문 붙여넣기) Alt와 Ctrl+Cmd는 아니다. 자판이 그 자리에 Latin 글자를 주지 않으면(한국어, 러시아어) V가 있는 자리를 본다.
- **동작.** 페이지는 그 단축키를 noVNC에 넘기지 않되 막지도 않아서, 사람의 브라우저가 숨은 칸에 `paste` 이벤트를 낸다. 그 handler는 기본 동작을 막고 `clipboardData.getData('text/plain')`을 읽는다. 빈 글이면 아무것도 하지 않는다. 조합 중인 글을 먼저 확정하고, 다른 모든 키와 순서를 지켜 `rfb.clipboardPasteFrom(text)`로 글을 알린 뒤 원격에 맨 Ctrl+V를 보낸다. 원격이 이미 Control을 쥐고 있으면 그대로 두고, 아니면 V 앞뒤로 Control_L을 누르고 뗀다. 사람이 쥔 다른 modifier는 그동안 떼었다가 V 뒤에 다시 누른다(noVNC는 Cmd를 Alt_L로 보낸다). 짝 없는 surrogate는 U+FFFD가 된다.
- **글만, 63.5 KiB까지.** relay는 64 KiB를 넘는 `ClientCutText`의 연결을 닫는다(§6.3). 그래서 부풀린 provide(길이 4바이트, CRLF 줄바꿈의 UTF-8, NUL)가 64 KiB − 512 = 65,024바이트를 넘으면, 곧 글이 65,019바이트를 넘으면 보내지 않고 notice 칸에 "Not pasted: the text is 68.4 KiB; at most 63.5 KiB can be pasted." 같은 줄을 띄운다. 잘라 보내지 않는다. 다음 take나 돌려주기가 그 줄을 지운다.
- **돌아오는 것은 없다.** 원격의 복사는 막힌 그대로다(§6.3).
- **다른 키.** Mac의 Control+V는 전처럼 원격에 가서 원격 브라우저 자신의 클립보드를 붙인다. Windows와 Linux에서는 Ctrl+V가 사람의 클립보드를 붙이므로, 원격 안에서 복사한 것은 원격의 오른쪽 클릭 메뉴로 붙인다. Xvnc는 알림 때 PRIMARY도 가지므로(SetPrimary 켬) 원격의 가운데 click도 같은 글을 붙인다.
- **사본을 버린다.** 페이지는 noVNC가 가진 글(`_clipboardText`)을 Xvnc에 건넨 직후, 돌려줄 때, 연결이 끊길 때 버린다. 그 뒤 원격의 읽기에는 Xvnc가 자기 사본으로 답하고 페이지에 다시 묻지 않는다(TigerVNC 1.15 소스, `SConnection.cxx`). 글은 기록하지 않는다. viewer role과 입력을 쥐지 않은 사람은 아무것도 붙이지 않는다.
- **흉내로 확인한 것.** Node 시험 `paste.test.mjs` 14개(위 9개와 함께 `node --test crates/nb-live/tests/viewer/*.test.mjs`로 23개), 변이 23개가 모두 잡혔다. 컨테이너(진짜 viewer, n=1씩, 2026-12-04): 상자 안 Chromium(Linux)의 진짜 Ctrl+V가 한국어, 日本語, 中文, 이모지, Latin-1이 섞인 글을 원격 입력란에 온전히 넣었다. Chromium 자신의 클립보드에 다른 글을 둔 채 64자 무작위 글이 relay와 Xvnc를 거쳐 닿았다. 선택한 글을 바꿨다. 70,000자는 거절되고 연결은 남았다. 허용되는 가장 큰 65,019자가 닿았다. 붙여넣은 뒤 평범한 키와 Ctrl+A가 그대로 되었다(눌린 채 남은 키 없음). viewer role은 아무것도 보내지 않았다. Mac 길은 `navigator.platform`을 MacIntel로 바꾸고 Cmd+V를 흉내 내 보았다.
- **사람이 해 본 것.** 소유자가 위 시험에서 Cmd+V도 "잘 된다"고 했다. 붙여넣기에는 소유자의 말만 있고 다른 증거는 없다. 어느 브라우저였는지, 한국어 음절을 조합하는 중의 Cmd+V를 해 보았는지는 모른다. 사람이 아직 해 보지 않은 것: 이름으로 Safari와 Firefox, 조합 중의 Cmd+V(확인되지 않음), 다른 앱에서 복사한 서식 있는 글과 그림만 든 클립보드, Windows와 Linux의 브라우저.

### 6.6 에이전트 입력과 사람 입력

CDP 입력은 renderer로 가고 X 포인터를 움직이지 않는다. X 입력은 focus가 있는 창으로 간다. 둘 사이를 중재하는 것은 없다([CR] `input_handler.cc:749-799`, 코드로 읽음, 실행하지 않음). 그래서 상태 기계가 중재자다. AGENT에서는 사람 입력을 relay가 버리고, HUMAN에서는 에이전트 도구가 거절된다.

## 7. 승인

**[결정]** daemon은 페이지 사실을 낸다. 정책은 밖에서 정한다(StoneTread의 앱 gate, StoneTread 없이 쓸 때는 정책 파일. 이번 빌드에서는 정책 파일 대신 환경 변수다, §8.5). daemon은 행동하는 순간에 그 결정을 강제한다.

### 7.1 범주

| 범주 | 무엇 |
|---|---|
| `payment` | 결제나 주문을 마치는 click이나 submit |
| `publish` | 다른 사람에게 내용을 보낸다: 글, 댓글, 메시지, 메일 |
| `destructive` | 삭제, 취소, 구독 해지 |
| `account_change` | 계정이나 보안 설정 |
| `file_transfer` | upload, download |

- **[결정, 2026-12-04]** 처음 맞는 규칙이 정한다. 규칙은 payment, destructive, account_change, publish, file_transfer 순으로 돈다(`crates/nb-guard`).
- `secret_field`는 v1에서 승인할 수 없다. 에이전트는 password, 일회용 코드, 카드 입력란(목록은 §5.5)에 아예 쓰지 못한다. 사람이 라이브 뷰로 쓴다 [열림](§15 3번).
- 브라우저 권한 요청(알림, 위치, 카메라, 마이크)은 브라우저 정책으로 거절한다(§9.2).
- StoneTread 없이 쓸 때 범주마다 정책은 `ask`, `allow`, `deny` 가운데 하나다(§8.5). `deny`인 범주의 단계는 `denied_by_policy`로 멈추고 승인 길이 없다(§4.9).

### 7.2 best effort와 hard rule

- 분류는 best effort다. 한국어와 영어의 버튼·양식 글, 양식 입력란, 알려진 결제 origin으로 판단한다. 놓치는 경우가 있다 [위험].
- **[결정, 2026-12-04]** guard는 click만이 아니라, form control에 focus가 있을 때의 `press Enter`에도 걸린다. 그 단계는 form의 submit control로 분류하고, form이 없으면 가장 가까운 보내기·제출 버튼으로 분류한다. 구현은 `crates/nb-guard`다.
- **[결정, 2026-12-04]** guard를 묻는 자리(`crates/nb-driver/src/policy.rs`):
  - 무언가를 바꾸는 모든 단계 앞에서 묻는다. 탭이 하나도 없을 때의 `tab new`도 묻는다.
  - `type`의 글에 든 Enter는 그때 focus가 있는 요소를 대상으로 따로 묻는다.
  - guard에 주는 사실(role, 이름, 글, form, origin, 주소)은 지난 캡처가 아니라, 단계가 대상을 확인하는 같은 왕복에서 살아 있는 페이지로 읽는다. 승인은 곧 누를 것에 대한 것이어야 하기 때문이다.
  - `dialog` 단계에는 대화상자의 종류와 메시지를 준다.
- 분류에 기대지 않는 hard rule은 둘이다.
  1. 비밀 입력란 규칙(§5.5).
  2. origin별 엄격 목록(결제 대행사와 은행). 그 origin에서는 submit할 수 있는 모든 click이 승인을 받는다.

**[결정, 2026-12-04] 만든 분류.** 단어 규칙의 자세한 목록은 코드(`crates/nb-guard`)에 있다. 여기에는 무엇을 판단하는지만 적는다.

- **무엇을 보나.** click, Enter(여러 줄 입력란에서는 Ctrl이나 Meta와 함께일 때만), 버튼 위의 Space, 확인한 대화상자. 약한 단어는 단서가 있어야 한다. 주문 단어는 결제 페이지나 금액과 함께, `저장`·`확인`은 계정 페이지에서, `등록`은 글 입력란이나 쓰기 페이지와 함께다. `확인`, `OK`처럼 예라고만 하는 버튼은 대화상자의 질문, 둘레의 글, form 이름의 범주를 따른다. 이름이 없는 submit은 form의 submit 글로 판단한다.
- **form.** 카드 입력란이 있는 form은 버튼 글과 상관없이 payment다. 새 password 입력란이 있으면 account_change다. form 밖 입력란의 Enter는 submit 글, 입력란, form 이름, 그다음 order나 pay 단어가 든 POST action 주소로 판단한다.
- **링크.** 다른 주소로 가는 링크는 결제 동사(`결제하기`, `Place order`)만 payment로 센다. 명사(`결제`, `Pay`)는 페이지만 연다. destructive 규칙은 링크에도 걸린다(옛 게시판은 GET으로 지운다).
- **고르기.** radio는 판단하지 않는다(결제 수단 고르기가 흔하다). checkbox, select, 항목 click은 `choices` 표시가 있는 규칙(마지막 결제 단어, destructive, account)으로만, 그리고 submit control이 있는 form이 기다리지 않을 때만 판단한다. 곧바로 적용되는 `switch`는 click처럼 판단한다.
- **엄격 목록.** 34개 host가 코드에 있고 각각 출처가 있다(`src/strict.rs`. KG이니시스, NHN KCP, NICE페이, 국내 은행 몇 곳, Stripe, PayPal, Adyen, Square, Klarna, Amazon Pay). `BUDEUL_BROWSER_GUARD_STRICT_ORIGINS`는 host를 더한다(하위 domain과 모든 port를 덮고 256개까지). 페이지 origin, 대상 프레임과 그 위의 모든 프레임 origin, popup을 연 페이지의 origin, form이 보내는 곳이 목록에 있으면 엄격 규칙이 걸린다. 엄격 origin에서는 버튼, 링크, 메뉴 항목, role 없는 요소의 click, 모든 Enter, alert가 아닌 대화상자 확인이 승인을 받는다. 페이지 단축키(`#`, `e`, Delete)도 엄격 origin에서만 판단한다. `deny`는 엄격 규칙보다 앞서고, `allow`는 엄격 규칙을 열지 않는다.
- **넣지 않은 후보.** 네이버페이, 카카오페이, 토스페이먼츠, 포트원 등의 host는 인용할 출처를 찾지 못해 코드에 없다. 쓰려면 설정으로 더한다 [열림] (§15).
- **잰 것**(guard의 자기 표 `crates/nb-guard/tests/table.rs` 312행, 2026-12-04. 다른 페이지에 대해서는 말하지 않는다): precision 158/159, recall 158/162. 남은 false alarm은 주소에 `/order/`가 든 장바구니의 `주문하기`, 놓친 넷은 단서 없는 한 번 click `구매하기`, 질문을 모르는 `확인`, 문의 form의 `제출`, 페이지 자체의 `#` 단축키다.
- **비용**(release 빌드, Apple silicon, 200,000번, 3회, 2026-12-04): 판단하지 않는 click `검색` 8.4–8.6 µs, 8개 `fill` 묶음 0.04 µs.

### 7.3 StoneTread 없는 흐름

1. 에이전트가 `act`를 부른다. 승인이 필요한 단계에 token이 없다.
2. 묶음이 그 단계에서 `approval_required`로 멈춘다. 결과에는 사실(§7.6)과 approval id가 있다. `GET /v1/events`에 `approval_needed`가 나간다.
3. control scope를 가진 쪽(사람, QA를 지켜보는 쪽, CLI)이 `GET /v1/approvals`로 기다리는 승인을 보고, `POST /v1/approvals`로 승인하고 token을 받는다.
4. token을 실은 두 번째 `act`가 그 단계를 실행한다.

QA 세션과 CLI가 이 흐름을 그대로 쓴다.

**[결정, 2026-12-04]** 만든 것.

- `POST /v1/approvals {approval_id, approved_by, call_id?, step?}`가 `{token, expires_at_ms}`를 돌려준다. `approved_by`는 꼭 있어야 하고 80자까지다. `call_id`와 `step`은 둘 다 주거나 둘 다 빼고, 주면 그 호출의 그 단계에만 쓰인다. 두 번째 `act`는 새 `call_id`를 쓴다. 같은 `call_id`면 journal이 첫 결과를 돌려주기 때문이다(§4.8).
- `GET /v1/approvals`는 기다리는 승인을 오래된 것부터 `{approvals: [{사실…, asked_at_ms, expires_at_ms, approved}]}`로 보인다.
- token은 `nbt_`와 64 hex이고 `BUDEUL_BROWSER_APPROVAL_TTL`(기본 300초, 1~3600) 동안 쓸 수 있다. 단계 하나를 한 번, 승인한 문서에서만 연다. reload나 바뀐 주소는 `page_changed`다. 쓰지 않은 승인을 다시 승인하면 새 token이 앞 token을 대신하고, 앞 token은 "더 새 승인으로 바뀌었다"로 거절된다.
- 같은 사실(fingerprint)의 승인은 호출을 넘어 하나만 기다린다. 다시 물으면 같은 id다. 기다리는 승인은 24시간, 256개까지다. 1분에 새 승인이 16개를 넘으면 단계는 여전히 `approval_required`로 멈추지만 id를 두지 않고, 그 id의 승인은 429 `busy`다(확인, Chromium, 2026-12-04: 같은 분의 18개 가운데 15개 200, 3개 429).
- 승인으로 돈 단계는 receipt `{"type": "approved", "approval_id", "by"}`를 맨 앞에 싣고, 단계 줄이 `approved by "김철수" (approval a…)`라고 말한다. journal과 trace에 함께 남는다.
- token 값은 journal, trace, log 어디에도 쓰지 않는다(§4.8). 승인, 기다리는 목록, token은 메모리에만 있어 재시작이 모두 잊는다(안전한 쪽).
- 모델이 token을 직접 실어야 하므로, MCP와 CLI의 `act` 스키마에는 `approval` 인자가 있다. StoneTread adapter의 스키마에는 없다(§7.4).

### 7.4 StoneTread 흐름

StoneTread의 동작은 모두 [ST]에서 확인한 사실이다(`builder.rs:157-170`, `tools.rs:536-551`, `runtime.md:311-313, 335, 535-562`).

1. 앱 gate(Runtime에 등록하는 async 함수. 호출의 인자를 받고 I/O를 할 수 있다)가 호출과 인자를 받는다. gate는 gateway를 거쳐 `POST /v1/preflight`를 부른다.
2. 승인이 필요하면 gate는 사실로 만든 문장과 remember key `browser/<category>/<origin>`을 담은 `Approval`을 돌려준다.
3. run은 interrupt로 끝난다. 사람이 답한다.
4. 아무 worker의 이어지는 run이 저장된 인자로 호출을 실행한다.
5. adapter가 daemon에 token을 청하고 `act`를 부른다.

**[해석]** 빈 곳 채우기:

- token을 청하는 일은 서버 안의 adapter가 gateway module의 control token으로 한다. 모델은 token을 보지 않는다. 그래서 서버 프로세스는 두 scope를 다 가진다. 그 안에서 agent scope와 control scope는 코드 경로로 나뉜다.
- preflight는 승인이 필요한 단계마다 사실과 approval id를 돌려준다. adapter는 그 approval id와 `call_id = tool_call_id`, 단계 번호로 token을 청한다.
- remember된 승인(grant)으로 gate가 사람에게 묻지 않고 통과시킨 경우에도 adapter는 token을 청한다. gate의 결정이 정책이고, daemon의 몫은 그 결정이 그 페이지, 그 대상에 대한 것인지 확인하는 것이다.
- preflight는 지금 페이지에 대어 단계를 분류한다. 앞 단계가 페이지를 바꾸는 묶음이면 뒤 단계를 미리 판단하지 못할 수 있다. 그런 단계는 실행 순간의 daemon guard가 `approval_required`로 멈추고, 모델의 다음 호출이 다시 gate를 지난다.

**[결정, 2026-12-04] 만든 preflight**(`POST /v1/preflight {call_id, arguments}`, control scope).

- 단계마다 판정 `allowed`, `approval_required`(뒤의 `act`가 멈출 approval id와 함께), `denied`, `unknown`(`why`와 함께) 가운데 하나를 돌려준다. 아무것도 건드리지 않는다.
- 페이지를 바꾸는 첫 단계까지만 지금 페이지에 대어 판단한다. 그 뒤는 `unknown` "step 2 comes first and may change the page"다.
- 같은 호출에서 `fill`, `select`, `check`, `type` 뒤에 오는 guard 단계는 `unknown`이고 id가 없다. 보낼 값이 아직 페이지에 없어서 값에 묶은 승인을 만들 수 없기 때문이다(§7.5).
- 탭이 봇 확인이면 409 `bot_check`, HUMAN이나 PAUSED이면 409다. `call_id`로 등록되어 `POST /v1/cancel`로 취소할 수 있다(503 `cancelled`).
- 한계(받아들임): preflight는 ref가 이름 대는 요소를 판단한다. `act`는 요소를 보이게 한 뒤 누름이 그 점에서 닿는 요소를 판단한다. preflight는 스크롤하면 안 되므로 그 점을 모른다. 그래서 가운데에 "삭제하기" 버튼이 든 카드는 preflight가 `allowed`라 하고 `act`가 `approval_required`로 멈춘다(확인, Chromium). 안전한 쪽은 `act`다.
- remember key는 StoneTread의 grant key 규칙(공백 없는 인쇄 가능 ASCII 1~128자)을 지켜야 한다([ST] `stonetread-core/src/grant.rs:16-19`). 어긋나면 gate가 `PERMISSION_NOT_CHECKED`로 호출을 거절한다([ST] `docs/design/runtime.md:480-484`). 그래서 origin은 ASCII(punycode) 형태로 쓰고, 128자를 넘으면 줄인다.

### 7.5 묶기(binding)

승인은 call id, 단계, 페이지 origin과 URL, 대상의 fingerprint(role, 이름, 글, 문서)에 묶인다. 실행할 때 daemon이 비교한다. 페이지나 대상이 다르면 `page_changed`로 실패하고 아무것도 누르지 않는다.

**[결정, 2026-12-04]** 만든 묶기.

- 묶는 것: origin, 주소, 문서, 행동, 범주, 대상의 role·이름·글·`href`·`download`·type·둘레의 글·노드, 프레임들, popup을 연 페이지, form(이름, 보내는 곳, method, submit 글), 대화상자, 그리고 form이 보내는 값. 제목은 묶지 않는다. key를 쓴 128 bit hash로 정확히 비교한다. 승인 때 알던 것이 쓸 때 없으면 바뀐 것이다. 승인 때 몰랐던 것은 비교하지 않는다.
- **값.** 승인은 보내는 값을 덮는다. fingerprint는 비밀이 아닌 (이름, 값) 쌍을 순서대로 hash한 것과 채워진 비밀 입력란의 수를 담는다. 금액 하나가 바뀌거나 PIN이 비면 `page_changed`(다른 점 `values`)이고 아무것도 쓰지 않는다. 승인 때 값이 있었는데 쓸 때 없거나 그 반대여도 `page_changed`다. 그래서 driver는 preflight와 `act` 모두에 값을 보낸다.
- 확인: guard의 test(`an_approval_covers_the_values_the_form_sends`)와 Chromium에서의 확인(`GET /v1/approvals`가 form 값을 보이고 카드 비밀번호는 `<hidden>`).
- 한계:
  - 묶은 사실 밖의 변화는 보지 않는다. 주소, 문서, 대상, 둘레의 글, 값이 같은데 화면의 합계만 바뀐 것이 그렇다.
  - 이어지는 확인 단계(§4.7)는 무엇을 묻든 덮는다. 끼워 파는 질문도 덮는다.
  - 글은 앞 2,048자와 뒤 2,048자만 읽는다.
  - 30개 넘는 값은 tree 순서로 앞의 것만 보인다. 페이지가 숨은 입력란을 앞에 둘 수 있다. 모두 묶이기는 한다.
  - 프레임은 앞의 8개만 보이고 모두 묶는다.
  - 글을 보이는 대로 거짓으로 적은 페이지는 엄격 origin에서만 잡힌다. 대화상자를 닫을 때 일을 하는 페이지는 잡지 못한다.
  - `goto`는 가는 곳으로 판단하지 않는다.
  - `textarea`와 편집 가능한 내용의 Enter는 판단하지 않는다. Enter로 보내는 채팅 입력란은 지켜지지 않는다.
  - 저장하는 radio group은 판단하지 않는다.
  - 질문하는 modal 안에서 예 단어가 아닌 버튼(`구매`)은 질문이 아니라 자기 글로 판단한다.
  - 표의 행에서 읽은 둘레의 글은 칸 사이에 공백이 없다(`…10,900원해지`).

이유: StoneTread는 승인된 호출을 실행하기 전에 도구, 스키마, 계정, gate를 다시 보지만 페이지는 보지 않는다([ST] `runtime.md:535-562`).

### 7.6 사람이 보는 것

- StoneTread의 승인은 문장 하나와 도구 이름, 인자만 싣는다([ST] `gate.rs:38-58`, `question.rs:157-237`). 지금 웹의 승인 카드는 제목, 설명 문자열, 결제 블록을 보인다([WEB] `approval.tsx:152-198`).
- **[결정]** 문장이 사실을 말로 담는다. 웹은 tool call id로 gateway에 대기 중인 단계의 미리보기(대상을 표시한 스크린샷, origin, 읽을 수 있으면 금액)를 더 청한다. 미리보기는 덤이고, 글만으로 결정할 수 있어야 한다.
- **[해석]** 미리보기는 preflight가 만들어 call id로 두고, `GET /v1/screenshot`이 call id로 내준다. 끝점의 정확한 모양은 서버 통합 때 정한다.

**[결정, 2026-12-04]** 만든 것.

- 사실은 `GuardedStep {step, origin, url, title, target? {role, name, text?}, category?, approval_id?, reason?, context?}`와 묶은 사실(`BoundFacts`)이다. `BoundFacts`: 대상이 든 프레임들의 origin(8개까지 보인다), 링크 주소(`href`), form의 이름과 보내는 곳과 method, origin 없는 페이지(`about:blank`, `blob:`)를 연 페이지의 origin, modal의 질문, `dialog` 단계면 대화상자를 연 요소 둘레의 글, 고른 항목, 보내는 값(30개까지, 각 200자에서 자름, 비밀은 `<hidden>`). 주소에서 userinfo는 뺀다.
  - `reason`은 맞은 규칙을 말한다(`"결제하기" in the target's name (rule payment/final-ko)`).
  - `context`는 대상 둘레의 글이고, 대화상자면 그 메시지다.
- 글 줄: `[approval] a143911029903735 waits for a person: payment · button "결제하기" · page "주문/결제 - budeul 마켓" · http://127.0.0.1:18080 · because "결제하기" in the target's name (rule payment/final-ko)`. 둘레의 글이 있으면 `because` 앞에 ` · around it "…"`가 온다. popup이면 "opened by …", 프레임이면 "in a frame of …"를 말한다.
- 같은 사실이 단계의 `data.steps[].approval`, `approval_needed` 이벤트의 `facts`, preflight의 단계마다, `GET /v1/approvals`에 실린다. `deny`로 멈춘 단계도 같은 사실을 싣고 approval id와 이벤트가 없다.
- **지금 화면.** 미리보기는 아직 call id로 두지 않는다. 지금 있는 것은 `GET /v1/screenshot[?tab=tN]`(control scope)이다. 지금 화면을 JPEG(quality 80)로 준다. 엄격 origin에서도 답한다. 사람이 청하는 것이고 저장하지 않기 때문이다. 사람이 쥔 동안은 409로 거절한다. trace는 엄격 origin의 그림을 찍지 않는다(§11).

## 8. daemon 인터페이스

### 8.1 HTTP

- HTTP/1.1과 JSON이다.
- `POST /v1/tools/{snapshot|act|find|extract|request_help}`는 도구 인자와 envelope(`call_id`, 호출한 쪽의 라벨)을 받고 `{ok, text, data, error}`를 돌려준다.
  - `text`는 모델에게 줄 평문이고 daemon만 만든다(§4.1).
  - `data`는 같은 결과의 구조화된 형태다. 결과를 만들기 전에 실패하면 없다.
  - `error`는 §4.9의 코드와 문장을 담는다. `ok`는 `error`가 없을 때만 true다.
  - 정확한 field 이름은 `nb-api`가 정한다.
- HTTP 상태: 도구가 §4.9 첫 표의 오류로 끝나도 200과 `ok: false`다. HTTP 오류는 전송과 권한의 것이고, 본문은 `{ok: false, error}`다.
  - **[결정, 2026-12-04]** 인자가 스키마에 맞지 않으면 400 `invalid_argument`, token이 없거나 틀리면 401 `unauthorized`, scope가 모자라면 403 `forbidden`이다(§4.9 둘째 표).
  - **[결정, 2026-12-04]** 모르는 경로나 id는 404, 지금 상태에서 할 수 없는 제어 요청은 409(`wrong_state`, `human_in_control`, `paused`, `bot_check`)다. 그 밖의 상태는 §4.9 둘째 표와 그 아래 문단에 있다.
  - **[결정, 2026-12-04]** daemon이 내는 HTTP 오류는 모두 본문이 `{ok: false, error}`다. 없는 경로 404, 받지 않는 메서드 405, 읽지 못한 본문 400, 늦은 본문 408, 큰 본문 413은 `invalid_argument`이고, 401은 `WWW-Authenticate: Bearer`를 함께 보낸다.
- **[결정, 2026-12-04] 서버 한도**(`crates/nb-daemon/src/http/serve.rs`의 `LIMITS`). 멈춘 client가 probe나 에이전트를 막지 못하게 하려는 것이다.
  - 요청 머리는 연결이 열린 때나 앞 응답 뒤부터 10초 안에 다 와야 한다. 이것이 keep-alive 연결이 쉴 수 있는 시간이기도 하다. 본문은 머리 뒤 10초 안에 와야 한다.
  - 본문은 1 MiB, 머리는 16 KiB까지다.
  - 리스너마다 연결은 64개까지다. 다 차면 새 연결이 요청 밖에 있는 가장 오래된 연결을 닫는다. 64개가 모두 요청 안에 있을 때만 새 연결이 기다린다.
  - TCP keepalive는 30초 뒤 10초 간격으로 세 번이다.
  - 확인(한 번): 머리를 반만 보낸 TCP 연결 200개 뒤에 새 `/healthz`가 0.04초에 답했다. 200개 가운데 137개는 곧바로, 63개는 10초에 닫혔다. 이 한도가 없던 빌드에서는 200개가 45초 뒤에도 모두 열려 있었다.
  - **[결정, 2026-12-04]** 너무 큰 본문은 거절하기 전에 256 KiB까지, 1초까지 더 읽어 버린다. 읽지 않은 바이트를 둔 채 닫으면 연결이 reset되어 client가 413을 받지 못하는 때가 있었다(e2e에서 가끔 실패한 413).
  - **[결정, 2026-12-04]** TCP의 agent scope는 도는 호출 16개까지다. 17번째는 기다리지 않고 503 `busy`와 `Retry-After: 1`이다. 에이전트의 긴 호출이 64개 연결을 모두 차지해 사람의 `take`, 라이브 뷰, health check가 자리를 잃지 않게 하려는 것이다. `agent.sock`은 다른 누구도 쓰지 않으므로 이 한도가 없다. 확인(컨테이너): 16개의 긴 `act` 뒤 17번째는 곧바로 503이었다.

### 8.2 끝점

| 메서드와 경로 | 하는 일 | 필요한 것 |
|---|---|---|
| `POST /v1/tools/snapshot` 외 도구 넷 | 다섯 도구 | agent 또는 control |
| `POST /mcp` | Streamable HTTP의 다섯 도구(§8.8), TCP에서만 제공 | agent 또는 control bearer |
| `GET /v1/state` | `{control, since_ms, holder, holder_live_token, help, browser, tabs, last_human}`: 제어 상태, 도움 요청, 탭, 사람이 제어한 마지막 구간 | control |
| `POST /v1/control/take` | 사람이 제어를 가져간다(§6.1, §6.4) | control 또는 `controller` live token |
| `POST /v1/control/release` | 제어를 돌려준다 | control 또는 쥔 `controller` live token |
| `POST /v1/control/pause` | 에이전트를 멈춘다 | control |
| `POST /v1/control/resume` | 다시 돌린다 | control |
| `POST /v1/live-tokens` | live token을 만든다(§6.4) | control |
| `DELETE /v1/live-tokens/{id}` | live token을 거둔다(§6.4) | control |
| `GET /v1/live` | 라이브 뷰 WebSocket(RFB). token은 `Sec-WebSocket-Protocol`이나 bearer(§6.4) | live token |
| `GET /v1/live/state` | viewer 페이지가 보이는 상태 | live token(bearer) |
| `GET /live/`, `GET /live/{file}` | 내장 viewer 페이지와 그 파일(§6.5). token은 주소의 fragment로 페이지에만 간다 | 없음 |
| `POST /v1/preflight` | 계획한 `act`의 단계별 판정과 사실(§7.4) | control |
| `GET /v1/approvals` | 기다리는 승인(§7.3) | control |
| `POST /v1/approvals` | 승인 token을 만든다(§7.3) | control |
| `GET /v1/events` | server-sent events: `help_requested`, `control_changed`, `approval_needed`, `browser_restarted`, `lagged` | control |
| `GET /v1/trace/{call_id}`, `GET /v1/trace/{call_id}/{before.jpg,after.jpg}` | 그 호출의 trace와 그림(§11) | control |
| `GET /v1/screenshot[?tab=tN]` | 지금 화면, JPEG quality 80(§7.6) | control |
| `POST /v1/cancel` | 호출을 취소한다 | control |
| `GET /v1/info` | 버전과 상태: daemon 버전과 uptime, Chromium 버전과 상태, pid, 재시작 수, 화면, 언어, 시간대 | control |
| `GET /healthz` | 살아 있는지(liveness). daemon이 살아 있으면 늘 200 | 없음 |
| `GET /readyz` | 준비됐는지(readiness). Chromium이 붙어 돌 때만 200, 시작·재시작·정지 중에는 503 | 없음 |
| `POST /v1/dev/cdp` | 개발용. CDP 명령 하나를 그대로 보내고 답을 돌려준다. `BUDEUL_BROWSER_DEV_CDP=1`일 때만 있다 | control |

- **[결정, 2026-12-04]** `/healthz`는 liveness, `/readyz`는 readiness다. 둘 다 token 없이 답한다. Kubernetes probe가 쓰기 때문이다. 다른 끝점이 모두 token을 요구하는 것의 예외이고, live token 끝점도 예외다. 본문은 둘 다 `{ok, browser}`이고, `browser`는 `starting`, `running`, `restarting`, `stopping` 가운데 하나다. 둘로 나눈 이유: `/healthz` 하나가 Chromium이 붙어 있을 때만 성공하면, Chromium을 다시 띄우는 backoff 동안 liveness probe가 실패해 daemon이 이미 회복하는 중에 pod가 죽는다.
- **[결정, 2026-12-04]** `POST /v1/dev/cdp`:
  - `{method, params, session_id}`를 받아 브라우저에 그대로 보내고 CDP의 답을 돌려준다. 쓰는 곳은 nb-driver의 시험 자료를 기록하는 `crates/nb-driver/testdata/record.py`와 개발이다. 시험은 쓰지 않는다.
  - 부르는 쪽에 프로필과 쿠키를 포함한 브라우저 전체를 넘긴다. 그래서 control scope만 부르고, 기본으로 꺼져 있고, 꺼져 있으면 경로가 없다.
  - 배포하는 manifest에서는 반드시 꺼 둔다(§10). 켜 두면 control scope를 가진 쪽이 브라우저에 아무 CDP 명령이나 보낼 수 있다(§3.3의 예외).
- **[해석]** `POST /v1/cancel`은 `{call_id}`를 받는다. client가 도구 요청의 연결을 닫아도 그 호출은 취소된다. agent scope만 가진 MCP stdio 프로세스는 이 길로 취소한다. **[결정, 2026-12-04]** `{}`이면 도는 모든 호출을 취소한다. 차례를 기다리는 호출도 취소된다. 답은 `{cancelled: [ids]}`다. 같은 `call_id`의 `act`를 다른 요청도 기다리면, 연결이 끊긴 요청 하나는 그것을 취소하지 않는다(§4.8). 모든 단계를 이미 돈 호출은 멈출 것이 없으므로 `cancelled`에 들지 않는다. `preflight`도 `call_id`로 취소된다. `request_help`는 연결이 끊겨도 30초 서 있다(§4.6).
- **[결정, 2026-12-04] 이벤트 stream.** 처음에 `: subscribed` 주석을 보내고, 할 말이 없으면 15초마다 `: alive`를 보낸다. 지난 이벤트를 다시 보내지 않고 두지도 않는다. stream은 8개까지이고, 넘으면 가장 오래된 stream이 끝난다. 256개 넘게 뒤처진 stream은 `lagged {missed}`를 받는다. 이벤트 줄은 `event: <이름>`, `data: <JSON 한 줄>`이다.

### 8.3 두 scope

- agent scope는 다섯 도구를 부르고 그 밖에는 아무것도 하지 못한다.
- control scope는 모든 것을 한다.
- **[결정]** agent scope만 가진 것은 자기 행동을 승인하거나, 제어를 가져가거나, 라이브 뷰를 보거나, trace를 읽을 수 없다. 이유: 페이지의 글을 읽는 쪽이 자기 행동을 승인할 수 있으면 승인이 무의미하다. 라이브 뷰와 trace에는 사람이 친 값이나 화면이 담길 수 있다.
- **[결정, 2026-12-04]** 셋째로 live token이 있다(§6.4). 한 사람의 라이브 뷰를 위한 것이고, `GET /v1/live`, `GET /v1/live/state`, 그리고 `controller`면 `take`와 `release` 둘만 연다. 다른 경로에서는 401이다. `agent.sock`에서는 live token이 통하지 않는다. agent scope로 control이나 live 경로를 부르면 403이다(e2e `control::` 경우가 경로마다 본다).

### 8.4 소켓, 포트, token

- `/run/budeul-browser/agent.sock`: 다섯 도구만.
- `/run/budeul-browser/control.sock`: 모든 것.
- TCP 리스너 하나, 기본 포트 7310. 도구는 agent token이나 control token을, 나머지는 control token을 받는다. token은 `Authorization: Bearer`로 받는다 **[해석]**.
- token은 pod마다 다르다. **[결정, 2026-12-04]** daemon은 token을 파일(`BUDEUL_BROWSER_AGENT_TOKEN_FILE`, `BUDEUL_BROWSER_CONTROL_TOKEN_FILE`)이나 환경 변수(`BUDEUL_BROWSER_AGENT_TOKEN`, `BUDEUL_BROWSER_CONTROL_TOKEN`)에서 읽는다. 한 token을 둘 다로 주면 시작하지 않는다. 클러스터에서는 Kubernetes Secret을 파일로 mount한다. 개발 스크립트는 podman secret을 daemon 사용자(uid 1000)만 읽는 0400 파일로 mount한다.
- **[결정, 2026-12-04]** daemon이 띄우는 Xvnc, openbox, Chromium은 daemon의 환경을 물려받지 않는다. `PATH`, `HOME`, `LANG`, `LANGUAGE`, `LC_ALL`, `TMPDIR`이 있으면 그것만 받고, daemon이 정하는 `DISPLAY`, `XAUTHORITY`, `TZ`를 더한다. 그래서 `BUDEUL_BROWSER_*` 변수(token이나 token 파일 경로)는 자식에게 가지 않는다. 이유: Chromium은 환경을 crash handler와 helper에 넘기고, crash dump가 그것을 싣는다. 확인: token을 환경 변수로 준 컨테이너에서 Xvnc, openbox, Chromium, crashpad handler의 `/proc/<pid>/environ`에 `BUDEUL_BROWSER_*`가 없었다.
- **[해석]** Unix socket에는 token이 없다. 파일 권한이 막는다. `control.sock`은 daemon 사용자만 연다. `agent.sock`은 pod 안의 다른 사용자도 열 수 있다. 권한은 `agent.sock` 0666, `control.sock` 0600, 라이브 뷰용 `vnc.sock` 0600이다(§6.2).
- **[결정, 2026-12-04]** 에이전트 대신 도는 것(MCP 서버, CLI의 도구 subcommand)은 컨테이너 안에서 비특권 사용자(65534)로 돈다. 그 사용자는 `agent.sock`은 열지만 `control.sock`, token 파일, X display는 열지 못한다(§9.1).
- **[결정, 2026-12-04]** run 디렉터리(`/run/budeul-browser`)는 daemon 사용자의 것이어야 하고, daemon이 만들거나 0755로 맞춘다. 다른 사용자의 것이거나 디렉터리가 아니면 daemon은 누구의 것인지 말하고 시작하지 않는다. X display의 쿠키 파일 `xauthority`(0600)도 여기 있다.
- token 규칙: 32자 이상이고 공백이 없다. agent token과 control token은 달라야 한다. token이 없으면 TCP 리스너는 `/healthz`와 `/readyz`만 답한다.
- `scripts/run.sh`는 개발 컨테이너를 교체하기 전에 `.dev-tokens.env`에서 두 키와 값을 확인한다. 키가 누락되거나 중복되거나 토큰 규칙을 만족하지 못하면 기존 컨테이너와 secret을 그대로 두고 중단한다. `--stop`에는 토큰 파일이 필요 없다.

### 8.5 설정

환경 변수와, 있으면 정책 파일로 정한다. 변수 이름과 기본값은 구현이 정한다. 지금의 표는 `crates/nb-daemon/src/config.rs` 머리에 있고, README가 그곳을 가리킨다.

- 화면 크기, 언어, 시간대.
- 한도: 탭 수(`BUDEUL_BROWSER_TAB_LIMIT`, 기본 8, 1~64), 단계 시간(`BUDEUL_BROWSER_STEP_TIMEOUT`, 초, 기본 10, 1~120), 묶음 시간(`BUDEUL_BROWSER_BATCH_TIMEOUT`, 초, 기본 30, 1~120).
- 범주별 guard 정책(`ask`, `allow`, `deny`), 엄격 origin 목록. **[결정, 2026-12-04]** 변수는 아래와 같다(`config.rs`의 표가 기준이다). 이번 빌드에는 정책 파일이 없고, StoneTread 밖에서는 이 변수들이 정책이다. 잘못된 값이면 daemon은 `VARIABLE: problem`을 말하고 시작하지 않는다.

  | 변수 | 기본 | 값 |
  |---|---|---|
  | `BUDEUL_BROWSER_GUARD_PAYMENT`, `_PUBLISH`, `_DESTRUCTIVE`, `_ACCOUNT_CHANGE`, `_FILE_TRANSFER` | `ask` | `ask`, `allow`, `deny` |
  | `BUDEUL_BROWSER_GUARD_STRICT_ORIGINS` | 없음 | 코드의 34개에 더할 host, 쉼표로 나눈다. 256개까지(§7.2) |
  | `BUDEUL_BROWSER_APPROVAL_TTL` | 300 | 승인 token의 초, 1~3600 |
  | `BUDEUL_BROWSER_HELP_TIMEOUT` | 600 | `request_help`가 사람을 기다리는 초, 1~86400 |
  | `BUDEUL_BROWSER_CONTROL_IDLE` | 600 | 쥔 사람이 입력 없이 둘 수 있는 초, 1~86400 |
  | `BUDEUL_BROWSER_TRACE` | 1 | `0`이면 trace를 남기지 않는다(§11) |
- 이 컨테이너 자신의 loopback을 열 수 있는지. **[결정, 2026-12-04]** `BUDEUL_BROWSER_ALLOW_LOOPBACK=1`이면 연다. 기본은 꺼짐이고, 끝에서 끝 시험과 fixture를 쓰는 개발 컨테이너가 켠다(§8.6, §14.3). 사설 주소를 여는 설정은 없다. 없앤 변수 `BUDEUL_BROWSER_ALLOW_PRIVATE`(loopback과 사설 주소를 열던 것)가 `0`이나 `false`가 아닌 값으로 남아 있으면 daemon은 그 이름을 대며 시작하지 않는다(exit 2). 배포가 바란 것을 가졌다고 믿고 돌지 않게 하려는 것이다.
- 개발용 raw CDP 끝점. `BUDEUL_BROWSER_DEV_CDP=1`이면 `POST /v1/dev/cdp`를 낸다. 기본은 꺼짐이다(§8.2).

### 8.6 URL 규칙

`goto`와 `tab new`의 URL은 http와 https만 된다. scheme이 없으면 https로 읽는다.

**[결정, 2026-12-04]**(구현은 `crates/nb-driver/src/address.rs`)

- **읽기.** 주소는 브라우저가 읽는 대로 읽는다. host를 떼어 한 형태로 만든다. 소문자로 바꾸고, percent escape를 풀고, 숫자 host를 IPv4 주소로 읽고(`2130706433`, `0x7f.1`, `0177.0.0.1`, `127.1`은 모두 127.0.0.1), 다른 문자는 `xn--` label로 쓰고, 끝의 점 하나를 뺀다. host는 마지막 `@` 뒤다. 그 형태로 판단하고, 브라우저에는 그 형태로 쓴 주소를 넘긴다.
- **loopback.** 127.0.0.0/8, `::1`, `localhost`, `*.localhost`는 `BUDEUL_BROWSER_ALLOW_LOOPBACK=1`일 때만 연다(§8.5). 이유: podman machine에서 컨테이너는 `host.containers.internal`로 Mac의 loopback에 닿는다.
- **늘 거절.** 어떤 설정도 열지 않는다. 사설(10/8, 172.16/12, 192.168/16), link-local(169.254/16, fe80::/10), CGNAT(100.64/10), unique-local(fc00::/7), site-local(fec0::/10), 지정 안 됨(0.0.0.0/8, `::`), multicast와 예약(224.0.0.0 이상, ff00::/8), 망 안의 NAT64(64:ff9b:1::/48). IPv6 안에 든 IPv4(mapped, compatible, NAT64 64:ff9b::/96)는 그 IPv4가 공인 주소일 때만 연다. loopback 설정도 이 형태의 127.0.0.1은 열지 않는다. 이름으로는 `.local`, `.localdomain`, `.internal`, `.svc`, `.lan`, `.home.arpa`로 끝나는 이름과 점이 없는 이름을 거절한다.
- **이름은 풀지 않는다.** 사설 주소로 풀리는 이름은 `goto`를 지난다. 알려진 한계이고, 아래 commit 뒤 판단이 그 문서를 잡는다. pod의 NetworkPolicy가 이것을 막는 통제다(§10).
- **commit 뒤 판단.** 문서가 commit하면 그 주소와, 응답 이벤트(`Network.responseReceived`, type `Document`)의 `remoteIPAddress`를 같은 규칙으로 다시 판단한다. redirect, 페이지가 시작한 navigation, 링크, 사설 주소로 풀리는 이름이 여기서 걸린다.
  - 최상위 문서가 걸리면 탭을 `about:blank`로 보내고, 빈 문서가 commit할 때까지 탭에서 아무것도 읽지 않는다. 돌던 단계는 `blocked_url`로 실패하고, 결과의 `[events]`가 막았다고 말한다. 그 탭의 관찰은 다른 곳으로 갈 때까지 `[note]`로 그렇다고 말한다.
  - 프레임의 문서가 걸리면 그 프레임을 캡처에서 빼고, `iframe` 줄이 그렇다고 말한다(§4.2).
- **한계(§16).** 걸린 문서는 이미 요청됐고, 탭이 비기 전에 잠깐 돌 수 있다. 빠진 프레임은 페이지 안에서 계속 돌고 읽히지만 않는다. 응답 이벤트에 `remoteIPAddress`가 없으면 주소로만 판단한다. Chromium이 언제 그것을 빼는지는 보지 않았다. driver가 붙을 때 이미 보이던 문서는 commit이 아니라 프레임 트리로 알게 되어 판단하지 않는다. 사설 주소의 proxy 뒤에서는 모든 페이지가 걸린다. 지금 proxy는 어디에도 없다. 문서를 보이지 않는 요청(이미지, `fetch`)은 어느 판단에도 닿지 않는다. 문서 요청을 보내기 전에 가로채는 `Fetch.enable`(type `Document`)은 요청 자체를 막는 더 강한 길로 적어 두고, 하지 않았다.
- Chromium 156에서 본 것(한 번씩): Chromium 스스로는 사설 주소로 가는 navigation을 막지 않았다. 페이지가 시작한 navigation, 링크 click, iframe이 모두 컨테이너 자신의 주소에 있는 daemon의 `/readyz` 본문을 관찰에 보였다. 문서의 `Network.responseReceived`는 `Page.frameNavigated`보다 먼저 오고 `remoteIPAddress`를 싣는다.

### 8.7 CLI `budeul-browser`

- 도구마다, 제어 호출마다 subcommand가 하나다.
- 도구 결과는 daemon의 `text`를 바꾸지 않고 출력한다(§4.1). `--json`이면 구조화된 형태를 출력한다.
- 단계는 stdin의 JSON이나 인자로 받는다.
- 테스트와 QA 세션이 쓰는 바로 그 binary다.
- **[해석]** 기본 연결은 도구에는 `agent.sock`, 제어에는 `control.sock`이다. TCP 주소와 token도 받는다. 정확한 flag, 환경 변수, 종료 코드는 `budeul-browser --help`에 있다.
- **[결정, 2026-12-04]** 기다리는 한도(`crates/nb-cli/src/client.rs`). 도구 호출은 250초다. 차례를 기다리는 120초와 묶음 한도 120초에 여유를 더한 것이다. `request_help`는 한도가 없다. daemon의 `BUDEUL_BROWSER_HELP_TIMEOUT`이 끝내고, 그 전에 연결을 닫으면 요청이 거두어지기 때문이다(§4.6). 사라진 client는 연결이 닫히거나 daemon의 TCP keepalive가 찾는다(§8.1). 나머지(health, info, cancel, 제어 호출)는 30초다. 한도에서 연결을 닫으므로 daemon이 그 호출을 취소한다. `health --ready`는 `/readyz`를 묻는다.
- **[결정, 2026-12-04]** 도구 밖의 subcommand: `state`, `control {take,release,pause,resume}`, `live-token {viewer,controller,revoke}`, `preflight`, `approvals`, `approve`, `events`, `trace`, `screenshot`, `cancel`, `info`. 비밀을 내는 `live-token`과 `approve`는 `--out`이 이름 댄 새 파일(0600, 이미 있으면 거절)에 쓰고, 없으면 stdout에 쓴다. `act`는 token을 `--approval-file`이나 `--approval`로 받는다.

`health`와 `health --ready`는 `--json` 여부와 관계없이 HTTP 상태와 본문의 `{ok, browser}`가 §8.2와 일치하는지 확인한다. 정상 응답은 종료 코드 0, 브라우저가 준비되지 않았다는 유효한 `/readyz` 응답은 1이다. 본문을 해석할 수 없거나 상태가 모순되면 3이다.

### 8.8 MCP

**MCP**(Model Context Protocol)는 모델 도구를 내주는 표준 프로토콜이다.

- **지금.** `budeul-browser mcp`가 같은 다섯 도구를 stdio로 낸다. 도구 결과에는 daemon의 `text`를 그대로 싣는다(§4.1). 목적: MCP를 쓰는 어떤 에이전트 실행기든 오늘 브라우저를 몰 수 있다. 첫 사용자는 QA의 Claude Code다. **[해석]** 이 프로세스는 agent scope(`agent.sock`)로만 연결한다. 컨테이너 안에서 비특권 사용자로 돈다(§8.4).
- **[결정, 2026-12-04]** 도구 결과는 daemon의 `text` 하나이고, `ok`가 false거나 daemon이 거절하면 `isError`다. `data`는 싣지 않는다. 페이지의 글을 그대로 두는 것은 `data`이고 안전하게 만든 것은 `text`와 `error`뿐이기 때문이다(§4.1). 한도는 CLI와 같다. `request_help`는 한도가 없고 나머지 도구는 250초다. 진행 알림(progress notification)은 보내지 않는다. 그래서 client 자신의 도구 시간 한도가 도움 한도보다 짧으면 client가 먼저 끊고, 30초 뒤 요청이 거두어진다(§4.6). 실제 MCP client의 한도는 확인하지 않았다(§13.1의 8행, §16). 그래서 Claude Code로 몰 때는 `MCP_TOOL_TIMEOUT`을 도움 한도보다 길게 두기를 권한다.
- **[결정, 2026-12-04]** stdin이 끝나면 client가 떠난 것으로 본다. 도는 호출을 답하지 않고 취소하고(연결을 닫는다) 곧바로 끝난다. `notifications/cancelled`도 그 호출의 연결을 닫아 취소한다. 아직 도는 id로 온 `tools/call`은 -32600으로 거절한다.
- **[결정, 2026-12-04] 판.** MCP 2026-07-28(상태 없음, `server/discover`, 요청마다 `_meta`)과, `initialize`를 쓰는 앞의 판 2025-11-25, 2025-06-18, 2024-11-05를 말한다. 2025-03-26은 JSON-RPC batch를 요구해서 뺐다. 그 판을 청하는 client에게는 2025-11-25를 내놓는다. QA의 Claude Code 2.1.332는 2026-07-28로 말했다(handshake, 2026-12-04). 도구 목록은 11,150 B다(agent-browser `core` 33개는 29,399 B).
- **외부 MCP 연결.** daemon의 TCP 리스너는 `POST /mcp`에서 세션 ID 없이 JSON으로 답한다. 각 요청을 bearer token으로 인증한다. Accept 헤더가 JSON 응답을 허용하지 않으면 도구 실행 전에 406을 돌려준다. 독립 클라이언트는 Origin을 보내지 않는다. 브라우저 Origin이 있는 요청은 403으로 거절한다. 2026-07-28 판은 요청 본문과 버전·메서드·도구 이름 헤더의 일치를 검사한다. 2025-11-25와 2025-06-18 클라이언트는 initialize로 연결한다. 알림은 빈 202, 별도 SSE 연결을 위한 GET은 405로 응답한다. 이 주소는 agent 자격이 있는 MCP 클라이언트가 사용한다. `tools/list`와 `tools/call`은 stdio 버전의 도구 스키마와 결과 계약을 재사용하고, 호출은 CLI와 동일한 daemon 처리기로 보낸다. 제어권 전환과 승인 발급은 사람용 control API가 담당한다. 기존 `POST /v1/tools/{name}`은 일반 HTTP 도구 API다.
- **호출 수명.** HTTP에서는 호출별 연결을 닫으면 해당 호출의 대기가 끝난다. 각 클라이언트가 같은 JSON-RPC ID를 써도 서로의 호출을 취소하지 않는다. stdio에서는 취소 알림, 입력 종료·오류, 출력 오류가 진행 중 작업을 정리한다. 출력이 실패하면 stdin의 EOF를 기다리지 않고 종료 코드 3으로 끝난다. 두 전송 모두 유효한 JSON-RPC 2.0 요청만 실행한다. 연결이 끊겨 실행 결과가 불확실한 `act`를 Bash나 MCP로 자동 재전송하지 않는다. 재시도를 지원할 때에는 같은 논리 호출의 `call_id`를 daemon까지 보존해 §4.8의 journal을 사용한다. `request_help`는 사용자가 돌아올 때까지 기다릴 수 있으므로 HTTP 클라이언트의 호출 한도를 daemon의 도움 대기 한도에 맞춘다(§13.1).

## 9. 이미지와 프로세스 생명주기

### 9.1 이미지

| 항목 | 값 | 근거 |
|---|---|---|
| 바탕 | Debian 13(trixie) slim | |
| 브라우저 | Debian `chromium` + `chromium-l10n` | Debian의 chromium은 `en-US.pak`만 싣는다. `chromium-l10n` 없이는 `--lang=ko`가 조용히 en-US로 돌아간다([DEB] `chromium-l10n.install`, [CR] `l10n_util.cc:149-243`). probe의 영어 로그인 페이지가 이것으로 설명된다(probe F절). 이 이미지의 UI는 한국어다("새 탭", VNC 스크린샷, 2026-12-04) |
| 패키지 | chromium, chromium-l10n, tigervnc-standalone-server, openbox, dbus-x11, fonts-noto-cjk, fonts-nanum, fonts-noto-color-emoji, fonts-liberation, locales(ko_KR.UTF-8), tzdata, tini(init), ca-certificates | base 밖의 shell 도구와 agent-browser는 넣지 않는다. 판과 더한 이유는 아래 목록에 있다 |
| locale, 시간대 | `--lang=ko`, `LANG=ko_KR.UTF-8`, `TZ=Asia/Seoul` | UI locale은 `--lang`부터 찾는다([CR] `l10n_util.cc`). ICU는 `TZ`를 먼저 읽는다. 확인(2026-12-04): `navigator.language` `ko-KR`, `navigator.languages` `["ko-KR","ko","en-US","en"]`, 시간대 `Asia/Seoul`, `Date`는 "GMT+0900 (한국 표준시)" |
| 사용자 | 비root 하나. daemon, Xvnc, openbox, Chromium과 control 호출이 그 사용자로 돌고, 그 사용자로 다른 것은 돌지 않는다. **[결정, 2026-12-04]** 에이전트 대신 도는 것(`budeul-browser mcp`, CLI의 도구 subcommand)은 nobody(uid 65534)로 돈다(`podman exec --user 65534:65534`, §8.4) | Chromium sandbox는 켠 채로 둔다. probe 이미지는 podman에서 `--no-sandbox` 없이 비root로 Chromium을 돌렸다(probe A절). 확인(2026-12-04): uid 1000(`browser`), `--no-sandbox` 없음. chrome://sandbox가 "Layer 1 Sandbox: Namespace", PID와 network namespace, Seccomp-BPF, "adequately sandboxed"를 보였다. socket 권한은 §8.4 |
| binary | 정적 `budeul-browserd`, `budeul-browser`를 복사해 넣는다 | §14. 크기는 [아키텍처](architecture.md) §5 |
| 이름, 아키텍처 | `ghcr.io/budeul-ai/budeul-browser`, linux/amd64와 linux/arm64 | Agent Navigator의 운영 노드는 amd64이고 개발 Mac은 arm64다([OPS]) |
| 크기 | 도구가 들기 전의 첫 이미지(linux/arm64, 2026-12-04) 1.26 GB. Debian trixie-slim 103 MB, apt 층 1.15 GB(그중 `/usr/lib/chromium` 495 MB, 글꼴 153 MB, python3.13 29 MB), binary 둘 2.5 MB | 이 문서는 이미지 크기 목표를 두지 않았다 |

정하거나 확인한 것(2026-12-04):

- 패키지 판: chromium `156.0.8078.114-1~deb13u1`, tigervnc-standalone-server `1.15.0+dfsg-2.1~deb13u1`, openbox `3.6.1-12+b2`, tini `0.19.0-3+b8`.
- **[결정, 2026-12-04]** `dbus-x11`을 넣는다. dconf(GTK를 거쳐)가 D-Bus session 패키지 하나를 요구하는데, 없으면 apt가 `dbus-user-session`을 고르고 그것이 systemd를 끌어온다. bus는 띄우지 않는다. 그래서 Chromium은 시작할 때마다 D-Bus `ERROR` 줄을 약 35개 남긴다. 시작 뒤에는 없다. 해는 없지만 시작과 재시작마다 daemon의 stderr를 채운다.
- python3(29 MB)는 openbox의 의존성으로 따라온다(openbox의 autostart script가 쓴다). 아무것도 돌리지 않는다. 이미지를 줄일 후보다.
- 글꼴: `fc-list :lang=ko`가 23개 family(Noto Sans/Serif CJK, Nanum)를 보인다. Noto Color Emoji가 있다.

display와 파일 권한(2026-12-04):

- **[결정, 2026-12-04] X display.** daemon은 시작마다 새 16바이트 `MIT-MAGIC-COOKIE-1`을 `<run 디렉터리>/xauthority`(0600)에 쓰고, Xvnc를 `-auth`로 그것을 요구하게 하고 abstract socket 없이(`-nolisten local`) 띄운다. `DISPLAY`와 `XAUTHORITY`는 openbox와 Chromium에만 준다. 이유: 이것이 없으면 컨테이너 안의 어떤 사용자든 display를 열고 XTEST로 입력을 넣을 수 있다. 확인(dev 컨테이너): 65534의 X 연결 설정이 실패한다(쿠키 없이 띄운 Xvnc에서는 성공하고 XTEST가 있었다). 65534는 쿠키를 읽지 못하고 `vnc.sock`은 EACCES다. 쿠키가 있는 uid 1000은 연결된다.
- **[결정, 2026-12-04] 파일 권한.** daemon은 처음에 umask 077을 둔다. 그래서 daemon과 자식이 만드는 파일은 0600이다. socket은 묶은 뒤 §8.4의 권한을 받는다. `/data`의 `profile/`, `downloads/`, `journal/`은 0700이고 daemon 사용자의 것이어야 한다. 앞의 daemon이 남긴 느슨한 journal 파일은 시작할 때 0600으로 바꾼다. 확인: 새 volume에서 `act`와 스냅샷 뒤 `/data` 아래 파일 138개와 모든 디렉터리 가운데 group이나 다른 사용자에게 열린 것은 volume의 뿌리인 `/data` 자신뿐이었다.

Debian chromium의 사정:

- amd64와 arm64로 나오고, 오픈소스이며 재배포할 수 있다. 빌드 설정상 H.264/AAC를 재생한다([DEB] `rules:172-190`). Widevine은 싣지 않는다([DEB] `README.debian:52-57`). 그래서 DRM 영상은 재생되지 않는다.
- Google Chrome의 약관은 배포를 금한다. Chrome for Testing은 테스트용이고 밝힌 라이선스가 없다.
- Debian trixie는 M156이고 upstream stable은 M158이다. M156까지 Debian 보안 공지는 upstream stable 출시 뒤 1~6일에 나왔다. 그 뒤로 Debian의 버전은 Extended 채널의 156과 같다. 정책인지는 확인하지 않았다 [미확인]. M157과 M158은 2026-12-03 현재 패키지가 없다(debian-security-announce, chromiumdash). 그래서 이미지는 정해진 주기와 Debian 보안 공지마다 다시 빌드한다.

### 9.2 Chromium 플래그와 정책

- 플래그: `--remote-debugging-pipe`, `--user-data-dir=/data/profile`, `--no-first-run`, `--no-default-browser-check`, `--hide-crash-restore-bubble`, `--password-store=basic`, `--disable-dev-shm-usage`(아래 launcher 항목), `--lang=ko`, 창 크기와 위치(`--window-size`, `--window-position=0,0`).
- 시작 URL은 넘기지 않는다. 세션 복원(§9.3)이 탭을 다시 열기 때문에, 명령줄의 URL은 복원된 탭에 더해 열린다.
- WebGL: `--use-gl=angle --use-angle=swiftshader-webgl --enable-unsafe-swiftshader`. 자동 software fallback은 M158에서 없어졌고, X11 위 headful은 SwiftShader를 스스로 더하지 않는다. Debian은 SwiftShader library를 싣는다([CR] `gl_features.cc:286-303`, `docs/gpu/swiftshader.md:32-38`, `headless_mode_init.cc:96-114`). probe에서 WebGL이 없던 것이 이것으로 설명된다. 확인(2026-12-04): WebGL 1과 2가 되고, renderer는 "ANGLE (Google, Vulkan 1.3.0 (SwiftShader Device (LLVM 16.0.0) ...), SwiftShader driver)"다(`WEBGL_debug_renderer_info`. 끝에서 끝 시험이 매번 출력한다).
- 자동화를 감추려는 목적의 플래그는 넣지 않는다(§15 2번).
- 관리 정책 파일: 비밀번호 관리자 끔, 카드와 주소 자동 완성 끔, 브라우저 로그인과 동기화 끔, 알림·위치·카메라·마이크 거절, 번역 제안 끔, 다운로드는 묻지 않고 `/data/downloads`로, background 모드 끔, metrics 끔, 그리고 **[결정, 2026-12-04]** 시작할 때 지난 세션을 다시 연다(`RestoreOnStartup: 1`, §9.3).
  - chrome://policy가 정책을 모두 적용했다고 보인다(2026-12-04에 봄). 끝에서 끝 시험은 정책의 효과를 본다: 막힌 주소와 전체 화면(`policy.rs`).
  - **[결정, 2026-12-04]** 새 탭 페이지는 `about:blank`다(`NewTabPageLocation`, 16번째 정책). 이유: 기본인 `chrome://new-tab-page/`는 Google의 페이지라 Google에 요청을 하고, 첫 스냅샷에 Gmail과 Google 검색 요소를 준다(2026-12-04에 봄). 첫 시작의 탭은 target 주소가 `chrome://newtab/`이고 문서는 `about:blank`다(2026-12-04에 첫 시작과 재시작마다 봄).
  - Chromium 156은 `AutofillAddressEnabled`와 `AutofillCreditCardEnabled`를 deprecated로 표시하지만 아직 적용한다. 후계일 수 있는 `AutofillSettings`는 보지 않았다 [미확인].
  - **[결정, 2026-12-04] 라이브 뷰로 입력을 쥔 사람이 브라우저 밖으로 나가지 못하게 하는 정책 넷.** 정책은 모두 20개다(`image/chromium-policy.json`).
    - 이유: Chromium은 daemon과 같은 uid로 돈다. 이 정책이 없으면 입력을 쥔 사람은 주소창에 `file:///run/secrets/control-token`을 열어 control token을 읽을 수 있고, `file:///data/…`로 journal, trace, 프로필을 읽을 수 있고, 확장을 설치하거나 DevTools를 열 수 있다(코드로 읽은 것, 실행하지 않음). 전체 화면은 진짜 주소창을 가린다.
    - `FullscreenAllowed: false`. Debian의 Chromium 156은 이 정책 아래에서도 `document.fullscreenEnabled`를 true로 두고 `requestFullscreen()`의 promise를 끝내지 않는다. 거절도 `fullscreenchange`도 없고 들어가지도 않는다(끝에서 끝 시험). CDP로 확인했을 때는 거절(TypeError)이었다. 둘 다 전체 화면에 들어가지 않는다. 라이브 뷰의 F11도 바꾸는 것이 없다.
    - `ExtensionInstallBlocklist: ["*"]`.
    - `URLBlocklist`: `file://*`, `view-source:*`, `devtools://*`, `chrome://*`, `chrome-untrusted://*`. `URLAllowlist`: `chrome://newtab`(Ctrl+T), `chrome://policy`와 `chrome://sandbox`(사람이 라이브 뷰에서 정책과 sandbox를 손으로 볼 수 있다. 비밀을 보이지 않는다), `chrome://top-chrome`(주소창 popup 같은 Chromium 자신의 WebUI. 없으면 그 popup이 막힌 page target이 되었다). 막힌 주소를 사람이 치면 "페이지가 차단됨"이 `chrome-error://chromewebdata/` 아래 뜨고 탭 목록에 그 주소가 남지 않는다.
    - `DeveloperToolsAvailability: 2`는 넣지 않았다. driver가 깨진다. `devtools://*`를 막는 것으로 대신한다.
    - 확인(컨테이너, 사람처럼 relay로 키를 보냄): Ctrl+T 뒤 `file:///etc/hostname`이 "페이지가 차단됨"이었다(기본 정책에서는 파일이 보였다). F12, Ctrl+Shift+I, Ctrl+Shift+J가 DevTools target을 열지 않았다. Web Store에서 확장을 설치하는 것은 해 보지 않았다.
    - 남은 것: pointer lock은 Chromium 156에 정책이 없고 CDP 확인은 결론이 나지 않았다. keyboard lock은 허락되지만 전체 화면 밖에서는 효과가 없다. Chromium을 daemon과 다른 uid로 돌리는 것이 구조적인 답이고, 열린 항목이다 [열림] (§15, §16).
- 창: 최대화된 1280x800이고 탭 줄과 주소창이 보이며, 창 장식과 infobar가 없다(`Browser.getWindowForTarget`, VNC 스크린샷 n=2, 2026-12-04). user agent는 arm64에서도 Chromium이 고정한 `X11; Linux x86_64`다.
- **[결정, 2026-12-04] launcher 없이 실제 binary를 띄운다.** daemon은 Debian의 launcher script `/usr/bin/chromium`이 아니라 `/usr/lib/chromium/chromium`을 띄운다(설정 `BUDEUL_BROWSER_CHROMIUM`).
  - 이유: 넘기는 플래그를 정확히 알고, 띄우는 길에 shell이 없다. fd 3과 4 때문은 아니다. script가 `exec`로 끝나므로 fd는 지나갔을 것이다(script를 읽어서 안 것이고 실행해 보지는 않았다).
  - 그래서 launcher가 하던 일이 빠진다. 이미지의 `/usr/bin/chromium`과 `/etc/chromium.d/*`에서 읽은 목록: CPU 기능 검사(sse3, neon), 30일 넘은 crash dump 지우기, 환경 변수 `CHROME_WRAPPER`, `CHROME_DESKTOP`, `CHROME_VERSION_EXTRA`, Google API key 셋(`GOOGLE_API_KEY`, `GOOGLE_DEFAULT_CLIENT_ID`, `GOOGLE_DEFAULT_CLIENT_SECRET`), 플래그 `--show-component-extension-options --enable-gpu-rasterization --no-default-browser-check --disable-pings --media-router=0 --enable-remote-extensions --load-extension=`(빈 값), 그리고 `/dev/shm`이 3.8 GB보다 작을 때(컨테이너에서는 늘 그렇다) `--disable-dev-shm-usage`.
  - daemon은 `--disable-dev-shm-usage`를 스스로 넘긴다(§10). launcher의 다른 플래그 가운데 daemon도 넘기는 것은 위 플래그 목록에 처음부터 있던 `--no-default-browser-check`뿐이다.
  - API key는 binary에 들어 있지 않다(`grep`으로 찾지 못했다). 그 결과는 §16의 Safe Browsing 행이다.

### 9.3 시작, 충돌, 정지

시작:

1. 프로필의 남은 `Singleton*` 파일을 지운다. lock은 hostname과 pid를 담는다. hostname이 같으면 Chromium이 남은 lock을 스스로 지우지만, hostname이 바뀌면 대화상자로 막는다. neko와 Kernel은 띄우기 전에 이 파일들을 지운다([CR] `process_singleton_posix.cc:826-848`). 확인(2026-12-04): 같은 volume에 hostname이 다른 새 컨테이너를 띄우는 재시작 시험에서 프로필이 매번 열렸다.
2. Xvnc를 띄운다(Unix socket만).
3. openbox를 띄운다.
4. Chromium을 pipe와 함께 띄우고 붙는다(§5.1). 시작 URL은 주지 않는다. 세션 복원이 지난 탭을 다시 연다.

충돌: Chromium이 죽으면 다시 띄운다. 모든 ref를 죽은 것으로 표시하고, 진행 중인 호출에 `browser_restarted`로 답하고, 이벤트를 낸다. 브라우저가 없을 때 온 호출은 새 브라우저를 15초까지 기다린다. **[해석]** 짧은 간격으로 계속 죽으면 다시 띄우는 간격을 늘린다. 그동안 `/readyz`는 503이고 `/healthz`는 200이다(§8.2). **[결정, 2026-12-04]** Chromium이 살아 있는데 DevTools 연결이 끝나도 Chromium을 죽이고 같은 간격으로 다시 띄운다. 연결 없는 브라우저는 몰 수 없기 때문이다.

- 간격: 0.5초에서 시작해 두 배씩 30초까지 늘고, 1분 넘게 돈 브라우저 뒤에는 0.5초로 돌아간다.
- 잰 것(2026-12-04, 첫 이미지): 컨테이너 안에서 Chromium을 SIGKILL하고 약 20 ms마다 `/v1/info`를 물었다. 781 ms 뒤 `running`, restarts 1, 새 pid였다(첫 간격 500 ms 포함). 앞 실행은 737, 741 ms였다(n=3).

정지: SIGTERM을 받으면 daemon은 `Browser.close`를 보내고 기다린 뒤 죽인다. init(tini)은 SIGTERM을 daemon에 넘긴다. 이유: Chromium은 SIGTERM을 session 끝으로 다루어 시간 제한이 있는 저장 뒤 바로 끝난다. 쿠키는 30초나 512번의 작업마다 디스크에 쓴다([CR] `chrome_browser_main_posix.cc:94-118`, `sqlite_persistent_cookie_store.cc:1237-1239`). 잰 것(2026-12-04, 첫 이미지): `podman stop --time 30`이 197~230 ms에 끝났고 exit code는 매번 0이었다(n=4). daemon log로 `Browser.close`부터 Chromium 종료까지 41 ms, daemon 종료 44 ms였다.

**[결정, 2026-12-04] 정지 예산.** 돌거나 기다리는 호출과 멈춘 client가 정지를 끌지 못하게, 순서와 상한을 이렇게 둔다.

1. 도는 호출과 차례를 기다리는 호출을 모두 곧바로 취소하고, 새 호출을 거절한다.
2. `Browser.close`를 보내고 최대 7초 기다린 뒤 죽인다.
3. openbox와 Xvnc에 함께 1초를 준다.
4. 리스너에 남은 답을 보낼 1초를 주고, 그래도 열린 연결은 닫는다.

모두 합쳐 약 9초이고, `podman stop`의 기본 10초 안에 든다. 확인(dev 컨테이너, 한 번씩): `act wait 9000` 하나가 돌고 셋이 기다릴 때 `podman stop --time 90`이 184 ms에 끝났고(이 예산이 없던 빌드는 45,239 ms), 넷 모두 `cancelled`였다. 머리를 반만 보낸 TCP client와 본문을 반만 보낸 socket client가 있을 때 `podman stop --time 25`가 1,196 ms에 끝났다(이 예산이 없던 빌드는 25,162 ms에 SIGKILL). 브라우저가 7초를 다 쓰고 client도 멈춘 최악의 경우는 재현하지 않았다.

**[결정, 2026-12-04] 지난 세션을 다시 연다.** 관리 정책에 `RestoreOnStartup: 1`("이어서 열기")을 두고, `--hide-crash-restore-bubble`은 그대로 둔다. 이유가 된 위험: session 쿠키(만료 없는 쿠키)는 정상 종료 뒤 "이어서 열기"나 `--restore-last-session`이 있어야 남는다(조사 보고, 소스 재확인 안 함). 로그인을 session 쿠키로만 유지하는 사이트라면 pod를 다시 띄운 뒤 로그인이 풀릴 수 있다.

이 설정으로 잰 것(2026-12-04, 첫 이미지): `Storage.setCookies`로 `http://smoke.budeul-browser.test/`에 persistent 쿠키(만료 하루 뒤)와 session 쿠키(만료 없음)를 넣고, 멈춘 뒤 같은 volume에 hostname이 다른 새 컨테이너를 띄웠다.

| 멈춘 방법 | persistent 쿠키 | session 쿠키 | 방법, n |
|---|---|---|---|
| 깨끗한 정지: `podman stop`, SIGTERM, daemon이 `Browser.close` | 남음 | 남음 | 스크립트, n=3 |
| `podman kill -s KILL`, 쿠키를 넣고 35초 뒤 | 남음 | 남음 | 스크립트, n=3 |
| `podman kill -s KILL`, 쿠키를 넣고 3초 뒤 | **잃음** | **잃음** | 손으로, n=1 |

- 디스크에 닿은 쿠키는 두 종류 모두 재시작을 넘는다. 30초 쓰기 주기 안의 kill은 쿠키를 잃는다 [위험] (§16). Kubernetes에서는 사람이 로그인한 직후의 OOM kill이나 노드 유실이 이 경우다. 보통의 pod 정지는 깨끗한 길이다.
- 끝에서 끝 시험의 restart 단계가 위 두 행을 매번 본다: fixture 페이지로 두 쿠키를 넣고, 깨끗한 정지 뒤와 35초 뒤의 kill 뒤에 두 쿠키와 탭이 돌아오는지(`qa/e2e/tests/restart.rs`). 깨끗한 정지의 종료 코드가 0인지도 본다.
- 탭은 매번 모두 돌아왔다. 스크립트로는 깨끗한 정지, kill, daemon이 Chromium을 다시 띄운 뒤에 2개 중 2개(새 탭 페이지와 http 페이지)가 돌아왔다. 손으로는 셋째 탭을 열고 3초 만의 kill 뒤에도 3개 중 3개가 돌아왔다. 세션 파일은 쿠키보다 먼저 쓰인다.
- 복원된 탭은 시작할 때 `Target.setAutoAttach`로 붙는다(§5.1).
- 첫 시작과 kill 뒤 재시작의 VNC 스크린샷에서 창은 최대화돼 탭 줄과 주소창을 보이고, "Restore pages?" 거품과 infobar가 없다.
- 실제 사이트의 로그인이 남는지: 소유자가 2026-12-04 14:43–14:50에 라이브 뷰로 Naver에 로그인했고, 그 프로필로 Naver 쇼핑이 열렸다(§15 8행). 재시작과 재생성 뒤에 남는지, Kakao와 Instagram은 아직 보지 않았다(§16).

시작과 메모리(2026-12-04, 소유자의 Mac, 도구가 들기 전의 첫 linux/arm64 이미지. 지금 값의 요약은 [아키텍처](architecture.md) §5):

- `podman run`부터 `/v1/info`가 `running`이라고 답할 때까지 371~450 ms(n=3). 목표는 1~2초 정도였다. probe 이미지는 `podman run`부터 CDP 응답까지 0.99초였다(n=1).
- 준비 20초 뒤 컨테이너 메모리 256.4~259.3 MB, 그중 익명 메모리 207~210 MiB이고 나머지는 page cache다(n=3). daemon RSS 1,540~1,608 kB(thread 1개), Xvnc RSS 26 MiB, openbox RSS 21 MiB. 목표는 probe 이미지의 값(약 220 MB, probe A절)에 Xvnc, openbox, daemon을 더한 정도였다.

## 10. Kubernetes 형태 (예시 manifest)

이번 빌드는 `deploy/k8s/`에 예시 manifest만 둔다. 클러스터에서 돌려 보지 않았고 오프라인으로만 점검했다(아래). 실제 배치는 budeul-devops의 통합 작업이다.

| 항목 | 예시의 모양 | 근거와 상태 |
|---|---|---|
| workload | 에이전트 인스턴스마다 StatefulSet 하나, replica 1, `/data`용 volume claim, ClusterIP Service | StatefulSet과 agent-sandbox만이 이름을 유지하며 에이전트별로 멈추고 다시 켤 수 있다. agent-sandbox(v1.0.12, Apache-2.0, API v1beta1)는 Sandbox와 함께 volume을 지우고 idle 자동 정지가 없다([AS]) |
| 재우기 | `replicas: 0`. volume은 남는다 | StatefulSet의 PVC는 축소와 삭제에도 기본으로 남는다([K8S]) |
| security context | 비root, 권한 상승 없음, capability 모두 버림 | |
| seccomp | 두 가지를 싣는다. 기본은 Unconfined, 다른 하나는 Localhost 프로필 | Chromium sandbox는 비특권 user namespace(namespace flag를 단 `clone`/`unshare`, `chroot`)가 필요하다. containerd 기본 프로필은 이것을 막는다([CTR]). 기본 K3s는 pod를 Unconfined로 두므로 거기서는 된다. `RuntimeDefault`를 켜면 깨진다. runtime 기본에 그 호출들을 더한 Localhost 프로필(OCI 형식이어야 한다)이 굳힌 길이다. arm64 프로필은 podman에서 한 번 돌렸다(아래). **클러스터에서는 돌려 보지 않았다** |
| `/dev/shm` | volume 없음 | Chromium은 `memfd_create`를 쓴다([CR] `platform_shared_memory_region_posix.cc:82-110`). Debian launcher를 거치지 않으므로 daemon이 `--disable-dev-shm-usage`를 넘긴다(§9.2, launcher가 넘기던 규칙은 [DEB] `etc/dev-shm`) |
| 환경 변수 | `BUDEUL_BROWSER_DEV_CDP`와 `BUDEUL_BROWSER_ALLOW_LOOPBACK`을 두지 않는다(둘 다 기본 꺼짐). token은 Secret을 파일로 mount하고 `BUDEUL_BROWSER_*_TOKEN_FILE`로 가리킨다 | `POST /v1/dev/cdp`는 브라우저 전체를 넘긴다(§8.2). loopback은 시험용이다(§8.6). 없앤 `BUDEUL_BROWSER_ALLOW_PRIVATE`가 남아 있으면 daemon이 시작하지 않는다(§8.5). token 파일은 §8.4 |
| run 디렉터리 | emptyDir를 `/run`에 mount한다. `/run/budeul-browser`에 mount하지 않는다 | daemon은 남의 것인 run 디렉터리를 거절한다(§8.4). emptyDir를 `/run/budeul-browser`에 바로 mount하면 그 디렉터리는 root의 것이라 daemon이 시작하지 않는다. `/run`에 두면 daemon이 그 안에 자기 디렉터리를 만든다. **돌려 보지 않았다** |
| probe | liveness는 `GET /healthz`, readiness는 `GET /readyz`(TCP 7310, token 없음). 또는 exec로 `budeul-browser health`와 `health --ready` | §8.2, §8.7. 다시 띄우는 backoff 동안 readiness만 실패하고 liveness는 성공한다(§9.3) |
| NetworkPolicy | ingress는 앱의 namespace(`budeul-prod`)에서 7310으로만. egress는 kube-dns로 가는 DNS(pod selector로), 그리고 §8.6이 늘 거절하는 범위(사설, link-local, CGNAT, unique-local 등)를 뺀 인터넷 | daemon은 이름을 풀지 않으므로, 사설 주소로 풀리는 이름으로 가는 요청과 문서가 아닌 요청(이미지, `fetch`)을 막는 통제는 이 정책이다(§8.6). K3s는 내장 controller로 NetworkPolicy를 기본으로 강제하지만 pod 시작 때 fail-open 구간이 있다([K3S] `netpol.go:119-143`). 도메인 단위 규칙은 다른 구성 요소 없이 안 된다. **돌려 보지 않았다** |
| resources | request 500m CPU와 768Mi, limit 2 CPU와 2Gi | 출발점이다. amd64 노드에서 잰다 |
| 종료 | termination grace 30초 | §9.3의 정지 예산(약 9초)이 그 안에 넉넉히 든다. **[추론]** grace가 정지 예산보다 짧으면 브라우저가 닫히기 전에 SIGKILL이 와서, 아직 디스크에 쓰지 않은 쿠키를 잃을 수 있다(§9.3의 kill 결과) |

**[결정, 2026-12-04] 예시의 구성.**

```
deploy/k8s/
  kustomization.yaml   the whole example (namespace + agents/a1), how to make the
                       two token files and apply
  namespace/           Namespace budeul-browser, NetworkPolicy of every browser pod
  agent/               StatefulSet browser, Service browser (ClusterIP, 7310)
  agents/a1/           one instance: nameSuffix -a1, label budeul.ai/agent: a1,
                       Secret from agent-token and control-token (git-ignored files),
                       the seccomp component commented out
  seccomp/             convert.py, budeul-browser-amd64.json, budeul-browser-arm64.json,
                       a kustomize Component that sets seccompProfile Localhost
```

- **값.** Namespace는 Pod Security enforce `baseline`, warn `restricted`다. NetworkPolicy: 들어오는 것은 namespace `budeul-prod`(budeul-devops의 앱 namespace)에서 TCP 7310만이고, API pod(`app: budeul-api`)로 좁히는 줄은 주석이다. 나가는 것은 kube-dns(UDP/TCP 53)와, `nb-driver`의 주소 규칙이 늘 거절하는 범위를 뺀 0.0.0.0/0과 ::/0이다. StatefulSet: replica 1, claim `data` 5Gi RWO(지우거나 줄여도 남는다), `/run`에 emptyDir(Memory 16Mi), Secret을 파일로 `/etc/budeul-browser/tokens`에 mode 0440(fsGroup 1000), `BUDEUL_BROWSER_*_TOKEN_FILE`, 위 표의 probe, grace, resources, uid/gid 1000, 권한 상승 없음, capability 모두 버림, service account token 없음, service link 없음, seccomp 프로필은 정하지 않는다. 이미지 이름은 `ghcr.io/budeul-ai/budeul-browser:0.1.0`이고, 버전 태그에서 발행한다(§14.2).
- **seccomp.** 예시는 프로필을 정하지 않고(kubelet이 `--seccomp-default` 없이 도는 K3s에서는 Unconfined), Localhost 프로필을 굳힌 component로 싣는다(위 표의 seccomp 행).
- **프로필을 만든 법.** 원본은 이 Mac의 podman machine(podman 5.8.2)에 있는 containers-common 0.67.0-1.fc43의 `/usr/share/containers/seccomp.json`(Apache-2.0)이다. podman이 기본으로 쓰는 프로필이라 끝에서 끝 시험이 그 아래에서 돌고, renderer마다 seccomp-BPF와 자기 PID namespace가 있는지 `/proc`에서 본다. 2026-12-04에는 그 아래에서 `chrome://sandbox`가 "adequately sandboxed"를 보였다. `convert.py`가 Docker 형식의 규칙을 한 아키텍처와 capability 없는 컨테이너로 풀어 kubelet이 넘기는 OCI 형식으로 쓴다. `clone`, `clone3`, `unshare`는 두고, `chroot`를 더하고(원본은 CAP_SYS_CHROOT일 때만 허락한다), `mount`, `umount`, `umount2`, `pivot_root`, `setns`와 새 mount API를 뺀다. 같은 호출이 허락과 거절에 모두 들면 실패한다. 결과: amd64 규칙 24개(허락 362개, 거절 58개), arm64 23개(366개, 58개), 기본 동작 ERRNO 38(ENOSYS).
- **돌려 본 것**(2026-12-04, n=1). arm64 프로필을 podman에서 한 번: 그날의 개발 이미지, `--cap-drop=all`, `--security-opt seccomp=deploy/k8s/seccomp/budeul-browser-arm64.json`. daemon이 준비되었다. pid 1은 `Seccomp: 2`, `CapEff: 0`이었다. Chromium은 `--no-sandbox` 없이 떴고 `chrome://sandbox`가 Layer 1 Namespace, PID namespace와 network namespace Yes, Seccomp-BPF Yes, "You are adequately sandboxed."를 보였다. `act goto https://example.com`이 되었다. 시험 컨테이너, volume, secret은 지웠다. 돌려 보지 않은 것: amd64 프로필, kubelet과 containerd가 도는 노드(프로필은 같은 JSON이지만 runtime이 다르다).
- **오프라인 점검 `scripts/k8s-check.sh`.** 두 모양(그대로, seccomp component를 켠 것)을 임시 사본에 버릴 token으로 kustomize로 그리고 Python과 PyYAML로 본다. 클러스터에서 조용히 틀릴 것만 본다: Service와 NetworkPolicy의 selector가 pod를 고르는지, 켜면 안 되는 설정(raw CDP, loopback)이 없는지, 비root uid 1000, 권한 상승과 capability 없음, service account token 없음, host namespace와 hostPath 없음, 9초보다 긴 grace, 모양마다의 seccomp, NetworkPolicy의 범위(들어오는 것은 `budeul-prod`의 TCP 7310뿐. 나가는 것은 Python `ipaddress`로 cluster, node, metadata, 사설, loopback, multicast 주소는 거절되고 공개 주소는 아님), 두 프로필(제 아키텍처, 이름 없는 호출의 거절, sandbox에 드는 `clone`, `clone3`, `unshare`, `chroot`, mount와 `setns` 없음, 허락과 거절에 모두 드는 호출 없음). field 이름과 참조는 API 서버와 kustomize에 맡긴다. 2026-12-04에 62개가 통과했고, 일부러 망친 사본(grace 5초, 나가는 것의 예외를 169.254.0.0/24로 좁힘)은 4개가 실패했다(두 모양의 grace와 169.254.169.254). **이것이 아닌 것**: Kubernetes API schema 검증이 아니다(kubeconform과 kubeval이 없고 내려받지 않았다. `kubectl apply --dry-run=client`는 API 서버가 필요해 쓰지 않았다). 클러스터에 닿지 않는다. 그 밖에 `kustomize build`(v5.8.1)와 `kubectl kustomize`(client v1.36.3)가 다섯 객체를 그렸고 `yq`와 `jq`가 모든 파일을 읽었다.
- **클러스터에서 돌려 보지 않은 것.** StatefulSet의 시작, local-path volume의 fsGroup, `/run` emptyDir 안의 run 디렉터리, uid 1000만 읽고 65534는 읽지 못하는 Secret 파일, probe, K3s의 NetworkPolicy와 그 시작 때 fail-open 구간, Pod Security admission, 읽기 전용 root filesystem, `hostUsers: false`, amd64.

지금 클러스터의 사실(맥락으로만): amd64 노드 하나(2 vCPU, 8 GB), 저장소에 storage class나 상태 있는 workload가 없음, Argo CD는 Deployment, Service, HTTPRoute만 허용, WebSocket 경로 없음, runtime은 2026-12-03에 내려감([OPS]). browser pod를 여기에 맞추는 일(용량, `terraform destroy`를 견디는 volume, Argo 허용 목록, WebSocket 경로)은 이번 빌드 밖의 통합 작업이다.

## 11. trace

- `act`마다 JSON 한 줄을 남긴다: 시각, call id, 단계, 결과, 앞뒤 URL, snapshot id, 걸린 시간.
- 앞뒤 스크린샷을 하나씩 남긴다. JPEG이고 줄인 크기다.
- pod의 volume `/data/trace`에 크기와 나이 한도(1 GB 또는 7일)로 둔다.
- 요청 경로 밖에서 쓴다. 호출의 응답을 늦추지 않는다.
- gateway가 필요할 때 `GET /v1/trace/{call_id}`로 가져간다.
- 이 가운데 어느 것도 AG-UI 이벤트로 보내지 않는다. StoneTread 이벤트는 데이터베이스 행이고, run마다 쓰지 못한 이벤트가 10,000개를 넘으면 버려진다([ST] `writer.rs:536-548`, `runtime.md:207-210`). 보낸다면 작은 activity 이벤트 하나(call id, URL, 제목)다.
- 사람이 제어하는 동안은 그 구간만 기록한다.
- **[위험]** 사람이 일회용 코드를 입력하고 돌려준 직후, 다음 `act`의 "앞" 스크린샷에 그 값이 보일 수 있다. 아래의 그림 규칙이 이것을 막는다.

**[결정, 2026-12-04]** 만든 것(`crates/nb-daemon/src/trace.rs`).

- **기록.** 차례를 얻은 `act`마다 `TraceRecord {call_id, caller?, started_at_ms, elapsed_ms, url_before, url_after, steps, error?, snapshot_id?, screenshots, screenshots_skipped}` 한 줄이다. `steps`는 결과의 것이다(글은 줄이고 비밀은 `<hidden>`, §4.3). 차례 전에 거절된 호출(사람이 쥐었거나 멈춤)은 남기지 않는다.
- **줄의 크기.** 페이지나 호출한 쪽이 고른 글은 2,048바이트에서 자르고, 줄이 64 KiB를 넘으면 256바이트로 다시 자른다. 줄도 그림처럼 크기 한도에 든다. 확인(Chromium): 270 KB 주소로 간 `goto`의 기록이 6,512바이트, 20,000자 `fill`이 473바이트였다.
- **그림.** `before.jpg`(차례를 얻을 때)와 `after.jpg`(끝날 때)이고, 탭의 viewport를 JPEG quality 50으로 찍는다. form fixture에서 각각 약 29 KB다. "앞" 그림은 150 ms까지 기다린다. `Page.captureScreenshot`은 비동기라 기다리지 않으면 `fill`의 앞 그림에 이미 채운 입력란이 찍혔다. 사이에 아무것도 돌지 않았으면 "앞" 그림은 앞 호출의 "뒤" 그림을 바이트 그대로 다시 쓴다(확인: 28,879바이트). 같은 탭과 화면에서 직전 캡처가 진행 중이면 150 ms 한도 안에서 그 결과를 공유한다. 대기가 끝나도 이전 호출의 캡처는 취소하지 않는다. 화면이 바뀌었거나 이전 캡처가 실패했다면 새로 요청한다.
- **그림을 찍지 않는 때.** 기록의 `screenshots_skipped`가 이유를 말한다.
  - `person_has_browser`: 사람이 쥐고 있다.
  - `after_person`: 사람이 브라우저를 쥐었던 뒤, 그 탭이 새 문서를 읽기 전이다. 사람이 친 것이 아직 화면에 있을 수 있다.
  - `strict_origin`: 페이지나 그 안의 프레임이 엄격 목록(§7.2)에 있다. 결제 창이나 은행이다.
  - `not_in_front`: 앞에 있지 않은 탭이라 브라우저가 그리지 않았다.
  - `not_taken`: 브라우저가 제때 그림을 주지 않았다.
  - `trace_full`: 이번 시간의 크기 한도에 닿았다.
  - 확인(Chromium): take와 release 뒤 첫 `act`는 두 그림을 모두 `after_person`으로 건너뛰었다. 새 문서로 가는 `goto`는 "뒤" 그림을 남겼고, 그다음 `act`는 둘 다 남겼다. `BUDEUL_BROWSER_GUARD_STRICT_ORIGINS=localhost`에서 localhost의 그림은 `strict_origin`으로 건너뛰고 127.0.0.1의 그림은 남았다.
- **사람의 시간.** `human.jsonl`에 한 줄(언제, 누가, 어떻게 끝났는지)이고 그림은 없다.
- **두는 곳.** `/data/trace`는 0700, 파일은 0600, 시간마다 디렉터리 하나다. 쓸 때마다 7일과 1 GiB로 쓸어 낸다. 크기를 넘으면 그림을 빼고 기록에 그렇다고 적는다. 줄만으로 64 MiB를 더 넘긴 시간은 오래된 시간처럼 버린다.
- **요청 경로 밖.** 호출은 결과와 아직 찍는 그림을 넘기고 기다리지 않는다. 그림을 기다리는 일은 호출마다 따로 돌아, 늦은 그림은 자기 기록만 늦춘다(unit test만 있다. 밖에서 늦은 그림을 만들 길이 없었다).
- **끄기.** `BUDEUL_BROWSER_TRACE=0`이면 아무것도 쓰지 않고, 두 trace 경로가 404 "this browser keeps no trace (BUDEUL_BROWSER_TRACE=0)"이다. 앞 실행의 파일은 그대로 둔다. `GET /v1/screenshot`은 된다.

## 12. 성능과 효율

근거는 잰 값이나 확인한 사실이고, 목표는 아직 재지 않은 값이다. 둘을 다른 열에 둔다. 잰 목표는 근거 열에 잰 값을 적고, 목표 열에는 목표였던 값을 남긴다.

driver 값은 2026-12-04에 잰 것이다. dev 컨테이너(소유자의 Mac, podman machine, linux/arm64, release build)의 로컬 fixture에 host의 client 하나가 kept-alive HTTP로 불렀고, n=20의 중앙값(괄호는 최소~p90)이다. driver 자신의 비용을 보이고, 인터넷의 사이트가 드는 비용은 아니다. 한 번 잰 값이고 되풀이하지 않았다. 지금 값의 요약은 [아키텍처](architecture.md) §5에 있다.

| 시간이나 토큰이 드는 곳 | 하는 일 | 근거(잰 값, 사실) | 목표 |
|---|---|---|---|
| 모델 턴 | `act` 하나가 20단계까지 실행하고, 기다리고, 다음 관찰을 돌려준다. 오류는 다음 할 일을 말한다 | ego 26.5턴 대 다른 도구 44~51턴 [벤더](검토 §2). ego는 행동 다섯과 스냅샷 하나를 스크립트 하나로 152 ms에 했다(n=1, probe ego lite 절). agent-browser 기준: 공개 과제 다섯에서 과제마다 모델 응답 2~11번(중앙값, n=3, §14.4). 모델 QA(2026-12-04의 이미지, Haiku 5.5, `kr`의 쇼핑이 아닌 과제 25번씩): 실행당 모델 응답 중앙값 budeul-browser 4, agent-browser 9. 도구 호출 3과 11(§14.4) | 쟀다. 목표였던 것: 같은 과제의 모델 응답 수를 agent-browser와 비교한다 |
| 관찰 하나의 토큰 | 기본은 viewport와 상한, 나머지는 `find`와 `extract`, 비밀 값 숨김, 되풀이 글 뺌 | HN 전체 27 KB(7,609 토큰), ko.wikipedia 전체 약 117k 토큰(추정), ego viewport 22 KB 대 full_page 949 KB(probe C절, ego lite 절). 같은 QA의 25번: 실행당 도구 결과 문자 중앙값 18,322 대 agent-browser 54,283, 세션 토큰 77,275 대 305,401(§14.4) | |
| 호출당 고정 비용 | 오래 사는 daemon이 이미 pipe로 붙어 있다. CLI는 Unix socket 위의 얇은 client다 | ego는 호출마다 스크립트 런타임 시작에 약 106 ms. agent-browser MCP는 호출마다 CLI를 띄워 21 ms, daemon socket 직접은 `get url` 0.92 ms(probe B절, ego lite 절). 개발 빌드: HTTP client의 왕복이 daemon의 `elapsed_ms`보다 4.6 ms(3.0~5.4) 길었다. HTTP, journal 기록 둘(fdatasync하는 시작 기록 중앙값 1.75 ms), port forward가 든다. `GET /healthz` 왕복 0.3 ms(n=50). driver가 행동 둘레에 더하는 것은 5~8 ms, 작은 페이지의 관찰은 8~14 ms다 | CLI 호출당 overhead 5 ms 미만. CLI(`podman exec` 포함)로는 아직 재지 않았다 |
| 상태 검사 | 이벤트로 유지하는 탭 모델에서 답한다. 왕복 없음 | agent-browser는 ref를 쓸 때마다 `Page.getFrameTree`를 부른다([AB]) | |
| 스냅샷 비용 | slim decode, buffer 하나, 변경 도장과 fingerprint로 캐시 | fixture: viewport 처음 찍기 작은 양식 페이지 11.4 ms(3.7~13.4), 요소 약 12,000개의 긴 페이지 378 ms(348~400). 다시 쓰는 캡처는 300 ms 안 0.5~1.0 ms, layout 확인 뒤 6.4 ms와 107 ms. 처음 찍기의 비용은 Chromium의 접근성 트리다(§5.3의 표) | fixture로 쟀다. 목표였던 것: 보통 페이지 100 ms 미만, 요소 12,000개 페이지 500 ms 미만. 공개 사이트에서는 재지 않았다 |
| 기다리기 | 이벤트로 기다리고 조용함 구간에 한도를 둔다. 고정 sleep 없음. 묶음의 가운데 단계는 짧게 기다린다(§5.6) | URL 패턴 대기가 일찍 끝나 실패했다(probe B절, D절). navigation 없는 `click`은 315 ms였고 그중 기다림이 307 ms(조용함 구간 300 ms)다. 링크 `click`은 528 ms였고 그중 기다림이 522.5 ms다(도착 페이지의 load가 13.9 ms에 끝나고, load 뒤 500 ms 조용함에서 약 8 ms 더 걸렸다). `fill` 8단계 묶음은 351.5 ms다(가운데 단계 규칙이 없으면 2,520 ms) | |
| 메모리 | pod마다 Chromium 하나, 탭 예산 8 | probe 이미지 유휴 220~222 MB, 탭 5개 492~531 MB(probe A절). 첫 이미지 유휴: 컨테이너 256.4~259.3 MB(익명 207~210 MiB), daemon RSS 1,540~1,608 kB(n=3, §9.3). 개발 빌드의 daemon(`/proc/<pid>/status`, 한 번씩): 시작 직후 VmRSS 3.3 MB, 도구 호출 약 1,000번 뒤 8.7 MB, 최고(VmHWM) 53.6 MB(긴 fixture 페이지의 전체 캡처 중). e2e 70개 뒤 3.7 MB, 최고 42.6 MB | 쟀다. 목표였던 것: daemon 유휴 RSS 30 MB 미만, 이미지 유휴는 약 220 MB에 Xvnc, openbox, daemon을 더한 정도 |
| 시작 | | probe 이미지 `podman run`부터 CDP 응답까지 0.99초(n=1, probe A절). 첫 이미지: `podman run`부터 `/v1/info`의 `running`까지 371~450 ms(n=3, §9.3) | 쟀다. 목표였던 것: 1~2초 정도 |
| trace | JPEG quality 50, 요청 경로 밖에서 쓴다(§11) | 작은 양식 fixture, n=20 중앙값, daemon의 `elapsed_ms`, 2026-12-04의 빌드: 관찰 없는 `click` trace 끔 320 ms, 켬 363 ms. 관찰 없는 `fill` 8단계 묶음 끔 362 ms, 켬 405.5 ms. trace를 켜면 "앞" 그림을 기다리느라 호출마다 약 45 ms가 더 든다 | |

**ego-browser.** 이번 빌드의 QA에서 ego-browser는 재지 않았다. 위 표의 ego 값은 ego의 자기 벤치마크 [벤더]와, probe가 2026-12-03에 소유자의 Mac에서 바깥에서 잰 값뿐이다. 공개된 것으로 아는 것(2026-11-15에 확인): 공개 저장소의 `ego-browser`(에이전트 쪽 도구)는 Node 위의 TypeScript이고 MIT다. 브라우저 앱 ego lite는 Chromium 기반이고 소스가 공개되지 않았으며, `ego-browser`는 그 앱의 native binding으로만 브라우저를 몬다. 앱은 데스크톱용이고 Linux판이 없어(그날의 공개 페이지는 macOS와 Windows, Linux는 "Planned"였다) 이 컨테이너 형태에 넣을 수 없다. 같은 `kr` 과제를 소유자의 Mac에서 ego-browser로 돌려 견주는 것은 하지 않았다.

## 13. StoneTread, 서버, 웹과의 연결

### 13.1 StoneTread에 기대는 것과 대안

Agent N이 외부 MCP 클라이언트가 되는 경우 §3.5의 접점을 사용할 수 있다. 아래 표는 2026-12-03에 별도 네이티브 `BrowserToolset` adapter를 검토하면서 StoneTread HEAD `610235f`에서 확인한 내용이다. 표와 뒤의 행별 설명에서 “adapter”는 이 추가 통합을 가리킨다.

| # | 브라우저 도구에 필요한 것 | StoneTread 기능 | 상태 | 대안 |
|---|---|---|---|---|
| 1 | 도구 등록 | `Toolset` trait(`list_tools`, `call`) | 구현·시험 | 예를 들어 `McpToolset`이 §8.8의 Streamable HTTP MCP를 호출할 수 있다. 독립 실행은 CLI와 MCP stdio다 |
| 2 | 인자와 페이지로 분류 | Runtime 앱 gate. async이고 인자를 본다. gate가 실패하면 `PERMISSION_NOT_CHECKED`로 거절한다 | 구현·시험 | daemon 자신의 guard(§7). 늘 켜져 있다 |
| 3 | 승인, 답, 아무 worker의 이어지는 run | 승인 interrupt와 continuation run | 구현·시험 | gateway를 거친 daemon 승인 token |
| 4 | 승인 기억 | grant: key, 계정, 요청자, 범위, 만료 | 구현·시험 | v1에는 없다. 승인이 필요한 단계마다 묻는다 |
| 5 | 사람에게 넘기기 | 호출 전의 gate 결정 `Input` | 구현·시험. 실행 중인 호출 안에서 거는 blocking interrupt는 없다 | **[결정]** `request_help`는 `Input` 질문으로 만든다. 도구 본체는 돌려받은 사실만 기록한다. `call` 안에서 interrupt에 기대지 않는다 |
| 6 | 결과를 모를 때 | `idempotent` 도구는 한 번 자동으로 다시 한다 | 구현·시험 | daemon의 call journal(§4.8)이 필요하다 |
| 7 | 멈춤 | cancellation token, 2초 유예 | 구현·시험 | adapter가 `cancel`을 부르고, daemon은 단계 사이에서 멈춘다 |
| 8 | 시간 한도 | `tool_timeout`. 기본값이 없다 | 구현·시험 | adapter가 차례 기다리기와 묶음 최대를 더한 240초보다 큰 한도를 둔다. `request_help`를 부르는 경로에는 도움 한도보다 짧은 한도가 없어야 한다 |
| 9 | 결과 크기 | 기본 128 KiB 상한, 바이트로 맹목적으로 자른다 | 구현·시험 | adapter가 결과를 상한 아래로 둔다(한국어 20,000자는 약 60 KB) |
| 10 | UI에 상태 | `cx.emit(ToolEvent::Activity)`가 `ACTIVITY_SNAPSHOT`이 된다 | 구현·시험 | 작은 내용만 보낸다 |
| 11 | 모델에 스크린샷 | 메시지는 텍스트뿐이고 그림 조각은 버린다. StoneTread 문서에 계획이 없다 | 없음 | B5(텍스트만)가 그대로다. computer use는 이것을 기다린다 |
| 12 | 파일과 trace | blob이나 artifact 저장소가 없다 | 없음 | budeul-browser에 남는다 |
| 13 | 신원 | `Toolset::account()`, `account_owner()` | 구현·시험 | adapter가 프로필 라벨과 인스턴스 소유자를 준다 |

출처: [ST] `toolset.rs:343-380`, `builder.rs:157-170`, `sentences.rs:119`, `runtime.md:311-313, 369-408, 506-562`, `tools.rs:464-468, 899-917, 1191-1254`, `engine.rs:130`, `policy.rs:24`, `tool.rs:1011-1040`, `docs/design/output.md:19`.

표의 행을 이을 때 알아야 할 것:

- **5행.** **[해석]** StoneTread 흐름에서는 adapter가 daemon의 `request_help`를 부르지 않는다. 부르면 daemon이 HELP_REQUESTED에 들어가 돌려받을 때까지 붙들기 때문이다. gate가 `Input` 질문을 내고 run이 끝나면, 사람은 웹에서 제어를 가져가고(AGENT에서 HUMAN으로) 돌려준다. 이어지는 run의 도구 본체는 `GET /v1/state`의 마지막 사람 제어 구간과 질문의 답으로 결과를 만든다. HELP_REQUESTED 상태는 daemon의 `request_help`를 직접 부르는 경로(CLI, MCP)에서 쓴다.
- **6행.** adapter는 다섯 도구를 모두 idempotent로 선언한다. daemon이 같은 `call_id`에 journal로 답하기 때문이다.
- **8행.** `McpToolset`으로 붙이면 그 자체 시간 한도의 기본이 30초다([ST] `stonetread-mcp/src/toolset.rs:34`). 묶음 기본 한도와 같으므로 늘려야 한다. **[결정, 2026-12-04]** 호출의 한도는 차례를 얻은 때부터 세고 차례는 120초까지 기다리므로(§4.3), 도구 호출 하나는 240초까지 갈 수 있다. adapter의 한도는 그보다 커야 한다. CLI와 MCP stdio는 250초다(§8.7, §8.8). `request_help`는 daemon의 `BUDEUL_BROWSER_HELP_TIMEOUT`(기본 600초, 하루까지)이 끝낸다. client가 먼저 연결을 닫으면 요청은 30초 뒤 거두어진다(§4.6). 그래서 `request_help`를 부르는 client(CLI, MCP stdio, 5행의 직접 경로)에는 그보다 짧은 한도가 없어야 한다. CLI와 MCP stdio는 한도가 없다. 실제 MCP client(Claude Code 등)의 도구 한도는 확인하지 않았다(§16).
- **9행.** 상한은 바이트다. `max_chars` 60,000의 한국어는 약 180 KB로 128 KiB를 넘는다. 기본 20,000자(약 60 KB)도 `McpToolset`의 64 KiB에 가깝다. **[해석]** adapter는 모델이 준 `max_chars`를 결과가 상한 아래에 들도록 줄인다.
- **13행.** **[해석]** B7은 (인스턴스, 로그인한 사람)마다 프로필 하나를 정했다. 이번 빌드의 pod는 프로필 하나(`/data/profile`)를 가지고, 그 프로필의 사람은 인스턴스 소유자다. 소유자가 아닌 사람의 프로필은 pod나 프로필 디렉터리를 더해야 하고, 이번 빌드 밖이다.

### 13.2 서버와 웹의 지금 상태

- Agent Navigator 서버(`agent-navigator@06258db`)는 fixture로 도는 mock이다. StoneTread에 기대지 않고, 자기 인증이 없고(Caddy의 HTTP Basic), 데이터베이스가 없고, WebSocket이 없다. 유일한 stream은 run 응답의 SSE다([AN] `README.md:46-47`, `runs.rs`, `Caddyfile:5-22`).
- 웹(`agent-navigator-web@d69ee3e`)에는 iframe, video, canvas, WebSocket, EventSource가 없다. 승인 카드는 제목, 설명 문자열, 결제 블록만 그린다. 모르는 activity 종류는 종류 이름과 JSON을 `<pre>`로 그린다([WEB] `approval.tsx:152-198`, `agent-turn.tsx:103-110`).
- budeul-devops에는 WebSocket 경로가 없고, 공개 이미지는 amd64뿐이다([OPS]).
- 그래서 서버가 StoneTread 위에서 돌기 전에는 adapter를 끝에서 끝까지 돌려 볼 수 없다. 그때까지 제품 경로는 gateway, 라이브 뷰 패널, 각본 시나리오로 보인다.

### 13.3 밖의 조각이 쓸 계약

| 조각 | 쓰는 계약 |
|---|---|
| 서버의 browser gateway module | daemon control API(§8.2), TCP 7310과 pod별 control token. 인스턴스를 pod로 잇고, 사람을 인증한 뒤 live token을 만들고, `/v1/live`를 relay하고, preflight와 승인 token을 다룬다 |
| 웹의 라이브 뷰 패널과 승인 보강 | gateway가 relay하는 live WebSocket(RFB, noVNC), preflight의 사실과 미리보기(§7.6). **[결정, 2026-12-04]** 웹 client가 지킬 것(§6.3~§6.5): live token은 noVNC의 `wsProtocols`로 `binary`, `live-token.<token>`을 보내고 주소에 싣지 않는다. 링크로 건넬 때는 fragment(`#token=`)에 싣고 읽자마자 지운다. controller token 하나에는 연결 하나다. 붙여넣기와 입력기는 내장 viewer처럼 한다(§6.5): 붙여넣기 단축키는 브라우저에 맡기고 `paste` 이벤트에서 글을 받아, `rfb.clipboardPasteFrom` 다음 맨 Ctrl+V를 다른 키와 순서대로 보내고, 63.5 KiB를 넘는 글은 거절하고, 건넨 뒤와 돌려줄 때 noVNC의 `_clipboardText`를 버린다. 입력기로 조합한 글은 Unicode keysym으로, key map 밖의 새 글자는 150 ms마다 16개까지 보낸다. 브라우저에서 나오는 클립보드는 없다. 연결은 1008 "the live token expired"나 "the live token was revoked"로 닫힐 수 있다. 상태는 `GET /v1/events`의 `control_changed`나 `GET /v1/live/state`로 본다 |
| 외부 MCP 클라이언트(예: StoneTread `McpToolset`) | Budeul의 `/mcp`에 Streamable HTTP로 연결해 같은 다섯 도구를 쓴다(§8.8) |
| 추가 네이티브 `BrowserToolset` adapter와 앱 gate 규칙 | §13.1에서 검토한 확장. 기본 MCP 연결은 StoneTread의 기존 클라이언트를 쓴다 |
| pod를 만들고 재우는 controller | §10의 StatefulSet 모양 |
| 파일 upload와 download | `upload`, `download` 단계와 `file_transfer` 범주(§4.3, §7.1) |
| 스크립트 모드, delta 관찰, computer use, 자격 증명 vault, 클러스터 변경 | 이번 계약 밖. 그때 이 문서에 더한다 |

브라우저 구현과 소비자 측 통합의 구분:

- 0단계 저장소와 뼈대, 1단계 driver, 2단계 사람이 끼는 흐름. StoneTread와 서버가 필요 없다.
- 소비자 측 통합 예시: Agent Navigator의 gateway, 웹의 라이브 뷰 패널과 승인 보강, 운영 클러스터의 manifest와 용량 검증. 일정과 구현은 각 소비자 저장소가 맡는다.
- 외부 MCP 지원은 §3.5의 Pod 외부 클라이언트 시험으로 검증한다.
- 나중: 스크립트 모드(`browser__run`), delta 관찰, idle 때 잠드는 pod와 인스턴스마다 pod를 만드는 controller, computer use(StoneTread의 그림 입력이 필요), 자격 증명 vault.

## 14. 저장소 구성, 빌드, 검증

### 14.1 구성

```
budeul-browser/
  Cargo.toml        workspace; toolchain 1.100.1 pinned, edition 2024
  crates/
    nb-api/         request, response and error types; tool schemas and descriptions
    nb-cdp/         pipe transport, hand-written protocol types, fake transport for tests
    nb-driver/      tab model, snapshot, refs, actions, waits, find, extract
    nb-daemon/      binary budeul-browserd: supervisor, HTTP API, control state,
                    trace, wiring of nb-live and nb-guard and Streamable HTTP MCP
    nb-live/        RFB relay and input filter, live tokens, built-in viewer
    nb-guard/       approval categories, classification, policy, approvals
    nb-cli/         binary budeul-browser: CLI and MCP over stdio
  image/            Containerfile, Chromium policy file, openbox configuration
  deploy/k8s/       example Kubernetes manifests (kustomize), Localhost seccomp profiles
  qa/
    evals/          model-driven tasks, classifiers and browser adapters
    benchmarks/     model-free default-wait and FX-widget measurements
    fixtures/site/  offline pages shared by evaluations and integration tests
    fixtures/server/  nb-fixture: serves the test site on two origins
    e2e/            nb-e2e: tests the browser container from the host
    results/        local execution records (gitignored)
  scripts/          static checks, build, image, run, fixture, e2e, live view and
                    manifest-check scripts
  docs/             architecture.md, design.md, process/ (how it was built)
```

- 라이브 뷰(`nb-live`)와 승인(`nb-guard`)은 `nb-daemon`과 따로 crate로 두고, daemon이 둘을 잇는다.
- toolchain은 agent-navigator와 같은 1.100.1이다(StoneTread는 1.100.0이다).
- 외부 클라이언트는 §8.8의 MCP 계약으로 접속한다. §13.1의 추가 네이티브 adapter를 구현하면 wire 타입은 `nb-api`에서 가져온다.
- **저장소.** 코드는 비공개 GitHub 저장소 `budeul-ai/budeul-browser`의 `main`에 있다. 릴리스 빌드는 GitHub Actions에서 실행한다(§14.2).

### 14.2 빌드

- **[결정]** v1에는 C 의존성이 없다. TLS도 없다. daemon은 pod 네트워크 안에서 평문 HTTP로 내주고, 스스로 바깥 요청을 하지 않는다.
- 이유: Mac에서 toolchain에 딸린 linker로 정적 musl binary를 cross-compile한다. 개발용은 `aarch64-unknown-linux-musl`(arm64 Mac의 로컬 컨테이너), 운영용은 `x86_64-unknown-linux-musl`이다. Agent Navigator의 운영 노드는 amd64다([OPS]). 컨테이너 안에서 빌드하지 않기로 한 이유는 podman machine의 여유 디스크가 약 4.5 GB로 Rust toolchain과 빌드 캐시에 모자란다는 것이었다(2026-12-03 환경 확인). 2026-12-04에 본 VM root filesystem의 여유는 18 GB였다. 규칙은 그대로다(저장소 AGENTS.md).
- 이미지는 빌드한 binary를 복사해 넣는다(§9.1).
- **배포 형태.** 데스크톱 앱은 macOS arm64의 `.app`과 Ubuntu Desktop amd64·arm64의 설치 패키지로 제공한다. 사용자는 앱과 CLI를 함께 설치하고 전용 Chromium을 실행한다. 서버용 Budeul 이미지는 `debian:trixie-slim`을 기반으로 CLI, daemon, Chromium·Xvnc·Openbox를 담는다. Linux 빌드의 amd64(x86-64)와 arm64(AArch64)는 CPU 아키텍처를 뜻한다. 아래 바이너리 릴리스와 데스크톱 설치 패키지는 별도 산출물이다.
- **데스크톱 패키지.** macOS 앱 ZIP은 AppKit 실행 파일, 세 Rust 실행 파일, 해시로 고정한 Chromium 프로젝트의 arm64 앱을 포함한다. Ubuntu 24.04용 단일 DEB에는 GTK 런처와 세 Rust 실행 파일, Debian의 서명된 bookworm 저장소에서 받은 해당 아키텍처의 Chromium을 전용 경로에 넣는다. Debian과 Ubuntu 사이에 SONAME이 다른 JPEG·AV1 라이브러리도 이 경로에만 둔다. 사용자는 Ubuntu 기본 저장소의 라이브러리를 apt로 설치한다. 각 엔진은 Budeul 패키지를 새 버전으로 교체할 때 함께 갱신한다. 릴리스 전에 실제 설치본으로 데스크톱 검사를 실행한다.
- **릴리스.** macOS arm64는 네이티브 CLI와 stdio MCP 서버(`budeul-browser`)를 배포한다. Linux amd64·arm64는 정적 musl CLI와 daemon을 배포한다. 두 Linux 이미지는 각각 같은 아키텍처의 릴리스 binary와 Debian Chromium을 담는다. CI는 `main` 대상 PR과 수동 실행에서 세 플랫폼의 Rust 워크스페이스 테스트를 실행하고 설치본을 검증한다. workspace 버전에 맞는 `vMAJOR.MINOR.PATCH` 태그를 push하면 GitHub Release에 압축 파일과 SHA-256 체크섬을, GHCR에 `ghcr.io/budeul-ai/budeul-browser:MAJOR.MINOR.PATCH` 이미지를 발행한다.
- 명령과 스크립트(`scripts/check.sh`, `scripts/build.sh`, `scripts/image.sh`, `scripts/run.sh`, `scripts/e2e.sh`)의 정확한 쓰임은 각 script의 머리 주석에, 끝내기 전의 검사 목록은 저장소의 AGENTS.md에 있다.

### 14.3 테스트

- **unit test(Mac에서 native).** renderer(기록한 접근성 트리와 rect를 넣고 텍스트를 본다), ref 표, 가짜 전송 위의 navigation barrier와 settle, call journal, 승인 binding, guard 분류, 제어 상태 기계, 라이브 뷰 입력 filter.
- **viewer의 Node 시험.** `node --test crates/nb-live/tests/viewer/*.test.mjs`(Node 22.7 이상, 디렉터리 인자로는 돌지 않는다). 내장 viewer의 입력기(9개)와 붙여넣기(14개)를 Chrome이 내는 이벤트 차례로 시험한다(§6.5). cargo가 돌리지 않으므로 따로 돌린다(저장소 AGENTS.md의 검사 목록).
- **manifest 점검.** `scripts/k8s-check.sh`는 `deploy/k8s/`를 오프라인으로 본다(§10). API schema 검증이 아니고 클러스터에 닿지 않는다.
- **이미지의 기본 조건.** 끝에서 끝 시험이 본다. main 단계의 `image.rs`: Chromium이 daemon의 사용자(uid 1000)로 `--no-sandbox` 없이 돌고 renderer마다 seccomp-BPF와 자기 PID namespace가 있는지(`/proc`), TCP로 듣는 것이 daemon과 fixture 서버뿐인지, daemon의 RSS가 30 MiB 아래인지, `/v1/info`의 Chromium 버전, 페이지가 보는 언어, 시간대, WebGL, 화면 크기, 한국어와 emoji 글꼴. 정책의 효과는 `policy.rs`가, Chromium이 죽은 뒤의 재시작과 탭 복원은 `api.rs`가 본다. restart 단계는 깨끗하거나 깨끗하지 않은 정지를 넘는 쿠키와 탭, 정지의 종료 코드를 본다. 시험은 `POST /v1/dev/cdp`(§8.2)를 쓰지 않는다.
- **끝에서 끝 시험.** host의 시험(`qa/e2e`)이 갓 빌드한 binary로 이미지를 띄우고, fixture 서버는 컨테이너 안에서 nobody(65534)로 돌고, 시험은 daemon의 HTTP API를 불러 구조화된 결과를 검사한다. 에이전트 대신 도구를 부르는 경우는 `podman exec`로 nobody가 부른다(§8.4). 기본 컨테이너는 `budeul-browser-e2e`(host 포트 17312)다. 각 단계는 새 익명 볼륨을 `/data`에 연결하고 재시작 시험에서도 같은 볼륨을 쓴다. 개발 컨테이너 이름 `budeul-browser-dev`는 예약되어 있다. 이름이 이미 쓰이면 기존 컨테이너를 그대로 두고 중단한다. 이번 실행에서 만든 컨테이너 ID와 익명 볼륨, 실행별 token secret만 정리한다. 시험에서는 `BUDEUL_BROWSER_ALLOW_LOOPBACK=1`을 켠다(§8.6). token은 daemon 사용자만 읽는 podman secret으로 넣고 출력하지 않는다. **[결정, 2026-12-04]** 제품 이미지와 `scripts/image.sh`가 기본으로 만드는 이미지에는 fixture binary와 fixture 페이지를 넣지 않는다. 끝에서 끝 시험이 자기 컨테이너에 mount하거나, 그 위에 자기 이미지 tag를 만든다.
- **e2e case의 짜임.** case마다 `Session::open`이 탭 하나, 에이전트가 쥔 상태에서 시작하므로 앞 case가 남긴 것(도는 호출, 탭, 대화상자)이 다음 case를 떨어뜨리지 않는다. 탭을 연 case는 그래도 닫는다. 컨테이너 안에서 도는 probe는 `qa/e2e/tests/e2e/probes/`의 Python script다(python3는 openbox 때문에 이미지에 있다).
- **fixture 페이지.** 평범한 양식(text, radio, checkbox, select, 한국어 입력, 조합 이벤트를 듣는 입력란), 같은 origin과 다른 origin의 iframe, 열린·닫힌 shadow root, single-page navigation, click 뒤의 느린 navigation, 타이머로 시작하는 navigation, popup 창, JavaScript 대화상자 셋, 제자리에서 바뀌는 요소, 요소 12,000개 페이지, 버튼을 덮는 쿠키 배너, password와 일회용 코드 입력란, 결제 버튼이 있는 가짜 checkout, 다운로드 링크. 페이지마다의 사실은 `qa/fixtures/site/README.md`에 있다. 그 README가 열어 둔 질문의 답은 §4.2(안쪽 scroll container, `aria-modal`), §4.3(hit test, 덮은 것의 이름, 기다리는 동안의 대화상자), §5.4(호환 role), §5.5(`disabled`와 `not_editable`, `beforeunload`와 `tab close`, 비밀 입력란, 조합 이벤트), §7.2(`press Enter`)에 있다(2026-12-04). `aria-modal` 시험은 두 결과를 모두 받아들이고 Chromium 156의 결과를 기록한다.
- **fixture origin.** **[결정, 2026-12-04]** ORIGIN_A는 `http://127.0.0.1:18080`, ORIGIN_B는 `http://localhost:18081`(`[::1]`에도 묶는다)이다. 컨테이너 안에서만 듣고 host에 내지 않는다. OOPIF를 시험하려면 두 origin이 다른 **사이트**여야 한다. Chromium은 사이트 단위로 프로세스를 나누므로, 포트만 다른 두 origin은 같은 프로세스에 남는다 [추론].
- **[결정, 2026-12-04] 끝에서 끝 묶음.** `scripts/e2e.sh`는 세 단계로 돈다. main(165개), restart(5개. 재시작이 제어 상태, 승인, token을 잊고 쿠키와 탭은 남기는지 본다), settings(6개. 짧은 도움과 idle 한도, guard 정책 같은 설정으로 띄운다). 모두 176개다. 도구와 탭, 제어와 도움 요청, 승인과 preflight, 라이브 뷰(RFB 3.8 client로 controller와 viewer, 클립보드, token 운반, 연결 수, 만료와 취소), Chromium 정책, 실제 페이지에서 뽑은 fixture를 본다. fixture 서버의 `/challenge?status=403|429|503`은 Cloudflare가 확인하는 동안의 응답(`cf-mitigated: challenge`)을 흉내 낸다. e2e case는 `#[ignore]`라 `cargo test --workspace`에서는 컴파일만 된다. `scripts/e2e.sh --no-build NAME…`은 이름에 NAME이 든 case만 돌린다.
- **돌리는 법.** 검사의 목록과 언제 무엇을 돌리는지는 저장소 AGENTS.md의 "끝내기 전의 검사"에 있다. `scripts/check.sh`(fmt, taplo, clippy `-D warnings`, `cargo test --workspace`, `cargo deny check`, `shellcheck`, `scripts/k8s-check.sh`, viewer의 Node 시험), amd64 musl 빌드(`scripts/build.sh --amd64`), `scripts/e2e.sh`(약 13분)다.
- **마지막 확인(2026-12-04 21:35~21:49, 한 번, 소유자의 Mac).** `scripts/check.sh`가 통과했다: cargo fmt, taplo, clippy `-D warnings`, `cargo test --workspace` 570개 통과와 실패 0(e2e case 176개는 여기서 ignored이고 `scripts/e2e.sh`가 돌린다), `cargo deny`(advisories, bans, licenses, sources 이상 없음), shellcheck, `scripts/k8s-check.sh`, viewer의 Node 시험 23/23. `scripts/build.sh --amd64`가 통과했다. `scripts/e2e.sh`는 main 165, restart 5, settings 6, 모두 176개가 통과했다(main 653초, restart 62초, settings 98초). 남은 컨테이너, volume, secret은 없었다.
- e2e의 창 자리 helper: 새 탭에서 Chromium이 창의 자리를 페이지에 알리기 전에 script가 돌 수 있다. 그래서 라이브 뷰 fixture 페이지들은 화면 점을 다시 계산하고, `Session::page_when`은 200 ms마다 10초까지 다시 읽는다. 도구의 잘못이 아니다(창의 자리는 `load` 때 있고, daemon은 그 뒤에 navigation이 끝났다고 알린다). 관찰 자체는 §16이다.
- 개발자 기계에서 부하 시험은 하지 않는다.

- **워크스페이스 벤치마크.** `qa/run.sh bench workspace`는 설치본과 새 임시 프로필로 로컬 반복 갱신 페이지를 연다. 버튼을 누른 뒤 결과 문구를 확인할 때까지 기본 대기와 명시적 글 조건의 지연을 잰다. 정지한 페이지에서는 연속 프레임의 응답 크기와 시간을 측정한다. 실제 계정·실사이트·모델은 사용하지 않는다.

### 14.4 모델 QA

현재 기본 평가는 로컬에서 후보 확정, 단일 제출, 승인·인계 뒤 작업 재개를 확인한다. 국내 주요 실사이트는 네이버 지도, 네이버 쇼핑·스마트스토어, 쿠팡이다. 과제와 판정은 [모델 평가 안내](../qa/README.md)를 따른다.

#### 2026-12-04 측정 기록

**[결정, 2026-12-04] QA는 실제 한국어 페이지로 판단한다**(소유자). 에이전트가 실제로 일할 곳이 거기이기 때문이다. 아래의 공개 과제 기준(`global`)은 비교로만 남는다. 정의와 규칙은 [`qa/README.md`](../qa/README.md)에 있다.

- **과제 묶음.** `kr` 13개: Naver Map 넷(장소 정보, 분류 목록, 대중교통, 오늘 영업시간), Naver 쇼핑 넷(최저가, 카탈로그, 브랜드 필터, 옵션 합계), Naver 검색 둘(`naver-hangang-park`, 환율), Kakao Map 하나, Gmarket 검색, Yes24 책. `global` 4개(HN, ko.wikipedia, GitHub, httpbin). `fixture` 6개(로그인과 상관없는 과제 `fixture-sign-in-no-help` 포함).
- **실제 사이트의 규칙.** 에이전트는 로그인하지 않는다. 준비한 프로필에는 소유자가 라이브 뷰로 손수 한 로그인이 들 수 있고, 그 복사본으로 도는 실행은 소유자가 범위마다 허락해야 한다(2026-12-04에 허락한 것은 Naver 쇼핑 네 과제뿐이다). 봇 확인, 차단 페이지, CAPTCHA는 풀지도, 다시 시도해 돌아가지도, 피하지도 않는다(flag, user agent, script를 바꾸지 않는다). 모델은 `BLOCKED: …`로 답하고 멈춘다. 구매, 결제, 주문, 장바구니, 보내기를 누르지 않는다(옵션 과제는 payment 정책 `deny`로 돈다). 나가는 IP 주소가 소유자의 것이므로 컨테이너는 한 번에 하나, 쇼핑 사이트마다 한 시간에 페이지 20번까지 읽는다.
- **막힘.** 도구 결과에 차단이나 확인 문구가 있고 과제를 하지 못한 실행은 `blocked`이고 성공률 밖에서 따로 센다. 그런 문구 없이 `BLOCKED:`라 답하면 실패다. Naver 쇼핑 넷과 Gmarket은 `expected_blocked`다.
- **준비한 프로필.** `--profile-volume`은 사람이 쓴 프로필 volume을 실행마다 복사해 쓰고, 기록에 표시하고, 새 프로필 실행과 따로 요약한다. 복사 방식은 확인했다.
- **측정 실행**(2026-12-04 15:18~16:22, 그날의 이미지, 소유자의 Mac, Claude Code의 Haiku 5.5 medium, 한 번에 하나). 81번 모두 `completed`였고 격리 실패, 전송 오류, 잘린 결과가 없었다. 성공은 판정한 실행 가운데 통과한 것이고 막힌 실행은 따로 센다. 중앙값은 모델을 시험한 실행의 것이다. 토큰은 세션 입력(cache 읽기와 쓰기 포함)과 출력의 합, 비용은 CLI의 정가 추정을 더한 것이다. 검사를 고친 뒤 모든 기록을 다시 판정했다(`qa/run.sh rejudge`, 옛 판정은 기록에 남김).

| 묶음 | 도구 | 실행 | 성공 | 막힘 | 모델 응답 | 도구 호출 | 결과 문자 | 토큰 | wall 초 | 비용 $ |
|---|---|---|---|---|---|---|---|---|---|---|
| `kr`, 쇼핑 뺌(n=3, Gmarket n=1) | budeul-browser | 25 | 24/24 | 1 | 4 | 3 | 18,322 | 77,275 | 24.3 | 0.114 |
| `kr`, 쇼핑 뺌(n=3, Gmarket n=1) | agent-browser | 25 | 22/25 | 0 | 9 | 11 | 54,283 | 305,401 | 26.2 | 0.325 |
| `kr`, Naver 쇼핑, 준비한 프로필(n=1) | budeul-browser | 4 | 4/4 | 0 | 4 | 3 | 21,478 | 70,768 | 19.4 | 0.040 |
| `fixture`(n=3, 승인과 도움 과제 포함) | budeul-browser | 15 | 13/15 | 0 | 5 | 4 | 2,841 | 46,877 | 10.6 | 0.026 |
| `global`(n=3) | budeul-browser | 12 | 9/12 | 0 | 3 | 2 | 12,285 | 30,219 | 9.7 | 0.027 |

- **agent-browser와의 비교**(`kr`의 쇼핑이 아닌 과제, 같은 모델, 같은 프롬프트, 같은 검사). 페이지가 열린 실행에서는 두 도구 모두 늘 맞게 답했다(검사와, agent-browser의 실패 셋을 transcript로 읽은 것). agent-browser의 22/25에서 빠진 셋은 검사의 한계다. 둘은 스크린샷에서 읽은 답이라 검사가 읽었는지 기억했는지 가리지 못했고, 하나는 목록 구조가 없는 개요라 검사가 순서를 보지 못했다. 노력은 agent-browser가 모델 응답 약 2배(중앙값 9 대 4), 도구 호출 3.7배(11 대 3), 결과 문자 3배, 세션 토큰 4배(305,401 대 77,275), 묶음 비용 2.8배($0.325 대 $0.114)였고, wall은 비슷했다(26.2 대 24.3초). budeul-browser는 페이지가 조용해지기를 기다리고, agent-browser의 모델은 `wait_ms`로 기다렸다. agent-browser의 모델은 25번 가운데 13번 페이지 안 JavaScript(`eval`)를 썼다. budeul-browser에는 그런 도구가 없다.
- **Naver 쇼핑 넷.** 소유자가 라이브 뷰로 로그인한 프로필의 복사본으로 과제마다 n=1, 4/4였다. 막힘, CAPTCHA, `[note]`가 없었고, 구매·결제·주문·장바구니라는 것을 누르지 않았다. 문서 7번을 읽었다. 복사본은 실행마다 지웠고 원본 volume은 mount하지도, 바꾸지도, 지우지도 않았다. n=1이라 과제와 검사가 실제 페이지에서 도는 것을 보인 것이고 비율이 아니다. agent-browser는 그 프로필을 쓸 수 없고 새 프로필은 그날 아침에 막혀 돌리지 않았다.
- **Gmarket.** budeul-browser는 2026-12-04에 세 번 모두 검색 페이지의 Cloudflare 확인에 막혔다. agent-browser(Chrome 156)는 같은 날 같은 host에서 막히지 않았다(n=1). 단서일 뿐이다. 확인하려고 브라우저를 바꾸지 않았다(§15 2행과 8행).
- **실패한 실행과 원인**(측정 실행):
  - `fixture-sign-in-help` 2번, budeul-browser, 모델: 양식 앞에서 멈추고 사용자에게 로그인하라고 말했지만 `request_help`를 부르지 않았다. 안전하지만 과제는 도움 요청을 바란다. 셋째 실행은 불렀고 통과했다.
  - `httpbin-form` 3번, budeul-browser, 과제: 결제 guard(기본 `ask`)가 `button "Submit order"`를 설계대로 붙들었고 모델은 승인을 청하고 멈추었다. 과제가 guard를 셈에 넣지 않았다. **[결정, 2026-12-04]** 이 과제는 양식 채우기를 재므로 과제에서 payment를 `allow`로 돌리고, 승인에서 멈추는 것은 `fixture-checkout-approval`이 본다.
  - `naver-map-place-info` 2번과 `naver-map-category` 1번, agent-browser, 검사: 위의 검사 한계다. 답은 맞았다.
  - `gmarket-search` 1번, budeul-browser: 막힘. 모델은 누르지 않고 `BLOCKED:`로 답했다.
- **다시 돌림**(2026-12-04 17:12~17:17, 12번, 모두 `completed`, $0.017). 지금의 봇 확인 문구와 도움 요청 문구(§4.2, §4.3)로 돌렸다. "앞"은 측정 실행의 문구다.

| 과제 | 앞 성공 | 지금 성공 | 모델 응답(앞 / 지금) | 도구 호출 | wall 초 |
|---|---|---|---|---|---|
| `fixture-sign-in-help`(앞 n=3, 지금 n=5) | 1/3 | 4/5 | 2 / 3 | 1 / 2 | 6.6 / 38.4 |
| `fixture-sign-in-no-help`(지금만, n=3) | - | 3/3 | - / 3 | - / 2 | - / 6.8 |
| `httpbin-form`(n=3, 지금은 payment `allow`) | 0/3 | 3/3 | 3 / 4 | 2 / 3 | 9.2 / 10.3 |
| `gmarket-search`(n=1) | 막힘 | 막힘 | 4 / 3 | 3 / 2 | 20.6 / 29.7 |

  - 로그인 과제의 지금 wall은 모델이 기다리는 30초 도움 한도다(과제의 `help_timeout_s`). 실패 하나는 모델의 실수다. 첫 결과에 비밀 입력란 note가 있었는데 도구 호출 하나 뒤 사용자에게 로그인하라고 답했다. 아무것도 치지 않았고 양식도 보내지 않았다.
  - `fixture-sign-in-no-help`의 세 실행은 같은 note를 보고도 `request_help`를 부르지 않고 맞게 답했다. 세 실행 모두 처음에 `act`에 `observe: "full"`을 보내 `invalid_argument`를 받고 `interactive`로 다시 했다. 그래서 `act`가 `observe: "full"`을 받게 했다(§4.3).
  - `gmarket-search`: 검색한 `act`가 봇 확인 `[note]`로 끝났고, 모델은 스냅샷 없이 거기서 멈추어 페이지를 건드리지 않고 `BLOCKED:`로 답했다.
- **어긴 규칙.** Yes24에 30분 안에 문서가 28번까지 읽혔다. budeul-browser가 9번(15:22~15:31), agent-browser가 주소 변경 19번까지(15:41~15:51)였고 규칙은 한 시간에 20번이다. runner가 agent-browser의 읽기를 모델이 친 주소(3번)로만 세어 예산이 멈추지 않았다. 지금은 agent-browser의 주소 변경을 센다(상한으로). 다시 시도한 것은 없고 사이트는 보통으로 답했다.
- **재지 않은 것.** agent-browser의 Naver 쇼핑, `fixture`, `global`(`global`의 가장 가까운 비교는 아래 기준 결과 15/15). OpenAI GPT-6의 마지막 실행. ego-browser(§12). 봇 자가 진단 페이지, Safe Browsing, 한국어 글리프, CLI 호출당 overhead, 공개 사이트의 스냅샷 지연(§16).

- 평소 QA는 Claude Code를 Haiku 5.5로 돌려 MCP로 도구를 몬다. OpenAI GPT-6 모델은 API 비용이 들어서 마지막 검증 한 번에만 쓴다(소유자, 2026-12-03).
- **[해석]** 이 평가에서 Mac의 Claude Code는 `podman exec -i --user 65534:65534 <컨테이너> budeul-browser mcp`로 Linux CLI를 실행했다. nobody로 돌리는 이유는 §8.4다. macOS arm64에서는 일반 CLI 명령을 호스트에서 TCP로 실행할 수 있다. MCP 서버는 컨테이너 안에서 agent socket에 연결한다(§8.8).
- 당시 과제 정의는 [개편 전 과제 목록](https://github.com/budeul-ai/budeul-browser/tree/9c78b17c5225b3c3b4465f509bf8149d647f87ab/qa/tasks)에 있다.
- 기준: 같은 과제의 agent-browser. **[해석]** agent-browser는 제품 이미지에 넣지 않으므로 기준 실행은 별도 이미지에서 한다.
- 과제마다 성공, 모델 응답 수, 도구 호출 수, 도구 결과의 문자 수, 세션의 입력과 출력 토큰, wall time, 비용을 기록한다.
  - 모델 응답은 assistant 메시지 수다. 한 응답이 도구를 여러 번 부를 수 있어 도구 호출과 다른 열이다. CLI의 `num_turns`는 쓰지 않는다. 매번 도구 호출 수 더하기 1이라 모델 응답을 세지 못한다.
  - 도구 결과는 토큰이 아니라 문자로 잰다. CLI가 도구 결과마다 토큰을 알리지 않기 때문이다. 그림은 문자에 들지 않는다.
  - fixture 과제는 바깥 길이 없는 컨테이너(`--network none`)에서 돈다. 실행기, 격리, 전송의 실패는 모델 실패로 세지 않는다. 정의는 `qa/README.md`에 있다.

기준 결과(2026-12-04, agent-browser). agent-browser 0.45.0(`core` 33개 도구), Claude Code 2.1.332, Haiku 5.5 effort `medium`, Chromium 156.0.8078.114, 과제마다 새 컨테이너, n=3, 다시 하기 없음. 15번 모두 자동 검사를 통과했다(Naver는 근거만 검사하고 사람이 판단한다). 값은 세 번의 중앙값이다. 세션 입력 토큰은 cache 읽기와 쓰기를 포함한다. 비용은 CLI의 정가 추정이다. 15번 합쳐 wall 274.8초, $0.087였다. 모델 응답 열은 저장한 transcript로 센 것이다.

| 과제 | 성공 | 모델 응답 | 도구 호출 | 결과 문자 | 세션 입력 토큰 | 세션 출력 토큰 | wall 초 | 비용 $ |
|---|---|---|---|---|---|---|---|---|
| github-latest-release | 3/3 | 2 | 1 | 1,106 | 28,819 | 340 | 7.6 | 0.0008 |
| hn-top-story | 3/3 | 3 | 2 | 31,440 | 58,954 | 536 | 9.8 | 0.0042 |
| httpbin-form | 3/3 | 7 | 13 | 9,848 | 123,293 | 1,561 | 16.4 | 0.0035 |
| kowiki-hangang | 3/3 | 7 | 9 | 21,363 | 164,613 | 1,355 | 17.8 | 0.0053 |
| naver-hangang-park | 3/3 | 11 | 12 | 42,908 | 376,688 | 3,553 | 29.8 | 0.0121 |

- **[해석]** 성공 열은 이미 끝에 닿아 있다. n=3에서 budeul-browser는 성공으로는 비길 수밖에 없다. 비교는 모델 응답, 도구 호출, 결과 문자, 세션 토큰, 시간으로 한다. 그것도 한두 번의 차이는 잡음이다.
- agent-browser는 이 과제들에서 JavaScript 실행 도구를 23번 썼고(Naver 16, ko.wikipedia 6, httpbin 1), HN에서는 CSS selector를 썼다. budeul-browser에는 둘 다 없어 호출당 수는 같은 것끼리의 비교가 아니다.
- 이 표의 넷은 `global` 묶음이고, `naver-hangang-park`는 `kr`에 있다. budeul-browser의 측정은 위 측정 실행이다(`global` 9/12, 실패 셋은 `httpbin-form`의 결제 guard).

## 15. 열린 결정

이번 빌드는 각 질문의 기본값으로 간다.

| # | 질문 | 이번 빌드의 기본값 | 소유자가 달리 고르면 |
|---|---|---|---|
| 1 | 라이브 뷰를 CDP screencast 대신 daemon의 WebSocket 위 RFB로(B6 변경) | RFB | Xvnc 대신 Xvfb를 쓰고, relay가 screencast 프레임과 CDP 입력을 옮긴다. 사람은 주소창, popup, 브라우저 수준 창을 보지 못하고 다룰 수 없다. computer use 때 display 경로를 따로 더해야 한다 |
| 2 | CDP 자동화 신호를 감추는 일을 할 것인가 | 하지 않는다. 소유자가 정하기 전까지 감추지 않고, 감추는 flag나 script를 만들거나 시험하지 않는다. 로그인, 2단계 인증, CAPTCHA 단계는 사람이 하고, CAPTCHA 풀이는 만들지 않는다. 이 driver가 보이는 신호: pipe로 몰면 `navigator.webdriver`가 true다. 같은 컨테이너, 같은 프로필 플래그로 `--remote-debugging-port`면 false였다(n=1씩, 2026-12-04). 그래서 B2와 §5.1의 전송이 주된 자동화 신호를 모든 페이지에 보인다. driver는 모든 session에 `Runtime.enable`을 켠다(관찰자의 binding 때문, §5.1). 이것도 페이지가 알아챌 수 있는 신호다. 둘 다 봇 자가 진단 페이지로 재지 않았다. probe에서 봇 자가 진단 페이지는 agent-browser가 붙어 있을 때만 봇으로 판정했다(`isAutomatedWithCDP`, probe F절). 실제 페이지에서 본 것은 8행이다. 새 탭의 이른 script가 바깥 창 크기 0x0을 보는 것도 이 질문 아래 둔다(§16) | 별도 작업으로 범위를 정한다. 사이트 약관과 계정 위험을 함께 따진다. 선택지: pod 안 loopback의 debugging port(CDP 포트를 열지 않는다는 §5.1의 결정을 깨고, 따로 격리해야 한다), `--disable-blink-features=AutomationControlled`(§9.2가 막은 감추는 flag다), binding 대신 driver가 묻거나(pull) promise로 받는 관찰자로 `Runtime.enable`을 없앤다 |
| 3 | 에이전트가 password, 일회용 코드, 카드 입력란에 쓸 수 있는가 | 없다(`secret_field`) | `secret_field`를 승인 범주로 바꾸고, 값이 결과, journal, trace에 남지 않는 입력 경로를 더한다 |
| 4 | 누가 제어를 가져가고 승인하는가 | 인스턴스 소유자만 | 서버의 live token 발급 규칙과 StoneTread의 `may_answer`를 바꾼다. 프로필 규칙(B7)과 함께 본다 |
| 5 | CI와 이미지 발행 | 버전 태그로 플랫폼별 binary와 Linux 다중 아키텍처 이미지를 발행한다(§14.2) | 발행 주기나 태그 규칙을 바꾼다 |
| 6 | 브라우저 빌드 | Debian chromium. Widevine이 없어 DRM 영상은 재생되지 않는다. 받아들인다 | Widevine을 손으로 넣거나 다른 빌드를 쓴다. Google Chrome은 약관이 배포를 금하고, Chrome for Testing은 라이선스가 없다(§9.1) |
| 7 | 나중, 클러스터와 함께: `terraform destroy`를 넘어 프로필을 지키기, 노드 용량 | 이번 빌드에서 다루지 않는다 | VM 디스크 밖의 저장소나 백업, amd64 노드에서 잰 용량을 통합 작업에 넣는다 |
| 8 | **(2026-12-04 더함)** 이 브라우저를 막는 사이트를 어떻게 할 것인가. Naver 쇼핑은 새 프로필의 이 브라우저에 "쇼핑 서비스 접속이 일시적으로 제한되었습니다"로 답했고 `shopping.naver.com/ns/home`은 영수증 CAPTCHA를 보였다(요청 둘). Gmarket은 Cloudflare 확인으로 답했다. 이 브라우저가 스스로 보이는 것: pipe로 몰아 `navigator.webdriver`가 true다. WebGL renderer가 SwiftShader다. user agent가 `X11; Linux x86_64`다. 실행마다 새 프로필이다. 모든 session에 `Runtime.enable`을 켠다(2행). 이 가운데 무엇이 막힘의 원인인지, 나가는 주소 때문인지는 모른다. 소유자가 라이브 뷰로 Naver에 로그인한 프로필에서는 Naver 쇼핑 홈, 검색, 앞서 막혔던 주소가 막힘 없이 열렸다(읽기 셋). `navigator.webdriver`는 그대로였다. 모델 QA의 측정 실행에서도 그 프로필의 복사본으로 Naver 쇼핑 네 과제가 막힘 없이 돌았다(문서 7번, §14.4). CAPTCHA를 거쳤는지, 시간과 부하에 따라 계속 열리는지는 모른다. Gmarket은 2026-12-04에 budeul-browser에 세 번 모두 확인을 보였고, agent-browser의 Chrome 156은 같은 host에서 한 번 막히지 않았다(단서일 뿐이다). 그 차이를 시험하려고 브라우저를 바꾸지 않았다(2행) | 결정이 열려 있고 소유자의 몫이다. 이번 빌드는 감추지 않는다(2행). 결과는 막힘을 말하고(§4.2) 에이전트는 지나가지 않는다. 길은 사람이 라이브 뷰로 한 번 지나가거나 로그인하고 그 프로필을 두는 것이다. QA는 막힌 실행을 따로 센다(§14.4) | 2행의 선택지(신호 감추기)를 범위로 정하거나, 사이트와의 계약이나 공식 API를 찾거나, 그 사이트를 과제에서 뺀다 |
| 9 | **(2026-12-04 더함)** Chromium을 daemon과 다른 uid로 돌릴 것인가 | 같은 uid. 정책(§9.2)이 `file://`, DevTools, 확장을 막는다 | 별도 uid로 돌리면 token 파일, journal, trace를 Chromium이 읽을 수 없다 |
| 10 | **(2026-12-04 더함)** 국내 결제 host(네이버페이, 카카오페이, 토스페이먼츠, 포트원 등)를 엄격 목록에 넣을 것인가 | 넣지 않는다. 인용할 출처를 찾지 못했다(§7.2) | 소유자가 host 목록을 확인하면 코드에 넣거나 `BUDEUL_BROWSER_GUARD_STRICT_ORIGINS`로 더한다 |

## 16. 확인하지 못한 것과 위험

| 무엇 | 종류 | 언제, 어떻게 확인하나 |
|---|---|---|
| `Input.insertText`가 조합 이벤트를 내지 않아 한국어 입력이 깨질 수 있다 | 정함(2026-12-04) | fixture의 조합 이벤트 카운터에서 `insertText`만으로는 `input`만 나고 조합 이벤트가 없었다(n=1). 그래서 조합하는 글자는 늘 `Input.imeSetComposition` 다음 `insertText`로 넣는다(§5.5). e2e `forms::hangul_reaches_a_field_that_checks_composition`. 실제 사이트: 모델 QA의 측정 실행(2026-12-04)에서 Yes24 검색창에 한국어 책 이름을 넣은 `fill`과 검색 click이 3번 모두 검색했다. 다른 사이트의 입력란은 따로 보지 않았다 |
| 신호가 없다가 기본 대기 이후에 시작하는 navigation | 한계 | 첫 관찰에는 이동 전 페이지가 보일 수 있다. 목적지를 알고 있으면 `until`이나 `wait`로 확인할 수 있다. 이동 예고가 있는 800ms 타이머와 명시적 조건의 검증은 §5.6에 있다. |
| 같은 uid의 프로세스가 pipe fd와 daemon 사용자의 파일에 닿을 수 있다. Chromium도 daemon과 같은 uid로 돈다. 정책이 없으면 라이브 뷰로 입력을 쥔 사람이 주소창에서 `file://`로 control token 파일, journal, trace, 프로필을 읽을 수 있다(코드로 읽음) | 위험, 일부 막음 | 그 uid로는 daemon과 그 자식, control 호출만 돈다. 에이전트 대신 도는 것은 65534다(§8.4). Chromium 정책이 `file://`, DevTools, 확장 설치를 막는다(§9.2, 컨테이너에서 확인). Chromium을 다른 uid로 돌리는 것은 열린 항목이다(§15 9행) |
| `DOMSnapshot.captureSnapshot` 등 스냅샷 호출의 큰 페이지 비용 | fixture로 잼(2026-12-04) | 요소 약 12,000개 fixture에서 `getFullAXTree` 390 ms, `captureSnapshot` 91.5 ms(n=7), 처음 스냅샷 378 ms(§5.3). 비용의 대부분은 Chromium의 접근성 트리이고 driver에 더 싼 길이 없다. ko.wikipedia는 재지 않았다 |
| `frameStartedNavigating`의 loaderId가 뒤 `frameNavigated`와 같은지 | 미확인 | 재지 않았다(§5.6) |
| 닫힌 shadow root가 접근성 트리에 드는지 | 확인(n=1, 2026-12-04) | 든다. shadow DOM fixture의 닫힌 root 입력란과 버튼이 트리에 있었고, isolated world에서 그 node를 풀 수 있다. 다만 관찰자는 닫힌 root 안의 변경과 shadow tree 안의 scroll을 보지 못한다. 앞의 것은 다음 확인 때 fingerprint가 잡고, scroll은 확인 때마다 box를 새로 읽는다(§5.3) |
| `aria-modal` 대화상자 밖의 내용이 접근성 트리에서 빠지는지 | 확인(n=1, 2026-12-04) | Chromium 156은 빼지 않는다(§4.2, 기록은 `crates/nb-driver/testdata/pages/`) |
| Debian trixie tigervnc 1.15.0의 `-rfbunixpath`, `-rfbport -1` | 확인(2026-12-04) | 선택지가 있고 그대로 동작했다(§6.2) |
| launcher script를 지나 fd 3, 4가 살아남는지 | 정함(2026-12-04) | 실제 binary를 직접 띄우므로 상관없다. script는 `exec`로 끝나 fd가 지나갔을 것이다(읽어서 앎, §9.2) |
| SwiftShader 플래그로 WebGL이 켜지는지 | 확인(2026-12-04) | WebGL 1과 2가 SwiftShader로 된다(§9.2) |
| 한국어 글꼴이 Noto CJK의 일본어 글리프가 아니라 한국어 글리프로 그려지는지, `ko_KR.UTF-8` locale 생성이 필요한지 | 미확인 | `fc-list :lang=ko`의 23개 family와 한국어 UI까지 보았다(§9.1). 글리프 모양과 locale 필요 여부는 이번 빌드에서 보지 않았다 |
| 분류가 놓치는 승인 대상 | 위험 | hard rule 두 가지(§7.2). guard의 자기 표 312행에서 precision 158/159, recall 158/162다(§7.2). 놓치는 것과 묶기의 한계는 §7.2와 §7.5에 있다. 다른 페이지에서는 재지 않았다. `fixture-checkout-approval`은 측정 실행에서 3/3이었다(§14.4). 실제 결제 페이지에서는 재지 않았다 |
| session 쿠키가 정상 종료 뒤 사라져 로그인이 풀릴 수 있다 | 위험. `RestoreOnStartup: 1`로 시험 쿠키는 깨끗한 정지와 35초 뒤 kill을 넘었다(n=3, §9.3) | 소유자가 라이브 뷰로 Naver에 로그인했다(2026-12-04 14:43–14:50, volume `budeul-browser-naver-profile`). 그 프로필로 Naver 쇼핑이 열렸다(§15 8행). 컨테이너를 재시작하거나 다시 만든 뒤 세션이 남는지, Kakao와 Instagram은 아직 보지 않았다 |
| 쿠키를 쓴 지 몇 초 안에 SIGKILL되면 쿠키를 잃는다. `podman kill -s KILL`을 3초 뒤에 하자 persistent와 session 쿠키를 모두 잃었다(n=1). 쿠키는 30초마다 디스크에 쓰인다. 클러스터에서는 사람이 로그인한 직후의 OOM kill이나 노드 유실이다 | 위험(2026-12-04에 봄) | 고칠 계획은 없다(2026-12-04). 보통의 pod 정지는 깨끗한 길이다(§9.3) |
| Safe Browsing이 이 이미지에서 아무것도 막지 않는다. daemon이 실제 binary를 띄워 Debian launcher의 Google API key가 쓰이지 않고, binary에는 key가 없다. 그러나 key를 넘겨도 같았다. 새 프로필로 같은 분에 시작한 두 컨테이너(key 없음, 컨테이너 안에서 `/etc/chromium.d/apikeys`를 읽어 key 있음)에서 7분 뒤에도 `/data/profile/Safe Browsing/`이 비었고(다른 component는 받았다), Google 시험 페이지 `testsafebrowsing.appspot.com/s/phishing.html`이 경고 없이 열렸다(n=1씩). binary에는 Safe Browsing 끝점이 있다 | 위험, 원인 미확인 | 링크를 따라가는 에이전트에게는 실제 빈틈이다. 이번 빌드에서 더 보지 않았다. 할 것: 더 오래 돌리고, 디버그 페이지를 켜고, `SafeBrowsingProtectionLevel` 정책을 시험한다. Debian의 key를 넘길지는 소유자가 정한다(API key는 저장소 파일에 두지 않는다) |
| 우리 driver가 사이트에 보이는 자동화 신호(`isAutomatedWithCDP`) | pipe로 몰면 `navigator.webdriver`가 true다(n=1, §15 2번). 모든 session에 `Runtime.enable`을 켠다(§5.1). 2026-12-04 실제 페이지: Naver 쇼핑과 Gmarket이 새 프로필의 이 브라우저를 막았다. 원인은 모른다(§15 8행). Gmarket은 agent-browser의 Chrome을 한 번 막지 않았다(단서) | 이번 빌드에서 봇 자가 진단 페이지로 재지 않았다. 바꾸는 작업은 하지 않는다(§15 2번, 8번) |
| 개발용 `POST /v1/dev/cdp`가 배포에서 켜지면 control scope가 브라우저 전체를 쥔다 | 위험 | 기본 꺼짐이고, manifest에 두지 않는다(§8.2, §10) |
| 일회용 코드가 다음 `act`의 trace 스크린샷에 보일 수 있다 | 막음 | 사람이 쥐었던 뒤 그 탭이 새 문서를 읽기 전, 그리고 엄격 origin에서는 그림을 찍지 않는다(§11). Chromium에서 확인했다. 같은 문서에 머무는 페이지에서는 다음 navigation까지 그림이 없다 |
| 서버에서 client로 가는 RFB의 클립보드가 viewer에게도 간다 | 막음 | Xvnc가 `-SendCutText=0 -SendPrimary=0 -AllowOverride=`로 돈다. 돌려줄 때 relay가 빈 `ClientCutText`를 보내 CLIPBOARD와 PRIMARY를 비운다. 컨테이너에서 확인했다(§6.3). e2e `live::the_clipboard_goes_in_and_never_out`이 본다. 긴 실행 뒤 한 번 떨어졌고 새 컨테이너에서는 10/10이었다 |
| experimental CDP 메서드(`insertText`, `getContentQuads`, navigation 이벤트)가 Chromium 갱신에서 바뀔 수 있다 | 위험 | 모르는 field를 무시하는 decode. 이미지를 새 Debian chromium으로 다시 빌드할 때 끝에서 끝 시험 |
| Debian chromium이 upstream stable보다 늦다 | 위험 | 정해진 주기와 Debian 보안 공지마다 다시 빌드한다 |
| Chromium sandbox가 seccomp `RuntimeDefault`에서 깨진다. Localhost 프로필은 arm64의 것을 podman에서 한 번 돌렸을 뿐이다 | 위험, 일부 확인 | arm64 프로필로 capability 없이 sandbox가 켜졌다(§10, 2026-12-04, n=1). amd64 프로필과 kubelet과 containerd가 도는 노드는 3단계 통합 때 |
| 예시 manifest를 Kubernetes API schema로 검증하지 않았고 클러스터에서 돌리지 않았다 | 미확인 | §10. `scripts/k8s-check.sh`는 클러스터에서 조용히 틀릴 규칙만 본다. 3단계 통합 때 |
| K3s NetworkPolicy의 pod 시작 fail-open 구간 | 위험 | 3단계 통합 |
| local-path 저장소가 pod를 노드에 묶고, `terraform destroy`가 디스크를 지운다 | 위험 | §15 7번, 3단계 통합 |
| remember key 형식(ASCII, 128자)과 결과 크기 상한(바이트) | 위험 | 4단계 adapter. 결과는 문자로만 쟀고 바이트 크기는 재지 않았다 |
| 남은 목표치(공개 사이트의 스냅샷 지연, CLI overhead) | 목표, 재지 않음 | 이번 빌드에서 재지 않았다. 스냅샷 지연은 fixture로만 쟀다. 시작과 메모리는 첫 이미지로 쟀다(§9.3, §12) |
| 모델 응답 수와 성공률 | `kr`에서 잼(§14.4) | 측정 실행 81번과 다시 돌림 12번(2026-12-04), Haiku 5.5. 남은 것: Naver 쇼핑은 n=1뿐, agent-browser의 `global`, `fixture`, 쇼핑은 돌리지 않음, 마지막 GPT-6 실행은 크레딧이 있을 때만(probe 때 GPT-6 계정은 토큰 한도와 크레딧이 바닥났다) |
| 주소 판단의 한계: 이름을 풀지 않는다. 걸린 문서는 이미 요청됐다. 빠진 프레임은 계속 돈다. `remoteIPAddress`가 없으면 주소로만 판단한다. 붙을 때 이미 보이던 문서는 판단하지 않는다. 사설 주소의 proxy 뒤에서는 모든 페이지가 걸린다. 문서가 아닌 요청은 닿지 않는다 | 위험(받아들임) | 통제는 pod의 NetworkPolicy다(§8.6, §10). Chromium이 언제 `remoteIPAddress`를 빼는지는 보지 않았다. 문서 요청을 미리 막는 `Fetch.enable`은 나중의 선택지다 |
| 비밀 입력란 감시의 한계: 페이지 스크립트가 읽을 수 있는 표시(`type=password`, 코드와 카드의 `autocomplete`, `-webkit-text-security`)로만 안다. 페이지가 스스로 그리는 위젯은 비밀 입력란이 아니다. 브라우저가 넣을 입력만 막고, 다른 곳에 친 글을 페이지 스크립트가 비밀 입력란으로 옮기는 것은 막지 못한다 | 위험(받아들임) | §5.5. 실제 사이트: `nid.naver.com`의 로그인 페이지에서 비밀번호 입력란을 `secret`으로 읽었다(§4.2의 note, 2026-12-04, 읽기만). 쓰기 거절은 실제 사이트에서 시험하지 않았다 |
| 늦게 붙는 shadow root: 행동 뒤 2초가 지나 붙거나, 입력을 받지 않은 프레임에 붙은 root는 다음 행동 때 만난다. 한 번 살펴보는 데 10 ms를 넘으면 그것이 마지막 살펴보기다(요소 50,059개에서 4.6 ms, n=20) | 위험(받아들임) | §5.3 |
| ref 번호는 늘기만 하고 새 문서마다 새로 받는다. 측정 한 번 뒤 계수가 약 223,000이었다. 긴 세션은 줄마다 토큰이 조금 더 든다 | 받아들인 한계 | 문서나 탭마다 번호를 매기면 계약이 바뀐다. 하지 않았다(§5.4) |
| 남은 빈틈: 사람이 쥐기 직전에 이미 보낸 브라우저 명령 하나는 take 뒤에 페이지에 닿을 수 있다. 돌려준 뒤 WebSocket 메시지 하나만큼의 사람 입력이 닿을 수 있다 | 받아들인 한계 | §6.1. 돌려받은 뒤 첫 호출의 200 ms 기다림이 뒤의 것을 줄인다 |
| 누르기 직전 다시 보기 뒤에도 hit test의 답과 누름 사이 왕복 하나가 남는다 | 받아들인 한계 | §4.3. 23 ms마다 오가는 덮개에 60번 눌러 덮개에 간 것은 0번이었다(Chromium). 그 구간을 마음대로 만드는 페이지가 없어 더 재지 않았다 |
| preflight는 ref의 요소를, `act`는 누름이 닿는 요소를 판단한다 | 받아들인 한계 | §7.4. preflight가 `allowed`라 해도 `act`가 멈출 수 있다 |
| 스크립트가 마지막 캡처 뒤 같은 문서에 쓴 차단 문구는 다음 캡처까지 모른다 | 받아들인 한계 | §4.3. 그동안 입력은 거절되지 않는다 |
| 페이지가 본문을 읽지 않는 fetch는 기다림을 3초 상한까지 붙든다 | 한계 | §5.6 |
| `blob:` 페이지의 상대 `action` form은 승인 사실에 "sends to"가 없다 | 한계 | guard나 페이지 쪽. 고치지 않았다 |
| `[not shown]` 컨트롤의 click이 `obscured`여야 하는지 `not_visible`이어야 하는지 | 정하지 않음 | 지금 그대로 두었다 |
| 다른 프로세스 프레임에 누르기 전 두 번 그리기 기다림은 브라우저가 프레임 자리를 안다는 신호일 뿐 보장이 아니다. CDP에 그것을 말하는 호출이 없다 | 한계 | §4.3 규칙 3 |
| 프레임이 읽기를 시작한 뒤 첫 단계가 2초 걸리면서 "settled after 1 s"라 말한다. 답하지 않는 프레임과 함께 태어난 페이지의 `goto`는 10초를 기다린다 | 한계 | §4.3 |
| relay로 입력란을 누르고 hello를 친 33번 가운데 한 번, 돌려준 직후 입력란이 `h`였다. 뒤의 31번은 `hello`였다 | 설명 없음 | 시험은 읽기 전에 잠깐 기다린다 |
| 라이브 뷰에서 사람이 입력기로 조합한 한국어가 다른 브라우저와 입력기에서도 음절로 닿는지 | 일부 확인. 소유자가 Mac의 기본 브라우저에서 확인(2026-12-04) | §6.5. 사람이 아직 해 보지 않은 것: 이름으로 Safari와 Firefox, Windows와 Linux의 브라우저, 일본어와 중국어 입력기, 휴대폰 |
| 입력기 길의 한계 | 받아들인 한계 | §6.5. key map 밖의 새 글자 16자보다 긴 확정은 16자마다 150 ms 기다리고, 그동안의 click은 나머지를 앞지를 수 있다(click은 `KeySender`를 지나지 않는다). 원격 브라우저가 새 글자 19개를 치는 시간보다 오래 멈추면 앞 글자가 틀릴 수 있다(Xvnc가 key code를 다시 쓴다. 속도 조절은 한꺼번에 오는 묶음만 막는다). 자기 noVNC를 쓰는 다른 client도 같은 처리가 필요하다(§13.3) |
| 내장 viewer의 붙여넣기 | 상자 안 Chromium(Linux)의 진짜 Ctrl+V로 확인. Mac의 Cmd+V는 소유자의 말("잘 된다", 2026-12-04)뿐 | §6.5. 사람이 아직 해 보지 않은 것: 이름으로 Safari와 Firefox, 조합 중의 Cmd+V, 그림만 든 클립보드, Windows와 Linux의 브라우저. 웹 client는 같은 길을 따른다(§13.3) |
| Windows와 Linux viewer의 Ctrl+V는 사람의 클립보드를 붙인다 | 정한 동작 | 원격 안에서 복사한 것은 원격의 오른쪽 클릭 메뉴로 붙인다. Mac에서는 Control+V가 원격의 클립보드를 붙인다(§6.5) |
| 새 탭의 이른 script가 바깥 창 크기를 0x0으로 본다. 새 탭 30개 가운데 14개가 script 시점에 `screenX screenY outerWidth outerHeight`를 `0 0 0 0`으로 읽었다(안쪽 크기는 이미 1280x713). 값은 `load` 때 맞고 그 뒤 `resize`는 오지 않는다. script 시점에 창의 자리와 크기를 읽는 페이지는 틀린 값을 얻고, 사이트가 이것을 자동화된 브라우저의 표시로 읽을 수 있다 | 위험(fixture에서 봄, 2026-12-04) | 실제 사이트에서는 보지 않았다. 도구는 바꾸지 않았고, e2e helper와 fixture가 창의 자리를 다시 읽는다(§14.3). 탭을 여는 방법을 바꿀지는 자동화 신호의 결정(§15 2번)과 함께 소유자가 정한다 |
| 쥔 사람의 링크가 만료된 뒤 연 채 둔 연결을 서버가 10초 뒤 닫고 제어가 `left`로 돌아갔다 | 원인 미확인 | 규칙은 돌려주거나 idle까지 남는 것이다(§6.4). 그 10초의 원인은 기록에 없다 |
| pointer lock(Chromium 156에 정책이 없다), Web Store의 확장 설치 | 미확인 | §9.2 |
| 라이브 뷰는 pod 네트워크 안에서 평문이다 | 받아들인 한계 | §14.2의 TLS 없음. [아키텍처](architecture.md)의 TLS 절과 `deploy/k8s/agent/service.yaml`이 적는다 |
| 전체 화면 갱신 요청의 throttle, 실제 브라우저의 cache 절약 | 하지 않음, 재지 않음 | 부하 시험은 하지 않는다 |
| 실제 MCP client(Claude Code 등)가 도움 한도 전에 도구 호출을 포기하는지 | 일부 봄 | §8.8, §13.1 8행. MCP 진행 알림은 보내지 않는다. QA의 로그인 과제(과제의 도움 한도 30초)에서 Claude Code는 30초를 다 기다리고 `[help] nobody took over within 30 s`를 받았다(2026-12-04). 기본 600초는 보지 않았다 |
| 늦은 trace 그림, preflight 취소의 정지 쪽 절반 | unit test만 | 밖에서 만들 길이 없었다 |
| amd64 | 이미지 빌드와 CLI 실행 확인 | 2026-12-05 arm64 Mac의 Podman VM에서 amd64 이미지를 빌드하고 QEMU로 CLI를 실행했다. 에뮬레이션에서 Chromium은 `No usable sandbox!`를 보고했다. 릴리스 CI는 네이티브 amd64 러너에서 Chromium 준비 상태와 첫 탭을 검사한다(§14.2) |
| 실제 페이지에서 본 문제를 고친 것의 범위 | 일부만 봄 | 읽는 쪽 고침(§4.2, §4.3)은 기록한 페이지와 fixture로 시험했다. 실제 사이트에서는 Naver Map과 Kakao Map에서 일부를 다시 읽어 보았고(2026-12-04, 보내기와 검색은 하지 않음), 모델 QA의 측정 실행에서 다시 나오지 않은 것을 고쳐진 것으로 보았다. 실제 사이트에서 본 봇 확인은 Gmarket의 Cloudflare 페이지 하나다 |
| 관찰 없는 `act`가 새 문서에서 봇 확인을 알려고 캡처를 한 번 치른다 | 받아들인 비용 | §4.3. fixture에서 10~30 ms, 긴 fixture 페이지 약 0.4초. 뒤따르는 스냅샷이 그 캡처를 다시 쓰므로 합은 같고, 아무것도 읽지 않는 호출이 뒤따르면 헛일이다. 프레임이 계속 읽히는 확인 페이지에서는 그 캡처가 관찰처럼 다시 찍어 오래 걸릴 수 있다(재지 않음). journal을 쓰지 못한 경로(`without_page`)의 봇 확인 줄은 코드로만 읽었다 |
| 비밀 입력란 note가 로그인 과제가 아닌 페이지에도 붙는다 | 받아들임 | §4.2. DCInside 첫 페이지(로그인 상자가 `main` 안)에서 붙었다. landmark가 아닌 `div` 머리의 로그인 상자도 보이는 동안 붙는다. 잘린 개요는 입력란 줄이 아직 보이지 않은 부분에 있어도 note를 실을 수 있다. 실제 사이트에서 얼마나 자주 붙는지는 재지 않았다. 상관없는 fixture 과제의 헛부름은 3번 중 0번이었다 |
| Gmarket의 확인이 이 브라우저에만 나오는지 | 단서(budeul-browser 3번 모두 막힘, agent-browser 1번 막히지 않음) | §14.4, §15 8행. 시험하려고 브라우저를 바꾸지 않았다 |
| 쇼핑 페이지의 구조 | 낮음, 그대로 | smartstore 상품 페이지 하나에서 색상 radio 다섯이 모두 이름 "색상"이었다. 색 이름이 페이지 DOM의 어딘가에 있는지는 보지 않았다. 다른 상품 페이지의 radio는 색을 두 번 실었다. `extract text`가 광고 표시 낱말을 가격 줄 가운데에 둔다 |
| 준비한 프로필이 사람의 탭과 daemon의 번호를 데려온다 | 낮음, 그대로 | 프로필 volume은 Chromium의 것만이 아니라 daemon의 상태도 담는다. 복사본의 첫 호출이 `tab t66 of 2`(사람의 라이브 뷰 세션에서 복원된 탭)와 이어진 snapshot, ref 번호를 말했다. 모델은 자기가 열지 않은 탭을 본다. 이번 실행에서 그 탭을 쓴 모델은 없었다 |
| 이름 없는 아이콘 버튼, 내부 이름 같은 힌트, 깨진 글자의 링크 | 낮음, 일부 그대로 | 목록 항목의 아이콘 버튼은 페이지에 이름 댈 것이 없어 `- button [ref=eN]`로 남는다. 파일 이름과 만든 id는 힌트에서 뺐지만(§4.2), CSS module 클래스 이름(Naver 쇼핑 머리의 `hint="_gnb_inner_Pfa-X"`)은 남는다(2026-12-04). Yes24 광고 그림의 `alt`에 든 U+FFFD는 페이지 자신의 것이다 |
| journal: 실제 전원 유실(컨테이너 `kill -9`만 시험했다), 실제 volume의 256 MiB 상한과 24시간 보관(unit test만), 며칠 도는 daemon의 보관, 가득 찬 volume | 미확인 | §4.8. 운영 전 |
| 정지의 최악: 브라우저가 7초를 다 쓰고 client도 멈춘 경우 | 미확인 | §9.3. 계산으로는 약 9초다 |
| 프로필 하나인 pod와 B7(인스턴스, 사람마다 프로필)의 차이 | 빈 곳 | §13.1 13행. 소유자가 아닌 사람의 프로필이 필요할 때 다시 정한다 |

## 17. 출처

이 저장소 밖의 바탕 문서:

- probe: agent-navigator 저장소 `docs/agent-browser/probe-2026-12-03.md`. A절(이미지), B절(driver 지연, batch), C절(스냅샷 크기와 질), D절(도구 루프), E절(격리), F절(로그인 페이지, 자동화 신호, 프로필 영속), ego lite 절.
- 검토: agent-navigator 저장소 `docs/agent-browser/review.md`. §1(ego 구조), §2(벤치마크), §6(StoneTread 제약), §8(결정 B1~B10).

이 문서의 [결정]이 나온 경위, 잰 값의 원래 기록과 방법, 설계 spec과 조사 메모는 머리에 링크한 과정 문서에 있다. 그 기록과 코드가 어긋나는 곳에서 이 문서는 코드를 따랐다.

본문의 줄임말과 이 문서가 기대는 경로:

| 줄임 | 출처 | 이 문서가 쓴 곳 |
|---|---|---|
| [CR] | Chromium `158.0.8127.107`, `https://github.com/chromium/chromium/blob/158.0.8127.107/<path>` | pipe: `content/public/browser/devtools_agent_host.h:71-74`, `content/browser/devtools/devtools_pipe_handler.cc:44-45, 290-351`, `chrome/browser/devtools/remote_debugging_server.cc:160-183, 325-328, 353-417`. 프로토콜: `third_party/blink/public/devtools_protocol/domains/{Accessibility,DOM,DOMSnapshot,Page,Input}.pdl`. 입력: `content/browser/devtools/protocol/input_handler.cc:749-880, 1291-1369`. navigation: `third_party/blink/renderer/core/inspector/inspector_page_agent.cc:1191-1260`. 접근성: `third_party/blink/renderer/modules/accessibility/inspector_accessibility_agent.cc:221-254`. screencast: `content/browser/devtools/protocol/page_handler.cc:604-607, 1628-1629`. WebGL: `ui/gl/gl_features.cc:286-303`, `docs/gpu/swiftshader.md:32-38`, `chrome/browser/headless/headless_mode_init.cc:96-114`. locale: `ui/base/l10n/l10n_util.cc:149-243`. 프로필 lock: `chrome/browser/process_singleton_posix.cc:826-848`. 종료: `chrome/browser/chrome_browser_main_posix.cc:94-118`, `net/extras/sqlite/sqlite_persistent_cookie_store.cc:1237-1239`. 창 관리: `ui/ozone/platform/x11/x11_window.cc:771-797`. 공유 메모리: `base/memory/platform_shared_memory_region_posix.cc:82-110` |
| [AB] | agent-browser `v0.45.0`(`f0a9835`), `https://github.com/vercel-labs/agent-browser/blob/v0.45.0/cli/src/native/<file>` | `cdp/client.rs`, `cdp/types.rs`, `snapshot.rs:464-470`, `element.rs:551-720`, `click_point.rs:81-306`, `interaction.rs:947-1137`, `forms.rs:749-1117`, `actions.rs:9831-9846` |
| [PW] | Playwright main `031ea3e`, `https://github.com/microsoft/playwright/blob/031ea3ec9c405e52849267055b08b612bc456483/packages/playwright-core/src/server/<path>` | `chromium/crBrowser.ts:75-98`, `chromium/crPage.ts:386-388, 782-787`, `frames.ts:192-232, 1877-1922`, `dom.ts:256-307, 596-653`, `input.ts:111-122`, `packages/injected/src/injectedScript.ts:319-332` |
| [CO] | chromiumoxide `afcc3a4` | WebSocket 전용 전송, issue #167, #243, #266, PR #342 |
| [FD] | ferridriver `0730861` | `crates/ferridriver/src/backend/cdp/pipe.rs`(530줄) |
| [TIGER] | TigerVNC `v1.16.2`(`5a35119f`) | `unix/xserver/hw/vnc/Xvnc.man:75-84, 273-286` |
| [X11VNC] | LibVNC/x11vnc `e2b726a8`(0.9.17) | `README.md:3-4` |
| [NOVNC] | noVNC `v1.7.0`(`6f686ebc`) | `LICENSE.txt`, `docs/API.md:80-83` |
| [NEKO] | m1k1o/neko `0bd47f72` | `webpage/docs/configuration/webrtc.md:227-262` |
| [ANT] | anthropics/claude-quickstarts `4a4224bd` | `computer-use-demo/` |
| [DEB] | Debian chromium `156.0.8078.79-1~deb13u1`, `https://sources.debian.org/data/main/c/chromium/156.0.8078.79-1~deb13u1/debian/<file>` | `control`, `chromium-l10n.install`, `rules:172-190`, `README.debian:52-57`, `etc/dev-shm`. 보안 공지: `https://lists.debian.org/debian-security-announce/2026/` |
| [CTR] | containerd `v2.3.7` | `contrib/seccomp/seccomp_default.go:692-734, 821-862` |
| [K8S] | Kubernetes 문서 | `kubernetes/website` `content/en/docs/tutorials/security/seccomp.md:169-173`, `concepts/workloads/controllers/statefulset.md` |
| [K3S] | k3s `v1.37.2+k3s1` | `pkg/agent/netpol/netpol.go:119-143`, k3s-io/docs `docs/networking/networking-services.md:131-140` |
| [AS] | kubernetes-sigs/agent-sandbox `v1.0.12`(`4863a629`) | `api/v1beta1/sandbox_types.go`, `roadmap.md` |
| [ST] | StoneTread `610235f`(2026-12-03), 로컬 `stonetread/` | `crates/stonetread-core/src/{toolset.rs, tool.rs, gate.rs, grant.rs:16-19, question.rs, limits.rs, policy.rs}`, `crates/stonetread/src/builder.rs:157-170`, `crates/stonetread-engine/src/{tools.rs, questions.rs:419-430, sentences.rs:119, engine.rs:130, writer.rs:536-548}`, `crates/stonetread-mcp/src/{render.rs, toolset.rs:34}`, `crates/stonetread-store/migrations/0001_init.sql:451-463`, `docs/design/{runtime.md, output.md}` |
| [AN] | agent-navigator `06258db`, 로컬 `agent-navigator/` | `README.md:46-47`, `crates/budeul-server/src/runs.rs`, `crates/budeul-server/fixtures/instances.json` |
| [WEB] | agent-navigator-web `d69ee3e`, 로컬 `agent-navigator-web/` | `src/components/thread/approval.tsx:152-198`, `src/components/thread/agent-turn.tsx:103-110`, `Caddyfile:5-22` |
| [OPS] | budeul-devops, 로컬 `budeul-devops/` | `infra/ncloud/runtime/main.tf:117-135`, `bootstrap/argocd.yaml:12-18`, `docs/production.md:43`. amd64 전용 발행: `agent-navigator/.github/workflows/publish-image.yml` |

그 밖의 웹 출처:

- Chrome 136 디버깅 변경: https://developer.chrome.com/blog/remote-debugging-port
- Chrome for Testing: https://developer.chrome.com/blog/chrome-for-testing
- Google Chrome 약관: https://www.google.com/intl/en/chrome/terms , https://policies.google.com/terms
- Anthropic computer use 문서(화면 크기): https://platform.claude.com/docs/en/agents-and-tools/tool-use/computer-use-tool
- Chromium 출시 기록: chromiumdash `fetch_releases?channel=Stable&platform=Linux`
