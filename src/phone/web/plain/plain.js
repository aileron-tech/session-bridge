// Phone access without a certificate (REQ-047), the phone's side: pairing
// from the QR code's fragment, and a session whose requests and replies are
// signed and sealed (plain/wire.js). The page arrives over plain HTTP; what
// that leaves open is written on the admin page (residual risk).
import { ed25519, x25519 } from "@noble/curves/ed25519.js";
import { sha256 } from "@noble/hashes/sha2.js";
import { hmac } from "@noble/hashes/hmac.js";
import { extract, expand } from "@noble/hashes/hkdf.js";
import { chacha20poly1305 } from "@noble/ciphers/chacha.js";
import { makeWire, WireError, b64u, parseB64u } from "./wire.js";

export const wire = makeWire({ ed25519, x25519, sha256, hmac, extract, expand, chacha20poly1305 });
export { WireError };

/** Shown when a reply fails its tag or signature (AC-12). */
export const CHANGED = "The reply was changed on the way";
const MAX_REPLY = 16 << 20;
const POLL_MS = 2000;
/** The requests in no-certificate mode that change something (REQ-047 A-2):
 * each must carry a client_id. */
const SENDS = new Set(["user_send", "channel_send"]);
const utf8 = (text) => new TextEncoder().encode(text);
const fromUtf8 = (bytes) => new TextDecoder("utf-8", { fatal: true }).decode(bytes);
/** The session is gone (a 401/403 without an envelope): open a new one. */
class Gone extends Error {}

function bytesField(json, name, length) {
  const bytes = parseB64u(json[name]);
  if (bytes.length !== length) throw new WireError(`invalid envelope: ${name} length`);
  return bytes;
}

/** The phone's client over its environment, so it also runs outside a
 * browser: `fetch`, `origin()` (location.host), `store` (get/put/remove of
 * the pairing record), `random(n)` (crypto.getRandomValues), `Refused` (the
 * app's refusal error: status, message), `sleep(ms)`. */
