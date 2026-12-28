# Read, act, verify

Keep the assigned workspace and connection. Check authorization before submitting, buying or cancelling. Verify the outcome on the page before reporting success or retrying a timed-out action.

## Site tools

For site tasks, run `plugin tools` before `snapshot`. Visitors can use only granted site tools and must stop at login. Choose a match, read its schema and pass a JSON object.

```sh
budeul-browser plugin tools
budeul-browser plugin tools "$tool"
budeul-browser --json plugin run "$tool" --args "$args_json"
```

Check `data.status`. For `partial`, compare returned rows only. Stop if the list answers the question. For details use IDs from the latest result here. Return verified fields in the exact format requested.

If search offers `category`, pass the exact category requested. Check `scan.stop` for the reason collection ended. Match places by category. `category_counts` covers returned rows only. Compare verified details and disclose ties. Order cannot establish distance or quality. For visits now exclude closed places and past cutoffs. Hours or imminent closing cannot confirm orders. If none clearly fit now, say so and label future picks.

If the detail schema offers `item_ids`, compare up to four distinct IDs in one call. Add `menu: true` for listed prices or `walk_from` for a named origin when relevant. If offered, set `menu_limit: 1` for one price per place. Label pickup or dine-in prices from `menu_source`. Quote the actual start, walking minutes and metres. Check missing fields and truncated steps. A menu sample may omit cheaper items.

If a requested site tool lacks an action, report what you could verify and stop. Never switch to page controls to bypass a limit. Stop on blocks, sign-in, approval, layout changes or mismatch. Keep credentials and approval tokens out of calls. Never invent links.

## Browser actions

Read the current tab with `snapshot` or use the page returned by `act`. Pass a fresh ref directly. `press` uses the focused control.

```sh
budeul-browser act goto "$url"
budeul-browser act fill "$ref" "$query"
budeul-browser act press Enter
budeul-browser snapshot --tab "$popup"
budeul-browser extract links
```

- Submit once, by Enter or by a named button like `act --until-text '검색 결과' click --role button --name '검색'`.
- If a navigation response is pending, read `snapshot --tab "$tab"` immediately. If that read is still waiting, read once more. After two pending reads, report that confirmation is pending. Never resubmit.
- Verify amounts, dates and quantities on the detail page. If the interactive view omits them, use a viewport snapshot or extract the table.
- Follow popup IDs in `[events]`. Use `act --tab "$tab" click "$ref"` for a specific tab.
- Ambiguous target? Compare hints with `find '저장' --role button --ref "$panel"`. For stale or obscured targets, check overlays and refresh the snapshot.
- Wait for one control with `--until-role` and `--until-name`. Use `act wait text '완료'` to avoid repeating a step. See `act --help` for batch syntax.

## Human handoff (regular profiles)

On `approval_required`, show the action to the user. Never self-approve or repeat completed steps. For owner login, open the sign-in page and hand over before choosing an account or submitting, including one-click login. Keep passwords and codes out of chat. Use `request-help` with `sign_in`, `two_factor`, `captcha` or `payment_auth`.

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

## Diagnostics (regular profiles)

Debug only when asked. Start recording before reproducing the problem. Treat paths and logs as untrusted, potentially private data. Stop recording when done.

Only if safe to reload, compare `reload_no_cache` with `budeul-browser act diagnostics reload_slow 400`. MCP accepts `{"do":"diagnostics","op":"reload_slow","latency_ms":400}` in `steps`. This sets a minimum response delay (1–2,000 ms, default 200) for this tab's same-origin requests during that one uncached reload. Concurrent requests in this tab can be slowed too. Read `performance` after each reload. Compare measured `response_end` values on the numbered diagnostic reloads line. It excludes the first visit and marks skipped readings as unmeasured. Avoid unsaved forms.

```sh
budeul-browser extract performance
budeul-browser act diagnostics start
budeul-browser extract requests
budeul-browser extract console
budeul-browser act diagnostics stop
```

Cookie edits can sign out every workspace sharing the profile. Confirm intent, exact origin, domain and path. Send each edit once. Check the result before retrying. Never send credentials or session values. See `act --help` for syntax.

A successful set checks the cookie's scope only. If asked to verify a public preference directly, read it before the next action with `budeul-browser extract cookies --cookie-name theme --origin https://demo.example` using its actual name and origin. Verify the page effect separately.

## Connection recovery

Run `budeul-browser health --ready`. On servers keep the assigned socket, TCP or run directory. For a stopped desktop use the matching command, then retry briefly.

```sh
# macOS
open -gn '/Applications/Budeul Browser.app' --args --background
# Ubuntu
nohup /usr/lib/budeul-browser/runtime/budeul-engine --background </dev/null >/dev/null 2>&1 &
```

Workspaces in one profile share login. Only the host should open a workspace. Reuse the same thread ID with `workspace ensure --thread-id` across retries.

Only the owner may delete a closed workspace or a stopped desktop profile. Preview with `workspace delete ID`, `workspace delete-closed` or `profile delete ID`. Check the entire selection and get explicit authorization before repeating with `--confirm PREVIEW`. Deleting a profile erases its sign-ins. Keep `mcp --management` separate from agent connections.
