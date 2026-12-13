# 서버의 대화별 작업 공간 검사

로컬 Podman과 OpenSSL이 필요하다. 저장소 루트에서 현재 아키텍처용 릴리스 이미지를 준비해 실행한다. 이미지가 이미 있으면 두 번째 줄만 실행한다.

```sh
BUDEUL_BROWSER_IMAGE_TAG=workspace-qa scripts/image.sh
BUDEUL_BROWSER_IMAGE_TAG=workspace-qa qa/server-workspaces/run.sh
```

검사기는 로컬 이미지 이름도 인자로 받는다. 전용 컨테이너에만 `BUDEUL_BROWSER_MULTI_WORKSPACE=1`과 `BUDEUL_BROWSER_ALLOW_LOOPBACK=1`을 설정한다. Podman의 `--network none`으로 실행해 호스트에 포트를 열지 않는다. 바깥 사이트와 사용자 계정에는 접속하지 않는다. 임시 컨테이너와 익명 볼륨, 토큰은 종료 시 삭제하며 이미지 자체는 유지한다.

1. 서버 프로필의 `default`와 두 대화에 대해 `--run-dir /run/budeul-browser`로 등록, 동시 등록 재시도와 잘못된 대상 거부를 검사한다.
2. 두 대화를 각각 전용 MCP 포트 및 토큰으로 연다. 교차 토큰 거절, 관리 소켓 권한과 라이브 뷰·원시 CDP 접근 차단을 확인한다.
3. [데스크톱 검사의 로컬 페이지](../desktop/workspace_isolation.py)에서 양쪽 클릭이 도착해야 두 응답이 모두 풀린다. 같은 호출 ID로 두 클릭을 처리하고 한쪽 도움 요청·직접 제어 중 반대쪽의 동작을 검증한다. 한 데몬과 한 Chromium이 쿠키를 공유하고, 탭·팝업·다운로드를 작업 공간별로 처리해야 한다.
4. 한 대화만 종료한 뒤 다른 대화의 MCP를 그대로 사용한다. 컨테이너 재시작 후에도 대화 ID와 로그인 쿠키가 유지되고, 이름 있는 작업 공간과 MCP 포트가 자동으로 열리지 않는지 확인한다.

`17311`과 `17312`는 검사 컨테이너 내부의 루프백 포트다. 이 검사는 사용자 화면의 물리 입력과 외부 SSH 터널을 사용하지 않는다.
