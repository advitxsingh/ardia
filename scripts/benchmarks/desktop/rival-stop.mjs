import { spawn } from "node:child_process";
import { constants } from "node:os";
import { groupAlive, isAlive } from "../../lib/pid.mjs";
import { readProcessTable } from "./processes.mjs";

const START_SKEW_MS = 2000;
const sleeper = new Int32Array(new SharedArrayBuffer(4));
const nap = (ms) => Atomics.wait(sleeper, 0, 0, Math.max(0, ms));
const pending = new Set();

function spawnApart(command, args, options) {
  const child = spawn(command, args, { ...options, detached: true });
  const done = new Promise((resolve, reject) => {
    child.once("error", reject);
    child.once("close", (status, signal) => resolve({ status, signal }));
  });
  return { child, done };
}

export function runCancellable(command, args, options = {}) {
  const { child, done } = spawnApart(command, args, { ...options, stdio: "ignore" });
  pending.add(child);
  return done.finally(() => pending.delete(child));
}

export async function openApp(args) {
  const { child, done } = spawnApart("open", args, { stdio: ["ignore", "ignore", "pipe"] });
  let said = "";
  child.stderr?.on("data", (data) => (said += data));
  const { status, signal } = await done;
  if (status !== 0) throw new Error(`open ${args.join(" ")} failed (${signal ?? `exit ${status}`}): ${said.trim()}`);
}

function endPending() {
  const groups = [...pending].map((child) => child.pid).filter(Boolean);
  for (const group of groups) try {
    process.kill(-group, "SIGKILL");
  } catch {}
  for (const end = performance.now() + 2000; groups.some((group) => groupAlive(group)) && performance.now() < end; ) nap(10);
}

export function stopApps(apps, { termMs = 15_000, killMs = 5_000, pollMs = 200, table = readProcessTable } = {}) {
  const tracked = new Map();
  const burned = new Set();
  const unverified = new Set();
  const pids = () => {
    const listed = [...apps].map((app) => {
      try {
        return app.ownPids().map((p) => p.pid);
      } catch {
        return null;
      }
    });
    let rows = null;
    if (!listed.includes(null)) try {
      rows = table();
    } catch {}
    const started = new Map((rows ?? []).map((row) => [row.pid, row.started]));
    unverified.clear();
    return [...apps].flatMap((app, i) => {
      const seen = tracked.get(app) ?? new Map();
      tracked.set(app, seen);
      for (const pid of [app.pid, ...(listed[i] ?? [])]) if (pid && !seen.has(pid) && !burned.has(pid)) seen.set(pid, null);
      for (const [pid, first] of [...seen]) {
        const now = started.get(pid);
        const same = rows ? now !== undefined && (first === null || Math.abs(now - first) <= START_SKEW_MS) : isAlive(pid);
        if (!same) {
          seen.delete(pid);
          burned.add(pid);
        } else if (first === null && now !== undefined) seen.set(pid, now);
        else if (!rows && first !== null) unverified.add(pid);
      }
      return [...seen.keys()];
    });
  };
  const cancelled = performance.now();
  let remaining = pids();
  const stillAppearing = (app) => performance.now() - cancelled < app.launchMs && !tracked.get(app).size;
  while ([...apps].some(stillAppearing)) {
    nap(pollMs);
    remaining = pids();
  }
  for (const [signal, ms] of [["SIGTERM", termMs], ["SIGKILL", killMs]]) {
    const signalled = new Set();
    const deadline = performance.now() + ms;
    for (;;) {
      for (const pid of remaining) if (!signalled.has(pid) && !unverified.has(pid)) {
        signalled.add(pid);
        try {
          process.kill(pid, signal);
        } catch {}
      }
      if (!remaining.length || performance.now() >= deadline) break;
      nap(Math.min(pollMs, deadline - performance.now()));
      remaining = pids();
    }
  }
  return remaining;
}

export function onCancel(stop) {
  for (const signal of ["SIGINT", "SIGTERM", "SIGHUP"])
    process.on(signal, () => {
      try {
        endPending();
        stop(signal);
      } finally {
        process.exit(128 + constants.signals[signal]);
      }
    });
}
