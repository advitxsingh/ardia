import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { registerHooks } from "node:module";
import { after, test } from "node:test";
import { isDeepStrictEqual } from "node:util";
import { Worker as Thread } from "node:worker_threads";

import { OfflineError, patchedUblock } from "../../../scripts/lib/ublock-pinned.mjs";

const UBO_SCRIPT = new URL("../../../crates/ardia-app/resources/ubo.sh", import.meta.url);
const ENV = ["chromium", "ipaddress", "native_css_has", "ublock", "webext"];
const LISTS = { "ublock-filters": "assets/ublock/filters.min.txt", easylist: "assets/thirdparties/easylist/easylist.txt" };

const OPTIONS = { compress: true, compressThreshold: 65_536 };

const THREAD = `
const { readFileSync } = require("node:fs");
const { registerHooks } = require("node:module");
const { parentPort, workerData } = require("node:worker_threads");
const packaged = (path) => new URL(path.replace(/^[/]/, ""), workerData);
registerHooks({ resolve: (name, context, next) => next(name.startsWith("/js/") ? packaged(name).href : name, context) });
globalThis.self = globalThis;
globalThis.fetch = async (path) => new Response(readFileSync(packaged(path)));
globalThis.postMessage = (message) => parentPort.postMessage(message);
import(packaged("js/ardia-engine-worker.js").href).then(() => parentPort.on("message", (data) => self.onmessage({ data })));
`;

const inert = (known = {}) =>
  new Proxy(function () {}, {
    get: (_, key) => (Object.hasOwn(known, key) ? known[key] : key === "then" ? undefined : key === Symbol.toPrimitive ? () => "" : inert()),
    apply: () => inert(),
    construct: () => inert(),
  });

function standInForThePage(ext) {
  const packaged = (path) => new URL(path.replace(/^\//, ""), ext);
  registerHooks({ resolve: (name, context, next) => next(name.startsWith("/js/") ? packaged(name).href : name, context) });
  Object.assign(globalThis, {
    self: globalThis,
    window: globalThis,
    Element: class {},
    XPathResult: {},
    BroadcastChannel: class {
      postMessage() {}
    },
    chrome: inert(),
    browser: inert({ webRequest: {} }),
    document: inert({ title: "uBlock Origin Background Page" }),
    fetch: async (path) => new Response(readFileSync(packaged(path))),
    scheduler: { postTask: (run) => new Promise((done) => setImmediate(() => done(run()))) },
    vAPI: inert({ localStorage: { getItem: () => null, setItem() {} }, webextFlavor: { env: ENV, soup: new Set(ENV) } }),
    Worker: class {
      constructor() {
        this.thread = new Thread(THREAD, { eval: true, workerData: ext.href });
        this.thread.on("message", (data) => this.onmessage({ data }));
        this.thread.on("error", (error) => this.onerror(error));
      }
      postMessage(message) {
        this.thread.postMessage(message);
      }
      terminate() {
        void this.thread.terminate();
      }
    },
  });
  return packaged;
}

let opened;
after(async () => (await opened?.catch(() => {}))?.remove());

async function ublock(t) {
  opened ??= patchedUblock(UBO_SCRIPT).then(async ({ ext, remove }) => {
    const packaged = standInForThePage(ext);
    const load = (name) => import(packaged(`js/${name}.js`).href);
    await load("storage");
    const { default: µb } = await load("background");
    const raw = Object.entries(LISTS).map(([assetKey, path]) => [readFileSync(packaged(path), "utf8"), { assetKey, trustedSource: true }]);
    return { remove, load, µb, raw, compiled: raw.map((list) => µb.compileFilters(...list)) };
  });
  try {
    return await opened;
  } catch (error) {
    if (!(error instanceof OfflineError)) throw error;
    return t.skip(error.message);
  }
}

test("lists compiled in slices, several at a time, give the same text as lists compiled in one go", { timeout: 120_000 }, async (t) => {
  const page = await ublock(t);
  if (!page) return;
  assert.ok(page.compiled.every((text) => text.length > 1_000_000));
  const sliced = await Promise.all(page.raw.map((list) => page.µb.ardiaCompileInSlices(...list)));
  assert.ok(sliced.every((text, i) => text === page.compiled[i]));
});

test("an engine built and saved in the worker matches the one made in place", { timeout: 120_000 }, async (t) => {
  const page = await ublock(t);
  if (!page) return;
  const { load, µb, compiled } = page;
  const [{ default: network }, { default: extended }, { openArdiaWorker }, { serialize }] = await Promise.all(
    ["static-net-filtering", "static-ext-filtering", "ardia-engine", "s14e-serializer"].map(load),
  );
  network.reset();
  extended.reset();
  const total = (name) => network[name] + extended[name];
  const counts = compiled.map((text) => {
    const before = [total("acceptedCount"), total("discardedCount")];
    µb.applyCompiledFilters(text, false);
    const entryCount = total("acceptedCount") - before[0];
    return { entryCount, entryUsedCount: entryCount - (total("discardedCount") - before[1]) };
  });
  network.freeze();
  extended.freeze();
  const here = { network: network.toSelfie(), extended: extended.toSelfie() };

  const worker = openArdiaWorker();
  t.after(worker.close);
  for (const [i, content] of compiled.entries()) assert.deepEqual(await worker.ask("apply", { content, options: µb.ardiaCosmeticOptions(false) }), counts[i]);
  const { hints, ...there } = await worker.ask("finish");
  assert.ok(hints["SNFE.origHNTrieContainer.trieDetails"]);
  assert.ok(isDeepStrictEqual(there, here), "both ways of building give the same engine");
  const saved = await worker.ask("save", { options: OPTIONS });
  assert.ok(saved.texts.network === serialize(here.network, OPTIONS) && saved.texts.extended === serialize(here.extended, OPTIONS), "both ways of saving give the same text");
  assert.equal((await extended.fromSelfie(there.extended)) && network.fromSelfie(there.network), true);
});
