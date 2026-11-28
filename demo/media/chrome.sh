#!/bin/sh
# Headless Chrome for the demo's phone pages: laptop-a's mDNS name resolves to
# the ports published on loopback, so the bridge's Host check stays on.
# CHROME overrides the browser path.
exec "${CHROME:-/Applications/Google Chrome.app/Contents/MacOS/Google Chrome}" \
    --host-resolver-rules="MAP sb-laptop-a.local 127.0.0.1" "$@"
