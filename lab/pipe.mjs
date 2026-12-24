import { readdirSync } from "node:fs";
import net from "node:net";
import { pathToFileURL } from "node:url";
import { join } from "node:path";
const { windowsPipes } = await import(pathToFileURL(join(process.cwd(), "scripts/verify-packaged-features.mjs")).href);
const names = readdirSync("\\\\.\\pipe\\");
const all = windowsPipes(process.argv[2], names);
if (!all.length) { console.error("no pipes yet", names.filter((name) => /ardia/i.test(name)).length); process.exit(3); }
const open = (at) => {
  if (at >= all.length) { console.error("every pipe refused"); process.exit(4); }
  const socket = net.connect(all[at]);
  let up = false, heard = false;
  socket.once("connect", () => { up = true; console.error("pipe", at + 1, "of", all.length); process.stdin.on("data", (chunk) => socket.write(chunk, () => {})); socket.on("data", (chunk) => { if (!heard) { heard = true; console.error("first", chunk.toString().slice(0, 300)); } process.stdout.write(chunk); }); });
  socket.on("error", (problem) => { console.error(problem.code); if (up) setTimeout(() => process.exit(5), 300); else open(at + 1); });
  socket.on("close", () => { if (up) setTimeout(() => process.exit(6), 300); });
};
open(0);
