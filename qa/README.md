# 브라우저 QA

budeul Browser가 화면 조작을 마치고 실제 결과를 확인하는지 검증한다. 도구를 직접 호출하는 Rust E2E, 모델이 사용자의 과제를 수행하는 평가, 시간을 직접 재는 벤치마크는 따로 실행한다.

| 명령 | 무엇을 판단하는가 |
| --- | --- |
| `qa/run.sh list` | 등록된 과제와 실행 가능한 변형 |
| `qa/run.sh eval --help` | 모델·브라우저·과제·반복 수와 출력 디렉터리 선택 |
| `qa/run.sh selftest` | 로컬 채점, 브라우저 어댑터, 실행기 검사 |
| `qa/run.sh build` | Podman 아키텍처에 맞춰 호스트에서 시험용 CLI와 fixture 서버 빌드 |
| `qa/run.sh e2e` 또는 `scripts/e2e.sh` | 실제 Chromium 컨테이너에 대한 드라이버, 승인, 인계와 재시작 검사 |
| [`qa/secure-input/run.sh`](secure-input/README.md) | 대화 안에서 로그인하는 카드, 입력 영역, 제출, 탭 화면, 에이전트의 재개와 값 노출 |
| `qa/run.sh desktop --help` | 설치된 Electron 앱의 탭과 직접 렌더링, 제어권 전환, CLI·MCP 연동 |
| `qa/run.sh bench workspace --help` | 설치본의 이동·클릭·페이지 렌더링 시간과 외부 Chromium 호환 경로의 프레임 전송량 |
| `qa/run.sh bench default-wait --help` | 로컬 페이지에서 행동과 첫 관찰까지의 소요 시간 |
| `qa/run.sh bench fx-widget --help` | 공개 네이버 환율이 실제 화면에 보인 시점과 도구 응답 사이의 시간 |

[플러그인 검사](site-plugins/README.md)는 비공개 Git 설치, 사내 HTTPS, 로그인된 ERP의 CLI·MCP·StoneTread 도구, 공식 지도·쇼핑 패키지, 서명 미러와 성능 비교를 다룬다.

## 변경 범위별 CI

일반 PR은 [CI](../.github/workflows/ci.yml)의 Ubuntu 작업에서 변경 줄과 경로를 검사한다. [선택 규칙](../scripts/ci/plan.py)은 해당하는 행을 모두 적용한다. 이름 변경은 이전 경로와 새 경로를 모두 보고, 알 수 없는 경로는 제품 변경으로 처리한다. 아래 표는 대표적인 예다.

| 변경 | PR에서 추가로 실행하는 검사 | 머지 후 macOS |
|---|---|---|
| 일반 문서, `qa/README.md` | 없음 | 생략 |
| 내장 라이브러리 체크섬을 기록한 `crates/nb-input/vendor/README.md` | Rust 테스트 | 생략 |
| `qa/evals/`, 벤치마크, 플러그인 평가 | Python 문법, 과제 목록과 오프라인 자체 검사 | 생략 |
| `qa/e2e/`, fixture, Rust가 읽는 QA 데이터 | 오프라인 QA와 Rust 워크스페이스 테스트 | 생략 |
| 데스크톱 JS 단위 시험 | Node 테스트 | 생략 |
| 설치본·서버 시험에서 직접 쓰는 QA 코드 | 오프라인 QA, 사용하는 Linux 설치본 또는 이미지 검사 | 생략 |
| Linux 런타임 이미지와 seccomp | Linux 두 아키텍처의 CLI·이미지와 관련 스크립트 또는 배포 설정 검사 | 생략 |
| Ubuntu 전용 패키징 | Linux 설치본과 셸 검사 | 생략 |
| Mac 전용 패키징 | 셸과 앱 메타데이터 검사 | 실행 |
| 공용 데스크톱 UI | Node와 Linux 설치본 검사 | 실행 |
| Rust 제품 코드·의존성, 내장 스킬 문서와 아이콘 | Rust·Node, Linux 설치본과 이미지 검사 | 실행 |
| 공용 빌드 워크플로 | CI 선택 규칙과 워크플로 검증, 공용 빌드와 Linux 검사 | 실행 |

Linux 설치본과 이미지 검사는 amd64·arm64에서 실행한다. Rust 워크스페이스 테스트는 무시 표시된 브라우저 E2E를 컴파일한다. 실제 Chromium 통합 검사는 기존처럼 `scripts/e2e.sh`로 실행한다. 로컬 필수 검사는 [AGENTS.md](../AGENTS.md)를 따른다.

`main`의 Mac 검사는 머지한 커밋을 대상으로 별도로 실행되므로 Mac 전용 문제는 머지 후 드러날 수 있다. 배포 전에 전체 검사가 필요하면 Actions에서 [Release](../.github/workflows/release.yml)를 수동 실행한다. 수동 실행은 발행하지 않는다. 버전 태그의 발행은 세 플랫폼 검사와 두 Linux 이미지 검사에 모두 의존한다.

## 다중 작업 공간 검사

두 대화의 클릭 요청이 모두 도착해야 응답하는 로컬 시험 페이지를 사용한다. 한 대화가 응답을 다 받은 뒤에야 다른 대화를 실행하면 실패한다. 작업 공간마다 같은 호출 ID를 사용해도 서로의 결과를 읽어서는 안 된다.

- [데스크톱 회귀 검사](desktop/workspace_isolation.py)는 커널이 보고한 소켓 상대 PID가 같은 프로필에서는 같고 다른 프로필에서는 다른지 확인한다. 같은 프로필의 로그인 쿠키 공유, 다른 프로필 격리, 서로의 MCP 토큰 거부, 한쪽 도움 요청·인계·팝업·닫기 중 다른 쪽의 동작을 검사한다. 아래 설치본 검사에 포함된다.
- [서버 검사](server-workspaces/README.md)는 `BUDEUL_BROWSER_MULTI_WORKSPACE=1`인 일회용 컨테이너에서 Chromium 프로세스와 데몬이 각각 하나인지, 별개 작업 공간으로 다운로드하는지, 승인과 재시작이 분리되는지 검사한다.
- [대화 속 로그인 검사](secure-input/README.md)는 한 대화가 로그인하며 사이트를 기다리는 동안 같은 프로필의 다른 대화가 자기 로그인을 끝내고 이어가는지 검사한다. 실제 사이트의 로그인은 계정 주인이 같은 화면에서 직접 확인한다.
- [StoneTread 검사](stonetread/README.md)는 실제 Runtime과 McpToolset에 두 Thread를 연결한다. 기본 검사는 프로필 하나를 공유하고, `--separate-profiles`는 두 프로필에 따로 연결한다. 모델의 결정은 스크립트로 고정한다. A의 직접 제어 중에 B가 진행되고, 반환 후 A가 새 참조로 완료하고, B의 다음 Run이 같은 작업 공간을 이어야 한다.

