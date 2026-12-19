from __future__ import annotations

import contextlib
import io
import subprocess
import tempfile
import threading
import time
import unittest
from pathlib import Path
from unittest.mock import patch

from scripts import benchmark_extract_create as benchmark


class BenchmarkExtractCreateTests(unittest.TestCase):
    def test_progress_is_flushed_to_stderr(self) -> None:
        output = io.StringIO()
        with contextlib.redirect_stderr(output):
            benchmark.report_progress("extract", 2, 5, "zip with unzip")
        self.assertEqual(output.getvalue(), "[extract 2/5] zip with unzip\n")

    def test_run_emits_heartbeat_while_subprocess_is_running(self) -> None:
        finished = threading.Event()

        def slow_run(*args: object, **kwargs: object) -> subprocess.CompletedProcess[str]:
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

    def test_run_reports_failure_output_and_accepts_progress_task(self) -> None:
        failed = subprocess.CompletedProcess(["tool"], 1, "diagnostic output")
        with patch.object(benchmark.subprocess, "run", return_value=failed) as run:
            with self.assertRaisesRegex(RuntimeError, "diagnostic output"):
                benchmark.run(["tool"], task="testing progress")
        self.assertEqual(run.call_args.kwargs["stdout"], subprocess.PIPE)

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
        archive = Path("/tmp/out/archive.zip")
        command, cwd = benchmark.create_command("zip", archive, source, tools)
        self.assertEqual(command[:4], ["/usr/bin/zip", "-q", "-r", "-6"])
        self.assertEqual(cwd, source.parent)

        command, cwd = benchmark.create_command("tar.xz", Path("/tmp/out/a.tar.xz"), source, tools)
        self.assertEqual(command[:2], ["/usr/bin/tar", "-cJf"])
        self.assertIsNone(cwd)

        command, cwd = benchmark.create_command(
            "7z", Path("/tmp/out/a.7z"), source, tools, creator="zarc"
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
            "tar.xz", Path("/tmp/out/a.tar.xz"), source, tools, creator="zarc"
        )
        self.assertIn(["--compression-level", "6"], [command[i : i + 2] for i in range(len(command) - 1)])
        self.assertEqual(command[-2:], ["/tmp/out/a.tar.xz", "source"])
        self.assertEqual(cwd, source.parent)

        command, cwd = benchmark.create_command("tar", Path("/tmp/out/a.tar"), source, tools)
        self.assertEqual(command[:2], ["/usr/bin/tar", "-cf"])
        self.assertIsNone(cwd)

        command, cwd = benchmark.create_command("txz", Path("/tmp/out/a.txz"), source, tools, creator="zarc")
        self.assertEqual(command[3], "--no-progress")
        self.assertEqual(command[-2:], ["/tmp/out/a.txz", "source"])
        self.assertEqual(cwd, source.parent)

        command, cwd = benchmark.extraction_command(
            "rar", Path("/tmp/a.rar"), Path("/tmp/out"), tools
        )
        self.assertEqual(command[:3], ["/usr/bin/rar", "x", "-idq"])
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

    def test_creation_specs_include_each_direct_zarc_output_type(self) -> None:
        specs = benchmark.creation_specs()
        direct = [
            (fmt, creator, command_fmt, required)
            for fmt, creator, command_fmt, required in specs
            if creator == "zarc" and fmt != "zar"
        ]
        self.assertEqual(
            {fmt for fmt, _, _, _ in direct}, set(benchmark.ZARC_DIRECT_CREATE_FORMATS)
        )
        self.assertTrue(all(required == ["zarc"] for _, _, _, required in direct))

    def test_zarc_levels_match_native_creation_levels(self) -> None:
        self.assertEqual(benchmark.ZARC_COMPRESSION_LEVELS["zip"], 6)
        self.assertEqual(benchmark.ZARC_COMPRESSION_LEVELS["7z"], 5)
        for fmt in ("tar.gz", "tgz", "tar.xz", "txz"):
            self.assertEqual(benchmark.ZARC_COMPRESSION_LEVELS[fmt], 6)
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
        with patch.object(benchmark, "locate_tools", return_value={"tar": "/bin/tar"}), \
             patch.object(benchmark, "run") as run:
            with self.assertRaisesRegex(RuntimeError, "Missing required benchmark tools") as error:
                benchmark.benchmark(Path("source.zar"), None, Path("report.md"), 1)
        for tool in ("zarc", "zip", "unzip", "7z", "rar"):
            self.assertIn(tool, str(error.exception))
        run.assert_not_called()

    def test_check_tools_mode_returns_error_with_missing_tool_list(self) -> None:
        with patch.object(benchmark, "locate_tools", return_value={"tar": "/bin/tar"}), \
             patch.object(benchmark, "benchmark") as run_benchmark:
            self.assertEqual(benchmark.main(["--check-tools"]), 1)
        run_benchmark.assert_not_called()

    def test_markdown_reports_measurements_and_skips(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            archive = Path(temporary) / "input.zar"
            archive.write_bytes(b"archive")
            source = Path(temporary) / "source"
            source.mkdir()
            (source / "file").write_bytes(b"data")
            created = benchmark.Result(
                "create", "zip", "zip", status="ok", seconds=[1.0, 3.0], archive_bytes=1024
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
            )
            self.assertIn("| zip | zip | 0.0 MiB | 1.000 s | 2.000 s | 3.000 s | ok |", report)
            self.assertIn("| rar | unrar | — | — | — | — | skipped: missing utility |", report)
            self.assertIn("Repetitions per case: 2", report)
            self.assertIn("Every supported direct output format is also created with `zarc create`", report)



if __name__ == "__main__":
    unittest.main()