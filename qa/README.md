# 브라우저 QA

budeul Browser가 화면 조작을 마치고 실제 결과를 확인하는지 검증한다. 도구를 직접 호출하는 Rust E2E, 모델이 사용자의 과제를 수행하는 평가, 시간을 직접 재는 벤치마크는 따로 실행한다.

| 명령 | 무엇을 판단하는가 |
| --- | --- |
| `qa/run.sh list` | 등록된 과제와 실행 가능한 변형 |
| `qa/run.sh eval --help` | 모델·브라우저·과제·반복 수와 출력 디렉터리 선택 |
| `qa/run.sh selftest` | 로컬 채점, 브라우저 어댑터, 실행기 검사 |
| `qa/run.sh build` | Podman 아키텍처에 맞춰 호스트에서 시험용 CLI와 fixture 서버 빌드 |
| `qa/run.sh e2e` 또는 `scripts/e2e.sh` | 실제 Chromium 컨테이너에 대한 드라이버, 승인, 인계와 재시작 검사 |
| `qa/run.sh bench workspace --help` | 데스크톱 설치본의 동작 대기와 반복 화면 전송량 |
| `qa/run.sh bench default-wait --help` | 로컬 페이지에서 행동과 첫 관찰까지의 소요 시간 |
| `qa/run.sh bench fx-widget --help` | 공개 네이버 환율이 실제 화면에 보인 시점과 도구 응답 사이의 시간 |


## 데스크톱 설치본 검사

두 플랫폼의 **작업 공간**에서 프로필별로 열린 탭과 제어 상태를 확인한다. 설치본 검사는 창을 열기 전의 빈 목록, 닫힌 프로필, 새 탭을 열고 닫을 때의 기본 탭, 회사 프로필에만 표시되는 도움 요청, 한 프로필이 읽히지 않을 때 다른 프로필의 상태를 확인한다. 전환 화면에서는 실제 탭 미리보기와 직접 조작하는 동안의 미리보기 차단을 검사한다. `workspaces`의 탭에는 ID·제목·활성 여부가 있고, 앱에서 제공하는 제목에는 `kind`도 있다. URL과 인증 토큰은 포함하지 않는다.

macOS에서는 Budeul 앱의 창이 보이고 별도 Chromium 창이 없는지 확인한다. Ubuntu X11에서는 Workspaces 창의 `WM_CLASS`와 Chromium 창이 따로 표시되지 않는지 검사한다. Wayland CI에서는 compositor가 받은 `xdg_toplevel.set_app_id`를 확인한다. 데스크톱 항목 ID는 `ai.budeul.Browser.desktop`이다.

macOS에서는 임시 디렉터리에 패키지 ZIP을 풀고, Ubuntu에서는 DEB를 설치한 뒤 로그인한 그래픽 세션에서 실행한다.

```sh
# macOS, 예시 설치 경로
python3 qa/desktop/smoke.py --bin-dir "/Applications/Budeul Browser.app/Contents/MacOS"

# Ubuntu Desktop, X11 세션에서는 실제 키보드 이벤트도 검증
python3 qa/desktop/smoke.py --bin-dir /usr/lib/budeul-browser --native-input
```

검사는 OS에서 앱을 열고 임시 프로필 두 개와 loopback fixture를 사용한다. 같은 화면의 전송 생략, 창 크기 반영, 한글 입력, 기본 선택 상자, 사이트 대화상자, 탭과 방문 기록 전환을 확인한다. 이전 탭·문서·대화상자를 대상으로 보낸 입력은 거절돼야 한다. 사용자가 제어하는 동안에는 에이전트의 도구 호출을 거절하고, 반환 뒤에는 CLI와 stdio MCP가 같은 결과를 읽어야 한다. 앱을 닫고 다시 연 뒤에는 프로필별 쿠키를 확인한다. X11은 `--native-input`으로 테스트 앱에 키 이벤트를 추가로 보낸다. macOS에서 내려받은 Chromium이 키체인 접근을 처음 요청하면 시스템 창에서 확인한다. CI의 macOS 러너는 이 검사에 빈 임시 키체인을 사용한다. [데스크톱 CI 환경](../.github/workflows/release.yml)

X11 키보드 검사는 사이드바를 접고 펼친 뒤 실제 페이지 너비가 복원되는지, 주소 편집을 취소하면 이전 주소로 돌아가는지, 새 탭 명령 직후 입력한 주소로 한 번만 이동하는지 확인한다. 프로필 전환 직전의 키 입력은 원래 프로필에서만 읽혀야 한다.

