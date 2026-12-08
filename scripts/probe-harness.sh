#!/usr/bin/env bash
# Usage: FIDGET_HARNESS=hermes scripts/probe-harness.sh, plus FIDGET_MCP_BIN and
# FIDGET_HARNESS_CWD. FIDGET_PROBE_MEMORY=0 runs with "Use harness memory" off.
# No credential. Exit 2 nothing asked or bad variable, 1 no answer, 0 end_turn.

set -uo pipefail
cd "$(dirname "$0")/.." || exit 1

exec cargo run -q -p fidget -- --probe-harness
