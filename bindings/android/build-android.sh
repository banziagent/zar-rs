#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
OUTPUT="$ROOT/bindings/android/build/generated/jniLibs"

while (($#)); do
    case "$1" in
        --output)
            OUTPUT="${2:?--output needs a directory}"
            shift 2
            ;;
        --output=*)
            OUTPUT="${1#*=}"
            shift
            ;;
        -h | --help)
            echo "Usage: $0 [--output DIRECTORY]"
            exit 0
            ;;
        *)
            echo "error: unknown option '$1'" >&2
            exit 2
            ;;
    esac
done

NDK="${ANDROID_NDK_HOME:-${ANDROID_NDK_ROOT:-}}"
if [[ -z "$NDK" ]]; then
    echo "error: set ANDROID_NDK_HOME to an installed Android NDK" >&2
    exit 1
fi

case "$(uname -s)" in
    Linux) HOST_TAG=linux-x86_64 ;;
    Darwin) HOST_TAG=darwin-x86_64 ;;
    *)
        echo "error: unsupported Android NDK host: $(uname -s)" >&2
        exit 1
        ;;
esac

BIN="$NDK/toolchains/llvm/prebuilt/$HOST_TAG/bin"
AR="$BIN/llvm-ar"
if [[ ! -x "$AR" ]]; then
    echo "error: Android NDK tools not found under $NDK" >&2
    exit 1
fi

build_abi() {
    local target="$1"
    local abi="$2"
    local clang="$3"
    local normalized="${target//-/_}"
    local linker="$BIN/$clang"

    if [[ ! -x "$linker" ]]; then
        echo "error: missing Android compiler: $linker" >&2
        return 1
    fi

    echo "==> Building czarlib for $target"
    export "CC_$normalized=$linker"
    export "AR_$normalized=$AR"
    export "CARGO_TARGET_${normalized^^}_LINKER=$linker"
    cargo build --locked --manifest-path "$ROOT/Cargo.toml" \
        --release --package czarlib --target "$target"

    local abi_dir="$OUTPUT/$abi"
    mkdir -p "$abi_dir"
    cp "$ROOT/target/$target/release/libczarlib.so" "$abi_dir/"

    echo "==> Building JNI shim for $abi"
    "$linker" -std=c11 -O2 -Wall -Wextra -Werror -fPIC -shared \
        -Wl,--no-undefined -Wl,-soname,libzarlib_jni.so \
        -I"$ROOT/bindings/czarlib/include" \
        "$ROOT/bindings/jzarlib-jni/src/main/c/jzarlib_jni.c" \
        -L"$ROOT/target/$target/release" -lczarlib \
        -o "$abi_dir/libzarlib_jni.so"
}

build_abi aarch64-linux-android arm64-v8a aarch64-linux-android28-clang
build_abi x86_64-linux-android x86_64 x86_64-linux-android28-clang

echo "Android JNI libraries are in $OUTPUT"
