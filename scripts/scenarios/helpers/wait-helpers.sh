# shellcheck shell=bash
# Shared wait core for the macOS and X11 scenario leaves. Each wait starts at
# its trigger, returns as soon as its event lands, and gives up after the
# seconds it is given. A dead Fidget ($pid) fails it.

# Milliseconds since the epoch. BSD date has no %N, so ask perl, which ships
# with macOS.
now_ms() {
  perl -MTime::HiRes=time -e 'printf "%d\n", time * 1000'
}

fidget_alive() {
  [ -z "${pid:-}" ] || kill -0 "$pid" 2> /dev/null
}

# tail -F follows a file through kqueue (BSD) or inotify (GNU). GNU tail
# treats some file systems as remote (overlayfs, NFS) and falls back to a
# poll every second, so ask it for 50 ms there; on macOS, caffeinate watches Fidget.
follow() { # <first line: +1 for the whole file, +N from line N, 0 for new lines> <file>
  if tail --version > /dev/null 2>&1; then
    tail -s 0.05 ${pid:+--pid="$pid"} -n "$1" -F "$2" 2> /dev/null
  elif [ -n "${pid:-}" ] && command -v caffeinate > /dev/null; then
    local tail_pid watcher_pid
    tail -n "$1" -F "$2" 2> /dev/null &
    tail_pid=$!
    caffeinate -w "$pid" 2> /dev/null &
    watcher_pid=$!
    wait "$watcher_pid" 2> /dev/null || true
    kill "$tail_pid" 2> /dev/null || true
    wait "$tail_pid" 2> /dev/null || true
  else
    tail -n "$1" -F "$2" 2> /dev/null
  fi
}

# Feed a file's lines to a reader until the reader exits or the seconds run
# out. A timer kills the reader, so nothing here re-reads or polls.
wait_on_lines() { # <seconds> <+1|+N|0, as follow takes> <file> <reader...>
  local seconds=$1
  follow_from=$2 follow_file=$3
  shift 3
  wait_on_source "$seconds" follow_wait_file "$@"
}
follow_wait_file() { follow "$follow_from" "$follow_file"; }

# Feed a source command's lines (a log tail or an OS event stream) to a
# reader until the reader exits or the seconds run out.
wait_on_source() { # <seconds> <source command> <reader...>
  local seconds=$1 source=$2 fifo source_pid reader_pid timer_pid result
  shift 2
  fidget_alive || return 1
  fifo=$(mktemp -u "${TMPDIR:-/tmp}/fidget-wait.XXXXXX")
  mkfifo "$fifo"
  # Its shell reports the tail this kills; that stop is expected.
  "$source" > "$fifo" 2> /dev/null &
  source_pid=$!
  "$@" < "$fifo" &
  reader_pid=$!
  { sleep "$seconds" && kill "$reader_pid"; } > /dev/null 2>&1 &
  timer_pid=$!
  wait "$reader_pid" 2> /dev/null && result=0 || result=$?
  pkill -P "$timer_pid" 2> /dev/null || true
  pkill -P "$source_pid" 2> /dev/null || true
  kill "$timer_pid" "$source_pid" 2> /dev/null || true
  wait "$timer_pid" "$source_pid" 2> /dev/null || true
  rm -f "$fifo"
  # 143: the timer's TERM ended the reader, so the seconds ran out.
  [ "$result" != 143 ] || dump_stacks
  [ "$result" = 0 ]
}

# A wait that ran out with Fidget still up saves every thread's stack in the
# evidence folder ($out): a stall that never reproduces leaves no other trace.
dump_stacks() {
  fidget_alive && [ -n "${pid:-}" ] && command -v eu-stack > /dev/null || return 0
  local file
  file="${out:-${TMPDIR:-/tmp}}/stacks-$(now_ms).txt"
  eu-stack -p "$pid" > "$file" 2>&1 || true
  echo "a wait ran out; Fidget's thread stacks are in $file" >&2
}

