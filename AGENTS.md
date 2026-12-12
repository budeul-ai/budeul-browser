# budeul-browser: 코딩 에이전트를 위한 안내

## 제품 목표

**budeul-browser는 StoneTread 같은 프레임워크로 만든 에이전트가 실제 웹 화면을 조작해 과제를 끝내고 결과를 확인하는 브라우저다.**

Agent N 같은 플랫폼은 VM·Pod 안의 Bash 도구로 CLI를 실행하거나, 밖에서 `McpToolset`으로 인증된 `/mcp`에 연결한다. 두 경로가 같은 데몬의 같은 탭을 사용하고 제어권·승인 정책도 공유해야 한다. 사람이 도움 요청을 처리하고 제어권을 돌려주면 에이전트는 그 탭에서 이어간다. 특정 프레임워크 없이도 브라우저를 빌드하고 실행할 수 있어야 한다.

웹 검색(`websearch`)과 페이지 조회(`webfetch`)만으로 끝낼 수 없는 업무가 대상이다. 예를 들어 네이버 지도에서 식당과 시간을 골라 예약 양식을 제출하고 예약 내역을 확인하거나, 쇼핑몰에서 상품 옵션과 수량을 선택해 주문하고 주문번호를 확인한다.

동작을 바꿀 때는 [설계 계약](docs/design.md)을 먼저 갱신하고 [아키텍처](docs/architecture.md)에도 반영한다.

## 구성

```text
.
├── crates/
│   ├── nb-api/       # 요청·응답 타입, 도구 스키마, 오류
│   ├── nb-cdp/       # Chromium과 통신하는 CDP 클라이언트
│   ├── nb-driver/    # 탭, 화면 읽기, 요소 조작, 결과 대기
│   ├── nb-guard/     # 행동별 승인 정책과 승인 검증
│   ├── nb-live/      # 라이브 뷰와 사용자 입력 중계
│   ├── nb-daemon/    # 브라우저 프로세스 관리, HTTP API, 서버와 선택한 데스크톱 세션의 HTTP MCP (/mcp)
│   └── nb-cli/       # CLI, stdio MCP, 데스크톱 실행 파일 (budeul-browser-desktop)
├── packaging/
│   └── desktop/     # macOS·Ubuntu 데스크톱 패키지 리소스
├── qa/
│   ├── desktop/     # 데스크톱 설치본 테스트
│   ├── e2e/         # 컨테이너 대상 통합 테스트
│   └── fixtures/server/  # 테스트용 웹 서버
└── scripts/
    ├── package-macos.sh   # macOS 앱 패키징
    └── package-ubuntu.sh  # Ubuntu 앱 패키징
```

## 끝내기 전의 검사

```sh
scripts/check.sh          # 모든 변경에서 정적 검사와 단위 테스트 실행
scripts/build.sh --amd64  # Rust 코드·의존성 변경 시 배포용 바이너리 빌드
scripts/e2e.sh            # 브라우저 동작·CLI·이미지·fixture 변경 시 통합 테스트 실행
```

데스크톱 앱·패키징 변경 시 [설치본 검사](qa/README.md#데스크톱-설치본-검사)를 실행한다.

실사이트 QA는 새 프로필로 진행한다. 로그인·사람 확인이 필요하면 멈추고, 실제 예약·주문·결제·전송은 수행하지 않는다. [QA 실행 기준](qa/README.md)

## 주요 환경변수

- `BUDEUL_BROWSER_IMAGE_TAG` — 개발·테스트 이미지 태그 (기본 `dev`)
- `BUDEUL_BROWSER_E2E_NAME`, `BUDEUL_BROWSER_E2E_PORT` — 통합 테스트 컨테이너 이름과 호스트 포트
- `BUDEUL_BROWSER_DATA_DIR` — 브라우저 프로필과 실행 기록을 저장할 경로 (기본 `/data`)
- `BUDEUL_BROWSER_AGENT_TOKEN_FILE`, `BUDEUL_BROWSER_CONTROL_TOKEN_FILE` — 도구 호출용·제어용 인증 토큰 파일 경로

[전체 설정](docs/architecture.md#7-설정) · [빌드와 실행](README.md)
