// The phone app's script (src/phone/web/phone.js) in No certificate mode:
// served over plain http, the page is no secure context, so the browser
// leaves out crypto.randomUUID. A send's client_id must not need it.   bun test qa/plain
import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";

const SOURCE = readFileSync(join(import.meta.dir, "../../src/phone/web/phone.js"), "utf8");

/** A top-level function of phone.js, run against the given `crypto`. */
function phoneFunction(name: string, crypto: unknown) {
  const start = SOURCE.indexOf(`function ${name}(`);
  if (start < 0) throw new Error(`phone.js has no function ${name}`);
  for (let i = SOURCE.indexOf("{", start), depth = 0; i < SOURCE.length; i++) {
    if (SOURCE[i] === "{") depth++;
    if (SOURCE[i] === "}" && --depth === 0) return new Function("crypto", `${SOURCE.slice(start, i + 1)}\nreturn ${name};`)(crypto);
  }
  throw new Error(`phone.js: ${name} is not closed`);
}

const UUID_V4 = /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/;

describe("REQ-047 the phone app over plain http", () => {
  /* REQ-047: In a page that is no secure context (crypto.randomUUID absent), the app still makes a send's client_id: a v4 UUID, new each time. */
  test("client_id without crypto.randomUUID", () => {
    const insecure = { getRandomValues: (a: Uint8Array) => crypto.getRandomValues(a) };
    const newId = phoneFunction("newId", insecure);
    const ids = Array.from({ length: 200 }, () => newId());
    for (const id of ids) expect(id).toMatch(UUID_V4);
    expect(new Set(ids).size).toBe(ids.length);
  });

  /* REQ-047: crypto.subtle (absent over plain http) is used only on the certificate path: the key (phoneKey), its sign-in (signIn) and start's https check; and by sha256Hex (REQ-051) only where it exists, else the vendored noble sha256. Plain mode's own scripts never use it. */
  test("crypto.subtle only on the certificate path", () => {
    const owners = new Set<string>();
    let owner = "";
    for (const line of SOURCE.split("\n")) {
      const fn = line.match(/^(?:async )?function (\w+)\(/);
      if (fn) owner = fn[1];
      if (line.includes("crypto.subtle") && !/^\s*(\/\/|\*)/.test(line)) owners.add(owner); // code, not a comment
    }
    expect([...owners].sort()).toEqual(["phoneKey", "sha256Hex", "signIn", "start"]);
    const sha = SOURCE.slice(SOURCE.indexOf("async function sha256Hex("), SOURCE.indexOf("\n}\n", SOURCE.indexOf("async function sha256Hex(")));
    expect(sha).toContain("if (globalThis.crypto && crypto.subtle)");
    expect(sha).toContain('await import("@noble/hashes/sha2.js")');
    for (const file of ["pair.js", "plain.js", "wire.js"]) {
      expect(readFileSync(join(import.meta.dir, "../../src/phone/web/plain", file), "utf8")).not.toContain("crypto.subtle");
    }
  });

  /* REQ-047: The app calls crypto.randomUUID nowhere, since a plain-http page lacks it. */
  test("no crypto.randomUUID call", () => {
    expect(SOURCE.split("\n").filter((line) => /randomUUID\s*\(/.test(line))).toEqual([]);
  });
});
