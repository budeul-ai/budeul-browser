"""Model QA adapter for the installed ego Page API. The model supplies data, never Node code."""
import contextlib
import http.client
import http.server
import json
import os
from pathlib import Path
import re
import subprocess
import threading
import uuid
from urllib.parse import urlsplit

HERE = Path(__file__).resolve().parent
CANONICAL = "http://127.0.0.1:18080"
PUBLIC = "https://www.rfc-editor.org/rfc/rfc9457.html"
CASE_PATHS = {
    "/real/result-list.html": set(),
    "/real/directions.html": set(),
    "/forms/form-post.html": {"/echo"},
    "/nav/popup.html": {"/nav/popup-child.html"},
    "/nav/busy.html": set(),
    "/nav/search-ready.html": {"/api/delayed"},
    "/outline/long-page.html": set(),
    "/real/place-panel.html": {"/real/place/list.html", "/real/place/entry.html"},
}
SPACE_ID = None
SPACE_NAME = None
control_lost = False
BUNDLE = HERE / "ego_benchmark_page.mjs"
MARK = "EGO_FIXTURE_RESULT "

class SpaceInterrupted(Exception):
    """Ego stopped the task, including when the user takes control."""


def stop_for_space():
    global control_lost
    control_lost = True
    raise SpaceInterrupted("Ego task space is inactive or no longer under benchmark control; benchmark stopped.")


def check_space_diagnostics(output):
    # Ego 2.2.1 emits its hard-stop guidance even if the submitted JS catches the
    # exception and exits successfully. Page/model output is framed separately.
    for line in output.splitlines():
        if line.startswith(MARK):
            continue
        if re.match(r"^(?:Error: )?(?:[\w.]+: )?(?:"
                    r"Benchmark space is no longer under agent control$|"
                    r"This task space is no longer assigned to the agent: its task has ended|"
                    r"Control of this task space is with the user, either through task\.handOff\(\)|"
                    r"EGO_TASK_SPACE_(?:USER_IN_CONTROL|INACTIVE)\b)", line.strip()):
            stop_for_space()


def ego(script):
    result = subprocess.run(["ego-browser", "nodejs"], input=script, text=True, capture_output=True,
                            timeout=90, check=False)
    output = result.stdout + "\n" + result.stderr
    check_space_diagnostics(output)
    lines = [line[len(MARK):] for line in output.splitlines()
             if line.startswith(MARK)]
    if result.returncode or not lines:
        raise RuntimeError("ego-browser did not finish the script: " +
                           (result.stderr or result.stdout).strip()[-1000:])
    return json.loads(lines[-1])


def space_script():
    if control_lost:
        stop_for_space()
    if SPACE_ID is None:
        raise RuntimeError("initialize the benchmark TaskSpace first")
    return (f"const task=await taskSpace({int(SPACE_ID)});"
            f"if(task.ownership!=='agent'||task.name!=={json.dumps(SPACE_NAME)})"
            "throw Error('Benchmark space is no longer under agent control');\n")


def benchmark_space(stack):
    """Use one space throughout a run. An explicitly resumed smoke space must have its exact name."""
    global SPACE_ID, SPACE_NAME
    if control_lost:
        stop_for_space()
    if SPACE_ID is not None:
        raise RuntimeError("a benchmark space is already active")
    resume = os.environ.get("NODEUL_BENCH_EGO_SPACE_ID")
    SPACE_NAME = (os.environ.get("NODEUL_BENCH_EGO_SPACE_NAME") if resume else
                  "Nodeul browser comparison " + uuid.uuid4().hex[:12])
    if resume and (not resume.isdecimal() or not SPACE_NAME or not SPACE_NAME.startswith("Nodeul browser comparison ")):
        raise ValueError("bad benchmark space identity")
    key = int(resume) if resume else SPACE_NAME
    info = ego("const task=await taskSpace(" + json.dumps(key) + ");"
               "console.log(" + json.dumps(MARK) +
               "+JSON.stringify({id:task.spaceId,name:task.name,owner:task.ownership}));")
    if info["name"] != SPACE_NAME or info["owner"] != "agent":
        stop_for_space()
    SPACE_ID = info["id"]

    def finish():
        global SPACE_ID, SPACE_NAME
        try:
            if control_lost or os.environ.get("NODEUL_BENCH_EGO_KEEP_FOR_NEXT") == "1":
                return
            ego(space_script() + "await task.finish({keep:[]});console.log('" + MARK + "true');")
        finally:
            SPACE_ID = SPACE_NAME = None

    stack.callback(finish)
    return SPACE_ID


