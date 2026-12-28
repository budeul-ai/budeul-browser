"""Offline API 3 list traversal in a product plugin, independent of any map rules."""

import argparse
import json
import os
import subprocess
import tempfile
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import urlsplit


def product(number):
    return f"""<li style="height:180px"><a target="_blank" href="/store/products/{number}">Desk {number}</a>
    <button>Desk {number} Favorite</button><a href="/store">Demo · Certified</a><p>Desk {number}12,300원</p></li>"""


class Handler(BaseHTTPRequestHandler):
    searches = 0
    details = 0

    def log_message(self, *args):
        pass

    def do_GET(self):
        path = urlsplit(self.path).path
        html = '<form action="/results"><input name="query" aria-label="Search"></form>'
        if path == "/results":
            Handler.searches += 1
            html = html.replace("name=", 'value="desk" name=')
            html += f"""<h2>desk results</h2><h3>Offers</h3>
            <div id="box" style="height:135px;overflow-y:auto"><ul id="rows">
            <li><button>광고</button></li>{product(10)}</ul></div>
            <template id="more">{product(11)}{product(12)}</template>
            <script>
              box.onscroll=()=>{{
                if(!box.scrollTop)return;
                box.onscroll=null;
                rows.append(more.content);
              }}
            </script>"""
        elif "/products/" in path:
            Handler.details += 1
        content = ('<!doctype html><meta charset="utf-8">' + html).encode()
        self.send_response(200)
        self.send_header("Content-Type", "text/html;charset=utf-8")
        self.send_header("Content-Length", str(len(content)))
        self.end_headers()
        self.wfile.write(content)


def exercise(root, args, origin):
    package = json.loads((Path(__file__).parent / "data/products.json").read_text())
    package.update(engine_api=3, start=origin + "/list")
    package["search"].update(origin=origin, scroll_limit=1)
    package["detail"].update(origins=[origin], brand_routes=[])
    file = root / "plugin.json"
    file.write_text(json.dumps(package))
    env = {k: v for k, v in os.environ.items() if not k.startswith("BUDEUL_BROWSER_")}
    env.update(BUDEUL_BROWSER_CHROMIUM=str(args.chromium.resolve()), BUDEUL_BROWSER_ALLOW_LOOPBACK="1",
               BUDEUL_BROWSER_DESKTOP_HOME=str(root / "data"), BUDEUL_BROWSER_TRACE="0")

    def run(binary, *params):
        cmd = [args.bin_dir.resolve() / binary, *params]
        return json.loads(subprocess.check_output(cmd, env=env, timeout=50, text=True))

    def cli(*params):
        return run("budeul-browser", "--json", "plugin", *params)

    def search(limit):
        command = json.dumps({"query": "desk", "limit": limit})
        return cli("run", "sample_products_search", "--args", command)["data"]

    cli("install", str(file))
    helper = "budeul-browser-desktop"
    run(helper, "open", "default")
    try:
        first = search(1)
        assert first["scan"]["scrolls"] == 0 and first["items"][0]["label"] == "Desk 10", first
        assert search(1)["verified_by"] == "verified_same_document"
        extended = search(3)
        assert extended["verified_by"] == "verified_same_document" and Handler.searches == 1, extended
        assert extended["scan"] == {"observed": 3, "scrolls": 1, "stop": "limit"}, extended
        assert [r["label"] for r in extended["items"]] == ["Desk 10", "Desk 11", "Desk 12"]
        assert all(r["seller"] == "Demo" for r in extended["items"])
        assert all(r["price_krw"] == 12300 for r in extended["items"]), extended
        assert extended["ads_skipped"] == 1 and Handler.details == 0
        print("PASS product binding, shared scroll, no duplicate search, no product clicks")
    finally:
        run(helper, "quit", "default")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--bin-dir", type=Path, required=True)
    parser.add_argument("--chromium", type=Path, required=True)
    with ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server, tempfile.TemporaryDirectory() as tmp:
        threading.Thread(target=server.serve_forever, daemon=True).start()
        try:
            exercise(Path(tmp), parser.parse_args(), f"http://127.0.0.1:{server.server_port}")
        finally:
            server.shutdown()
