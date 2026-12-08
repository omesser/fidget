#!/usr/bin/env bash
# Usage: FIDGET_HARNESS=hermes scripts/probe-harness.sh, plus FIDGET_MCP_BIN,
# FIDGET_HARNESS_CWD and FIDGET_PROBE_MEMORY=0 (memory off). One ACP turn, no
# sprite, no credential printed. Exit 2 bad variable, 1 no answer, 0 end_turn.

set -uo pipefail
cd "$(dirname "$0")/.." || exit 1

exec cargo run -q -p fidget -- --probe-harness
