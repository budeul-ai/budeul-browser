# 네이버 지도와 쇼핑 공개 검색

[지도](navermap.json)와 [쇼핑](navershopping.json) 플러그인은 비로그인 브라우저에서 검색하고, 결과에서 고른 장소나 상품의 상세 정보를 확인한다. 사이트별 표기와 경로는 JSON에 둔다. Rust 실행기가 단계 순서, 대상 검증과 출력 형식을 관리한다. [허용하는 규칙](../crates/nb-plugin/src/rules.rs) · [도구 스키마](../crates/nb-api/src/site.rs) · [검증 방법](../qa/site-plugins/README.md)

## 첫 검색

이 변경이 포함된 앱과 CLI를 함께 사용한다. 데스크톱 앱을 실행한 뒤 같은 OS 계정으로 진행한다. 아래 예시는 macOS 기준이며 Ubuntu에서는 `bin=/usr/lib/budeul-browser`를 사용한다.

```sh
bin="/Applications/Budeul Browser.app/Contents/MacOS"
bb="$bin/budeul-browser"
"$bb" plugin install navermap@latest
"$bb" plugin install navershopping@latest
"$bin/budeul-browser-desktop" create public-x --public-search
ws=$("$bb" --profile public-x workspace ensure --thread-id app:thread-x)
"$bb" --profile public-x --json workspace open "$ws" \
  --tools navermap_search,navermap_detail,navershopping_search,navershopping_detail
"$bb" --profile public-x --workspace "$ws" --json navermap search "정자역 회식" --limit 3
```

공개 프로필은 대화 한 개에만 사용한다. `create`는 최초 한 번만 실행하고 같은 대화에는 같은 `--thread-id`를 쓴다. `ensure`는 작업 공간을 등록하고 ID를 출력한다. `open`으로 열 때 필요한 도구만 지정한다. 예를 들어 지도 목록만 필요하면 `--tools navermap_search`를 쓴다. 상세를 허용하려면 같은 사이트의 검색도 포함한다. 일반 프로필은 기존 다섯 도구를 유지한다.

