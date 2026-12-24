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
      return { storage: read("storage.js"), start: read("start.js") };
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

function method(source, name) {
  const at = source.indexOf(`\nµb.${name} = async function(`);
  assert.notEqual(at, -1, `storage.js has ${name}`);
  return source.slice(at, source.indexOf("\n};\n", at) + 4);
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

function start(source, { disk = {}, stored = { "user-filters": "" }, outage = false, chosen = CHOSEN, arrives = {}, catalogueMs = 0, version = "1.77.4.52", lastVersion = version } = {}) {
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
      this.active = saved.active.slice();
      this.collected = saved.active.slice();
      return true;
    },
  });
  const network = engine();
  const extended = engine();
  const µb = {
    hiddenSettings: { selfieDelayInSeconds: 3 },
    systemSettings: { compiledMagic: 1, selfieMagic: 1 },
    userFiltersPath: "user-filters",
    compiledFormatChanged: false,
    badLists: new Map(),
    isTrustedList: () => true,
    extractFilterListMetadata() {},
    compileFilters: (text) => `1\n${text}`,
    removeCompiledFilterList: (key) => context.io.remove(new RegExp(`^compiled/${key}$`)),
    userSettings: {},
    inMemoryFilters: [],
    availableFilterLists: {},
    selectedFilterLists: chosen.slice(),
    selfieIsInvalid: false,
    readyToFilter: false,
    loadRedirectResources: async () => true,
    getAvailableLists: () => later(catalogueMs, Object.fromEntries(µb.selectedFilterLists.map((key) => [key, { off: false }]))),
    listCompiled(assetKey) {
      const { ms = 0, error, fails } = arrives[assetKey] ?? {};
      return later(ms).then(() => {
        if (fails) throw new Error("can't be compiled");
        return error ? { assetKey, content: "", error } : { assetKey, content: assetKey };
      });
    },
    applyCompiledFilters(compiled) {
      if (compiled === "") return;
      const content = compiled.replace(/^1\n/, "");
      network.fromCompiled(content);
      extended.fromCompiled(content);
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
    Promise,
    µb,
    vAPI: {
      alarms: { clear() {}, create() {} },
      app: { version, intFromVersion: (text) => text.split(".").reduce((sum, part) => sum * 1000 + Number(part), 0) },
      defer,
      Net: { canSuspend: () => false },
      net: { unsuspend() {} },
      storage: { set() {} },
    },
    io: {
      get: async (assetKey) => ({ assetKey, content: stored[assetKey] }),
      put: async (assetKey, content) => {
        stored[assetKey] = content;
        return { assetKey, content };
      },
      toCache: async (key, value) => {
        if (!outage) disk[key] = plain(value);
      },
      fromCache: async (key) => (disk[key] === undefined ? "" : vm.runInContext(`(${JSON.stringify(disk[key])})`, context)),
      remove: (pattern) => {
        if (outage) return;
        for (const key of Object.keys(disk)) if (pattern.test(key)) delete disk[key];
      },
    },
    staticNetFilteringEngine: network,
    staticExtFilteringEngine: extended,
    cosmeticFilteringEngine: { acceptedCount: 0, discardedCount: 0 },
    redirectEngine: { freeze() {}, invalidateResourcesSelfie() {} },
    staticFilteringReverseLookup: { resetLists() {} },
    logger: { writeOne() {} },
    ubolog() {},
    broadcast() {},
    filteringBehaviorChanged() {},
  });
  const functions = `let lastVersionInt = 0, thisVersionInt = 0;
  const ardiaCleanupGate = Promise.resolve();
  ${["getCompiledFilterList", "saveUserFilters", "loadUserFilters", "appendUserFilters"].map((name) => method(source.storage, name)).join("\n")}
  const compiledFromStorage = µb.getCompiledFilterList;
  µb.getCompiledFilterList = (key) => key === µb.userFiltersPath ? compiledFromStorage.call(µb, key) : µb.listCompiled(key);
  ${versionCheck(source.start)}
  µb.start = async () => {
    await onVersionReady(${JSON.stringify(lastVersion)});
    if (await µb.selfieManager.load() !== true) await µb.loadFilterLists();
    else µb.usedSaved = true;
    µb.readyToFilter = true;
  };`;
  vm.runInContext(`${block(source.storage, "const loadedListKeys = [];")}\n${block(source.storage, "µb.selfieManager = { load, create, destroy };")}\n${functions}`, context);
  return { µb, disk, stored, network, extended, time };
}

