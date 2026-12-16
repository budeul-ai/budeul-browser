#!/usr/bin/env bash
# Runs the sign-in tests of nb-driver against a real browser on this machine and the fixture
# site. Uses temporary profiles and loopback only; no account and no network.
#
#   BUDEUL_BROWSER_TEST_CHROME=/path/to/chrome qa/secure-input/driver.sh [NAME…]
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../.."
if [ -z "${BUDEUL_BROWSER_TEST_CHROME:-}" ]; then
  for found in "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome" \
    /usr/bin/chromium /usr/bin/google-chrome; do
    [ -x "$found" ] && BUDEUL_BROWSER_TEST_CHROME="$found" && break
  done
fi
export BUDEUL_BROWSER_TEST_CHROME="${BUDEUL_BROWSER_TEST_CHROME:?set it to a Chromium or Chrome}"
cargo build -p nb-fixture
export BUDEUL_BROWSER_TEST_FIXTURE="${CARGO_TARGET_DIR:-$PWD/target}/debug/budeul-browser-fixture"
exec cargo test -p nb-driver --test signin -- --ignored --test-threads=3 "$@"
