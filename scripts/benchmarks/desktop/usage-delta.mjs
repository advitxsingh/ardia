export function usageDelta(a, b) {
  const before = new Map(a.map((u) => [u.pid, u]));
  const kinds = {};
  let total = { cpu: 0, wakeups: 0 };
  const countsEnergy = b.some((u) => u.energyNj > 0);
  for (const u of b) {
    const p = before.get(u.pid);
    if (!p) continue;
    const secs = (u.at - p.at) / 1000;
    const cpu = ((u.cpuNs - p.cpuNs) / 1e9 / secs) * 100;
    const wakeups = (u.idleWakeups + u.interruptWakeups - p.idleWakeups - p.interruptWakeups) / secs;
    const milliwatts = countsEnergy && Number.isFinite(u.energyNj) && Number.isFinite(p.energyNj) ? (u.energyNj - p.energyNj) / 1e6 / secs : NaN;
    const k = (kinds[u.kind] ??= { cpu: 0, wakeups: 0, milliwatts: 0, count: 0 });
    k.cpu += cpu;
    k.wakeups += wakeups;
    k.milliwatts += milliwatts;
    k.count++;
    total.cpu += cpu;
    total.wakeups += wakeups;
    total.milliwatts = (total.milliwatts ?? 0) + milliwatts;
  }
  return { total, kinds };
}
