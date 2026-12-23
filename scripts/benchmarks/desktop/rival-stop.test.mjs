import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { once } from "node:events";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, realpathSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { setTimeout as delay } from "node:timers/promises";
import { fileURLToPath } from "node:url";
import { isAlive } from "../../lib/pid.mjs";
import { stopApps } from "./rival-stop.mjs";

const PID_MODULE = new URL("../../lib/pid.mjs", import.meta.url);
const STOP_MODULE = new URL("./rival-stop.mjs", import.meta.url);
const PROCESSES_MODULE = new URL("./processes.mjs", import.meta.url);

const browser = `
  const fs = require("node:fs");
  process.on("SIGTERM", () => {
    if (process.argv[1] === "slow") setTimeout(() => process.exit(), 1000);
  });
  fs.writeFileSync("ready", "");
  setInterval(() => {}, 1000);
`;

const fixture = `
  import { execFileSync } from "node:child_process";
  import { existsSync, readFileSync, writeFileSync } from "node:fs";
  import { setTimeout } from "node:timers/promises";
  import { isAlive } from "${new URL("../../lib/pid.mjs", import.meta.url)}";
  import { onCancel, stopApps } from "${new URL("./rival-stop.mjs", import.meta.url)}";

  const mode = process.argv[1];
  execFileSync("sh", ["-c", '"$@" & echo $! > pid', "sh", process.execPath, "-e", ${JSON.stringify(browser)}, mode], { stdio: "inherit" });
  const pid = Number(readFileSync("pid"));
  onCancel(() => {
    let reads = 0;
    const app = { pid: mode === "reparented" ? 0 : pid, ownPids: () => {
      if (mode === "flaky" && ++reads <= 2) throw new Error("ps was interrupted");
      if (mode === "reparented" && ++reads > 1) return [];
      return isAlive(pid) ? [{ pid }] : [];
    } };
    try {
      stopApps([app], { termMs: mode === "slow" ? 3000 : 100, killMs: 2000, pollMs: 20 });
    } finally {
      writeFileSync("released", String(isAlive(pid)));
    }
  });
  while (!existsSync("ready")) await setTimeout(10);
  console.log("ready");
  setInterval(() => {}, 1000);
`;

for (const [signal, code, mode] of [["SIGHUP", 129, "slow"], ["SIGTERM", 143, "stubborn"], ["SIGINT", 130, "flaky"], ["SIGTERM", 143, "reparented"]]) {
  test(`${signal} waits for a ${mode} browser before releasing the lock`, { timeout: 10_000 }, async (t) => {
    const cwd = mkdtempSync(join(tmpdir(), "rival-stop-"));
    const child = spawn(process.execPath, ["--input-type=module", "-e", fixture, mode], { cwd, stdio: ["ignore", "pipe", "inherit"] });
    const pidFile = join(cwd, "pid");
    const pid = () => Number(readFileSync(pidFile));
    try {
      const exited = once(child, "exit", { signal: t.signal });
      await Promise.race([once(child.stdout, "data", { signal: t.signal }), exited]);
      child.kill(signal);
      assert.equal((await exited)[0], code);
      assert.equal(readFileSync(join(cwd, "released"), "utf8"), "false");
      assert.equal(isAlive(pid()), false);
    } finally {
      child.kill("SIGKILL");
      if (existsSync(pidFile) && isAlive(pid())) process.kill(pid(), "SIGKILL");
      rmSync(cwd, { recursive: true, force: true });
    }
  });
}

const benches = new URL("../", import.meta.url);
const takers = readdirSync(benches, { recursive: true })
  .filter((file) => file.endsWith(".mjs") && !file.endsWith(".test.mjs"))
  .map((file) => [file, readFileSync(new URL(file, benches), "utf8")])
  .filter(([, source]) => /["'`]perflab["'`],\s*["'`]--take["'`]|perflab --take/.test(source));

