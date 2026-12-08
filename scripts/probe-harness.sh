#!/usr/bin/env bash
# Usage: FIDGET_HARNESS=hermes scripts/probe-harness.sh. FIDGET_PROBE_MEMORY=0
# runs with the "Use harness memory" setting off. Bad values warn. Never prints
# a credential. Exit 2 nothing asked, 1 no answer, 0 end_turn.

set -uo pipefail
cd "$(dirname "$0")/.." || exit 1

exec cargo run -q -p fidget -- --probe-harness
