from __future__ import annotations

import contextlib
import io
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import threading
import time
import unittest
import zipfile
from html.parser import HTMLParser
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch
from xml.etree import ElementTree as ET

from scripts import benchmark_archivers2 as benchmark


def _web_payload(page: str) -> dict[str, object]:
    match = re.search(
        r'<script\b[^>]*\bid="benchmark-data"[^>]*>(.*?)</script>',
        page,
        re.DOTALL,
    )
    if match is None:
        raise AssertionError("embedded benchmark data is missing")
    encoding = re.search(
        r'<meta name="benchmark-data-encoding" content="([^"]+)">', page
    )
    return benchmark._decode_web_payload(
        match.group(1), encoding.group(1) if encoding is not None else None
    )


def _web_machine(identifier: str) -> dict[str, object]:
    return {
        "id": identifier,
        "label": identifier,
        "cpu": {"model": identifier},
        "os": {
            "family": "Linux",
            "name": identifier,
            "version": "1",
            "pretty_name": identifier,
            "kernel_name": "Linux",
            "kernel": "6.8.1",
            "kernel_version": "build 42",
        },
        "filesystems": [],
    }


def _web_result(tool: str, seconds: float, fmt: str = "zip") -> benchmark.Result:
    return benchmark.Result(
        "create", fmt, tool, status="ok", seconds=[seconds], archive_bytes=1024
    )


