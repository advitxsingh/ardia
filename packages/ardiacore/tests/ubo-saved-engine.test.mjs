import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import vm from "node:vm";

import { OfflineError, patchedUblock } from "../../../scripts/lib/ublock-pinned.mjs";

const UBO_SCRIPT = new URL("../../../crates/ardia-app/resources/ubo.sh", import.meta.url);
const KEYS = ["Main", "ExtFilteringEngine", "NetFilteringEngine"].map((part) => `selfie/staticArdia2${part}`);
const CHOSEN = ["user-filters", "easylist", "https://lists.example.com/own.txt"];
const plain = (value) => JSON.parse(JSON.stringify(value));

let built;

async function sources(t) {
  built ??= patchedUblock(UBO_SCRIPT).then(({ ext, remove }) => {
    const read = (name) => readFileSync(new URL(`js/${name}`, ext), "utf8");
    try {
      return { storage: read("storage.js"), start: read("start.js"), engine: read("ardia-engine.js").replaceAll("export const", "const") };
    } finally {
      remove();
    }
  });
  try {
    return await built;
  } catch (error) {
    if (!(error instanceof OfflineError)) throw error;
    return t.skip(error.message);
  }
}

function block(source, inside) {
  const at = source.indexOf(inside);
  assert.notEqual(at, -1, `storage.js has ${inside.trim()}`);
  const end = source.indexOf("\n}\n", at) + 3;
  return source.slice(source.lastIndexOf("\n{\n", at) + 1, end);
}

function section(source, from, to) {
  const at = source.indexOf(from);
  assert.notEqual(at, -1, `storage.js has ${from}`);
  return source.slice(at, source.indexOf(to, at) + to.length);
}

function versionCheck(source) {
  const from = "const onVersionReady = async lastVersion => {\n";
  const at = source.indexOf(from);
  assert.notEqual(at, -1, "start.js compares the stored version");
  return source.slice(at, source.indexOf("\n};\n", at) + 4);
}

function clock() {
  let now = 0;
  let next = 1;
  const timers = new Map();
  const settle = () => new Promise((done) => setImmediate(done));
  return {
    now: () => now,
    set(run, ms) {
      const id = next++;
      timers.set(id, { at: now + ms, id, run });
      return id;
    },
    clear: (id) => timers.delete(id),
    async runTo(end) {
      for (;;) {
        await settle();
        const due = [...timers.values()].filter((timer) => timer.at <= end).sort((a, b) => a.at - b.at || a.id - b.id)[0];
        if (!due) break;
        timers.delete(due.id);
        now = due.at;
        due.run();
      }
      now = end;
    },
  };
}

