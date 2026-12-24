#!/usr/bin/env bash
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd) old=${1:?} old_sum=${2:?} new=${3:?} new_sum=${4:?} out=${5:-target/used-profile}
mkdir -p "$out"; out=$(cd "$out" && pwd); work=$(mktemp -d "$HOME/files.XXXXXX"); chmod 755 "$work"
case $(uname -m) in x86_64) cpu=x64 ;; aarch64) cpu=arm64 ;; *) echo "NOT RUN | unknown machine"; exit 1 ;; esac
take() { case $1 in https://*) curl -fsSL --retry 3 --connect-timeout 10 --max-time 400 -o "$2" "$1" ;; *) cp "$1" "$2" ;; esac; }
take "$old" "$work/old.deb" & a=$!; take "$new" "$work/new.deb" & b=$!
if ! command -v Xvfb >/dev/null || ! command -v xfwm4 >/dev/null; then sudo apt-get update -qq; sudo DEBIAN_FRONTEND=noninteractive apt-get install -y -qq --no-install-recommends xvfb xfwm4 dbus-x11 >/dev/null 2>"$out/packages.log" || { echo "NOT RUN | packages"; exit 1; }; fi
wait $a || { echo "NOT RUN | the old file"; exit 1; }; wait $b || { echo "NOT RUN | the new file"; exit 1; }
node -e 'process.exit(typeof WebSocket === "function" ? 0 : 1)' || { echo "NOT RUN | needs Node 22 or newer"; exit 1; }
unset ARDIA_DATA_DIR WAYLAND_DISPLAY XDG_CONFIG_HOME XDG_DATA_HOME XDG_STATE_HOME XDG_CACHE_HOME
export DISPLAY=:114 XDG_SESSION_TYPE=x11 LANG=C.UTF-8 ARDIA_TELEMETRY=0
setsid Xvfb :114 -screen 0 1400x900x24 -nolisten tcp >/dev/null 2>&1 </dev/null & x=$!; sleep 2
setsid dbus-run-session -- xfwm4 --compositor=off >/dev/null 2>&1 </dev/null & sleep 3
timeout 1200 node "$here/run.mjs" "$work/old.deb" "$old_sum" "$work/new.deb" "$new_sum" "$out" 2>&1 | tee "$out/results.txt"; rc=${PIPESTATUS[0]}
echo "machine: $(. /etc/os-release; echo "$PRETTY_NAME"), $cpu, $(date -u +%FT%TZ)" | tee -a "$out/results.txt"
for file in manifest.json js/static-net-filtering.js; do echo "installed: $(sha256sum <"/usr/lib/ardia/Resources/Extensions/ublock/$file" | cut -c1-64)"; done | tee -a "$out/results.txt"
kill "$x"; exit "$rc"
