#!/usr/bin/env python3
"""Benchmark native archive creation and extraction tools against one ZAR dataset.

The script extracts a source ZAR once, creates ZIP, 7z, RAR, TAR, TAR.GZ,
TAR.XZ, and ZAR archives with their respective tools and exports every supported
foreign output format from the source ZAR with `zarc export`, then times native
extraction and zarc's import/extraction path. TGZ and TXZ aliases are not benchmarked
separately. An additional RAR archive is prepared outside the timed creation
suite for extractor comparison. Extraction is checked against the source
tree's regular-file paths and sizes after each timed run. Timings are wall-clock
measurements; cache state is not forcibly changed. Use `--format` or `--formats`
with repeated or comma-separated names to benchmark only selected archive formats.
"""

from __future__ import annotations

import argparse
import datetime as dt
import hashlib
import html
import json
import os
import platform
import re
import shutil
import statistics
import subprocess
import sys
import tempfile
import threading
import time
from collections.abc import Callable, Collection, Sequence
from dataclasses import dataclass, field
from pathlib import Path

import psutil

ROOT = Path(__file__).resolve().parents[1]
DEFAULT_ARCHIVE = ROOT / "testdata" / "linux-6.18.67-built.zar"
DEFAULT_ZARC = ROOT / "target" / "release" / ("zarc.exe" if os.name == "nt" else "zarc")
if not DEFAULT_ZARC.is_file():
    DEFAULT_ZARC = (
        ROOT / "target" / "debug" / ("zarc.exe" if os.name == "nt" else "zarc")
    )
DEFAULT_REPORT = (
    ROOT / "doc" / "benchmarks" / "benchmark-extract-create-linux-6.18.67-built.md"
)
MIB = 1024 * 1024
SUPPORTED_FORMATS = ("zip", "7z", "rar", "tar", "tar.gz", "tar.xz")
BENCHMARK_FORMATS = (*SUPPORTED_FORMATS, "zar")
ZARC_EXPORT_FORMATS = SUPPORTED_FORMATS
# Match native benchmark settings: zip -6, 7z -mx=5, rar -m3, and gzip/xz preset 6.
# ZAR's shared 0-9 level 6 maps to native RAR level 3. Uncompressed TAR has no level.
ZARC_COMPRESSION_LEVELS = {
    "zip": 6,
    "7z": 5,
    "rar": 6,
    "tar.gz": 6,
    "tar.xz": 6,
}
HEARTBEAT_INTERVAL_SECONDS = 15
MEMORY_SAMPLE_INTERVAL_SECONDS = 0.1
DEFAULT_TIMEOUT_SECONDS = 7200.0
DISK_SPACE_MARGIN_BYTES = 64 * MIB
RESULT_CACHE_SCHEMA = 1
RESULT_CACHE_DIRECTORY = ".benchmark_extract_create"


def normalize_formats(formats: Collection[str] | None) -> tuple[str, ...]:
    """Return a canonical, deduplicated format selection or reject invalid names."""
    if formats is None:
        return BENCHMARK_FORMATS
    values = (formats,) if isinstance(formats, str) else formats
    requested: list[str] = []
    for value in values:
        for item in value.split(","):
            fmt = item.strip().lower()
            if not fmt:
                raise ValueError("format filter contains an empty archive format")
            requested.append(fmt)
    if not requested:
        raise ValueError("format filter must select at least one archive format")
    unknown = sorted(set(requested) - set(BENCHMARK_FORMATS))
    if unknown:
        supported = ", ".join(BENCHMARK_FORMATS)
        raise ValueError(
            f"unsupported archive format(s): {', '.join(unknown)}; "
            f"choose from: {supported}"
        )
    selected = set(requested)
    return tuple(fmt for fmt in BENCHMARK_FORMATS if fmt in selected)


@dataclass
class MemorySample:
    run: int
    elapsed: float
    rss_bytes: int


@dataclass
class Result:
    operation: str
    archive_format: str
    tool: str
    status: str = "pending"
    seconds: list[float] = field(default_factory=list)
    archive_bytes: int | None = None
    detail: str = ""
    peak_rss_bytes: int | None = None
    memory_samples: list[MemorySample] = field(default_factory=list)

    @property
    def median(self) -> float | None:
        return statistics.median(self.seconds) if self.seconds else None

    @property
    def tool_id(self) -> str:
        """Return the executable identity used for interactive chart highlighting."""
        if self.tool.startswith("native: "):
            return self.tool.removeprefix("native: ")
        if self.tool == "rar (extract fallback)":
            return "rar"
        return self.tool


def _record_peak(result: Result, peak_rss_bytes: int | None) -> None:
    if peak_rss_bytes is not None:
        result.peak_rss_bytes = max(result.peak_rss_bytes or 0, peak_rss_bytes)


def _record_memory(
    result: Result,
    run_index: int,
    peak_rss_bytes: int | None,
    samples: list[tuple[float, int]],
) -> None:
    _record_peak(result, peak_rss_bytes)
    result.memory_samples.extend(
        MemorySample(run_index, elapsed, rss_bytes) for elapsed, rss_bytes in samples
    )


def report_progress(phase: str, current: int, total: int, message: str) -> None:
    """Print a flushed progress update that remains visible during captured commands."""
    print(f"[{phase} {current}/{total}] {message}", file=sys.stderr, flush=True)


def _start_heartbeat(
    task: str | None,
) -> tuple[threading.Event, threading.Thread | None]:
    stop = threading.Event()
    if task is None:
        return stop, None

    started = time.monotonic()

    def heartbeat() -> None:
        while not stop.wait(HEARTBEAT_INTERVAL_SECONDS):
            elapsed = time.monotonic() - started
            print(
                f"  still running: {task} ({elapsed:.0f} s elapsed)",
                file=sys.stderr,
                flush=True,
            )

    thread = threading.Thread(target=heartbeat, name="benchmark-progress", daemon=True)
    thread.start()
    return stop, thread


def _stop_heartbeat(heartbeat: tuple[threading.Event, threading.Thread | None]) -> None:
    stop, thread = heartbeat
    stop.set()
    if thread is not None:
        thread.join()


class PeakRSSMonitor:
    """Sample the RSS of new child process trees and retain the peak byte count."""

    def __init__(self) -> None:
        self._parent = psutil.Process()
        self._existing_children: set[psutil.Process] = set()
        self._stop_event = threading.Event()
        self._thread: threading.Thread | None = None
        self._peak_rss_bytes = 0
        self._samples: list[tuple[float, int]] = []
        self._start_time = 0.0
        self._error: Exception | None = None

    def start(self) -> None:
        self._existing_children = set(self._parent.children())
        self._stop_event.clear()
        self._error = None
        self._peak_rss_bytes = 0
        self._samples.clear()
        self._start_time = time.monotonic()
        self._thread = threading.Thread(target=self._run, daemon=True)
        self._thread.start()

    def stop(self) -> int | None:
        if self._thread is not None:
            self._stop_event.set()
            self._thread.join()
            self._thread = None
        self._sample()
        if self._error is not None:
            raise RuntimeError(f"Memory monitoring failed: {self._error}") from self._error
        return self._peak_rss_bytes or None

    @property
    def samples(self) -> list[tuple[float, int]]:
        return list(self._samples)

    def _run(self) -> None:
        try:
            while not self._stop_event.wait(MEMORY_SAMPLE_INTERVAL_SECONDS):
                self._sample()
        except Exception as error:
            self._error = error

    def _sample(self) -> None:
        try:
            rss = 0
            sampled = False
            for child in self._parent.children():
                if child in self._existing_children:
                    continue
                try:
                    processes = [child, *child.children(recursive=True)]
                except psutil.NoSuchProcess:
                    continue
                for process in processes:
                    try:
                        rss += process.memory_info().rss
                        sampled = True
                    except psutil.NoSuchProcess:
                        continue
            if sampled:
                self._samples.append((time.monotonic() - self._start_time, rss))
                self._peak_rss_bytes = max(self._peak_rss_bytes, rss)
        except Exception as error:
            self._error = error


