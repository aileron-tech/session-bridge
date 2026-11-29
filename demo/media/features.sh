#!/bin/sh
# Usage: demo/media/features.sh   (bun, ffmpeg and Google Chrome; set CHROME for another path)
# README media for a release's newer features, without Docker: features.ts starts a
# scratch bridge (its own HOME and SESSION_BRIDGE_STATE under /tmp) with an invented
# shop project, takes the screenshots and records a short tour in headless Chrome;
# ffmpeg makes features.mp4 and features.gif. Nothing is read from this machine's
# bridge. SB_BIN names the bridge to run (default target/debug/session-bridge).
set -eu
HERE=$(cd "$(dirname "$0")" && pwd)
REPO=$(cd "$HERE/../.." && pwd)
MEDIA_OUT=$(mktemp -d "${TMPDIR:-/tmp}/session-bridge-features.XXXXXX")
export MEDIA_OUT
FFMPEG=${FFMPEG:-ffmpeg}
[ -n "${CHROME:-}" ] && export QA_CHROME="$CHROME"

cd "$HERE"
QA_DRIVER=cdp bun features.ts record
"$FFMPEG" -y -loglevel error -framerate 10 -i "$MEDIA_OUT/frames/%05d.jpg" \
    -c:v libx264 -pix_fmt yuv420p -crf 24 -preset slow -movflags +faststart -vf "scale=1440:-2" "$MEDIA_OUT/features.mp4"
"$FFMPEG" -y -loglevel error -i "$MEDIA_OUT/features.mp4" \
    -vf "fps=8,scale=960:-1:flags=lanczos,split[a][b];[a]palettegen=max_colors=96:stats_mode=diff[p];[b][p]paletteuse=dither=bayer:bayer_scale=5:diff_mode=rectangle" \
    "$MEDIA_OUT/features.gif"

cp "$MEDIA_OUT"/shots/*.png "$MEDIA_OUT/features.mp4" "$MEDIA_OUT/features.gif" "$REPO/docs/media/"
ls -la "$REPO/docs/media"
echo "Work files: $MEDIA_OUT"
