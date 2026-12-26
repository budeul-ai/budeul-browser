# Read, act, verify

Keep the assigned connection and workspace. Check authorization before submitting, buying or cancelling. Verify the outcome on the page before reporting success or retrying a timed-out action.

## Site tools

For a site task, run `plugin tools` before `snapshot`. Visitor workspaces only allow their granted site tools. Choose a match, read its schema and pass a JSON object.

```sh
budeul-browser plugin tools
budeul-browser plugin tools "$tool"
budeul-browser --json plugin run "$tool" --args "$args_json"
```

Check `data.status`. For `partial`, compare only returned rows. Use IDs from the latest result here. Return verified fields in the exact format requested.

On blocks, sign-in, approval, changed layout or mismatch, stop and report what remains unverified. Never invent links or assume a step ran. Keep credentials and approval tokens out of tool calls. The host manages grants.

## Browser actions

When browser actions are allowed, use a current ref or exact role and name. Read the page returned by `act`. Follow popup IDs in `[events]`.

```sh
budeul-browser snapshot
budeul-browser act goto "$url"
budeul-browser act fill --role textbox --name '검색어' '기저귀'
budeul-browser act --until-text '검색 결과' click --role button --name '검색'
budeul-browser extract links
```

- Ambiguous target? Compare hints with `find '저장' --role button --ref "$panel"` and use a verified ref. For stale or obscured targets, check overlays and refresh the snapshot.
- Put `--tab` before the action. Wait for one enabled control with `--until-role` and `--until-name`. After an action, use `act wait` to avoid repeating it. Use `--until-load` only for an early look. See `act --help` for batch syntax.

## Human handoff

On `approval_required`, show the action to the user. Never self-approve or repeat completed steps. For login or verification, keep secrets out of chat and use `request-help` with `sign_in`, `two_factor`, `captcha` or `payment_auth`.

```sh
budeul-browser --json request-help sign_in '로그인 후 제어권을 돌려주세요.'
budeul-browser --json request-help --status "$request_id"
```

Poll with the same ID only while `pending`. After `handed_back`, reread the tab. Stop on refusal, timeout or automatic return. Only a local owner may use `control reclaim` when the user explicitly says they finished and asks to continue.

## Images and files

Use a fresh image ID and CSS viewport coordinates. Upload only an authorized file (≤512 KiB). Selection may share it immediately. Save downloads (≤8 MiB) to a new path. Never execute them.

```sh
budeul-browser snapshot --visual --save view.jpg
budeul-browser act pointer "$visual_id" 320 180
budeul-browser act upload --role button --name 'File input' ./sample.txt
budeul-browser extract downloads
budeul-browser extract downloads --file-id "$id" --save out.csv
```

## Connection recovery

Run `budeul-browser health --ready`. On servers keep the assigned socket, TCP or run directory. For a stopped desktop use the matching command, then retry briefly.

```sh
# macOS
open -gn '/Applications/Budeul Browser.app' --args --background
# Ubuntu
nohup /usr/lib/budeul-browser/runtime/budeul-engine --background </dev/null >/dev/null 2>&1 &
```

Workspaces in one profile share login. Only the host should open a workspace. Reuse the same thread ID with `workspace ensure --thread-id` across retries.
