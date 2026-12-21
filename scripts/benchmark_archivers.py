"""Benchmark archivers with Linux 4.0.1 and precompiled Linux 6.18.67 ZAR datasets.

Every format is measured with a hot file cache (the source tree is read once
beforehand) and, when running with root/administrator rights, with a cold cache
(dropped before each measured operation).
"""

from __future__ import annotations

import argparse
import concurrent.futures
import datetime as dt
import hashlib
import html
import json
import math
import os
import platform
import plistlib
import re
import secrets
import shutil
import subprocess
import sys
import tempfile
import threading
import time
import urllib.error
import urllib.request
import zipfile
from collections import deque
from collections.abc import Callable, Iterator
from contextlib import contextmanager
from dataclasses import asdict, dataclass
from os.path import relpath
from pathlib import Path
from urllib.parse import quote

import scandir_rs

if os.name == "posix":
    import fcntl
    import pty
    import select
    import termios

import psutil


def find_repository_root(script_path: Path) -> Path:
    for candidate in script_path.resolve().parents:
        if (candidate / "Cargo.toml").is_file():
            return candidate
    raise RuntimeError(
        f"Could not find Cargo.toml above benchmark script: {script_path}"
    )


ROOT = find_repository_root(Path(__file__))
TESTDATA = ROOT / "testdata"
TESTRESULTS = ROOT / "testresults"
DATASET_DIR = TESTRESULTS / "datasets"
EXTRACTION_DIR = TESTRESULTS / "extracted"
SOURCE_NAME = "linux-4.0.1"
ARCHIVE_DIR = TESTRESULTS / "benchmark-archives"
BENCHMARK_CACHE_DIR = ROOT / ".benchmark_cache"
OS_TAG = {"linux": "linux", "win32": "windows", "darwin": "macos"}.get(
    sys.platform, re.sub(r"\W+", "-", sys.platform)
)
_ARCH_ALIASES = {
    "amd64": "x86_64",
    "x64": "x86_64",
    "aarch64": "arm64",
    "i686": "x86",
    "i386": "x86",
}
ARCH_TAG = _ARCH_ALIASES.get(
    platform.machine().casefold(),
    re.sub(r"\W+", "-", platform.machine().casefold()) or "unknown",
)
BENCHMARKS_DIR = ROOT / "doc" / "benchmarks"
REPORT_PATH = BENCHMARKS_DIR / f"benchmark-report-{OS_TAG}-{ARCH_TAG}.md"
CHART_PATH = BENCHMARKS_DIR / f"benchmark-charts-{OS_TAG}-{ARCH_TAG}.svg"
BENCHMARK_RUN_DELAY_SECONDS = 1
PROGRESS_INTERVAL_SECONDS = 5
RESOURCE_SAMPLE_INTERVAL_SECONDS = 0.5
PARTIAL_FILES = (
    "fs/btrfs/check-integrity.c",
    "lib/xz/xz_dec_test.c",
    "tools/perf/util/build-id.h",
)
KERNEL_NAME = "linux-6.18.67-built"
DATASET_URL = "https://media.githubusercontent.com/media/brmmm3/zar-rs/master/testdata"
KERNEL_PARTIAL_FILES = ("Makefile", "COPYING", "kernel/sched/core.c")
DUPLICATES_PARTIAL_FILES = (
    "duplicates/128x128/actions/address-book-new.png",
    "duplicates/128x128/places/folder.png",
    "icons/128x128/actions/address-book-new.png",
)
ICONS_PARTIAL_FILES = (
    "128x128/actions/address-book-new.png",
    "128x128/places/folder.png",
    "16x16/actions/address-book-new.png",
)
SMALL_ARCHIVE_PARTIAL_FILES = ("COPYING", "Makefile", "init/main.c")
DATASET_PARTIAL_FILES = {
    "small_archive": SMALL_ARCHIVE_PARTIAL_FILES,
    "icons": ICONS_PARTIAL_FILES,
    "duplicates": DUPLICATES_PARTIAL_FILES,
    SOURCE_NAME: PARTIAL_FILES,
    KERNEL_NAME: KERNEL_PARTIAL_FILES,
}
DATASETS = tuple(DATASET_PARTIAL_FILES.items())
ARCHIVERS = ("zarlib", "zip", "7z", "7z-zstd", "rar", "tar", "tar.gz")
DATASET_DESCRIPTIONS = {
    "small_archive": "small Linux source tree from a ZAR archive",
    "icons": "icon collection from a ZAR archive",
    "duplicates": "duplicate icon tree from a ZAR archive",
    SOURCE_NAME: "Linux 4.0.1 source tree from a ZAR archive",
    KERNEL_NAME: "precompiled Linux 6.18.67 kernel tree from a ZAR archive",
}
ENCRYPTED_PASSWORD = secrets.token_urlsafe(24)
PROMPT_RE = re.compile(rb"(?im)^[^\r\n]*(?:password|passphrase)[^\r\n]*:\s*$")
RAMMAP_URL = "https://download.sysinternals.com/files/RAMMap.zip"
TOOLS_DIR = TESTDATA / "tools"
COLLISION_SUFFIX_RE = re.compile(r" \(\d+\)(?=\.[^.]+$|$)")


@dataclass(frozen=True)
class StorageInfo:
    location: str
    media_type: str
    model: str
    device: str


@dataclass(frozen=True)
class BenchmarkHardware:
    operating_system: str
    cpu_model: str
    storage: tuple[StorageInfo, ...]


def _hardware_command_output(command: list[str], timeout: float = 10.0) -> bytes | None:
    try:
        result = subprocess.run(
            command,
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
            check=False,
            timeout=timeout,
        )
    except (OSError, subprocess.TimeoutExpired):
        return None
    if result.returncode != 0 or not result.stdout.strip():
        return None
    return result.stdout


def _cpu_model() -> str:
    if sys.platform.startswith("linux"):
        try:
            lines = (
                Path("/proc/cpuinfo")
                .read_text(encoding="utf-8", errors="replace")
                .splitlines()
            )
        except OSError:
            lines = []
        for key in ("model name", "hardware", "processor"):
            for line in lines:
                field, separator, value = line.partition(":")
                if separator and field.strip().casefold() == key:
                    value = value.strip()
                    if value and not value.isdecimal():
                        return value

    elif sys.platform == "win32":
        powershell = shutil.which("powershell.exe") or shutil.which("pwsh")
        if powershell:
            output = _hardware_command_output(
                [
                    powershell,
                    "-NoProfile",
                    "-NonInteractive",
                    "-Command",
                    (
                        "(Get-CimInstance Win32_Processor | "
                        "Select-Object -First 1 -ExpandProperty Name)"
                    ),
                ]
            )
            if output:
                return output.decode("utf-8", errors="replace").strip()

    elif sys.platform == "darwin":
        sysctl = shutil.which("sysctl")
        if sysctl:
            output = _hardware_command_output(
                [sysctl, "-n", "machdep.cpu.brand_string"]
            )
            if output:
                return output.decode("utf-8", errors="replace").strip()
        system_profiler = shutil.which("system_profiler")
        if system_profiler:
            output = _hardware_command_output(
                [system_profiler, "SPHardwareDataType", "-json"], timeout=20.0
            )
            if output:
                try:
                    hardware = json.loads(output)
                except json.JSONDecodeError:
                    hardware = {}
                for item in hardware.get("SPHardwareDataType", []):
                    for key in ("chip_type", "cpu_type", "processor_name"):
                        value = item.get(key)
                        if isinstance(value, str) and value.strip():
                            return value.strip()

    processor = platform.processor().strip()
    if processor and processor.casefold() not in {
        "unknown",
        platform.machine().casefold(),
    }:
        return processor
    return "Not reported by operating system"


def _linux_backing_devices(block: Path) -> list[Path]:
    pending = [block]
    visited: set[Path] = set()
    devices: set[Path] = set()
    while pending:
        block = pending.pop()
        try:
            block = block.resolve(strict=True)
        except OSError:
            devices.add(block)
            continue
        if (block / "partition").is_file():
            block = block.parent
        if block in visited:
            continue
        visited.add(block)
        try:
            slaves = list((block / "slaves").iterdir())
        except OSError:
            slaves = []
        if slaves:
            pending.extend(slaves)
        else:
            devices.add(block)
    return sorted(devices or {block}, key=lambda device: str(device))


def _linux_storage_info(location: str, path: Path) -> StorageInfo:
    try:
        candidate = path
        while True:
            try:
                device_number = candidate.stat().st_dev
                break
            except FileNotFoundError:
                if candidate.parent == candidate or candidate.is_symlink():
                    raise
                candidate = candidate.parent
    except OSError as error:
        return StorageInfo(
            location,
            "Unknown (could not inspect benchmark path)",
            "Not reported",
            error.strerror or "device unavailable",
        )

    major = os.major(device_number)
    minor = os.minor(device_number)
    block_path = Path("/sys/dev/block") / f"{major}:{minor}"
    try:
        block = block_path.resolve(strict=True)
    except OSError:
        return StorageInfo(
            location,
            "Unknown (backing device not exposed)",
            "Not reported",
            f"filesystem device {major}:{minor}",
        )

    if (block / "partition").is_file():
        block = block.parent
    device = block.name
    try:
        rotational = (
            (block / "queue" / "rotational").read_text(encoding="ascii").strip()
        )
    except OSError:
        rotational = ""
    media_type = {
        "0": "SSD / non-rotational (may be virtual)",
        "1": "HDD / rotational",
    }.get(rotational, "Unknown (rotation status not exposed)")

    backing_devices = _linux_backing_devices(block)
    models = []
    for backing in backing_devices:
        model = "Not reported"
        for candidate in (
            backing / "device" / "model",
            backing / "device" / "name",
            backing / "model",
        ):
            try:
                value = candidate.read_text(encoding="utf-8", errors="replace").strip()
            except OSError:
                continue
            if value:
                model = " ".join(value.split())
                break
        models.append(f"{backing.name}: {model}" if len(backing_devices) > 1 else model)
    model = "; ".join(models)
    if backing_devices != [block]:
        device += (
            f" (backing: {', '.join(backing.name for backing in backing_devices)})"
        )
    return StorageInfo(location, media_type, model, device)


def _windows_storage_info(location: str, path: Path) -> StorageInfo:
    drive = path.resolve().drive.rstrip("\\/")
    drive_letter = drive.rstrip(":")
    if len(drive_letter) != 1:
        return StorageInfo(
            location,
            "Unknown (drive mapping not exposed)",
            "Not reported",
            drive or "device unavailable",
        )
    powershell = shutil.which("powershell.exe") or shutil.which("pwsh")
    if not powershell:
        return StorageInfo(
            location,
            "Unknown (PowerShell unavailable)",
            "Not reported",
            f"{drive_letter}:",
        )
    script = (
        "$ErrorActionPreference = 'Stop'; "
        f"$partition = Get-Partition -DriveLetter '{drive_letter}' | "
        "Select-Object -First 1; "
        "if ($null -eq $partition) { exit 1 }; "
        "$disk = Get-Disk -Number $partition.DiskNumber; "
        "[pscustomobject]@{ Number = $disk.Number; "
        "MediaType = [string]$disk.MediaType; "
        "BusType = [string]$disk.BusType; "
        "Model = [string]$disk.FriendlyName } | ConvertTo-Json -Compress"
    )
    output = _hardware_command_output(
        [powershell, "-NoProfile", "-NonInteractive", "-Command", script]
    )
    if not output:
        return StorageInfo(
            location,
            "Unknown (Windows did not expose disk details)",
            "Not reported",
            f"{drive_letter}:",
        )
    try:
        disk = json.loads(output)
    except json.JSONDecodeError:
        disk = {}
    media = str(disk.get("MediaType", "")).strip()
    bus = str(disk.get("BusType", "")).strip()
    if media.casefold() == "ssd" or bus.casefold() == "nvme":
        media_type = "SSD" if media.casefold() == "ssd" else "SSD (NVMe)"
    elif media.casefold() == "hdd":
        media_type = "HDD"
    else:
        media_type = f"Unknown (Windows reported {media or 'no media type'})"
    model = str(disk.get("Model", "")).strip() or "Not reported"
    number = disk.get("Number")
    device = f"disk {number}" if number is not None else f"{drive_letter}:"
    if bus:
        device += f" ({bus})"
    return StorageInfo(location, media_type, model, device)


def _macos_storage_info(location: str, path: Path) -> StorageInfo:
    diskutil = shutil.which("diskutil")
    if not diskutil:
        return StorageInfo(
            location,
            "Unknown (diskutil unavailable)",
            "Not reported",
            "device unavailable",
        )
    output = _hardware_command_output([diskutil, "info", "-plist", str(path.resolve())])
    if not output:
        return StorageInfo(
            location,
            "Unknown (diskutil did not expose disk details)",
            "Not reported",
            "device unavailable",
        )
    try:
        disk = plistlib.loads(output)
    except plistlib.InvalidFileException:
        disk = {}
    solid_state = disk.get("SolidState")
    if solid_state is True or str(solid_state).casefold() in {"yes", "true", "1"}:
        media_type = "SSD"
    elif solid_state is False or str(solid_state).casefold() in {"no", "false", "0"}:
        media_type = "HDD"
    elif str(disk.get("BusProtocol", "")).casefold() == "nvme":
        media_type = "SSD (NVMe)"
    else:
        media_type = "Unknown (diskutil did not report media type)"
    model = next(
        (
            str(disk[key]).strip()
            for key in ("MediaName", "DeviceModel", "IOKitMediaName")
            if disk.get(key)
        ),
        "Not reported",
    )
    device = str(disk.get("DeviceIdentifier", "device unavailable"))
    return StorageInfo(location, media_type, model, device)


def _storage_info(location: str, path: Path) -> StorageInfo:
    if sys.platform.startswith("linux"):
        return _linux_storage_info(location, path)
    if sys.platform == "win32":
        return _windows_storage_info(location, path)
    if sys.platform == "darwin":
        return _macos_storage_info(location, path)
    return StorageInfo(
        location,
        "Unknown (unsupported operating system)",
        "Not reported",
        "device unavailable",
    )


