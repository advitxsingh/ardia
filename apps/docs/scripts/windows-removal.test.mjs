import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";

const read = (path) => readFileSync(join(import.meta.dirname, path), "utf8").replaceAll("\r\n", "\n");
const installer = read("../../../scripts/windows/installer/Ardia.iss");
const page = read("../docs/windows-blocked.mdx");
const quoted = (text) => [...text.matchAll(/"([^"]*)"/g)].map(([, value]) => value);
const setting = (pattern) => installer.match(pattern)[1];

test("the Windows removal commands cover everything the uninstaller deletes", () => {
  const removed = new Set();
  for (const [command, types] of page.matchAll(/^ *(?:foreach \(\$type in ([^)]*)\) \{ )?Remove-Item.*$/gm)) {
    const [path, ...names] = quoted(command.slice(command.indexOf("-LiteralPath")));
    for (const type of types ? quoted(types) : [""]) {
      const key = path.replace("$type", type);
      for (const target of names.length ? names.map((name) => `${key} | ${name}`) : [key]) removed.add(target);
    }
  }

  const entries = [...installer.matchAll(/^Root: HKCU; Subkey: "([^"]+)";.*ValueName: "([^"]*)".*Flags:.*\buninsdelete(key|value)\b/gm)];
  assert.equal(entries.length, installer.match(/\buninsdelete/g).length);
  const owned = entries.map(([, key, name, kind]) => (kind === "key" ? key : `${key} | ${name}`));
  owned.push(`Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\${setting(/^AppId=\{(.+)$/m)}_is1`);
  for (const key of [setting(/LoginItemsKey = '(.+)'/), setting(/LoginApprovalsKey = '(.+)'/)]) {
    for (const name of [setting(/#define LoginItemName "(.+)"/), setting(/#define RetiredLoginItemName "(.+)"/)]) owned.push(`${key} | ${name}`);
  }
  assert.deepEqual(owned.filter((target) => !removed.has(`HKCU:\\${target}`)), []);
});