# Wait for a line matching an extended regex to land in a file.
wait_for_line() { # <seconds> <file> <pattern>
  wait_on_lines "$1" +1 "$2" grep -qEm1 "$3"
}

# Wait for a trace line in the app log or process.log.
wait_for_trace() { # <seconds> <log file> <pattern>
  wait_for_line "$@"
}

# Wait for a line in the fixture Harness marks file.
wait_for_marks() { # <seconds> <marks file> <pattern>
  wait_for_line "$@"
}

# A cold WebKit on a hosted runner can draw the overlay seconds late. The
# 3 s this used to get missed on slow e2e-macos runners (#1765), even after a
# warm-up launch, because every leaf starts in a private HOME with its own
# WebKit cache. 30 s matches the warm-up's budget; a leaf's 3 min cap still
# bounds a launch that never gets up.
FIDGET_STARTUP_WAIT_SECONDS=30

# Fidget is up once it writes its `overlay:` line, which lands before it
# attaches a Harness. A wait for a harness mark starts here, so the mark gets
# the whole budget instead of sharing it with the app's launch.
wait_for_up() { # <app log>
  wait_for_line "$FIDGET_STARTUP_WAIT_SECONDS" "$1" '^overlay:'
}

# Wait for the first mark of the first wake. The Director's clock starts at the
# overlay's first draw, seconds after the `overlay:` line on a cold WebKit, so
# that wake is part of the launch and gets the launch's budget.
wait_for_first_wake() { # <marks file> <pattern>
  wait_for_marks "$FIDGET_STARTUP_WAIT_SECONDS" "$@"
}

# Wait for a file to exist. tail -F cannot see an empty file appear, so this
# checks again on each new line of the app log ($log), Fidget's own clock.
wait_for_file() { # <seconds> <file path>
  wait_until "$1" test -f "$2"
}

# Check the last frame trace line for a state pattern.
in_state() { # <log> <state pattern>
  grep '^frame: ' "$1" 2> /dev/null | tail -1 | grep -qE " ($2) "
}

# Wait until a command succeeds, for window position or layer, which have no
# OS event. It runs now and on each new line of $log (or $wait_log).
# Accessibility waits use OS events instead: see wait_for_ax_dump.
wait_until() { # <seconds> <command...>
  local seconds=$1
  shift
  "$@" > /dev/null 2>&1 && return 0
  wait_on_lines "$seconds" 0 "${wait_log:-${log:?wait_until needs \$log}}" probe_each_line "$@" || "$@" > /dev/null 2>&1
}

# Read lines and run the command after each, until it succeeds.
probe_each_line() { # <command...>
  while read -r _; do
    "$@" > /dev/null 2>&1 && return 0
  done
  return 1
}

# Wait until a file holds more than <count> lines matching a pattern, for a
# line that repeats (a second minimize, a second Poke). Take the count before
# the trigger.
wait_for_count() { # <seconds> <file> <pattern> <count before the trigger>
  wait_on_lines "$1" +1 "$2" count_past "$3" "$4"
}

# Read lines until more than <count> match the pattern.
count_past() { # <pattern> <count>
  local line seen=0
  while IFS= read -r line; do
    if [[ $line =~ $1 ]]; then
      seen=$((seen + 1))
      [ "$seen" -gt "$2" ] && return 0
    fi
  done
  return 1
}

# Lines matching a pattern in a file so far, for wait_for_count.
line_count() { # <file> <pattern>
  grep -cE "$2" "$1" 2> /dev/null || true
}

# Wait for a process and its children to exit. With flock, wait on <lock>,
# which they hold through an inherited fd even after the pid is gone; without
# it (macOS), caffeinate -w watches the pid through kqueue. True once gone.
wait_for_exit() { # <seconds> <pid> <lock>
  if command -v flock > /dev/null && [ -e "${3:-}" ]; then
    flock -w "$1" "$3" true
    return
  fi
  kill -0 "$2" 2> /dev/null || return 0
  local pid=$2 # wait_on_source fails at once if this pid is already gone
  exit_watched=$2
  wait_on_source "$1" watch_exit read -r
}
# No caffeinate (Linux without the lock) prints nothing, so the wait fails.
watch_exit() {
  caffeinate -w "$exit_watched" 2> /dev/null && echo gone
}

