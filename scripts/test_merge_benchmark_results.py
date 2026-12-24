from __future__ import annotations

import datetime as dt
import json
from pathlib import Path
import subprocess
import tempfile
import unittest

from scripts import benchmark_archivers2 as benchmark
from scripts import merge_benchmark_results as merge

UTC = dt.timezone.utc


def make_result(
    operation: str = "create",
    fmt: str = "zip",
    tool: str = "native: zip",
    seconds: list[float] | None = None,
) -> benchmark.Result:
    return benchmark.Result(
        operation,
        fmt,
        tool,
        status="ok",
        seconds=seconds or [1.0],
        archive_bytes=1024,
        peak_rss_bytes=2048,
        total_cpu_seconds=0.5,
        memory_samples=[benchmark.MemorySample(0, 0.1, 2048, 50.0)],
        commandline="tool --example",
        cwd="/tmp",
    )


def cache_payload(result: benchmark.Result) -> dict[str, object]:
    return {
        "schema": benchmark.RESULT_CACHE_SCHEMA,
        "identity": benchmark.ResultCache.identity(result),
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
                [sample.run, sample.elapsed, sample.rss_bytes, sample.cpu_percent]
                for sample in result.memory_samples
            ],
        },
    }


def make_payload() -> dict[str, object]:
    result = benchmark._web_result_data(make_result(seconds=[1.0]))
    return {
        "schema": 2,
        "machines": [{
            "id": "machine-a",
            "label": "CPU · Ubuntu 22.04 LTS · ext4",
            "cpu": {"model": "CPU", "architecture": "x86_64", "logical_cpus": 8},
            "os": {"family": "Linux", "name": "Ubuntu", "pretty_name": "Ubuntu 22.04 LTS"},
            "filesystems": [{"type": "ext4", "paths": []}],
            "testdata": [{
                "id": "dataset-id",
                "name": "small_archive.zar",
                "archive": "/testdata/small_archive.zar",
                "archiveBytes": 1000,
                "sha256": "abc123",
                "sourceFiles": 10,
                "sourceFolders": 2,
                "sourceBytes": 5000,
                "encrypted": False,
                "formats": ["zip"],
                "results": [result],
                "tools": {"zip": {"path": "/usr/bin/zip", "version": "1"}},
            }],
        }],
        "currentMachineId": "machine-a",
        "currentTestdataId": "dataset-id",
        "updatedAt": "2026-01-02T00:00:00+00:00",
    }


def make_bundle(
    payload: dict[str, object],
    results: list[dict[str, object]],
    updated: dt.datetime,
    source: str = "run",
) -> merge.RunBundle:
    machine = merge.machine_for_archive(Path("CPU_Ubuntu_22.04_LTS_ext4.zar"), payload)
    testdata = merge.testdata_for_run(
        payload,
        machine,
        Path("benchmark-results/plain-small_archive-0123456789abcdef"),
    )
    testdata["results"] = results
    return merge.RunBundle(machine, testdata, updated, Path(source))