def _execute(
    command: Sequence[str],
    *,
    cwd: Path | None = None,
    timeout: float = DEFAULT_TIMEOUT_SECONDS,
    task: str | None = None,
) -> tuple[subprocess.CompletedProcess[str], int | None, list[tuple[float, int]]]:
    monitor = PeakRSSMonitor()
    monitor.start()
    heartbeat = _start_heartbeat(task)
    try:
        completed = subprocess.run(
            list(map(str, command)),
            cwd=cwd,
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            text=True,
            errors="replace",
            check=False,
            timeout=timeout,
        )
    finally:
        _stop_heartbeat(heartbeat)
        peak_rss_bytes = monitor.stop()
    return completed, peak_rss_bytes, monitor.samples


def run(
    command: Sequence[str],
    *,
    cwd: Path | None = None,
    timeout: float = DEFAULT_TIMEOUT_SECONDS,
    task: str | None = None,
    memory_samples: list[tuple[float, int]] | None = None,
) -> int | None:
    completed, peak_rss_bytes, samples = _execute(
        command, cwd=cwd, timeout=timeout, task=task
    )
    if memory_samples is not None:
        memory_samples.extend(samples)
    if completed.returncode:
        output = completed.stdout[-4000:]
        raise RuntimeError(
            f"exit {completed.returncode}: {' '.join(map(str, command))}\n{output}"
        )
    return peak_rss_bytes


def require_disk_space(root: Path, required_bytes: int, task: str) -> None:
    """Fail before extraction when the destination cannot hold the expected tree."""
    available = shutil.disk_usage(root).free
    if available < required_bytes:
        required_gib = required_bytes / (1024 * MIB)
        available_gib = available / (1024 * MIB)
        raise RuntimeError(
            f"insufficient disk space for {task}: need at least {required_gib:.2f} GiB, "
            f"but only {available_gib:.2f} GiB are available at {root}"
        )


def safe_path_component(value: str) -> str:
    """Return a portable path component without spaces, colons, or slashes."""
    return re.sub(r"[^A-Za-z0-9._-]+", "-", value).strip("-") or "case"


def file_sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as source:
        for chunk in iter(lambda: source.read(MIB), b""):
            digest.update(chunk)
    return digest.hexdigest()


def tool_cache_metadata(tools: dict[str, str]) -> dict[str, object]:
    version_args = {
        "zip": ["-v"],
        "unzip": ["-v"],
        "7z": ["--help"],
    }
    metadata: dict[str, object] = {}
    for name, executable in sorted(tools.items()):
        path = Path(executable)
        stat = path.stat()
        metadata[name] = {
            "path": str(path),
            "size": stat.st_size,
            "mtime_ns": stat.st_mtime_ns,
            "version": tool_version(executable, version_args.get(name, ["--version"])),
        }
    return metadata


class ResultCache:
    """Resumable per-case results and archives for one benchmark configuration."""

    def __init__(self, root: Path, *, export_base: Path | None = None) -> None:
        self.root = root
        self.results = root / "results"
        self.archives = export_base if export_base is not None else root / "archives"
        self._generated_archives: set[Path] = set()
        self.results.mkdir(parents=True, exist_ok=True)
        self.archives.mkdir(parents=True, exist_ok=True)

    @classmethod
    def create(
        cls,
        archive: Path,
        repetitions: int,
        timeout: float,
        tools: dict[str, str],
        *,
        formats: Collection[str] | None = None,
        cache_base: Path | None = None,
        export_base: Path | None = None,
    ) -> ResultCache:
        archive = archive.resolve()
        metadata = {
            "schema": RESULT_CACHE_SCHEMA,
            "script_sha256": file_sha256(Path(__file__).resolve()),
            "archive_sha256": file_sha256(archive),
            "archive_size": archive.stat().st_size,
            "repetitions": repetitions,
            "timeout": timeout,
            "formats": normalize_formats(formats),
            "compression_levels": ZARC_COMPRESSION_LEVELS,
            "platform": platform.platform(),
            "cpu": platform.processor() or platform.machine(),
            "cpu_count": os.cpu_count(),
            "tools": tool_cache_metadata(tools),
        }
        encoded = json.dumps(
            metadata, sort_keys=True, separators=(",", ":")
        ).encode()
        fingerprint = hashlib.sha256(encoded).hexdigest()[:16]
        name = f"{safe_path_component(archive.stem)}-{fingerprint}"
        base = cache_base if cache_base is not None else Path.cwd()
        root = base / RESULT_CACHE_DIRECTORY / name
        cache = cls(root, export_base=export_base)
        print(f"Result cache: {root}", file=sys.stderr, flush=True)
        return cache

    @staticmethod
    def identity(result: Result) -> str:
        return f"{result.operation}/{result.archive_format}/{result.tool}"

    def path(self, result: Result) -> Path:
        return self.results / f"{safe_path_component(self.identity(result))}.json"

    def archive(self, filename: str) -> Path:
        path = self.archives / filename
        self._generated_archives.add(path)
        return path

    def load(self, result: Result) -> Result | None:
        path = self.path(result)
        if not path.is_file():
            return None
        identity = self.identity(result)
        try:
            payload = json.loads(path.read_text(encoding="utf-8"))
            if (
                payload.get("schema") != RESULT_CACHE_SCHEMA
                or payload.get("identity") != identity
            ):
                return None
            data = payload["result"]
            archive_bytes = data["archive_bytes"]
            peak_rss_bytes = data["peak_rss_bytes"]
            cached = Result(
                operation=data["operation"],
                archive_format=data["archive_format"],
                tool=data["tool"],
                status=data["status"],
                seconds=[float(value) for value in data["seconds"]],
                archive_bytes=(
                    int(archive_bytes) if archive_bytes is not None else None
                ),
                detail=data["detail"],
                peak_rss_bytes=(
                    int(peak_rss_bytes) if peak_rss_bytes is not None else None
                ),
                memory_samples=[
                    MemorySample(int(run), float(elapsed), int(rss_bytes))
                    for run, elapsed, rss_bytes in data["memory_samples"]
                ],
            )
            if self.identity(cached) != identity:
                return None
            return cached
        except (OSError, ValueError, TypeError, KeyError, AttributeError) as error:
            print(
                f"Ignoring invalid result cache {path}: {error}",
                file=sys.stderr,
                flush=True,
            )
            return None

    def store(self, result: Result) -> None:
        path = self.path(result)
        payload = {
            "schema": RESULT_CACHE_SCHEMA,
            "identity": self.identity(result),
            "result": {
                "operation": result.operation,
                "archive_format": result.archive_format,
                "tool": result.tool,
                "status": result.status,
                "seconds": result.seconds,
                "archive_bytes": result.archive_bytes,
                "detail": result.detail,
                "peak_rss_bytes": result.peak_rss_bytes,
                "memory_samples": [
                    [sample.run, sample.elapsed, sample.rss_bytes]
                    for sample in result.memory_samples
                ],
            },
        }
        temporary = path.with_name(f".{path.name}.{os.getpid()}.tmp")
        temporary.write_text(
            json.dumps(payload, indent=2, sort_keys=True) + "\n",
            encoding="utf-8",
        )
        temporary.replace(path)

    def cleanup(self) -> None:
        shutil.rmtree(self.root)
        for path in self._generated_archives:
            path.unlink(missing_ok=True)
        try:
            self.root.parent.rmdir()
        except OSError:
            # Other configurations may still have resumable state here.
            pass


def finish_result_cache(cache: ResultCache, *, keep: bool) -> None:
    """Keep or remove a completed run's results and generated archives."""
    if keep:
        print(f"Result cache kept: {cache.root}", file=sys.stderr, flush=True)
        return
    try:
        cache.cleanup()
    except OSError as error:
        print(
            f"Warning: could not remove result cache {cache.root}: {error}",
            file=sys.stderr,
            flush=True,
        )
    else:
        print(f"Result cache removed: {cache.root}", file=sys.stderr, flush=True)


def manifest(root: Path, *, progress_task: str | None = None) -> dict[str, int]:
    """Return regular-file paths and sizes without following directory symlinks."""
    if not root.is_dir():
        raise ValueError(f"source tree is not a directory: {root}")
    files: dict[str, int] = {}
    started = time.monotonic()
    for directory, dirnames, filenames in os.walk(root, followlinks=False):
        current = Path(directory)
        dirnames[:] = sorted(
            name for name in dirnames if not (current / name).is_symlink()
        )
        for name in filenames:
            path = current / name
            if path.is_symlink():
                continue
            if path.is_file():
                files[path.relative_to(root).as_posix()] = path.stat().st_size
                if progress_task and len(files) % 10000 == 0:
                    elapsed = time.monotonic() - started
                    print(
                        f"  {progress_task}: scanned {len(files):,} files ({elapsed:.0f} s)",
                        file=sys.stderr,
                        flush=True,
                    )
    return files


