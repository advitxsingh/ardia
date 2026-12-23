import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { describe, test } from "node:test";
import { fileURLToPath } from "node:url";
import vm from "node:vm";

const ROOT = fileURLToPath(new URL("../", import.meta.url));
const NATIVE_SOURCE = "apps/iphone/ArdiaRuntime/Sources/ArdiaRuntime/NightShade.swift";
const ANDROID_SOURCE = "packages/phone/android/src/main/assets/ardia-browser/night-shade.js";
const KEEP = "data-ardia-night-shade-keep";
const BEHIND = "--ardia-night-shade-behind";
const STYLE_ID = "ardia-night-shade";
const WHITE = "rgb(255, 255, 255)";
const DARK = "rgb(17, 17, 17)";
const TRANSPARENT = "rgba(0, 0, 0, 0)";

function pageScript(path) {
  const swift = readFileSync(`${ROOT}${path}`, "utf8");
  const literal = /#"""\n([\s\S]*?)\n\s*"""#/.exec(swift);
  assert.ok(literal, `${path} holds the page script as a raw multi-line string`);
  return literal[1];
}

function bake(source, placeholder, state) {
  return source.replace(placeholder, JSON.stringify(state ?? null));
}

const rectOf = (left, top, width, height) => ({ left, top, width, height, right: left + width, bottom: top + height });
const within = (element) => [element, ...element.children.flatMap(within)];

class FakeElement {
  constructor(tagName) {
    this.tagName = tagName.toUpperCase();
    this.id = "";
    this.textContent = "";
    this.children = [];
    this.parentNode = null;
    this.sheet = null;
    this.background = null;
    this.disabled = false;
    this.rect = rectOf(0, 0, 0, 0);
    this.texts = [];
    this.marks = new Set();
    this.look = {};
    this.writes = 0;
    const values = new Map();
    const write = (change) => { this.writes += 1; change(); };
    this.style = {
      getPropertyValue: (name) => values.get(name) ?? "",
      setProperty: (name, value) => write(() => values.set(name, value)),
      removeProperty: (name) => write(() => values.delete(name)),
    };
  }

  get parentElement() {
    return this.parentNode;
  }

  get offsetWidth() {
    return this.rect.width;
  }

  getBoundingClientRect() {
    return this.rect;
  }

  matches(selector) {
    return selector.split(",").some((part) => part === "*" || part === this.tagName.toLowerCase() || this.marks.has(part.slice(1, -1)));
  }

  querySelectorAll(selector) {
    return within(this).slice(1).filter((element) => element.matches(selector));
  }

  closest(selector) {
    return this.matches(selector) ? this : this.parentNode?.closest(selector) ?? null;
  }

  toggleAttribute(name, on) {
    if (this.marks.has(name) === on) return;
    this.writes += 1;
    if (on) this.marks.add(name);
    else this.marks.delete(name);
  }

  removeAttribute(name) {
    this.toggleAttribute(name, false);
  }

  appendChild(child) {
    child.remove();
    child.parentNode = this;
    this.children.push(child);
    return child;
  }

  remove() {
    if (!this.parentNode) return;
    this.parentNode.children = this.parentNode.children.filter((child) => child !== this);
    this.parentNode = null;
  }
}

function find(element, id) {
  if (element.id === id) return element;
  for (const child of element.children) {
    const found = find(child, id);
    if (found) return found;
  }
  return null;
}

