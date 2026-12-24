#!/usr/bin/env bash
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd) work=$(mktemp -d "$HOME/given.XXXXXX")
mapfile -t given <"$here/files.txt"
[ ${#given[@]} = 6 ] || { echo "NOT RUN | files.txt needs: old .deb address, its SHA, then the SHA of the new x64 .deb, x64 .tar.xz, arm64 .deb, arm64 .tar.xz"; exit 64; }
declare -A at
while read -r sum file; do at[$sum]=$file; done < <(find "${AGENT_DOWNLOADS:?}" -type f \( -name '*.deb' -o -name '*.tar.xz' \) -exec sha256sum {} +)
names=(x64.deb x64.tar.xz arm64.deb arm64.tar.xz)
for i in 0 1 2 3; do
  sum=${given[i + 2]}
  [ -n "${at[$sum]:-}" ] || { echo "NOT RUN | no file with SHA-256 $sum (${names[i]}) in the downloads:"; for one in "${!at[@]}"; do echo "$one ${at[$one]##*/}"; done; exit 1; }
  echo "${names[i]} is ${at[$sum]##*/}"; ln "${at[$sum]}" "$work/${names[i]}" 2>/dev/null || cp "${at[$sum]}" "$work/${names[i]}"
done
bash "$here/compare.sh" "$work/x64.deb" "${given[2]}" "$work/x64.tar.xz" "${given[3]}" "$work/arm64.deb" "${given[4]}" "$work/arm64.tar.xz" "${given[5]}"; one=$?
bash "$here/job.sh" "${given[0]}" "${given[1]}" "$work/x64.deb" "${given[2]}" target/used-profile; two=$?
mkdir -p target/used-profile && cp -r target/used-profile-compare/. target/used-profile/
echo "BOTH | comparison $one, update $two | $SECONDS s"; exit $((one | two))