- **stdio MCP**는 `"$bb" --profile public-x --workspace "$ws" mcp`로 연결한다. HTTP MCP가 필요하면 열 때 [공유 설정](../docs/agent-guide.md#share-a-workspace-from-an-ubuntu-vm)의 `--mcp-port`와 `--mcp-token-file`을 추가한다. 도구 변경은 작업 공간을 닫고 새 자격으로 열 때 적용한다.
- **다중 작업 공간 서버**는 새 데이터 경로에서 `BUDEUL_BROWSER_MULTI_WORKSPACE=1`과 `BUDEUL_BROWSER_PROFILE_KIND=public_search`를 설정한다. 컨테이너 안의 소유자 계정으로 두 패키지를 설치한다. 위 예시의 프로필 생성은 생략하고 `--profile public-x`를 `--run-dir /run/budeul-browser`로 바꾼다. `BUDEUL_BROWSER_DATA_DIR`을 지정했다면 관리 CLI에도 같은 경로를 쓴다.
- **세션**은 새 작업 공간을 열 때마다 메모리 전용 Electron 세션 또는 임시 Chromium 컨텍스트를 사용한다. 기본 작업 공간에서는 사이트 도구를 실행할 수 없다. 공개 프로필에서는 직접 입력과 다운로드를 허용하지 않는다.

## 검색과 상세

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
- `layout_changed` 또는 `unverified_query`이면 `plugin_version`과 `update`를 확인한다. `plugin_disabled`, `plugin_revoked`, `index_stale`은 소유자가 설치 상태와 서명된 색인을 확인해야 한다.

실사이트에서는 화면 구조 변경이나 접근 제한으로 중단될 수 있다. 특히 네이버쇼핑의 실사이트 상세 가격과 판매처 확인은 검증이 남아 있다.

## 설치와 업데이트

```sh
budeul-browser plugin install navermap@latest
budeul-browser plugin install navershopping@latest
budeul-browser plugin list
budeul-browser plugin describe navermap
budeul-browser plugin refresh
budeul-browser plugin update navermap
```

첫 설치에서 별도 저장소를 등록하지 않았다면 빌드에 동봉된 패키지를 검증해 설치한다. 연결한 저장소가 있으면 서명된 목록에서 지원 가능한 최고 안정 버전을 선택한다. 저장소 설정은 애플리케이션 데이터 경로별로 고정한다. 버전, SHA-256, 활성 상태와 이전 지문은 데스크톱 데이터 루트 또는 서버 데이터 디렉터리의 `plugins/`에서 관리한다.

- 운영자가 사이트 변경을 확인하면 `plugin disable navermap`으로 먼저 중지할 수 있다. 로컬 중지는 외부 색인을 받는 중에도 가능하다. 한쪽 플러그인의 상태는 다른 쪽에 영향을 주지 않는다.
- 실행 중 정상 업데이트가 발생하면 현재 호출은 기존 지문으로 끝낸다. 새 호출은 활성 버전의 규칙을 사용하고 버전을 되돌려 같은 지문이 활성화되어도 이전 후보는 다시 검색해 선택해야 한다. 회수·중지는 고정보다 우선한다.
- 범위를 넓히는 변경은 새 출처·경로·브랜드 이동 규칙, 광고 제외 완화 또는 빈 결과 판정 추가 등을 검토한 뒤 관리자가 해당 명령에 `--approve-scope`를 붙여 승인한다. 지원 목록 밖의 호스트와 임의 코드는 승인으로 허용되지 않는다.
- `plugin rollback navermap`은 직전 검증 버전으로 전환한다. 현재 색인과 회수 목록은 유지한다. 표시된 이유를 확인한 뒤 `plugin enable navermap`으로 중지를 해제한다. 원격 중지는 서명된 새 색인에서 먼저 해제해야 한다. 회수된 지문은 다시 활성화할 수 없다.

## 새로운 미러 준비

배포 서버에 올리기 전 운영자가 아래 도구로 로컬 디렉터리를 준비한다. 스크립트는 네트워크 게시, 키 생성 또는 예약 실행을 하지 않는다. 오프라인 키와 색인·패키지용 키는 미러 외부에서 별도 관리한다. 공개키는 32바이트 Ed25519를 표준 Base64로 인코딩한다. 예시의 모든 경로는 운영자가 관리하는 파일을 나타낸다.

1. 루트 설명 파일에 양의 정수 `version`, Unix 초 `expires`, 공개키 세 개의 배열 `keys`, 별도 공개키 `index_key`, `package_key`를 넣는다. 최초 신뢰 루트는 배포자가 독립적으로 확인한 경로로 전달한다. 서명 자체만으로 게시자의 신원을 알 수는 없다.
2. 루트 설명을 서로 다른 오프라인 키 중 두 개 이상으로 서명한다. 교체 시 직전 루트와 다음 루트의 정족수를 모두 충족한다. 중간 버전을 생략하지 않는다. 오프라인으로 따로 수집한 서명은 `--signature`를 반복해 포함할 수 있다.
3. 두 공식 패키지와 계속 사용하거나 되돌릴 이전 버전을 색인 입력으로 준다. 새 파일에는 새로운 안정 버전 번호를 사용한다. 색인 번호는 저장소 전체에서 증가해야 한다. `--hours`는 최대 48이다.

```sh
# 소유자 전용 Ed25519 PEM 파일을 사용할 때의 예
uv run --isolated --with cryptography python scripts/plugin-release.py --out "$mirror" root \
  "$description" --sign-key "$root_a" --sign-key "$root_b"
uv run --isolated --with cryptography python scripts/plugin-release.py --out "$mirror" index \
  --root "$mirror/1.root.json" --index-key "$index_key" --package-key "$package_key" \
  --serial 1 --hours 48 --cli "$bb" plugins/navermap.json plugins/navershopping.json
```

패키지 내용을 `<sha256>.json`으로 먼저 배포하고 마지막에 `index.json`을 교체한다. 게시 경로는 읽기 전용으로 제공한다. 운영용 비밀 키는 배포 파일에 들어가지 않는다. 교체할 때 필요한 `N.root.json`은 과거 버전까지 제공한다. 정상 운영 중 색인은 변경이 없어도 하루 한 번 이상 새로 서명한다. 이 빌드에 연결된 별도 공개 배포 인프라는 없다.

## 미러 연결 및 검증

```sh
"$bb" plugin registry --source "$mirror" --root "$verified_initial_root"
"$bb" plugin refresh
"$bb" plugin update navermap
```

`--source`는 배포자가 관리하는 절대 경로 또는 HTTPS 기본 URL이다. URL 안의 자격과 쿼리, 리디렉션을 사용하지 않는다. HTTPS는 절대 경로 `/usr/bin/curl`을 사용하고 셸, 사용자 curl 설정, 브라우저 세션, 검색 데이터는 전달하지 않는다. 네트워크 연결 없는 환경에서는 검증용 공개 파일만 반입한다.

- 데몬이 가동되는 동안 24시간마다, 절전 등으로 기한을 넘겼다면 최초 사용 전에 확인한다. `layout_changed` 때도 색인을 추가 확인한다. 동일 패키지의 반복 오류는 10분간 합친다. `refresh`는 색인과 필요한 키 교체 메타데이터만 확인하고 패키지 본문을 설치하지 않는다.
- 네트워크 오류나 검증 실패 시 기존 색인은 원래 만료까지만 유효하다. 만료·시각 역행·신뢰 사슬 누락 또는 회수 시 실행을 거절한다. 로컬 중지와 달리 원격 회수는 해당 기기가 서명 색인을 받은 시점부터 적용한다.
- 패키지 지문 영구 회수는 색인 서명 시 `--revoke SHA256`을 사용한다. 동작 일시 중지와 해제는 `--disable navermap_detail` 또는 `--enable navermap_detail`을 사용한다. 중지한 검색에 종속되는 상세도 사용할 수 없다.
- 루트 교체 시 순차적인 양측 서명 검증은 [TUF 루트 교체 절차](https://theupdateframework.github.io/specification/latest/#update-root)를 참고했다. 이 저장소 형식은 Budeul 전용이다. 루트 정족수 자체를 신뢰할 수 없으면 미러를 중단하고 신뢰할 수 있는 별도 경로에서 복구한다.

## 사이트 규칙 변경 예

네이버 지도는 확인한 `/p`에서 시작한다. 허용하는 다른 홈 경로 `/`와 `/p/`는 `landing_paths`로 명시한다. 알 수 없는 경로에서는 검색어를 입력하지 않는다. 쇼핑에서 `smartstore.naver.com/main`에서 브랜드 상점으로 연결되는 상품은 서명한 `brand_routes`에서 상점과 양쪽 표시명을 확인한다. 선택한 상품 ID와 모델·옵션 구성 단어도 일치해야 한다. 현재 패키지의 브랜드 이동은 확인한 로지텍 판매처의 표시명 한 쌍을 등록했다. 다른 스토어, 모델 번호 누락, 다른 색상이나 수량은 검증 실패로 처리한다. 등록하지 않은 다른 판매처로 동일 조건을 확대하지 않는다.

```sh
budeul-browser plugin check plugins/navermap.json
budeul-browser plugin check plugins/navershopping.json
uv run --isolated --with cryptography python -B qa/site-plugins/registry.py target/debug/budeul-browser
```

마지막 검사는 임시 키와 미러만 사용한다. [검사 범위](../qa/site-plugins/README.md)