function createPage({ host, prefersDark = true, handlerName, inlineBackground = TRANSPARENT }) {
  const root = new FakeElement("html");
  const page = {
    root,
    head: null,
    body: null,
    readyState: "loading",
    posted: [],
    pendingAnswers: [],
    observers: [],
    watched: new Set(),
    settle() {},
    listeners: { document: [], window: [] },
  };

  const backgroundOf = (element) => {
    if (element === page.body) return inlineBackground;
    if (element !== root) return TRANSPARENT;
    if (find(root, STYLE_ID)) return WHITE;
    return TRANSPARENT;
  };

  const receive = (name, sent) => {
    const body = JSON.parse(JSON.stringify(sent));
    page.posted.push({ name, body });
    if (name !== handlerName || body.type !== "nightShade") return Promise.resolve(true);
    return new Promise((resolve) => page.pendingAnswers.push(resolve));
  };

  const addListener = (target) => (type, listener, capture) => {
    page.listeners[target].push({ type, listener, capture: capture === true });
  };

  const document = {
    get readyState() {
      return page.readyState;
    },
    documentElement: root,
    get head() {
      return page.head;
    },
    get body() {
      return page.body;
    },
    getElementById: (id) => find(root, id),
    createElement: (tagName) => new FakeElement(tagName),
    querySelectorAll: (selector) => within(root).filter((element) => element.matches(selector)),
    createTreeWalker: (box) => {
      const nodes = within(box).flatMap((element) => element.texts.map((rect) => ({ data: "Text", parentElement: element, rect })));
      return { currentNode: null, nextNode() { return (this.currentNode = nodes.shift() ?? null); } };
    },
    createRange: () => ({ selectNodeContents(node) { this.node = node; }, getClientRects() { return [this.node.rect]; } }),
    addEventListener: addListener("document"),
  };

  class FakeObserver {
    constructor(callback) {
      this.callback = callback;
      this.active = false;
      page.observers.push(this);
    }

    observe() {
      this.active = true;
    }

    disconnect() {
      this.active = false;
    }
  }

  class FakeIntersectionObserver {
    constructor(callback) {
      const last = new Map();
      page.deliver = (target) => callback([{ target, isIntersecting: true }]);
      page.settle = () => {
        const entries = [...page.watched].map((target) => ({ target, isIntersecting: within(root).includes(target) && target.rect.width > 0 }));
        const changed = entries.filter(({ target, isIntersecting }) => last.get(target) !== isIntersecting);
        for (const { target, isIntersecting } of changed) last.set(target, isIntersecting);
        if (changed.length) callback(changed);
      };
      this.last = last;
    }

    observe(target) {
      page.watched.add(target);
    }

    unobserve(target) {
      page.watched.delete(target);
      this.last.delete(target);
    }

    disconnect() {
      page.watched.clear();
      this.last.clear();
    }
  }

  const sandbox = {
    IntersectionObserver: FakeIntersectionObserver,
    NodeFilter: { SHOW_TEXT: 4 },
    Element: FakeElement,
    document,
    location: { hostname: host },
    getComputedStyle: (element, part) => part ? { content: "none", ...element.look[part] } : {
      colorScheme: "", backgroundColor: backgroundOf(element), filter: "invert(1)", display: "block", position: "static", ...element.look,
      getPropertyValue: () => element.parentNode?.closest(`[${KEEP}]`) ? "none" : "invert(1)",
    },
    matchMedia: () => ({ matches: prefersDark, addEventListener() {} }),
    addEventListener: addListener("window"),
    MutationObserver: FakeObserver,
    webkit: {
      messageHandlers: new Proxy({}, { get: (_, name) => ({ postMessage: (body) => receive(String(name), body) }) }),
    },
  };
  sandbox.window = sandbox;
  page.context = vm.createContext(sandbox);

  const mutate = () => {
    for (const observer of page.observers.filter((candidate) => candidate.active)) observer.callback([], observer);
  };
  const dispatch = (target, type, event, onlyCapturing = false) => {
    const entries = page.listeners[target].filter((entry) => entry.type === type && (!onlyCapturing || entry.capture));
    for (const entry of entries) entry.listener(event);
  };

  return Object.assign(page, {
    run(source) {
      vm.runInContext(source, page.context);
    },
    startHead() {
      page.head = root.appendChild(new FakeElement("head"));
      mutate();
    },
    startBody() {
      page.body = root.appendChild(new FakeElement("body"));
      mutate();
    },
    domContentLoaded() {
      page.readyState = "interactive";
      dispatch("document", "DOMContentLoaded", {});
    },
    loadEvent() {
      page.readyState = "complete";
      dispatch("window", "load", {});
    },
    resized() {
      dispatch("window", "resize", {});
    },
    changed(record) {
      for (const observer of page.observers.filter((candidate) => candidate.active)) observer.callback([{ addedNodes: [], ...record }], observer);
    },
    writes: () => within(root).reduce((total, element) => total + element.writes, 0),
    pictureLoaded(target) {
      dispatch("document", "load", { target }, true);
    },
    answerNative(answer) {
      for (const resolve of page.pendingAnswers.splice(0)) resolve(answer);
    },
    isShaded: () => find(root, STYLE_ID) !== null,
    asked: () => page.posted.filter((message) => message.body.type === "nightShade").length,
    reports: () => page.posted.filter((message) => message.body.type !== "nightShade").map((message) => message.body),
    async flush() {
      await new Promise((resolve) => setImmediate(resolve));
    },
  });
}

