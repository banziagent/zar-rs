#!/usr/bin/env python3
"""Benchmark native archive creation and extraction tools against ZAR datasets.

The script extracts each source ZAR, creates a ZAR, then benchmarks each foreign
format in a self-contained lifecycle: native creation, direct `zarc create`,
native and `zarc` extraction of the native archive, and cleanup after every
step. Only after all source trees are removed does it export each foreign format
from the source ZAR with `zarc export` and delete that output. Plain and
encrypted cases are benchmarked separately. ZIP uses ZipCrypto, 7z and RAR
encrypt data and headers, ZAR uses AES-256-GCM, and TAR variants use a timed
OpenSSL CMS AES-256-GCM wrapper around creation and decryption before extraction.
Encrypted RAR imports through `zarc` need a POSIX terminal and are skipped elsewhere.
Temporary random passwords are redacted from logs and reports. TGZ and TXZ aliases
are not benchmarked separately. Extraction is checked against
the source tree's regular-file paths and sizes after each timed run. Timings are
wall-clock measurements; cache state is not forcibly changed. Process-tree RSS
and CPU time are sampled where supported. The script writes a mergeable
interactive HTML report with machine, testdata and archive filters, system/tool
details, and resource timelines. Use `--archives` with one or more source ZARs,
`--format` or `--formats` with repeated or comma-separated names to benchmark only
selected archive formats. `--zarc-only` further limits export/create and
import/extraction to zarc and removes native tool requirements. After all selected
runs, their staged result JSON is packed into `doc/benchmarks/<machine>.zar`, where
`<machine>` is a descriptive label derived from the CPU, operating system, and
filesystem types.
"""

from __future__ import annotations

import argparse
import base64
import contextlib
import datetime as dt
import gzip
import hashlib
import html
import json
import os
import platform
import re
import secrets as random_secrets
import shlex
import shutil
import statistics
import subprocess
import sys
import tempfile
import threading
import time
from collections.abc import Callable, Collection, Iterator, Sequence
from dataclasses import dataclass, field
from pathlib import Path

import psutil

if os.name == "posix":
    import fcntl
    import pty
    import select
    import termios

ROOT = Path(__file__).resolve().parents[1]
DEFAULT_ARCHIVE_NAMES = (
    "small_archive",
    "duplicates",
    "icons",
    "linux-4.0.1",
    "linux-6.18.67-built",
)
DEFAULT_ARCHIVES = tuple(
    ROOT / "testdata" / f"{name}.zar" for name in DEFAULT_ARCHIVE_NAMES
)
DEFAULT_ZARC = ROOT / "target" / "release" / ("zarc.exe" if os.name == "nt" else "zarc")
if not DEFAULT_ZARC.is_file():
    DEFAULT_ZARC = (
        ROOT / "target" / "debug" / ("zarc.exe" if os.name == "nt" else "zarc")
    )
MIB = 1024 * 1024
SUPPORTED_FORMATS = ("zip", "7z", "tar", "tar.gz", "tar.xz", "rar")
TAR_FORMATS = ("tar", "tar.gz", "tar.xz")
BENCHMARK_FORMATS = (*SUPPORTED_FORMATS, "zar")
ZARC_EXPORT_FORMATS = SUPPORTED_FORMATS
FORMAT_COLORS = {
    "zar": "#2563eb",
    "zip": "#16a34a",
    "7z": "#9333ea",
    "tar": "#0891b2",
    "tar.gz": "#ea580c",
    "tar.xz": "#4f46e5",
    "rar": "#0f766e",
}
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
RESULT_CACHE_SCHEMA = 3
RESULT_CACHE_DIRECTORY = ".benchmark_archivers2"
WEB_REPORT_SCHEMA = 2
WEB_DATA_ENCODING = "gzip+base64"
BENCHMARKS_DIR = ROOT / "doc" / "benchmarks"
WEB_REPORT_PATH = BENCHMARKS_DIR / "benchmarks.html"
MD_REPORT_PATH = BENCHMARKS_DIR / "benchmarks-archivers2.md"
DEFAULT_REPORT = ROOT / "docs" / "benchmarks.html"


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


@dataclass(frozen=True)
class CommandInvocation:
    """One external command, including optional standard input."""

    command: list[str]
    cwd: Path | None = None
    input_data: bytes | None = None
    interactive: bool = False


@dataclass(frozen=True)
class MonitorSample:
    """One process-tree RSS and CPU sample."""

    elapsed: float
    rss_bytes: int
    cpu_percent: float | None = None


@dataclass
class MemorySample:
    run: int
    elapsed: float
    rss_bytes: int
    cpu_percent: float | None = None


@dataclass
class ProcessTotals:
    """Resource totals for one executed command."""

    total_cpu_seconds: float | None = None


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
    total_cpu_seconds: float | None = None
    commandline: str = ""
    cwd: str | None = None

    @property
    def failure_reason(self) -> str:
        """Return the recorded error only for failed cases."""
        return self.detail if self.status == "failed" else ""

    @property
    def median(self) -> float | None:
        return statistics.median(self.seconds) if self.seconds else None

    @property
    def average_cpu_percent(self) -> float | None:
        """Return CPU seconds per wall-clock second, multiplied by 100."""
        wall_seconds = sum(self.seconds)
        if self.total_cpu_seconds is None or wall_seconds <= 0:
            return None
        return self.total_cpu_seconds / wall_seconds * 100.0

    @property
    def format_id(self) -> str:
        """Return the base archive type without its producer annotation."""
        return self.archive_format.split(" ", 1)[0]

    @property
    def tool_id(self) -> str:
        """Return the executable identity used to distinguish timeline styles."""
        if self.tool.startswith("native: "):
            return self.tool.removeprefix("native: ")
        if self.tool == "rar (extract fallback)":
            return "rar"
        return self.tool

    @property
    def action_id(self) -> str:
        """Group different archivers performing the same operation on a format."""
        return f"{self.operation}:{self.format_id}"


def should_skip_cached_result(cached: Result | None) -> bool:
    """Return whether a cached benchmark result is reusable without rerunning."""
    return cached is not None and cached.status != "failed"


def redact_text(value: str, redactions: Sequence[str] = ()) -> str:
    """Remove temporary passwords from logs, errors, and cached commands."""
    for secret in redactions:
        if secret:
            value = value.replace(secret, "[redacted]")
    return value


def format_command(command: Sequence[str], redactions: Sequence[str] = ()) -> str:
    """Render a shell command without exposing temporary credentials."""
    rendered = shlex.join([str(part) for part in command])
    return redact_text(rendered, redactions)


def _set_command(
    result: Result,
    command: Sequence[str],
    cwd: Path | None,
    redactions: Sequence[str] = (),
) -> None:
    """Record the command line for the current or failed iteration."""
    result.commandline = format_command(command, redactions)
    result.cwd = str(cwd) if cwd is not None else None


def _set_command_sequence(
    result: Result,
    invocations: Sequence[CommandInvocation],
    redactions: Sequence[str] = (),
) -> None:
    """Record every step of a multi-command creation or extraction case."""
    result.commandline = " && ".join(
        format_command(invocation.command, redactions) for invocation in invocations
    )
    cwd = next(
        (invocation.cwd for invocation in invocations if invocation.cwd is not None),
        None,
    )
    result.cwd = str(cwd) if cwd is not None else None


def print_invocations(
    invocations: Sequence[CommandInvocation], redactions: Sequence[str] = ()
) -> None:
    """Print each external command with temporary credentials redacted."""
    for invocation in invocations:
        if invocation.cwd is not None:
            print("Working directory:", invocation.cwd, flush=True)
        print(
            "Run command:", format_command(invocation.command, redactions), flush=True
        )


def _record_peak(result: Result, peak_rss_bytes: int | None) -> None:
    if peak_rss_bytes is not None:
        result.peak_rss_bytes = max(result.peak_rss_bytes or 0, peak_rss_bytes)


def _record_memory(
    result: Result,
    run_index: int,
    peak_rss_bytes: int | None,
    samples: Sequence[MonitorSample | tuple[float, int]],
    totals: ProcessTotals | None = None,
) -> None:
    _record_peak(result, peak_rss_bytes)
    for sample in samples:
        if isinstance(sample, MonitorSample):
            result.memory_samples.append(
                MemorySample(
                    run_index,
                    sample.elapsed,
                    sample.rss_bytes,
                    sample.cpu_percent,
                )
            )
        else:
            elapsed, rss_bytes = sample
            result.memory_samples.append(MemorySample(run_index, elapsed, rss_bytes))
    if totals is not None:
        if totals.total_cpu_seconds is not None:
            result.total_cpu_seconds = (
                result.total_cpu_seconds or 0.0
            ) + totals.total_cpu_seconds


def report_progress(phase: str, current: int, total: int, message: str) -> None:
    """Print a flushed progress update that remains visible during captured commands."""
    print(f"[{phase} {current}/{total}] {message}", file=sys.stderr, flush=True)


def _start_heartbeat(
    task: str | None,
    monitor: PeakRSSMonitor,
) -> tuple[threading.Event, threading.Thread | None]:
    stop = threading.Event()
    if task is None:
        return stop, None

    started = time.monotonic()

    def heartbeat() -> None:
        while not stop.wait(HEARTBEAT_INTERVAL_SECONDS):
            elapsed = time.monotonic() - started
            sample = monitor.latest_sample
            resources = ""
            if sample is not None:
                resources = f", RSS {sample.rss_bytes / MIB:.1f} MiB"
                cpu_seconds = monitor.total_cpu_seconds
                if cpu_seconds is not None:
                    resources += f", CPU time {cpu_seconds:.1f} s"
            print(
                f"  still running: {task} ({elapsed:.0f} s elapsed{resources})",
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
    """Sample RSS and CPU time for new child process trees."""

    def __init__(self) -> None:
        self._parent = psutil.Process()
        self._existing_children: set[psutil.Process] = set()
        self._stop_event = threading.Event()
        self._thread: threading.Thread | None = None
        self._peak_rss_bytes = 0
        self._samples: list[MonitorSample] = []
        self._start_time = 0.0
        self._last_sample_time = 0.0
        self._error: Exception | None = None
        self._cpu_times: dict[psutil.Process, float] = {}
        self._total_cpu_seconds = 0.0
        self._cpu_sampled = False

    def start(self) -> None:
        self._existing_children = set(self._parent.children())
        self._stop_event.clear()
        self._error = None
        self._peak_rss_bytes = 0
        self._samples.clear()
        self._cpu_times.clear()
        self._total_cpu_seconds = 0.0
        self._cpu_sampled = False
        self._start_time = time.monotonic()
        self._last_sample_time = self._start_time
        self._thread = threading.Thread(target=self._run, daemon=True)
        self._thread.start()

    def stop(self) -> int | None:
        if self._thread is not None:
            self._stop_event.set()
            self._thread.join()
            self._thread = None
        self._sample()
        if self._error is not None:
            raise RuntimeError(
                f"Memory monitoring failed: {self._error}"
            ) from self._error
        return self._peak_rss_bytes or None

    @property
    def samples(self) -> list[MonitorSample]:
        return list(self._samples)

    @property
    def latest_sample(self) -> MonitorSample | None:
        return self._samples[-1] if self._samples else None

    @property
    def total_cpu_seconds(self) -> float | None:
        return self._total_cpu_seconds if self._cpu_sampled else None

    def _run(self) -> None:
        try:
            while not self._stop_event.wait(MEMORY_SAMPLE_INTERVAL_SECONDS):
                self._sample()
        except Exception as error:
            self._error = error

    def _sample(self) -> None:
        try:
            now = time.monotonic()
            elapsed = now - self._start_time
            interval = now - self._last_sample_time
            rss = 0
            sampled = False
            cpu_sampled = False
            interval_cpu_seconds = 0.0
            try:
                roots = self._parent.children()
            except psutil.Error:
                roots = []
            pending = [
                process for process in roots if process not in self._existing_children
            ]
            processes = []
            seen_pids: set[int] = set()
            while pending:
                process = pending.pop()
                pid = getattr(process, "pid", id(process))
                if pid in seen_pids:
                    continue
                seen_pids.add(pid)
                processes.append(process)
                try:
                    pending.extend(process.children())
                except psutil.Error:
                    # A process can disappear or deny child enumeration while
                    # still being readable itself. Keep its own RSS/CPU sample.
                    pass
            for process in processes:
                try:
                    rss += process.memory_info().rss
                    sampled = True
                except (psutil.Error, AttributeError, NotImplementedError):
                    pass
                try:
                    times = process.cpu_times()
                    current = times.user + times.system
                    previous = self._cpu_times.get(process)
                    delta = (
                        current if previous is None else max(0.0, current - previous)
                    )
                    self._cpu_times[process] = current
                    self._total_cpu_seconds += delta
                    interval_cpu_seconds += delta
                    self._cpu_sampled = True
                    cpu_sampled = True
                    sampled = True
                except (psutil.Error, AttributeError, NotImplementedError):
                    pass
            if sampled:
                cpu_percent = (
                    interval_cpu_seconds / interval * 100.0
                    if cpu_sampled and interval > 0
                    else None
                )
                self._samples.append(MonitorSample(elapsed, rss, cpu_percent))
                self._peak_rss_bytes = max(self._peak_rss_bytes, rss)
                self._last_sample_time = now
        except Exception as error:
            self._error = error


def _execute_interactive(
    command: Sequence[str],
    *,
    cwd: Path | None,
    timeout: float,
    input_data: bytes | None,
) -> subprocess.CompletedProcess[str]:
    """Answer one hidden password prompt through a POSIX pseudo-terminal."""
    if os.name != "posix":
        raise RuntimeError("interactive password entry is only supported on POSIX")
    if input_data is None:
        raise ValueError("interactive password input is required")
    master_fd, slave_fd = pty.openpty()
    attributes = termios.tcgetattr(slave_fd)
    attributes[3] &= ~termios.ECHO
    termios.tcsetattr(slave_fd, termios.TCSANOW, attributes)

    def attach_controlling_terminal() -> None:
        fcntl.ioctl(slave_fd, termios.TIOCSCTTY, 0)

    try:
        process = subprocess.Popen(
            list(map(str, command)),
            cwd=cwd,
            stdin=slave_fd,
            stdout=slave_fd,
            stderr=slave_fd,
            start_new_session=True,
            preexec_fn=attach_controlling_terminal,
            close_fds=True,
        )
    except OSError:
        os.close(master_fd)
        os.close(slave_fd)
        raise
    os.close(slave_fd)
    output = bytearray()
    deadline = time.monotonic() + timeout
    password_sent = False
    try:
        while True:
            if time.monotonic() > deadline:
                process.kill()
                process.wait()
                raise subprocess.TimeoutExpired(command, timeout, bytes(output))
            ready, _, _ = select.select([master_fd], [], [], 0.1)
            if ready:
                try:
                    chunk = os.read(master_fd, 65536)
                except OSError:
                    chunk = b""
                if chunk:
                    output.extend(chunk)
                    if not password_sent and b"password" in output.lower():
                        os.write(master_fd, input_data)
                        password_sent = True
            if process.poll() is not None:
                while True:
                    ready, _, _ = select.select([master_fd], [], [], 0)
                    if not ready:
                        break
                    try:
                        chunk = os.read(master_fd, 65536)
                    except OSError:
                        break
                    if not chunk:
                        break
                    output.extend(chunk)
                break
        if not password_sent:
            raise RuntimeError("command did not request its encryption password")
        return subprocess.CompletedProcess(
            list(map(str, command)),
            process.wait(),
            output.decode("utf-8", errors="replace"),
        )
    finally:
        if process.poll() is None:
            process.kill()
            process.wait()
        os.close(master_fd)


def _execute(
    command: Sequence[str],
    *,
    cwd: Path | None = None,
    timeout: float = DEFAULT_TIMEOUT_SECONDS,
    task: str | None = None,
    input_data: bytes | None = None,
    interactive: bool = False,
) -> tuple[
    subprocess.CompletedProcess[str],
    int | None,
    list[MonitorSample],
    ProcessTotals,
]:
    monitor = PeakRSSMonitor()
    monitor.start()
    heartbeat = _start_heartbeat(task, monitor)
    try:
        if interactive:
            completed = _execute_interactive(
                command, cwd=cwd, timeout=timeout, input_data=input_data
            )
        else:
            options: dict[str, object] = {
                "cwd": cwd,
                "stdout": subprocess.PIPE,
                "stderr": subprocess.STDOUT,
                "text": True,
                "errors": "replace",
                "check": False,
                "timeout": timeout,
            }
            if input_data is None:
                options["stdin"] = subprocess.DEVNULL
            else:
                options["input"] = input_data.decode("utf-8")
            completed = subprocess.run(list(map(str, command)), **options)
    finally:
        _stop_heartbeat(heartbeat)
        peak_rss_bytes = monitor.stop()
    totals = ProcessTotals(
        total_cpu_seconds=getattr(monitor, "total_cpu_seconds", None),
    )
    return completed, peak_rss_bytes, monitor.samples, totals


def _offset_samples(
    samples: Sequence[MonitorSample | tuple[float, int]], offset: float
) -> list[MonitorSample | tuple[float, int]]:
    """Place samples from a later command on the combined case timeline."""
    adjusted: list[MonitorSample | tuple[float, int]] = []
    for sample in samples:
        if isinstance(sample, MonitorSample):
            adjusted.append(
                MonitorSample(
                    sample.elapsed + offset, sample.rss_bytes, sample.cpu_percent
                )
            )
        else:
            elapsed, rss_bytes = sample
            adjusted.append((elapsed + offset, rss_bytes))
    return adjusted


def _accumulate_totals(target: ProcessTotals | None, totals: ProcessTotals) -> None:
    """Accumulate CPU time when one case contains multiple commands."""
    if target is not None and totals.total_cpu_seconds is not None:
        target.total_cpu_seconds = (
            target.total_cpu_seconds or 0.0
        ) + totals.total_cpu_seconds


def run(
    command: Sequence[str],
    *,
    cwd: Path | None = None,
    timeout: float = DEFAULT_TIMEOUT_SECONDS,
    task: str | None = None,
    memory_samples: list[MonitorSample | tuple[float, int]] | None = None,
    resource_totals: ProcessTotals | None = None,
    input_data: bytes | None = None,
    sample_offset: float = 0.0,
    redactions: Sequence[str] = (),
    interactive: bool = False,
) -> int | None:
    completed, peak_rss_bytes, samples, totals = _execute(
        command,
        cwd=cwd,
        timeout=timeout,
        task=task,
        input_data=input_data,
        interactive=interactive,
    )
    if memory_samples is not None:
        memory_samples.extend(_offset_samples(samples, sample_offset))
    _accumulate_totals(resource_totals, totals)
    if completed.returncode:
        output = completed.stdout[-4000:]
        message = (
            f"exit {completed.returncode}: {' '.join(map(str, command))}\n{output}"
        )
        raise RuntimeError(redact_text(message, redactions))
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
        "7z": [],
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
        self.run_path = root / "run.json"
        self.archives = export_base if export_base is not None else root / "archives"
        self._generated_archives: set[Path] = set()
        self.archive_sha256: str | None = None
        self.commandline = ""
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
        zarc_only: bool = False,
        encrypted: bool = False,
        case_sensitive: bool = True,
        commandline: str = "",
    ) -> ResultCache:
        archive = archive.resolve()
        archive_sha256 = file_sha256(archive)
        selected_formats = normalize_formats(formats)
        cache_tools = {
            name: executable
            for name, executable in tools.items()
            if not zarc_only
            or name == "zarc"
            or (
                encrypted
                and name == "openssl"
                and any(fmt in selected_formats for fmt in TAR_FORMATS)
            )
        }
        metadata = {
            "schema": RESULT_CACHE_SCHEMA,
            "script_sha256": file_sha256(Path(__file__).resolve()),
            "archive_sha256": archive_sha256,
            "archive_size": archive.stat().st_size,
            "encrypted": encrypted,
            "case_sensitive": case_sensitive,
            "compression_levels": ZARC_COMPRESSION_LEVELS,
            "platform": platform.platform(),
            "cpu": platform.processor() or platform.machine(),
            "cpu_count": os.cpu_count(),
            "tools": tool_cache_metadata(cache_tools),
        }
        encoded = json.dumps(metadata, sort_keys=True, separators=(",", ":")).encode()
        fingerprint = hashlib.sha256(encoded).hexdigest()[:16]
        mode = "encrypted" if encrypted else "plain"
        name = f"{mode}-{safe_path_component(archive.stem)}-{fingerprint}"
        base = cache_base if cache_base is not None else Path.cwd()
        root = base / RESULT_CACHE_DIRECTORY / name
        cache = cls(root, export_base=export_base)
        cache.archive_sha256 = archive_sha256
        cache.start_run(commandline)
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

    def start_run(self, commandline: str) -> None:
        """Record the full benchmark invocation before starting any work."""
        self.commandline = commandline
        self.store_run("running")

    def store_run(self, status: str, failure_reason: str = "") -> None:
        """Atomically store run-level status, invocation, and failure details."""
        self._write_json(
            self.run_path,
            {
                "schema": RESULT_CACHE_SCHEMA,
                "status": status,
                "commandline": self.commandline,
                "cwd": str(Path.cwd()),
                "failure_reason": failure_reason,
                "updated_at": dt.datetime.now()
                .astimezone()
                .isoformat(timespec="seconds"),
            },
        )

    def remove_archive(self, path: Path) -> None:
        """Remove one generated archive as soon as its last consumer finishes."""
        if path not in self._generated_archives:
            return
        path.unlink(missing_ok=True)
        self._generated_archives.discard(path)

    def remove_archives(self) -> None:
        """Best-effort removal of all generated archives, preserving unrelated files."""
        for path in sorted(self._generated_archives, key=str):
            try:
                self.remove_archive(path)
            except OSError as error:
                print(
                    f"Warning: could not remove generated archive {path}: {error}",
                    file=sys.stderr,
                    flush=True,
                )

    @staticmethod
    def _write_json(path: Path, payload: dict[str, object]) -> None:
        temporary = path.with_name(f".{path.name}.{os.getpid()}.tmp")
        temporary.write_text(
            json.dumps(payload, indent=2, sort_keys=True) + "\n",
            encoding="utf-8",
        )
        temporary.replace(path)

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
                detail=str(data.get("detail") or data.get("failure_reason") or ""),
                peak_rss_bytes=(
                    int(peak_rss_bytes) if peak_rss_bytes is not None else None
                ),
                memory_samples=[
                    MemorySample(
                        int(run),
                        float(elapsed),
                        int(rss_bytes),
                        float(cpu_percent) if cpu_percent is not None else None,
                    )
                    for run, elapsed, rss_bytes, cpu_percent in data["memory_samples"]
                ],
                total_cpu_seconds=(
                    float(data["total_cpu_seconds"])
                    if data.get("total_cpu_seconds") is not None
                    else None
                ),
                commandline=str(data.get("commandline") or ""),
                cwd=str(data["cwd"]) if data.get("cwd") is not None else None,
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
                "failure_reason": result.failure_reason,
                "commandline": result.commandline,
                "cwd": result.cwd,
                "peak_rss_bytes": result.peak_rss_bytes,
                "total_cpu_seconds": result.total_cpu_seconds,
                "average_cpu_percent": result.average_cpu_percent,
                "memory_samples": [
                    [
                        sample.run,
                        sample.elapsed,
                        sample.rss_bytes,
                        sample.cpu_percent,
                    ]
                    for sample in result.memory_samples
                ],
            },
        }
        self._write_json(path, payload)

    def cleanup(self) -> None:
        self.remove_archives()
        shutil.rmtree(self.root)
        try:
            self.root.parent.rmdir()
        except OSError:
            # Other configurations may still have resumable state here.
            pass