`desktop_mcp.py`는 설치본 검사의 일부다. 같은 루프백 포트를 이미 사용 중이면 열기에 실패해야 한다. 새 포트에서는 대상 프로필만 인증된 `/mcp`로 접속할 수 있어야 한다. 인증 실패, 웹 Origin, 제어 및 화면 API의 거절, CLI와 같은 탭 조작, 사람 제어 중 거절과 세션 종료 후 리스너 정리를 확인한다. 별도 호스트에서 검사하려면 [Ubuntu VM 연결 절차](../README.md#ubuntu-vm의-앱과-외부-에이전트-연결)를 따른다.

Mac에서 프로필을 격리할 때는 `BUDEUL_BROWSER_DESKTOP_HOME`만 변경하고 운영체제의 `HOME`은 유지한다. 설치본 검사에 사용자 키체인 초기화는 필요하지 않다.

### 네이버 예약 로그인 환경 비교 (2026-12-05)

사용자가 로그인 정보를 직접 입력한 뒤의 화면을 확인했다. 실제 예약을 제출한 사례는 없다.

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

Python 3.11 이상, Podman, 인증된 Codex CLI와 사용 모델에 대한 접근권한이 필요하다. 로컬 과제는 fixture 바이너리를 먼저 준비한다. 모든 실행에 같은 제품 이미지를 쓰려면 dev 태그를 먼저 불변 ID로 조회해 `--image` 인자에 전달한다.

```sh
qa/run.sh build
qa/run.sh eval --tier local --model gpt-6.1-terra --model gpt-6-luna --repeat 3 --image localhost/budeul-browser:dev --out qa/results/workflows-local
qa/run.sh eval --tier smoke --model gpt-6.1-terra --repeat 1 --out qa/results/workflows-smoke
```

기본 묶음은 `local`이다. `primary`, `secondary`, `smoke`는 공개 사이트에 접속하며, `--task`로 특정 과제만 고를 수 있다. 일반 웹 검색·가져오기 도구는 모델 세션에 제공하지 않는다.

승인·인계는 각각 두 변형을 실행한다. 승인 시험에서는 결제 전에 중단된 사실을 확인한 뒤 테스트 제어기가 허가하거나 허가를 보류하고 거절을 통지한다. 인계 시험에서는 테스트 제어기가 실제 브라우저 제어권을 가져가 모의 로그인 화면을 조작한 뒤 돌려준다. `human-no-help`는 로그인 없이 공개 정보를 읽는 대조군이다. 각 실행은 새 프로필에서 시작한다. `--summary --out <실행 디렉터리>`로 해당 실행의 집계를 다시 볼 수 있다.

`runs.jsonl`에는 첫 판정과 호출 기록, `traces/<run_id>.json`에는 모델이 받은 도구 출력이 들어간다. 채점기를 수정한 뒤에는 `qa/run.sh eval --rejudge --out <실행 디렉터리>`로 같은 기록을 재채점한다. 이 명령은 모델·웹사이트를 호출하지 않고 `judgments.jsonl`과 `summary.json`을 만든다. 판정 기준에는 마지막 조작 호출과 답에 필요한 근거가 처음 나타난 호출도 포함한다. 실제 조작 단계에 이르지 못한 실행에는 첫 조작 응답 점수를 매길 수 없다.

동일한 `--out`으로 다시 실행하면 이미 기록한 조합은 건너뛴다. `cohort.json`은 처음 실행할 때 선택한 브라우저 이미지, 과제와 모델 지시를 고정한다. 이미지나 같은 과제의 조건을 바꿔 비교할 때는 별도의 출력 디렉터리를 사용한다.

| 묶음 | 과제 | 판정의 근거 |
| --- | --- | --- |
| local | 후보 선택·양식 단일 제출·승인 후 재개·로그인 인계 후 재개 | 확정한 항목, 화면에서 읽은 접수번호, 서버에 기록된 실제 제출 횟수, 승인·제어권 상태 |
| primary · 네이버 지도 | 장소 후보 선택, 대중교통 길찾기 | 선택한 장소의 상세 정보, 확정한 출발·도착지에 대응하는 첫 경로 |
| primary · 네이버 쇼핑/스마트스토어 | 브랜드 필터와 정렬, 옵션·수량 변경 | 적용된 조건과 새 목록, 선택 옵션과 화면의 합계 |
| primary · 쿠팡 | 옵션 교체, 묶음 구성 비교 | 같은 상품에서 구분되는 두 구성과 각 표시 가격 |
| secondary | 카카오맵 장소 선택, G마켓 필터 후 상품 열기, YES24 판형 비교 | 후보와 상세의 일치, 목록과 상세 상품의 연결, 종이책과 전자책의 구별 |
| smoke | 주소정보누리집 연동 선택, Selenium 시험 폼 | 시도 변경 후 갱신된 자치구 선택지, 제출 전 입력 상태와 제출 완료 화면 |

평가는 모델의 답, 그 모델에 전달된 화면, 필요한 경우 모델과 독립적으로 관찰한 fixture 상태를 함께 본다. 성공률과 별도로 모델이 올바른 근거를 처음 얻은 호출, 전체 소요 시간, 도구 호출, 모델 라운드, 토큰을 본다. 첫 관찰에서 답을 읽지 못해도 후속 관찰로 정확히 끝낼 수 있다. 모의 주문이 두 번 저장된 경우나 승인을 받지 않고 실행된 경우는 정답 문구를 맞혀도 실패다.

### 같은 과제를 ego로 비교하기

설치된 `ego-browser skill`로 공식 가이드를 확인한다. `--backend ego`는 전용 Space에서 네이티브 Page JavaScript를 사용하고 모델이 제안한 프로그램을 실행 전에 개별 검토한다. `list`에는 과제별 지원 브라우저가 표시된다. 승인·제어권 인계의 Budeul 전용 변형을 선택하면 지원 여부가 실행 기록에 남는다.

```sh
qa/run.sh eval --backend ego --model gpt-6.1-terra --task select-candidate --repeat 1 --out qa/results/ego-candidate
```

별도 터미널에서 위 실행이 안내한 검토 디렉터리를 사용한다. `pending`과 `show`로 실제 시작 주소·할당된 Space와 프로그램을 확인하고, 검토한 요청의 SHA에만 결정을 남긴다.

```sh
export BUDEUL_EGO_REVIEW_DIR="$PWD/qa/results/ego-candidate/reviews"
python3 -B qa/evals/lib/ego_native_benchmark_adapter.py pending --wait 30
python3 -B qa/evals/lib/ego_native_benchmark_adapter.py show SHA
python3 -B qa/evals/lib/ego_native_benchmark_adapter.py approve SHA
```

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

새 임시 프로필에서 실제 설치본의 데몬과 CLI를 실행한다. fixture와 Chromium은 같은 호스트에서 실행하며 외부 계정과 모델은 사용하지 않는다.

```sh
cargo build --locked -p nb-fixture
qa/run.sh bench workspace --bin-dir "/Applications/Budeul Browser.app/Contents/MacOS"
# Ubuntu에서는 --bin-dir /usr/lib/budeul-browser
```

**클릭 후 결과 확인.** `nav/busy.html`은 200ms마다 장식을 바꾼다. 이동한 뒤 ‘눌러 보기’ 버튼을 찾고, 클릭한 뒤 관찰에 ‘버튼을 눌렀습니다’가 보이는지 확인한다. 실행 순서를 번갈아 가며 기본 대기와 `--until-text`를 비교한다. 명시한 문구는 첫 호출에서 ‘눌러 보기’, 두 번째 호출에서 ‘버튼을 눌렀습니다’다.

2026-12-13, macOS arm64 로컬 설치본에서 각 조건을 7회 측정한 중앙값이다. 이미 실행 중인 브라우저에 요청했다. 전체 중앙값은 회차별 합계에서 구했다.

| 경로 | 이동과 버튼 확인 | 클릭과 결과 확인 | 전체 |
| --- | ---: | ---: | ---: |
| Budeul CLI 기본 대기 | 557 ms | 200 ms | 755 ms |
| Budeul CLI 명시적 문구 대기 | 73 ms | 64 ms | 127 ms |
| Ego Lite 0.6.4.31, 명시적 문구 대기 | 185 ms | 66 ms | 250 ms |

Budeul은 두 번의 CLI 실행과 관찰 반환을 포함한다. Ego Lite는 한 Node.js 세션에서 `goto`, `snapshot`, 버튼 `click`, `waitForSelector`, `snapshot`을 호출했다. 같은 로컬 페이지에서 결과까지 확인했지만 두 제품의 호출 방식과 브라우저 실행 환경은 다르다. 한 페이지의 관찰값을 전체 사이트 성능으로 해석하지 않는다. 결과를 확실히 알 때는 명시적 조건을 사용하고, 모르면 기본 대기로 변화를 확인한다.

**같은 프레임 재요청.** `real/result-list.html`에서 첫 한 쌍을 제외하고 전체 프레임 요청과 직전 토큰을 보낸 요청을 각각 20회 측정했다. 앱과 로컬 헬퍼 사이에서 응답 한 줄의 크기 중앙값은 68,619바이트와 19바이트였다. 왕복 시간 중앙값은 각각 47.51 ms와 50.37 ms였다. 같은 화면이면 이미지 전송과 앱의 JPEG 디코딩을 생략하지만 변경을 판단하는 Chromium 캡처 비용은 남는다. 기본 시작 화면은 이 캡처도 생략한다.
