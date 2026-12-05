# 만든 과정의 기록

이 폴더는 nodeul-browser를 만든 과정의 기록이다. 2026-12-03의 조사부터 2026-12-04의 마지막 gate까지, 계획, 단계마다의 구현 노트, 두 번의 검토와 고친 기록, 실제 페이지에서 찾은 것, 모델 QA의 진행을 담는다.

지금의 설계를 알려면 여기가 아니라 다음을 본다.

- 짧은 그림(목적, 구조, 도구, 안전, 잰 성능): [../architecture.md](../architecture.md)
- 계약, 규칙, 결정의 기록: [../design.md](../design.md). 결정은 그 문서의 [결정] 표시로 남아 있고, 날짜 순의 결정 기록은 [implementation-plan.md](implementation-plan.md)의 "결정 기록" 절에 있다.

노트는 그때 쓴 그대로 두었다. 2026-12-04에 단계별 폴더로 옮기면서 바꾼 것은 경로뿐이다(옮긴 파일을 가리키는 경로, 그리고 이 컴퓨터의 home 경로를 workspace에서 본 경로로). 노트가 design.md나 코드와 어긋나면 design.md와 코드가 지금의 것이다. `design/decisions-after-m0.md`는 design.md와 어긋나면 자기가 이긴다고 적었지만, 2026-12-04에 design.md를 그 파일에 맞췄다.

