# StoneTread 대화별 브라우저 검사

한 에이전트의 두 대화가 같은 프로필 또는 별도 프로필에서 동시에 진행되는지 확인한다. 실제 StoneTread `Runtime`, `AgentResolver`, `McpToolset`과 설치된 브라우저를 사용한다. 모델 응답만 `ScriptedProvider`로 정한다. 클릭할 요소의 참조는 매번 실제 도구 응답에서 읽는다.

## 실행

Rust를 설치하고 브라우저 저장소와 같은 상위 폴더에 `stonetread` 저장소를 둔다. 다른 위치에 있으면 `--stonetread /path/to/stonetread`를 추가한다. 그래픽 세션에서 실행한다.

```sh
# macOS에서 임시 앱으로 검사하고 등록을 해제한 뒤 삭제
qa/run.sh desktop --macos-archive desktop-dist/budeul-browser-desktop-macos-arm64.zip --stonetread ../stonetread
qa/run.sh desktop --macos-archive desktop-dist/budeul-browser-desktop-macos-arm64.zip --stonetread ../stonetread --separate-profiles

# macOS 설치본
python3 -B qa/stonetread/run.py --bin-dir "/Applications/Budeul Browser.app/Contents/MacOS"

# Ubuntu
python3 -B qa/stonetread/run.py --bin-dir /usr/lib/budeul-browser
python3 -B qa/stonetread/run.py --bin-dir /usr/lib/budeul-browser --separate-profiles
```

실행기는 임시 Cargo 프로젝트에서 SDK를 빌드한다. 두 저장소의 의존성과 잠금 파일은 유지된다. 앱은 임시 데이터 경로를 사용한다. 시험 페이지와 두 MCP 포트는 루프백에만 열리고, 인증 파일은 실행이 끝날 때 임시 디렉터리와 함께 삭제된다. 실사이트나 외부 모델 계정은 필요하지 않다.

## 통과 조건

- 기본 검사는 `work`에서 `workspace ensure`로 대화별 작업 공간을 등록한다. `thread-a`의 화면을 `alpha`, `thread-b`의 화면을 `beta`라고 부른다. 두 작업 공간은 데몬 PID와 시험용 쿠키를 공유한다.
- `--separate-profiles`는 두 번째 대화에 `study` 프로필의 별도 연결을 제공한다. 에이전트 인스턴스는 `work`에만 등록한다. 두 작업 공간은 데몬 PID가 달라야 하고 `alpha`의 쿠키가 `beta`에서 보이면 실패한다. 두 모드 모두 각자 다른 탭을 갖고 상대편 토큰을 HTTP 401로 거절한다.
- `thread-a`와 `thread-b`의 각 Run에서 버튼을 누른다. 로컬 서버는 서로 다른 두 탭에서 보낸 요청이 모두 도착해야 응답한다. 순차 실행하면 8초 뒤에 실패한다.
- `alpha`의 도움 요청을 로컬 제어 명령으로 인계받는다. CLI와 MCP가 `alpha`에 대한 에이전트 호출을 거절하는 동안 `beta`는 인계 전의 요소 참조로 작업을 마친다.
- `thread-b`에 이름을 바꿔 `workspace ensure`를 다시 호출해도 기존 작업 공간의 ID와 이름을 돌려준다.
- 제어권을 반환하면 `alpha`의 이전 참조가 거절된다. 새 스냅샷으로 작업을 마친 뒤 `thread-b`의 다음 Run이 기존 결과를 읽는다. CLI에서 같은 탭과 문서의 결과를 확인하고 `alpha`만 닫아도 `beta`는 계속 동작한다.

운영체제 입력과 앱 UI는 [데스크톱 설치본 검사](../README.md#데스크톱-설치본-검사)에서 따로 확인한다.

## Git 플러그인의 동적 도구

```sh
qa/run.sh desktop --macos-archive desktop-dist/budeul-browser-desktop-macos-arm64.zip \
  --external-plugins --stonetread ../stonetread
```

[공식 ERP 예제와 임시 Git 저장소](../site-plugins/README.md)를 사용한다. 일반 프로필의 기본 도구 5개와 사내 도구 2개가 모델에 전달되는지 검사한다. 실제 StoneTread 런타임의 게이트는 두 사내 도구만 허용한다. 스크립트 모델이 검색 결과의 주문번호를 읽고 상세 도구에 전달한다. 주문번호와 금액이 일치한 경우에만 성공한다.
