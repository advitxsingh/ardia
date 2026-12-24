import assert from "node:assert/strict";
import { mkdtempSync, rmSync } from "node:fs";
import { createServer } from "node:http";
import { homedir } from "node:os";
import { join } from "node:path";
import { GpuiControl, gpuiSeedSession, writeGpuiAccess } from "./benchmarks/desktop/gpui-driver.mjs";
import { freePort, launch } from "./lib/instance.mjs";
import { decodePng, toRgba } from "./lib/png.mjs";

const app = process.argv[2];
assert(app, "node scripts/adaptive-dark-check.mjs <Ardia.app>");
const html = `<!doctype html><meta charset=utf-8><title>Chat reactions</title>
<style>
body { margin:0; font:18px system-ui; background:white }
header { background:white; color:black; padding:24px; font-weight:600 }
main { display:grid; grid-template-columns:20px 56px 140px 56px 56px; align-items:center;
  gap:20px; padding:24px; background:#202124; color:white }
i { display:block; background:white; border-radius:8px }
#pill { width:6px; height:40px }
#dot { width:10px; height:10px; background:#f4f5f6; background-clip:content-box }
img, #sprite { width:48px; height:48px }
#avatar { border-radius:50% }
#glyph { font-size:36px }
#sprite { background-position:-48px 0 }
</style>
<header>Team chat</header>
<main>
<i id=pill></i><img id=avatar><b>Design</b><span id=glyph>😀</span><img id=emoji>
<i id=dot></i><img id=server><b>General</b><span>🎉</span><div id=sprite></div>
</main>
<script>
const sheet = document.createElement("canvas");
sheet.width = 96;
sheet.height = 48;
const ctx = sheet.getContext("2d");
ctx.fillStyle = "#edf1fa";
ctx.fillRect(0,0,96,48);
ctx.fillStyle = "#272835";
ctx.fillRect(12,12,24,24);
ctx.fillRect(60,12,6,8);
ctx.fillRect(78,12,6,8);
ctx.fillRect(65,30,14,4);
ctx.fillRect(61,26,4,4);
ctx.fillRect(79,26,4,4);
document.getElementById("sprite").style.backgroundImage = "url(" + sheet.toDataURL() + ")";
const tile = document.createElement("canvas");
tile.width = tile.height = 48;
const pen = tile.getContext("2d");
pen.drawImage(sheet,0,0);
document.getElementById("avatar").src = tile.toDataURL();
pen.drawImage(sheet,-48,0);
document.getElementById("emoji").src = tile.toDataURL();
document.getElementById("server").src = "data:image/svg+xml," + encodeURIComponent('<svg xmlns="http://www.w3.org/2000/svg" width="48" height="48"><circle cx="24" cy="24" r="24" fill="#96a4ff"/><path fill="#222332" d="M24 7 41 37H7Z"/></svg>');
</script>`;