def collect_benchmark_hardware() -> BenchmarkHardware:
    return BenchmarkHardware(
        operating_system=platform.platform(),
        cpu_model=_cpu_model(),
        storage=(
            _storage_info("Source and archives", TESTDATA),
            _storage_info("Extraction output", EXTRACTION_DIR),
        ),
    )


class ResourceMonitor:
    """Records system CPU and benchmark process-tree RSS in a background thread."""

    def __init__(self) -> None:
        self._samples: list[tuple[float, float, float]] = (
            []
        )  # (timestamp_offset, cpu_percent, ram_gib)
        self._stop_event = threading.Event()
        self._thread: threading.Thread | None = None
        self._start_time = 0.0
        self._parent = psutil.Process()
        self._existing_children: set[psutil.Process] = set()
        self._error: Exception | None = None

    def start(self) -> None:
        self._samples.clear()
        self._stop_event.clear()
        self._error = None
        self._existing_children = set(self._parent.children())
        self._start_time = time.monotonic()
        self._thread = threading.Thread(target=self._run, daemon=True)
        self._thread.start()

    def stop(self) -> None:
        if self._thread is not None:
            self._stop_event.set()
            self._thread.join()
            self._thread = None
        if self._error is not None:
            raise RuntimeError(
                f"Resource monitoring failed: {self._error}"
            ) from self._error

    @property
    def samples(self) -> list[tuple[float, float, float]]:
        return list(self._samples)

    def _run(self) -> None:
        try:
            while not self._stop_event.wait(RESOURCE_SAMPLE_INTERVAL_SECONDS):
                elapsed = time.monotonic() - self._start_time
                cpu = psutil.cpu_percent(interval=0)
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
                    self._samples.append((elapsed, cpu, rss / (1024**3)))
        except Exception as error:
            self._error = error


@contextmanager
def report_progress(message: str) -> Iterator[None]:
    print(f"{message}...", flush=True)
    started = time.monotonic()
    stop = threading.Event()

    def report() -> None:
        while not stop.wait(PROGRESS_INTERVAL_SECONDS):
            elapsed = time.monotonic() - started
            print(f"  {message}: {elapsed:.0f} s elapsed", flush=True)

    thread = threading.Thread(target=report, name="benchmark-progress", daemon=True)
    thread.start()
    try:
        yield
    finally:
        stop.set()
        thread.join()


def _find_7z() -> str | None:
    found = next((f for n in ("7z", "7zz", "7za") if (f := shutil.which(n))), None)
    if found is None and os.name == "nt":
        for base in (
            os.environ.get("ProgramFiles"),
            os.environ.get("ProgramFiles(x86)"),
        ):
            candidate = Path(base) / "7-Zip" / "7z.exe" if base else None
            if candidate and candidate.is_file():
                return str(candidate)
    return found


# package manager -> (install command prefix, {tool: packages})
_PACKAGE_MANAGERS: dict[str, tuple[list[str], dict[str, list[str]]]] = {
    "apt-get": (
        ["apt-get", "install", "-y"],
        {
            "openssl": ["openssl"],
            "zip": ["zip"],
            "unzip": ["unzip"],
            "7z": ["p7zip-full"],
            "tar": ["tar"],
            "rar": ["rar"],
            "unrar": ["unrar"],
        },
    ),
    "dnf": (
        ["dnf", "install", "-y"],
        {
            "openssl": ["openssl"],
            "zip": ["zip"],
            "unzip": ["unzip"],
            "7z": ["p7zip", "p7zip-plugins"],
            "tar": ["tar"],
            "rar": ["rar"],
            "unrar": ["unrar"],
        },
    ),
    "yum": (
        ["yum", "install", "-y"],
        {
            "openssl": ["openssl"],
            "zip": ["zip"],
            "unzip": ["unzip"],
            "7z": ["p7zip", "p7zip-plugins"],
            "tar": ["tar"],
            "rar": ["rar"],
            "unrar": ["unrar"],
        },
    ),
    "pacman": (
        ["pacman", "-S", "--noconfirm", "--needed"],
        {
            "openssl": ["openssl"],
            "zip": ["zip"],
            "unzip": ["unzip"],
            "7z": ["p7zip"],
            "tar": ["tar"],
            "rar": ["rar"],
            "unrar": ["unrar"],
        },
    ),
    "zypper": (
        ["zypper", "--non-interactive", "install"],
        {
            "openssl": ["openssl"],
            "zip": ["zip"],
            "unzip": ["unzip"],
            "7z": ["p7zip-full"],
            "tar": ["tar"],
            "rar": ["rar"],
            "unrar": ["unrar"],
        },
    ),
    "apk": (
        ["apk", "add"],
        {
            "openssl": ["openssl"],
            "zip": ["zip"],
            "unzip": ["unzip"],
            "7z": ["7zip"],
            "tar": ["tar"],
            "rar": ["rar"],
            "unrar": ["unrar"],
        },
    ),
    "brew": (
        ["brew", "install"],
        {
            "openssl": ["openssl"],
            "zip": ["zip"],
            "unzip": ["unzip"],
            "7z": ["sevenzip"],
            "tar": ["gnu-tar"],
            "rar": ["rar"],
            "unrar": ["unrar"],
        },
    ),
    "winget": (
        [
            "winget",
            "install",
            "--silent",
            "--accept-package-agreements",
            "--accept-source-agreements",
            "--id",
        ],
        {
            "openssl": ["ShiningLight.OpenSSL.Light"],
            "7z": ["7zip.7zip"],
            "rar": ["RARLab.WinRAR"],
            "unrar": ["RARLab.WinRAR"],
        },
    ),
    "choco": (
        ["choco", "install", "-y"],
        {"openssl": ["openssl"], "7z": ["7zip"], "rar": ["rar"], "unrar": ["unrar"]},
    ),
}


def install_missing_tools(archivers: list[str] | None = None) -> None:
    """Best-effort installation of missing archive tools."""
    present = {
        "openssl": shutil.which("openssl"),
        "zip": shutil.which("zip"),
        "unzip": shutil.which("unzip"),
        "7z": _find_7z(),
        "tar": shutil.which("tar"),
        "rar": shutil.which("rar"),
        "unrar": shutil.which("unrar"),
    }
    selected = set(ARCHIVERS if archivers is None else archivers)
    needed = set()
    if "zip" in selected:
        needed.update(("zip", "unzip"))
    if selected & {"7z", "7z-zstd"}:
        needed.add("7z")
    if selected & {"tar", "tar.gz"}:
        needed.update(("tar", "openssl"))
    if archivers is not None and "rar" in selected:
        needed.update(("rar", "unrar"))
    missing = [name for name, path in present.items() if name in needed and not path]
    if not missing:
        return
    print(f"Missing tools: {', '.join(missing)}; trying to install them...")
    manager = next((m for m in _PACKAGE_MANAGERS if shutil.which(m)), None)
    if manager is None:
        print(
            "warning: no supported package manager found; cannot install tools",
            file=sys.stderr,
        )
        return
    prefix, packages = _PACKAGE_MANAGERS[manager]
    prefix = list(prefix)
    elevate: list[str] = []
    # winget takes one --id per invocation.
    batches: list[list[str]] = []
    wanted = list(dict.fromkeys(p for name in missing for p in packages.get(name, [])))
    if manager == "winget":
        batches = [[p] for p in wanted]
    elif wanted:
        batches = [wanted]
    if (
        os.name != "nt"
        and manager != "brew"
        and hasattr(os, "geteuid")
        and os.geteuid() != 0
    ):
        sudo = shutil.which("sudo")
        if sudo is None:
            print(
                "warning: not root and sudo is unavailable; cannot install tools",
                file=sys.stderr,
            )
            return
        elevate = [sudo]
    env = dict(os.environ, DEBIAN_FRONTEND="noninteractive")
    if manager == "apt-get":
        subprocess.run([*elevate, "apt-get", "update"], env=env, check=False)
    for batch in batches:
        result = subprocess.run([*elevate, *prefix, *batch], env=env, check=False)
        if result.returncode != 0:
            print(
                f"warning: installing {' '.join(batch)} failed "
                f"(exit code {result.returncode})",
                file=sys.stderr,
            )
    # Newly installed tools on Windows may not be on this process's PATH yet;
    # require_tools() reports whatever is still missing.


def require_tools(archivers: list[str] | None = None) -> dict[str, str]:
    print("Checking required tools...")
    selected = set(ARCHIVERS if archivers is None else archivers)
    tools: dict[str, str] = {}
    missing: list[str] = []
    for name in ("cargo", "tar"):
        found = shutil.which(name)
        if found:
            tools[name] = found
        elif name == "cargo" or selected & {"tar", "tar.gz"}:
            missing.append(name)

    openssl = shutil.which("openssl")
    if openssl:
        tools["openssl"] = openssl
    elif selected & {"tar", "tar.gz"}:
        print(
            "warning: openssl not found; skipping encrypted tar/tar.gz benchmarks",
            file=sys.stderr,
        )

    seven_zip = next(
        (found for name in ("7z", "7zz", "7za") if (found := shutil.which(name))), None
    )
    if seven_zip is None and os.name == "nt":
        for base in (
            os.environ.get("ProgramFiles"),
            os.environ.get("ProgramFiles(x86)"),
        ):
            candidate = Path(base) / "7-Zip" / "7z.exe" if base else None
            if candidate and candidate.is_file():
                seven_zip = str(candidate)
                break
    if seven_zip:
        tools["7z"] = seven_zip
    elif archivers is not None and selected & {"7z", "7z-zstd"}:
        missing.append("7z")
    # WinRAR ships separate RAR and UNRAR commands under the same folder.
    rar = shutil.which("rar")
    unrar = shutil.which("unrar")
    if os.name == "nt":
        for base in (
            os.environ.get("ProgramFiles"),
            os.environ.get("ProgramFiles(x86)"),
        ):
            if not base:
                continue
            rar_candidate = Path(base) / "WinRAR" / "rar.exe"
            unrar_candidate = Path(base) / "WinRAR" / "UnRAR.exe"
            if not rar and rar_candidate.is_file():
                rar = str(rar_candidate)
            if not unrar and unrar_candidate.is_file():
                unrar = str(unrar_candidate)
    if rar:
        tools["rar"] = rar
    elif archivers is not None and "rar" in selected:
        missing.append("rar")
    if unrar:
        tools["unrar"] = unrar
    elif archivers is not None and "rar" in selected:
        missing.append("unrar")

    # GNU tar runs the external gzip program for tar.gz archives.
    gzip = shutil.which("gzip")
    if gzip:
        tools["gzip"] = gzip
    elif archivers is not None and "tar.gz" in selected:
        missing.append("gzip")

    # Info-ZIP is rarely installed on Windows; the zip format is skipped there.
    for name in ("zip", "unzip"):
        found = shutil.which(name)
        if found:
            tools[name] = found
        elif "zip" not in selected:
            continue
        elif archivers is not None:
            missing.append(name)
        else:
            print(
                f"warning: {name} not found; skipping the zip benchmark",
                file=sys.stderr,
            )
    if missing:
        raise RuntimeError(
            f"Required benchmark tools are unavailable: {', '.join(missing)}"
        )
    return tools


def is_privileged() -> bool:
    if os.name == "nt":
        import ctypes

        try:
            return bool(ctypes.windll.shell32.IsUserAnAdmin())  # type: ignore[attr-defined]
        except (AttributeError, OSError):
            return False
    return os.geteuid() == 0


def rammap_eula_accepted() -> bool:
    import winreg

    try:
        with winreg.OpenKey(
            winreg.HKEY_CURRENT_USER, r"Software\Sysinternals\RAMMap"
        ) as key:
            return winreg.QueryValueEx(key, "EulaAccepted")[0] == 1
    except OSError:
        return False


def download_rammap() -> Path:
    executable = TOOLS_DIR / "RAMMap.exe"
    if executable.is_file():
        return executable
    TOOLS_DIR.mkdir(parents=True, exist_ok=True)
    archive = TOOLS_DIR / "RAMMap.zip"
    print(f"Downloading {RAMMAP_URL}")
    try:
        urllib.request.urlretrieve(RAMMAP_URL, archive)
        with zipfile.ZipFile(archive) as bundle:
            for name in ("RAMMap.exe", "Eula.txt"):
                with bundle.open(name) as source, (TOOLS_DIR / name).open(
                    "wb"
                ) as target:
                    shutil.copyfileobj(source, target)
    finally:
        archive.unlink(missing_ok=True)
    return executable


def resolve_cache_modes(mode: str, accept_eula: bool) -> tuple[list[str], Path | None]:
    """Returns the cache states to benchmark and the RAMMap path on Windows."""
    print("Resolving cache modes...")
    modes: list[str] = []
    rammap: Path | None = None
    if mode in ("hot", "both"):
        modes.append("hot")
    if mode in ("cold", "both"):
        reason = ""
        if not is_privileged():
            reason = (
                "not running as root" if os.name != "nt" else "not running elevated"
            )
        elif os.name == "nt":
            if not accept_eula and not rammap_eula_accepted():
                reason = (
                    "RAMMap's license has not been accepted; rerun with "
                    "--accept-sysinternals-eula to accept the Sysinternals EULA"
                )
            else:
                rammap = download_rammap()
        elif not sys.platform.startswith("linux"):
            reason = "cold cache dropping is only implemented for Linux and Windows"
        if reason:
            print(f"warning: skipping cold benchmarks: {reason}", file=sys.stderr)
        else:
            modes.append("cold")
    if not modes:
        raise RuntimeError("No benchmark cache mode is available")
    return modes, rammap


def drop_caches(rammap: Path | None, accept_eula: bool) -> None:
    if os.name == "nt":
        assert rammap is not None
        command = [str(rammap)]
        if accept_eula:
            command.append("-accepteula")
        run_command([*command, "-Et"])
    else:
        run_command(["sync"])
        Path("/proc/sys/vm/drop_caches").write_text("3\n", encoding="ascii")


def read_files(root: Path) -> None:
    """Reads every regular file below root (or the file itself) once to warm the cache.

    Uses the standard-library walker for consistent cross-platform traversal.
    """
    if root.is_file():
        paths = [root]
    else:
        paths = [
            directory / name
            for directory, _subdirectories, filenames in walk_tree(root)
            for name in filenames
        ]

    def _read_one(path: Path) -> None:
        if path.is_symlink():
            return
        try:
            with path.open("rb") as handle:
                while handle.read(1024 * 1024):
                    pass
        except OSError:
            pass

    workers = min(32, (os.cpu_count() or 1) * 2)
    with concurrent.futures.ThreadPoolExecutor(max_workers=workers) as pool:
        list(pool.map(_read_one, paths))


