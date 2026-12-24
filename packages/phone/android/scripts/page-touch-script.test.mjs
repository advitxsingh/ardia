import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import vm from "node:vm";

const source = readFileSync(new URL("../src/main/java/com/ardia/browser/TouchScrollers.kt", import.meta.url), "utf8");
const script = source
  .split('val script: String = """\n')[1]
  .split('"""')[0]
  .replace(/\$([A-Z_]+)/g, (_, name) => source.match(new RegExp(`const val ${name} = "([^"]+)"`))[1]);

const plain = { touchAction: "auto", overscrollBehaviorY: "auto", overflow: "visible", overflowX: "visible", overflowY: "visible", display: "block", width: "300px", direction: "ltr" };

class Target {
  listeners = [];
  addEventListener(type, listener, options) {
    const capture = options === true || options?.capture === true;
    if (!this.listeners.some((held) => held.type === type && held.listener === listener && held.capture === capture)) this.listeners.push({ type, listener, capture });
  }
  removeEventListener(type, listener, capture) {
    this.listeners = this.listeners.filter((held) => held.type !== type || held.listener !== listener || held.capture !== capture);
  }
  hear(event) {
    for (const { type, listener } of [...this.listeners]) if (type === event.type && !event.stopped) listener(event);
  }
}

function page(...styles) {
  const sent = [];
  const timers = new Map();
  const window = new Target();
  const elements = styles.map((style) => Object.assign(new Target(), { nodeType: 1, scrollWidth: 300, clientWidth: 300, scrollTop: 0, scrollLeft: 0, style: { ...plain, ...style } }));
  const [html, body] = elements;
  const document = Object.assign(new Target(), { documentElement: html, body, scrollingElement: html });
  elements.forEach((element, index) => Object.assign(element, { parentElement: elements[index - 1] ?? null, getRootNode: () => document }));
  const touched = elements.at(-1);
  let timer = 0;
  Object.assign(window, {
    window,
    document,
    top: window,
    ardiaPage: { postMessage: (message) => sent.push(message) },
    getComputedStyle: (element) => element.style,
    setTimeout: (callback) => timers.set(++timer, callback) && timer,
    clearTimeout: (id) => timers.delete(id),
  });
  vm.runInNewContext(script, window);
  const dispatch = (type, { fingers = 1, path = [window, touched] } = {}) => {
    const event = { type, touches: Array(fingers), target: touched, composedPath: () => [touched], defaultPrevented: false, preventDefault: () => (event.defaultPrevented = true) };
    for (const target of path) if (!event.stopped) target.hear(event);
  };
  const settle = () => {
    for (const [id, callback] of [...timers]) if (timers.delete(id)) callback();
  };
  const down = (options) => dispatch("touchstart", options);
  const move = (options) => dispatch("touchmove", options);
  const said = () => sent.splice(0).map((message) => message.replace(/^(\w+:[^:]+):.*$/, "$1"));
  return { sent, said, window, touched, down, move, settle, waiting: () => touched.listeners.filter(({ type }) => type === "touchmove").length };
}

const answers = (p) => {
  p.down();
  p.move();
  p.settle();
  return p.said();
};
const kept = ["touchScroller:0001"];
const letGo = ["touchScroller:000-", "touchKeepsPull:0"];
const asked = ["touchScroller:000-", "touchKeepsPull:1"];

test("touch-action keeps the pull only when it rules out a downward drag on an element it applies to", () => {
  for (const touchAction of ["none", "pan-x", "pan-down", "pan-x pan-down", "pinch-zoom"]) {
    assert.deepEqual(answers(page({}, {}, { touchAction })), kept, touchAction);
    assert.deepEqual(answers(page({ touchAction }, {}, {})), kept, `html ${touchAction}`);
    assert.deepEqual(answers(page({}, { touchAction }, {})), kept, `body ${touchAction}`);
  }
  for (const touchAction of ["auto", "manipulation", "pan-y", "pan-up", "pan-x pan-up pinch-zoom"]) assert.deepEqual(answers(page({}, {}, { touchAction })), letGo, touchAction);
  for (const unboxed of [{ width: "auto", display: "inline" }, { display: "table-row" }, { display: "table-row-group" }]) assert.deepEqual(answers(page({}, {}, { touchAction: "none", ...unboxed }, {})), letGo, unboxed.display);
  const shape = page({}, {}, { touchAction: "none" });
  shape.touched.ownerSVGElement = {};
  assert.deepEqual(answers(shape), letGo, "a shape inside an svg");
  assert.deepEqual(answers(page({}, {}, { touchAction: "none" }, { overflowY: "auto" }, {})), letGo, "a scroller pans again");
  assert.deepEqual(answers(page({}, {}, { touchAction: "none", overflowY: "auto" }, {})), kept, "a scroller's own touch-action counts");
});