const button = "<div style='position:absolute;left:40px;top:40px;width:200px;height:100px;background:#fff'></div>";
const theme = "body{background:#fff;color:#111}.dark{background:#0f0f0f;color:#eee}";
const go = (name) => `document.body.className = "${name}"`;
const log = `<script>log = [];
for (const type of ["transitionrun", "transitionend"]) document.addEventListener(type, ({ propertyName }) => log.push(type + " " + propertyName));</script>`;
const frameStyle = "<style>body{background:#fff}.dark{background:#301020}iframe{position:absolute;left:40px;top:40px;width:200px;height:100px;border:0}</style><body class=dark>";
const frameSteps = [{ canvas: [48, 16, 32], box: [48, 16, 32] }, { run: go(""), canvas: "dark", box: "dark" }, { run: go("dark"), canvas: [48, 16, 32], box: [48, 16, 32] }];
const cases = [
  { path: "/dark", html: `<style>body{background:#0f0f0f}</style>${button}`,
    steps: [{ canvas: [15, 15, 15], box: [255, 255, 255] }] },
  { path: "/dark-image", html: `<style>html{background:#101014 linear-gradient(#101014,#101014)}body{color:#fff}</style>${button}`,
    steps: [{ canvas: [16, 16, 20], box: [255, 255, 255] }] },
  { path: "/switch", html: `<style>${theme}</style>${button}`, steps: [{ canvas: "dark", box: "dark" },
    { run: go("dark"), canvas: [15, 15, 15], box: [255, 255, 255] },
    { run: go(""), canvas: "dark", box: "dark" },
    { run: go("dark"), canvas: [15, 15, 15], box: [255, 255, 255] }] },
  { path: "/transition", html: `${log}<style>${theme}body{transition:background-color .3s}#move{transition:transform .3s}.dark #move{transform:translateX(9px)}
    .new{transition:opacity .3s;@starting-style{opacity:0}}</style>${button}<p id=move>Move`,
    steps: [{ canvas: "dark", box: "dark", quiet: true },
      { run: `${go("dark")}; document.body.insertAdjacentHTML("beforeend", "<p class=new>New")`, canvas: [15, 15, 15], box: [255, 255, 255],
        ended: ["background-color", "opacity", "transform"] }] },
  { path: "/quiet", html: `${log}<style>*{transition:all .3s}body{background:#0f0f0f}</style>${button}<p>Unset text`,
    steps: [{ canvas: [15, 15, 15], box: [255, 255, 255], quiet: true }] },
  { path: "/late-styles", html: `${log}<style>*{transition:all .3s}</style><script>for (const wait of [30, 90, 150]) setTimeout(() => getComputedStyle(document.body).color, wait)</script><link rel=stylesheet href=/late.css>${button}<p>Unset text`,
    steps: [{ canvas: [20, 20, 30], box: [255, 255, 255], quiet: true }] },
  { path: "/late-black", html: `<style>body{background:#0f0f0f;color:#eee}</style>${button}`,
    steps: [{ canvas: [15, 15, 15], box: [255, 255, 255] }, { run: "document.body.style.color = '#000'", canvas: [15, 15, 15], box: "dark" }] },
  { path: "/system-canvas", html: `<style>body{background:Canvas;color:CanvasText}</style>${button}`,
    steps: [{ canvas: "dark", box: "dark" },
      { run: "document.body.style.cssText = 'background:#111;color:#eee'", canvas: [17, 17, 17], box: [255, 255, 255] }] },
  { path: "/light-dark", html: `<style>body{background:light-dark(#fff,#111);color:light-dark(#222,#eee)}</style>${button}`,
    steps: [{ canvas: "dark", box: "dark" }] },
  { path: "/gutters", html: `<style>body{background:#333;color:#000}</style>${button}`,
    steps: [{ canvas: [51, 51, 51], box: "dark" }] },
  { path: "/white-body", html: "<style>html{background:#222}body{background:#fff;margin:0 0 0 100px;height:300px}</style>",
    steps: [{ canvas: [34, 34, 34], box: "dark" }] },
  { path: "/frame", html: `${frameStyle}<iframe srcdoc="<p>Hi"></iframe>`, steps: frameSteps },
  { path: "/other-site-frame", html: `${frameStyle}<script>document.write("<iframe src='//localhost:" + location.port + "/inner'></iframe>")</script>`, steps: frameSteps },
  { path: "/inner", html: "<p>Hi", steps: [] },
].map((entry, index) => ({ ...entry, mark: [90 + index * 7, 60, 140] }));
const markup = ({ path, html, mark }) => `<!doctype html><title>${path}</title>${html}${path === "/inner" ? "" : `<div style="position:absolute;left:300px;top:40px;width:60px;height:60px;transition:none;background:rgb(${mark})"></div>`}`;

function crop({ width, rgba }, { x, y, w, h }) {
  return Buffer.concat(Array.from({ length: h }, (_, i) => {
    const start = ((y + i) * width + x) * 4;
    return rgba.subarray(start, start + w * 4);
  }));
}

