// The frozen golden vectors of the hash and of the record replay under the
// Wasm build, through the same replays the native build runs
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