class FixtureProxy(http.server.BaseHTTPRequestHandler):
    """A fresh origin per attempt; forward only the selected fixture and its resources."""
    def log_message(self, *args):
        pass

    def do_GET(self):
        self.serve_fixture()

    def do_POST(self):
        self.serve_fixture()

    def serve_fixture(self):
        parts = urlsplit(self.path)
        allowed = parts.path in self.server.paths or parts.path == "/style.css" or (
            self.server.with_tiles and re.fullmatch(r"/real/place/tiles/[A-Za-z0-9_.-]+\.svg", parts.path))
        if self.headers.get("Host") != self.server.authority or parts.scheme or parts.netloc or not allowed:
            self.send_error(404)
            return
        if self.command == "POST" and parts.path != "/echo":
            self.send_error(405)
            return
        try:
            size = int(self.headers.get("Content-Length", "0"))
        except ValueError:
            self.send_error(400)
            return
        if size < 0 or size > 65536:
            self.send_error(413)
            return
        headers = {"Content-Type": self.headers.get("Content-Type", "application/x-www-form-urlencoded")}
        with contextlib.closing(http.client.HTTPConnection("127.0.0.1", 18080, timeout=5)) as conn:
            conn.request(self.command, self.path, body=self.rfile.read(size), headers=headers)
            response = conn.getresponse()
            if self.command == "POST" and parts.path == "/echo":
                with self.server.audit_lock:
                    self.server.post_echo_count += 1
            content = response.read(4_000_001)
            if len(content) > 4_000_000 or 300 <= response.status < 400:
                self.send_error(502)
                return
            self.send_response(response.status)
            self.send_header("Content-Type", response.getheader("Content-Type", "text/plain"))
            self.send_header("Content-Length", str(len(content)))
            self.send_header("Cache-Control", "no-store")
            self.send_header("Content-Security-Policy", "default-src 'none'; script-src 'self' 'unsafe-inline'; "
                             "style-src 'self' 'unsafe-inline'; img-src 'self' data:; "
                             "frame-src 'self'; connect-src 'self'; form-action 'self'; base-uri 'none'")
            self.end_headers()
            self.wfile.write(content)


def fixture_origin(path, stack):
    handler = http.server.ThreadingHTTPServer(("127.0.0.1", 0), FixtureProxy)
    handler.paths = CASE_PATHS[path] | {path}
    handler.post_echo_count = 0
    handler.audit_lock = threading.Lock()
    handler.with_tiles = path.startswith("/real/")
    handler.authority = f"127.0.0.1:{handler.server_port}"
    thread = threading.Thread(target=handler.serve_forever, daemon=True)
    thread.start()
    stack.callback(handler.server_close)
    stack.callback(thread.join)
    stack.callback(handler.shutdown)
    return handler


def string(size=500):
    return {"type": "string", "minLength": 1, "maxLength": size}


def choice(*items):
    return {"type": "string", "enum": list(items)}


def number(low, high):
    return {"type": "integer", "minimum": low, "maximum": high}


