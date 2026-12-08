#!/usr/bin/env bash
# Usage: FIDGET_HARNESS=hermes scripts/probe-harness.sh; FIDGET_PROBE_MEMORY=0
# runs it with "Use harness memory" off. docs/harness.md#testing-connectivity
# lists the other variables and exit codes. The probe never prints a credential.

set -uo pipefail
cd "$(dirname "$0")/.." || exit 1

exec cargo run -q -p fidget -- --probe-harness
