// What the Wasm build refuses: arguments that are not a project's files, a
// path outside the project, a request that is not a decision, and a
// timestamp that is not an instant in the stored spelling.

import { join } from "node:path";

import { expect, test } from "vitest";

import { core, filesOf, repository } from "./core.js";

const aocs = () => filesOf(join(repository, "tests/fixtures/aocs"));

const request = JSON.stringify({
  target: null,
  view_hash: null,
  decision: { label: "release", comment: "why", hold: "x" },
});

test("files that are not a Map are refused", () => {
  expect(() => core.page({} as Map<string, Uint8Array>, undefined)).toThrow(TypeError);
});

test("a file that is not a Uint8Array is refused", () => {
  const files = aocs();
  files.set("inka.toml", "text" as unknown as Uint8Array);
  expect(() => core.page(files, undefined)).toThrow(/is not a Uint8Array/);
});

test("a path outside the project is refused", () => {
  const files = aocs();
  files.set("../escape", new Uint8Array());
  expect(() => core.page(files, undefined)).toThrow(/not a path inside the project/);
  expect(() => core.decide(files, "e2e", request, "2026-12-15T09:00:00Z")).toThrow(
    /not a path inside the project/,
  );
});

test("a request that is not a decision is refused", () => {
  expect(() => core.decide(aocs(), "e2e", "{}", "2026-12-15T09:00:00Z")).toThrow(TypeError);
});

test("a timestamp that is not an instant in the stored spelling is refused", () => {
  expect(() => core.decide(aocs(), "e2e", request, "2026-12-15 09:00")).toThrow(
    /RFC3339 UTC timestamp/,
  );
});

test("a project with no files is a page that says why, not a failure", () => {
  const page = JSON.parse(core.page(new Map(), undefined));
  expect(page.kind).toBe("rejected");
});

test("a certificate no issuer key gave is refused", () => {
  expect(() => core.page(aocs(), undefined, "ssh-ed25519-cert-v01@openssh.com AAAA")).toThrow(
    /the certificate does not hold/,
  );
});

test("a queue choice that names no state or order is refused", () => {
  expect(() => core.page(aocs(), "e2e", undefined, '{"state":["nowhere"]}')).toThrow(
    /no review state is named `nowhere`/,
  );
  expect(() => core.page(aocs(), "e2e", undefined, '{"order":"sideways"}')).toThrow(
    /no order is named `sideways`/,
  );
  expect(() => core.page(aocs(), "e2e", undefined, '{"colour":[]}')).toThrow(TypeError);
});