SEL = string()
OPERATIONS = {
    "goto": ("Open the provided task URL or, on the RFC, that URL with a section fragment.", {"url": string(1000)}, ["url"]),
    "snapshot": ("Semantic viewport, full page or subtree outline. Subtree needs a root @ref.", {"scope": choice("viewport","full","subtree"), "root": string(32)}, []),
    "read": ("Read visible rendered DOM elements by CSS, optionally filtering by contained text. Returns text and local link, checked or selected state. Includes rendered frames. Offscreen rows can be read. Use a CSS selector narrow enough for the task.", {"selector": SEL, "contains": string(), "limit": number(1,100), "offset": number(0,20000)}, ["selector"]),
    "click": ("Click a snapshot @ref or unique selector; returns any observed popup label.", {"selector": SEL}, ["selector"]),
    "fill": ("Replace a field's text.", {"selector": SEL, "value": {"type":"string","maxLength":1500}}, ["selector","value"]),
    "select": ("Choose an option by visible label or value.", {"selector": SEL, "value": string()}, ["selector","value"]),
    "press": ("Press a key in a specific element.", {"selector": SEL, "key": choice("Enter","Tab","Escape","ArrowDown","ArrowUp","Space","End","Home")}, ["selector","key"]),
    "wait": ("Wait for a CSS/role/text selector, including text=Success.", {"selector":SEL,"state":choice("visible","attached","hidden","detached")}, ["selector"]),
    "scroll": ("Scroll the page vertically by CSS pixels.", {"pixels":number(-10000,10000)}, ["pixels"]),
    "pages": ("List task-owned page labels (popup labels are in click receipts too).", {}, []),
    "use": ("Continue in a task-owned page by its printed pN label.", {"page":string(12)}, ["page"]),
}
READ_ONLY = {"goto","snapshot","read","wait","scroll","pages","use"}


def steps_schema(public):
    ops = []
    for op,(description,fields,required) in OPERATIONS.items():
        if not public or op in READ_ONLY:
            ops.append({"type":"object","description":description,"additionalProperties":False,
                        "properties":{"op":{"const":op},**fields},"required":["op",*required]})
    return {"type":"object","additionalProperties":False,"required":["steps"],"properties":{
        "steps":{"type":"array","items":{"anyOf":ops},"minItems":1,"maxItems":20},
        "max_chars":number(1000,60000)}}


def open_backend(task, run_id, stack):
    return Backend(task.get("start_url") or task["url"], stack)