2026-12-05 QA 개편 전 보고서의 명령과 원본 경로는 당시 checkout을 기준으로 한다. 과거 실험을 같은 코드로 재현하려면 [개편 전 기준 커밋](https://github.com/nodeul-ai/nodeul-browser/tree/9c78b17c5225b3c3b4465f509bf8149d647f87ab)을 사용한다. 현재 과제와 실행법은 [QA 안내](../../qa/README.md)에 있다.

## 차례

```
12-03  조사와 probe (agent-navigator 저장소 docs/agent-browser/)    notes/research/
12-04  design spec A/B/C -> design.md                                notes/design/
       M0 뼈대                                                       notes/m0/
       M1 driver                                                     notes/m1/
       R1 검토와 고침                                                notes/review-1/
       M2 사람(제어, 승인, 라이브 뷰, trace)                         notes/m2/
       R2 검토와 고침                                                notes/review-2/
       M3 QA와 수치(실제 페이지에서 찾고 고친 것, QA 실행)           notes/m3/
       M4 마무리(manifest, seccomp, dev/live.sh)                     notes/m4/
       마지막 gate                                                   notes/coordinator-state.md
```

단계마다 끝 조건, 검증, 잰 값은 [implementation-plan.md](implementation-plan.md)의 단계표와 "측정값" 절에 있다. 단계가 끝날 때의 tree는 `.dev-notes/checkpoints/`(git이 무시한다)에 묶여 있다.

## 파일

계획과 운영:

- [implementation-plan.md](implementation-plan.md): 단계표, 다시 시작하는 법, 검증 명령, 측정값 전체, 날짜 순의 결정 기록.
- [notes/coordinator-state.md](notes/coordinator-state.md): 주 세션(coordinator)의 진행 기록. 상태, 구현자에게 보낸 넘김 글, gate와 판정이 시간 순으로 있다. 여기 없는 지시는 주 세션의 것이 아니다.
- [notes/design-history.md](notes/design-history.md): 2026-12-04에 `docs/design.md`에서 옮긴 경위. [결정]이 나온 단계와 검토, 고치기 전의 값, 누가 확인했는지, 테스트와 gate 실행의 기록, 그리고 설계 문서의 절마다 지운 단계 이름과 결정 번호.

`notes/research/`, 설계의 바탕:

- [research-cdp.md](notes/research/research-cdp.md), [research-platform.md](notes/research/research-platform.md): CDP driver와 pod 플랫폼(라이브 뷰, display, sandbox, K8s)의 조사. 소스와 문서를 읽었고 돌려 보지는 않았다.
- [facts-stonetread.md](notes/research/facts-stonetread.md), [facts-server-web.md](notes/research/facts-server-web.md), [facts-devops.md](notes/research/facts-devops.md): 이웃 저장소(StoneTread, agent-navigator 서버와 웹, nodeul-devops)에서 찾은 사실.

`notes/design/`:

- [design-spec-A.md](notes/design/design-spec-A.md), [-B](notes/design/design-spec-B.md), [-C](notes/design/design-spec-C.md): 주 세션이 정한 설계 spec. design.md는 이것에서 썼다. A는 도구와 계약, B는 driver 내부와 성능과 빌드, C는 라이브 뷰, 이미지, pod, 보안, 이번 빌드의 범위.
- [decisions-after-m0.md](notes/design/decisions-after-m0.md): M0 뒤 주 세션의 결정.

`notes/m0/`, `notes/m1/`:

- [m0-results.md](notes/m0/m0-results.md): M0의 잰 값, 방법, n, brief와 달라진 것.
- [m1-driver.md](notes/m1/m1-driver.md), [m1-harness.md](notes/m1/m1-harness.md): M1의 두 구현자(driver, fixture/CLI/MCP/e2e)의 노트.

`notes/review-1/`, R1 검토:

- [r1-brief.md](notes/review-1/r1-brief.md): 검토자에게 준 글. 글은 검토자 둘을 말하지만, 실제 검토는 넷이 영역을 나눠 했다(implementation-plan.md의 R1 절).
- `r1-findings-{act,daemon,harness,read}.md`: 네 검토자의 지적.
- [r1-decisions.md](notes/review-1/r1-decisions.md): 지적에 대한 주 세션의 결정(C1~C4, D1~D12, R1~R8, A1~A12).
- `r1-response-{daemon,driver,harness,qa}.md`: 지적마다 고친 방법과 시험.

`notes/m2/`:

- [m2-notes.md](notes/m2/m2-notes.md), [m2-plan.md](notes/m2/m2-plan.md): M2의 입력과 나눔. 둘이 어긋나면 m2-plan.md가 새것이다.
- [m2-control.md](notes/m2/m2-control.md), [m2-guard.md](notes/m2/m2-guard.md), [m2-live.md](notes/m2/m2-live.md), [m2-harness.md](notes/m2/m2-harness.md): 쪽마다의 노트(제어와 승인과 trace, guard, 라이브 뷰, CLI/MCP/e2e).

`notes/review-2/`, R2 검토와 고침:

- `r2-findings-{control,guard,live,wiring}.md`: 네 검토자의 지적.
- [r2-fix-plan.md](notes/review-2/r2-fix-plan.md): 판정과 주인. 지적의 "fix" 줄과 어긋나면 이 파일이 이긴다.
- [r2-fix-guard.md](notes/review-2/r2-fix-guard.md), [r2-fix-live.md](notes/review-2/r2-fix-live.md): 두 fixer의 기록. r2-fix-live.md에 라이브 뷰의 입력기와 붙여넣기 추가가 있다.
- [r2-closer.md](notes/review-2/r2-closer.md): closer의 증명, 잰 값, gate. 뒤에 도움 요청 문구(M1)와 M6의 고침이 붙어 있다.

`notes/m3/`, M3 QA와 수치(실제 페이지에서 찾은 것과 QA 실행):

**2026-12-05 기본 대기 개선.** `act`는 입력 뒤 결과 영역이 바뀌는 과정과 로딩 문구의 실제 노출 여부를 확인한다. 기존 목록이 짧은 문구 하나로 바뀌면 같은 영역을 최대 2초 더 관찰하고, 가려진 로딩 카드가 많으면 여러 차례로 나눠 검사한다. 512개 카드를 만든 로컬 시험에서 마지막 카드를 눌렀을 때 기존 응답은 1.08초에 중간 화면을, 개선 응답은 2.04초에 최종 재고를 담았다. 네이버 환율의 마지막 두 이미지 비교에서는 직접 측정 10회 모두 정확했고, 교차 실행의 표시 후 응답 중앙값은 3.26초에서 3.41초로 늘었다. [기본 대기 계약](../design.md#43-act) · [최종 검증과 한계](notes/m3/default-wait-language-aria-slides.md)

- [행동 완료·패널 스냅샷과 지도 검증](notes/m3/browser-performance-results.md), [Terra 6.1·Luna 첫 화면 비교](notes/m3/first-view-ab.md), [모델별 핵심 과제 및 실제 지도 조회](notes/m3/model-core-and-spot.md)
- [Terra 6.1과 Luna로 실행한 Nodeul·ego 시나리오별 시간·비용 비교](notes/m3/ego-nodeul-comparison.md)
- [`until` 없는 기본 대기, 지연 결과 및 두 모델 재비교](notes/m3/default-wait-and-models.md)
- [네이버 검색·지도 실사이트에서의 첫 응답과 최종 정답](notes/m3/naver-live-default-wait.md)
- [네이버 환율 위젯이 보인 뒤의 대기 시간](notes/m3/naver-fx-widget-lag.md)
- [결과 영역·비활성 ARIA·다수 슬라이드의 기본 대기 검증](notes/m3/default-wait-language-aria-slides.md)
- [웹 조작 중심 QA 개편과 모델별 기준선](notes/m3/action-workflow-evaluation.md)

- [real-sites.md](notes/m3/real-sites.md): 실제 한국어 서비스 페이지에서 찾은 것(A, C, H, J, N, T1~T4)과 측정 실행에서 찾은 M1~M6.
- [real-sites-fixes-reading.md](notes/m3/real-sites-fixes-reading.md): 읽는 쪽 fixer의 고침.
- [qa-notes.md](notes/m3/qa-notes.md): QA 담당의 진행 기록(준비, 시험 실행, 측정 실행, 다시 돌림, 결정). 2026-12-04까지 `qa/NOTES.md`였다. QA의 방법과 규칙은 [../../qa/README.md](../../qa/README.md)에 있고, 실행 기록 `qa/results/`는 git이 무시한다.

`notes/m4/`:

- [m4-harness.md](notes/m4/m4-harness.md): M4에서 만든 것(`deploy/k8s/`, seccomp 프로필, `dev/k8s-check.sh`, `dev/live.sh`, README), 정한 값, 돌리지 않은 것.
