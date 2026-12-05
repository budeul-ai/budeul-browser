"""Off-clock viewport diagnostic on a disposable copy of the benchmark's local form."""
import argparse
from contextlib import ExitStack
from datetime import datetime, timezone
import json
from pathlib import Path

from ego_benchmark_adapter import CANONICAL, SpaceInterrupted, ego, open_backend, space_script


PAGE_METRICS = """() => ({
  width: innerWidth, height: innerHeight, dpr: devicePixelRatio,
  visualWidth: visualViewport.width, visualHeight: visualViewport.height,
  userAgent: navigator.userAgent,
  translationButtonsInDocument: document.querySelectorAll('button[aria-label*="번역"]').length
})"""


def record_viewport():
    opts = argparse.ArgumentParser(add_help=False)
    opts.add_argument("--out", type=Path, default=Path(__file__).resolve().parents[1]
                      / "results" / "ego-nodeul-comparison-01")
    args, _ = opts.parse_known_args()
    output = args.out / "viewport-diagnostic.json"
    if output.exists():
        return
    report = {"fixture": "/forms/form-post.html", "timed_model_run": False,
              "started_at": datetime.now(timezone.utc).isoformat()}
    try:
        with ExitStack() as case:
            url = CANONICAL + report["fixture"]
            backend = open_backend({"url": url}, "viewport-diagnostic", case)
            report["setup_blank_same_script_as_cdp_override"] = backend.versions["viewport"]
            prologue = (space_script() + """
const p=(await task.pages()).find(p => p.label === "p1" && p.openedBy === "agent");
if (!p) throw Error("Missing owned p1");
""")
            report["blank_next_script_before_navigation"] = ego(
                prologue + """if ((await p.url()) !== "about:blank") throw Error("Expected blank p1");\n"""
                + 'console.log("EGO_FIXTURE_RESULT "+JSON.stringify(await p.evaluate('
                + PAGE_METRICS + ')));')
            _, error = backend.call("ego_run", {"steps": [{"op": "goto", "url": url}]})
            if error:
                raise RuntimeError("The fixture navigation failed")
            report["fixture_after_navigation"] = ego(
                prologue + "if (new URL(await p.url()).origin !== " + json.dumps(backend.origin)
                + ") throw Error('Expected only the diagnostic fixture');\n"
                + "const before=await p.evaluate(" + PAGE_METRICS + ");\n"
                + """const outline=await p.snapshot();
const marker=outline.split("\\n").find(line => line.includes("scrollY=") && line.includes("viewport "));
const extraButtonInOutline=outline.includes("텍스트 번역");
""" + "const after=await p.evaluate(" + PAGE_METRICS + ");\n"
                + 'console.log("EGO_FIXTURE_RESULT "+JSON.stringify({before,after,marker,extraButtonInOutline}));')
    except SpaceInterrupted:
        raise
    except Exception as exc:
        # Diagnostic availability is separate from the model's timing and verdict.
        report["error"] = f"{type(exc).__name__}: {str(exc)[:500]}"
    output.parent.mkdir(exist_ok=True, parents=True)
    output.write_text(json.dumps(report, indent=2, ensure_ascii=False) + "\n")
