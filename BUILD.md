# Building

## Faster iteration (optional)

Nothing here changes the shipped artifact, and none of it is required.

The default linker is GNU `ld`, and this crate links **five** binaries on every
`cargo test` — the lib's tests, the bin's, and one per file under `tests/` —
each against the whole eframe dependency tree. Linking, not compiling, is what
the edit-test loop is spent on.

Measured here, touching `src/lib.rs` and running `cargo test --no-run`:

| | time |
| --- | --- |
| default (GNU `ld`) | 7.9 s |
| mold | 3.4 s |
| mold + `line-tables-only` | 1.3 s |

`line-tables-only` is already in `Cargo.toml`: it needs no tools and keeps
`file:line` in backtraces, which is the whole debugging surface here — the
alternative to a backtrace in this project is a fixture, not a debugger.

mold is opt-in per machine, because a clone that fails to build for want of a
linker is a bad first five minutes. Install `mold`, then:

```sh
mkdir -p .cargo && cat > .cargo/config.toml <<'EOF'
[target.x86_64-unknown-linux-gnu]
rustflags = ["-Clink-arg=-fuse-ld=mold"]
EOF
```

`.cargo/` is gitignored. gcc drives mold directly, so clang is not needed.

**With that file present, prefix release builds with `RUSTFLAGS=`** (below). zig
ships its own linker and ignores `-fuse-ld`, so the flag does no harm to the
artifact — verified, the glibc floor is unchanged — but it prints `argument
unused during compilation`, which is noise in the one build whose warnings you
actually want to read. An empty `RUSTFLAGS` overrides the config file and
silences it.

(A `warning: linker stderr: ignoring deprecated linker optimization setting '1'`
from zig is unrelated to any of this and appears either way.)

## The artifact to ship

```sh
cargo install cargo-zigbuild            # once; needs zig on PATH
RUSTFLAGS= cargo zigbuild --release --target x86_64-unknown-linux-gnu.2.28
```

(`RUSTFLAGS=` matters only if you opted into mold above; it is harmless
otherwise.)

Produces `target/x86_64-unknown-linux-gnu/release/stlx` — ~17 MB, GUI included,
requiring **glibc 2.28 or newer** (Debian 10, RHEL 8, Ubuntu 18.10, SteamOS).

**Do not ship a plain `cargo build --release`.** It links against whatever
glibc the build machine has. Built on Arch today that means `GLIBC_2.44`, which
will not start on a Steam Deck or any LTS distro — the binary looks fine
locally and fails for every user.

Check before releasing:

```sh
objdump -T target/x86_64-unknown-linux-gnu/release/stlx | grep -oE 'GLIBC_[0-9.]+' | sort -uV | tail -1
```

## Engine only, fully static

```sh
cargo build --release --no-default-features --target x86_64-unknown-linux-musl
```

~820 KB, `static-pie`, zero dynamic dependencies. `snap`, `last` and the text
report work; there is no window.

**A static build cannot have the GUI.** winit `dlopen`s libwayland/libX11/libGL
and a statically linked musl binary cannot `dlopen`, so building *with* the
`gui` feature produces a binary that compiles and then dies at runtime with
"The wayland library could not be loaded". The feature flag exists to make that
exclusion deliberate rather than accidental.

## Tests

```sh
cargo test
```

No Steam, no GPU and no game required — the engine's whole correctness surface
is `(argv, environ, filesystem) → snapshot`, and the fixtures under
`tests/fixtures/` are recorded from real launches.

`tests/fixtures/synthetic-loader/` is the one exception: hand-built, and it
tests only the loader's mechanics. Never assert engine behaviour against it.

## Recording a new fixture

```sh
# Steam launch options for the game:
/path/to/stlx/tools/record-launch.sh %command%
```

Then copy from `~/.local/state/stlx/fixtures/`, build a `root/` tree mirroring
the real filesystem layout, and **scrub it by hand** — real environments carry
account names (`SteamUser`), session identifiers and potentially API keys. Do
not automate that step.
