// The phone's no-certificate client (src/phone/web/plain/plain.js) against a
// stand-in bridge built from the same protocol (plain/wire.js), so pairing,
// sessions and calls run without a browser.   bun test qa/plain
import { beforeAll, describe, expect, test } from "bun:test";
import { primitives } from "./noble";

class Refused extends Error {
  constructor(public status: number, message: string, public retryAfter = 0) { super(message); }
}
const ORIGIN = "192.168.1.10:47822";
const random = (n: number) => crypto.getRandomValues(new Uint8Array(n));
const utf8 = (text: string) => new TextEncoder().encode(text);
const fromUtf8 = (bytes: Uint8Array) => new TextDecoder().decode(bytes);

let nb: any;
let w: any;
let plain: any;
beforeAll(async () => {
  nb = await primitives();
  w = (await import("../../src/phone/web/plain/wire.js")).makeWire(nb);
  plain = await import("../../src/phone/web/plain/plain.js");
});

/** A stand-in bridge: one pairing offer, sessions, calls that echo. Knobs
 * change one thing at a time. */
function bridge(knobs: { wrongKey?: boolean; wrongMac?: boolean; refuse?: boolean; goneOnce?: boolean; goneAfterRun?: boolean; tamper?: boolean; pendingPolls?: number } = {}) {
  const seed = random(32);
  const pub = w.publicKey(seed);
  const code = random(16);
  const bodies: string[] = [];
  const executed: any[] = [];
  const counters: number[] = [];
  let pairing: any = null;
  let pinned: Uint8Array | null = null;
  let polls = 0;
  const sessions = new Map<string, any>();
  let challenge: Uint8Array | null = null;
  let gone = knobs.goneOnce ?? false;

  const json = (status: number, body: unknown) => new Response(JSON.stringify(body), { status, headers: { "Content-Type": "application/json" } });
  async function fetch(path: string, init: any = {}) {
    const body = init.body ?? "";
    bodies.push(`${path} ${body}`);
    const req = body ? JSON.parse(body) : null;
    switch (path) {
      case "/pair/start": {
        const otherPub = knobs.wrongKey ? w.publicKey(random(32)) : pub;
        pairing = { phonePub: w.parseB64u(req.phone_pub), nonceP: w.parseB64u(req.nonce), nonceB: random(32), name: w.checkName(req.name) };
        pairing.T = w.pairTranscript(pub, pairing.phonePub, pairing.nonceP, pairing.nonceB, ORIGIN, pairing.name);
        pairing.kc = w.confirmKey(code);
        return json(200, { v: 1, bridge_pub: w.b64u(otherPub), nonce: w.b64u(pairing.nonceB) });
      }
      case "/pair/confirm": {
        w.verifyPairMac(pairing.kc, "phone", pairing.T, w.parseB64u(req.mac));
        const mac = knobs.wrongMac ? random(32) : w.pairMac(pairing.kc, "bridge", pairing.T);
        return json(200, { v: 1, mac: w.b64u(mac) });
      }
      case "/pair/status": {
        w.verifyPairMac(pairing.kc, "status", pairing.T, w.parseB64u(req.mac));
        if (polls++ < (knobs.pendingPolls ?? 1)) return json(200, { v: 1, state: "pending" });
        if (knobs.refuse) return json(200, { v: 1, state: "refused" });
        pinned = pairing.phonePub;
        return json(200, { v: 1, state: "accepted", sig: w.b64u(w.sign(seed, w.pairOkMessage(pairing.T))) });
      }
      case "/s/challenge":
        challenge = random(32);
        return json(200, { v: 1, challenge: w.b64u(challenge) });
      case "/s/open": {
        if (!pinned || req.phone !== w.fingerprint(pinned)) return new Response("", { status: 401 });
        const mOpen = w.openMessage(pub, w.parseB64u(req.eph), challenge, ORIGIN);
        w.verify(pinned, mOpen, w.parseB64u(req.sig));
        const ephSecret = random(32);
        const ephB = nb.x25519.getPublicKey(ephSecret);
        const id = random(16);
        const mOk = w.openOkMessage(mOpen, ephB, id);
        const keys = w.deriveKeys(w.shared(ephSecret, w.parseB64u(req.eph)), mOk);
        sessions.set(w.b64u(id), { id, keys, last: 0 });
        return new Response(JSON.stringify({ eph: w.b64u(ephB), s: w.b64u(id), sig: w.b64u(w.sign(seed, mOk)), v: 1 }), { status: 200 });
      }
      case "/s/call": {
        const sealed = w.parseRequest(body, 1 << 20);
        const session = sessions.get(w.b64u(sealed.session));
        if (!session || gone) {
          gone = false;
          sessions.clear();
          return new Response("", { status: 401 });
        }
        if (sealed.n <= session.last) return new Response("", { status: 400 });
        const request = JSON.parse(fromUtf8(w.openSigned(session.keys.p2b, pinned, "request", session.id, sealed)));
        session.last = sealed.n;
        counters.push(sealed.n);
        executed.push(request);
        if (knobs.goneAfterRun) {
          knobs.goneAfterRun = false;
          return new Response("", { status: 401 });
        }
        const answer = utf8(JSON.stringify({ status: 200, body: { result: "echo", request } }));
        const reply = w.sealSigned(session.keys.b2p, seed, "reply", session.id, sealed.n, answer);
        if (knobs.tamper) reply.c[0] ^= 1;
        return new Response(w.encode(reply), { status: 200 });
      }
    }
    return new Response("", { status: 404 });
  }
  return { fetch, code, fp: w.fingerprint(pub), bodies, executed, counters, pinned: () => pinned };
}

