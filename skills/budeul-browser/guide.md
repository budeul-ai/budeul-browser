# Read, act, verify

Use the executable that printed this guide. Repeat assigned flags before each command or keep the supplied environment. Replace example refs and tab IDs with the ones you just observed.

```sh
budeul-browser snapshot
budeul-browser act click e7
budeul-browser find '검색' --role textbox
budeul-browser act fill e9 '기저귀'
budeul-browser act --until-text '검색 결과' press Enter
budeul-browser extract links
```

Read the page returned by `act`. Put flags before the action. For delayed results, wait for text that was absent before. If a click times out, check the result before retrying. Report the visible outcome.

```sh
budeul-browser act tab new "$url"
budeul-browser snapshot --tab t2 --mode interactive
budeul-browser act --tab t2 click e4
budeul-browser act --tab t2 wait text '처리 완료'
budeul-browser act --help
```

After navigation, a popup or a stale ref, check the active tab and read fresh refs.

## Human handoff

```sh
budeul-browser --json request-help sign_in '로그인 후 에이전트에 반환해 주세요.'
```

Keep the request connected. For private steps use `sign_in`, `two_factor`, `captcha` or `payment_auth`. Only on `data.outcome` = `handed_back`, run `budeul-browser snapshot --tab t2` on the original tab. Stop on timeout or automatic return.

On `approval_required`, show the exact pending action to the person. Never self-approve or replay completed steps. Keep credentials out of commands and chat.

## Desktop startup and threads

```sh
budeul-browser health --ready
# If stopped, use the matching command in the user's graphical session.
# macOS
open -gn '/Applications/Budeul Browser.app' --args --background
# Ubuntu Desktop
nohup /usr/lib/budeul-browser/runtime/budeul-engine --background </dev/null >/dev/null 2>&1 &
```

Use the assigned profile and workspace IDs for `$profile` and `$ws`. Explicit flags take priority over `BUDEUL_BROWSER_PROFILE` and `BUDEUL_BROWSER_WORKSPACE`. Each defaults to `default`. Workspaces in a profile share login data.

After startup, reopen a closed assigned workspace only if authorized. Retry readiness briefly. Do not switch targets on failure.

```sh
budeul-browser --profile "$profile" workspace open "$ws"
budeul-browser --profile "$profile" --workspace "$ws" health --ready
```

When the host permits workspace management and supplies a stable thread ID without a workspace, use the same ID across runs. Keep the returned workspace on subsequent calls.

```sh
ws=$(budeul-browser --profile "$profile" workspace ensure --thread-id "$thread_id") &&
  budeul-browser --profile "$profile" workspace open "$ws" &&
  budeul-browser --profile "$profile" --workspace "$ws" snapshot
```

On servers keep the provisioned socket, TCP or run directory. A named server workspace uses `--run-dir "$root" --workspace "$ws"`. Do not launch a desktop there.
