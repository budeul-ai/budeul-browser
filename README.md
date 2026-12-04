# nodeul-browser

AI 에이전트가 쓰는 브라우저 컨테이너다. 가상 X display(Xvnc) 위의 Debian Chromium을 작은 Rust daemon이 Chrome DevTools Protocol(CDP)로 조종한다. 에이전트 인스턴스마다 컨테이너가 하나이고, 프로필(로그인, 쿠키, 열린 탭)은 volume에 남는다. 사람은 같은 화면을 라이브 뷰로 보고, 필요하면 브라우저를 넘겨받아 로그인하거나 결제를 확인한 뒤 돌려준다.

목적은 Agent Navigator의 에이전트가 로그인한 서비스를 사람처럼, 적은 모델 턴으로 쓰는 것이다. 모델은 다섯 도구로 페이지를 평문 개요로 읽고, 여러 단계를 한 호출에 하고, 그 결과 페이지를 같은 답에 받는다.

첫 구현과 그 검증(unit test, 끝에서 끝 시험 176개)이 끝났다(2026-12-04). Kubernetes 예시는 클러스터에서 돌려 보지 않았다.

- 최종 구조, 의도, 안전, 잰 성능, 기본값, 설정: [아키텍처](docs/architecture.md)
- 계약과 규칙, 결정의 기록: [설계](docs/design.md)
- 모델 QA: [qa/](qa/README.md)
- 만든 과정(계획, 검토, 고친 기록): [docs/process/](docs/process/README.md)
- 이 저장소에서 일하는 사람과 에이전트를 위한 명령과 검증: [AGENTS.md](AGENTS.md)

## 구조

```
browser pod (one container)
  nodeul-browserd (Rust) --+-- Xvnc :0 (RFB on a Unix socket) <-- live view relay, TCP 7310
                           |-- openbox
                           `-- Chromium (headful) <== CDP over a pipe, no CDP port
  agent.sock: five tools    control.sock: everything    TCP 7310: both, with tokens
  /data volume: profile/ downloads/ journal/ trace/
  nodeul-browser: CLI and MCP server (stdio)
```

crate마다의 일과 도구 호출의 길은 [아키텍처 §2](docs/architecture.md#2-구조)에 있다.

## 빌드와 실행

podman, curl, openssl이 필요하다. Rust는 `rust-toolchain.toml`의 판을 rustup이 스스로 깐다. binary는 host에서 정적 musl로 cross-compile한다. 컨테이너 안에서는 아무것도 컴파일하지 않는다.

```sh
scripts/build.sh            # podman machine의 아키텍처로 정적 binary
scripts/build.sh --amd64    # linux/amd64로
scripts/image.sh            # 빌드한 뒤 localhost/nodeul-browser:dev
scripts/run.sh              # 컨테이너 nodeul-browser-dev, 127.0.0.1:17310
scripts/live.sh             # 그 컨테이너의 라이브 뷰를 이 Mac의 브라우저로 연다
scripts/run.sh --stop       # 컨테이너와 token secret을 지운다. volume은 남는다
scripts/check.sh            # 정적 검사: 형식, lint, unit test, 의존성, script, deploy/k8s, viewer
scripts/e2e.sh              # 끝에서 끝 시험(약 13분). 쓴 컨테이너와 volume을 지운다
```

`scripts/run.sh`는 개발용 token을 `.dev-tokens.env`(mode 600, git이 무시한다)에 한 번 만들고, daemon에는 그 사용자만 읽는 파일로 준다. token은 화면에도 명령줄에도 내지 않는다.

```sh
# host에서 HTTP로: token은 header 파일이나 stdin으로
sed -n 's/^NODEUL_BROWSER_CONTROL_TOKEN=/Authorization: Bearer /p' .dev-tokens.env |
  curl -H @- http://127.0.0.1:17310/v1/info

# 컨테이너 안에서 CLI로: socket을 쓰므로 token이 필요 없다
podman exec nodeul-browser-dev nodeul-browser info                          # control: daemon 사용자
podman exec --user 65534:65534 nodeul-browser-dev nodeul-browser snapshot   # 도구: nobody
```

에이전트 대신 도는 것(MCP 서버, CLI의 도구 명령)은 컨테이너 안에서 nobody(65534)로 돌린다. 그 사용자는 도구만 받는 `agent.sock`을 열 수 있고, 모든 것을 받는 `control.sock`과 token 파일은 열지 못한다. Claude Code에서는 `.mcp.json`에 이렇게 둔다.

```json
{"mcpServers": {"browser": {"command": "podman",
  "args": ["exec", "-i", "--user", "65534:65534", "nodeul-browser-dev", "nodeul-browser", "mcp"]}}}
