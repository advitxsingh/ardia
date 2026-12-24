#!/bin/bash
set -uo pipefail
out="$PWD/early-stop-out"; mkdir -p "$out"; bad=0
note() { echo "RESULT $(TZ=Asia/Kolkata date +%H:%M:%S) $*" | tee -a "$out/results.txt"; }
main=$$
( sleep 2700; pkill -TERM -P "$main"; kill -TERM "$main" ) &
watchdog=$!
spots=()
tidy() { kill "$watchdog" 2>/dev/null; for spot in "${spots[@]:-}"; do [ -z "$spot" ] || hdiutil detach "$spot" -force > /dev/null 2>&1; done; }
trap 'note "TIME IS UP"; tidy; exit 75' TERM
trap tidy EXIT
dest=crates/ardia-webkit/src/downloads/macos/destination.rs
harness=crates/ardia-app/tests/macos_harnesses/webkit_native.rs
native() { cargo test --locked -p ardia-app --test macos_harnesses -- webkit_native > "$1" 2>&1; }
units() { cargo test --locked -p ardia-webkit --lib downloads > "$1" 2>&1; }
build() { cargo test --locked -p ardia-app --test macos_harnesses --no-run > "$out/build.log" 2>&1; }
swap() {
  FROM=$2 TO=$3 python3 -I - "$1" <<'PY'
import os, sys
path = sys.argv[1]
text = open(path).read()
assert text.count(os.environ["FROM"]) == 1, text.count(os.environ["FROM"])
open(path, "w").write(text.replace(os.environ["FROM"], os.environ["TO"]))
PY
}
note "macOS $(sw_vers -productVersion) $(sw_vers -buildVersion)"
for round in 1 2 3 4 5; do units "$out/units-$round.log"; code=$?; note "unit tests, round $round: exit $code, $(grep '^test result' "$out/units-$round.log")"; [ "$code" = 0 ] || { grep -E "FAILED|panicked|^error" -A6 "$out/units-$round.log" | head -50; bad=1; }; done
grep -E "exfat|claimed" "$out/units-1.log"
build || { note "BUILD failed"; tail -40 "$out/build.log"; exit 1; }
native "$out/whole.log"; code=$?; note "whole native test: exit $code, $(grep -E '^[0-9]+ passed' "$out/whole.log")"; [ "$code" = 0 ] || { grep "^FAIL" "$out/whole.log"; bad=1; }
disk() {
  local name=$1 kind=$2 spot="$RUNNER_TEMP/$1"; mkdir -p "$spot"
  hdiutil create -size 60m -fs "$kind" -volname STICK -ov "$RUNNER_TEMP/$name.dmg" > /dev/null 2>&1 && hdiutil attach "$RUNNER_TEMP/$name.dmg" -nobrowse -mountpoint "$spot" > /dev/null 2>&1 || { note "no $kind disk"; bad=1; return; }
  spots+=("$spot"); note "$name is $(mount | grep "$spot" | sed 's/.*(\([a-z]*\),.*/\1/')"
}
disk exfat ExFAT; disk fat32 "MS-DOS FAT32"
on_disks() {
  swap "$harness" 'let folder = scratch.join("Downloads");' 'let folder = PathBuf::from(std::env::var("STICK").expect("the stick"));' &&
  swap "$harness" '            "/download" => (' '            "/download-slow" => ("200 OK", "text/plain", "Content-Disposition: attachment; filename=\"slow.txt\"\r\n", vec![b'"'x'"'; 40_000_000]),
            "/download" => (' &&
  swap "$harness" '            "the download lands in the chosen folder",
            folder.join("native.txt").is_file(),
        );' '            "the download lands in the chosen folder",
            folder.join("native.txt").is_file(),
        );
        eprintln!("CONTENT {:?}", std::fs::read_to_string(folder.join("native.txt")));
        page::load(&tab, &format!("{base}/download"));
        let again = wait(15, || folder.join("native (1).txt").is_file());
        eprintln!("AGAIN lands beside it={again} {:?}, first one still {:?}", std::fs::read_to_string(folder.join("native (1).txt")), std::fs::read_to_string(folder.join("native.txt")));
        page::load(&tab, &format!("{base}/download-slow"));
        let staged = || std::fs::read_dir(&folder).is_ok_and(|mut all| all.any(|one| one.is_ok_and(|one| one.file_name().to_string_lossy().starts_with(".ardia-download-"))));
        let begun = wait(15, staged);
        let id = reported.lock().ok().and_then(|items| items.iter().rev().find(|item| item["url"].as_str().is_some_and(|url| url.ends_with("/download-slow"))).and_then(|item| item["id"].as_str().map(str::to_owned)));
        if let Some(id) = &id { downloads::command("cancel", id); }
        let gone = wait(15, || !staged());
        pump(Duration::from_millis(500));
        let state = reported.lock().ok().and_then(|items| items.iter().rev().find(|item| item["url"].as_str().is_some_and(|url| url.ends_with("/download-slow"))).map(|item| item["state"].to_string()));
        eprintln!("CANCEL begun={begun} state={state:?} hidden folder gone={gone}");' &&
  build || { note "$1: did not build"; tail -30 "$out/build.log"; bad=1; return; }
  for name in $2; do
    local spot="$RUNNER_TEMP/$name/$1" log="$out/$1-$name.log"; mkdir -p "$spot"
    STICK="$spot" native "$log"
    note "$1 on $name:"
    grep -E "^(ok  |FAIL) (an attachment becomes a finished download|the download lands in the chosen folder)|^CONTENT|^AGAIN|^CANCEL|panicked" "$log" | sed 's/^/   /'
    ( cd "$spot" && find . -mindepth 1 | sort | while read -r f; do echo "   on the disk: $f $(stat -f %z "$f") bytes, mark: $(case $(basename "$f") in ._*) echo "-" ;; *) xattr -p com.apple.quarantine "$f" 2>/dev/null || echo none ;; esac)"; done )
    if grep -qF "ok   the download lands in the chosen folder" "$log"; then lands=yes; else lands=no; fi
    [ "$lands" = "$3" ] || { note "$1 on $name: expected lands=$3"; bad=1; }
  done
}
on_disks fixed "exfat fat32" yes
for name in exfat fat32; do grep -q "^AGAIN lands beside it=true" "$out/fixed-$name.log" && grep -q '^CANCEL begun=true state=Some("\\"cancelled\\"") hidden folder gone=true' "$out/fixed-$name.log" || { note "fixed on $name: again or cancel is not as expected"; bad=1; }; done
git checkout -q -- crates
git apply -R scripts/agent/fix-16148.patch || { note "the fix does not come off"; bad=1; }
on_disks todays-main exfat no
git checkout -q -- crates
without() {
  local name=$1 want=$2 from=$3 to=$4 failed
  swap "$dest" "$from" "$to" || { note "without $name: did not apply"; bad=1; return; }
  units "$out/without.log"; failed=$(grep -E "^test .* FAILED" "$out/without.log" | sed -E 's/.*tests::([a-z_]+) \.\.\. FAILED/\1/' | grep -v "^test" | tr '\n' ' ')
  case " $failed" in *" $want "*) note "without $name: caught by $failed" ;; *) note "without $name: NOT CAUGHT by $want, failed: ${failed:-none}"; grep -E "^error" -A6 "$out/without.log" | head; bad=1 ;; esac
  git checkout -q -- crates
}
both=a_name_claimed_for_a_download_never_costs_another_file; stick=a_download_to_an_exfat_disk_lands_and_never_costs_another_file
without claiming-on-such-a-disk $stick "    if error.raw_os_error() == Some(libc::ENOTSUP) {" "    if false {"
without refusing-a-taken-name $both "std::fs::File::create_new(target)?;" "std::fs::File::create(target)?;"
without checking-before-the-move $both "    if !still_claimed(&claimed, target) {
        return" "    if false {
        return"
without looking-at-the-size $both "there.is_file() && there.len() == 0 && " "there.is_file() && "
without comparing-the-file $both "(ours.dev(), ours.ino()) == (there.dev(), there.ino())" "(ours.dev(), ours.ino()) != (0, 0)"
without cleaning-up $both "            let _ = std::fs::remove_file(target);" "            let _ = target;"
note "done, bad=$bad"
exit "$bad"
