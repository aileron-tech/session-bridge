// The vendored noble modules (src/phone/web/vendor), resolved as the phone's
// import map resolves them: "@noble/<name>/" -> "vendor/noble-<name>/".
import { join } from "node:path";

const VENDOR = join(import.meta.dir, "../../src/phone/web/vendor");

Bun.plugin({
  name: "phone import map",
  setup(build) {
    build.onResolve({ filter: /^@noble\/(curves|hashes|ciphers)\// }, (args) => {
      const [, name, rest] = /^@noble\/(curves|hashes|ciphers)\/(.+)$/.exec(args.path)!;
      return { path: join(VENDOR, `noble-${name}`, rest) };
    });
  },
});

/** The primitives plain/wire.js is built from, as plain.js passes them. */
export async function primitives() {
  const { ed25519, x25519 } = await import("@noble/curves/ed25519.js");
  const { sha256 } = await import("@noble/hashes/sha2.js");
  const { hmac } = await import("@noble/hashes/hmac.js");
  const { extract, expand } = await import("@noble/hashes/hkdf.js");
  const { chacha20poly1305 } = await import("@noble/ciphers/chacha.js");
  return { ed25519, x25519, sha256, hmac, extract, expand, chacha20poly1305 };
}