function start(source, { disk = {}, chosen = CHOSEN, arrives = {}, catalogueMs = 0, compileMs = () => 0, storeMs = () => 0, builder = {}, version = "1.77.4.52", lastVersion = version } = {}) {
  const time = clock();
  const later = (ms, value) => new Promise((done) => time.set(() => done(value), ms));
  const engine = () => ({
    acceptedCount: 0,
    discardedCount: 0,
    collected: [],
    active: [],
    reset() {
      this.collected = [];
      this.active = [];
    },
    fromCompiled(list) {
      this.collected.push(list);
    },
    freeze() {
      this.active = this.collected.slice();
    },
    toSelfie() {
      return { active: this.active.slice() };
    },
    fromSelfie(saved) {
      if (saved.damaged) throw new TypeError("Bad selfie");
      this.collected = saved.active.slice();
      this.active = saved.active.slice();
      return true;
    },
  });
  const compiled = {};
  const lists = {};
  const saves = [];
  const compile = (text) => `1\n${text}`;
  const network = engine();
  const extended = engine();
  const holds = { depth: 0, since: 0, longest: 0 };
  const passes = { count: 0 };
  const workers = new Set();
  class Worker {
    asked = 0;
    engine = engine();
    constructor() {
      workers.add(this);
    }
    terminate() {
      workers.delete(this);
    }
    answer({ what, content }) {
      const list = content?.replace(/^1\n/, "");
      if (list) this.engine.fromCompiled(list);
      if (what === "apply") return { entryCount: 1, entryUsedCount: 1 };
      this.engine.freeze();
      const built = { network: this.engine.toSelfie(), extended: this.engine.toSelfie(), hints: {} };
      if (builder.fails === "damaged") built.network.damaged = true;
      return what === "save" ? { ...built, texts: { network: "from the worker", extended: "from the worker" } } : built;
    }
    postMessage(message) {
      this.asked += 1;
      time.set(() => {
        if (!workers.has(this)) return;
        if (this.asked < 2 || !["dies", "silent"].includes(builder.fails)) return this.onmessage({ data: { result: this.answer(message) } });
        if (builder.fails === "dies") this.onerror({ message: "out of memory" });
      }, builder.ms ?? 0);
    }
  }
  const µb = {
    hiddenSettings: { selfieDelayInSeconds: 3 },
    systemSettings: { selfieMagic: 1, compiledMagic: 1 },
    userSettings: {},
    userFiltersPath: "user-filters",
    compiledFormatChanged: false,
    badLists: new Map(),
    inMemoryFilters: [],
    inMemoryFiltersCompiled: "",
    availableFilterLists: {},
    selectedFilterLists: chosen.slice(),
    selfieIsInvalid: false,
    readyToFilter: false,
    loadRedirectResources: async () => true,
    getAvailableLists: () => (passes.count += 1) && later(catalogueMs, Object.fromEntries(µb.selectedFilterLists.map((key) => [key, { off: false }]))),
    extractFilterListMetadata() {},
    isTrustedList: () => false,
    compileFilters: compile,
    ardiaCompileInSlices: (text) => later(compileMs(text), compile(text)),
    scheduleAssetUpdater() {},
    ardiaCosmeticOptions: () => ({}),
    loadUserFilters: async () => ({ content: lists["user-filters"] ?? "" }),
    applyCompiledFilters(content) {
      const list = content.replace(/^1\n/, "");
      if (list === "") return;
      network.fromCompiled(list);
      extended.fromCompiled(list);
    },
  };
  const defer = {
    create: (run) => {
      let id;
      return {
        off: () => time.clear(id),
        offon({ sec }) {
          time.clear(id);
          id = time.set(run, sec * 1000);
        },
      };
    },
  };
  const context = vm.createContext({
    µb,
    vAPI: {
      alarms: { clear() {}, create() {} },
      app: { version, intFromVersion: (text) => text.split(".").reduce((sum, part) => sum * 1000 + Number(part), 0) },
      defer,
      Net: { canSuspend: () => true },
      net: {
        suspend() {
          if (holds.depth++ === 0) holds.since = time.now();
        },
        unsuspend() {
          if (--holds.depth === 0) holds.longest = Math.max(holds.longest, time.now() - holds.since);
        },
      },
      localStorage: { setItem() {} },
      storage: { set() {} },
    },
    io: {
      get(assetKey) {
        const { ms = 0, error, fails } = arrives[assetKey] ?? {};
        return later(ms).then(() => {
          if (fails) throw new Error("can't be compiled");
          return { assetKey, content: error ? "" : (lists[assetKey] ?? (assetKey === "user-filters" ? "" : assetKey)), error };
        });
      },
      put: (assetKey, content) =>
        later(storeMs(content)).then(() => {
          lists[assetKey] = content;
        }),
      toCache: async (key, value, text) => {
        if (key.startsWith("compiled/") && storeMs(value)) await later(storeMs(value));
        if (key.startsWith("compiled/")) compiled[key] = value;
        else disk[key] = plain(value);
        if (key === KEYS[2]) saves.push(Object.assign(plain(value.active), { text }));
        µb.assetObserver?.("after-asset-updated", { assetKey: key, content: value });
      },
      fromCache: async (key) => key.startsWith("compiled/") ? (compiled[key] ?? "") : (disk[key] === undefined ? "" : vm.runInContext(`(${JSON.stringify(disk[key])})`, context)),
      remove: async (pattern) => {
        if (typeof pattern === "string") return void delete compiled[pattern];
        for (const key of Object.keys(disk)) if (pattern.test(key)) delete disk[key];
      },
    },
    Worker,
    setTimeout: time.set,
    clearTimeout: time.clear,
    cosmeticFilteringEngine: { acceptedCount: 0, discardedCount: 0 },
    staticNetFilteringEngine: network,
    staticExtFilteringEngine: extended,
    redirectEngine: { freeze() {}, invalidateResourcesSelfie() {} },
    staticFilteringReverseLookup: { resetLists() {} },
    logger: { writeOne() {} },
    ubolog() {},
    broadcast() {},
    filteringBehaviorChanged() {},
  });
  const functions = `let lastVersionInt = 0, thisVersionInt = 0;
  ${versionCheck(source.start)}
  µb.start = async () => {
    await onVersionReady(${JSON.stringify(lastVersion)});
    if (await µb.selfieManager.load() !== true) await µb.loadFilterLists();
    else µb.usedSaved = true;
    µb.readyToFilter = true;
    µb.assetObserver = observe;
  };`;
  const lineup = [
    source.engine,
    section(source.storage, "µb.appendUserFilters = ", "\n};\n"),
    "const ardiaCleanupGate = Promise.resolve();\n",
    section(source.storage, "µb.saveUserFilters = ", "\n};\n"),
    section(source.storage, "const ardiaCompiling = new Map();", "\n    ardiaCompiling.set(assetKey, job);\n};\n"),
    section(source.storage, "µb.getCompiledFilterList = ", "\n};\n"),
    section(source.storage, "µb.removeCompiledFilterList = ", "\n};\n"),
    section(source.storage, "µb.assetObserver = ", "\n};\n").replace("µb.assetObserver = ", "const observe = "),
  ].join("");
  vm.runInContext(`${lineup}\n${block(source.storage, "const loadedListKeys = [];")}\n${block(source.storage, "µb.selfieManager = { load, create, destroy, saveBuilt };")}\n${functions}`, context);
  const update = (assetKey, content) => {
    lists[assetKey] = content;
    µb.assetObserver("after-asset-updated", { assetKey, content });
  };
  return { µb, disk, compiled, saves, network, extended, time, update, holds, passes, workers };
}

