// Before any test: the Wasm build must be there, and the native build
// writes what it computes from the fixtures into tests/native/, afresh on
// each run, so the two are compared on the fixtures as they are now.

import { spawnSync } from "node:child_process";
import { existsSync, rmSync } from "node:fs";
import { fileURLToPath } from "node:url";

export function setup(): void {
  const root = fileURLToPath(new URL("..", import.meta.url));
  if (!existsSync(new URL("../pkg-test/inka_core_wasm_bg.wasm", import.meta.url))) {
    throw new Error("the Wasm build is missing; run `npm run build:test` first");
  }
  const native = fileURLToPath(new URL("./native", import.meta.url));
  rmSync(native, { recursive: true, force: true });
  const result = spawnSync(
    "cargo",
    ["run", "--locked", "--quiet", "-p", "inka-core-wasm", "--example", "native", "--", native],
    { cwd: root, encoding: "utf8" },
  );
  if (result.status !== 0) {
    throw new Error(`the native build failed:\n${result.stdout}${result.stderr}`);
  }
}
