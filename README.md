# budeul-browser

budeul Browser는 사람과 에이전트가 같은 탭에서 작업하는 브라우저다. 에이전트는 화면을 읽고 조작한 뒤 결과를 확인한다. 로그인이나 본인 확인이 필요하면 사람이 그 탭을 넘겨받고, 마치면 에이전트가 이어서 작업한다.

| 실행 환경 | 사람이 보는 화면 | 에이전트 연결 |
| --- | --- | --- |
| [macOS·Ubuntu Desktop](#릴리스-설치) | 앱 창 안에서 Chromium이 그리는 웹 페이지 | 작업 공간별 CLI와 stdio MCP. [선택한 작업 공간만 HTTP MCP로 공유](#ubuntu-vm의-앱과-외부-에이전트-연결) |
| [Linux 컨테이너·Pod](#빌드와-실행) | 기본 모드는 [라이브 뷰](#라이브-뷰-열기)를 제공한다. 다중 작업 공간 모드에서는 화면을 공유하지 않는다. | 컨테이너 안의 CLI·stdio MCP와 인증된 HTTP MCP |

두 환경 모두 Rust 데몬이 [다섯 도구](#다섯-도구), 제어권, 행동 승인과 호출 기록을 관리한다. StoneTread의 `McpToolset`을 비롯한 Streamable HTTP 클라이언트로 연결할 수 있다.

## 에이전트 스킬 설치

[v0.1.1 이상 앱을 설치](#릴리스-설치)한 뒤 터미널에서 한 번 실행한다. 앱에 CLI가 포함돼 있다.

```sh
# macOS
"/Applications/Budeul Browser.app/Contents/MacOS/budeul-browser" skill install
```

```sh
# Ubuntu 또는 PATH에 CLI가 있는 환경
budeul-browser skill install
```

Codex나 Claude Code의 새 대화에서 **“budeul-browser로 이 페이지의 검색창에 기저귀를 입력하고 검색 결과에서 첫 상품명을 확인해 줘”**처럼 요청한다. Codex에서는 `$budeul-browser`, Claude Code에서는 `/budeul-browser`로 직접 선택할 수도 있다.

| CLI 명령 | 동작 |
| --- | --- |
| `budeul-browser skill` | 설치된 버전에 맞는 [조작 예시](skills/budeul-browser/guide.md)를 출력한다. |
| `budeul-browser skill install --target codex` | Codex만 설치한다. Claude Code만 설치하려면 `--target claude`를 쓴다. |
| `budeul-browser skill status` | 두 곳의 경로와 설치 상태를 확인한다. |
| `budeul-browser skill uninstall` | 배포본과 같은 스킬 파일만 제거한다. |

기본 설치 위치는 `~/.agents/skills/budeul-browser/`와 `~/.claude/skills/budeul-browser/`다. 두 곳에 같은 [SKILL.md](skills/budeul-browser/SKILL.md)를 설치한다. 기존 파일이 다르거나 심볼릭 링크가 있으면 충돌 경로를 표시하고 보존한다. 설치와 삭제는 브라우저 실행, 프로필, 셸 설정, MCP 연결에 영향을 주지 않는다.

## 데스크톱에서 작업하기

**프로필은 로그인 환경이고, 작업 공간은 대화 하나에 쓰는 탭 묶음이다.** 한 프로필 안에서 여러 작업 공간을 동시에 열 수 있다. 예를 들어 회사 계정으로 숙소와 교통편을 각각 조사할 때, 숙소 탭을 직접 넘겨받아도 교통편 조사는 계속된다.

같은 프로필에서는 쿠키와 사이트 저장소를 공유한다. 한 작업 공간에서 로그아웃하거나 장바구니를 바꾸면 다른 대화에도 영향을 줄 수 있다. 계정이나 접근 권한을 분리하려면 **새 프로필**을 만든다.

**앱 아이콘을 누르면 창이 바로 열린다.** 에이전트가 작업 중이라면 열려 있는 창과 탭을 그대로 보여 준다. 창을 앞으로 가져와도 제어권은 유지된다. 에이전트가 작업 공간이나 팝업을 열고 도움을 요청해도 다른 앱에서 입력하던 위치는 유지된다.

1. 브라우저는 `default` 프로필의 기본 작업 공간에서 시작한다. 사이드바 하단의 **프로필** 메뉴에서 프로필별 작업 공간 수와 도움 요청을 확인하고, 다른 프로필로 전환하거나 새로 만든다.
2. 상단 **작업 공간** 메뉴에서 현재 프로필의 작업 공간을 선택하거나 **새 작업 공간**을 만든다. 탭 수와 제어 상태도 여기서 확인한다.
3. **직접 제어**를 누르면 선택한 작업 공간의 에이전트가 멈춘다. 같은 창에서 주소를 입력하고 탭을 전환하거나 페이지를 조작한다. **에이전트에 반환**을 누르면 에이전트가 새 `snapshot`으로 결과를 확인하고 이어서 작업한다.

**모든 프로필**(Mac ⌘1, Ubuntu Ctrl+1)을 열면 프로필별 작업 공간 수와 도움 요청이 보인다. 작업 공간 수는 닫힌 항목도 포함한다. `work`를 누르면 **work의 작업 공간**으로 들어간다. 작업 공간이 하나뿐이어도 먼저 목록을 보여 준다. 카드를 둘러보는 동안 원래 탭을 유지하고, 작업 공간을 선택하면 해당 탭으로 전환한다.

| 모든 프로필 | work의 작업 공간 |
| --- | --- |
| ![프로필 3개와 작업 공간 총 5개, work에서 도움 요청 1건](docs/images/desktop-profiles.png) | ![work 안의 기본, 회의 준비, 자료 조사 작업 공간과 각 제어 상태](docs/images/desktop-workspaces.png) |

- 별도 계정으로 작업하려면 **모든 프로필 → 새 프로필**을 누른다. 새 프로필은 다른 프로필과 로그인 정보나 사이트 데이터를 공유하지 않는다.
- 업무 계정의 로그인을 이어 쓰려면 **work → 새 작업 공간**을 누른다. [생성 창](docs/images/desktop-create-workspace.png)에서 소속 프로필을 확인하고 이름을 입력한다. 같은 프로필 안에 이름이 겹치면 카드와 메뉴에 작업 공간 ID도 표시한다.
- 런처에서 **공개 검색 전용**으로 지정한 프로필은 방문자 세션을 사용한다. 실행 중인 작업 공간을 선택할 수 있고, 종료 후에는 런처에서 다시 연다. 앱에서는 이 프로필에 작업 공간을 추가하거나 직접 제어할 수 없다.

작업 공간을 전환하는 것만으로 제어권이 바뀌지는 않는다. 프로필로 돌아오면 이전에 선택한 작업 공간을 다시 볼 수 있다. 직접 제어 중인 화면은 미리보기 카드에서 숨긴다.

직접 작업을 마쳤다면 채팅에서 **“로그인했어, 계속해”**라고 요청해도 된다. 로컬 데스크톱에서만 에이전트가 같은 작업 공간의 제어권을 돌려받고 최신 화면을 읽을 수 있다. 사용자가 작업 중이거나 일시정지한 경우에는 기다린다.

```sh
budeul-browser --profile work --workspace seoul control reclaim &&
  budeul-browser --profile work --workspace seoul snapshot
```

이미 에이전트가 제어 중이면 상태를 유지한다. 도움 요청 대기, 일시정지, 인계 도중 세션 변경은 거절한다. 도구용 소켓이나 원격 MCP에는 제어권을 가져오는 권한이 없다.

에이전트가 제어하는 탭에서는 청록색 테두리를 따라 빛이 흐르고 오른쪽 아래에 소라가 보인다. 소라 위에 마우스를 올리면 가려진 내용을 볼 수 있다. **직접 제어**를 가져오거나 에이전트가 도움을 요청하면 테두리와 소라가 사라진다.

메뉴는 누른 버튼 쪽에서 열리고, 탭이나 작업 공간을 바꾸면 새 선택이 잠깐 강조된다. 효과가 끝나기 전에 바로 다음 동작을 할 수 있다. 운영체제에서 동작 줄이기를 켜면 전환과 테두리 움직임이 멈추고 선택 표시와 상태 문구는 그대로 남는다.

| 에이전트 제어 중 | 도움 요청을 받은 탭 |
| --- | --- |
| ![웹 탭 테두리와 오른쪽 아래 소라](docs/images/desktop-agent.png) | ![탭과 주소 표시줄, 도움 요청과 페이지가 한 창에 표시된 모습](docs/images/desktop-help.png) |

Ubuntu 설치본에서 테스트 페이지를 연 화면이다. [작업 공간 드롭다운](docs/images/desktop-workspace-picker.png) · [프로필 드롭다운](docs/images/desktop-profile-picker.png)

| 동작 | macOS | Ubuntu |
| --- | --- | --- |
| 모든 프로필 보기 | ⌘1 | Ctrl+1 |
| 작업 공간 목록 → 모든 프로필 → 원래 탭 | 단계마다 Esc | 단계마다 Esc |
| 카드 이동 / 선택 | ←·→ / Enter | ←·→ / Enter |
| 창 전체 화면 전환 | ⌃⌘F | F11 |
| 열린 프로필 순환 | ⌥S | Alt+S |
| 사이드바 접기 / 펼치기 | ⌘⇧S | Ctrl+Shift+S |
| 현재 작업 공간의 탭 검색 | ⌘⇧A | Ctrl+Shift+A |
| 다음 탭 / 이전 탭 | Ctrl+Tab / Ctrl+Shift+Tab | Ctrl+Tab / Ctrl+Shift+Tab |
| 주소 입력 | ⌘L | Ctrl+L |
| 새 탭 / 현재 탭 닫기 | ⌘T / ⌘W | Ctrl+T / Ctrl+W |
| 뒤로 / 앞으로 | ⌘[ / ⌘] | Alt+← / Alt+→ |
| 새로고침 | ⌘R | Ctrl+R |
| 붙여넣기 | ⌘V | Ctrl+V |

마지막 탭을 닫거나 **⋯** 메뉴에서 **작업 공간 닫기**를 선택하면 해당 작업 공간만 닫힌다. 일반 프로필에서 다시 열면 이름과 대화 연결 정보, 프로필의 로그인 환경을 유지한 채 새 세션을 시작한다. 이전 양식을 자동으로 제출하지 않는다.

Mac에서 창을 닫은 뒤에는 Dock에서 앱을 선택해 돌아올 수 있다. Mac에서 ⌘Q를 누르거나 Ubuntu에서 창을 닫으면 앱과 연결된 모든 작업 공간이 종료된다.

### 다른 앱에서 작업하면서 에이전트 실행하기

로그인한 그래픽 세션에서 에이전트가 앱을 시작할 때는 `--background`를 사용한다. Mac은 기존 앱 뒤에 창을 열고 Ubuntu X11은 최소화된 상태로 시작한다. Ubuntu Wayland에서는 앞 앱의 입력을 유지하기 위해 탭을 먼저 실행하고 사용자가 직접 열 때 창을 표시한다. 아이콘을 누르거나 `--show`를 지정하면 같은 세션이 앞으로 온다. 에이전트가 다시 연결해도 사용자가 최소화하거나 닫은 창을 복원하지 않는다.

```sh
# macOS에서 화면을 가리지 않고 시작
app="/Applications/Budeul Browser.app"
open -gn "$app" --args --background

# 사용자가 직접 열 때는 Finder나 Dock에서 아이콘을 눌러도 된다
open "$app"
```

```sh
# Ubuntu에서 백그라운드로 시작
app=/usr/lib/budeul-browser/runtime/budeul-engine
"$app" --background &

# 직접 보려는 경우에만 실행
"$app" --show &
```

에이전트는 프로필과 작업 공간을 지정해 CLI 또는 MCP로 연결한다. 새 창을 띄우거나 매번 앱을 다시 시작할 필요가 없다. 준비 여부는 `budeul-browser --profile default health --ready`로 확인한다.

### CLI 자동완성과 색상

`v0.1.2` 이상 CLI를 PATH에 두고 사용하는 셸에 맞는 명령을 실행한다. 설치한 바이너리에서 `budeul-browser completion --help`로 지원 여부를 확인할 수 있다.

```zsh
# Zsh에서 compinit을 아직 실행하지 않았다면 먼저 초기화한다.
autoload -Uz compinit
compinit
source <(budeul-browser completion zsh)
```

```bash
# Bash
eval "$(budeul-browser completion bash)"
```

```fish
# Fish
budeul-browser completion fish | source
```

매번 사용하려면 자동완성 등록 줄을 `~/.zshrc`, `~/.bashrc` 또는 `~/.config/fish/config.fish`에 넣는다. Zsh는 `compinit`을 실행한 뒤에 등록한다. 명령 자체는 셸 설정을 변경하지 않는다.

| 입력 후 Tab | 후보 |
| --- | --- |
| `budeul-browser workspace ` | `list`, `ensure`, `create`, `open`, `close` |
| `budeul-browser --profile ` | 로컬 프로필 ID |
| `budeul-browser --profile work workspace open ` | `work`에 등록된 작업 공간 ID |
| `budeul-browser snapshot --mode ` | `viewport`, `full`, `interactive` |
| `budeul-browser find --role ` | `button`, `link`, `textbox` 등 자주 쓰는 역할 |
| `budeul-browser act tab ` | `new`, `focus`, `close` |
| `budeul-browser act scroll by 400 ` | 스크롤할 영역을 지정하는 `in` |

터미널에서는 `state`에 제어권과 활성 탭을 표시하고, `workspace list`에서 작업 공간별 상태를 보여 준다. 데스크톱의 탭 수와 공유한 MCP 포트가 있으면 표에 함께 표시한다. `snapshot` 등은 구역과 요소 번호를 강조한다. 색상 옵션은 `act`나 `preflight`의 동작 이름 앞에 둔다.

```sh
budeul-browser state                       # 터미널에서 자동으로 강조
budeul-browser --color never workspace list # 원래 탭 구분 형식
budeul-browser --color always snapshot | less -R
budeul-browser --json state | jq '.tabs'   # 항상 원본 JSON
```

기본값 `--color auto`는 파이프·파일, `TERM=dumb`, 비어 있지 않은 `NO_COLOR`에서 꾸밈을 끈다. `--color always`를 사용해도 MCP, JSON, 자동완성 스크립트, 토큰, 이미지, `workspace ensure`의 ID에는 색상을 넣지 않는다.

### CLI에서 대화별 작업 공간 사용하기

한 에이전트가 여러 작업 공간에서 동시에 일할 수 있다. 같은 프로필 안에서는 로그인 정보를 공유하고, 프로필이 다르면 로그인 정보도 분리된다. 각 작업 공간 안의 조작은 순서대로 처리한다. 한쪽에서 사람이 제어권을 가져가도 다른 쪽의 작업은 계속된다.

데스크톱에서 같은 `agent_instance_id`의 소유 프로필은 하나다. 다른 프로필을 함께 사용하려면 호스트가 허용한 작업 공간마다 별도 연결을 제공한다. CLI는 호출마다 `--profile`과 `--workspace`를 지정한다. MCP는 연결마다 대상이 고정된다. [StoneTread 병렬 실행 검사](qa/stonetread/README.md)

앱을 실행한 계정에서 아래 명령을 사용한다. 예제는 앱에서 만든 `work` 프로필에 `출장 준비 · seoul`, `출장 준비 · busan` 두 작업 공간을 등록한다. 로컬에서만 사용할 때는 `--thread-id`를 생략할 수 있다.

```sh
budeul-browser --profile work workspace create seoul --name "출장 준비" --thread-id thread-21
budeul-browser --profile work workspace create busan --name "출장 준비" --thread-id thread-22
budeul-browser --profile work workspace list
budeul-browser --profile work workspace open seoul
budeul-browser --profile work workspace open busan
budeul-browser --profile work --workspace seoul snapshot
budeul-browser --profile work workspace close seoul
budeul-browser --profile work --workspace busan snapshot
```

`create`는 처음 한 번만 실행한다. 프로필과 작업 공간 ID는 영문 소문자나 숫자로 시작하고 영문 소문자, 숫자, 하이픈, 밑줄을 1~40자까지 쓸 수 있다.

**대화를 이어가거나 재시도할 때** 플랫폼은 `ensure`로 대화 ID에 연결된 작업 공간을 찾는다. 처음이면 새 `thread-N` ID를 배정한다. 이미 등록한 대화면 기존 ID와 이름을 유지한다. `--json`을 쓰면 등록 정보를, 생략하면 ID만 출력한다.

```sh
budeul-browser --profile work --json workspace ensure --thread-id travel:23 --name "출장 준비"
ws=$(budeul-browser --profile work workspace ensure --thread-id travel:23) &&
  budeul-browser --profile work workspace open "$ws" &&
  budeul-browser --profile work --workspace "$ws" snapshot
```

`create`와 `ensure`는 등록만 한다. `ensure`는 대화 ID로 대상을 찾으므로 `--workspace`나 `BUDEUL_BROWSER_WORKSPACE`를 함께 지정하지 않는다. 탭은 `workspace open`에서 열린다.

| 대상 | 프로필 | 작업 공간 |
| --- | --- | --- |
| `budeul-browser snapshot` | `default` | `default` |
| `budeul-browser --profile work snapshot` | `work` | `default` |
| `budeul-browser --profile work --workspace busan mcp` | `work` | `busan` |

표는 `BUDEUL_BROWSER_PROFILE`과 `BUDEUL_BROWSER_WORKSPACE`를 설정하지 않은 경우다. 두 환경변수로도 각각의 ID를 지정할 수 있다. 도구를 호출할 때 대상이 없거나 닫혀 있으면 실패한다. 앱에서 보고 있는 작업 공간으로 자동 전환하지 않는다.

**MCP 명령 복사**는 선택한 작업 공간에 연결하는 stdio MCP 실행 명령을 복사한다. 도구만 허용할 에이전트에는 그 작업 공간의 `agent.sock`만 노출하거나 전용 MCP 토큰을 제공한다. 같은 OS 계정에서 셸을 자유롭게 쓸 수 있는 프로세스는 다른 작업 공간과 관리 소켓에도 접근할 수 있다. [대화와 작업 공간 연결 규칙](docs/design.md#341-프로필과-대화별-작업-공간)

[아키텍처](docs/architecture.md) · [설계](docs/design.md) · [검증](qa/README.md) · [개발 기록](docs/process/README.md) · [코딩 에이전트 안내](AGENTS.md)

## Ubuntu VM의 앱과 외부 에이전트 연결

**데스크톱 기본 실행은 로컬 Unix 소켓만 사용한다.** VM에서 앱을 먼저 열고 같은 계정으로 아래 명령을 실행한다. 탭은 앱이 관리하므로 공유가 끝날 때까지 앱을 실행해 둔다.

아래 예제는 `agent` 프로필의 `booking` 작업 공간만 공유한다. 이미 등록한 프로필이나 작업 공간은 해당 `create` 단계를 생략한다. 공유할 작업 공간이 열려 있으면 먼저 그 작업을 마치고 닫는다. 같은 프로필의 다른 작업 공간은 계속 열어 둘 수 있다.

```sh
# Ubuntu VM에서 앱을 실행한 사용자로 실행
desktop=/usr/lib/budeul-browser/budeul-browser-desktop
"$desktop" create agent --agent-instance-id travel-assistant
budeul-browser --profile agent workspace create booking --name "숙소 비교" --thread-id thread-21

key=$(mktemp /tmp/budeul-browser-mcp.XXXXXXXX)
openssl rand -hex 32 > "$key"
budeul-browser --profile agent workspace open booking --mcp-port 7310 --mcp-token-file "$key"
budeul-browser --profile agent --workspace booking snapshot
```

토큰 파일은 현재 사용자 소유의 비공개 일반 파일로 준비한다. 절대 경로를 사용하고, 공백 없는 인쇄 가능 ASCII 문자 32자 이상의 토큰을 4,096바이트 이내 파일에 저장한다. 여러 작업 공간을 동시에 공유할 때는 각각 다른 포트와 토큰을 쓴다. 토큰은 에이전트의 비밀 저장소로 안전하게 전달한다. 앱의 MCP 포트 표시는 해당 작업 공간에 연결을 허용한 상태를 뜻한다.

VM의 `127.0.0.1:7310`에는 인증된 `/mcp`만 열린다. 에이전트 호스트에서 `user@vm`을 실제 SSH 대상으로 바꾸고 터널을 연다.

```sh
ssh -N -o ExitOnForwardFailure=yes -L 127.0.0.1:17310:127.0.0.1:7310 user@vm
```

클라이언트는 **Streamable HTTP**로 `http://127.0.0.1:17310/mcp`에 접속한다. 요청 헤더는 `Authorization: Bearer <agent-token>`이다. 이 경로에서 다섯 도구는 모두 `agent` 프로필의 `booking` 작업 공간에 연결된다. 도구 인자로 다른 작업 공간을 선택할 수 없다. 제어권 전환과 승인, 관리자 스크린샷은 로컬 제어 소켓에서 처리한다. 도구 토큰으로도 해당 작업 공간에서 허용된 시각 스냅샷과 다운로드를 요청할 수 있다.

StoneTread Python에서는 아래 객체를 에이전트의 `toolsets`에 등록한다. `BROWSER_MCP_TOKEN_FILE`은 이 예제에서 **에이전트 호스트**에 준비한 토큰 파일 경로다. 콜백은 토큰 값만 반환한다.

```python
import os
from pathlib import Path

from stonetread.mcp import McpToolset

token_file = Path(os.environ["BROWSER_MCP_TOKEN_FILE"])
browser = McpToolset(
    "browser",
    "http://127.0.0.1:17310/mcp",
    account="agent-booking",
    credentials=lambda request: token_file.read_text().strip(),
    timeout=900,
)
```

`account`는 StoneTread의 연결 식별자다. 대상 작업 공간은 VM에서 해당 포트를 열 때 정한다. 도구 이름은 `browser__snapshot`, `browser__act`처럼 표시된다. `request_help`로 사람이 작업하는 시간까지 고려해 클라이언트 제한 시간을 정한다. 사람이 제어하는 동안에는 해당 작업 공간의 CLI와 MCP 도구 호출이 거절된다.

공유를 끝내려면 VM에서 `budeul-browser --profile agent workspace close booking`을 실행하고 SSH 터널을 종료한다. 데몬은 작업 공간을 열 때 토큰 파일을 한 번 읽으므로 파일만 지워서는 공유가 끝나지 않는다. 세션 종료 후 임시 토큰을 폐기한다. 다음 일반 실행에서는 공유가 꺼져 있다.

## 서버에서 여러 대화 병렬 실행하기

컨테이너 하나에 동일한 로그인 환경을 사용하는 에이전트 인스턴스를 하나 배정한다. 컨테이너를 시작할 때 `BUDEUL_BROWSER_MULTI_WORKSPACE=1`을 설정하면 데몬 하나와 Chromium 프로세스 하나로 여러 대화의 브라우저 작업을 동시에 처리한다. 각 작업 공간은 동작 순서, 제어권, 승인과 기록이 분리된다. 탭과 요소 번호는 작업 공간 안에서만 의미가 있다.

다음은 다중 작업 공간 서버의 **소유자 계정**으로 실행하는 예다. 앱의 프로필 ID 자리에 서버의 실행 디렉터리를 지정한다. `workspace ensure`는 같은 대화로 다시 호출하면 기존 ID를 돌려준다.

```sh
root=/run/budeul-browser
a=$(budeul-browser --run-dir "$root" workspace ensure --thread-id room-1 --name "숙소 조사")
b=$(budeul-browser --run-dir "$root" workspace ensure --thread-id room-2 --name "교통 조사")
budeul-browser --run-dir "$root" workspace open "$a"
budeul-browser --run-dir "$root" workspace open "$b"
budeul-browser --run-dir "$root" --workspace "$a" snapshot
budeul-browser --run-dir "$root" --workspace "$b" snapshot
budeul-browser --run-dir "$root" workspace list
```

외부 MCP를 쓰려면 해당 공간을 처음 열 때 전용 `--mcp-port`와 `--mcp-token-file`을 함께 전달한다. 포트는 서버의 `BUDEUL_BROWSER_LISTEN`과 같은 IP에 바인딩된다. 컨테이너에서 허용할 포트와 네트워크 경로를 별도로 정한다. 같은 토큰을 동시 사용 중인 다른 공간에 전달하면 거절된다. `workspace close "$a"`로 닫으면 그 공간의 탭과 공유만 종료된다.

**다중 서버에서는 실행 디렉터리와 관리 소켓을 데몬 계정만 사용할 수 있다.** 에이전트에는 담당 공간에 한정한 MCP 연결을 제공한다. 디스플레이 전체가 보이는 라이브 뷰와 원시 CDP는 제공하지 않는다. 탭을 사람이 직접 조작하는 협업은 데스크톱 앱에서 지원한다. 아래의 기본 서버 예제와 라이브 뷰 사용법은 다중 모드를 끈 경우에 해당한다.

[서버 설계와 복구 동작](docs/architecture.md#서버의-다중-작업-공간) · [병렬 실행 재현](qa/server-workspaces/README.md) · [실제 StoneTread 두 대화 검사](qa/stonetread/README.md)

## 구조

데스크톱 앱은 열려 있는 프로필마다 Rust 데몬 하나를 사용한다. 데몬 안에서는 작업 공간별로 탭과 제어권, 승인, 호출 기록을 관리한다. 서버 모드에서는 데몬이 아래처럼 Chromium과 가상 화면을 직접 실행한다.

```
browser pod (one container)
  budeul-browserd (Rust) --+-- Xvnc :0 (RFB on a Unix socket) <-- live view relay, TCP 7310
                           |-- openbox
                           `-- Chromium (headful) <== CDP over a pipe, no CDP port
  agent.sock: five tools    control.sock: everything    TCP 7310: both, with tokens
  /data volume: profile/ downloads/ journal/ trace/
  budeul-browser: CLI and MCP server (stdio)
```

crate마다의 일과 도구 호출의 길은 [아키텍처 §2](docs/architecture.md#2-구조)에 있다.

## 릴리스 설치

[GitHub Releases](https://github.com/budeul-ai/budeul-browser/releases)에서 원하는 버전의 설치 파일과 `SHA256SUMS`를 받는다.

| 사용하는 환경 | 설치 파일 | 포함된 것 |
| --- | --- | --- |
| macOS 13 이상 arm64 (Apple Silicon) | `budeul-browser-desktop-macos-arm64.zip` | Budeul Browser.app, Electron, CLI, 데몬 |
| Ubuntu Desktop 24.04 amd64 (x86-64) | `budeul-browser-desktop-ubuntu-amd64.deb` | 앱 메뉴, Electron, CLI, 데몬 |
| Ubuntu Desktop 24.04 arm64 (AArch64) | `budeul-browser-desktop-ubuntu-arm64.deb` | 앱 메뉴, Electron, CLI, 데몬 |
| 서버 접속용 CLI 또는 Linux daemon | `budeul-browser-{macos-arm64,linux-amd64,linux-arm64}.tar.gz` | CLI와 stdio MCP, Linux에는 daemon도 포함 |

**macOS.** 체크섬을 확인하고 Finder에서 ZIP을 연다. 나온 `Budeul Browser.app`을 응용 프로그램 폴더로 옮긴다. 기존 버전을 갱신할 때는 앱을 종료하고 Finder에서 **대치**를 선택한다. 앱 안의 CLI를 터미널에서 쓰려면 아래 경로를 추가한다. 릴리스 빌드는 임시 서명(ad hoc)을 사용하므로 내려받은 앱은 첫 실행에 macOS의 개인정보 보호 및 보안에서 ‘그래도 열기’ 승인이 필요할 수 있다.

```sh
archive=budeul-browser-desktop-macos-arm64.zip
awk -v f="$archive" '$2 == f' SHA256SUMS | shasum -a 256 -c - && open "$archive"
export PATH="/Applications/Budeul Browser.app/Contents/MacOS:$PATH"
```

이미 `~/.local/bin`이 PATH에 있다면 이 폴더에 CLI 링크를 한 번 만들어도 된다. 앱을 같은 위치에 교체하면 링크가 새 버전을 가리킨다.

```sh
ln -s "/Applications/Budeul Browser.app/Contents/MacOS/budeul-browser" "$HOME/.local/bin/budeul-browser"
```

**Ubuntu Desktop.** CPU에 맞는 DEB 하나를 설치하고 앱 메뉴에서 budeul Browser를 실행한다. apt가 시스템 라이브러리, AppArmor와 X11의 최소화 시작에 쓰는 `python3-xlib`를 설치한다. 패키지에는 Chromium을 포함한 Electron 런타임과 CLI가 들어 있다.

```sh
archive="budeul-browser-desktop-ubuntu-$(dpkg --print-architecture).deb"
awk -v f="$archive" '$2 == f' SHA256SUMS | sha256sum -c - &&
  sudo apt install "./$archive"
```

**데스크톱 데이터와 업데이트.** 엔진을 갱신하려면 기존 앱을 종료한 뒤 새 패키지를 설치한다. 데스크톱 데이터의 기본 경로는 macOS에서 `~/Library/Application Support/Budeul Browser`, Linux에서 `${XDG_DATA_HOME:-$HOME/.local/share}/budeul-browser`다. 별도 경로를 쓸 때는 앱과 CLI에 같은 절대 경로를 `BUDEUL_BROWSER_DESKTOP_HOME`으로 지정한다.

기존 프로필에는 `default` 작업 공간이 있다. 로그인 정보와 기본 작업 공간의 기록은 기존 경로를 사용하므로 기존 명령도 그대로 쓸 수 있다. 새 작업 공간의 기록은 `profiles/<프로필 ID>/workspaces/<작업 공간 ID>/`에 저장한다. [저장소와 소켓 경로](docs/architecture.md#저장소와-소켓)

Electron으로 전환하기 전의 Chromium 데이터(`profile/`)는 그대로 둔다. 현재 앱은 프로필 안의 `native-profile/`을 공유하므로 이전 엔진에서 처음 전환할 때는 사이트에 다시 로그인해야 할 수 있다.

**서버 이미지.** Linux amd64와 arm64에서 같은 이미지 주소를 사용한다. GHCR 이미지는 비공개이므로 패키지 읽기 권한이 있는 계정으로 로그인해야 한다. 아래 명령은 저장소 checkout에서 해당 버전의 이미지를 받아 개발용 컨테이너를 실행하고 Chromium이 준비될 때까지 기다린다.

```sh
version=0.1.2
image="ghcr.io/budeul-ai/budeul-browser:$version"
podman pull "$image"
podman tag "$image" "localhost/budeul-browser:$version"
BUDEUL_BROWSER_IMAGE_TAG="$version" scripts/run.sh
curl -fsS --retry 30 --retry-delay 1 --retry-all-errors http://127.0.0.1:17310/readyz
```

`main` 대상 PR과 GitHub Actions의 수동 실행에서는 세 플랫폼의 빌드와 실행을 검증한다. `Cargo.toml`의 workspace 버전과 일치하는 `vMAJOR.MINOR.PATCH` 태그를 push하면 검증 후 GitHub Release에 데스크톱 ZIP·DEB 세 개, CLI 배포용 아카이브 세 개와 `SHA256SUMS`를 올리고, GHCR에는 앞의 `v`를 뺀 버전으로 이미지를 발행한다. [Release 워크플로](.github/workflows/release.yml)

## 빌드와 실행

Rust 버전과 Linux 빌드 대상은 `rust-toolchain.toml`에서 지정한다. 데스크톱 패키지 스크립트는 [공통 스크립트](scripts/electron.sh)에서 플랫폼별 Electron ZIP을 받아 SHA-256을 확인한다. 기본 캐시는 `target/desktop-cache`다. `BUDEUL_BROWSER_ELECTRON_CACHE`로 다른 경로를 지정할 수 있다.

**Apple Silicon Mac**에서는 Xcode 명령줄 도구를 사용한다.

```sh
cargo build --locked --release -p nb-daemon -p nb-cli
scripts/package-macos.sh target/release target/desktop-dist
```

**Ubuntu 24.04**에서는 binutils, dpkg, unzip과 CA 인증서가 필요하다.

```sh
arch=$(dpkg --print-architecture)
case "$arch" in
  amd64) target=x86_64-unknown-linux-musl ;;
  arm64) target=aarch64-unknown-linux-musl ;;
esac
scripts/build.sh "--$arch"
scripts/package-ubuntu.sh "$arch" "target/$target/release" target/desktop-dist
```

두 플랫폼 모두 Python 3과 curl을 사용한다. 빌드 후 [설치본 검사](qa/README.md#데스크톱-설치본-검사)로 앱과 CLI가 같은 탭을 보는지 확인한다.

**컨테이너 개발**에는 Podman, curl, OpenSSL이 필요하다. 정적 musl 실행 파일을 호스트에서 빌드해 이미지에 넣는다.

```sh
scripts/build.sh            # podman machine의 아키텍처로 정적 binary
scripts/build.sh --amd64    # linux/amd64로
scripts/image.sh            # 빌드한 뒤 localhost/budeul-browser:dev
scripts/run.sh              # 컨테이너 budeul-browser-dev, 127.0.0.1:17310
scripts/live.sh             # 그 컨테이너의 라이브 뷰를 이 Mac의 브라우저로 연다
scripts/run.sh --stop       # 컨테이너와 token secret을 지운다. volume은 남는다
scripts/check.sh            # 정적 검사: 형식, lint, unit test, 의존성, script, deploy/k8s, viewer
scripts/e2e.sh              # 끝에서 끝 시험(약 13분). 쓴 컨테이너와 volume을 지운다
```

`scripts/run.sh`는 개발용 token을 `.dev-tokens.env`(mode 600, git이 무시한다)에 한 번 만들고, daemon에는 그 사용자만 읽는 파일로 준다. token은 화면에도 명령줄에도 내지 않는다.

이전 버전의 `.dev-tokens.env`를 쓰려면 값을 유지한 채 키 이름을 `BUDEUL_BROWSER_AGENT_TOKEN`과 `BUDEUL_BROWSER_CONTROL_TOKEN`으로 바꾼다. 두 값은 서로 달라야 하며 각각 공백 없이 32바이트 이상이어야 한다. 검사를 통과해야 기존 개발 컨테이너를 교체한다.

```sh
# host에서 HTTP로: token은 header 파일이나 stdin으로
sed -n 's/^BUDEUL_BROWSER_CONTROL_TOKEN=/Authorization: Bearer /p' .dev-tokens.env |
  curl -H @- http://127.0.0.1:17310/v1/info

# 컨테이너 안에서 CLI로: socket을 쓰므로 token이 필요 없다
podman exec budeul-browser-dev budeul-browser info                          # control: daemon 사용자
podman exec --user 65534:65534 budeul-browser-dev budeul-browser snapshot   # 도구: nobody
```

Pod 밖의 MCP 클라이언트에는 전송 방식 `Streamable HTTP`, URL `http://<브라우저 서비스>:7310/mcp`, 인증 헤더 `Authorization: Bearer <agent-token>`을 지정한다. 토큰은 클라이언트의 비밀 저장소에서 읽는다. 저장소의 Kubernetes 예시에서 접속을 허용한 네임스페이스의 주소는 `http://browser-a1.budeul-browser.svc:7310/mcp`다. 배포가 허용한 네트워크에서만 접근하고 TLS는 앞단에서 처리한다. MCP에서 `tools/list`를 호출하면 아래 다섯 도구를 받고, `tools/call`로 Pod 안의 CLI와 같은 탭을 조작한다.

에이전트 대신 도는 것(MCP 서버, CLI의 도구 명령)은 컨테이너 안에서 nobody(65534)로 돌린다. 그 사용자는 도구만 받는 `agent.sock`을 열 수 있고, 모든 것을 받는 `control.sock`과 token 파일은 열지 못한다. Claude Code에서는 `.mcp.json`에 이렇게 둔다.

```json
{"mcpServers": {"browser": {"command": "podman",
  "args": ["exec", "-i", "--user", "65534:65534", "budeul-browser-dev", "budeul-browser", "mcp"]}}}
```

daemon의 설정 변수는 [아키텍처 §7](docs/architecture.md#7-설정)에 있다.

## 라이브 뷰 열기

`scripts/live.sh`는 컨테이너 안의 CLI로 controller token(1시간)을 만들어, token을 화면에 내지 않고 이 Mac의 기본 브라우저로 라이브 뷰를 연다. `scripts/live.sh viewer`는 보기만 하는 링크다. 열린 페이지에서 "Take control"로 브라우저를 가져가 로그인 등을 하고 "Hand back"으로 돌려준다. 에이전트가 도는 동안 사람의 입력은 버려지고, 사람이 쥔 동안 에이전트의 도구는 `human_in_control`로 거절된다.

손으로 할 때는 이렇다. live token은 `/live/#token=<live token>`으로 연다(fragment라 서버로 가지 않는다).

```sh
podman exec budeul-browser-dev budeul-browser live-token controller --label 김철수 --ttl 600 --out /tmp/live
podman exec budeul-browser-dev budeul-browser live-token revoke 7     # 일찍 거두기. 쥐고 있던 사람은 브라우저를 잃는다
podman exec budeul-browser-dev budeul-browser state                    # 누가 쥐었는지, 도움 요청, 탭
```

붙여넣기(Cmd+V, 그 밖은 Ctrl+V), 한국어 입력기, 클립보드와 trace의 규칙, 승인의 흐름은 [아키텍처 §4](docs/architecture.md#4-사람과-안전)에 있다.

## 다섯 도구

MCP, CLI, HTTP(`POST /v1/tools/<이름>`)가 같은 인자를 받고 같은 글을 돌려준다. 결과의 모양은 [아키텍처 §3](docs/architecture.md#3-도구), 인자와 규칙의 전부는 [설계 §4](docs/design.md#4-모델이-쓰는-도구)에 있다.

| 도구 | 하는 일 | CLI 예 |
|---|---|---|
| `snapshot` | 페이지 또는 지정한 패널을 접근성 트리의 개요로 읽는다. 행동할 수 있는 요소에 `[ref=eN]` | `budeul-browser snapshot`, `budeul-browser snapshot --ref e59` |
| `act` | 1~20단계를 차례로 하고, 기다리고, 결과 페이지를 같은 답에 싣는다 | `budeul-browser act goto https://www.naver.com` |
| `find` | 화면 밖과 프레임 안까지 요소를 찾는다 | `budeul-browser find "결제하기" --role button` |
| `extract` | 글, 링크, 표, 양식과 작업 공간의 다운로드를 읽는다 | `budeul-browser extract text --max-chars 4000` |
| `request_help` | 사람에게 브라우저를 넘기고 돌려받을 때까지 기다린다 | `budeul-browser request-help sign_in "네이버에 로그인해 주세요"` |

```sh
budeul-browser act fill e7 "한강 공원"                   # 단계 하나를 짧게
budeul-browser act --until-text "한강공원" '{"do":"fill","ref":"e7","text":"한강 공원"}' '[{"do":"press","key":"Enter"}]'
budeul-browser extract form --ref e40
```

### 역할과 이름으로 바로 조작하기

`act`와 `preflight`에서 `click`, `fill`, `select`, `check`, `uncheck`, `hover`는 요소 번호 대신 역할과 접근성 이름을 함께 받을 수 있다. `--tab`과 `--until-text`는 동작 앞에, `--role`과 `--name`은 동작 뒤에 쓴다.

```sh
budeul-browser act fill --role textbox --name "검색어" "한강 공원"
budeul-browser act --until-text "검색 결과" click --role button --name "검색"
budeul-browser preflight click --role button --name "신청하기"
```

MCP의 `act` 인자와 CLI의 JSON 입력에도 같은 형식을 쓴다.

```json
{"steps":[{"do":"fill","role":"textbox","name":"검색어","text":"한강 공원"},{"do":"click","role":"button","name":"검색"}]}
```

이름은 연속 공백을 정리한 뒤 대소문자를 구분해 전체가 일치해야 한다. 일치하지 않으면 `not_found`, 여러 개이면 `ambiguous_target`으로 멈춘다. 후보를 `snapshot`이나 `find`에서 확인한 뒤 한 개의 ref를 지정한다. 기존 승인과 제어권 규칙도 동일하게 적용한다.

### 이미지로 조작하고 파일 주고받기

```sh
budeul-browser snapshot --visual --save view.jpg
budeul-browser act pointer s42 320 180
# 새 화면을 관찰한 뒤 캔버스 안에서 끌기
budeul-browser snapshot --visual --save next.jpg
budeul-browser act pointer s44 80 120 260 140

budeul-browser act upload e7 ./sample.txt
budeul-browser act upload --role button --name "File input" ./sample.txt
budeul-browser extract downloads
budeul-browser extract downloads --file-id "$id" --save out.csv
```

| 도구 | MCP 인자 예 | 동작 |
|---|---|---|
| snapshot | `{"visual":true}` | 접근성 정보, 화면 번호, CSS 크기 및 JPEG image 블록 |
| act | `{"steps":[{"do":"pointer","snapshot_id":"s42","x":320,"y":180}]}` | 최상위 문서에서 해당 위치를 확인하고 클릭. `"to":[400,230]`을 추가하면 같은 캔버스 안에서 드래그 |
| act | `{"steps":[{"do":"upload","ref":"e7","filename":"sample.txt","content_base64":"dGVzdA=="}]}` | 보이는 파일 입력에 4바이트 시험 파일 선택. 서버 경로를 받지 않음 |
| extract | `{"what":"downloads"}` | 작업 공간의 최신 다운로드 최대 100개와 파일 ID |
| extract | `{"what":"downloads","file_id":"목록의 64자리 ID"}` | 선택한 파일을 Base64가 든 resource 블록으로 반환 |

이미지는 기본으로 꺼져 있다. 좌표는 화면 왼쪽 위 기준 CSS 픽셀이며, 화면이 바뀌면 다시 관찰한다. 민감 출처와 사람 확인 화면, 사용자가 조작한 문서에서는 거절될 수 있다. 이미지가 필요한 클라이언트는 MCP image 블록을 모델에 전달해야 한다. 제어 소켓의 스크린샷 권한은 공유할 필요가 없다.

파일을 선택하는 순간 웹페이지가 내용을 읽을 수 있다. 허가받은 파일만 선택하고 `file_transfer` 승인 요청이 나오면 중지한다. 업로드는 일반 파일 하나당 512 KiB이고 요청 본문 전체의 제한도 적용된다. 다운로드가 완료되면 목록을 다시 읽고 8 MiB 이하의 파일을 새 경로에 저장한다. CLI에서 `--json`으로 요청하면 첨부 본문도 출력되므로 로그에 남기지 않는다. 공유 토큰 보유자는 해당 작업 공간의 다운로드를 읽을 수 있다.

## QA

브라우저 검증은 `qa/`에 모여 있다. Terra 6.1과 Luna가 과제를 완수했는지는 `qa/run.sh eval`, Chromium 동작은 `scripts/e2e.sh`, 모델 없는 대기 시간은 `qa/run.sh bench`로 확인한다. 모델 평가의 기본 대상은 로컬 페이지다. 네이버 지도·네이버 쇼핑/스마트스토어·쿠팡은 공개 UI의 후보 선택·조건 변경·옵션 확인을 시험한다. [실행 방법과 판정 기준](qa/README.md)

## 라이선스

프로젝트는 `UNLICENSED`다. 데스크톱 설치본에는 Electron 라이선스와 Chromium의 제삼자 고지를 포함한다. 서버 이미지는 Debian 패키지를 각 라이선스에 따라 다시 배포한다. viewer 페이지는 noVNC(MPL-2.0)를 담는다. `deploy/k8s/seccomp/`의 프로필은 containers-common(Apache-2.0)의 기본 프로필에서 만들었다.