```

daemon의 설정 변수는 [아키텍처 §7](docs/architecture.md#7-설정)에 있다.

## 라이브 뷰 열기

`scripts/live.sh`는 컨테이너 안의 CLI로 controller token(1시간)을 만들어, token을 화면에 내지 않고 이 Mac의 기본 브라우저로 라이브 뷰를 연다. `scripts/live.sh viewer`는 보기만 하는 링크다. 열린 페이지에서 "Take control"로 브라우저를 가져가 로그인 등을 하고 "Hand back"으로 돌려준다. 에이전트가 도는 동안 사람의 입력은 버려지고, 사람이 쥔 동안 에이전트의 도구는 `human_in_control`로 거절된다.

손으로 할 때는 이렇다. live token은 `/live/#token=<live token>`으로 연다(fragment라 서버로 가지 않는다).

```sh
podman exec nodeul-browser-dev nodeul-browser live-token controller --label 김철수 --ttl 600 --out /tmp/live
podman exec nodeul-browser-dev nodeul-browser live-token revoke 7     # 일찍 거두기. 쥐고 있던 사람은 브라우저를 잃는다
podman exec nodeul-browser-dev nodeul-browser state                    # 누가 쥐었는지, 도움 요청, 탭
```

붙여넣기(Cmd+V, 그 밖은 Ctrl+V), 한국어 입력기, 클립보드와 trace의 규칙, 승인의 흐름은 [아키텍처 §4](docs/architecture.md#4-사람과-안전)에 있다.

## 다섯 도구

MCP, CLI, HTTP(`POST /v1/tools/<이름>`)가 같은 인자를 받고 같은 글을 돌려준다. 결과의 모양은 [아키텍처 §3](docs/architecture.md#3-도구), 인자와 규칙의 전부는 [설계 §4](docs/design.md#4-모델이-쓰는-도구)에 있다.

| 도구 | 하는 일 | CLI 예 |
|---|---|---|
| `snapshot` | 페이지 또는 지정한 패널을 접근성 트리의 개요로 읽는다. 행동할 수 있는 요소에 `[ref=eN]` | `nodeul-browser snapshot`, `nodeul-browser snapshot --ref e59` |
| `act` | 1~20단계를 차례로 하고, 기다리고, 결과 페이지를 같은 답에 싣는다 | `nodeul-browser act goto https://www.naver.com` |
| `find` | 화면 밖과 프레임 안까지 요소를 찾는다 | `nodeul-browser find "결제하기" --role button` |
| `extract` | 행동하지 않고 글, 링크, 표, 양식을 읽는다 | `nodeul-browser extract text --max-chars 4000` |
| `request_help` | 사람에게 브라우저를 넘기고 돌려받을 때까지 기다린다 | `nodeul-browser request-help sign_in "네이버에 로그인해 주세요"` |

```sh
nodeul-browser act fill e7 "한강 공원"                   # 단계 하나를 짧게
nodeul-browser act --until-text "한강공원" '{"do":"fill","ref":"e7","text":"한강 공원"}' '[{"do":"press","key":"Enter"}]'
nodeul-browser extract form --ref e40
```

## QA

`qa/`는 작은 모델(Claude Code의 Haiku 5.5)에게 MCP 서버 하나만 주고 실제 한국 서비스(Naver 지도, Naver 쇼핑, Naver 검색, Kakao 지도, Gmarket, Yes24)와 fixture에서 작업을 시킨다. 같은 작업을 agent-browser와 비교한다. 2026-12-04, Naver 쇼핑이 아닌 아홉 과제(n=3)에서 실행 하나의 중앙값은 모델 응답 4 대 9, 도구 호출 3 대 11, 세션 토큰 77,275 대 305,401, wall 24.3 대 26.2초였다. 수와 조건은 [아키텍처 §5](docs/architecture.md#5-성능과-효율), 방법은 [qa/README.md](qa/README.md)에 있다. 실행마다의 기록과 떨어진 실행의 원인은 위의 만든 과정 기록에 있다. 결과(`qa/results/`)는 git에 넣지 않는다.

## 라이선스

아직 라이선스를 정하지 않았다(`UNLICENSED`). 이미지는 Debian 패키지를 각자의 라이선스로 다시 배포한다. viewer 페이지는 noVNC(MPL-2.0)를 담는다. `deploy/k8s/seccomp/`의 프로필은 containers-common(Apache-2.0)의 기본 프로필에서 만들었다.