function nativePage({ start, host = "light.example", ...options }) {
  const page = createPage({ host, handlerName: "ardiaNightShade", ...options });
  page.run(bake(pageScript(NATIVE_SOURCE), "__ARDIA_NIGHT_SHADE_START__", start));
  return page;
}

describe("the native iPhone app's Night Shade script", () => {
  const light = { host: "light.example", mode: "always", knownDark: false };

  test("shades a page before its first paint without waiting for native to answer", async () => {
    const page = nativePage({ start: light });
    assert.equal(page.isShaded(), true, "shaded at document start");
    page.startHead();
    page.startBody();
    await page.flush();
    assert.equal(page.isShaded(), true, "still shaded when the body can first paint");
    assert.equal(page.asked(), 0, "the mode was given, so native was not asked");
  });

  test("keeps the shade on a page that measures light and tells native", async () => {
    const page = nativePage({ start: light, inlineBackground: WHITE });
    page.startHead();
    page.startBody();
    page.domContentLoaded();
    await page.flush();
    assert.equal(page.isShaded(), true);
    assert.deepEqual(page.reports().at(-1), { type: "nightShadeState", active: true, dark: false });
  });

  test("lifts the shade from a page that turns out to have its own dark look", async () => {
    const page = nativePage({ start: light, inlineBackground: DARK });
    page.startHead();
    page.startBody();
    page.domContentLoaded();
    await page.flush();
    assert.equal(page.isShaded(), false);
    assert.deepEqual(page.reports().at(-1), { type: "nightShadeState", active: false, dark: true });
  });

  test("leaves a site it knows is dark alone", async () => {
    const page = nativePage({ start: { ...light, knownDark: true }, inlineBackground: DARK });
    page.startHead();
    page.startBody();
    assert.equal(page.isShaded(), false);
    page.domContentLoaded();
    await page.flush();
    assert.equal(page.isShaded(), false);
  });

  test("never shades a site that is off", async () => {
    const page = nativePage({ start: { ...light, mode: "disabled" }, inlineBackground: WHITE });
    page.startHead();
    page.startBody();
    page.domContentLoaded();
    await page.flush();
    assert.equal(page.isShaded(), false);
  });

  test("in automatic mode shades only when the system is dark", () => {
    const automatic = { ...light, mode: "automatic" };
    assert.equal(nativePage({ start: automatic, prefersDark: true }).isShaded(), true);
    assert.equal(nativePage({ start: automatic, prefersDark: false }).isShaded(), false);
  });

  test("does not trust a start state that was baked for another host", async () => {
    const page = nativePage({ start: { ...light, host: "other.example" } });
    assert.equal(page.isShaded(), false);
    await page.flush();
    assert.equal(page.asked(), 1, "it asks native for the real host");
    page.answerNative({ mode: "always", knownDark: false });
    await page.flush();
    assert.equal(page.isShaded(), true);
  });

  test("matches the baked host the way site settings do, ignoring www and case", () => {
    const page = nativePage({ start: light, host: "WWW.Light.Example" });
    assert.equal(page.isShaded(), true);
    assert.equal(page.asked(), 0);
  });

  test("without a start state it asks native and shades once native answers", async () => {
    const page = nativePage({ start: null });
    page.startHead();
    page.startBody();
    await page.flush();
    assert.equal(page.asked(), 1);
    assert.equal(page.isShaded(), false);
    page.answerNative({ mode: "always", knownDark: false });
    await page.flush();
    assert.equal(page.isShaded(), true);
  });

  test("a later setting change still updates the open page", async () => {
    const page = nativePage({ start: light, inlineBackground: WHITE });
    page.startHead();
    page.startBody();
    page.domContentLoaded();
    await page.flush();
    page.run(`window.__ardiaNightShade("disabled")`);
    assert.equal(page.isShaded(), false);
    page.run(`window.__ardiaNightShade("always")`);
    assert.equal(page.isShaded(), true);
  });
});

