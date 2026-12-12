#!/usr/bin/env bash
set -euo pipefail

ROOT="$(git rev-parse --show-toplevel)"
PROJECT_DIR="$ROOT/target/snapcraft-project"
SOURCE_DIR="$PROJECT_DIR/source"
COMMAND="${1:-pack}"
if (($# > 0)); then
    shift
fi

mkdir -p "$PROJECT_DIR"
rm -rf "$SOURCE_DIR"
mkdir -p "$SOURCE_DIR"

git -C "$ROOT" ls-files --cached --others --exclude-standard -z \
    | tar -C "$ROOT" --null -T - -cf - \
    | tar -C "$SOURCE_DIR" -xf -

cp "$ROOT/snapcraft.yaml" "$PROJECT_DIR/snapcraft.yaml"

if [[ "$COMMAND" == pack ]]; then
    OUTPUT_DIR="$(mktemp -d "$PROJECT_DIR/output.XXXXXX")"
    OUTPUT_NAME="${OUTPUT_DIR##*/}"
    trap 'rm -rf "$OUTPUT_DIR"' EXIT
    (cd "$PROJECT_DIR" && snapcraft pack --output "$OUTPUT_NAME" "$@")
    shopt -s nullglob
    packages=("$OUTPUT_DIR"/*.snap)
    if ((${#packages[@]} == 0)); then
        echo "error: snapcraft did not produce a .snap package" >&2
        exit 1
    fi
    cp -f "${packages[@]}" "$ROOT/"
else
    (cd "$PROJECT_DIR" && snapcraft "$COMMAND" "$@")
fi