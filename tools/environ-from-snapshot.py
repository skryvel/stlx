#!/usr/bin/env python3
"""Rebuild a launch environment from a stored snapshot.

Usage: environ-from-snapshot.py <snapshot.json> [out-file]

Writes a NUL-separated KEY=VALUE file — the same format `env -0` and
record-launch.sh produce — suitable for feeding to replay-env.py.

Redacted variables are skipped: the snapshot deliberately does not keep their
values, so they cannot be replayed. That is usually harmless (they are
secrets and account names, not launch-affecting settings).
"""

import json
import sys

if len(sys.argv) < 2:
    sys.exit(__doc__)

snap = json.load(open(sys.argv[1]))
out = sys.argv[2] if len(sys.argv) > 2 else f"{snap['appid']}.environ"

kept = [v for v in snap["env"] if not v["redacted"]]
dropped = len(snap["env"]) - len(kept)

with open(out, "wb") as f:
    f.write(b"\0".join(f"{v['key']}={v['value']}".encode() for v in kept) + b"\0")

print(f"{out}: {len(kept)} variables ({dropped} redacted, skipped)")

# The chain, so you can see what to reconstruct.
for link in snap["chain"]:
    args = " ".join(link["args"])
    print(f"  {link['role']:<22} {link['path']} {args}".rstrip())