def verify_tree(
    root: Path, expected: dict[str, int], *, progress_task: str | None = None
) -> None:
    actual = manifest(root, progress_task=progress_task)
    missing = sorted(expected.keys() - actual.keys())
    extra = sorted(actual.keys() - expected.keys())
    changed = sorted(
        path
        for path in expected.keys() & actual.keys()
        if expected[path] != actual[path]
    )
    if missing or extra or changed:
        raise RuntimeError(
            f"extracted tree mismatch: {len(missing)} missing, {len(extra)} extra, "
            f"{len(changed)} size mismatches; examples: missing={missing[:3]}, "
            f"extra={extra[:3]}, changed={changed[:3]}"
        )


def source_root(extracted: Path) -> Path:
    children = list(extracted.iterdir())
    files_at_root = [
        path for path in children if path.is_file() and not path.is_symlink()
    ]
    dirs_at_root = [
        path for path in children if path.is_dir() and not path.is_symlink()
    ]
    if not files_at_root and len(dirs_at_root) == 1 and len(children) == 1:
        return dirs_at_root[0]
    return extracted


def count_symlinks(root: Path) -> int:
    count = 0
    for directory, dirnames, filenames in os.walk(root, followlinks=False):
        current = Path(directory)
        count += sum((current / name).is_symlink() for name in dirnames)
        count += sum((current / name).is_symlink() for name in filenames)
    return count


def zarc_compression_level(fmt: str) -> int | None:
    """Return zarc's level matching the native-tool benchmark setting."""
    return ZARC_COMPRESSION_LEVELS.get(fmt)


def create_command(
    fmt: str,
    archive: Path,
    source: Path,
    tools: dict[str, str],
    *,
    creator: str = "native",
    source_archive: Path | None = None,
) -> tuple[list[str], Path | None]:
    parent = source.parent
    name = source.name
    if creator == "zarc" and fmt in ZARC_EXPORT_FORMATS:
        if source_archive is None:
            raise ValueError("source_archive is required for zarc export benchmarks")
        command = [
            tools["zarc"],
            "export",
            "--no-config",
            "--no-progress",
            "--existing",
            "overwrite",
        ]
        if os.name == "nt":
            command.extend(["--collision", "rename"])
        level = zarc_compression_level(fmt)
        if level is not None:
            command.extend(["--compression-level", str(level)])
        command.extend([str(source_archive), str(archive)])
        return command, None
    if fmt == "zip":
        return [tools["zip"], "-q", "-r", "-6", "-y", str(archive), name], parent
    if fmt == "7z":
        return [
            tools["7z"],
            "a",
            "-t7z",
            "-mx=5",
            "-bd",
            "-snl",
            str(archive),
            name,
        ], parent
    if fmt == "rar":
        return [
            tools["rar"],
            "a",
            "-r",
            "-idq",
            "-m3",
            "-ol",
            str(archive),
            name,
        ], parent
    if fmt == "tar":
        return [tools["tar"], "-cf", str(archive), "-C", str(parent), name], None
    if fmt == "tar.gz":
        return [tools["tar"], "-czf", str(archive), "-C", str(parent), name], None
    if fmt == "tar.xz":
        return [tools["tar"], "-cJf", str(archive), "-C", str(parent), name], None
    if fmt == "zar":
        return [
            tools["zarc"],
            "create",
            "--no-config",
            "--no-progress",
            str(archive),
            name,
        ], parent
    raise ValueError(f"unsupported creation format: {fmt}")


def creation_specs(
    formats: Collection[str] | None = None,
) -> list[tuple[str, str, str, list[str]]]:
    """Return (format, creator label, command format, required tools) benchmark cases."""
    native = [
        ("zip", "native: zip", "zip", ["zip"]),
        ("7z", "native: 7z", "7z", ["7z"]),
        ("rar", "native: rar", "rar", ["rar"]),
        ("tar", "native: tar", "tar", ["tar"]),
        ("tar.gz", "native: tar", "tar.gz", ["tar"]),
        ("tar.xz", "native: tar", "tar.xz", ["tar"]),
        ("zar", "zarc", "zar", ["zarc"]),
    ]
    direct = [(fmt, "zarc", fmt, ["zarc"]) for fmt in ZARC_EXPORT_FORMATS]
    for i in reversed(range(len(native))):
        try:
            idx = ZARC_EXPORT_FORMATS.index(native[i][0])
            native.insert(i + 1, direct[idx])
        except ValueError:
            continue
    included = {fmt for fmt, creator, _, _ in native if creator == "zarc"}
    native.extend(spec for spec in direct if spec[0] not in included)
    selected = set(normalize_formats(formats))
    return [spec for spec in native if spec[0] in selected]


def rar_extraction_command(
    executable: str, archive: Path, destination: Path
) -> list[str]:
    """Extract RAR without prompts, including on repeated benchmark runs."""
    return [
        executable,
        "x",
        "-idq",
        "-y",
        "-o+",
        str(archive),
        f"{destination}{os.sep}",
    ]


def extraction_command(
    fmt: str, archive: Path, destination: Path, tools: dict[str, str]
) -> tuple[list[str], Path | None]:
    if fmt == "zip":
        return [tools["unzip"], "-q", "-o", str(archive), "-d", str(destination)], None
    if fmt == "7z":
        return [tools["7z"], "x", "-bd", "-y", f"-o{destination}", str(archive)], None
    if fmt in ("tar", "tar.gz", "tar.xz"):
        flag = "-xf" if fmt == "tar" else "-xzf" if fmt == "tar.gz" else "-xJf"
        return [tools["tar"], flag, str(archive), "-C", str(destination)], None
    if fmt == "rar":
        rar = tools.get("unrar") or tools["rar"]
        return rar_extraction_command(rar, archive, destination), None
    if fmt == "zar":
        command = [tools["zarc"], "extract", "--no-config", "--no-progress"]
        if os.name == "nt":
            command.extend(["--collision", "rename"])
        command.extend(["--output", str(destination), str(archive)])
        return command, None
    raise ValueError(f"unsupported extraction format: {fmt}")


def extraction_tools(fmt: str, tools: dict[str, str]) -> list[tuple[str, str]]:
    """Select native extractor plus zarc's importer, without duplicate cases."""
    native = {
        "zip": ("unzip", "unzip"),
        "7z": ("7z", "7z"),
        "tar": ("tar", "tar"),
        "tar.gz": ("tar", "tar"),
        "tar.xz": ("tar", "tar"),
        "zar": ("zarc", "zarc"),
    }
    if fmt == "rar":
        extractor = tools.get("unrar", tools["rar"])
        label = "unrar" if "unrar" in tools else "rar (extract fallback)"
        return [(extractor, label), (tools["zarc"], "zarc")]
    native_name, label = native[fmt]
    selected = [(tools[native_name], label)] if native_name in tools else []
    if fmt != "zar":
        selected.append((tools["zarc"], "zarc"))
    return selected


def run_7z_extract(
    command: list[str],
    *,
    expected_link_warnings: int,
    task: str | None = None,
    timeout: float = DEFAULT_TIMEOUT_SECONDS,
    memory_samples: list[tuple[float, int]] | None = None,
) -> int | None:
    completed, peak_rss_bytes, samples = _execute(
        command, timeout=timeout, task=task
    )
    if memory_samples is not None:
        memory_samples.extend(samples)
    if completed.returncode == 0:
        return peak_rss_bytes
    warnings = [
        line
        for line in completed.stdout.splitlines()
        if re.match(r"^ERROR: Dangerous (?:symbolic )?link path was ignored :", line)
    ]
    errors = [
        line for line in completed.stdout.splitlines() if line.startswith("ERROR: ")
    ]
    if (
        completed.returncode == 2
        and expected_link_warnings > 0
        and 0 < len(warnings) <= expected_link_warnings
        and len(errors) == len(warnings)
        and f"Sub items Errors: {len(warnings)}" in completed.stdout
    ):
        return peak_rss_bytes
    raise RuntimeError(
        f"7z extraction exited {completed.returncode}: {' '.join(command)}\n"
        f"{completed.stdout[-4000:]}"
    )


