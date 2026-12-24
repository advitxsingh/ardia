import assert from "node:assert/strict";
import { test } from "node:test";
import { systemName } from "./system-name.ts";

test("only a bare macOS version gains the macOS name", () => {
  for (const version of ["26.7.3", "15.4", "27.3.0"]) assert.equal(systemName(version), `macOS ${version}`);
  for (const os of ["macOS", "Windows", "Linux", "7.3.0-5-cachyos", "6.12.118+deb13-amd64", "7.3.6-300.fc45.x86_64"]) assert.equal(systemName(os), os);
  assert.equal(systemName(""), "–");
});
