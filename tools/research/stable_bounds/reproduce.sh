#!/bin/sh
set -eu
root="$(git rev-parse --show-toplevel)"
probe="$root/tools/research/stable_bounds"
compiler=${RUSTC:-$(rustup which rustc 2>/dev/null || command -v rustc)}
temp=$(mktemp -d)
export CARGO_TARGET_DIR="$temp/target"
cd "$root"
cargo build --locked --release -p gamecore -p othello
set -- "$CARGO_TARGET_DIR"/release/build/gamecore/*/out/libgamecore-*.rlib
if [ "$#" = 1 ] && [ -f "$1" ]; then
  exec python3 -B "$probe/verify.py" "$root" "$CARGO_TARGET_DIR/release/build" "$compiler"
fi
for pkg in gamecore othello; do
  set -- "$CARGO_TARGET_DIR"/release/deps/lib"$pkg"-*.rlib
  test "$#" = 1 && test -f "$1"
  idx="$temp/index/$pkg/verified/out"
  mkdir -p "$idx"
  ln -s "$1" "$idx/"
done
deps="$temp/index/dependencies/verified/out"
mkdir -p "$deps"
for f in "$CARGO_TARGET_DIR"/release/deps/lib*; do ln -s "$f" "$deps/"; done
python3 -B "$probe/verify.py" "$root" "$temp/index" "$compiler"