class BenchmarkExtractCreateTests(unittest.TestCase):
    def setUp(self) -> None:
        patcher = patch.object(benchmark, "DEFAULT_ARCHIVES", (Path("source.zar"),))
        patcher.start()
        self.addCleanup(patcher.stop)

    def test_should_skip_cached_result_only_when_not_failed(self) -> None:
        self.assertFalse(benchmark.should_skip_cached_result(None))
        self.assertFalse(
            benchmark.should_skip_cached_result(
                benchmark.Result("extract", "zip", "unzip", status="failed")
            )
        )
        for status in ("ok", "skipped"):
            with self.subTest(status=status):
                self.assertTrue(
                    benchmark.should_skip_cached_result(
                        benchmark.Result("extract", "zip", "unzip", status=status)
                    )
                )

    def test_native_comparison_factors_pair_by_operation_and_format(self) -> None:
        results = [
            {
                "operation": "create",
                "format": "zip",
                "tool": "native: zip",
                "status": "ok",
                "seconds": [2.0, 3.0],
                "peakRssBytes": 100,
            },
            {
                "operation": "create",
                "format": "zip",
                "tool": "zarc create",
                "status": "ok",
                "seconds": [1.0, 2.0],
                "peakRssBytes": 80,
            },
            {
                "operation": "create",
                "format": "zip",
                "tool": "zarc export",
                "status": "ok",
                "seconds": [6.0],
                "peakRssBytes": 120,
            },
            {
                "operation": "extract",
                "format": "zip",
                "tool": "unzip",
                "status": "ok",
                "seconds": [2.0],
                "peakRssBytes": 50,
            },
            {
                "operation": "extract",
                "format": "zip",
                "tool": "zarc",
                "status": "ok",
                "seconds": [3.0],
                "peakRssBytes": 75,
            },
            {
                "operation": "extract",
                "format": "tar",
                "tool": "zarc",
                "status": "ok",
                "seconds": [1.0],
                "peakRssBytes": 20,
            },
        ]

        benchmark._add_native_comparison_factors(results)

        self.assertEqual(results[0]["timeFactor"], None)
        self.assertEqual(results[1]["timeFactor"], 0.6)
        self.assertEqual(results[1]["ramFactor"], 0.8)
        self.assertEqual(results[2]["timeFactor"], 1.2)
        self.assertEqual(results[2]["ramFactor"], 1.2)
        self.assertEqual(results[3]["timeFactor"], None)
        self.assertEqual(results[4]["timeFactor"], 1.5)
        self.assertEqual(results[4]["ramFactor"], 1.5)
        self.assertIsNone(results[5]["timeFactor"])
        self.assertIsNone(results[5]["ramFactor"])

    def test_progress_is_flushed_to_stderr(self) -> None:
        output = io.StringIO()
        with contextlib.redirect_stderr(output):
            benchmark.report_progress("extract", 2, 5, "zip with unzip")
        self.assertEqual(output.getvalue(), "[extract 2/5] zip with unzip\n")

    def test_run_emits_heartbeat_while_subprocess_is_running(self) -> None:
        finished = threading.Event()

        def slow_run(
            *args: object, **kwargs: object
        ) -> subprocess.CompletedProcess[str]:
            time.sleep(0.02)
            self.assertFalse(finished.is_set())
            return subprocess.CompletedProcess(["tool"], 0, "")

        output = io.StringIO()
        with (
            patch.object(benchmark, "HEARTBEAT_INTERVAL_SECONDS", 0.001),
            patch.object(benchmark.subprocess, "run", side_effect=slow_run),
            contextlib.redirect_stderr(output),
        ):
            benchmark.run(["tool"], task="slow test task")
            finished.set()
        self.assertIn("still running: slow test task", output.getvalue())

    def test_heartbeat_reports_live_resources(self) -> None:
        monitor = SimpleNamespace(
            latest_sample=benchmark.MonitorSample(1.0, 2 * benchmark.MIB, 125.0),
            total_cpu_seconds=12.5,
        )
        written = threading.Event()

        class HeartbeatOutput(io.StringIO):
            def write(self, text: str) -> int:
                result = super().write(text)
                if "RSS 2.0 MiB, CPU time 12.5 s" in text:
                    written.set()
                return result

        output = HeartbeatOutput()
        with (
            patch.object(benchmark, "HEARTBEAT_INTERVAL_SECONDS", 0.001),
            contextlib.redirect_stderr(output),
        ):
            heartbeat = benchmark._start_heartbeat("active task", monitor)
            self.assertTrue(written.wait(2))
            benchmark._stop_heartbeat(heartbeat)
        self.assertIn("RSS 2.0 MiB, CPU time 12.5 s", output.getvalue())

    def test_print_invocations_includes_working_directory(self) -> None:
        output = io.StringIO()
        invocation = benchmark.CommandInvocation(["tool", "source"], cwd=Path("work"))
        with contextlib.redirect_stdout(output):
            benchmark.print_invocations([invocation])
        self.assertIn("Working directory: work", output.getvalue())
        self.assertIn("Run command: tool source", output.getvalue())

    def test_run_enforces_timeout_for_a_real_process(self) -> None:
        started = time.monotonic()
        with self.assertRaises(subprocess.TimeoutExpired):
            benchmark.run(
                [sys.executable, "-c", "import time; time.sleep(5)"],
                timeout=0.05,
            )
        self.assertLess(time.monotonic() - started, 2)

    def test_run_reports_failure_output_and_accepts_progress_task(self) -> None:
        failed = subprocess.CompletedProcess(["tool"], 1, "diagnostic output")
        with patch.object(benchmark.subprocess, "run", return_value=failed) as run:
            with self.assertRaisesRegex(RuntimeError, "diagnostic output"):
                benchmark.run(["tool"], timeout=12, task="testing progress")
        self.assertEqual(run.call_args.kwargs["stdout"], subprocess.PIPE)
        self.assertEqual(run.call_args.kwargs["stdin"], subprocess.DEVNULL)
        self.assertEqual(run.call_args.kwargs["timeout"], 12)

    def test_run_returns_monitored_peak_rss(self) -> None:
        class FakeMonitor:
            samples = [(0.05, 123456)]

            def start(self) -> None:
                pass

            def stop(self) -> int:
                return 123456

        completed = subprocess.CompletedProcess(["tool"], 0, "")
        samples = []
        with (
            patch.object(benchmark, "PeakRSSMonitor", return_value=FakeMonitor()),
            patch.object(benchmark.subprocess, "run", return_value=completed),
        ):
            self.assertEqual(benchmark.run(["tool"], memory_samples=samples), 123456)
        self.assertEqual(samples, [(0.05, 123456)])

    def test_run_returns_cpu_totals(self) -> None:
        class FakeMonitor:
            total_cpu_seconds = 1.25

            def __init__(self) -> None:
                self.samples = [benchmark.MonitorSample(0.05, 123456, 75.0)]

            def start(self) -> None:
                pass

            def stop(self) -> int:
                return 123456

        monitor = FakeMonitor()
        totals = benchmark.ProcessTotals()
        completed = subprocess.CompletedProcess(["tool"], 0, "")
        with (
            patch.object(benchmark, "PeakRSSMonitor", return_value=monitor),
            patch.object(benchmark.subprocess, "run", return_value=completed),
        ):
            self.assertEqual(benchmark.run(["tool"], resource_totals=totals), 123456)
        self.assertEqual(totals, benchmark.ProcessTotals(total_cpu_seconds=1.25))

        result = benchmark.Result("create", "zip", "zip", seconds=[2.0])
        benchmark._record_memory(result, 0, 123456, monitor.samples, totals)
        self.assertEqual(result.total_cpu_seconds, 1.25)
        self.assertEqual(result.average_cpu_percent, 62.5)
        self.assertEqual(
            result.memory_samples,
            [benchmark.MemorySample(0, 0.05, 123456, 75.0)],
        )

    def test_monitor_accumulates_cpu_deltas(self) -> None:
        class FakeProcess:
            def __init__(self) -> None:
                self.rss_values = iter((1000, 1500))
                self.cpu_values = iter((1.0, 2.5))

            def children(self, recursive: bool = True) -> list[object]:
                return []

            def memory_info(self) -> SimpleNamespace:
                return SimpleNamespace(rss=next(self.rss_values))

            def cpu_times(self) -> SimpleNamespace:
                value = next(self.cpu_values)
                return SimpleNamespace(user=value * 0.75, system=value * 0.25)

        process = FakeProcess()
        monitor = benchmark.PeakRSSMonitor()
        monitor._parent = SimpleNamespace(children=lambda: [process])
        monitor._start_time = 0.0
        monitor._last_sample_time = 0.0
        with patch.object(benchmark.time, "monotonic", side_effect=(1.0, 2.0)):
            monitor._sample()
            monitor._sample()

        self.assertEqual(monitor.total_cpu_seconds, 2.5)
        self.assertEqual(monitor._peak_rss_bytes, 1500)
        self.assertEqual(len(monitor.samples), 2)
        first, second = monitor.samples
        self.assertEqual(first, benchmark.MonitorSample(1.0, 1000, 100.0))
        self.assertEqual(second, benchmark.MonitorSample(2.0, 1500, 150.0))

    def test_monitor_includes_compressor_descendants_and_survives_child_enumeration_error(
        self,
    ) -> None:
        class FakeProcess:
            def __init__(
                self,
                pid: int,
                rss: int,
                children: list[object] | None = None,
                fail_children: bool = False,
            ) -> None:
                self.pid = pid
                self.rss = rss
                self._children = children or []
                self.fail_children = fail_children

            def children(self, recursive: bool = False) -> list[object]:
                if self.fail_children:
                    raise benchmark.psutil.AccessDenied(self.pid)
                return self._children

            def memory_info(self) -> SimpleNamespace:
                return SimpleNamespace(rss=self.rss)

            def cpu_times(self) -> SimpleNamespace:
                return SimpleNamespace(user=0.5, system=0.25)

        compressor = FakeProcess(102, 5000, fail_children=True)
        tar = FakeProcess(101, 3000, [compressor])
        monitor = benchmark.PeakRSSMonitor()
        monitor._parent = SimpleNamespace(children=lambda: [tar])
        monitor._start_time = 0.0
        monitor._last_sample_time = 0.0
        with patch.object(benchmark.time, "monotonic", return_value=1.0):
            monitor._sample()

        self.assertEqual(monitor._peak_rss_bytes, 8000)
        self.assertEqual(monitor.samples, [benchmark.MonitorSample(1.0, 8000, 150.0)])

    def test_monitor_handles_unsupported_cpu_and_ignores_io_counters(self) -> None:
        class UnsupportedProcess:
            def children(self, recursive: bool = True) -> list[object]:
                return []

            def memory_info(self) -> SimpleNamespace:
                return SimpleNamespace(rss=4096)

            def cpu_times(self) -> SimpleNamespace:
                raise AttributeError("unsupported")

            def io_counters(self) -> SimpleNamespace:
                raise AssertionError("I/O counters must not be sampled")

        process = UnsupportedProcess()
        monitor = benchmark.PeakRSSMonitor()
        monitor._parent = SimpleNamespace(children=lambda: [process])
        monitor._start_time = 0.0
        monitor._last_sample_time = 0.0
        with patch.object(benchmark.time, "monotonic", return_value=1.0):
            monitor._sample()
        self.assertIsNone(monitor.total_cpu_seconds)
        self.assertFalse(hasattr(monitor, "bytes_read"))
        self.assertFalse(hasattr(monitor, "bytes_written"))
        self.assertEqual(monitor.samples, [benchmark.MonitorSample(1.0, 4096, None)])

    def test_manifest_and_single_archive_root(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            extracted = root / "extract"
            source = extracted / "source"
            source.mkdir(parents=True)
            (source / "file.txt").write_bytes(b"payload")
            self.assertEqual(benchmark.source_root(extracted), source)
            self.assertEqual(benchmark.manifest(source), {"file.txt": 7})

            (extracted / "loose.txt").write_bytes(b"loose")
            self.assertEqual(benchmark.source_root(extracted), extracted)

    def test_manifest_and_source_root_ignore_macos_archive_metadata(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            extracted = Path(temporary) / "extract"
            source = extracted / "small_archive"
            source.mkdir(parents=True)
            (source / "COPYING").write_bytes(b"payload")
            (extracted / "._small_archive").write_bytes(b"AppleDouble resource fork")
            (source / "._COPYING").write_bytes(b"AppleDouble resource fork")
            (source / ".DS_Store").write_bytes(b"Finder metadata")
            macosx = source / "__MACOSX" / "small_archive"
            macosx.mkdir(parents=True)
            (macosx / "._COPYING").write_bytes(b"AppleDouble resource fork")

            with patch.object(benchmark.sys, "platform", "darwin"):
                self.assertEqual(benchmark.source_root(extracted), source)
                self.assertEqual(
                    benchmark.manifest(extracted), {"small_archive/COPYING": 7}
                )
                benchmark.verify_tree(extracted, {"small_archive/COPYING": 7})

            with patch.object(benchmark.sys, "platform", "linux"):
                self.assertEqual(benchmark.source_root(extracted), extracted)
                self.assertIn("._small_archive", benchmark.manifest(extracted))

    def test_benchmark_temporary_directory_uses_working_directory_tmp(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            cwd = Path(temporary) / "working"
            cwd.mkdir()
            with patch.object(benchmark.Path, "cwd", return_value=cwd):
                with benchmark.benchmark_temporary_directory() as directory:
                    path = Path(directory)
                    self.assertEqual(path.parent, cwd / "tmp")
                    self.assertTrue(path.is_dir())
            self.assertFalse(path.exists())
            self.assertTrue((cwd / "tmp").is_dir())

    def test_benchmark_temporary_directory_uses_custom_extract_base(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            base = Path(temporary) / "custom" / "extract"
            with benchmark.benchmark_temporary_directory(base) as directory:
                path = Path(directory)
                self.assertEqual(path.parent, base)
                self.assertTrue(path.is_dir())
            self.assertFalse(path.exists())
            self.assertTrue(base.is_dir())

    def test_filesystem_case_sensitivity_probe_and_cleanup(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            real_exists = Path.exists
            for insensitive, expected in ((False, True), (True, False)):
                with self.subTest(insensitive=insensitive):
                    directory = root / str(insensitive)
                    directory.mkdir()

                    def fake_exists(path: Path) -> bool:
                        if path.name == "CASE-SENSITIVITY":
                            return insensitive
                        return real_exists(path)

                    with patch.object(benchmark.Path, "exists", fake_exists):
                        self.assertEqual(
                            benchmark.filesystem_is_case_sensitive(directory), expected
                        )
                    self.assertEqual(list(directory.iterdir()), [])

    def test_result_cache_round_trip_filename_and_cleanup(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            cache = benchmark.ResultCache(Path(temporary) / "run")
            result = benchmark.Result(
                "create",
                "zip",
                "native: zip",
                status="ok",
                seconds=[1.25, 2.5],
                archive_bytes=12345,
                detail="cached detail",
                peak_rss_bytes=6789,
                memory_samples=[
                    benchmark.MemorySample(0, 0.1, 1000, 25.0),
                    benchmark.MemorySample(1, 0.2, 2000),
                ],
                total_cpu_seconds=3.5,
            )
            cache.store(result)
            path = cache.path(result)
            self.assertEqual(path.name, "create-zip-native-zip.json")
            self.assertTrue(path.is_file())
            self.assertTrue(cache.archive("source.zip").parent.is_dir())

            loaded = cache.load(benchmark.Result("create", "zip", "native: zip"))
            self.assertIsNotNone(loaded)
            assert loaded is not None
            self.assertEqual(loaded.seconds, result.seconds)
            self.assertEqual(loaded.archive_bytes, result.archive_bytes)
            self.assertEqual(loaded.detail, result.detail)
            self.assertEqual(loaded.peak_rss_bytes, result.peak_rss_bytes)
            self.assertEqual(loaded.memory_samples, result.memory_samples)
            self.assertEqual(loaded.total_cpu_seconds, result.total_cpu_seconds)
            self.assertAlmostEqual(loaded.average_cpu_percent, 3.5 / 3.75 * 100)
            payload = json.loads(path.read_text(encoding="utf-8"))
            self.assertEqual(payload["schema"], benchmark.RESULT_CACHE_SCHEMA)
            self.assertNotIn("bytes_read", payload["result"])
            self.assertNotIn("bytes_written", payload["result"])
            self.assertEqual(
                payload["result"]["memory_samples"][0], [0, 0.1, 1000, 25.0]
            )
            self.assertIsNone(
                cache.load(benchmark.Result("extract", "zip", "native: zip"))
            )

            path.write_text("not json", encoding="utf-8")
            with contextlib.redirect_stderr(io.StringIO()):
                self.assertIsNone(
                    cache.load(benchmark.Result("create", "zip", "native: zip"))
                )
            cache.cleanup()
            self.assertFalse(cache.root.exists())

    def test_failed_run_preserves_json_and_removes_generated_archives(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            cache = benchmark.ResultCache(Path(temporary) / "run")
            invocation = "python benchmark_extract_create.py --format tar"
            cache.start_run(invocation)
            result = benchmark.Result(
                "create",
                "tar",
                "zarc create",
                status="failed",
                detail="exit 42: intentional failure",
                commandline="zarc create output.tar source",
                cwd="/tmp/source parent",
            )
            cache.store(result)
            cache.store_run("failed", result.failure_reason)
            generated = cache.archive("source-zarc-create.tar")
            generated.write_bytes(b"partial archive")

            with contextlib.redirect_stderr(io.StringIO()):
                benchmark.finish_result_cache(cache, keep=False, failed=True)

            self.assertTrue(cache.root.is_dir())
            self.assertFalse(generated.exists())
            payload = json.loads(cache.path(result).read_text(encoding="utf-8"))
            self.assertEqual(payload["result"]["failure_reason"], result.detail)
            self.assertEqual(payload["result"]["commandline"], result.commandline)
            self.assertEqual(payload["result"]["cwd"], result.cwd)
            loaded = cache.load(benchmark.Result("create", "tar", "zarc create"))
            assert loaded is not None
            self.assertEqual(loaded.failure_reason, result.detail)
            self.assertEqual(loaded.commandline, result.commandline)
            self.assertEqual(loaded.cwd, result.cwd)
            run = json.loads(cache.run_path.read_text(encoding="utf-8"))
            self.assertEqual(run["status"], "failed")
            self.assertEqual(run["commandline"], invocation)
            self.assertEqual(run["cwd"], str(Path.cwd()))
            self.assertEqual(run["failure_reason"], result.detail)

    def test_unexpected_failure_records_invocation_and_cleans_archives(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            cache = benchmark.ResultCache(Path(temporary) / "run")
            cache.start_run("python benchmark_extract_create.py --format zip")
            generated = cache.archive("source.zip")
            generated.write_bytes(b"archive")
            with (
                self.assertRaisesRegex(RuntimeError, "setup exploded"),
                benchmark._record_benchmark_failure(cache),
            ):
                raise RuntimeError("setup exploded")
            self.assertFalse(generated.exists())
            self.assertTrue(cache.root.is_dir())
            run = json.loads(cache.run_path.read_text(encoding="utf-8"))
            self.assertEqual(run["status"], "failed")
            self.assertEqual(run["failure_reason"], "setup exploded")
            self.assertEqual(
                run["commandline"], "python benchmark_extract_create.py --format zip"
            )

            interrupted = cache.archive("interrupted.zip")
            interrupted.write_bytes(b"archive")
            with (
                self.assertRaises(KeyboardInterrupt),
                benchmark._record_benchmark_failure(cache),
            ):
                raise KeyboardInterrupt
            self.assertFalse(interrupted.exists())
            run = json.loads(cache.run_path.read_text(encoding="utf-8"))
            self.assertEqual(run["status"], "failed")
            self.assertEqual(run["failure_reason"], "interrupted by user")

    def test_result_cache_separates_format_filters(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            archive = root / "source.zar"
            archive.write_bytes(b"archive")
            with (
                patch.object(benchmark.Path, "cwd", return_value=root),
                contextlib.redirect_stderr(io.StringIO()),
            ):
                zip_cache = benchmark.ResultCache.create(
                    archive, 1, 10, {}, formats=["zip"]
                )
                tar_cache = benchmark.ResultCache.create(
                    archive, 1, 10, {}, formats=["tar"]
                )
            self.assertNotEqual(zip_cache.root, tar_cache.root)
            zip_cache.cleanup()
            tar_cache.cleanup()

    def test_result_cache_separates_zarc_only_filter(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            archive = root / "source.zar"
            archive.write_bytes(b"archive")
            with (
                patch.object(benchmark.Path, "cwd", return_value=root),
                contextlib.redirect_stderr(io.StringIO()),
            ):
                full_cache = benchmark.ResultCache.create(archive, 1, 10, {})
                zarc_cache = benchmark.ResultCache.create(
                    archive, 1, 10, {}, zarc_only=True
                )
            self.assertNotEqual(full_cache.root, zarc_cache.root)
            full_cache.cleanup()
            zarc_cache.cleanup()

    def test_result_cache_separates_case_sensitivity(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            archive = root / "source.zar"
            archive.write_bytes(b"archive")
            with (
                patch.object(benchmark.Path, "cwd", return_value=root),
                contextlib.redirect_stderr(io.StringIO()),
            ):
                sensitive = benchmark.ResultCache.create(
                    archive, 1, 10, {}, case_sensitive=True
                )
                insensitive = benchmark.ResultCache.create(
                    archive, 1, 10, {}, case_sensitive=False
                )
            self.assertNotEqual(sensitive.root, insensitive.root)
            sensitive.cleanup()
            insensitive.cleanup()

    def test_result_cache_uses_custom_base(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            archive = root / "source.zar"
            archive.write_bytes(b"archive")
            base = root / "custom" / "cache"
            with contextlib.redirect_stderr(io.StringIO()):
                cache = benchmark.ResultCache.create(
                    archive, 1, 10, {}, cache_base=base
                )
            self.assertEqual(cache.root.parent, base / benchmark.RESULT_CACHE_DIRECTORY)
            self.assertTrue(cache.root.is_dir())
            cache.cleanup()

    def test_benchmark_orders_lifecycles_and_cleanup(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            archive = root / "input.zar"
            archive.write_bytes(b"source archive")
            extract_base = root / "temporary"
            export_base = root / "archives"
            events: list[str] = []
            case_checks: list[Path] = []
            overwrite_policies: list[bool] = []
            captured: dict[str, list[benchmark.Result]] = {}

            def fake_create_command(
                fmt: str,
                output: Path,
                source: Path,
                tools: dict[str, str],
                *,
                creator: str = "native",
                source_archive: Path | None = None,
            ) -> tuple[list[str], None]:
                operation = "export" if creator == "zarc export" else "create"
                return [operation, creator, fmt, str(output)], None

            def fake_extraction_command(
                fmt: str,
                input_archive: Path,
                destination: Path,
                tools: dict[str, str],
                **kwargs: object,
            ) -> tuple[list[str], None]:
                overwrite_policies.append(bool(kwargs["force_overwrite"]))
                return [
                    "extract",
                    "zarc",
                    fmt,
                    str(input_archive),
                    str(destination),
                ], None

            def fake_extraction_for_tool(
                fmt: str,
                label: str,
                executable: str,
                input_archive: Path,
                destination: Path,
                tools: dict[str, str],
                **kwargs: object,
            ) -> tuple[list[str], None]:
                overwrite_policies.append(bool(kwargs["force_overwrite"]))
                return [
                    "extract",
                    label,
                    fmt,
                    str(input_archive),
                    str(destination),
                ], None

            def fake_case_sensitivity(directory: Path) -> bool:
                case_checks.append(directory)
                return False

            def fake_run(command: list[str], **kwargs: object) -> int:
                operation, producer, fmt = command[:3]
                if operation == "extract":
                    input_name = Path(command[3]).name
                    events.append(f"extract:{fmt}:{producer}:{input_name}")
                    destination = Path(command[4])
                    (destination / "root").mkdir(parents=True)
                    (destination / "root" / "payload.txt").write_bytes(b"data")
                else:
                    events.append(f"{operation}:{fmt}:{producer}")
                    Path(command[3]).write_bytes(b"created archive")
                return 0

            def fake_write_reports(
                report: Path,
                archive: Path,
                source: Path,
                source_manifest: dict[str, int],
                creates: list[benchmark.Result],
                extracts: list[benchmark.Result],
                tools: dict[str, str],
                repetitions: int,
                **kwargs: object,
            ) -> tuple[Path, Path, Path]:
                captured["create"] = list(creates)
                captured["extract"] = list(extracts)
                return report, report.with_suffix(".md"), report.with_suffix(".svg")

            original_remove = benchmark.ResultCache.remove_archive
            original_rmtree = benchmark.shutil.rmtree

            def tracked_remove(cache: benchmark.ResultCache, path: Path) -> None:
                if path in cache._generated_archives:
                    events.append(f"remove-archive:{path.name}")
                original_remove(cache, path)

            def tracked_rmtree(path: Path, *args: object, **kwargs: object) -> None:
                candidate = Path(path)
                if candidate.exists() and (
                    candidate.name == "source" or candidate.name.startswith("zip-")
                ):
                    events.append(f"remove-tree:{candidate.name}")
                original_rmtree(candidate, *args, **kwargs)

            replacements = {
                "locate_tools": lambda zarc: {
                    "zarc": "/bin/zarc",
                    "zip": "/bin/zip",
                    "unzip": "/bin/unzip",
                },
                "tool_cache_metadata": lambda tools: {},
                "filesystem_is_case_sensitive": fake_case_sensitivity,
                "create_command": fake_create_command,
                "extraction_command": fake_extraction_command,
                "extraction_command_for_tool": fake_extraction_for_tool,
                "run": fake_run,
                "write_benchmark_reports": fake_write_reports,
            }
            with contextlib.ExitStack() as stack:
                for name, replacement in replacements.items():
                    stack.enter_context(patch.object(benchmark, name, replacement))
                stack.enter_context(
                    patch.object(
                        benchmark.ResultCache, "remove_archive", tracked_remove
                    )
                )
                stack.enter_context(
                    patch.object(benchmark.shutil, "rmtree", tracked_rmtree)
                )
                with (
                    contextlib.redirect_stdout(io.StringIO()),
                    contextlib.redirect_stderr(io.StringIO()),
                ):
                    status = benchmark.benchmark(
                        archive,
                        None,
                        root / "report.md",
                        1,
                        formats=("zip", "zar"),
                        cache_base=root / "cache",
                        extract_base=extract_base,
                        export_base=export_base,
                    )

            self.assertEqual(status, 0)
            self.assertEqual(case_checks, [extract_base])
            self.assertEqual(len(overwrite_policies), 3)
            self.assertTrue(all(overwrite_policies))
            self.assertEqual(
                events,
                [
                    "extract:zar:zarc:input.zar",
                    "create:zar:zarc create",
                    "remove-archive:source-zarc-create.zar",
                    "create:zip:native",
                    "create:zip:zarc create",
                    "remove-archive:source-zarc-create.zip",
                    "extract:zip:unzip:source-native.zip",
                    "remove-tree:zip-native-zip-unzip-0",
                    "extract:zip:zarc:source-native.zip",
                    "remove-tree:zip-native-zip-zarc-0",
                    "remove-archive:source-native.zip",
                    "remove-tree:source",
                    "export:zip:zarc export",
                    "remove-archive:source-zarc-export.zip",
                ],
            )
            self.assertEqual(
                [(item.archive_format, item.tool) for item in captured["create"]],
                [
                    ("zar", "zarc create"),
                    ("zip", "native: zip"),
                    ("zip", "zarc create"),
                    ("zip", "zarc export"),
                ],
            )
            self.assertEqual(
                [(item.archive_format, item.tool) for item in captured["extract"]],
                [("zar", "zarc"), ("zip", "unzip"), ("zip", "zarc")],
            )
            self.assertTrue(all(item.status == "ok" for item in captured["create"]))
            self.assertTrue(all(item.status == "ok" for item in captured["extract"]))
            self.assertEqual(list(export_base.iterdir()), [])
            self.assertEqual(list(extract_base.iterdir()), [])

    def test_cached_cases_skip_commands_when_input_archive_is_missing(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            archive = root / "input.zar"
            archive.write_bytes(b"source archive")
            tools = {
                "zarc": "/bin/zarc",
                "zip": "/bin/zip",
                "unzip": "/bin/unzip",
            }
            cache_base = root / "cache"
            export_base = root / "archives"
            with (
                patch.object(benchmark, "tool_cache_metadata", return_value={}),
                contextlib.redirect_stderr(io.StringIO()),
            ):
                cache = benchmark.ResultCache.create(
                    archive,
                    1,
                    10,
                    tools,
                    formats=("zip",),
                    cache_base=cache_base,
                    export_base=export_base,
                )
                for result in (
                    benchmark.Result(
                        "create", "zip", "native: zip", status="ok", archive_bytes=123
                    ),
                    benchmark.Result(
                        "create", "zip", "zarc create", status="ok", archive_bytes=123
                    ),
                    benchmark.Result(
                        "create", "zip", "zarc export", status="ok", archive_bytes=123
                    ),
                    benchmark.Result(
                        "extract", "zip", "unzip", status="ok", archive_bytes=123
                    ),
                    benchmark.Result(
                        "extract", "zip", "zarc", status="ok", archive_bytes=123
                    ),
                ):
                    cache.store(result)
                cache.store_run("ok")

            commands: list[list[str]] = []
            captured: dict[str, list[benchmark.Result]] = {}

            def fake_setup_command(
                fmt: str,
                input_archive: Path,
                destination: Path,
                tools: dict[str, str],
                **kwargs: object,
            ) -> tuple[list[str], None]:
                return ["setup-extract", str(input_archive), str(destination)], None

            def fake_run(command: list[str], **kwargs: object) -> None:
                commands.append(command)
                destination = Path(command[-1])
                (destination / "root").mkdir(parents=True)
                (destination / "root" / "payload.txt").write_bytes(b"data")

            def fake_reports(
                report: Path,
                archive: Path,
                source: Path,
                manifest: dict[str, int],
                creates: list[benchmark.Result],
                extracts: list[benchmark.Result],
                tools: dict[str, str],
                repetitions: int,
                **kwargs: object,
            ) -> tuple[Path, Path, Path]:
                captured["create"] = list(creates)
                captured["extract"] = list(extracts)
                return report, report.with_suffix(".md"), report.with_suffix(".svg")

            with (
                patch.object(benchmark, "locate_tools", return_value=tools),
                patch.object(benchmark, "tool_cache_metadata", return_value={}),
                patch.object(
                    benchmark,
                    "create_command",
                    side_effect=AssertionError("cached creation was executed"),
                ),
                patch.object(
                    benchmark, "extraction_command", side_effect=fake_setup_command
                ),
                patch.object(
                    benchmark,
                    "extraction_command_for_tool",
                    side_effect=AssertionError("cached extraction was executed"),
                ),
                patch.object(benchmark, "run", side_effect=fake_run),
                patch.object(
                    benchmark, "write_benchmark_reports", side_effect=fake_reports
                ),
                contextlib.redirect_stdout(io.StringIO()),
                contextlib.redirect_stderr(io.StringIO()),
            ):
                status = benchmark.benchmark(
                    archive,
                    None,
                    root / "report.html",
                    1,
                    timeout=10,
                    formats=("zip",),
                    keep_cache=True,
                    cache_base=cache_base,
                    extract_base=root / "temporary",
                    export_base=export_base,
                )

            self.assertEqual(status, 0)
            self.assertEqual(len(commands), 1)
            self.assertEqual(commands[0][0], "setup-extract")
            self.assertEqual(len(captured["create"]), 3)
            self.assertEqual(len(captured["extract"]), 2)
            self.assertTrue(all(item.status == "ok" for item in captured["create"]))
            self.assertTrue(all(item.status == "ok" for item in captured["extract"]))

    def test_custom_export_base_cleanup_preserves_unrelated_files(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            export = root / "custom" / "export"
            archive = root / "source.zar"
            archive.write_bytes(b"archive")
            with contextlib.redirect_stderr(io.StringIO()):
                cache = benchmark.ResultCache.create(
                    archive,
                    1,
                    10,
                    {},
                    cache_base=root / "cache",
                    export_base=export,
                )
            result = benchmark.Result("create", "tar", "native: tar", status="ok")
            cache.store(result)
            generated = cache.archive("source-native.tar")
            generated.write_bytes(b"generated")
            unrelated = export / "unrelated.txt"
            unrelated.write_bytes(b"keep")

            self.assertEqual(cache.archives, export)
            cache.cleanup()
            self.assertFalse(cache.root.exists())
            self.assertFalse(generated.exists())
            self.assertEqual(unrelated.read_bytes(), b"keep")
            self.assertTrue(export.is_dir())

    def test_finish_result_cache_keep_flag_preserves_only_json(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            cache = benchmark.ResultCache(Path(temporary) / "caches" / "run")
            result = benchmark.Result("create", "zip", "native: zip", status="ok")
            cache.store(result)
            archive = cache.archive("source.zip")
            archive.write_bytes(b"generated archive")

            with contextlib.redirect_stderr(io.StringIO()) as output:
                benchmark.finish_result_cache(cache, keep=True)
            self.assertTrue(cache.path(result).is_file())
            self.assertFalse(archive.exists())
            self.assertIn("Result cache kept", output.getvalue())

            with contextlib.redirect_stderr(io.StringIO()) as output:
                benchmark.finish_result_cache(cache, keep=False)
            self.assertFalse(cache.root.exists())
            self.assertIn("Result cache removed", output.getvalue())

    def test_result_collection_survives_cache_cleanup(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            cache = benchmark.ResultCache(root / "cache" / "plain-run")
            cache.start_run("python benchmark_archivers2.py")
            result = benchmark.Result("create", "zip", "zarc create", status="ok")
            cache.store(result)
            cache.store_run("ok")
            (cache.results / "ignored.txt").write_text("not JSON", encoding="utf-8")
            collection = root / "staging" / "benchmark-results"

            collected = benchmark.collect_benchmark_results(cache, collection)

            self.assertEqual(len(collected), 2)
            with contextlib.redirect_stderr(io.StringIO()):
                benchmark.finish_result_cache(cache, keep=False)
            self.assertFalse(cache.root.exists())
            for path in collected:
                self.assertTrue(path.is_file())
                self.assertEqual(path.relative_to(collection).parts[0], "plain-run")
            staged_run = collection / "plain-run" / "run.json"
            self.assertEqual(json.loads(staged_run.read_text())["status"], "ok")
            self.assertTrue((collection / "plain-run" / "results").is_dir())
            self.assertFalse(
                (collection / "plain-run" / "results" / "ignored.txt").exists()
            )

    def test_pack_benchmark_results_uses_machine_name_and_relative_input(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            collection = root / "staging" / "benchmark-results"
            result = collection / "plain-run" / "results" / "case.json"
            result.parent.mkdir(parents=True)
            result.write_text("{}", encoding="utf-8")
            (collection / "plain-run" / "run.json").write_text("{}", encoding="utf-8")
            destination = root / "doc" / "benchmarks"
            calls: list[tuple[list[str], dict[str, object]]] = []

            def fake_run(command: list[str], **kwargs: object) -> None:
                calls.append((command, kwargs))
                Path(command[-2]).write_bytes(b"ZAR0")

            with (
                patch.object(benchmark.platform, "machine", return_value="x86_64"),
                patch.object(benchmark, "run", side_effect=fake_run),
                contextlib.redirect_stdout(io.StringIO()),
            ):
                archive = benchmark.pack_benchmark_results(
                    collection,
                    "/bin/zarc",
                    destination_dir=destination,
                    timeout=12,
                )

            self.assertEqual(archive, destination / "x86_64.zar")
            self.assertEqual(archive.read_bytes(), b"ZAR0")
            self.assertEqual(len(calls), 1)
            command, kwargs = calls[0]
            self.assertEqual(
                command[:5],
                [
                    "/bin/zarc",
                    "create",
                    "--no-config",
                    "--no-progress",
                    "--overwrite",
                ],
            )
            self.assertEqual(command[-2:], [str(archive), "benchmark-results"])
            self.assertNotIn(str(result), command)
            self.assertEqual(kwargs["cwd"], collection.parent)
            self.assertEqual(kwargs["timeout"], 12)

    def test_pack_benchmark_results_omits_empty_macos_version_tuple(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            collection = root / "staging" / "benchmark-results"
            result = collection / "plain-run" / "results" / "case.json"
            result.parent.mkdir(parents=True)
            result.write_text("{}", encoding="utf-8")
            destination = root / "doc" / "benchmarks"

            def fake_run(command: list[str], **kwargs: object) -> None:
                Path(command[-2]).write_bytes(b"ZAR0")

            with (
                patch.object(benchmark.platform, "system", return_value="Darwin"),
                patch.object(
                    benchmark.platform,
                    "mac_ver",
                    return_value=("15.8.4", ("", "", ""), "i386"),
                ),
                patch.object(benchmark.platform, "release", return_value="24.6.0"),
                patch.object(
                    benchmark.platform,
                    "version",
                    return_value="Darwin Kernel Version 24.6.0",
                ),
                patch.object(benchmark.platform, "machine", return_value="i386"),
                patch.object(
                    benchmark.platform,
                    "platform",
                    return_value="macOS-15.8.4-i386-i386",
                ),
                patch.object(
                    benchmark, "cpu_information", return_value={"model": "i386"}
                ),
                patch.object(
                    benchmark,
                    "filesystem_information",
                    return_value=[{"type": "apfs"}],
                ),
                patch.object(benchmark, "run", side_effect=fake_run),
                contextlib.redirect_stdout(io.StringIO()),
            ):
                archive = benchmark.pack_benchmark_results(
                    collection,
                    "/bin/zarc",
                    destination_dir=destination,
                )

            self.assertEqual(archive, destination / "i386_macOS_15.8.4_apfs.zar")
            self.assertNotIn("('',_'',_'')", archive.name)

    def test_pack_benchmark_results_without_json_skips_zarc(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            collection = Path(temporary) / "benchmark-results"
            collection.mkdir()
            with (
                patch.object(benchmark, "run") as run,
                contextlib.redirect_stdout(io.StringIO()),
            ):
                self.assertIsNone(
                    benchmark.pack_benchmark_results(collection, "/bin/zarc")
                )
            run.assert_not_called()

    def test_safe_path_components_and_disk_space_preflight(self) -> None:
        self.assertEqual(benchmark.safe_path_component("native: rar"), "native-rar")
        self.assertEqual(
            benchmark.safe_path_component("rar (extract fallback)"),
            "rar-extract-fallback",
        )
        self.assertEqual(benchmark.safe_path_component("///"), "case")
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            benchmark.require_disk_space(root, 0, "test extraction")
            with self.assertRaisesRegex(
                RuntimeError, "insufficient disk space for test extraction"
            ):
                benchmark.require_disk_space(root, 1024**5, "test extraction")

    def test_native_zip_options_by_platform(self) -> None:
        source = Path("source")
        archive = Path("archive.zip")
        tools = {"zip": "zip"}
        for system, options in (("nt", []), ("posix", ["-y"])):
            with (
                self.subTest(system=system),
                patch.object(benchmark.os, "name", system),
            ):
                command, cwd = benchmark.create_command("zip", archive, source, tools)
            self.assertEqual(
                command, ["zip", "-q", "-r", "-6", *options, str(archive), "source"]
            )
            self.assertEqual(cwd, source.parent)

    @unittest.skipUnless(
        os.name == "nt" and shutil.which("zip"), "Windows zip required"
    )
    def test_native_zip_command_runs_on_windows(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "source"
            source.mkdir()
            (source / "example.txt").write_text("example", encoding="utf-8")
            archive = root / "archive.zip"
            command, cwd = benchmark.create_command(
                "zip", archive, source, {"zip": shutil.which("zip")}
            )
            subprocess.run(command, cwd=cwd, check=True, capture_output=True)
            with zipfile.ZipFile(archive) as result:
                self.assertEqual(result.read("source/example.txt"), b"example")

    def test_command_builders_use_expected_formats_and_tools(self) -> None:
        tools = {
            "zip": "/usr/bin/zip",
            "unzip": "/usr/bin/unzip",
            "7z": "/usr/bin/7z",
            "tar": "/usr/bin/tar",
            "rar": "/usr/bin/rar",
            "zarc": "/usr/bin/zarc",
        }
        source = Path("/tmp/source")
        source_archive = Path("/tmp/input.zar")
        archive = Path("/tmp/out/archive.zip")
        command, cwd = benchmark.create_command("zip", archive, source, tools)
        self.assertEqual(command[:4], ["/usr/bin/zip", "-q", "-r", "-6"])
        self.assertEqual(cwd, source.parent)

        command, cwd = benchmark.create_command(
            "tar.xz", Path("/tmp/out/a.tar.xz"), source, tools
        )
        self.assertEqual(command[:2], ["/usr/bin/tar", "-cJf"])
        self.assertIsNone(cwd)

        with patch.object(benchmark.os, "name", "posix"):
            command, cwd = benchmark.create_command(
                "7z",
                Path("/tmp/out/a.7z"),
                source,
                tools,
                creator="zarc export",
                source_archive=source_archive,
            )
        self.assertEqual(
            command,
            [
                "/usr/bin/zarc",
                "export",
                "--no-config",
                "--no-progress",
                "--existing",
                "overwrite",
                "--compression-level",
                "5",
                "/tmp/input.zar",
                "/tmp/out/a.7z",
            ],
        )
        self.assertIsNone(cwd)

        with patch.object(benchmark.os, "name", "posix"):
            command, cwd = benchmark.create_command(
                "7z",
                Path("/tmp/out/a.7z"),
                source,
                tools,
                creator="zarc create",
            )
        self.assertEqual(
            command,
            [
                "/usr/bin/zarc",
                "create",
                "--no-config",
                "--no-progress",
                "--compression-level",
                "5",
                "/tmp/out/a.7z",
                "source",
            ],
        )
        self.assertEqual(cwd, source.parent)

        command, cwd = benchmark.create_command(
            "zar",
            Path("/tmp/out/a.zar"),
            source,
            tools,
            creator="zarc create",
        )
        self.assertEqual(command[:2], ["/usr/bin/zarc", "create"])
        self.assertNotIn("--compression-level", command)
        self.assertEqual(command[-2:], ["/tmp/out/a.zar", "source"])
        self.assertEqual(cwd, source.parent)
        with self.assertRaises(ValueError):
            benchmark.create_command(
                "zar",
                Path("/tmp/out/a.zar"),
                source,
                tools,
                creator="zarc export",
                source_archive=source_archive,
            )

        with patch.object(benchmark.os, "name", "posix"):
            command, cwd = benchmark.create_command(
                "tar.xz",
                Path("/tmp/out/a.tar.xz"),
                source,
                tools,
                creator="zarc",
                source_archive=source_archive,
            )
        self.assertIn(
            ["--compression-level", "6"],
            [command[i : i + 2] for i in range(len(command) - 1)],
        )
        self.assertEqual(command[-2:], ["/tmp/input.zar", "/tmp/out/a.tar.xz"])
        self.assertIsNone(cwd)

        command, cwd = benchmark.create_command(
            "tar", Path("/tmp/out/a.tar"), source, tools
        )
        self.assertEqual(command[:2], ["/usr/bin/tar", "-cf"])
        self.assertIsNone(cwd)

        command, cwd = benchmark.create_command(
            "rar", Path("/tmp/out/a.rar"), source, tools
        )
        self.assertEqual(
            command,
            [
                "/usr/bin/rar",
                "a",
                "-r",
                "-idq",
                "-m3",
                "-ol",
                "/tmp/out/a.rar",
                "source",
            ],
        )
        self.assertEqual(cwd, source.parent)

        with patch.object(benchmark.os, "name", "posix"):
            command, cwd = benchmark.create_command(
                "rar",
                Path("/tmp/out/a.rar"),
                source,
                tools,
                creator="zarc",
                source_archive=source_archive,
            )
        self.assertIn(
            ["--compression-level", "6"],
            [command[i : i + 2] for i in range(len(command) - 1)],
        )
        self.assertEqual(command[-2:], ["/tmp/input.zar", "/tmp/out/a.rar"])
        self.assertIsNone(cwd)

        command, cwd = benchmark.extraction_command(
            "rar", Path("/tmp/a.rar"), Path("/tmp/out"), tools
        )
        self.assertEqual(command[:5], ["/usr/bin/rar", "x", "-idq", "-y", "-o+"])
        self.assertIsNone(cwd)

        command, _ = benchmark.extraction_command(
            "zar", Path("/tmp/a.zar"), Path("/tmp/out"), tools
        )
        self.assertIn("--no-progress", command)
        self.assertEqual(command[-1], "/tmp/a.zar")
        self.assertEqual(
            benchmark.extraction_tools("zar", tools),
            [("/usr/bin/zarc", "zarc")],
        )
        self.assertEqual(
            benchmark.extraction_tools("rar", tools),
            [("/usr/bin/rar", "rar (extract fallback)"), ("/usr/bin/zarc", "zarc")],
        )
        tools["unrar"] = "/usr/bin/unrar"
        self.assertEqual(
            benchmark.extraction_tools("rar", tools),
            [("/usr/bin/unrar", "unrar"), ("/usr/bin/zarc", "zarc")],
        )

    def test_zarc_policies_cover_export_and_windows_extraction(self) -> None:
        tools = {"zarc": "/usr/bin/zarc"}
        source = Path("/tmp/source")
        source_archive = Path("/tmp/input.zar")
        output = Path("/tmp/out/a.zip")
        with self.assertRaisesRegex(ValueError, "source_archive"):
            benchmark.create_command("zip", output, source, tools, creator="zarc")

        with patch.object(benchmark.os, "name", "nt"):
            command, cwd = benchmark.create_command(
                "zip",
                output,
                source,
                tools,
                creator="zarc",
                source_archive=source_archive,
            )
            extract, _ = benchmark.extraction_command(
                "zar", source_archive, Path("/tmp/extract"), tools
            )
        self.assertEqual(
            command,
            [
                "/usr/bin/zarc",
                "export",
                "--no-config",
                "--no-progress",
                "--existing",
                "overwrite",
                "--collision",
                "rename",
                "--compression-level",
                "6",
                str(source_archive),
                str(output),
            ],
        )
        self.assertIsNone(cwd)
        self.assertIn(
            ["--collision", "rename"],
            [extract[i : i + 2] for i in range(len(extract) - 1)],
        )

        with patch.object(benchmark.os, "name", "posix"):
            extract, _ = benchmark.extraction_command(
                "zar", source_archive, Path("/tmp/extract"), tools
            )
        self.assertNotIn("--collision", extract)

    def test_case_insensitive_extraction_forces_overwrites(self) -> None:
        tools = {name: f"/bin/{name}" for name in ("zarc", "unzip", "7z", "tar", "rar")}
        archive = Path("/tmp/input.zar")
        destination = Path("/tmp/output")
        with patch.object(benchmark.os, "name", "nt"):
            command, _ = benchmark.extraction_command(
                "zar", archive, destination, tools, force_overwrite=True
            )
        pairs = [command[index : index + 2] for index in range(len(command) - 1)]
        self.assertIn(["--collision", "latest"], pairs)
        self.assertIn(["--existing", "overwrite"], pairs)
        self.assertNotIn("rename", command)

        with patch.object(benchmark.os, "name", "posix"):
            default_command, _ = benchmark.extraction_command(
                "zar", archive, destination, tools
            )
        self.assertNotIn("--collision", default_command)
        self.assertNotIn("--existing", default_command)

        for fmt, overwrite_flag in (
            ("7z", "-aoa"),
        ):
            with self.subTest(fmt=fmt):
                command, _ = benchmark.extraction_command(
                    fmt, archive, destination, tools, force_overwrite=True
                )
                self.assertIn(overwrite_flag, command)

        for fmt in ("tar", "tar.gz", "tar.xz"):
            with self.subTest(fmt=fmt):
                command, _ = benchmark.extraction_command(
                    fmt, archive, destination, tools, force_overwrite=True
                )
                self.assertNotIn("--overwrite", command)
                self.assertEqual(command[2:4], [str(archive), "-C"])

        zip_command, _ = benchmark.extraction_command(
            "zip", archive, destination, tools, force_overwrite=True
        )
        self.assertIn("-o", zip_command)
        rar_command, _ = benchmark.extraction_command(
            "rar", archive, destination, tools, force_overwrite=True
        )
        self.assertIn("-o+", rar_command)

        invocations, _ = benchmark.extraction_commands_for_tool(
            "zip",
            "zarc",
            tools["zarc"],
            archive,
            destination,
            tools,
            force_overwrite=True,
        )
        command = invocations[0].command
        self.assertIn("latest", command)
        self.assertIn("overwrite", command)

    def test_extraction_command_for_tool_matches_label(self) -> None:
        tools = {
            name: f"/bin/{name}"
            for name in ("zarc", "zip", "unzip", "7z", "tar", "rar", "unrar")
        }
        archive = Path("/tmp/input.archive")
        destination = Path("/tmp/output")
        for fmt in ("zip", "7z", "tar", "tar.gz", "tar.xz", "rar", "zar"):
            with self.subTest(fmt=fmt):
                command, _ = benchmark.extraction_command_for_tool(
                    fmt, "zarc", tools["zarc"], archive, destination, tools
                )
                self.assertEqual(command[:2], [tools["zarc"], "extract"])

        command, _ = benchmark.extraction_command_for_tool(
            "zip", "unzip", tools["unzip"], archive, destination, tools
        )
        self.assertEqual(command[0], tools["unzip"])
        command, _ = benchmark.extraction_command_for_tool(
            "rar", "unrar", tools["unrar"], archive, destination, tools
        )
        self.assertEqual(command[:2], [tools["unrar"], "x"])
        command, _ = benchmark.extraction_command_for_tool(
            "zip",
            "unzip (zip fallback)",
            "/custom/unzip",
            archive,
            destination,
            tools,
        )
        self.assertEqual(command[0], "/custom/unzip")

    def test_locate_tools_resolves_relative_zarc_for_subprocess_cwds(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            executable = Path(temporary) / "zarc"
            executable.write_text("#!/bin/sh\n")
            executable.chmod(0o755)
            relative = os.path.relpath(executable, Path.cwd())
            with patch.object(benchmark.shutil, "which", return_value=None):
                tools = benchmark.locate_tools(relative)
            self.assertEqual(Path(tools["zarc"]), executable.resolve())

    def test_creation_specs_include_both_zarc_creation_paths(self) -> None:
        specs = benchmark.creation_specs()
        exports = [spec for spec in specs if spec[1] == "zarc export"]
        creates = [spec for spec in specs if spec[1] == "zarc create"]
        self.assertEqual(
            {fmt for fmt, _, _, _ in exports}, set(benchmark.ZARC_EXPORT_FORMATS)
        )
        self.assertEqual(
            {fmt for fmt, _, _, _ in creates}, set(benchmark.BENCHMARK_FORMATS)
        )
        self.assertTrue(all(required == ["zarc"] for _, _, _, required in exports))
        self.assertTrue(all(required == ["zarc"] for _, _, _, required in creates))
        self.assertIn(("rar", "native: rar", "rar", ["rar"]), specs)
        self.assertIn(("rar", "zarc export", "rar", ["zarc"]), specs)
        self.assertIn(("rar", "zarc create", "rar", ["zarc"]), specs)
        self.assertIn(("zar", "zarc create", "zar", ["zarc"]), specs)
        self.assertNotIn("tgz", benchmark.SUPPORTED_FORMATS)
        self.assertNotIn("txz", benchmark.SUPPORTED_FORMATS)
        self.assertEqual(len(exports), len(benchmark.ZARC_EXPORT_FORMATS))
        self.assertEqual(len(creates), len(benchmark.BENCHMARK_FORMATS))

    def test_format_filter_normalizes_and_validates(self) -> None:
        self.assertEqual(
            benchmark.SUPPORTED_FORMATS,
            ("zip", "7z", "tar", "tar.gz", "tar.xz", "rar"),
        )
        self.assertEqual(benchmark.normalize_formats(None), benchmark.BENCHMARK_FORMATS)
        self.assertEqual(
            benchmark.normalize_formats([" ZIP, tar, tar.gz ", "7z", "zip"]),
            ("zip", "7z", "tar", "tar.gz"),
        )
        self.assertEqual(benchmark.normalize_formats("zar"), ("zar",))
        for values in ([], [""], ["zip,"], [","], ["tgz"], ["zip", "unknown"]):
            with self.subTest(values=values), self.assertRaises(ValueError):
                benchmark.normalize_formats(values)

    def test_creation_specs_and_required_tools_respect_format_filter(self) -> None:
        specs = benchmark.creation_specs(["zip", "zar"])
        self.assertEqual({fmt for fmt, _, _, _ in specs}, {"zip", "zar"})
        self.assertEqual(sum(fmt == "zip" for fmt, _, _, _ in specs), 3)
        self.assertEqual(sum(fmt == "zar" for fmt, _, _, _ in specs), 1)
        self.assertEqual(
            {creator for fmt, creator, _, _ in specs if fmt == "zip"},
            {"native: zip", "zarc export", "zarc create"},
        )
        self.assertEqual(
            {fmt for fmt, _, _, _ in benchmark.creation_specs(["tar.gz"])},
            {"tar.gz"},
        )

        tools = {"zarc": "/bin/zarc", "tar": "/bin/tar"}
        self.assertEqual(benchmark.missing_tools(tools, ["tar", "zar"]), [])
        self.assertEqual(benchmark.missing_tools(tools, ["zip"]), ["zip", "unzip"])
        self.assertEqual(benchmark.missing_tools(tools, ["7z"]), ["7z"])
        self.assertEqual(benchmark.missing_tools(tools, ["rar"]), ["rar"])

    def test_zarc_only_filters_cases_and_native_preflight(self) -> None:
        specs = benchmark.creation_specs(["zip", "tar", "zar"], zarc_only=True)
        self.assertTrue(specs)
        self.assertTrue(
            all(creator in ("zarc export", "zarc create") for _, creator, _, _ in specs)
        )
        self.assertEqual({fmt for fmt, _, _, _ in specs}, {"zip", "tar", "zar"})
        for fmt in ("zip", "tar"):
            self.assertEqual(
                {creator for current, creator, _, _ in specs if current == fmt},
                {"zarc export", "zarc create"},
            )
        self.assertEqual(
            [creator for fmt, creator, _, _ in specs if fmt == "zar"],
            ["zarc create"],
        )

        tools = {
            name: f"/bin/{name}"
            for name in ("zarc", "zip", "unzip", "7z", "tar", "rar", "unrar")
        }
        for fmt in ("zip", "7z", "tar", "tar.gz", "tar.xz", "rar", "zar"):
            with self.subTest(fmt=fmt):
                self.assertEqual(
                    benchmark.extraction_tools(fmt, tools, zarc_only=True),
                    [(tools["zarc"], "zarc")],
                )
        self.assertEqual(
            benchmark.extraction_tools("rar", {"zarc": "/bin/zarc"}, zarc_only=True),
            [("/bin/zarc", "zarc")],
        )
        selected = ["zip", "7z", "tar", "rar"]
        self.assertEqual(benchmark.required_tools(selected, zarc_only=True), ("zarc",))
        self.assertEqual(
            benchmark.missing_tools({"zarc": "/bin/zarc"}, selected, zarc_only=True),
            [],
        )
        self.assertEqual(
            benchmark.missing_tools({}, selected, zarc_only=True), ["zarc"]
        )

    def test_zarc_levels_match_native_creation_levels(self) -> None:
        self.assertEqual(benchmark.ZARC_COMPRESSION_LEVELS["zip"], 6)
        self.assertEqual(benchmark.ZARC_COMPRESSION_LEVELS["7z"], 5)
        self.assertEqual(benchmark.ZARC_COMPRESSION_LEVELS["rar"], 6)
        for fmt in ("tar.gz", "tar.xz"):
            self.assertEqual(benchmark.ZARC_COMPRESSION_LEVELS[fmt], 6)
        self.assertNotIn("tgz", benchmark.ZARC_COMPRESSION_LEVELS)
        self.assertNotIn("txz", benchmark.ZARC_COMPRESSION_LEVELS)
        self.assertIsNone(benchmark.zarc_compression_level("tar"))

    def test_verification_detects_path_and_size_mismatches(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "ok").write_bytes(b"same")
            benchmark.verify_tree(root, {"ok": 4})
            with self.assertRaisesRegex(RuntimeError, "size mismatches"):
                benchmark.verify_tree(root, {"ok": 5})
            with self.assertRaisesRegex(RuntimeError, "missing"):
                benchmark.verify_tree(root, {"missing": 0})

    def test_preflight_lists_all_missing_tools_before_benchmark_setup(self) -> None:
        missing = benchmark.missing_tools({"zarc": "/bin/zarc", "tar": "/bin/tar"})
        self.assertEqual(missing, ["zip", "unzip", "7z", "rar"])
        with (
            patch.object(benchmark, "locate_tools", return_value={"tar": "/bin/tar"}),
            patch.object(benchmark, "run") as run,
        ):
            with self.assertRaisesRegex(
                RuntimeError, "Missing required benchmark tools"
            ) as error:
                benchmark.benchmark(Path("source.zar"), None, Path("report.md"), 1)
        for tool in ("zarc", "zip", "unzip", "7z", "rar"):
            self.assertIn(tool, str(error.exception))
        run.assert_not_called()

    def test_check_tools_mode_returns_error_with_missing_tool_list(self) -> None:
        with (
            patch.object(benchmark, "locate_tools", return_value={"tar": "/bin/tar"}),
            patch.object(benchmark, "benchmark") as run_benchmark,
        ):
            self.assertEqual(benchmark.main(["--check-tools"]), 1)
        run_benchmark.assert_not_called()

    def test_main_forwards_format_filter_and_limits_preflight(self) -> None:
        tools = {
            "zarc": "/bin/zarc",
            "tar": "/bin/tar",
            "openssl": "/bin/openssl",
        }
        with (
            patch.object(benchmark, "locate_tools", return_value=tools),
            patch.object(benchmark, "benchmark", return_value=0) as run_benchmark,
            contextlib.redirect_stdout(io.StringIO()) as output,
        ):
            self.assertEqual(
                benchmark.main(["--formats", "tar,zar", "--check-tools"]), 0
            )
            run_benchmark.assert_not_called()
            self.assertNotIn("MISSING zip", output.getvalue())
            self.assertNotIn("MISSING rar", output.getvalue())

        with (
            patch.object(benchmark, "locate_tools", return_value=tools),
            patch.object(benchmark, "benchmark", return_value=0) as run_benchmark,
            contextlib.redirect_stdout(io.StringIO()),
        ):
            self.assertEqual(
                benchmark.main(["--format", "tar,zar", "--format", "tar"]), 0
            )
            self.assertEqual(run_benchmark.call_args.kwargs["formats"], ("tar", "zar"))

        with (
            patch.object(benchmark, "locate_tools") as locate,
            contextlib.redirect_stderr(io.StringIO()),
            self.assertRaises(SystemExit) as error,
        ):
            benchmark.main(["--format", "tgz"])
        self.assertEqual(error.exception.code, 2)
        locate.assert_not_called()

    def test_main_forwards_keep_cache(self) -> None:
        tools = {"zarc": "/bin/zarc"}
        with (
            patch.object(benchmark, "locate_tools", return_value=tools),
            patch.object(benchmark, "benchmark", return_value=0) as run_benchmark,
            contextlib.redirect_stdout(io.StringIO()),
        ):
            self.assertEqual(benchmark.main(["--format", "zar", "--keep-cache"]), 0)
            self.assertEqual(benchmark.main(["--format", "zar"]), 0)
        self.assertTrue(run_benchmark.call_args_list[0].kwargs["keep_cache"])
        self.assertFalse(run_benchmark.call_args_list[1].kwargs["keep_cache"])
        self.assertIn(
            sys.executable, run_benchmark.call_args_list[0].kwargs["commandline"]
        )
        self.assertIn(
            "--keep-cache", run_benchmark.call_args_list[0].kwargs["commandline"]
        )
        self.assertIn("--format", run_benchmark.call_args_list[1].kwargs["commandline"])

    def test_main_forwards_zarc_only_and_skips_native_preflight(self) -> None:
        tools = {"zarc": "/bin/zarc"}
        with (
            patch.object(benchmark, "locate_tools", return_value=tools),
            patch.object(benchmark, "benchmark", return_value=0) as run_benchmark,
            contextlib.redirect_stdout(io.StringIO()) as output,
        ):
            self.assertEqual(benchmark.main(["--format", "zip,rar", "--zarc-only"]), 0)
        self.assertTrue(run_benchmark.call_args.kwargs["zarc_only"])
        self.assertNotIn("MISSING", output.getvalue())
        self.assertNotIn("optional unrar", output.getvalue())

        with (
            patch.object(benchmark, "locate_tools", return_value=tools),
            patch.object(benchmark, "benchmark") as run_benchmark,
            contextlib.redirect_stdout(io.StringIO()),
        ):
            self.assertEqual(
                benchmark.main(["--format", "zip", "--zarc-only", "--check-tools"]),
                0,
            )
        run_benchmark.assert_not_called()

    def test_main_forwards_base_paths_and_aliases(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            cache = root / "cache"
            extract = root / "extract"
            export = root / "export"
            tools = {"zarc": "/bin/zarc"}
            with (
                patch.object(benchmark, "locate_tools", return_value=tools),
                patch.object(benchmark, "benchmark", return_value=0) as run_benchmark,
                contextlib.redirect_stdout(io.StringIO()),
            ):
                benchmark.main(
                    [
                        "--format",
                        "zar",
                        "--cache-base",
                        str(cache),
                        "--extract-base",
                        str(extract),
                        "--export-base",
                        str(export),
                    ]
                )
                benchmark.main(
                    [
                        "--format",
                        "zar",
                        "--cache-dir",
                        str(cache),
                        "--extract-dir",
                        str(extract),
                        "--export-dir",
                        str(export),
                    ]
                )
                benchmark.main(["--format", "zar"])

            for call in run_benchmark.call_args_list[:2]:
                self.assertEqual(call.kwargs["cache_base"], cache.resolve())
                self.assertEqual(call.kwargs["extract_base"], extract.resolve())
                self.assertEqual(call.kwargs["export_base"], export.resolve())
            self.assertIsNone(run_benchmark.call_args_list[2].kwargs["cache_base"])
            self.assertIsNone(run_benchmark.call_args_list[2].kwargs["extract_base"])
            self.assertIsNone(run_benchmark.call_args_list[2].kwargs["export_base"])

    def test_timeout_is_validated_and_forwarded(self) -> None:
        with self.assertRaisesRegex(ValueError, "timeout must be greater than zero"):
            benchmark.benchmark(
                Path("source.zar"), None, Path("report.md"), 1, timeout=0
            )
        with contextlib.redirect_stderr(io.StringIO()):
            with self.assertRaises(SystemExit) as error:
                benchmark.main(["--timeout", "0"])
        self.assertEqual(error.exception.code, 2)

        tools = {
            name: f"/bin/{name}"
            for name in ("zarc", "zip", "unzip", "7z", "tar", "rar", "openssl")
        }
        with (
            patch.object(benchmark, "locate_tools", return_value=tools),
            patch.object(benchmark, "benchmark", return_value=0) as run_benchmark,
        ):
            self.assertEqual(benchmark.main(["--timeout", "12"]), 0)
        self.assertEqual(run_benchmark.call_args.kwargs["timeout"], 12)

    def test_markdown_highlights_size_time_memory_winners_and_ties(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            archive = Path(temporary) / "input.zar"
            archive.write_bytes(b"archive")
            source = Path(temporary) / "source"
            source.mkdir()
            (source / "file").write_bytes(b"data")
            created = [
                benchmark.Result(
                    "create",
                    "zip",
                    "native: zip",
                    status="ok",
                    seconds=[3.0, 5.0],
                    archive_bytes=2 * benchmark.MIB,
                    peak_rss_bytes=300 * benchmark.MIB,
                ),
                benchmark.Result(
                    "create",
                    "zip",
                    "zarc",
                    status="ok",
                    seconds=[2.0, 6.0],
                    archive_bytes=3 * benchmark.MIB,
                    peak_rss_bytes=200 * benchmark.MIB,
                ),
                benchmark.Result(
                    "create",
                    "rar",
                    "native: rar",
                    status="ok",
                    seconds=[1.0, 4.0],
                    archive_bytes=benchmark.MIB,
                    peak_rss_bytes=200 * benchmark.MIB,
                ),
                benchmark.Result(
                    "create",
                    "tar",
                    "native: tar",
                    status="ok",
                    seconds=[2.0, 2.0],
                    archive_bytes=benchmark.MIB,
                    peak_rss_bytes=200 * benchmark.MIB,
                ),
                benchmark.Result(
                    "create",
                    "7z",
                    "zarc",
                    status="failed",
                    seconds=[0.1],
                    archive_bytes=1,
                    peak_rss_bytes=1,
                ),
            ]
            extracted = [
                benchmark.Result(
                    "extract",
                    "zip",
                    "unzip",
                    status="ok",
                    seconds=[4.0, 6.0],
                    peak_rss_bytes=300 * benchmark.MIB,
                ),
                benchmark.Result(
                    "extract",
                    "zip",
                    "zarc",
                    status="ok",
                    seconds=[5.0, 5.0],
                    peak_rss_bytes=200 * benchmark.MIB,
                ),
                benchmark.Result(
                    "extract",
                    "rar (zarc)",
                    "zarc",
                    status="ok",
                    seconds=[2.0, 3.0],
                    peak_rss_bytes=200 * benchmark.MIB,
                ),
            ]
            report = benchmark.markdown_report(
                archive, source, benchmark.manifest(source), created, extracted, {}, 2
            )

            def row(prefix: str, occurrence: int = 0) -> str:
                return [
                    line for line in report.splitlines() if line.startswith(prefix)
                ][occurrence]

            self.assertEqual(
                row("| zip | native: zip"),
                "| zip | native: zip | **2.0 MiB** | 300.00 MiB | 3.000 s | **4.000 s** | **5.000 s** | ok |",
            )
            self.assertEqual(
                row("| zip | zarc"),
                "| zip | zarc | 3.0 MiB | **200.00 MiB** | **2.000 s** | **4.000 s** | 6.000 s | ok |",
            )
            self.assertEqual(
                row("| rar | native: rar"),
                "| rar | native: rar | **1.0 MiB** | **200.00 MiB** | **1.000 s** | **2.500 s** | **4.000 s** | ok |",
            )
            self.assertEqual(
                row("| tar | native: tar"),
                "| tar | native: tar | **1.0 MiB** | **200.00 MiB** | **2.000 s** | **2.000 s** | **2.000 s** | ok |",
            )
            self.assertNotIn("**", row("| 7z | zarc"))
            self.assertEqual(
                row("| zip | unzip"),
                "| zip | unzip | 300.00 MiB | **4.000 s** | **5.000 s** | 6.000 s | yes | ok |",
            )
            self.assertEqual(
                row("| zip | zarc", 1),
                "| zip | zarc | **200.00 MiB** | 5.000 s | **5.000 s** | **5.000 s** | yes | ok |",
            )
            self.assertEqual(
                row("| rar (zarc) | zarc"),
                "| rar (zarc) | zarc | **200.00 MiB** | **2.000 s** | **2.500 s** | **3.000 s** | yes | ok |",
            )

    def test_memory_series_averages_elapsed_buckets_across_runs(self) -> None:
        gib = 1024**3
        result = benchmark.Result(
            "create",
            "zip",
            "zarc",
            memory_samples=[
                benchmark.MemorySample(0, 0.1, gib),
                benchmark.MemorySample(0, 0.2, 3 * gib),
                benchmark.MemorySample(1, 0.1, 3 * gib),
                benchmark.MemorySample(1, 1.1, 5 * gib),
            ],
        )

        series = benchmark._memory_series(result)

        self.assertEqual(len(series), 3)
        self.assertAlmostEqual(series[0][0], 0.1)
        self.assertAlmostEqual(series[0][1], 2.0)
        self.assertAlmostEqual(series[1][0], 0.2)
        self.assertAlmostEqual(series[1][1], 3.0)
        self.assertAlmostEqual(series[2][0], 1.1)
        self.assertAlmostEqual(series[2][1], 5.0)

    def test_cpu_series_averages_samples_per_run(self) -> None:
        result = benchmark.Result(
            "create",
            "zip",
            "zip",
            memory_samples=[
                benchmark.MemorySample(0, 0.1, 1024**3, 50.0),
                benchmark.MemorySample(0, 0.2, 2 * 1024**3, 150.0),
                benchmark.MemorySample(1, 0.1, 3 * 1024**3, 100.0),
                benchmark.MemorySample(1, 0.2, 4 * 1024**3, None),
            ],
        )
        actual = benchmark._resource_series(result, "cpu")
        expected = [(0.1, 75.0), (0.2, 150.0)]
        self.assertEqual(len(actual), len(expected))
        for (actual_time, actual_value), (expected_time, expected_value) in zip(
            actual, expected, strict=True
        ):
            self.assertAlmostEqual(actual_time, expected_time)
            self.assertAlmostEqual(actual_value, expected_value)
        with self.assertRaises(ValueError):
            benchmark._resource_series(result, "read")
        with self.assertRaises(ValueError):
            benchmark._resource_series(result, "write")
        with self.assertRaises(ValueError):
            benchmark._resource_series(result, "invalid")

    def test_svg_chart_has_size_creation_and_extraction_panels(self) -> None:
        created = benchmark.Result(
            "create",
            "zip",
            "native <zip>",
            status="ok",
            seconds=[1.0, 3.0],
            archive_bytes=2 * benchmark.MIB,
        )
        failed = benchmark.Result(
            "create",
            "rar",
            "zarc",
            status="failed",
            detail="intentional <failure>",
            commandline="zarc create output.rar source",
        )
        extracted = benchmark.Result(
            "extract", "zip (zarc)", "zarc", status="ok", seconds=[2.0, 4.0]
        )
        skipped = benchmark.Result("extract", "rar", "unrar", status="skipped")
        created.memory_samples.extend(
            [
                benchmark.MemorySample(0, 0.1, 1024**3),
                benchmark.MemorySample(0, 1.1, 2 * 1024**3),
            ]
        )
        extracted.memory_samples.append(
            benchmark.MemorySample(0, 0.2, 512 * benchmark.MIB)
        )

        chart = benchmark.svg_chart(
            [created, failed], [extracted, skipped], 4 * benchmark.MIB
        )

        for heading in (
            "Archive size",
            "Creation time",
            "Extraction time",
            "RAM during creation",
            "RAM during extraction",
        ):
            self.assertIn(f'class="heading">{heading}</text>', chart)
        self.assertIn("2.00 MiB", chart)
        self.assertIn("1.00-3.00 s", chart)
        self.assertIn("2.00-4.00 s", chart)
        self.assertIn("zip / native &lt;zip&gt;", chart)
        self.assertIn("FAILED", chart)
        self.assertIn("SKIPPED", chart)
        self.assertIn('role="img" aria-labelledby="title description"', chart)
        self.assertIn('class="grid"', chart)
        self.assertIn('rx="4"', chart)
        self.assertTrue(chart.endswith("</svg>\n"))
        self.assertIn("Archive size", benchmark.svg_chart([], [], 0))
        self.assertIn(
            'class="bar-row" data-action="create:zip" data-tool="native &lt;zip&gt;"',
            chart,
        )
        self.assertIn('data-action="create:rar"', chart)
        self.assertIn("Failure reason: intentional &lt;failure&gt;", chart)
        self.assertIn("Command: zarc create output.rar source", chart)
        self.assertIn('data-tool="zarc"', chart)
        self.assertIn('data-tool="unrar"', chart)
        self.assertIn('class="bar"', chart)
        self.assertIn("<script><![CDATA[", chart)
        self.assertIn("mouseenter", chart)
        self.assertIn("focus", chart)
        self.assertIn("highlighted", chart)
        self.assertIn("dimmed", chart)
        self.assertIn("RAM (GiB)", chart)
        self.assertIn('class="resource-line ram-line" data-tool=', chart)
        self.assertIn("points=", chart)
        self.assertIn('<circle class="resource-line ram-line"', chart)
        self.assertIn(
            "querySelectorAll('.bar-row, .resource-line, .ram-legend-entry')", chart
        )
        self.assertIn(
            "querySelectorAll('.bar-row, .ram-line, .ram-legend-entry')", chart
        )
        root = ET.fromstring(chart)
        lines = [
            element
            for element in root.iter()
            if "ram-line" in element.attrib.get("class", "").split()
        ]
        legends = [
            element
            for element in root.iter()
            if "ram-legend-entry" in element.attrib.get("class", "").split()
        ]
        self.assertEqual(len(lines), 2)
        self.assertEqual(len(legends), 2)
        self.assertEqual(
            {element.attrib["data-series"] for element in lines},
            {element.attrib["data-series"] for element in legends},
        )
        for element in lines + legends:
            self.assertEqual(element.attrib["tabindex"], "0")
            self.assertEqual(element.attrib["role"], "img")
            self.assertTrue(element.attrib["aria-label"])
        self.assertIn("No RAM samples recorded", benchmark.svg_chart([], [], 0))
        self.assertEqual(
            benchmark.Result("create", "tar", "native: tar").tool_id, "tar"
        )
        self.assertEqual(
            benchmark.Result("extract", "rar", "rar (extract fallback)").tool_id,
            "rar",
        )
        self.assertEqual(
            benchmark.Result("extract", "zip (zarc create)", "zarc").action_id,
            "extract:zip",
        )

    def test_svg_ram_legend_wraps_and_expands_panel(self) -> None:
        results = [
            benchmark.Result(
                "create",
                "zip",
                f"native: tool{index}",
                status="ok",
                seconds=[1.0],
                archive_bytes=benchmark.MIB,
            )
            for index in range(4)
        ]
        samples = [
            benchmark.MemorySample(0, 0.1, 1024**3),
            benchmark.MemorySample(0, 1.1, 2 * 1024**3),
        ]
        results[0].memory_samples.extend(samples)
        single_row = ET.fromstring(benchmark.svg_chart(results, [], 4 * benchmark.MIB))
        for result in results[1:]:
            result.memory_samples.extend(samples)
        chart = benchmark.svg_chart(results, [], 4 * benchmark.MIB)
        root = ET.fromstring(chart)

        self.assertEqual(
            int(root.attrib["height"]) - int(single_row.attrib["height"]), 24
        )
        legends = [
            element
            for element in root.iter()
            if "ram-legend-entry" in element.attrib.get("class", "").split()
        ]
        self.assertEqual(len(legends), 4)
        hit_areas = [
            element
            for element in root.iter()
            if element.attrib.get("class") == "legend-hit-area"
        ]
        self.assertEqual(len({element.attrib["y"] for element in hit_areas}), 2)
        for area in hit_areas:
            bottom = float(area.attrib["y"]) + float(area.attrib["height"])
            self.assertLessEqual(bottom, int(root.attrib["height"]))
        next_heading = next(
            element
            for element in root.iter()
            if element.attrib.get("class") == "heading"
            and element.text == "RAM during extraction"
        )
        heading_top = float(next_heading.attrib["y"]) - 19
        legend_bottom = max(
            float(area.attrib["y"]) + float(area.attrib["height"]) for area in hit_areas
        )
        self.assertGreaterEqual(heading_top - legend_bottom, 8)

    def test_used_tool_information_filters_formats_and_includes_versions(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            tools = {}
            for name in ("zarc", "tar", "zip", "unzip", "rar", "unrar"):
                executable = root / name
                executable.write_text("tool", encoding="utf-8")
                tools[name] = str(executable)
            with patch.object(
                benchmark,
                "tool_version",
                side_effect=lambda executable, args: f"{Path(executable).name} 1.2.3",
            ):
                tar_tools = benchmark.used_tool_information(tools, ["tar"])
                rar_tools = benchmark.used_tool_information(tools, ["rar"])
                zarc_tools = benchmark.used_tool_information(
                    tools, ["rar"], zarc_only=True
                )
            self.assertEqual(set(tar_tools), {"zarc", "tar"})
            self.assertEqual(tar_tools["tar"]["version"], "tar 1.2.3")
            self.assertEqual(tar_tools["tar"]["path"], tools["tar"])
            self.assertIn("size", tar_tools["tar"])
            self.assertIn("mtime_ns", tar_tools["tar"])
            self.assertEqual(set(rar_tools), {"zarc", "rar", "unrar"})
            self.assertEqual(set(zarc_tools), {"zarc"})

    def test_system_information_includes_os_kernel_and_cpu_details(self) -> None:
        def system_files(path: Path) -> dict[str, str]:
            if path.name == "os-release":
                return {
                    "NAME": "Test Linux",
                    "VERSION_ID": "42",
                    "PRETTY_NAME": "Test Linux 42",
                }
            return {
                "model name": "Test CPU",
                "vendor_id": "Test Vendor",
                "cpu family": "6",
                "model": "42",
                "stepping": "3",
                "microcode": "0x1",
                "cache size": "32768 KB",
                "flags": "vmx sse",
            }

        with (
            patch.object(benchmark, "_read_key_value_file", side_effect=system_files),
            patch.object(benchmark.platform, "system", return_value="Linux"),
            patch.object(benchmark.platform, "release", return_value="6.8.1"),
            patch.object(benchmark.platform, "version", return_value="build 42"),
            patch.object(benchmark.platform, "machine", return_value="x86_64"),
            patch.object(benchmark.platform, "platform", return_value="Test Platform"),
            patch.object(benchmark.os, "cpu_count", return_value=16),
            patch.object(benchmark.psutil, "cpu_count", return_value=8),
            patch.object(
                benchmark.psutil,
                "cpu_freq",
                return_value=SimpleNamespace(current=2000.0, min=800.0, max=4000.0),
            ),
        ):
            os_info = benchmark.operating_system_information()
            cpu = benchmark.cpu_information()
        self.assertEqual(os_info["name"], "Test Linux")
        self.assertEqual(os_info["version"], "42")
        self.assertEqual(os_info["pretty_name"], "Test Linux 42")
        self.assertEqual(os_info["kernel_name"], "Linux")
        self.assertEqual(os_info["kernel"], "6.8.1")
        self.assertEqual(os_info["kernel_version"], "build 42")
        self.assertEqual(cpu["model"], "Test CPU")
        self.assertEqual(cpu["vendor"], "Test Vendor")
        self.assertEqual(cpu["logical_cpus"], 16)
        self.assertEqual(cpu["physical_cores"], 8)
        self.assertEqual(cpu["frequency"]["max_mhz"], 4000.0)
        self.assertEqual(cpu["virtualization"], "Intel VT-x")

    def test_machine_id_uses_cpu_os_and_filesystem_not_free_space(self) -> None:
        cpu = {
            "model": "Test CPU",
            "vendor": "Test Vendor",
            "architecture": "x86_64",
            "logical_cpus": 16,
            "physical_cores": 8,
        }
        os_info = {
            "family": "Linux",
            "name": "Test Linux",
            "version": "42",
            "pretty_name": "Test Linux 42",
            "kernel_name": "Linux",
            "kernel": "6.8.1",
            "kernel_version": "build 42",
            "architecture": "x86_64",
        }
        filesystems = [
            {"type": "ext4", "mountpoint": "/", "free_bytes": 1},
            {"type": "ext4", "mountpoint": "/", "free_bytes": 2},
        ]
        with (
            patch.object(benchmark, "cpu_information", return_value=cpu),
            patch.object(
                benchmark, "operating_system_information", return_value=os_info
            ),
            patch.object(
                benchmark,
                "filesystem_information",
                side_effect=[[filesystems[0]], [filesystems[1]]],
            ),
        ):
            first = benchmark.machine_information([Path("/first")])
            second = benchmark.machine_information([Path("/second")])
        self.assertEqual(first["id"], second["id"])
        self.assertEqual(len(first["id"]), 16)
        self.assertIn("Test CPU", first["label"])
        self.assertIn("Test Linux 42", first["label"])
        self.assertIn("ext4", first["label"])

    def test_interactive_web_report_has_controls_data_and_safe_json(self) -> None:
        tool = "native </script><script>alert(1)</script>"
        created = benchmark.Result(
            "create",
            "zip",
            tool,
            status="ok",
            seconds=[2.0],
            archive_bytes=2 * benchmark.MIB,
            peak_rss_bytes=100 * benchmark.MIB,
            total_cpu_seconds=1.5,
            memory_samples=[benchmark.MemorySample(0, 0.1, 100 * benchmark.MIB, 50.0)],
        )
        extracted = benchmark.Result(
            "extract", "tar", "native: tar", status="ok", seconds=[0.5]
        )
        page = benchmark.interactive_web_report(
            [created], [extracted], 4 * benchmark.MIB
        )

        class Parser(HTMLParser):
            def __init__(self) -> None:
                super().__init__()
                self.ids: set[str] = set()
                self.external: list[str] = []

            def handle_starttag(
                self, tag: str, attrs: list[tuple[str, str | None]]
            ) -> None:
                attributes = dict(attrs)
                if attributes.get("id"):
                    self.ids.add(attributes["id"])
                for name in ("src", "href"):
                    value = attributes.get(name) or ""
                    if value.startswith(("https://", "http://")):
                        self.external.append(value)

        parser = Parser()
        parser.feed(page)
        self.assertTrue(
            {
                "archive-format",
                "machine-type",
                "testdata",
                "system-info",
                "tools-body",
                "size-chart",
                "create-chart",
                "extract-chart",
                "cpu-chart",
                "ram-chart",
                "cpu-legend",
                "ram-legend",
                "totals-body",
                "failure-popover",
                "timeline-popover",
            }.issubset(parser.ids)
        )
        self.assertTrue(
            {"read-chart", "write-chart", "read-legend", "write-legend"}.isdisjoint(
                parser.ids
            )
        )
        self.assertEqual(parser.external, [])
        self.assertIn(
            "<th>CPU total (s)</th><th>Time (s)</th><th>Avg CPU (%)</th>", page
        )
        self.assertIn("<th>Time ratio</th>", page)
        self.assertIn("result.timeFactor", page)
        self.assertIn("result.ramFactor", page)
        self.assertIn("comparison-better", page)
        self.assertIn("comparison-worse", page)
        self.assertIn("cell.colSpan = 10", page)
        self.assertIn("const totalWallSeconds = result =>", page)
        self.assertIn("formatOptional(totalWallSeconds(result), ' s', 3)", page)
        self.assertIn("value <= 1 ? 'comparison-better' : 'comparison-worse'", page)
        match = re.search(
            r'<script\b[^>]*\bid="benchmark-data"[^>]*>(.*?)</script>',
            page,
            re.DOTALL,
        )
        self.assertIsNotNone(match)
        assert match is not None
        payload = _web_payload(page)
        machine = payload["machines"][0]
        testdata = machine["testdata"][0]
        self.assertEqual(testdata["formats"], ["zip", "tar"])
        self.assertIn("model", machine["cpu"])
        self.assertIn("kernel", machine["os"])
        self.assertIsInstance(machine["filesystems"], list)
        meta = re.search(
            r'<meta name="benchmark-script-sha256" content="([0-9a-f]{64})">',
            page,
        )
        self.assertIsNotNone(meta)
        assert meta is not None
        self.assertEqual(
            meta.group(1), benchmark.file_sha256(Path(benchmark.__file__).resolve())
        )
        zip_result = testdata["results"][0]
        self.assertEqual(zip_result["tool"], tool)
        self.assertEqual(zip_result["actionId"], "create:zip")
        self.assertEqual(zip_result["totalCpuSeconds"], 1.5)
        self.assertEqual(zip_result["averageCpuPercent"], 75.0)
        self.assertNotIn("bytesRead", zip_result)
        self.assertNotIn("bytesWritten", zip_result)
        self.assertEqual(set(zip_result["series"]), {"cpu", "ram"})
        self.assertEqual(zip_result["series"]["cpu"], [[0.1, 50.0]])
        self.assertNotEqual(zip_result["color"], testdata["results"][1]["color"])
        for text in (
            "const all = element('option', '', 'All')",
            "const scheduleRender =",
            "const syncUrl =",
            "new ResizeObserver",
            "window.requestAnimationFrame",
            "window.history.replaceState",
            "container-type: inline-size",
            "@media (prefers-reduced-motion: reduce)",
            'class="header-top"',
            "machineSelect.addEventListener('change'",
            "testdataSelect.addEventListener('change'",
            "function renderSystemInfo()",
            "function renderTools()",
            "select.addEventListener('change'",
            "button.setAttribute('aria-pressed'",
            "new URLSearchParams(window.location.search)",
            "@media (prefers-color-scheme: dark)",
            "renderBarChart('size-chart'",
            "Object.keys(metricNames).forEach",
            "row.dataset.actionId = result.actionId",
            "bindHighlight(row, 'actionId', result.actionId)",
            "bindHighlight(node, 'seriesKey', key)",
            "'.timeline-series[data-series-key]'",
            "['Max y value'",
            "['Avg (linear average)'",
            "['Time to finish'",
            "svg.addEventListener('wheel'",
            "{passive: false}",
            "svg.addEventListener('pointerdown'",
            "svg.addEventListener('pointermove'",
            "const constrainTimelineView =",
            "svg.addEventListener('dblclick'",
            "if (event.key === '0')",
        ):
            self.assertIn(text, page)
        self.assertNotIn("__WEB_", page)

    def test_interactive_web_report_failure_popup_data_and_interactions(self) -> None:
        failure = 'exit 42\n</script><script>alert("failure")</script>'
        commandline = "zarc create 'output file.tar' source"
        failed = benchmark.Result(
            "create",
            "tar",
            "zarc create",
            status="failed",
            seconds=[0.25],
            archive_bytes=123,
            detail=failure,
            commandline=commandline,
            cwd="/tmp/source parent",
        )
        page = benchmark.interactive_web_report([failed], [], 1024)
        result = _web_payload(page)["machines"][0]["testdata"][0]["results"][0]
        self.assertEqual(result["failureReason"], failure)
        self.assertEqual(result["commandline"], commandline)
        self.assertEqual(result["cwd"], "/tmp/source parent")
        for text in (
            'id="failure-popover" role="tooltip" hidden',
            "<th>Status</th>",
            "if (result.status === 'failed')",
            "if (result.status !== 'ok') return null;",
            "row.classList.add('failure-row')",
            "row.dataset.failureReason = result.failureReason",
            "row.dataset.actionId = result.actionId",
            "bindFailurePopup(row);",
            "row.addEventListener('mouseenter', () => showFailure(row))",
            "row.addEventListener('focus', () => showFailure(row))",
            "failurePopover.addEventListener('mouseenter', cancelFailureHide)",
            "failurePopover.addEventListener('mouseleave', () => scheduleFailureHide())",
            "if (event.key === 'Escape') {",
            "const positionFailure = () =>",
            "window.innerWidth - width - 12",
            "window.innerHeight - 12",
        ):
            self.assertIn(text, page)

    def test_web_report_merges_matching_hash_and_preserves_template(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            output = Path(temporary) / "benchmarks.html"
            with patch.object(benchmark, "file_sha256", return_value="a" * 64):
                first = benchmark.interactive_web_report(
                    [_web_result("old", 1.0)],
                    [],
                    1024,
                    output_path=output,
                    machine=_web_machine("machine-a"),
                    testdata={"id": "data-a", "name": "Dataset A"},
                    tools={"zip": {"version": "1"}},
                )
                customized = first.replace(
                    "<main>", "<!-- preserve this template --><main>", 1
                )
                output.write_text(customized, encoding="utf-8")
                second = benchmark.interactive_web_report(
                    [_web_result("new", 2.0, "tar")],
                    [],
                    2048,
                    output_path=output,
                    machine=_web_machine("machine-a"),
                    testdata={"id": "data-b", "name": "Dataset B"},
                    tools={"tar": {"version": "2"}},
                )
                marker = '<script type="application/octet-stream" id="benchmark-data">'
                self.assertEqual(
                    second.split(marker, 1)[0], customized.split(marker, 1)[0]
                )
                self.assertEqual(
                    second.split("</script>", 1)[1],
                    customized.split("</script>", 1)[1],
                )
                output.write_text(second, encoding="utf-8")
                payload = _web_payload(second)
                self.assertEqual(len(payload["machines"]), 1)
                entries = payload["machines"][0]["testdata"]
                self.assertEqual(
                    [entry["id"] for entry in entries], ["data-a", "data-b"]
                )
                self.assertEqual(entries[0]["results"][0]["tool"], "old")
                self.assertEqual(entries[1]["results"][0]["tool"], "new")

                third = benchmark.interactive_web_report(
                    [_web_result("updated", 3.0)],
                    [],
                    3072,
                    output_path=output,
                    machine=_web_machine("machine-a"),
                    testdata={"id": "data-a", "name": "Dataset A"},
                    tools={"zip": {"version": "3"}},
                )
                output.write_text(third, encoding="utf-8")
                entries = _web_payload(third)["machines"][0]["testdata"]
                self.assertEqual(len(entries), 2)
                self.assertEqual(entries[0]["results"][0]["tool"], "updated")
                self.assertEqual(entries[0]["results"][0]["seconds"], [3.0])
                self.assertEqual(entries[0]["tools"]["zip"]["version"], "3")
                self.assertEqual(entries[1]["results"][0]["tool"], "new")
                self.assertEqual(entries[1]["sourceBytes"], 2048)
                self.assertEqual(entries[1]["tools"]["tar"]["version"], "2")

                fourth = benchmark.interactive_web_report(
                    [_web_result("other-machine", 4.0)],
                    [],
                    4096,
                    output_path=output,
                    machine=_web_machine("machine-b"),
                    testdata={"id": "data-c", "name": "Dataset C"},
                    tools={},
                )
                payload = _web_payload(fourth)
                self.assertEqual(len(payload["machines"]), 2)
                self.assertEqual(payload["currentMachineId"], "machine-b")
                self.assertEqual(len(payload["machines"][0]["testdata"]), 2)
                self.assertEqual(len(payload["machines"][1]["testdata"]), 1)

    def test_web_report_recreates_when_script_hash_changes(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            output = Path(temporary) / "benchmarks.html"
            with patch.object(benchmark, "file_sha256", return_value="a" * 64):
                first = benchmark.interactive_web_report(
                    [_web_result("old", 1.0)],
                    [],
                    1024,
                    output_path=output,
                    machine=_web_machine("machine-a"),
                    testdata={"id": "data-a", "name": "Dataset A"},
                    tools={},
                )
                output.write_text(
                    first.replace("<main>", "<!-- old template --><main>", 1),
                    encoding="utf-8",
                )
            with patch.object(benchmark, "file_sha256", return_value="b" * 64):
                recreated = benchmark.interactive_web_report(
                    [_web_result("fresh", 2.0)],
                    [],
                    2048,
                    output_path=output,
                    machine=_web_machine("machine-a"),
                    testdata={"id": "data-a", "name": "Dataset A"},
                    tools={},
                )
            payload = _web_payload(recreated)
            self.assertEqual(len(payload["machines"]), 1)
            entries = payload["machines"][0]["testdata"]
            self.assertEqual(len(entries), 1)
            self.assertEqual(entries[0]["results"][0]["tool"], "fresh")
            self.assertNotIn("<!-- old template -->", recreated)
            self.assertIn(f'content="{"b" * 64}"', recreated)

    def test_web_report_recreates_invalid_embedded_data(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            output = Path(temporary) / "benchmarks.html"
            script_hash = "a" * 64
            invalid = {
                "schema": benchmark.WEB_REPORT_SCHEMA,
                "machines": [{"id": "broken", "testdata": {}}],
            }
            output.write_text(
                f'<meta name="benchmark-script-sha256" content="{script_hash}">\n'
                '<meta name="benchmark-data-encoding" content="json">\n'
                '<script type="application/json" id="benchmark-data">'
                f"{json.dumps(invalid)}</script>\n"
                '<script>\n(() => {\n  \'use strict\';\n'
                "  const data = JSON.parse(document.getElementById('benchmark-data').textContent);\n"
                '  document.body.dataset.renderState = data.schema;\n'
                '})();\n</script>',
                encoding="utf-8",
            )
            with patch.object(benchmark, "file_sha256", return_value=script_hash):
                page = benchmark.interactive_web_report(
                    [_web_result("fresh", 1.0)],
                    [],
                    1024,
                    output_path=output,
                    machine=_web_machine("machine-a"),
                    testdata={"id": "data-a", "name": "Dataset A"},
                    tools={},
                )
            payload = _web_payload(page)
            self.assertEqual(len(payload["machines"]), 1)
            self.assertEqual(payload["machines"][0]["id"], "machine-a")
            self.assertEqual(
                payload["machines"][0]["testdata"][0]["results"][0]["tool"],
                "fresh",
            )

    def test_write_benchmark_reports_creates_html_and_metadata(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            archive = root / "input.zar"
            archive.write_bytes(b"archive")
            source = root / "source"
            source.mkdir()
            (source / "file").write_bytes(b"data")
            result = benchmark.Result(
                "create",
                "zip",
                "zip",
                status="ok",
                seconds=[2.0],
                archive_bytes=1024,
                peak_rss_bytes=1024,
                total_cpu_seconds=1.0,
            )
            report = root / "reports" / "benchmark.md"
            web, md_path, chart_path = benchmark.write_benchmark_reports(
                report,
                archive,
                source,
                benchmark.manifest(source),
                [result],
                [],
                {},
                1,
            )
            self.assertEqual(md_path, benchmark.MD_REPORT_PATH)
            self.assertEqual(chart_path, benchmark.MD_REPORT_PATH.with_suffix(".svg"))
            self.assertEqual(web, report)
            self.assertTrue(web.is_file())
            page = web.read_text(encoding="utf-8")
            self.assertIn('id="archive-format"', page)
            self.assertIn('id="cpu-chart"', page)
            self.assertIn('id="ram-chart"', page)
            self.assertNotIn('id="read-chart"', page)
            self.assertNotIn('id="write-chart"', page)
            self.assertIn(
                'name="benchmark-data-encoding" content="gzip+base64"', page
            )
            self.assertIn("DecompressionStream('gzip')", page)
            payload = _web_payload(page)
            self.assertEqual(payload["schema"], benchmark.WEB_REPORT_SCHEMA)
            testdata = payload["machines"][0]["testdata"][0]
            self.assertEqual(testdata["sourceFiles"], 1)
            self.assertEqual(testdata["sha256"], benchmark.file_sha256(archive))

            result.seconds = [3.0]
            benchmark.write_benchmark_reports(
                report,
                archive,
                source,
                benchmark.manifest(source),
                [result],
                [],
                {},
                1,
            )
            merged = _web_payload(web.read_text(encoding="utf-8"))
            entries = merged["machines"][0]["testdata"]
            self.assertEqual(len(entries), 1)
            self.assertEqual(entries[0]["results"][0]["seconds"], [3.0])

    def test_markdown_reports_measurements_and_skips(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            archive = Path(temporary) / "input.zar"
            archive.write_bytes(b"archive")
            source = Path(temporary) / "source"
            source.mkdir()
            (source / "file").write_bytes(b"data")
            created = benchmark.Result(
                "create",
                "zip",
                "zip",
                status="ok",
                seconds=[1.0, 3.0],
                archive_bytes=1024,
            )
            skipped = benchmark.Result(
                "extract", "rar", "unrar", status="skipped", detail="missing utility"
            )
            report = benchmark.markdown_report(
                archive,
                source,
                benchmark.manifest(source),
                [created],
                [skipped],
                {},
                2,
                chart_path=Path(temporary) / "charts.svg",
            )
            plain_report = report.replace("**", "")
            self.assertIn(
                "| zip | zip | 0.0 MiB | — | 1.000 s | 2.000 s | 3.000 s | ok |",
                plain_report,
            )
            self.assertIn(
                "| rar | unrar | — | — | — | — | — | skipped: missing utility |",
                plain_report,
            )
            self.assertIn("Repetitions per case: 2", report)
            self.assertIn("Max RSS", report)
            self.assertNotIn("Peak RSS", report)
            self.assertIn(
                "Every selected foreign output format is measured through "
                "`zarc export --existing overwrite` from the source ZAR and through "
                "direct `zarc create` from the extracted tree",
                report,
            )
            self.assertIn("Windows export adds `--collision rename`", report)
            self.assertIn("only native-tool outputs are extracted", report)
            self.assertIn(
                "direct-create and export outputs are deleted without extraction",
                report,
            )
            self.assertIn("The Tool column identifies the extractor", report)
            self.assertIn(
                "![Archive size, creation time, extraction time, and RAM charts](./charts.svg)",
                report,
            )
            self.assertIn("[Open the interactive chart directly](./charts.svg)", report)

    def test_markdown_reports_zarc_only_filter(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            archive = Path(temporary) / "input.zar"
            archive.write_bytes(b"archive")
            source = Path(temporary) / "source"
            source.mkdir()
            (source / "file").write_bytes(b"data")
            report = benchmark.markdown_report(
                archive,
                source,
                benchmark.manifest(source),
                [],
                [],
                {},
                1,
                zarc_only=True,
            )
            self.assertIn("Filter: only zarc export/create", report)
            self.assertIn("native tools were excluded", report)
            self.assertIn("zarc-created archives were used for extraction", report)
            self.assertIn("RAR creation uses `zarc export` and `zarc create`", report)
            self.assertIn("Extraction rows use only `zarc`'s importer", report)
            self.assertNotIn("RAR creation is timed with native `rar`", report)
            self.assertNotIn("Extraction rows compare each selected format", report)

    def test_archive_defaults_and_multiple_forwarding(self) -> None:
        self.assertEqual(
            benchmark.DEFAULT_ARCHIVE_NAMES,
            (
                "small_archive",
                "duplicates",
                "icons",
                "linux-4.0.1",
                "linux-6.18.67-built",
            ),
        )
        tools = {"zarc": "/bin/zarc"}
        with (
            patch.object(benchmark, "locate_tools", return_value=tools),
            patch.object(benchmark, "benchmark", return_value=0) as run_benchmark,
            contextlib.redirect_stdout(io.StringIO()),
        ):
            self.assertEqual(
                benchmark.main(
                    [
                        "--format",
                        "zar",
                        "--archives",
                        "first.zar",
                        "second.zar",
                    ]
                ),
                0,
            )
        self.assertEqual(run_benchmark.call_count, 2)
        self.assertEqual(
            [call.args[0] for call in run_benchmark.call_args_list],
            [Path("first.zar").resolve(), Path("second.zar").resolve()],
        )
        for call in run_benchmark.call_args_list:
            self.assertTrue(call.kwargs["include_encrypted"])

        with (
            patch.object(
                benchmark,
                "DEFAULT_ARCHIVES",
                (Path("default-one.zar"), Path("default-two.zar")),
            ),
            patch.object(benchmark, "locate_tools", return_value=tools),
            patch.object(benchmark, "benchmark", return_value=0) as run_benchmark,
            contextlib.redirect_stdout(io.StringIO()),
        ):
            self.assertEqual(benchmark.main(["--format", "zar"]), 0)
        self.assertEqual(run_benchmark.call_count, 2)

        with (
            contextlib.redirect_stderr(io.StringIO()),
            self.assertRaises(SystemExit) as error,
        ):
            benchmark.main(["--archive", "old.zar"])
        self.assertEqual(error.exception.code, 2)

    def test_main_packs_results_after_all_archives(self) -> None:
        tools = {"zarc": "/bin/zarc"}
        observed: dict[str, int] = {}

        def fake_benchmark(archive: Path, *args: object, **kwargs: object) -> int:
            collection = kwargs["result_collection"]
            assert isinstance(collection, Path)
            run = collection / f"{archive.stem}-run"
            (run / "results").mkdir(parents=True)
            (run / "run.json").write_text("{}", encoding="utf-8")
            (run / "results" / "case.json").write_text("{}", encoding="utf-8")
            return 0

        with (
            patch.object(benchmark, "locate_tools", return_value=tools),
            patch.object(
                benchmark, "benchmark", side_effect=fake_benchmark
            ) as run_benchmark,
            patch.object(benchmark, "pack_benchmark_results") as pack,
            contextlib.redirect_stdout(io.StringIO()),
        ):
            pack.side_effect = lambda collection, zarc, **kwargs: (
                observed.update(
                    benchmarks=run_benchmark.call_count,
                    json_files=len(list(collection.rglob("*.json"))),
                )
                or Path("results.zar")
            )
            self.assertEqual(
                benchmark.main(
                    [
                        "--format",
                        "zar",
                        "--archives",
                        "first.zar",
                        "second.zar",
                        "--timeout",
                        "12",
                    ]
                ),
                0,
            )

        self.assertEqual(run_benchmark.call_count, 2)
        pack.assert_called_once()
        self.assertEqual(pack.call_args.args[1], "/bin/zarc")
        self.assertEqual(pack.call_args.kwargs["timeout"], 12)
        self.assertEqual(observed, {"benchmarks": 2, "json_files": 4})

    def test_manifest_folders_and_testdata_encryption_identity(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "source"
            (source / "folder" / "nested").mkdir(parents=True)
            (source / "empty").mkdir()
            (source / "root.txt").write_bytes(b"root")
            (source / "folder" / "nested" / "file.txt").write_bytes(b"payload")
            try:
                (source / "linked").symlink_to(
                    source / "folder", target_is_directory=True
                )
            except OSError:
                pass

            files, folders = benchmark.manifest_and_folders(source)
            self.assertEqual(folders, 3)
            self.assertEqual(benchmark.count_folders(source), folders)
            self.assertEqual(
                files,
                {"root.txt": 4, "folder/nested/file.txt": 7},
            )
            self.assertEqual(benchmark.manifest(source), files)

            archive = root / "input.zar"
            archive.write_bytes(b"archive")
            plain = benchmark.testdata_information(
                archive, files, source_folders=folders
            )
            encrypted = benchmark.testdata_information(
                archive, files, source_folders=folders, encrypted=True
            )
            self.assertEqual(plain["sourceFolders"], 3)
            self.assertEqual(encrypted["sourceFolders"], 3)
            self.assertNotEqual(plain["id"], encrypted["id"])
            self.assertFalse(plain["encrypted"])
            self.assertTrue(encrypted["encrypted"])
            self.assertTrue(encrypted["name"].endswith("(encrypted)"))

            page = benchmark.interactive_web_report(
                [],
                [],
                sum(files.values()),
                machine=_web_machine("machine-a"),
                testdata=encrypted,
            )
            payload = _web_payload(page)
            testdata = payload["machines"][0]["testdata"][0]
            self.assertEqual(testdata["sourceFolders"], 3)
            self.assertIn("testdata.sourceFolders", page)
            self.assertIn("source${files}${folders}", page)

    def test_encrypted_command_builders_cover_password_formats(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "source"
            source.mkdir()
            tools = {
                name: f"/bin/{name}"
                for name in (
                    "zarc",
                    "zip",
                    "unzip",
                    "7z",
                    "tar",
                    "rar",
                    "unrar",
                    "openssl",
                )
            }
            password = "test-secret"

            zip_create = benchmark.creation_commands(
                "zip",
                root / "a.zip",
                source,
                tools,
                encrypted=True,
                password=password,
            )
            self.assertEqual(len(zip_create), 1)
            self.assertIn(f"-P{password}", zip_create[0].command)
            self.assertIsNone(zip_create[0].input_data)
            self.assertNotIn(
                password,
                benchmark.format_command(zip_create[0].command, (password,)),
            )

            seven_create = benchmark.creation_commands(
                "7z",
                root / "a.7z",
                source,
                tools,
                encrypted=True,
                password=password,
            )
            self.assertIn("-mhe=on", seven_create[0].command)
            self.assertIn(f"-p{password}", seven_create[0].command)
            self.assertNotIn(
                password,
                benchmark.format_command(seven_create[0].command, (password,)),
            )

            rar_create = benchmark.creation_commands(
                "rar",
                root / "a.rar",
                source,
                tools,
                encrypted=True,
                password=password,
            )
            self.assertTrue(
                any(
                    argument.startswith(f"-hp{password}")
                    for argument in rar_create[0].command
                )
            )
            self.assertNotIn(
                password,
                benchmark.format_command(rar_create[0].command, (password,)),
            )

            zar_create = benchmark.creation_commands(
                "zar",
                root / "a.zar",
                source,
                tools,
                creator="zarc create",
                encrypted=True,
                password=password,
            )
            self.assertIn("--password-stdin", zar_create[0].command)
            self.assertIn("aes-256-gcm", zar_create[0].command)
            self.assertEqual(zar_create[0].input_data, b"test-secret\n")

            export_create = benchmark.creation_commands(
                "zip",
                root / "export.zip",
                source,
                tools,
                creator="zarc export",
                source_archive=root / "input.zar",
                encrypted=True,
                password=password,
            )
            self.assertIn("--output-password-stdin", export_create[0].command)
            self.assertEqual(export_create[0].input_data, b"test-secret\n")

            zip_extract, _ = benchmark.extraction_commands_for_tool(
                "zip",
                "unzip",
                tools["unzip"],
                root / "a.zip",
                root / "out-zip",
                tools,
                encrypted=True,
                password=password,
            )
            self.assertIn(f"-P{password}", zip_extract[0].command)
            self.assertIsNone(zip_extract[0].input_data)

            seven_extract, _ = benchmark.extraction_commands_for_tool(
                "7z",
                "7z",
                tools["7z"],
                root / "a.7z",
                root / "out-7z",
                tools,
                encrypted=True,
                password=password,
            )
            self.assertIn(f"-p{password}", seven_extract[0].command)

            rar_extract, _ = benchmark.extraction_commands_for_tool(
                "rar",
                "unrar",
                tools["unrar"],
                root / "a.rar",
                root / "out-rar",
                tools,
                encrypted=True,
                password=password,
            )
            self.assertIn(f"-p{password}", rar_extract[0].command)

            zarc_rar_extract, _ = benchmark.extraction_commands_for_tool(
                "rar",
                "zarc",
                tools["zarc"],
                root / "a.rar",
                root / "out-zarc-rar",
                tools,
                encrypted=True,
                password=password,
            )
            self.assertIn("--rar-password", zarc_rar_extract[0].command)
            self.assertTrue(zarc_rar_extract[0].interactive)
            self.assertEqual(zarc_rar_extract[0].input_data, b"test-secret\n")

    def test_encrypted_tar_commands_use_cms_before_and_after_tar(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / "source"
            source.mkdir()
            tools = {
                "tar": "/bin/tar",
                "zarc": "/bin/zarc",
                "openssl": "/bin/openssl",
            }
            password = "test-secret"
            certificate = root / "cert.pem"
            private_key = root / "key.pem"

            created = benchmark.creation_commands(
                "tar.gz",
                root / "a.tar.gz.cms",
                source,
                tools,
                encrypted=True,
                password=password,
                certificate=certificate,
                private_key=private_key,
                temporary_directory=root,
            )
            self.assertEqual(len(created), 2)
            self.assertEqual(created[0].command[0], tools["tar"])
            self.assertIn("cms", created[1].command)
            self.assertIn("-encrypt", created[1].command)

            extracted, temporary_files = benchmark.extraction_commands_for_tool(
                "tar.gz",
                "tar",
                tools["tar"],
                root / "a.tar.gz.cms",
                root / "out-tar",
                tools,
                encrypted=True,
                password=password,
                certificate=certificate,
                private_key=private_key,
                temporary_directory=root,
            )
            self.assertEqual(len(extracted), 2)
            self.assertIn("-decrypt", extracted[0].command)
            self.assertEqual(extracted[1].command[0], tools["tar"])
            self.assertEqual(len(temporary_files), 1)
            self.assertTrue(temporary_files[0].name.startswith("decrypted-"))

    def test_run_invocations_combines_resources_and_redacts_errors(self) -> None:
        calls: list[tuple[list[str], dict[str, object]]] = []

        def fake_execute(
            command: list[str], **kwargs: object
        ) -> tuple[object, int, list[object], benchmark.ProcessTotals]:
            calls.append((command, kwargs))
            first = command == ["first"]
            return (
                subprocess.CompletedProcess(command, 0, ""),
                100 if first else 200,
                [benchmark.MonitorSample(0.05, 100)],
                benchmark.ProcessTotals(total_cpu_seconds=1.0 if first else 2.0),
            )

        invocations = [
            benchmark.CommandInvocation(["first"]),
            benchmark.CommandInvocation(
                ["second"], input_data=b"test-secret\n", interactive=True
            ),
        ]
        samples: list[benchmark.MonitorSample | tuple[float, int]] = []
        totals = benchmark.ProcessTotals()
        with (
            patch.object(benchmark, "_execute", side_effect=fake_execute),
            patch.object(
                benchmark.time,
                "perf_counter",
                side_effect=(0.0, 0.1, 0.2, 0.4, 0.5, 0.6),
            ),
        ):
            elapsed, peak = benchmark.run_invocations(
                invocations,
                timeout=10,
                task=None,
                memory_samples=samples,
                resource_totals=totals,
                redactions=("test-secret",),
            )
        self.assertAlmostEqual(elapsed, 0.6)
        self.assertEqual(peak, 200)
        self.assertEqual(totals.total_cpu_seconds, 3.0)
        self.assertEqual(len(calls), 2)
        self.assertEqual(calls[1][1]["input_data"], b"test-secret\n")
        self.assertTrue(calls[1][1]["interactive"])
        self.assertEqual(
            [sample.elapsed for sample in samples],
            [0.05, 0.15000000000000002],
        )

        with patch.object(
            benchmark,
            "_execute",
            return_value=(
                subprocess.CompletedProcess(["bad"], 1, "test-secret"),
                None,
                [],
                benchmark.ProcessTotals(),
            ),
        ):
            with self.assertRaises(RuntimeError) as error:
                benchmark.run(["bad"], redactions=("test-secret",))
        self.assertNotIn("test-secret", str(error.exception))
        self.assertIn("[redacted]", str(error.exception))


if __name__ == "__main__":
    unittest.main()
