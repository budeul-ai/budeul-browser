# budeul-browser: 코딩 에이전트를 위한 안내

## 제품 목표

**budeul-browser는 StoneTread 같은 프레임워크로 만든 에이전트가 실제 웹 화면을 조작해 과제를 끝내고 결과를 확인하는 브라우저다.**

Agent N 같은 플랫폼은 VM·Pod 안에서 CLI 또는 stdio MCP를 실행하거나 밖에서 StoneTread의 `McpToolset`으로 HTTP MCP에 연결한다. 같은 작업 공간에 연결한 클라이언트는 탭·제어권·승인 정책을 공유한다. 사람이 도움 요청을 처리하고 제어권을 돌려주면 에이전트는 그 탭을 다시 읽고 이어간다. 특정 프레임워크 없이도 브라우저를 빌드하고 실행할 수 있어야 한다.

웹 검색(`websearch`)과 페이지 조회(`webfetch`)만으로 끝낼 수 없는 업무가 대상이다. 예를 들어 네이버 지도에서 식당과 시간을 골라 예약 양식을 제출하고 예약 내역을 확인하거나, 쇼핑몰에서 상품 옵션과 수량을 선택해 주문하고 주문번호를 확인한다.

동작을 바꿀 때는 [설계 계약](docs/design.md)을 먼저 갱신하고 [아키텍처](docs/architecture.md)에도 반영한다.

## 실행 경로

