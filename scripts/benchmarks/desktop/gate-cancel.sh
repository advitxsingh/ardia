#!/usr/bin/env bash
# shellcheck disable=SC2034,SC2154
gate_signal_defaults=(python3 -I -c 'import os, signal, sys; signal.signal(signal.SIGINT, signal.SIG_DFL); signal.signal(signal.SIGPIPE, signal.SIG_DFL); os.execvp(sys.argv[1], sys.argv[1:])')
child="" launching="" pending_signal="" pending_code=""
# shellcheck disable=SC2329
require_sweepable_out() {
  local refusal
  refusal="$(node --input-type=module -e 'const { pathToFileURL } = await import("node:url"); const { markerProblem } = await import(pathToFileURL(process.argv[2])); process.stdout.write(markerProblem(process.argv[1]) ?? "")' "$out" "$here/bench-sweep.mjs")" ||
    code=64 die "couldn't check --out $out against bench-sweep.mjs"
  [ -z "$refusal" ] ||
    code=64 die "--out: $refusal, so bench-sweep.mjs would refuse to stop a cancelled gate's app instances there; pass a folder of the gate's own"
}
# shellcheck disable=SC2329
stop_on() {
  local gate_name="${0##*/}"
  local signal="$1" exit_code="$2" forward="$1"
  [ "$signal" != HUP ] || forward=TERM
  trap '' INT TERM HUP
  if [ -n "$child" ]; then
    for _ in $(seq 1 50); do
      [ "$(ps -o pgid= -p "$child" 2>/dev/null | tr -d ' ')" = "$child" ] && break
      kill -0 "$child" 2>/dev/null || break
      sleep 0.1
    done
    kill -"$forward" -- -"$child" 2>/dev/null || kill -"$forward" "$child" 2>/dev/null || true
    for _ in $(seq 1 150); do
      kill -0 -- -"$child" 2>/dev/null || kill -0 "$child" 2>/dev/null || break
      sleep 0.2
    done
    kill -KILL -- -"$child" 2>/dev/null || kill -KILL "$child" 2>/dev/null || true
    wait "$child" 2>/dev/null || true
  fi
  if node "$here/bench-sweep.mjs" stop --under "$out" >&2; then
    echo "${gate_name%.sh}: stopped by SIG$signal; the bench and its app instances are gone" >&2
  else
    echo "${gate_name%.sh}: stopped by SIG$signal; couldn't confirm all app instances under $out exited" >&2
  fi
  exit "$exit_code"
}
# shellcheck disable=SC2329
on_signal() {
  if [ -n "$launching" ]; then
    pending_signal="$1" pending_code="$2"
    return
  fi
  stop_on "$1" "$2"
}
install_gate_traps() {
  trap 'on_signal INT 130' INT
  trap 'on_signal TERM 143' TERM
  trap 'on_signal HUP 129' HUP
}
in_own_group() {
  local log="$1" rc=0
  shift
  launching=1
  python3 -I -c 'import os, signal, sys; signal.signal(signal.SIGPIPE, signal.SIG_DFL); os.setsid(); os.execvp(sys.argv[1], sys.argv[1:])' "$@" > "$log" 2>&1 &
  child=$!
  launching=""
  [ -z "$pending_signal" ] || stop_on "$pending_signal" "$pending_code"
  wait "$child" || rc=$?
  child=""
  return "$rc"
}