test("every bench that takes perflab cancels through rival-stop", () => {
  for (const bench of ["desktop/energy.mjs", "desktop/xbench.mjs"]) assert.ok(takers.some(([file]) => file === bench), bench);
  for (const [, source] of takers) {
    assert.match(source, /^onCancel\(/m);
    assert.doesNotMatch(source, /process\.(?:on|once|addListener|prependListener|prependOnceListener)\(/);
    assert.match(source, /^onCancel\(\(\) => \{\n  try \{\n    stopApps\(live\);[\s\S]*?\} finally \{[^}]*releaseLock\(\);\n  \}\n\}\);/m);
  }
});

test("every bench that takes perflab owns a browser before opening it and never waits inside locked", () => {
  for (const [bench, source] of takers) {
    assert.doesNotMatch(source, /\b(?:exec|execFile|execSync|execFileSync|spawn|spawnSync)\(\s*["'`]open\b/,
      `${bench}: open a browser with await openApp(argv) from rival-stop.mjs, which a ^C doesn't cut off and which leaves the cancel able to run`);
    const opened = source.indexOf("await openApp(");
    if (opened !== -1) assert.ok(source.slice(0, opened).includes("live.add(this)"), `${bench}: call live.add(this) before await openApp(argv), or a cancel during the launch leaves the browser running`);
    assert.doesNotMatch(source, /["'`]--take["'`](?![^\]]*["'`]--wait["'`],\s*["'`]0["'`]\])|perflab --take(?![^\n]*--wait 0\b)/,
      `${bench}: take perflab with "--wait", "0" and sleep between tries. A take that waits inside locked holds the cancel, or outlives a killed bench`);
  }
});

const lateBrowser = `
  require("node:fs").writeFileSync("pid", String(process.pid));
  setTimeout(() => process.exit(), 15000);
`;

const launching = `
  import { spawn } from "node:child_process";
  import { existsSync, readFileSync, writeFileSync } from "node:fs";
  import { isAlive } from "${PID_MODULE}";
  import { onCancel, stopApps } from "${STOP_MODULE}";

  spawn("sh", ["-c", '(sleep 1; exec "$0" -e "$1") &', process.execPath, ${JSON.stringify(lateBrowser)}], { stdio: "ignore" });
  const app = { launching: true, ownPids: () => (existsSync("pid") ? [{ pid: Number(readFileSync("pid")) }] : []) };
  onCancel(() => {
    try {
      stopApps([app], { termMs: 2000, killMs: 1000, pollMs: 20 });
    } finally {
      writeFileSync("released", existsSync("pid") ? String(isAlive(Number(readFileSync("pid")))) : "never appeared");
    }
  });
  console.log("ready");
  setInterval(() => {}, 1000);
`;

const reapers = new Map();

function scratch(t, prefix) {
  const cwd = mkdtempSync(join(tmpdir(), prefix));
  t.after(() => {
    reapers.get(cwd)?.kill("SIGKILL");
    for (const file of ["pid", "grandchild", "starter", "browser", "helper", "open"]) {
      const path = join(cwd, file);
      if (existsSync(path) && isAlive(Number(readFileSync(path)))) process.kill(Number(readFileSync(path)), "SIGKILL");
    }
    reapers.delete(cwd);
    rmSync(cwd, { recursive: true, force: true });
  });
  return cwd;
}

function reap(cwd, child) {
  reapers.set(cwd, child);
}

test("a browser that is still launching when the cancel arrives is stopped once it shows up", { timeout: 15_000 }, async (t) => {
  const cwd = scratch(t, "rival-launching-");
  const child = spawn(process.execPath, ["--input-type=module", "-e", launching], { cwd, stdio: ["ignore", "pipe", "inherit"] });
  reap(cwd, child);
  const exited = once(child, "exit", { signal: t.signal });
  await Promise.race([once(child.stdout, "data", { signal: t.signal }), exited]);
  child.kill("SIGTERM");
  assert.equal((await exited)[0], 143);
  assert.equal(readFileSync(join(cwd, "released"), "utf8"), "false");
});

test("a browser that never shows up holds the cancel no longer than its SIGTERM window", () => {
  const started = performance.now();
  assert.deepEqual(stopApps([{ launching: true, ownPids: () => [] }], { termMs: 300, killMs: 300, pollMs: 20 }), []);
  assert.ok(performance.now() - started < 2000);
});

async function standIn(t, cwd) {
  const child = spawn(process.execPath, ["-e", `
    process.on("SIGTERM", () => require("node:fs").appendFileSync("signals", "TERM\\n"));
    console.log("ready");
    setInterval(() => {}, 1000);
  `], { cwd, stdio: ["ignore", "pipe", "inherit"] });
  t.after(() => child.kill("SIGKILL"));
  await once(child.stdout, "data", { signal: t.signal });
  return child;
}

const diedSoon = (child) => once(child, "exit", { signal: AbortSignal.timeout(500) }).then(() => true, () => false);

test("a recorded pid that another process holds by the cancel is not signalled", { timeout: 15_000 }, async (t) => {
  const cwd = scratch(t, "rival-stale-");
  const stranger = await standIn(t, cwd);
  assert.deepEqual(stopApps([{ pid: stranger.pid, ownPids: () => [] }], { termMs: 300, killMs: 300, pollMs: 20 }), []);
  assert.equal(await diedSoon(stranger), false);
  assert.equal(existsSync(join(cwd, "signals")), false);
});

test("a pid that another process takes during the wait is not signalled again", { timeout: 15_000 }, async (t) => {
  const cwd = scratch(t, "rival-reuse-");
  const holder = await standIn(t, cwd);
  let reads = 0;
  const table = () => [{ pid: holder.pid, ppid: 1, started: ++reads > 1 ? 61_000 : 1000, command: "browser" }];
  const app = { ownPids: () => (reads > 1 ? [] : [{ pid: holder.pid }]) };
  assert.deepEqual(stopApps([app], { termMs: 300, killMs: 300, pollMs: 20, table }), []);
  assert.equal(await diedSoon(holder), false);
  assert.equal(readFileSync(join(cwd, "signals"), "utf8"), "TERM\n");
});

const ENERGY = fileURLToPath(new URL("./energy.mjs", import.meta.url));
const LOCKED = fileURLToPath(new URL("../../agent/locked", import.meta.url));

const freePort = () => new Promise((resolve) => {
  const server = createServer().listen(0, "127.0.0.1", () => {
    const { port } = server.address();
    server.close(() => resolve(port));
  });
});

const running = (pid) => {
  const state = spawnSync("ps", ["-o", "stat=", "-p", String(pid)], { encoding: "utf8" }).stdout.trim();
  return state !== "" && !state.startsWith("Z");
};

const takeOf = (parent, call = "perflab --take") => spawnSync("ps", ["-eo", "ppid=,args="], { encoding: "utf8" }).stdout
  .split("\n").some((line) => Number(line.trim().split(/\s+/)[0]) === parent && line.includes(call));

const until = async (done, ms = 10_000) => {
  for (let i = 0; i < ms / 25; i++) {
    if (done()) return true;
    await delay(25);
  }
  return false;
};

function heldElsewhere(env) {
  mkdirSync(env.AC_LOCK_ROOT, { recursive: true });
  const other = spawnSync(LOCKED, ["perflab", "--take", "other", "--ttl", "5", "--wait", "5"], { env, encoding: "utf8" });
  assert.equal(other.status, 0, other.stderr);
  return {
    holder: () => {
      const file = join(env.AC_LOCK_ROOT, "ac-perflab.holder");
      return existsSync(file) ? readFileSync(file, "utf8") : "";
    },
    release: () => assert.equal(spawnSync(LOCKED, ["perflab", "--release", "other", "--wait", "5"], { env, encoding: "utf8" }).status, 0),
  };
}

for (const [name, signal, code] of [
  ["a cancel while the bench waits for perflab stops at once", "SIGTERM", 143],
  ["a bench killed with its process group while it waits for perflab leaves nothing to take it later", "SIGKILL", null],
]) {
  test(name, { timeout: 30_000 }, async (t) => {
    const cwd = scratch(t, "rival-take-");
    const env = { ...process.env, AC_LOCK_ROOT: join(cwd, "lock") };
    const lock = heldElsewhere(env);
    const args = [ENERGY, "run", "--out", join(cwd, "out"), "--browsers", "ardia", "--rounds", "1", "--launches", "hidden",
      "--port", String(await freePort()), "--page-port", String(await freePort())];
    const child = spawn(process.execPath, args, { cwd, env, stdio: ["ignore", "ignore", "pipe"], detached: true });
    t.after(() => child.kill("SIGKILL"));
    let said = "";
    child.stderr.on("data", (data) => (said += data));
    const exited = once(child, "exit");
    assert.ok(await until(() => said.includes("perflab is busy") || takeOf(child.pid)), `the bench never tried to take perflab: ${said}`);
    const sent = Date.now();
    if (signal === "SIGKILL") process.kill(-child.pid, signal);
    else child.kill(signal);
    const result = await Promise.race([exited, delay(5000).then(() => null)]);
    assert.ok(result, "SIGTERM was not handled within 5 s of the bench waiting for perflab");
    assert.equal(result[0], code);
    assert.ok(Date.now() - sent < 3000, `the cancel took ${Date.now() - sent} ms`);
    assert.match(lock.holder(), /take \d+ other /);
    lock.release();
    assert.equal(await until(() => lock.holder().startsWith("take "), 4000), false, "a take left waiting by the bench got perflab after it was gone");
  });
}

const hungPs = `#!/bin/sh
exec sleep 30
`;

function withHungPs(t, prefix) {
  const cwd = scratch(t, prefix);
  writeFileSync(join(cwd, "ps"), hungPs);
  chmodSync(join(cwd, "ps"), 0o755);
  return { cwd, env: { ...process.env, PATH: `${cwd}:${process.env.PATH}` } };
}

test("a ps that never answers fails a quit's read instead of holding it", { timeout: 20_000 }, (t) => {
  const { cwd, env } = withHungPs(t, "rival-ps-");
  const probe = `
    import { processRows } from "${PROCESSES_MODULE}";
    try {
      processRows({ timeout: 300 });
      console.log("read");
    } catch (error) {
      console.log(error.code);
    }
  `;
  const run = spawnSync(process.execPath, ["--input-type=module", "-e", probe], { cwd, env, encoding: "utf8", timeout: 10_000 });
  assert.equal(run.stdout, "ETIMEDOUT\n", "ps held the read");
});

const hungCancel = `
  import { execFileSync } from "node:child_process";
  import { existsSync, readFileSync, writeFileSync } from "node:fs";
  import { setTimeout } from "node:timers/promises";
  import { isAlive } from "${PID_MODULE}";
  import { processRows } from "${PROCESSES_MODULE}";
  import { onCancel, stopApps } from "${STOP_MODULE}";

  execFileSync("sh", ["-c", '"$@" & echo $! > pid', "sh", process.execPath, "-e", ${JSON.stringify(browser)}, "slow"], { stdio: "inherit" });
  const pid = Number(readFileSync("pid"));
  const app = { pid, ownPids: () => processRows({ timeout: 300 }).filter((row) => row.pid === pid) };
  onCancel(() => {
    try {
      stopApps([app], { termMs: 3000, killMs: 2000, pollMs: 20 });
    } finally {
      writeFileSync("released", String(isAlive(pid)));
    }
  });
  while (!existsSync("ready")) await setTimeout(10);
  console.log("ready");
  setInterval(() => {}, 1000);
`;

test("a cancel with a hung ps still stops the browser and finishes", { timeout: 20_000 }, async (t) => {
  const { cwd, env } = withHungPs(t, "rival-hung-");
  const child = spawn(process.execPath, ["--input-type=module", "-e", hungCancel], { cwd, env, stdio: ["ignore", "pipe", "inherit"] });
  reap(cwd, child);
  const exited = once(child, "exit", { signal: t.signal });
  await Promise.race([once(child.stdout, "data", { signal: t.signal }), exited]);
  const sent = Date.now();
  child.kill("SIGINT");
  assert.equal((await exited)[0], 130);
  assert.ok(Date.now() - sent < 10_000, `the cancel took ${Date.now() - sent} ms`);
  assert.equal(readFileSync(join(cwd, "released"), "utf8"), "false");
});

const XBENCH = fileURLToPath(new URL("./xbench.mjs", import.meta.url));

const tools = {
  plutil: `#!/bin/sh
case "$2" in
  CFBundleExecutable) echo Dia ;;
  CFBundleIdentifier) echo company.dia ;;
  *) echo 1 ;;
esac
`,
  defaults: `#!/bin/sh
echo "$1" >> "$HOME/defaults.log"
if [ "$1" = export ]; then : > "$3"; fi
`,
  cp: `#!/bin/sh
exec /bin/cp -R "$2" "$3"
`,
  swiftc: `#!/bin/sh
printf '#!/bin/sh\\necho "{}"\\n' > "$4"
chmod +x "$4"
`,
  launchctl: `#!/bin/sh
`,
};

async function fakeBench(t, prefix, { open, ps, swiftc }) {
  const cwd = realpathSync(scratch(t, prefix));
  const app = join(cwd, "Dia.app");
  for (const dir of [join(app, "Contents"), join(cwd, "bin"), join(cwd, "lock"), join(cwd, "Library/Preferences")]) mkdirSync(dir, { recursive: true });
  writeFileSync(join(cwd, "Library/Preferences/company.dia.plist"), "");
  const stubbed = {
    ...tools,
    ...(ps ? { ps } : {}),
    ...(swiftc ? { swiftc } : {}),
    open: `#!${process.execPath}
const { spawn } = require("node:child_process");
const fs = require("node:fs");
const cwd = ${JSON.stringify(cwd)};
const app = ${JSON.stringify(app)};
const hold = (name, ms) => \`require("node:fs").writeFileSync("\${name}", String(process.pid)); setTimeout(() => {}, \${ms});\`;
const run = (code, argv0) => spawn(process.execPath, ["-e", code], { argv0, cwd, detached: true, stdio: "ignore" }).unref();
${open}
`,
  };
  for (const [name, script] of Object.entries(stubbed)) {
    writeFileSync(join(cwd, "bin", name), script);
    chmodSync(join(cwd, "bin", name), 0o755);
  }
  const env = { ...process.env, HOME: cwd, AC_LOCK_ROOT: join(cwd, "lock"), PATH: `${join(cwd, "bin")}:${process.env.PATH}` };
  const ports = ["--port", String(await freePort()), "--page-port", String(await freePort())];
  const start = (bench, args) => {
    const child = spawn(process.execPath, [bench, ...args, "--out", join(cwd, "out"), ...ports], { cwd, env, detached: true, stdio: ["ignore", "pipe", "pipe"] });
    t.after(() => child.kill("SIGKILL"));
    const output = { stdout: "", stderr: "" };
    for (const name of ["stdout", "stderr"]) child[name].on("data", (data) => (output[name] += data));
    return { child, output, exited: once(child, "close", { signal: t.signal }) };
  };
  const energy = () => start(ENERGY, ["run", "--browsers", "dia", "--app", `dia=${app}`, "--rounds", "1", "--launches", "hidden", "--max-load", "1000"]);
  return { cwd, app, start, energy };
}

async function holdKernelLock(t, dir) {
  const file = join(dir, "ac-perflab.lockf");
  const ready = join(dir, "held");
  const [keeper, ...args] = process.platform === "darwin" ? ["lockf", "-k", file] : ["flock", "-o", file];
  const held = spawn(keeper, [...args, "sh", "-c", `touch ${ready}; exec sleep 60`], { detached: true, stdio: "ignore" });
  const release = () => {
    try {
      process.kill(-held.pid, "SIGKILL");
    } catch {}
  };
  t.after(release);
  assert.ok(await until(() => existsSync(ready)), "the stand-in never took the kernel lock");
  return { pid: held.pid, release };
}

test("a bench that can't renew its take gives it back", { timeout: 40_000 }, async (t) => {
  const bench = await fakeBench(t, "rival-renew-", { open: `fs.writeFileSync("open", ""); process.exit(1);` });
  const holder = join(bench.cwd, "lock", "ac-perflab.holder");
  const { child, output, exited } = bench.start(ENERGY, ["run", "--browsers", "dia", "--app", `dia=${bench.app}`, "--rounds", "1", "--launches", "hidden,visible", "--max-load", "1000"]);
  assert.ok(await until(() => existsSync(join(bench.cwd, "open"))), output.stderr);
  const kernel = await holdKernelLock(t, join(bench.cwd, "lock"));
  assert.ok(await until(() => takeOf(child.pid, "perflab --release")), `the bench kept a take it could not renew: ${output.stderr}`);
  kernel.release();
  assert.ok(await until(() => output.stderr.includes("perflab is busy")), output.stderr);
  assert.equal(existsSync(holder), false, "the bench waits for perflab while it still holds it");
  child.kill("SIGTERM");
  assert.equal((await exited)[0], 143, output.stderr);
});

test("a bench waiting for perflab clears a hold whose command is gone", { timeout: 40_000 }, async (t) => {
  const bench = await fakeBench(t, "rival-leftover-", { open: `fs.writeFileSync("open", ""); process.exit(1);` });
  const at = (name) => join(bench.cwd, "lock", name);
  const held = await holdKernelLock(t, join(bench.cwd, "lock"));
  const gone = spawnSync("true").pid;
  writeFileSync(at("ac-perflab.holder"), `pid ${gone} since 00:00:00 in /: true\nkeeper ${gone} ${gone} ${held.pid}\n`);
  mkdirSync(at("ac-perflab.lock"));
  const { output, exited } = bench.energy();
  assert.equal((await exited)[0], 75, output.stderr);
  assert.equal(existsSync(join(bench.cwd, "open")), true, `the bench never got perflab: ${output.stderr}`);
});

for (const made of [false, true]) {
  test(`a launch that fails ${made ? "in a run" : "while making the template"} gives the browser's preferences back once`, { timeout: 40_000 }, async (t) => {
    const bench = await fakeBench(t, "rival-failed-", { open: "process.exit(1);" });
    if (made) {
      mkdirSync(join(bench.cwd, "out/templates/dia/home"), { recursive: true });
      writeFileSync(join(bench.cwd, "out/templates/dia/template.json"), "{}");
    }
    const { output, exited } = bench.energy();
    assert.equal((await exited)[0], 75, output.stderr);
    assert.equal(readFileSync(join(bench.cwd, "defaults.log"), "utf8"), "export\ndelete\nimport\n");
  });
}

const lateOpen = `
run(\`setTimeout(() => {
  const browser = require("node:child_process").spawn(process.execPath, ["-e", "setTimeout(() => {}, 30000)"], { argv0: \${JSON.stringify(app + "/Contents/MacOS/Dia")}, detached: true, stdio: "ignore" });
  require("node:fs").writeFileSync("browser", String(browser.pid));
  browser.unref();
}, 7000); \${hold("starter", 8000)}\`);
`;

for (const [name, launch] of [
  ["energy", (bench) => bench.energy()],
  ["xbench", (bench) => bench.start(XBENCH, ["signin", "--browsers", "helium", "--app", `helium=${bench.app}`, "--base", `helium=${join(bench.cwd, "signin")}`])],
]) {
  for (const [cancel, open, code, send] of [
    ["a cancel", lateOpen, 143, (child) => child.kill("SIGTERM")],
    ["a ^C while open runs", `${lateOpen}fs.writeFileSync("open", String(process.pid)); setTimeout(() => {}, 15000);\n`, 130, (child) => process.kill(-child.pid, "SIGINT")],
  ]) {
    test(`${cancel} waits for ${name}'s browser when it shows up late`, { timeout: 40_000 }, async (t) => {
      const bench = await fakeBench(t, "rival-slow-", { open });
      const { child, output, exited } = launch(bench);
      for (let i = 0; i < 400 && !existsSync(join(bench.cwd, "starter")) && child.exitCode === null; i++) await delay(25);
      assert.ok(existsSync(join(bench.cwd, "starter")), output.stderr);
      send(child);
      assert.equal((await exited)[0], code, output.stderr);
      if (code === 130) assert.equal(running(Number(readFileSync(join(bench.cwd, "open")))), true, "open did not outlive the cancel");
      const starter = Number(readFileSync(join(bench.cwd, "starter")));
      for (let i = 0; i < 800 && running(starter); i++) await delay(25);
      assert.equal(running(starter), false, "the late browser's starter is still running");
      assert.equal(running(Number(readFileSync(join(bench.cwd, "browser")))), false, "the bench left a browser that showed up late running");
    });
  }
}

const dyingOpen = `
run(hold("helper", 30000), app + "/Contents/Frameworks/Helper");
run(hold("browser", 1500), app + "/Contents/MacOS/Dia");
`;
const brokenPs = `#!/bin/sh
case "$1" in -A|-axww) exit 1 ;; esac
exec /bin/ps "$@"
`;

for (const [name, quitError] of [
  ["energy", async (bench) => {
    const { output, exited } = bench.energy();
    assert.equal((await exited)[0], 75, output.stderr);
    assert.equal(readFileSync(join(bench.cwd, "defaults.log"), "utf8"), "export\ndelete\nimport\n");
    return JSON.parse(readFileSync(join(bench.cwd, "out/samples.jsonl"), "utf8")).failed;
  }],
  ["xbench", async (bench) => {
    const { output, exited } = bench.start(XBENCH, ["check", "--browsers", "helium", "--app", `helium=${bench.app}`, "--gate", "off"]);
    assert.equal((await exited)[0], 0, output.stderr);
    return JSON.parse(output.stdout).quitError;
  }],
]) {
  test(`${name} doesn't call a browser stopped when it can't list its processes`, { timeout: 40_000 }, async (t) => {
    const bench = await fakeBench(t, "rival-unlisted-", { open: dyingOpen, ps: brokenPs });
    assert.match(String(await quitError(bench)), /Command failed: ps /);
    assert.equal(running(Number(readFileSync(join(bench.cwd, "helper")))), true);
  });
}

test("a quit that can't list processes still stops the browser it opened", { timeout: 40_000 }, async (t) => {
  const bench = await fakeBench(t, "rival-fallback-", { open: `run(hold("browser", 30000), app + "/Contents/MacOS/Dia");`, ps: brokenPs });
  const { output, exited } = bench.start(XBENCH, ["signin", "--browsers", "helium", "--app", `helium=${bench.app}`, "--base", `helium=${join(bench.cwd, "signin")}`, "--deadline", "0.02"]);
  assert.notEqual((await exited)[0], 0, output.stderr);
  assert.match(output.stderr, /Command failed: ps /);
  assert.equal(running(Number(readFileSync(join(bench.cwd, "browser")))), false, "the bench left its browser running");
});

const ownerProbe = `#!/bin/sh
cat > "$4" <<'PROBE'
#!/bin/sh
if [ "$1" = watch ]; then while :; do cat "$HOME/owner"; sleep 0.1; done; fi
echo "{}"
PROBE
chmod +x "$4"
`;

test("xbench doesn't take perflab when the owner came back while it was waiting for it", { timeout: 60_000 }, async (t) => {
  const bench = await fakeBench(t, "rival-owner-", { open: `fs.writeFileSync("open", String(process.pid)); process.exit(1);`, swiftc: ownerProbe });
  const opened = () => existsSync(join(bench.cwd, "open"));
  const owner = (hid) => {
    writeFileSync(join(bench.cwd, "owner.next"), `${JSON.stringify({ locked: false, asleep: false, hid, front: 0 })}\n`);
    renameSync(join(bench.cwd, "owner.next"), join(bench.cwd, "owner"));
  };
  owner(1000);
  mkdirSync(join(bench.app, "Contents/Frameworks"), { recursive: true });
  writeFileSync(join(bench.app, "Contents/Info.plist"), "<plist><dict><key>CFBundleExecutable</key><string>Dia</string></dict></plist>");
  mkdirSync(join(bench.cwd, "out/templates/helium/home"), { recursive: true });
  writeFileSync(join(bench.cwd, "out/templates/helium/template.json"), "{}");
  const lock = heldElsewhere({ ...process.env, AC_LOCK_ROOT: join(bench.cwd, "lock") });
  const { child, output, exited } = bench.start(XBENCH, ["run", "--browsers", "helium", "--app", `helium=${bench.app}`, "--rows", "link", "--rounds", "1", "--launches", "1"]);
  assert.ok(await until(() => output.stderr.includes("perflab is busy") || takeOf(child.pid), 20_000), `the bench never tried to take perflab: ${output.stderr}`);
  owner(0);
  assert.equal(await until(opened, 1000), false, "the bench measured while perflab was held elsewhere");
  lock.release();
  assert.equal(await until(() => opened() || lock.holder().startsWith("take "), 6000), false, "the bench took perflab or measured with the owner back at the Mac");
  owner(1000);
  assert.equal((await exited)[0], 75, output.stderr);
  assert.equal(opened(), true, "the bench never measured once the owner left");
});
