<a href="../README.md"><img src="../packaging/desktop/icon.svg" alt="budeul Browser 홈" width="36" height="36"></a>

# 사이트 플러그인

[공식 패키지](https://github.com/budeul-ai/budeul-browser-plugins) · [사내 ERP 예제](https://github.com/budeul-ai/budeul-browser-plugins/tree/main/examples/erp) · [개발 가이드](https://github.com/budeul-ai/budeul-browser-plugins/blob/main/AUTHORING.md) · [검증 절차](../qa/site-plugins/README.md)

플러그인은 브라우저에서 반복하는 작업을 CLI와 MCP 도구로 제공한다. 작성자는 자신의 저장소에 `plugin.json`과 필요한 동작 파일을 올린다. 사용자는 브라우저를 다시 빌드하거나 공식 목록에 등록할 필요가 없다.

`budeul-browser plugin install --help`에 `--package`와 `--ref`가 표시되는 버전의 CLI, 런처, 데몬을 함께 사용한다. Git 설치에는 Git이 필요하며 SSH 주소에는 OpenSSH와 미리 검증한 호스트 키가 필요하다. 이전 배포본 v0.1.2에는 외부 설치 기능이 없다.

## 사내 Git 저장소에서 설치

소유자 계정으로 아래 명령 중 하나를 실행한다. 이름만 쓰면 공식 Git 저장소 또는 등록한 미러에서 찾는다. 로컬 폴더에는 `./erp`처럼 상대 경로나 절대 경로를 사용한다. `plugin check`와 `plugin pack`은 로컬 파일만 읽는다. Git 저장소 루트에 패키지 하나만 있으면 `--package`를 생략한다. 비공개 저장소에는 현재 계정의 SSH 에이전트나 HTTPS 자격 도우미를 사용한다. Git URL에 비밀번호와 토큰을 넣지 않는다.

```sh
# 사내 배포본
budeul-browser plugin install git+ssh://git@git.example.com/platform/browser-plugins.git \
  --package internal/erp --ref v1.0.0

# 저장소 루트에 plugin.json이 있는 경우
budeul-browser plugin install https://git.example.com/team/erp.git

# 개발 중인 로컬 패키지
budeul-browser plugin check ./internal/erp
budeul-browser plugin install ./internal/erp

# GitHub의 예제 파일 검사와 설치
budeul-browser plugin install github:budeul-ai/budeul-browser-plugins/examples/erp
```

예제는 `https://erp.example.com`을 사용한다. 사내 주소와 화면 요소 이름을 바꿔 자신의 저장소에 배포한다. 같은 ID를 다른 저장소로 전환하려면 기존 패키지를 먼저 제거한다. 플러그인을 설치해도 어떤 작업 공간에도 자동으로 도구가 추가되지 않는다.

### 일반 프로필의 CLI와 MCP

다음은 로그인된 `company` 프로필을 사용하는 예다. 프로필이 없으면 데스크톱 헬퍼로 `budeul-browser-desktop create company`를 실행하고 사용자가 로그인한다.

```sh
budeul-browser plugin inspect acme-erp
ws=$(budeul-browser --profile company workspace ensure --thread-id orders-7)
budeul-browser --profile company workspace open "$ws" --plugins acme-erp
budeul-browser --profile company --workspace "$ws" plugin tools
budeul-browser --profile company --workspace "$ws" plugin tools acme_erp_search_orders
budeul-browser --profile company --workspace "$ws" --json plugin run acme_erp_search_orders \
  --args '{"query":"김예시"}'
budeul-browser --profile company --workspace "$ws" plugin run acme-erp get_order \
  --args '{"order_id":"ORD-77"}'
budeul-browser --profile company --workspace "$ws" mcp
```

- `--plugins acme-erp,acme-hr`로 서명 목록 확인 후 패키지의 활성 도구를 선택하거나 `--tools acme_erp_search_orders`로 일부만 선택한다. 두 옵션을 함께 쓰지 않는다. `--plugins`에서 선택한 패키지마다 활성 도구가 하나 이상 필요하다. `--tools`로 지정한 도구는 모두 사용 가능해야 한다. 일반 프로필에는 기본 다섯 도구가 유지된다. 로그인 환경이나 신뢰 범위가 다르면 별도 프로필을 사용한다.
- [HTTP MCP](../docs/agent-guide.md#share-a-workspace-from-an-ubuntu-vm)를 공유하려면 `workspace open`에 `--mcp-port`와 `--mcp-token-file`을 함께 지정한다. stdio와 HTTP 모두 `tools/list`에서 같은 도구와 입력 스키마를 제공한다. 현재 작업 공간에 허용한 도구만 호출할 수 있다. 플러그인 관리 명령은 모델에 제공하지 않는다.
- `plugin tools`는 현재 연결의 활성 플러그인 도구만 나열한다. 이름을 붙이면 입력 스키마를 보여 준다. `--json`은 MCP와 같은 명세를 돌려준다. 소유자용 `plugin list`는 설치 단위의 목록이다.
- CLI는 `--args -`로 표준 입력의 JSON 객체를 받을 수 있다. 암호, 인증번호, 결제 정보, 쿠키와 토큰은 인자로 전달하지 않는다. 로그인이나 승인이 필요할 때는 실행을 멈추고 사용자에게 맡긴다. 재시도는 같은 논리 호출에 한해 기존 `--call-id` 또는 MCP `params._meta["ai.budeul.browser/callId"]`를 사용한다.
- [다중 작업 공간 서버](../docs/server.md)는 일반 프로필 모드로 시작하고 서버 안에서 `--profile company`를 `--run-dir /run/budeul-browser`로 바꾼다. 사설 IP를 쓰는 사이트는 데몬 시작 전에 운영자가 `BUDEUL_BROWSER_INTRANET_ORIGINS=https://erp.company.internal`처럼 정확한 HTTPS 출처를 지정한다. 해당 작업 공간에 허용한 로그인 플러그인의 선언과 겹치는 출처만 허용한다. 이 예외는 작업 공간을 닫을 때까지 기본 도구에도 적용된다. 배포의 방화벽·NetworkPolicy와 TLS 신뢰 설정을 별도로 확인한다.
- 중지나 삭제 즉시 도구를 숨기고 진행 중인 결과 반환을 막는다. 삭제 후 재설치한 패키지와 새로 추가한 도구는 작업 공간을 닫고 권한을 다시 지정해 연다.

## 외부 플러그인 작성

패키지 ID가 `acme-erp`, 동작 이름이 `search_orders`라면 MCP 도구 이름은 `acme_erp_search_orders`다. 같은 이름을 내장 도구나 다른 플러그인이 사용하면 설치를 거절한다.

```text
internal/erp/
├── plugin.json
└── actions/
    ├── search_orders.json
    └── get_order.json
```

[실행 가능한 예제](https://github.com/budeul-ai/budeul-browser-plugins/blob/main/examples/erp/plugin.json)의 `permissions`에 세션 종류·정확한 출처·허용 동작을 선언한다. `tools`에 설명, 닫힌 입력 스키마와 동작을 넣는다. 인라인 `steps` 또는 `action`으로 참조한 JSON 파일을 사용할 수 있다. 패키지 전체는 64 KiB, 도구는 최대 32개다. 다음은 단일 파일 패키지 예다.

```json
{
  "engine_api": 1,
  "id": "acme-erp",
  "version": "1.0.0",
  "permissions": {
    "session": "authenticated",
    "origins": ["https://erp.example.com"],
    "actions": ["navigate", "read"]
  },
  "tools": [{
    "name": "search_orders",
    "description": "고객명으로 주문 목록을 조회한다.",
    "inputSchema": {
      "type": "object",
      "properties": {"query": {"type": "string", "minLength": 1, "maxLength": 80}},
      "required": ["query"],
      "additionalProperties": false
    },
    "steps": [
      {"do": "goto", "url": "https://erp.example.com/orders", "query": {"query": "${query}"}},
      {"do": "extract", "role": "table", "name": "주문 목록", "path": "/orders",
       "query": {"query": "${query}"}, "fields": {"order_id": "주문번호", "status": "주문상태"}}
    ]
  }]
}
```

| 항목 | 규칙 |
| --- | --- |
| `session` | 로그인된 일반 프로필은 `authenticated`, 방문자 전용은 `public` |
| `inputSchema` | 문자열·정수·불리언 속성 최대 16개. 필수값, 기본값, 열거형 및 길이·범위 검사 |
| `goto` | 고정 HTTPS 주소. 쿼리 값은 별도 객체에서 URL 인코딩한다. |
| `fill`, `select` | 고유한 역할과 접근성 이름으로 대상 한 개를 찾는다. 값은 상수 또는 `${query}` 같은 전체 변수다. |
| `click`, `press` | 대상과 링크·양식을 재검증한다. `press`는 포커스가 일치하는 대상의 Enter만 지원한다. |
| `wait`, `extract` | 실제 화면에서 역할과 이름이 일치하는 요소를 기다린다. 표는 헤더로 선택한 열을 `items`에, 이름이 있는 영역은 캡션과 일치하는 값을 `fields`에 반환한다. |
| 실행 한계 | 도구당 2~20단계. `goto`로 시작해 `extract` 한 번으로 끝낸다. 일반 동작은 최상위 문서만 지원한다. 프레임, 팝업과 상품별 일치 검증은 아래 검색·상세 규칙을 참고한다. |

규칙에 실행 코드, 셸, 범용 브라우저 호출이나 로그인 비밀값을 넣을 수 없다. 설치기는 작업 트리 체크아웃 없이 해당 커밋의 일반 파일만 가져와 검증한다. 동작은 브라우저의 기본 승인·제어권 검사를 거친다. 출처 검사는 조작 대상과 읽는 문서에 적용한다. 페이지가 자체적으로 전송하는 모든 네트워크 요청을 차단하려면 네트워크 정책을 사용한다.

## 공식 네이버 지도와 쇼핑 공개 검색

[지도](https://github.com/budeul-ai/budeul-browser-plugins/blob/main/navermap/plugin.json)와 [쇼핑](https://github.com/budeul-ai/budeul-browser-plugins/blob/main/navershopping/plugin.json) 플러그인은 비로그인 브라우저에서 검색하고, 결과에서 고른 장소나 상품의 상세 정보를 확인한다. 사이트별 표기와 경로는 JSON에 둔다. Rust 실행기가 단계 순서, 대상 검증과 출력 형식을 관리한다. [허용하는 규칙](../crates/nb-plugin/src/rules.rs) · [도구 스키마](../crates/nb-api/src/site.rs) · [검증 방법](../qa/site-plugins/README.md)

### 첫 검색

이 변경이 포함된 앱과 CLI를 함께 사용한다. 데스크톱 앱을 실행한 뒤 같은 OS 계정으로 진행한다. 아래 예시는 macOS 기준이며 Ubuntu에서는 `bin=/usr/lib/budeul-browser`를 사용한다.

```sh
bin="/Applications/Budeul Browser.app/Contents/MacOS"
bb="$bin/budeul-browser"
"$bb" plugin install navermap@latest
"$bb" plugin install navershopping@latest
"$bin/budeul-browser-desktop" create public-x --public-search
ws=$("$bb" --profile public-x workspace ensure --thread-id app:thread-x)
"$bb" --profile public-x --json workspace open "$ws" \
  --plugins navermap,navershopping
"$bb" --profile public-x --workspace "$ws" --json plugin run navermap_search \
  --args '{"query":"정자역 회식","limit":3}'
```

공개 프로필은 대화 한 개에만 사용한다. `create`는 최초 한 번만 실행하고 같은 대화에는 같은 `--thread-id`를 쓴다. `ensure`는 작업 공간을 등록하고 ID를 출력한다. `open`으로 열 때 필요한 도구만 지정한다. 예를 들어 지도 목록만 필요하면 `--tools navermap_search`를 쓴다. 상세를 허용하려면 같은 사이트의 검색도 포함한다. 일반 프로필은 기존 다섯 도구를 유지한다.

- **stdio MCP**는 `"$bb" --profile public-x --workspace "$ws" mcp`로 연결한다. HTTP MCP가 필요하면 열 때 [공유 설정](../docs/agent-guide.md#share-a-workspace-from-an-ubuntu-vm)의 `--mcp-port`와 `--mcp-token-file`을 추가한다. 도구 변경은 작업 공간을 닫고 새 자격으로 열 때 적용한다.
- **다중 작업 공간 서버**는 새 데이터 경로에서 `BUDEUL_BROWSER_MULTI_WORKSPACE=1`과 `BUDEUL_BROWSER_PROFILE_KIND=public_search`를 설정한다. 컨테이너 안의 소유자 계정으로 두 패키지를 설치한다. 위 예시의 프로필 생성은 생략하고 `--profile public-x`를 `--run-dir /run/budeul-browser`로 바꾼다. `BUDEUL_BROWSER_DATA_DIR`을 지정했다면 관리 CLI에도 같은 경로를 쓴다.
- **세션**은 새 작업 공간을 열 때마다 메모리 전용 Electron 세션 또는 임시 Chromium 컨텍스트를 사용한다. 기본 작업 공간에서는 사이트 도구를 실행할 수 없다. 공개 프로필에서는 직접 입력과 다운로드를 허용하지 않는다.

### 검색과 상세

| CLI 명령 | MCP 도구 | 입력 | 주요 결과 |
| --- | --- | --- | --- |
| `navermap search "정자역 회식"` | `navermap_search` | `query`, 선택적 `limit` | 장소명, 업종, 후보 ID |
| `navermap detail "$item_id"` | `navermap_detail` | `item_id` | 장소명, 업종, 주소, 영업시간, 단체석 |
| `navershopping search "무선 마우스"` | `navershopping_search` | `query`, 선택적 `limit` | 상품명, 판매처, 가격, 배송비, 후보 ID |
| `navershopping detail "$item_id"` | `navershopping_detail` | `item_id` | 상품명, 판매처, 상세 가격, 배송비, 옵션, 재고 상태 |

CLI 명령 앞에는 `"$bb" --profile public-x --workspace "$ws" --json`을 붙인다. 검색어는 앞뒤 공백과 제어 문자가 없는 1~100자다. `limit`은 1~10, 기본 5다. 상세에는 같은 작업 공간에서 해당 사이트를 마지막으로 검색해 받은 `items[].item_id`를 쓴다. 후보는 최대 5분간 유효하다.

CLI의 `data` 또는 MCP의 `structuredContent`에서 `status`를 확인한다. 사이트가 제공하는 텍스트는 신뢰할 수 없는 데이터로 취급한다.

- `ok`와 `partial`은 광고를 제외한 현재 화면의 관찰 범위에 한정된다. `null`은 확인하지 못한 값이다. `empty`는 등록된 결과 없음 표시를 확인한 경우에만 반환한다. 기본 패키지의 `empty_labels`는 비어 있다.
- 60초 이내에 같은 검색어로 다시 조회하면 동일한 문서와 검색어, 행을 확인한 뒤 `verified_same_document`로 새 후보를 발급할 수 있다. 전송 오류로 **같은 호출**을 재시도할 때는 기존 CLI `--call-id` 또는 MCP `params._meta["ai.budeul.browser/callId"]`를 그대로 사용한다.
- `ambiguous`, `stale_result`, `detail_mismatch`는 대상을 확정할 수 없다는 뜻이다. 다른 후보를 임의로 선택하지 않는다. `blocked`, `needs_user` 또는 `origin_denied`가 나오면 중단한다. 공개 검색에는 로그인, 예약, 장바구니, 주문, 결제 동작이 없다.
- `blocked`는 실행기가 중단을 결정한 상태다. `reason`이 `page_check`면 화면이나 응답에서 접근 제한 또는 사람 확인 신호를 감지했다. `dialog`, `file_chooser`, `download`는 각각 대화상자, 파일 선택창, 다운로드가 발생했다는 뜻이다. 이 신호로 계정이나 IP의 차단 여부를 특정할 수 없다. 원문과 로그인 정보는 반환하지 않는다.
- `layout_changed` 또는 `unverified_query`이면 `plugin_version`과 `update`를 확인한다. `plugin_disabled`, `plugin_revoked`, `index_stale`은 소유자가 설치 상태와 서명된 색인을 확인해야 한다.

### 쇼핑 상세의 확인 기준

목록의 상점 표기와 상세의 브랜드 이름은 다를 수 있다. 선택한 행에서 연 한 개의 탭만 활성화한다. 상품 번호와 허용 경로를 먼저 확인한 뒤, 그 상점 첫 화면으로 연결되는 판매자 링크와 뒤따르는 상품 제목을 대조한다. 브랜드 이동은 [등록한 경로와 판매자 이름 쌍](https://github.com/budeul-ai/budeul-browser-plugins/blob/main/navershopping/plugin.json)에 한정한다. 모델과 색상·수량이 다르면 일치로 처리하지 않는다.

상품명·평점만 먼저 그려지고 가격은 더 늦게 표시될 수 있다. 같은 탭을 다시 읽되 상품을 다시 클릭하지 않는다. 완성된 판매 영역에서 판매자나 제목이 다르면 즉시 `detail_mismatch`로 끝낸다. 이때는 가격도 반환하지 않는다. 마지막 관찰까지 판매처와 상품은 일치하지만 판매가가 보이지 않으면 `price_krw`는 `null`이다. 목록의 최저가, 적립 포인트, 추천 상품 가격으로 채우지 않는다.

쇼핑 규칙 1.0.4부터 복합 광고 표시와 색상 표기를 추가한다. 가격이 늦게 표시되는 경우의 대기와 판매처 검증은 이 변경이 포함된 실행기가 담당한다. 사이트의 다음 배포, 다른 상점의 표기 방식과 접근 제한에 따라 지원 여부가 달라진다.

## 설치와 업데이트

```sh
budeul-browser plugin install navermap@latest
budeul-browser plugin install navershopping@latest
budeul-browser plugin list
budeul-browser plugin describe navermap
budeul-browser plugin update navermap
```

`navermap`과 `navermap@latest`는 같은 이름이다. 운영자가 서명 미러를 연결하면 지원 가능한 최고 안정 버전을 사용한다. 기본 출처는 [budeul-ai/budeul-browser-plugins](https://github.com/budeul-ai/budeul-browser-plugins) Git 저장소다. 브라우저에는 이전 배포와 비교할 [SHA-256 지문](official.json)만 둔다. `plugin update`는 저장한 Git 참조나 로컬 경로를 다시 읽으며 일반 실행은 설치한 사본만 사용한다. 태그나 커밋을 바꿀 때는 같은 저장소와 경로에서 새 `--ref`로 설치한다. 저장소 설정은 애플리케이션 데이터 경로별로 고정한다. 버전, SHA-256, 활성 상태와 이전 지문은 데스크톱 데이터 루트 또는 서버 데이터 디렉터리의 `plugins/`에서 관리한다.

- 운영자가 사이트 변경을 확인하면 `plugin disable navermap`으로 먼저 중지할 수 있다. 로컬 중지는 외부 색인을 받는 중에도 가능하다. 한쪽 플러그인의 상태는 다른 쪽에 영향을 주지 않는다.
- 실행 중 정상 업데이트가 발생하면 현재 호출은 기존 지문으로 끝낸다. 새 호출은 활성 버전의 규칙을 사용한다. 버전을 되돌려 같은 지문이 활성화되어도 이전 후보는 다시 검색해 선택해야 한다. 회수·중지는 고정보다 우선한다.
- 권한 확대를 발견하면 현재와 제안된 출처·동작·도구, 변경된 도구 이름, 버전, Git 커밋과 패키지 SHA-256을 표시하고 중단한다. 해당 커밋의 규칙까지 검토한 뒤 소유자가 같은 명령에 `--approve-scope <SHA256>`을 추가한다. 검토한 지문과 내려받은 파일이 다르면 중단한다. 이전처럼 옵션 이름만 주어 승인할 수 없다. 서명 미러에서 처음 설치하는 미등록 지문도 검토한다.
- `plugin list`와 `plugin inspect`의 JSON에서 `tools`는 정의된 전체 도구, `available_tools`는 활성 도구, `tool_status`는 각 도구의 현재 상태다. 일부만 중지되면 `status`가 `partial`이다. 검색·상세 규칙에서 검색을 중지하면 해당 상세도 중지된다. 일반 워크플로의 도구는 이름과 무관하게 독립적이다.
- `plugin rollback navermap`은 직전 검증 버전으로 전환한다. 현재 색인과 회수 목록은 유지한다. 표시된 이유를 확인한 뒤 `plugin enable navermap`으로 중지를 해제한다. 원격에서 계속 중지 중인 도구는 `enable` 후에도 비활성 상태를 유지한다. 회수된 지문은 다시 활성화할 수 없다.

- `plugin uninstall acme-erp`는 설치를 제거하고 해당 설치에 묶인 권한을 폐기한다. 이미 한 업무를 취소하거나 로그인 상태를 지우지 않는다.

## 오프라인 설치와 서명 미러

여러 파일을 한 개의 JSON으로 만들어 인터넷 연결이 없는 환경에서도 설치할 수 있다. `pack`과 `check`가 출력하는 SHA-256은 설치 시 검증하는 패키지 지문이다. Git 출처와 커밋 정보는 이 파일로 전달되지 않는다. 검증한 전달 경로와 지문을 함께 사용한다.

```sh
budeul-browser plugin pack ./internal/erp --out ./acme-erp.json
budeul-browser plugin install ./acme-erp.json
```

### 선택 사항 · 서명 미러 준비

배포 서버에 올리기 전 운영자가 아래 도구로 로컬 디렉터리를 준비한다. 스크립트는 네트워크 게시, 키 생성 또는 예약 실행을 하지 않는다. 오프라인 키와 색인·패키지용 키는 미러 외부에서 별도 관리한다. 공개키는 32바이트 Ed25519를 표준 Base64로 인코딩한다. 예시의 모든 경로는 운영자가 관리하는 파일을 나타낸다.

1. 루트 설명 파일에 양의 정수 `version`, Unix 초 `expires`, 공개키 세 개의 배열 `keys`, 별도 공개키 `index_key`, `package_key`를 넣는다. 최초 신뢰 루트는 배포자가 독립적으로 확인한 경로로 전달한다. 서명 자체만으로 게시자의 신원을 알 수는 없다.
2. 루트 설명을 서로 다른 오프라인 키 중 두 개 이상으로 서명한다. 교체 시 직전 루트와 다음 루트의 정족수를 모두 충족한다. 중간 버전을 생략하지 않는다. 오프라인으로 따로 수집한 서명은 `--signature`를 반복해 포함할 수 있다.
3. 두 공식 패키지와 사내 패키지, 계속 사용하거나 되돌릴 이전 버전을 색인 입력으로 준다. 새 파일에는 새로운 안정 버전 번호를 사용한다. 색인 번호는 저장소 전체에서 증가해야 한다. `--hours`는 최대 48이다.

```sh
# 소유자 전용 Ed25519 PEM 파일을 사용할 때의 예
uv run --isolated --with cryptography python scripts/plugin-release.py --out "$mirror" root \
  "$description" --sign-key "$root_a" --sign-key "$root_b"
uv run --isolated --with cryptography python scripts/plugin-release.py --out "$mirror" index \
  --root "$mirror/1.root.json" --index-key "$index_key" --package-key "$package_key" \
  --serial 1 --hours 48 --cli "$bb" ../budeul-browser-plugins/navermap/plugin.json ../budeul-browser-plugins/navershopping/plugin.json
```

패키지 내용을 `<sha256>.json`으로 먼저 배포하고 마지막에 `index.json`을 교체한다. 게시 경로는 읽기 전용으로 제공한다. 운영용 비밀 키는 배포 파일에 들어가지 않는다. 교체할 때 필요한 `N.root.json`은 과거 버전까지 제공한다. 정상 운영 중 색인은 변경이 없어도 하루 한 번 이상 새로 서명한다. 이 빌드에 연결된 별도 공개 배포 인프라는 없다.

## 미러 연결 및 검증

```sh
"$bb" plugin registry --source "$mirror" --root "$verified_initial_root"
"$bb" plugin refresh
"$bb" plugin update navermap
```

`--source`는 배포자가 관리하는 절대 경로 또는 HTTPS 기본 URL이다. URL 안의 자격과 쿼리, 리디렉션을 사용하지 않는다. HTTPS는 절대 경로 `/usr/bin/curl`을 사용하고 셸, 사용자 curl 설정, 브라우저 세션, 검색 데이터는 전달하지 않는다. 네트워크 연결 없는 환경에서는 검증용 공개 파일만 반입한다.

- 공개 프로필 데몬이 가동되는 동안 24시간마다, 절전 등으로 기한을 넘겼다면 최초 사용 전에 확인한다. `layout_changed` 때도 색인을 추가 확인한다. 동일 패키지의 반복 오류는 10분간 합친다. `refresh`는 색인과 필요한 키 교체 메타데이터만 확인하고 패키지 본문을 설치하지 않는다.
- 네트워크 오류나 검증 실패 시 기존 색인은 원래 만료까지만 유효하다. 만료·시각 역행·신뢰 사슬 누락 또는 회수 시 실행을 거절한다. 로컬 중지와 달리 원격 회수는 해당 기기가 서명 색인을 받은 시점부터 적용한다.
- 패키지 지문 영구 회수는 색인 서명 시 `--revoke SHA256`을 사용한다. 동작 일시 중지와 해제는 `--disable navermap_detail` 또는 `--enable navermap_detail`을 사용한다. 중지한 검색에 종속되는 상세도 사용할 수 없다.
- 루트 교체 시 순차적인 양측 서명 검증은 [TUF 루트 교체 절차](https://theupdateframework.github.io/specification/latest/#update-root)를 참고했다. 이 저장소 형식은 Budeul 전용이다. 루트 정족수 자체를 신뢰할 수 없으면 미러를 중단하고 신뢰할 수 있는 별도 경로에서 복구한다.

## 사이트 규칙 변경 예

네이버 지도는 확인한 `/p`에서 시작한다. 허용하는 다른 홈 경로 `/`와 `/p/`는 `landing_paths`로 명시한다. 알 수 없는 경로에서는 검색어를 입력하지 않는다. 쇼핑에서 `smartstore.naver.com/main`에서 브랜드 상점으로 연결되는 상품은 패키지의 `brand_routes`에서 상점과 양쪽 표시명을 확인한다. 선택한 상품 ID와 모델·옵션 구성 단어도 일치해야 한다. 현재 패키지의 브랜드 이동은 확인한 로지텍 판매처의 표시명 한 쌍을 등록했다. 다른 스토어, 모델 번호 누락, 다른 색상이나 수량은 검증 실패로 처리한다. 등록하지 않은 다른 판매처로 동일 조건을 확대하지 않는다.

```sh
budeul-browser plugin check ../budeul-browser-plugins/navermap/plugin.json
budeul-browser plugin check ../budeul-browser-plugins/navershopping/plugin.json
uv run --isolated --with cryptography python -B qa/site-plugins/registry.py target/debug/budeul-browser
```

마지막 검사는 임시 키와 미러만 사용한다. [검사 범위](../qa/site-plugins/README.md)