def locate_tools(zarc: str | None = None) -> dict[str, str]:
    tools: dict[str, str] = {}
    for name in ("zip", "unzip", "7z", "tar", "rar", "unrar"):
        found = shutil.which(name)
        if found:
            tools[name] = found
    selected_zarc = zarc or (
        str(DEFAULT_ZARC) if DEFAULT_ZARC.is_file() else shutil.which("zarc")
    )
    if selected_zarc:
        # Creation commands run with the source parent as cwd, so a relative
        # executable path must not be reinterpreted from that directory.
        resolved = shutil.which(selected_zarc) or selected_zarc
        tools["zarc"] = str(Path(resolved).expanduser().resolve())
    return tools


def required_tools(formats: Collection[str] | None = None) -> tuple[str, ...]:
    """Return utilities needed by the selected formats, in preflight order."""
    selected = normalize_formats(formats)
    required = ["zarc"]
    if "zip" in selected:
        required.extend(("zip", "unzip"))
    if "7z" in selected:
        required.append("7z")
    if any(fmt in selected for fmt in ("tar", "tar.gz", "tar.xz")):
        required.append("tar")
    # rar creates both the native case and the additional extraction fixture.
    # Its `x` command also extracts, so a separate unrar executable is optional.
    if "rar" in selected:
        required.append("rar")
    return tuple(required)


def missing_tools(
    tools: dict[str, str], formats: Collection[str] | None = None
) -> list[str]:
    """Check all requested archiver utilities before touching the benchmark data."""
    return [name for name in required_tools(formats) if name not in tools]


def tool_version(executable: str, args: Sequence[str]) -> str:
    try:
        result = subprocess.run(
            [executable, *args],
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            text=True,
            errors="replace",
            timeout=15,
            check=False,
        )
    except (OSError, subprocess.TimeoutExpired) as error:
        return f"unavailable ({error})"
    lines = [line.strip() for line in result.stdout.splitlines() if line.strip()]
    return lines[0] if lines else f"exit {result.returncode}"


def create_rar_fixture(
    source: Path,
    output: Path,
    tools: dict[str, str],
    *,
    timeout: float = DEFAULT_TIMEOUT_SECONDS,
) -> None:
    rar = tools.get("rar")
    if not rar:
        raise RuntimeError("RAR fixture preparation requires the `rar` command")
    run(
        [rar, "a", "-r", "-idq", "-m3", "-ol", str(output), source.name],
        cwd=source.parent,
        timeout=timeout,
    )


def _memory_series(result: Result) -> list[tuple[float, float]]:
    """Average RSS samples into 100 ms buckets and return GiB values."""
    buckets: dict[int, list[int]] = {}
    for sample in result.memory_samples:
        bucket = round(sample.elapsed / MEMORY_SAMPLE_INTERVAL_SECONDS)
        buckets.setdefault(bucket, []).append(sample.rss_bytes)
    return [
        (
            bucket * MEMORY_SAMPLE_INTERVAL_SECONDS,
            sum(values) / len(values) / (1024**3),
        )
        for bucket, values in sorted(buckets.items())
    ]


