# budeul-browser: 코딩 에이전트를 위한 안내

## 제품 목표

**budeul-browser는 StoneTread 같은 프레임워크로 만든 에이전트가 실제 웹 화면을 조작해 과제를 끝내고 결과를 확인하는 브라우저다.**

Agent N 같은 플랫폼은 VM·Pod 안에서 CLI 또는 stdio MCP를 실행하거나 밖에서 StoneTread의 `McpToolset`으로 HTTP MCP에 연결한다. 어느 경로에서든 같은 프로필의 탭·제어권·승인 정책을 공유한다. 사람이 도움 요청을 처리하고 제어권을 돌려주면 에이전트는 그 탭을 다시 읽고 이어간다. 특정 프레임워크 없이도 브라우저를 빌드하고 실행할 수 있어야 한다.

웹 검색(`websearch`)과 페이지 조회(`webfetch`)만으로 끝낼 수 없는 업무가 대상이다. 예를 들어 네이버 지도에서 식당과 시간을 골라 예약 양식을 제출하고 예약 내역을 확인하거나, 쇼핑몰에서 상품 옵션과 수량을 선택해 주문하고 주문번호를 확인한다.

동작을 바꿀 때는 [설계 계약](docs/design.md)을 먼저 갱신하고 [아키텍처](docs/architecture.md)에도 반영한다.

## 실행 경로

- **데스크톱**에서는 Electron 앱의 `WebContentsView`가 탭을 직접 그린다. 메인 프로세스가 프로필별 Rust 데몬과 `native.sock`으로 CDP를 주고받는다. 앱의 preload와 IPC는 로컬 UI에만 제공한다. 제어권을 반환할 때는 앱의 입력 차단 확인과 데몬의 인계 번호(`turn`)가 일치해야 한다.
- **서버**에서는 데몬이 Chromium을 실행하고 CDP 파이프로 연결한다. 사람이 보는 화면은 Xvnc·라이브 뷰로 제공한다.
- **외부 연결**은 서버의 인증된 `/mcp` 또는 데스크톱에서 명시적으로 공유한 세션의 루프백 `/mcp`를 사용한다. 외부 에이전트에는 도구용 토큰만 제공한다. 제어 소켓과 제어 토큰을 노출하지 않는다. [VM 연결 방법](README.md#ubuntu-vm의-앱과-외부-에이전트-연결)

## 구성

```text
.
├── crates/
│   ├── nb-api/       # 요청·응답 타입, 도구 스키마, 오류
│   ├── nb-cdp/       # Chromium과 통신하는 CDP 클라이언트
│   ├── nb-driver/    # 탭, 화면 읽기, 요소 조작, 결과 대기
│   ├── nb-guard/     # 행동별 승인 정책과 승인 검증
│   ├── nb-live/      # 라이브 뷰와 사용자 입력 중계
│   ├── nb-daemon/    # 프로필 데몬, CDP 연결과 서버 프로세스 관리, HTTP API·MCP
│   └── nb-cli/       # CLI, stdio MCP, 프로필 런처 (budeul-browser-desktop)
├── packaging/
│   └── desktop/      # macOS·Ubuntu 공용 번역과 패키지 리소스
│       └── app/      # Electron 메인 프로세스, 탭·프로필 연결과 로컬 UI
├── qa/
│   ├── desktop/     # 데스크톱 설치본 테스트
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

데스크톱 앱·패키징 변경 시 [데스크톱 빌드](README.md#빌드와-실행) 후 [설치본 검사](qa/README.md#데스크톱-설치본-검사)를 실행한다. 설치본 검사는 임시 데이터 경로와 로컬 fixture를 사용한다. Mac에서는 운영체제의 `HOME`을 유지하고 `BUDEUL_BROWSER_DESKTOP_HOME`으로 프로필을 분리한다.

실사이트 QA는 새 프로필로 진행한다. 로그인·사람 확인이 필요하면 멈추고, 실제 예약·주문·결제·전송은 수행하지 않는다. [QA 실행 기준](qa/README.md)

## 주요 환경변수

- `BUDEUL_BROWSER_IMAGE_TAG` — 개발·테스트 이미지 태그 (기본 `dev`)
- `BUDEUL_BROWSER_E2E_NAME`, `BUDEUL_BROWSER_E2E_PORT` — 통합 테스트 컨테이너 이름과 호스트 포트
- `BUDEUL_BROWSER_DESKTOP_HOME`, `BUDEUL_BROWSER_PROFILE` — 데스크톱 데이터 루트와 CLI에서 사용할 프로필
- `BUDEUL_BROWSER_ELECTRON_CACHE` — 데스크톱 패키징에 사용할 Electron ZIP 캐시
- `BUDEUL_BROWSER_DATA_DIR` — 데몬의 프로필과 실행 기록 경로 (서버 기본 `/data`)
- `BUDEUL_BROWSER_AGENT_TOKEN_FILE`, `BUDEUL_BROWSER_CONTROL_TOKEN_FILE` — 도구 호출용·제어용 인증 토큰 파일 경로

[전체 설정](docs/architecture.md#7-설정) · [빌드와 실행](README.md)
