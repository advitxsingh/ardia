import { execFileSync, spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, mkdtempSync, openSync, readFileSync } from "node:fs";
import http from "node:http";
import net from "node:net";
import { homedir } from "node:os";
import { join } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { fileURLToPath } from "node:url";

export const PAGES = ["/first-page", "/second-page"];
export const STATE = `(() => { const b = self.µBlock; return b?.isReadyPromise ? b.isReadyPromise.then(() => ({ ready: b.supportStats.allReadyAfter, kept: b.selfieIsInvalid === false, lists: b.selectedFilterLists?.length ?? 0, version: self.vAPI?.app?.version })) : null })()`;
export const LISTS = `new Promise((done) => { const d = self.vAPI.messaging.listeners.get("dashboard"); (d.fn ?? d.listener)({ what: "getLists" }, null, (r) => done({ updating: r.isUpdating, written: Object.fromEntries(self.µBlock.selectedFilterLists.filter((k) => r.cache[k]).map((k) => [k, r.cache[k].writeTime ?? 0])) })); })`;
export const UPDATE = `(() => { const d = self.vAPI.messaging.listeners.get("dashboard"); const assetKeys = self.µBlock.selectedFilterLists.filter((k) => k !== "user-filters"); (d.fn ?? d.listener)({ what: "listsUpdateNow", assetKeys }, null, () => {}); return assetKeys.length; })()`;

export async function until(what, seconds, probe) {
  const end = Date.now() + seconds * 1000;
  for (let last; ; await sleep(400)) {
    try { const got = await probe(); if (got) return got; } catch (error) { last = error; }
    if (Date.now() > end) throw new Error(`${what}: not within ${seconds} s${last ? ` (${last.message})` : ""}`);
  }
}

export function renewed(before, calm = 5) {
  let began = false, quiet = 0, last = -1;
  return ({ updating, written }) => {
    const count = Object.keys(written).filter((key) => written[key] && written[key] !== before[key]).length;
    began ||= updating || count > 0;
    quiet = began && !updating && count === last ? quiet + 1 : 0;
    last = count;
    return quiet >= calm && count > 0 && count;
  };
}

const freePort = () => new Promise((done) => { const s = net.createServer().listen(0, "127.0.0.1", () => { const { port } = s.address(); s.close(() => done(port)); }); });

export function control(path) {
  return new Promise((done, failed) => {
    const socket = net.connect(path);
    const waiting = new Map();
    let held = "", id = 0;
    socket.on("data", (chunk) => {
      held += chunk;
      for (let end; (end = held.indexOf("\n")) >= 0; held = held.slice(end + 1)) {
        const got = JSON.parse(held.slice(0, end));
        const one = waiting.get(got.id);
        waiting.delete(got.id);
        if (one) got.error ? one.failed(new Error(got.error.message)) : one.done(got.result);
      }
    });
    const ask = (method, params = {}) => new Promise((ok, no) => {
      id += 1;
      const timer = setTimeout(() => no(new Error(`${method}: no answer in 15 s`)), 15000);
      waiting.set(id, { done: (r) => { clearTimeout(timer); ok(r); }, failed: (e) => { clearTimeout(timer); no(e); } });
      socket.write(`${JSON.stringify({ id, method, params })}\n`);
    });
    socket.once("error", failed);
    socket.once("connect", () => done({ ask, close: () => socket.destroy() }));
  });
}

async function evaluate(port, expression, seconds = 90) {
  const pages = await (await fetch(`http://127.0.0.1:${port}/json/list`, { signal: AbortSignal.timeout(5000) })).json();
  const page = pages.find((one) => one.type === "background_page" && one.url.includes("blockjmkbacgjkknlgpkjjiijinjdanf"));
  if (!page) throw new Error("the background page isn't there");
  const line = new WebSocket(page.webSocketDebuggerUrl);
  try {
    return await new Promise((done, failed) => {
      const timer = setTimeout(() => failed(new Error(`no answer in ${seconds} s`)), seconds * 1000);
      line.onerror = () => { clearTimeout(timer); failed(new Error("the DevTools connection failed")); };
      line.onopen = () => line.send(JSON.stringify({ id: 1, method: "Runtime.evaluate", params: { expression, awaitPromise: true, returnByValue: true } }));
      line.onmessage = ({ data }) => {
        const got = JSON.parse(data);
        if (got.id !== 1) return;
        clearTimeout(timer);
        const problem = got.error?.message ?? got.result?.exceptionDetails?.exception?.description;
        problem ? failed(new Error(problem.slice(0, 200))) : done(got.result.result.value);
      };
    });
  } finally { line.close(); }
}

async function start(name, data, out) {
  const port = await freePort();
  const log = openSync(join(out, `${name}.log`), "w");
  const at = Date.now();
  const app = spawn("/usr/bin/ardia", ["--no-onboarding", "--ozone-platform=x11", "--password-store=basic", `--remote-debugging-port=${port}`], { env: { ...process.env, ARDIA_DATA_DIR: data }, stdio: ["ignore", log, log] });
  const ended = new Promise((done) => app.once("exit", (code, signal) => done(code ?? signal)));
  const socket = join(data, "ArdiaControl.sock");
  const line = await until(`${name}: Ardia answers`, 60, async () => { if (app.exitCode !== null) throw new Error(`it ended with ${app.exitCode}`); const one = await control(socket); await one.ask("hello", { protocol: 4 }); const status = await one.ask("status"); if (!status.started) { one.close(); return null; } return one; });
  const state = await until(`${name}: ready`, 120, () => evaluate(port, STATE));
  return {
    port, line, state, took: Date.now() - at,
    async quit() {
      await line.ask("quit").catch(() => {});
      const how = await Promise.race([ended, sleep(25000).then(() => "still running")]);
      if (how === "still running") app.kill("SIGKILL");
      line.close();
      return how;
    },
  };
}

