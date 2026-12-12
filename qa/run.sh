#!/usr/bin/env bash
# Entry point for model evaluations, browser E2E and repeatable tool benchmarks.
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo="$(dirname "$here")"

usage() {
  cat <<'HELP'
qa/run.sh eval [options]                      Run model tasks (local by default)
qa/run.sh list                               List registered tasks and variants
qa/run.sh e2e [--no-build] [NAME ...]         Run Chromium integration tests
qa/run.sh bench workspace --bin-dir DIR      Measure desktop actions and repeated frames locally
qa/run.sh bench default-wait [options]        Measure default action readiness on local pages
qa/run.sh bench fx-widget [options]           Measure visible FX widget to first response
qa/run.sh build                              Build the CLI and offline fixture server for QA
qa/run.sh selftest                           Run the offline harness and grading unit tests
HELP
}

command="${1:-help}"
if [ "$#" -gt 0 ]; then shift; fi
case "$command" in
  help|-h|--help) usage ;;
  eval) exec python3 -I -B "$here/evals/run.py" "$@" ;;
  list) exec python3 -I -B "$here/evals/run.py" --list "$@" ;;
  e2e) exec "$repo/scripts/e2e.sh" "$@" ;;
  bench)
    case "${1:-}" in
      workspace) shift; exec python3 -I -B "$here/benchmarks/workspace.py" "$@" ;;
      default-wait) shift; exec python3 -I -B "$here/benchmarks/default-wait/adaptive_wait_probe.py" "$@" ;;
      fx-widget) shift; exec python3 -I -B "$here/benchmarks/fx-widget/fx_widget_timing.py" "$@" ;;
      *) usage >&2; exit 2 ;;
    esac ;;
  build) exec python3 -I -B "$here/evals/lib/qa.py" "$@" ;;
  selftest)
    cd "$repo"
    exec python3 -I -B -m unittest discover -s qa/evals/lib -p 'test_*.py' -v ;;
  *) usage >&2; exit 2 ;;
esac
