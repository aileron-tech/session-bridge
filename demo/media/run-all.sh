#!/bin/sh
# Usage: demo/media/run-all.sh   (Docker, bun, ffmpeg and Google Chrome; set CHROME for another path)
# Rebuilds the Docker demo from a clean state and refreshes the README media in docs/media:
# screenshots, demo.mp4 and demo.gif. Headless Chrome only; nothing is read from this machine's bridge.
set -eu
HERE=$(cd "$(dirname "$0")" && pwd)
REPO=$(cd "$HERE/../.." && pwd)
DEMO="$REPO/demo"
MEDIA_OUT=$(mktemp -d "${TMPDIR:-/tmp}/session-bridge-media.XXXXXX")
export MEDIA_OUT
FFMPEG=${FFMPEG:-ffmpeg}
compose() { docker compose -f "$DEMO/compose.yml" -f "$HERE/phone-ports.yml" "$@"; }

compose down
compose up --build -d
sleep 5
"$DEMO/pair.sh" >/dev/null
"$DEMO/remote.sh" >/dev/null
"$DEMO/seed.sh"
sleep 40 # the agents finish answering the opening post

cd "$HERE"
QA_DRIVER=cdp QA_CHROME="$HERE/chrome.sh" bun capture.ts
QA_DRIVER=cdp bun record.ts
"$FFMPEG" -y -loglevel error -framerate 10 -i "$MEDIA_OUT/frames/%05d.jpg" \
    -c:v libx264 -pix_fmt yuv420p -crf 24 -preset slow -movflags +faststart -vf "scale=1440:-2" "$MEDIA_OUT/demo.mp4"
"$FFMPEG" -y -loglevel error -i "$MEDIA_OUT/demo.mp4" \
    -vf "fps=8,scale=960:-1:flags=lanczos,split[a][b];[a]palettegen=max_colors=96:stats_mode=diff[p];[b][p]paletteuse=dither=bayer:bayer_scale=5:diff_mode=rectangle" \
    "$MEDIA_OUT/demo.gif"

cp "$MEDIA_OUT"/shots/*.png "$MEDIA_OUT/demo.mp4" "$MEDIA_OUT/demo.gif" "$REPO/docs/media/"
compose down
ls -la "$REPO/docs/media"
echo "Work files: $MEDIA_OUT"