def svg_chart(
    create_results: list[Result],
    extract_results: list[Result],
    source_bytes: int,
) -> str:
    """Return an SVG with size, timing, and RAM time-series panels."""
    width = 1120
    label_width = 250
    plot_width = 700
    row_height = 30
    top = 120
    colors = {
        "zar": "#2563eb",
        "zip": "#16a34a",
        "7z": "#9333ea",
        "tar": "#0891b2",
        "tar.gz": "#ea580c",
        "tar.xz": "#4f46e5",
        "rar": "#0f766e",
    }

    def bounds(item: Result, kind: str) -> tuple[float, float] | None:
        if item.status != "ok":
            return None
        if kind == "size":
            if item.archive_bytes is None:
                return None
            return 0.0, item.archive_bytes / MIB
        if not item.seconds:
            return None
        return min(item.seconds), max(item.seconds)

    def chart_panel(
        title: str,
        unit: str,
        y: int,
        items: list[Result],
        kind: str,
    ) -> str:
        scale_max = 1.0
        for item in items:
            measurement = bounds(item, kind)
            if measurement is not None:
                scale_max = max(scale_max, measurement[1])
        parts = [f'<text x="24" y="{y}" class="heading">{html.escape(title)}</text>']
        plot_x = label_width
        grid_top = y + 34
        grid_height = row_height * len(items)
        for tick in range(5):
            x = plot_x + int(plot_width * tick / 4)
            parts.append(
                f'<line x1="{x}" y1="{grid_top}" x2="{x}" y2="{grid_top + grid_height}" class="grid"/>'
            )
            parts.append(
                f'<text x="{x}" y="{grid_top - 8}" text-anchor="middle" class="axis">'
                f"{scale_max * tick / 4:.1f}</text>"
            )
        for index, item in enumerate(items):
            row_y = grid_top + index * row_height
            label = f"{item.archive_format} / {item.tool}"
            parts.append(
                f'<g class="bar-row" data-tool="{html.escape(item.tool_id)}" tabindex="0">'
            )
            parts.append(f"<title>{html.escape(label)}</title>")
            parts.append(
                f'<text x="{label_width - 12}" y="{row_y + 17}" '
                f'text-anchor="end" class="label">{html.escape(label)}</text>'
            )
            measurement = bounds(item, kind)
            if measurement is None:
                status = item.status.upper() if item.status != "ok" else "N/A"
                parts.append(
                    f'<text x="{plot_x + 8}" y="{row_y + 17}" class="value">{status}</text>'
                )
                parts.append("</g>")
                continue
            minimum, value = measurement
            bar_x = plot_x + int(plot_width * minimum / scale_max)
            bar_width = max(1, int(plot_width * (value - minimum) / scale_max))
            color = colors.get(item.archive_format.split(" ", 1)[0], "#64748b")
            value_label = (
                f"{value:.2f} {unit}"
                if kind == "size"
                else f"{minimum:.2f}-{value:.2f} {unit}"
            )
            parts.extend(
                [
                    (
                        f'<rect class="bar" x="{bar_x}" y="{row_y + 3}" width="{bar_width}" '
                        f'height="18" rx="4" fill="{color}"/>'
                    ),
                    (
                        f'<text x="{bar_x + bar_width + 8}" y="{row_y + 17}" '
                        f'class="value">{value_label}</text>'
                    ),
                ]
            )
            parts.append("</g>")
        return "\n".join(parts)

    def memory_panel(
        title: str, y: int, items: list[Result], panel_id: str
    ) -> tuple[str, int]:
        series: list[tuple[Result, list[tuple[float, float]]]] = []
        for item in items:
            if item.status == "ok":
                samples = _memory_series(item)
                if samples:
                    series.append((item, samples))
        all_values = [
            value for _, samples in series for _, value in samples
        ]
        parts = [f'<text x="24" y="{y}" class="heading">{html.escape(title)}</text>']
        plot_x = label_width
        chart_top = y + 34
        chart_height = 160
        chart_bottom = chart_top + chart_height
        if not all_values:
            parts.append(
                f'<text x="{plot_x}" y="{chart_top + chart_height // 2}" '
                'class="axis">No RAM samples recorded</text>'
            )
            return "\n".join(parts), 250

        max_time = max(
            elapsed for _, samples in series for elapsed, _ in samples
        )
        max_time = max(max_time, 1.0)
        value_max = max(max(all_values), 0.1)
        for tick in range(5):
            y_pos = chart_bottom - int(chart_height * tick / 4)
            parts.append(
                f'<line x1="{plot_x}" y1="{y_pos}" x2="{plot_x + plot_width}" '
                f'y2="{y_pos}" class="grid"/>'
            )
            parts.append(
                f'<text x="{plot_x - 8}" y="{y_pos + 4}" text-anchor="end" '
                f'class="axis">{value_max * tick / 4:.2f}</text>'
            )
        parts.append(
            f'<text x="{plot_x - 8}" y="{chart_top - 14}" text-anchor="end" '
            'class="axis">RAM (GiB)</text>'
        )
        for tick in range(5):
            x = plot_x + int(plot_width * tick / 4)
            parts.append(
                f'<text x="{x}" y="{chart_bottom + 16}" text-anchor="middle" '
                f'class="axis">{max_time * tick / 4:.1f}s</text>'
            )

        for index, (item, samples) in enumerate(series):
            series_id = f"{panel_id}-{index}"
            label = f"{item.archive_format} / {item.tool}"

            def _to_px(elapsed: float, value: float) -> tuple[int, int]:
                x = plot_x + int(plot_width * elapsed / max_time)
                y = chart_bottom - int(chart_height * value / value_max)
                return x, y

            points = " ".join(
                f"{_to_px(elapsed, value)[0]},{_to_px(elapsed, value)[1]}"
                for elapsed, value in samples
            )
            color = colors.get(item.archive_format.split(" ", 1)[0], "#64748b")
            dash = "6,3" if item.tool_id == "zarc" else ""
            if len(samples) == 1:
                x, y = _to_px(*samples[0])
                parts.append(
                    f'<circle class="resource-line ram-line" data-tool="{html.escape(item.tool_id)}" '
                    f'data-series="{series_id}" tabindex="0" role="img" '
                    f'aria-label="{html.escape(label)}" cx="{x}" cy="{y}" r="4" '
                    f'fill="{color}" stroke="{color}"/>'
                )
            else:
                parts.append(
                    f'<polyline class="resource-line ram-line" data-tool="{html.escape(item.tool_id)}" '
                    f'data-series="{series_id}" tabindex="0" role="img" '
                    f'aria-label="{html.escape(label)}" points="{points}" fill="none" '
                    f'stroke="{color}" stroke-width="1.5" stroke-dasharray="{dash}"/>'
                )

        legend_columns = 3
        legend_column_width = (width - plot_x - 24) // legend_columns
        legend_row_height = 24
        parts.append(f'<g class="ram-legend" role="group" aria-label="{html.escape(title)} legend">')
        for index, (item, _) in enumerate(series):
            row, column = divmod(index, legend_columns)
            entry_x = plot_x + column * legend_column_width
            entry_y = chart_bottom + 40 + row * legend_row_height
            series_id = f"{panel_id}-{index}"
            label = f"{item.archive_format} / {item.tool}"
            color = colors.get(item.archive_format.split(" ", 1)[0], "#64748b")
            dash = "6,3" if item.tool_id == "zarc" else ""
            parts.append(
                f'<g class="ram-legend-entry" data-tool="{html.escape(item.tool_id)}" '
                f'data-series="{series_id}" tabindex="0" role="img" '
                f'aria-label="{html.escape(label)}">'
            )
            parts.append(f"<title>{html.escape(label)}</title>")
            parts.append(
                f'<rect class="legend-hit-area" x="{entry_x}" y="{entry_y - 15}" '
                f'width="{legend_column_width - 8}" height="22" rx="2" fill="transparent"/>'
            )
            parts.append(
                f'<line x1="{entry_x + 6}" y1="{entry_y - 4}" x2="{entry_x + 28}" '
                f'y2="{entry_y - 4}" stroke="{color}" stroke-width="2" '
                f'stroke-dasharray="{dash}"/>'
            )
            parts.append(
                f'<text x="{entry_x + 36}" y="{entry_y}" class="axis legend-label">'
                f"{html.escape(label)}</text>"
            )
            parts.append("</g>")
        parts.append("</g>")
        legend_rows = (len(series) + legend_columns - 1) // legend_columns
        panel_height = 270 + max(0, legend_rows - 1) * legend_row_height
        return "\n".join(parts), panel_height

    create_panel_height = 80 + row_height * len(create_results)
    extract_panel_height = 80 + row_height * len(extract_results)
    resource_y = top + create_panel_height * 2 + extract_panel_height + 10
    size_panel = chart_panel("Archive size", "MiB", top, create_results, "size")
    creation_panel = chart_panel(
        "Creation time", "s", top + create_panel_height, create_results, "time"
    )
    extraction_panel = chart_panel(
        "Extraction time",
        "s",
        top + create_panel_height * 2,
        extract_results,
        "time",
    )
    creation_ram_panel, creation_ram_height = memory_panel(
        "RAM during creation", resource_y, create_results, "creation"
    )
    extraction_ram_panel, extraction_ram_height = memory_panel(
        "RAM during extraction",
        resource_y + creation_ram_height,
        extract_results,
        "extraction",
    )
    height = resource_y + creation_ram_height + extraction_ram_height + 40
    operating_system = platform.platform()
    cpu_summary = (
        f"CPU: {platform.processor() or platform.machine()} "
        f"({os.cpu_count() or 'unknown'} logical cores)"
    )
    metadata = [
        '<text x="24" y="24" class="heading">Benchmark system</text>',
        (
            f'<text x="24" y="46" class="metadata">Operating system: '
            f"{html.escape(operating_system)}</text>"
        ),
        f'<text x="24" y="64" class="metadata">{html.escape(cpu_summary)}</text>',
        (
            f'<text x="24" y="82" class="metadata">Source size: '
            f"{source_bytes / MIB:.1f} MiB</text>"
        ),
    ]
    interactive_script = """<script><![CDATA[
(() => {
  const rows = Array.from(document.querySelectorAll('.bar-row, .resource-line, .ram-legend-entry'));
  const interactives = Array.from(document.querySelectorAll('.bar-row, .ram-line, .ram-legend-entry'));
  const clear = () => rows.forEach(row => row.classList.remove('highlighted', 'dimmed'));
  const highlight = (tool, series) => rows.forEach(row => {
    const match = series === null
      ? row.getAttribute('data-tool') === tool
      : row.getAttribute('data-series') === series;
    row.classList.toggle('highlighted', match);
    row.classList.toggle('dimmed', !match);
  });
  interactives.forEach(row => {
    const tool = row.getAttribute('data-tool');
    const series = row.getAttribute('data-series');
    const activate = () => highlight(tool, series);
    row.addEventListener('mouseenter', activate);
    row.addEventListener('mouseleave', clear);
    row.addEventListener('focus', activate);
    row.addEventListener('blur', clear);
  });
})();
]]></script>
"""
    return (
        f'<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" '
        f'viewBox="0 0 {width} {height}" role="img" aria-labelledby="title description">\n'
        '<title id="title">Archive creation and extraction benchmark charts</title>\n'
        '<desc id="description">Archive size, creation and extraction times, and RAM over time '
        f"for native tools and zarc. Source size: {source_bytes / MIB:.1f} MiB. "
        f"Operating system: {html.escape(operating_system)}. "
        f"{html.escape(cpu_summary)}</desc>\n"
        """<style>
  text { font-family: system-ui, sans-serif; fill: #172033; }
  .heading { font-size: 19px; font-weight: 700; }
  .label { font-size: 13px; }
  .metadata { font-size: 12px; fill: #475569; }
  .axis { font-size: 11px; fill: #64748b; }
  .value { font-size: 12px; font-weight: 600; }
  .grid { stroke: #dbe3ee; stroke-width: 1; }
  .bar-row, .resource-line, .ram-legend-entry { transition: opacity 120ms ease; }
  .bar-row.dimmed, .resource-line.dimmed, .ram-legend-entry.dimmed { opacity: 0.18; }
  .bar-row.highlighted .bar, .bar-row:focus .bar { stroke: #172033; stroke-width: 2; }
  .bar-row.highlighted .value { font-weight: 700; }
  .bar-row:focus, .ram-line:focus, .ram-legend-entry:focus { outline: none; }
  .resource-line.highlighted, .ram-line:focus { stroke-width: 3; opacity: 1; }
  .ram-legend-entry.highlighted .legend-label, .ram-legend-entry:focus .legend-label { font-weight: 700; fill: #172033; }
  .ram-legend-entry.highlighted .legend-hit-area, .ram-legend-entry:focus .legend-hit-area { stroke: #172033; stroke-width: 1.5; }
</style>
<rect width="100%" height="100%" fill="#ffffff"/>
"""
        + "\n".join(metadata)
        + "\n"
        + size_panel
        + "\n"
        + creation_panel
        + "\n"
        + extraction_panel
        + "\n"
        + creation_ram_panel
        + "\n"
        + extraction_ram_panel
        + "\n"
        + interactive_script
        + "</svg>\n"
    )


def _winner_highlights(
    results: list[Result],
    selectors: dict[str, Callable[[Result], float | int | None]],
) -> list[set[str]]:
    highlights = [set() for _ in results]
    groups: dict[tuple[str, str], list[tuple[int, Result]]] = {}
    for index, result in enumerate(results):
        key = (result.operation, result.archive_format)
        groups.setdefault(key, []).append((index, result))
    for kind, selector in selectors.items():
        for group in groups.values():
            values: list[tuple[int, float | int]] = []
            for index, result in group:
                if result.status != "ok":
                    continue
                value = selector(result)
                if value is not None:
                    values.append((index, value))
            if not values:
                continue
            best = min(value for _, value in values)
            for index, value in values:
                if value == best:
                    highlights[index].add(kind)
    return highlights