class Backend:
    def __init__(self, url, stack):
        self.start_url = url
        self.public = url == PUBLIC
        parsed = urlsplit(url)
        self.proxy = None
        self.popup_viewports = {}
        if self.public:
            self.origin = None
        elif (parsed.path in CASE_PATHS and (
                url == CANONICAL + parsed.path or
                (parsed.path == "/nav/search-ready.html" and url in {
                    CANONICAL + parsed.path + "?case=" + code for code in "abcd"}))):
            self.proxy = fixture_origin(parsed.path, stack)
            self.origin = "http://" + self.proxy.authority
        else:
            raise ValueError("unsupported benchmark start URL")
        self.page = "p1"
        self.tools = [{"name":"ego_run","description":
                       "Run up to 20 ordered ego Page operations together. Start with goto using the task URL "
                       "and snapshot or read to see the new page in the same call. Selectors accept snapshot @refs, "
                       "text=..., loc=role:..., or CSS. When the next actions are known, batch actions, an expected "
                       "wait and the next observation. Print a snapshot or read explicitly when observation is needed.",
                       "inputSchema":steps_schema(self.public)}]
        self.versions = {"browser":"ego lite", "guide":"2.2.1", "adapter":"bounded real Page API batch",
                         "space":"agent-owned", "input":"declarative operations and DOM projection",
                         "fixture_origin":"fresh loopback proxy" if self.origin else "public RFC read-only"}
        metrics = ego(space_script() + """
const p=(await task.pages()).find(p=>p.label==="p1" && p.openedBy==="agent");
if (!p) throw Error("Benchmark p1 missing");
await p.goto("about:blank");
await p.cdp("Emulation.setDeviceMetricsOverride",{width:1280,height:713,deviceScaleFactor:1,mobile:false});
const metrics=await p.evaluate(()=>({width:innerWidth,height:innerHeight,dpr:devicePixelRatio}));
console.log("EGO_FIXTURE_RESULT "+JSON.stringify(metrics));
""")
        if (metrics["width"], metrics["height"]) != (1280,713):
            raise RuntimeError(f"Unexpected CSS viewport: {metrics}")
        self.versions["viewport"] = metrics
        stack.callback(self.reset)

    def reset(self):
        if control_lost:
            return
        ego(space_script() + """
for (const p of await task.pages()) {
  if (p.openedBy !== 'agent') continue;
  if (p.label !== 'p1') await p.close();
}
await task.page('p1').cdp('Emulation.clearDeviceMetricsOverride',{});
await task.page('p1').goto('about:blank');
console.log('EGO_FIXTURE_RESULT true');
""")

    def call(self, tool, args):
        if tool != "ego_run":
            return "Unknown tool; use ego_run.", True
        if not isinstance(args,dict) or set(args)-{"steps","max_chars"}:
            return "Use steps and optional max_chars.", True
        steps = args.get("steps")
        if not isinstance(steps,list) or not 1<=len(steps)<=20:
            return "Provide 1–20 steps.", True
        cap=args.get("max_chars",20000)
        if type(cap) is not int or not 1000<=cap<=60000:
            return "max_chars must be 1000–60000.", True
        for i,step in enumerate(steps,1):
            if not isinstance(step,dict) or not isinstance(step.get("op"),str) or step["op"] not in OPERATIONS:
                return f"Step {i}: unknown operation.", True
            op=step["op"]
            if self.public and op not in READ_ONLY:
                return "The RFC case permits reading only.", True
            _,fields,required=OPERATIONS[op]
            if set(step)-{"op",*fields} or any(k not in step for k in required):
                return f"Step {i}: check the declared fields for {op}.", True
            for k,v in step.items():
                if k=="op": continue
                field=fields[k]
                if field["type"]=="string":
                    valid=isinstance(v,str) and field.get("minLength",0)<=len(v)<=field.get("maxLength",1000) and ("enum" not in field or v in field["enum"])
                else: valid=type(v) is int and field["minimum"]<=v<=field["maximum"]
                if not valid: return f"Step {i}: invalid {k}.",True
            if op=="goto" and step["url"].split("#",1)[0]!=self.start_url:
                return "Only the exact benchmark start URL and same-document fragments can be opened.", True
            if op=="snapshot" and ((step.get("scope")=="subtree") != ("root" in step) or
                                    ("root" in step and not re.fullmatch(r"@\d+",step["root"]))):
                return "Subtree snapshot requires one root such as @21.", True
        payload={"page":self.page, "start":self.start_url, "origin":self.origin,"steps":steps,"cap":cap}
        # Only the fixed, reviewed script is executable. User-controlled arguments enter as JSON data.
        script=space_script()+"const args=JSON.parse("+json.dumps(json.dumps(payload))+");\n"+BUNDLE.read_text()
        try:
            reply=ego(script)
        except (OSError, subprocess.TimeoutExpired, RuntimeError) as error:
            return str(error), True
        self.page=reply["page"]
        self.popup_viewports.update(reply.get("viewports", {}))
        text=reply["text"]
        if self.origin: text=text.replace(self.origin,CANONICAL)
        return text,reply["error"]

    def audit(self):
        audit = {"popup_viewports": dict(self.popup_viewports)}
        if self.proxy:
            with self.proxy.audit_lock:
                audit.update(post_echo_count=self.proxy.post_echo_count, source="per-attempt fixture proxy")
        return audit

    def witness(self):
        text,error=self.call("ego_run",{"steps":[{"op":"snapshot"}]})
        return "" if error else text
