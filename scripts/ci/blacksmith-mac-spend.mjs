import { execFile } from "node:child_process";
import { appendFileSync, existsSync, realpathSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { promisify } from "node:util";

const execFileAsync = promisify(execFile);

export const WORKFLOW_BUCKETS = {
  "release.yml": "releases",
  "ios-release.yml": "releases",
  "gpui.yml": "pr",
  "engine-ci.yml": "pr",
  "engine-pgo.yml": "pr",
  "engine-seed.yml": "pr",
  "engine-series-base.yml": "pr",
  "mobile-core.yml": "pr",
  "agent-check.yml": "agent",
};

export function emptyTotals() {
  return {
    total: { minutes: 0, cents: 0 },
    releases: { minutes: 0, cents: 0 },
    pr: { minutes: 0, cents: 0 },
    agent: { minutes: 0, cents: 0 },
  };
}

export function blacksmithMacRateCentsPerMin(labels) {
  for (const label of labels || []) {
    const match = /^blacksmith-(\d+)vcpu-macos-/.exec(String(label));
    if (match) return Math.round((Number(match[1]) / 6) * 8);
  }
  return 0;
}

export function agentRunBlacksmithLabel(title) {
  const match = /\[(blacksmith-\d+vcpu-macos-[^\]]+)\]/.exec(String(title || ""));
  return match ? match[1] : null;
}

export function billedMinutes(startedAt, completedAt) {
  if (!startedAt || !completedAt) return 0;
  const start = Date.parse(startedAt);
  const end = Date.parse(completedAt);
  if (!Number.isFinite(start) || !Number.isFinite(end) || end <= start) return 0;
  return Math.max(1, Math.ceil((end - start) / 60_000));
}

export function addUsage(totals, bucket, minutes, rateCents) {
  if (!bucket || minutes <= 0 || rateCents <= 0) return;
  const cents = minutes * rateCents;
  totals[bucket].minutes += minutes;
  totals[bucket].cents += cents;
  totals.total.minutes += minutes;
  totals.total.cents += cents;
}

export function tallyJobs(jobs, bucket, totals, date = "") {
  for (const job of jobs || []) {
    if (date && !String(job.completed_at || "").startsWith(date)) continue;
    const rate = blacksmithMacRateCentsPerMin(job.labels);
    if (rate <= 0) continue;
    const mins = billedMinutes(job.started_at, job.completed_at);
    addUsage(totals, bucket, mins, rate);
  }
}

export function formatDollars(cents) {
  return `$${(cents / 100).toFixed(2)}`;
}

export function formatSpendLine(date, totals) {
  const part = (entry) => `${entry.minutes}m (${formatDollars(entry.cents)})`;
  return `${date} Blacksmith Mac: ${part(totals.total)} | releases ${part(totals.releases)} | PR checks ${part(totals.pr)} | agent checks ${part(totals.agent)}`;
}

export function shiftUtcDate(date, days) {
  const [year, month, day] = date.split("-").map(Number);
  return new Date(Date.UTC(year, month - 1, day + days)).toISOString().slice(0, 10);
}

export function yesterdayUtc(now = new Date()) {
  const day = new Date(Date.UTC(now.getUTCFullYear(), now.getUTCMonth(), now.getUTCDate() - 1));
  return day.toISOString().slice(0, 10);
}

async function ghJson(path) {
  for (let attempt = 0; attempt < 3; attempt++) {
    try {
      const { stdout } = await execFileAsync("gh", ["api", path], { maxBuffer: 16 * 1024 * 1024 });
      return JSON.parse(stdout);
    } catch (error) {
      if (attempt === 2) throw error;
      await new Promise((resolve) => setTimeout(resolve, 1000 * (attempt + 1)));
    }
  }
}

async function listRunsForWindow(repo, workflow, fromDate, toDate, fetcher = ghJson) {
  const runs = [];
  for (let page = 1; page <= 30; page++) {
    const data = await fetcher(`repos/${repo}/actions/workflows/${workflow}/runs?created=${fromDate}..${toDate}&per_page=100&page=${page}`);
    const batch = (data && data.workflow_runs) || [];
    runs.push(...batch);
    if (batch.length < 100) break;
  }
  return runs;
}

async function listAllRunJobs(repo, runId, fetcher = ghJson) {
  const jobs = [];
  for (let page = 1; page <= 20; page++) {
    const data = await fetcher(`repos/${repo}/actions/runs/${runId}/jobs?filter=all&per_page=100&page=${page}`);
    const batch = (data && data.jobs) || [];
    jobs.push(...batch);
    if (batch.length < 100) break;
  }
  return jobs;
}

async function mapConcurrent(items, limit, worker) {
  let index = 0;
  const runners = Array.from({ length: Math.min(limit, items.length) }, async () => {
    while (index < items.length) {
      const current = items[index++];
      await worker(current);
    }
  });
  await Promise.all(runners);
}

export async function collectSpend({ repo, date, fetcher = ghJson }) {
  const totals = emptyTotals();
  const prevDate = shiftUtcDate(date, -1);
  const jobTasks = [];
  for (const [workflow, bucket] of Object.entries(WORKFLOW_BUCKETS)) {
    const runs = await listRunsForWindow(repo, workflow, prevDate, date, fetcher);
    for (const run of runs) {
      const updatedDate = String(run.updated_at || "").slice(0, 10);
      if (run.status === "completed" && updatedDate && updatedDate < date) continue;
      if (workflow === "agent-check.yml") {
        if (!agentRunBlacksmithLabel(run.display_title)) continue;
      }
      jobTasks.push({ id: run.id, bucket });
    }
  }
  await mapConcurrent(jobTasks, 8, async ({ id, bucket }) => {
    const jobs = await listAllRunJobs(repo, id, fetcher);
    tallyJobs(jobs, bucket, totals, date);
  });
  return totals;
}

function parseArgs(argv) {
  const args = { date: yesterdayUtc(), repo: process.env.GITHUB_REPOSITORY || "ardia-browser/ardia", summary: "" };
  for (let i = 0; i < argv.length; i++) {
    if (argv[i] === "--date" && argv[i + 1]) args.date = argv[++i];
    else if (argv[i] === "--repo" && argv[i + 1]) args.repo = argv[++i];
    else if (argv[i] === "--summary" && argv[i + 1]) args.summary = argv[++i];
    else throw new Error(`unknown argument: ${argv[i]}`);
  }
  if (!/^\d{4}-\d{2}-\d{2}$/.test(args.date)) throw new Error(`invalid --date: ${args.date}`);
  return args;
}

if (process.argv[1] && existsSync(process.argv[1]) && realpathSync(process.argv[1]) === realpathSync(fileURLToPath(import.meta.url))) {
  const { date, repo, summary } = parseArgs(process.argv.slice(2));
  const totals = await collectSpend({ repo, date });
  const line = formatSpendLine(date, totals);
  process.stdout.write(`${line}\n`);
  if (summary) appendFileSync(summary, `${line}\n`);
}