# Fidget and every process under it, deepest first. The Harness runs in its
# own process group, so killing Fidget alone leaves it (and npx, codex-acp or
# the fixture) behind.
process_tree() { # <pid>
  local child
  for child in $(pgrep -P "$1" 2> /dev/null); do process_tree "$child"; done
  echo "$1"
}

# Cleanup for an EXIT/INT/TERM trap: stop Fidget's whole tree. TERM first; a
# process that ignores it is killed after 3 s, so the reap never hangs.
stop_fidget() {
  [ -n "${pid:-}" ] || return 0
  local tree timer
  tree=$(process_tree "$pid")
  # shellcheck disable=SC2086 # one word per pid
  kill $tree 2> /dev/null || true
  # shellcheck disable=SC2086
  { sleep 3 && kill -9 $tree; } > /dev/null 2>&1 &
  timer=$!
  wait "$pid" 2> /dev/null || true
  pkill -P "$timer" 2> /dev/null || true
  kill "$timer" 2> /dev/null || true
  wait "$timer" 2> /dev/null || true
}

# A fresh runner draws Fidget's first frame seconds late, past a leaf's 3 s
# launch wait. The e2e job launches it once to take that cold start, which can
# run past 3 s itself, so this one wait gets 30 s. Sets pid, as a leaf does.
warm_up() { # <home> <log file>
  local drew=0
  # shellcheck disable=SC2154 # the caller sets root
  HOME="$1" FIDGET_TRACE_FRAMES=1 "$root/target/debug/fidget" > "$2" 2>&1 &
  pid=$!
  wait_for_trace 30 "$2" '^frame: ' || drew=$?
  stop_fidget
  [ "$drew" = 0 ] && return 0
  cat "$2"
  echo "::error::the warm-up drew no frame in 30 s; see the log above"
  return 1
}

# True when the newest frame rests (Grounded or Perched, on an idle loop) and
# the loop then slept to its next change (`rest:`), or five frames in a row rest
# in one spot, for a sprite that keeps ticking. The frame index may change.
sprite_at_rest() { # <log>
  grep -E '^(frame|rest): ' "$1" 2> /dev/null | tail -10 | awk '
    /^rest: / { rested = ok; next }
    {
      ok = / (Grounded|Perched) / && / idle#[0-9]+($| )/; rested = 0
      match($0, /sprite\(-?[0-9]+,-?[0-9]+\)/); at = substr($0, RSTART, RLENGTH)
      run = (ok && at == last) ? run + 1 : ok; last = at
    }
    END { exit !(rested || run >= 5) }'
}

# A sprite can stand still for seconds without resting: a launch holds the spawn
# pose up to 3 s for its first draw, then falls, says its landing line and may
# sit for 4 s. 20 s is twice the slowest such launch e2e-macos has shown.
FIDGET_REST_WAIT_SECONDS=20

# Wait for the sprite to rest, checking again on each new line of its log.
wait_for_rest() { # <log>
  wait_log=$1 wait_until "$FIDGET_REST_WAIT_SECONDS" sprite_at_rest "$1" && return 0
  echo "sprite never came to rest within ${FIDGET_REST_WAIT_SECONDS}s" >&2
  return 1
}

login_shell_without_profile() { # <bin dir>; writes <bin dir>/login-shell
  # Fidget adopts the login shell's PATH, and macOS /etc/paths or Debian
  # /etc/profile can add /usr/local/bin with npx. This shell reads neither.
  # shellcheck disable=SC2016 # $4 is the stub's own argument.
  printf '#!/bin/sh\nexec /bin/sh -c "$4"\n' > "$1/login-shell"
  chmod +x "$1/login-shell"
}
