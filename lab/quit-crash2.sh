set -uo pipefail
mkdir -p target/quit2; out=$PWD/target/quit2
get() { n=Ardia-$1-linux-x64.tar.xz; u=https://github.com/ardia-browser/ardia/releases/download/v$1; (cd "$RUNNER_TEMP" && curl -fsSL --retry 3 -O "$u/$n" && curl -fsSL --retry 3 -O "$u/$n.sha256" && sha256sum -c "$n.sha256"); }
get 0.2.53 & a=$!; get 0.2.53-nightly.7 & b=$!
bash scripts/linux/apt-install.sh gnome-shell gnome-session dbus-user-session python3-gi xdg-desktop-portal-gnome libgtk-3-0t64 libnss3 libxss1 libasound2t64 libgbm1 xz-utils xvfb openbox xdotool > "$out/apt.log" 2>&1; echo "STEP tools $?"
wait $a || exit 1; wait $b || exit 1
sudo sed -i '/^XDG_/d' /etc/environment; sudo useradd -m -s /bin/bash lab 2>/dev/null; sudo loginctl disable-linger lab 2>/dev/null
for pair in stable:0.2.53 n7:0.2.53-nightly.7; do side=${pair%%:*}; t="$RUNNER_TEMP/Ardia-${pair#*:}-linux-x64.tar.xz"
  sudo -u lab mkdir -p /home/lab/$side; sudo -u lab tar -xJf - -C /home/lab/$side < "$t"; mkdir -p "$HOME/$side"; tar -xJf "$t" -C "$HOME/$side"; done
sudo sysctl -qw kernel.apparmor_restrict_unprivileged_userns=0 || true
d=/home/lab/.config/systemd/user/org.gnome.Shell@wayland.service.d; sudo -u lab mkdir -p $d
printf '[Service]\nExecStart=\nExecStart=/usr/bin/gnome-shell --headless --virtual-monitor 1280x900\n' | sudo -u lab tee $d/headless.conf > /dev/null
mkdir -p "$RUNNER_TEMP/page"; for p in a b c d e; do echo "<title>page $p</title>" > "$RUNNER_TEMP/page/$p.html"; done
python3 -I -m http.server 8791 --bind 127.0.0.1 --directory "$RUNNER_TEMP/page" >/dev/null 2>&1 &
Xvfb :77 -screen 0 1280x900x24 >/dev/null 2>&1 & sleep 2; DISPLAY=:77 openbox >/dev/null 2>&1 & sleep 1
sudo cp lab/quit-gnome.py /home/lab/; sudo chmod 755 /home/lab/quit-gnome.py
went=0
for turn in 1 2 3 4; do for side in stable n7; do for how in gnome session; do
  sudo timeout 150 python3 -I /home/lab/quit-gnome.py "$side" "$how$turn" "$how" < /dev/null 2>&1 | tee -a "$out/logout.log"; sudo loginctl terminate-user lab 2>/dev/null; sleep 4
  if [ $went = 0 ] && ! grep -q RESULT "$out/logout.log"; then echo "STEP first logout failed"; sudo journalctl --since "-3min" --no-pager > "$out/journal.log" 2>&1; sudo journalctl --since "-3min" --no-pager _UID="$(id -u lab)" | grep -vE "dbus-daemon|systemd\[" | cut -c1-220 | tail -45; sudo journalctl --since "-3min" --no-pager -u "lab-login*" | cut -c1-220 | tail -15; break 3; fi; went=1
done; done; done
for side in stable n7; do DISPLAY=:77 timeout 700 python3 -I lab/quit-forced2.py "$(find "$HOME/$side" -maxdepth 3 -path '*bin/ardia' | head -1)" $side "$out" 2 2>&1 | tee -a "$out/forced.log"; done
sudo sh -c 'cat /home/lab/*.log' | grep -E "FATAL|GPU process|gpu_process_host" | cut -c1-240 | sort | uniq -c | head -30
sudo find /home/lab -name '*.dmp' -exec cp {} "$out/" \;; sudo chown -R "$(id -u)" "$out"; ls "$out" | grep -c dmp
exit 0
