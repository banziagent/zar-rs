"""Download benchmark reports and charts from an Archive benchmarks workflow run."""

from __future__ import annotations

import argparse
import json
from pathlib import Path
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parent.parent
BENCHMARKS_DIR = ROOT / "doc" / "benchmarks"
WORKFLOW_NAME = "Archive benchmarks"
PLATFORMS = {
    "linux-x64": ("linux", "x86_64"),
    "linux-arm64": ("linux", "arm64"),
    "windows-x64": ("windows", "x86_64"),
}
DATASETS = (
    "linux-4.0.1",
    "linux-6.18.67-built",
    "duplicates",
    "icons",
    "small_archive",
)


def latest_run_id(run_offset: int = 0) -> str:
    if run_offset > 0:
        raise ValueError("run history offset must be negative")
    history_index = -run_offset
    result = subprocess.run(
        [
            "gh",
            "run",
            "list",
            "--workflow",
            WORKFLOW_NAME,
            "--limit",
            str(history_index + 1),
            "--json",
            "databaseId,status,workflowName",
        ],
        check=True,
        capture_output=True,
        text=True,
    )
    runs = json.loads(result.stdout)
    if not runs:
        raise RuntimeError(f"No runs found for workflow {WORKFLOW_NAME!r}")

    if len(runs) <= history_index:
        raise RuntimeError(
            f"Only {len(runs)} run(s) found for {WORKFLOW_NAME!r}; "
            f"cannot go back {history_index} run(s)"
        )

    run = runs[history_index]
    if run.get("workflowName") != WORKFLOW_NAME:
        raise RuntimeError(f"Selected run does not belong to {WORKFLOW_NAME!r}")
    if run.get("status") != "completed":
        raise RuntimeError(
            f"Selected {WORKFLOW_NAME!r} run {run.get('databaseId')} "
            f"is not completed (status: {run.get('status')})"
        )
    run_id = run.get("databaseId")
    if not isinstance(run_id, int) or run_id < 1:
        raise RuntimeError(f"Invalid workflow run ID: {run_id!r}")
    return str(run_id)


def results_for_artifact(artifact_dir: Path) -> list[Path]:
    artifact_name = artifact_dir.name
    for platform, (os_name, arch) in PLATFORMS.items():
        for dataset in DATASETS:
            if artifact_name != f"archive-benchmark-{platform}-{dataset}":
                continue
            result_patterns = (
                (f"benchmark-report-{os_name}-{arch}", f"-gh-{dataset}.md"),
                (f"benchmark-charts-{os_name}-{arch}", f"-gh-{dataset}.svg"),
            )
            return sorted(
                path
                for path in artifact_dir.rglob("*")
                if path.is_file()
                and not path.is_symlink()
                and any(
                    path.name.startswith(prefix) and path.name.endswith(suffix)
                    for prefix, suffix in result_patterns
                )
            )
    return []


def download_latest_benchmarks(
    destination: Path = BENCHMARKS_DIR, run_offset: int = 0
) -> list[Path]:
    run_id = latest_run_id(run_offset)
    with tempfile.TemporaryDirectory(prefix="archive-benchmarks-") as temporary:
        download_dir = Path(temporary)
        subprocess.run(
            ["gh", "run", "download", run_id, "--dir", str(download_dir)],
            check=True,
        )

        artifacts = sorted(
            path
            for path in download_dir.iterdir()
            if path.is_dir() and path.name.startswith("archive-benchmark-")
        )
        if not artifacts:
            raise RuntimeError(f"No benchmark artifacts found in workflow run {run_id}")

        files_to_copy: dict[str, Path] = {}
        for artifact in artifacts:
            results = results_for_artifact(artifact)
            if not results:
                raise RuntimeError(
                    f"No benchmark result files matching artifact {artifact.name!r}"
                )
            for source in results:
                if source.name in files_to_copy:
                    raise RuntimeError(
                        f"Multiple artifacts contain a result named {source.name!r}"
                    )
                files_to_copy[source.name] = source

        destination.mkdir(parents=True, exist_ok=True)
        copied = []
        for filename, source in sorted(files_to_copy.items()):
            target = destination / filename
            shutil.copy2(source, target)
            copied.append(target)
            print(f"Copied: {target}")
    print(f"Downloaded {len(copied)} benchmark result file(s) from run {run_id}.")
    return copied


def negative_integer(value: str) -> int:
    try:
        parsed = int(value)
    except ValueError as error:
        raise argparse.ArgumentTypeError("must be an integer") from error
    if parsed >= 0:
        raise argparse.ArgumentTypeError("must be a negative integer")
    return parsed


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "run_offset",
        nargs="?",
        type=negative_integer,
        help="how many runs back from the latest to download (negative integer)",
    )
    args = parser.parse_args(argv)
    download_latest_benchmarks(run_offset=args.run_offset or 0)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