const server = createServer((req, res) => {
  if (req.url === "/late.css") {
    setTimeout(() => res.writeHead(200, { "content-type": "text/css" }).end("body{background:#14141e}"), 400);
    return;
  }
  const found = cases.find(({ path }) => path === req.url);
  res.writeHead(200, { "content-type": "text/html; charset=utf-8" }).end(found ? markup(found) : html);
});
await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
const url = `http://127.0.0.1:${server.address().port}/`;
const data = mkdtempSync(join(homedir(), ".adm-"));
let instance, control, page;
try {
  writeGpuiAccess(data);
  const session = gpuiSeedSession(url, { appearance: "dark", adaptiveDarkMode: false, warnBeforeQuitting: false });
  instance = await launch(app, { data, port: await freePort(), js: "none", ready: false, onboarded: true, session });
  control = await GpuiControl.open(data, { timeoutMs: 60000 });
  page = await instance.page(t => t.url === url && t.title === "Chat reactions", { timeout: 30000 });
  const bounds = await page.eval(`(async () => {
    if (document.readyState !== "complete") await new Promise(resolve => addEventListener("load", resolve));
    await Promise.all([...document.images].map(image => image.decode()));
    await document.fonts.ready;
    const px = n => Math.round(n * devicePixelRatio);
    return Object.fromEntries([...document.querySelectorAll("main [id]")].map(el => {
      const r = el.getBoundingClientRect();
      return [el.id, { x:px(r.x), y:px(r.y), w:px(r.width), h:px(r.height) }];
    }));
  })()`);
  const capture = async () => {
    const shot = await page.send("Page.captureScreenshot", { format: "png" });
    return toRgba(decodePng(Buffer.from(shot.data, "base64")));
  };
  const original = await capture();
  assert(original.rgba[0] > 240, "control background should be white");
  const reply = await control.call("settings.set", { values: { adaptiveDarkMode: true } });
  assert.ifError(reply.error);
  let adapted;
  const deadline = Date.now() + 15000;
  do {
    adapted = await capture();
  } while (adapted.rgba[0] > 80 && Date.now() < deadline);
  assert(adapted.rgba[0] <= 80, "ordinary page backgrounds must still darken");
  const changed = [];
  for (const id of ["glyph", "emoji", "sprite", "avatar", "server", "dot", "pill"]) {
    const pixels = crop(original, bounds[id]);
    assert(pixels.some((v, i) => i % 4 === 0 && v > 128), `empty fixture for ${id}`);
    if (!pixels.equals(crop(adapted, bounds[id]))) changed.push(id);
  }
  assert.deepEqual(changed, [], "Adaptive Dark Mode changed chat artwork or unread indicators");
  const scale = await page.eval("devicePixelRatio");
  const matches = (want, got) => want === "dark" ? got.every(v => v <= 80) : want.every((v, i) => Math.abs(v - got[i]) <= 3);
  for (const { path, steps, mark } of cases.filter(({ steps }) => steps.length)) {
    await page.send("Page.navigate", { url: new URL(path, url).href });
    for (const [index, { run, canvas, box, ended, quiet }] of steps.entries()) {
      const until = Date.now() + 10000;
      while (await page.eval("document.readyState + location.pathname").catch(() => "") !== `complete${path}`) {
        assert(Date.now() < until, `${path} never loaded`);
        await new Promise(resolve => setTimeout(resolve, 50));
      }
      if (run) await page.eval(run);
      let seen;
      const settled = (now) => matches(mark, now.mark) && matches(canvas, now.canvas) && matches(box, now.box) && (!ended || ended.every(name => now.ended.includes(name)));
      do {
        const { width, rgba } = await capture();
        const at = (x, y) => [...rgba.subarray((Math.round(y * scale) * width + Math.round(x * scale)) * 4).subarray(0, 3)];
        seen = { mark: at(330, 70), canvas: at(20, 200), box: at(200, 120), ended: ended && await page.eval("[...new Set(log.filter(e => e.startsWith('transitionend')))].map(e => e.split(' ')[1]).sort()") };
      } while (!settled(seen) && Date.now() < until);
      assert(settled(seen), `${path} step ${index + 1}: wanted ${JSON.stringify({ mark, canvas, box, ended })}, saw ${JSON.stringify(seen)}`);
      if (quiet) {
        await new Promise(resolve => setTimeout(resolve, 500));
        await capture();
        assert.deepEqual(await page.eval("log"), [], `${path} started a transition nobody asked for`);
      }
    }
  }
} finally {
  page?.close();
  control?.close();
  if (instance) await instance.quit().catch(() => instance.kill());
  server.close();
  rmSync(data, { recursive: true, force: true });
}
