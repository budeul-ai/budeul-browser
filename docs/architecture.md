<a href="../README.md"><img src="../packaging/desktop/icon.svg" alt="budeul Browser 홈" width="36" height="36"></a>

# budeul-browser 아키텍처

## 1. 목적과 의도

budeul Browser는 에이전트가 실제 웹 화면을 조작하고 결과를 확인할 때 사용한다. 사용자는 로그인, 일회용 코드, 결제 인증이 필요한 순간에 같은 탭을 넘겨받는다. 데스크톱에서는 앱 창에서, 서버에서는 라이브 뷰에서, 다중 작업 공간 서버에서는 대화 안의 입력 영역에서 작업한다.

- 같은 작업 공간에 연결한 CLI·stdio MCP·HTTP MCP는 작업 공간의 도구와 제어권·승인 정책을 공유한다. StoneTread의 `McpToolset`은 HTTP MCP를 사용하는 클라이언트의 한 예다. 브라우저는 특정 에이전트 프레임워크 없이도 실행할 수 있다.
- `act`는 여러 단계를 묶어 실행하고 결과 화면을 함께 돌려준다. 모델 호출 횟수와 전달하는 텍스트를 줄이는 것이 목적이다. [모델별 사용성 목표](browser-performance-proposal.md#모델별-사용성-목표)
- 에이전트에게는 접근성 트리를 바탕으로 한 텍스트를 제공한다. 비밀 입력은 사람에게 맡기며, 봇 확인을 우회하거나 사용자 개인 브라우저를 제어하지 않는다.

## 2. 구조

### 데스크톱

[앱 아이콘](../packaging/desktop/icon.svg)은 시작 화면과 프로필 목록, Ubuntu 런처, macOS 아이콘의 원본이다. 라이브 뷰는 같은 SVG를 정적 파일로 제공한다. 보안 입력 페이지에는 빌드에 포함한 SVG를 직접 넣어 콘텐츠 보안 정책과 입력 리스너의 경로를 유지한다.

Electron 앱 한 창에서 여러 프로필을 관리한다. **프로필마다 Rust 데몬 하나와 Chromium 세션 하나를 두고, 데몬 안에서 대화별 작업 공간을 독립적으로 실행한다.** 각 탭은 `WebContentsView`가 직접 그린다. 스크린샷은 전체보기의 미리보기, 명시적 화면 조회, 허용된 추적 기록에 사용한다. 탐색 중에는 화면 이미지를 주기적으로 전송하지 않는다.

```mermaid
flowchart LR
    subgraph daemon["work 프로필 · Rust 데몬 1개"]
        seoul["seoul 작업 공간 · 드라이버 A"]
        busan["busan 작업 공간 · 드라이버 B"]
    end
    cli["CLI · stdio MCP"] -->|agent.sock| seoul
    mcp["HTTP MCP 클라이언트"] -->|"공유한 /mcp"| busan
    seoul <-->|"control.sock · native.sock"| app["Electron 메인 프로세스"]
    busan <-->|"control.sock · native.sock"| app
    app <-->|preload| shell["로컬 UI"]
    app <-->|"탭별 디버거"| page["작업 공간별 웹 탭 · 로그인 공유"]
```

#### 인스턴스와 대화 연결

플랫폼은 에이전트 인스턴스마다 프로필을 하나 배정하고, 같은 `(agent_instance_id, thread_id)`에는 기존 작업 공간을 사용한다. 새 실행, 재시도, 도움 응답에도 이 연결을 유지한다. 여러 에이전트가 같은 대화에 참여하면 각자 자기 프로필에서 작업 공간을 연다. 여기서 작업 공간은 브라우저의 탭 묶음이다. Agent Navigator에서 조직을 가리키는 Workspace와 구분한다. [대화별 작업 공간 계약](design.md#341-프로필과-대화별-작업-공간)

| 범위 | 공유하거나 분리하는 상태 |
| --- | --- |
| 프로필 | 데몬과 로그인 저장소를 공유한다. 쿠키, 로그아웃, 장바구니 변경이 다른 대화에도 반영될 수 있다. |
| 작업 공간 | 탭과 활성 탭, 요소 참조, 동작 순서·취소, 승인, 제어권, 도움 요청, MCP 접근 권한, 다운로드와 기록을 따로 관리한다. 팝업과 다운로드는 시작한 탭의 작업 공간에 속한다. |

같은 작업 공간에서는 도구 호출 순서를 유지한다. 한쪽의 긴 대기나 페이지 대화상자, 직접 제어가 다른 쪽의 동작을 막지 않는다. 탭 번호와 요소 참조 값은 작업 공간마다 겹칠 수 있다. 플랫폼은 같은 계정에서 주문·계정 변경을 실행하기 직전에 대상과 사이트 상태를 다시 확인한다. 계정이나 신뢰 범위가 다르면 프로필을 분리한다.

**식별자.** 프로필과 작업 공간 ID는 `[a-z0-9][a-z0-9_-]{0,39}`를 따른다. 작업 공간 ID와 지정한 `thread_id`는 각각 프로필 안에서 유일해야 한다. 표시 이름은 중복할 수 있다. 이름은 1~80자, 선택 항목인 인스턴스·대화 ID는 1~256자이며 앞뒤 공백과 제어 문자를 허용하지 않는다. 표시 이름이나 외부 ID를 파일 경로로 사용하지 않는다. [목록 검증](../crates/nb-api/src/workspace.rs)

**선택.** CLI는 `--profile work --workspace seoul`처럼 두 ID로 연결한다. 설정을 생략하면 각각 `default`를 쓴다. 존재하지 않거나 닫힌 작업 공간의 도구 호출은 실패한다. 앱에서 선택한 작업 공간으로 재시도하지 않는다. 앱의 사이드바 하단에서는 프로필을, 상단에서는 그 안의 작업 공간을 바로 선택한다. 프로필마다 이전 선택을 기억하며 화면 전환은 제어권과 MCP 연결 대상에 영향을 주지 않는다. [CLI 예제](agent-guide.md#one-workspace-per-conversation)

**데스크톱 목록.** `hosts`는 작업 공간마다 한 행을 반환한다. [목록 모델](../packaging/desktop/app/workspace-model.js)은 프로필 ID로 행을 묶고 등록 작업 공간 수와 도움 요청 수를 계산한다. 일반 프로필의 닫힌 작업 공간도 포함한다. 런처가 `public_search`를 보낸 경우에는 내부 기본 행만 제외하고, 이름이 있는 작업 공간이 없어도 프로필을 유지한다. 첫 화면은 이 집계로 프로필 카드만 그린다. 프로필에 들어가면 그 안의 작업 공간 카드만 그린다.

**생성과 전환.** 로컬 UI는 둘러보는 프로필 ID, 활성 작업 공간 키, 생성할 프로필 ID를 따로 관리한다. 프로필 카드를 누르거나 뒤로 가도 선택·열기 요청을 보내지 않는다. 작업 공간을 선택하면 메인 프로세스가 등록 대상과 프로필 종류를 확인한다. 공개 검색 전용 프로필에서는 열린 작업 공간만 선택하며 앱이 작업 공간을 생성하거나 다시 열거나 제어권을 가져오지 않는다. 전환은 대상이 연결되고 최신 상태를 읽은 뒤 마지막 요청과 일치할 때만 확정한다. 목록은 프로필 ID와 작업 공간 키로 갱신해 키보드로 탐색하던 위치를 유지한다.

**병렬 제어.** 호스트는 하나의 클라이언트에서 권한을 받은 여러 작업 공간에 동시에 호출할 수 있다. 같은 프로필에서는 한 데몬의 독립 실행 단위를, 다른 프로필에서는 별개의 데몬을 사용한다. 데스크톱 데이터 홈 안에서 한 `agent_instance_id`의 소유 프로필은 하나다. 다른 프로필에도 접근하려면 호스트가 별도 연결을 제공해야 한다. 각 MCP 연결의 대상은 고정된다.

#### 열기와 닫기

1. `workspace create <ID>`는 지정한 ID로 등록한다. `workspace ensure --thread-id <대화 ID>`는 연결이 있으면 기존 ID와 등록 정보를 반환하고 처음이면 해당 프로필에 새 `thread-N` ID를 등록한다. 두 명령 모두 작업 공간을 열지 않는다. 프로필의 첫 작업 공간을 열면 런처가 데몬을 시작하고 데몬이 프로필 잠금을 얻는다.
2. 실행 중인 데몬에 작업 공간을 추가할 때는 `manager.sock`의 `POST /v1/workspaces/open`에 `{"workspace":"seoul"}`을 보낸다. 공유를 요청할 때만 `mcp_port`와 `mcp_token_file`을 함께 보낸다. 런처는 소켓 생성 확인 후 해당 작업 공간의 `control.sock`에서 `/readyz`를 확인한다.
3. 앱은 별도로 `budeul-browser-desktop hosts`를 조회해 작업 공간별 `native.sock`에 연결한다. 데몬은 같은 OS 사용자의 연결 하나를 받아 소켓 경로를 지우고 연결만 유지한다. 이 연결로 CDP 명령과 이벤트를 주고받는다. 디버깅용 TCP 포트는 열지 않는다.

마지막 탭을 닫거나 해당 작업 공간의 `control.sock`에 `POST /v1/desktop/quit`을 보내면 그 작업 공간의 세션과 MCP 공유만 끝난다. 다시 열면 프로필의 로그인 정보와 대화 연결을 유지한 채 새 세션을 시작한다. 이전 양식을 자동 제출하지 않는다. 작업 공간이 모두 닫히면 데몬이 종료된다.

`budeul-browser-desktop quit work --workspace default`는 기본 작업 공간만 닫는다. **`budeul-browser-desktop quit work`는 해당 프로필 전체를 닫는다.** 이 경우 런처는 `manager.sock`으로 `POST /v1/profile/quit`을 보낸다.

#### 탭과 제어권

**화면 전환.** 제어권만 바뀐 경우 이미 표시 중인 같은 탭과 문서는 창에 유지한다. 새 인계 번호의 배치가 도착하기 전까지 차단 뷰가 입력을 받고 웹 탭에는 포커스를 주지 않는다. 프로필·작업 공간, 실행 세대, 탭이나 문서가 달라지면 이전 화면을 즉시 내린다.

**백그라운드 렌더링.** 창에 연결한 적이 없는 탭에서는 다음 합성 프레임을 기다리느라 포인터 이동이 수 초씩 지연될 수 있다. 백그라운드 탭에서 웹 문서가 열리거나 CDP 입력이 들어오면 그 탭의 네이티브 뷰를 잠시 창의 표시 영역 밖에 붙이고 해당 탭의 백그라운드 제한을 푼다. 이때 사이트가 탭의 가시성 변화를 감지할 수 있다. 포커스와 선택은 유지하고, 입력을 재전송하거나 페이지를 캡처해 표시하지 않는다. 작업 후에는 기본 제한을 복원하고 미리보기와 겹치는 경우 두 용도가 모두 끝나면 뷰를 분리한다.

백그라운드 탭에서 마우스 이동·휠을 보낼 때는 해당 탭의 CDP `DOM`과 `Overlay`를 잠시 활성화해 다음 합성 프레임을 기다리지 않도록 한다. 검사 모드나 페이지 강조 표시는 켜지 않는다. 원래 보낸 명령의 응답은 끝까지 확인하고 처리가 끝나면 임시 설정을 해제한다. 이 동작은 Chromium의 [입력 대기열](https://github.com/chromium/chromium/blob/main/third_party/blink/renderer/platform/widget/input/main_thread_event_queue.cc)과 [Overlay 처리](https://github.com/chromium/chromium/blob/main/third_party/blink/renderer/core/inspector/inspector_overlay_agent.cc)에 의존하므로 Electron을 갱신할 때 기록을 끈 설치본에서도 연속 입력을 검사한다.

사이트 대화상자를 표시하려고 웹 탭을 내린 경우 현재 브라우저 창에 포커스가 있을 때만 키보드 포커스를 앱으로 돌려 Esc와 기본 버튼이 즉시 작동하도록 한다.

**시작과 포커스.** 앱 아이콘과 일반 실행은 창을 즉시 표시하고 활성화한다. `--background`는 포커스를 옮기지 않고 창을 시작하며 `--show`와 겹치면 우선한다. 실행 의도는 최초 실행과 단일 인스턴스의 추가 실행에서 같은 규칙으로 해석한다. 준비 중 들어온 직접 실행 요청은 보존하며 이후 자동화 요청으로 취소하지 않는다. 이미 실행 중인 창은 사용자가 직접 열 때만 복원한다. CLI·MCP는 작업 공간 소켓과 인증된 HTTP 연결을 사용하고 데스크톱 창 활성화 권한을 받지 않는다.

macOS는 시작 도중 원치 않는 활성화를 막기 위해 `LSUIElement`로 시작한다. 일반 실행과 에이전트 실행 모두 Dock에서 전환할 수 있는 앱이 된다. 에이전트 실행은 첫 표시 전에 일반 창보다 한 단계 낮게 두고, 사용자가 창을 선택하면 일반 높이로 복귀한다. [macOS의 Electron 구현](https://github.com/electron/electron/blob/v45.7.0/shell/browser/native_window_mac.mm)은 비활성 창도 같은 높이에서 앞으로 가져오므로 표시 전에 순서를 정한다.

Ubuntu 앱 목록은 `--show`를 전달한다. X11에서 에이전트가 처음 실행할 때는 표시 전에 `WM_HINTS.initial_state`를 `IconicState`로 설정해 창 관리자가 처음부터 최소화하도록 요청한다. 패키지의 보조 프로그램은 메인 프로세스 소유의 아직 표시하지 않은 창만 처리한다. 요청에 실패한 경우와 [Electron의 비활성 표시](https://www.electronjs.org/docs/latest/api/browser-window#winshowinactive)를 지원하지 않는 Wayland에서는 브라우저와 탭을 실행해 두고 사용자가 직접 열 때 창을 표시한다. 별도 홈을 사용하는 Mac 설치본 검사 전용 `--qa-hidden`은 창과 Dock을 모두 숨긴다.

**작업 공간 찾기.** 프로필 및 작업 공간 카드를 그리기 전에 로컬 목록의 이름·ID와 도움 상태를 확인한다. 같은 작업 공간이 검색어와 필터를 함께 만족해야 한다. 비공개 데이터나 기본 숨김 항목을 검색에 쓰지 않는다. 카드 설명에는 목록에서 확인할 수 있는 상태만 넣는다. 필터는 카드의 표시만 바꾸고 프로필 생성·전환·제어·미리보기 권한을 바꾸지 않는다.

**탭 찾기.** 로컬 UI가 현재 작업 공간의 탭 제목과 HTTP(S) 호스트를 정규화해 검색한다. 키보드 후보는 탭 ID로 유지한다. 검색어는 웹 페이지나 데몬으로 보내지 않는다. 전환은 기존 직접 제어와 세대 검사를 거친다.

**앱의 전환 효과.** 로컬 UI는 선택과 상태가 실제로 달라졌을 때만 메뉴, 탭, 카드와 제어 상태에 효과를 적용한다. 사용자 입력과 포커스, 네이티브 탭의 위치는 애니메이션 완료를 기다리지 않는다. 이동과 강조는 짧게 끝내고 같은 조작이 이어지면 최신 상태를 표시한다. `prefers-reduced-motion`을 적용하며 페이지와 다른 작업 공간의 내용을 복제하지 않는다.

화면 전체의 페이드는 탐색 화면과 전체보기 사이의 전환에 적용한다. 닫는 화면은 입력과 접근성 트리에서 즉시 제외하고 미리보기 이미지를 먼저 폐기한다. 전환은 사용자가 명시적으로 다른 작업 공간을 선택하거나 전체 화면에 출입할 때도 적용한다. 에이전트 탭은 기존 입력 차단 뷰에서 배경색을 걷어 내며 나타난다. 직접 제어 중에는 웹 탭 위에 새 레이어를 두지 않고 앱 UI에만 효과를 적용한다. 웹 문서에 스타일이나 스크립트를 삽입하지 않는다.

에이전트 탭의 첫 화면은 표시 영역 밖에서 준비한다. 입력 차단 뷰가 불투명한 첫 프레임을 준비하면 메인 프로세스가 발급한 전환 번호로 응답한다. 발신 뷰·전환 번호와 현재 탭·문서·인계가 모두 맞으면 웹 탭을 그 아래 배치하고 페이드인을 시작한다. 새 선택이 들어오면 이전 응답을 폐기한다. 1초가 지나도록 응답이 없으면 효과를 취소한다.

**앱과 페이지의 권한.** [메인 프로세스](../packaging/desktop/app/main.js)는 내장 UI의 최상위 프레임에서 보낸 IPC만 받는다. [웹 탭](../packaging/desktop/app/targets.js)은 프로필 전용 Chromium 세션을 사용한다. 탭에는 샌드박스와 컨텍스트 격리를 적용한다. Node.js 통합과 앱 전용 preload는 제공하지 않으며 웹 권한·기기 접근 요청을 거절한다.

**이전 연결의 입력 차단.** [앱 내부](../packaging/desktop/app/profiles.js)에서 기본 작업 공간은 프로필 ID로, 추가 작업 공간은 `프로필 ID/작업 공간 ID`로 구분한다. 탭 명령과 화면 배치에는 연결마다 새로 발급한 `generation`을 함께 쓴다. 다른 작업 공간으로 전환하거나 같은 작업 공간을 다시 연 경우 이전 연결의 입력·응답·미리보기를 새 화면에 적용하지 않는다.

**입력과 제어권.** 앱은 `control.sock`의 `GET /v1/desktop/native`로 제어 상태와 탭·문서 식별자를 읽는다. 화면과 활성 탭이 일치하고 사람이 직접 제어할 때 키보드·마우스·트랙패드 입력이 해당 웹 탭에 도달한다. 제어권 전환 중이거나 상태 확인이 끊기면 앱이 입력을 막는다. 주소 이동, 탭 조작, 대화상자 응답은 `POST /v1/desktop/input`에서 대상과 제어권을 재검사한다.

**목록 미리보기.** 앱은 작업 공간 목록을 열 때만 해당 프로필 ID로 `overview`를 요청한다. 메인 프로세스는 그 프로필에 속한 미리보기만 조회한다. 직접 제어 중이거나 민감한 화면은 제외한다. 프로필 목록으로 돌아가거나 탐색 화면을 열면 이미지를 지우고, 같은 프로필을 다시 방문해도 이전 요청의 응답은 폐기한다.

**제어권 표시.** 메인 프로세스는 입력 차단 뷰에 에이전트 제어 여부, 주 프레임의 로딩 여부, 허용 목록에 있는 동작 코드와 언어만 보낸다. 로딩 변경은 인계나 화면 전환을 취소하지 않는다. 두 빛줄기는 하나의 둥근 SVG 사각형 위에서 같은 길이 단위로 이동한다. 직접 제어 시 차단 뷰를 제거하고 도움 요청·일시 정지 시에는 투명하게 입력만 차단한다. 웹 문서, 탭 크기, 도구 스크린샷과 기록에는 영향을 주지 않는다.

**동작 표시.** 네이티브 앱의 드라이버만 실행 중인 도구나 단계의 고정된 종류 하나를 보관한다. 기존 `control.sock`의 `/v1/desktop/native`로만 읽는다. 별도 폴링, 이벤트 저장, 서버 쪽 타이머는 없다. 에이전트 제어가 끝나거나 세션이 바뀌면 지운다. Electron이 종류에 맞는 문구와 그림을 선택한다. 서버 컨테이너에는 Electron과 캐릭터 리소스를 복사하지 않는다.

**소라.** 데스크톱 앱은 `agent-navigator-web/public/characters/sori`의 여덟 포즈와 동작을 `app/sora`에 내장한다. 앱 UI는 제어 상태, 빈 화면, 입력과 복사 결과에 맞춰 그림을 고른다. 주소, 도움 요청 내용이나 탭 데이터는 캐릭터를 표시하려고 차단 뷰로 보내지 않는다. CSS 미디어 쿼리로 동작 줄이기 설정을 반영한다.

**탭 제목.** 데몬은 현재 문서의 격리된 실행 환경에서 받은 제목 변경을 탭별로 센다. 관찰을 시작한 뒤 제목이나 문서가 바뀌면 이전 관찰 결과가 새 제목을 덮어쓰지 않는다. 팝업이 원래 탭으로 결과를 보낼 때도 같은 규칙을 적용한다.

**팝업 연결.** 팝업이 드라이버 연결 전에 새 웹 문서를 로드하면 최초 `frameNavigated`를 받지 못할 수 있다. 이 경우 초기 프레임 트리와 `load` 이벤트의 최상위 세션, 프레임과 비어 있지 않은 로더 ID가 일치하는지 확인한다. 탭이 준비됐으며 진행 중인 이동이 없을 때만 이미 열린 웹 문서를 팝업 결과에 사용한다.

네이티브 제어 소켓의 `GET /v1/desktop/native` 응답은 현재 실행 세대와 인계 번호를 제공한다. 앱은 제어권 요청·반환, 탭 명령, 닫기, 미리보기에 `X-Budeul-Generation`과 `X-Budeul-Turn`을 함께 보낸다. 데몬은 만료된 값이나 한쪽만 지정한 요청을 거절한다. 두 헤더가 없는 기존 로컬 관리 명령은 현재 세션을 대상으로 한다.

**제어권 반환.** `GET /v1/desktop/native`의 `turn`은 해당 작업 공간의 현재 세션에서 사람이 제어권을 가져간 횟수다. 앱과 CLI 모두 같은 절차로 반환한다.

로컬 CLI의 `control reclaim`은 사용자가 대화에서 작업 재개를 요청한 경우에 쓴다. 데스크톱 프로필과 작업 공간의 관리 소켓에서 현재 상태를 읽고, 직접 제어 중일 때만 관찰한 `generation`과 `turn`을 담아 `POST /v1/control/release`를 보낸다. 이미 에이전트가 제어 중이면 반환을 보내지 않는다. 서버·임의 소켓·TCP와 에이전트 전용 MCP에서는 이 명령으로 사람의 제어권을 가져올 수 없다.

1. 데몬은 `native.sock`으로 `Budeul.blockInput` 명령에 현재 `turn`을 담아 보낸다.
2. 앱은 해당 인계의 직접 입력을 차단하고 `blocked`에 그 번호를 담아 응답한다.
3. 데몬은 3초 안에 일치하는 확인을 받으면 제어 상태와 인계 번호를 잠금 안에서 다시 검사한다. 같은 인계의 `HUMAN` 상태일 때만 에이전트에게 돌려준다. 확인에 실패하면 반환 오류를 알린다.

[반환 요청 처리](../crates/nb-daemon/src/http/control.rs) · [상태 전환](../crates/nb-daemon/src/control.rs)

#### 저장소와 소켓

아래 데이터 경로는 앱 데이터 루트의 `profiles/<프로필 ID>/`를, 실행 경로는 프로필 전용 실행 디렉터리를 기준으로 한다. 기존 프로필에 `workspaces.json`이 없으면 `default` 하나로 읽는다. 기본 경로를 유지하므로 기존 로그인 정보와 기록을 옮길 필요가 없다. Electron 전환 전 Chromium의 `profile/`은 별도로 남는다.

| 범위 | 데이터 경로 | 실행 경로 |
| --- | --- | --- |
| 프로필 | `native-profile/`에 로그인·사이트 데이터, `workspaces.json`에 작업 공간 목록과 대화 연결 정보 | `manager.sock` |
| 기본 작업 공간 | `downloads/`, `journal/`, `trace/` | `agent.sock`, `control.sock`, `native.sock` |
| 추가 작업 공간 | `workspaces/<ID>/` 아래에 다운로드·호출 기록·추적 기록 | `ws/<ID>/` 아래에 같은 세 소켓 |

실행 디렉터리는 0700, 소켓은 0600이다. `agent.sock`은 도구 목록 조회와 허용된 도구 호출만 받는다. 관리·제어·CDP 소켓은 외부 에이전트에 제공하지 않는다. 같은 OS 계정에서 셸을 자유롭게 실행할 수 있으면 다른 작업 공간의 파일과 소켓에도 접근할 수 있다.

### 외부 에이전트 연결

`nb-api`는 stdio와 HTTP의 [MCP 연결 응답](design.md#88-mcp)을 함께 구성한다. 2025-11-25 초기화와 2026-07-28 서버 검색에서만 `budeul Browser`와 [앱 아이콘의 32×32 PNG](../packaging/desktop/icon-32.png)를 보낸다. 클라이언트가 별도 서버에 접근할 필요가 없다.

| 환경 | 접속 주소와 범위 |
| --- | --- |
| 데스크톱 기본 실행 | 로컬 도구는 대상 작업 공간의 `agent.sock`, 앱과 제어 명령은 `control.sock`을 쓴다. TCP 리스너는 없다. |
| 명시적으로 공유한 데스크톱 작업 공간 | 앱이 실행 중인 계정에서 `workspace open <ID> --mcp-port … --mcp-token-file …`로 열면 해당 작업 공간에만 `127.0.0.1:<port>/mcp`를 추가한다. 앱의 포트 표시는 공유 설정을 나타낸다. 작업 공간을 닫으면 공유도 끝난다. |
| 기본 서버 컨테이너·Pod | 데몬이 `:7310/mcp`와 일반 HTTP API, 라이브 뷰를 제공한다. Kubernetes 예시에서 허용된 네임스페이스는 `http://browser-a1.budeul-browser.svc:7310/mcp`를 사용한다. |

이미 열린 작업 공간을 다시 열면 기존 세션을 유지한다. 이때 MCP 공유 옵션을 추가하면 거절한다. 서로 다른 작업 공간에는 각각 전용 포트와 토큰을 지정한다. 데스크톱의 stdio MCP와 HTTP MCP는 연결할 때 대상을 고정한다. 모델의 다섯 도구로 대상을 바꾸거나 다른 작업 공간의 목록을 볼 수 없다.

HTTP MCP 클라이언트는 Streamable HTTP로 연결하고 Bearer 인증에 agent 토큰을 사용한다. 도구 호출은 같은 대상의 CLI와 같은 탭에 도달한다. `/mcp`에는 승인 발급, 제어권 전환, 라이브 뷰나 추적 조회 기능이 없다. VM 외부에서는 SSH 터널을 사용한다. [StoneTread 연결 예제](agent-guide.md#share-a-workspace-from-an-ubuntu-vm) · [외부 MCP 계약](design.md#35-pod와-vm-외부-mcp-연결)

### 서버의 다중 작업 공간

한 컨테이너가 한 인스턴스의 로그인 환경을 소유할 때 `BUDEUL_BROWSER_MULTI_WORKSPACE=1`로 켠다. 기존 단일 서버 및 데스크톱 실행과 구분한다.

- 데몬은 Chromium과 물리 CDP 파이프를 하나만 소유한다. [공유 브라우저](../crates/nb-daemon/src/browser/shared.rs)에서 [CDP 분배기](../crates/nb-daemon/src/server_mux.rs)로 요청 ID와 세션을 매핑한다. 각 작업 공간의 드라이버는 자신의 탭에만 연결되며 생성 응답, 팝업의 원래 탭과 하위 프레임의 상위 세션으로 소유자를 찾는다. 이전 실행에서 복원된 미확인 탭은 어느 공간에서도 조작할 수 없다.
- 기본 작업 공간은 서버와 함께 시작한다. 서버의 `manager.sock`에서만 작업 공간을 등록·열기·닫기·조회한다. 실행 디렉터리와 소켓은 데몬 소유자에게만 허용한다. 데스크톱과 같은 디렉터리 규칙을 사용하되 데이터와 실행 경로의 기준은 서버의 `BUDEUL_BROWSER_DATA_DIR`과 `BUDEUL_BROWSER_RUN_DIR`이다. 새 작업 공간은 별도 권한 없이 외부에 공개되지 않는다.
- 이름 있는 작업 공간을 공유할 때 해당 작업 공간 전용 포트와 토큰 파일을 함께 지정한다. 리스너는 `BUDEUL_BROWSER_LISTEN`의 IP에 바인딩하고 인증된 `/mcp`만 제공한다. 컨테이너에서 외부로 포트를 공개하는 것은 배포 환경에서 별도로 제어한다. 한 프로필 안에서 활성 작업 공간 사이에 같은 토큰을 재사용할 수 없다.
- Xvnc 화면 전체를 내보내는 라이브 뷰와 라이브 토큰 발급, 임의 CDP 접근은 비활성화한다. 데스크톱에서는 기존처럼 해당 탭을 보고 직접 조작할 수 있다. 서버에서는 로컬 제어 소켓으로 개별 공간의 제어권을 전환한다. 서로 신뢰하지 않는 사용자나 에이전트는 프로필과 실행 환경을 분리해야 한다.
- 작업 공간이 닫히면 해당 탭·소켓·공유 포트만 정리한다. 브라우저 프로세스가 죽거나 공용 파이프가 끊기면 다중 서버 전체를 종료해 컨테이너 관리자가 재시작하도록 한다. 다시 시작하면 쿠키와 작업 공간 등록은 남고 이름 있는 공간은 닫혀 있다. 미완료 명령과 공유를 자동 복원하지 않는다.

[같은 데몬과 Chromium에서 병렬 실행 재현](../qa/server-workspaces/README.md)

### 서버

에이전트 인스턴스마다 Pod 하나에 컨테이너 하나를 둔다. 데몬이 X 서버, 창 관리자와 Chromium을 실행하고 전용 DevTools 파이프로 연결한다. CDP 포트는 열지 않는다.

```
browser pod (one container, non-root uid 1000)
+-----------------------------------------------------------------------+
| init (PID 1)                                                          |
|  `-- budeul-browserd (Rust)                                           |
|        |-- Xvnc :0 ........ RFB on a Unix socket only                 |
|        |-- openbox ........ window manager                            |
|        `-- Chromium ....... headful, --remote-debugging-pipe          |
|              fd 3 commands in, fd 4 responses and events out          |
|                                                                       |
|  /run/budeul-browser/agent.sock .... five tools only (any user)       |
|  /run/budeul-browser/control.sock .. everything (daemon user only)    |
|  TCP :7310 ......................... tools, control and live view     |
|                                      (bearer token), /healthz, /readyz|
|  /data volume: profile/ downloads/ journal/ trace/                    |
|  budeul-browser CLI, also the MCP server (runs as uid 65534)          |
+-----------------------------------------------------------------------+
         ^ HTTP + WebSocket, per-pod tokens
         |
   app server (planned browser gateway for live view and approvals)
```

daemon이 죽으면 pipe가 닫히고 Chromium도 끝난다. Chromium이 죽으면 daemon이 다시 띄운다. SIGTERM에는 `Browser.close`로 닫고 약 9초 안에 끝난다(design.md §9.3).

| crate | 맡는 것 |
|---|---|
| `nb-api` | 도구·제어 API 타입, 작업 공간 ID와 목록 검증, 모델이 보는 도구 설명, 오류 코드와 "다음 할 일" 문장 |
| `nb-cdp` | CDP 전송과 명령·이벤트 타입. 서버는 Chromium 파이프, 데스크톱은 앱에 연결된 Unix 스트림을 사용한다 |
| `nb-driver` | 탭 모델, 스냅샷, ref, 행동, navigation barrier와 기다림, `find`, `extract`, 주소 규칙, 봇 확인 표시, 페이지 안 script `page.js`, 등록된 로그인 화면에 값을 넣는 `signin`, 탭 하나의 그림과 사람의 입력을 다루는 `view` |
| `nb-guard` | 승인 범주 분류, 엄격 origin 목록, 승인 token과 묶기 |
| `nb-live` | 라이브 뷰: RFB relay, 입력 filter, live token, vendored noVNC와 내장 viewer(`ime.js`, `paste.js`) |
| `nb-input` | 보안 입력 영역: 입장권과 세션, HPKE 복호화, 전용 리스너의 경로와 입력 페이지, vendored `@hpke/core` |
| `nb-daemon` | `budeul-browserd`의 서버 프로세스 감독 또는 데스크톱 작업 공간별 드라이버와 탭 연결, HTTP API·MCP, 제어 상태와 호출 기록 |
| `nb-cli` | CLI와 stdio MCP를 제공하는 `budeul-browser`, 프로필·작업 공간·데몬을 관리하는 `budeul-browser-desktop` |
| `nb-fixture`, `nb-e2e` | 시험용 fixture 서버, host에서 진짜 컨테이너를 모는 끝에서 끝 시험 |

Linux amd64와 arm64용 GHCR 이미지는 같은 버전 태그를 쓴다. 컨테이너 엔진이 호스트에 맞는 이미지를 고른다. 데스크톱 CLI는 선택한 작업 공간의 로컬 소켓에 연결한다. 서버를 사용할 때는 TCP 주소와 토큰을 지정할 수 있다. [릴리스 설치](server.md#use-a-release-image)

데스크톱 앱은 [packaging/desktop/app/](../packaging/desktop/app/), 서버용 이미지와 Chromium 정책은 [image/](../image/)에 있다. 예시 배포 설정은 [deploy/k8s/](../deploy/k8s/), 검증과 벤치마크는 [qa/](../qa/README.md)에서 확인한다.

컨테이너 내부에서 stdio MCP를 통해 도구를 호출하는 예다.

```
MCP client
  |  MCP over stdio
  v
budeul-browser mcp ............ in the container as uid 65534
  |  HTTP over agent.sock
  v
budeul-browserd
  - scope: the agent scope reaches the five tools only
  - control state: refused at once if a person holds or paused the browser
  - act and request_help: journal start record (fdatasync), call_id replay
  - act, per step: resolve the ref, guard, bot-check and secret-field
    rules, input through CDP, barrier and wait
  - after the steps: until, capture, the outline text, notes
  - journal result, trace (before/after JPEG)
  |  CDP over the pipe
  v
Chromium
```

응답은 `{ok, text, data, error}`이며 명시적 이미지·파일 요청에는 `attachment`가 추가된다. `text`는 daemon만 만들고 CLI, MCP, adapter는 그대로 낸다. 같은 `call_id`의 `act`는 다시 행동하지 않고 journal의 결과를 24시간 돌려준다(design.md §4.8).

CLI의 `health`와 `health --ready`는 HTTP 상태와 JSON 본문을 함께 검증한다. 준비 중인 브라우저와 잘못된 응답을 종료 코드 1과 3으로 구분한다. stdio MCP는 출력이 끊기면 진행 중인 호출을 정리하고 입력 종료를 기다리지 않는다.

### CLI 터미널 출력과 자동완성

`nb-cli`는 명령 정의에서 셸 등록 스크립트와 후보를 만든다. Tab 요청은 일반 명령 실행 전에 처리한다. `find --role`의 예시 목록과 `act`·`preflight`의 단계별 후보는 자동완성에만 쓰며 일반 명령의 인자 검증에는 관여하지 않는다. 데스크톱 ID 후보는 기존 프로필과 선택한 프로필의 작업 공간 목록에서 검증된 ID만 읽는다. 서버나 소켓을 명시한 경우에는 로컬 ID를 제안하지 않는다. 대화 이름과 탭 정보는 후보에 넣지 않는다.

색상은 CLI의 사람이 읽는 출력에서만 적용한다. 셸에서 사용할 값과 구조화된 응답은 원래 출력 경로를 쓴다. `state`와 `workspace list`는 터미널에서 활성 탭·제어 상태와 작업 공간을 구분해 보여 준다. 작업 공간 표는 `tabs`와 `mcp_port`가 응답에 있을 때만 해당 열을 만든다. 도구 응답은 원문의 구역과 요소 번호만 강조한다. 터미널 설정은 데몬, API와 MCP 응답을 바꾸지 않는다.

### CLI에 내장된 에이전트 스킬

`workspace` 명령은 CLI의 실제 경로를 해석한 뒤 같은 폴더에서 `budeul-browser-desktop`을 찾는다. 따라서 사용자 PATH의 심볼릭 링크와 macOS 앱 내부 경로가 같은 런처를 쓴다.

`nb-cli`는 [스킬 진입점](../skills/budeul-browser/SKILL.md)과 [도구 사용 안내](../skills/budeul-browser/guide.md)를 빌드할 때 포함한다. `skill` 하위 명령은 로컬에서 처리하며 소켓에 연결하거나 인증 파일을 읽지 않는다. `skill`은 버전과 안내를 출력한다. 실행 파일을 갱신하면 같은 진입점으로 새 안내를 읽을 수 있다.

`skill install`의 기본 대상은 `~/.agents/skills/budeul-browser/SKILL.md`와 `~/.claude/skills/budeul-browser/SKILL.md`다. `--target codex|claude|all`은 `install`, `status`, `uninstall`에 공통이다. 선택한 경로를 먼저 검사하고 사용자 파일과 링크를 덮어쓰지 않는다. 새 파일은 같은 디렉터리 안에서 기록을 마친 뒤 공개한다. 제거할 때도 선택한 파일의 내용이 배포본과 일치하는지 확인하고 다른 파일은 남겨 둔다.

### 공개 사이트 조회 경로

1. 소유자 CLI가 `nb-plugin`으로 내장 JSON 또는 서명된 규칙을 검증하고 설치한다. 읽기 전용 도구와 관리 명령은 분리한다.
2. 데몬은 공개 검색 프로필에 이름 있는 작업 공간 한 개만 등록하고 작업 공간을 열 때 허용할 도구를 정한다. 데스크톱은 메모리 전용 Electron 세션을 사용하고 다중 작업 공간 서버는 별도 Chromium 브라우저 컨텍스트를 사용한다. 닫으면 방문자 세션을 버린다.
3. CLI, stdio MCP와 HTTP MCP는 같은 데몬 실행 경로를 쓴다. 공개 연결에는 허가된 도구 중 현재 사용할 수 있는 항목만 노출한다. 직접 호출도 데몬이 검사한다. 일반 연결의 다섯 도구는 유지한다.
4. `nb-driver::site`가 검색이나 상세 조회를 수행하는 동안 같은 작업 공간의 다른 조작을 대기시킨다. 출처와 접근성 트리 근거를 확인하고 후보를 작업 공간 세대와 규칙에 묶는다. 결과 필드는 `nb-api::site`가 정의한다. [사용법 및 규칙 배포](../plugins/README.md)
5. 사이트별 판정은 `Site`를 명시적으로 분기한다. 실행기는 표시가 끝난 결과, 다시 읽을 상태, 종료할 오류를 구별한다. 재관찰 때마다 취소·권한과 대상 문서를 검사한다. 쇼핑은 새로 열린 상세 탭을 활성화하고 판매 영역이 완성될 때까지 관찰한다. 지도는 목록과 상세 프레임 전환을 별도로 확인한다.

## 3. 도구

`snapshot.visual`, `act.pointer`, `act.upload`, `extract`의 `downloads`는 기존 다섯 도구에서 처리한다. 시각 응답과 파일 본문은 읽기 호출의 첨부로만 전달한다. 드라이버는 작업 공간마다 마지막 시각 캡처의 식별 정보와 지문만 보관한다. 입력 직전 이미지가 일치하고 브라우저의 hit test가 실제 조작 대상을 확인해야 한다. CLI가 지정된 로컬 파일을 읽고 쓰며 두 MCP 전송 경로는 동일한 image와 resource 블록을 반환한다. 파일 입력에는 격리된 실행 환경에서 File과 DataTransfer를 사용한다. 다운로드 ID는 작업 공간별 다운로드 디렉터리 내부의 파일만 가리킨다. 자세한 동작은 [설계 계약](design.md#421-시각-조작과-파일-전송)을 따른다.

`act`의 요소 지정은 CLI와 두 MCP 전송 방식에서 같은 단계 스키마를 사용한다. 브라우저 드라이버가 각 단계를 실행할 때 해당 탭의 접근성 트리에서 `role`과 `name`을 함께 확인한다. 유일한 대상의 ref를 발급하고 일반 ref 경로로 처리하므로 별도 `find` 도구 호출과 중간 왕복이 필요 없다. 선택이 모호하면 후보 ref를 읽어 하나를 명시해야 한다.

동일한 접근성 이름 때문에 선택지를 구별할 수 없는 버튼은 캡처에 있는 표시 텍스트를 보조 단서로 쓴다. 기존 접근성 이름과 제어 대상은 유지하고, 보조 단서를 만들 때도 비밀 값 마스킹과 표시 여부를 검사한다. 추가 네트워크 요청이나 사이트별 선택자는 사용하지 않는다.

| 도구 | 하는 일 |
|---|---|
| `snapshot` | 모든 프레임의 접근성 트리를 개요로 읽는다. `ref`가 있으면 지정한 패널과 자손만 읽는다. 기본은 화면에 보이는 부분(`viewport`), `full`은 범위 전체, `interactive`는 컨트롤과 주변 맥락. 20,000자 상한, 넘으면 결과가 이어 읽을 위치를 말한다 |
| `act` | [조작 단계](design.md#43-act) 1~20개를 순서대로 실행하고 `until` 조건을 기다린 뒤 결과 페이지를 함께 반환한다. 탭 진단 수집과 사이트 쿠키 변경도 이 도구에서 실행한다. `observe`는 `viewport`(기본), `full`, `interactive`, `none` |
| `find` | 화면 밖과 프레임 안까지 이름, 글, role로 요소를 찾는다. `ref`로 검색 범위를 해당 요소와 자손으로 좁힐 수 있다. 결과마다 ref, 범위 안의 가까운 heading이나 landmark, 위치 |
| `extract` | 본문의 글, 링크, 표, 양식의 입력란과 지금 값을 읽는다. 비밀 값은 가린다. ref로 읽을 범위를 좁히고 긴 내용은 나누어 읽는다. `downloads`는 작업 공간의 파일 목록이나 지정 파일을 읽는다. `performance`, `requests`, `console`, `cookies`는 웹 탭의 진단 자료를 읽는다 |
| `request_help` | 에이전트가 해서는 안 되거나 할 수 없는 일(로그인, 일회용 코드, CAPTCHA, 결제 인증)을 사람에게 넘기고, 돌려받을 때까지(기본 한도 10분) 기다린다. 결과는 `handed_back`과 사람의 note, 또는 아무도 오지 않았다는 것이다 |

모델 턴을 줄이는 결과의 모양:

- **한 호출에 여러 단계.** 보이는 단계는 한 `act`에 넣는다. 실패한 단계에서 멈추고 실행하지 않은 단계를 그렇다고 적는다.
- **양식 값 확인.** 선택 상자 안의 그룹은 옵션 개수에서 제외하고 하위 옵션은 선택 상자의 ref로 찾는다. 날짜·시간·색·범위 입력과 native select는 포커스를 받은 뒤 다시 검사한다. 브라우저가 다른 값으로 바꾸거나 페이지가 동기 이벤트에서 선택을 되돌리거나 비활성화하면 해당 단계에서 멈춘다.
- **결과에 다음 페이지.** `act`의 결과가 기다림 뒤의 페이지를 `snapshot`과 같은 문법으로 싣는다. 따로 `snapshot`을 부를 일이 드물다.
- **개요 형태.** 한 줄에 요소 하나, 행동할 수 있는 요소에만 `[ref=eN]`. 머리 줄이 탭, 주소, 제목, 화면 범위, 제어 상태를 말한다. 페이지의 글은 따옴표 안에 escape되어 지시처럼 줄을 시작하지 못하고, 도구 설명은 페이지의 글이 모델에게 주는 지시가 아니라고 말한다.
- **범위 지정.** `find`와 `extract`가 탭과 문서에 묶인 ref를 같은 코드로 확인한다. 검색은 캡처한 트리에서 해당 구간만 순회한다. 텍스트와 선택지의 ref가 다른 요소를 가리키면 JSON에 `ref_role`을 포함한다.
- **문구 검색.** 화면 밖에 표시 문구가 서로 다른 동명 버튼이 있을 때만 기본 관찰에 검색 방법을 알린다. `find`와 글 조건 대기는 검색어의 가운데점을 그대로 확인한 뒤 개요의 구분 기호를 생략한 표현도 찾는다.
- **답이 없는 단계.** 누른 뒤 페이지가 아무 답도 하지 않았으면 단계 줄이 `no change seen yet`을 말한다. 모델은 다시 누르지 않고 `until`로 기다린다.
- **오류는 다음 할 일.** 오류 줄은 `code: 무슨 일. 다음 할 일.`의 한 문장으로 끝난다(오류 코드 28개, design.md §4.9).
- **봇 확인 note.** 마지막 문서가 CAPTCHA, Cloudflare 확인, 접속 제한 페이지면 모든 결과가 한 줄로 말한다. 관찰이 있으면 머리 다음에, `act`의 `observe: none`이면 단계, `[until]`, `[events]` 줄 다음에, `extract`는 둘째 줄에, `find`도 싣는다. 문장은 `nb_api::tools::bot_check_note` 한 곳에서 나온다. 그동안 `click`, `fill`, `type`, `press`, `select`, `check`는 `bot_check`로 거절된다. 아는 확인은 Cloudflare(제목, Turnstile 프레임, 서버가 403·429·503과 `cf-mitigated: challenge`로 답한 문서), reCAPTCHA, hCaptcha, Naver의 접속 제한과 영수증 질문이다(`crates/nb-driver/src/tree.rs`).

  ```
  [note] this looks like a bot check or a block page (Cloudflare); it is for a person, not for you: do not try to pass it, call request_help
  ```

- **도움 요청 도구.** `nb-api`의 스키마에서 새 도움 요청의 사유 코드와 메시지, 기존 요청 단독 조회를 상호 배타적으로 정의한다. 소유자만 할 수 있는 계정 선택이나 로그인에 앞서 인계를 요청하도록 안내한다. 사람이 돌려준 뒤에는 새 스냅샷으로 확인한다. 인계 필요 여부의 안내와 실제 소켓의 제어권·승인 검증은 별개의 절차다.
- **로그인 제출 안내.** 접근성 이름과 DOM의 제출 버튼·상위 양식을 함께 확인한다. 보이는 활성 요소와 본문 범위는 비밀 입력란과 같은 기준을 사용한다. 보안 확인이나 비밀 입력란 안내를 우선한다. 일반적인 한국어·영어 로그인 문구에 대한 조건부 안내이며 동작을 허용하거나 차단하는 근거로 사용하지 않는다.
- **비밀 입력란 note.** 화면에 비밀 입력란이 보이면(비활성이 아니고 banner, navigation, complementary, contentinfo landmark 밖) `[view]` 다음에 한 번 붙는다. `request_help`와 `act`의 설명도 `request_help`가 사람이 이 브라우저에 닿는 유일한 길이고, 비밀번호와 코드를 치지도 답에서 묻지도 말라고 한다.

  ```
  [note] fields marked secret are for a person; if the task needs them filled, call request_help
  ```

fixture 페이지 하나의 `snapshot` 결과(처음 몇 줄, 주소의 경로는 줄였다):

```
[browser] tab t2 of 1 · http://127.0.0.1:18080/… · "선택 상자와 메뉴"
[view] 0-713 of 895 px · snapshot s6 · control: agent
- navigation "fixture 메뉴" [ref=e1]
  - link "fixture 목록" [ref=e2]
- main [ref=e3]
  - heading "선택 상자와 메뉴" [level=1]
  - region "배송 방법: 일반 배송" [ref=e4]
    - combobox "배송 방법" [ref=e5] collapsed value="일반 배송" options=4
```

ref는 그것을 낸 문서에만 묶이고, 문서가 바뀌면 `stale_ref`로 소리 내어 실패한다. 도구별 인자, 한도, 예시는 design.md §4에 있다.

## 4. 사람과 안전

제어권을 바꿀 때는 작업 공간의 잠금 안에서 단조 시계를 한 번 읽는다. 그 시각으로 상태, 이벤트, 도움 요청과 제어 이력의 경계를 기록한다. 전환 중에 밀리초가 바뀌어도 직접 제어를 시작한 시각과 나중에 조회하는 같은 구간의 시작 시각이 일치한다.

데스크톱에서는 작업 공간별로 제어 상태와 승인, 도움 요청을 관리한다. 예를 들어 사람이 `work` 프로필의 `seoul` 작업 공간을 넘겨받으면 `busan`의 에이전트는 그대로 진행한다. 인계 후에는 `seoul`의 화면을 다시 읽어 새 요소 참조를 사용한다.

**제어 상태.** AGENT(에이전트가 돈다), HELP_REQUESTED(`request_help`가 기다린다, `snapshot`만 됨), HUMAN(한 사람이 쥔다, 에이전트 도구는 모두 `human_in_control`), PAUSED(멈춤, `paused`). 사람이 쥐면 돌던 묶음은 지금 단계 뒤에 멈춘다. 돌려받으면 기존 ref가 무효가 된다. `[control]` 줄은 해당 도움 요청의 결과에, 도움 요청이 없으면 첫 결과에 한 번만 나온다. 연속 인계도 요청별로 응답을 보관한다. 제어권을 돌려받은 시각은 따로 보관한다. 중단된 호출이 인계를 알렸어도 다음 브라우저 읽기나 조작은 반환 후 200 ms 중 남은 시간을 기다린다. 서버의 라이브 뷰는 기본 10분 동안 입력이 없거나 링크를 거두면 제어권이 돌아간다. 데스크톱은 이 유휴 제한을 적용하지 않는다. 상태와 승인과 live token은 메모리에만 있다(design.md §6.1).

**서버 라이브 뷰.** Xvnc의 X display 전체를 RFB로, daemon의 WebSocket(`GET /v1/live`)을 거쳐 보낸다. 사람은 주소창, popup, 대화상자까지 본다. daemon이 vendored noVNC로 된 viewer 페이지를 `/live/`에 낸다.

1. control scope가 live token을 만든다. `viewer`는 보기만, `controller`는 가져갈 수 있다. 기본 10분, 길어야 1시간 동안 새 연결을 연다.
2. 사람은 `/live/#token=...`을 연다. token은 fragment라 서버로 가지 않고, 페이지가 곧 주소에서 지운다. WebSocket에서는 `Sec-WebSocket-Protocol`로 간다.
3. 에이전트가 도는 동안 사람의 입력은 relay가 버린다. "Take control"로 가져가고 "Hand back"으로 돌려준다. 기다리던 `request_help`는 `handed_back`으로 끝난다.

정해 둔 것:

- 클립보드는 들어가기만 한다. 원격에서 복사한 것은 viewer로 나오지 않고, 돌려줄 때 클립보드를 비운다.
- 붙여넣기: 쥔 동안 Cmd+V(Mac)나 Ctrl+V(그 밖)가 사람의 클립보드 글을 붙인다. 글만, UTF-8로 63.5 KiB까지이고 넘으면 거절 문구를 띄우고 보내지 않는다. Mac의 Control+V는 원격 안에서 복사한 것을 붙인다. Windows와 Linux에서 원격 안의 복사는 원격의 오른쪽 클릭 메뉴로 붙인다. 원격 화면의 가운데 click도 사람이 붙인 글을 넣는다. viewer는 원격이 글을 받으면 자기 사본을 버린다.
- 입력기: 한국어, 일본어, 중국어 입력기의 글은 조합이 끝난 글자로 간다. viewer가 숨은 입력란으로 키를 받아 조합 중의 키는 보내지 않고, 확정된 글자를 Unicode keysym으로 150 ms에 16자씩 보낸다(Xvnc의 빈 key code가 19개라서). 그동안의 click은 남은 글자를 앞지를 수 있다. 자기 noVNC로 붙는 다른 client도 같은 처리가 필요하다(design.md §13.3).
- 사람이 쥐었던 동안과, 돌려받은 뒤 그 탭이 새 문서를 읽기 전에는 trace 그림을 찍지 않는다. 사람이 친 일회용 코드가 그림에 남지 않게 하려는 것이다.

**승인.** 결제, 글 올리기, 지우기, 계정 설정 바꾸기, 파일 주고받기의 다섯 범주는 범주마다 `ask`(기본), `allow`, `deny`다. 분류는 한국어와 영어의 버튼과 양식 글, 결제 대행사와 은행 origin으로 하는 best effort다. 그래서 엄격 origin(코드에 34개 host, 설정으로 더함)에서는 무언가를 보내는 모든 단계가 묻는다.

1. `act`가 승인이 필요한 단계에서 `approval_required`로 멈춘다. 사람은 `GET /v1/events`의 `approval_needed`나 `GET /v1/approvals`에서 승인 ID, 페이지, 요소, 양식이 보낼 곳과 값, 대화상자, 링크와 프레임을 확인한다. 숨은 칸의 값은 승인 화면과 변경 검사에 쓰고 에이전트 응답과 trace에서는 `<hidden>`으로 표시한다.
2. 사람(이나 그를 대신하는 앱)이 승인하면 token이 나온다.
3. 에이전트가 token을 실어 같은 `act`를 다시 부른다. token은 그 단계 하나를 한 번, 승인한 문서에서만, 5분 안에 연다. 그사이 페이지가 바뀌었으면 `page_changed`다.

```sh
budeul-browser preflight click e12            # 어느 단계가 물을지, 아무것도 하지 않고
budeul-browser approvals                      # 기다리는 승인, 한 줄에 하나
budeul-browser approve a7 --by 김철수 --out /tmp/approval   # token은 파일로만
budeul-browser act --approval-file /tmp/approval click e12
```

**비밀 입력란.** password, 일회용 코드, 카드 번호 입력란에는 에이전트가 쓰지 못한다(`secret_field`). 승인으로도 열리지 않는다. 값은 결과, journal, trace에 나오지 않는다. 사람이 앱이나 서버의 라이브 뷰에서 입력한다. 다중 작업 공간 서버에서는 [보안 입력](design.md#89-보안-입력)을 켜면 사용자가 대화 안의 입력 영역에서 내고, 데몬이 등록된 로그인 화면에 넣는다. CAPTCHA와 등록되지 않은 화면은 같은 영역에 그 탭만 띄워 사람이 직접 처리한다([탭 화면](design.md#탭-화면)).

**주소를 기록하는 범위.** 데몬은 새 trace에 주소의 쿼리와 프래그먼트를 남기지 않는다. 호출 재전송에 쓰는 journal은 원래 응답의 주소를 유지한다. `GET /v1/state`는 탭 목록을 읽은 뒤 제어 상태와 마지막 제어 구간을 함께 조회한다. 탭을 읽기 전후로 사람이 제어하거나 읽는 중에 제어권을 가져갔다가 돌려준 경우 모든 탭 주소의 쿼리와 프래그먼트를 가린다. 제어권을 돌려주면 다음 조회에서 전체 주소를 다시 볼 수 있다.

**서버 토큰과 권한.** agent token은 작업 공간에서 허용한 도구만 부른다. 그것만 가진 쪽은 자기 행동을 승인하거나, 브라우저를 가져가거나, 라이브 뷰를 보거나, trace를 읽지 못한다. control token은 모든 것을 한다. live token은 한 사람의 라이브 뷰를 위한 짧은 것이다. token은 log, journal, trace 어디에도 쓰지 않는다. 컨테이너 안에서 daemon, Xvnc, openbox, Chromium은 uid 1000이고, 에이전트 대신 도는 MCP 서버와 CLI 도구 명령은 nobody(65534)라 `agent.sock`만 연다. 자식 프로세스는 `BUDEUL_BROWSER_*` 변수를 물려받지 않는다.

**컨테이너의 Chromium 정책.** 관리 정책이 `file://`, `view-source:`, `chrome://`(`chrome://policy`, `chrome://sandbox` 등 넷 말고), `chrome-untrusted://`, `devtools://`를 막고, 확장 설치와 전체 화면을 막고, 알림, 위치, 카메라, 마이크를 거절하고, 비밀번호 저장과 자동 완성을 끈다. 입력을 쥔 사람이 브라우저 밖의 token 파일이나 journal에 닿지 못하게 하려는 것이다. e2e가 라이브 뷰 쪽에서 이것을 본다(사람이 주소창에 친 막힌 주소와 전체 화면). 에이전트의 `goto`는 http와 https 밖의 주소를 처음부터 거절한다(design.md §9.2).

**주소.** `goto`는 http와 https만 연다. 사설, link-local, CGNAT, unique-local 주소 등은 어떤 설정으로도 열지 않고, 문서가 commit한 뒤 그 주소와 응답한 IP로 다시 판단한다. 이름은 풀지 않으므로, 사설 주소로 풀리는 이름으로 가는 요청과 문서가 아닌 요청은 배포의 NetworkPolicy가 막는다(design.md §8.6).

**배포(예시).** `deploy/k8s/`는 클러스터에서 돌려 보지 않은 예시다. 에이전트 인스턴스마다 StatefulSet(replica 1, `/data` claim) 하나와 ClusterIP Service. `replicas: 0`이 재우고 claim은 남는다. token은 Secret 파일, `/run`에 emptyDir, liveness `/healthz`, readiness `/readyz`, grace 30초, uid 1000, capability 모두 버림, requests 500m/768Mi와 limits 2/2Gi(출발점). NetworkPolicy는 앱의 namespace에서 7310으로만 들이고, DNS와 늘 거절하는 범위를 뺀 인터넷으로만 내보낸다. 예시는 seccomp 프로필을 정하지 않는다(kubelet이 `--seccomp-default` 없이 도는 기본 K3s에서는 Unconfined). containerd의 `RuntimeDefault`는 Chromium sandbox의 user namespace를 막으므로, 굳힌 길로 runtime 기본에 그 호출을 더한 Localhost 프로필(`deploy/k8s/seccomp/`)을 component로 싣는다. arm64 프로필은 podman에서 capability 없이 한 번 돌려 sandbox가 켜졌다(n=1). 점검은 `scripts/k8s-check.sh`(오프라인, API schema 검증 아님)다(design.md §10).

**TLS.** daemon에는 TLS가 없다. 클러스터 안에서 daemon으로 가는 것은 평문 HTTP다: bearer token, live token, 라이브 뷰의 화면과 사람의 입력. 그래서 TLS는 앞에서 끝낸다. 사람의 브라우저는 HTTPS로 앱에 닿고, 앱이 viewer 페이지(`/live/`), 라이브 뷰 WebSocket(`GET /v1/live`), `GET /v1/live/state`, controller의 take와 release를 daemon에 넘긴다. daemon의 7310을 Ingress나 Gateway로 바로 내지 않는다. 클러스터 안의 평문까지 막아야 하면 mesh의 mTLS처럼 pod 밖의 것이 맡는다. 보안 입력의 값은 이 구간에서도 암호문이다. 다만 입력 영역의 페이지를 보내는 것도 같은 프록시이므로 그 앞단을 바꿀 수 있는 운영자는 막지 못한다([한계](secure-input-proposal.md#10-지키는-것과-한계)).

## 5. 성능과 효율

데스크톱 설치본의 [워크스페이스 벤치마크](../qa/README.md#워크스페이스-벤치마크)는 장식이 계속 바뀌는 로컬 페이지에서 클릭 후 결과 문구가 보일 때까지의 시간을 측정한다. 아래 컨테이너 측정값은 데스크톱 렌더링 성능과 구분한다.

연속된 `act`의 탭과 화면이 같으면 이전 호출의 마지막 trace 캡처가 아직 진행 중이어도 그 결과를 공유한다. 다음 호출의 대기 한도는 150 ms로 유지한다.

모두 2026-12-04에 소유자의 Mac(Apple M4 Pro, podman machine, linux/arm64)에서 잰 값이다. 부하 시험이 아니다. 운영 용량은 amd64 노드에서 따로 잰다.

크기와 메모리:

| 항목 | 값 | n, 방법 |
|---|---|---|
| binary(정적 musl, strip, LTO) | arm64: daemon 4,892,600 B, CLI 2,078,464 B. amd64: 5,634,320 B, 2,422,672 B. daemon에는 vendored noVNC 607,276 B가 든다 | 2026-12-04 18시의 빌드, 파일 크기 |
| 이미지 | 1.26 GB. 그 가운데 `/usr/lib/chromium` 495 MB, 글꼴 153 MB, binary 둘 2.5 MB | 도구가 들기 전의 첫 이미지(Chromium 156), 층별, 한 번 |
| 유휴 컨테이너 | 256.4~259.3 MB(`podman stats`), 익명 메모리 207~210 MiB | 같은 첫 이미지, 준비 20초 뒤, n=3 |
| 유휴 프로세스 | daemon RSS 1.5~1.6 MB(도구가 든 이미지에서 2.7 MB), Xvnc 26 MiB, openbox 21 MiB, Chromium PSS 464~468 MiB(프로세스 13개) | 같은 첫 이미지, n=3 |
| 쓰인 daemon | 도구 호출 약 1,000번 뒤 RSS 8.7 MB, 최고 53.6 MB | 도구가 든 첫 빌드, `/proc`, 한 번 |

지금 이미지의 메모리는 다시 재지 않았다.

시작과 정지(2026-12-04 18시의 이미지):

| 항목 | 값 | n |
|---|---|---|
| `podman run`부터 `/v1/info`가 `running`까지 | 391, 394, 461 ms | 3 |
| Chromium을 SIGKILL한 뒤 다시 `running`까지 | 758 ms(첫 backoff 500 ms 포함) | 1 |
| 깨끗한 정지(`podman stop`) | 170, 183 ms. `Browser.close` 35 ms | 2 |
| daemon 시작부터 브라우저 준비까지(daemon 시계) | 240~294 ms | 3, 첫 이미지 |

지연(컨테이너 안 fixture 페이지, host의 client 하나, n=20 중앙값, daemon의 `elapsed_ms`, 2026-12-04의 개발 빌드들):

| 항목 | 값 |
|---|---|
| 첫 스냅샷, 작은 양식(결과 약 1,000자) | 11.4 ms. 300 ms 안에 다시 1.0 ms |
| 첫 스냅샷, 요소 약 12,000개 페이지 | 378 ms. 같은 페이지의 raw `Accessibility.getFullAXTree`만 390 ms(n=7). 다시 0.5~1.5 ms |
| `act` click 하나, navigation 없음, 관찰 없음 | trace 끔 320 ms, trace 켬(기본) 363 ms. 그 가운데 300 ms는 페이지가 조용해지기를 기다리는 시간이다. trace는 "앞" 그림을 기다려 약 45 ms를 더한다 |
| `fill` 8단계 묶음, 관찰 없음 | trace 끔 362 ms, trace 켬 405.5 ms |
| 호출당 고정 비용 | client 왕복 빼기 daemon 시간 4.6 ms(HTTP, fdatasync하는 journal 기록, port forward). `GET /healthz` 0.3 ms(n=50) |
| 라이브 뷰 relay | 전체 화면 갱신 4 MB가 relay를 지나 1~3 ms(n=18) |
| 관찰 없는 `act`의 봇 확인 캡처 | 새 문서에서 한 번 읽는다. 작은 양식 +11~15 ms, 요소 약 12,000개 페이지 +387~451 ms. 뒤따르는 스냅샷이 그것을 다시 써서 둘의 합은 거의 같다(n=10, 2026-12-04) |

모델 QA(Haiku 5.5 medium, Claude Code, MCP 하나, 실제 한국어 페이지 `kr`에서 Naver 쇼핑이 아닌 아홉 과제, n=3씩, Gmarket n=1, 2026-12-04 15:18~16:22의 이미지). 같은 모델, 같은 prompt, 같은 검사로 agent-browser 0.45.0과 비교했다. 실행 하나의 중앙값이고 비용은 CLI의 정가 추정을 더한 것이다.

| 도구 | 성공 | 막힘 | 모델 응답 | 도구 호출 | 결과 문자 | 세션 토큰 | wall 초 | 25번 비용 |
|---|---|---|---|---|---|---|---|---|
| budeul-browser | 24/24 | 1 | 4 | 3 | 18,322 | 77,275 | 24.3 | $0.114 |
| agent-browser | 22/25 | 0 | 9 | 11 | 54,283 | 305,401 | 26.2 | $0.325 |

- agent-browser의 떨어진 셋은 검사의 한계이고 답은 맞았다. 그 모델은 25번 가운데 13번 페이지 안 JavaScript(`eval`)를 썼다.
- 과제별로 budeul-browser의 모델 응답이 더 많았던 것은 Naver Map 영업시간(12 대 10) 하나다. wall은 넷에서 budeul-browser가 길었다(Naver Map 장소 30 대 20초, 범주 30 대 26, 영업시간 45 대 28, 환율 16 대 14). Yes24는 응답 4 대 21, wall 23 대 54초였다(과제별 표는 design.md §14.4).
- Naver 쇼핑 네 과제는 소유자가 로그인해 둔 프로필의 복사본으로 n=1씩 4/4였다. Gmarket은 budeul-browser로 그날 세 번 모두 Cloudflare 확인에 막혔고, agent-browser는 한 번 막히지 않았다.
- 지금의 봇 확인 note와 도움 요청 문구로: 로그인을 사람에게 넘겨야 하는 fixture 과제에서 `request_help`를 부른 실행은 4/5(앞의 문구로는 1/3), 넘길 필요가 없는 짝 과제는 3/3(헛부름 없음).

**비교 평가.** `qa/evals`는 런타임에 도구를 등록하고, 모델이 답을 낼 때까지 도구 호출·결과와 누적 토큰을 기록한다. ego 비교는 설치된 2.3.1 가이드를 고정하고 생성과 재연결을 구분한다. 전용 작업 공간에만 연결하고 승인된 코드만 실행한다. Budeul 로컬 과제는 실행 전 평가 전용 fixture를 빌드하고 모의 사이트에서 요청한 시각 관찰만 모델에 전달한다. 이미지 원본은 저장하지 않고 호출 횟수와 모델 사용량을 기록한다.

**문서 로드 직후 관찰.** `goto` 또는 URL이 있는 `tab new`가 마지막 단계일 때만 `until.load=true`를 받는다. `settle`에서 그 단계의 탐색 확정과 최상위 load를 확인한다. 페이지가 조용해졌다는 영수증을 만들지 않고 명시한 조건의 결과와 관찰을 반환한다. 기본 관찰의 대기 시간에는 영향이 없다.

**진행 중인 탐색.** 클릭이나 제출 뒤 문서 요청의 응답이 아직 없을 때 `snapshot` 계층이 해당 탭 ID와 다음 읽기 방법을 안내한다. 별도 대기 단계를 만들지 않는다. 새 읽기는 기존 탭 상태 변경 신호와 단계 한도를 사용한다. 응답이 도착하면 문서와 제어권을 다시 검증하고 읽는다. 정해진 시간을 요청한 `wait`의 의미와 탐색 오류 처리는 유지한다.

**결과 확인 중 변경.** `steps/conditions.rs`에서 명시한 문구·요소를 확인하는 동안 같은 문서의 변경 표시가 달라지면 최신 캡처로 한 번 더 확인한다. 조건을 발견한 읽기의 시작 시각을 보존하고 기존 읽기 간격에서 이미 경과한 시간을 뺀다. 일반 대기와 동시에 진행하며 문서·입력·팝업 변경이나 취소를 넘어서지 않는다. 검증을 마친 캡처만 관찰에 사용한다.

**디버깅과 병목 분석.** [진단 계약](design.md#451-일반-프로필의-디버깅과-병목-분석)을 기존 `act`와 `extract`에 구현한다. `nb-api`는 연산, 입력 검증과 값 비공개를 정의하고, `nb-driver`의 진단 계층은 탭별 수집기·쿠키 연산·시각 판독·출력 처리를 맡는다. 네트워크는 기존 CDP 이벤트를 사용한다. 헤더 수신 시각은 요청별 기준 시각에 헤더 수신 오프셋을 더하며, 완료 시각을 벗어나면 생략한다. 수집 중인 탭에서만 진단용 필드를 읽는다. 콘솔은 실행 환경과 시각을 확인한다. 기본은 경고·오류·예외이고 상세 수집은 일반 로그도 포함한다. 수집 중에 사람이 제어를 가져가면 수집을 폐기한다. 성능은 격리된 환경의 고정 함수로 읽는다. 서버 다중 작업 공간 중계는 소유한 세션에서만 단일 웹 주소에 한정한 쿠키 명령을 통과시킨다. 일반 프로필의 MCP는 로그인 상태에 영향을 줄 수 있으므로 신뢰한 클라이언트에만 제공한다. 도구 수와 공개 검색 프로필의 허용 목록은 유지한다.

개별 설정 쿠키 값은 호출자가 출처와 이름을 함께 지정해야 한다. 목록 머리말에서 이 조건과 값 생략을 알린다. 삭제 뒤 같은 조건으로 읽으면 일치 항목이 없다고 반환한다. CDP 목록에서는 값을 역직렬화하지 않는다. 속성·이름·문서가 조건을 충족할 때만 격리 환경의 고정 함수로 페이지에 보이는 해당 설정 하나를 읽고, 문서와 제어권을 다시 확인한다.

데스크톱의 활동 표시에는 `nb-driver`가 정한 고정 연산 이름만 보낸다. 화면의 문구는 Electron 앱의 연산 목록과 번역에서 선택한다. 진단 단계와 읽기가 입력 인수나 조회 결과를 표시 경로에 전달하지 않도록 한다.

한 데몬의 작업 공간들은 프로필별 쿠키 쓰기 잠금을 공유한다. 승인 확인을 마친 후에만 잠금을 얻고 현재 문서·세션·제어권을 재확인한다. 잠금 범위는 쿠키의 조회·변경·확인이며 화면 관찰, 다른 입력과 인계에는 걸지 않는다. 요청과 콘솔은 수집 구간의 공통 기준 시각에서 시작 시차를 계산하고, 소요 시간은 브라우저의 단조 시계를 사용한다. 요청 번호는 탭 내 수집 구간에서 발급하므로 원래의 CDP 식별자를 전달하지 않는다.

문서의 `long-animation-frame` 기록이 지원되면 기존 성능 조회 한 번으로 프레임과 주요 스크립트의 실행 시간 및 강제 레이아웃 시간을 읽는다. 상시 관찰자나 전체 브라우저 추적을 켜지 않는다. 스크립트 주소에는 요청 목록과 동일한 출력 규칙을 적용한다. 브라우저의 버퍼가 제한돼 있으므로 전체 실행의 백분위수나 입력 지연 전체를 추정하지 않는다.

성능 조회에만 `Runtime.callFunctionOn`의 비동기 결과를 기다린다. 마지막 탭 활동으로부터 300ms 이내의 보이는 문서에서만 격리된 코드가 `PerformanceObserver`를 잠깐 등록한다. 새 긴 프레임 기록과 120ms 타이머 중 먼저 도착한 쪽이 둘 다 정리한다. 렌더러 자체가 멈춘 경우에는 드라이버의 5초 한도와 취소가 우선한다. 다른 도구와 일반 화면 관찰에는 이 대기를 적용하지 않는다.

**표 안의 문맥.** `tree.rs`는 두 개의 일반 셀을 한 줄로 줄일 때 그 구조를 표시한다. `render.rs`가 상호작용 보기에서만 이미 선택한 표의 보이는 컨트롤을 확인하고, 작은 표의 짧은 행을 제한된 수만큼 원래 순서로 포함한다. 추가 브라우저 조회와 참조 발급은 없다. 일반 화면·전체 화면·양식 추출은 그대로다.

**대규모 캡처와 검색.** `model.rs`에서 부모별 프레임을 한 번 묶고, `capture.rs`는 각 캡처에서 프레임과 세션, 같은 프로세스의 문서를 인덱스로 연결한다. `find.rs`에서는 목록 위치가 필요한 경우에만 직계 항목의 위치를 모아 그 검색 안에서 재사용한다. 탭이나 다음 호출로 이 색인을 넘기지 않는다.

**큰 문서의 첫 관찰.** 마지막 묵시적 이동에서 입력란·편집 영역 없는 2,048~16,384개 요소의 단일 문서가 로드된 뒤 관찰 알림의 허용 지연(150ms) 이상 안정적이면 `snapshot` 계층이 호출 안에서 한 번만 캡처를 시작한다. `settle`은 이 작업과 무관하게 기존 대기와 오류 판단을 끝낸다. 임시 캡처는 해당 호출 소유이며 탭 캐시에 넣지 않는다. 같은 문서인지 확인하고 안정 대기 이후 `DOMSnapshot`으로 재검증한 결과만 일반 관찰에 넘긴다. 실패하면 표준 캡처 경로로 돌아간다. 레이아웃을 한 번 더 읽는 비용을 감수하는 만큼, 작은 문서나 변경 중인 화면에는 적용하지 않는다.

**기본 관찰의 준비 신호.** `page.js`는 격리된 실행 환경에서 정적 문서 여부와 브라우저가 생성한 네이티브 선택 변경을 보고한다. 스크립트가 늦게 시작할 수 있으면 초기 단축 신호를 내지 않는다. 한 알림에서 같은 하위 트리를 반복 조사하지 않는다. `model.rs`는 해당 프레임의 현재 실행 컨텍스트에서 온 신호만 집계한다. `settle/readiness.rs`가 이 관찰과 동작 시작 시점을 받아 반환 가능 시점을 계산한다. `settle.rs`는 이벤트 순서와 시간 한도, 제어권, 탐색 실패를 처리한다. 정적 문서의 첫 화면에는 40ms, 정적 문서에서 직접 검증한 네이티브 선택·값 변경에는 20ms의 안정 구간을 허용한다. 동적 페이지에서의 일반 탐색 500ms, 상태 변경 100ms와 무응답 유예는 유지한다.

로드가 표시 검사보다 먼저 끝나면 `page.js`가 검사의 마지막 작업에서 정적 문서 확인을 한 번 재개한다. 로드 뒤 DOM 변경이 하나라도 있으면 이를 취소한다. 처리 한도를 초과한 배치의 불확실성은 드라이버에 별도로 남아 첫 관찰의 대기를 유지한다.

포인터 또는 키보드로 직접 누른 버튼만 약한 참조로 추적한다. `page.js`가 활성화한 버튼의 현재 비활성 여부를 보고하고 `model.rs`가 해당 문서의 최근 본문 변경과 함께 기록한다. `settle/readiness.rs`가 이번 입력의 보고와 주 프레임의 주소 전환 시점을 구분해 중간 문구 보호 시간을 계산한다. 다음 동작은 이전 동작의 비활성 상태를 상속하지 않는다.

**계속 갱신되는 페이지.** 기본 관찰은 읽을 수 있는 결과와 반복 장식을 구분한다. 클릭 후 목록·상태 문구가 바뀌면 약 100ms의 안정 시간을 거치며, 아무 신호가 없으면 늦게 시작하는 응답을 위해 1초까지 기다린다. 보이는 로딩 상태·진행 중인 요청·문서 이동은 별도로 확인한다. 결과를 알면 `until.text` 또는 정확한 `role`과 `name` 쌍으로 기다릴 수 있다. `wait` 단계도 같은 요소 조건을 지원한다. 드라이버는 이름으로 조작할 때와 같은 후보 집합에서 유일성, 표시와 활성 상태를 검사한다. 마지막 클릭·키 입력은 사전에 조건이 거짓이었을 때, `goto`와 주소가 있는 `tab new`는 목적지 loader의 load를 확인했을 때 안정화와 동시에 결과를 검사한다. 확인한 캡처를 그대로 관찰에 쓴다. 일반 `until` 경로에서는 대기 도중 열린 팝업도 이벤트로 감지하고 같은 기한 안에서 원래 탭과 함께 검사한다. [기본 대기와 지연 결과 검증](process/notes/m3/default-wait-and-models.md) · [명시적 조건의 이전 측정](process/notes/m3/browser-performance-results.md)

일반 로딩 문구를 담은 요소는 텍스트와 요소 상자가 부모의 CSS 클리핑 영역 밖에 완전히 놓였는지 검사한다. 드라이버는 잘린 문구도 계속 추적한다. 슬라이드가 움직여 문구가 다시 보이면 대기를 재개할 수 있다. 절대 위치나 변형 때문에 잘림을 확정하기 어려울 때는 대기를 유지한다. [네이버 환율 위젯에서의 측정](process/notes/m3/naver-fx-widget-lag.md)

결과 영역이 비어 있다가 짧은 문구 하나로 채워지거나, 사용자 입력 후 결과 목록이 문구 하나로 교체되면 같은 영역의 다음 변화를 잠시 기다린다. 이 판단에는 문구 번역 사전이 필요하지 않다. 비활성 ARIA 속성은 그 자체로 작업 중임을 나타내지 않는다. 로딩 후보가 많은 페이지에서는 탐색과 기하 확인을 여러 번에 나눠 끝까지 진행한다. [다국어·다수 슬라이드 검증](process/notes/m3/default-wait-language-aria-slides.md)

**Rust가 주는 것과 주지 않는 것.**

- 주는 것: 인스턴스마다 붙는 고정 비용이 작다. 런타임 없는 5 MB 정적 binary, 유휴 RSS 몇 MB(유휴 컨테이너의 1% 안쪽), 0.4초 안팎의 시작, 호출당 수 ms의 고정 비용, C 의존성과 TLS 없는 cross-compile.
- 주지 않는 것: 페이지 시간은 Chromium이 정한다. 큰 페이지의 스냅샷은 Chromium의 접근성 트리 호출이 거의 전부이고, click의 시간은 기다림 규칙이 정한다. 모델 비용은 도구 설계가 정한다. 비교한 agent-browser도 Rust로 쓴 CDP driver이므로(design.md §5.1), 위 QA의 차이는 언어가 아니라 다섯 도구, 묶음, 결과의 모양에서 온다.

## 6. 기본값과 열린 결정

소유자가 다시 볼 기본값(design.md §15):

- 자동화 신호를 감추지 않는다. pipe로 몰아 `navigator.webdriver`가 true이고, 모든 session에 `Runtime.enable`을 켜고, 새 탭의 이른 script는 절반쯤 바깥 창 크기를 0x0으로 본다(새 탭 30개 중 14개, fixture). 봇 자가 진단 페이지로는 재지 않았다(§15 2행, §16).
- 이 브라우저를 막는 사이트(Naver 쇼핑의 새 프로필, Gmarket): 지나가지 않는다. 사람이 로그인한 프로필에서는 Naver 쇼핑이 열렸다(§15 8행).
- 에이전트는 비밀 입력란에 쓰지 않는다(§15 3행). 제어와 승인은 인스턴스 소유자만(4행).
- 라이브 뷰는 X display 전체의 RFB다. 소유자가 아직 확정하지 않았다(1행).
- Debian Chromium이고 Widevine이 없어 DRM 영상은 재생되지 않는다(6행).
- Chromium은 daemon과 같은 uid로 돈다. 정책이 `file://`, DevTools, 확장을 막는다(9행).
- 국내 결제 host(네이버페이, 카카오페이 등)는 엄격 목록에 없다. 인용할 출처를 찾지 못했다(10행).
- seccomp: 예시는 프로필을 정하지 않고 Localhost 프로필을 함께 싣는다. arm64 프로필만 podman에서 한 번 돌렸다(design.md §10).

주요 한계(design.md §16):

- guard 분류는 best effort다. `preflight`는 ref의 요소를, `act`는 누름이 닿는 요소를 판단하므로 `preflight`가 `allowed`라도 `act`가 멈출 수 있다. 봇 확인 페이지의 거절도 `preflight`에는 없다.
- 쿠키는 30초마다 디스크에 쓰인다. 그 안의 SIGKILL(OOM, 노드 유실)은 막 한 로그인을 잃을 수 있다.
- Safe Browsing이 이 이미지에서 아무것도 막지 않는다. 원인은 모른다.
- 2026-12-05 arm64 Mac에서 amd64 이미지를 빌드하고 에뮬레이션으로 CLI를 실행했다. 이 환경에서 amd64 Chromium은 sandbox를 시작하지 못했다. 네이티브 amd64의 기동은 릴리스 CI에서 검사한다. manifest는 클러스터에서 돌려 보지 않았다.
- 라이브 뷰와 API는 pod 네트워크 안에서 평문이다(위 TLS).
- 비밀 입력란 note는 로그인과 상관없는 페이지에도 붙는다(로그인 상자가 본문에 있는 첫 페이지).
- 라이브 뷰의 입력기와 붙여넣기는 소유자가 Mac에서 보통의 경우로 확인했다. 이름으로 Safari와 Firefox, Windows와 Linux, 일본어와 중국어 입력기, 휴대폰, 조합 중의 Cmd+V, 그림만 든 클립보드는 사람이 해 보지 않았다.
- `upload`와 `download` 단계가 없다. 링크로 받는 다운로드는 승인 뒤 `/data/downloads`에 저장된다.
- 공개 사이트의 스냅샷 지연, CLI(`podman exec`) 호출당 overhead, 한국어 글리프 모양은 재지 않았다.

## 7. 설정

### 데스크톱과 CLI

| 설정 | 적용 범위 |
| --- | --- |
| `BUDEUL_BROWSER_DESKTOP_HOME` | 앱과 CLI가 공유하는 절대 경로. macOS 기본값은 `~/Library/Application Support/Budeul Browser`, Linux는 `${XDG_DATA_HOME:-$HOME/.local/share}/budeul-browser`다. |
| `BUDEUL_BROWSER_PROFILE` 또는 `--profile ID` | 데스크톱 CLI·stdio MCP의 프로필. 명시하지 않으면 `default`를 사용한다. |
| `BUDEUL_BROWSER_WORKSPACE` 또는 `--workspace ID` | 선택한 프로필 안에서 CLI·stdio MCP가 연결할 작업 공간. 명시하지 않으면 `default`를 사용한다. |
| `BUDEUL_BROWSER_DESKTOP_WORKSPACE` | 런처가 데몬을 시작할 때 열 작업 공간 ID. 생략하면 `default`다. 이후의 작업 공간은 `manager.sock`을 통해 연다. |
| `BUDEUL_BROWSER_DESKTOP`, `BUDEUL_BROWSER_DESKTOP_NATIVE` | 앱의 런처가 두 값을 `1`로 설정한다. 검사용 외부 Chromium 실행 파일을 `BUDEUL_BROWSER_CHROMIUM`으로 명시하면 호환 경로에서 별도 프로세스와 CDP 파이프를 사용한다. |
| `BUDEUL_BROWSER_DESKTOP_MCP_PORT`, `BUDEUL_BROWSER_DESKTOP_MCP_TOKEN_FILE` | 첫 작업 공간의 공유를 요청한 경우에만 런처가 전달한다. 다른 작업 공간에는 상속하지 않는다. 실행할 때 `--mcp-port`와 `--mcp-token-file`을 함께 지정한다. |
| `BUDEUL_BROWSER_ELECTRON_CACHE` | 패키징 시 플랫폼별 SHA-256을 검증하는 Electron ZIP 캐시. 기본값은 `${CARGO_TARGET_DIR:-target}/desktop-cache`다. |

### 서버 데몬

`BUDEUL_BROWSER_MULTI_WORKSPACE`의 기본값은 `0`이다. `1`이면 [서버의 다중 작업 공간](#서버의-다중-작업-공간) 설정을 따른다. 아래 표의 런타임 경로와 라이브 뷰 기본값은 단일 서버에 해당한다.

기본값은 서버 모드 기준이다. 도구 한도와 승인 정책은 두 모드에서 같은 설정을 읽는다. 데스크톱에서는 런처가 프로필별 데이터·소켓 경로를 지정하고 서버 리스너와 서버 토큰을 상속하지 않는다. [설정 구현](../crates/nb-daemon/src/config.rs)

| 변수 | 기본 | 뜻 |
|---|---|---|
| `BUDEUL_BROWSER_LISTEN` | `0.0.0.0:7310` | TCP 리스너. `/healthz`, `/readyz`, viewer 페이지 말고는 token이 있어야 한다 |
| `BUDEUL_BROWSER_PROFILE_KIND` | `regular` | 다중 작업 공간 서버에서 `public_search`로 새 공개 프로필을 연다. 데스크톱에서는 런처가 지정한다. |
| `BUDEUL_BROWSER_AGENT_TOKEN`, `..._FILE` | 없음 | 작업 공간의 도구 호출용 token. 값이나 파일 가운데 하나로 준다 |
| `BUDEUL_BROWSER_CONTROL_TOKEN`, `..._FILE` | 없음 | control scope(모든 것)의 token. agent token과 달라야 한다 |
| `BUDEUL_BROWSER_RUN_DIR` | `/run/budeul-browser` | socket과 display의 쿠키 파일. daemon 사용자의 것이어야 한다 |
| `BUDEUL_BROWSER_DATA_DIR` | `/data` | volume: `profile/`, `downloads/`, `journal/`, `trace/` |
| `BUDEUL_BROWSER_SCREEN` | `1280x800` | 화면과 창 크기 |
| `BUDEUL_BROWSER_LANG` | `ko` | Chromium의 언어. `navigator.languages`도 정한다 |
| `TZ` | `Asia/Seoul` | 브라우저의 시간대 |
| `BUDEUL_BROWSER_CHROMIUM` | `/usr/lib/chromium/chromium` | Chromium binary |
| `BUDEUL_BROWSER_ALLOW_LOOPBACK` | 꺼짐 | `1`이면 `goto`가 컨테이너 자신의 loopback을 연다. 시험용이다. 사설 주소는 어떤 설정으로도 열지 않는다 |
| `BUDEUL_BROWSER_TAB_LIMIT` | `8` | 에이전트가 열 수 있는 탭 수, 1~64 |
| `BUDEUL_BROWSER_STEP_TIMEOUT` | `10` | `act` 단계 하나의 초, 1~120 |
| `BUDEUL_BROWSER_BATCH_TIMEOUT` | `30` | `act` 호출 하나의 초, 1~120 |
| `BUDEUL_BROWSER_HELP_TIMEOUT` | `600` | `request_help`가 사람을 기다리는 초, 1~86400 |
| `BUDEUL_BROWSER_CONTROL_IDLE` | `600` | 쥔 사람이 입력 없이 둘 수 있는 초, 1~86400 |
| `BUDEUL_BROWSER_TRACE` | `1` | `0`이면 trace(기록과 앞뒤 그림)를 남기지 않는다 |
| `BUDEUL_BROWSER_GUARD_PAYMENT`, `_PUBLISH`, `_DESTRUCTIVE`, `_ACCOUNT_CHANGE`, `_FILE_TRANSFER` | `ask` | 그 범주의 단계를 사람에게 묻거나(`ask`), 그냥 하거나(`allow`), 막는다(`deny`) |
| `BUDEUL_BROWSER_GUARD_STRICT_ORIGINS` | 없음 | 무언가를 바꾸는 모든 단계가 묻는 host를 쉼표로 더한다. 256개까지 |
| `BUDEUL_BROWSER_APPROVAL_TTL` | `300` | 승인 token의 초, 1~3600 |
| `BUDEUL_BROWSER_INPUT_LISTEN` | 없음 | [보안 입력](design.md#89-보안-입력) 리스너의 주소, 예: `0.0.0.0:7311`. 아래 셋과 함께, 다중 작업 공간 서버에서만 |
| `BUDEUL_BROWSER_INPUT_URL` | 없음 | 사용자 기기에서 보는 입력 영역의 출처. `https://…`이거나 시험용 `http://localhost:포트`, `http://127.0.0.1:포트` |
| `BUDEUL_BROWSER_INPUT_PARENTS` | 없음 | 입력 영역을 iframe에 넣을 수 있는 대화 앱의 출처. 쉼표로 나누고 16개까지 |
| `BUDEUL_BROWSER_INPUT_RULES` | 없음 | 로그인 규칙 파일의 경로 |
| `BUDEUL_BROWSER_DEV_CDP` | 꺼짐 | `1`이면 날 CDP를 보내는 `POST /v1/dev/cdp`를 낸다. 개발용이고 배포에서는 켜지 않는다 |
| `BUDEUL_BROWSER_LOG` | `info` | log filter, 예: `info,nb_cdp=debug` |

없앤 `BUDEUL_BROWSER_ALLOW_PRIVATE`가 `0`이나 `false`가 아닌 값으로 남아 있으면 daemon은 그 이름을 대며 시작하지 않는다. 배포가 바란 것을 가졌다고 믿고 돌지 않게 하려는 것이다.

개발용 `scripts/run.sh`는 기존 컨테이너와 secret을 교체하기 전에 `.dev-tokens.env`의 두 토큰을 검사한다. 키 이름은 [개발 환경 안내](server.md#development-tokens)에서 확인할 수 있다.

CLI는 `BUDEUL_BROWSER_SOCKET` 또는 `BUDEUL_BROWSER_RUN_DIR`로 Unix 소켓을 지정할 수 있다. 서버에 TCP로 연결할 때는 `BUDEUL_BROWSER_TCP`와 `BUDEUL_BROWSER_TOKEN_FILE` 또는 `BUDEUL_BROWSER_TOKEN`을 사용한다. 데스크톱의 `--profile`, `--workspace`는 `--socket`, `--run-dir`, `--tcp`와 함께 지정할 수 없다. `budeul-browser mcp`는 agent 소켓을 사용한다. 명령과 종료 코드는 `budeul-browser --help`에서 확인한다.

## 8. 문서 지도

릴리스 CI는 세 플랫폼에서 Rust 워크스페이스 테스트와 [데스크톱 설치본 검사](../qa/README.md#데스크톱-설치본-검사)를 실행한다. `scripts/e2e.sh`는 각 단계에 전용 컨테이너와 익명 볼륨을 만들고 실행별로 토큰을 분리한다. 개발 프로필과 이름이 겹치는 기존 컨테이너는 유지한다. [검증 환경](design.md#143-테스트)

| 문서 | 담은 것 |
|---|---|
| [README](../README.md) | 무엇인지, 빌드와 실행, 라이브 뷰 열기, 도구 표 |
| 이 문서 | 최종 구조, 의도, 안전, 잰 성능, 기본값, 설정 |
| [design.md](design.md) | 자세한 계약과 규칙, [결정] 기록과 근거: 도구 §4, driver §5, 제어와 라이브 뷰 §6, 승인 §7, daemon 인터페이스 §8, 이미지와 생명주기 §9, Kubernetes §10, trace §11, 성능 §12, 밖의 조각이 쓸 계약 §13, 검증과 QA §14, 열린 결정 §15, 위험 §16, 출처 §17 |
| [browser-performance-proposal.md](browser-performance-proposal.md) | 행동을 일찍 끝내는 방법과 패널 단위 스냅샷의 제안, 그 근거 측정 |
| [secure-input-proposal.md](secure-input-proposal.md) | 대화 안에서 로그인하는 입력 영역의 근거, 화면 흐름, 한계와 검사 결과. 계약은 design.md §8.9 |
| [qa/README.md](../qa/README.md) | 모델 QA의 방법, 실제 사이트의 규칙, 판정 |
| [qa/fixtures/site/README.md](../qa/fixtures/site/README.md) | 시험 페이지마다의 사실 |
| [AGENTS.md](../AGENTS.md) | 이 저장소에서 일할 때의 명령, 검증 목록, 규칙 |
| [docs/process/](process/README.md) | 만든 과정: 계획, 잰 값 전체, 검토와 고친 기록, 작업 log, 떨어진 QA 실행의 원인 |
