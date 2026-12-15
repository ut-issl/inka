// The Wasm build, loaded in Node: the package is built for the web
// (`--target web`), so the module is handed its bytes instead of being
// fetched.

import { readdirSync, readFileSync, statSync } from "node:fs";
import { join, relative, sep } from "node:path";
import { fileURLToPath } from "node:url";

import * as core from "../pkg-test/inka_core_wasm.js";

core.initSync({
  module: readFileSync(new URL("../pkg-test/inka_core_wasm_bg.wasm", import.meta.url)),
});

export { core };

/** The root of the repository. */
export const repository = fileURLToPath(new URL("../../..", import.meta.url));

/** Every file under `dir`, by its path relative to `dir` written with `/`. */
export function filesOf(dir: string): Map<string, Uint8Array> {
  const files = new Map<string, Uint8Array>();
  const walk = (current: string) => {
    for (const name of readdirSync(current).sort()) {
      const path = join(current, name);
      if (statSync(path).isDirectory()) {
        walk(path);
      } else {
        files.set(relative(dir, path).split(sep).join("/"), new Uint8Array(readFileSync(path)));
      }
    }
  };
  walk(dir);
  return files;
}