def _format_rss(peak_rss_bytes: int | None) -> str:
    if peak_rss_bytes is None:
        return "—"
    if peak_rss_bytes < 1024:
        return f"{peak_rss_bytes} B"
    if peak_rss_bytes < MIB:
        return f"{peak_rss_bytes / 1024:.1f} KiB"
    if peak_rss_bytes < 1024 * MIB:
        return f"{peak_rss_bytes / MIB:.2f} MiB"
    return f"{peak_rss_bytes / (1024 * MIB):.2f} GiB"


def markdown_report(
    archive: Path,
    source: Path,
    source_manifest: dict[str, int],
    create_results: list[Result],
    extract_results: list[Result],
    tools: dict[str, str],
    repetitions: int,
    chart_path: Path | None = None,
) -> str:
    total_bytes = sum(source_manifest.values())
    lines = [
        "# Archive creation and extraction benchmark",
        "",
        f"Run date: {dt.datetime.now().astimezone().isoformat(timespec='seconds')}",
        f"- Host: {platform.platform()}",
        f"- CPU: {platform.processor() or platform.machine()} ({os.cpu_count() or 'unknown'} logical CPUs)",
        f"- Source archive: `{archive}` ({archive.stat().st_size / MIB:.1f} MiB)",
        f"- Extracted tree: `{source}` ({len(source_manifest):,} regular files, {total_bytes / MIB:.1f} MiB)",
        f"- Repetitions per case: {repetitions}",
        "- Validation: every timed extraction is checked after timing against regular-file paths and sizes.",
        "- Timing: wall-clock process time; cache is not dropped, and source trees are reused between runs.",
        "- Symlinks and special files are excluded from verification; extraction of archive bytes is timed, verification is not.",
    ]
    if chart_path is not None:
        lines.extend(
            [
                "",
                f'<object data="./{chart_path.name}" type="image/svg+xml" aria-label="Interactive archive benchmark charts">',
                f"![Archive size, creation time, extraction time, and RAM charts](./{chart_path.name})",
                "</object>",
                "",
                f"[Open the interactive chart directly](./{chart_path.name}). Hover over or focus a bar to highlight other results for the same tool.",
            ]
        )
    lines.extend(["", "## Tool versions", ""])
    version_specs = {
        "zarc": ["--version"],
        "zip": ["-v"],
        "unzip": ["-v"],
        "7z": [],
        "tar": ["--version"],
        "rar": [],
        "unrar": [],
    }
    for name in version_specs:
        if name in tools:
            lines.append(
                f"- `{name}`: {tool_version(tools[name], version_specs[name])}"
            )
    create_highlights = _winner_highlights(
        create_results,
        {
            "size": lambda result: result.archive_bytes,
            "memory": lambda result: result.peak_rss_bytes,
            "min": lambda result: min(result.seconds) if result.seconds else None,
            "median": lambda result: result.median,
            "max": lambda result: max(result.seconds) if result.seconds else None,
        },
    )
    extract_highlights = _winner_highlights(
        extract_results,
        {
            "memory": lambda result: result.peak_rss_bytes,
            "min": lambda result: min(result.seconds) if result.seconds else None,
            "median": lambda result: result.median,
            "max": lambda result: max(result.seconds) if result.seconds else None,
        },
    )
    lines.extend(
        [
            "",
            "- **Bold** values mark the native/`zarc` winner within each archive format (and each input producer for extraction): smallest archive, lowest value in each timing column, and lowest maximum RSS. Ties are all highlighted; failed/skipped rows and missing measurements are excluded.",
            "",
            "## Creation",
            "",
            "| Format | Tool | Archive size | Max RSS | Min | Median | Max | Status |",
            "|---|---|---:|---:|---:|---:|---:|---|",
        ]
    )
    lines.extend(
        _result_row(result, create_highlights[index])
        for index, result in enumerate(create_results)
    )
    lines.extend(
        [
            "",
            "## Extraction",
            "",
            "| Input format | Tool | Max RSS | Min | Median | Max | Verified | Status |",
            "|---|---|---:|---:|---:|---:|---|---|",
        ]
    )
    lines.extend(
        _result_row(result, extract_highlights[index])
        for index, result in enumerate(extract_results)
    )
    lines.extend(
        [
            "",
            "## Notes",
            "",
            "- RAR creation is timed with native `rar` and `zarc export`; an additional untimed RAR fixture supports extractor comparison.",
            "- Every selected foreign output format is also exported from the source ZAR with `zarc export --existing overwrite`; Windows adds `--collision rename`. Those rows measure zarc's native ZIP, 7z, RAR, TAR, TAR.GZ, and TAR.XZ writers. TGZ and TXZ aliases are not benchmarked separately.",
            "- Compression levels match native benchmark settings where comparable: ZIP 6, 7z 5, RAR -m3 (zarc level 6), and TAR.GZ/TAR.XZ 6. TAR is uncompressed; ZAR uses ZAR defaults.",
            "- Extraction rows compare each selected format's native extractor and `zarc`'s importer. RAR uses unrar when present; otherwise rar's own `x` command.",
            "- Input format names identify the archive producer: plain names are native-tool outputs, `(zarc)` marks `zarc export` output, and `(rar)` marks the additional native RAR fixture. The Tool column identifies the extractor.",
            "- Max RSS is the maximum sampled resident set size of each archiver process tree, and the maximum across repetitions. RAM charts average samples into 100 ms buckets across repetitions. Short operations may have no samples and show —.",
            "- A failed creation prevents extraction tests for that format; error details are included in the status cell.",
            "",
        ]
    )
    return "\n".join(lines)


def _result_row(result: Result, highlights: set[str] | None = None) -> str:
    highlights = highlights or set()

    def marked(kind: str, value: str) -> str:
        return f"**{value}**" if kind in highlights else value

    detail = result.detail.replace("|", "\\|").replace("\n", " ")
    if result.status == "ok" and result.seconds:
        low = marked("min", f"{min(result.seconds):.3f} s")
        median = marked("median", f"{statistics.median(result.seconds):.3f} s")
        high = marked("max", f"{max(result.seconds):.3f} s")
    else:
        low = median = high = "—"
    size = marked(
        "size",
        (
            f"{result.archive_bytes / MIB:.1f} MiB"
            if result.archive_bytes is not None
            else "—"
        ),
    )
    memory = marked("memory", _format_rss(result.peak_rss_bytes))
    if result.operation == "create":
        return f"| {result.archive_format} | {result.tool} | {size} | {memory} | {low} | {median} | {high} | {result.status}{(': ' + detail) if detail else ''} |"
    verified = "yes" if result.status == "ok" else "—"
    return f"| {result.archive_format} | {result.tool} | {memory} | {low} | {median} | {high} | {verified} | {result.status}{(': ' + detail) if detail else ''} |"


def benchmark_temporary_directory(
    extract_base: Path | None = None,
) -> tempfile.TemporaryDirectory[str]:
    """Create a benchmark-specific directory below the selected extract base."""
    root = extract_base if extract_base is not None else Path.cwd() / "tmp"
    root.mkdir(parents=True, exist_ok=True)
    return tempfile.TemporaryDirectory(prefix="zar-archive-benchmark-", dir=root)


