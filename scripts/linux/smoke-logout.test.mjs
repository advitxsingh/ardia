import assert from "node:assert/strict";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { verifyLogoutSaves } from "./smoke-logout.mjs";

const URL_OPENED = "http://127.0.0.1:1/logout";

function folder(t) {
  const dir = mkdtempSync(join(tmpdir(), "smoke-logout-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  return dir;
}

function logout(dataDir, { saves = true, savedEarly = 0, ends = true, open = false } = {}) {
  const session = join(dataDir, "session.json");
  writeFileSync(session, "{}");
  let gone = false;
  const signals = [];
  const results = [];
  const opened = [];
  const run = verifyLogoutSaves({
    dataDir,
    url: URL_OPENED,
    openTab: async (url) => {
      opened.push(url);
      if (opened.length <= savedEarly) writeFileSync(session, opened.join(" "));
    },
    main: () => 42,
    kill: (pid, signal) => {
      signals.push([pid, signal]);
      if (saves) writeFileSync(session, opened.join(" "));
      writeFileSync(join(dataDir, "telemetry.json"), JSON.stringify({ sessionOpen: open }));
      gone = ends;
    },
    exited: () => gone,
    results,
    limitMs: 100,
  });
  return { run, signals, results, opened };
}

test("a logout passes when the tab opened just before it is saved and the session is marked as ended", async (t) => {
  const { run, signals, results } = logout(folder(t));
  await run;
  assert.deepEqual(signals, [[42, "SIGTERM"]]);
  assert.match(results.join("\n"), /^PASS  logout/);
});

test("a logout fails when it loses the tab, leaves the session open or hangs", async (t) => {
  await assert.rejects(logout(folder(t), { saves: false }).run, /isn't in session\.json/);
  await assert.rejects(logout(folder(t), { open: true }).run, /isn't marked as ended/);
  await assert.rejects(logout(folder(t), { ends: false }).run, /still runs/);
});

test("a slow machine that saves a tab before the signal gets another tab, and never fails for it", async (t) => {
  const some = logout(folder(t), { savedEarly: 2 });
  await some.run;
  assert.equal(some.opened.length, 3);
  assert.match(some.results.join("\n"), /150 ms after a tab opened/);
  await assert.rejects(logout(folder(t), { savedEarly: 2, saves: false }).run, /isn't in session\.json/);
  const all = logout(folder(t), { savedEarly: 10 });
  await all.run;
  assert.equal(all.opened.length, 10);
  assert.match(all.results.join("\n"), /each saved before the signal/);
});