def walk_tree(root: Path) -> Iterator[tuple[Path, list[str], list[str]]]:
    def on_error(error: OSError) -> None:
        location = error.filename or root
        raise RuntimeError(
            f"Unable to scan benchmark tree at {location}: {error}"
        ) from error

    for current, directories, filenames in os.walk(
        root, onerror=on_error, followlinks=False
    ):
        yield Path(current), directories, filenames


class BenchmarkCommandError(RuntimeError):
    """An external command failed."""


def run_command(
    command: list[str], *, cwd: Path | None = None, input_data: bytes | None = None
) -> None:
    print(f"Run command: {' '.join(command)}", flush=True)
    try:
        result = subprocess.run(
            command,
            cwd=cwd,
            input=input_data,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            check=False,
        )
    except OSError as error:
        raise BenchmarkCommandError(
            f"Unable to start {_render_command(command, ENCRYPTED_PASSWORD)}: {error}"
        ) from error
    if result.returncode:
        output = result.stdout.decode("utf-8", errors="replace")
        output = output.replace(ENCRYPTED_PASSWORD, "[redacted]")
        raise BenchmarkCommandError(
            f"Command failed with exit code {result.returncode}: "
            f"{_render_command(command, ENCRYPTED_PASSWORD)}\n{output[-6000:]}"
        )


def run_7z_extract(command: list[str], cwd: Path, expected_link_warnings: int) -> None:
    try:
        result = subprocess.run(
            command,
            cwd=cwd,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            check=False,
        )
    except OSError as error:
        raise BenchmarkCommandError(
            f"Unable to start {' '.join(command)}: {error}"
        ) from error
    output = result.stdout.decode("utf-8", errors="replace")
    link_errors = re.findall(
        r"(?m)^ERROR: Dangerous (?:symbolic )?link path was ignored :", output
    )
    all_errors = re.findall(r"(?m)^ERROR: (.*)$", output)
    if result.returncode == 0:
        return
    if (
        result.returncode == 2
        and expected_link_warnings > 0
        and 0 < len(link_errors) <= expected_link_warnings
        and len(all_errors) == len(link_errors)
        and f"Sub items Errors: {len(link_errors)}" in output
    ):
        print(
            f"7z ignored {len(link_errors)} of {expected_link_warnings} "
            "expected symlink(s).",
            flush=True,
        )
        return
    raise BenchmarkCommandError(
        f"7z extraction failed with exit code {result.returncode}:\n{output[-6000:]}"
    )


def _render_command(command: list[str], password: str | None = None) -> str:
    rendered = []
    for argument in command:
        if password and password in argument:
            argument = argument.replace(password, "[redacted]")
        rendered.append(argument)
    return " ".join(rendered)


def run_with_password(command: list[str], cwd: Path, password: str) -> None:
    if os.name != "posix":
        raise RuntimeError("Interactive password entry is only supported on POSIX")
    master_fd, slave_fd = pty.openpty()

    def attach_controlling_terminal() -> None:
        fcntl.ioctl(slave_fd, termios.TIOCSCTTY, 0)

    try:
        process = subprocess.Popen(
            command,
            cwd=cwd,
            stdin=slave_fd,
            stdout=slave_fd,
            stderr=slave_fd,
            start_new_session=True,
            preexec_fn=attach_controlling_terminal,  # noqa: PLW1509
            close_fds=True,
        )
    except OSError as error:
        os.close(master_fd)
        os.close(slave_fd)
        rendered_command = _render_command(command, password)
        message = str(error).replace(password, "[redacted]")
        raise BenchmarkCommandError(
            f"Unable to start {rendered_command}: {message}"
        ) from error
    os.close(slave_fd)
    output = bytearray()
    handled_prompts = 0
    deadline = time.monotonic() + 2 * 60 * 60

    try:
        while True:
            if time.monotonic() > deadline:
                process.kill()
                raise BenchmarkCommandError(
                    f"Command exceeded two hours: {_render_command(command, password)}"
                )
            ready, _, _ = select.select([master_fd], [], [], 0.2)
            if ready:
                try:
                    chunk = os.read(master_fd, 65536)
                except OSError:
                    chunk = b""
                output.extend(chunk)
                prompts = list(PROMPT_RE.finditer(output))
                while handled_prompts < len(prompts):
                    os.write(master_fd, (password + "\n").encode("utf-8"))
                    handled_prompts += 1
            if process.poll() is not None:
                try:
                    while True:
                        chunk = os.read(master_fd, 65536)
                        if not chunk:
                            break
                        output.extend(chunk)
                except OSError:
                    pass
                break

        return_code = process.wait()
        if return_code:
            text = output.decode("utf-8", errors="replace")
            text = text.replace(password, "[redacted]")
            raise BenchmarkCommandError(
                f"Command failed with exit code {return_code}: "
                f"{_render_command(command, password)}\n{text[-6000:]}"
            )
        if not handled_prompts:
            raise BenchmarkCommandError(
                f"Command did not request its encryption password: "
                f"{_render_command(command, password)}"
            )
    finally:
        if process.poll() is None:
            process.kill()
            process.wait()
        os.close(master_fd)


def _make_writable_and_retry(
    function: Callable[..., object], path: str, _error: object
) -> None:
    os.chmod(path, 0o700)
    function(path)


def _tree_bytes(roots: list[Path]) -> int:
    total = 0
    for root in roots:
        for directory, _dirs, files in os.walk(root):
            for name in files:
                try:
                    total += os.lstat(os.path.join(directory, name)).st_size
                except OSError:
                    pass
    return total


def measure_with_disk_peak(
    action: Callable[[], None], roots: list[Path]
) -> tuple[float, int, int]:
    """Run `action`; return (seconds, peak bytes above baseline, final bytes above baseline).

    The peak minus the final size is the temporary space used by the action.
    """
    baseline = _tree_bytes(roots)
    peak = 0
    stop = threading.Event()

    def sample() -> None:
        nonlocal peak
        while not stop.is_set():
            peak = max(peak, _tree_bytes(roots) - baseline)
            stop.wait(0.005)

    thread = threading.Thread(target=sample, daemon=True)
    thread.start()
    try:
        seconds = measure(action)
    finally:
        stop.set()
        thread.join()
    final = _tree_bytes(roots) - baseline
    return seconds, max(peak, final), final


def verify_partial_extraction(source_dir: Path, partial_files: tuple[str, ...]) -> None:
    found = sorted(
        p.relative_to(EXTRACTION_DIR).as_posix()
        for p in EXTRACTION_DIR.rglob("*")
        if p.is_file()
    )
    wanted = sorted(f"{source_dir.name}/{m}" for m in partial_files)
    if found != wanted:
        raise RuntimeError(f"Partial extraction produced {found}, expected {wanted}")
    for member in partial_files:
        if (EXTRACTION_DIR / source_dir.name / member).stat().st_size != (
            source_dir / member
        ).stat().st_size:
            raise RuntimeError(f"Partial extraction size mismatch for {member}")


def clean_testresults() -> None:
    if EXTRACTION_DIR.is_symlink():
        raise RuntimeError(
            f"Refusing to clean symlinked extraction directory: {EXTRACTION_DIR}"
        )
    EXTRACTION_DIR.mkdir(parents=True, exist_ok=True)
    for entry in list(EXTRACTION_DIR.iterdir()):
        if entry.is_symlink() or entry.is_file():
            _remove_with_retry(entry)
        elif entry.is_dir():
            _rmtree_with_retry(entry)
        else:
            _remove_with_retry(entry)


def _rmtree_with_retry(path: Path, max_attempts: int = 5) -> None:
    for attempt in range(max_attempts):
        try:
            shutil.rmtree(path, onexc=_make_writable_and_retry)
            return
        except OSError:
            if attempt == max_attempts - 1:
                raise
            time.sleep(0.5)


def _remove_with_retry(path: Path, max_attempts: int = 5) -> None:
    for attempt in range(max_attempts):
        try:
            path.unlink()
            return
        except OSError:
            if attempt == max_attempts - 1:
                raise
            time.sleep(0.5)


def _replace_dataset_with_retry(
    source: Path, destination: Path, max_attempts: int = 5
) -> None:
    for attempt in range(max_attempts):
        try:
            source.replace(destination)
            return
        except OSError as error:
            if (
                os.name != "nt"
                or error.winerror not in (5, 32, 33)
                or attempt == max_attempts - 1
            ):
                raise
            time.sleep(0.5)


def source_manifest(source_dir: Path) -> tuple[list[tuple[str, int]], list[str], int]:
    print("Generating source manifest...")
    files: list[tuple[str, int]] = []
    symlinks: list[str] = []
    total_size = 0
    scandir = scandir_rs.Scandir(
        str(source_dir),
        return_type=scandir_rs.ReturnType.Ext,
        follow_links=False,
    )
    collected = scandir.collect()
    # scandir-rs 3.x returns a ScandirResults object, 2.x a (results, errors) tuple.
    results = collected.results if hasattr(collected, "results") else collected[0]
    for entry in results:
        relative = entry.path.replace("\\", "/")
        if entry.is_symlink:
            symlinks.append(relative)
        elif entry.is_file:
            size = entry.st_size
            files.append((relative, size))
            total_size += size
    return files, symlinks, total_size


def source_fingerprint(source_dir: Path) -> str:
    digest = hashlib.sha256()
    for directory, subdirectories, filenames in walk_tree(source_dir):
        subdirectories.sort()
        for name in sorted(subdirectories + filenames):
            path = directory / name
            metadata = path.lstat()
            entry: list[object] = [
                path.relative_to(source_dir).as_posix(),
                metadata.st_mode,
                metadata.st_mtime_ns,
            ]
            if path.is_symlink():
                entry.append(os.readlink(path))
            elif path.is_file():
                with path.open("rb") as source:
                    entry.append(hashlib.file_digest(source, "sha256").hexdigest())
            elif not path.is_dir():
                raise RuntimeError(
                    f"Unsupported special file in benchmark source: {path}"
                )
            digest.update(json.dumps(entry, ensure_ascii=True).encode("ascii"))
            digest.update(b"\n")
    return digest.hexdigest()


def verify_extraction(
    expected: list[tuple[str, int]],
    symlinks: list[str],
    allow_collision_renames: bool,
    source_dir: Path,
) -> int:
    extracted_root = EXTRACTION_DIR / source_dir.name
    if not extracted_root.is_dir():
        raise RuntimeError(
            f"Extraction did not produce the expected folder {source_dir.name}"
        )

    expected_files = dict(expected)
    actual_files: dict[str, int] = {}
    actual_dirs: set[str] = set()
    for directory, subdirectories, filenames in walk_tree(extracted_root):
        relative_directory = directory.relative_to(extracted_root)
        for name in subdirectories:
            path = directory / name
            if path.is_symlink():
                continue
            actual_dirs.add((relative_directory / name).as_posix())
        for name in filenames:
            relative = (relative_directory / name).as_posix()
            if relative in symlinks:
                continue
            path = directory / name
            if path.is_symlink():
                continue
            actual_files[relative] = path.stat().st_size

    # Windows reserved DOS device names (CON, PRN, AUX, NUL, COM1-9, LPT1-9)
    # cause some archivers to rename files like aux.c -> _aux.c on extraction.
    _WINDOWS_RESERVED = re.compile(
        r"(?:^|/)" r"(CON|PRN|AUX|NUL|COM[1-9]|LPT[1-9])" r"(?=\.[^/]*$|$)",
        re.IGNORECASE,
    )

    matched_files: dict[str, int] = {}
    renamed_paths = 0
    unmapped_paths: list[str] = []
    for relative, size in actual_files.items():
        if relative in expected_files:
            matched_files[relative] = size
    for relative, size in actual_files.items():
        if relative in expected_files:
            continue
        target = ""
        if allow_collision_renames:
            parts = relative.split("/")
            pending = deque([parts])
            seen = {tuple(parts)}
            while pending:
                candidate_parts = pending.popleft()
                candidate = "/".join(candidate_parts)
                if candidate in expected_files:
                    if candidate not in matched_files:
                        target = candidate
                    else:
                        available = sorted(
                            path
                            for path in expected_files
                            if path.casefold() == candidate.casefold()
                            and path not in matched_files
                        )
                        if available:
                            target = available[0]
                    if target:
                        renamed_paths += 1
                        break
                for index, component in enumerate(candidate_parts):
                    restored = COLLISION_SUFFIX_RE.sub("", component)
                    if restored == component:
                        continue
                    variant = candidate_parts.copy()
                    variant[index] = restored
                    key = tuple(variant)
                    if key not in seen:
                        seen.add(key)
                        pending.append(variant)
        # Windows reserved-name renaming: if the extracted file has a leading
        # underscore where the expected file has a reserved DOS name, map it.
        if not target and os.name == "nt":
            for expected_path in expected_files:
                if expected_path not in matched_files:
                    expected_parts = expected_path.split("/")
                    actual_parts = relative.split("/")
                    if len(expected_parts) == len(actual_parts):
                        diffs = 0
                        match = True
                        for ep, ap in zip(expected_parts, actual_parts):
                            if ep == ap:
                                continue
                            reserved_match = _WINDOWS_RESERVED.match(ep)
                            if reserved_match and ap == "_" + ep:
                                diffs += 1
                            else:
                                match = False
                                break
                        if match and diffs == 1:
                            target = expected_path
                            renamed_paths += 1
                            break
        if target:
            if target in matched_files:
                raise RuntimeError(f"Multiple extracted files map to {target!r}")
            matched_files[target] = size
        else:
            unmapped_paths.append(relative)

    missing = sorted(expected_files.keys() - matched_files.keys())
    extra = sorted(unmapped_paths)
    changed = sorted(
        path
        for path in expected_files.keys() & matched_files.keys()
        if expected_files[path] != matched_files[path]
    )
    if extra or changed or (missing and (os.name != "nt" or len(missing) > 1)):
        raise RuntimeError(
            "Extracted files do not match the source tree: "
            f"{len(missing)} missing, {len(extra)} unexpected, {len(changed)} size mismatches; "
            f"examples: missing={missing[:3]}, extra={extra[:3]}, changed={changed[:3]}"
        )
    if missing:
        print(f"Warning: allowing one missing file on Windows: {missing[0]}")
    return renamed_paths


