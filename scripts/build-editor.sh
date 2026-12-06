#!/usr/bin/env bash
# Builds the map editor's two programs into dist/:
#
# - opensacred-map-editor: OpenSacred's game with the editor added (`--editor PROJECT` edits a map,
#   `--mod PROJECT/layer` plays it), built from OpenSacred at the revision of editor/OPENSACRED_REV
#   with the editor's sources (editor/src), its hooks in the game (editor/opensacred-game.patch)
#   and the core crate (crates/opensacred-mapedit) put in;
# - opensacred-mapedit: the command line and MCP server for agents and scripts.
#
# OpenSacred is cloned into build/OpenSacred, a tree of this script's own that every run resets.
# Needs git, and Rust with the toolchain of rust-toolchain.toml (rustup installs it), and what
# OpenSacred's own build needs (its README, "Requirements").
#
# usage: scripts/build-editor.sh [--debug | --check]
#   --debug  a debug build, quicker to make and slower to run
#   --check  only checks that the editor applies to OpenSacred and compiles, as CI does
set -euo pipefail

HERE="$(cd "$(dirname "$0")/.." && pwd)"
REV="$(tr -d '[:space:]' < "$HERE/editor/OPENSACRED_REV")"
TREE="$HERE/build/OpenSacred"
UPSTREAM="https://github.com/zarcsis/OpenSacred.git"
PROFILE=release
case "${1:-}" in
    "") ;;
    --debug) PROFILE=debug ;;
    --check) PROFILE=check ;;
    *) echo "usage: $0 [--debug | --check]" >&2; exit 2 ;;
esac

case "$(uname -s)" in
    MINGW* | MSYS* | CYGWIN*) EXE=.exe ;;
    *) EXE= ;;
esac

echo "OpenSacred at $REV"
if [ ! -d "$TREE/.git" ]; then
    mkdir -p "$HERE/build"
    git clone --filter=blob:none "$UPSTREAM" "$TREE"
fi
if ! git -C "$TREE" cat-file -e "$REV^{commit}" 2>/dev/null; then
    git -C "$TREE" fetch --filter=blob:none origin
fi
git -C "$TREE" checkout --quiet --force --detach "$REV"
git -C "$TREE" reset --quiet --hard "$REV"
git -C "$TREE" clean --quiet -fd

echo "the editor put in"
git -C "$TREE" apply --whitespace=nowarn "$HERE/editor/opensacred-game.patch"
cp -R "$HERE/editor/src/." "$TREE/crates/opensacred-game/src/"
cp -R "$HERE/crates/opensacred-mapedit" "$TREE/crates/"
rm -rf "$TREE/crates/opensacred-mapedit/target"

if [ "$PROFILE" = check ]; then
    echo "checking"
    (cd "$TREE" && cargo check -p opensacred-game -p opensacred-mapedit)
    exit 0
fi

echo "building ($PROFILE)"
FLAGS=()
[ "$PROFILE" = release ] && FLAGS+=(--release)
# `${FLAGS[@]+...}`: an empty array under `set -u` in the bash 3.2 of macOS.
(cd "$TREE" && cargo build ${FLAGS[@]+"${FLAGS[@]}"} -p opensacred-game -p opensacred-mapedit)

mkdir -p "$HERE/dist"
cp "$TREE/target/$PROFILE/opensacred-game$EXE" "$HERE/dist/opensacred-map-editor$EXE"
cp "$TREE/target/$PROFILE/opensacred-mapedit$EXE" "$HERE/dist/opensacred-mapedit$EXE"
echo "built:"
ls -l "$HERE/dist"