async function nextStart(source, disk, { stored, ...options } = {}) {
  const next = start(source, { disk: structuredClone(disk), stored: structuredClone(stored), ...options });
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
    assert.deepEqual(first.disk[KEYS[0]].builtFrom, { chosen: CHOSEN, missing: [CHOSEN[2]], userFilters: "" });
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

test("a saved engine without a note of its lists and My filters is built again, and only once", async (t) => {
  const source = await sources(t);
  if (!source) return;
  for (const note of [{}, { builtFrom: { chosen: CHOSEN, missing: [] } }]) {
    const earlier = {
      [KEYS[0]]: { magic: 1, availableFilterLists: { easylist: { off: false } }, ...note },
      [KEYS[1]]: { active: ["easylist"] },
      [KEYS[2]]: { active: [] },
    };
    const next = await nextStart(source, earlier);
    assert.equal(next.µb.usedSaved, undefined);
    assert.deepEqual(next.network.active.toSorted(), lists.toSorted());
    assert.equal((await nextStart(source, next.disk)).µb.usedSaved, true);
  }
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
  assert.deepEqual(next.disk[KEYS[0]].builtFrom, { chosen: CHOSEN, missing: [], userFilters: "" });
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

const OLD = "news.com##.old";
const NEW = "news.com##.new";

async function runningWith(source, text) {
  const first = await nextStart(source, {}, { stored: { "user-filters": text } });
  assert.ok(first.network.active.includes(text));
  return first;
}

test("My filters saved just before uBlock Origin ends apply at its next start", async (t) => {
  const source = await sources(t);
  if (!source) return;
  const { disk } = await runningWith(source, OLD);
  const stored = { "user-filters": NEW };
  const next = await nextStart(source, disk, { stored });
  assert.deepEqual(next.network.active.toSorted(), [...lists, NEW].toSorted());
  assert.equal((await nextStart(source, next.disk, { stored })).µb.usedSaved, true);
  const off = await nextStart(source, disk, { chosen: lists });
  assert.equal((await nextStart(source, off.disk, { chosen: lists, stored })).µb.usedSaved, true, "text that isn't in use doesn't matter");
});

test("My filters saved while IndexedDB is unavailable still apply once its older records are back", async (t) => {
  const source = await sources(t);
  if (!source) return;
  const before = await runningWith(source, OLD);
  before.disk["compiled/user-filters"] = `1\n${OLD}`;
  const during = await nextStart(source, before.disk, { stored: before.stored, outage: true });
  await during.µb.saveUserFilters(NEW);
  void during.µb.loadFilterLists();
  await during.time.runTo(120_000);
  assert.deepEqual(during.disk, before.disk, "IndexedDB keeps the older records");
  const next = await nextStart(source, during.disk, { stored: during.stored });
  assert.deepEqual(next.network.active.toSorted(), [...lists, NEW].toSorted());
});

test("a Hide Element rule keeps the next start fast, unless My filters had changed underneath it", async (t) => {
  const source = await sources(t);
  if (!source) return;
  for (const changed of [false, true]) {
    const first = await runningWith(source, OLD);
    if (changed) await first.µb.saveUserFilters("news.com##.edited");
    const note = first.µb.ardiaBuiltFrom;
    await first.µb.appendUserFilters(NEW, {});
    assert.equal(note.userFilters, OLD, "a snapshot being written keeps the text it was built from");
    await first.time.runTo(120_000);
    const text = `${changed ? "news.com##.edited" : OLD}\n${NEW}`;
    assert.equal(first.stored["user-filters"], text);
    const next = await nextStart(source, first.disk, { stored: first.stored });
    assert.equal(next.µb.usedSaved, changed ? undefined : true);
    assert.deepEqual(plain(next.network.active).toSorted(), [...lists, ...(changed ? [text] : [OLD, NEW])].toSorted());
  }
});

test("a Hide Element rule undone while the lists load again is gone, at the next start too", async (t) => {
  const source = await sources(t);
  if (!source) return;
  const arrives = {};
  const first = start(source, { arrives, stored: { "user-filters": OLD } });
  let reloads = 0;
  first.µb.loadRedirectResources = async () => {
    reloads++;
  };
  void first.µb.start();
  await first.time.runTo(10_000);
  reloads = 0;
  arrives.easylist = { ms: 10_000 };
  const running = first.µb.loadFilterLists();
  await first.time.runTo(11_000);
  assert.equal(first.µb.loadFilterLists(), running, "a call with nothing changed shares the running reload");
  await first.µb.appendUserFilters(NEW, {});
  await first.µb.saveUserFilters(OLD);
  const undone = first.µb.loadFilterLists();
  assert.equal(first.µb.loadFilterLists(), undone, "calls during one reload share the next one");
  let finished = false;
  void undone.then(() => {
    finished = true;
  });
  await first.time.runTo(25_000);
  assert.equal(finished, false, "the undo waits for a reload that reads it");
  assert.deepEqual(Object.keys(first.disk), [], "the engine that still has the rule is never saved");
  await first.time.runTo(60_000);
  assert.equal(finished, true);
  assert.equal(reloads, 2);
  assert.deepEqual(plain(first.extended.active).toSorted(), [...lists, OLD].toSorted());
  const next = await nextStart(source, first.disk, { stored: first.stored });
  assert.equal(next.µb.usedSaved, true);
  assert.deepEqual(plain(next.extended.active).toSorted(), [...lists, OLD].toSorted());
  void first.µb.loadFilterLists();
  await first.time.runTo(61_000);
  await first.µb.appendUserFilters(NEW, {});
  await first.time.runTo(90_000);
  assert.deepEqual(Object.keys(first.disk).toSorted(), KEYS.toSorted());
  await first.µb.saveUserFilters(OLD);
  const cut = await nextStart(source, first.disk, { stored: first.stored });
  assert.deepEqual(plain(cut.extended.active).toSorted(), [...lists, OLD].toSorted(), "an undo just before uBlock Origin ends holds too");
});

test("a reload asked for while another runs applies every later change, also after one that failed", async (t) => {
  const source = await sources(t);
  if (!source) return;
  const arrives = {};
  const { µb, time, extended } = start(source, { arrives, stored: { "user-filters": OLD } });
  void µb.start();
  await time.runTo(10_000);
  arrives.easylist = { ms: 10_000 };
  const settlesWith = async (change, expected) => {
    void µb.loadFilterLists();
    await time.runTo(time.now() + 1_000);
    await change();
    void µb.loadFilterLists();
    await time.runTo(time.now() + 40_000);
    assert.deepEqual(plain(extended.active).toSorted(), expected.toSorted());
  };
  const undo = async () => {
    await µb.appendUserFilters(NEW, {});
    await µb.saveUserFilters(OLD);
  };
  await settlesWith(undo, [...lists, OLD]);
  await settlesWith(undo, [...lists, OLD]);
  await settlesWith(() => (µb.selectedFilterLists = ["user-filters", "easylist"]), ["easylist", OLD]);
  const { loadRedirectResources } = µb;
  µb.loadRedirectResources = async () => {
    throw new Error("can't be read");
  };
  await assert.rejects(µb.loadFilterLists(), /can't be read/);
  µb.loadRedirectResources = loadRedirectResources;
  await settlesWith(undo, ["easylist", OLD]);
});