- **데스크톱**에서는 Electron 앱의 `WebContentsView`가 탭을 직접 그린다. 메인 프로세스가 프로필별 Rust 데몬과 작업 공간별 `native.sock`으로 CDP를 주고받는다. 앱의 preload와 IPC는 로컬 UI에만 제공한다.
- **서버**에서는 데몬이 Chromium을 실행하고 CDP 파이프로 연결한다. 사람이 보는 화면은 Xvnc·라이브 뷰로 제공한다.
- **외부 연결**은 서버의 인증된 `/mcp` 또는 데스크톱에서 명시적으로 공유한 작업 공간의 루프백 `/mcp`를 사용한다. 외부 에이전트에는 도구용 토큰만 제공한다. 관리·제어 소켓과 제어 토큰을 노출하지 않는다. [VM 연결 방법](docs/agent-guide.md#share-a-workspace-from-an-ubuntu-vm)
- **CLI 스킬**은 [SKILL.md](skills/budeul-browser/SKILL.md)에서 실행 파일을 찾고 `budeul-browser skill`로 [현재 버전 예제](skills/budeul-browser/guide.md)를 읽는다. 명령을 바꿀 때는 예제도 함께 검증한다. 설치·삭제 검사는 임시 `HOME`에서만 실행한다.

## 데스크톱의 대화별 작업 공간

- **창과 포커스**를 구분한다. 사용자가 앱 아이콘을 열면 창을 바로 활성화한다. 에이전트는 `--background`로 시작해 사용 중인 앱의 포커스를 유지한다. 반복 실행과 CLI·MCP 호출은 기존 창을 복원하거나 숨기지 않는다. Mac 설치본 검사는 임시 홈에서 검사 전용 `--qa-hidden`을 쓴다. 전경 창이 필요한 검사는 별도 GUI 세션에서 진행한다.
- **Mac 패키지 검증**에는 `qa/run.sh desktop --macos-archive <ZIP>`을 쓴다. 임시 앱은 검사가 끝나면 등록 해제하고 삭제한다. Finder와 앱 검색에 같은 이름의 빌드를 여러 개 남기지 않는다.
- **프로필**은 에이전트 인스턴스 하나의 로그인 환경이다. 프로필마다 데몬 하나를 두고 같은 프로필의 작업 공간이 쿠키와 사이트 저장소를 공유한다. 계정이나 신뢰 범위가 다르면 프로필을 분리한다.
- **작업 공간**은 대화 하나의 탭 묶음이다. 같은 인스턴스와 대화에는 재시도와 도움 응답 때도 같은 작업 공간을 사용한다. `workspace ensure --thread-id …`는 기존 연결을 반환하거나 처음 한 번만 등록한다. 표시 이름은 겹칠 수 있다. 경로와 명령 대상에는 검증한 프로필·작업 공간 ID를 쓴다.
- **대상 선택**은 CLI의 `--profile`과 `--workspace`로 지정한다. 생략한 작업 공간은 `default`다. 없는 대상이나 닫힌 대상의 도구 호출은 실패해야 한다. 앱에서 선택을 바꿔도 제어권과 MCP 연결 대상은 유지한다. 작업 공간 관리는 모델의 다섯 도구에 추가하지 않는다.
- **실행과 종료**는 작업 공간 단위다. 긴 대기, 승인, 도움 요청, 직접 제어와 종료가 다른 작업을 막지 않게 한다. 입력과 미리보기는 현재 연결(`generation`)을 검사한다. 제어권 반환에는 앱의 입력 차단 확인과 해당 작업 공간의 인계 번호(`turn`)가 일치해야 한다. 마지막 탭을 닫으면 그 작업 공간만 종료하고 마지막 작업 공간을 닫으면 데몬을 종료한다. [설계 계약](docs/design.md#341-프로필과-대화별-작업-공간)
- **삭제**는 소유자 UI·CLI와 별도 `mcp --management`에만 제공한다. 닫힌 작업 공간 삭제 시 같은 프로필의 로그인과 다른 대화를 보존한다. 기본 항목과 사용 중인 대상을 보호하며 삭제 검사는 임시 데이터 홈에서만 실행한다. [삭제 계약](docs/design.md#닫기와-삭제)

## 구성

```text
.
├── crates/
│   ├── nb-api/       # 요청·응답 타입, 도구 스키마, 작업 공간 ID와 목록, 오류
│   ├── nb-cdp/       # Chromium과 통신하는 CDP 클라이언트
│   ├── nb-driver/    # 탭, 화면 읽기, 요소 조작, 결과 대기
│   ├── nb-guard/     # 행동별 승인 정책과 승인 검증
│   ├── nb-live/      # 라이브 뷰와 사용자 입력 중계
│   ├── nb-input/     # 대화 안의 입력 영역: 입장권, 복호화, 로그인 입력과 탭 화면 페이지
│   ├── nb-daemon/    # 프로필 데몬, 작업 공간과 서버 프로세스 관리, HTTP API·MCP
│   └── nb-cli/       # CLI, stdio MCP, 프로필·작업 공간 런처 (budeul-browser-desktop)
├── packaging/
│   └── desktop/      # macOS·Ubuntu 공용 번역과 패키지 리소스
│       └── app/      # Electron 메인 프로세스, 작업 공간별 탭 연결과 로컬 UI
├── skills/budeul-browser/  # CLI에 포함할 Codex·Claude Code 스킬과 실행 예제
├── qa/
│   ├── desktop/     # 데스크톱 설치본 테스트
│   ├── server-workspaces/ # 다중 작업 공간 서버의 Chromium·MCP 연동
│   ├── secure-input/ # 대화 안에서 로그인하는 전체 흐름과 값 노출 검사
│   ├── stonetread/  # 한 런타임의 두 대화가 같은 프로필에서 병렬 실행되는지 검증
│   ├── e2e/         # 컨테이너 대상 통합 테스트
│   └── fixtures/server/  # 테스트용 웹 서버
└── scripts/
    ├── electron.sh        # Electron 다운로드·무결성 검사와 공용 앱 패키징
    ├── package-macos.sh   # macOS 앱 패키징
    └── package-ubuntu.sh  # Ubuntu 앱 패키징
```

## 끝내기 전의 검사

```sh
scripts/check.sh          # 모든 변경에서 정적 검사와 단위 테스트 실행
scripts/build.sh --amd64  # Rust 코드·의존성 변경 시 배포용 바이너리 빌드
scripts/e2e.sh            # 브라우저 동작·CLI·이미지·fixture 변경 시 통합 테스트 실행
```

데스크톱 앱·패키징 변경 시 [데스크톱 빌드](docs/desktop.md#build-from-source) 후 [설치본 검사](qa/README.md#데스크톱-설치본-검사)를 실행한다. 설치본 검사는 임시 데이터 경로와 로컬 fixture를 사용한다. Mac에서는 운영체제의 `HOME`을 유지하고 `BUDEUL_BROWSER_DESKTOP_HOME`으로 프로필을 분리한다.

작업 공간 변경 시 [서버 다중 작업 공간 검사](qa/server-workspaces/README.md)와 [StoneTread 연동 검사](qa/stonetread/README.md)로 한 프로필의 두 대화가 동시에 진행되는지 확인한다. 한쪽 인계·종료 중 다른 쪽의 동작, 쿠키 공유와 프로필 간 격리, 다른 작업 공간의 토큰 거절, 전환 전 입력 폐기와 기본 경로 호환성을 검사한다.

로그인 입력과 탭 화면(`nb-input`, `nb-driver`의 `signin`·`view`, 데몬의 `input`) 변경 시 [대화 속 로그인 검사](qa/secure-input/README.md)를 실행한다. 사이트별 주소와 칸은 규칙 파일에만 두고 코드에 사이트 이름으로 나뉘는 동작을 넣지 않는다. 입력한 값을 로그, 오류 메시지, 결과에 넣지 않는다.

실사이트 QA는 새 프로필로 진행한다. 로그인·사람 확인이 필요하면 멈추고, 실제 예약·주문·결제·전송은 수행하지 않는다. [QA 실행 기준](qa/README.md)

## 주요 환경변수

- `BUDEUL_BROWSER_MULTI_WORKSPACE` — 서버에서 한 Chromium으로 여러 대화를 실행할 때만 1. 이 모드는 전체 화면 라이브 뷰를 끈다.
- `BUDEUL_BROWSER_INPUT_LISTEN`, `_URL`, `_PARENTS`, `_RULES` — 다중 작업 공간 서버의 로그인 입력 영역과 탭 화면. 넷을 모두 지정해야 켜진다. [연결 방법](docs/server.md#sign-in-from-the-conversation)
- `BUDEUL_BROWSER_IMAGE_TAG` — 개발·테스트 이미지 태그 (기본 `dev`)
- `BUDEUL_BROWSER_E2E_NAME`, `BUDEUL_BROWSER_E2E_PORT` — 통합 테스트 컨테이너 이름과 호스트 포트
- `BUDEUL_BROWSER_DESKTOP_HOME` — 데스크톱 앱과 CLI가 함께 쓰는 데이터 루트
- `BUDEUL_BROWSER_PROFILE`, `BUDEUL_BROWSER_WORKSPACE` — CLI·stdio MCP의 대상 프로필과 작업 공간 (각각 기본 `default`)
- `BUDEUL_BROWSER_ELECTRON_CACHE` — 데스크톱 패키징에 사용할 Electron ZIP 캐시
- `BUDEUL_BROWSER_DATA_DIR` — 데몬의 프로필과 실행 기록 경로 (서버 기본 `/data`)
- `BUDEUL_BROWSER_AGENT_TOKEN_FILE`, `BUDEUL_BROWSER_CONTROL_TOKEN_FILE` — 도구 호출용·제어용 인증 토큰 파일 경로

[전체 설정](docs/architecture.md#7-설정) · [빌드와 실행](README.md)
