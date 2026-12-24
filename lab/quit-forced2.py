import json, os, pathlib, signal, subprocess, sys, time
source = pathlib.Path(__file__).with_name("saves.py").read_text().split("\nfor turn in range(1, TRIES + 1):")[0]
app, side, out, tries = sys.argv[1], sys.argv[2], pathlib.Path(sys.argv[3]), int(sys.argv[4])
sys.argv = ["saves.py", app, "main", str(out), "1"]
exec(compile(source, "saves.py", "exec"))


def family(pid):
    rows = [line.split(None, 2) for line in subprocess.run(["ps", "-eo", "pid=,ppid=,args="], capture_output=True, text=True).stdout.splitlines()]
    found, at = [pid], 0
    while at < len(found):
        found += [int(r[0]) for r in rows if int(r[1]) == found[at]]
        at += 1
    kind = {int(r[0]): (re.findall(r"--type=(\S+)", r[2] if len(r) > 2 else "") or [""])[0] for r in rows}
    return [p for p in found if kind.get(p) == "gpu-process"], [p for p in found if kind.get(p) == "zygote"]


def hit(pids, how):
    for p in pids:
        try:
            os.kill(p, how)
        except ProcessLookupError:
            pass


def one(name, order, turn):
    screen = None
    if any(who == "display" for _, who, _ in order):
        screen = subprocess.Popen(["Xvfb", ":78", "-screen", "0", "1280x900x24"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        time.sleep(2)
    data = HOME / f"q-{side}-{name}-{turn}"
    data.mkdir(mode=0o700)
    (data / "session.json").write_text(json.dumps(session()))
    (data / "telemetry.json").write_text(json.dumps({"version": 2, "sharing": False, "installId": "99999999-2222-4333-8444-555555555555", "decidedAt": 1, "askDoneAt": 1, "epoch": "q", "crashCursor": 1}))
    log = HOME / f"{data.name}.log"
    env = dict(os.environ, ARDIA_DATA_DIR=str(data), ARDIA_TEST_TELEMETRY_ENDPOINT="http://127.0.0.1:9/x", DISPLAY=":78" if screen else ":77", HOME=str(HOME))
    child = subprocess.Popen([APP, "--no-onboarding", "--password-store=basic"], env=env, stdout=open(log, "ab"), stderr=subprocess.STDOUT, start_new_session=True)
    control, until = None, time.monotonic() + 45
    while control is None and time.monotonic() < until:
        try:
            control = Control(data / "ArdiaControl.sock")
        except (OSError, RuntimeError, ValueError):
            time.sleep(0.25)
    for page in "abc":
        control("new_tab", url=f"{SITE}{page}.html")
        time.sleep(0.5)
    time.sleep(5)
    pid = control.pid
    gpu, zygotes = family(pid)
    start_at = time.monotonic()
    for wait_s, who, how in order:
        time.sleep(wait_s)
        if who == "display":
            screen.send_signal(how)
        elif who == "tab":
            control("new_tab", url=f"{SITE}d.html")
        else:
            hit({"main": [pid], "gpu": gpu, "zygote": zygotes, "both": zygotes + gpu}[who], how)
    while alive(pid) and time.monotonic() - start_at < 14:
        time.sleep(0.02)
    took = round(time.monotonic() - start_at, 2) if not alive(pid) else None
    now = family(pid) if took is None else ([], [])
    if took is None:
        os.kill(pid, signal.SIGKILL)
    time.sleep(1.5)
    code = child.poll() if child.pid == pid else f"launcher {child.poll()}"
    text = log.read_text(errors="replace")
    dumps = [p for p in data.rglob("*.dmp")]
    for n, dump in enumerate(dumps):
        shutil.copy(dump, out / f"{side}-{name}-{turn}-{n}.dmp")
    shutil.copy(log, out / f"{side}-{name}-{turn}.log")
    print("RESULT", json.dumps({"kind": "forced", "side": side, "case": name, "try": turn, "gpu": len(gpu), "zygotes": len(zygotes), "ended_s": took, "exit": code, "new_gpu": len(now[0]), "dumps": len(dumps), "goodbye": "Goodbye" in text, "said": [l[-200:] for l in text.splitlines() if "FATAL" in l or "GPU process" in l or "gpu_process_host" in l][:5]}), flush=True)
    try:
        os.killpg(os.getpgid(child.pid), signal.SIGKILL)
    except ProcessLookupError:
        pass
    time.sleep(0.5)
    shutil.rmtree(data, ignore_errors=True)


K, T = signal.SIGKILL, signal.SIGTERM
CASES = {
    "gpu-no-term": [(0, "gpu", K)],
    "zygote-no-term": [(0, "zygote", K)],
    "display-ends": [(0, "display", T)],
    "display-ends-then-term": [(0, "display", T), (0.05, "main", T)],
    "both-softly-0.02-term": [(0, "both", T), (0.02, "main", T)],
    "both-softly-1-term": [(0, "both", T), (1.0, "main", T)],
}
for turn in range(1, tries + 1):
    for name, order in CASES.items():
        try:
            one(name, order, turn)
        except Exception as problem:
            print("RESULT", json.dumps({"kind": "forced", "side": side, "case": name, "try": turn, "problem": repr(problem)[:400]}), flush=True)
            subprocess.run(["pkill", "-9", "-x", "ardia"])
