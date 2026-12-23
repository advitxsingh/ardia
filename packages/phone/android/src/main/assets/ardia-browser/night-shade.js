(baked) => {
  if (window.__ardiaNightShade) return;
  const STYLE_ID = "ardia-night-shade";
  const VERDICT_MESSAGE = "nightShadeVerdict:";
  const CSS = "html{--ardia-night-shade-picture:invert(1) hue-rotate(180deg) brightness(1.05);filter:brightness(0.84) invert(1) hue-rotate(180deg)!important;background-color:#fff!important}" +
    "img,video,canvas,picture,iframe,embed,object,svg image,:not(html)[style*=\"background-image\"][style*=\"url(\"],[data-ardia-night-shade-keep]{filter:var(--ardia-night-shade-picture)!important}" +
    "picture>*,object>*,:not(html)[style*=\"background-image\"][style*=\"url(\"]>*,[data-ardia-night-shade-keep]>*{--ardia-night-shade-picture:none}" +
    "[data-ardia-night-shade-keep] :is(img,video)[style*=\"--ardia-night-shade-behind\"]{background-color:var(--ardia-night-shade-behind)!important}";
  const KEEP = "data-ardia-night-shade-keep";
  const BEHIND = "--ardia-night-shade-behind";
  const kept = new Map();
  const textIn = (box) => {
    const texts = document.createTreeWalker(box, NodeFilter.SHOW_TEXT);
    const range = document.createRange();
    const rects = [];
    while (texts.nextNode()) {
      const { data, parentElement } = texts.currentNode;
      if (!data.trim() || parentElement.offsetWidth < 5) continue;
      range.selectNodeContents(texts.currentNode);
      rects.push(...range.getClientRects());
    }
    return rects.filter(({ width }) => width >= 5);
  };
  const isOver = (area, text) => {
    const x = text.left + text.width / 2;
    const y = text.top + text.height / 2;
    return x >= area.left && x <= area.right && y >= area.top && y <= area.bottom;
  };
  const colorBehind = (element) => {
    const color = getComputedStyle(element).backgroundColor;
    const seeThrough = color === "transparent" || color.startsWith("rgba(") || color.includes("/");
    return seeThrough && element.parentElement ? colorBehind(element.parentElement) : color;
  };
  const holdsItsLayout = (box) => {
    const inside = [...box.querySelectorAll("*")];
    const drawn = [box, ...inside].flatMap((element) => ["::before", "::after"].map((part) => getComputedStyle(element, part))).filter(({ content }) => content !== "none");
    const positions = [...inside.map((element) => getComputedStyle(element)), ...drawn].map(({ position }) => position);
    return !positions.includes("fixed") && (getComputedStyle(box).position !== "static" || !positions.includes("absolute"));
  };
  const boxWithText = (picture) => {
    const area = picture.getBoundingClientRect();
    if (area.width < 120 || area.height < 80) return null;
    for (let box = picture.parentElement; box?.parentElement && box !== document.body; box = box.parentElement) {
      const style = getComputedStyle(box);
      const insideMarked = box.parentElement.closest(`[${KEEP}]`);
      if (!insideMarked && style.getPropertyValue("--ardia-night-shade-picture").trim() === "none") return null;
      const { width, height } = box.getBoundingClientRect();
      if (width * height > area.width * area.height * 1.3) return null;
      if (style.display === "contents" || style.display === "inline") continue;
      const texts = textIn(box);
      if (texts.length && texts.every((text) => isOver(area, text)) && holdsItsLayout(box)) return box;
    }
    return null;
  };
  const seen = new IntersectionObserver((entries) => {
    if (!document.getElementById(STYLE_ID)) return;
    const found = entries.map(({ target, isIntersecting }) => {
      const box = isIntersecting ? boxWithText(target) : null;
      return { target, box, behind: box && colorBehind(target) };
    });
    const before = [...kept.values()];
    for (const { target, box, behind } of found) {
      if (box) {
        kept.set(target, box);
        changes.observe(box, { childList: true, characterData: true, subtree: true, attributes: true, attributeFilter: ["class"] });
        if (target.style.getPropertyValue(BEHIND) !== behind) target.style.setProperty(BEHIND, behind);
      } else if (kept.delete(target)) target.style.removeProperty(BEHIND);
    }
    const boxes = new Set(kept.values());
    for (const box of [...before, ...boxes]) box.toggleAttribute(KEEP, boxes.has(box));
  }, { rootMargin: "100%" });
  const recheck = (pictures) => {
    if (document.getElementById(STYLE_ID)) pictures.forEach((picture) => { seen.unobserve(picture); seen.observe(picture); });
  };
  const changes = new MutationObserver((records) => {
    const touched = new Set();
    for (const { target } of records) for (let node = target; node && !touched.has(node); node = node.parentNode) touched.add(node);
    const added = new Set(records.flatMap(({ addedNodes }) => [...addedNodes]));
    const tops = [...added].filter((node) => node instanceof Element && !added.has(node.parentNode));
    const pictures = tops.flatMap((top) => top.matches("img,video") ? [top] : [...top.querySelectorAll("img,video")]);
    recheck(new Set([...pictures, ...[...kept.keys()].filter((picture) => touched.has(kept.get(picture)))]));
  });
  for (const type of ["load", "loadeddata"]) document.addEventListener(type, ({ target }) => target.matches?.("img,video") && recheck([target]), true);
  window.addEventListener("resize", () => recheck([...kept.keys()]));
  const bridge = window.ardiaPage;
  const prefersDark = window.matchMedia("(prefers-color-scheme: dark)");
  const host = location.hostname.toLowerCase().replace(/\.$/, "").replace(/^www\./, "");
  let mode = null;
  let given = "unknown";

  const luminance = (color) => {
    const m = /rgba?\(([\d.]+),\s*([\d.]+),\s*([\d.]+)(?:,\s*([\d.]+))?/.exec(color || "");
    if (!m) return null;
    if (m[4] !== undefined && Number(m[4]) < 0.1) return null;
    const [r, g, b] = [m[1], m[2], m[3]].map((v) => {
      const c = Number(v) / 255;
      return c <= 0.03928 ? c / 12.92 : Math.pow((c + 0.055) / 1.055, 2.4);
    });
    return 0.2126 * r + 0.7152 * g + 0.0722 * b;
  };
  const stylesPending = () => [...document.querySelectorAll("link[rel~=stylesheet]")].some((link) => !link.sheet && !link.disabled);
  const pageIsLight = (early) => {
    const root = document.documentElement;
    if (!root) return early ? null : false;
    const scheme = getComputedStyle(root).colorScheme || "";
    if (/dark/.test(scheme) && (!/light/.test(scheme) || prefersDark.matches)) return false;
    for (const el of [document.body, root]) {
      if (!el) continue;
      const value = luminance(getComputedStyle(el).backgroundColor);
      if (value !== null) return value > 0.45;
    }
    return early && stylesPending() ? null : true;
  };
  const setStyle = (on) => {
    let style = document.getElementById(STYLE_ID);
    if (!on) {
      seen.disconnect();
      changes.disconnect();
      if (style) style.remove();
      return;
    }
    const parent = document.head || document.documentElement;
    if (!parent || (style && style.parentNode === parent)) return;
    if (!style) {
      style = document.createElement("style");
      style.id = STYLE_ID;
      style.textContent = CSS;
    }
    parent.appendChild(style);
    recheck([...document.querySelectorAll("img,video"), ...kept.keys()]);
    changes.observe(document, { childList: true, subtree: true });
  };
  const wanted = () => mode === "always" || (mode === "automatic" && prefersDark.matches);
  const measure = (early) => {
    const shaded = !!document.getElementById(STYLE_ID);
    setStyle(false);
    const light = pageIsLight(early);
    setStyle(light === null ? shaded : light);
    return light === null ? null : light ? "light" : "dark";
  };
  const apply = () => {
    if (mode === null) return;
    if (!wanted()) return setStyle(false);
    const loading = document.readyState === "loading";
    if (!document.body || (loading && given !== "unknown")) return setStyle(given === "light");
    const measured = measure(loading);
    if (loading || measured === given) return;
    given = measured;
    if (bridge) bridge.postMessage(VERDICT_MESSAGE + measured);
  };
  const watcher = new MutationObserver(() => {
    if (document.body) watcher.disconnect();
    apply();
  });
  const follow = () => {
    apply();
    if (wanted() && !document.body && document.readyState === "loading") watcher.observe(document, { childList: true, subtree: true });
  };
  const start = (state) => {
    mode = state.mode || "disabled";
    given = state.verdict === "light" || state.verdict === "dark" ? state.verdict : "unknown";
    follow();
  };
  window.__ardiaNightShade = (next) => { mode = next; follow(); };
  prefersDark.addEventListener("change", follow);
  document.addEventListener("load", (event) => {
    if (given === "unknown" && document.readyState === "loading" && event.target instanceof HTMLLinkElement && /stylesheet/i.test(event.target.rel)) apply();
  }, true);
  document.addEventListener("DOMContentLoaded", apply);
  window.addEventListener("load", apply);
  if (baked && baked.host === host) start(baked);
  else if (bridge) {
    const answer = (event) => {
      if (typeof event.data === "string" && (event.data.startsWith("ardiaBlob:") || event.data.startsWith("ardiaMedia:"))) return;
      bridge.removeEventListener("message", answer);
      const [nextMode, verdict] = String(event.data).split(" ");
      start({ mode: nextMode, verdict });
    };
    bridge.addEventListener("message", answer);
    try { bridge.postMessage("nightShade"); } catch (e) { bridge.removeEventListener("message", answer); }
  }
}
