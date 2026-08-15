#!/usr/bin/env bash
# Regenerate the README's animation.
#
# Frames come from the test harness — the window rendered headless from a
# recorded launch, so no desktop appears in them — and ffmpeg turns them into a
# GIF. Encoding lives here rather than in the test so the timing can be retuned
# without re-rendering, and so a dozen ffmpeg flags stay out of Rust.
#
#   tools/demo.sh
#
set -euo pipefail
cd "$(dirname "$0")/.."

frames=$(mktemp -d)
trap 'rm -rf "$frames"' EXIT

STLX_DEMO="$frames" cargo test --quiet --lib demo_frames -- --nocapture

# A palette per clip, not the default 256 web colours: this is dark grey text
# on dark grey, and the generic palette bands it into mud.
#
# Cropped to the top of the window, where everything happens: a filtered report
# is mostly empty space, and a GIF of empty space is a bigger file that shows
# less. `-loop 0` loops forever, and the width is halved because a README is
# read at a fraction of the size the window renders at.
ffmpeg -y -loglevel error \
  -framerate 6 -i "$frames/%03d.png" \
  -vf "fps=6,crop=in_w:560:0:0,scale=760:-1:flags=lanczos,split[a][b];\
[a]palettegen=stats_mode=diff[p];\
[b][p]paletteuse=dither=bayer:bayer_scale=5" \
  -loop 0 docs/img/filter.gif

ls -la docs/img/filter.gif
