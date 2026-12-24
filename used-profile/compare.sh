#!/usr/bin/env bash
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd) out=target/used-profile-compare
if [ $# = 0 ] && [ -f "$here/files.txt" ]; then mapfile -t given <"$here/files.txt"; set -- "${given[@]}"; fi
[ $# = 8 ] || { echo "usage: compare.sh X64_DEB SHA X64_TAR SHA ARM64_DEB SHA ARM64_TAR SHA (addresses or files)"; exit 64; }
mkdir -p "$out"; work=$(mktemp -d "$HOME/files.XXXXXX")
take() { local to; to="$work/$(basename "$1")"; case $1 in https://*) curl -fsSL --retry 3 --connect-timeout 10 --max-time 400 -o "$to" "$1" ;; *) cp "$1" "$to" ;; esac; }
jobs=(); for i in 1 3 5 7; do take "${!i}" & jobs+=($!); done
for job in "${jobs[@]}"; do wait "$job" || { echo "NOT RUN | a file could not be fetched"; exit 1; }; done
python3 -I "$here/compare.py" x64 "$work/$(basename "$1")" "$2" "$work/$(basename "$3")" "$4" >"$out/x64.txt" 2>&1 & x=$!
python3 -I "$here/compare.py" arm64 "$work/$(basename "$5")" "$6" "$work/$(basename "$7")" "$8" >"$out/arm64.txt" 2>&1 & a=$!
wait $x; xc=$?; wait $a; ac=$?
cat "$out/x64.txt" "$out/arm64.txt"; echo "RESULT | x64 $xc, arm64 $ac | $(date -u +%FT%TZ) | $SECONDS s"
exit $((xc | ac))