def measure(action: Callable[[], None]) -> float:
    start = time.perf_counter()
    action()
    return time.perf_counter() - start


def archive_path(method: str, encrypted: bool, dataset_name: str = SOURCE_NAME) -> Path:
    suffixes = {
        "zarlib": ".zar",
        "zip": ".zip",
        "7z": ".7z",
        "7z-zstd": ".7z",
        "tar": ".tar",
        "tar.gz": ".tar.gz",
        "rar": ".rar",
    }
    name = (
        f"{dataset_name}-{method}{'-encrypted' if encrypted else ''}{suffixes[method]}"
    )
    if method in ("tar", "tar.gz") and encrypted:
        name += ".cms"
    return ARCHIVE_DIR / name


def build_zarc(cargo: str) -> Path:
    print("Building zarc CLI...")
    binary = ROOT / "target" / "release" / ("zarc.exe" if os.name == "nt" else "zarc")
    run_command([cargo, "build", "--release", "--bin", "zarc"], cwd=ROOT)
    if not binary.is_file():
        raise RuntimeError(f"Release CLI was not built at {binary}")
    return binary


def compress_zarlib(
    binary: Path, path: Path, encrypted: bool, source_dir: Path
) -> None:
    command = [str(binary), "create"]
    if encrypted:
        command.extend(
            [
                "--password-stdin" if os.name == "nt" else "--password",
                "--aead",
                "aes-256-gcm",
            ]
        )
    command.extend([str(path), source_dir.name])
    if encrypted and os.name == "nt":
        run_command(
            command,
            cwd=source_dir.parent,
            input_data=(ENCRYPTED_PASSWORD + "\n").encode(),
        )
    elif encrypted:
        run_with_password(command, source_dir.parent, ENCRYPTED_PASSWORD)
    else:
        run_command(command, cwd=source_dir.parent)


def compress_zip(
    zip_executable: str, path: Path, encrypted: bool, source_dir: Path
) -> None:
    command = [zip_executable, "-q", "-r", "-6"]
    if os.name == "posix":
        command.append("-y")
    interactive = encrypted and os.name == "posix"
    if interactive:
        command.append("-e")
    elif encrypted:
        command.extend(["-P", ENCRYPTED_PASSWORD])
    command.extend([str(path), source_dir.name])
    if interactive:
        run_with_password(command, source_dir.parent, ENCRYPTED_PASSWORD)
    else:
        run_command(command, cwd=source_dir.parent)


def seven_zip_supports_zstd(seven_zip: str) -> bool:
    """Only 7-Zip forks such as 7-Zip-zstd accept zstd as a 7z codec."""
    with tempfile.TemporaryDirectory() as directory:
        sample = Path(directory) / "sample.txt"
        sample.write_text("zstd probe\n" * 64, encoding="utf-8")
        result = subprocess.run(
            [
                seven_zip,
                "a",
                "-t7z",
                "-m0=zstd",
                "-bd",
                str(Path(directory) / "p.7z"),
                str(sample),
            ],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            check=False,
        )
    return result.returncode == 0


def compress_7z(
    seven_zip: str,
    path: Path,
    encrypted: bool,
    password: str,
    source_dir: Path,
    codec: str = "lzma2",
) -> None:
    if codec == "zstd":
        # Level 3 matches the default Zstandard level used for zarlib.
        command = [seven_zip, "a", "-t7z", "-m0=zstd", "-mx=3", "-bd", "-snl"]
    else:
        command = [seven_zip, "a", "-t7z", "-mx=5", "-bd", "-snl"]
    if encrypted:
        command.extend(["-mhe=on", f"-p{password}"])
    command.extend([str(path), source_dir.name])
    run_command(command, cwd=source_dir.parent)


def compress_rar(
    rar: str,
    path: Path,
    encrypted: bool,
    password: str,
    source_dir: Path,
) -> None:
    command = [rar, "a", "-r", "-m5", "-idq", "-y", "-ol"]
    if encrypted:
        # RAR's -hp encrypts headers as well as each file's data.
        # Let RAR prompt so the password is never exposed in process arguments.
        command.append("-hp")
    command.extend([str(path), source_dir.name])
    if encrypted:
        run_with_password(command, source_dir.parent, password)
    else:
        run_command(command, cwd=source_dir.parent)


def compress_tar(
    method: str,
    tar_executable: str,
    openssl: str,
    path: Path,
    encrypted: bool,
    certificate: Path | None,
    private_key: Path | None,
    temporary_directory: Path,
    source_dir: Path,
) -> None:
    compression = ["--gzip"] if method == "tar.gz" else []
    if not encrypted:
        run_command(
            [
                tar_executable,
                "--create",
                *compression,
                "--file",
                str(path),
                "--directory",
                str(source_dir.parent),
                source_dir.name,
            ]
        )
        return

    if certificate is None or private_key is None:
        raise RuntimeError("The temporary OpenSSL certificate was not initialized")
    compressed = temporary_directory / f"encrypted-source.{method}"
    run_command(
        [
            tar_executable,
            "--create",
            *compression,
            "--file",
            str(compressed),
            "--directory",
            str(source_dir.parent),
            source_dir.name,
        ]
    )
    run_command(
        [
            openssl,
            "cms",
            "-encrypt",
            "-binary",
            "-stream",
            "-aes-256-gcm",
            "-in",
            str(compressed),
            "-out",
            str(path),
            "-outform",
            "DER",
            str(certificate),
        ]
    )


def extract_archive(
    method: str,
    encrypted: bool,
    path: Path,
    tools: dict[str, str],
    binary: Path,
    certificate: Path | None,
    private_key: Path | None,
    temporary_directory: Path,
    password: str,
    expected_link_warnings: int,
    source_dir: Path,
    members: list[str] | None = None,
) -> None:
    """Extract the whole archive, or only `members` (paths below the source root)."""
    names = [f"{source_dir.name}/{m}" for m in members] if members else []
    if method == "zarlib":
        command = [str(binary), "extract"]
        if encrypted:
            command.append("--password-stdin" if os.name == "nt" else "--password")
        command.extend(["--collision", "rename"])
        for name in names:
            command.extend(["--include-file", name])
        command.extend([str(path), "--output", str(EXTRACTION_DIR)])
        if encrypted and os.name == "nt":
            run_command(
                command,
                cwd=TESTRESULTS,
                input_data=(ENCRYPTED_PASSWORD + "\n").encode(),
            )
        elif encrypted:
            run_with_password(command, TESTRESULTS, ENCRYPTED_PASSWORD)
        else:
            run_command(command, cwd=TESTRESULTS)
    elif method == "zip":
        command = [tools["unzip"], "-q", "-o"]
        if encrypted and os.name != "posix":
            command.extend(["-P", ENCRYPTED_PASSWORD])
        command.append(str(path))
        command.extend(names)
        command.extend(["-d", str(EXTRACTION_DIR)])
        if encrypted and os.name == "posix":
            run_with_password(command, TESTRESULTS, ENCRYPTED_PASSWORD)
        else:
            run_command(command, cwd=TESTRESULTS)
    elif method == "rar":
        command = [tools["unrar"], "x", "-y", "-o+", "-idq"]
        if encrypted:
            command.append("-p")
        else:
            command.append("-p-")
        command.extend([str(path), *names, str(EXTRACTION_DIR) + os.sep])
        if encrypted:
            run_with_password(command, TESTRESULTS, password)
        else:
            run_command(command, cwd=TESTRESULTS)
    elif method in ("7z", "7z-zstd"):
        command = [tools["7z"], "x", "-bd", "-y", f"-o{EXTRACTION_DIR}"]
        if encrypted:
            command.append(f"-p{password}")
        command.append(str(path))
        command.extend(names)
        run_7z_extract(command, TESTRESULTS, 0 if names else expected_link_warnings)
    elif method in ("tar", "tar.gz"):
        compressed = path
        if encrypted:
            if certificate is None or private_key is None:
                raise RuntimeError(
                    "The temporary OpenSSL certificate was not initialized"
                )
            compressed = temporary_directory / f"decrypted-source.{method}"
            run_command(
                [
                    tools["openssl"],
                    "cms",
                    "-decrypt",
                    "-binary",
                    "-in",
                    str(path),
                    "-inform",
                    "DER",
                    "-recip",
                    str(certificate),
                    "-inkey",
                    str(private_key),
                    "-out",
                    str(compressed),
                ]
            )
        run_command(
            [
                tools["tar"],
                "--extract",
                *(["--gzip"] if method == "tar.gz" else []),
                "--file",
                str(compressed),
                "--directory",
                str(EXTRACTION_DIR),
                "--no-same-owner",
                *names,
            ]
        )
    else:
        raise RuntimeError(f"Unknown archive format: {method}")


