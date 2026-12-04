#!/usr/bin/env bash
# Model QA: Claude Code with Haiku 5.5 drives one browser tool over MCP in a fresh container.
#
#   qa/run.sh list                         the tasks
#   qa/run.sh run --tool T [--task ID ...|--set kr|global|fixture|all] [-n N]
#   qa/run.sh summary [--date YYYY-MM-DD]
#   qa/run.sh --help                       every command and flag
#
# T is nodeul-browser or agent-browser. Records go to qa/results/<date>/runs.jsonl, the stream
# transcripts next to them. See qa/README.md.
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
exec python3 -I "$here/lib/qa.py" "$@"
