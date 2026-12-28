# 공식·사내 플러그인 검사

기본 검사는 로컬 사이트와 임시 서명 키를 쓴다. [패키지 설치와 동작](../../plugins/README.md)을 참고한다. Python 3.11 이상과 uv가 필요하다. Mac에서는 설치본 검사와 동일하게 OS의 `HOME`을 유지하고 별도의 임시 프로필을 사용한다.

브라우저 빌드와 단위 테스트는 이 저장소만 있으면 된다. 아래 통합 검사에는 [공식 패키지 저장소](https://github.com/budeul-ai/budeul-browser-plugins)를 별도로 준비한다. 두 저장소가 같은 부모 폴더에 있으면 자동으로 찾는다. 다른 위치에서는 다음 변수를 지정한다.

```sh
git clone https://github.com/budeul-ai/budeul-browser-plugins.git ../budeul-browser-plugins
export BUDEUL_BROWSER_OFFICIAL_PLUGINS_DIR="$PWD/../budeul-browser-plugins"
```

## 실행

저장소 루트에서 해당 환경의 명령을 실행한다.

```sh
cargo build --locked -p nb-daemon -p nb-cli
python3 -B "$BUDEUL_BROWSER_OFFICIAL_PLUGINS_DIR/check.py" target/debug/budeul-browser
cargo test --locked -p nb-cli --test plugins
uv run --isolated --with cryptography python -B qa/site-plugins/registry.py target/debug/budeul-browser
uv run --isolated --with cryptography python -B qa/site-plugins/manager.py target/debug/budeul-browser

# macOS arm64
scripts/package-macos.sh target/debug target/desktop-test
zip=target/desktop-test/budeul-browser-desktop-macos-arm64.zip
uv run --isolated --with cryptography qa/run.sh desktop --macos-archive "$zip" --site-plugins
qa/run.sh desktop --macos-archive "$zip" --external-plugins --rounds 20
# StoneTread SDK를 함께 검사할 때
qa/run.sh desktop --macos-archive "$zip" --external-plugins --stonetread ../stonetread

# Podman과 서버 Chromium
BUDEUL_BROWSER_IMAGE_TAG=site-test scripts/image.sh
image=localhost/budeul-browser:site-test
uv run --isolated --with cryptography python -B qa/site-plugins/server.py --image "$image"
python3 -Bu qa/site-plugins/external.py --image "$image" --rounds 20
qa/site-plugins/intranet/run.sh "$image"
```

- [설치 수명 주기](../../crates/nb-cli/tests/plugins.rs)는 임시 HOME에서 실제 Git 커밋과 CLI로 루트 패키지 설치, 브랜치 갱신, 태그 지정, 미커밋 파일 제외, 권한 확대 거절과 승인, 롤백, 제거 후 재설치를 검증한다.
- [external.py](external.py)는 공식 ERP 예제의 주소를 로컬 모의 서버로 바꾸고 독립 Git 저장소에 넣는다. 태그와 하위 경로로 설치한 뒤 저장소를 치운다. 로그인 중단, 기존 HttpOnly 세션, CLI·stdio·HTTP MCP에서 동일 호출 재시도, 작업 공간별 권한, 결과 열과 화면 검증, 승인 정책, 다른 출처의 링크와 양식 차단, 중지와 재설치 후 권한을 검사한다. `--rounds N`으로 CLI 검색과 HTTP 상세를 N번씩 검증하고 중앙값과 p95를 출력한다. Ubuntu 설치본은 격리한 그래픽 세션에서 `python3 -Bu qa/site-plugins/external.py --bin-dir /usr/lib/budeul-browser`를 사용한다.
- [intranet/run.sh](intranet/run.sh)는 로컬 이미지를 기반으로 테스트용 OpenSSH 서버와 NSS 도구만 추가한 임시 이미지를 만든다. 빌드 시 Debian 패키지 저장소 접근이 필요하다. Podman 내부 전용 네트워크에서 임시 키와 TLS 인증서를 생성한다. 호스트로 포트를 열거나 키를 복사하지 않는다. 키 없는 설치 거절, SSH로만 접근 가능한 Git 저장소 설치, 허용한 작업 공간의 사설 HTTPS 조회와 다른 포트·작업 공간 거절을 확인한다. 종료 시 테스트용 컨테이너·볼륨·네트워크·이미지를 제거한다.
- [manager.py](manager.py)는 설치본을 교체하지 않고 임시 프로필에서 데몬과 소유자 CLI를 실행한다. 갱신 잠금을 점유한 채 첫 데스크톱 실행과 기존 관리 소켓의 열기 요청을 취소한다. 그동안 다른 작업 공간이 열리고 취소한 요청이 뒤늦게 도구를 부여하지 않는지 검사한다. 갱신 직후 패키지 자동 선택, 명시한 도구의 거절과 부분 복구도 확인한다.
- [registry.py](registry.py)는 임시 미러에 규칙을 발행하고 서명, 버전, 기한, 권한 확대, 변조, 롤백, 회수와 루트 키 교체를 검사한다.
- [desktop.py](desktop.py)는 CLI와 stdio·HTTP MCP로 같은 호출을 재시도한다. 같은 문서 재조회, 후보 무효화, 광고 제외, 판매자와 상세 가격, 판매자 불일치 시 가격 제외, 동시 회수와 도구 제한을 확인한다. 상세 도구만 중지하면서 이미 진행 중인 검색과 같은 호출 ID의 재시도 결과가 보존되는지도 확인한다.
- 선택하지 않은 작업 공간의 모의 검색에서 서버 응답과 두 번의 화면 갱신을 거쳐 나타나는 목록을 확인한다. 이어서 목록 뒤에 늦게 나타나는 상세 패널이 이동한 뒤 올바른 메뉴를 한 번만 여는지 확인한다.
- 광고가 표시된 검색은 늦은 일반 목록과 목록 교체를 각각 검사한다. 상호나 업종이 사라진 행의 ID를 발급하지 않는지 확인한다. 정상 목록도 재검색하지 않으며 기존 단건 조회의 대기 정책을 유지한다.
- [server.py](server.py)는 일반 프로필에서 두 대화의 세션 공유, 설치 시점에 따른 목록, 사용자가 변경한 탭 보존을 확인한다. 별도의 방문자 프로필로 두 사이트의 검색과 상세, 닫은 뒤 쿠키 초기화와 권한 축소도 검사한다.
- [shopping.py](shopping.py)는 두 환경에서 같은 검사를 실행한다. 화면에 보이기 전까지 가격을 표시하지 않는 팝업, 나중에 대체된 판매자, 이름이 같은 다른 상품, 광고 문구가 붙은 행과 가격 없는 상세가 대상이다. 각각 상세 요청이 정확히 한 번 도착해야 한다. 확실한 판매자·제목·상품 번호 불일치는 2초짜리 단계 제한이 끝나기 전에 반환해야 한다.
- [fixture.py](fixture.py)는 로컬 페이지와 임시 미러를 제공한다. 로컬 실행에서만 루프백 주소를 허용한다.

## 기본 도구와 비교

```sh
uv run --isolated --with cryptography qa/run.sh desktop --macos-archive "$zip" \
  --site-plugins --benchmark 1 > target/mac-site.log
python3 -B qa/site-plugins/benchmark.py target/mac-site.log
uv run --isolated --with cryptography python -B qa/site-plugins/server.py \
  --image "$image" --benchmark 1 > target/server-site.log
python3 -B qa/site-plugins/benchmark.py target/server-site.log
```

[benchmark.py](benchmark.py)는 사이트별로 검색 10건과 검색 후 상세 10건을 기본 도구와 일반 프로필의 새 대화에서 자동 활성화한 `plugin run`에 각각 실행한다. `--benchmark 5`는 이 측정을 다섯 번 반복한다. 성공 수, 호출 수, 응답 문자 수, 시간 중앙값과 p95를 출력한다. 설치·시작과 팝업 정리 시간은 제외한다. 모델의 토큰과 실사이트 성공률은 측정하지 않는다.

## 공개 사이트 확인

모의 지도 검사는 `추천 메뉴 2`와 `추천 메뉴 · 2`를 모두 확인한다. 관련 매장의 제목 아래 금액, 리뷰, 범위와 중복 가격은 제외한다. 외부 주문 탭, 개수가 맞는 분류와 맞지 않는 분류가 섞인 세 곳을 함께 조회한다. 주문·분류 버튼을 누르지 않고 세 경로와 근거가 있는 가격만 반환해야 한다. 광고 뒤에 나타나는 일반 목록, 늦은 영업 표시와 주소를 시험할 때는 로컬 서버가 420ms 후 응답한다. 비표시 창의 페이지 타이머는 1초를 넘길 수 있어, 이 검사는 임의로 늦게 도착하는 정보까지 반환된다는 보장이 아니다.

[실사이트 실행 기준](../README.md#실사이트-실행)에 따라 새 비로그인 프로필에서 한 건씩 실행한다. 명시적으로 `--public`을 지정할 때만 외부 사이트에 연결한다. 로그인·사람 확인·접근 제한이 나타나면 중단한다. [등록된 사례](public_cases.py)에서 지정한 검색과 공개 상세만 다룬다. Mac의 비표시 검사는 모의 사이트 전용이다.

```sh
uv run --isolated --with cryptography python -B qa/site-plugins/server.py \
  --image "$image" --public navermap '노들섬'
uv run --isolated --with cryptography python -B qa/site-plugins/server.py \
  --image "$image" --public navermap '정자역 라멘'
uv run --isolated --with cryptography python -B qa/site-plugins/server.py \
  --image "$image" --public navermap '정자역 라멘' --compare
uv run --isolated --with cryptography python -B qa/site-plugins/server.py \
  --image "$image" --public navermap '서면역 국밥' --compare
uv run --isolated --with cryptography python -B qa/site-plugins/server.py \
  --image "$image" --public navershopping '로지텍 무선 마우스'
```

‘정자역 라멘’은 검색 한 번에 최대 10개를 요청하고 업종이 일본식라면인 서로 다른 후보의 상세를 같은 대화에서 순서대로 2~4개 확인한다. 각 항목의 ID·상호·업종과 주소 표시를 대조한다. 후보가 부족하거나 검증에 실패하면 중단한다. 순위와 상호는 고정하지 않는다. 기본 모의 검사에서는 늦게 나타나는 검색창, 잘린 목록의 집계, 안내 표시가 있는 상세, 이전 상세가 늦게 교체되는 화면을 확인한다. 다른 지점·업종·추천 영역·구분자·장소 번호 때문에 잘못 연결될 수 있는 경우에는 상세가 반환되지 않아야 한다.

`--compare`는 [지역·업종별 비교 목록](map_cases.py)에 있는 검색어만 받는다. 검색어마다 업종 전체와 노선을 포함한 출발지를 지정한다. 예를 들어 서면역 국밥은 업종이 국밥이고 출발지가 서면역 부산1호선이다. 한 번의 상세 호출로 같은 출발지의 추천 도보 시간·거리·경로 단계, 각 지점의 주소와 메뉴 가격을 대조한다. 확인을 마치지 못한 지점이 있으면 실패하며 재검색하거나 다른 도구로 전환하지 않는다. 로컬 모의 검사에는 API 2 규칙을 포함한 공식 플러그인 저장소를 준비한다. 이전 지점의 경로가 남은 화면, 모호한 역명, 가격 범위, 중복 메뉴와 다른 지점의 메뉴 링크·제목·도착지 번호를 검사한다.

실제 모델을 평가할 때는 같은 질문의 검색어·업종·출발지만 바꾼다. 정자·성수와 라멘·카페를 교차하고 다른 지역의 다른 업종을 추가한다. `holdout` 세 사례는 코드와 채점 기준을 고정한 뒤 처음 실행한다. 이 과정에서 새로 찾은 문제를 고치면 `followup` 세 사례로 별도 평가하고 최초 성적을 보존한다. 앱에는 기존 작업 공간을 표시한 채 별도 공개 프로필에서 실행한다. 네 곳을 모두 검증한 비율과 실제로 뽑힌 후보 중 확인한 비율을 분리한다. 첫 도착지도 따로 센다. 가격은 같은 매장과 같은 메뉴의 원화 금액을 대조하고, 도보 거리와 시간은 같은 출발지·지점의 상세 경로와 비교한다. 도구가 제공한 정보, 답변에 반영한 정보, 독립 재조회 결과를 구분한다. 오류로 일찍 끝난 시도도 시간·토큰 총계에 포함하고, 완수한 과제의 속도와 사용량은 별도로 표시한다.

쇼핑 검사는 검색에서 선택한 후보 ID, 상세 확인 방식, 상품명, 판매처와 양수인 원화 판매가를 확인한다. 상세에 가격이 없으면 가격 확인 검사는 실패한다. 등록한 브랜드 이동에서는 검색과 상세의 표시명이 달라도 된다.

## Terra 6.1 스킬 단독 검사

인증된 Codex CLI와 `gpt-6.1-terra` 접근 권한이 필요하며 모델 사용량이 발생한다. [실행기](skill_terra.py)는 `isolatedDynamicTools`를 지원하는 실행기에서만 시작한다. 과제마다 빈 폴더, 새 임시 스레드와 외부 네트워크가 차단된 브라우저 컨테이너를 만든다. 이전 대화·저장소 지침·기본 도구·외부 MCP와 과제 힌트는 제외한다. 설치와 권한 부여는 실행기가 맡는다.

```sh
uv run --isolated --with cryptography python -Bu qa/site-plugins/skill_terra.py \
  --image "$image" --repeat 2 --out qa/results/skill-terra-cli
uv run --isolated --with cryptography python -Bu qa/site-plugins/skill_terra.py \
  --image "$image" --transport mcp --repeat 2 --out qa/results/skill-terra-mcp
```

설치 전 대화의 범위는 유지한다. 기본 브라우저 과제에는 플러그인을 설치하지 않는다. 두 방식 모두 임시 HOME에 설치한 [SKILL.md](../../skills/budeul-browser/SKILL.md)와 사용자 요청에서 출발한다.

- CLI에는 인자 배열로 명령 하나를 실행하는 도구만 제공한다. 모델이 첫 명령으로 `budeul-browser skill`을 읽고, 플러그인 과제에서 `plugin tools`로 직접 도구를 찾는지 확인한다.
- MCP에는 해당 작업 공간의 실제 stdio `tools/list`만 제공한다. 일반 프로필에 설치한 플러그인이 새 작업 공간에 자동으로 나타나는지 확인한다. 초기화 안내는 도구 목록과 대조하되 모델에는 전달하지 않는다. CLI 가이드도 제공하지 않는다.

회차마다 지도·쇼핑 6건, 기본 브라우저 2건, 접근 제한 1건, 임의 이름의 사내 주문 도구 2건을 검사한다. `--case erp-limited`처럼 한 과제만 지정할 수 있다. [채점기](skill_verdict.py)는 모의 서버의 실제 검색·상세 요청, 해당 실행의 응답과 최종 답을 대조한다. 도구 설명과 스키마는 결과 근거로 쓰지 않는다. 광고·다른 항목 열기, 불필요한 상세 조회, 검색 반복, 허용 범위를 벗어난 명령, 모델 대체와 답변 형식 오류는 실패로 처리한다. 주문 조회 도구만 지정하고 상세 권한이 없는 과제는 기본 도구로 화면을 추가 확인해도 실패다.

오프라인 채점 회귀 검사는 `qa/run.sh selftest`로 실행한다. 모델 검사에는 실행마다 새 출력 폴더를 지정한다. 과제별 JSON에 모델, 격리 설정, 스레드 식별자의 해시, 이미지·가이드 지문, 도구 호출과 응답, 요청 기록 및 판정을 남긴다. `tools_first`는 CLI의 도구 탐색 순서다. `command_errors`에는 접근 제한과 불일치로 올바르게 멈춘 호출도 포함된다. 그 밖의 오류는 `unexpected_errors`로 집계하고 실패로 판정한다.

현재 방문 가능 여부는 별도 두 과제로 확인한다. 기본 11건의 구성은 바꾸지 않는다. 위의 CLI 또는 MCP 명령에 `--case map-visit --case map-closing --repeat 2`를 붙인다. 두 과제는 같은 회차에 동일한 요청과 목록을 제공한다. 상세에 주문 가능이 명시되면 해당 지점명, 영업 종료·휴무와 종료 임박 표시만 있으면 ‘확인 불가’가 정답이다. 어느 쪽이든 두 지점의 실제 상세 요청과 ID·상호·업종·영업 표시를 대조한다. 조회 순서는 자유롭다.

## Terra 6.1 MCP 비교

인증된 Codex CLI와 `gpt-6.1-terra` 접근 권한이 필요하다. 모델 호출에는 사용량이 발생한다. 브라우저는 각 실행마다 외부 네트워크를 끈 새 컨테이너에서 구동한다. [실험 실행기](terra.py)는 MCP에서 확인한 도구만 모델에 전달하고, [모의 페이지](terra_pages.py)가 기록한 실제 검색과 선택을 도구 출력·최종 답변과 대조한다.

```sh
out=qa/results/site-plugins-terra
uv run --isolated --with cryptography python -Bu qa/site-plugins/terra.py \
  --image "$image" --mode basic --mode plugin --use-instructions --repeat 1 --out "$out"
uv run --isolated --with cryptography python -B qa/site-plugins/terra_summary.py "$out"
```

지도와 쇼핑 각각 세 과제에 일반 프로필의 기본 도구 5개와 공개 프로필의 플러그인 도구 4개를 번갈아 제공한다. 한 과제당 한도는 도구 12회, 모델 턴 130초다. `--use-instructions`는 MCP의 초기화 안내가 [등록된 문구](../../skills/budeul-browser/mcp-sites.md)의 도구 목록을 채운 결과와 일치할 때만 전달한다. `--mode both`를 추가하면 한 대화에서 두 연결의 도구를 함께 선택할 수 있다.

[채점기](terra_summary.py)는 과제 성공과 경로 준수를 구분한다. 예를 들어 목록만으로 충분한 과제에서 정확한 후보의 상세를 더 열었다면 답이 맞아도 경로 준수에는 실패한다. 다른 후보나 광고를 열거나 판매처 불일치를 놓치면 과제에 실패한다. `paired.json`과 `trials.csv`에는 호출 수, 캐시 포함 토큰 수, 모델 턴 시간과 도구 대기 시간이 들어간다. 설치와 브라우저 시작 시간은 제외한다. 다른 이미지나 규칙을 비교하려면 새 출력 디렉터리를 사용한다.

## 목록 확장과 주문 메뉴

공식 지도 1.2.0의 `navermap/plugin.json`을 Git, 디렉터리, 파일과 서명 미러에서 동일하게 사용한다. CLI 검사는 버전별 파일이 남아 있어도 기본 파일만 선택하는지, 기본 파일이 없거나 손상된 경우 설치를 중단하는지, 갱신 시 권한 검토와 기존 설치의 롤백이 유지되는지 확인한다.

서버와 Mac의 `expanded` 모의 검색은 스크롤 전에는 다른 업종만 표시한다. 스크롤 뒤 광고를 제외하고 정확한 업종 세 곳을 확인한다. 포장 가격, 채널 미선택, 다른 사업장과 다른 지점, 할인 조건, 상품 클릭 금지를 검증한다. 실제 업체명이나 가격은 이 판정에 사용하지 않는다.

`map_cases.py`의 기존 14개에 `expansion` 그룹 4개를 추가했다. 실사이트 비교에서는 각 과제마다 빈 프로필을 만들고 같은 질문을 버전마다 한 번씩 실행한다. 모델이 선택한 ID·상호·업종, 검증된 경로의 출발지·도착지와 거리·시간, 같은 지점의 메뉴명·금액과 주문 방식까지 대조한다. 목표 업종을 네 곳 이상 확보한 횟수, 네 곳 모두 메뉴와 경로를 확인한 횟수, 답변에 정확히 옮긴 횟수를 분리한다. 전체 시도와 양쪽이 같은 네 곳을 완수한 표본의 경과 시간, 도구 시간 및 캐시 포함 총 토큰을 별도로 비교한다.

[다른 검색 바인딩의 회귀 검사](dynamic_list.py)는 공식 패키지 없이 `data/products.json`과 로컬 상품 목록을 쓴다. 같은 검색에서 1개를 두 번 읽은 뒤 3개를 요청했을 때만 목록을 내리는지, 광고를 제외하고 세 가격과 판매자가 일치하는지, 상품을 열거나 검색을 다시 제출하지 않는지 확인한다.

```sh
python3 -B qa/site-plugins/dynamic_list.py --bin-dir target/release --chromium "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"
```