def _discard_archive(cache: ResultCache, path: Path) -> None:
    """Remove a generated archive without hiding the benchmark's original result."""
    try:
        cache.remove_archive(path)
    except OSError as error:
        print(
            f"Warning: could not remove generated archive {path}: {error}",
            file=sys.stderr,
            flush=True,
        )


def finish_result_cache(
    cache: ResultCache, *, keep: bool, failed: bool = False
) -> None:
    """Remove generated archives and retain result JSON for failed runs."""
    cache.remove_archives()
    if keep:
        print(
            f"Result cache kept (JSON only; generated archives removed): {cache.root}",
            file=sys.stderr,
            flush=True,
        )
        return
    if failed:
        print(
            f"Result cache kept after failure: {cache.root}",
            file=sys.stderr,
            flush=True,
        )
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


def collect_benchmark_results(cache: ResultCache, destination: Path) -> list[Path]:
    """Stage run and case JSON before the source cache is cleaned up."""
    sources = [cache.run_path, *sorted(cache.results.rglob("*.json"))]
    collected: list[Path] = []
    for source in sources:
        if not source.is_file():
            continue
        target = destination / cache.root.name / source.relative_to(cache.root)
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(source, target)
        collected.append(target)
    return collected


def pack_benchmark_results(
    collection: Path,
    zarc: str,
    *,
    destination_dir: Path = BENCHMARKS_DIR,
    timeout: float = DEFAULT_TIMEOUT_SECONDS,
) -> Path | None:
    """Pack all staged result JSON into one archive named for this machine."""
    json_files = sorted(path for path in collection.rglob("*.json") if path.is_file())
    if not json_files:
        print("No benchmark result JSON files; skipping result archive.", flush=True)
        return None
    destination_dir.mkdir(parents=True, exist_ok=True)
    info = machine_information((Path.cwd(),))
    filename = info["label"].replace(" · ", "_").replace(" ", "_")
    archive = destination_dir / f"{filename}.zar"
    command = [
        zarc,
        "create",
        "--no-config",
        "--no-progress",
        "--overwrite",
        str(archive),
        collection.name,
    ]
    print("Run command:", format_command(command), flush=True)
    run(
        command,
        cwd=collection.parent,
        timeout=timeout,
        task=f"packing {len(json_files)} benchmark result JSON files",
    )
    if not archive.is_file():
        raise RuntimeError(f"zarc did not create benchmark result archive: {archive}")
    print(
        f"Benchmark results archive written to {archive} "
        f"({len(json_files)} JSON files)",
        flush=True,
    )
    return archive


@contextlib.contextmanager
def _record_benchmark_failure(cache: ResultCache) -> Iterator[None]:
    """Serialize failures and interruption before temporary data is discarded."""

    def record_failure(reason: str) -> None:
        try:
            cache.store_run("failed", reason)
        except OSError as store_error:
            print(
                f"Warning: could not record benchmark failure: {store_error}",
                file=sys.stderr,
                flush=True,
            )
        cache.remove_archives()

    try:
        yield
    except KeyboardInterrupt:
        record_failure("interrupted by user")
        raise
    except (OSError, RuntimeError, ValueError, subprocess.TimeoutExpired) as error:
        record_failure(str(error))
        raise


def manifest_and_folders(
    root: Path, *, progress_task: str | None = None
) -> tuple[dict[str, int], int]:
    """Return regular files and folders, excluding macOS archive metadata."""
    if not root.is_dir():
        raise ValueError(f"source tree is not a directory: {root}")
    files: dict[str, int] = {}
    folders = 0
    started = time.monotonic()
    for directory, dirnames, filenames in os.walk(root, followlinks=False):
        current = Path(directory)
        dirnames[:] = sorted(
            name
            for name in dirnames
            if not (current / name).is_symlink() and not is_macos_metadata(name)
        )
        folders += len(dirnames)
        for name in filenames:
            if is_macos_metadata(name):
                continue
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
    return files, folders


def manifest(root: Path, *, progress_task: str | None = None) -> dict[str, int]:
    """Return regular-file paths and sizes without following directory symlinks."""
    return manifest_and_folders(root, progress_task=progress_task)[0]


def count_folders(root: Path) -> int:
    """Count real subfolders, excluding the root and directory symlinks."""
    return manifest_and_folders(root)[1]


def is_macos_metadata(name: str) -> bool:
    """Identify AppleDouble sidecars and Finder metadata in extracted trees."""
    return sys.platform == "darwin" and (
        name == ".DS_Store" or name.startswith("._") or name == "__MACOSX"
    )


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
    children = [
        path for path in extracted.iterdir() if not is_macos_metadata(path.name)
    ]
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
    encrypted: bool = False,
    password: str = "",
) -> tuple[list[str], Path | None]:
    parent = source.parent
    name = source.name
    if encrypted and fmt in TAR_FORMATS:
        raise RuntimeError("encrypted TAR cases require creation_commands")
    if encrypted and not password:
        raise ValueError("an encryption password is required")
    if creator == "zarc":
        creator = "zarc export" if fmt in ZARC_EXPORT_FORMATS else "zarc create"
    if creator == "zarc export":
        if fmt not in ZARC_EXPORT_FORMATS:
            raise ValueError("zarc export requires a foreign output format")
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
        if encrypted:
            command.append("--output-password-stdin")
        level = zarc_compression_level(fmt)
        if level is not None:
            command.extend(["--compression-level", str(level)])
        command.extend([str(source_archive), str(archive)])
        return command, None
    if creator == "zarc create":
        if fmt not in BENCHMARK_FORMATS:
            raise ValueError(f"unsupported creation format: {fmt}")
        command = [tools["zarc"], "create", "--no-config", "--no-progress"]
        if encrypted:
            command.append("--password-stdin")
            if fmt == "zar":
                command.extend(["--aead", "aes-256-gcm"])
        level = zarc_compression_level(fmt)
        if level is not None:
            command.extend(["--compression-level", str(level)])
        command.extend([str(archive), name])
        return command, parent
    if fmt == "zip":
        command = [tools["zip"], "-q", "-r", "-6"]
        if os.name != "nt":
            command.append("-y")
        if encrypted:
            command.append(f"-P{password}")
        return [*command, str(archive), name], parent
    if fmt == "7z":
        command = [tools["7z"], "a", "-t7z", "-mx=5", "-bd", "-snl"]
        if encrypted:
            command.extend(["-mhe=on", f"-p{password}"])
        return [*command, str(archive), name], parent
    if fmt == "rar":
        command = [tools["rar"], "a", "-r", "-idq", "-m3", "-ol"]
        if encrypted:
            command.append(f"-hp{password}")
        return [*command, str(archive), name], parent
    if fmt == "tar":
        return [tools["tar"], "-cf", str(archive), "-C", str(parent), name], None
    if fmt == "tar.gz":
        return [tools["tar"], "-czf", str(archive), "-C", str(parent), name], None
    if fmt == "tar.xz":
        return [tools["tar"], "-cJf", str(archive), "-C", str(parent), name], None
    if fmt == "zar":
        command = [tools["zarc"], "create", "--no-config", "--no-progress"]
        if encrypted:
            command.extend(["--password-stdin", "--aead", "aes-256-gcm"])
        return [*command, str(archive), name], parent
    raise ValueError(f"unsupported creation format: {fmt}")


def ensure_certificate(
    tools: dict[str, str],
    certificate: Path,
    private_key: Path,
    *,
    timeout: float,
) -> None:
    """Create the temporary CMS recipient once per encrypted benchmark run."""
    if certificate.is_file() and private_key.is_file():
        return
    run(
        [
            tools["openssl"],
            "req",
            "-x509",
            "-newkey",
            "rsa:2048",
            "-keyout",
            str(private_key),
            "-out",
            str(certificate),
            "-days",
            "1",
            "-nodes",
            "-subj",
            "/CN=zar-benchmark-temporary",
        ],
        timeout=timeout,
        task="creating temporary OpenSSL certificate",
    )


def cms_encryption_command(
    tools: dict[str, str], plain: Path, output: Path, certificate: Path
) -> list[str]:
    """Wrap a plain TAR variant in an OpenSSL CMS AES-256-GCM envelope."""
    return [
        tools["openssl"],
        "cms",
        "-encrypt",
        "-binary",
        "-stream",
        "-aes-256-gcm",
        "-in",
        str(plain),
        "-out",
        str(output),
        "-outform",
        "DER",
        str(certificate),
    ]


def cms_decryption_command(
    tools: dict[str, str],
    encrypted: Path,
    plain: Path,
    certificate: Path,
    private_key: Path,
) -> list[str]:
    """Decrypt a CMS envelope before handing the plain TAR to an extractor."""
    return [
        tools["openssl"],
        "cms",
        "-decrypt",
        "-binary",
        "-in",
        str(encrypted),
        "-inform",
        "DER",
        "-recip",
        str(certificate),
        "-inkey",
        str(private_key),
        "-out",
        str(plain),
    ]


def creation_commands(
    fmt: str,
    archive: Path,
    source: Path,
    tools: dict[str, str],
    *,
    creator: str = "native",
    source_archive: Path | None = None,
    encrypted: bool = False,
    password: str = "",
    certificate: Path | None = None,
    private_key: Path | None = None,
    temporary_directory: Path | None = None,
) -> list[CommandInvocation]:
    """Build one creation case, including the external TAR encryption step."""
    if not encrypted:
        command, cwd = create_command(
            fmt, archive, source, tools, creator=creator, source_archive=source_archive
        )
        return [CommandInvocation(command, cwd)]
    if fmt in TAR_FORMATS:
        if certificate is None or private_key is None or temporary_directory is None:
            raise RuntimeError(
                "encrypted TAR requires a certificate and work directory"
            )
        plain = temporary_directory / f"plain-{archive.name.removesuffix('.cms')}"
        command, cwd = create_command(
            fmt, plain, source, tools, creator=creator, source_archive=source_archive
        )
        return [
            CommandInvocation(command, cwd),
            CommandInvocation(
                cms_encryption_command(tools, plain, archive, certificate)
            ),
        ]

    command, cwd = create_command(
        fmt,
        archive,
        source,
        tools,
        creator=creator,
        source_archive=source_archive,
        encrypted=True,
        password=password,
    )
    input_data: bytes | None = None
    if creator.startswith("zarc") or fmt == "zar":
        input_data = f"{password}\n".encode()
    return [CommandInvocation(command, cwd, input_data)]


def creation_specs(
    formats: Collection[str] | None = None,
    *,
    zarc_only: bool = False,
) -> list[tuple[str, str, str, list[str]]]:
    """Return (format, creator label, command format, required tools) cases.

    Foreign formats include separate `zarc export` and direct `zarc create` cases.
    """
    native_specs = {
        "zip": ("zip", "native: zip", "zip", ["zip"]),
        "7z": ("7z", "native: 7z", "7z", ["7z"]),
        "rar": ("rar", "native: rar", "rar", ["rar"]),
        "tar": ("tar", "native: tar", "tar", ["tar"]),
        "tar.gz": ("tar.gz", "native: tar", "tar.gz", ["tar"]),
        "tar.xz": ("tar.xz", "native: tar", "tar.xz", ["tar"]),
    }
    specs = []
    for fmt in BENCHMARK_FORMATS:
        if fmt == "zar":
            specs.append(("zar", "zarc create", "zar", ["zarc"]))
            continue
        specs.extend(
            [
                native_specs[fmt],
                (fmt, "zarc export", fmt, ["zarc"]),
                (fmt, "zarc create", fmt, ["zarc"]),
            ]
        )
    selected = set(normalize_formats(formats))
    specs = [spec for spec in specs if spec[0] in selected]
    if zarc_only:
        return [spec for spec in specs if spec[1] in ("zarc export", "zarc create")]
    return specs


def rar_extraction_command(
    executable: str,
    archive: Path,
    destination: Path,
    *,
    password: str | None = None,
) -> list[str]:
    """Extract RAR without prompts, including on repeated benchmark runs."""
    command = [executable, "x", "-idq", "-y", "-o+"]
    if password is not None:
        command.append(f"-p{password}")
    return [*command, str(archive), f"{destination}{os.sep}"]


def extraction_command(
    fmt: str,
    archive: Path,
    destination: Path,
    tools: dict[str, str],
    *,
    encrypted: bool = False,
    password: str = "",
    force_overwrite: bool = False,
) -> tuple[list[str], Path | None]:
    if encrypted and fmt in TAR_FORMATS:
        raise RuntimeError("encrypted TAR cases require extraction_commands_for_tool")
    if encrypted and not password:
        raise ValueError("an encryption password is required")
    if fmt == "zip":
        # Unzip already overwrites without prompting.
        command = [tools["unzip"], "-q", "-o"]
        if encrypted:
            command.append(f"-P{password}")
        return [*command, str(archive), "-d", str(destination)], None
    if fmt == "7z":
        command = [tools["7z"], "x", "-bd", "-y"]
        if force_overwrite:
            command.append("-aoa")
        command.append(f"-o{destination}")
        if encrypted:
            command.append(f"-p{password}")
        return [*command, str(archive)], None
    if fmt in TAR_FORMATS:
        flag = "-xf" if fmt == "tar" else "-xzf" if fmt == "tar.gz" else "-xJf"
        # GNU tar accepts --overwrite, but BSD tar (the macOS system tar) can
        # parse it as an archive operand here. TAR overwrites existing files by
        # default, so omit the redundant non-portable option.
        return [tools["tar"], flag, str(archive), "-C", str(destination)], None
    if fmt == "rar":
        # RAR extraction already uses -o+ to overwrite without prompting.
        rar = tools.get("unrar") or tools["rar"]
        return (
            rar_extraction_command(
                rar, archive, destination, password=password if encrypted else None
            ),
            None,
        )
    if fmt == "zar":
        command = [tools["zarc"], "extract", "--no-config", "--no-progress"]
        if encrypted:
            command.append("--password-stdin")
        if force_overwrite:
            # Latest replaces case-only archive collisions; existing handles files
            # already present at the destination on case-insensitive filesystems.
            command.extend(["--collision", "latest", "--existing", "overwrite"])
        elif os.name == "nt":
            command.extend(["--collision", "rename"])
        command.extend(["--output", str(destination), str(archive)])
        return command, None
    raise ValueError(f"unsupported extraction format: {fmt}")