def svg_chart(
    results: list[dict[str, object]],
    source_bytes: int,
    hardware: BenchmarkHardware,
) -> str:
    width = 1120
    label_width = 250
    plot_width = 700
    row_height = 30
    archive_results: dict[tuple[object, object], dict[str, object]] = {}
    for item in results:
        identity = (item["method"], item["encrypted"])
        previous = archive_results.get(identity)
        rank = (not item.get("failures"), item["cache"] == "hot")
        if previous is None or rank > (
            not previous.get("failures"),
            previous["cache"] == "hot",
        ):
            archive_results[identity] = item
    archive_items = list(archive_results.values())
    archive_panel_height = 80 + row_height * len(archive_items)
    bar_panel_height = 80 + row_height * len(results)
    top = 120
    ts_panel_height = 250
    multiple_caches = len({item["cache"] for item in results}) > 1
    colors = {
        "zarlib": "#2563eb",
        "zip": "#16a34a",
        "7z": "#9333ea",
        "7z-zstd": "#db2777",
        "tar": "#0891b2",
        "tar.gz": "#ea580c",
        "rar": "#0f766e",
    }
    logical_cores = os.cpu_count() or "unknown"
    cpu_summary = (
        f"CPU: {hardware.cpu_model} ({platform.machine()}, "
        f"{logical_cores} logical cores)"
    )
    storage_summaries = [
        f"Storage ({item.location}): {item.media_type}; model: {item.model}; "
        f"device: {item.device}"
        for item in hardware.storage
    ]

    def chart_panel(
        title: str,
        key: str,
        unit: str,
        y: int,
        divisor: float = 1.0,
        minimum_key: str | None = None,
        maximum_key: str | None = None,
        items: list[dict[str, object]] | None = None,
        show_cache: bool = True,
    ) -> str:
        panel_items = results if items is None else items
        values = [
            float(item[maximum_key or key]) / divisor
            for item in panel_items
            if not item.get("failures")
        ]
        maximum = max(values) if values else 1.0
        maximum = max(maximum, 1.0)
        parts = [
            f'<text x="24" y="{y}" class="heading">{html.escape(title)}</text>',
        ]
        plot_x = label_width
        grid_top = y + 34
        grid_height = row_height * len(panel_items)
        for tick in range(5):
            x = plot_x + int(plot_width * tick / 4)
            parts.append(
                f'<line x1="{x}" y1="{grid_top}" x2="{x}" y2="{grid_top + grid_height}" class="grid"/>'
            )
            parts.append(
                f'<text x="{x}" y="{grid_top - 8}" text-anchor="middle" class="axis">'
                f"{maximum * tick / 4:.1f}</text>"
            )
        for index, item in enumerate(panel_items):
            row_y = grid_top + index * row_height
            method = str(item["method"])
            encrypted = bool(item["encrypted"])
            encryption = "encrypted" if encrypted else "plain"
            label = f"{method} - {encryption}"
            if show_cache and multiple_caches:
                label += f" - {item['cache']}"
            parts.append(
                f'<g class="bar-row" data-tool="{html.escape(method)}" tabindex="0">'
            )
            parts.append(f"<title>{html.escape(label)}</title>")
            parts.append(
                f'<text x="{label_width - 12}" y="{row_y + 17}" '
                f'text-anchor="end" class="label">{html.escape(label)}</text>'
            )
            if item.get("failures"):
                parts.append(
                    f'<text x="{plot_x + 8}" y="{row_y + 17}" class="value">FAILED</text>'
                )
                parts.append("</g>")
                continue
            minimum = float(item[minimum_key]) / divisor if minimum_key else 0.0
            value = float(item[maximum_key or key]) / divisor
            bar_x = plot_x + int(plot_width * minimum / maximum)
            bar_width = max(1, int(plot_width * (value - minimum) / maximum))
            color = colors[method]
            opacity = "0.60" if encrypted else "1.0"
            value_label = (
                f"{minimum:.2f}-{value:.2f} {unit}"
                if minimum_key is not None
                else f"{value:.2f} {unit}"
            )
            parts.extend(
                [
                    (
                        f'<rect class="bar" x="{bar_x}" y="{row_y + 3}" width="{bar_width}" '
                        f'height="18" rx="4" fill="{color}" opacity="{opacity}"/>'
                    ),
                    (
                        f'<text x="{bar_x + bar_width + 8}" y="{row_y + 17}" '
                        f'class="value">{value_label}</text>'
                    ),
                ]
            )
            parts.append("</g>")
        return "\n".join(parts)

    def _resource_panel(
        title: str,
        resource_key: str,
        metric_index: int,
        metric_name: str,
        unit: str,
        y: int,
        series_prefix: str | None = None,
    ) -> tuple[str, int]:
        """Draw one metric's time-series data for a benchmark phase."""
        parts = [
            f'<text x="24" y="{y}" class="heading">{html.escape(title)}</text>',
        ]
        plot_x = label_width
        chart_top = y + 34
        chart_height = 160
        chart_bottom = chart_top + chart_height

        all_values: list[float] = []
        max_time = 0.0
        for item in results:
            samples = item.get(resource_key, [])
            if samples:
                for sample in samples:
                    all_values.append(float(sample[metric_index]))
                    t = float(sample[0])
                    max_time = max(max_time, t)
        if not all_values:
            parts.append(
                f'<text x="{plot_x}" y="{chart_top + chart_height // 2}" '
                f'class="axis">No resource data recorded</text>'
            )
            return "\n".join(parts), ts_panel_height

        max_time = max(max_time, 1.0)
        value_max = max(max(all_values), 1.0 if metric_index == 1 else 0.1)

        for tick in range(5):
            y_pos = chart_bottom - int(chart_height * tick / 4)
            tick_value = value_max * tick / 4
            tick_label = (
                f"{tick_value:.0f}" if metric_index == 1 else f"{tick_value:.2f}"
            )
            parts.append(
                f'<line x1="{plot_x}" y1="{y_pos}" x2="{plot_x + plot_width}" '
                f'y2="{y_pos}" class="grid"/>'
            )
            parts.append(
                f'<text x="{plot_x - 8}" y="{y_pos + 4}" text-anchor="end" '
                f'class="axis">{tick_label}</text>'
            )

        parts.append(
            f'<text x="{plot_x - 8}" y="{chart_top - 14}" text-anchor="end" '
            f'class="axis">{html.escape(metric_name)} ({html.escape(unit)})</text>'
        )

        for tick in range(5):
            x = plot_x + int(plot_width * tick / 4)
            parts.append(
                f'<text x="{x}" y="{chart_bottom + 16}" text-anchor="middle" '
                f'class="axis">{max_time * tick / 4:.1f}s</text>'
            )

        for index, item in enumerate(results):
            samples = item.get(resource_key, [])
            if not samples:
                continue
            method = str(item["method"])
            color = colors.get(method, "#666")
            encrypted = bool(item["encrypted"])
            dash = "6,3" if encrypted else ""
            label = f"{method} - {'encrypted' if encrypted else 'plain'}"
            if multiple_caches:
                label += f" - {item['cache']}"
            line_class = "resource-line"
            interaction = ""
            if series_prefix is not None:
                line_class += " ram-line"
                interaction = (
                    f' data-series="{series_prefix}-{index}" tabindex="0" role="img"'
                    f' aria-label="{html.escape(label)}"'
                )

            def _to_px(t: float, value: float) -> tuple[int, int]:
                x = plot_x + int(plot_width * t / max_time) if max_time > 0 else plot_x
                y = chart_bottom - int(chart_height * value / value_max)
                return x, y

            points = " ".join(
                f"{_to_px(float(sample[0]), float(sample[metric_index]))[0]},"
                f"{_to_px(float(sample[0]), float(sample[metric_index]))[1]}"
                for sample in samples
            )
            parts.append(
                f'<polyline class="{line_class}" data-tool="{html.escape(method)}"'
                f'{interaction} points="{points}" fill="none" stroke="{color}" '
                f'stroke-width="1.5" stroke-dasharray="{dash}"/>'
            )

        if series_prefix is None:
            parts.append(
                f'<text x="{plot_x}" y="{chart_bottom + 36}" class="axis" font-weight="600">'
                "Line colour = archive format; solid = plain, dashed = encrypted</text>"
            )
            return "\n".join(parts), ts_panel_height

        legend_columns = 3
        legend_column_width = (width - plot_x - 24) // legend_columns
        legend_row_height = 24
        parts.append(f'<g class="ram-legend" role="group" aria-label="{html.escape(title)} legend">')
        legend_index = 0
        for index, item in enumerate(results):
            if not item.get(resource_key, []):
                continue
            row, column = divmod(legend_index, legend_columns)
            entry_x = plot_x + column * legend_column_width
            entry_y = chart_bottom + 40 + row * legend_row_height
            method = str(item["method"])
            color = colors.get(method, "#666")
            encrypted = bool(item["encrypted"])
            dash = "6,3" if encrypted else ""
            label = f"{method} - {'encrypted' if encrypted else 'plain'}"
            if multiple_caches:
                label += f" - {item['cache']}"
            parts.append(
                f'<g class="ram-legend-entry" data-tool="{html.escape(method)}" '
                f'data-series="{series_prefix}-{index}" tabindex="0" role="img" '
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
            legend_index += 1
        parts.append("</g>")
        legend_rows = (legend_index + legend_columns - 1) // legend_columns
        panel_height = ts_panel_height + 20 + max(0, legend_rows - 1) * legend_row_height
        return "\n".join(parts), panel_height

    archive_panel = chart_panel(
        "Archive size",
        "archive_bytes",
        "MiB",
        top,
        1024 * 1024,
        items=archive_items,
        show_cache=False,
    )
    compression_panel = chart_panel(
        "Compression time",
        "compression_max_seconds",
        "s",
        top + archive_panel_height,
        minimum_key="compression_min_seconds",
        maximum_key="compression_max_seconds",
    )
    extraction_panel = chart_panel(
        "Extraction time",
        "extraction_max_seconds",
        "s",
        top + archive_panel_height + bar_panel_height,
        minimum_key="extraction_min_seconds",
        maximum_key="extraction_max_seconds",
    )
    partial_extraction_panel = chart_panel(
        "Extraction time (3 files)",
        "partial_extraction_max_seconds",
        "s",
        top + archive_panel_height + bar_panel_height * 2,
        minimum_key="partial_extraction_min_seconds",
        maximum_key="partial_extraction_max_seconds",
    )
    resources_y = top + archive_panel_height + bar_panel_height * 3 + 10
    resource_panels: list[str] = []
    next_resource_y = resources_y
    resource_specs = [
        ("CPU during compression", "compression_resources", 1, "CPU", "%", None),
        (
            "RAM during compression",
            "compression_resources",
            2,
            "RAM",
            "GiB",
            "ram-compression",
        ),
        ("CPU during extraction", "extraction_resources", 1, "CPU", "%", None),
        (
            "RAM during extraction",
            "extraction_resources",
            2,
            "RAM",
            "GiB",
            "ram-extraction",
        ),
    ]
    for title, key, index, name, unit, prefix in resource_specs:
        panel, panel_height = _resource_panel(
            title, key, index, name, unit, next_resource_y, series_prefix=prefix
        )
        resource_panels.append(panel)
        next_resource_y += panel_height
    height = next_resource_y + 40
    # Removed extraneous closing parenthesis
    metadata = [
        '<text x="24" y="24" class="heading">Benchmark system</text>',
        (
            f'<text x="24" y="46" class="metadata">'
            f"Operating system: {html.escape(hardware.operating_system)}</text>"
        ),
        f'<text x="24" y="64" class="metadata">{html.escape(cpu_summary)}</text>',
    ]
    metadata.extend(
        f'<text x="24" y="{82 + index * 18}" class="metadata">'
        f"{html.escape(summary)}</text>"
        for index, summary in enumerate(storage_summaries)
    )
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
        f'<title id="title">{html.escape(OS_TAG)} {html.escape(ARCH_TAG)} archive benchmark charts</title>\n'
        f'<desc id="description">Archive size, compression time, full and three-file '
        f"extraction time, CPU utilisation, and RAM usage "
        f"for archive formats with and without encryption, with hot and cold file caches where available. Source size: "
        f"{source_bytes / (1024 * 1024):.1f} MiB. Operating system: "
        f"{html.escape(hardware.operating_system)}. {html.escape(cpu_summary)}. "
        f'{html.escape("; ".join(storage_summaries))}</desc>\n'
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
        + archive_panel
        + "\n"
        + compression_panel
        + "\n"
        + extraction_panel
        + "\n"
        + partial_extraction_panel
        + "\n"
        + "\n".join(resource_panels)
        + "\n"
        + interactive_script
        + "</svg>\n"
    )


def benchmark_result_postfix(cpu_model: str, github_actions: bool | None = None) -> str:
    normalized_cpu = re.sub(r"[^a-z0-9]+", " ", cpu_model.casefold())
    if re.search(r"\bryzen(?:\s+tm)?\s+5\b", normalized_cpu):
        cpu_postfix = "-ryzen5"
    elif re.search(r"\bryzen(?:\s+tm)?\s+7\b", normalized_cpu):
        cpu_postfix = "-ryzen7"
    elif re.search(r"\bcore(?:\s+tm)?\s+i3\b", normalized_cpu):
        cpu_postfix = "-core-i3"
    elif re.search(r"\bcore(?:\s+tm)?\s+i5\b", normalized_cpu):
        cpu_postfix = "-core-i5"
    elif re.search(r"\bcore(?:\s+tm)?\s+i7\b", normalized_cpu):
        cpu_postfix = "-core-i7"
    elif re.search(r"\bcore(?:\s+tm)?\s+(?:u7|ultra\s+7)\b", normalized_cpu):
        cpu_postfix = "-core-u7"
    else:
        cpu_postfix = ""

    if github_actions is None:
        github_actions = (
            os.environ.get("GITHUB_ACTIONS", "").strip().casefold() == "true"
        )
    return f"{cpu_postfix}-gh" if github_actions else cpu_postfix


def benchmark_result_paths(
    dataset_name: str, cpu_model: str, output_dir: Path | None = None
) -> tuple[Path, Path]:
    postfix = f"{benchmark_result_postfix(cpu_model)}-{dataset_name}"
    report_path = REPORT_PATH.with_name(
        f"{REPORT_PATH.stem}{postfix}{REPORT_PATH.suffix}"
    )
    chart_path = CHART_PATH.with_name(f"{CHART_PATH.stem}{postfix}{CHART_PATH.suffix}")
    if output_dir is not None:
        report_path = output_dir / report_path.name
        chart_path = output_dir / chart_path.name
    return report_path, chart_path


