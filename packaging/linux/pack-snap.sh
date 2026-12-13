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
    snapcraft_args=("$@")
    build_for_arm64=false
    for ((index = 0; index < ${#snapcraft_args[@]}; index++)); do
        case "${snapcraft_args[$index]}" in
            --build-for=arm64|--platform=arm64)
                build_for_arm64=true
                ;;
            --build-for|--platform)
                if [[ "${snapcraft_args[$((index + 1))]:-}" == arm64 ]]; then
                    build_for_arm64=true
                fi
                ;;
        esac
    done
    if [[ "$build_for_arm64" == true ]]; then
        # Snapcraft's amd64 linters cannot inspect these cross-compiled ARM64 ELFs.
        printf '%s\n' \
            'lint:' \
            '  ignore:' \
            '    - classic:' \
            '        - bin/zarc' \
            '        - bin/zarg' \
            '        - bin/zarmcp' \
            '        - bin/zarmount' \
            '    - library:' \
            '        - usr/lib/aarch64-linux-gnu/libXau.so.6.0.0' \
            '        - usr/lib/aarch64-linux-gnu/libXdmcp.so.6.0.0' \
            '        - usr/lib/aarch64-linux-gnu/libxcb.so.1.1.0' \
            >> "$PROJECT_DIR/snapcraft.yaml"
    fi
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