async function nextStart(source, disk, options = {}) {
  const next = start(source, { disk: structuredClone(disk), ...options });
  void next.µb.start();
  await next.time.runTo(60_000);
  return next;
}

const lists = CHOSEN.filter((key) => key !== "user-filters");

test("uBlock Origin that ends before a list arrives has every list at its next start", async (t) => {
  const source = await sources(t);
  if (!source) return;
  const first = start(source, { arrives: { easylist: { ms: 20_000 } } });
  void first.µb.start();
  await first.time.runTo(10_000);
  assert.equal(first.µb.readyToFilter, false);
  assert.deepEqual(Object.keys(first.disk), [], "nothing is saved while a list is loading");
  const next = await nextStart(source, first.disk);
  assert.deepEqual(next.network.active.toSorted(), lists.toSorted());
  assert.deepEqual(next.extended.active.toSorted(), lists.toSorted());
});

test("uBlock Origin that ends while it loads its lists again has every list at its next start", async (t) => {
  const source = await sources(t);
  if (!source) return;
  const arrives = {};
  const first = start(source, { arrives });
  void first.µb.start();
  await first.time.runTo(10_000);
  assert.deepEqual(Object.keys(first.disk).toSorted(), KEYS.toSorted(), "the complete engine is saved");
  arrives.easylist = { ms: 20_000 };
  void first.µb.removeCompiledFilterList("easylist");
  void first.µb.loadFilterLists();
  await first.time.runTo(20_000);
  const next = await nextStart(source, first.disk);
  assert.deepEqual(next.network.active.toSorted(), lists.toSorted());
});

test("a list that can't be loaded is noted, and later starts still use the saved engine", async (t) => {
  const source = await sources(t);
  if (!source) return;
  for (const problem of [{ ms: 30_000, error: "timed out" }, { fails: true }]) {
    const first = start(source, { arrives: { [CHOSEN[2]]: problem } });
    void first.µb.start();
    await first.time.runTo(29_000);
    if (problem.ms) assert.deepEqual(Object.keys(first.disk), [], "nothing is saved while uBlock Origin waits for the list");
    await first.time.runTo(60_000);
    assert.deepEqual(first.disk[KEYS[0]].builtFrom, { chosen: CHOSEN, missing: [CHOSEN[2]] });
    const next = await nextStart(source, first.disk);
    assert.equal(next.µb.usedSaved, true);
    assert.deepEqual(plain(next.network.active), ["easylist"]);
  }
});

test("one profile's unfinished start leaves the other profile's saved engine alone", async (t) => {
  const source = await sources(t);
  if (!source) return;
  const cut = start(source, { arrives: { easylist: { ms: 20_000 } } });
  const whole = start(source);
  void cut.µb.start();
  void whole.µb.start();
  await Promise.all([cut.time.runTo(10_000), whole.time.runTo(10_000)]);
  assert.equal((await nextStart(source, whole.disk)).µb.usedSaved, true);
  assert.deepEqual((await nextStart(source, cut.disk)).network.active.toSorted(), lists.toSorted());
});

