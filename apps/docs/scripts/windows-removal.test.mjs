import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";

const read = (path) => readFileSync(join(import.meta.dirname, path), "utf8").replaceAll("\r\n", "\n");
const installer = read("../../../scripts/windows/installer/Ardia.iss");
const page = read("../docs/windows-blocked.mdx");
const quoted = (text) => [...text.matchAll(/"([^"]*)"/g)].map(([, value]) => value);
const setting = (pattern) => installer.match(pattern)[1];

test("the Windows removal commands delete the installer's registry list, uninstall entry and login items, and only Ardia's keys", () => {
  const ownershipCheck = `-like "$env:LOCALAPPDATA${setting(/^DefaultDirName=\{localappdata\}(.+)$/m)}\\Ardia.exe*") { `;
  const removed = page.split("\n").filter((line) => line.includes("Remove-")).flatMap((line) => {
    const [, variable, values] = line.match(/foreach \(\$(\w+) in ([^)]*)\)/) ?? [];
    const lines = variable ? quoted(values).map((value) => line.replaceAll(`$${variable}`, value)) : [line];
    return lines.flatMap((expanded) => {
      const [before, ...commands] = expanded.split("Remove-");
      const owner = before.endsWith(ownershipCheck) ? "if this copy's: " : "";
      return commands.flatMap((command) => {
        const [keys, names = [""]] = command.split(" -Name ").map(quoted);
        return keys.flatMap((key) => names.map((name) => `${owner}${key} | ${name}`));
      });
    });
  });

  const entries = [...installer.matchAll(/^Root: HKCU; Subkey: "([^"]+)";.*ValueName: "([^"]*)".*Flags:.*\buninsdelete(key|value)\b/gm)];
  assert.equal(entries.length, installer.match(/\buninsdelete/g).length);
  const owned = entries.map(([, key, name, kind]) => `HKCU:\\${key} | ${kind === "key" ? "" : name}`);
  owned.push(`HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\${setting(/^AppId=\{(.+)$/m)}_is1 | `);
  owned.push(`HKCU:\\Software\\Classes\\AppUserModelId\\${setting(/AppUserModelID: "(.+?)"/)} | `, `HKCU:\\${setting(/PendingOwnParentKey = '(.+)'/)} | `);
  for (const key of [setting(/LoginItemsKey = '(.+)'/), setting(/LoginApprovalsKey = '(.+)'/)]) {
    for (const name of [setting(/#define LoginItemName "(.+)"/), setting(/#define RetiredLoginItemName "(.+)"/)]) owned.push(`if this copy's: HKCU:\\${key} | ${name}`);
  }
  assert.deepEqual(removed.sort(), owned.sort());
});
