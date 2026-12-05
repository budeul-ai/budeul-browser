# nodeul-browser: 코딩 에이전트를 위한 안내

## 제품 목표

**nodeul-browser는 실제 웹 화면을 조작해 과제를 끝내고, 그 결과를 화면에서 확인하는 일에 특화한다.**

웹 검색(`websearch`)과 페이지 조회(`webfetch`)만으로 끝낼 수 없는 업무가 대상이다. 예를 들어 네이버 지도에서 식당과 시간을 골라 예약 양식을 제출하고 예약 내역을 확인하거나, 쇼핑몰에서 상품 옵션과 수량을 선택해 주문하고 주문번호를 확인한다.

## 구현 개요

AI 에이전트가 쓰는 브라우저 컨테이너다. Rust daemon이 Xvnc 위의 Chromium을 CDP pipe로 몰고, 모델에게 다섯 도구를 MCP, CLI, HTTP로 내준다.
먼저 [docs/architecture.md](docs/architecture.md)를 읽는다. 계약은 [docs/design.md](docs/design.md)다. 동작을 바꾸면 design.md를 먼저 고치고 architecture.md도 맞춘다. 과정의 기록(계획, 노트, 검토)은 [docs/process/](docs/process/README.md) 아래에 둔다.

## 구성

- `crates/nb-api`: 요청, 결과, 도구 스키마와 모델이 읽는 설명(`src/tools/`, `src/schema.rs`), 오류 코드와 다음 단계 문장(`src/error.rs`).
- `crates/nb-cdp`: Chromium debugging pipe 위의 CDP client. protocol 타입은 쓰는 것만 손으로 쓰고 모르는 field는 무시한다. feature `fake`는 시험용 가짜 브라우저다.
- `crates/nb-driver`: 탭 모델, snapshot, ref, 행동과 기다림, `find`, `extract`, 페이지 안 script `page.js`.
- `crates/nb-guard`: 승인 guard(단계 분류, 범주별 정책, 엄격 origin, 승인과 binding).
- `crates/nb-live`: 라이브 뷰(입력 filter가 있는 RFB relay, live token, noVNC를 담은 내장 viewer).
- `crates/nb-daemon`: `nodeul-browserd`. Xvnc, openbox, Chromium 감독(`src/display.rs`, `src/browser.rs`), HTTP API와 scope와 token(`src/http/`), 제어 상태, journal, trace.
- `crates/nb-cli`: `nodeul-browser`. CLI와 stdio MCP 서버.
- `qa/fixtures/server`: 시험용 fixture 서버. 제품 이미지에는 넣지 않는다.
- `qa/e2e`: host에서 컨테이너의 HTTP API를 상대로 도는 끝에서 끝 시험. `scripts/e2e.sh`가 돌린다.
- `scripts/`: 정적 검사(`check.sh`), 빌드, 이미지, 실행, fixture, e2e, 라이브 뷰, k8s 점검 script. 공통 부분은 `scripts/common.sh`.
- `image/`: Containerfile(패키지마다 이유), Chromium 관리 정책, openbox 설정.
- `deploy/k8s/`: 예시 manifest와 Localhost seccomp 프로필. 맨 위 `kustomization.yaml`이 짜임을 말한다.
- `qa/fixtures/site/`: e2e와 QA의 fixture 사이트. `qa/evals/`: 모델 수행 평가, `qa/benchmarks/`: 모델 없는 계측. `docs/`: 문서.
- 도구 설정: 루트의 `rustfmt.toml`, `clippy.toml`, `deny.toml`, `.taplo.toml`, `rust-toolchain.toml`(Rust 판과 두 musl target), 그리고 `.cargo/config.toml`(musl target의 linker `rust-lld`와 alias `cargo lint`).

## 끝내기 전의 검사

```sh
scripts/check.sh            # 늘. 컨테이너 없이 돈다
scripts/build.sh --amd64    # Rust 코드나 의존성을 바꿨을 때. amd64의 정적 musl binary
scripts/e2e.sh              # daemon, driver, guard, live, CLI, 이미지, fixture를 바꿨을 때. 약 13분
```

`scripts/check.sh`는 차례로 `cargo fmt --all --check`, `taplo fmt --check`, `cargo lint`(= clippy `--workspace --all-targets -- -D warnings`), `cargo test --workspace`, `cargo deny check`, `shellcheck -x scripts/*.sh qa/run.sh`, QA 채점기 단위 시험(`qa/run.sh selftest`)과 계측 JS 구문 검사, `scripts/k8s-check.sh`, viewer의 Node 시험을 돌리고 처음 실패에서 멈춘다. 형식은 `--check` 없이 돌려 고친다. 필요한 것: taplo, cargo-deny, shellcheck, kustomize나 kubectl, PyYAML이 있는 python3, Node 22.7 이상. e2e case는 `#[ignore]`라 `cargo test`에서는 컴파일만 된다. `cargo deny check`는 cc, cmake, pkg-config, bindgen을 거절한다.

`scripts/e2e.sh`는 이 Mac의 아키텍처로 binary와 이미지를 빌드한 뒤 돈다. `scripts/e2e.sh --no-build NAME…`은 이름에 NAME이 든 case만 돌린다. 만든 컨테이너, volume, secret은 끝나면 스스로 지운다.