def extraction_command_for_tool(
    fmt: str,
    label: str,
    executable: str,
    archive: Path,
    destination: Path,
    tools: dict[str, str],
    *,
    encrypted: bool = False,
    password: str = "",
    force_overwrite: bool = False,
) -> tuple[list[str], Path | None]:
    """Build an extraction command that matches the displayed tool label."""
    if encrypted and fmt in TAR_FORMATS:
        raise RuntimeError("encrypted TAR cases require extraction_commands_for_tool")
    if encrypted and not password:
        raise ValueError("an encryption password is required")
    if label == "zarc":
        command, cwd = extraction_command(
            "zar",
            archive,
            destination,
            tools,
            force_overwrite=force_overwrite,
        )
        if encrypted:
            command.append("--rar-password" if fmt == "rar" else "--password-stdin")
        return command, cwd
    if label == "unzip (zip fallback)":
        command = [executable, "-q", "-o"]
        if encrypted:
            command.append(f"-P{password}")
        return [*command, str(archive), "-d", str(destination)], None
    command, cwd = extraction_command(
        fmt,
        archive,
        destination,
        tools,
        encrypted=encrypted,
        password=password,
        force_overwrite=force_overwrite,
    )
    if fmt == "rar":
        command = rar_extraction_command(
            executable, archive, destination, password=password if encrypted else None
        )
    return command, cwd


def extraction_commands_for_tool(
    fmt: str,
    label: str,
    executable: str,
    archive: Path,
    destination: Path,
    tools: dict[str, str],
    *,
    encrypted: bool = False,
    password: str = "",
    force_overwrite: bool = False,
    certificate: Path | None = None,
    private_key: Path | None = None,
    temporary_directory: Path | None = None,
) -> tuple[list[CommandInvocation], list[Path]]:
    """Build extraction steps and return temporary plain files to clean up."""
    if not encrypted:
        command, cwd = extraction_command_for_tool(
            fmt,
            label,
            executable,
            archive,
            destination,
            tools,
            force_overwrite=force_overwrite,
        )
        return [CommandInvocation(command, cwd)], []
    if fmt in TAR_FORMATS:
        if certificate is None or private_key is None or temporary_directory is None:
            raise RuntimeError(
                "encrypted TAR requires a certificate and work directory"
            )
        plain = temporary_directory / (
            f"decrypted-{destination.name}-{archive.name.removesuffix('.cms')}"
        )
        command, cwd = extraction_command_for_tool(
            fmt,
            label,
            executable,
            plain,
            destination,
            tools,
            force_overwrite=force_overwrite,
        )
        return [
            CommandInvocation(
                cms_decryption_command(tools, archive, plain, certificate, private_key)
            ),
            CommandInvocation(command, cwd),
        ], [plain]

    command, cwd = extraction_command_for_tool(
        fmt,
        label,
        executable,
        archive,
        destination,
        tools,
        encrypted=True,
        password=password,
        force_overwrite=force_overwrite,
    )
    input_data: bytes | None = None
    interactive = False
    if label == "zarc":
        input_data = f"{password}\n".encode()
        interactive = fmt == "rar"
    return [CommandInvocation(command, cwd, input_data, interactive)], []


def extraction_tools(
    fmt: str, tools: dict[str, str], *, zarc_only: bool = False
) -> list[tuple[str, str]]:
    """Select native extractor plus zarc's importer, without duplicate cases."""
    native = {
        "zip": ("unzip", "unzip"),
        "7z": ("7z", "7z"),
        "tar": ("tar", "tar"),
        "tar.gz": ("tar", "tar"),
        "tar.xz": ("tar", "tar"),
        "zar": ("zarc", "zarc"),
    }
    if fmt == "rar" and zarc_only:
        return [(tools["zarc"], "zarc")]
    if fmt == "rar":
        extractor = tools.get("unrar", tools["rar"])
        label = "unrar" if "unrar" in tools else "rar (extract fallback)"
        selected = [(extractor, label), (tools["zarc"], "zarc")]
    else:
        native_name, label = native[fmt]
        selected = [(tools[native_name], label)] if native_name in tools else []
        if fmt != "zar":
            selected.append((tools["zarc"], "zarc"))
    if zarc_only:
        return [case for case in selected if case[1] == "zarc"]
    return selected


def run_7z_extract(
    command: list[str],
    *,
    expected_link_warnings: int,
    cwd: Path | None = None,
    task: str | None = None,
    timeout: float = DEFAULT_TIMEOUT_SECONDS,
    memory_samples: list[MonitorSample | tuple[float, int]] | None = None,
    resource_totals: ProcessTotals | None = None,
    input_data: bytes | None = None,
    sample_offset: float = 0.0,
    redactions: Sequence[str] = (),
) -> int | None:
    completed, peak_rss_bytes, samples, totals = _execute(
        command, cwd=cwd, timeout=timeout, task=task, input_data=input_data
    )
    if memory_samples is not None:
        memory_samples.extend(_offset_samples(samples, sample_offset))
    _accumulate_totals(resource_totals, totals)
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
    message = (
        f"7z extraction exited {completed.returncode}: {' '.join(command)}\n"
        f"{completed.stdout[-4000:]}"
    )
    raise RuntimeError(redact_text(message, redactions))


def run_invocations(
    invocations: Sequence[CommandInvocation],
    *,
    timeout: float,
    task: str | None,
    memory_samples: list[MonitorSample | tuple[float, int]],
    resource_totals: ProcessTotals,
    redactions: Sequence[str] = (),
    runner: Callable[..., int | None] | None = None,
    expected_link_warnings: int | None = None,
) -> tuple[float, int | None]:
    """Run one case's commands and return combined wall time and peak RSS."""
    selected_runner = runner or run
    started = time.perf_counter()
    sample_offset = 0.0
    peak_rss_bytes: int | None = None
    for index, invocation in enumerate(invocations):
        command_started = time.perf_counter()
        step_task = (
            f"{task} (step {index + 1}/{len(invocations)})"
            if task is not None and len(invocations) > 1
            else task
        )
        kwargs: dict[str, object] = {
            "cwd": invocation.cwd,
            "timeout": timeout,
            "task": step_task,
            "memory_samples": memory_samples,
            "resource_totals": resource_totals,
            "input_data": invocation.input_data,
            "sample_offset": sample_offset,
            "redactions": redactions,
        }
        if expected_link_warnings is not None:
            kwargs["expected_link_warnings"] = expected_link_warnings
        if invocation.interactive:
            kwargs["interactive"] = True
        current_peak = selected_runner(invocation.command, **kwargs)
        if current_peak is not None:
            peak_rss_bytes = max(peak_rss_bytes or 0, current_peak)
        sample_offset += time.perf_counter() - command_started
    return time.perf_counter() - started, peak_rss_bytes


def locate_tools(zarc: str | None = None) -> dict[str, str]:
    tools: dict[str, str] = {}
    for name in ("zip", "unzip", "7z", "tar", "rar", "unrar", "openssl"):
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


def required_tools(
    formats: Collection[str] | None = None,
    *,
    zarc_only: bool = False,
    encrypted: bool = False,
) -> tuple[str, ...]:
    """Return utilities needed by the selected formats, in preflight order."""
    selected = normalize_formats(formats)
    required = ["zarc"]
    if zarc_only:
        if encrypted and any(fmt in selected for fmt in TAR_FORMATS):
            required.append("openssl")
        return tuple(required)
    if "zip" in selected:
        required.extend(("zip", "unzip"))
    if "7z" in selected:
        required.append("7z")
    if any(fmt in selected for fmt in TAR_FORMATS):
        required.append("tar")
        if encrypted:
            required.append("openssl")
    # RAR's `x` command also extracts, so a separate unrar executable is optional.
    if "rar" in selected:
        required.append("rar")
    return tuple(required)


def missing_tools(
    tools: dict[str, str],
    formats: Collection[str] | None = None,
    *,
    zarc_only: bool = False,
    encrypted: bool = False,
) -> list[str]:
    """Check all requested archiver utilities before touching the benchmark data."""
    return [
        name
        for name in required_tools(formats, zarc_only=zarc_only, encrypted=encrypted)
        if name not in tools
    ]


def require_benchmark_tools(
    tools: dict[str, str],
    formats: Collection[str],
    *,
    zarc_only: bool,
    encrypted: bool,
) -> None:
    """Fail before any benchmark work when required utilities are absent."""
    absent = missing_tools(tools, formats, zarc_only=zarc_only, encrypted=encrypted)
    if not absent:
        return
    formatted = "\n".join(f"  - {name}" for name in absent)
    message = (
        "Missing required benchmark tools (no benchmarks were started):\n"
        f"{formatted}\n"
        "Install the missing tools and rerun."
    )
    if "rar" in formats and not zarc_only:
        message += (
            " rar can also extract RAR archives; "
            "unrar is an optional preferred extractor."
        )
    raise RuntimeError(message)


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


def _read_key_value_file(path: Path) -> dict[str, str]:
    """Read colon- or equals-separated system information when available."""
    values: dict[str, str] = {}
    try:
        lines = path.read_text(encoding="utf-8", errors="replace").splitlines()
    except OSError:
        return values
    for line in lines:
        separator = "=" if "=" in line else ":" if ":" in line else None
        if separator is None:
            continue
        key, value = line.split(separator, 1)
        key = key.strip()
        if key and key not in values:
            values[key] = value.strip().strip("\"'")
    return values


def operating_system_information() -> dict[str, object]:
    """Return portable OS name, version, and detailed kernel information."""
    system = platform.system() or "Unknown"
    information: dict[str, object] = {
        "family": system,
        "name": system,
        "version": platform.release(),
        "pretty_name": platform.platform(),
        "kernel_name": system,
        "kernel": platform.release(),
        "kernel_version": platform.version(),
        "architecture": platform.machine(),
        "platform": platform.platform(),
    }
    if system == "Linux":
        release = _read_key_value_file(Path("/etc/os-release"))
        information.update(
            {
                "name": release.get("NAME", system),
                "version": release.get(
                    "VERSION_ID", release.get("VERSION", platform.release())
                ),
                "pretty_name": release.get("PRETTY_NAME", platform.platform()),
                "kernel_name": "Linux",
            }
        )
    elif system == "Windows":
        release, version, _service_pack, _edition = platform.win32_ver()
        information.update(
            {
                "name": "Windows",
                "version": version or release,
                "pretty_name": " ".join(
                    part for part in ("Windows", release, version) if part
                ),
                "kernel_name": "Windows NT",
                "edition": platform.win32_edition(),
            }
        )
    elif system == "Darwin":
        release, version_info, _machine = platform.mac_ver()
        version_details = " ".join(part for part in version_info if part)
        information.update(
            {
                "name": "macOS",
                "version": release,
                "pretty_name": " ".join(
                    part for part in ("macOS", release, version_details) if part
                ),
                "kernel_name": "Darwin",
            }
        )
    return information


def cpu_information() -> dict[str, object]:
    """Return CPU model, topology, frequency, and virtualization details."""
    proc = _read_key_value_file(Path("/proc/cpuinfo"))
    frequency: dict[str, float] | None = None
    try:
        current = psutil.cpu_freq()
        if current is not None:
            frequency = {
                "current_mhz": current.current,
                "min_mhz": current.min,
                "max_mhz": current.max,
            }
    except (OSError, AttributeError, NotImplementedError):
        pass
    flags = set(proc.get("flags", "").split())
    if "vmx" in flags:
        virtualization = "Intel VT-x"
    elif "svm" in flags:
        virtualization = "AMD-V"
    else:
        virtualization = "None detected" if flags else "Unknown"
    return {
        "model": proc.get("model name")
        or platform.processor()
        or platform.machine()
        or "Unknown CPU",
        "vendor": proc.get("vendor_id", "Unknown"),
        "architecture": platform.machine() or "Unknown",
        "logical_cpus": os.cpu_count(),
        "physical_cores": psutil.cpu_count(logical=False),
        "frequency": frequency,
        "cache": proc.get("cache size"),
        "family": proc.get("cpu family"),
        "model_id": proc.get("model"),
        "stepping": proc.get("stepping"),
        "microcode": proc.get("microcode"),
        "virtualization": virtualization,
    }


def filesystem_is_case_sensitive(directory: Path) -> bool:
    """Probe the filesystem containing directory using case-only distinct names."""
    with tempfile.TemporaryDirectory(
        prefix=".zar-case-check-", dir=directory
    ) as temporary:
        lower = Path(temporary) / "case-sensitivity"
        upper = Path(temporary) / "CASE-SENSITIVITY"
        lower.touch()
        return not upper.exists()


def _existing_path(path: Path) -> Path:
    resolved = path.expanduser().resolve()
    while not resolved.exists() and resolved.parent != resolved:
        resolved = resolved.parent
    return resolved


def filesystem_information(paths: Sequence[Path]) -> list[dict[str, object]]:
    """Describe the filesystems containing the supplied benchmark paths."""
    try:
        partitions = psutil.disk_partitions(all=False)
    except OSError:
        partitions = []
    grouped: dict[tuple[str, str, str], dict[str, object]] = {}
    for supplied in paths or (Path.cwd(),):
        path = _existing_path(supplied)
        match = None
        match_mountpoint = None
        for partition in partitions:
            mountpoint = Path(partition.mountpoint).resolve()
            try:
                path.relative_to(mountpoint)
            except ValueError:
                continue
            if match_mountpoint is None or len(str(mountpoint)) > len(
                str(match_mountpoint)
            ):
                match = partition
                match_mountpoint = mountpoint
        if match is not None:
            key = (match.mountpoint, match.fstype, match.device)
            mountpoint = match.mountpoint
            filesystem_type = match.fstype or "unknown"
            device = match.device
        else:
            mountpoint = str(path.anchor or path.parent)
            filesystem_type = "unknown"
            device = ""
            key = (mountpoint, filesystem_type, device)
        entry = grouped.setdefault(
            key,
            {
                "mountpoint": mountpoint,
                "type": filesystem_type,
                "device": device,
                "paths": [],
            },
        )
        paths_value = entry["paths"]
        assert isinstance(paths_value, list)
        paths_value.append(str(path))
    filesystems = sorted(grouped.values(), key=lambda entry: str(entry["mountpoint"]))
    for entry in filesystems:
        paths_value = entry["paths"]
        assert isinstance(paths_value, list)
        entry["paths"] = sorted(set(paths_value))
        try:
            usage = shutil.disk_usage(paths_value[0])
            entry["total_bytes"] = usage.total
            entry["free_bytes"] = usage.free
        except OSError:
            entry["total_bytes"] = None
            entry["free_bytes"] = None
    return filesystems


def machine_information(paths: Sequence[Path]) -> dict[str, object]:
    """Return a stable machine type defined by CPU, OS, and filesystem type."""
    cpu = cpu_information()
    os_info = operating_system_information()
    filesystems = filesystem_information(paths)
    identity = {
        "cpu": {
            key: cpu.get(key)
            for key in (
                "model",
                "vendor",
                "architecture",
                "logical_cpus",
                "physical_cores",
            )
        },
        "os": {
            key: os_info.get(key)
            for key in (
                "family",
                "name",
                "version",
                "kernel_name",
                "kernel",
                "kernel_version",
                "architecture",
            )
        },
        "filesystems": sorted({str(entry["type"]) for entry in filesystems}),
    }
    encoded = json.dumps(identity, sort_keys=True, default=str).encode()
    machine_id = hashlib.sha256(encoded).hexdigest()[:16]
    filesystem_types = ", ".join(identity["filesystems"]) or "unknown"
    label = f"{cpu['model']} · {os_info['pretty_name']} · {filesystem_types}"
    return {
        "id": machine_id,
        "label": label,
        "cpu": cpu,
        "os": os_info,
        "filesystems": filesystems,
    }


def testdata_information(
    archive: Path,
    source_manifest: dict[str, int],
    archive_sha256: str | None = None,
    *,
    source_folders: int | None = None,
    encrypted: bool = False,
) -> dict[str, object]:
    """Return a content-addressed identity and details for the used testdata."""
    archive = archive.resolve()
    digest = archive_sha256 or file_sha256(archive)
    testdata_id = digest[:16]
    name = archive.name
    if encrypted:
        testdata_id = hashlib.sha256(f"{digest}:encrypted".encode()).hexdigest()[:16]
        name = f"{name} (encrypted)"
    return {
        "id": testdata_id,
        "name": name,
        "archive": str(archive),
        "archiveBytes": archive.stat().st_size,
        "sha256": digest,
        "sourceFiles": len(source_manifest),
        "sourceFolders": source_folders,
        "encrypted": encrypted,
    }


def used_tool_information(
    tools: dict[str, str],
    formats: Collection[str] | None,
    *,
    zarc_only: bool = False,
    encrypted: bool = False,
) -> dict[str, object]:
    """Return paths and versions for tools used by the selected formats."""
    selected = normalize_formats(formats)
    names = set(required_tools(selected, zarc_only=zarc_only, encrypted=encrypted))
    if not zarc_only and "rar" in selected and "unrar" in tools:
        names.add("unrar")
    return tool_cache_metadata(
        {name: executable for name, executable in tools.items() if name in names}
    )


def _average_series(
    samples: Sequence[tuple[float, float]],
) -> list[tuple[float, float]]:
    """Average elapsed/value pairs into 100 ms buckets across repetitions."""
    buckets: dict[int, list[float]] = {}
    for elapsed, value in samples:
        bucket = round(elapsed / MEMORY_SAMPLE_INTERVAL_SECONDS)
        buckets.setdefault(bucket, []).append(value)
    return [
        (bucket * MEMORY_SAMPLE_INTERVAL_SECONDS, sum(values) / len(values))
        for bucket, values in sorted(buckets.items())
    ]


def _memory_series(result: Result) -> list[tuple[float, float]]:
    """Average RSS samples into 100 ms buckets and return GiB values."""
    return _average_series(
        [
            (sample.elapsed, sample.rss_bytes / (1024**3))
            for sample in result.memory_samples
        ]
    )


def _cpu_series(result: Result) -> list[tuple[float, float]]:
    """Return interval process-tree CPU percentages in 100 ms buckets."""
    return _average_series(
        [
            (sample.elapsed, sample.cpu_percent)
            for sample in result.memory_samples
            if sample.cpu_percent is not None
        ]
    )


