#!/usr/bin/env python3
"""Replay a recorded environment, then exec a command in it.

Usage: replay-env.py <environ-file> <cmd> [args...]

The environ file is the NUL-separated `env -0` capture written by
record-launch.sh. Shell cannot do this safely: `env -i $(cat file)` word-splits
on spaces, and Steam values such as STEAM_COMPAT_TOOL_PATHS and LD_LIBRARY_PATH
contain them. GNU env has no NUL-input option.
"""

import os
import sys

if len(sys.argv) < 3:
    sys.exit("usage: replay-env.py <environ-file> <cmd> [args...]")

envfile, cmd = sys.argv[1], sys.argv[2:]

with open(envfile, "rb") as f:
    raw = f.read()

env = {}
for item in raw.split(b"\0"):
    if not item:
        continue
    key, sep, value = item.partition(b"=")
    if sep:
        env[os.fsdecode(key)] = os.fsdecode(value)

os.execvpe(cmd[0], cmd, env)
