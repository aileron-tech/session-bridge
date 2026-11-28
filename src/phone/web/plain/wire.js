// Phone access without a certificate, protocol v1 (REQ-047): the bytes the
// phone and the bridge exchange, as src/phone/plain/wire.rs writes them; the
// contract is tests/vectors/phone-plain-v1.json. Pure: the primitives come
// from the caller (the vendored noble modules), randomness and keys too.

/** Why a message is refused; the texts are the bridge's (WireError). */
export class WireError extends Error {}

const COUNTER_MAX = 2 ** 53 - 1;
const SESSION_LEN = 16;
const SIGNATURE_LEN = 64;
const TAG_LEN = 16;
const CODE_LEN = 16;
const KEY_LEN = 32;
const CROCKFORD = "0123456789ABCDEFGHJKMNPQRSTVWXYZ";
const CODE_CHARS = 26;
const B64U = /^[A-Za-z0-9_-]*$/;
const MAC_LABELS = { phone: "phone", bridge: "bridge", status: "status" };
const DIRECTIONS = { request: "sb-req v1", reply: "sb-rep v1" };

const utf8 = (text) => new TextEncoder().encode(text);
function join(...parts) {
  const out = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
  let at = 0;
  for (const part of parts) {
    out.set(part, at);
    at += part.length;
  }
  return out;
}
/** `lp(x)`: the length of `x` as u32 big-endian, then `x`. */
export function lp(bytes) {
  const out = new Uint8Array(4 + bytes.length);
  new DataView(out.buffer).setUint32(0, bytes.length);
  out.set(bytes, 4);
  return out;
}
const asBytes = (part) => (typeof part === "string" ? utf8(part) : part);
const concat = (parts) => join(...parts.map((p) => lp(asBytes(p))));
function u64be(n) {
  const out = new Uint8Array(8);
  new DataView(out.buffer).setBigUint64(0, BigInt(n));
  return out;
}
/** Equal bytes, compared in time independent of where they differ. */
function sameBytes(a, b) {
  if (a.length !== b.length) return false;
  let diff = 0;
  for (let i = 0; i < a.length; i++) diff |= a[i] ^ b[i];
  return diff === 0;
}

/** base64url without padding. */
export function b64u(bytes) {
  let text = "";
  for (const b of bytes) text += String.fromCharCode(b);
  return btoa(text).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}
/** Strict base64url: no padding, the alphabet only, canonical trailing bits. */
export function parseB64u(text) {
  if (typeof text !== "string" || !B64U.test(text) || text.length % 4 === 1) throw new WireError("invalid base64url");
  const binary = atob(text.replace(/-/g, "+").replace(/_/g, "/"));
  const bytes = Uint8Array.from(binary, (c) => c.charCodeAt(0));
  if (b64u(bytes) !== text) throw new WireError("invalid base64url");
  return bytes;
}
function parseFixed(text, length, what) {
  const bytes = parseB64u(text);
  if (bytes.length !== length) throw new WireError(`invalid envelope: ${what}`);
  return bytes;
}

/** The text of a pairing code: Crockford base32, grouped by 4 with `-`. */
export function codeText(code) {
  let bits = 0;
  let held = 0;
  let chars = "";
  for (const byte of code) {
    bits = ((bits << 8) | byte) & 0xffff;
    held += 8;
    while (held >= 5) {
      held -= 5;
      chars += CROCKFORD[(bits >> held) & 31];
    }
  }
  if (held > 0) chars += CROCKFORD[(bits << (5 - held)) & 31];
  return chars.match(/.{1,4}/g).join("-");
}
/** A code from its text: `-` and spaces dropped, upper-cased, I and L read
 * as 1 and O as 0; anything else, a wrong length or non-zero pad bits is
 * refused. */
export function parseCode(text) {
  const values = [];
  for (const raw of String(text)) {
    if (raw === "-" || raw === " ") continue;
    const c = { I: "1", L: "1", O: "0" }[raw.toUpperCase()] ?? raw.toUpperCase();
    const value = CROCKFORD.indexOf(c);
    if (value < 0 || c.length !== 1) throw new WireError("invalid pairing code");
    values.push(value);
  }
  if (values.length !== CODE_CHARS) throw new WireError("invalid pairing code");
  let bits = 0;
  let held = 0;
  const out = [];
  for (const value of values) {
    bits = ((bits << 5) | value) & 0xffff;
    held += 5;
    if (held >= 8) {
      held -= 8;
      out.push((bits >> held) & 0xff);
    }
  }
  if ((bits & ((1 << held) - 1)) !== 0 || out.length !== CODE_LEN) throw new WireError("invalid pairing code");
  return Uint8Array.from(out);
}