def benchmark(
    archive: Path,
    zarc: str | None,
    report: Path,
    repetitions: int,
    *,
    timeout: float = DEFAULT_TIMEOUT_SECONDS,
    formats: Collection[str] | None = None,
    keep_cache: bool = False,
    cache_base: Path | None = None,
    extract_base: Path | None = None,
    export_base: Path | None = None,
) -> int:
    if timeout <= 0:
        raise ValueError("timeout must be greater than zero")
    selected_formats = normalize_formats(formats)
    tools = locate_tools(zarc)
    absent = missing_tools(tools, selected_formats)
    if absent:
        formatted = "\n".join(f"  - {name}" for name in absent)
        message = (
            "Missing required benchmark tools (no benchmarks were started):\n"
            f"{formatted}\n"
            "Install the missing tools and rerun."
        )
        if "rar" in selected_formats:
            message += (
                " rar can also extract RAR archives; "
                "unrar is an optional preferred extractor."
            )
        raise RuntimeError(message)
    if not archive.is_file():
        raise FileNotFoundError(f"source ZAR does not exist: {archive}")

    cache = ResultCache.create(
        archive,
        repetitions,
        timeout,
        tools,
        formats=selected_formats,
        cache_base=cache_base,
        export_base=export_base,
    )

    def record(results: list[Result], result: Result) -> None:
        cache.store(result)
        results.append(result)

    def load_cached(result: Result) -> Result | None:
        cached = cache.load(result)
        if cached is not None:
            print(
                f"  cache hit: {cache.identity(result)} ({cached.status}); skipping test",
                file=sys.stderr,
                flush=True,
            )
        return cached

    create_results: list[Result] = []
    extract_results: list[Result] = []
    with benchmark_temporary_directory(extract_base) as temporary:
        work = Path(temporary)
        source_extract = work / "source"
        source_extract.mkdir()
        report_progress("setup", 1, 3, f"extract source ZAR: {archive.name}")
        command, cwd = extraction_command("zar", archive, source_extract, tools)
        run(
            command,
            cwd=cwd,
            timeout=timeout,
            task=f"extracting source archive {archive.name}",
        )
        source = source_root(source_extract)
        report_progress(
            "setup", 2, 3, "scan source tree and build verification manifest"
        )
        expected = manifest(source, progress_task="building source manifest")
        expected_link_warnings = count_symlinks(source)
        if not expected:
            raise RuntimeError("source ZAR extracted no regular files")
        print(
            f"  source ready: {len(expected):,} regular files, "
            f"{sum(expected.values()) / MIB:.1f} MiB, {expected_link_warnings:,} symlinks",
            file=sys.stderr,
            flush=True,
        )

        rar_path = cache.archive("source.rar")
        rar_ready = False
        if "rar" in selected_formats and "rar" in tools:
            report_progress("setup", 3, 3, "prepare untimed RAR fixture")
            try:
                create_rar_fixture(source, rar_path, tools, timeout=timeout)
                rar_ready = True
                print(
                    f"  RAR fixture ready: {rar_path.stat().st_size / MIB:.1f} MiB",
                    file=sys.stderr,
                    flush=True,
                )
            except (RuntimeError, subprocess.TimeoutExpired) as error:
                result = Result(
                    "extract",
                    "rar",
                    "rar/unrar + zarc",
                    status="failed",
                    detail=f"RAR fixture: {error}",
                )
                record(extract_results, result)
                print(
                    f"  result: RAR fixture FAILED: {error}",
                    file=sys.stderr,
                    flush=True,
                )
        elif "rar" in selected_formats:
            report_progress("setup", 3, 3, "skip RAR fixture (rar utility unavailable)")
        else:
            report_progress("setup", 3, 3, "skip RAR fixture (format filtered out)")

        created_archives: dict[str, Path] = {}
        create_specs = creation_specs(selected_formats)
        for create_index, (fmt, tool_name, command_format, required) in enumerate(
            create_specs, start=1
        ):
            result = Result("create", fmt, tool_name)
            missing = [name for name in required if name not in tools]
            if missing:
                result.status = "skipped"
                result.detail = "missing: " + ", ".join(missing)
                record(create_results, result)
                report_progress(
                    "create",
                    create_index,
                    len(create_specs),
                    f"{fmt}/{tool_name}: SKIPPED ({result.detail})",
                )
                continue
            creator_filename = "native" if tool_name.startswith("native:") else "zarc"
            output = cache.archive(f"source-{creator_filename}.{fmt}")
            zarc_export = tool_name == "zarc" and fmt != "zar"
            cached = load_cached(result)
            if cached is not None:
                archive_valid = False
                if cached.status == "ok" and cached.archive_bytes is not None:
                    try:
                        archive_valid = (
                            output.is_file()
                            and output.stat().st_size == cached.archive_bytes
                        )
                    except OSError:
                        pass
                if cached.status != "ok" or archive_valid:
                    if archive_valid:
                        created_archives[f"{fmt}/{tool_name}"] = output
                    create_results.append(cached)
                    report_progress(
                        "create",
                        create_index,
                        len(create_specs),
                        f"{fmt}/{tool_name}: CACHED ({cached.status})",
                    )
                    continue
                print(
                    f"  cached archive for {fmt}/{tool_name} is missing or has the wrong size; rerunning",
                    file=sys.stderr,
                    flush=True,
                )
            report_progress(
                "create",
                create_index,
                len(create_specs),
                f"{fmt} with {tool_name} ({repetitions} iteration{'s' if repetitions != 1 else ''})",
            )
            try:
                for iteration in range(repetitions):
                    report_progress(
                        "create",
                        create_index,
                        len(create_specs),
                        f"{fmt}/{tool_name} iteration {iteration + 1}/{repetitions}: running",
                    )
                    # Exercise export's overwrite policy on repeated runs. Native
                    # tools and ZAR creation still require a clean output path.
                    if not zarc_export:
                        output.unlink(missing_ok=True)
                    command, cwd = create_command(
                        command_format,
                        output,
                        source,
                        tools,
                        creator="zarc" if zarc_export else "native",
                        source_archive=archive,
                    )
                    print("Run command:", " ".join(command), flush=True)
                    start = time.perf_counter()
                    iteration_memory: list[tuple[float, int]] = []
                    peak_rss_bytes = run(
                        command,
                        cwd=cwd,
                        timeout=timeout,
                        task=f"creating {fmt} with {tool_name} ({iteration + 1}/{repetitions})",
                        memory_samples=iteration_memory,
                    )
                    elapsed = time.perf_counter() - start
                    result.seconds.append(elapsed)
                    _record_memory(result, iteration, peak_rss_bytes, iteration_memory)
                    report_progress(
                        "create",
                        create_index,
                        len(create_specs),
                        f"{fmt}/{tool_name} iteration {iteration + 1}: {elapsed:.3f} s",
                    )
                result.status = "ok"
                result.archive_bytes = output.stat().st_size
                created_archives[f"{fmt}/{tool_name}"] = output
            except (OSError, RuntimeError, subprocess.TimeoutExpired) as error:
                output.unlink(missing_ok=True)
                result.status = "failed"
                result.detail = str(error)
            record(create_results, result)
            summary = f"{result.status.upper()}"
            if result.median is not None:
                summary += f", median {result.median:.3f} s, archive {result.archive_bytes / MIB:.1f} MiB"
            if result.detail:
                summary += f": {result.detail.splitlines()[0]}"
            report_progress(
                "create",
                create_index,
                len(create_specs),
                f"{fmt}/{tool_name} result: {summary}",
            )

        extraction_inputs: list[tuple[str, str, Path, list[tuple[str, str]]]] = []
        for archive_key, output in created_archives.items():
            fmt, creator = archive_key.split("/", 1)
            extraction_inputs.append(
                (fmt, creator, output, extraction_tools(fmt, tools))
            )
        if rar_ready:
            extraction_inputs.append(
                ("rar", "rar", rar_path, extraction_tools("rar", tools))
            )

        total_extractors = sum(
            len(extractors) for _, _, _, extractors in extraction_inputs
        )
        extraction_index = 0
        for fmt, creator, input_archive, extractors in extraction_inputs:
            result_format = (
                fmt
                if creator.startswith("native:") or fmt == "zar"
                else f"{fmt} ({creator})"
            )
            for executable, label in extractors:
                extraction_index += 1
                result = Result(
                    "extract",
                    result_format,
                    label,
                    archive_bytes=input_archive.stat().st_size,
                )
                cached = load_cached(result)
                if cached is not None:
                    extract_results.append(cached)
                    report_progress(
                        "extract",
                        extraction_index,
                        total_extractors,
                        f"{fmt}/{label}: CACHED ({cached.status})",
                    )
                    continue
                report_progress(
                    "extract",
                    extraction_index,
                    total_extractors,
                    f"{fmt} with {label} ({repetitions} iteration{'s' if repetitions != 1 else ''})",
                )
                destination: Path | None = None
                try:
                    for iteration in range(repetitions):
                        report_progress(
                            "extract",
                            extraction_index,
                            total_extractors,
                            f"{fmt}/{label} iteration {iteration + 1}/{repetitions}: extracting",
                        )
                        destination = (
                            work
                            / "extract"
                            / (
                                f"{safe_path_component(fmt)}-{safe_path_component(creator)}-"
                                f"{safe_path_component(label)}-{iteration}"
                            )
                        )
                        shutil.rmtree(destination, ignore_errors=True)
                        destination.mkdir(parents=True)
                        require_disk_space(
                            destination,
                            sum(expected.values()) + DISK_SPACE_MARGIN_BYTES,
                            f"{fmt}/{label} extraction",
                        )
                        actual_fmt = "rar" if fmt == "rar" else fmt
                        if label == "unzip (zip fallback)":
                            command = [
                                executable,
                                "-q",
                                "-o",
                                str(input_archive),
                                "-d",
                                str(destination),
                            ]
                            cwd = None
                        else:
                            command, cwd = extraction_command(
                                actual_fmt, input_archive, destination, tools
                            )
                            if fmt == "rar" and label != "zarc":
                                command = rar_extraction_command(
                                    executable, input_archive, destination
                                )
                        print("Run command:", " ".join(command), flush=True)
                        start = time.perf_counter()
                        task = f"extracting {fmt} with {label} ({iteration + 1}/{repetitions})"
                        iteration_memory: list[tuple[float, int]] = []
                        if fmt == "7z" and label == "7z":
                            peak_rss_bytes = run_7z_extract(
                                command,
                                expected_link_warnings=expected_link_warnings,
                                task=task,
                                timeout=timeout,
                                memory_samples=iteration_memory,
                            )
                        else:
                            peak_rss_bytes = run(
                                command,
                                cwd=cwd,
                                timeout=timeout,
                                task=task,
                                memory_samples=iteration_memory,
                            )
                        elapsed = time.perf_counter() - start
                        result.seconds.append(elapsed)
                        _record_memory(result, iteration, peak_rss_bytes, iteration_memory)
                        report_progress(
                            "extract",
                            extraction_index,
                            total_extractors,
                            f"{fmt}/{label} iteration {iteration + 1}: {elapsed:.3f} s; verifying files",
                        )
                        verify_tree(
                            source_root(destination),
                            expected,
                            progress_task=f"verifying {fmt}/{label}",
                        )
                        print(
                            f"  verified {len(expected):,} files ({sum(expected.values()) / MIB:.1f} MiB)",
                            file=sys.stderr,
                            flush=True,
                        )
                        shutil.rmtree(destination)
                    result.status = "ok"
                except (
                    OSError,
                    RuntimeError,
                    subprocess.TimeoutExpired,
                    ValueError,
                ) as error:
                    if destination is not None:
                        shutil.rmtree(destination, ignore_errors=True)
                    result.status = "failed"
                    result.detail = str(error)
                record(extract_results, result)
                summary = f"{result.status.upper()}"
                if result.median is not None:
                    summary += f", median {result.median:.3f} s"
                if result.detail:
                    summary += f": {result.detail.splitlines()[0]}"
                report_progress(
                    "extract",
                    extraction_index,
                    total_extractors,
                    f"{fmt}/{label} result: {summary}",
                )
        if (
            "rar" in selected_formats
            and not rar_ready
            and not any(item.archive_format == "rar" for item in extract_results)
        ):
            record(
                extract_results,
                Result(
                    "extract",
                    "rar",
                    "rar/unrar + zarc",
                    status="skipped",
                    detail="RAR utility unavailable",
                ),
            )
            report_progress(
                "extract",
                total_extractors,
                total_extractors,
                "rar: SKIPPED (RAR utility unavailable)",
            )

        chart_path = report.with_suffix(".svg")
        report_progress("report", 1, 1, f"write results and chart to {report}")
        report.parent.mkdir(parents=True, exist_ok=True)
        chart_path.write_text(
            svg_chart(create_results, extract_results, sum(expected.values())),
            encoding="utf-8",
        )
        report.write_text(
            markdown_report(
                archive,
                source,
                expected,
                create_results,
                extract_results,
                tools,
                repetitions,
                chart_path=chart_path,
            ),
            encoding="utf-8",
        )
        finish_result_cache(cache, keep=keep_cache)
        print(f"Chart written to {chart_path}", flush=True)
    failures = sum(
        result.status == "failed" for result in create_results + extract_results
    )
    successes = sum(
        result.status == "ok" for result in create_results + extract_results
    )
    skipped = sum(
        result.status == "skipped" for result in create_results + extract_results
    )
    print(
        f"Benchmark complete: {successes} passed, {failures} failed, {skipped} skipped. "
        f"Report: {report}",
        flush=True,
    )
    return int(failures > 0)