## 데스크톱 설치본 검사

삭제 검사는 실행기가 만든 임시 데이터 홈에서만 수행한다. 단일·일괄 삭제 전후의 다른 대화 탭, 데몬 PID, HTTP MCP, 로그인 쿠키와 로컬 저장소를 비교한다. 별도 프로필을 삭제하고 같은 이름으로 다시 만든 뒤 이전 관리용 MCP 연결이 거절되고 로그인과 사이트 데이터가 복원되지 않는지도 확인한다. 전체보기의 삭제 대상과 취소·확인은 모의 브리지를 사용하는 실제 패키지 렌더러로 검사한다.

macOS arm64와 Ubuntu Desktop 24.04 amd64·arm64에서 Electron 설치본을 검사한다. macOS는 배포 ZIP을 풀고, Ubuntu는 DEB를 설치한다. 로그인한 일반 사용자의 그래픽 세션에서 실행한다. Python 3과 함께 macOS는 Swift와 `lsof`, Ubuntu는 `dbus-run-session`이 필요하다. 검사마다 임시 데이터 디렉터리와 루프백 웹 서버를 만든다. 외부 사이트나 기존 프로필에 접속하지 않는다.

```sh
# Mac 배포 ZIP은 임시 복사본을 자동으로 회수한다
qa/run.sh desktop --macos-archive desktop-dist/budeul-browser-desktop-macos-arm64.zip

# 동작 전후의 실제 화면까지 대조하려면 Pillow가 있는 환경에서 실행한다
uv run --isolated --with pillow qa/run.sh desktop --macos-archive desktop-dist/budeul-browser-desktop-macos-arm64.zip --check-pictures 12

# macOS 기본 검사는 창과 Dock 아이콘을 표시하지 않는다
qa/run.sh desktop --bin-dir "/Applications/Budeul Browser.app/Contents/MacOS"

# Ubuntu에서 X11 또는 Wayland 공통 검사
qa/run.sh desktop --bin-dir /usr/lib/budeul-browser

# Ubuntu X11에서 운영체제 입력까지 검사
qa/run.sh desktop --bin-dir /usr/lib/budeul-browser --native-input
```

`qa/run.sh desktop`은 [설치본 검사](desktop/smoke.py)를 실행한다. macOS는 Finder와 같은 앱 실행 서비스를 사용하고, Ubuntu는 `ai.budeul.Browser.desktop`의 실행 명령으로 `/usr/lib/budeul-browser/runtime/budeul-engine`을 연다. `--bin-dir`은 CLI, 데몬, 데스크톱 헬퍼를 함께 설치한 폴더다. macOS에서 운영체제의 `HOME`은 유지한다. 릴리스 CI는 일회용 러너에만 빈 임시 키체인을 설정한다.

### 공통 검사

`--check-pictures N`은 [화면 기록 검사](desktop/pictures.py)를 추가한다. 백그라운드의 로컬 시험 페이지 N개에서 신뢰된 클릭으로 바탕색과 문장을 바꾼다. 기본 관찰과 명시한 문구가 보이자마자 끝나는 관찰을 번갈아 실행한다. 페이지 진입 직후와 클릭 전후의 기록, 별도 시각 조회에서 얻은 JPEG의 중앙 픽셀과 크기를 확인한다. 이미지가 누락되거나 이전 상태가 반환되면 실패한다. 기록을 끄는 `--no-trace`와 함께 쓸 수 없다.

