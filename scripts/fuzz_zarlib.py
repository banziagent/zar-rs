#!/usr/bin/env python3
"""Run bounded cargo-fuzz campaigns against zarlib's archive parser."""

from __future__ import annotations

import argparse
from datetime import datetime, timezone
import os
import re
import shutil
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
FUZZ_DIR = ROOT / "fuzz"
TARGET = "archive_and_frames"
SEED_CORPUS = ROOT / "testdata" / "fuzz" / "zarlib_archive"
DEFAULT_CORPUS = FUZZ_DIR / "corpus" / TARGET
DEFAULT_REPORT = ROOT / "doc" / "fuzz-zarlib-report.md"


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
    result.add_argument(
        "--report",
        type=Path,
        default=DEFAULT_REPORT,
        help="Markdown report path (default: doc/fuzz-zarlib-report.md)",
    )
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


def corpus_file_count(corpus: Path) -> int:
    """Count corpus inputs, excluding any nested directories used by tooling."""
    return sum(1 for path in corpus.rglob("*") if path.is_file()) if corpus.is_dir() else 0


def write_report(
    report_path: Path,
    *,
    command: list[str],
    target: str,
    corpus: Path,
    corpus_before: int,
    corpus_after: int,
    elapsed_seconds: float,
    returncode: int,
    output: str,
) -> None:
    """Write a Markdown summary of a completed fuzz campaign."""
    status = "PASS" if returncode == 0 else "FAIL"
    iterations = re.findall(r"^#(\d+)\s", output, flags=re.MULTILINE)
    iteration_result = f"{max(map(int, iterations)):,}" if iterations else "Not reported"
    output_lines = output.splitlines()
    output_excerpt = "\n".join(output_lines[-30:]) if output_lines else "(no output captured)"
    test_result = (
        "PASS — campaign completed without a reported crash"
        if returncode == 0
        else f"FAIL — campaign exited with status {returncode}; see output below"
    )
    report = f"""# zarlib fuzz campaign report

- **Run date (UTC):** {datetime.now(timezone.utc).isoformat(timespec="seconds")}
- **Status:** {status}
- **Target:** `{target}`
- **Duration:** {elapsed_seconds:.2f} seconds
- **Exit code:** {returncode}
- **Fuzzer executions:** {iteration_result}
- **Corpus inputs:** {corpus_before} before the run; {corpus_after} after the run
- **Corpus directory:** `{corpus}`

## Tests and results

| Test | Result |
|---|---|
| Container header parsing (`ContainerHeader::read_from`) | {test_result} |
| Commit header parsing (`CommitHeader::read_fixed`) | {test_result} |
| Header frame parsing and decompression | {test_result} |
| Block frame parsing and decompression | {test_result} |
| Archive listing with resource limits | {test_result} |
| Archive extraction with resource limits | {test_result} |

## Command

```text
{subprocess.list2cmdline(command)}
```

## Final fuzzer output

The excerpt below contains the final 30 lines of captured output.

```text
{output_excerpt}
```
"""
    report_path.parent.mkdir(parents=True, exist_ok=True)
    report_path.write_text(report, encoding="utf-8")


def main(argv: list[str] | None = None) -> int:
    args = parser().parse_args(argv)
    corpus = args.corpus if args.corpus.is_absolute() else ROOT / args.corpus
    report_path = args.report if args.report.is_absolute() else ROOT / args.report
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
    corpus_before = corpus_file_count(corpus)
    environment = os.environ.copy()
    environment["RUSTUP_TOOLCHAIN"] = args.toolchain
    started = time.monotonic()
    try:
        result = subprocess.run(
            command,
            cwd=FUZZ_DIR,
            env=environment,
            check=False,
            capture_output=True,
            text=True,
        )
    except OSError as error:
        print(f"could not start cargo-fuzz: {error}", file=sys.stderr)
        return 2
    elapsed = time.monotonic() - started
    output = "\n".join(
        part for part in (getattr(result, "stdout", ""), getattr(result, "stderr", "")) if part
    )
    if output:
        print(output, end="" if output.endswith("\n") else "\n", flush=True)
    try:
        write_report(
            report_path,
            command=command,
            target=TARGET,
            corpus=corpus,
            corpus_before=corpus_before,
            corpus_after=corpus_file_count(corpus),
            elapsed_seconds=elapsed,
            returncode=result.returncode,
            output=output,
        )
    except OSError as error:
        print(f"could not write fuzz report {report_path}: {error}", file=sys.stderr)
        return 2
    print(f"Wrote fuzz campaign report to {report_path}", flush=True)
    return result.returncode


if __name__ == "__main__":
    raise SystemExit(main())