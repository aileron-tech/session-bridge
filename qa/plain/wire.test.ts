// The phone's protocol bytes (src/phone/web/plain/wire.js) against the
// bridge's vectors (tests/vectors/phone-plain-v1.json, written by
// src/phone/plain/wire.rs): the vectors are the contract.   bun test qa/plain
import { beforeAll, describe, expect, test } from "bun:test";
import vectors from "../../tests/vectors/phone-plain-v1.json";
import { primitives } from "./noble";

const hex = (text: string) => Uint8Array.from(text.match(/../g) ?? [], (b) => parseInt(b, 16));
const toHex = (bytes: Uint8Array) => Buffer.from(bytes).toString("hex");
const utf8 = (text: string) => new TextEncoder().encode(text);
const { inputs: i, outputs: o } = vectors;

let w: any;
let nb: any;
beforeAll(async () => {
  nb = await primitives();
  const { makeWire } = await import("../../src/phone/web/plain/wire.js");
  w = makeWire(nb);
});

describe("REQ-047 phone protocol v1, phone side", () => {
  /* REQ-047: The phone derives the same keys, fingerprints and code text as the bridge. */
  test("keys, fingerprints and the code text", () => {
    expect(toHex(w.publicKey(hex(i.bridge_seed)))).toBe(o.bridge_pub);
    expect(toHex(w.publicKey(hex(i.phone_seed)))).toBe(o.phone_pub);
    expect(w.fingerprint(hex(o.bridge_pub))).toBe(o.fp);
    expect(w.fingerprint(hex(o.phone_pub))).toBe(o.phone_id);
    expect(w.codeText(hex(i.code))).toBe(o.code_text);
    for (const text of [o.code_text, o.code_text.replaceAll("-", ""), o.code_text.toLowerCase(), o.code_text.replaceAll("-", " ")]) {
      expect(toHex(w.parseCode(text))).toBe(i.code);
    }
    // I and L read as 1, O as 0 (the code text holds 0 and 1).
    expect(toHex(w.parseCode(o.code_text.replaceAll("0", "O").replaceAll("1", "l")))).toBe(i.code);
  });

  /* REQ-047: Pairing confirmation: transcript, confirmation key, both MACs, the status MAC, and the bridge's accept signature. */
  test("pairing transcript, MACs and the accept signature", () => {
    const T = w.pairTranscript(hex(o.bridge_pub), hex(o.phone_pub), hex(i.nonce_p), hex(i.nonce_b), i.origin.toUpperCase(), i.name);
    expect(toHex(T)).toBe(o.T);
    const kc = w.confirmKey(hex(i.code));
    expect(toHex(kc)).toBe(o.Kc);
    expect(toHex(w.pairMac(kc, "phone", T))).toBe(o.mac_p);
    expect(toHex(w.pairMac(kc, "bridge", T))).toBe(o.mac_b);
    expect(toHex(w.pairMac(kc, "status", T))).toBe(o.status_mac);
    expect(() => w.verifyPairMac(kc, "bridge", T, hex(o.mac_b))).not.toThrow();
    expect(() => w.verifyPairMac(kc, "bridge", T, hex(o.mac_p))).toThrow(w.WireError);
    expect(toHex(w.sign(hex(i.bridge_seed), w.pairOkMessage(T)))).toBe(o.pair_ok_sig);
    expect(() => w.verify(hex(o.bridge_pub), w.pairOkMessage(T), hex(o.pair_ok_sig))).not.toThrow();
  });

  /* REQ-047: Session open: the RFC 7748 exchange gives K both ways; M_open, M_ok, both signatures, the salt and the per-direction keys match. */
  test("session open and the session keys", () => {
    expect(toHex(nb.x25519.getPublicKey(hex(i.eph_p_private)))).toBe(i.eph_p);
    expect(toHex(nb.x25519.getPublicKey(hex(i.eph_b_private)))).toBe(i.eph_b);
    expect(toHex(w.shared(hex(i.eph_p_private), hex(i.eph_b)))).toBe(i.shared);
    expect(toHex(w.shared(hex(i.eph_b_private), hex(i.eph_p)))).toBe(i.shared);

    const mOpen = w.openMessage(hex(o.bridge_pub), hex(i.eph_p), hex(i.challenge), i.origin);
    expect(toHex(mOpen)).toBe(o.M_open);
    const sigP = w.sign(hex(i.phone_seed), mOpen);
    expect(toHex(sigP)).toBe(o.sig_p);
    expect(w.openRequest({ phone: o.phone_id, eph: hex(i.eph_p), challenge: hex(i.challenge), sig: sigP })).toBe(o.open_request);

    const reply = w.parseOpenReply(o.open_reply);
    expect(toHex(reply.session)).toBe(i.session_id);
    expect(toHex(reply.eph)).toBe(i.eph_b);
    const mOk = w.openOkMessage(mOpen, reply.eph, reply.session);
    expect(toHex(mOk)).toBe(o.M_ok);
    expect(toHex(reply.sig)).toBe(o.sig_b);
    expect(() => w.verify(hex(o.bridge_pub), mOk, reply.sig)).not.toThrow();
    expect(toHex(nb.sha256(mOk))).toBe(o.salt);

    const keys = w.deriveKeys(hex(i.shared), mOk);
    expect(toHex(keys.p2b)).toBe(o.k_p2b);
    expect(toHex(keys.b2p)).toBe(o.k_b2p);
    expect(() => w.deriveKeys(new Uint8Array(32), mOk)).toThrow("key exchange gave an all-zero value");
  });

  /* REQ-047: A call: nonce, AAD, ciphertext, signature and envelope of the request; the reply opens to the bridge's plaintext. */
  test("a sealed, signed request and its reply", () => {
    const session = hex(i.session_id);
    expect(toHex(w.nonce(i.n))).toBe(o.nonce_1);
    expect(toHex(w.aad("request", session, i.n))).toBe(o.aad_req);
    expect(toHex(w.aad("reply", session, i.n))).toBe(o.aad_rep);

    const call = w.sealSigned(hex(o.k_p2b), hex(i.phone_seed), "request", session, i.n, utf8(i.request_plaintext));
    expect(toHex(call.c)).toBe(o.c_req);
    expect(toHex(call.sig)).toBe(o.sig_req);
    expect(w.encode(call)).toBe(o.call);

    const reply = w.parseReply(o.call_reply, 1 << 20);
    expect(toHex(reply.c)).toBe(o.c_rep);
    expect(toHex(reply.sig)).toBe(o.sig_rep);
    const plain = w.openSigned(hex(o.k_b2p), hex(o.bridge_pub), "reply", session, reply);
    expect(new TextDecoder().decode(plain)).toBe(i.reply_plaintext);

    // The bridge's side of the same request, for parity.
    const parsed = w.parseRequest(o.call, 1 << 20);
    expect(new TextDecoder().decode(w.openSigned(hex(o.k_p2b), hex(o.phone_pub), "request", session, parsed))).toBe(i.request_plaintext);
  });

  /* REQ-047: AC-12: a reply changed on the way (a flipped bit in c or sig, another n, a wrong key) is refused, never opened. */
  test("a changed reply is refused", () => {
    const session = hex(i.session_id);
    const reply = w.parseReply(o.call_reply, 1 << 20);
    const flip = (bytes: Uint8Array, at = 0) => { const copy = bytes.slice(); copy[at] ^= 1; return copy; };
    expect(() => w.openSigned(hex(o.k_b2p), hex(o.bridge_pub), "reply", session, { ...reply, c: flip(reply.c) })).toThrow("bad tag");
    expect(() => w.openSigned(hex(o.k_b2p), hex(o.bridge_pub), "reply", session, { ...reply, sig: flip(reply.sig) })).toThrow("bad signature");
    expect(() => w.openSigned(hex(o.k_b2p), hex(o.bridge_pub), "reply", session, { ...reply, n: 2 })).toThrow("bad tag");
    expect(() => w.openSigned(hex(o.k_p2b), hex(o.bridge_pub), "reply", session, reply)).toThrow("bad tag");
    expect(() => w.openSigned(hex(o.k_b2p), hex(o.phone_pub), "reply", session, reply)).toThrow("bad signature");
  });

  /* REQ-047: Every negative case of the vectors is refused with the bridge's error text. */
  test("negative cases", () => {
    const session = hex(i.session_id);
    for (const neg of vectors.negative as any[]) {
      const attempt = () => {
        if (neg.b64u !== undefined) return w.parseB64u(neg.b64u);
        if (neg.code_text !== undefined) return w.parseCode(neg.code_text);
        if (neg.name !== undefined) return w.checkName(neg.name);
        return w.openSigned(hex(o.k_p2b), hex(o.phone_pub), "request", session, w.parseRequest(neg.call, 1 << 20));
      };
      expect(attempt, neg.case).toThrow(neg.error);
    }
  });

  /* REQ-047: The phone's name follows REQ-036's rule and is sent exactly as bound into T. */
  test("phone names", () => {
    for (const ok of ["a", "Test iPhone", "x".repeat(40), "Ivan's phone"]) expect(w.checkName(ok)).toBe(ok);
    for (const bad of ["", " lead", "trail ", "x".repeat(41), "tab\there", "line\nbreak"]) expect(() => w.checkName(bad)).toThrow("invalid phone name");
  });

  /* REQ-047: Envelopes are parsed strictly: exact fields, version 1, lengths, and a counter in 1..2^53-1. */
  test("strict envelopes", () => {
    const reply = JSON.parse(o.call_reply);
    const text = (change: object) => JSON.stringify({ ...reply, ...change });
    expect(() => w.parseReply(text({ extra: 1 }), 1 << 20)).toThrow("invalid envelope: fields");
    expect(() => w.parseReply(text({ v: 2 }), 1 << 20)).toThrow("invalid envelope: version");
    expect(() => w.parseReply(text({ n: -1 }), 1 << 20)).toThrow("invalid counter");
    expect(() => w.parseReply(text({ n: 1.5 }), 1 << 20)).toThrow("invalid counter");
    expect(() => w.parseReply(text({ sig: "AAAA" }), 1 << 20)).toThrow("invalid envelope: signature length");
    expect(() => w.parseReply(text({ c: "AAAA" }), 1 << 20)).toThrow("invalid envelope: ciphertext length");
    expect(() => w.parseReply(o.call_reply, 20)).toThrow("invalid envelope: ciphertext length");
    expect(() => w.parseB64u("AB+/")).toThrow("invalid base64url");
    expect(() => w.parseB64u("AR")).toThrow("invalid base64url"); // non-canonical trailing bits
    expect(() => w.parseB64u("A")).toThrow("invalid base64url");
  });
});
