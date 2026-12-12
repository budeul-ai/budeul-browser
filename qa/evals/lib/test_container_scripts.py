"""Check development startup and E2E cleanup without touching a real Podman machine."""

import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

import qa


class E2EIsolationTests(unittest.TestCase):
    def run_until_failure(self, name, fail_at):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            log = root / "calls"
            log.touch()
            for program, body in {
                "cargo": "echo 'example: test'",
                "podman": """
                    echo "$*" >>"$CALLS"
                    case "$1" in
                        info) echo arm64 ;;
                        secret) if [ "$2" = create ]; then cat >/dev/null; fi ;;
                        create) [ "$FAIL_AT" != create ] || exit 125; echo our-id ;;
                        start) exit 125 ;;
                        *) exit 1 ;;
                    esac
                """,
            }.items():
                executable = root / program
                executable.write_text("#!/bin/sh\n" + body + "\n")
                executable.chmod(0o755)
            result = subprocess.run(
                [Path(qa.REPO) / "scripts/e2e.sh", "--no-build"],
                env=dict(os.environ, PATH=tmp + os.pathsep + os.environ["PATH"],
                         BUDEUL_BROWSER_E2E_NAME=name, BUDEUL_BROWSER_E2E_PORT="17312",
                         BUDEUL_BROWSER_IMAGE_TAG="test", CALLS=str(log), FAIL_AT=fail_at),
                capture_output=True, text=True, timeout=10,
            )
            self.assertNotEqual(result.returncode, 0)
            return log.read_text().splitlines()

    def test_dev_name_is_rejected_before_podman_runs(self):
        self.assertEqual(self.run_until_failure("budeul-browser-dev", "create"), [])

    def test_existing_container_and_its_resources_are_untouched(self):
        name = "budeul-browser-busy"
        calls = self.run_until_failure(name, "create")
        self.assertTrue(any(c.startswith(f"create --name {name} ") for c in calls))
        self.assertFalse(any(c.startswith(("rm ", "volume ", "start ")) for c in calls))
        self.assertTrue(all(name not in c for c in calls if c.startswith("secret ")))

    def test_start_failure_removes_only_our_container_and_anonymous_volume(self):
        calls = self.run_until_failure("budeul-browser-test", "start")
        self.assertTrue(any(" --volume /data " in c for c in calls))
        self.assertIn("start our-id", calls)
        self.assertEqual([c for c in calls if c.startswith(("rm ", "volume "))],
                         ["rm --force --time 0 --volumes our-id"])


class DevStartupTests(unittest.TestCase):
    def test_bad_token_files_leave_the_running_session_alone(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "scripts").mkdir()
            for file in ["run.sh", "common.sh"]:
                shutil.copy(Path(qa.REPO) / "scripts" / file, root / "scripts")
            podman = root / "podman"
            podman.write_text('#!/bin/sh\ntouch "$CALLED"\nexit 1\n')
            podman.chmod(0o755)
            called = root / "called"
            env = dict(os.environ, PATH=tmp + os.pathsep + os.environ["PATH"], CALLED=str(called))
            agent, control = "a" * 32, "b" * 32
            valid = f"BUDEUL_BROWSER_AGENT_TOKEN={agent}\nBUDEUL_BROWSER_CONTROL_TOKEN={control}\n"
            for bad in [valid.replace("BUDEUL_", "OLD_"), valid * 2, valid.replace(agent, ""),
                        valid.replace(control, agent), valid.replace(control, "too-short"),
                        valid.replace(control, "bad " + control)]:
                (root / ".dev-tokens.env").write_text(bad)
                result = subprocess.run([root / "scripts/run.sh"], env=env, text=True,
                                        capture_output=True, timeout=5)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn(".dev-tokens.env", result.stderr)
                self.assertFalse(called.exists())
                for value in [agent, control]:
                    self.assertNotIn(value, result.stdout + result.stderr)
            subprocess.run([root / "scripts/run.sh", "--stop"], env=env, check=True, timeout=5)
            self.assertTrue(called.exists())
