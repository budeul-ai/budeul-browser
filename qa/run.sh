#!/usr/bin/env bash
# Entry point for model evaluations, installed-app checks, container E2E and benchmarks.
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo="$(dirname "$here")"

usage() {
  cat <<'HELP'
qa/run.sh eval [options]                            Run model tasks (local by default)
qa/run.sh list                                      List registered tasks and variants
qa/run.sh e2e [--no-build] [NAME ...]               Run the Chromium container tests
qa/run.sh desktop --bin-dir DIR [--native-input]    Test the installed app (OS input on X11 only)
qa/run.sh desktop --macos-archive ZIP [options]     Test the macOS package and remove its isolated copy
qa/run.sh desktop --macos-archive ZIP --model-pairs Compare local model tasks on a Mac with per-script review
qa/run.sh desktop --macos-archive ZIP --bench       Measure actions in the isolated macOS package
qa/run.sh desktop --macos-archive ZIP --site-plugins  Test public site tools on local fixtures
qa/run.sh desktop --macos-archive ZIP --external-plugins  Test a private ERP Git package and workspace grants
qa/run.sh desktop --macos-archive ZIP --stonetread DIR  Test the same package with a StoneTread checkout
qa/run.sh bench workspace --bin-dir DIR [options]   Measure desktop actions and rendering
qa/run.sh bench default-wait [options]              Measure default action readiness on local pages
qa/run.sh bench fx-widget [options]                 Measure visible FX widget to first response
qa/run.sh build                                     Build the CLI and offline fixture server for QA
qa/run.sh selftest                                  Run the offline harness and grading unit tests
HELP
}

command="${1:-help}"
if [ "$#" -gt 0 ]; then shift; fi
case "$command" in
  help|-h|--help) usage ;;
  eval) exec python3 -I -B "$here/evals/run.py" "$@" ;;
  list) exec python3 -I -B "$here/evals/run.py" --list "$@" ;;
  e2e) exec "$repo/scripts/e2e.sh" "$@" ;;
  desktop)
    # Fail clearly instead of silently skipping OS input on an unsupported desktop.
    for arg in "$@"; do
      if [[ $arg == --native-input &&
            ($OSTYPE != linux* || -z ${DISPLAY:-} || ${XDG_SESSION_TYPE:-} == wayland) ]]; then
        echo 'desktop: --native-input needs Linux with an X11 display' >&2
        exit 2
      fi
    done
    # Keep sibling imports and assertions enabled, including after the private D-Bus relaunch.
    unset PYTHONPATH PYTHONOPTIMIZE
    export PYTHONNOUSERSITE=1 PYTHONDONTWRITEBYTECODE=1
    if [[ ${1:-} == --macos-archive ]]; then
      if [[ $OSTYPE != darwin* || ! -f ${2:-} ]]; then
        echo 'desktop: --macos-archive needs a local desktop ZIP on macOS' >&2
        exit 2
      fi
      archive=$2
      shift 2
      for arg in "$@"; do
        case "$arg" in
          --bin-dir|--bin-dir=*) echo 'desktop: choose either an archive or an installation' >&2; exit 2 ;;
        esac
      done
      # Spotlight and Launch Services can otherwise retain every tested
      # bundle as a separate app. Only unregister the copy in our own tmpdir.
      scratch=$(mktemp -d "${TMPDIR:-/tmp}/budeul-desktop.XXXXXXXX")
      bundle="$scratch/qa.noindex/Budeul Browser.app"
      cleanup_qa_bundle() {
        if [[ -d $bundle && ! -L $bundle ]]; then
          /System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister -u "$bundle" >/dev/null 2>&1 || true
        fi
        rm -rf -- "$scratch"
      }
      trap 'cleanup_qa_bundle' EXIT
      ditto -x -k "$archive" "$scratch/qa.noindex"
      codesign --verify --deep --strict "$bundle"
      test -x "$bundle/Contents/MacOS/BudeulBrowser"
      test -s "$bundle/Contents/Resources/app/main.js"
      test ! -e "$bundle/Contents/Resources/default_app.asar"
      if [[ ${1:-} == --model-pairs ]]; then
        shift
        python3 -I -B "$here/evals/mac_pairs.py" --bin-dir "$bundle/Contents/MacOS" --archive "$archive" "$@"
      elif [[ ${1:-} == --bench ]]; then
        shift
        python3 -I -B "$here/benchmarks/workspace.py" --bin-dir "$bundle/Contents/MacOS" "$@"
      elif [[ ${1:-} == --site-plugins ]]; then
        shift
        python3 "$here/site-plugins/desktop.py" --bin-dir "$bundle/Contents/MacOS" "$@"
      elif [[ ${1:-} == --external-plugins ]]; then
        shift
        python3 -u "$here/site-plugins/external.py" --bin-dir "$bundle/Contents/MacOS" "$@"
      elif [[ ${1:-} == --stonetread ]]; then
        python3 "$here/stonetread/run.py" --bin-dir "$bundle/Contents/MacOS" "$@"
      else
        python3 "$here/desktop/smoke.py" --bin-dir "$bundle/Contents/MacOS" "$@"
      fi
      trap - EXIT
      cleanup_qa_bundle
      exit
    fi
    exec python3 "$here/desktop/smoke.py" "$@" ;;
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
    python3 -I -B -m unittest discover -s qa/site-plugins -p 'test_*.py' -v
    exec python3 -I -B -m unittest discover -s qa/evals/lib -p 'test_*.py' -v ;;
  *) usage >&2; exit 2 ;;
esac
