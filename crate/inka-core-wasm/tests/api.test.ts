// What the Wasm build refuses: arguments that are not a project's files, a
// path outside the project, a request that is not a decision, and a
// timestamp that is not an instant in the stored spelling.

import { readFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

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

test("the tags and namespaces of a choice reach the queue", () => {
  const whole = JSON.parse(core.page(aocs(), "e2e"));
  expect(whole.queue.walk.length).toBeGreaterThan(0);
  const choice = (tag: string[], namespace: string[]) =>
    JSON.parse(core.page(aocs(), "e2e", undefined, JSON.stringify({ state: [], tag, namespace })));

  // No node of aocs carries the tag, so the queue under it is empty.
  const tagged = choice(["no-such-tag"], []);
  expect(tagged.listing.tags).toEqual(["no-such-tag"]);
  expect(tagged.listing.namespaces).toEqual([]);
  expect(tagged.queue.walk).toEqual([]);

  // Every node of aocs is in the root namespace, so the queue under it is whole.
  const rooted = choice([], [""]);
  expect(rooted.listing.tags).toEqual([]);
  expect(rooted.listing.namespaces).toEqual([""]);
  expect(rooted.queue.walk).toEqual(whole.queue.walk);

  // A namespace no node is in narrows the queue to nothing.
  const elsewhere = choice([], ["elsewhere"]);
  expect(elsewhere.listing.namespaces).toEqual(["elsewhere"]);
  expect(elsewhere.queue.walk).toEqual([]);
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

test("an instant before 1970 is refused under a certificate, a fraction of a second included", () => {
  // The certificate of a session that signs, as the native build wrote it.
  const certificate = readFileSync(
    fileURLToPath(new URL("./native/aocs/certificate", import.meta.url)),
    "utf8",
  );
  for (const timestamp of ["1969-12-31T23:59:59.5Z", "1969-12-31T23:59:59Z"]) {
    expect(() => core.decide(aocs(), "iwata", request, timestamp, certificate)).toThrow(
      /a timestamp before 1970/,
    );
    expect(() => core.start(aocs(), "iwata", timestamp, certificate)).toThrow(
      /a timestamp before 1970/,
    );
  }
});
