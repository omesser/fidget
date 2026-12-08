#!/usr/bin/env bash
# Usage: FIDGET_HARNESS=hermes scripts/probe-harness.sh, with FIDGET_MCP_BIN and
# FIDGET_HARNESS_CWD. FIDGET_PROBE_MEMORY=0 turns harness memory off. Bad values
# warn. Prints no credential. Exit 2 nothing asked, 1 no answer, 0 end_turn.

set -uo pipefail
cd "$(dirname "$0")/.." || exit 1

exec cargo run -q -p fidget -- --probe-harness
