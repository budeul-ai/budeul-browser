"""Paired first-read checks on the same disposable local fixture, with no wait flags."""

import contextlib
import json
import re
import time

# A failed first read stays in the sample, including the unmarked timer.
CASES = {
    "busy": ("busy.html", "눌러 보기", "움직이는 중", "버튼을 눌렀습니다"),
    "native": ("static-filters.html", "Available only", "Collection", ""),
    "status80": (
        "first-observation.html?case=",
        "Refresh",
        "Previous edition",
        "Edition 3",
    ),
    "unmarked160": (
        "first-observation.html?case=unmarked",
        "Refresh",
        "Previous edition",
        "Edition 3",
    ),
    "locked340": (
        "first-observation.html?case=locked",
        "Refresh",
        "Previous edition",
        "Edition 3",
    ),
    "lockedDone": (
        "first-observation.html?case=locked-done",
        "Refresh",
        "Previous edition",
        "Edition 3",
    ),
    "routeDone": (
        "first-observation.html?case=route-done",
        "Refresh",
        "Previous edition",
        "Edition 3",
    ),
    "route340": (
        "first-observation.html?case=click-route",
        "Refresh",
        "Previous edition",
        "Edition 3",
    ),
    "filter220": (
        "first-observation.html?case=filter",
        "Available only",
        "Collection",
        "8 titles",
    ),
    "hydration320": (
        "first-observation.html?case=hydration",
        "",
        "Available today",
        "",
    ),
}

EGO = r"""
const page = task.page("p1");
const start = performance.now();
await page.goto(url);
const first = await page.snapshot();
const row = {load_ok:first.includes(initial)};
if (name) {
  const match = name === "Available only"
    ? first.match(/checkbox \[ref=(\d+)[^\n]*\n\s+text "Available only"/)
    : first.split("\n").find(line => line.includes('loc=role:button[name="' + name + '"'))?.match(/\[ref=(\d+)/);
  if (!match) throw Error('Missing test control: ' + name);
  const click = performance.now();
  await page.click('@' + match[1]);
  const text = await page.snapshot();
  const end = performance.now();
  row.load_ms = click-start;
  row.click_ms = end-click;
  row.total_ms = end-start;
  if (result) {
    row.click_ok = text.includes(result);
  } else {
    // This snapshot shows the checkbox label but omits the checked property.
    // Time that independent proof separately, keeping the snapshot interval intact.
    row.click_ok = text.includes(name) && await page.evaluate(() =>
        document.querySelector('input[type="checkbox"]')?.checked === true);
  }
  row.verify_ms = performance.now()-end;
} else {
  row.total_ms = row.load_ms = performance.now()-start;
}
if ((await page.url()).split('#')[0] !== url) throw Error("Unexpected page");
console.log("EGO_FIXTURE_RESULT " + JSON.stringify(row));
"""


def budeul(call, url, name, initial, result):
    started = time.perf_counter()
    tab, first = call("goto", url)
    row = {"load_ok": initial in first}
    if not name:
        row["load_ms"] = row["total_ms"] = (time.perf_counter() - started) * 1000
        return row
    role = "checkbox" if name == "Available only" else "button"
    match = re.search(rf'{role} "{re.escape(name)}".*?\[ref=(e\d+)\]', first)
    if not match:
        raise RuntimeError("Missing test control: " + name)
    click = time.perf_counter()
    after, text = call("click", match[1])
    end = time.perf_counter()
    if after != tab:
        raise RuntimeError("Click changed tabs")
    ok = (
        result in text
        if result
        else bool(re.search(r'checkbox "Available only".*\bchecked\b', text))
    )
    row.update(
        load_ms=(click - started) * 1000,
        click_ms=(end - click) * 1000,
        total_ms=(end - started) * 1000,
        click_ok=ok,
        verify_ms=(time.perf_counter() - end) * 1000,
    )
    return row


def compare(ego, cli, env, checked_json, origin, args):
    results = {
        f"{engine}/{case}": [] for case in CASES for engine in ("default", "ego")
    }
    with contextlib.ExitStack() as stack:
        ego.benchmark_space(stack)
        for index in range(-args.warmup, args.repeat):
            labels = list(CASES)
            offset = index % len(labels)
            for label in labels[offset:] + labels[:offset]:
                path, name, initial, result = CASES[label]
                sep = "&" if "?" in path else "?"
                url = f"{origin}/nav/{path}{sep}sample={index}"

                def call(*step, expected_url=url):
                    reply = checked_json(
                        env, cli, "--profile", "default", "--json", "act", *step
                    )
                    if not reply["ok"]:
                        raise RuntimeError(reply["text"])
                    page = reply["data"]["observation"]["page"]
                    if page["url"].split("#")[0] != expected_url:
                        raise RuntimeError("Unexpected page")
                    return page["tab"], reply["text"].split("[view]")[-1]

                engines = (
                    ("ego", "default")
                    if (index + list(CASES).index(label)) % 2
                    else ("default", "ego")
                )
                for engine in engines:
                    wall = time.perf_counter()
                    if engine == "default":
                        row = budeul(call, url, name, initial, result)
                    else:
                        values = json.dumps([url, name, initial, result])
                        row = ego.ego(
                            ego.space_script()
                            + f"const [url,name,initial,result]={values};\n"
                            + EGO
                        )
                    row["cli_wall_ms"] = (time.perf_counter() - wall) * 1000
                    if index >= 0:
                        results[f"{engine}/{label}"].append(row)
    return results
