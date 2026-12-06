#!/usr/bin/env bash
# Runs the e2e leaves of one platform through fidget-verify, prints a verdict
# per leaf, and fails when any leaf did not pass.
# Usage: e2e-run-leaves.sh <leaf suffix>, with $SCENARIOS naming the leaves
# (empty runs every scripts/scenarios/ci/*<suffix>). Run from the repository
# root in a CI job ($RUNNER_TEMP, $GITHUB_STEP_SUMMARY), with the binaries built.
set -euo pipefail

suffix=${1:?usage: e2e-run-leaves.sh <leaf suffix>}
if [ -n "${SCENARIOS:-}" ]; then
  read -r -a names <<< "$SCENARIOS"
else
  shopt -s nullglob
  names=()
  for leaf in scripts/scenarios/ci/*"$suffix"; do
    names+=("$(basename "$leaf" "$suffix")")
  done
fi
[ "${#names[@]}" -gt 0 ] || {
  echo "::error::no leaf to run"
  exit 1
}

# A leaf that blocks would hold the job to its timeout; 3 min is well past the
# slowest leaf's own limit. Its own process group lets the cap stop Fidget and
# the helpers too; TERM first, so traps clean up.
bounded() {
  local leaf timer code
  rm -f "$RUNNER_TEMP/timed-out"
  set -m
  "$@" &
  leaf=$!
  set +m
  {
    sleep 180 && touch "$RUNNER_TEMP/timed-out" && echo "timed out after 3 min" &&
      kill -TERM -"$leaf" && sleep 3 && kill -KILL -"$leaf"
  } 2> /dev/null &
  timer=$!
  wait "$leaf" && code=0 || code=$?
  pkill -P "$timer" 2> /dev/null || true
  kill "$timer" 2> /dev/null || true
  wait "$timer" 2> /dev/null || true
  if [ -e "$RUNNER_TEMP/timed-out" ]; then
    # The Harness runs in a process group of its own, which the cap misses.
    pkill -KILL -f "$PWD/target/debug/" || true
    code=124
  fi
  return "$code"
}

summary="" failed=0
for name in "${names[@]}"; do
  echo "::group::scenario $name"
  bounded cargo run -q -p fidget-verify -- scenario "$name" --go && code=0 || code=$?
  echo "::endgroup::"
  # A SKIP fails the job: the runner could not prove the leaf.
  case $code in
    0) verdict=PASS ;;
    2) verdict=SKIP ;;
    *) verdict="FAIL ($code)" ;;
  esac
  [ "$code" -eq 0 ] || failed=1
  summary+=$(printf '%-28s %s' "$name" "$verdict")$'\n'
done
printf '%s' "$summary"
# shellcheck disable=SC2016 # a Markdown fence, not a command
printf '```\n%s```\n' "$summary" >> "$GITHUB_STEP_SUMMARY"
exit "$failed"