class MergeBenchmarkResultsTests(unittest.TestCase):
    def test_machine_matching_and_minimal_metadata(self) -> None:
        payload = make_payload()
        matched = merge.machine_for_archive(Path("CPU_Ubuntu_22.04_LTS_ext4.zar"), payload)
        self.assertEqual(matched["id"], "machine-a")
        self.assertEqual(matched["cpu"]["logical_cpus"], 8)
        minimal = merge.minimal_machine(
            "Intel64_Family_6_Model_198_Stepping_2,_GenuineIntel_Windows_11_10.0.26200_NTFS"
        )
        self.assertEqual(
            minimal["label"],
            "Intel64 Family 6 Model 198 Stepping 2, GenuineIntel · Windows 11 10.0.26200 · NTFS",
        )
        self.assertEqual(minimal["os"]["family"], "Windows")
        self.assertEqual(minimal["filesystems"][0]["type"], "NTFS")
        self.assertEqual(len(minimal["id"]), 16)

    def test_result_conversion_and_order(self) -> None:
        result = make_result(seconds=[2.0, 1.0, 3.0])
        converted = merge.result_from_cache(cache_payload(result), Path("result.json"))
        self.assertEqual(converted["minimum"], 1.0)
        self.assertEqual(converted["median"], 2.0)
        self.assertEqual(converted["maximum"], 3.0)
        self.assertEqual(converted["series"]["ram"], [(0.1, 2048 / 1024**3)])
        results = [
            benchmark._web_result_data(make_result("extract", "zip", "zarc")),
            benchmark._web_result_data(make_result("create", "zip", "zarc export")),
            benchmark._web_result_data(make_result("create", "zar", "zarc create")),
            benchmark._web_result_data(make_result("create", "zip", "native: zip")),
        ]
        ordered = sorted(results, key=merge.result_sort_key)
        self.assertEqual(
            [(item["operation"], item["format"], item["tool"]) for item in ordered],
            [
                ("create", "zar", "zarc create"),
                ("create", "zip", "native: zip"),
                ("create", "zip", "zarc export"),
                ("extract", "zip", "zarc"),
            ],
        )

    def test_merge_adds_native_comparison_factors(self) -> None:
        payload = make_payload()
        testdata = payload["machines"][0]["testdata"][0]
        native = benchmark._web_result_data(
            make_result("create", "zip", "native: zip", seconds=[2.0])
        )
        native["peakRssBytes"] = 100
        zarc = benchmark._web_result_data(
            make_result("create", "zip", "zarc create", seconds=[1.0])
        )
        zarc["peakRssBytes"] = 50
        testdata["results"] = [native, zarc]
        bundle = make_bundle(payload, [], dt.datetime(2026, 1, 3, tzinfo=UTC))
        bundle.testdata["results"] = [native, zarc]
        merged = merge.merge_payload(
            payload, [bundle], dt.datetime(2026, 1, 4, tzinfo=UTC)
        )
        rows = merged["machines"][0]["testdata"][0]["results"]
        zarc_row = next(result for result in rows if result["tool"] == "zarc create")
        self.assertEqual(zarc_row["timeFactor"], 0.5)
        self.assertEqual(zarc_row["ramFactor"], 0.5)

    def test_newest_run_wins_and_existing_metadata_is_preserved(self) -> None:
        payload = make_payload()
        older = make_bundle(
            payload,
            [benchmark._web_result_data(make_result(seconds=[5.0]))],
            dt.datetime(2026, 1, 1, tzinfo=UTC),
            "older",
        )
        newer_results = [
            benchmark._web_result_data(make_result(seconds=[9.0])),
            benchmark._web_result_data(make_result(tool="zarc create", seconds=[2.0])),
        ]
        newer = make_bundle(payload, newer_results, dt.datetime(2026, 1, 3, tzinfo=UTC), "newer")
        merged = merge.merge_payload(payload, [older, newer], dt.datetime(2026, 1, 4, tzinfo=UTC))
        entry = merged["machines"][0]["testdata"][0]
        self.assertEqual(entry["results"][0]["seconds"], [9.0])
        self.assertEqual(len(entry["results"]), 2)
        self.assertEqual(entry["tools"]["zip"]["version"], "1")
        self.assertEqual(entry["sourceFiles"], 10)
        self.assertEqual(merged["currentMachineId"], "machine-a")
        self.assertEqual(merged["currentTestdataId"], "dataset-id")
        self.assertEqual(payload["machines"][0]["testdata"][0]["results"][0]["seconds"], [1.0])

    def test_new_machine_does_not_reuse_tool_metadata(self) -> None:
        payload = make_payload()
        machine = merge.minimal_machine(
            "Intel64_Family_6_Model_198_Stepping_2,_GenuineIntel_Windows_11_10.0.26200_NTFS"
        )
        testdata = merge.testdata_for_run(
            payload, machine, Path("benchmark-results/plain-small_archive-0123456789abcdef")
        )
        testdata["results"] = [benchmark._web_result_data(make_result())]
        bundle = merge.RunBundle(
            machine, testdata, dt.datetime(2026, 1, 3, tzinfo=UTC), Path("new-machine")
        )
        merged = merge.merge_payload(payload, [bundle], dt.datetime(2026, 1, 4, tzinfo=UTC))
        self.assertEqual(len(merged["machines"]), 2)
        created = merged["machines"][1]["testdata"][0]
        self.assertEqual(created["id"], "dataset-id")
        self.assertEqual(created["sourceFiles"], 10)
        self.assertEqual(created["tools"], {})
        self.assertEqual(len(created["results"]), 1)
        self.assertEqual(merged["machines"][0]["testdata"][0]["tools"]["zip"]["version"], "1")

    def test_archive_loader_reads_run_and_result_json(self) -> None:
        payload = make_payload()
        with tempfile.TemporaryDirectory() as temporary:
            archive = Path(temporary) / "CPU_Ubuntu_22.04_LTS_ext4.zar"
            archive.write_bytes(b"archive")

            def extractor(source: Path, destination: Path) -> None:
                run = destination / "benchmark-results" / "plain-small_archive-0123456789abcdef"
                results = run / "results"
                results.mkdir(parents=True)
                (run / "run.json").write_text(json.dumps({
                    "schema": 3, "status": "ok", "updated_at": "2026-01-03T00:00:00+00:00",
                }))
                (results / "case.json").write_text(json.dumps(cache_payload(make_result())))

            bundles = merge.load_archive_bundles(archive, payload, extractor)
        self.assertEqual(len(bundles), 1)
        self.assertEqual(bundles[0].machine["id"], "machine-a")
        self.assertEqual(bundles[0].testdata["name"], "small_archive.zar")
        self.assertEqual(len(bundles[0].testdata["results"]), 1)
        self.assertEqual(bundles[0].updated_at.year, 2026)


    def test_html_replacement_preserves_template_and_backup(self) -> None:
        payload = make_payload()
        payload["machines"][0]["testdata"][0]["results"][0]["detail"] = "</script>&\u2028"
        text = (
            '<html>\r\n<meta name="viewport" content="width=device-width">'
            '<script type="application/json" id="benchmark-data">old</script>'
            '\r\n<script>\n(() => {\n  \'use strict\';\n'
            "  const data = JSON.parse(document.getElementById('benchmark-data').textContent);\n"
            '  document.body.dataset.renderState = data.schema;\n'
            '})();\n</script>\r\n<footer>custom template</footer>\r\n</html>\r\n'
        )
        updated = merge.replace_payload(text, payload)
        self.assertTrue(updated.startswith('<html>\r\n<meta name="viewport"'))
        self.assertIn('name="benchmark-data-encoding" content="gzip+base64"', updated)
        self.assertIn('<script type="application/octet-stream" id="benchmark-data">', updated)
        self.assertTrue(updated.endswith('</script>\r\n<footer>custom template</footer>\r\n</html>\r\n'))
        self.assertIn("await new Response(stream).json()", updated)
        match = merge.DATA_PATTERN.search(updated)
        self.assertIsNotNone(match)
        self.assertEqual(
            json.loads(
                json.dumps(
                    merge.benchmark._decode_web_payload(
                        match.group(0)[len(match.group(1)) : -len(match.group(2))],
                        "gzip+base64",
                    )
                )
            ),
            json.loads(json.dumps(payload)),
        )
        with tempfile.TemporaryDirectory() as temporary:
            output = Path(temporary) / "benchmarks.html"
            backup = Path(temporary) / "backup.html"
            output.write_bytes(text.encode())
            output.chmod(0o664)
            merge.write_payload(output, text, payload, backup)
            self.assertEqual(output.stat().st_mode & 0o777, 0o664)
            self.assertEqual(backup.read_bytes(), text.encode())
            self.assertIn("custom template", output.read_text())
            self.assertEqual(
                merge.read_payload(output)[0], json.loads(json.dumps(payload))
            )
            self.assertEqual(list(Path(temporary).glob("*.tmp")), [])

    def test_legacy_html_loader_is_upgraded_to_decode_compressed_data(self) -> None:
        old_page = """<html><head><meta name="viewport" content="width=device-width"></head>
<script type="application/json" id="benchmark-data">{}</script>
<script>
(() => {
  'use strict';
  const data = JSON.parse(document.getElementById('benchmark-data').textContent);
  document.body.dataset.machineCount = data.machines.length;
})();
</script></html>"""
        updated = merge.replace_payload(old_page, make_payload())
        self.assertIn("await new Response(stream).json()", updated)
        self.assertNotIn(
            "JSON.parse(document.getElementById('benchmark-data').textContent)",
            updated,
        )

    def test_real_zarc_archive_round_trip(self) -> None:
        try:
            zarc = merge.default_zarc()
        except FileNotFoundError as error:
            self.skipTest(str(error))
        payload = make_payload()
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            run = root / "benchmark-results" / "plain-small_archive-0123456789abcdef"
            results = run / "results"
            results.mkdir(parents=True)
            (run / "run.json").write_text(json.dumps({
                "schema": 3, "status": "ok", "updated_at": "2026-01-03T00:00:00+00:00",
            }))
            (results / "case.json").write_text(json.dumps(cache_payload(make_result())))
            archive = root / "CPU_Ubuntu_22.04_LTS_ext4.zar"
            subprocess.run(
                [str(zarc), "create", "--no-config", "--no-progress", str(archive), str(run)],
                check=True,
                capture_output=True,
            )
            bundles = merge.load_archive_bundles(
                archive,
                payload,
                lambda source, destination: merge.extract_with_zarc(source, destination, zarc),
            )
        self.assertEqual(len(bundles), 1)
        self.assertEqual(bundles[0].testdata["name"], "small_archive.zar")
        self.assertEqual(len(bundles[0].testdata["results"]), 1)


if __name__ == "__main__":
    unittest.main()

