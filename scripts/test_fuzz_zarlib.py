from __future__ import annotations

import argparse
import contextlib
import io
from pathlib import Path
import tempfile
import unittest
from types import SimpleNamespace
from unittest.mock import patch

import fuzz_zarlib


class FuzzZarlibTests(unittest.TestCase):
    def test_run_command_has_target_corpus_and_budgets(self) -> None:
        corpus = Path("/tmp/corpus")
        command = fuzz_zarlib.build_command(
            corpus=corpus,
            runs=123,
            timeout_seconds=4,
            max_len=4096,
            sanitizer="none",
            debug=True,
            toolchain="nightly-2026-12-17",
        )
        self.assertEqual(command[:5], ["cargo", "+nightly-2026-12-17", "fuzz", "run", "--sanitizer"])
        self.assertIn("none", command)
        self.assertIn("--dev", command)
        self.assertIn(fuzz_zarlib.TARGET, command)
        self.assertIn(str(corpus), command)
        self.assertIn("-runs=123", command)
        self.assertIn("-timeout=4", command)
        self.assertIn("-max_len=4096", command)

    def test_time_campaign_is_bounded(self) -> None:
        command = fuzz_zarlib.build_command(time_seconds=17)
        self.assertIn("-max_total_time=17", command)
        self.assertIn("-timeout=10", command)

    def test_dry_run_prints_command_without_spawning(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            output = io.StringIO()
            with (
                patch.object(fuzz_zarlib, "DEFAULT_CORPUS", Path(temporary)),
                patch.object(fuzz_zarlib, "ROOT", Path(temporary)),
                patch.object(fuzz_zarlib, "FUZZ_DIR", Path(temporary)),
                contextlib.redirect_stdout(output),
            ):
                (Path(temporary) / "Cargo.toml").write_text("[package]\n", encoding="utf-8")
                result = fuzz_zarlib.main(["--dry-run", "--runs", "3"])
            self.assertEqual(result, 0)
            self.assertIn("archive_and_frames", output.getvalue())

    def test_completed_campaign_writes_markdown_report(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            fuzz_dir = root / "fuzz"
            fuzz_dir.mkdir()
            (fuzz_dir / "Cargo.toml").write_text("[package]\n", encoding="utf-8")
            seeds = root / "seeds"
            seeds.mkdir()
            (seeds / "seed-a").write_bytes(b"seed")
            corpus = root / "corpus" / "target"
            report = root / "docs" / "campaign.md"

            with (
                patch.object(fuzz_zarlib, "ROOT", root),
                patch.object(fuzz_zarlib, "FUZZ_DIR", fuzz_dir),
                patch.object(fuzz_zarlib, "SEED_CORPUS", seeds),
                patch.object(fuzz_zarlib.shutil, "which", return_value="cargo-fuzz"),
                patch.object(
                    fuzz_zarlib.subprocess,
                    "run",
                    side_effect=[
                        SimpleNamespace(returncode=0, stdout="nightly (default)\n"),
                        SimpleNamespace(
                            returncode=0,
                            stdout="#1 INITED cov: 100 ft: 100\n#25 DONE cov: 120 ft: 140\n",
                            stderr="campaign stderr\n",
                        ),
                    ],
                ) as run,
                contextlib.redirect_stdout(io.StringIO()),
            ):
                result = fuzz_zarlib.main(
                    ["--corpus", str(corpus), "--report", str(report), "--runs", "25"]
                )

            self.assertEqual(result, 0)
            self.assertEqual(run.call_count, 2)
            self.assertTrue(run.call_args.kwargs["capture_output"])
            self.assertEqual(run.call_args.kwargs["text"], True)
            contents = report.read_text(encoding="utf-8")
            self.assertIn("**Status:** PASS", contents)
            self.assertIn("**Fuzzer executions:** 25", contents)
            self.assertIn("**Corpus inputs:** 1 before the run; 1 after the run", contents)
            self.assertIn("ContainerHeader::read_from", contents)
            self.assertIn("Archive extraction with resource limits", contents)
            self.assertIn("campaign stderr", contents)
            self.assertIn("-runs=25", contents)

    def test_failed_campaign_is_recorded_in_report(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            fuzz_dir = root / "fuzz"
            fuzz_dir.mkdir()
            (fuzz_dir / "Cargo.toml").write_text("[package]\n", encoding="utf-8")
            seeds = root / "seeds"
            seeds.mkdir()
            report = root / "report.md"

            with (
                patch.object(fuzz_zarlib, "ROOT", root),
                patch.object(fuzz_zarlib, "FUZZ_DIR", fuzz_dir),
                patch.object(fuzz_zarlib, "SEED_CORPUS", seeds),
                patch.object(fuzz_zarlib.shutil, "which", return_value="cargo-fuzz"),
                patch.object(
                    fuzz_zarlib.subprocess,
                    "run",
                    side_effect=[
                        SimpleNamespace(returncode=0, stdout="nightly (default)\n"),
                        SimpleNamespace(returncode=77, stdout="ERROR: fuzz target crashed\n", stderr="ASAN report\n"),
                    ],
                ),
                contextlib.redirect_stdout(io.StringIO()),
            ):
                result = fuzz_zarlib.main(["--report", str(report), "--runs", "3"])

            self.assertEqual(result, 77)
            contents = report.read_text(encoding="utf-8")
            self.assertIn("**Status:** FAIL", contents)
            self.assertIn("**Exit code:** 77", contents)
            self.assertIn("FAIL — campaign exited with status 77", contents)
            self.assertIn("ASAN report", contents)

    def test_missing_corpus_is_created_and_seeded_before_run(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            fuzz_dir = root / "fuzz"
            fuzz_dir.mkdir()
            (fuzz_dir / "Cargo.toml").write_text("[package]\n", encoding="utf-8")
            seeds = root / "seeds"
            seeds.mkdir()
            (seeds / "seed-a").write_bytes(b"seed")
            corpus = root / "corpus" / "target"
            calls: list[tuple[list[str], dict[str, object]]] = []

            def run(command: list[str], **kwargs: object) -> SimpleNamespace:
                calls.append((command, kwargs))
                return SimpleNamespace(returncode=0)

            with (
                patch.object(fuzz_zarlib, "ROOT", root),
                patch.object(fuzz_zarlib, "FUZZ_DIR", fuzz_dir),
                patch.object(fuzz_zarlib, "SEED_CORPUS", seeds),
                patch.object(fuzz_zarlib.shutil, "which", return_value="cargo-fuzz"),
                patch.object(
                    fuzz_zarlib.subprocess,
                    "run",
                    side_effect=[
                        SimpleNamespace(returncode=0, stdout="nightly-x86_64-unknown-linux-gnu (default)\n"),
                        SimpleNamespace(returncode=0),
                    ],
                ) as run,
                contextlib.redirect_stdout(io.StringIO()),
            ):
                self.assertEqual(
                    fuzz_zarlib.main(
                        ["--corpus", str(corpus), "--report", str(root / "report.md"), "--runs", "10"]
                    ),
                    0,
                )
            self.assertEqual((corpus / "seed-a").read_bytes(), b"seed")
            self.assertEqual(run.call_count, 2)
            self.assertEqual(run.call_args.kwargs["cwd"], fuzz_dir)
            self.assertFalse(run.call_args.kwargs["check"])
            self.assertEqual(run.call_args.kwargs["env"]["RUSTUP_TOOLCHAIN"], "nightly")

    def test_seed_copy_preserves_existing_fuzzer_discoveries(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            seeds = root / "seeds"
            corpus = root / "corpus"
            seeds.mkdir()
            (seeds / "seed").write_bytes(b"tracked")
            (seeds / "README.md").write_text("not a seed", encoding="utf-8")
            corpus.mkdir()
            (corpus / "seed").write_bytes(b"mutated discovery")
            (corpus / "generated").write_bytes(b"new discovery")
            self.assertEqual(fuzz_zarlib.prepare_corpus(corpus, seeds), 0)
            self.assertEqual((corpus / "seed").read_bytes(), b"mutated discovery")
            self.assertEqual((corpus / "generated").read_bytes(), b"new discovery")

    def test_seed_copy_ignores_documentation_files(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            seeds = root / "seeds"
            corpus = root / "corpus"
            seeds.mkdir()
            (seeds / "README.md").write_text("corpus docs", encoding="utf-8")
            (seeds / "seed").write_bytes(b"seed")
            self.assertEqual(fuzz_zarlib.prepare_corpus(corpus, seeds), 1)
            self.assertFalse((corpus / "README.md").exists())
            self.assertEqual((corpus / "seed").read_bytes(), b"seed")

    def test_positive_int_rejects_non_positive_or_invalid_values(self) -> None:
        for value in ("0", "-1", "not-a-number"):
            with self.subTest(value=value), self.assertRaises(argparse.ArgumentTypeError):
                fuzz_zarlib.positive_int(value)


if __name__ == "__main__":
    unittest.main()