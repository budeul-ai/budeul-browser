#!/usr/bin/env bash
# The static checks, before any change is finished: formatting, lint, unit tests, dependency
# policy, the scripts, the Kubernetes example and the live view's viewer. Needs no container.
#
#   scripts/check.sh
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
set -x
cargo fmt --all --check
taplo fmt --check
cargo lint
cargo test --workspace
cargo deny check
shellcheck -x scripts/*.sh qa/run.sh qa/server-workspaces/run.sh qa/secure-input/*.sh qa/site-plugins/intranet/*.sh
qa/run.sh selftest
for script in packaging/desktop/app/*.js qa/desktop/*.js crates/nb-input/page/*.js \
  crates/nb-driver/src/diagnostics/*.js qa/fixtures/site/nav/render-work.js \
  crates/nb-input/vendor/*.js qa/secure-input/*.mjs; do
  node --check "$script"
done
node --check qa/benchmarks/fx-widget/fx_widget_observer.js
scripts/k8s-check.sh | grep -v '^ok '
node --test crates/nb-live/tests/viewer/*.test.mjs crates/nb-input/tests/page/*.test.mjs \
  crates/nb-driver/tests/diagnostics/*.test.mjs \
  qa/desktop/*.test.cjs