export function calm(seconds, clock = Date.now) {
  let since = null;
  return (quiet) => {
    if (!quiet) since = null;
    else since ??= clock();
    return since !== null && clock() - since >= seconds * 1000;
  };
}

const settled = (one, name) => {
  const long = calm(10);
  return until(`${name}: its start copy is written and nothing changed for 10 s`, 150, async () => long((await evaluate(one.port, STATE)).kept && !(await evaluate(one.port, LISTS)).updating));
};
const kept = async (one) => {
  const tabs = (await one.line.ask("list_tabs")).map((tab) => tab.url);
  const marks = (await one.line.ask("bookmarks.search", { query: "first-page" })).items ?? [];
  return { tabs: PAGES.filter((page) => tabs.some((url) => url.endsWith(page))).length, bookmark: marks.some((mark) => mark.url?.endsWith(PAGES[0])) };
};

function install(file, want, ...options) {
  const got = createHash("sha256").update(readFileSync(file)).digest("hex");
  if (got !== want) throw new Error(`${file} has SHA-256 ${got}, not ${want}`);
  execFileSync("sudo", ["env", "DEBIAN_FRONTEND=noninteractive", "NEEDRESTART_SUSPEND=1", "apt-get", "install", "-y", "-qq", "--no-install-recommends", "-o", "DPkg::Lock::Timeout=120", ...options, file], { stdio: ["ignore", "ignore", "pipe"], timeout: 240000 });
  return `${execFileSync("dpkg-query", ["-W", "-f", "${Version}", "ardia"])} ${readFileSync("/usr/lib/ardia/VERSION", "utf8").trim()}`;
}

async function main() {
  const [old, oldSum, next, nextSum, out] = process.argv.slice(2);
  mkdirSync(out, { recursive: true });
  const data = mkdtempSync(join(homedir(), "u."));
  const results = [];
  const say = (name, pass, detail) => { results.push(pass); console.log(`${pass ? "PASS" : "FAIL"} | ${new Date().toISOString().slice(11, 19)} | ${name} | ${detail}`); };
  const server = http.createServer((request, response) => response.end(`<!doctype html><title>${request.url}</title>${request.url}`));
  await new Promise((done) => server.listen(0, "127.0.0.1", done));
  const site = `http://127.0.0.1:${server.address().port}`;
  try {
    say("old version installed", true, install(old, oldSum, "--allow-downgrades"));
    const a = await start("old-1", data, out);
    for (const page of PAGES) await a.line.ask("new_tab", { url: site + page });
    await a.line.ask("bookmarks.add", { url: site + PAGES[0], title: "first-page" });
    const before = (await evaluate(a.port, LISTS)).written;
    const asked = await evaluate(a.port, UPDATE);
    const again = renewed(before);
    let seen = null;
    const count = await until("the lists are updated once", 150, async () => again(seen = await evaluate(a.port, LISTS)))
      .catch((error) => { throw new Error(`${error.message}; ${Object.keys(before).length} fetched before, now ${JSON.stringify(seen)}`); });
    say("lists updated once", count > 0, `${count} of ${asked} fetched, ${Object.keys(before).length} were there before`);
    await settled(a, "old-1");
    say("old, first start", (await kept(a)).tabs === 2, `ready after ${a.state.ready}, quit ${await a.quit()}`);
    const b = await start("old-2", data, out);
    const used = await kept(b);
    say("old, second start", used.tabs === 2 && used.bookmark, `ready after ${b.state.ready}, ${used.tabs} tabs, bookmark ${used.bookmark}, quit ${await b.quit()}`);
    say("new version installed over it", true, install(next, nextSum));
    const c = await start("new-1", data, out);
    const first = await kept(c);
    say("new, first start", Boolean(c.state.ready), `ready after ${c.state.ready}, ${c.state.lists} lists, answer after ${c.took} ms`);
    say("new, first start keeps the data", first.tabs === 2 && first.bookmark, `${first.tabs} tabs, bookmark ${first.bookmark}`);
    await settled(c, "new-1");
    const quit = await c.quit();
    const d = await start("new-2", data, out);
    const second = await kept(d);
    say("new, second start", Boolean(d.state.ready), `ready after ${d.state.ready}, answer after ${d.took} ms, quit before it ${quit}`);
    say("new, second start keeps the data", second.tabs === 2 && second.bookmark, `${second.tabs} tabs, bookmark ${second.bookmark}, quit ${await d.quit()}`);
  } catch (error) { say("stopped", false, error.message); }
  server.close();
  console.log(`RESULT | ${process.arch} | ${results.every(Boolean) && results.length === 9 ? "all 9 passed" : `${results.filter(Boolean).length} of 9 passed`}`);
  process.exit(results.every(Boolean) && results.length === 9 ? 0 : 1);
}

if (process.argv[1] && existsSync(process.argv[1]) && fileURLToPath(import.meta.url) === process.argv[1]) await main();