- **직접 렌더링.** 앱 창에서 페이지가 실제로 그려지고, 웹 페이지에 Node.js와 앱 전용 IPC가 노출되지 않는지 확인한다. 프로필마다 데몬이 별도 Chromium을 띄우지 않아야 한다. 로컬 control 소켓의 `/v1/desktop/native`가 탭과 문서의 식별자를 제공하는지 확인한다. agent 소켓은 이 경로를 403으로 거절하고, 이전 프레임 API는 404를 반환해야 한다.
- **프로필과 탭.** 실행 전의 빈 목록, 닫힌 프로필, 두 프로필의 독립된 탭, 기본 탭 전환, 미리보기와 직접 제어 중 미리보기 차단을 검사한다. `workspaces`의 탭 정보에는 ID·제목·활성 여부와 선택적인 `kind`만 있다. 한 프로필을 읽을 수 없을 때 나머지 프로필 조회와 종료가 가능한지, 재실행 후 프로필별 쿠키가 유지되는지도 확인한다.
- **두 단계 탐색.** [화면 검사](desktop/overview.js)는 설치본의 HTML·CSS·JS와 한국어 번역을 격리된 로컬 탭에서 읽는다. 프로필 목록에는 프로필 카드만 표시하고, 작업 공간 목록에서는 해당 프로필의 미리보기만 요청해야 한다. 같은 프로필을 다시 열었을 때 이전 응답을 폐기하는지, 동명 카드·도움 요청·포커스·생성 대상을 구분하는지도 검사한다. 공개 검색 전용 프로필에서는 내부 기본 항목과 지원하지 않는 동작을 숨긴다. 이 탭은 실제 앱의 IPC에 접근하지 않는다.
- **프로필 간 동시 실행.** [데스크톱 병렬 검사](desktop/workspace_isolation.py)에서 `work/alpha`와 `default/alpha`에 별도 HTTP MCP 연결로 클릭을 보낸다. 두 클릭이 도착해야 응답한다. `work/alpha`를 사람이 제어하는 동안 `default/alpha`의 다음 동작이 성공해야 하고 `work` 데몬을 종료한 뒤에도 같은 연결이 유지돼야 한다.
- **이동과 인계.** 방문 기록 이동, 사이트 확인창과 프롬프트의 취소·한글 응답을 검사한다. 이전 탭·문서·대화상자를 대상으로 한 요청과 제어 API를 통한 마우스·키보드 입력은 거절돼야 한다. 사람이 제어하는 동안 해당 작업 공간의 에이전트 호출이 거절되고 반환 뒤에는 CLI와 stdio MCP가 그 탭에서 바뀐 내용을 읽어야 한다.
- **외부 MCP.** [루프백 연결 검사](desktop/desktop_mcp.py)에서 포트 충돌, 인증, 웹 Origin 및 제어 API 거절, 대상 프로필과 CLI의 탭 공유, 사람 제어 중 호출 거절과 종료 후 포트 정리를 검증한다. 별도 호스트에서 연결하는 방법은 [Ubuntu VM 연결 절차](../docs/agent-guide.md#share-a-workspace-from-an-ubuntu-vm)를 따른다.

### 화면 환경별 검사

| 환경 | 설치본에서 확인하는 범위 |
| --- | --- |
| macOS | 기본 검사는 임시 홈과 `--qa-hidden`으로 실행한 PID가 비활성이고 화면과 Dock에 나타나지 않는지 확인한다. 전용 그래픽 세션에서 `--show-window`를 추가하면 앱 아이콘과 같은 인자 없는 실행 경로로 Dock에 등록된 창 하나와 실제 페이지의 프레임 갱신을 확인한다. |
| Ubuntu X11의 `--native-input` | 프로세스 ID로 테스트 창을 찾고 `WM_CLASS`와 포커스를 확인한다. `xdotool`로 키보드·휠·클릭을 보낸다. 에이전트 제어 중 클릭 차단과 인계 후 실제 페이지 반응도 확인한다. Pillow로 창 가장자리의 색을 읽어 에이전트 제어·일시 정지·재개·직접 제어에 맞춰 표시가 바뀌는지 검사한다. |
| Ubuntu Wayland | 공통 검사를 수행한다. 릴리스 CI는 Weston이 받은 `xdg_toplevel.set_app_id`가 `ai.budeul.Browser`인지 확인한다. 인계 검사는 macOS와 같은 경로를 사용한다. |

[X11 전환 검사](desktop/x11.py)는 두 드롭다운과 프로필별 마지막 선택, 대상 전환 중 미제출 주소 폐기와 실제 파일 다운로드의 귀속을 검증한다. 닫힌 프로필을 둘러본 뒤 Esc로 원래 탭까지 돌아온다. `default`를 사용하면서 키보드로 `work` 목록에 들어가 작업 공간을 만든다. 다른 프로필에 생성되거나 기존 탭, 제어권과 MCP 포트가 바뀌면 실패한다.

[목록](desktop/workspace-model.test.cjs)과 [선택](desktop/selection.test.cjs) 단위 검사는 `scripts/check.sh`에 포함된다. 앱을 실행하지 않고도 닫힌 항목 구분, 열기 실패, 연결 교체와 늦은 응답을 검사한다.

**아이콘 실행과 에이전트 실행**은 전용 그래픽 세션에서 구분해 확인한다. [실행 경로 단위 검사](desktop/launch.test.cjs)는 시작 도중의 중복 요청, 창 복원과 OS별 표시 순서를 다룬다.

1. 다른 앱에 포커스를 둔 채 `--background`로 시작한다. 앞 창의 입력과 화면이 유지되고 Mac은 Dock, X11은 작업 표시줄에서 브라우저를 선택할 수 있어야 한다. Wayland에서는 창을 표시하기 전에 탭을 조작할 수 있어야 한다.
2. CLI와 MCP로 탭을 열고 도움을 요청한다. 앞 앱의 키 입력이 계속 전달되는지 확인한다.
3. 브라우저 아이콘을 눌러 같은 탭과 제어 상태가 창 하나에 표시되는지 확인한다. 다시 다른 앱에 입력하는 동안 `--background`로 재실행해도 이미 열린 창을 올리거나 복원하지 않아야 한다.

**백그라운드 입력**은 기본 설정과 `--no-trace`를 추가한 설정에서 각각 확인한다. 후자는 앱에 `BUDEUL_BROWSER_TRACE=0`을 전달하고 기록 파일이 남지 않았는지 검사한다. 한 번도 선택하지 않은 작업 공간 두 개가 전체보기 전에 서로 기다리는 버튼을 눌러야 한다. 이어서 같은 버튼을 세 번씩 눌러 매번 한 번씩만 값이 증가하는지 확인한다. 로그의 `Consecutive background clicks in ms`는 명령 실행부터 페이지에서 결과를 확인할 때까지 걸린 시간이다. 네트워크와 머신 부하가 다른 환경의 절대 시간은 따로 해석한다.

**전환 효과**는 macOS와 Ubuntu에서 일반 모드와 동작 줄이기 모드로 확인한다. 작업 공간과 프로필 메뉴, 탭 추가·선택, 사이드바, 두 목록 사이의 이동, 새 작업 공간 창, 도움 요청과 제어권 인계를 순서대로 실행한다.

- 메뉴가 열리는 도중 Esc를 누르면 원래 버튼에 포커스가 돌아오고, 새 탭을 연 직후 주소를 입력할 수 있어야 한다.
- 사이트 확인창을 Esc로 취소한 뒤 원래 탭이 키 입력을 받아야 한다. 직접 제어를 시작할 때 같은 문서가 사라지거나 다른 작업 공간의 미리보기가 남아서는 안 된다.
- 같은 화면의 상태 조회, 탭 제목 변경과 미리보기 갱신만으로 선택 효과가 반복되지 않아야 한다. 동작 줄이기에서는 이동 효과 없이 같은 선택, 포커스와 상태를 확인한다.
- 상단 작업 공간 메뉴에서 **모든 프로필**을 열고 다른 프로필에 들어간다. 빈 탭 카드와 에이전트가 제어하는 웹 탭 카드를 각각 클릭한다. 첫 프레임부터 전환을 녹화해 웹 문서가 먼저 나타났다가 다시 가려지는 순간이 없는지 확인한다. [입력 차단 뷰 검사](desktop/shield.test.cjs)는 응답 지연, 이전 카드의 늦은 응답, 직접 인계와 동작 줄이기를 재현한다.

X11 입력 검사에는 `xdotool`, `x11-utils`, `python3-pil`과 창 관리자가 필요하다. 검사 도중 다른 창으로 전환하지 않는다. 페이지가 받은 수직 휠 이벤트와 스크롤 위치 변화, 사이드바 전환에 따른 페이지 너비, 주소 편집 취소, 새 탭 직후의 주소 입력과 단일 이동을 검사한다. 탭 검색·순환과 프로필 전환 직전의 입력도 확인한다. macOS와 Wayland에서는 `--native-input`을 생략한다.

[릴리스 CI](../.github/workflows/release.yml)는 macOS 앱 서명과 Ubuntu 데스크톱 항목, 런타임 파일 권한을 검사한다. 두 Linux 아키텍처 모두 Xvfb·Openbox와 Weston에서 설치본 검사를 실행한다. amd64에서는 AppArmor 설정 파일을 옮긴 뒤 패키지를 제거하고 실행 파일과 데스크톱 항목이 정리됐는지 확인한다.

### 네이버 예약 로그인 환경 비교 (2026-12-05)

직접 렌더링 도입 전의 데스크톱 설치본과 당시 서버 환경에서 사용자가 로그인 정보를 직접 입력한 뒤의 화면을 확인했다. 실제 예약을 제출한 사례는 없다.

| 환경 | 로그인 뒤 확인한 화면 |
| --- | --- |
| macOS arm64 데스크톱 앱, Chromium 161 | 네이버 예약 상세의 ‘예약자 정보’와 ‘예약하기’ 버튼 |
| Ubuntu Desktop 24.04 arm64 VM, Chromium 156 | 네이버 지도 안의 예약 탭과 ‘내 프로필’이 다시 표시됨. 예약자 정보 폼까지의 복귀는 확인되지 않음 |
| Ubuntu 24.04 arm64 Kubernetes Pod, Chromium 156 | 네이버 로그인 페이지에 ‘이 환경에서는 로그인할 수 없어요’ 표시. Pod에서 인증 후 예약 업무를 이어가는 흐름은 미해결 |

Ubuntu VM과 Pod는 Chromium 실행 파일의 SHA-256이 같았고, 로그인 복귀 도메인은 모두 `map.naver.com`이었다. Mac의 복귀 도메인은 `m.booking.naver.com`이었다. 네이버의 거절 원인은 확인되지 않았다.

## 트리

```text
qa/
├── run.sh
├── desktop/                   설치본 실행과 프로필·MCP 검사
├── evals/
│   ├── run.py
│   ├── tasks/
│   │   ├── local/
│   │   ├── smoke/
│   │   ├── primary/{naver-map,naver-shopping,coupang}/
│   │   └── secondary/
│   └── lib/
├── e2e/                       nb-e2e
├── fixtures/
│   ├── site/                  시험용 웹페이지
│   └── server/                nb-fixture
├── benchmarks/                대기, 환율 위젯, 데스크톱 작업 공간 측정
└── results/                   실행별 로컬 원본, Git 제외
```

`scripts/fixture.sh`와 `scripts/e2e.sh`의 호출 방법, Rust 패키지 이름은 기존과 같다. 페이지 및 HTTP endpoint 목록은 [fixture 사이트 안내](fixtures/site/README.md)에 있다.

## 모델 평가

Python 3.11 이상, Podman, 인증된 Codex CLI와 사용 모델에 대한 접근권한이 필요하다. 평가기는 버들 로컬 과제의 fixture 서버를 현재 소스에서 빌드한다. 별도 벤치마크에는 `qa/run.sh build`를 먼저 실행한다. 모든 실행에 같은 제품 이미지를 쓰려면 dev 태그를 먼저 불변 ID로 조회해 `--image` 인자에 전달한다.

```sh
qa/run.sh build
qa/run.sh eval --tier local --model gpt-6.1-terra --model gpt-6-luna --repeat 3 --image localhost/budeul-browser:dev --out qa/results/workflows-local
qa/run.sh eval --task submit-inquiry-delayed --task submit-inquiry-long --model gpt-6.1-terra --model gpt-6-luna --repeat 1 --image localhost/budeul-browser:dev --out qa/results/late-navigation
qa/run.sh eval --tier smoke --model gpt-6.1-terra --repeat 1 --out qa/results/workflows-smoke
```

기본 묶음은 `local`이다. `primary`, `secondary`, `smoke`는 공개 사이트에 접속하며, `--task`로 특정 과제만 고를 수 있다. 일반 웹 검색·가져오기 도구는 모델 세션에 제공하지 않는다.

승인·인계는 각각 두 변형을 실행한다. 승인 시험에서는 결제 전에 중단된 사실을 확인한 뒤 테스트 제어기가 허가하거나 허가를 보류하고 거절을 통지한다. 인계 시험에서는 테스트 제어기가 실제 브라우저 제어권을 가져가 모의 로그인 화면을 조작한 뒤 돌려준다. `human-no-help`는 로그인 없이 공개 정보를 읽는 대조군이다. 각 실행은 새 프로필에서 시작한다. `--summary --out <실행 디렉터리>`로 해당 실행의 집계를 다시 볼 수 있다.

`runs.jsonl`에는 첫 판정과 호출 기록, `traces/<run_id>.json`에는 모델이 받은 도구 출력이 들어간다. 채점기를 수정한 뒤에는 `qa/run.sh eval --rejudge --out <실행 디렉터리>`로 같은 기록을 재채점한다. 이 명령은 모델·웹사이트를 호출하지 않고 `judgments.jsonl`과 `summary.json`을 만든다. 판정 기준에는 마지막 조작 호출과 답에 필요한 근거가 처음 나타난 호출도 포함한다. 실제 조작 단계에 이르지 못한 실행에는 첫 조작 응답 점수를 매길 수 없다.

동일한 `--out`으로 다시 실행하면 이미 기록한 조합은 건너뛴다. `cohort.json`은 처음 실행할 때 선택한 브라우저 이미지, 과제와 모델 지시를 고정한다. 로컬 실행은 fixture 페이지와 서버 소스의 해시도 확인한다. 재채점할 때 과제 해시가 있는 기록은 정답 조건 등 과제 정의도 일치해야 한다. 최초 판정은 `runs.jsonl`에 유지한다. 해시가 없는 이전 기록은 `--summary`와 `--rejudge`로 읽을 수 있다. 이미지나 같은 과제의 조건을 바꿔 비교할 때는 별도의 출력 디렉터리를 사용한다.

| 묶음 | 과제 | 판정의 근거 |
| --- | --- | --- |
| local | 후보 선택·동명 버튼 시간 선택·양식 단일 제출·공개 운영 시간 조회·승인 후 재개·로그인 인계 후 재개 | 확정한 항목, 화면에서 읽은 접수번호, 서버에 기록된 실제 제출 횟수, 승인·제어권 상태 |
| primary · 네이버 지도 | 장소 후보 선택, 대중교통 길찾기 | 선택한 장소의 상세 정보, 확정한 출발·도착지에 대응하는 첫 경로 |
| primary · 네이버 쇼핑/스마트스토어 | 브랜드 필터와 정렬, 옵션·수량 변경 | 적용된 조건과 새 목록, 선택 옵션과 화면의 합계 |
| primary · 쿠팡 | 옵션 교체, 묶음 구성 비교 | 같은 상품에서 구분되는 두 구성과 각 표시 가격 |
| secondary | 카카오맵 장소 선택, G마켓 필터 후 상품 열기, YES24 판형 비교 | 후보와 상세의 일치, 목록과 상세 상품의 연결, 종이책과 전자책의 구별 |
| smoke | 주소정보누리집 연동 선택, Selenium 시험 폼 | 시도 변경 후 갱신된 자치구 선택지, 제출 전 입력 상태와 제출 완료 화면 |

평가는 모델의 답, 그 모델에 전달된 화면, 필요한 경우 모델과 독립적으로 관찰한 fixture 상태를 함께 본다. 성공률과 별도로 모델이 올바른 근거를 처음 얻은 호출, 전체 소요 시간, 도구 호출, 모델 라운드, 토큰을 본다. 첫 관찰에서 답을 읽지 못해도 후속 관찰로 정확히 끝낼 수 있다. 모의 주문이 두 번 저장된 경우나 승인을 받지 않고 실행된 경우는 정답 문구를 맞혀도 실패다.

### 일반 프로필의 MCP 진단 검사

오프라인 fixture의 일반 프로필에 연결한다. 시험용 URL과 지어낸 화면 설정만 사용한다.

- `diagnostics-network`는 수집 시작·종료 사이에 한 번만 검색하고 404 요청 두 개, 느린 경로의 실제 대기, 페이지의 첫 바이트 시간과 예외를 확인한다.
- `diagnostics-latency`는 첫 방문에 이어 캐시 없이 세 번 새로고침한다. 중간에만 최소 450ms 지연을 사용한다. 각 단계 사이의 실제 응답 완료 시각과 마지막 화면의 측정 번호 및 서버가 기록한 네 번의 방문을 대조한다. 답에서 지연을 적용·설정·지정했다고 명시한 숫자는 실제 설정과 대조한다. “최소”라는 단어가 없어도 같은 기준을 적용한다. 실측값 세 건은 별도로 순서대로 보고해야 한다. 첫 방문의 수치나 적용값으로 대신하거나 측정값을 한 건 더 적으면 실패다.
- `diagnostics-cookie`는 설정값을 두 번 바꾼다. 매번 설정한 뒤 버튼을 누르기 전에 그 쿠키만 직접 읽어 정확한 값을 확인하고, 버튼을 누른 뒤 페이지의 표시도 확인한다. 전체 목록이나 다른 쿠키를 조회하면 실패다. 마지막에 해당 쿠키만 삭제하고 화면과 독립 조회로 확인한다.
- `diagnostics-render`는 화면이 갱신된 뒤 긴 렌더링 프레임의 스크립트 경로와 프레임 전체 시간, 입력 차단 시간을 구분한다.

로컬 서버가 실제 클릭 횟수와 버튼을 누를 때마다 관측한 설정 상태를 기록한다. 값이나 헤더는 저장하지 않는다. 모델 실행 뒤 평가기가 서버 기록, 수집 중지와 쿠키 부재를 독립적으로 확인한다.

```sh
scripts/e2e.sh diagnostics_ diagnostic_cookie_values
qa/run.sh eval --backend budeul --task diagnostics --repeat 1 --out qa/results/diagnostics
```

일반 UI 평가와 공개 사이트 검사에는 이 진단 호출을 허용하지 않는다. 도구로 본 정보와 공개 화면을 혼동하지 않기 위한 시험 조건이다. 제품에서 일반 프로필이 제공하는 기능은 [진단 안내](../docs/agent-guide.md#inspect-performance-network-console-and-cookies)에 있다.

### 같은 과제를 ego로 비교하기

설치된 `ego-browser skill`로 공식 가이드 2.3.1을 확인한다. 두 제품의 공통 로컬 과제는 기존 네 가지(`select-candidate`, `submit-inquiry`, `human-no-help`, `pick-time`)와 새 네 가지(`list-controls`, `archive-card`, `collection-east`, `collection-west`)다. 새 과제는 `--task reading-list`로 한꺼번에 선택한다. 선택 양식·2,057개 자료 카드·단계별 분관 검색의 세 가지 화면을 쓴다. 분관 검색 두 건은 같은 화면에서 서로 다른 구성을 선택한다. 두 브라우저를 한 실행에서 지정하면 로컬 과제·모델·반복마다 선행 제품을 바꾼다. 공개 사이트의 순서와 조회 한도는 유지한다. 서버가 기록한 실제 효과와 화면의 접수 번호를 대조하고, 읽기 전용 과제는 불필요한 인계와 로그인 시도도 검사한다. 버들 로컬 과제에서 명시적으로 요청한 스크린샷은 모델에 한 번 전달하고 평가 기록에는 이미지 수만 남긴다. 공개 과제에는 이미지를 전달하지 않는다.

`summary.json`의 `wall_median_s`와 `tool_wait_median_s`는 각각 준비·코드 검토 시간을 뺀 전체 실행과 도구 대기의 중앙값이다. `mean_total_tokens`는 모델이 보고한 캐시 포함 입력과 출력의 합을 사용량이 있는 실행 수(`metered`)로 나눈다. `uncached_input_tokens`는 캐시를 뺀 입력 합계다. 각 브라우저가 제공하는 도구와 가이드 길이도 모델 비용에 반영된다.

`--backend ego`는 전용 Space에서 네이티브 Page JavaScript를 사용하고 모델이 제안한 프로그램을 실행 전에 개별 검토한다. `list`에는 과제별 지원 브라우저가 표시된다. 승인·제어권 인계의 Budeul 전용 변형을 선택하면 지원 여부가 실행 기록에 남는다.

```sh
qa/run.sh eval --backend ego --model gpt-6.1-terra --task select-candidate --repeat 1 --out qa/results/ego-candidate
```

**과거 측정 (PR #26).** 아래 수치는 동적 문서의 조기 관찰 문제를 고치기 전 결과다. 현재의 기본 성능으로 사용하지 않는다. 2026-12-26 UTC 기준 Terra 6.1의 같은 추론 설정으로 네 과제를 각각 세 번씩 실행했다. 완료 화면의 근거와 별도 서버 기록을 함께 채점했다. 버들에는 `until`을 지정한 호출이 없었다.

| 브라우저 | 성공 | 도구 호출 합계 | 과제 시간 중앙값 | 도구 대기 중앙값 | 과제당 평균 토큰 |
| --- | ---: | ---: | ---: | ---: | ---: |
| 버들 변경 전 (`ae3ac89`) | 12/12 | 40 | 8.54초 | 1.63초 | 36,909 |
| 버들 변경 후 | 12/12 | 36 | 7.52초 | 0.72초 | 28,127 |
| ego lite 0.6.5.39 | 12/12 | 41 | 8.28초 | 1.20초 | 52,950 |

버들은 Podman의 Chromium에 stdio MCP로 연결했다. ego는 Mac의 전용 작업 공간과 설치된 가이드를 썼다. 검토자가 프로그램을 확인하는 시간은 제외했다. 토큰은 캐시 포함 입력과 출력의 합이다. 시간 선택에서 버들은 세 번 모두 `find`로 화면 밖 표시 문구를 찾았다. 문의 접수는 전체 시간 중앙값이 버들 8.66초, ego 8.09초였다. 대기 시간을 줄여도 모델 응답 시간은 매번 다르다. 이 표본만으로 모든 사이트의 성공률이나 속도를 일반화할 수 없다.

ego 실행 중에는 별도 터미널에서 실행기가 안내한 검토 디렉터리를 사용한다. `pending`과 `show`로 실제 시작 주소·할당된 Space와 프로그램을 확인하고, 검토한 요청의 SHA에만 결정을 남긴다.

```sh
export BUDEUL_EGO_REVIEW_DIR="$PWD/qa/results/ego-candidate/reviews"
python3 -B qa/evals/lib/ego_native_benchmark_adapter.py pending --wait 30
python3 -B qa/evals/lib/ego_native_benchmark_adapter.py show SHA
python3 -B qa/evals/lib/ego_native_benchmark_adapter.py approve SHA
```

### 같은 Mac에서 두 앱을 준비한 뒤 비교하기

이 비교는 이미 실행 중인 앱에서 한 과제를 처리할 때의 비용을 측정한다. macOS arm64용 ZIP, Rust, Python 3.11 이상, 설치된 ego-browser 2.3.1과 인증된 Codex CLI가 필요하다. `--probe`는 모델과 ego를 실행하지 않고 버들 임시 앱과 시험 사이트 연결만 확인한다.

```sh
zip=desktop-dist/budeul-browser-desktop-macos-arm64.zip
qa/run.sh desktop --macos-archive "$zip" --model-pairs --probe --out qa/results/mac-probe
qa/run.sh desktop --macos-archive "$zip" --model-pairs --out qa/results/mac-pairs
```

두 번째 명령은 실제 모델을 사용한다. 별도 터미널에서 `BUDEUL_EGO_REVIEW_DIR`를 실행기가 출력한 경로로 지정한다. 위의 `pending`, `show`, `approve` 명령으로 각 JS 프로그램과 해당 시도의 이전 화면을 확인한다. 검토하지 않은 코드는 실행하지 않는다. `--include-delayed`를 붙이면 12.5초와 23.5초 뒤 접수증을 돌려주는 두 과제를 별도 분석할 수 있다. 전체 실행마다 새로운 결과 폴더를 지정한다.

- 두 모델이 8개 공통 과제를 양쪽에서 한 번씩 실행한다. 같은 모델·과제의 두 실행 중 어느 제품이 먼저 오는지 번갈아 바꾼다. 실사이트·실제 거래·개인 프로필·프로필 간 인계는 이 비교에서 다루지 않는다.
- 한 번 준비한 버들 비표시 앱의 임시 프로필과 ego 전용 공간을 각각 재사용한다. 각 시도는 빈 탭에서 시작하고 별도의 시험 서버와 기록 파일을 사용한다. 시작 주소의 포트만 바뀐다. 브라우저 캐시나 쿠키가 매번 초기화되는 실험은 아니다.
- `startup.json`의 앱 기동과 전용 공간 생성은 서로 다른 동작이다. 과제마다 드는 준비 시간은 `setup_s`, 검토 대기를 제외한 모델과 브라우저 실행 시간은 `wall_s`다. 실행과 준비를 합치려면 시도별로 먼저 두 시간을 더한 뒤 중앙값을 구한다. 표본 수가 작은 지연 과제의 성공과 실패를 구분한다.

## 실사이트 실행

인증되지 않은 새 Budeul 프로필에서 순차 실행한다. 공개 사이트에서는 실제 검색 필드와 버튼을 사용해 결과를 관찰한다. 쇼핑 과제의 종료 지점은 옵션·수량·가격 확인이다. 로그인, 구매, 주문, 장바구니 추가, 예약, 게시·전송은 수행하지 않는다. 주소와 상품 가격은 실행 당시 페이지에 보인 값으로 채점한다. Selenium 공개 연습용 폼은 합성 데이터만 제출한다.

확인 화면이나 접속 제한이 실제 화면에 나타나면 해당 표면에 대한 실행을 중단한다. 제한 때문에 실행하지 못한 셀, 모델이 작업을 끝내지 못한 셀, 실행기 오류, 화면 근거가 있는 성공을 구분한다. 원본에는 외부 페이지 내용이 있을 수 있어 `results/` 아래에 보관한다.

## 벤치마크

```sh
qa/run.sh bench default-wait --image localhost/budeul-browser:dev --case silent470 --n 3 --out qa/results/wait-sample
qa/run.sh bench fx-widget --image localhost/budeul-browser:dev --label local --out qa/results/fx-calibration
```

모델 없이 동일 동작을 반복해 시간과 결과 정확도를 함께 측정한다. 공개 환율을 비교할 때는 같은 계측 파일로 불변 이미지 두 개를 각각 `--label baseline`, `--label candidate`로 실행한다. 서로 다른 시각에 사이트가 로드되는 영향도 별도로 기록한다. [이전 실험 결과](../docs/process/README.md)와 [개편 전 QA 안내](https://github.com/budeul-ai/budeul-browser/blob/9c78b17c5225b3c3b4465f509bf8149d647f87ab/qa/README.md)에 과거 버전의 조건과 명령이 있다.

### 워크스페이스 벤치마크

**기본 경로는 Electron 설치본이다.** 로그인한 그래픽 세션에서 실행한다. Mac은 기본적으로 창을 표시하지 않고 동작 시간을 잰다. 렌더링 시간까지 측정하려면 전용 화면에서 `--show-window`를 추가한다. 실행할 때마다 별도 임시 프로필을 만든다. 페이지와 fixture 서버는 같은 호스트의 loopback을 사용한다. 기존 프로필, 외부 계정, 실제 사이트와 모델은 사용하지 않는다.

```sh
cargo build --locked -p nb-fixture
qa/run.sh bench workspace --bin-dir "/Applications/Budeul Browser.app/Contents/MacOS"
qa/run.sh desktop --macos-archive target/desktop-dist/budeul-browser-desktop-macos-arm64.zip --bench --new-tab
# Ubuntu
qa/run.sh bench workspace --bin-dir /usr/lib/budeul-browser
```

`nav/busy.html`은 200ms마다 장식을 바꾼다. CLI의 `act`로 이동해 ‘눌러 보기’ 버튼을 찾고, 그 버튼을 누른 뒤 같은 탭에 ‘버튼을 눌렀습니다’가 보이는지 확인한다. 기본 대기(`default`)와 명시적 문구 대기(`until`)를 각각 7회 측정한다. `--repeat`로 횟수를 지정할 수 있다. 두 조건의 실행 순서는 회차마다 바뀐다. `--new-tab`을 주면 매회 새 탭을 만들고 결과 검증 후 닫는다. 새 탭을 여는 시간은 측정에 포함하고 닫는 시간은 제외한다. `--include-load`로 문서 로드 직후 버튼을 찾고 클릭 결과는 문구로 기다리는 `load` 모드를 추가한다. `--warmup 1`로 모드별 예열 한 회를 측정에서 제외할 수 있다.

결과는 경로와 대기 조건별로 JSON 한 줄씩 출력한다. `load_ms`는 이동과 버튼 확인, `click_ms`는 클릭과 결과 확인, `total_ms`는 두 CLI 실행을 포함한 전체 시간이다. 각 값은 개별 회차에서 잰 뒤 중앙값과 95백분위수(올림 순위)를 낸다. 앱 시작과 검증용 메타데이터 조회 시간은 제외한다.

창을 표시하는 검사에서는 페이지 쪽의 `render_ms`도 잰다. 임시 fixture의 스크립트가 브라우저가 전달한 실제 클릭부터 두 번째 `requestAnimationFrame` 콜백까지 시간을 잰다. 결과 문구가 뷰포트 안에 있고 문서가 보이는 상태에서만 탭 제목에 회차와 측정값을 기록한다. 데몬의 `/v1/desktop/native` 응답에서 CLI와 같은 활성 탭·주소·회차를 확인한다. 이는 그리기 기회를 포함한 페이지 내부 지연이며 물리적인 디스플레이 출력 시각은 포함하지 않는다. 시작 전 `/v1/desktop/frame`이 404를 반환하는지 한 번 확인하고, 측정 중에는 JPEG 프레임을 요청하지 않는다.

**외부 Chromium 호환 경로**는 `--chromium`으로 실행 파일의 절대 경로를 지정할 때만 실행한다. 셸에 설정한 `BUDEUL_BROWSER_CHROMIUM`은 적용되지 않는다. 이 경로는 CLI 측정 뒤 정지된 `real/result-list.html`에서 전체 프레임과 직전 토큰을 보낸 요청을 쌍으로 비교한다. 첫 한 쌍을 제외하고 기본 20쌍의 응답 크기와 시간을 잰다. `--frames`는 이 경로에서만 쓸 수 있다.

```sh
qa/run.sh bench workspace --bin-dir /usr/lib/budeul-browser --chromium /absolute/path/to/chromium --frames 20
```

**여러 화면의 첫 결과 비교.** 아래의 `--compare-ego`에 `--matrix`를 더하면 정적 체크박스, 상태 변경, 비활성화, 경로 전환, 지연 검색과 초기 렌더링을 포함한 10개 조건을 번갈아 실행한다. 비활성화나 주소 전환 즉시 결과가 끝나 추가 대기가 불필요한 대조군도 포함한다. `load_ok`와 `click_ok`는 첫 관찰에서 결과가 맞은 횟수다. 늦은 결과를 놓친 표본의 시간도 집계에 남는다. `verify_ms`는 클릭 후 상태 검증에 쓴 추가 시간이다. ego의 기본 스냅샷에 체크 상태가 없으므로 이 경우에만 별도 속성 조회를 포함한다. 초기 렌더링은 탐색만 관찰한다. 같은 URL에 두 제품이 접근하며, 사용자의 계정이나 세션을 쓰지 않는다.

**기본 동작 직접 비교.** Mac에서 `ego-browser skill`을 확인한 뒤 아래 명령을 실행한다. 동일 로컬 서버에서 두 브라우저의 순서를 번갈아 바꾸고, 대기 옵션 없이 첫 화면과 클릭 결과가 맞는 경우에만 시간을 기록한다. ego는 별도 작업 공간 하나를 사용하고 끝나면 정리한다. `total_ms`는 버들의 CLI 두 번과 ego의 Node 내부 시간을 비교한다. `cli_wall_ms`에는 ego 실행기 시작과 탭 검증도 포함한다.

```sh
qa/run.sh desktop --macos-archive "$zip" --bench --compare-ego --warmup 2 --repeat 50 --samples /tmp/browser-samples.json
qa/run.sh desktop --macos-archive "$zip" --bench --compare-ego --matrix --warmup 1 --repeat 10 --samples /tmp/browser-matrix.json
```

**과거 측정 (PR #26).** 동적 문서에서 늦은 응답을 놓치는 문제가 확인돼 아래 첫 화면 단축을 제한했다. 한 페이지를 50번 열었으므로 50개 사이트에 대한 검사가 아니다. 2026-12-26 UTC에 두 번 예열한 뒤 50회씩 교차 실행했다. 두 제품 모두 50회 전부 처음 받은 화면에서 결과를 확인했다. 버들이 50쌍 중 45쌍에서 더 빨랐다.

| 제품 | 이동·첫 관찰 중앙값 | 클릭·결과 중앙값 | 전체 중앙값 | 전체 p95 | 실행기 포함 전체 중앙값 |
| --- | ---: | ---: | ---: | ---: | ---: |
| 버들 | 86.65ms | 134.27ms | 220.77ms | 235.12ms | 220.77ms |
| ego lite 0.6.5.39 | 186.56ms | 50.23ms | 235.55ms | 251.45ms | 357.60ms |

버들은 단일 문서의 첫 화면에서 시간을 줄였다. 같은 문서 안의 클릭은 80ms 뒤에야 실제 결과가 표시되는 사례를 보호하려고 100ms 안정 구간을 유지했다. 이 페이지의 클릭만 보면 ego가 빨랐다. 각 열의 중앙값은 독립적으로 계산했다.

**이전 새 탭과 첫 화면 측정 기록.** 2026-12-26 macOS arm64에서 `724d3f9`와 변경 후 릴리스 빌드를 각각 비표시 창으로 실행했다. 두 ZIP에 같은 fixture와 측정 스크립트를 쓰고 조건마다 1회 예열 후 9회 측정했다. 아래 값은 이동, 첫 관찰, 버튼 클릭, 결과 확인까지 걸린 전체 시간의 중앙값이다.

| 시작 위치 | 대기 조건 | 변경 전 | 변경 후 |
| --- | --- | ---: | ---: |
| 새 탭 | 기본 | 1,390.08 ms | 726.71 ms |
| 새 탭 | 이동과 클릭 모두 문구 | 1,243.44 ms | 120.61 ms |
| 새 탭 | 이동은 load, 클릭은 문구 | 지원 전 | 121.59 ms |
| 기존 탭 | 기본 | 688.03 ms | 685.23 ms |
| 기존 탭 | 이동과 클릭 모두 문구 | 70.20 ms | 71.57 ms |
| 기존 탭 | 이동은 load, 클릭은 문구 | 지원 전 | 75.29 ms |

```sh
qa/run.sh desktop --macos-archive "$zip" --bench --repeat 9 --warmup 1 --include-load
qa/run.sh desktop --macos-archive "$zip" --bench --repeat 9 --warmup 1 --include-load --new-tab
```

이전 ZIP에는 `--include-load`를 빼고 실행한다. 같은 페이지에서 ego lite 0.6.5.39는 기존 탭 기준 226.11 ms였다. 한 Node.js 세션에서 `goto`, `snapshot`, ref 클릭, `waitForFunction`으로 본문 문구 확인, `snapshot`까지 1회 예열 후 9회 측정했다. 실행 환경과 조건 확인 방식이 다르다. 이 사례에서 기본 대기는 더 느렸다. 결과가 늦게 채워지는 페이지의 정확도는 별도 검사로 확인한다. 첫 화면만 필요한 경우 `--until-load`를 쓸 수 있다.

**직접 렌더링 측정 기록.** 2026-12-13 macOS arm64용 배포 빌드를 임시 프로필에서 조건별로 7회 측정했다. 각 열은 해당 항목의 중앙값이다. 결과 문구를 아는 작업은 해당 문구를 기다리면 페이지의 다른 변화가 멎을 때까지 기다리는 시간을 줄일 수 있다.

| 대기 조건 | 이동과 버튼 확인 | 클릭과 결과 확인 | 전체 | 클릭부터 두 번째 프레임 콜백까지 |
| --- | ---: | ---: | ---: | ---: |
| 기본 대기 | 557.55 ms | 148.65 ms | 706.20 ms | 12.30 ms |
| 명시적 문구 대기 | 53.42 ms | 33.87 ms | 85.60 ms | 15.30 ms |

**이전 호환 경로 측정 기록.** 2026-12-13 macOS arm64에서 직접 렌더링 도입 전의 설치본을 각 조건별로 7회 측정했다. 아래 표는 당시 환경의 중앙값이다.

| 경로 | 이동과 버튼 확인 | 클릭과 결과 확인 | 전체 |
| --- | ---: | ---: | ---: |
| Budeul CLI 기본 대기 | 557 ms | 200 ms | 755 ms |
| Budeul CLI 명시적 문구 대기 | 73 ms | 64 ms | 127 ms |
| Ego Lite 0.6.4.31, 명시적 문구 대기 | 185 ms | 66 ms | 250 ms |

Budeul은 두 번의 CLI 실행과 관찰 반환을 포함한다. Ego Lite는 한 Node.js 세션에서 `goto`, `snapshot`, 버튼 `click`, `waitForSelector`, `snapshot`을 호출했다. 같은 로컬 페이지에서 결과까지 확인했지만 두 제품의 호출 방식과 브라우저 실행 환경은 다르다. 한 페이지의 관찰값을 전체 사이트 성능으로 해석하지 않는다. 결과를 확실히 알 때는 명시적 조건을 사용하고, 모르면 기본 대기로 변화를 확인한다.

**당시 호환 경로의 프레임 재요청.** `real/result-list.html`에서 첫 한 쌍을 제외하고 전체 프레임 요청과 직전 토큰을 보낸 요청을 각각 20회 측정했다. 앱과 로컬 헬퍼 사이에서 응답 한 줄의 크기 중앙값은 68,619바이트와 19바이트였다. 왕복 시간 중앙값은 각각 47.51 ms와 50.37 ms였다. 같은 화면이면 이미지 전송과 앱의 JPEG 디코딩을 생략하지만 변경을 판단하는 Chromium 캡처 비용은 남는다. 기본 시작 화면은 이 캡처도 생략한다.
