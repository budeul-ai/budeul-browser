"""Exercise the PR/main split and real Git paths, including moves across scopes."""
import contextlib
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from plan import changed_files, plan

ROOT = Path(__file__).resolve().parents[2]
BOTH = ["linux-amd64", "linux-arm64"]


class Routes(unittest.TestCase):
    def test_docs_and_qa_have_no_mac_or_release_build(self):
        for path, wanted in (
            ("docs/design.md", set()),
            ("CONTRIBUTING.md", set()),
            ("crates/nb-live/vendor/README.md", set()),
            ("crates/nb-input/vendor/README.md", {"rust", "unit_only"}),
            ("crates/nb-cli/tests/skill.rs", {"rust", "unit_only"}),
            ("qa/fixtures/site/README.md", set()),
            ("qa/evals/lib/diagnostic_workflows.py", {"qa"}),
            ("qa/desktop/launch.test.cjs", {"node"}),
            ("qa/e2e/tests/e2e/refs.rs", {"qa", "rust", "unit_only"}),
            ("qa/fixtures/server/src/main.rs", {"qa", "rust", "unit_only"}),
            ("qa/site-plugins/data/places.json", {"qa", "rust", "unit_only"}),
            ("qa/secure-input/rules/sites.json", {"qa", "rust", "unit_only"}),
            ("scripts/ci/plan.py", {"ci", "shell"}),
        ):
            with self.subTest(path=path):
                result = plan([path])
                self.assertEqual({k for k, v in result.items() if v}, wanted)
                self.assertEqual(plan([path], main=True), {"mac": False})

    def test_pr_platforms_never_include_mac(self):
        files = subprocess.check_output(["git", "ls-files", "-z"], cwd=ROOT).split(b"\0")
        self.assertGreater(len(files), 300)
        for path in map(os.fsdecode, files[:-1]):
            run = plan([path])
            self.assertNotIn("mac", run)
            self.assertNotIn("macos-arm64", run["linux"], path)
            if path.startswith("qa/"):
                self.assertFalse(plan([path], main=True)["mac"], path)
            if run["images"]:
                self.assertEqual(run["linux"], BOTH, path)

    def test_embedded_files_source_and_unknown_paths_are_product_changes(self):
        for path in ("skills/budeul-browser/SKILL.md", "skills/budeul-browser/mcp-sites.md",
                     "skills/budeul-browser/guide.md", "packaging/desktop/icon-32.png",
                     "packaging/desktop/icon.svg", "plugins/official.json", "Cargo.lock",
                     "crates/nb-api/src/mcp.rs", ".github/workflows/build.yml", "new/component"):
            with self.subTest(path=path):
                result = plan(["README.md", path])
                self.assertEqual(result["linux"], BOTH)
                self.assertTrue(result["rust"] and result["desktop"] and result["images"])
                self.assertFalse(result["unit_only"])
                self.assertEqual(plan([path], main=True), {"mac": True})

    def test_only_consume_the_required_artifacts(self):
        for path, desktop, images, mac in (
            ("image/Containerfile", False, True, False),
            ("qa/server-workspaces/run.sh", False, True, False),
            ("qa/desktop/workspace_isolation.py", True, True, False),
            ("packaging/desktop/app/main.js", True, False, True),
            ("scripts/package-ubuntu.sh", True, False, False),
            ("scripts/package-macos.sh", False, False, True),
        ):
            with self.subTest(path=path):
                result = plan([path])
                self.assertEqual(result["linux"], BOTH if desktop or images else [])
                self.assertEqual((result["desktop"], result["images"]), (desktop, images))
                self.assertEqual(plan([path], main=True)["mac"], mac)

    def test_mixed_changes_combine_checks(self):
        files = ["qa/evals/run.py", "packaging/desktop/app/main.js", "image/openbox.xml",
                 "qa/fixtures/server/src/workflows.rs"]
        result = plan(files)
        self.assertEqual(result, plan(reversed(files)))
        self.assertEqual(result["linux"], BOTH)
        self.assertTrue(all(result[k] for k in ["qa", "node", "desktop", "images", "rust"]))
        self.assertFalse(result["unit_only"])


class GitChanges(unittest.TestCase):
    def test_pr_uses_merge_base_and_push_includes_every_commit(self):
        def git(*args):
            return subprocess.check_output(["git", *args], text=True).strip()

        def commit():
            git("add", "-A")
            git("-c", "user.name=ci", "-c", "user.email=ci@example.invalid",
                "-c", "commit.gpgsign=false", "commit", "-qm", "sample")
            return git("rev-parse", "HEAD")

        with tempfile.TemporaryDirectory() as folder, contextlib.chdir(folder):
            git("init", "-q", "-b", "main")
            Path("docs").mkdir()
            Path("Cargo.lock").write_text("moved")
            fork = commit()
            Path("Cargo.toml").write_text("base moved")
            base = commit()
            git("checkout", "-qb", "topic", fork)
            for n in range(305):
                Path(f"docs/{n}.md").touch()
            docs = commit()
            self.assertFalse(plan(changed_files(base, docs))["linux"])
            Path("Cargo.lock").rename("docs/line\nbreak.md")
            Path("z-last").touch()
            head = commit()
            paths = changed_files(base, head)
            self.assertIn("Cargo.lock", paths)
            self.assertIn("docs/line\nbreak.md", paths)
            self.assertIn("z-last", paths)
            self.assertNotIn("Cargo.toml", paths)
            self.assertEqual(plan(paths)["linux"], BOTH)
            self.assertEqual(len(changed_files(fork, head, True)), 308)
            self.assertIn("Cargo.toml", changed_files(base, head, True))
            self.assertEqual(changed_files(head, head), [])

    def test_unavailable_base_never_silently_skips_a_build(self):
        with tempfile.TemporaryDirectory() as folder:
            for event in ["pull_request", "push"]:
                output = Path(folder) / event
                env = dict(os.environ, GITHUB_EVENT_NAME=event, BASE_SHA="0"*40,
                           HEAD_SHA="a"*40, GITHUB_OUTPUT=str(output), GITHUB_STEP_SUMMARY=os.devnull)
                result = subprocess.run(["python3", "-IB", str(ROOT / "scripts/ci/plan.py")],
                                        env=env, cwd=folder, text=True, capture_output=True, check=True)
                self.assertIn("::warning::", result.stdout)
                values = dict(line.split("=", 1) for line in output.read_text().splitlines())
                if event == "push":
                    self.assertEqual(values, {"mac": "true"})
                else:
                    self.assertEqual(json.loads(values["linux"]), BOTH)
                    self.assertEqual(values["images"], "true")
