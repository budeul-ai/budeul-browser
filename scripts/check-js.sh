#!/usr/bin/env bash
# Browser scripts and the offline viewer and desktop tests.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
for script in packaging/desktop/app/*.js qa/desktop/*.js crates/nb-input/page/*.js \
  crates/nb-driver/src/diagnostics/*.js qa/fixtures/site/nav/render-work.js \
  crates/nb-input/vendor/*.js qa/secure-input/*.mjs; do
  node --check "$script"
done
node --check qa/benchmarks/fx-widget/fx_widget_observer.js
node --test crates/nb-live/tests/viewer/*.test.mjs crates/nb-input/tests/page/*.test.mjs \
  crates/nb-driver/tests/diagnostics/*.test.mjs \
  qa/desktop/*.test.cjs