const phones = {
  iPhone: { source: pageScript(NATIVE_SOURCE), open: (mode, options) => nativePage({ start: { host: "light.example", mode, knownDark: false }, ...options }) },
  Android: {
    source: readFileSync(`${ROOT}${ANDROID_SOURCE}`, "utf8"),
    open(mode, options) {
      const page = createPage({ host: "light.example", ...options });
      page.run(`(${this.source.trim()})(${JSON.stringify({ host: "light.example", mode, verdict: "light" })})`);
      return page;
    },
  },
};

function pageWithPicture(phone, { texts, mode = "always", inlineBackground = WHITE }) {
  const page = phone.open(mode, { inlineBackground });
  page.startHead();
  page.startBody();
  page.body.rect = rectOf(0, 0, 400, 210);
  const box = page.body.appendChild(new FakeElement("div"));
  box.rect = rectOf(0, 0, 400, 240);
  box.texts = texts;
  box.look = { position: "relative", backgroundColor: "rgb(10, 20, 30)" };
  const picture = box.appendChild(new FakeElement("img"));
  picture.rect = rectOf(0, 0, 400, 200);
  page.domContentLoaded();
  page.pictureLoaded({});
  page.pictureLoaded(picture);
  return { page, box, picture };
}

const OVER = rectOf(20, 20, 200, 30);
const BELOW = rectOf(20, 210, 200, 20);

