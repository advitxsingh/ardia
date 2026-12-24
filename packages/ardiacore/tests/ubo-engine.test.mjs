import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { registerHooks } from "node:module";
import { after, test } from "node:test";

import { OfflineError, patchedUblock } from "../../../scripts/lib/ublock-pinned.mjs";

const UBO_SCRIPT = new URL("../../../crates/ardia-app/resources/ubo.sh", import.meta.url);
const ENV = ["chromium", "ipaddress", "native_css_has", "ublock", "webext"];
const LISTS = { "ublock-filters": "assets/ublock/filters.min.txt", easylist: "assets/thirdparties/easylist/easylist.txt" };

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
  });
  return packaged;
}

let opened;

async function ublock(t) {
  opened ??= patchedUblock(UBO_SCRIPT).then(async ({ ext, remove }) => {
    after(remove);
    const packaged = standInForThePage(ext);
    const load = (name) => import(packaged(`js/${name}.js`).href);
    await load("storage");
    const { default: µb } = await load("background");
    const raw = Object.entries(LISTS).map(([assetKey, path]) => [readFileSync(packaged(path), "utf8"), { assetKey, trustedSource: true }]);
    return { ext, load, µb, raw, compiled: raw.map((list) => µb.compileFilters(...list)) };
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