def write_report(
    results: list[dict[str, object]],
    source_bytes: int,
    source_files: int,
    symlink_count: int,
    tools: dict[str, str],
    notes: list[str],
    dataset_name: str = SOURCE_NAME,
    partial_files: tuple[str, ...] = PARTIAL_FILES,
    iterations: int | None = None,
    output_dir: Path | None = None,
) -> tuple[Path, Path]:
    hardware = collect_benchmark_hardware()
    report_path, chart_path = benchmark_result_paths(
        dataset_name, hardware.cpu_model, output_dir
    )
    report_path.parent.mkdir(parents=True, exist_ok=True)
    chart_path.parent.mkdir(parents=True, exist_ok=True)
    source_archive = (TESTDATA / f"{dataset_name}.zar").resolve()
    try:
        source_link = quote(
            Path(relpath(source_archive, report_path.parent.resolve())).as_posix()
        )
    except ValueError:
        source_link = source_archive.as_uri()
    chart_path.write_text(svg_chart(results, source_bytes, hardware), encoding="utf-8")
    timestamp = dt.datetime.now(dt.UTC).astimezone().isoformat(timespec="seconds")
    logical_cores = os.cpu_count() or "unknown"
    storage_lines = "\n".join(
        f"- Benchmark storage ({storage.location}): {storage.media_type}; "
        f"model: {storage.model}; device: {storage.device}"
        for storage in hardware.storage
    )

    def _winner_indices(
        selector: Callable[[dict[str, object]], float | int | None],
    ) -> set[int]:
        groups: dict[str, list[tuple[int, dict[str, object]]]] = {}
        for index, item in enumerate(results):
            groups.setdefault(str(item["method"]), []).append((index, item))
        winners: set[int] = set()
        for group in groups.values():
            values: list[tuple[int, float | int]] = []
            for index, item in group:
                if item.get("failures"):
                    continue
                value = selector(item)
                if value is not None:
                    values.append((index, value))
            if not values:
                continue
            best = min(value for _, value in values)
            winners.update(index for index, value in values if value == best)
        return winners

    def _average_ram(item: dict[str, object], key: str) -> float | None:
        samples = item.get(key, [])
        if not samples:
            return None
        return sum(float(sample[2]) for sample in samples) / len(samples)

    size_winners = _winner_indices(lambda item: item.get("archive_bytes"))
    compression_min_winners = _winner_indices(
        lambda item: item.get("compression_min_seconds")
    )
    compression_max_winners = _winner_indices(
        lambda item: item.get("compression_max_seconds")
    )
    extraction_min_winners = _winner_indices(
        lambda item: item.get("extraction_min_seconds")
    )
    extraction_max_winners = _winner_indices(
        lambda item: item.get("extraction_max_seconds")
    )
    partial_min_winners = _winner_indices(
        lambda item: item.get("partial_extraction_min_seconds")
    )
    partial_max_winners = _winner_indices(
        lambda item: item.get("partial_extraction_max_seconds")
    )
    compression_ram_winners = _winner_indices(
        lambda item: _average_ram(item, "compression_resources")
    )
    extraction_ram_winners = _winner_indices(
        lambda item: _average_ram(item, "extraction_resources")
    )

    def _marked(value: str, winner: bool) -> str:
        return f"**{value}**" if winner else value

    def _format_resource(key: str, item: dict[str, object], ram_winner: bool) -> str:
        samples = item.get(key, [])
        if not samples:
            return "N/A"
        cpu_vals = [s[1] for s in samples]
        ram_vals = [s[2] for s in samples]
        ram = _marked(f"{sum(ram_vals) / len(ram_vals):.2f} GiB", ram_winner)
        return f"{sum(cpu_vals) / len(cpu_vals):.0f} % / {ram}"

    def _fmt_bytes(n: int) -> str:
        if n < 1024:
            return f"{n} B"
        if n < 1024 * 1024:
            return f"{n / 1024:.1f} KiB"
        return f"{n / (1024 * 1024):.1f} MiB"

    table_rows = []
    failure_details = []
    for index, item in enumerate(results):
        encryption = "Yes" if item["encrypted"] else "No"
        failures = item.get("failures", [])
        if failures:
            table_rows.append(
                f"| {item['method']} | {encryption} | {item['cache']} | "
                "FAILED | - | - | - | - | - | - |"
            )
            for failure in failures:
                label = (
                    f"{item['method']} (encrypted={item['encrypted']}, {item['cache']} cache), "
                    f"run {failure['run']}, {failure['phase']}"
                )
                failure_details.append(
                    f"<details><summary>{html.escape(label)}: FAILED</summary>\n"
                    f"<pre>{html.escape(failure['error'])}</pre>\n</details>"
                )
            continue
        size_mib = int(item["archive_bytes"]) / (1024 * 1024)
        compression_min = float(item["compression_min_seconds"])
        compression_max = float(item["compression_max_seconds"])
        extraction_min = float(item["extraction_min_seconds"])
        extraction_max = float(item["extraction_max_seconds"])
        compression_speed_min = source_bytes / 1024 / 1024 / compression_max
        compression_speed_max = source_bytes / 1024 / 1024 / compression_min
        extraction_speed_min = source_bytes / 1024 / 1024 / extraction_max
        extraction_speed_max = source_bytes / 1024 / 1024 / extraction_min
        compression_resources = _format_resource(
            "compression_resources", item, index in compression_ram_winners
        )
        extraction_resources = _format_resource(
            "extraction_resources", item, index in extraction_ram_winners
        )
        table_rows.append(
            "| {method} | {encrypted} | {cache} | {size} MiB | "
            "{compress_min}-{compress_max} s "
            "({compress_speed_min:.1f}-{compress_speed_max:.1f} MiB/s) | "
            "{extract_min}-{extract_max} s "
            "({extract_speed_min:.1f}-{extract_speed_max:.1f} MiB/s) | "
            "{partial_min}-{partial_max} s | {partial_temp} | "
            "{compression_resources} | {extraction_resources} |".format(
                method=item["method"],
                cache=item["cache"],
                encrypted=encryption,
                size=_marked(f"{size_mib:.1f}", index in size_winners),
                compress_min=_marked(
                    f"{compression_min:.2f}", index in compression_min_winners
                ),
                compress_max=_marked(
                    f"{compression_max:.2f}", index in compression_max_winners
                ),
                compress_speed_min=compression_speed_min,
                compress_speed_max=compression_speed_max,
                extract_min=_marked(
                    f"{extraction_min:.2f}", index in extraction_min_winners
                ),
                extract_max=_marked(
                    f"{extraction_max:.2f}", index in extraction_max_winners
                ),
                extract_speed_min=extraction_speed_min,
                extract_speed_max=extraction_speed_max,
                partial_min=_marked(
                    f"{float(item['partial_extraction_min_seconds']):.3f}",
                    index in partial_min_winners,
                ),
                partial_max=_marked(
                    f"{float(item['partial_extraction_max_seconds']):.3f}",
                    index in partial_max_winners,
                ),
                partial_temp=_fmt_bytes(int(item["partial_temp_bytes"])),
                compression_resources=compression_resources,
                extraction_resources=extraction_resources,
            )
        )
    tool_lines = "\n".join(
        f"- `{name}`: `{version}`" for name, version in tools.items()
    )
    zarlib_renames = [
        int(item.get("renamed_paths", 0))
        for item in results
        if item["method"] == "zarlib" and not item.get("failures")
    ]
    collision_note = ""
    if zarlib_renames:
        collision_note = (
            f"During its {len(zarlib_renames)} extraction run(s), `zarlib` renamed "
            f"{sum(zarlib_renames)} path(s) total"
        )
        if len(set(zarlib_renames)) == 1:
            collision_note += f" ({zarlib_renames[0]} per run)"
        collision_note += " due to case-folded collisions; generated suffixes are normalized only for comparison."
    dataset_description = DATASET_DESCRIPTIONS[dataset_name]
    repetitions = (
        f"Compression and extraction are measured "
        f"{'once' if iterations == 1 else f'{iterations} times'} per configuration."
        if iterations is not None
        else "Compression and extraction are measured twice per hot-cache configuration "
        "and once per cold-cache configuration."
    )
    report_path.write_text(
        f"""# {dataset_name} {'Precompiled Kernel ' if dataset_name == KERNEL_NAME else ''}Archive Benchmark

Run date: {timestamp}
- Operating system: {hardware.operating_system}
- CPU: {hardware.cpu_model} ({platform.machine()}, {logical_cores} logical cores)
{storage_lines}

<object data="./{chart_path.name}" type="image/svg+xml" aria-label="Interactive archive benchmark charts">
![Host OS, CPU and storage information, archive size, compression time, full and three-file extraction times, and separate CPU and RAM charts](./{chart_path.name})
</object>

[Open the interactive chart directly](./{chart_path.name}). Hover over or focus a bar to highlight other results for the same tool across all panels.

## Results

Source: [`{dataset_name}.zar`]({source_link})
Dataset: {dataset_description}
Uncompressed source size: {source_bytes / (1024 * 1024):.1f} MiB
Regular files verified: {source_files:,}
Symbolic links excluded from path/size verification: {symlink_count}

| Format | Encryption | Cache | Archive size | Compression (min-max) | Extraction (min-max) | Extract 3 files (min-max) | Temp space (3 files) | CPU / RAM (compress) | CPU / RAM (extract) |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
{chr(10).join(table_rows)}

**Bold values mark winners within each archive format:** smallest archive, lowest timing minima and maxima (evaluated independently), and lowest average RAM in each phase across cache and encryption variants. Ties are all highlighted; FAILED and N/A values are excluded.

{chr(10).join(failure_details)}

"Extract 3 files" is the time to extract only {", ".join(f"`{m}`" for m in partial_files)}
from the archive (for encrypted tar/tar.gz this includes decrypting the archive). "Temp space"
is the peak disk usage of the extraction output and the runner's temporary
directory during that extraction minus the size of the extracted files, sampled
every 5 ms (the maximum over all runs). Temporary files outside these
directories (e.g. in the system temp directory) are not captured.

Throughput uses the uncompressed regular-file size. Each extraction was run into
a freshly emptied `testresults/extracted/` directory, then checked against the source tree
for matching regular-file paths and sizes. {collision_note} The results
directory was emptied again after each check. Symlink entries are excluded
from verification. `zarlib` stores links but does not restore them by default;
on POSIX, ZIP and tar restore links, and 7z may skip unsafe relative links
during extraction, as noted above. Windows datasets are extracted without links.

CPU utilisation and RAM consumption were sampled at 1-second intervals during
each compression and extraction operation using `psutil`. CPU is system-wide;
RAM is the summed resident set size (RSS) of the archiver process and its
children, excluding the runner and unrelated processes. Shared memory may be
counted more than once. Samples are taken only while a benchmark process is
running; short operations may have no samples and are shown as N/A. The table
shows the average CPU % and RAM GiB across available samples for each phase.
Runtime values show
the minimum and maximum measured time for each phase. The charts plot full
extraction times and the times to extract the three selected files separately.
The time-series charts plot CPU and RAM on separate axes for compression and
extraction, with one line per archive format (solid = plain, dashed = encrypted).
The CPU model and operating system are collected from the host. Storage details
describe the volumes holding the source/archive files and extraction output.
On Linux, visible backing block devices are followed through layered storage.
The operating system may not expose physical media; such cases are identified
as unknown or non-rotational/possibly virtual.

## Method

- **Cache state**: `hot` runs read every file of the source tree (and, before
  extraction, the archive) once before the measured operation. `cold` runs drop
  the operating system file cache before every measured operation: `sync` plus
  writing `3` to `/proc/sys/vm/drop_caches` on Linux (root required), or
  `RAMMap.exe -Et` on Windows (elevation required). Cold runs are skipped with
  a warning when the privileges are missing.
{chr(10).join(notes)}
- `zarlib`: `zarc` release build, default Zstandard compression level 3;
  encrypted runs use AES-256-GCM and the default header-and-data scope.
- `zip`: Info-ZIP recursive DEFLATE at level 6, storing symlinks as links on POSIX.
  Encrypted runs use the implementation's standard ZipCrypto mode
  (legacy/weak encryption).
- `7z-zstd`: 7z format with the Zstandard codec at level 3 (only run when the
  installed 7-Zip supports it, e.g. 7-Zip-zstd); otherwise like `7z`.
- `7z`: 7z format with LZMA2 at level 5. Encrypted runs use AES-256 and
  encrypted headers; symlinks are stored as links. The 7-Zip CLI accepts
  passwords only as a command-line switch; this runner generates a temporary
  random password and never saves it. During extraction, 7-Zip rejects
  relative symlink targets containing parent components; the runner
  accepts only the expected warnings for those source links and still
  verifies every regular file.
- `tar`: GNU tar without compression (a pure archiving baseline). The
  encrypted run times tar plus OpenSSL CMS AES-256-GCM encryption and is
  decrypted before extraction, like `tar.gz`.
- `rar`: RAR command-line archiver at RAR compression level 5. Encrypted runs
  use `-hp` to encrypt both file data and archive headers; the temporary password
  is supplied through a hidden terminal prompt, not a process argument.
- `tar.gz`: GNU tar with gzip's default compression level. Since tar.gz has no
  built-in encryption, the encrypted run times tar/gzip plus OpenSSL CMS
  AES-256-GCM encryption. It is decrypted before extraction. A temporary
  self-signed RSA certificate is used to wrap the CMS content key; the
  temporary private key is deleted when the benchmark exits.
- {repetitions} The report shows the minimum and
  maximum runtime across those runs. If an archiver command fails in any
  repetition, its configuration is marked FAILED and its error is shown above;
  other runs continue. The runner waits 3 seconds between
  benchmark runs; this delay is not included in the measured operation times.
  Build time, source download/extraction, and post-extraction verification are
  also excluded from the measured operation times.

## Tool versions

{tool_lines}

The generated archives and temporary key material are removed after the run.
The source ZAR archives remain in `testdata/`; extracted source trees remain in
`testresults/datasets/`.
""",
        encoding="utf-8",
    )
    return report_path, chart_path


def wait_between_benchmark_runs(previous_run_completed: bool) -> None:
    if previous_run_completed:
        print(
            f"Waiting {BENCHMARK_RUN_DELAY_SECONDS} seconds before the next "
            "benchmark run..."
        )
        time.sleep(BENCHMARK_RUN_DELAY_SECONDS)


@dataclass
class BenchmarkRunResult:
    compression_seconds: float
    extraction_seconds: float
    partial_extraction_seconds: float
    archive_bytes: int
    partial_temp_bytes: int
    renamed_paths: int
    compression_resources: list[tuple[float, float, float]]
    extraction_resources: list[tuple[float, float, float]]

    def __post_init__(self) -> None:
        def valid_measurement(value: object) -> bool:
            return (
                isinstance(value, (int, float))
                and not isinstance(value, bool)
                and math.isfinite(value)
                and value >= 0
            )

        for name in (
            "compression_seconds",
            "extraction_seconds",
            "partial_extraction_seconds",
        ):
            if not valid_measurement(getattr(self, name)):
                raise ValueError(f"{name} must be a finite, nonnegative number")
        for name in ("archive_bytes", "partial_temp_bytes", "renamed_paths"):
            value = getattr(self, name)
            if type(value) is not int or value < 0:
                raise ValueError(f"{name} must be a nonnegative integer")
        for name in ("compression_resources", "extraction_resources"):
            samples = getattr(self, name)
            if not isinstance(samples, list) or any(
                not isinstance(sample, (tuple, list))
                or len(sample) != 3
                or not all(valid_measurement(value) for value in sample)
                for sample in samples
            ):
                raise ValueError(f"{name} must contain timestamp, CPU, and RAM samples")
            setattr(
                self, name, [(sample[0], sample[1], sample[2]) for sample in samples]
            )


@dataclass
class BenchmarkRunFailure:
    phase: str
    error: str

    def __post_init__(self) -> None:
        if self.phase not in ("compression", "full extraction", "selected extraction"):
            raise ValueError("invalid failure phase")
        if not isinstance(self.error, str) or not self.error:
            raise ValueError("missing failure details")


def load_benchmark_run(
    test_name: str, context: dict[str, object]
) -> BenchmarkRunResult | BenchmarkRunFailure | None:
    paths = [
        path
        for path in BENCHMARK_CACHE_DIR.glob(f"*-{test_name}.json")
        if path.name.partition("-")[2] == f"{test_name}.json"
    ]
    if not paths:
        return None
    if len(paths) != 1:
        raise RuntimeError(f"Multiple benchmark cache files found for {test_name}")
    path = paths[0]
    try:
        payload = json.loads(path.read_text(encoding="utf-8"))
        if (
            not isinstance(payload, dict)
            or payload.get("test") != test_name
            or payload.get("context") != context
        ):
            raise ValueError("test, platform, source, or tool versions do not match")
        result = payload.get("result")
        if not isinstance(result, dict):
            raise ValueError("missing run results")
        if "error" in result:
            return BenchmarkRunFailure(**result)
        return BenchmarkRunResult(**result)
    except (ValueError, TypeError, OverflowError) as error:
        raise RuntimeError(
            f"Invalid benchmark cache {path}: {error}. "
            "Remove the cache file to rerun this test."
        ) from error


def save_benchmark_run(
    progress_number: int,
    test_name: str,
    context: dict[str, object],
    result: BenchmarkRunResult | BenchmarkRunFailure,
) -> None:
    path = BENCHMARK_CACHE_DIR / f"{progress_number:03d}-{test_name}.json"
    temporary: Path | None = None
    try:
        with tempfile.NamedTemporaryFile(
            mode="w",
            encoding="utf-8",
            dir=BENCHMARK_CACHE_DIR,
            prefix=f".{path.stem}-",
            suffix=".tmp",
            delete=False,
        ) as output:
            temporary = Path(output.name)
            json.dump(
                {"test": test_name, "context": context, "result": asdict(result)},
                output,
                allow_nan=False,
                indent=2,
            )
            output.write("\n")
        temporary.replace(path)
    finally:
        if temporary is not None:
            temporary.unlink(missing_ok=True)


def _is_lfs_pointer(path: Path) -> bool:
    with path.open("rb") as source:
        return source.read(64).startswith(b"version https://git-lfs.github.com/spec/v1")


def ensure_dataset_archive(binary: Path, dataset_name: str) -> Path:
    if dataset_name not in DATASET_PARTIAL_FILES:
        raise ValueError(f"Unknown benchmark dataset: {dataset_name}")
    TESTDATA.mkdir(parents=True, exist_ok=True)
    archive = TESTDATA / f"{dataset_name}.zar"
    if archive.is_symlink():
        raise RuntimeError(f"Refusing symlinked benchmark dataset archive: {archive}")
    if not archive.is_file() or _is_lfs_pointer(archive):
        temporary = archive.with_name(f".{archive.name}.download")
        if temporary.is_symlink():
            raise RuntimeError(f"Refusing symlinked benchmark download: {temporary}")
        try:
            url = f"{DATASET_URL}/{archive.name}"
            print(f"Downloading {url}", flush=True)
            try:
                urllib.request.urlretrieve(url, temporary)
            except urllib.error.URLError as error:
                raise RuntimeError(
                    f"Could not download {archive.name} from {url}. "
                    "Ensure the archive and its Git LFS object are published."
                ) from error
            if _is_lfs_pointer(temporary):
                raise RuntimeError(
                    f"Download returned a Git LFS pointer instead of {archive.name}"
                )
            run_command([str(binary), "info", "--no-config", str(temporary)])
            temporary.replace(archive)
        finally:
            temporary.unlink(missing_ok=True)
    else:
        run_command([str(binary), "info", "--no-config", str(archive)])
    return archive


