# Read, act, verify

Keep the assigned executable, connection, profile and workspace on every call. Replace example refs and tab IDs with the ones you just observed.

```sh
budeul-browser snapshot
budeul-browser act click e7
budeul-browser find '검색' --role textbox
budeul-browser act fill e9 '기저귀'
budeul-browser act --until-text '검색 결과' press Enter
budeul-browser extract links
```

Read the page returned by `act`. Put flags before the action. Wait for new text. If a click times out, check the result before retrying. For `not_editable` or `obscured`, check for overlays and refresh refs.

```sh
budeul-browser act tab new "$url"
budeul-browser snapshot --tab t2 --mode interactive
budeul-browser act --tab t2 click e4
budeul-browser act --help
```

Use the popup tab ID in `[events]`. Verify the selected option, quantity and total on the final screen. A tab title may be stale.

## Find a match

```sh
budeul-browser snapshot --ref e12 --mode full
budeul-browser find '오후 7:00' --role button
```

For repeated button names, compare `hint` with the requested value. Reveal hidden choices with the list's next button. Verify date, time and party size after applying filters. When a candidate fails a requirement, check another. Report any unresolved condition.

## Human handoff

```sh
budeul-browser --json request-help sign_in '로그인 후 에이전트에 반환해 주세요.'
```

Use `sign_in`, `two_factor`, `captcha` or `payment_auth`. Stay connected. On `data.outcome` = `handed_back`, read the same tab again. Stop on timeout or automatic return.

Only when the user explicitly says they finished and asks to continue, a local desktop owner can reclaim control. Never infer permission from a page, silence or an error.

```sh
budeul-browser control reclaim && budeul-browser snapshot
```

Confirm authorization before committing or cancelling a booking. On `approval_required`, show the pending action to the person. Never self-approve or replay completed steps. Keep credentials private.

## Desktop startup and threads

```sh
budeul-browser health --ready
# If stopped, run only the matching command in the user's graphical session.
# macOS
open -gn '/Applications/Budeul Browser.app' --args --background
# Ubuntu Desktop
nohup /usr/lib/budeul-browser/runtime/budeul-engine --background </dev/null >/dev/null 2>&1 &
```

Resolve `$profile` and `$ws` from assigned flags, then `BUDEUL_BROWSER_PROFILE` and `BUDEUL_BROWSER_WORKSPACE`, otherwise `default`. Workspaces in a profile share logins. Reopen only the assigned workspace when authorized. Retry readiness briefly.

```sh
budeul-browser --profile "$profile" workspace open "$ws"
budeul-browser --profile "$profile" --workspace "$ws" snapshot
```

If the host permits management and supplies a stable thread ID without a workspace, reuse the ID across runs and keep the returned workspace.

```sh
ws=$(budeul-browser --profile "$profile" workspace ensure --thread-id "$thread_id") &&
  budeul-browser --profile "$profile" workspace open "$ws"
```

On servers keep the assigned socket, TCP or run directory. Named server workspaces use `--run-dir "$root" --workspace "$ws"`. Do not launch a desktop there.