for (const [name, phone] of Object.entries(phones)) {
  describe(`pictures under Night Shade on ${name}`, () => {
    test("an inline background is turned back only when it is a picture", () => {
      const page = phone.open("always");
      const css = find(page.root, STYLE_ID).textContent;
      const chosen = css.split("}").filter((rule) => rule.includes("{filter:") && !rule.startsWith("html")).flatMap((rule) => rule.split("{")[0].split(","))
        .filter((selector) => selector.startsWith(":not(html)[style"));
      const turnedBack = (style) => chosen.some((selector) => [...selector.matchAll(/="([^"]+)"/g)].every((part) => style.includes(part[1])));
      assert.equal(turnedBack("background-image:url(photo.jpg)"), true);
      assert.equal(turnedBack("background-image:none"), false);
    });

    test("text over a picture is turned back together with it, until the picture is gone", () => {
      const { page, box, picture } = pageWithPicture(phone, { texts: [OVER] });
      const outsideBody = page.root.appendChild(new FakeElement("img"));
      outsideBody.rect = picture.rect;
      page.changed({ target: page.root, addedNodes: [outsideBody] });
      page.settle();
      assert.deepEqual([...box.marks], [KEEP]);
      assert.equal(page.body.marks.size + page.root.marks.size, 0);
      assert.equal(picture.style.getPropertyValue(BEHIND), "rgb(10, 20, 30)", "a see-through picture keeps the page's colour behind it");
      picture.remove();
      page.settle();
      assert.equal(box.marks.size, 0);
      assert.equal(picture.style.getPropertyValue(BEHIND), "");
    });

    test("a box with text beside its picture, or no text at all, is left as it is", () => {
      for (const texts of [[OVER, BELOW], []]) {
        const { page, box } = pageWithPicture(phone, { texts });
        page.body.texts = [OVER];
        page.settle();
        assert.equal(box.marks.size + page.body.marks.size, 0);
      }
    });

    for (const [reason, boxLook, childLook] of [
      ["isn't painted itself", { display: "contents" }, {}],
      ["would start holding an absolute child", { position: "static" }, { position: "absolute" }],
      ["would start holding an absolute ::after", { position: "static", "::after": { content: '""', position: "absolute" } }, {}],
      ["would start holding a fixed child", {}, { position: "fixed" }],
    ]) {
      test(`a box that ${reason} is left as it is`, () => {
        const { page, box, picture } = pageWithPicture(phone, { texts: [OVER] });
        Object.assign(box.look, boxLook);
        Object.assign(picture.look, childLook);
        page.settle();
        assert.equal(box.marks.size, 0);
      });
    }

    test("a marked box is checked again when its text changes or the window resizes", () => {
      for (const happens of [(page, box) => page.changed({ target: box }), (page) => page.resized()]) {
        const { page, box } = pageWithPicture(phone, { texts: [OVER] });
        page.settle();
        const writes = page.writes();
        happens(page, box);
        page.settle();
        assert.equal(page.writes(), writes, "nothing changed, so nothing is written");
        box.marks.clear();
        happens(page, box);
        page.settle();
        assert.deepEqual([...box.marks], [KEEP], "a mark the page removed comes back");
        box.texts = [BELOW];
        happens(page, box);
        page.settle();
        assert.equal(box.marks.size, 0);
      }
    });

    test("a still swapped for a picture that had already loaded keeps its box marked", () => {
      const { page, box, picture: still } = pageWithPicture(phone, { texts: [OVER] });
      const wrapper = box.appendChild(new FakeElement("div"));
      wrapper.rect = box.rect;
      wrapper.appendChild(still);
      page.settle();
      const next = wrapper.appendChild(new FakeElement("img"));
      next.rect = still.rect;
      page.changed({ target: wrapper, addedNodes: [next] });
      page.settle();
      still.rect = rectOf(0, 0, 0, 0);
      page.settle();
      assert.deepEqual([...box.marks], [KEEP]);
    });

    test("a picture removed while Night Shade is off takes its mark along, and nothing is marked while off", () => {
      const { page, box, picture } = pageWithPicture(phone, { texts: [OVER] });
      page.settle();
      page.run(`window.__ardiaNightShade("disabled")`);
      const writes = page.writes();
      page.deliver(picture);
      box.texts = [BELOW];
      page.deliver(picture);
      assert.equal(page.writes(), writes);
      picture.remove();
      page.run(`window.__ardiaNightShade("always")`);
      page.settle();
      assert.equal(box.marks.size, 0);
    });

    test("no picture is measured while Night Shade is off or the site is dark", () => {
      for (const options of [{ mode: "disabled" }, { inlineBackground: DARK }]) {
        assert.equal(pageWithPicture(phone, { texts: [OVER], ...options }).page.watched.size, 0);
      }
    });
  });
}

test("both phones shade pictures with the same code", () => {
  const shared = ({ source }) => {
    const lines = source.split("\n").map((line) => line.trim());
    return lines.slice(lines.findIndex((line) => line.startsWith("const CSS =")), lines.findIndex((line) => line.startsWith("window.addEventListener(\"resize\"")) + 1);
  };
  assert.ok(shared(phones.iPhone).some((line) => line.startsWith("const changes = new MutationObserver(")));
  assert.deepEqual(shared(phones.iPhone), shared(phones.Android));
});