def ensure_dataset_source(binary: Path, dataset_name: str) -> Path:
    archive = ensure_dataset_archive(binary, dataset_name)
    with archive.open("rb") as source:
        archive_hash = hashlib.file_digest(source, "sha256").hexdigest()

    if DATASET_DIR.is_symlink():
        raise RuntimeError(
            f"Refusing symlinked benchmark dataset directory: {DATASET_DIR}"
        )
    DATASET_DIR.mkdir(parents=True, exist_ok=True)
    source_dir = DATASET_DIR / dataset_name
    marker = DATASET_DIR / f".{dataset_name}.archive-sha256"
    if source_dir.is_symlink() or marker.is_symlink():
        raise RuntimeError(
            f"Refusing symlinked benchmark dataset state for {dataset_name}"
        )
    if (
        source_dir.is_dir()
        and marker.is_file()
        and marker.read_text(encoding="ascii").strip() == archive_hash
    ):
        print(f"Reusing extracted benchmark dataset: {source_dir}")
        return source_dir

    with tempfile.TemporaryDirectory(
        prefix=f".{dataset_name}-", dir=DATASET_DIR
    ) as temporary:
        command = [
            str(binary),
            "extract",
            "--no-config",
            "--collision",
            "rename",
        ]
        if os.name == "posix":
            command.append("--symlinks")
        command.extend([str(archive), "--output", temporary])
        run_command(command, cwd=TESTRESULTS)
        archive_root = "linux-6.18.67" if dataset_name == KERNEL_NAME else dataset_name
        extracted_source = Path(temporary) / archive_root
        if not extracted_source.is_dir():
            raise RuntimeError(
                f"Dataset archive {archive} did not extract {archive_root}/"
            )
        if (
            dataset_name == KERNEL_NAME
            and not (extracted_source / "init" / "main.o").is_file()
        ):
            raise RuntimeError(
                f"Precompiled Linux kernel archive is missing {archive_root}/init/main.o"
            )
        if source_dir.exists():
            _rmtree_with_retry(source_dir)
        _replace_dataset_with_retry(extracted_source, source_dir)
    marker.write_text(f"{archive_hash}\n", encoding="ascii")
    return source_dir


def run_benchmarks(
    tools: dict[str, str],
    cargo: str,
    mode: str = "both",
    accept_eula: bool = False,
    dataset_name: str | list[str] | None = None,
    archivers: list[str] | None = None,
    iterations: int | None = None,
    output_dir: Path | None = None,
) -> bool:
    selected_datasets = None
    if dataset_name is not None:
        selected_datasets = (
            {dataset_name} if isinstance(dataset_name, str) else set(dataset_name)
        )
    unknown_datasets = (selected_datasets or set()) - {name for name, _ in DATASETS}
    if unknown_datasets or selected_datasets == set():
        raise ValueError(
            f"Unknown or empty benchmark dataset selection: {dataset_name}"
        )
    if archivers is not None and (not archivers or set(archivers) - set(ARCHIVERS)):
        raise ValueError(f"Unknown or empty archiver selection: {archivers}")
    if iterations is not None and (type(iterations) is not int or iterations < 1):
        raise ValueError("iterations must be a positive integer")
    if output_dir is not None:
        resolved_output = output_dir.resolve()
        for scratch_dir in (
            ARCHIVE_DIR,
            EXTRACTION_DIR,
            DATASET_DIR,
            BENCHMARK_CACHE_DIR,
        ):
            if resolved_output.is_relative_to(scratch_dir.resolve()):
                raise ValueError(
                    f"Benchmark output cannot be inside scratch directory: {scratch_dir}"
                )
        output_dir.mkdir(parents=True, exist_ok=True)
    datasets_to_run = [
        (name, partial_files)
        for name, partial_files in DATASETS
        if selected_datasets is None or name in selected_datasets
    ]

    caches, rammap = resolve_cache_modes(mode, accept_eula)
    if TESTRESULTS.is_symlink():
        raise RuntimeError(
            f"Refusing symlinked benchmark results directory: {TESTRESULTS}"
        )
    TESTRESULTS.mkdir(parents=True, exist_ok=True)
    with report_progress("Building release zarc"):
        binary = build_zarc(cargo)
    with report_progress("Preparing benchmark datasets"):
        datasets = [
            (ensure_dataset_source(binary, dataset_name), partial_files)
            for dataset_name, partial_files in datasets_to_run
        ]
    successful = True
    for dataset_dir, partial_files in datasets:
        dataset_successful = _run_benchmark_dataset(
            tools,
            binary,
            caches,
            rammap,
            accept_eula,
            dataset_dir,
            partial_files=partial_files,
            archivers=archivers,
            iterations=iterations,
            output_dir=output_dir,
        )
        successful = dataset_successful and successful
    if BENCHMARK_CACHE_DIR.is_symlink():
        raise RuntimeError(
            f"Refusing to clean symlinked benchmark cache: {BENCHMARK_CACHE_DIR}"
        )

    def selected_cache(test_name: str) -> bool:
        if (
            selected_datasets is None
            and archivers is None
            and iterations is None
            and mode == "both"
        ):
            return True
        if not test_name.endswith(".json"):
            return False
        for name, _ in datasets_to_run:
            for method in (ARCHIVERS if archivers is None else set(archivers)):
                for cache in caches:
                    for encrypted in (False, True):
                        prefix = (
                            f"{name}-{method}-{'encrypted' if encrypted else 'plain'}-"
                            f"{cache}-run-"
                        )
                        if test_name.startswith(prefix) or test_name.startswith(
                            f".{prefix}"
                        ):
                            cached_prefix = (
                                prefix if test_name.startswith(prefix) else f".{prefix}"
                            )
                            run = test_name[len(cached_prefix) : -len(".json")]
                            limit = (
                                iterations
                                if iterations is not None
                                else (2 if cache == "hot" else 1)
                            )
                            return run.isdecimal() and 1 <= int(run) <= limit
        return False

    for cached_file in BENCHMARK_CACHE_DIR.iterdir():
        cache_test_name = cached_file.name.removeprefix(".").partition("-")[2]
        if selected_cache(cache_test_name) and (
            cached_file.is_file() or cached_file.is_symlink()
        ):
            cached_file.unlink()
    print("Cleared benchmark result cache.", flush=True)
    return successful