test("a saved engine without a note of its lists is built again, and only once", async (t) => {
  const source = await sources(t);
  if (!source) return;
  const earlier = {
    [KEYS[0]]: { magic: 1, availableFilterLists: { easylist: { off: false } } },
    [KEYS[1]]: { active: ["easylist"] },
    [KEYS[2]]: { active: [] },
  };
  const next = await nextStart(source, earlier);
  assert.equal(next.µb.usedSaved, undefined);
  assert.deepEqual(next.network.active.toSorted(), lists.toSorted());
  assert.equal((await nextStart(source, next.disk)).µb.usedSaved, true);
});

test("an incomplete engine saved by an earlier version is replaced by a complete one at the first start after the update", async (t) => {
  const source = await sources(t);
  if (!source) return;
  const earlier = {
    [KEYS[0]]: { magic: 1, availableFilterLists: { easylist: { off: false } } },
    [KEYS[1]]: { active: ["easylist"] },
    [KEYS[2]]: { active: [] },
  };
  const next = await nextStart(source, earlier, { lastVersion: "1.77.4.45" });
  assert.equal(next.µb.usedSaved, undefined);
  assert.deepEqual(next.network.active.toSorted(), lists.toSorted());
  assert.deepEqual(next.disk[KEYS[0]].builtFrom, { chosen: CHOSEN, missing: [] });
  assert.deepEqual(next.disk[KEYS[2]].active.toSorted(), lists.toSorted());
  const later = await nextStart(source, next.disk);
  assert.equal(later.µb.usedSaved, true);
  assert.deepEqual(plain(later.network.active).toSorted(), lists.toSorted());
});

test("a saved engine is built again when other lists are chosen", async (t) => {
  const source = await sources(t);
  if (!source) return;
  const { disk } = await nextStart(source, {});
  assert.equal((await nextStart(source, disk, { chosen: CHOSEN.toReversed() })).µb.usedSaved, true);
  const next = await nextStart(source, disk, { chosen: ["easylist"] });
  assert.equal(next.µb.usedSaved, undefined);
  assert.deepEqual(plain(next.network.active), ["easylist"]);
});

test("a saved part that can't be read never becomes part of a new saved engine", async (t) => {
  const source = await sources(t);
  if (!source) return;
  const { disk } = await nextStart(source, {});
  disk[KEYS[1]] = { damaged: true };
  const first = start(source, { disk, catalogueMs: 20_000 });
  void first.µb.start();
  await first.time.runTo(10_000);
  assert.deepEqual(Object.keys(first.disk), [], "nothing is saved before the lists are loaded again");
  const next = await nextStart(source, first.disk);
  assert.deepEqual(next.extended.active.toSorted(), lists.toSorted());
});

test("an update saves no engine until the new lists are in it, even when it ends while one still compiles", async (t) => {
  const source = await sources(t);
  if (!source) return;
  const first = start(source, { compileMs: (text) => (text.includes("first") ? 15_000 : 8_000) });
  void first.µb.start();
  await first.time.runTo(10_000);
  first.saves.length = 0;
  first.update("easylist", "easylist, first update");
  await first.time.runTo(15_000);
  first.update("easylist", "easylist, second update");
  first.µb.assetObserver("after-assets-updated", { assetKeys: ["easylist"] });
  await first.time.runTo(22_000);
  assert.deepEqual([first.saves, Object.keys(first.disk)], [[], []], "the old engine is neither saved nor kept");
  await first.time.runTo(60_000);
  const updated = ["easylist, second update", CHOSEN[2]];
  assert.deepEqual(first.saves.map((active) => plain(active).toSorted()), [updated], "the new engine is saved once");
  first.µb.assetObserver("after-asset-updated", { assetKey: "a list nobody chose" });
  await first.time.runTo(70_000);
  assert.equal(first.saves.length, 2, "dropping an unused list leaves the engine current, so it's saved again");
  void first.µb.loadFilterLists();
  await first.time.runTo(80_000);
  assert.deepEqual(plain(first.network.active).toSorted(), updated, "the older compile never replaces the newer one");
});