export function makeClient({ fetch, origin, store, random, Refused, sleep }) {
  async function exchange(method, path, body) {
    const response = await fetch(path, {
      method,
      headers: body === undefined ? {} : { "Content-Type": "application/json" },
      body: body === undefined ? undefined : (typeof body === "string" ? body : JSON.stringify(body)),
      credentials: "omit",
      cache: "no-store",
    });
    return { status: response.status, ok: response.ok, retryAfter: Number(response.headers.get("Retry-After")) || 0, text: await response.text() };
  }
  function refusal(reply) {
    let message = "";
    try { message = JSON.parse(reply.text).message || ""; } catch (_) { message = ""; }
    return new Refused(reply.status, message || `Request refused (${reply.status})`, reply.retryAfter);
  }
  async function jsonCall(method, path, body) {
    const reply = await exchange(method, path, body);
    if (!reply.ok) throw refusal(reply);
    const json = JSON.parse(reply.text);
    if (!json || json.v !== 1) throw new WireError("invalid envelope: version");
    return json;
  }

  /** Pairs with the bridge of a QR code: `code` its text, `fingerprint` its
   * `k`, `name` this phone's name. `onPending(phoneId)` runs once both sides
   * confirmed the code, while the user accepts the phone on the laptop.
   * Stores the pairing only after the bridge's signed accept. */
  async function pair({ code, fingerprint, name, onPending }) {
    const codeBytes = wire.parseCode(code);
    wire.checkName(name);
    const seed = random(32);
    const phonePub = wire.publicKey(seed);
    const nonceP = random(32);
    const start = await jsonCall("POST", "/pair/start", { v: 1, phone_pub: b64u(phonePub), nonce: b64u(nonceP), name });
    const bridgePub = bytesField(start, "bridge_pub", 32);
    if (wire.fingerprint(bridgePub) !== fingerprint) {
      throw new Error("This laptop's key is not the one in the QR code, so nothing was paired. Show a new code on the laptop and scan it again.");
    }
    const transcript = wire.pairTranscript(bridgePub, phonePub, nonceP, bytesField(start, "nonce", 32), origin(), name);
    const kc = wire.confirmKey(codeBytes);
    const confirmed = await jsonCall("POST", "/pair/confirm", { v: 1, mac: b64u(wire.pairMac(kc, "phone", transcript)) });
    try {
      wire.verifyPairMac(kc, "bridge", transcript, bytesField(confirmed, "mac", 32));
    } catch (_) {
      throw new Error("The laptop did not confirm the code, so nothing was paired. Show a new code on the laptop and scan it again.");
    }
    const phoneId = wire.fingerprint(phonePub);
    onPending(phoneId);
    const statusMac = b64u(wire.pairMac(kc, "status", transcript));
    for (;;) {
      const status = await jsonCall("POST", "/pair/status", { v: 1, mac: statusMac });
      if (status.state === "accepted") {
        wire.verify(bridgePub, wire.pairOkMessage(transcript), bytesField(status, "sig", 64));
        await store.put({ seed, bridgePub, phoneId, name, origin: origin(), pairedAt: Date.now() });
        return phoneId;
      }
      if (status.state === "refused") throw new Error("The laptop refused this phone. Nothing was paired.");
      if (status.state !== "pending") throw new WireError("invalid envelope: state");
      await sleep(POLL_MS);
    }
  }

  /** The app's transport: `call(request)` returns the reply body or throws
   * `Refused`; requests go one at a time, so the counter always rises. */
  async function transport() {
    let record = await store.get();
    let session = null;
    let queue = Promise.resolve();

    async function open() {
      session = null;
      const { challenge } = await jsonCall("GET", "/s/challenge");
      const challengeBytes = parseB64u(challenge);
      const ephSecret = random(32);
      const ephPub = x25519.getPublicKey(ephSecret);
      const mOpen = wire.openMessage(record.bridgePub, ephPub, challengeBytes, origin());
      const body = wire.openRequest({ phone: record.phoneId, eph: ephPub, challenge: challengeBytes, sig: wire.sign(record.seed, mOpen) });
      const reply = await exchange("POST", "/s/open", body);
      if (reply.status === 401 || reply.status === 403) {
        throw new Refused(401, "This phone is no longer paired with the laptop. Pair it again from the QR code on the laptop.");
      }
      if (!reply.ok) throw refusal(reply);
      const opened = wire.parseOpenReply(reply.text);
      const mOk = wire.openOkMessage(mOpen, opened.eph, opened.session);
      wire.verify(record.bridgePub, mOk, opened.sig);
      const keys = wire.deriveKeys(wire.shared(ephSecret, opened.eph), mOk);
      ephSecret.fill(0);
      session = { id: opened.session, keys, n: 0 };
    }

    async function send(request) {
      const n = ++session.n;
      const sealed = wire.sealSigned(session.keys.p2b, record.seed, "request", session.id, n, utf8(JSON.stringify(request)));
      const reply = await exchange("POST", "/s/call", wire.encode(sealed));
      let envelope = null;
      try { envelope = wire.parseReply(reply.text, MAX_REPLY); } catch (_) { envelope = null; }
      if (!envelope) {
        if (reply.status === 401 || reply.status === 403) throw new Gone();
        if (!reply.ok) throw refusal(reply);
      }
      let answer;
      try {
        if (!envelope || envelope.n !== n) throw new WireError("bad tag");
        answer = JSON.parse(fromUtf8(wire.openSigned(session.keys.b2p, record.bridgePub, "reply", session.id, envelope)));
      } catch (_) {
        session = null; // new keys for the next request
        throw new Error(CHANGED);
      }
      if (answer.status !== 200 || (answer.body && answer.body.result === "error")) {
        throw new Refused(answer.status === 200 ? 200 : answer.status, (answer.body && answer.body.message) || `Request refused (${answer.status})`);
      }
      return answer.body;
    }

    async function run(request) {
      if (!record) throw new Refused(401, "This phone is not paired. Pair it from the QR code on the laptop.");
      if (!session) await open();
      try {
        return await send(request);
      } catch (error) {
        // A bare 401/403: the session is gone, so open a new one and send
        // once more. An attacker on the network can also turn a reply that
        // ran into a bare 401, so this resend is safe only because every
        // request that changes something carries a client_id (enforced in
        // call()), which the bridge answers once (REQ-036); the rest only
        // read.
        if (!(error instanceof Gone)) throw error;
        await open();
        return send(request);
      }
    }

    return {
      mode: "no-certificate",
      ready: () => Boolean(record),
      phoneId: () => (record ? record.phoneId : ""),
      name: () => (record ? record.name : ""),
      call(request) {
        if (SENDS.has(request.method) && !request.client_id) {
          return Promise.reject(new Error(`A ${request.method} needs a client_id, so a resend is answered once`));
        }
        const result = queue.then(() => run(request));
        queue = result.catch(() => {});
        return result;
      },
      /** Forgets the pairing on this phone (the laptop unpairs it on its side). */
      async forget() {
        await store.remove();
        record = null;
        session = null;
      },
    };
  }

  return { pair, transport };
}

// --- In the browser ---------------------------------------------------------

function database() {
  return new Promise((resolve, reject) => {
    const open = indexedDB.open("session-bridge-phone", 1);
    open.onupgradeneeded = () => open.result.createObjectStore("keys");
    open.onsuccess = () => resolve(open.result);
    open.onerror = () => reject(open.error);
  });
}
async function keys(action, value) {
  const db = await database();
  return new Promise((resolve, reject) => {
    const tx = db.transaction("keys", action === "get" ? "readonly" : "readwrite");
    const store = tx.objectStore("keys");
    const request = action === "get" ? store.get("plain") : action === "put" ? store.put(value, "plain") : store.delete("plain");
    request.onsuccess = () => resolve(request.result);
    request.onerror = () => reject(request.error);
  });
}
class PlainRefused extends Error {
  constructor(status, message, retryAfter) { super(message); this.status = status; this.retryAfter = retryAfter; }
}

/** The client in this page: `Refused` is the app's refusal class. */
export function browserClient({ Refused = PlainRefused } = {}) {
  return makeClient({
    fetch: (path, init) => fetch(path, init),
    origin: () => location.host.toLowerCase(),
    store: { get: () => keys("get"), put: (value) => keys("put", value), remove: () => keys("remove") },
    random: (n) => crypto.getRandomValues(new Uint8Array(n)),
    Refused,
    sleep: (ms) => new Promise((resolve) => setTimeout(resolve, ms)),
  });
}