/** The phone's name in `/pair/start` (REQ-036's rule: 1 to 40 characters,
 * no control characters), sent exactly as bound into `T`, so without
 * surrounding whitespace. */
export function checkName(name) {
  const length = typeof name === "string" ? Array.from(name).length : 0;
  if (length < 1 || length > 40 || name.trim() !== name || /\p{Cc}/u.test(name)) throw new WireError("invalid phone name");
  return name;
}

function checkCounter(n) {
  if (!Number.isInteger(n) || n < 1) throw new WireError("invalid counter");
  if (n > COUNTER_MAX) throw new WireError("counter out of range");
}
/** Exactly these fields, else the bridge's "fields" error. */
function fields(text, names, types) {
  let json;
  try {
    json = JSON.parse(text);
  } catch (_) {
    throw new WireError("invalid envelope: fields");
  }
  const keys = json && typeof json === "object" && !Array.isArray(json) ? Object.keys(json).sort() : null;
  if (!keys || keys.join() !== [...names].sort().join() || names.some((name) => typeof json[name] !== types[name])) {
    throw new WireError("invalid envelope: fields");
  }
  if (!Number.isInteger(json.v) || json.v < 0 || json.v > 255) throw new WireError("invalid envelope: fields");
  if (json.v !== 1) throw new WireError("invalid envelope: version");
  return json;
}
const ENVELOPE = { v: "number", s: "string", n: "number", c: "string", sig: "string", eph: "string" };

/** The protocol over the given primitives:
 * `{ ed25519, x25519, sha256, hmac, extract, expand, chacha20poly1305 }`. */