test("a list that changes while it loads isn't saved without the change, and asking again then loads it before either caller is told", async (t) => {
  const source = await sources(t);
  if (!source) return;
  const arrives = {};
  const first = start(source, { arrives });
  void first.µb.start();
  await first.time.runTo(10_000);
  arrives[CHOSEN[2]] = { ms: 5_000 };
  void first.µb.removeCompiledFilterList(CHOSEN[2]);
  const told = [];
  const load = () => void first.µb.loadFilterLists().then(() => told.push(plain(first.network.active).toSorted()));
  load();
  await first.time.runTo(11_000);
  first.update("easylist", "easylist, updated");
  await first.time.runTo(20_000);
  assert.deepEqual([told, Object.keys(first.disk)], [[lists.toSorted()], []], "an engine without the update isn't saved");
  void first.µb.removeCompiledFilterList(CHOSEN[2]);
  load();
  await first.time.runTo(21_000);
  first.update("easylist", "easylist, updated again");
  load();
  await first.time.runTo(60_000);
  const updated = ["easylist, updated again", CHOSEN[2]];
  assert.deepEqual(told.slice(1), [updated, updated]);
  first.saves.length = 0;
  for (const at of [61_000, 62_000]) {
    void first.µb.removeCompiledFilterList(CHOSEN[2]);
    load();
    await first.time.runTo(at);
  }
  await first.time.runTo(90_000);
  assert.deepEqual(first.saves.map((active) => plain(active).toSorted()), [updated], "only the finished engine is saved");
});

test("after a start the old engine filters until a worker has built the new one, and a rule added meanwhile is in it", async (t) => {
  const source = await sources(t);
  if (!source) return;
  const first = start(source, { builder: { ms: 2_000 } });
  void first.µb.start();
  await first.time.runTo(10_000);
  first.saves.length = 0;
  first.update("easylist", "easylist, updated");
  let told;
  void first.µb.loadFilterLists().then(() => {
    told = plain(first.network.active).toSorted();
  });
  await first.time.runTo(15_000);
  assert.deepEqual(plain(first.network.active).toSorted(), lists.toSorted());
  void first.µb.appendUserFilters("example.com##.ad");
  await first.time.runTo(15_001);
  assert.ok(first.network.active.includes("example.com##.ad"), "the rule works at once");
  await first.time.runTo(60_000);
  const updated = ["easylist, updated", "example.com##.ad", CHOSEN[2]];
  assert.deepEqual([plain(first.network.active).toSorted(), told], [updated, updated]);
  assert.deepEqual(first.saves.map((active) => [plain(active).toSorted(), active.text]), [[updated, "from the worker"]]);
  assert.deepEqual([first.holds.depth, first.holds.longest, first.workers.size], [0, 0, 0]);
});

test("a worker that dies, never answers or builds a damaged engine leaves the lists to be loaded in place", async (t) => {
  const source = await sources(t);
  if (!source) return;
  for (const fails of ["dies", "silent", "damaged"]) {
    const first = start(source, { builder: { fails } });
    void first.µb.start();
    await first.time.runTo(10_000);
    first.update("easylist", "easylist, updated");
    void first.µb.loadFilterLists();
    await first.time.runTo(120_000);
    const updated = ["easylist, updated", CHOSEN[2]];
    assert.deepEqual([plain(first.network.active).toSorted(), first.disk[KEYS[2]].active.toSorted()], [updated, updated], fails);
    assert.deepEqual([first.holds.depth, first.workers.size], [0, 0], fails);
  }
});

test("asking again for a load that's running starts another only when something it reads has changed", async (t) => {
  const source = await sources(t);
  if (!source) return;
  const rule = "example.com##.ad";
  const changes = {
    nothing: () => {},
    "chosen lists": ({ µb }) => void µb.selectedFilterLists.push("easyprivacy"),
    "imported lists": ({ µb }) => void (µb.userSettings.importedLists = [CHOSEN[2]]),
    "a cosmetic setting": ({ µb }) => void (µb.userSettings.ignoreGenericCosmeticFilters = true),
    "in-memory filters": ({ µb }) => void µb.inMemoryFilters.push(rule),
    "My filters": ({ µb }) => µb.saveUserFilters(rule),
    "an updated list": ({ update }) => update("easylist", "easylist, updated"),
    "the catalogue": ({ µb }) => µb.assetObserver("after-asset-updated", { assetKey: "assets.json", content: "{}" }),
  };
  const added = { "chosen lists": "easyprivacy", "in-memory filters": rule, "My filters": rule, "an updated list": "easylist, updated" };
  for (const [what, change] of Object.entries(changes)) {
    const arrives = {};
    const first = start(source, { arrives });
    void first.µb.start();
    await first.time.runTo(10_000);
    arrives[CHOSEN[2]] = { ms: 5_000 };
    void first.µb.removeCompiledFilterList(CHOSEN[2]);
    first.passes.count = 0;
    const told = [];
    const load = () => void first.µb.loadFilterLists().then(() => told.push(plain(first.network.active)));
    load();
    await first.time.runTo(11_000);
    void change(first);
    for (const at of [11_400, 11_800, 12_200]) {
      await first.time.runTo(at);
      load();
    }
    await first.time.runTo(60_000);
    assert.equal(first.passes.count, what === "nothing" ? 1 : 2, what);
    assert.equal(told.length, 4, what);
    if (added[what]) assert.ok(told.every((active) => active.includes(added[what])), what);
  }
});