def _run_benchmark_dataset(
    tools: dict[str, str],
    binary: Path,
    caches: list[str],
    rammap: Path | None,
    accept_eula: bool,
    source_dir: Path,
    partial_files: tuple[str, ...] = PARTIAL_FILES,
    archivers: list[str] | None = None,
    iterations: int | None = None,
    output_dir: Path | None = None,
) -> bool:
    with report_progress("Scanning source files"):
        expected, symlinks, source_bytes = source_manifest(source_dir)
    if not expected or not source_bytes:
        raise RuntimeError(f"No regular source files were found in {source_dir}")
    if source_dir.name == KERNEL_NAME and not any(
        path == "init/main.o" and size > 0 for path, size in expected
    ):
        raise RuntimeError(
            f"Precompiled Linux kernel dataset is missing a nonempty init/main.o: {source_dir}"
        )
    with report_progress("Fingerprinting source files"):
        source_hash = source_fingerprint(source_dir)
    print(
        f"Benchmarking {source_dir.name} at {source_dir}: "
        f"{len(expected):,} files ({source_bytes / (1024 * 1024):.1f} MiB)"
    )

    requested = set(ARCHIVERS if archivers is None else archivers)
    zstd_supported = (
        seven_zip_supports_zstd(tools["7z"])
        if "7z-zstd" in requested and "7z" in tools
        else False
    )
    if archivers is not None and "7z-zstd" in requested and not zstd_supported:
        raise RuntimeError(
            "The selected 7z-zstd archiver requires 7-Zip with Zstandard support"
        )
    if (
        archivers is not None
        and "zip" in requested
        and not {"zip", "unzip"} <= tools.keys()
    ):
        raise RuntimeError("The selected zip archiver requires zip and unzip")
    if archivers is not None and requested & {"7z", "7z-zstd"} and "7z" not in tools:
        raise RuntimeError("The selected 7z archiver requires 7-Zip")
    if archivers is not None and requested & {"tar", "tar.gz"} and "tar" not in tools:
        raise RuntimeError("The selected tar archiver requires tar")
    if (
        archivers is not None
        and "rar" in requested
        and not {"rar", "unrar"} <= tools.keys()
    ):
        raise RuntimeError("The selected rar archiver requires rar and unrar")
    methods = tuple(
        method
        for method in ARCHIVERS
        if method in requested
        if method != "zip" or ("zip" in tools and "unzip" in tools)
        if method != "rar" or ("rar" in tools and "unrar" in tools)
        if method != "7z-zstd" or zstd_supported
    )
    notes: list[str] = []
    if "rar" in requested:
        if not {"rar", "unrar"} <= tools.keys():
            notes.append("- `rar`/`unrar` are unavailable; RAR benchmarks are skipped.")
        elif symlinks:
            notes.append("- RAR archives do not preserve all source symbolic links.")
    if "7z-zstd" in requested and not zstd_supported:
        notes.append(
            "- The installed 7-Zip does not support the zstd codec (only forks such as "
            "7-Zip-zstd do); the `7z-zstd` benchmark is skipped."
        )
    skipped = (
        {("zarlib", True)}
        if "zarlib" in methods and os.name not in ("posix", "nt")
        else set()
    )
    if skipped:
        notes.append(
            "- `zarlib` encrypted runs are skipped on this platform because `zarc` "
            "requires a POSIX terminal or Windows standard input for passwords."
        )
    if os.name != "posix" and "zip" in methods:
        notes.append(
            "- On this platform `zip`/`unzip` receive the password with `-P` "
            "instead of an interactive prompt."
        )
    has_openssl = "openssl" in tools
    if not has_openssl and requested & {"tar", "tar.gz"}:
        notes.append(
            "- `openssl` was not found on PATH; encrypted tar/tar.gz benchmarks "
            "are skipped."
        )
        for method in ("tar", "tar.gz"):
            skipped.add((method, True))
    if archivers is None and symlinks and "rar" in methods:
        skipped.add(("rar", False))
        skipped.add(("rar", True))
    if os.name != "posix" and "rar" in methods:
        notes.append(
            "- RAR encrypted benchmarks are skipped outside POSIX because the "
            "runner's password prompt automation requires a POSIX pseudo-terminal."
        )
        skipped.add(("rar", True))
    results: list[dict[str, object]] = []
    versions = tool_versions({**tools, "zarc": str(binary)})
    cache_context: dict[str, object] = {
        "schema_version": 6,
        "os": OS_TAG,
        "architecture": ARCH_TAG,
        "source": source_dir.name,
        "source_bytes": source_bytes,
        "source_files": len(expected),
        "source_symlinks": len(symlinks),
        "source_sha256": source_hash,
        "versions": versions,
    }
    if BENCHMARK_CACHE_DIR.is_symlink():
        raise RuntimeError(
            f"Refusing to use symlinked benchmark cache: {BENCHMARK_CACHE_DIR}"
        )
    BENCHMARK_CACHE_DIR.mkdir(parents=True, exist_ok=True)
    has_completed_benchmark_run = False
    total_runs = sum(
        iterations if iterations is not None else (2 if cache == "hot" else 1)
        for cache in caches
        for method in methods
        for encrypted in (False, True)
        if (method, encrypted) not in skipped
    )
    completed_runs = 0
    print(f"Running {total_runs} benchmark runs.", flush=True)
    if ARCHIVE_DIR.exists():
        print(f"Remove existing benchmark archive directory: {ARCHIVE_DIR}")
        shutil.rmtree(ARCHIVE_DIR)
    if ARCHIVE_DIR.exists():
        raise RuntimeError(
            f"Refusing to overwrite an existing benchmark archive directory: {ARCHIVE_DIR}"
        )
    ARCHIVE_DIR.mkdir()
    try:
        with tempfile.TemporaryDirectory(
            prefix="zar-benchmark-", dir=TESTRESULTS
        ) as temporary:
            temporary_directory = Path(temporary)
            certificate: Path | None = None
            private_key: Path | None = None
            certificate_failure: str | None = None
            if has_openssl and requested & {"tar", "tar.gz"}:
                certificate = temporary_directory / "benchmark-cert.pem"
                private_key = temporary_directory / "benchmark-key.pem"
                try:
                    run_command(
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
                        ]
                    )
                except BenchmarkCommandError as error:
                    certificate_failure = str(error).replace(
                        ENCRYPTED_PASSWORD, "[redacted]"
                    )
                    print(
                        f"OpenSSL certificate setup FAILED: {certificate_failure}",
                        file=sys.stderr,
                    )

            for cache, method in ((c, m) for c in caches for m in methods):
                runs_per_test = (
                    iterations
                    if iterations is not None
                    else (2 if cache == "hot" else 1)
                )
                for encrypted in (False, True):
                    if (method, encrypted) in skipped:
                        continue
                    path = archive_path(method, encrypted, source_dir.name)
                    path.unlink(missing_ok=True)

                    def prepare_cache(*warm: Path, cache: str = cache) -> None:
                        if cache == "cold":
                            drop_caches(rammap, accept_eula)
                        else:
                            for target in warm:
                                read_files(target)

                    def compress(
                        method: str = method,
                        path: Path = path,
                        encrypted: bool = encrypted,
                    ) -> None:
                        if method == "zarlib":
                            compress_zarlib(binary, path, encrypted, source_dir)
                        elif method == "rar" and encrypted and os.name != "posix":
                            raise BenchmarkCommandError(
                                "encrypted RAR benchmark requires a POSIX pseudo-terminal"
                            )
                        elif method == "zip":
                            compress_zip(tools["zip"], path, encrypted, source_dir)
                        elif method == "rar":
                            compress_rar(
                                tools["rar"],
                                path,
                                encrypted,
                                ENCRYPTED_PASSWORD,
                                source_dir,
                            )
                        elif method in ("7z", "7z-zstd"):
                            compress_7z(
                                tools["7z"],
                                path,
                                encrypted,
                                ENCRYPTED_PASSWORD,
                                source_dir,
                                "zstd" if method == "7z-zstd" else "lzma2",
                            )
                        else:
                            if encrypted and certificate_failure is not None:
                                raise BenchmarkCommandError(
                                    f"OpenSSL certificate setup failed: {certificate_failure}"
                                )
                            compress_tar(
                                method,
                                tools["tar"],
                                tools["openssl"] if encrypted else "",
                                path,
                                encrypted,
                                certificate,
                                private_key,
                                temporary_directory,
                                source_dir,
                            )

                    run_results: list[BenchmarkRunResult | BenchmarkRunFailure] = []

                    monitor = ResourceMonitor()

                    for run in range(runs_per_test):
                        label = f" (run {run + 1}/{runs_per_test})"
                        run_label = (
                            f"[{completed_runs + 1}/{total_runs}] {method} "
                            f"(encrypted={encrypted}, {cache} cache){label}"
                        )
                        test_name = (
                            f"{source_dir.name}-{method}-{'encrypted' if encrypted else 'plain'}-"
                            f"{cache}-run-{run + 1}"
                        )
                        if method == "rar" and encrypted:
                            test_name += "-rar-encryption"
                        cached_result = load_benchmark_run(test_name, cache_context)
                        if cached_result is not None:
                            run_results.append(cached_result)
                            completed_runs += 1
                            print(
                                f"{run_label}: using cached results "
                                f"({completed_runs / total_runs:.0%}).",
                                flush=True,
                            )
                            continue
                        wait_between_benchmark_runs(has_completed_benchmark_run)
                        failure: BenchmarkRunFailure | None = None

                        def run_benchmark_command(
                            action: Callable[[], None], phase: str
                        ) -> None:
                            nonlocal failure
                            try:
                                action()
                            except BenchmarkCommandError as error:
                                failure = BenchmarkRunFailure(
                                    phase,
                                    str(error).replace(
                                        ENCRYPTED_PASSWORD, "[redacted]"
                                    ),
                                )

                        def record_failure() -> None:
                            nonlocal completed_runs, has_completed_benchmark_run
                            assert failure is not None
                            print(
                                f"{run_label}: FAILED during {failure.phase}: {failure.error}",
                                file=sys.stderr,
                                flush=True,
                            )
                            save_benchmark_run(
                                completed_runs + 1, test_name, cache_context, failure
                            )
                            run_results.append(failure)
                            completed_runs += 1
                            has_completed_benchmark_run = True
                            print(
                                f"Completed {completed_runs}/{total_runs} benchmark runs "
                                f"({completed_runs / total_runs:.0%}).",
                                flush=True,
                            )

                        with report_progress(f"{run_label}: compressing"):
                            path.unlink(missing_ok=True)
                            prepare_cache(source_dir)
                            monitor.start()
                            try:
                                compression_seconds = measure(
                                    lambda: run_benchmark_command(
                                        compress, "compression"
                                    )
                                )
                            finally:
                                monitor.stop()
                        if failure is not None:
                            record_failure()
                            continue
                        compression_samples = monitor.samples
                        archive_bytes = path.stat().st_size

                        def _fmt_duration(seconds: float) -> str:
                            if seconds < 1:
                                return f"{seconds * 1000:.0f} ms"
                            if seconds < 60:
                                return f"{seconds:.2f} s"
                            return f"{seconds / 60:.1f} min"

                        print(
                            f"  Compressed: {archive_bytes / (1024 * 1024):.1f} MiB "
                            f"in {_fmt_duration(compression_seconds)}"
                        )
                        try:
                            with report_progress(
                                f"{run_label}: extracting full archive "
                                f"({archive_bytes / (1024 * 1024):.1f} MiB)"
                            ):
                                clean_testresults()
                                prepare_cache(path)
                                monitor.start()
                                try:
                                    extraction_seconds = measure(
                                        lambda: run_benchmark_command(
                                            lambda: extract_archive(
                                                method,
                                                encrypted,
                                                path,
                                                tools,
                                                binary,
                                                certificate,
                                                private_key,
                                                temporary_directory,
                                                ENCRYPTED_PASSWORD,
                                                len(symlinks),
                                                source_dir,
                                            ),
                                            "full extraction",
                                        )
                                    )
                                finally:
                                    monitor.stop()
                            if failure is not None:
                                record_failure()
                                continue
                            extraction_samples = monitor.samples
                            print(f"  Extracted in {_fmt_duration(extraction_seconds)}")
                            allow_renames = method in ("zarlib", "7z", "7z-zstd")
                            with report_progress(
                                f"{run_label}: verifying extracted files"
                            ):
                                renamed_paths = verify_extraction(
                                    expected, symlinks, allow_renames, source_dir
                                )
                            with report_progress(
                                f"{run_label}: extracting {len(partial_files)} selected files"
                            ):
                                clean_testresults()
                                prepare_cache(path)
                                partial_seconds, peak_bytes, final_bytes = (
                                    measure_with_disk_peak(
                                        lambda: run_benchmark_command(
                                            lambda: extract_archive(
                                                method,
                                                encrypted,
                                                path,
                                                tools,
                                                binary,
                                                certificate,
                                                private_key,
                                                temporary_directory,
                                                ENCRYPTED_PASSWORD,
                                                0,
                                                source_dir,
                                                list(partial_files),
                                            ),
                                            "selected extraction",
                                        ),
                                        [EXTRACTION_DIR, temporary_directory],
                                    )
                                )
                            if failure is not None:
                                record_failure()
                                continue
                            verify_partial_extraction(source_dir, partial_files)
                            print(
                                f"  Extracted {len(partial_files)} files in "
                                f"{_fmt_duration(partial_seconds)}"
                            )
                        finally:
                            clean_testresults()
                        run_result = BenchmarkRunResult(
                            compression_seconds=compression_seconds,
                            extraction_seconds=extraction_seconds,
                            partial_extraction_seconds=partial_seconds,
                            archive_bytes=archive_bytes,
                            partial_temp_bytes=peak_bytes - final_bytes,
                            renamed_paths=renamed_paths,
                            compression_resources=compression_samples,
                            extraction_resources=extraction_samples,
                        )
                        save_benchmark_run(
                            completed_runs + 1, test_name, cache_context, run_result
                        )
                        run_results.append(run_result)
                        has_completed_benchmark_run = True
                        completed_runs += 1
                        print(
                            f"Completed {completed_runs}/{total_runs} benchmark runs "
                            f"({completed_runs / total_runs:.0%}).",
                            flush=True,
                        )

                    failures = [
                        {"run": index + 1, "phase": item.phase, "error": item.error}
                        for index, item in enumerate(run_results)
                        if isinstance(item, BenchmarkRunFailure)
                    ]
                    if failures:
                        results.append(
                            {
                                "method": method,
                                "cache": cache,
                                "encrypted": encrypted,
                                "failures": failures,
                            }
                        )
                        print(
                            f"  {method} (encrypted={encrypted}, {cache} cache): FAILED"
                        )
                        path.unlink(missing_ok=True)
                        continue

                    successful_runs = [
                        item
                        for item in run_results
                        if isinstance(item, BenchmarkRunResult)
                    ]
                    compression_min = min(
                        item.compression_seconds for item in successful_runs
                    )
                    compression_max = max(
                        item.compression_seconds for item in successful_runs
                    )
                    extraction_min = min(
                        item.extraction_seconds for item in successful_runs
                    )
                    extraction_max = max(
                        item.extraction_seconds for item in successful_runs
                    )
                    partial_min = min(
                        item.partial_extraction_seconds for item in successful_runs
                    )
                    partial_max = max(
                        item.partial_extraction_seconds for item in successful_runs
                    )
                    print(
                        f"  {method} (encrypted={encrypted}, {cache} cache): "
                        f"compress {compression_min:.2f}-{compression_max:.2f}s, "
                        f"extract {extraction_min:.2f}-{extraction_max:.2f}s, "
                        f"partial extract {partial_min:.3f}-{partial_max:.3f}s"
                    )

                    def _merge_resource_samples(
                        run_samples: list[list[tuple[float, float, float]]],
                    ) -> list[tuple[float, float, float]]:
                        buckets: dict[int, list[tuple[float, float]]] = {}
                        for samples in run_samples:
                            for elapsed, cpu, ram in samples:
                                buckets.setdefault(int(elapsed), []).append((cpu, ram))
                        return [
                            (
                                float(second),
                                sum(cpu for cpu, _ in values) / len(values),
                                sum(ram for _, ram in values) / len(values),
                            )
                            for second, values in sorted(buckets.items())
                        ]

                    results.append(
                        {
                            "method": method,
                            "cache": cache,
                            "encrypted": encrypted,
                            "archive_bytes": successful_runs[-1].archive_bytes,
                            "compression_min_seconds": compression_min,
                            "compression_max_seconds": compression_max,
                            "extraction_min_seconds": extraction_min,
                            "extraction_max_seconds": extraction_max,
                            "partial_temp_bytes": max(
                                item.partial_temp_bytes for item in successful_runs
                            ),
                            "partial_extraction_min_seconds": partial_min,
                            "partial_extraction_max_seconds": partial_max,
                            "renamed_paths": successful_runs[-1].renamed_paths,
                            "compression_resources": _merge_resource_samples(
                                [item.compression_resources for item in successful_runs]
                            ),
                            "extraction_resources": _merge_resource_samples(
                                [item.extraction_resources for item in successful_runs]
                            ),
                        }
                    )
                    path.unlink(missing_ok=True)

        with report_progress("Writing benchmark report and chart"):
            report_path, chart_path = write_report(
                results,
                source_bytes,
                len(expected),
                len(symlinks),
                versions,
                notes,
                source_dir.name,
                partial_files,
                iterations=iterations,
                output_dir=output_dir,
            )
        print(f"Report written to {report_path}")
        print(f"Chart written to {chart_path}")
        return not any(item.get("failures") for item in results)
    finally:
        clean_testresults()
        for method in methods:
            for encrypted in (False, True):
                archive_path(method, encrypted, source_dir.name).unlink(missing_ok=True)
        try:
            ARCHIVE_DIR.rmdir()
        except OSError:
            pass


def positive_iterations(value: str) -> int:
    try:
        count = int(value)
    except ValueError as error:
        raise argparse.ArgumentTypeError(
            "iterations must be a positive integer"
        ) from error
    if count < 1:
        raise argparse.ArgumentTypeError("iterations must be a positive integer")
    return count


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--cargo", default="cargo", help="cargo executable (default: cargo)"
    )
    parser.add_argument(
        "--mode",
        choices=("hot", "cold", "both"),
        default="both",
        help="file cache state to benchmark (default: both; cold needs root/elevation)",
    )
    parser.add_argument(
        "--dataset",
        "--testdata",
        choices=tuple(name for name, _ in DATASETS),
        nargs="+",
        action="extend",
        help="datasets to benchmark; repeat or supply multiple names (default: all)",
    )
    parser.add_argument(
        "--archiver",
        "--archivers",
        choices=ARCHIVERS,
        nargs="+",
        action="extend",
        help="archivers to benchmark; repeat or supply multiple names (default: all)",
    )
    parser.add_argument(
        "--iterations",
        type=positive_iterations,
        help="repetitions per configuration (default: 2 hot, 1 cold)",
    )
    parser.add_argument(
        "--output",
        type=Path,
        metavar="DIR",
        help="destination for reports and charts (default: doc/benchmarks)",
    )
    parser.add_argument(
        "--accept-sysinternals-eula",
        action="store_true",
        help="Windows: pass -accepteula to RAMMap, accepting the Sysinternals license",
    )
    parser.add_argument(
        "--no-install",
        action="store_true",
        help="do not try to install missing archive tools",
    )
    args = parser.parse_args()
    try:
        if not args.no_install:
            install_missing_tools(args.archiver)
        tools = require_tools(args.archiver)
        if not run_benchmarks(
            tools,
            args.cargo,
            args.mode,
            args.accept_sysinternals_eula,
            args.dataset,
            args.archiver,
            args.iterations,
            args.output,
        ):
            return 1
    except (OSError, RuntimeError, TimeoutError, ValueError) as error:
        print(f"benchmark: {error}", file=sys.stderr)
        return 1
    return 0


def tool_versions(tools: dict[str, str]) -> dict[str, str]:
    arguments = {
        "cargo": ["--version"],
        "zip": ["-v"],
        "unzip": ["-v"],
        "7z": [],
        "tar": ["--version"],
        "openssl": ["version"],
        "gzip": ["--version"],
        "rar": ["-iver"],
        "unrar": ["-iver"],
        "zarc": ["--version"],
    }
    versions: dict[str, str] = {}
    metadata_result = subprocess.run(
        [
            tools["cargo"],
            "metadata",
            "--no-deps",
            "--format-version",
            "1",
        ],
        cwd=ROOT,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        check=False,
    )
    if metadata_result.returncode:
        raise RuntimeError("Unable to read zarlib version from cargo metadata")
    try:
        metadata = json.loads(metadata_result.stdout)
        zarlib_version = next(
            package["version"]
            for package in metadata["packages"]
            if package["name"] == "zarlib"
        )
    except (KeyError, StopIteration, TypeError, json.JSONDecodeError) as error:
        raise RuntimeError(
            "Unable to read zarlib version from cargo metadata"
        ) from error
    versions["zarlib"] = str(zarlib_version)
    for name, executable in tools.items():
        result = subprocess.run(
            [executable, *arguments[name]],
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            check=False,
        )
        if result.returncode:
            raise RuntimeError(f"Unable to read version from {name}")
        lines = result.stdout.decode("utf-8", errors="replace").splitlines()
        if name == "zip":
            version = next(
                (line.strip() for line in lines if line.startswith("This is Zip")), ""
            )
        else:
            version = next((line.strip() for line in lines if line.strip()), "")
        versions[name] = version or "version unavailable"
    return versions


if __name__ == "__main__":
    raise SystemExit(main())
