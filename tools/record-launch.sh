#!/bin/sh
# Record a Steam launch for use as a test fixture, then run the game.
#
# Steam launch options:
#   /home/user/code/github.com/stlx/tools/record-launch.sh %command%
#
# Writes to $STLX_FIXTURE_DIR (default ~/.local/state/stlx/fixtures) as:
#   <timestamp>-<appid>/argv     NUL-separated argument vector
#   <timestamp>-<appid>/environ  NUL-separated KEY=VALUE pairs
#
# Every write is best-effort. Nothing in this script may stop the game starting.
set -u

DIR="${STLX_FIXTURE_DIR:-$HOME/.local/state/stlx/fixtures}"
STAMP="$(date +%Y%m%d-%H%M%S)-${SteamAppId:-unknown}"
OUT="$DIR/$STAMP"

# Braces, not a trailing 2>/dev/null: a failed redirection is reported by the shell
# itself before the command runs, so the whole compound must be silenced.
mkdir -p "$OUT" 2>/dev/null || true
{ printf '%s\0' "$@" > "$OUT/argv"; } 2>/dev/null || true
{ env -0 > "$OUT/environ"; } 2>/dev/null || true

exec "$@"