export function makeWire({ ed25519, x25519, sha256, hmac, extract, expand, chacha20poly1305 }) {
  const fingerprint = (publicKey) => b64u(sha256(publicKey));
  const expand32 = (prk, info) => {
    try {
      return expand(sha256, prk, utf8(info), KEY_LEN);
    } catch (_) {
      throw new WireError("key schedule failed");
    }
  };
  const nonce = (n) => join(new Uint8Array(4), u64be(n));
  const aad = (direction, session, n) => join(concat([DIRECTIONS[direction], session]), u64be(n));
  const signedPart = (direction, session, n, c) => join(aad(direction, session, n), lp(c));
  const sign = (seed, message) => ed25519.sign(message, seed);
  const verify = (publicKey, message, sig) => {
    let ok = false;
    try {
      ok = ed25519.verify(sig, message, publicKey, { zip215: false });
    } catch (_) {
      ok = false;
    }
    if (!ok) throw new WireError("bad signature");
  };
  const seal = (key, direction, session, n, plaintext) => {
    checkCounter(n);
    return chacha20poly1305(key, nonce(n), aad(direction, session, n)).encrypt(plaintext);
  };
  const unseal = (key, direction, session, n, c) => {
    checkCounter(n);
    try {
      return chacha20poly1305(key, nonce(n), aad(direction, session, n)).decrypt(c);
    } catch (_) {
      throw new WireError("bad tag");
    }
  };
  const parseParts = (json, maxC) => {
    if (typeof json.n !== "number" || !Number.isInteger(json.n) || json.n < 0) throw new WireError("invalid counter");
    checkCounter(json.n);
    const c = parseB64u(json.c);
    if (c.length < TAG_LEN || c.length > maxC) throw new WireError("invalid envelope: ciphertext length");
    return { n: json.n, c, sig: parseFixed(json.sig, SIGNATURE_LEN, "signature length") };
  };
  return {
    WireError,
    lp,
    b64u,
    parseB64u,
    codeText,
    parseCode,
    fingerprint,
    publicKey: (seed) => ed25519.getPublicKey(seed),
    sign,
    verify,
    checkName,
    /** The pairing transcript `T`; the name is bound as its UTF-8 bytes. */
    pairTranscript: (bridgePub, phonePub, nonceP, nonceB, origin, name) =>
      sha256(concat(["sb-pair v1", bridgePub, phonePub, nonceP, nonceB, origin.toLowerCase(), checkName(name)])),
    /** `Kc`, the confirmation key: HKDF over the code's 16 raw bytes. */
    confirmKey: (code) => expand32(extract(sha256, code, utf8("session-bridge pair v1")), "sb confirm v1"),
    /** A pairing MAC: `HMAC-SHA256(Kc, lp(label) || T)`. */
    pairMac: (kc, label, transcript) => hmac(sha256, kc, join(lp(utf8(MAC_LABELS[label])), transcript)),
    verifyPairMac(kc, label, transcript, mac) {
      if (!sameBytes(this.pairMac(kc, label, transcript), mac)) throw new WireError("bad confirmation");
    },
    /** What the bridge signs when the user accepted the phone. */
    pairOkMessage: (transcript) => join(lp(utf8("sb-pair-ok v1")), transcript),
    /** `M_open`, signed by the phone. */
    openMessage: (bridgePub, ephP, challenge, origin) =>
      concat(["sb-open v1", sha256(bridgePub), ephP, challenge, origin.toLowerCase()]),
    /** `M_ok`, signed by the bridge. */
    openOkMessage: (mOpen, ephB, session) => concat(["sb-open-ok v1", sha256(mOpen), ephB, session]),
    /** The X25519 value; a low-order peer key or an all-zero value is refused. */
    shared(secret, peerPublic) {
      let value;
      try {
        value = x25519.getSharedSecret(secret, peerPublic);
      } catch (_) {
        throw new WireError("key exchange gave an all-zero value");
      }
      if (value.every((b) => b === 0)) throw new WireError("key exchange gave an all-zero value");
      return value;
    },
    /** The session keys: phone to bridge, bridge to phone. */
    deriveKeys(shared, mOk) {
      if (shared.every((b) => b === 0)) throw new WireError("key exchange gave an all-zero value");
      const prk = extract(sha256, shared, sha256(mOk));
      return { p2b: expand32(prk, "sb p2b v1"), b2p: expand32(prk, "sb b2p v1") };
    },
    nonce,
    aad,
    signedPart,
    seal,
    unseal,
    /** Seals and signs a request (the phone) or reply (the bridge). */
    sealSigned(key, seed, direction, session, n, plaintext) {
      const c = seal(key, direction, session, n, plaintext);
      return { session: direction === "request" ? session : null, n, c, sig: sign(seed, signedPart(direction, session, n, c)) };
    },
    /** Opens a request or reply: the AEAD first, then the signature by `publicKey`. */
    openSigned(key, publicKey, direction, session, sealed) {
      const plain = unseal(key, direction, session, sealed.n, sealed.c);
      verify(publicKey, signedPart(direction, session, sealed.n, sealed.c), sealed.sig);
      return plain;
    },
    /** The JSON envelope of a sealed request (with `s`) or reply. */
    encode: (sealed) => JSON.stringify(sealed.session
      ? { v: 1, s: b64u(sealed.session), n: sealed.n, c: b64u(sealed.c), sig: b64u(sealed.sig) }
      : { v: 1, n: sealed.n, c: b64u(sealed.c), sig: b64u(sealed.sig) }),
    parseRequest(text, maxC) {
      const json = fields(text, ["v", "s", "n", "c", "sig"], ENVELOPE);
      const parts = parseParts(json, maxC);
      return { session: parseFixed(json.s, SESSION_LEN, "session length"), ...parts };
    },
    parseReply(text, maxC) {
      return { session: null, ...parseParts(fields(text, ["v", "n", "c", "sig"], ENVELOPE), maxC) };
    },
    /** `POST /s/open`'s body. */
    openRequest: ({ phone, eph, challenge, sig }) =>
      JSON.stringify({ challenge: b64u(challenge), eph: b64u(eph), phone, sig: b64u(sig), v: 1 }),
    /** `POST /s/open`'s reply: the session, the bridge's ephemeral key, its signature. */
    parseOpenReply(text) {
      const json = fields(text, ["v", "s", "eph", "sig"], ENVELOPE);
      return {
        session: parseFixed(json.s, SESSION_LEN, "session length"),
        eph: parseFixed(json.eph, KEY_LEN, "key length"),
        sig: parseFixed(json.sig, SIGNATURE_LEN, "signature length"),
      };
    },
  };
}
