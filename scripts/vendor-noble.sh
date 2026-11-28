#!/bin/sh
# Usage: scripts/vendor-noble.sh <version>      e.g. scripts/vendor-noble.sh 2.3.0
# Vendors @noble/curves, @noble/hashes and @noble/ciphers at exactly <version>
# for the phone app's no-certificate mode (REQ-047 S-3): each npm tarball is
# checked against the registry's dist.integrity (sha512) before it is
# unpacked into a fresh temporary directory; nothing from it is run. Only the
# ESM .js files the phone's imports reach are copied, with each LICENSE, into
# src/phone/web/vendor/noble-<name>/ (the package's own layout), and
# src/phone/web/vendor/SHA256SUMS is written (`shasum -a 256` format, sorted).
# The build checks the files against SHA256SUMS. Review the result as a diff.
set -eu
VERSION=${1:?usage: scripts/vendor-noble.sh <version>}
REPO=$(cd "$(dirname "$0")/.." && pwd)
VENDOR="$REPO/src/phone/web/vendor"
WORK=$(mktemp -d "${TMPDIR:-/tmp}/vendor-noble.XXXXXX")
trap 'rm -rf "$WORK"' EXIT

for name in curves hashes ciphers; do
    meta=$(curl -fsS "https://registry.npmjs.org/@noble/$name/$VERSION")
    tarball=$(printf '%s' "$meta" | python3 -c 'import json,sys; print(json.load(sys.stdin)["dist"]["tarball"])')
    integrity=$(printf '%s' "$meta" | python3 -c 'import json,sys; print(json.load(sys.stdin)["dist"]["integrity"])')
    case "$integrity" in sha512-*) ;; *) echo "@noble/$name: no sha512 integrity ($integrity)" >&2; exit 1 ;; esac
    curl -fsS -o "$WORK/$name.tgz" "$tarball"
    got="sha512-$(openssl dgst -sha512 -binary "$WORK/$name.tgz" | openssl base64 -A)"
    if [ "$got" != "$integrity" ]; then
        echo "@noble/$name $VERSION: tarball integrity $got, registry says $integrity" >&2
        exit 1
    fi
    echo "@noble/$name@$VERSION $integrity"
    mkdir "$WORK/$name"
    tar -xzf "$WORK/$name.tgz" -C "$WORK/$name"
done

rm -rf "$VENDOR/noble-curves" "$VENDOR/noble-hashes" "$VENDOR/noble-ciphers"
# The modules the phone imports, and every module they import in turn.
python3 - "$WORK" "$VENDOR" <<'PY'
import os, re, shutil, sys
work, vendor = sys.argv[1], sys.argv[2]
entries = [("curves", "ed25519.js"), ("hashes", "sha2.js"), ("hashes", "hmac.js"),
           ("hashes", "hkdf.js"), ("hashes", "utils.js"), ("ciphers", "chacha.js"),
           ("ciphers", "utils.js")]
package = lambda name: os.path.join(work, name, "package")
seen, todo = set(), list(entries)
while todo:
    name, path = todo.pop()
    if (name, path) in seen:
        continue
    seen.add((name, path))
    text = open(os.path.join(package(name), path), encoding="utf-8").read()
    for spec in re.findall(r"""(?:from|import)\s*['"]([^'"]+)['"]""", text):
        if spec.startswith("@noble/"):
            other, rest = spec[len("@noble/"):].split("/", 1)
            if other not in ("curves", "hashes", "ciphers"):
                sys.exit(f"{name}/{path} imports {spec}: not vendored")
            todo.append((other, rest))
        elif spec.startswith("."):
            todo.append((name, os.path.normpath(os.path.join(os.path.dirname(path), spec))))
        else:
            sys.exit(f"{name}/{path} imports {spec}: not vendored")
for name in ("curves", "hashes", "ciphers"):
    seen.add((name, "LICENSE"))
for name, path in sorted(seen):
    target = os.path.join(vendor, f"noble-{name}", path)
    os.makedirs(os.path.dirname(target), exist_ok=True)
    shutil.copyfile(os.path.join(package(name), path), target)
print(f"{len(seen)} files")
PY

cd "$VENDOR"
find noble-curves noble-hashes noble-ciphers -type f | LC_ALL=C sort | xargs shasum -a 256 > SHA256SUMS
echo "Wrote $VENDOR/SHA256SUMS ($(wc -l < SHA256SUMS | tr -d ' ') files)"
