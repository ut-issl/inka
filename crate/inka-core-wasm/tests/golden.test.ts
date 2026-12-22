// The frozen golden vectors of the hash, of the record and of the policy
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

describe("hash/v2", () => {
  const all = vectors("hash/v2");

  test("there are vectors", () => {
    expect(all.length).toBeGreaterThan(0);
  });

  test.each(all)("%s replays", (_, text) => {
    expect(() => core.replayHashV2(text)).not.toThrow();
  });

  test("a vector whose recorded hash is changed fails", () => {
    const changed = all[0][1].replace('view_hash = "sha256:', 'view_hash = "sha256:0');
    expect(() => core.replayHashV2(changed)).toThrow(/hashes to/);
  });

  test("a vector whose normalized description alone is changed fails", () => {
    const changed = all[0][1].replace('normalized = "', 'normalized = "x');
    expect(changed).not.toBe(all[0][1]);
    expect(() => core.replayHashV2(changed)).toThrow(/normalizes to/);
  });
});

describe("record/v2", () => {
  const all = vectors("record/v2");

  test("there are vectors", () => {
    expect(all.length).toBeGreaterThan(0);
  });

  test.each(all)("%s replays", (_, text) => {
    expect(() => core.replayRecordV2(text)).not.toThrow();
  });

  test("a vector whose recorded identifier is changed fails", () => {
    const changed = all[0][1].replace('id = "sha256:', 'id = "sha256:f');
    expect(() => core.replayRecordV2(changed)).toThrow(/identifier/);
  });

  test("a vector whose canonical bytes alone are changed fails", () => {
    const changed = all[0][1].replace('canonical = "{', 'canonical = "{ ');
    expect(changed).not.toBe(all[0][1]);
    expect(() => core.replayRecordV2(changed)).toThrow(/the canonical bytes are/);
  });
});

describe("hash/v3", () => {
  const all = vectors("hash/v3");

  test("there are vectors", () => {
    expect(all.length).toBeGreaterThan(0);
  });

  test.each(all)("%s replays", (_, text) => {
    expect(() => core.replayHashV3(text)).not.toThrow();
  });

  test("a vector whose recorded hash is changed fails", () => {
    const changed = all[0][1].replace('view_hash = "sha256:', 'view_hash = "sha256:0');
    expect(changed).not.toBe(all[0][1]);
    expect(() => core.replayHashV3(changed)).toThrow(/hashes to/);
  });

  test("a vector whose normalized description alone is changed fails", () => {
    const changed = all[0][1].replace('normalized = "', 'normalized = "x');
    expect(changed).not.toBe(all[0][1]);
    expect(() => core.replayHashV3(changed)).toThrow(/normalizes to/);
  });

  test("a vector of v2, which records no tags, fails", () => {
    expect(() => core.replayHashV3(vectors("hash/v2")[0][1])).toThrow(/`tags`/);
  });
});

describe("record/v3", () => {
  const all = vectors("record/v3");

  test("there are vectors on nodes and on parts", () => {
    expect(all.some(([name]) => name.startsWith("node-"))).toBe(true);
    expect(all.some(([name]) => name.startsWith("part-"))).toBe(true);
  });

  test.each(all)("%s replays", (_, text) => {
    expect(() => core.replayRecordV3(text)).not.toThrow();
  });

  test("a vector whose recorded identifier is changed fails", () => {
    const changed = all[0][1].replace('id = "sha256:', 'id = "sha256:f');
    expect(changed).not.toBe(all[0][1]);
    expect(() => core.replayRecordV3(changed)).toThrow(/identifier/);
  });

  test("a vector whose canonical bytes alone are changed fails", () => {
    const changed = all[0][1].replace('canonical = "{', 'canonical = "{ ');
    expect(changed).not.toBe(all[0][1]);
    expect(() => core.replayRecordV3(changed)).toThrow(/the canonical bytes are/);
  });
});

describe("policy/v1", () => {
  const all = vectors("policy/v1");

  test("there are vectors", () => {
    expect(all.length).toBeGreaterThan(0);
  });

  test.each(all)("%s replays", (_, text) => {
    expect(() => core.replayPolicyV1(text)).not.toThrow();
  });

  test("a vector whose recorded version is changed fails", () => {
    const changed = all[0][1].replace('version = "sha256:', 'version = "sha256:0');
    expect(changed).not.toBe(all[0][1]);
    expect(() => core.replayPolicyV1(changed)).toThrow(/the version hashes to/);
  });

  test("a vector whose recorded hash of a part is changed fails", () => {
    const changed = all[0][1].replace('hash = "sha256:', 'hash = "sha256:0');
    expect(changed).not.toBe(all[0][1]);
    expect(() => core.replayPolicyV1(changed)).toThrow(/the parts are/);
  });
});
