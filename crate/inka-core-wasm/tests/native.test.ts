// The Wasm build answers the bytes the native build answers, for the pages
// and the decisions of every fixture the native build wrote (global-setup).

import { existsSync, readdirSync, readFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { describe, expect, test } from "vitest";

import { core, filesOf, repository } from "./core.js";

const native = fileURLToPath(new URL("./native", import.meta.url));
const fixtures = readdirSync(native)
  .filter((name) => name !== "files")
  .sort();

const text = (path: string) => readFileSync(path, "utf8");

test("the native build wrote every fixture", () => {
  expect(fixtures).toEqual([
    "aocs",
    "dogfood",
    "holds",
    "holds-new-defeater",
    "hostile",
    "items",
    "review-loop",
  ]);
});

describe.each(fixtures)("%s", (fixture) => {
  const dir = join(native, fixture);
  // `fixture` is relative to the repository, or absolute when written outside it.
  const files = filesOf(resolve(repository, text(join(dir, "fixture"))));

  test("the page for no reviewer is the native one, byte for byte", () => {
    expect(core.page(files, undefined)).toBe(text(join(dir, "page--.json")));
  });

  test("the page of a reviewer is the native one, byte for byte", () => {
    expect(core.page(files, "e2e")).toBe(text(join(dir, "page-e2e.json")));
  });

  test("the page of a session that signs is the native one, byte for byte", () => {
    const certificate = text(join(dir, "certificate"));
    expect(core.page(files, undefined, certificate)).toBe(
      text(join(dir, "page-iwata-signed.json")),
    );
  });

  test("the page with a chosen queue is the native one, byte for byte", () => {
    expect(core.page(files, "e2e", undefined, text(join(dir, "choice.json")))).toBe(
      text(join(dir, "page-chosen.json")),
    );
  });

  test("the preview of a text is the native one, byte for byte", () => {
    const namespace = text(join(dir, "preview-namespace"));
    expect(
      core.preview(files, text(join(dir, "preview.txt")), namespace === "" ? undefined : namespace),
    ).toBe(text(join(dir, "preview.json")));
  });

  test("the image files of the figures are the native ones", () => {
    expect(JSON.stringify(core.figureFiles(files))).toBe(text(join(dir, "figure-files.json")));
  });

  for (const start of ["start-e2e", "start-signed"]) {
    const started = join(dir, start);
    const signed = start === "start-signed";
    test(`${start}: what the start placed and the files written are the native ones`, () => {
      const answer = core.start(
        files,
        signed ? "iwata" : "e2e",
        "2026-12-15T09:00:00Z",
        signed ? text(join(dir, "certificate")) : undefined,
      );
      expect(answer.started).toBe(text(join(started, "started.json")));
      const written = existsSync(join(started, "writes"))
        ? filesOf(join(started, "writes"))
        : new Map<string, Uint8Array>();
      expect([...answer.writes.keys()].sort()).toEqual([...written.keys()].sort());
      for (const [path, content] of written) {
        expect(Buffer.from(answer.writes.get(path)!).equals(Buffer.from(content)), path).toBe(true);
      }
    });
  }

  test.runIf(fixture === "holds-new-defeater")("a start places a hold on the new defeater", () => {
    const said = JSON.parse(text(join(dir, "start-e2e", "started.json")));
    expect(said.holds).toEqual([{ covering: false, target: "fiat:worry" }]);
    expect(said.failed).toBeNull();
  });

  for (const decision of ["decide-accepted", "decide-signed", "decide-until", "decide-outdated"]) {
    const decided = join(dir, decision);
    const signed = decision === "decide-signed";
    test.runIf(existsSync(decided))(
      `${decision}: the response and the files written are the native ones`,
      () => {
        const answer = core.decide(
          files,
          signed ? "iwata" : "e2e",
          text(join(decided, "request.json")),
          "2026-12-15T09:00:00Z",
          signed ? text(join(dir, "certificate")) : undefined,
        );
        expect(answer.response).toBe(text(join(decided, "response.json")));
        const written = existsSync(join(decided, "writes"))
          ? filesOf(join(decided, "writes"))
          : new Map<string, Uint8Array>();
        expect([...answer.writes.keys()].sort()).toEqual([...written.keys()].sort());
        for (const [path, content] of written) {
          expect(Buffer.from(answer.writes.get(path)!).equals(Buffer.from(content)), path).toBe(true);
        }
      },
    );
  }
});

test("an until is recorded where the project has phases and refused where it has none", () => {
  const outcomes = fixtures
    .filter((fixture) => existsSync(join(native, fixture, "decide-until")))
    .map((fixture) => {
      const decided = join(native, fixture, "decide-until");
      const request = JSON.parse(text(join(decided, "request.json")));
      const files = filesOf(resolve(repository, text(join(native, fixture, "fixture"))));
      const answer = core.decide(files, "e2e", JSON.stringify(request), "2026-12-15T09:00:00Z");
      const response = JSON.parse(answer.response);
      const lines = [...answer.writes]
        .filter(([path]) => path.endsWith(".jsonl"))
        .flatMap(([, content]) => Buffer.from(content).toString("utf8").trim().split("\n"));
      const until = lines.length === 0 ? undefined : JSON.parse(lines.at(-1)!).until;
      return { outcome: response.outcome, asked: request.decision.until, until };
    });
  // Both happen among the fixtures, and a record carries what was asked.
  expect(outcomes.map((each) => each.outcome)).toEqual(expect.arrayContaining(["recorded", "refused"]));
  for (const each of outcomes) {
    expect(each.until).toBe(each.outcome === "recorded" ? each.asked : undefined);
  }
});

test("a decision writes nothing into the files it was handed", () => {
  const files = filesOf(join(repository, "tests/fixtures/aocs"));
  const before = new Map([...files].map(([path, content]) => [path, Buffer.from(content)]));
  const request = text(join(native, "aocs", "decide-accepted", "request.json"));
  core.decide(files, "e2e", request, "2026-12-15T09:00:00Z");
  expect(files.size).toBe(before.size);
  for (const [path, content] of files) {
    expect(Buffer.from(content).equals(before.get(path)!), path).toBe(true);
  }
});
