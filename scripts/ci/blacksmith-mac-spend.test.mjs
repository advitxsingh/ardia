import assert from "node:assert/strict";
import { test } from "node:test";
import {
  agentRunBlacksmithLabel,
  billedMinutes,
  blacksmithMacRateCentsPerMin,
  collectSpend,
  emptyTotals,
  formatSpendLine,
  shiftUtcDate,
  tallyJobs,
  yesterdayUtc,
} from "./blacksmith-mac-spend.mjs";

test("rates and minute rounding match Blacksmith macOS tiers and ignore free or non-macOS runners", () => {
  assert.equal(blacksmithMacRateCentsPerMin(["blacksmith-6vcpu-macos-27"]), 8);
  assert.equal(blacksmithMacRateCentsPerMin(["blacksmith-12vcpu-macos-27"]), 16);
  assert.equal(blacksmithMacRateCentsPerMin(["macos-26"]), 0);
  assert.equal(blacksmithMacRateCentsPerMin(["blacksmith-8vcpu-ubuntu-2404"]), 0);
  assert.equal(billedMinutes("2026-12-22T00:00:00Z", "2026-12-22T00:00:01Z"), 1);
  assert.equal(billedMinutes("2026-12-22T00:00:00Z", "2026-12-22T00:01:01Z"), 2);
  assert.equal(billedMinutes("2026-12-22T00:01:00Z", "2026-12-22T00:01:00Z"), 0);
  assert.equal(agentRunBlacksmithLabel("agent-check abc nonce [blacksmith-6vcpu-macos-27]: cargo test"), "blacksmith-6vcpu-macos-27");
  assert.equal(agentRunBlacksmithLabel("agent-check abc nonce: cargo test"), null);
  assert.equal(yesterdayUtc(new Date("2026-12-23T01:15:00Z")), "2026-12-22");
  assert.equal(shiftUtcDate("2026-12-22", -1), "2026-12-21");
});

test("collectSpend attributes jobs by completion date across midnight, includes reruns and engine-seed caller, and splits categories", async () => {
  const responses = new Map([
    [
      "repos/o/r/actions/workflows/release.yml/runs?created=2026-12-21..2026-12-22&per_page=100&page=1",
      {
        workflow_runs: [
          { id: 101, status: "completed", updated_at: "2026-12-22T01:10:00Z" },
          { id: 102, status: "completed", updated_at: "2026-12-21T20:00:00Z" },
        ],
      },
    ],
    [
      "repos/o/r/actions/workflows/engine-seed.yml/runs?created=2026-12-21..2026-12-22&per_page=100&page=1",
      {
        workflow_runs: [
          { id: 201, status: "in_progress", updated_at: "2026-12-23T01:10:00Z" },
        ],
      },
    ],
    [
      "repos/o/r/actions/workflows/agent-check.yml/runs?created=2026-12-21..2026-12-22&per_page=100&page=1",
      {
        workflow_runs: [
          {
            id: 301,
            status: "completed",
            display_title: "agent-check deadbeef nonce [blacksmith-6vcpu-macos-27]: cargo test",
            updated_at: "2026-12-22T10:02:15Z",
          },
          {
            id: 302,
            status: "completed",
            display_title: "agent-check deadbeef nonce2: cargo test",
            updated_at: "2026-12-22T10:05:00Z",
          },
        ],
      },
    ],
    [
      "repos/o/r/actions/runs/101/jobs?filter=all&per_page=100&page=1",
      {
        jobs: [
          { labels: ["blacksmith-12vcpu-macos-27"], started_at: "2026-12-22T01:00:00Z", completed_at: "2026-12-22T01:03:05Z" },
          { labels: ["macos-26"], started_at: "2026-12-22T01:05:00Z", completed_at: "2026-12-22T01:09:00Z" },
        ],
      },
    ],
    [
      "repos/o/r/actions/runs/201/jobs?filter=all&per_page=100&page=1",
      {
        jobs: [
          { labels: ["blacksmith-12vcpu-macos-27"], started_at: "2026-12-21T23:59:00Z", completed_at: "2026-12-22T00:01:00Z" },
          { labels: ["blacksmith-6vcpu-macos-27"], started_at: "2026-12-22T02:00:00Z", completed_at: "2026-12-22T02:01:30Z" },
          { labels: ["blacksmith-6vcpu-macos-27"], started_at: "2026-12-22T23:55:00Z", completed_at: "2026-12-23T00:05:00Z" },
          { labels: ["blacksmith-8vcpu-ubuntu-2404"], started_at: "2026-12-22T02:00:00Z", completed_at: "2026-12-22T02:04:00Z" },
        ],
      },
    ],
    [
      "repos/o/r/actions/runs/301/jobs?filter=all&per_page=100&page=1",
      {
        jobs: [
          { labels: ["blacksmith-6vcpu-macos-27"], started_at: "2026-12-22T10:00:00Z", completed_at: "2026-12-22T10:02:15Z" },
        ],
      },
    ],
  ]);
  const totals = await collectSpend({
    repo: "o/r",
    date: "2026-12-22",
    fetcher: async (path) => responses.get(path) || { workflow_runs: [], jobs: [] },
  });
  assert.equal(
    formatSpendLine("2026-12-22", totals),
    "2026-12-22 Blacksmith Mac: 11m ($1.36) | releases 4m ($0.64) | PR checks 4m ($0.48) | agent checks 3m ($0.24)",
  );
});

test("tallyJobs ignores skipped or zero-duration jobs and filters by date", () => {
  const totals = emptyTotals();
  tallyJobs(
    [
      { labels: ["blacksmith-6vcpu-macos-27"], started_at: null, completed_at: null },
      { labels: ["blacksmith-6vcpu-macos-27"], started_at: "2026-12-22T01:00:00Z", completed_at: "2026-12-22T01:00:00Z" },
      { labels: ["blacksmith-6vcpu-macos-27"], started_at: "2026-12-21T23:00:00Z", completed_at: "2026-12-21T23:05:00Z" },
    ],
    "pr",
    totals,
    "2026-12-22",
  );
  assert.deepEqual(totals.total, { minutes: 0, cents: 0 });
});
