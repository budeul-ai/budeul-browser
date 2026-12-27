"""Check the event boundaries and artifact dependencies, in addition to actionlint."""
import json
from pathlib import Path
import unittest

import yaml


def workflow(name):
    path = Path(__file__).resolve().parents[2] / ".github/workflows" / (name + ".yml")
    return yaml.load(path.read_text(), Loader=yaml.BaseLoader)


class Workflows(unittest.TestCase):
    def test_mac_is_post_merge_only(self):
        ci = workflow("ci")
        self.assertEqual(set(ci["on"]), {"pull_request", "push"})
        self.assertEqual(ci["on"]["push"], {"branches": ["main"]})
        self.assertEqual(ci["permissions"], {"contents": "read"})
        jobs = ci["jobs"]
        self.assertEqual(jobs["checks"]["runs-on"], "ubuntu-24.04")
        self.assertIn("github.event_name == 'push'", jobs["mac"]["if"])
        self.assertEqual(json.loads(jobs["mac"]["with"]["platforms"]), ["macos-arm64"])
        self.assertEqual(jobs["mac"]["needs"], "checks")
        self.assertEqual(jobs["linux"]["needs"], "checks")
        self.assertEqual(jobs["images"]["needs"], ["checks", "linux"])
        self.assertIn("needs.checks.outputs.linux", jobs["linux"]["with"]["platforms"])
        for job in ("images", "linux"):
            self.assertIn("github.event_name == 'pull_request'", jobs[job]["if"])

    def test_release_and_manual_runs_keep_all_platforms(self):
        release = workflow("release")
        self.assertEqual(set(release["on"]), {"push", "workflow_dispatch"})
        self.assertEqual(set(release["on"]["push"]), {"tags"})
        jobs = release["jobs"]
        self.assertEqual(jobs["build"]["uses"], "./.github/workflows/build.yml")
        self.assertNotIn("with", jobs["build"])
        build = workflow("build")
        inputs = build["on"]["workflow_call"]["inputs"]
        platforms = json.loads(inputs["platforms"]["default"])
        self.assertCountEqual(platforms, ["linux-amd64", "linux-arm64", "macos-arm64"])
        self.assertEqual(inputs["desktop"]["default"], "true")
        self.assertEqual(inputs["rust_tests"]["default"], "true")
        self.assertIn("inputs.platforms", build["jobs"]["build"]["strategy"]["matrix"]["platform"])
        for job in ("release_images", "publish"):
            self.assertIn("github.ref_type == 'tag'", jobs[job]["if"])
            self.assertIn("github.event_name == 'push'", jobs[job]["if"])
        self.assertEqual(jobs["release_images"]["needs"], "build")
        self.assertEqual(jobs["publish"]["needs"], "release_images")
        self.assertEqual(jobs["verify_images"]["needs"], "build")
