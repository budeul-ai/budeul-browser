"""Compare real background trace and visual JPEGs against known local page states."""
import json
import re
import statistics
import time

from PIL import Image

from installed import wait


def page(before, after):
    # Neutral tones avoid differences between display profiles. Keep the center
    # pixel clear of the controls and change it synchronously with the message.
    return f"""<!doctype html><title>Picture check</title><link rel="icon" href="data:,">
    <body style="background:rgb({before},{before},{before})">
    <button>Inspect</button><p role="status">Previous state</p>
    <script>
    let count = 0
    document.querySelector('button').onclick = event => {{
      if (!event.isTrusted) return
      document.body.style.backgroundColor = 'rgb({after},{after},{after})'
      document.querySelector('p').textContent = 'Current state ' + (++count)
    }}
    </script>""".encode()


def verify(path, tone):
    with Image.open(path) as image:
        assert image.format == "JPEG"
        center = image.getpixel((image.width // 2, image.height // 2))
        assert max(abs(value - tone) for value in center) < 9, (path.name, center, tone)
        return image.size


def check_pictures(count, home, call, origin, files):
    trace = home / "profiles" / "work" / "trace"
    times = {"default": [], "until": []}
    for n in range(count):
        before, after = ((35, 95) if n % 2 == 0 else (155, 215))
        name = f"frames/{n}.html"
        files[name] = ("text/html", page(before, after))
        url = origin + "/" + name
        mode = "until" if n % 4 in (1, 2) else "default"

        def act(expected, *step):
            flags = ["--until-text", expected] if mode == "until" else []
            result = call("work", "act", *flags, *step).stdout.partition("[view]")[2]
            assert expected in result, result
            return result

        first = act("Previous state", "goto", url)
        button = re.search(r'button "Inspect".*?\[ref=(e\d+)\]', first)
        assert button, first
        start = time.monotonic()
        act("Current state 1", "click", button[1])
        times[mode].append(round((time.monotonic() - start) * 1000, 1))
        image = home / f"visual-{n}.jpg"
        call("work", "snapshot", "--visual", "--save", image)
        size = verify(image, after)

        def records():
            found = {}
            for item in trace.glob("*/*.json"):
                record = json.loads(item.read_text())
                if record["url_after"] == url:
                    action = record["steps"][0]["step"]["do"]
                    assert action not in found, action
                    found[action] = item
            return found if {"goto", "click"} <= found.keys() else None

        saved = wait(records, "the two trace records", seconds=12)
        for action, when, expected in [("goto", "after", before), ("click", "before", before),
                                       ("click", "after", after)]:
            item = saved[action]
            picture = item.with_name(f"{item.stem}-{when}.jpg")
            assert picture.exists(), (action, when, json.loads(item.read_text()).get("screenshots_skipped"))
            assert verify(picture, expected) == size
    print("PASS background trace and visual pixels", count, "pages, median click ms",
          {mode: statistics.median(rows) for mode, rows in times.items() if rows}, flush=True)
