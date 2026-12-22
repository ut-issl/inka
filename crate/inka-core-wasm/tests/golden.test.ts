// The frozen golden vectors of the view hash, of the record and of the policy
// replay under the Wasm build, through the same replays the native build runs
// (`inka_core::golden`, checked natively by `tests/golden_replay.rs`).

import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";

import { describe, expect, test } from "vitest";

import { core, repository } from "./core.js";

function vectors(dir: string): [string, string][] {
  const path = join(repository, "tests/golden", dir);
  return readdirSync(path)
    .filter((name) => name.endsWith(".toml"))
    .sort()
    .map((name) => [name, readFileSync(join(path, name), "utf8")]);
}

describe("hash/view", () => {
  const all = vectors("hash/view");

  test("there are vectors", () => {
    expect(all.length).toBeGreaterThan(0);
  });

  test.each(all)("%s replays", (_, text) => {
    expect(() => core.replayViewHash(text)).not.toThrow();
  });

  test("a vector whose recorded hash is changed fails", () => {
    const changed = all[0][1].replace('view_hash = "sha256:', 'view_hash = "sha256:0');
    expect(changed).not.toBe(all[0][1]);
    expect(() => core.replayViewHash(changed)).toThrow(/hashes to/);
  });

  test("a vector whose normalized description alone is changed fails", () => {
    const changed = all[0][1].replace('normalized = "', 'normalized = "x');
    expect(changed).not.toBe(all[0][1]);
    expect(() => core.replayViewHash(changed)).toThrow(/normalizes to/);
  });

  test("a vector without its tags fails", () => {
    const without = all[0][1]
      .split("\n")
      .filter((line) => !line.startsWith("tags = "))
      .join("\n");
    expect(without).not.toBe(all[0][1]);
    expect(() => core.replayViewHash(without)).toThrow(/`tags`/);
  });
});

describe("record/version-3", () => {
  const all = vectors("record/version-3");

  test("there are vectors on nodes and on parts", () => {
    expect(all.some(([name]) => name.startsWith("node-"))).toBe(true);
    expect(all.some(([name]) => name.startsWith("part-"))).toBe(true);
  });

  test.each(all)("%s replays", (_, text) => {
    expect(() => core.replayRecord(text)).not.toThrow();
  });

  test("a vector whose recorded identifier is changed fails", () => {
    const changed = all[0][1].replace('id = "sha256:', 'id = "sha256:f');
    expect(changed).not.toBe(all[0][1]);
    expect(() => core.replayRecord(changed)).toThrow(/identifier/);
  });

  test("a vector whose canonical bytes alone are changed fails", () => {
    const changed = all[0][1].replace('canonical = "{', 'canonical = "{ ');
    expect(changed).not.toBe(all[0][1]);
    expect(() => core.replayRecord(changed)).toThrow(/the canonical bytes are/);
  });
});

describe("policy/canonical", () => {
  const all = vectors("policy/canonical");

  test("there are vectors", () => {
    expect(all.length).toBeGreaterThan(0);
  });

  test.each(all)("%s replays", (_, text) => {
    expect(() => core.replayPolicy(text)).not.toThrow();
  });

  test("a vector whose recorded version is changed fails", () => {
    const changed = all[0][1].replace('version = "sha256:', 'version = "sha256:0');
    expect(changed).not.toBe(all[0][1]);
    expect(() => core.replayPolicy(changed)).toThrow(/the version hashes to/);
  });

  test("a vector whose recorded hash of a part is changed fails", () => {
    const changed = all[0][1].replace('hash = "sha256:', 'hash = "sha256:0');
    expect(changed).not.toBe(all[0][1]);
    expect(() => core.replayPolicy(changed)).toThrow(/the parts are/);
  });
});