def _resource_series(result: Result, metric: str) -> list[tuple[float, float]]:
    if metric == "ram":
        return _memory_series(result)
    if metric == "cpu":
        return _cpu_series(result)
    raise ValueError(f"unsupported resource metric: {metric}")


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
    colors = FORMAT_COLORS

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
            title_lines = [label]
            if item.status == "failed":
                title_lines.append(
                    f"Failure reason: {item.failure_reason or 'No failure reason recorded.'}"
                )
                if item.commandline:
                    title_lines.append(f"Command: {item.commandline}")
                if item.cwd:
                    title_lines.append(f"Working directory: {item.cwd}")
            parts.append(
                f'<g class="bar-row" data-action="{html.escape(item.action_id)}" '
                f'data-tool="{html.escape(item.tool_id)}" tabindex="0">'
            )
            parts.append(f"<title>{html.escape(chr(10).join(title_lines))}</title>")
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
        all_values = [value for _, samples in series for _, value in samples]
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

        max_time = max(elapsed for _, samples in series for elapsed, _ in samples)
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
        parts.append(
            f'<g class="ram-legend" role="group" aria-label="{html.escape(title)} legend">'
        )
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
  const highlight = (action, series) => rows.forEach(row => {
    const match = series !== null
      ? row.getAttribute('data-series') === series
      : action !== null && row.getAttribute('data-action') === action;
    row.classList.toggle('highlighted', match);
    row.classList.toggle('dimmed', !match);
  });
  interactives.forEach(row => {
    const action = row.getAttribute('data-action');
    const series = row.getAttribute('data-series');
    const activate = () => highlight(action, series);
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
        '<title id="title">Archivers benchmark charts</title>\n'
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


def _web_result_data(result: Result) -> dict[str, object]:
    """Convert one result to the standalone web report's JSON representation."""
    return {
        "operation": result.operation,
        "format": result.format_id,
        "label": result.archive_format,
        "tool": result.tool,
        "toolId": result.tool_id,
        "actionId": result.action_id,
        "status": result.status,
        "detail": result.detail,
        "failureReason": result.failure_reason,
        "commandline": result.commandline,
        "cwd": result.cwd,
        "seconds": result.seconds,
        "minimum": min(result.seconds) if result.seconds else None,
        "median": result.median,
        "maximum": max(result.seconds) if result.seconds else None,
        "archiveBytes": result.archive_bytes,
        "peakRssBytes": result.peak_rss_bytes,
        "totalCpuSeconds": result.total_cpu_seconds,
        "averageCpuPercent": result.average_cpu_percent,
        "series": {
            metric: _resource_series(result, metric) for metric in ("cpu", "ram")
        },
    }


def _add_native_comparison_factors(results: list[dict[str, object]]) -> None:
    """Add ZAR-to-native time and peak-RSS ratios to matching result rows."""
    groups: dict[tuple[object, object], list[dict[str, object]]] = {}
    for result in results:
        result["timeFactor"] = None
        result["ramFactor"] = None
        groups.setdefault((result.get("operation"), result.get("format")), []).append(
            result
        )

    for group in groups.values():
        native = next(
            (
                result
                for result in group
                if result.get("status") == "ok"
                and (
                    str(result.get("tool", "")).startswith("native:")
                    or (
                        result.get("operation") == "extract"
                        and result.get("tool") != "zarc"
                    )
                )
            ),
            None,
        )
        for result in group:
            if (
                str(result.get("tool", "")).startswith("zarc")
                or result.get("tool") == "zarc"
            ) and result.get("status") == "ok":
                native_seconds = native.get("seconds") if native is not None else None
                zar_seconds = result.get("seconds")
                native_total = (
                    sum(native_seconds) if isinstance(native_seconds, list) else 0
                )
                zar_total = sum(zar_seconds) if isinstance(zar_seconds, list) else 0
                native_rss = native.get("peakRssBytes") if native is not None else None
                zar_rss = result.get("peakRssBytes")
                result["timeFactor"] = (
                    zar_total / native_total
                    if native_total > 0 and zar_total >= 0
                    else None
                )
                result["ramFactor"] = (
                    zar_rss / native_rss
                    if isinstance(native_rss, (int, float))
                    and native_rss > 0
                    and isinstance(zar_rss, (int, float))
                    and zar_rss >= 0
                    else None
                )


def _encode_web_payload(payload: dict[str, object]) -> tuple[str, str]:
    """Return compact gzip/Base64 payload and its declared encoding."""
    raw = json.dumps(payload, separators=(",", ":"), ensure_ascii=False).encode("utf-8")
    return (
        base64.b64encode(gzip.compress(raw, compresslevel=9, mtime=0)).decode("ascii"),
        WEB_DATA_ENCODING,
    )


def _decode_web_payload(encoded: str, encoding: str | None = None) -> dict[str, object]:
    """Decode compressed benchmark JSON or legacy inline JSON."""
    if encoding is None or encoding == "json":
        payload = json.loads(encoded)
    elif encoding == WEB_DATA_ENCODING:
        payload = json.loads(gzip.decompress(base64.b64decode(encoded)).decode("utf-8"))
    else:
        raise ValueError(f"unsupported benchmark data encoding: {encoding}")
    if not isinstance(payload, dict):
        raise ValueError("benchmark data must be a JSON object")
    return payload


def _upgrade_web_report_loader(text: str) -> str:
    """Teach a legacy report's inline script to load the compressed data block."""
    legacy = re.compile(
        r"(<script>\s*)\(\(\) => \{\s*'use strict';\s*"
        r"const data = JSON\.parse\(document\.getElementById\('benchmark-data'\)\.textContent\);"
    )
    replacement = (
        "(async () => {\n  'use strict';\n"
        "  const encodedData = document.getElementById('benchmark-data').textContent.trim();\n"
        "  const dataEncoding = document.querySelector('meta[name=\"benchmark-data-encoding\"]')?.content;\n"
        "  const binary = Uint8Array.from(atob(encodedData), character => character.charCodeAt(0));\n"
        "  const stream = new Blob([binary]).stream().pipeThrough(new DecompressionStream('gzip'));\n"
        "  const data = await new Response(stream).json();"
    )
    return legacy.sub(lambda match: match.group(1) + replacement, text, count=1)


def _load_web_payload(
    path: Path | None, script_hash: str
) -> tuple[dict[str, object], str] | None:
    """Load existing benchmark data in either legacy JSON or compressed form."""
    if path is None or not path.is_file():
        return None
    try:
        text = path.read_text(encoding="utf-8")
        meta = re.search(
            r'<meta name="benchmark-script-sha256" content="([0-9a-f]{64})">',
            text,
        )
        if meta is None:
            return None
        match = re.search(
            r'<script\b[^>]*\bid="benchmark-data"[^>]*>(.*?)</script>',
            text,
            re.DOTALL,
        )
        if match is None:
            return None
        encoding = re.search(
            r'<meta name="benchmark-data-encoding" content="([^"]+)">', text
        )
        payload = _decode_web_payload(
            match.group(1), encoding.group(1) if encoding is not None else None
        )
        if payload.get("schema") != WEB_REPORT_SCHEMA or not isinstance(
            payload.get("machines"), list
        ):
            return None
        for machine in payload["machines"]:
            if not isinstance(machine, dict) or not isinstance(
                machine.get("testdata"), list
            ):
                return None
            if any(not isinstance(entry, dict) for entry in machine["testdata"]):
                return None
        return payload, text
    except (OSError, ValueError, TypeError, AttributeError):
        return None


def interactive_web_report(
    create_results: list[Result],
    extract_results: list[Result],
    source_bytes: int,
    *,
    output_path: Path | None = None,
    machine: dict[str, object] | None = None,
    testdata: dict[str, object] | None = None,
    tools: dict[str, object] | None = None,
) -> str:
    """Return an interactive report, merging matching machine/testdata data."""
    results = [_web_result_data(result) for result in create_results + extract_results]
    _add_native_comparison_factors(results)
    palette = (
        "#2563eb",
        "#16a34a",
        "#9333ea",
        "#ea580c",
        "#0891b2",
        "#4f46e5",
        "#0f766e",
        "#dc2626",
        "#db2777",
        "#65a30d",
    )
    for index, result in enumerate(results):
        result["color"] = palette[index % len(palette)]
    present = {result.format_id for result in create_results + extract_results}
    formats = [fmt for fmt in BENCHMARK_FORMATS if fmt in present]
    script_hash = file_sha256(Path(__file__).resolve())
    current_testdata = dict(testdata or {"id": "default", "name": "Current benchmark"})
    current_testdata.update(
        {
            "sourceBytes": source_bytes,
            "formats": formats,
            "results": results,
            "tools": tools or {},
        }
    )
    current_testdata.setdefault("sourceFiles", None)
    current_testdata.setdefault("sourceFolders", None)
    testdata_id = str(current_testdata.get("id", "default"))
    current_machine = dict(machine or machine_information((Path.cwd(),)))
    machine_id = str(current_machine.get("id", "default"))
    current_machine["testdata"] = [current_testdata]

    loaded = _load_web_payload(output_path, script_hash)
    payload = (
        loaded[0]
        if loaded is not None
        else {
            "schema": WEB_REPORT_SCHEMA,
            "machines": [],
        }
    )
    existing_text = loaded[1] if loaded is not None else None
    if existing_text is not None:
        existing_hash = re.search(
            r'<meta name="benchmark-script-sha256" content="([0-9a-f]{64})">',
            existing_text,
        )
        if existing_hash is None or existing_hash.group(1) != script_hash:
            # Keep previously merged measurements but rebuild the report markup
            # when its generator has changed.
            existing_text = None
    machines = payload["machines"]
    assert isinstance(machines, list)
    existing_machine = next(
        (
            entry
            for entry in machines
            if isinstance(entry, dict) and entry.get("id") == machine_id
        ),
        None,
    )
    if existing_machine is None:
        machines.append(current_machine)
        target_machine = current_machine
    else:
        for key, value in current_machine.items():
            if key != "testdata":
                existing_machine[key] = value
        target_machine = existing_machine
    entries = target_machine.setdefault("testdata", [])
    assert isinstance(entries, list)
    for index, entry in enumerate(entries):
        if isinstance(entry, dict) and entry.get("id") == testdata_id:
            entries[index] = current_testdata
            break
    else:
        entries.append(current_testdata)
    payload["schema"] = WEB_REPORT_SCHEMA
    payload["currentMachineId"] = machine_id
    payload["currentTestdataId"] = testdata_id
    payload["updatedAt"] = dt.datetime.now().astimezone().isoformat(timespec="seconds")
    for entry_machine in machines:
        if not isinstance(entry_machine, dict):
            continue
        entries = entry_machine.get("testdata") or []
        if not isinstance(entries, list):
            continue
        for entry in entries:
            if isinstance(entry, dict) and isinstance(entry.get("results"), list):
                _add_native_comparison_factors(entry["results"])
    encoded, encoding = _encode_web_payload(payload)
    if existing_text is not None:
        updated, data_replacements = re.subn(
            r'(<script\b[^>]*\bid="benchmark-data"[^>]*>).*?(</script>)',
            lambda match: (
                '<script type="application/octet-stream" id="benchmark-data">'
                + encoded
                + match.group(2)
            ),
            existing_text,
            count=1,
            flags=re.DOTALL,
        )
        updated, encoding_replacements = re.subn(
            r'<meta name="benchmark-data-encoding" content="[^"]+">',
            f'<meta name="benchmark-data-encoding" content="{encoding}">',
            updated,
            count=1,
        )
        if not encoding_replacements:
            updated = updated.replace(
                '<meta name="benchmark-script-sha256"',
                f'<meta name="benchmark-data-encoding" content="{encoding}">\n'
                '<meta name="benchmark-script-sha256"',
                1,
            )
        if data_replacements:
            return _upgrade_web_report_loader(updated)
    template = """<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="benchmark-data-encoding" content="__DATA_ENCODING__">
<meta name="benchmark-script-sha256" content="__SCRIPT_HASH__">
<title>Archivers benchmarks</title>
<style>
:root {
  color-scheme: light dark;
  --window: #f2f5fa; --panel: rgba(255, 255, 255, 0.84); --panel-solid: #ffffff;
  --glass: rgba(255, 255, 255, 0.76); --input: rgba(255, 255, 255, 0.92);
  --nested: rgba(241, 245, 249, 0.78); --text: #172033; --muted: #64748b;
  --border: rgba(148, 163, 184, 0.30); --track: #e2e8f0; --grid: rgba(148, 163, 184, 0.24);
  --accent: #4f46e5; --accent-2: #0891b2; --accent-soft: rgba(79, 70, 229, 0.10);
  --focus: rgba(79, 70, 229, 0.22); --row-hover: rgba(79, 70, 229, 0.055);
  --summary-bg: rgba(79, 70, 229, 0.09); --error: #b42318;
  --shadow: 0 10px 30px rgba(15, 23, 42, 0.07); --shadow-hover: 0 16px 38px rgba(15, 23, 42, 0.12);
  --radius: 16px; --radius-small: 10px;
}
* { box-sizing: border-box; }
html { scroll-behavior: smooth; }
body {
  margin: 0; color: var(--text); background-color: var(--window); background-image:
    radial-gradient(circle at 8% 0%, var(--accent-soft), transparent 34rem),
    radial-gradient(circle at 96% 12%, rgba(8, 145, 178, 0.08), transparent 30rem);
  background-attachment: fixed;
  font: 14px/1.55 Inter, ui-sans-serif, system-ui, -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif;
  font-variant-numeric: tabular-nums;
}
main { max-width: 1600px; margin: 0 auto; padding: clamp(16px, 2.4vw, 32px); }
header {
  position: relative; overflow: hidden; padding: clamp(20px, 3vw, 32px);
  border: 1px solid var(--border); border-radius: var(--radius);
  background: linear-gradient(135deg, var(--panel), var(--panel-solid));
  box-shadow: var(--shadow);
}
header::before { content: ""; position: absolute; inset: 0 auto 0 0; width: 5px; background: linear-gradient(var(--accent), var(--accent-2)); }
.header-top { display: flex; flex-wrap: wrap; align-items: flex-start; justify-content: space-between; gap: 16px; }
.eyebrow { margin: 0 0 6px; color: var(--accent); font-size: 11px; font-weight: 750; letter-spacing: 0.13em; text-transform: uppercase; }
.report-badge { display: inline-flex; align-items: center; gap: 7px; padding: 6px 11px; border: 1px solid var(--border); border-radius: 999px; background: var(--input); color: var(--muted); font-size: 11px; font-weight: 650; white-space: nowrap; }
.live-dot { width: 7px; height: 7px; border-radius: 50%; background: #22c55e; box-shadow: 0 0 0 4px rgba(34, 197, 94, 0.13); animation: pulse 2.4s ease-in-out infinite; }
h1 { margin: 0; max-width: 48ch; font-size: clamp(1.65rem, 3vw, 2.35rem); line-height: 1.12; letter-spacing: -0.035em; }
h2 { margin: 26px 0 12px; font-size: 20px; line-height: 1.25; letter-spacing: -0.02em; }
h3 { display: flex; align-items: center; gap: 9px; margin: 0 0 6px; font-size: 15px; line-height: 1.3; }
h3::before { content: ""; flex: 0 0 auto; width: 8px; height: 8px; border-radius: 50%; background: linear-gradient(135deg, var(--accent), var(--accent-2)); box-shadow: 0 0 0 4px var(--accent-soft); }
p { margin: 4px 0 10px; }
.subtitle, .unit, .footnote { color: var(--muted); font-size: 12px; }
#run-subtitle { margin: 12px 0 0; font-size: 13px; }
.controls {
  position: sticky; top: 12px; z-index: 30; display: grid;
  grid-template-columns: minmax(15rem, 1.5fr) minmax(11rem, 1fr) minmax(10rem, 0.8fr);
  gap: 12px; margin: 16px 0 22px; padding: 14px;
  border: 1px solid var(--border); border-radius: 14px; background: var(--glass);
  box-shadow: var(--shadow); backdrop-filter: blur(18px) saturate(140%);
}
.control { display: flex; min-width: 0; flex-direction: column; align-items: stretch; gap: 5px; }
.control label { color: var(--muted); font-size: 10px; font-weight: 750; letter-spacing: 0.09em; text-transform: uppercase; }
select, .legend-button { border: 1px solid var(--border); background: var(--input); color: var(--text); font: inherit; }
select { width: 100%; min-width: 0; padding: 9px 11px; border-radius: var(--radius-small); outline: none; transition: border-color 160ms ease, box-shadow 160ms ease, background 160ms ease; }
select option { background: var(--panel-solid); color: var(--text); }
select:hover { border-color: var(--accent); }
select:focus { border-color: var(--accent); box-shadow: 0 0 0 3px var(--focus); }
#machine-type, #testdata { min-width: 0; }
#selection-summary { grid-column: 1 / -1; width: fit-content; max-width: 100%; padding: 6px 11px; border-radius: 999px; background: var(--summary-bg); color: var(--accent); font-size: 12px; font-weight: 650; }
.bar-grid, .timeline-grid, .system-grid { display: grid; gap: 16px; container-type: inline-size; }
.bar-grid { grid-template-columns: repeat(auto-fit, minmax(min(100%, 28rem), 1fr)); }
.timeline-grid { grid-template-columns: repeat(auto-fit, minmax(min(100%, 34rem), 1fr)); }
.panel {
  min-width: 0; padding: 18px; border: 1px solid var(--border); border-radius: var(--radius);
  background: var(--panel); box-shadow: var(--shadow); backdrop-filter: blur(12px);
  transition: transform 180ms ease, box-shadow 180ms ease, border-color 180ms ease;
}
.panel:hover { transform: translateY(-2px); border-color: var(--accent); box-shadow: var(--shadow-hover); }
.bar-row { display: grid; grid-template-columns: minmax(9rem, 1.4fr) minmax(7rem, 2fr) auto; align-items: center; gap: 10px; padding: 8px; border-radius: var(--radius-small); transition: background 150ms ease, transform 150ms ease; }
.bar-row:hover { background: var(--row-hover); transform: translateX(2px); }
.bar-row.highlighted .bar-value { color: var(--accent); font-weight: 750; }
.bar-row.failure-row { cursor: help; }
.bar-row.failure-row .bar-value { color: var(--error); font-weight: 750; }
.bar-label { overflow-wrap: anywhere; font-size: 12px; font-weight: 550; }
.bar-track { height: 10px; overflow: hidden; border-radius: 999px; background: var(--track); box-shadow: inset 0 1px 2px rgba(15, 23, 42, 0.08); }
.bar-fill { height: 100%; min-width: 0; border-radius: inherit; box-shadow: inset 0 1px rgba(255, 255, 255, 0.24); transition: width 480ms cubic-bezier(0.22, 1, 0.36, 1), filter 160ms ease; }
.bar-value { font-size: 12px; font-variant-numeric: tabular-nums; white-space: nowrap; }
svg { display: block; width: 100%; height: auto; }
.timeline-chart { touch-action: none; cursor: grab; }
.timeline-chart:active { cursor: grabbing; }
.timeline-series { cursor: pointer; }
.axis { fill: var(--muted); font-size: 10px; }
.grid { stroke: var(--grid); stroke-width: 1; }
.empty { fill: var(--muted); color: var(--muted); font-size: 12px; }
.legend { display: flex; flex-wrap: wrap; gap: 7px; margin-top: 12px; }
.legend-button { padding: 6px 10px; border-radius: 999px; font-size: 11px; font-weight: 600; cursor: pointer; box-shadow: 0 2px 5px rgba(15, 23, 42, 0.05); transition: transform 150ms ease, box-shadow 150ms ease, opacity 150ms ease, filter 150ms ease; }
.legend-button:hover { transform: translateY(-1px); box-shadow: var(--shadow); }
.legend-button[aria-pressed="false"] { opacity: 0.48; filter: grayscale(0.8); }
.legend-button[aria-pressed="false"]::after { content: " · hidden"; font-size: 10px; font-weight: 500; }
.timeline-series { transform-box: fill-box; transform-origin: center; animation: series-in 320ms ease both; transition: opacity 160ms ease, stroke-width 160ms ease; }
.timeline-series.highlighted { stroke-width: 4; }
.dimmed { opacity: 0.16 !important; }
.panel.compact .axis { font-size: 12px; }
.panel.compact .legend-button { padding: 5px 8px; font-size: 10px; }
.totals-panel, .system-panel { margin-top: 16px; }
.comparison-better { color: var(--comparison-better); font-weight: 750; }
.comparison-worse { color: var(--comparison-worse); font-weight: 750; }
.system-grid { grid-template-columns: repeat(auto-fit, minmax(min(100%, 20rem), 1fr)); }
.detail-section { padding: 12px; border-radius: var(--radius-small); background: var(--nested); }
.details-list { display: grid; grid-template-columns: minmax(8rem, auto) 1fr; gap: 5px 10px; margin: 0; font-size: 12px; }
.details-list dt { color: var(--muted); font-weight: 650; }
.details-list dd { margin: 0; overflow-wrap: anywhere; }
.table-wrapper { overflow: auto; border: 1px solid var(--border); border-radius: var(--radius-small); }
table { width: 100%; border-collapse: separate; border-spacing: 0; font-size: 12px; font-variant-numeric: tabular-nums; }
th, td { padding: 10px 12px; border-bottom: 1px solid var(--border); text-align: right; white-space: nowrap; }
th { position: sticky; top: 0; z-index: 2; background: var(--panel-solid); color: var(--muted); font-size: 10px; font-weight: 750; letter-spacing: 0.06em; text-transform: uppercase; }
th:nth-child(-n+3), td:nth-child(-n+3) { text-align: left; }
tbody tr { transition: background 140ms ease; }
tbody tr:hover { background: var(--row-hover); }
tbody tr:last-child td { border-bottom: 0; }
.footnote { margin-top: 16px; }
.error { color: var(--error); font-weight: 650; }
tbody tr.failure-row { cursor: help; }
tbody tr.failure-row td:last-child { color: var(--error); font-weight: 750; }
#failure-popover {
  position: fixed; z-index: 100; max-width: min(36rem, calc(100vw - 24px));
  max-height: min(20rem, calc(100vh - 24px)); overflow: auto; padding: 10px 12px;
  border: 1px solid var(--error); border-radius: 6px; background: var(--panel-solid);
  color: var(--text); box-shadow: var(--shadow-hover); pointer-events: auto;
  white-space: pre-wrap; overflow-wrap: anywhere; font-size: 12px; line-height: 1.5;
}
#failure-popover[hidden] { display: none; }
#failure-popover .popover-title { margin-bottom: 4px; color: var(--error); font-weight: 750; }
#failure-popover .popover-command { display: block; margin-top: 8px; color: var(--muted); }
#timeline-popover {
  position: fixed; z-index: 100; max-width: min(30rem, calc(100vw - 24px));
  padding: 10px 12px; border: 1px solid var(--accent); border-radius: 6px;
  background: var(--panel-solid); color: var(--text); box-shadow: var(--shadow-hover);
  pointer-events: none; font-size: 12px; line-height: 1.5;
}
#timeline-popover[hidden] { display: none; }
#timeline-popover .popover-title { margin-bottom: 5px; color: var(--accent); font-weight: 750; }
#timeline-popover .timeline-stat { display: flex; justify-content: space-between; gap: 18px; }
#timeline-popover .timeline-stat span:first-child { color: var(--muted); }
:focus-visible { outline: 2px solid var(--accent); outline-offset: 3px; }
@keyframes pulse { 0%, 100% { opacity: 1; } 50% { opacity: 0.45; } }
@keyframes series-in { from { opacity: 0; transform: translateY(3px); } to { opacity: 1; transform: translateY(0); } }
@container (max-width: 42rem) {
  .bar-row { grid-template-columns: 1fr; gap: 4px; }
  .bar-value { white-space: normal; }
  .details-list { grid-template-columns: 1fr; }
}
@media (prefers-color-scheme: dark) {
  :root {
    --window: #0f172a; --panel: rgba(30, 41, 59, 0.84); --panel-solid: #1e293b;
    --glass: rgba(15, 23, 42, 0.82); --input: rgba(15, 23, 42, 0.90);
    --nested: rgba(15, 23, 42, 0.45); --text: #e5edf7; --muted: #a8b3c4;
    --border: rgba(148, 163, 184, 0.22); --track: #334155; --grid: rgba(148, 163, 184, 0.18);
    --accent: #818cf8; --accent-2: #22d3ee; --accent-soft: rgba(129, 140, 248, 0.14);
    --focus: rgba(129, 140, 248, 0.30); --row-hover: rgba(129, 140, 248, 0.08);
    --summary-bg: rgba(129, 140, 248, 0.14); --error: #ff9b93;
    --shadow: 0 12px 32px rgba(0, 0, 0, 0.26); --shadow-hover: 0 18px 42px rgba(0, 0, 0, 0.36);
  }
}
@media (max-width: 1100px) {
  .controls { grid-template-columns: 1fr 1fr; }
  .control:first-child { grid-column: 1 / -1; }
}
@media (max-width: 700px) {
  main { padding: 12px; }
  header { padding: 18px; }
  .controls { position: static; grid-template-columns: 1fr; }
  .control:first-child { grid-column: auto; }
  .panel { padding: 14px; }
  .bar-row { grid-template-columns: 1fr; gap: 4px; }
  .bar-value { white-space: normal; }
}
@media (prefers-reduced-motion: reduce) {
  html { scroll-behavior: auto; }
  *, *::before, *::after { animation-duration: 0.01ms !important; animation-iteration-count: 1 !important; transition-duration: 0.01ms !important; }
  .panel:hover, .bar-row:hover, .legend-button:hover { transform: none; }
}
:root {
  --comparison-better: #15803d;
  --comparison-worse: #b91c1c;
}
@media (prefers-color-scheme: dark) {
  :root {
    --comparison-better: #4ade80;
    --comparison-worse: #fca5a5;
  }
}
</style>
</head>
<body>
<main>
<header>
  <div class="header-top">
    <div><h1>Archivers benchmarks</h1></div>
  </div>
  <p id="run-subtitle" class="subtitle"></p>
</header>
<section class="controls" aria-label="Report controls">
  <div class="control"><label for="machine-type">Machine type</label><select id="machine-type" name="machine-type"></select></div>
  <div class="control"><label for="testdata">Used testdata</label><select id="testdata" name="testdata"></select></div>
  <div class="control"><label for="archive-format">Archive type</label><select id="archive-format" name="archive-format"></select></div>
  <span id="selection-summary" role="status" aria-live="polite"></span>
</section>
<noscript><p class="error">JavaScript is required for the interactive charts. The embedded JSON contains all measurements.</p></noscript>
<section aria-labelledby="bars-heading">
  <h2 id="bars-heading">Archive comparisons</h2>
  <div class="bar-grid">
    <section class="panel"><h3>Archive sizes</h3><div id="size-chart" class="bar-chart" role="group" aria-label="Archive sizes"></div></section>
    <section class="panel"><h3>Creation times</h3><div id="create-chart" class="bar-chart" role="group" aria-label="Creation times"></div></section>
    <section class="panel"><h3>Extraction times</h3><div id="extract-chart" class="bar-chart" role="group" aria-label="Extraction times"></div></section>
  </div>
</section>
<section aria-labelledby="timelines-heading">
  <h2 id="timelines-heading">Resource timelines</h2>
  <p class="subtitle">Samples are averaged into 100 ms buckets across repetitions. Activate a legend button to show or hide its series. Hover or focus a series for statistics; use the mouse wheel to zoom, drag to pan, and double-click or press 0 to reset.</p>
  <div class="timeline-grid">
    <section class="panel"><h3>CPU load</h3><p class="unit">Percent of one logical CPU; multicore totals can exceed 100%</p><svg id="cpu-chart" class="timeline-chart" viewBox="0 0 640 220" role="img" tabindex="0" aria-label="CPU load timeline. Mouse wheel zooms and dragging pans"></svg><div id="cpu-legend" class="legend" aria-label="CPU load series"></div></section>
    <section class="panel"><h3>RAM usage</h3><p class="unit">Process-tree resident set size (GiB)</p><svg id="ram-chart" class="timeline-chart" viewBox="0 0 640 220" role="img" tabindex="0" aria-label="RAM usage timeline. Mouse wheel zooms and dragging pans"></svg><div id="ram-legend" class="legend" aria-label="RAM usage series"></div></section>
  </div>
</section>
<section class="panel totals-panel" aria-labelledby="totals-heading">
  <h2 id="totals-heading">Measured totals</h2>
  <p class="subtitle">CPU totals sum user and system time across process trees and repetitions; Time totals sum wall-clock seconds across repetitions. Time ratio and RAM are zarc/native ratios; ≤1.00× is no worse than native, >1.00× is higher. — means unavailable.</p>
  <div class="table-wrapper"><table>
    <thead><tr><th>Operation</th><th>Archive</th><th>Tool</th><th>CPU total (s)</th><th>Time (s)</th><th>Avg CPU (%)</th><th>Max RSS</th><th>Time ratio</th><th>RAM ratio</th><th>Status</th></tr></thead>
    <tbody id="totals-body"></tbody>
  </table></div>
</section>
<section class="panel system-panel" aria-labelledby="system-heading">
  <h2 id="system-heading">System information</h2>
  <div id="system-info" class="system-grid"></div>
</section>
<section class="panel system-panel" aria-labelledby="tools-heading">
  <h2 id="tools-heading">Used tools and versions</h2>
  <div class="table-wrapper"><table>
    <thead><tr><th>Tool</th><th>Version</th><th>Executable</th><th>Size</th><th>Modified</th></tr></thead>
    <tbody id="tools-body"></tbody>
  </table></div>
</section>
<p class="footnote">Resource counters are best-effort samples. Short-lived processes and counter updates between samples can be missed. Hover over or focus a failed bar or table row to see its failure reason and command; Escape dismisses the popup. Timeline tooltips show plotted-point maximum, linear average, and final elapsed time.</p>
</main>
<div id="failure-popover" role="tooltip" hidden></div>
<div id="timeline-popover" role="tooltip" hidden></div>
<script type="application/octet-stream" id="benchmark-data">__BENCHMARK_DATA__</script>
<script>
(() => {
  'use strict';
  const encodedData = document.getElementById('benchmark-data').textContent.trim();
  const dataEncoding = document.querySelector('meta[name="benchmark-data-encoding"]')?.content;
  const dataReady = (async () => {
    if (!dataEncoding || dataEncoding === 'json') return JSON.parse(encodedData);
    if (dataEncoding !== 'gzip+base64' || !('DecompressionStream' in window)) {
      throw new Error(`Unsupported benchmark data encoding: ${dataEncoding || 'unknown'}`);
    }
    const binary = Uint8Array.from(atob(encodedData), character => character.charCodeAt(0));
    const stream = new Blob([binary]).stream().pipeThrough(new DecompressionStream('gzip'));
    return JSON.parse(await new Response(stream).text());
  })();
  let data;
  const renderState = document.documentElement.dataset;
  renderState.renderState = 'loading';
  dataReady.then(value => {
    data = value;
    startReport();
  }).catch(error => {
    document.getElementById('selection-summary').textContent =
      `Could not load benchmark results: ${error.message}`;
    renderState.renderState = 'error';
  });

  function startReport() {
  const machines = Array.isArray(data.machines) ? data.machines : [];
  const select = document.getElementById('archive-format');
  const machineSelect = document.getElementById('machine-type');
  const testdataSelect = document.getElementById('testdata');
  const summary = document.getElementById('selection-summary');
  const runSubtitle = document.getElementById('run-subtitle');
  const svgNS = 'http://www.w3.org/2000/svg';
  const MIB = 1024 * 1024;
  const hidden = new Set();
  const timelineViews = new Map();
  const timelineDomains = new Map();
  const timelineDrags = new Map();
  const metricNames = {cpu: 'CPU load', ram: 'RAM usage'};
  const metricUnits = {cpu: '%', ram: 'GiB'};
  let currentMachineId = data.currentMachineId || '';
  let currentTestdataId = data.currentTestdataId || '';
  let currentFormat = 'all';
  let renderFrame = 0;
  let pendingContext = false;
  const reducedMotion = window.matchMedia('(prefers-reduced-motion: reduce)').matches;
  const syncUrl = () => {
    const url = new URL(window.location.href);
    if (currentMachineId) url.searchParams.set('machine', currentMachineId);
    else url.searchParams.delete('machine');
    if (currentTestdataId) url.searchParams.set('testdata', currentTestdataId);
    else url.searchParams.delete('testdata');
    url.searchParams.set('format', currentFormat);
    try { window.history.replaceState(null, '', url); } catch (_) { /* Some file URLs restrict history updates. */ }
  };
  const scheduleRender = (context = false) => {
    pendingContext = pendingContext || context;
    if (renderFrame) return;
    document.documentElement.dataset.renderState = 'updating';
    renderFrame = window.requestAnimationFrame(() => {
      renderFrame = 0;
      const fullContext = pendingContext;
      pendingContext = false;
      try {
        if (fullContext) renderContext(); else renderAll();
      } finally {
        document.documentElement.dataset.renderState = 'ready';
      }
    });
  };
  const byId = id => document.getElementById(id);
  const currentMachine = () => machines.find(machine => machine.id === currentMachineId) || machines[0] || null;
  const currentTestdata = () => {
    const machine = currentMachine();
    if (!machine) return null;
    const entries = Array.isArray(machine.testdata) ? machine.testdata : [];
    return entries.find(testdata => testdata.id === currentTestdataId) || entries[0] || null;
  };
  const clearNode = node => { while (node.firstChild) node.removeChild(node.firstChild); };
  const element = (tag, className, text) => {
    const node = document.createElement(tag);
    if (className) node.className = className;
    if (text !== undefined) node.textContent = text;
    return node;
  };
  const failurePopover = byId('failure-popover');
  let activeFailureRow = null;
  let failureHideTimer = 0;
  const cancelFailureHide = () => {
    if (failureHideTimer) window.clearTimeout(failureHideTimer);
    failureHideTimer = 0;
  };
  const hideFailure = row => {
    if (row && activeFailureRow !== row) return;
    cancelFailureHide();
    activeFailureRow = null;
    failurePopover.hidden = true;
    failurePopover.style.visibility = '';
  };
  const scheduleFailureHide = row => {
    cancelFailureHide();
    failureHideTimer = window.setTimeout(() => {
      failureHideTimer = 0;
      hideFailure(row);
    }, 150);
  };
  const positionFailure = () => {
    if (!activeFailureRow) return;
    const rect = activeFailureRow.getBoundingClientRect();
    failurePopover.style.visibility = 'hidden';
    failurePopover.hidden = false;
    const width = failurePopover.offsetWidth;
    const height = failurePopover.offsetHeight;
    const left = Math.max(12, Math.min(rect.left, window.innerWidth - width - 12));
    const below = rect.bottom + 8;
    const top = below + height <= window.innerHeight - 12
      ? below : Math.max(12, rect.top - height - 8);
    failurePopover.style.left = `${left}px`;
    failurePopover.style.top = `${top}px`;
    failurePopover.style.visibility = 'visible';
  };
  const showFailure = row => {
    cancelFailureHide();
    activeFailureRow = row;
    clearNode(failurePopover);
    failurePopover.append(element('div', 'popover-title', 'Failure reason'));
    failurePopover.append(element('div', '',
      row.dataset.failureReason || 'No failure reason was recorded.'));
    if (row.dataset.commandline) {
      const cwd = row.dataset.cwd ? `\nWorking directory: ${row.dataset.cwd}` : '';
      failurePopover.append(element('div', 'popover-command',
        `Command: ${row.dataset.commandline}${cwd}`));
    }
    failurePopover.hidden = false;
    positionFailure();
  };
  const bindFailurePopup = row => {
    row.tabIndex = 0;
    row.setAttribute('aria-describedby', 'failure-popover');
    row.addEventListener('mouseenter', () => showFailure(row));
    row.addEventListener('mouseleave', () => scheduleFailureHide(row));
    row.addEventListener('focus', () => showFailure(row));
    row.addEventListener('blur', () => scheduleFailureHide(row));
  };
  failurePopover.addEventListener('mouseenter', cancelFailureHide);
  failurePopover.addEventListener('mouseleave', () => scheduleFailureHide());
  window.addEventListener('resize', () => {
    positionFailure();
    positionTimelineTooltip();
  });
  window.addEventListener('scroll', () => {
    positionFailure();
    positionTimelineTooltip();
  }, true);
  document.addEventListener('keydown', event => {
    if (event.key === 'Escape') {
      hideFailure();
      hideTimelineTooltip();
      clearHighlight();
    }
  });
  const svgElement = (tag, attributes = {}, text) => {
    const node = document.createElementNS(svgNS, tag);
    Object.entries(attributes).forEach(([key, value]) => node.setAttribute(key, value));
    if (text !== undefined) node.textContent = text;
    return node;
  };
  const formatOptional = (value, suffix = '', digits = 2) =>
    value === null || value === undefined ? '—' : `${value.toFixed(digits)}${suffix}`;
  const totalWallSeconds = result => {
    const seconds = Array.isArray(result.seconds) ? result.seconds : [];
    if (!seconds.length || seconds.some(value => typeof value !== 'number' || !Number.isFinite(value))) return null;
    const total = seconds.reduce((sum, value) => sum + value, 0);
    return Number.isFinite(total) ? total : null;
  };
  const formatBytes = value => {
    if (value === null || value === undefined) return '—';
    const units = ['B', 'KiB', 'MiB', 'GiB', 'TiB'];
    let scaled = value;
    let unit = 0;
    while (scaled >= 1024 && unit < units.length - 1) { scaled /= 1024; unit += 1; }
    return `${scaled.toFixed(unit === 0 ? 0 : 2)} ${units[unit]}`;
  };
  const timelinePopover = byId('timeline-popover');
  let activeTimelineNode = null;
  const hideTimelineTooltip = () => {
    activeTimelineNode = null;
    timelinePopover.hidden = true;
  };
  const positionTimelineTooltip = event => {
    if (!activeTimelineNode) return;
    const rect = activeTimelineNode.getBoundingClientRect();
    const clientX = event && Number.isFinite(event.clientX)
      ? event.clientX : rect.left + rect.width / 2;
    const clientY = event && Number.isFinite(event.clientY)
      ? event.clientY : rect.top;
    timelinePopover.style.visibility = 'hidden';
    timelinePopover.hidden = false;
    const width = timelinePopover.offsetWidth;
    const height = timelinePopover.offsetHeight;
    const left = Math.max(12, Math.min(clientX + 14, window.innerWidth - width - 12));
    const below = clientY + 14;
    const top = below + height <= window.innerHeight - 12
      ? below : Math.max(12, clientY - height - 14);
    timelinePopover.style.left = `${left}px`;
    timelinePopover.style.top = `${top}px`;
    timelinePopover.style.visibility = 'visible';
  };
  const showTimelineTooltip = (item, node, event) => {
    const {result, points, metric} = item;
    const values = points.map(point => point[1]);
    const maximum = Math.max(...values);
    const average = values.reduce((sum, value) => sum + value, 0) / values.length;
    const finish = Math.max(...points.map(point => point[0]));
    const unit = metricUnits[metric];
    const digits = value => value >= 100 ? 1 : 2;
    activeTimelineNode = node;
    clearNode(timelinePopover);
    timelinePopover.append(element('div', 'popover-title',
      `${result.operation}: ${resultLabel(result)} — ${metricNames[metric]}`));
    [
      ['Max y value', `${maximum.toFixed(digits(maximum))} ${unit}`],
      ['Avg (linear average)', `${average.toFixed(digits(average))} ${unit}`],
      ['Time to finish', `${finish.toFixed(3)} s`],
    ].forEach(([label, value]) => {
      const row = element('div', 'timeline-stat');
      row.append(element('span', '', label), element('span', '', value));
      timelinePopover.append(row);
    });
    positionTimelineTooltip(event);
  };
  const resultLabel = result => `${result.label} / ${result.tool}`;
  const selectedResults = () => {
    const testdata = currentTestdata();
    if (!testdata) return [];
    const results = Array.isArray(testdata.results) ? testdata.results : [];
    return currentFormat === 'all' ? results : results.filter(result => result.format === currentFormat);
  };
  const seriesKey = (metric, index) => `${metric}:${index}`;
  const clearHighlight = () => document.querySelectorAll('.highlighted, .dimmed').forEach(node => {
    node.classList.remove('highlighted', 'dimmed');
  });
  const highlight = (dataKey, value) => {
    const attribute = dataKey.replace(/[A-Z]/g, letter => `-${letter.toLowerCase()}`);
    const selector = dataKey === 'seriesKey'
      ? '.timeline-series[data-series-key]' : `[data-${attribute}]`;
    document.querySelectorAll(selector).forEach(node => {
      const match = node.dataset[dataKey] === value;
      node.classList.toggle('highlighted', match);
      node.classList.toggle('dimmed', !match);
    });
  };
  const bindHighlight = (node, dataKey, value) => {
    node.addEventListener('mouseenter', () => highlight(dataKey, value));
    node.addEventListener('mouseleave', clearHighlight);
    node.addEventListener('focus', () => highlight(dataKey, value));
    node.addEventListener('blur', clearHighlight);
  };
  const bindTimelineTooltip = (node, item) => {
    node.addEventListener('mouseenter', event => showTimelineTooltip(item, node, event));
    node.addEventListener('mousemove', event => positionTimelineTooltip(event));
    node.addEventListener('mouseleave', hideTimelineTooltip);
    node.addEventListener('focus', event => showTimelineTooltip(item, node, event));
    node.addEventListener('blur', hideTimelineTooltip);
  };
  function renderBarChart(id, operation, kind) {
    const container = byId(id);
    clearNode(container);
    const items = selectedResults().filter(result => result.operation === operation);
    if (!items.length) {
      container.append(element('p', 'empty', `No ${operation} results for this archive type`));
      return;
    }
    const measure = result => {
      if (result.status !== 'ok') return null;
      return kind === 'size'
        ? (result.archiveBytes === null ? null : result.archiveBytes / MIB)
        : result.median;
    };
    const values = items.map(measure).filter(value => value !== null && Number.isFinite(value));
    const scale = Math.max(...values, kind === 'size' ? 1 : 0.001);
    items.forEach(result => {
      const value = measure(result);
      const labelText = resultLabel(result);
      const row = element('div', 'bar-row');
      row.tabIndex = 0;
      row.dataset.actionId = result.actionId;
      row.setAttribute('role', 'group');
      row.setAttribute('aria-label', labelText);
      bindHighlight(row, 'actionId', result.actionId);
      if (result.status === 'failed') {
        row.classList.add('failure-row');
        row.dataset.failureReason = result.failureReason || result.detail ||
          'No failure reason was recorded.';
        if (result.commandline) row.dataset.commandline = result.commandline;
        if (result.cwd) row.dataset.cwd = result.cwd;
        bindFailurePopup(row);
      }
      const label = element('span', 'bar-label', labelText);
      label.title = labelText;
      const track = element('div', 'bar-track');
      track.setAttribute('aria-hidden', 'true');
      const fill = element('div', 'bar-fill');
      const targetWidth = value === null ? '0%' : `${Math.max(0.5, value / scale * 100)}%`;
      fill.style.background = `linear-gradient(90deg, ${result.color}, ${result.color}b3)`;
      fill.style.width = '0%';
      track.append(fill);
      let valueText;
      if (value === null) {
        valueText = result.status.toUpperCase();
      } else if (kind === 'size') {
        valueText = `${value.toFixed(2)} MiB`;
      } else {
        valueText = `${formatOptional(result.minimum)} / ${formatOptional(result.median)} / ${formatOptional(result.maximum)} s`;
      }
      row.append(label, track, element('span', 'bar-value', valueText));
      container.append(row);
      const setWidth = () => { fill.style.width = targetWidth; };
      if (reducedMotion) setWidth();
      else window.requestAnimationFrame(() => window.requestAnimationFrame(setWidth));
    });
  }
  function renderBars() {
    renderBarChart('size-chart', 'create', 'size');
    renderBarChart('create-chart', 'create', 'time');
    renderBarChart('extract-chart', 'extract', 'time');
  }
  function renderTimeline(metric) {
    const svg = byId(`${metric}-chart`);
    const legend = byId(`${metric}-legend`);
    hideTimelineTooltip();
    clearNode(svg);
    clearNode(legend);
    const items = selectedResults().map((result, index) => ({
      result, index, metric, points: result.series[metric] || [],
    })).filter(item => item.points.length > 0);
    if (!items.length) {
      timelineDomains.delete(metric);
      timelineViews.delete(metric);
      svg.append(svgElement('text', {x: 32, y: 110, class: 'empty'}, `No ${metricNames[metric].toLowerCase()} samples recorded`));
      return;
    }
    const allPoints = items.flatMap(item => item.points);
    const domain = {
      xMin: 0,
      xMax: Math.max(...allPoints.map(point => point[0]), 0.1),
      yMin: 0,
      yMax: Math.max(...allPoints.map(point => point[1]), metric === 'cpu' ? 100 : 0.1) * 1.05,
    };
    timelineDomains.set(metric, domain);
    if (!timelineViews.has(metric)) timelineViews.set(metric, {...domain});
    const view = timelineViews.get(metric);
    const width = 640, height = 220, left = 56, right = 16, top = 16, bottom = 36;
    const plotWidth = width - left - right, plotHeight = height - top - bottom;
    const xSpan = view.xMax - view.xMin, ySpan = view.yMax - view.yMin;
    const x = elapsed => left + (elapsed - view.xMin) / xSpan * plotWidth;
    const y = value => top + plotHeight - (value - view.yMin) / ySpan * plotHeight;
    const clipId = `${metric}-plot-clip`;
    const defs = svgElement('defs');
    const clip = svgElement('clipPath', {id: clipId});
    clip.append(svgElement('rect', {x: left, y: top, width: plotWidth, height: plotHeight}));
    defs.append(clip);
    svg.append(defs);
    svg.append(svgElement('text', {x: left, y: 12, class: 'axis'}, `${metricNames[metric]} (${metricUnits[metric]})`));
    for (let tick = 0; tick <= 4; tick += 1) {
      const gridY = top + plotHeight * tick / 4;
      const value = view.yMax - ySpan * tick / 4;
      svg.append(svgElement('line', {x1: left, y1: gridY, x2: width - right, y2: gridY, class: 'grid'}));
      svg.append(svgElement('text', {x: left - 8, y: gridY + 4, 'text-anchor': 'end', class: 'axis'}, value.toFixed(value >= 100 ? 0 : 2)));
      const gridX = left + plotWidth * tick / 4;
      const elapsed = view.xMin + xSpan * tick / 4;
      svg.append(svgElement('line', {x1: gridX, y1: top, x2: gridX, y2: top + plotHeight, class: 'grid'}));
      svg.append(svgElement('text', {x: gridX, y: height - 10, 'text-anchor': 'middle', class: 'axis'}, `${elapsed.toFixed(1)}s`));
    }
    const plot = svgElement('g', {'clip-path': `url(#${clipId})`});
    items.forEach(item => {
      const {result, index, points} = item;
      const key = seriesKey(metric, index);
      if (hidden.has(key)) return;
      const label = `${result.operation}: ${resultLabel(result)} ${metricNames[metric]}`;
      const attributes = {
        class: 'timeline-series', 'data-series-key': key,
        tabindex: '0', role: 'img', 'aria-label': label,
        'aria-describedby': 'timeline-popover', stroke: result.color,
        'stroke-width': '2', 'stroke-dasharray': result.toolId === 'zarc' ? '6 3' : '',
      };
      let node;
      if (points.length === 1) {
        node = svgElement('circle', {...attributes, cx: x(points[0][0]), cy: y(points[0][1]), r: '4', fill: result.color});
      } else {
        const path = points.map((point, pointIndex) =>
          `${pointIndex === 0 ? 'M' : 'L'}${x(point[0]).toFixed(2)},${y(point[1]).toFixed(2)}`
        ).join(' ');
        node = svgElement('path', {...attributes, d: path, fill: 'none'});
      }
      const seriesItem = {...item, key};
      bindHighlight(node, 'seriesKey', key);
      bindTimelineTooltip(node, seriesItem);
      plot.append(node);
    });
    svg.append(plot);
    items.forEach(({result, index}) => {
      const key = seriesKey(metric, index);
      const label = `${result.operation}: ${resultLabel(result)}`;
      const button = element('button', 'legend-button', label);
      button.type = 'button';
      button.dataset.seriesKey = key;
      button.style.borderColor = result.color;
      button.setAttribute('aria-pressed', String(!hidden.has(key)));
      button.title = `${label} — activate to show or hide this series`;
      button.addEventListener('click', () => {
        if (hidden.has(key)) hidden.delete(key); else hidden.add(key);
        scheduleRender(false);
      });
      bindHighlight(button, 'seriesKey', key);
      legend.append(button);
    });
  }
  const constrainTimelineView = (metric, candidate) => {
    const domain = timelineDomains.get(metric);
    if (!domain) return null;
    const constrained = {...candidate};
    ['x', 'y'].forEach(axis => {
      const minKey = `${axis}Min`, maxKey = `${axis}Max`;
      const fullMin = domain[minKey], fullMax = domain[maxKey];
      const fullSpan = fullMax - fullMin;
      const span = Math.max(fullSpan / 1000, Math.min(fullSpan, candidate[maxKey] - candidate[minKey]));
      let minimum = candidate[minKey];
      if (span >= fullSpan) minimum = fullMin;
      else minimum = Math.max(fullMin, Math.min(fullMax - span, minimum));
      constrained[minKey] = minimum;
      constrained[maxKey] = minimum + span;
    });
    return constrained;
  };
  const resetTimeline = metric => {
    timelineViews.delete(metric);
    timelineDrags.delete(metric);
    hideTimelineTooltip();
    clearHighlight();
    renderTimeline(metric);
  };
  const timelinePoint = (svg, event) => {
    const rect = svg.getBoundingClientRect();
    return {
      x: (event.clientX - rect.left) / rect.width * 640,
      y: (event.clientY - rect.top) / rect.height * 220,
    };
  };
  const bindTimelineNavigation = metric => {
    const svg = byId(`${metric}-chart`);
    const left = 56, right = 16, top = 16, bottom = 36;
    const plotWidth = 640 - left - right, plotHeight = 220 - top - bottom;
    svg.addEventListener('wheel', event => {
      const view = timelineViews.get(metric);
      if (!view) return;
      event.preventDefault();
      hideTimelineTooltip();
      const point = timelinePoint(svg, event);
      const fx = Math.max(0, Math.min(1, (point.x - left) / plotWidth));
      const fy = Math.max(0, Math.min(1, (point.y - top) / plotHeight));
      const factor = Math.exp(event.deltaY * 0.001);
      const anchorX = view.xMin + fx * (view.xMax - view.xMin);
      const anchorY = view.yMax - fy * (view.yMax - view.yMin);
      const next = {
        xMin: anchorX - (anchorX - view.xMin) * factor,
        xMax: anchorX + (view.xMax - anchorX) * factor,
        yMin: anchorY - (anchorY - view.yMin) * factor,
        yMax: anchorY + (view.yMax - anchorY) * factor,
      };
      timelineViews.set(metric, constrainTimelineView(metric, next));
      renderTimeline(metric);
    }, {passive: false});

    svg.addEventListener('pointerdown', event => {
      const view = timelineViews.get(metric);
      if (event.button !== 0 || !view) return;
      event.preventDefault();
      hideTimelineTooltip();
      clearHighlight();
      timelineDrags.set(metric, {
        pointerId: event.pointerId,
        startX: event.clientX,
        startY: event.clientY,
        view: {...view},
      });
      if (svg.setPointerCapture) svg.setPointerCapture(event.pointerId);
    });
    svg.addEventListener('pointermove', event => {
      const drag = timelineDrags.get(metric);
      if (!drag || drag.pointerId !== event.pointerId) return;
      event.preventDefault();
      const rect = svg.getBoundingClientRect();
      const dx = (event.clientX - drag.startX) / rect.width * 640;
      const dy = (event.clientY - drag.startY) / rect.height * 220;
      const xSpan = drag.view.xMax - drag.view.xMin;
      const ySpan = drag.view.yMax - drag.view.yMin;
      const offsetX = dx / plotWidth * xSpan;
      const offsetY = dy / plotHeight * ySpan;
      const next = {
        xMin: drag.view.xMin - offsetX,
        xMax: drag.view.xMax - offsetX,
        yMin: drag.view.yMin + offsetY,
        yMax: drag.view.yMax + offsetY,
      };
      timelineViews.set(metric, constrainTimelineView(metric, next));
      renderTimeline(metric);
    });
    const stopDrag = event => {
      const drag = timelineDrags.get(metric);
      if (!drag || drag.pointerId !== event.pointerId) return;
      timelineDrags.delete(metric);
      if (svg.hasPointerCapture && svg.hasPointerCapture(event.pointerId)) {
        svg.releasePointerCapture(event.pointerId);
      }
    };
    svg.addEventListener('pointerup', stopDrag);
    svg.addEventListener('pointercancel', stopDrag);
    svg.addEventListener('dblclick', () => resetTimeline(metric));
    svg.addEventListener('keydown', event => {
      if (event.key === '0') {
        event.preventDefault();
        resetTimeline(metric);
      }
    });
  };
  Object.keys(metricNames).forEach(bindTimelineNavigation);

  function detailSection(title, entries) {
    const section = element('section', 'detail-section');
    section.append(element('h3', '', title));
    const list = element('dl', 'details-list');
    entries.forEach(([label, value]) => {
      if (value === null || value === undefined || value === '') return;
      list.append(element('dt', '', label), element('dd', '', String(value)));
    });
    section.append(list);
    return section;
  }
  function renderSystemInfo() {
    const container = byId('system-info');
    clearNode(container);
    const machine = currentMachine();
    if (!machine) {
      container.append(element('p', 'empty', 'No machine information recorded'));
      return;
    }
    const cpu = machine.cpu || {};
    const os = machine.os || {};
    const frequency = cpu.frequency;
    const frequencyText = frequency
      ? `Current ${formatOptional(frequency.current_mhz, ' MHz', 0)}; min ${formatOptional(frequency.min_mhz, ' MHz', 0)}; max ${formatOptional(frequency.max_mhz, ' MHz', 0)}`
      : null;
    container.append(detailSection('CPU', [
      ['Model', cpu.model], ['Vendor', cpu.vendor], ['Architecture', cpu.architecture],
      ['Physical cores', cpu.physical_cores], ['Logical CPUs', cpu.logical_cpus],
      ['Frequency', frequencyText], ['Cache', cpu.cache], ['Family', cpu.family],
      ['Model ID', cpu.model_id], ['Stepping', cpu.stepping],
      ['Microcode', cpu.microcode], ['Virtualization', cpu.virtualization],
    ]));
    container.append(detailSection(os.family === 'Linux' ? 'Operating system and Linux kernel' : 'Operating system and kernel', [
      ['OS name', os.name], ['OS version', os.version], ['Full OS name', os.pretty_name],
      ['Architecture', os.architecture], [`${os.kernel_name || 'Kernel'} version`, os.kernel],
      ['Kernel build', os.kernel_version], ['Platform', os.platform], ['Edition', os.edition],
    ]));
    const filesystems = Array.isArray(machine.filesystems) ? machine.filesystems : [];
    const filesystemEntries = filesystems.map(filesystem => [
      filesystem.mountpoint || 'Unknown mountpoint',
      `${filesystem.type || 'unknown'}${filesystem.device ? ` · ${filesystem.device}` : ''} · ${formatBytes(filesystem.total_bytes)} total · ${formatBytes(filesystem.free_bytes)} free`,
    ]);
    if (!filesystemEntries.length) filesystemEntries.push(['Filesystem', 'Unknown']);
    container.append(detailSection('Filesystems', filesystemEntries));
  }
  function renderTools() {
    const body = byId('tools-body');
    clearNode(body);
    const testdata = currentTestdata();
    const tools = testdata && testdata.tools ? testdata.tools : {};
    const entries = Object.entries(tools).sort(([left], [right]) => left.localeCompare(right));
    if (!entries.length) {
      const row = document.createElement('tr');
      const cell = element('td', 'empty', 'No tool information recorded');
      cell.colSpan = 5;
      row.append(cell);
      body.append(row);
      return;
    }
    entries.forEach(([name, information]) => {
      const details = information || {};
      const row = document.createElement('tr');
      const modified = details.mtime_ns ? new Date(details.mtime_ns / 1e6).toLocaleString() : '—';
      [name, details.version || '—', details.path || '—', formatBytes(details.size), modified]
        .forEach(value => row.append(element('td', '', value)));
      body.append(row);
    });
  }
  function renderMachineOptions() {
    clearNode(machineSelect);
    machines.forEach(machine => {
      const option = element('option', '', machine.label || machine.id);
      option.value = machine.id;
      machineSelect.append(option);
    });
    if (machines.length && !machines.some(machine => machine.id === currentMachineId)) {
      currentMachineId = machines[0].id;
    }
    machineSelect.value = currentMachineId;
    machineSelect.disabled = machines.length === 0;
  }
  function renderTestdataOptions() {
    clearNode(testdataSelect);
    const machine = currentMachine();
    const entries = machine && Array.isArray(machine.testdata) ? machine.testdata : [];
    entries.forEach(testdata => {
      const option = element('option', '', testdata.name || testdata.id);
      option.value = testdata.id;
      testdataSelect.append(option);
    });
    if (entries.length && !entries.some(testdata => testdata.id === currentTestdataId)) {
      currentTestdataId = entries[0].id;
    }
    testdataSelect.value = currentTestdataId;
    testdataSelect.disabled = entries.length === 0;
  }
  function renderArchiveOptions() {
    clearNode(select);
    const all = element('option', '', 'All');
    all.value = 'all';
    select.append(all);
    const testdata = currentTestdata();
    const formats = testdata && Array.isArray(testdata.formats) ? testdata.formats : [];
    formats.forEach(format => {
      const option = element('option', '', format);
      option.value = format;
      select.append(option);
    });
    if (currentFormat !== 'all' && !formats.includes(currentFormat)) currentFormat = 'all';
    select.value = currentFormat;
    select.disabled = !testdata;
  }
  function renderContext() {
    timelineViews.clear();
    timelineDomains.clear();
    timelineDrags.clear();
    renderSystemInfo();
    renderTools();
    renderArchiveOptions();
    renderAll();
  }
  function renderTotals() {
    const body = byId('totals-body');
    hideFailure();
    clearNode(body);
    const items = selectedResults();
    if (!items.length) {
      const row = document.createElement('tr');
      const cell = element('td', 'empty', 'No results for this archive type');
      cell.colSpan = 10;
      row.append(cell);
      body.append(row);
      return;
    }
    items.forEach(result => {
      const row = document.createElement('tr');
      if (result.status === 'failed') {
        row.classList.add('failure-row');
        row.dataset.failureReason = result.failureReason || result.detail ||
          'No failure reason was recorded.';
        if (result.commandline) row.dataset.commandline = result.commandline;
        if (result.cwd) row.dataset.cwd = result.cwd;
        bindFailurePopup(row);
      }
      const values = [
        result.operation, result.label, result.tool,
        formatOptional(result.totalCpuSeconds, ' s', 3),
        formatOptional(totalWallSeconds(result), ' s', 3),
        formatOptional(result.averageCpuPercent, ' %', 1),
        formatBytes(result.peakRssBytes),
      ];
      values.forEach(value => row.append(element('td', '', value)));
      for (const [factor, label] of [
        [result.timeFactor, 'zarc total execution time compared with native'],
        [result.ramFactor, 'zarc peak RSS compared with native'],
      ]) {
        const cell = document.createElement('td');
        const value = typeof factor === 'number' && Number.isFinite(factor) ? factor : null;
        cell.textContent = value === null ? '—' : `${value.toFixed(2)}×`;
        cell.setAttribute(
          'aria-label',
          `${label}: ${value === null ? 'not available' : `${value.toFixed(2)} times`}`,
        );
        if (value !== null) {
          cell.className = value <= 1 ? 'comparison-better' : 'comparison-worse';
        }
        row.append(cell);
      }
      row.append(element('td', '', String(result.status || 'unknown').toUpperCase()));
      body.append(row);
    });
  }
  function renderAll() {
    renderBars();
    Object.keys(metricNames).forEach(metric => renderTimeline(metric));
    renderTotals();
    const items = selectedResults();
    const creations = items.filter(result => result.operation === 'create').length;
    const extractions = items.filter(result => result.operation === 'extract').length;
    const testdata = currentTestdata();
    const machine = currentMachine();
    if (testdata && machine) {
      const files = testdata.sourceFiles === null || testdata.sourceFiles === undefined
        ? '' : ` · ${testdata.sourceFiles} files`;
      const folders = testdata.sourceFolders === null || testdata.sourceFolders === undefined
        ? '' : ` · ${testdata.sourceFolders} ${testdata.sourceFolders === 1 ? 'folder' : 'folders'}`;
      const osName = machine.os && machine.os.pretty_name ? machine.os.pretty_name : machine.label;
      runSubtitle.textContent = `${testdata.name || testdata.id} · ${formatBytes(testdata.sourceBytes)} source${files}${folders} · ${osName}`;
      const formatLabel = currentFormat === 'all' ? 'All archive types' : currentFormat;
      summary.textContent = `${testdata.name || testdata.id} · ${formatLabel}: ${creations} creation and ${extractions} extraction results`;
    } else {
      runSubtitle.textContent = 'No benchmark results recorded';
      summary.textContent = 'No benchmark results recorded';
    }
    syncUrl();
  }
  const query = new URLSearchParams(window.location.search);
  const requestedMachine = query.get('machine');
  if (machines.some(machine => machine.id === requestedMachine)) currentMachineId = requestedMachine;
  renderMachineOptions();
  const initialMachine = currentMachine();
  const initialEntries = initialMachine && Array.isArray(initialMachine.testdata) ? initialMachine.testdata : [];
  const requestedTestdata = query.get('testdata');
  if (initialEntries.some(testdata => testdata.id === requestedTestdata)) {
    currentTestdataId = requestedTestdata;
  } else if (!initialEntries.some(testdata => testdata.id === currentTestdataId)) {
    currentTestdataId = initialEntries.length ? initialEntries[0].id : '';
  }
  renderTestdataOptions();
  const requestedFormat = query.get('format');
  const initialTestdata = currentTestdata();
  const initialFormats = initialTestdata && Array.isArray(initialTestdata.formats) ? initialTestdata.formats : [];
  currentFormat = requestedFormat === 'all' || initialFormats.includes(requestedFormat) ? requestedFormat : 'all';
  machineSelect.addEventListener('change', () => {
    currentMachineId = machineSelect.value;
    const machine = currentMachine();
    const entries = machine && Array.isArray(machine.testdata) ? machine.testdata : [];
    const preferred = data.currentTestdataId;
    currentTestdataId = entries.some(testdata => testdata.id === preferred)
      ? preferred : (entries.length ? entries[0].id : '');
    currentFormat = 'all';
    hidden.clear();
    renderTestdataOptions();
    scheduleRender(true);
  });
  testdataSelect.addEventListener('change', () => {
    currentTestdataId = testdataSelect.value;
    currentFormat = 'all';
    hidden.clear();
    scheduleRender(true);
  });
  select.addEventListener('change', () => {
    currentFormat = select.value;
    hidden.clear();
    timelineViews.clear();
    timelineDomains.clear();
    timelineDrags.clear();
    scheduleRender(false);
  });
  renderContext();
  document.documentElement.dataset.renderState = 'ready';
  if ('ResizeObserver' in window) {
    const panelObserver = new ResizeObserver(entries => {
      entries.forEach(entry => {
        const compact = entry.contentRect.width < 480;
        if (entry.target.classList.contains('compact') !== compact) {
          entry.target.classList.toggle('compact', compact);
          scheduleRender(false);
        }
      });
    });
    document.querySelectorAll('.panel').forEach(panel => panelObserver.observe(panel));
  } else {
    window.addEventListener('resize', () => scheduleRender(false));
  }
  }
})();
</script>
</body>
</html>
"""
    return (
        template.replace("__BENCHMARK_DATA__", encoded)
        .replace("__DATA_ENCODING__", encoding)
        .replace("__SCRIPT_HASH__", script_hash)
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


def _resource_total_row(result: Result) -> str:
    cpu_seconds = (
        f"{result.total_cpu_seconds:.3f}"
        if result.total_cpu_seconds is not None
        else "—"
    )
    average_cpu = (
        f"{result.average_cpu_percent:.1f}%"
        if result.average_cpu_percent is not None
        else "—"
    )
    return (
        f"| {result.operation} | {result.archive_format} | {result.tool} "
        f"| {cpu_seconds} | {average_cpu} | {_format_rss(result.peak_rss_bytes)} |"
    )


def markdown_report(
    archive: Path,
    source: Path,
    source_manifest: dict[str, int],
    create_results: list[Result],
    extract_results: list[Result],
    tools: dict[str, str],
    repetitions: int,
    chart_path: Path | None = None,
    web_path: Path | None = None,
    zarc_only: bool = False,
) -> str:
    total_bytes = sum(source_manifest.values())
    lines = [
        "# Archivers benchmarks",
        "",
        f"Run date: {dt.datetime.now().astimezone().isoformat(timespec='seconds')}",
        f"- Host: {platform.platform()}",
        f"- CPU: {platform.processor() or platform.machine()} ({os.cpu_count() or 'unknown'} logical CPUs)",
        f"- Source archive: `{archive}` ({archive.stat().st_size / MIB:.1f} MiB)",
        f"- Extracted tree: `{source}` ({len(source_manifest):,} regular files, {total_bytes / MIB:.1f} MiB)",
        f"- Repetitions per case: {repetitions}",
        "- Validation: every timed extraction is checked after timing against regular-file paths and sizes.",
        "- Timing: wall-clock process time; cache is not dropped. One source tree is reused by creation cases and removed before exports.",
        "- Symlinks and special files are excluded from verification; extraction of archive bytes is timed, verification is not.",
    ]
    if zarc_only:
        lines.append(
            "- Filter: only zarc export/create and import/extraction cases; native tools were excluded and zarc-created archives were used for extraction."
        )
    if chart_path is not None:
        lines.extend(
            [
                "",
                f'<object data="./{chart_path.name}" type="image/svg+xml" aria-label="Interactive archive benchmark charts">',
                f"![Archive size, creation time, extraction time, and RAM charts](./{chart_path.name})",
                "</object>",
                "",
                f"[Open the interactive chart directly](./{chart_path.name}). Hover over or focus a bar to highlight the same operation and archive format across archivers.",
            ]
        )
    if web_path is not None:
        lines.extend(
            [
                "",
                f"[Open the interactive web report](./{web_path.name}) to select an archive type and inspect size, timing, CPU, and RAM charts.",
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
        "openssl": ["version"],
    }
    for name in version_specs:
        if zarc_only and name != "zarc":
            continue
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
            "## Resource totals",
            "",
            "| Operation | Format | Tool | CPU total (s) | Avg CPU (%) | Max RSS |",
            "|---|---|---|---:|---:|---:|",
        ]
    )
    lines.extend(
        _resource_total_row(result) for result in create_results + extract_results
    )
    lines.extend(
        [
            "",
            "## Notes",
            "",
            (
                "- RAR creation uses `zarc export` and `zarc create`; native RAR creation and extraction are skipped, and the zarc-created RAR is the extraction input."
                if zarc_only
                else "- RAR creation is timed with native `rar`, `zarc export`, and `zarc create`; only the native RAR output is extracted, using unrar when present or rar's own `x` command otherwise."
            ),
            "- Every selected foreign output format is measured through `zarc export --existing overwrite` from the source ZAR and through direct `zarc create` from the extracted tree; Windows export adds `--collision rename`. Creation cases cover ZIP, 7z, TAR, TAR.GZ, TAR.XZ, and RAR in that order. Direct-create outputs are deleted before extraction, and exports run after source-tree cleanup. TGZ and TXZ aliases are not benchmarked separately.",
            "- Compression levels match native benchmark settings where comparable: ZIP 6, 7z 5, RAR -m3 (zarc level 6), and TAR.GZ/TAR.XZ 6. TAR is uncompressed; ZAR uses ZAR defaults.",
            (
                "- Extraction rows use only `zarc`'s importer; native extractors are excluded."
                if zarc_only
                else "- Extraction rows compare each selected format's native extractor and `zarc`'s importer. RAR uses unrar when present; otherwise rar's own `x` command."
            ),
            (
                "- `(zarc create)` identifies the zarc-created extraction input; exports are not extraction inputs. The Tool column identifies the extractor."
                if zarc_only
                else "- Extraction input names are plain because only native-tool outputs are extracted; direct-create and export outputs are deleted without extraction. The Tool column identifies the extractor."
            ),
            "- Max RSS is the maximum sampled resident set size of each archiver process tree, and the maximum across repetitions. RAM charts average samples into 100 ms buckets across repetitions. Short operations may have no samples and show —.",
            "- CPU totals sum user and system CPU seconds across each process tree and all repetitions. Average CPU percentage is total CPU seconds divided by summed wall-clock seconds times 100, so multicore results can exceed 100%.",
            "- A failed native creation (or zarc creation in zarc-only mode) prevents extraction tests for that format; error details are retained with the result.",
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


def write_benchmark_reports(
    report: Path,
    archive: Path,
    source: Path,
    source_manifest: dict[str, int],
    create_results: list[Result],
    extract_results: list[Result],
    tools: dict[str, str],
    repetitions: int,
    *,
    formats: Collection[str] | None = None,
    zarc_only: bool = False,
    archive_sha256: str | None = None,
    machine_paths: Sequence[Path] | None = None,
    source_folders: int | None = None,
    encrypted: bool = False,
) -> tuple[Path, Path, Path]:
    """Write Markdown/SVG and merge the fixed-name interactive HTML report."""
    md_path = MD_REPORT_PATH
    chart_path = md_path.with_suffix(".svg")
    web_path = report
    report.parent.mkdir(parents=True, exist_ok=True)
    machine = machine_information([*(machine_paths or ()), archive, report.parent])
    if source_folders is None and source.is_dir():
        source_folders = count_folders(source)
    testdata = testdata_information(
        archive,
        source_manifest,
        archive_sha256,
        source_folders=source_folders,
        encrypted=encrypted,
    )
    tool_information = used_tool_information(
        tools, formats, zarc_only=zarc_only, encrypted=encrypted
    )
    web_path.write_text(
        interactive_web_report(
            create_results,
            extract_results,
            sum(source_manifest.values()),
            output_path=web_path,
            machine=machine,
            testdata=testdata,
            tools=tool_information,
        ),
        encoding="utf-8",
    )
    # md_path.write_text(
    #    markdown_report(
    #        archive,
    #        source,
    #        source_manifest,
    #        create_results,
    #        extract_results,
    #        tools,
    #        repetitions,
    #        chart_path=chart_path,
    #        web_path=web_path,
    #        zarc_only=zarc_only,
    #    ),
    #    encoding="utf-8",
    # )
    # chart_path.write_text(
    #    svg_chart(create_results, extract_results, sum(source_manifest.values())),
    #    encoding="utf-8",
    # )
    return web_path, md_path, chart_path


def _benchmark_extract_root(extract_base: Path | None) -> Path:
    root = extract_base if extract_base is not None else Path.cwd() / "tmp"
    root.mkdir(parents=True, exist_ok=True)
    return root


def benchmark_temporary_directory(
    extract_base: Path | None = None,
) -> tempfile.TemporaryDirectory[str]:
    """Create a benchmark-specific directory below the selected extract base."""
    root = _benchmark_extract_root(extract_base)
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
    zarc_only: bool = False,
    encrypted: bool = False,
    include_encrypted: bool = False,
    commandline: str | None = None,
    result_collection: Path | None = None,
) -> int:
    if include_encrypted:
        selected = normalize_formats(formats)
        require_benchmark_tools(
            locate_tools(zarc), selected, zarc_only=zarc_only, encrypted=True
        )
        options = {
            "timeout": timeout,
            "formats": formats,
            "keep_cache": keep_cache,
            "cache_base": cache_base,
            "extract_base": extract_base,
            "export_base": export_base,
            "zarc_only": zarc_only,
            "commandline": commandline,
            "result_collection": result_collection,
        }
        plain_status = benchmark(
            archive, zarc, report, repetitions, encrypted=False, **options
        )
        encrypted_status = benchmark(
            archive, zarc, report, repetitions, encrypted=True, **options
        )
        return plain_status | encrypted_status
    if timeout <= 0:
        raise ValueError("timeout must be greater than zero")
    selected_formats = normalize_formats(formats)
    tools = locate_tools(zarc)
    require_benchmark_tools(
        tools, selected_formats, zarc_only=zarc_only, encrypted=encrypted
    )
    if not archive.is_file():
        raise FileNotFoundError(f"source ZAR does not exist: {archive}")

    extract_root = _benchmark_extract_root(extract_base)
    case_sensitive = filesystem_is_case_sensitive(extract_root)
    force_overwrite = not case_sensitive
    sensitivity = "sensitive" if case_sensitive else "insensitive"
    print(
        f"Extraction filesystem is case-{sensitivity}: {extract_root}",
        file=sys.stderr,
        flush=True,
    )
    if force_overwrite:
        print(
            "Case-insensitive filesystem detected; forcing extraction overwrites.",
            file=sys.stderr,
            flush=True,
        )

    cache = ResultCache.create(
        archive,
        repetitions,
        timeout,
        tools,
        formats=selected_formats,
        cache_base=cache_base,
        export_base=export_base,
        zarc_only=zarc_only,
        encrypted=encrypted,
        case_sensitive=case_sensitive,
        commandline=commandline or shlex.join([sys.executable, *sys.argv]),
    )

    def record(results: list[Result], result: Result) -> None:
        cache.store(result)
        results.append(result)

    def load_cached(result: Result) -> Result | None:
        cached = cache.load(result)
        if cached is not None and not should_skip_cached_result(cached):
            print(
                f"  cached case failed: {cache.identity(result)}; rerunning",
                file=sys.stderr,
                flush=True,
            )
            return None
        if cached is not None:
            print(
                f"  cache hit: {cache.identity(result)} ({cached.status}); skipping test",
                file=sys.stderr,
                flush=True,
            )
        return cached

    create_results: list[Result] = []
    extract_results: list[Result] = []
    with (
        _record_benchmark_failure(cache),
        benchmark_temporary_directory(extract_base) as temporary,
    ):
        work = Path(temporary)
        password = random_secrets.token_urlsafe(24) if encrypted else ""
        redactions = (password,) if password else ()
        certificate = work / "benchmark-cert.pem"
        private_key = work / "benchmark-key.pem"

        def case_format(fmt: str) -> str:
            return f"{fmt} (encrypted)" if encrypted else fmt

        specs = {
            (fmt, tool_name): (command_format, required)
            for fmt, tool_name, command_format, required in creation_specs(
                selected_formats, zarc_only=zarc_only
            )
        }

        def run_creation(
            fmt: str,
            tool_name: str,
            *,
            phase: str,
            index: int,
            total: int,
            archive_needed: bool,
        ) -> tuple[Result, Path | None, bool]:
            """Run one creation case and report whether its output is usable."""
            command_format, required = specs[(fmt, tool_name)]
            result = Result("create", case_format(fmt), tool_name)
            if encrypted and command_format in TAR_FORMATS:
                required = [*required, "openssl"]
            missing = [name for name in required if name not in tools]
            if missing:
                result.status = "skipped"
                result.detail = "missing: " + ", ".join(missing)
                record(create_results, result)
                report_progress(
                    phase, index, total, f"{fmt}/{tool_name}: SKIPPED ({result.detail})"
                )
                return result, None, False

            creator_filename = (
                "native"
                if tool_name.startswith("native:")
                else safe_path_component(tool_name)
            )
            mode_prefix = "encrypted-" if encrypted else ""
            cms_suffix = ".cms" if encrypted and command_format in TAR_FORMATS else ""
            output = cache.archive(
                f"{mode_prefix}source-{creator_filename}.{command_format}{cms_suffix}"
            )
            zarc_export = tool_name == "zarc export"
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
                usable = cached.status == "ok" and archive_needed and archive_valid
                if cached.status != "ok" or not archive_needed or archive_valid:
                    create_results.append(cached)
                    report_progress(
                        phase,
                        index,
                        total,
                        f"{fmt}/{tool_name}: CACHED ({cached.status})",
                    )
                    return cached, output, usable
                print(
                    f"  cached archive for {fmt}/{tool_name} is missing or has the wrong size; rerunning",
                    file=sys.stderr,
                    flush=True,
                )

            report_progress(
                phase,
                index,
                total,
                f"{fmt} with {tool_name} ({repetitions} iteration{'s' if repetitions != 1 else ''})",
            )
            try:
                if encrypted and command_format in TAR_FORMATS:
                    ensure_certificate(tools, certificate, private_key, timeout=timeout)
                for iteration in range(repetitions):
                    report_progress(
                        phase,
                        index,
                        total,
                        f"{fmt}/{tool_name} iteration {iteration + 1}/{repetitions}: running",
                    )
                    # Export exercises its overwrite policy; other creators need a clean path.
                    if not zarc_export:
                        output.unlink(missing_ok=True)
                    temporary_files = (
                        [work / f"plain-{output.name.removesuffix('.cms')}"]
                        if encrypted and command_format in TAR_FORMATS
                        else []
                    )
                    try:
                        invocations = creation_commands(
                            command_format,
                            output,
                            source,
                            tools,
                            creator=(
                                tool_name if tool_name.startswith("zarc") else "native"
                            ),
                            source_archive=archive,
                            encrypted=encrypted,
                            password=password,
                            certificate=certificate,
                            private_key=private_key,
                            temporary_directory=work,
                        )
                        _set_command_sequence(result, invocations, redactions)
                        print_invocations(invocations, redactions)
                        iteration_memory: list[MonitorSample | tuple[float, int]] = []
                        iteration_totals = ProcessTotals()
                        elapsed, peak_rss_bytes = run_invocations(
                            invocations,
                            timeout=timeout,
                            task=f"creating {case_format(fmt)} with {tool_name} ({iteration + 1}/{repetitions})",
                            memory_samples=iteration_memory,
                            resource_totals=iteration_totals,
                            redactions=redactions,
                        )
                    finally:
                        for path in temporary_files:
                            path.unlink(missing_ok=True)
                    result.seconds.append(elapsed)
                    _record_memory(
                        result,
                        iteration,
                        peak_rss_bytes,
                        iteration_memory,
                        iteration_totals,
                    )
                    report_progress(
                        phase,
                        index,
                        total,
                        f"{fmt}/{tool_name} iteration {iteration + 1}: {elapsed:.3f} s",
                    )
                result.status = "ok"
                result.archive_bytes = output.stat().st_size
            except (
                OSError,
                RuntimeError,
                ValueError,
                subprocess.TimeoutExpired,
            ) as error:
                _discard_archive(cache, output)
                result.status = "failed"
                result.detail = redact_text(str(error), redactions)
            record(create_results, result)
            summary = result.status.upper()
            if result.median is not None:
                summary += f", median {result.median:.3f} s"
                if result.archive_bytes is not None:
                    summary += f", archive {result.archive_bytes / MIB:.1f} MiB"
            if result.detail:
                summary += f": {result.detail.splitlines()[0]}"
            report_progress(phase, index, total, f"{fmt}/{tool_name} result: {summary}")
            return result, output, result.status == "ok"

        def extraction_result(
            fmt: str,
            creator: str,
            label: str,
            input_archive: Path | None = None,
        ) -> Result:
            """Build an extraction identity without requiring its input archive."""
            result_format = (
                fmt
                if creator.startswith("native:") or fmt == "zar"
                else f"{fmt} ({creator})"
            )
            return Result(
                "extract",
                case_format(result_format),
                label,
                archive_bytes=(
                    input_archive.stat().st_size if input_archive is not None else None
                ),
            )

        def run_extraction(
            fmt: str,
            creator: str,
            input_archive: Path,
            executable: str,
            label: str,
            *,
            index: int,
            total: int,
        ) -> None:
            """Run and verify one extraction case, then remove its output tree."""
            result = extraction_result(fmt, creator, label, input_archive)
            if encrypted and fmt == "rar" and label == "zarc" and os.name != "posix":
                result.status = "skipped"
                result.detail = (
                    "zarc RAR source-password prompts require a POSIX terminal"
                )
                record(extract_results, result)
                report_progress(
                    "extract", index, total, f"{fmt}/{label}: SKIPPED ({result.detail})"
                )
                return
            cached = load_cached(result)
            if cached is not None:
                extract_results.append(cached)
                report_progress(
                    "extract",
                    index,
                    total,
                    f"{fmt}/{label}: CACHED ({cached.status})",
                )
                return
            report_progress(
                "extract",
                index,
                total,
                f"{fmt} with {label} ({repetitions} iteration{'s' if repetitions != 1 else ''})",
            )
            try:
                for iteration in range(repetitions):
                    report_progress(
                        "extract",
                        index,
                        total,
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
                    temporary_files: list[Path] = []
                    try:
                        shutil.rmtree(destination, ignore_errors=True)
                        destination.mkdir(parents=True)
                        require_disk_space(
                            destination,
                            sum(expected.values()) + DISK_SPACE_MARGIN_BYTES,
                            f"{fmt}/{label} extraction",
                        )
                        invocations, temporary_files = extraction_commands_for_tool(
                            fmt,
                            label,
                            executable,
                            input_archive,
                            destination,
                            tools,
                            encrypted=encrypted,
                            password=password,
                            force_overwrite=force_overwrite,
                            certificate=certificate,
                            private_key=private_key,
                            temporary_directory=work,
                        )
                        _set_command_sequence(result, invocations, redactions)
                        print_invocations(invocations, redactions)
                        task = f"extracting {case_format(fmt)} with {label} ({iteration + 1}/{repetitions})"
                        iteration_memory: list[MonitorSample | tuple[float, int]] = []
                        iteration_totals = ProcessTotals()
                        special_7z = fmt == "7z" and label == "7z"
                        elapsed, peak_rss_bytes = run_invocations(
                            invocations,
                            timeout=timeout,
                            task=task,
                            memory_samples=iteration_memory,
                            resource_totals=iteration_totals,
                            redactions=redactions,
                            runner=run_7z_extract if special_7z else run,
                            expected_link_warnings=(
                                expected_link_warnings if special_7z else None
                            ),
                        )
                        result.seconds.append(elapsed)
                        _record_memory(
                            result,
                            iteration,
                            peak_rss_bytes,
                            iteration_memory,
                            iteration_totals,
                        )
                        verify_tree(
                            source_root(destination),
                            expected,
                            progress_task=f"verifying {fmt}/{label}",
                        )
                        report_progress(
                            "extract",
                            index,
                            total,
                            f"{fmt}/{label} iteration {iteration + 1}: {elapsed:.3f} s; verified",
                        )
                    finally:
                        for path in temporary_files:
                            path.unlink(missing_ok=True)
                        if destination.exists():
                            shutil.rmtree(destination)
                result.status = "ok"
            except (
                OSError,
                RuntimeError,
                subprocess.TimeoutExpired,
                ValueError,
            ) as error:
                result.status = "failed"
                result.detail = redact_text(str(error), redactions)
            record(extract_results, result)
            summary = result.status.upper()
            if result.median is not None:
                summary += f", median {result.median:.3f} s"
            if result.detail:
                summary += f": {result.detail.splitlines()[0]}"
            report_progress("extract", index, total, f"{fmt}/{label} result: {summary}")

        # Extract the testdata ZAR first. One tree is retained for all creation
        # cases; additional measured repetitions are verified and removed at once.
        source_extract = work / "source"
        source_result = Result(
            "extract", case_format("zar"), "zarc", archive_bytes=archive.stat().st_size
        )
        source_case_enabled = "zar" in selected_formats
        cached_source = load_cached(source_result) if source_case_enabled else None
        if cached_source is not None:
            extract_results.append(cached_source)
        measure_source = source_case_enabled and cached_source is None
        source_iterations = repetitions if measure_source else 1
        expected: dict[str, int] = {}
        expected_folders = 0
        expected_link_warnings = 0
        source = source_extract
        try:
            for iteration in range(source_iterations):
                destination = (
                    source_extract
                    if iteration == 0
                    else work / f"source-extract-{iteration}"
                )
                destination.mkdir()
                try:
                    report_progress(
                        "extract-zar",
                        iteration + 1,
                        source_iterations,
                        f"extract source ZAR: {archive.name}",
                    )
                    command, cwd = extraction_command(
                        "zar",
                        archive,
                        destination,
                        tools,
                        force_overwrite=force_overwrite,
                    )
                    if measure_source:
                        _set_command(source_result, command, cwd)
                    print("Run command:", " ".join(command), flush=True)
                    start = time.perf_counter()
                    iteration_memory: list[MonitorSample | tuple[float, int]] = []
                    iteration_totals = ProcessTotals()
                    peak_rss_bytes = run(
                        command,
                        cwd=cwd,
                        timeout=timeout,
                        task=f"extracting source archive {archive.name} ({iteration + 1}/{source_iterations})",
                        memory_samples=iteration_memory if measure_source else None,
                        resource_totals=iteration_totals if measure_source else None,
                    )
                    elapsed = time.perf_counter() - start
                    if iteration == 0:
                        source = source_root(destination)
                        expected, expected_folders = manifest_and_folders(
                            source, progress_task="building source manifest"
                        )
                        expected_link_warnings = count_symlinks(source)
                        if not expected:
                            raise RuntimeError("source ZAR extracted no regular files")
                        print(
                            f"  source ready: {len(expected):,} regular files, "
                            f"{expected_folders:,} folders, "
                            f"{sum(expected.values()) / MIB:.1f} MiB, "
                            f"{expected_link_warnings:,} symlinks",
                            file=sys.stderr,
                            flush=True,
                        )
                    else:
                        verify_tree(
                            source_root(destination),
                            expected,
                            progress_task="verifying source ZAR repetition",
                        )
                    if measure_source:
                        source_result.seconds.append(elapsed)
                        _record_memory(
                            source_result,
                            iteration,
                            peak_rss_bytes,
                            iteration_memory,
                            iteration_totals,
                        )
                finally:
                    if iteration != 0 and destination.exists():
                        shutil.rmtree(destination)
        except (OSError, RuntimeError, ValueError, subprocess.TimeoutExpired) as error:
            if measure_source:
                source_result.status = "failed"
                source_result.detail = str(error)
                record(extract_results, source_result)
            raise
        if measure_source:
            source_result.status = "ok"
            record(extract_results, source_result)
        if measure_source:
            source_status = source_result.status
        elif cached_source is not None:
            source_status = cached_source.status
        else:
            source_status = "setup only"
        report_progress(
            "extract-zar",
            source_iterations,
            source_iterations,
            f"source ZAR: {source_status.upper()}",
        )

        # ZAR creation follows the testdata extraction and is deleted immediately.
        if "zar" in selected_formats:
            _, output, _ = run_creation(
                "zar",
                "zarc create",
                phase="create-zar",
                index=1,
                total=1,
                archive_needed=False,
            )
            if output is not None:
                _discard_archive(cache, output)

        foreign_formats = [fmt for fmt in selected_formats if fmt != "zar"]
        total_extractions = sum(
            len(extraction_tools(fmt, tools, zarc_only=zarc_only))
            for fmt in foreign_formats
        )
        extraction_index = 0
        creations_per_format = 1 if zarc_only else 2
        for format_index, fmt in enumerate(foreign_formats):
            native_tool = next(
                (
                    tool_name
                    for (current_fmt, tool_name) in specs
                    if current_fmt == fmt and tool_name.startswith("native:")
                ),
                None,
            )
            creator = "zarc create" if zarc_only else native_tool or "native"
            extractions: list[tuple[str, str, Result, Result | None, bool]] = []
            input_needed = False
            for executable, label in extraction_tools(fmt, tools, zarc_only=zarc_only):
                result = extraction_result(fmt, creator, label)
                special_skip = (
                    encrypted
                    and fmt == "rar"
                    and label == "zarc"
                    and os.name != "posix"
                )
                cached = None if special_skip else load_cached(result)
                if cached is None and not special_skip:
                    input_needed = True
                extractions.append((executable, label, result, cached, special_skip))

            native_path: Path | None = None
            native_ready = False
            if not zarc_only and native_tool is not None:
                _, native_path, native_ready = run_creation(
                    fmt,
                    native_tool,
                    phase="create",
                    index=format_index * creations_per_format + 1,
                    total=len(foreign_formats) * creations_per_format,
                    archive_needed=input_needed,
                )

            # In the full suite this output is deleted before either extractor runs.
            # In zarc-only mode it is the sole available extraction input instead.
            _, zarc_path, zarc_ready = run_creation(
                fmt,
                "zarc create",
                phase="create",
                index=format_index * creations_per_format + creations_per_format,
                total=len(foreign_formats) * creations_per_format,
                archive_needed=zarc_only and input_needed,
            )
            if not zarc_only and zarc_path is not None:
                _discard_archive(cache, zarc_path)

            input_archive = zarc_path if zarc_only else native_path
            input_ready = zarc_ready if zarc_only else native_ready
            for executable, label, result, cached, special_skip in extractions:
                extraction_index += 1
                if special_skip:
                    result.status = "skipped"
                    result.detail = (
                        "zarc RAR source-password prompts require a POSIX terminal"
                    )
                    record(extract_results, result)
                    report_progress(
                        "extract",
                        extraction_index,
                        total_extractions,
                        f"{fmt}/{label}: SKIPPED ({result.detail})",
                    )
                    continue
                if cached is not None:
                    extract_results.append(cached)
                    report_progress(
                        "extract",
                        extraction_index,
                        total_extractions,
                        f"{fmt}/{label}: CACHED ({cached.status})",
                    )
                    continue
                if input_archive is not None and input_ready:
                    run_extraction(
                        fmt,
                        creator,
                        input_archive,
                        executable,
                        label,
                        index=extraction_index,
                        total=total_extractions,
                    )
            if input_archive is not None:
                _discard_archive(cache, input_archive)

        # No extracted source tree survives the per-format comparison phase.
        shutil.rmtree(source_extract)
        report_progress("cleanup", 1, 1, "removed all extracted source files")

        # Exports are a separate final phase and never become extraction inputs.
        for export_index, fmt in enumerate(foreign_formats, start=1):
            _, output, _ = run_creation(
                fmt,
                "zarc export",
                phase="export",
                index=export_index,
                total=len(foreign_formats),
                archive_needed=False,
            )
            if output is not None:
                _discard_archive(cache, output)

        report_progress("report", 1, 1, f"write interactive web report to {report}")
        web_path, md_path, chart_path = write_benchmark_reports(
            report,
            archive,
            source,
            expected,
            create_results,
            extract_results,
            tools,
            repetitions,
            formats=selected_formats,
            zarc_only=zarc_only,
            archive_sha256=cache.archive_sha256,
            machine_paths=(archive, report.parent, cache.root, cache.archives, work),
            source_folders=expected_folders,
            encrypted=encrypted,
        )
        failure_reason = "\n".join(
            f"{cache.identity(result)}: {result.detail or 'No failure reason recorded.'}"
            for result in create_results + extract_results
            if result.status == "failed"
        )
        cache.store_run("failed" if failure_reason else "ok", failure_reason)
        if result_collection is not None:
            collect_benchmark_results(cache, result_collection)
        finish_result_cache(cache, keep=keep_cache, failed=bool(failure_reason))
        print(f"Web report written to {web_path}", flush=True)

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
    arguments = list(sys.argv[1:] if argv is None else argv)
    invocation = shlex.join([sys.executable, sys.argv[0], *arguments])
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument(
        "--archives",
        type=Path,
        nargs="+",
        default=DEFAULT_ARCHIVES,
        metavar="ZAR",
        help=(
            "source ZAR archives (default: "
            + ", ".join(f"{name}.zar" for name in DEFAULT_ARCHIVE_NAMES)
            + ")"
        ),
    )
    parser.add_argument(
        "--zarc",
        help="zarc executable (default: repository target/release, target/debug, then PATH)",
    )
    parser.add_argument(
        "--report",
        type=Path,
        default=DEFAULT_REPORT,
        help="interactive HTML report path",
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
        "--zarc-only",
        action="store_true",
        help=(
            "benchmark only zarc export/create and import/extraction cases; "
            "native tools are excluded and zarc-created archives are extraction inputs"
        ),
    )
    parser.add_argument(
        "--cache-base",
        "--cache-dir",
        dest="cache_base",
        type=Path,
        metavar="PATH",
        help=(
            "base directory for .benchmark_archivers2 "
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
            "parent directory for generated native and zarc archives "
            "(default: the result cache's archives directory)"
        ),
    )
    parser.add_argument(
        "--keep-cache",
        action="store_true",
        help=(
            "keep result JSON after the run (generated archives are always "
            "deleted after use; failures retain JSON by default)"
        ),
    )
    parser.add_argument(
        "--check-tools",
        action="store_true",
        help="only check required utilities, print any missing tools, and stop",
    )
    args = parser.parse_args(arguments)
    if args.iterations < 1:
        parser.error("--iterations must be at least 1")
    if args.timeout <= 0:
        parser.error("--timeout must be greater than zero")
    try:
        selected_formats = normalize_formats(args.formats)
    except ValueError as error:
        parser.error(str(error))
    tools = locate_tools(args.zarc)
    absent = missing_tools(
        tools, selected_formats, zarc_only=args.zarc_only, encrypted=True
    )
    print("Benchmark tool preflight:", flush=True)
    required = required_tools(
        selected_formats, zarc_only=args.zarc_only, encrypted=True
    )
    for name in ("zarc", "zip", "unzip", "7z", "tar", "rar", "unrar", "openssl"):
        if name == "unrar":
            if "rar" not in selected_formats or args.zarc_only:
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
        started = time.monotonic()
        rc = 0
        with tempfile.TemporaryDirectory(prefix="zar-benchmark-results-") as temporary:
            collection = Path(temporary) / "benchmark-results"
            collection.mkdir()
            for archive in args.archives:
                print(f"Benchmark archive: {archive}", flush=True)
                rc |= benchmark(
                    archive.resolve(),
                    args.zarc,
                    args.report.resolve(),
                    args.iterations,
                    timeout=args.timeout,
                    formats=selected_formats,
                    zarc_only=args.zarc_only,
                    include_encrypted=True,
                    keep_cache=args.keep_cache,
                    cache_base=(
                        args.cache_base.resolve()
                        if args.cache_base is not None
                        else None
                    ),
                    extract_base=(
                        args.extract_base.resolve()
                        if args.extract_base is not None
                        else None
                    ),
                    export_base=(
                        args.export_base.resolve()
                        if args.export_base is not None
                        else None
                    ),
                    commandline=invocation,
                    result_collection=collection,
                )
            pack_benchmark_results(collection, tools["zarc"], timeout=args.timeout)
        elapsed = time.monotonic() - started
        print(f"Benchmark finished after (rc={rc}): {elapsed:.2f} seconds", flush=True)
        return rc
    except (OSError, RuntimeError, ValueError, subprocess.TimeoutExpired) as error:
        print(f"benchmark failed: {error}", file=sys.stderr, flush=True)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