## 지킬 것

- token 값은 출력하지 않고, log에 남기지 않고, script가 만드는 비밀 파일(`.dev-tokens.env`, podman secret, mode 0600 파일) 밖에 쓰지 않는다. 명령줄에도 넣지 않는다. curl에는 header 파일이나 stdin으로 준다(`curl -H @-`). CLI는 `--out FILE`과 `act --approval-file FILE`을 쓴다.
- host 포트 9222는 소유자의 Chrome이다. 쓰지 않는다.
- 이 프로젝트가 만들지 않은 podman 이미지, 컨테이너, volume은 지우지 않는다. `podman image prune`, `podman system prune`도 쓰지 않는다. 자기가 만든 것은 끝나면 지운다(`scripts/run.sh --stop`은 컨테이너와 secret만 지우고 volume은 남긴다).
- volume `nodeul-browser-naver-profile`에는 소유자의 로그인이 있다. 묻지 않고 mount, 복사, 삭제하지 않는다.
- 실제 사이트에서: 에이전트는 로그인하지 않는다. 부하를 낮게 둔다. 구매, 결제, 주문, 보내기를 누르지 않는다.
- CAPTCHA와 봇 확인은 풀지도 지나가지도 않는다. 자동화 신호를 감출지는 소유자가 정할 열린 결정이다(design.md §15 2행). 정하기 전까지 감추지 않고, 감추는 flag나 script를 만들거나 시험하지 않는다.
- 커밋과 push는 요청받았을 때만 한다. git worktree를 만들지 않고 이 checkout에서 일한다.
- 컨테이너 안에서 빌드하거나 Rust를 깔지 않는다. host에서 cross-compile한 binary를 넣는다(`scripts/image.sh`).
- 컨테이너 안에서 에이전트 대신 도는 것(`nodeul-browser mcp`, 도구 subcommand, fixture 서버)은 nobody로 돌린다(`podman exec --user 65534:65534`). daemon 사용자(`browser`, uid 1000)로는 daemon, Chromium, 제어 호출만 돌린다.

## 코드 규칙

- C 의존성과 TLS가 없다. binary는 `rust-lld`로 link한 정적 musl이다.
- 의존성은 `[workspace.dependencies]`에, 되도록 default features를 끄고 더한다.
- 작은 module, 죽은 코드 없음, `todo!` 없음. `unwrap`과 `expect`는 시험에서만 쓴다(`nb-e2e`는 시험 코드라 panic으로 case를 떨어뜨린다). 오류는 맥락을 싣는다.
- daemon은 가볍게 둔다: Tokio thread 하나, 적은 task, hot path에서 적은 할당.

## 이름과 포트

- 이미지: `localhost/nodeul-browser:TAG`. 기본 tag는 `dev`, amd64는 `dev-amd64`.
- 컨테이너: `nodeul-browser-dev`(`scripts/run.sh`, 127.0.0.1:17310), `nodeul-browser-e2e`(17312). volume은 `<컨테이너>-data`, podman secret은 `<컨테이너>-agent-token`과 `<컨테이너>-control-token`이다.
- 새 이름은 `nodeul-browser-`로 시작하고, host 포트는 127.0.0.1의 173xx다(`scripts/e2e.sh`와 `scripts/live.sh`가 검사한다). 다른 tree를 나란히 시험할 때는 `NODEUL_BROWSER_IMAGE_TAG`, `NODEUL_BROWSER_E2E_NAME`과 `_PORT`를 쓴다. QA는 17320~17329와 volume `nodeul-browser-qa-profile-<site>`를 쓴다(`qa/README.md`).
- daemon은 컨테이너 안 TCP 7310에 HTTP API와 라이브 뷰(`/live/`)를 낸다. socket은 `/run/nodeul-browser/agent.sock`(도구만)과 `control.sock`(모두)이다.
- fixture origin은 컨테이너 안의 `http://127.0.0.1:18080`과 `http://localhost:18081`이고 host에 내지 않는다. dev 컨테이너에서는 `scripts/run.sh --allow-loopback` 뒤 `scripts/fixture.sh`로 띄운다.
- 라이브 뷰는 `scripts/live.sh`로 연다. token을 화면에 내지 않는다.

## 자세한 것은

- script의 쓰임, 인자, 환경 변수: 각 `scripts/*.sh`와 `qa/run.sh`의 머리 주석.
- CLI의 subcommand, flag, 환경 변수, 종료 코드: `nodeul-browser --help`, `nodeul-browser act --help`.
- design.md: 도구 계약 §4, driver §5, 제어와 라이브 뷰 §6, 승인 §7, daemon 인터페이스, CLI, MCP §8, 이미지와 Chromium 정책 §9, Kubernetes §10, 빌드와 시험 §14, 열린 결정 §15, 위험 §16.
- daemon의 설정 변수: architecture.md §7. QA 실행 및 채점: `qa/README.md`. fixture 사이트와 endpoint: `qa/fixtures/site/README.md`. 사람을 위한 빌드와 실행: `README.md`.
