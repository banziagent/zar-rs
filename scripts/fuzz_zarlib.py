#!/usr/bin/env python3
"""Run bounded cargo-fuzz campaigns against zarlib's archive parser."""

from __future__ import annotations

import argparse
import os
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
FUZZ_DIR = ROOT / "fuzz"
TARGET = "archive_and_frames"
SEED_CORPUS = ROOT / "testdata" / "fuzz" / "zarlib_archive"
DEFAULT_CORPUS = FUZZ_DIR / "corpus" / TARGET


def positive_int(value: str) -> int:
    try:
        parsed = int(value)
    except ValueError as error:
        raise argparse.ArgumentTypeError("must be a positive integer") from error
    if parsed <= 0:
        raise argparse.ArgumentTypeError("must be a positive integer")
    return parsed


def build_command(
    *,
    corpus: Path = DEFAULT_CORPUS,
    time_seconds: int = 60,
    runs: int | None = None,
    timeout_seconds: int = 10,
    max_len: int = 4 * 1024 * 1024,
    sanitizer: str = "address",
    debug: bool = False,
    toolchain: str = "nightly",
) -> list[str]:
    command = ["cargo", f"+{toolchain}", "fuzz", "run", "--sanitizer", sanitizer]
    if debug:
        command.append("--dev")
    command.extend([TARGET, str(corpus), "--"])
    command.append(f"-runs={runs}" if runs is not None else f"-max_total_time={time_seconds}")
    command.extend([f"-timeout={timeout_seconds}", f"-max_len={max_len}"])
    return command


def parser() -> argparse.ArgumentParser:
    result = argparse.ArgumentParser(
        description=(
            "Fuzz zarlib archive/frame parsing with cargo-fuzz. The target bounds "
            "input, frame, decompressed-block, and archive resource sizes."
        )
    )
    result.add_argument("--corpus", type=Path, default=DEFAULT_CORPUS, help="input corpus directory")
    result.add_argument("--toolchain", default="nightly", help="Rust toolchain for cargo-fuzz (default: nightly)")
    result.add_argument("--time-seconds", type=positive_int, default=60, help="campaign duration (default: 60)")
    result.add_argument("--runs", type=positive_int, help="execution count instead of --time-seconds")
    result.add_argument("--timeout-seconds", type=positive_int, default=10, help="per-input timeout (default: 10)")
    result.add_argument("--max-len", type=positive_int, default=4 * 1024 * 1024, help="input limit in bytes (default: 4194304)")
    result.add_argument(
        "--sanitizer",
        choices=("address", "none"),
        default="address",
        help="cargo-fuzz sanitizer (default: address)",
    )
    result.add_argument("--debug", action="store_true", help="build the fuzz target without optimizations")
    result.add_argument("--dry-run", action="store_true", help="print the command without running it")
    return result


def prepare_corpus(corpus: Path, seeds: Path | None = None) -> int:
    """Create the writable corpus and copy in tracked seeds without replacing discoveries."""
    seeds = seeds or SEED_CORPUS
    if not seeds.is_dir():
        raise FileNotFoundError(f"seed corpus directory does not exist: {seeds}")
    corpus.mkdir(parents=True, exist_ok=True)
    copied = 0
    for seed in sorted(seeds.iterdir()):
        if seed.name == "README.md":
            continue
        destination = corpus / seed.name
        if seed.is_file() and not destination.exists():
            shutil.copyfile(seed, destination)
            copied += 1
    return copied


def main(argv: list[str] | None = None) -> int:
    args = parser().parse_args(argv)
    corpus = args.corpus if args.corpus.is_absolute() else ROOT / args.corpus
    if not (FUZZ_DIR / "Cargo.toml").is_file():
        print(f"cargo-fuzz project not found: {FUZZ_DIR / 'Cargo.toml'}", file=sys.stderr)
        return 2
    command = build_command(
        corpus=corpus,
        time_seconds=args.time_seconds,
        runs=args.runs,
        timeout_seconds=args.timeout_seconds,
        max_len=args.max_len,
        sanitizer=args.sanitizer,
        debug=args.debug,
        toolchain=args.toolchain,
    )
    print("+", subprocess.list2cmdline(command), flush=True)
    if args.dry_run:
        return 0
    if shutil.which("rustup") is None:
        print("rustup is required to select the nightly fuzzing toolchain", file=sys.stderr)
        return 2
    installed_toolchains = subprocess.run(
        ["rustup", "toolchain", "list"],
        cwd=ROOT,
        check=False,
        capture_output=True,
        text=True,
    )
    if installed_toolchains.returncode != 0:
        print("could not query installed Rust toolchains with rustup", file=sys.stderr)
        return 2
    toolchain_installed = any(
        fields
        and (fields[0] == args.toolchain or fields[0].startswith(f"{args.toolchain}-"))
        for fields in (line.split() for line in installed_toolchains.stdout.splitlines())
    )
    if not toolchain_installed:
        print(
            f"Rust toolchain {args.toolchain!r} is not installed; install it with `rustup toolchain install {args.toolchain} --component rust-src`",
            file=sys.stderr,
        )
        return 2
    if shutil.which("cargo-fuzz") is None:
        print("cargo-fuzz is not installed; install it with `cargo install cargo-fuzz`", file=sys.stderr)
        return 2
    try:
        copied = prepare_corpus(corpus)
    except OSError as error:
        print(f"could not prepare fuzz corpus: {error}", file=sys.stderr)
        return 2
    if copied:
        print(f"Copied {copied} tracked seed(s) into {corpus}", flush=True)
    environment = os.environ.copy()
    environment["RUSTUP_TOOLCHAIN"] = args.toolchain
    try:
        return subprocess.run(command, cwd=FUZZ_DIR, env=environment, check=False).returncode
    except OSError as error:
        print(f"could not start cargo-fuzz: {error}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())