test("My filters that are being stored when a load starts are in the engine once their own load is done", async (t) => {
  const source = await sources(t);
  if (!source) return;
  const arrives = {};
  const first = start(source, { arrives, storeMs: (text) => (text === "example.com##.ad" ? 2_000 : 0) });
  void first.µb.start();
  await first.time.runTo(10_000);
  first.update("user-filters", "example.com##.old");
  arrives[CHOSEN[2]] = { ms: 5_000 };
  void first.µb.removeCompiledFilterList(CHOSEN[2]);
  let told;
  void first.µb.saveUserFilters("example.com##.ad").then(() => first.µb.loadFilterLists()).then(() => (told = plain(first.network.active).toSorted()));
  await first.time.runTo(10_001);
  void first.µb.loadFilterLists();
  await first.time.runTo(60_000);
  assert.deepEqual(told, [...lists, "example.com##.ad"].toSorted());
});

test("a compile that's stored after a newer update overtook it doesn't stay", async (t) => {
  const source = await sources(t);
  if (!source) return;
  const first = start(source, { compileMs: (text) => (text.includes("second") ? Infinity : 0), storeMs: (text) => (text.includes("first") ? 5_000 : 0) });
  void first.µb.start();
  await first.time.runTo(10_000);
  first.update("easylist", "easylist, first update");
  await first.time.runTo(12_000);
  first.update("easylist", "easylist, second update");
  await first.time.runTo(30_000);
  assert.equal(first.compiled["compiled/easylist"], undefined);
});

test("a load that fails after it emptied the engine is tried once more before held requests go", async (t) => {
  const source = await sources(t);
  if (!source) return;
  for (const failures of [1, 2]) {
    const arrives = {};
    const first = start(source, { arrives, builder: { fails: "dies" } });
    void first.µb.start();
    await first.time.runTo(10_000);
    arrives[CHOSEN[2]] = { ms: 5_000 };
    void first.µb.removeCompiledFilterList(CHOSEN[2]);
    first.µb.inMemoryFilters.push("||memory.example^");
    const apply = first.µb.applyCompiledFilters;
    let left = failures;
    first.µb.applyCompiledFilters = (content) => {
      if (content.includes("memory") && left-- > 0) throw new Error("can't be applied");
      apply(content);
    };
    first.passes.count = 0;
    let failed = false;
    first.µb.loadFilterLists().catch(() => (failed = true));
    await first.time.runTo(14_000);
    assert.equal(first.holds.depth, 1, "requests wait while the engine is empty");
    await first.time.runTo(60_000);
    assert.deepEqual([first.passes.count, failed, first.holds.depth], [2, failures === 2, 0]);
    if (failures === 1) assert.deepEqual(plain(first.network.active).toSorted(), [...lists, "||memory.example^"].toSorted());
  }
});

test("a load in place that fails after a silent worker isn't handed to a worker again while requests wait", async (t) => {
  const source = await sources(t);
  if (!source) return;
  const first = start(source, { builder: { fails: "silent" } });
  void first.µb.start();
  await first.time.runTo(10_000);
  first.µb.inMemoryFilters.push("||memory.example^");
  const apply = first.µb.applyCompiledFilters;
  let left = 1;
  first.µb.applyCompiledFilters = (content) => {
    if (content.includes("memory") && left-- > 0) throw new Error("can't be applied");
    apply(content);
  };
  void first.µb.loadFilterLists();
  await first.time.runTo(200_000);
  assert.deepEqual(plain(first.network.active).toSorted(), [...lists, "||memory.example^"].toSorted());
  assert.deepEqual([first.holds.longest, first.holds.depth, first.workers.size], [0, 0, 0]);
});