def main(argv: Sequence[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--archive",
        type=Path,
        default=DEFAULT_ARCHIVE,
        help="source ZAR archive (default: %(default)s)",
    )
    parser.add_argument(
        "--zarc",
        help="zarc executable (default: repository target/release, target/debug, then PATH)",
    )
    parser.add_argument(
        "--report", type=Path, default=DEFAULT_REPORT, help="Markdown report path"
    )
    parser.add_argument(
        "--iterations",
        type=int,
        default=1,
        help="timed repetitions per case (default: %(default)s)",
    )
    parser.add_argument(
        "--timeout",
        type=float,
        default=DEFAULT_TIMEOUT_SECONDS,
        metavar="SECONDS",
        help="maximum runtime per archiver command (default: %(default)s)",
    )
    parser.add_argument(
        "--format",
        "--formats",
        dest="formats",
        action="append",
        metavar="FORMAT",
        help=(
            "benchmark only FORMAT; repeat the option or use comma-separated values "
            f"({', '.join(BENCHMARK_FORMATS)}; default: all)"
        ),
    )
    parser.add_argument(
        "--cache-base",
        "--cache-dir",
        dest="cache_base",
        type=Path,
        metavar="PATH",
        help=(
            "base directory for .benchmark_extract_create "
            "(default: current working directory)"
        ),
    )
    parser.add_argument(
        "--extract-base",
        "--extract-dir",
        dest="extract_base",
        type=Path,
        metavar="PATH",
        help=(
            "parent directory for temporary source and extraction directories "
            "(default: <current working directory>/tmp)"
        ),
    )
    parser.add_argument(
        "--export-base",
        "--export-dir",
        dest="export_base",
        type=Path,
        metavar="PATH",
        help=(
            "parent directory for generated native and zarc export archives "
            "(default: the result cache's archives directory)"
        ),
    )
    parser.add_argument(
        "--keep-cache",
        action="store_true",
        help=(
            "keep result JSON and generated archives after a successful report "
            "(default: remove them; interrupted runs always keep them)"
        ),
    )
    parser.add_argument(
        "--check-tools",
        action="store_true",
        help="only check required utilities, print any missing tools, and stop",
    )
    args = parser.parse_args(argv)
    if args.iterations < 1:
        parser.error("--iterations must be at least 1")
    if args.timeout <= 0:
        parser.error("--timeout must be greater than zero")
    try:
        selected_formats = normalize_formats(args.formats)
    except ValueError as error:
        parser.error(str(error))
    tools = locate_tools(args.zarc)
    absent = missing_tools(tools, selected_formats)
    print("Benchmark tool preflight:", flush=True)
    required = required_tools(selected_formats)
    for name in ("zarc", "zip", "unzip", "7z", "tar", "rar", "unrar"):
        if name == "unrar":
            if "rar" not in selected_formats:
                continue
        elif name not in required:
            continue
        if name in tools:
            print(f"  available {name}: {tools[name]}", flush=True)
        elif name == "unrar" and "rar" in tools:
            print(
                f"  optional {name}: missing; using rar x for RAR extraction",
                flush=True,
            )
        else:
            print(f"  MISSING {name}", flush=True)
    if absent:
        print(
            "Missing required benchmark tools; install them and rerun. "
            "No benchmark work was started.",
            file=sys.stderr,
            flush=True,
        )
        return 1
    if args.check_tools:
        print(
            "All required benchmark tools are available. No benchmark was started.",
            flush=True,
        )
        return 0
    try:
        return benchmark(
            args.archive.resolve(),
            args.zarc,
            args.report.resolve(),
            args.iterations,
            timeout=args.timeout,
            formats=selected_formats,
            keep_cache=args.keep_cache,
            cache_base=(
                args.cache_base.resolve() if args.cache_base is not None else None
            ),
            extract_base=(
                args.extract_base.resolve() if args.extract_base is not None else None
            ),
            export_base=(
                args.export_base.resolve() if args.export_base is not None else None
            ),
        )
    except (OSError, RuntimeError, ValueError, subprocess.TimeoutExpired) as error:
        print(f"benchmark failed: {error}", file=sys.stderr, flush=True)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