function client(b: ReturnType<typeof bridge>) {
  let record: any = null;
  const store = { get: async () => record, put: async (r: any) => { record = r; }, remove: async () => { record = null; } };
  const made = plain.makeClient({ fetch: b.fetch, origin: () => ORIGIN, store, random, Refused, sleep: async () => {} });
  return { ...made, record: () => record };
}

describe("REQ-047 no-certificate phone client", () => {
  /* REQ-047: The phone pairs from the QR's code and fingerprint, waits for the laptop's accept, and only then stores its key; the code is in no request (AC-7). */
  test("pairs, and the code never leaves the phone", async () => {
    const b = bridge({ pendingPolls: 2 });
    const c = client(b);
    let pending = "";
    const phoneId = await c.pair({ code: w.codeText(b.code), fingerprint: b.fp, name: "Test iPhone", onPending: (id: string) => { pending = id; } });
    expect(pending).toBe(phoneId);
    expect(c.record().phoneId).toBe(phoneId);
    expect(w.fingerprint(b.pinned())).toBe(phoneId);
    expect(c.record().name).toBe("Test iPhone");
    const sent = b.bodies.join("\n");
    for (const form of [w.codeText(b.code), w.codeText(b.code).replaceAll("-", ""), Buffer.from(b.code).toString("hex"), w.b64u(b.code)]) {
      expect(sent.includes(form)).toBe(false);
    }
  });

  /* REQ-047: A name the bridge would refuse is refused on the phone before any request, so no code is spent. */
  test("a bad name sends nothing", async () => {
    const b = bridge();
    const c = client(b);
    await expect(c.pair({ code: w.codeText(b.code), fingerprint: b.fp, name: " Test", onPending: () => {} })).rejects.toThrow("invalid phone name");
    expect(b.bodies.length).toBe(0);
  });

  /* REQ-047: A bridge key that is not the QR's fingerprint stops pairing with an error and stores nothing (AC-8). */
  test("a wrong bridge key stops pairing", async () => {
    const b = bridge({ wrongKey: true });
    const c = client(b);
    await expect(c.pair({ code: w.codeText(b.code), fingerprint: b.fp, name: "Test iPhone", onPending: () => {} })).rejects.toThrow("not the one in the QR code");
    expect(c.record()).toBe(null);
    expect(b.bodies.some((x) => x.startsWith("/pair/confirm"))).toBe(false);
  });

  /* REQ-047: A wrong bridge MAC stops pairing and stores nothing (AC-9); so does the laptop's refusal. */
  test("a wrong bridge MAC or a refusal stores nothing", async () => {
    const wrong = bridge({ wrongMac: true });
    const c1 = client(wrong);
    await expect(c1.pair({ code: w.codeText(wrong.code), fingerprint: wrong.fp, name: "Test iPhone", onPending: () => {} })).rejects.toThrow("did not confirm the code");
    expect(c1.record()).toBe(null);
    const refused = bridge({ refuse: true });
    const c2 = client(refused);
    await expect(c2.pair({ code: w.codeText(refused.code), fingerprint: refused.fp, name: "Test iPhone", onPending: () => {} })).rejects.toThrow("refused this phone");
    expect(c2.record()).toBe(null);
  });

  async function paired(knobs = {}) {
    const b = bridge(knobs);
    const c = client(b);
    await c.pair({ code: w.codeText(b.code), fingerprint: b.fp, name: "Test iPhone", onPending: () => {} });
    return { b, t: await c.transport() };
  }

  /* REQ-047: Calls open a session, go one at a time with counters 1, 2, 3 (also when started together), and carry no plaintext on the wire (AC-13). */
  test("calls are sealed, signed and in order", async () => {
    const { b, t } = await paired();
    const secret = "only-in-the-sealed-body";
    const replies = await Promise.all([1, 2, 3].map((k) => t.call({ method: "user_send", message: `${secret} ${k}`, client_id: `c-${k}` })));
    expect(replies.map((r: any) => r.request.message)).toEqual([1, 2, 3].map((k) => `${secret} ${k}`));
    expect(b.counters).toEqual([1, 2, 3]);
    expect(b.bodies.some((x) => x.includes(secret))).toBe(false);
  });

  /* REQ-047: A session the bridge no longer has (401 without an envelope) is opened again and the request is sent once more, run once. */
  test("a gone session is reopened once", async () => {
    const { b, t } = await paired({ goneOnce: true });
    const reply = await t.call({ method: "list" });
    expect(reply.result).toBe("echo");
    expect(b.executed.length).toBe(1);
    expect(b.bodies.filter((x) => x.startsWith("/s/open")).length).toBe(2);
  });

  /* REQ-047: A send whose reply an attacker replaced with a bare 401 is resent once with the same client_id, so the bridge (REQ-036's client_id handling) runs it once; a send without client_id is refused before it leaves. */
  test("a resend after a bare 401 carries the same client_id", async () => {
    const { b, t } = await paired({ goneAfterRun: true });
    const reply = await t.call({ method: "user_send", session_id: "s1", message: "deploy", client_id: "c-1" });
    expect(reply.result).toBe("echo");
    expect(b.executed.map((r: any) => r.client_id)).toEqual(["c-1", "c-1"]);
    const before = b.bodies.length;
    for (const method of ["user_send", "channel_send"]) {
      await expect(t.call({ method, message: "no id" })).rejects.toThrow("client_id");
    }
    expect(b.bodies.length).toBe(before);
  });

  /* REQ-047: A reply changed on the way is refused with an error, never shown (AC-12). */
  test("a changed reply is refused", async () => {
    const { t } = await paired({ tamper: true });
    await expect(t.call({ method: "list" })).rejects.toThrow(plain.CHANGED);
  });

  /* REQ-047: A phone the bridge no longer knows is told it is no longer paired. */
  test("an unpaired phone is told so", async () => {
    const { t } = await paired();
    await t.forget();
    expect(t.ready()).toBe(false);
    await expect(t.call({ method: "list" })).rejects.toThrow("not paired");
  });
});
