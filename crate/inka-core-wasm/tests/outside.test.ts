// A key held outside the core — as a browser holds one, in WebCrypto, where
// it cannot be read out — signs what the Wasm build hands it, raw, and the
// Wasm build wraps the signature: the records and the sshsig are those a key
// the core holds makes, byte for byte.

import { existsSync, readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

import { describe, expect, test } from "vitest";

import { core, filesOf } from "./core.js";

const native = fileURLToPath(new URL("./native", import.meta.url));
const text = (path: string) => readFileSync(path, "utf8");

/**
 * The ed25519 key of the 32-byte seed `seed`, imported into WebCrypto as a
 * browser holds one: it signs, and cannot be exported.
 */
async function keyOf(seed: number): Promise<{ sign: CryptoKey; raw: Uint8Array }> {
  // PKCS #8 of an ed25519 key: the fixed prefix, then the 32 bytes of seed.
  const pkcs8 = new Uint8Array([
    0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04, 0x20,
    ...new Array(32).fill(seed),
  ]);
  const sign = await crypto.subtle.importKey("pkcs8", pkcs8, { name: "Ed25519" }, false, ["sign"]);
  // The public half is read from a pair WebCrypto lets export.
  const exportable = await crypto.subtle.importKey("pkcs8", pkcs8, { name: "Ed25519" }, true, ["sign"]);
  const jwk = await crypto.subtle.exportKey("jwk", exportable);
  const raw = new Uint8Array(Buffer.from(jwk.x!, "base64url"));
  return { sign, raw };
}

async function signRaw(key: CryptoKey, data: Uint8Array): Promise<Uint8Array> {
  // A copy on an ArrayBuffer of its own, as WebCrypto types its input.
  return new Uint8Array(await crypto.subtle.sign({ name: "Ed25519" }, key, new Uint8Array(data)));
}

/** The record lines of `content` whose `sig` is `-`. */
const drafts = (content: string) =>
  content.split("\n").filter((line) => line.includes('"sig":"-"'));

/** The fixtures where both sessions, the one holding the certificate alone and the one holding the key, recorded. */
const decided = readdirSync(native)
  .filter((name) => existsSync(join(native, name, "decide-keyed", "writes")))
  .sort();

test("a fixture has the decision of both sessions", () => {
  expect(decided.length).toBeGreaterThan(0);
});

describe.each(decided)("%s", (fixture) => {
  test("the drafts, signed outside the core, are the records the key signs inside it", async () => {
    const { sign } = await keyOf(3);
    const signedWrites = filesOf(join(native, fixture, "decide-signed", "writes"));
    const keyedWrites = filesOf(join(native, fixture, "decide-keyed", "writes"));
    expect([...signedWrites.keys()].sort()).toEqual([...keyedWrites.keys()].sort());
    let signedAny = false;
    for (const [path, content] of signedWrites) {
      const draftedText = Buffer.from(content).toString("utf8");
      const keyedText = Buffer.from(keyedWrites.get(path)!).toString("utf8");
      const lines = draftedText.split("\n");
      const completed: string[] = [];
      for (const line of lines) {
        if (!line.includes('"sig":"-"')) {
          completed.push(line);
          continue;
        }
        const data = core.recordToSign(line);
        completed.push(core.recordWithSignature(line, await signRaw(sign, data)));
        signedAny = true;
      }
      expect(completed.join("\n"), path).toBe(keyedText);
      expect(drafts(completed.join("\n"))).toEqual([]);
    }
    expect(signedAny).toBe(true);
  });
});

describe("a record v3", () => {
  const record = (name: string) => text(join(native, "files", "record-v3", name));

  test("on a node, signed outside the core, is the record the key signs inside it", async () => {
    const { sign } = await keyOf(3);
    const draft = record("draft");
    expect(JSON.parse(draft)).toMatchObject({ v: 3, sig: "-" });
    const completed = core.recordWithSignature(draft, await signRaw(sign, core.recordToSign(draft)));
    expect(completed).toBe(record("signed"));
    expect(drafts(completed)).toEqual([]);
  });

  test("on a part of the policy is signed by neither export", async () => {
    const { sign } = await keyOf(3);
    const draft = record("part-draft");
    expect(JSON.parse(draft)).toMatchObject({ v: 3, target: "policy:list", sig: "-" });
    expect(() => core.recordToSign(draft)).toThrow(
      "a record on a part of the policy is not signed here",
    );
    // A signature over the bytes of another draft: it is not looked at.
    const signature = await signRaw(sign, core.recordToSign(record("draft")));
    expect(() => core.recordWithSignature(draft, signature)).toThrow(
      "a record on a part of the policy is not signed here",
    );
  });
});

describe("a signature made outside", () => {
  const fixture = decided[0];
  const line = () => {
    const writes = filesOf(join(native, fixture, "decide-signed", "writes"));
    for (const content of writes.values()) {
      const [draft] = drafts(Buffer.from(content).toString("utf8"));
      if (draft) {
        return draft;
      }
    }
    throw new Error("no draft");
  };

  test("by another key, or over other bytes, is refused", async () => {
    const other = await keyOf(4);
    const { sign } = await keyOf(3);
    const draft = line();
    expect(() =>
      core.recordWithSignature(draft, new Uint8Array(64)),
    ).toThrow(/does not verify/);
    await expect(
      signRaw(other.sign, core.recordToSign(draft)).then((sig) => core.recordWithSignature(draft, sig)),
    ).rejects.toThrow(/does not verify/);
    await expect(
      signRaw(sign, new TextEncoder().encode("other bytes")).then((sig) =>
        core.recordWithSignature(draft, sig),
      ),
    ).rejects.toThrow(/does not verify/);
  });

  test("under a certificate of no issuer key, or one no longer valid, is refused though the key signs it", async () => {
    const { sign } = await keyOf(3);
    for (const name of ["certificate-untrusted", "certificate-expired"]) {
      const certificate = text(join(native, "files", name)).trim();
      const draft = line().replace(/"cert":"[^"]*"/, `"cert":${JSON.stringify(certificate)}`);
      expect(draft, name).toContain(certificate);
      // The key of the certificate signs the draft: the signature itself holds.
      const signature = await signRaw(sign, core.recordToSign(draft));
      expect(() => core.recordWithSignature(draft, signature), name).toThrow(
        /the signed record does not verify/,
      );
    }
  });

  test("is asked only for a record that waits for its signature", async () => {
    const keyed = filesOf(join(native, fixture, "decide-keyed", "writes"));
    const signedLine = [...keyed.values()]
      .flatMap((content) => Buffer.from(content).toString("utf8").split("\n"))
      .find((candidate) => candidate.includes('"sig":"') && !candidate.includes('"sig":"-"'))!;
    expect(() => core.recordToSign(signedLine)).toThrow(/sig/);
  });

  test("makes the sshsig a request to the issuer carries", async () => {
    const { sign, raw } = await keyOf(3);
    const challenge = new TextEncoder().encode("0123456789abcdef");
    const namespace = "certificate-request@inka-project.org";
    const sig = await signRaw(sign, core.signedData(namespace, challenge));
    const sshsig = Buffer.from(core.sshsig(raw, namespace, challenge, sig), "base64");
    // The armoured form's binary: the magic, then the version 1.
    expect(sshsig.subarray(0, 6).toString("latin1")).toBe("SSHSIG");
    expect(sshsig.readUInt32BE(6)).toBe(1);
    // The certificate in the fixtures certifies this key.
    expect(text(join(native, fixture, "certificate"))).toMatch(/^ssh-ed25519-cert-v01@openssh\.com /);
    expect(core.publicKeyLine(raw)).toMatch(/^ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAI/);
    expect(() => core.sshsig(raw, namespace, new TextEncoder().encode("other"), sig)).toThrow(
      /does not verify/,
    );
    expect(() => core.publicKeyLine(raw.subarray(0, 31))).toThrow();
  });
});