test("body's overflow is the page's own unless html sets one, so touch-action on html still counts", () => {
  const html = { touchAction: "none" };
  for (const overflow of [{ overflow: "hidden auto", overflowX: "hidden", overflowY: "auto" }, { overflow: "auto scroll", overflowX: "auto", overflowY: "scroll" }]) {
    assert.deepEqual(answers(page(html, overflow, {})), kept, overflow.overflow);
    assert.deepEqual(answers(page({ ...html, overflow: "auto scroll", overflowX: "auto", overflowY: "scroll" }, overflow, {})), letGo, `${overflow.overflow} inside a scrolling html`);
  }
});

test("overscroll-behavior-y keeps the pull on a scroller or on the page", () => {
  for (const overscrollBehaviorY of ["none", "contain"]) {
    assert.deepEqual(answers(page({ overscrollBehaviorY }, {}, {})), kept);
    assert.deepEqual(answers(page({}, { overscrollBehaviorY }, {})), kept);
    assert.deepEqual(answers(page({}, {}, { overscrollBehaviorY, overflowY: "auto" }, {})), kept);
    assert.deepEqual(answers(page({}, {}, { overscrollBehaviorY }, {})), letGo, "not a scroller");
  }
  assert.deepEqual(answers(page({}, {}, { overflowY: "auto" }, {})), letGo);
});

test("a page that prevents the touch keeps the pull however it listens", () => {
  const prevent = (event) => event.preventDefault();
  const preventAndStop = (event) => {
    event.preventDefault();
    event.stopped = true;
  };
  for (const type of ["touchstart", "touchmove"]) {
    const onNode = page({}, {}, {});
    onNode.touched.addEventListener(type, prevent);
    assert.deepEqual(answers(onNode), asked, type);
    const onWindow = page({}, {}, {});
    onWindow.window.addEventListener(type, preventAndStop, true);
    assert.deepEqual(answers(onWindow), asked, `${type} stopped at the window`);
  }
  const removed = page({}, {}, {});
  removed.touched.addEventListener("touchmove", prevent);
  removed.down();
  removed.move({ path: [removed.touched] });
  removed.settle();
  assert.deepEqual(removed.said(), asked, "a removed node still answers");
});

test("each touch is answered once and leaves nothing for the next one", () => {
  const p = page({}, {}, {});
  p.down();
  p.settle();
  assert.deepEqual(p.said(), ["touchScroller:000-"], "no answer before a move");
  assert.equal(p.waiting(), 1);
  p.down();
  assert.equal(p.waiting(), 1, "a touch that never moved leaves no second listener");
  p.move();
  assert.equal(p.waiting(), 0);
  p.move();
  p.down();
  p.settle();
  assert.deepEqual(p.said(), ["touchScroller:000-", "touchScroller:000-"], "a new touch drops the answer about the old one");
  p.down({ fingers: 2 });
  assert.equal(p.waiting(), 0);
  p.move({ fingers: 2 });
  p.settle();
  assert.deepEqual(p.sent, [], "a second finger ends the question");
});

test("an answer carries the id of its own touch and no two touches share one", () => {
  const p = page({}, {}, {});
  const ids = [1, 2].map(() => {
    p.down();
    p.move();
    p.settle();
    const [report, answer] = p.sent.splice(0).map((message) => message.split(":")[2]);
    assert.match(report, /^[a-z0-9.]{3,32}$/);
    assert.equal(answer, report);
    return report;
  });
  assert.notEqual(ids[0], ids[1]);
});
