#!/usr/bin/env python3
"""Run available package test coverage collectors and write a Markdown report."""

from __future__ import annotations

import argparse
import gzip
import json
import os
import re
import shlex
import shutil
import subprocess
import sys
import tempfile
import threading
import time
import xml.etree.ElementTree as ET
from dataclasses import dataclass
from datetime import date
from pathlib import Path
from typing import Callable

ROOT = Path(__file__).resolve().parent.parent


@dataclass
class Module:
    package: str
    language: str
    path: Path
    metric: str
    covered: int | None = None
    total: int | None = None
    percent: float | None = None
    status: str = "Not measured"
    detail: str = ""

    @property
    def key(self) -> Path:
        return self.path.resolve()


def workspace_packages(root: Path = ROOT) -> list[dict]:
    result = subprocess.run(
        ["cargo", "metadata", "--locked", "--no-deps", "--format-version", "1"],
        cwd=root,
        capture_output=True,
        text=True,
        errors="replace",
        check=True,
    )
    metadata = json.loads(result.stdout)
    workspace_members = set(metadata["workspace_members"])
    return [
        package
        for package in metadata["packages"]
        if package["id"] in workspace_members
    ]


def package_rust_roots(packages: list[dict], root: Path) -> dict[Path, str]:
    roots: dict[Path, str] = {}
    for package in packages:
        package_root = Path(package["manifest_path"]).resolve().parent
        src = package_root / "src"
        if src.is_dir():
            roots[src.resolve()] = package["name"]
    return roots


def discover_modules(
    root: Path = ROOT, packages: list[dict] | None = None
) -> list[Module]:
    packages = workspace_packages(root) if packages is None else packages
    modules: list[Module] = []
    rust_roots = package_rust_roots(packages, root)
    for src, package in rust_roots.items():
        modules.extend(
            Module(package, "Rust", path, "lines")
            for path in sorted(src.rglob("*.rs"))
            if "target" not in path.parts
        )

    roots = (
        ("pyzarlib", "Python", "bindings/pyzarlib/python/pyzarlib", ("*.py",), "lines"),
        (
            "wasizarlib-node",
            "JavaScript",
            "bindings/wasizarlib/nodejs",
            ("*.js", "*.mjs", "*.cjs"),
            "lines",
        ),
        (
            "jzarlib-ffm",
            "Java",
            "bindings/jzarlib-ffm/src/main/java",
            ("*.java",),
            "lines",
        ),
        (
            "jzarlib-jni",
            "Java",
            "bindings/jzarlib-jni/src/main/java",
            ("*.java",),
            "lines",
        ),
        ("ZarLib", "C#", "bindings/csharpzarlib/ZarLib", ("*.cs",), "lines"),
        ("gozarlib", "Go", "bindings/gozarlib", ("*.go",), "statements"),
        ("luazarlib", "Lua", "bindings/luazarlib", ("*.lua",), "lines"),
        ("luazarlib", "C", "bindings/luazarlib/src", ("*.c",), "lines"),
        (
            "cxxzarlib",
            "C++",
            "bindings/cxxzarlib/src",
            ("*.cpp", "*.cc", "*.cxx"),
            "lines",
        ),
    )
    for package, language, relative_root, patterns, metric in roots:
        source_root = root / relative_root
        if not source_root.is_dir():
            continue
        for pattern in patterns:
            for path in sorted(source_root.rglob(pattern)):
                relative_parts = path.relative_to(source_root).parts
                if any(
                    part
                    in {
                        "test",
                        "tests",
                        "examples",
                        "node_modules",
                        "dist",
                        "target",
                        "bin",
                        "obj",
                        "__pycache__",
                    }
                    for part in relative_parts
                ):
                    continue
                if path.name.endswith("_test.go"):
                    continue
                modules.append(Module(package, language, path, metric))
    return modules


def resolve_report_path(filename: str, root: Path) -> Path:
    path = Path(filename)
    return (path if path.is_absolute() else root / path).resolve()


def apply_counts(
    modules: list[Module],
    path: Path,
    covered: int,
    total: int,
    metric: str,
) -> None:
    module = next(
        (
            item
            for item in modules
            if item.key == path.resolve() and item.metric == metric
        ),
        None,
    )
    if module is None:
        return
    if type(covered) is not int or type(total) is not int or not 0 <= covered <= total:
        module.status = "Invalid report"
        module.detail = f"invalid {metric} counts: {covered}/{total}"
        return
    module.covered = covered
    module.total = total
    module.status = "Measured"
    module.detail = ""


def parse_llvm_cov(report: dict, modules: list[Module], root: Path = ROOT) -> None:
    data = report.get("data")
    if not isinstance(data, list) or len(data) != 1:
        raise ValueError("expected exactly one cargo-llvm-cov data set")
    seen: set[Path] = set()
    for entry in data[0].get("files", []):
        path = resolve_report_path(entry["filename"], root)
        if path not in {module.key for module in modules if module.language == "Rust"}:
            continue
        if path in seen:
            raise ValueError(f"duplicate Rust coverage entry: {path}")
        seen.add(path)
        lines = entry["summary"]["lines"]
        apply_counts(modules, path, lines["covered"], lines["count"], "lines")
    for module in modules:
        if module.language == "Rust" and module.status == "Not measured":
            module.detail = "No instrumented lines found; module may not be compiled by the selected tests."


def parse_coverage_py(report: dict, modules: list[Module], root: Path = ROOT) -> None:
    for filename, entry in report.get("files", {}).items():
        path = resolve_report_path(filename, root)
        module = next(
            (
                item
                for item in modules
                if item.language == "Python" and item.key == path
            ),
            None,
        )
        if module is None:
            parts = Path(filename).parts
            package_index = next(
                (
                    index
                    for index in range(len(parts) - 1, -1, -1)
                    if parts[index] == "pyzarlib"
                ),
                None,
            )
            if package_index is not None:
                relative_parts = parts[package_index:]
                module = next(
                    (
                        item
                        for item in modules
                        if item.language == "Python"
                        and item.path.parts[-len(relative_parts) :] == relative_parts
                    ),
                    None,
                )
        if module is None:
            continue
        summary = entry["summary"]
        apply_counts(
            modules,
            module.path,
            summary["covered_lines"],
            summary["num_statements"],
            "lines",
        )


def parse_go_profile(text: str, modules: list[Module], root: Path = ROOT) -> None:
    counts: dict[Path, list[int]] = {}
    package_root = root / "bindings/gozarlib"
    module_prefix = ""
    go_mod = package_root / "go.mod"
    if go_mod.is_file():
        module_match = re.search(
            r"(?m)^\s*module\s+(\S+)", go_mod.read_text(encoding="utf-8")
        )
        if module_match:
            module_prefix = module_match.group(1).rstrip("/") + "/"
    for line in text.splitlines():
        if line.startswith("mode:"):
            continue
        match = re.fullmatch(r"(.+):\d+\.\d+,\d+\.\d+ (\d+) (\d+)", line)
        if match is None:
            raise ValueError(f"invalid Go coverage profile line: {line}")
        reported_path = match[1]
        if module_prefix and reported_path.startswith(module_prefix):
            reported_path = reported_path.removeprefix(module_prefix)
            path = resolve_report_path(reported_path, package_root)
        else:
            path = resolve_report_path(reported_path, root)
        module = next(
            (item for item in modules if item.language == "Go" and item.key == path),
            None,
        )
        if module is None:
            continue
        key = module.key
        totals = counts.setdefault(key, [0, 0])
        statements, hit = int(match[2]), int(match[3])
        totals[1] += statements
        if hit > 0:
            totals[0] += statements
    for path, (covered, total) in counts.items():
        apply_counts(modules, path, covered, total, "statements")


def parse_cobertura(
    xml_path: Path,
    modules: list[Module],
    language: str,
    source_root: Path | None = None,
) -> None:
    root = ET.parse(xml_path).getroot()
    counts: dict[Path, dict[int, bool]] = {}
    for cls in root.findall(".//class"):
        filename = cls.get("filename")
        if not filename:
            continue
        path = resolve_report_path(filename, source_root or xml_path.parent)
        module = next(
            (
                item
                for item in modules
                if item.language == language and item.key == path
            ),
            None,
        )
        if module is None:
            continue
        lines = counts.setdefault(path, {})
        for line in cls.findall("./lines/line"):
            number = int(line.attrib["number"])
            hits = int(line.attrib["hits"])
            if number < 1 or hits < 0:
                raise ValueError(f"invalid Cobertura line data for {path}")
            lines[number] = lines.get(number, False) or hits > 0
    for path, lines in counts.items():
        apply_counts(modules, path, sum(lines.values()), len(lines), "lines")


def run(
    command: list[str],
    *,
    cwd: Path,
    env: dict[str, str] | None = None,
    timeout: int = 3600,
    stream_output: bool = False,
) -> subprocess.CompletedProcess[str]:
    display_command = (
        subprocess.list2cmdline(command) if os.name == "nt" else shlex.join(command)
    )
    print(f"  Running: {display_command}", file=sys.stderr, flush=True)
    if stream_output:
        process = subprocess.Popen(
            command,
            cwd=cwd,
            env=env,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            text=True,
            errors="replace",
            bufsize=1,
        )
        output: list[str] = []

        def forward_output() -> None:
            if process.stdout is None:
                return
            with process.stdout:
                for line in process.stdout:
                    output.append(line)
                    print(line, end="", file=sys.stderr, flush=True)

        reader = threading.Thread(target=forward_output, daemon=True)
        reader.start()
        started = time.monotonic()
        try:
            while True:
                remaining = timeout - (time.monotonic() - started)
                if remaining <= 0:
                    process.kill()
                    process.wait()
                    reader.join()
                    raise subprocess.TimeoutExpired(
                        command, timeout, output="".join(output)
                    )
                try:
                    returncode = process.wait(timeout=min(30, remaining))
                    break
                except subprocess.TimeoutExpired:
                    if process.poll() is not None:
                        returncode = process.returncode
                        break
                    elapsed = time.monotonic() - started
                    print(
                        f"  Still running after {elapsed:.0f}s...",
                        file=sys.stderr,
                        flush=True,
                    )
            reader.join()
        except BaseException:
            if process.poll() is None:
                process.kill()
                process.wait()
            reader.join()
            raise
        result = subprocess.CompletedProcess(command, returncode, "".join(output), "")
    else:
        result = subprocess.run(
            command,
            cwd=cwd,
            env=env,
            capture_output=True,
            text=True,
            errors="replace",
            check=False,
            timeout=timeout,
        )
    print(
        f"  Finished with exit code {result.returncode}.", file=sys.stderr, flush=True
    )
    return result


def command_failure(result: subprocess.CompletedProcess[str]) -> str:
    output = (result.stdout + "\n" + result.stderr).strip().splitlines()
    specific = [
        line.strip()
        for line in output
        if re.search(
            r"(?i)(panicked at|left:|right:|assertion.*failed|FAILED\s+\S+::|"
            r"^--- FAIL:|\[FAIL\]|\[ERROR\])",
            line,
        )
    ]
    diagnostic = (
        " | ".join(specific[-3:])
        if specific
        else next(
            (
                line.strip()
                for line in reversed(output)
                if re.search(
                    r"(?i)(error:|failed|failure|not found|could not|panic|exception)",
                    line,
                )
            ),
            output[-1].strip() if output else "",
        )
    )
    if len(diagnostic) > 300:
        original_length = len(diagnostic)
        match = re.search(
            r"(?i)(error:|failed|failure|not found|could not|panic|exception)",
            diagnostic,
        )
        start = max(0, (match.start() if match else 0) - 100)
        diagnostic = ("..." if start else "") + diagnostic[start : start + 300].rstrip()
        if start + 300 < original_length:
            diagnostic += "..."
    return f"test/coverage command exited {result.returncode}" + (
        f": {diagnostic}" if diagnostic else ""
    )


def ensure_czarlib(root: Path, *, release: bool) -> str | None:
    if sys.platform == "win32":
        library_name = "czarlib.dll"
    elif sys.platform == "darwin":
        library_name = "libczarlib.dylib"
    else:
        library_name = "libczarlib.so"
    profile = "release" if release else "debug"
    library = root / "target" / profile / library_name
    if library.is_file():
        return None
    command = ["cargo", "build", "--locked"]
    if release:
        command.append("--release")
    command.extend(["-p", "czarlib"])
    result = run(command, cwd=root, timeout=1800)
    if result.returncode:
        return command_failure(result)
    if not library.is_file():
        return f"cargo build succeeded but did not produce {library}."
    return None


def mark_unavailable(modules: list[Module], language: str, reason: str) -> None:
    for module in modules:
        if module.language == language and module.status == "Not measured":
            module.status = "Unavailable"
            module.detail = reason


def mark_modules_unavailable(
    modules: list[Module],
    predicate: Callable[[Module], bool],
    reason: str,
) -> None:
    for module in modules:
        if predicate(module) and module.status == "Not measured":
            module.status = "Unavailable"
            module.detail = reason


def collect_rust(modules: list[Module], temp: Path, root: Path) -> None:
    rust_modules = [module for module in modules if module.language == "Rust"]
    if not rust_modules:
        return
    if shutil.which("cargo-llvm-cov") is None:
        mark_unavailable(modules, "Rust", "cargo-llvm-cov is not installed.")
        return
    report_path = temp / "rust-coverage.json"
    env = os.environ.copy()
    env["CARGO_BUILD_RUSTC_WRAPPER"] = ""
    result = run(
        [
            "cargo",
            "llvm-cov",
            "--locked",
            "--workspace",
            "--json",
            "--summary-only",
            "--output-path",
            str(report_path),
        ],
        cwd=root,
        env=env,
        stream_output=True,
    )
    test_failure = command_failure(result) if result.returncode else ""
    if result.returncode:
        report_result = run(
            [
                "cargo",
                "llvm-cov",
                "report",
                "--locked",
                "--json",
                "--summary-only",
                "--output-path",
                str(report_path),
            ],
            cwd=root,
            env=env,
            stream_output=True,
        )
        if report_result.returncode:
            mark_unavailable(
                modules,
                "Rust",
                f"Rust tests failed ({test_failure}); coverage report also failed: {command_failure(report_result)}",
            )
            return
    try:
        parse_llvm_cov(
            json.loads(report_path.read_text(encoding="utf-8")), modules, root
        )
    except (OSError, ValueError, KeyError, TypeError) as error:
        mark_unavailable(
            modules, "Rust", f"Could not parse cargo-llvm-cov report: {error}"
        )
        return
    if test_failure:
        for module in modules:
            if module.language != "Rust":
                continue
            if module.status == "Measured":
                module.detail = f"Rust workspace tests failed ({test_failure}); coverage data was retained."
            else:
                previous = (
                    module.detail or "No coverage data was recorded for this module."
                )
                module.status = "Unavailable"
                module.detail = (
                    f"Rust workspace tests failed ({test_failure}). {previous}"
                )


def collect_python(modules: list[Module], temp: Path, root: Path) -> None:
    source = root / "bindings/pyzarlib"
    relevant = [module for module in modules if module.language == "Python"]
    if not relevant:
        return
    maturin = shutil.which("maturin")
    if maturin is None:
        mark_unavailable(modules, "Python", "maturin is not installed.")
        return
    env, coverage_error = ensure_python_coverage(temp, root)
    if coverage_error:
        mark_unavailable(modules, "Python", coverage_error)
        return
    pytest_error = ensure_python_pytest(temp, root, env)
    if pytest_error:
        mark_unavailable(modules, "Python", pytest_error)
        return
    wheel_dir = temp / "python-wheels"
    install_dir = temp / "python-packages"
    wheel_dir.mkdir()
    result = run(
        [
            maturin,
            "build",
            "--manifest-path",
            str(source / "Cargo.toml"),
            "--interpreter",
            sys.executable,
            "--out",
            str(wheel_dir),
            "--locked",
        ],
        cwd=source,
        timeout=1800,
    )
    if result.returncode:
        mark_unavailable(
            modules,
            "Python",
            f"Could not build the Python binding wheel: {command_failure(result)}",
        )
        return
    wheels = sorted(wheel_dir.glob("*.whl"))
    if not wheels:
        mark_unavailable(
            modules, "Python", "maturin completed without producing a wheel."
        )
        return
    env["COVERAGE_FILE"] = str(temp / ".coverage")
    install = run(
        [
            sys.executable,
            "-m",
            "pip",
            "install",
            "--no-deps",
            "--target",
            str(install_dir),
            str(wheels[-1]),
        ],
        cwd=source,
        env=env,
    )
    if install.returncode:
        mark_unavailable(
            modules,
            "Python",
            f"Could not install the temporary binding wheel: {command_failure(install)}",
        )
        return
    python_path = str(install_dir)
    if env.get("PYTHONPATH"):
        python_path += os.pathsep + env["PYTHONPATH"]
    env["PYTHONPATH"] = python_path
    result = run(
        [
            sys.executable,
            "-m",
            "coverage",
            "run",
            "--branch",
            f"--source={install_dir / 'pyzarlib'}",
            "-m",
            "pytest",
        ],
        cwd=source,
        env=env,
    )
    if result.returncode:
        mark_unavailable(modules, "Python", command_failure(result))
        return
    report_path = temp / "python-coverage.json"
    result = run(
        [sys.executable, "-m", "coverage", "json", "-o", str(report_path)],
        cwd=source,
        env=env,
    )
    if result.returncode:
        mark_unavailable(modules, "Python", command_failure(result))
        return
    try:
        parse_coverage_py(
            json.loads(report_path.read_text(encoding="utf-8")),
            modules,
            source,
        )
    except (OSError, ValueError, KeyError, TypeError) as error:
        mark_unavailable(
            modules, "Python", f"Could not parse coverage.py report: {error}"
        )


def ensure_python_coverage(temp: Path, root: Path) -> tuple[dict[str, str], str | None]:
    env = os.environ.copy()
    command = [sys.executable, "-m", "coverage", "--version"]
    version = run(command, cwd=root, env=env)
    if version.returncode == 0:
        return env, None

    install_dir = temp / "python-coverage"
    print(
        "  coverage.py is missing; installing it into this run's temporary directory.",
        file=sys.stderr,
        flush=True,
    )
    install = run(
        [
            sys.executable,
            "-m",
            "pip",
            "install",
            "--disable-pip-version-check",
            "--target",
            str(install_dir),
            "coverage",
        ],
        cwd=root,
        timeout=900,
    )
    if install.returncode:
        return env, f"Could not install Python coverage.py: {command_failure(install)}"

    python_path = str(install_dir)
    if env.get("PYTHONPATH"):
        python_path += os.pathsep + env["PYTHONPATH"]
    env["PYTHONPATH"] = python_path
    version = run(command, cwd=root, env=env)
    if version.returncode:
        return env, (
            "Python coverage.py was installed but could not be loaded by the active interpreter: "
            f"{command_failure(version)}"
        )
    return env, None


def ensure_python_pytest(temp: Path, root: Path, env: dict[str, str]) -> str | None:
    command = [sys.executable, "-m", "pytest", "--version"]
    version = run(command, cwd=root, env=env)
    if version.returncode == 0:
        return None

    install_dir = temp / "python-pytest"
    print(
        "  pytest is missing; installing it into this run's temporary directory.",
        file=sys.stderr,
        flush=True,
    )
    install = run(
        [
            sys.executable,
            "-m",
            "pip",
            "install",
            "--disable-pip-version-check",
            "--target",
            str(install_dir),
            "pytest",
        ],
        cwd=root,
        env=env,
        timeout=900,
    )
    if install.returncode:
        return f"Could not install pytest: {command_failure(install)}"

    python_path = str(install_dir)
    if env.get("PYTHONPATH"):
        python_path += os.pathsep + env["PYTHONPATH"]
    env["PYTHONPATH"] = python_path
    version = run(command, cwd=root, env=env)
    if version.returncode:
        return (
            f"pytest was installed but could not be loaded: {command_failure(version)}"
        )
    return None


def collect_go(modules: list[Module], temp: Path, root: Path) -> None:
    relevant = [module for module in modules if module.language == "Go"]
    if not relevant:
        return
    if shutil.which("go") is None:
        mark_unavailable(modules, "Go", "Go is not installed.")
        return
    build_error = ensure_czarlib(root, release=False)
    if build_error:
        mark_unavailable(
            modules, "Go", f"Could not build the native C ABI library: {build_error}"
        )
        return
    profile = temp / "go-coverage.out"
    result = run(
        ["go", "test", f"-coverprofile={profile}", "./..."],
        cwd=root / "bindings/gozarlib",
    )
    if result.returncode:
        mark_unavailable(modules, "Go", command_failure(result))
        return
    try:
        parse_go_profile(profile.read_text(encoding="utf-8"), modules, root)
    except (OSError, ValueError) as error:
        mark_unavailable(modules, "Go", f"Could not parse Go coverage profile: {error}")


def node_version_satisfies(version: str, requirement: str) -> bool:
    match = re.search(r">=\s*(\d+)\.(\d+)\.(\d+)", requirement)
    current = re.search(r"v?(\d+)\.(\d+)\.(\d+)", version)
    if match is None or current is None:
        return False
    return tuple(map(int, current.groups())) >= tuple(map(int, match.groups()))


def collect_node(modules: list[Module], temp: Path, root: Path) -> None:
    relevant = [module for module in modules if module.language == "JavaScript"]
    if not relevant:
        return
    package = root / "bindings/wasizarlib/nodejs"
    node = shutil.which("node")
    if node is None:
        mark_unavailable(modules, "JavaScript", "Node.js is not installed.")
        return
    version = run([node, "--version"], cwd=package)
    manifest = json.loads((package / "package.json").read_text(encoding="utf-8"))
    requirement = manifest.get("engines", {}).get("node", "")
    if version.returncode or not node_version_satisfies(
        version.stdout.strip(), requirement
    ):
        mark_unavailable(
            modules,
            "JavaScript",
            f"Package requires Node.js {requirement}; found {version.stdout.strip() or 'unknown version'}.",
        )
        return
    result = run(
        [node, "--test", "--experimental-test-coverage"],
        cwd=package,
        timeout=900,
    )
    if result.returncode:
        mark_unavailable(modules, "JavaScript", command_failure(result))
        return
    parse_node_coverage(result.stdout + "\n" + result.stderr, modules, package)
    if not any(module.status == "Measured" for module in relevant):
        mark_unavailable(
            modules,
            "JavaScript",
            "Node test coverage output did not contain parseable per-file results.",
        )


def collect_java(modules: list[Module], temp: Path, root: Path) -> None:
    relevant = [module for module in modules if module.language == "Java"]
    if not relevant:
        return
    if shutil.which("mvn") is None:
        mark_unavailable(modules, "Java", "Maven is not installed.")
        return
    build_error = ensure_czarlib(root, release=True)
    if build_error:
        mark_unavailable(
            modules, "Java", f"Could not build the native C ABI library: {build_error}"
        )
        return
    for artifact in ("jzarlib-ffm", "jzarlib-jni"):
        package = root / "bindings" / artifact
        data_file = temp / f"{artifact}-jacoco.exec"
        xml_path = package / "target/site/jacoco/jacoco.xml"
        if artifact == "jzarlib-jni":
            native_build = run(
                ["sh", "build-native.sh", "--skip-czarlib-build"],
                cwd=package,
                timeout=300,
            )
            if native_build.returncode:
                mark_modules_unavailable(
                    modules,
                    lambda module: module.language == "Java"
                    and module.path.is_relative_to(package),
                    command_failure(native_build),
                )
                continue
        xml_path.unlink(missing_ok=True)
        result = run(
            [
                "mvn",
                "--batch-mode",
                "--no-transfer-progress",
                "org.jacoco:jacoco-maven-plugin:0.8.14:prepare-agent",
                "test",
                "org.jacoco:jacoco-maven-plugin:0.8.14:report",
                f"-Djacoco.destFile={data_file}",
                f"-Djacoco.dataFile={data_file}",
            ],
            cwd=package,
            timeout=1800,
        )
        if result.returncode:
            mark_modules_unavailable(
                modules,
                lambda module: module.language == "Java"
                and module.path.is_relative_to(package),
                command_failure(result),
            )
            continue
        if not xml_path.is_file():
            mark_modules_unavailable(
                modules,
                lambda module: module.language == "Java"
                and module.path.is_relative_to(package),
                "JaCoCo did not produce target/site/jacoco/jacoco.xml.",
            )
            continue
        try:
            parse_jacoco(xml_path, modules, package)
        except (OSError, ET.ParseError, ValueError, KeyError) as error:
            mark_modules_unavailable(
                modules,
                lambda module: module.language == "Java"
                and module.path.is_relative_to(package),
                f"Could not parse JaCoCo report: {error}",
            )


def parse_jacoco(xml_path: Path, modules: list[Module], package_root: Path) -> None:
    xml = ET.parse(xml_path).getroot()
    for package in xml.findall(".//package"):
        package_name = package.get("name", "")
        for source in package.findall("./sourcefile"):
            filename = source.get("name")
            line_counter = source.find("./counter[@type='LINE']")
            if not filename or line_counter is None:
                continue
            path = (package_root / "src/main/java" / package_name / filename).resolve()
            covered = int(line_counter.get("covered", "0"))
            missed = int(line_counter.get("missed", "0"))
            apply_counts(modules, path, covered, covered + missed, "lines")


def parse_node_coverage(text: str, modules: list[Module], package_root: Path) -> None:
    relevant = [module for module in modules if module.language == "JavaScript"]
    for line in text.splitlines():
        line = re.sub(r"\x1b\[[0-9;]*m", "", line)
        if "|" not in line:
            continue
        fields = [field.strip().removeprefix("ℹ").strip() for field in line.split("|")]
        if len(fields) < 2 or not re.search(r"\.(?:js|mjs|cjs)$", fields[0]):
            continue
        value = fields[1].removesuffix("%")
        if re.fullmatch(r"\d+(?:\.\d+)?", value) is None:
            continue
        path = resolve_report_path(fields[0], package_root)
        module = next((item for item in relevant if item.key == path), None)
        if module is not None:
            module.percent = float(value)
            module.status = "Measured"


def collect_dotnet(modules: list[Module], temp: Path, root: Path) -> None:
    relevant = [module for module in modules if module.language == "C#"]
    if not relevant:
        return
    if shutil.which("dotnet") is None:
        mark_unavailable(modules, "C#", ".NET SDK is not installed.")
        return
    project = root / "bindings/csharpzarlib/ZarLib.Tests/ZarLib.Tests.csproj"
    project_xml = ET.parse(project).getroot()
    has_coverlet = any(
        reference.get("Include", "").lower() == "coverlet.collector"
        for reference in project_xml.iter("PackageReference")
    )
    if not has_coverlet:
        mark_unavailable(
            modules,
            "C#",
            "The test project does not reference Coverlet, required for its XPlat Code Coverage collector.",
        )
        return
    build_error = ensure_czarlib(root, release=False)
    if build_error:
        mark_unavailable(
            modules, "C#", f"Could not build the native C ABI library: {build_error}"
        )
        return
    restore = run(
        ["dotnet", "restore", str(project), "--ignore-failed-sources"],
        cwd=root,
        timeout=1800,
    )
    if restore.returncode:
        mark_unavailable(modules, "C#", command_failure(restore))
        return
    result = run(
        [
            "dotnet",
            "test",
            str(project),
            "--no-restore",
            "--collect:XPlat Code Coverage",
            "--results-directory",
            str(temp / "dotnet-results"),
        ],
        cwd=root,
        timeout=1800,
    )
    reports = sorted((temp / "dotnet-results").glob("**/coverage.cobertura.xml"))
    if result.returncode:
        mark_unavailable(modules, "C#", command_failure(result))
    elif not reports:
        mark_unavailable(
            modules,
            "C#",
            "Coverlet collector is not installed or produced no Cobertura report.",
        )
    else:
        try:
            parse_cobertura(
                reports[-1], modules, "C#", project.parent.parent / "ZarLib"
            )
        except (OSError, ET.ParseError, ValueError, KeyError) as error:
            mark_unavailable(modules, "C#", f"Could not parse Coverlet report: {error}")


def ensure_luacov(
    interpreter: str, temp: Path, root: Path, env: dict[str, str]
) -> str | None:
    command = [interpreter, "-e", "require('luacov.runner')"]
    check = run(command, cwd=root, env=env)
    if check.returncode == 0:
        return None

    luarocks = shutil.which("luarocks")
    if luarocks is None:
        return "LuaCov is unavailable and LuaRocks is not installed."
    tree = temp / "luarocks"
    print(
        "  LuaCov is missing; installing it into this run's temporary directory.",
        file=sys.stderr,
        flush=True,
    )
    install = run(
        [
            luarocks,
            "--lua-version=5.4",
            f"--tree={tree}",
            "install",
            "luacov",
        ],
        cwd=root,
        env=env,
        timeout=900,
    )
    if install.returncode:
        return f"Could not install LuaCov: {command_failure(install)}"

    lua_share = tree / "share/lua/5.4"
    lua_lib = tree / "lib/lua/5.4"
    env["LUA_PATH"] = ";".join(
        (
            str(lua_share / "?.lua"),
            str(lua_share / "?/init.lua"),
            env.get("LUA_PATH", ""),
        )
    )
    env["LUA_CPATH"] = ";".join(
        (
            str(lua_lib / "?.so"),
            env.get("LUA_CPATH", ""),
        )
    )
    check = run(command, cwd=root, env=env)
    if check.returncode:
        return f"LuaCov was installed but could not be loaded: {command_failure(check)}"
    return None


def parse_luacov_report(report: str, modules: list[Module], source: Path) -> None:
    summary = report.partition("Summary")[2]
    row_pattern = re.compile(r"^\s*(.*?)\s+(\d+)\s+(\d+)\s+(\d+(?:\.\d+)?)%\s*$")
    for line in summary.splitlines():
        match = row_pattern.match(line)
        if (
            match
            and resolve_report_path(match.group(1), source.parent) == source.resolve()
        ):
            covered, missed = int(match.group(2)), int(match.group(3))
            apply_counts(modules, source, covered, covered + missed, "lines")
            return
    mark_unavailable(
        modules,
        "Lua",
        f"LuaCov report did not contain line counts for {source}.",
    )


def collect_lua(modules: list[Module], temp: Path, root: Path) -> None:
    relevant = [module for module in modules if module.language == "Lua"]
    if not relevant:
        return
    interpreter = shutil.which("lua5.4") or shutil.which("lua")
    if interpreter is None:
        mark_unavailable(modules, "Lua", "Lua 5.4 interpreter is not installed.")
        return
    package = root / "bindings/luazarlib"
    module_dir = temp / "lua-c-module"
    if not (module_dir / "_luazarlib.so").is_file():
        mark_unavailable(
            modules,
            "Lua",
            "The Lua native module was not built; Lua coverage requires the Lua binding test build.",
        )
        return
    source = package / "luazarlib.lua"
    env = os.environ.copy()
    env["LUA_PATH"] = f"{package / '?.lua'};;"
    env["LUA_CPATH"] = f"{module_dir / '?.so'};;"
    native_path = str(root / "target/debug")
    if env.get("LD_LIBRARY_PATH"):
        native_path += os.pathsep + env["LD_LIBRARY_PATH"]
    env["LD_LIBRARY_PATH"] = native_path

    luacov_error = ensure_luacov(interpreter, temp, root, env)
    if luacov_error:
        mark_unavailable(modules, "Lua", luacov_error)
        return

    stats_path = temp / "luacov.stats"
    report_path = temp / "luacov.report"
    config_path = temp / "luacov.config.lua"
    config_path.write_text(
        "return {\n"
        f"  statsfile = {json.dumps(str(stats_path), ensure_ascii=False)},\n"
        f"  reportfile = {json.dumps(str(report_path), ensure_ascii=False)},\n"
        f"  modules = {{ luazarlib = {json.dumps(str(source), ensure_ascii=False)} }},\n"
        "}\n",
        encoding="utf-8",
    )
    env["LUACOV_CONFIG"] = str(config_path)
    for test in (
        "test.lua",
        "test_compressed_stream.lua",
        "test_recovery_stream.lua",
        "test_rename.lua",
    ):
        result = run(
            [interpreter, "-lluacov", f"tests/{test}"],
            cwd=package,
            env=env,
            timeout=1800,
        )
        if result.returncode:
            mark_unavailable(
                modules,
                "Lua",
                f"LuaCov test {test} failed: {command_failure(result)}",
            )
            return

    result = run(
        [interpreter, "-e", "require('luacov.reporter').report()"],
        cwd=package,
        env=env,
        timeout=900,
    )
    if result.returncode:
        mark_unavailable(
            modules,
            "Lua",
            f"Could not generate LuaCov report: {command_failure(result)}",
        )
        return
    try:
        parse_luacov_report(report_path.read_text(encoding="utf-8"), modules, source)
    except OSError as error:
        mark_unavailable(modules, "Lua", f"Could not read LuaCov report: {error}")


def parse_gcov(reports: list[dict], modules: list[Module]) -> None:
    relevant = {
        module.key: module for module in modules if module.language in {"C", "C++"}
    }
    counts: dict[Path, dict[int, bool]] = {}
    for report in reports:
        working_directory = Path(report["current_working_directory"])
        for entry in report["files"]:
            path = resolve_report_path(entry["file"], working_directory)
            if path not in relevant:
                continue
            lines = counts.setdefault(path, {})
            for line in entry["lines"]:
                number, count = line["line_number"], line["count"]
                if (
                    type(number) is not int
                    or number < 1
                    or type(count) is not int
                    or count < 0
                ):
                    raise ValueError(f"invalid gcov line data for {path}")
                lines[number] = lines.get(number, False) or count > 0
    for path, lines in counts.items():
        if lines:
            apply_counts(modules, path, sum(lines.values()), len(lines), "lines")


def collect_gcov_reports(notes: list[Path], gcov: str, report_dir: Path) -> list[dict]:
    report_dir.mkdir(parents=True)
    reports = []
    for note in notes:
        if not note.with_suffix(".gcda").is_file():
            continue
        result = run([gcov, "--json-format", str(note)], cwd=report_dir, timeout=900)
        if result.returncode:
            raise ValueError(f"gcov failed: {command_failure(result)}")
        files = list(report_dir.glob("*.gcov.json.gz"))
        if len(files) != 1:
            raise ValueError(
                f"gcov did not produce exactly one report for {note.name}."
            )
        with gzip.open(files[0], "rt", encoding="utf-8") as report:
            reports.append(json.load(report))
        files[0].unlink()
    return reports


def collect_c(modules: list[Module], temp: Path, root: Path) -> None:
    relevant = [module for module in modules if module.language == "C"]
    if not relevant:
        return
    if not sys.platform.startswith("linux"):
        mark_unavailable(
            modules, "C", "C gcov collection is currently supported on Linux only."
        )
        return
    compiler, gcov, pkg_config = (
        shutil.which("gcc"),
        shutil.which("gcov"),
        shutil.which("pkg-config"),
    )
    if compiler is None or gcov is None:
        mark_unavailable(
            modules, "C", "GCC and matching gcov are required for C coverage."
        )
        return
    if pkg_config is None:
        mark_unavailable(
            modules,
            "C",
            "pkg-config is required to locate Lua 5.4 headers and libraries.",
        )
        return
    interpreter = shutil.which("lua5.4")
    if interpreter is None:
        mark_unavailable(modules, "C", "Lua 5.4 is required to run the binding tests.")
        return
    build_error = ensure_czarlib(root, release=False)
    if build_error:
        mark_unavailable(
            modules, "C", f"Could not build the native C ABI library: {build_error}"
        )
        return

    package = root / "bindings/luazarlib"
    source = package / "src/luazarlib.c"
    module_dir = temp / "lua-c-module"
    module_dir.mkdir(parents=True)
    flags = run([pkg_config, "--cflags", "lua5.4"], cwd=package)
    libs = run([pkg_config, "--libs", "lua5.4"], cwd=package)
    if flags.returncode or libs.returncode:
        result = flags if flags.returncode else libs
        mark_unavailable(
            modules,
            "C",
            f"Could not locate Lua 5.4 development files with pkg-config: {command_failure(result)}",
        )
        return

    object_file = module_dir / "luazarlib.o"
    result = run(
        [
            compiler,
            "-O0",
            "--coverage",
            "-std=c11",
            "-Wall",
            "-Wextra",
            "-Werror",
            "-pthread",
            "-fPIC",
            *shlex.split(flags.stdout),
            "-I",
            str(root / "bindings/czarlib/include"),
            "-c",
            str(source),
            "-o",
            str(object_file),
        ],
        cwd=package,
        timeout=900,
    )
    if result.returncode:
        mark_unavailable(
            modules,
            "C",
            f"Could not build instrumented Lua binding: {command_failure(result)}",
        )
        return

    library = module_dir / "_luazarlib.so"
    result = run(
        [
            compiler,
            "--coverage",
            "-pthread",
            "-shared",
            str(object_file),
            "-L",
            str(root / "target/debug"),
            "-lczarlib",
            *shlex.split(libs.stdout),
            "-o",
            str(library),
        ],
        cwd=package,
        timeout=900,
    )
    if result.returncode:
        mark_unavailable(
            modules,
            "C",
            f"Could not link instrumented Lua binding: {command_failure(result)}",
        )
        return

    env = os.environ.copy()
    env["LUA_PATH"] = f"{package / '?.lua'};;"
    env["LUA_CPATH"] = f"{module_dir / '?.so'};;"
    native_path = str(root / "target/debug")
    if env.get("LD_LIBRARY_PATH"):
        native_path += os.pathsep + env["LD_LIBRARY_PATH"]
    env["LD_LIBRARY_PATH"] = native_path
    for test in (
        "test.lua",
        "test_compressed_stream.lua",
        "test_recovery_stream.lua",
        "test_rename.lua",
    ):
        result = run([interpreter, f"tests/{test}"], cwd=package, env=env, timeout=1800)
        if result.returncode:
            mark_unavailable(
                modules,
                "C",
                f"Lua binding test {test} failed: {command_failure(result)}",
            )
            return

    notes = sorted(module_dir.glob("*.gcno"))
    if not notes:
        mark_unavailable(
            modules, "C", "Instrumented Lua binding produced no gcov notes."
        )
        return
    reports = collect_gcov_reports(notes, gcov, temp / "lua-gcov")
    if not reports:
        mark_unavailable(modules, "C", "Lua binding tests produced no gcov data.")
        return
    parse_gcov(reports, modules)
    mark_unavailable(
        modules, "C", "No executed gcov data was produced for this C module."
    )


def collect_cpp(modules: list[Module], temp: Path, root: Path) -> None:
    relevant = [module for module in modules if module.language == "C++"]
    if not relevant:
        return
    if not sys.platform.startswith("linux"):
        mark_unavailable(
            modules, "C++", "C++ gcov collection is currently supported on Linux only."
        )
        return
    compiler, gcov = shutil.which("g++"), shutil.which("gcov")
    if compiler is None or gcov is None:
        mark_unavailable(
            modules, "C++", "GCC g++ and matching gcov are required for C++ coverage."
        )
        return

    build_dir = temp / "cxx-target"
    env = os.environ.copy()
    env["ZAR_CXX_GCOV"] = "1"
    env["CXX"] = compiler
    env["CARGO_BUILD_RUSTC_WRAPPER"] = ""
    result = run(
        [
            "cargo",
            "build",
            "--locked",
            "--profile",
            "test",
            "-p",
            "cxxzarlib",
            "--target-dir",
            str(build_dir),
        ],
        cwd=root,
        env=env,
        timeout=3600,
    )
    if result.returncode:
        mark_unavailable(
            modules,
            "C++",
            f"Could not build instrumented C++ binding: {command_failure(result)}",
        )
        return
    library = build_dir / "debug/libcxxzarlib.a"
    includes = [
        path
        for path in (build_dir / "debug/build").rglob("cxxbridge/include")
        if (path / "cxxzarlib/src/lib.rs.h").is_file()
        and (path / "rust/cxx.h").is_file()
    ]
    if not library.is_file() or len(includes) != 1:
        mark_unavailable(
            modules,
            "C++",
            "Instrumented static library or unique CXX bridge headers not found.",
        )
        return
    tests = root / "bindings/cxxzarlib/tests"
    for name in ("test_cpp_api", "test_stream", "test_stream_bridge", "test_recovery"):
        executable = temp / name
        result = run(
            [
                compiler,
                "-std=c++17",
                "--coverage",
                "-Wall",
                "-Wextra",
                "-Werror",
                "-I",
                str(root / "bindings/cxxzarlib/include"),
                "-I",
                str(includes[0]),
                str(tests / f"{name}.cpp"),
                str(library),
                "-ldl",
                "-lpthread",
                "-lm",
                "-o",
                str(executable),
            ],
            cwd=root,
            timeout=900,
        )
        if result.returncode:
            mark_unavailable(
                modules, "C++", f"Could not build {name}: {command_failure(result)}"
            )
            return
        result = run([str(executable)], cwd=temp, timeout=1800)
        if result.returncode:
            mark_unavailable(
                modules, "C++", f"{name} failed: {command_failure(result)}"
            )
            return

    notes = sorted((build_dir / "debug/build").rglob("*.gcno"))
    if not notes:
        mark_unavailable(
            modules, "C++", "Instrumented C++ build produced no gcov notes."
        )
        return
    reports = collect_gcov_reports(notes, gcov, temp / "gcov")
    if not reports:
        mark_unavailable(
            modules, "C++", "No executed gcov data was produced for this C++ module."
        )
        return
    parse_gcov(reports, modules)
    mark_unavailable(
        modules, "C++", "No executed gcov data was produced for this C++ module."
    )


def collect_safely(
    modules: list[Module],
    languages: tuple[str, ...],
    collector: Callable[..., None],
    *args: object,
) -> None:
    try:
        collector(modules, *args)
    except (
        OSError,
        ValueError,
        KeyError,
        TypeError,
        ET.ParseError,
        subprocess.SubprocessError,
    ) as error:
        for language in languages:
            mark_unavailable(modules, language, f"Coverage collector failed: {error}")


def summarize(
    module_list: list[Module],
    root: Path = ROOT,
) -> list[tuple[str, str, str, str, str, str]]:
    groups: dict[tuple[str, str], list[Module]] = {}
    for module in module_list:
        groups.setdefault((module.package, module.language), []).append(module)
    rows: list[tuple[str, str, str, str, str, str]] = []
    for (package, language), modules in sorted(groups.items()):
        measured = [
            module
            for module in modules
            if module.covered is not None and module.total is not None
        ]
        measured_percent = [
            module.percent for module in modules if module.percent is not None
        ]
        if measured:
            covered = sum(module.covered or 0 for module in measured)
            total = sum(module.total or 0 for module in measured)
            percentage = "n/a" if total == 0 else f"{covered / total * 100:.2f}%"
            ratio = f"{covered}/{total}"
            status = "Measured" if len(measured) == len(modules) else "Partial"
            details = sorted({module.detail for module in modules if module.detail})
            if status != "Measured":
                details.insert(
                    0, f"{len(modules) - len(measured)} module(s) not measured."
                )
            detail = " ".join(details)
        elif measured_percent:
            ratio = "—"
            percentage = (
                f"{sum(measured_percent) / len(measured_percent):.2f}% avg/file"
            )
            status = "Measured" if len(measured_percent) == len(modules) else "Partial"
            detail = "Node reports line percentages without line counts."
        else:
            ratio = percentage = "n/a"
            status = "Unavailable"
            details = sorted({module.detail for module in modules if module.detail})
            detail = " ".join(details) if details else "No coverage result."
        rows.append(
            (
                package,
                "**Package total**",
                language,
                ratio,
                percentage,
                f"{status}. {detail}".strip(),
            )
        )
        for module in sorted(modules, key=lambda item: item.path.as_posix()):
            try:
                relative = module.path.resolve().relative_to(root.resolve()).as_posix()
            except ValueError:
                relative = module.path.as_posix()
            if module.covered is None or module.total is None:
                ratio = percentage = "n/a"
                if module.percent is not None:
                    ratio = "—"
                    percentage = f"{module.percent:.2f}%"
            else:
                ratio = f"{module.covered}/{module.total}"
                percentage = (
                    f"{module.covered / module.total * 100:.2f}%"
                    if module.total
                    else "n/a"
                )
            rows.append(
                (
                    package,
                    relative,
                    language,
                    ratio,
                    percentage,
                    f"{module.status}. {module.detail}".strip(),
                )
            )
    return rows


def markdown(
    module_list: list[Module],
    generated: date | None = None,
    root: Path = ROOT,
) -> str:
    generated = generated or date.today()
    lines = [
        "# Test coverage",
        "",
        f"Generated: {generated.isoformat()}",
        "",
        "Coverage is collected from package tests where a collector is available. Rust, Python, Java, C#, and C++ use lines; Go uses statements. Node reports percentage-only line coverage, so its package total is the unweighted average of measured files. Unavailable measurements are listed with a reason.",
        "",
        "| Package | Module | Language | Covered / total | Coverage | Status |",
        "| --- | --- | --- | ---: | ---: | --- |",
    ]
    for package, module, language, ratio, percentage, status in summarize(
        module_list, root
    ):
        fields = [package, module, language, ratio, percentage, status]
        lines.append(
            "| "
            + " | ".join(
                value.replace("|", r"\|").replace("\n", " ") for value in fields
            )
            + " |"
        )
    unavailable = sum(module.status != "Measured" for module in module_list)
    lines.extend(
        [
            "",
            f"Modules without a complete measurement: {unavailable} of {len(module_list)}.",
        ]
    )
    if any(
        module.detail.startswith("Rust workspace tests failed")
        for module in module_list
    ):
        lines.append(
            "The Rust workspace test command failed; coverage collected from completed tests is retained where available."
        )
    return "\n".join(lines) + "\n"


def main(argv: list[str] | None = None, *, root: Path = ROOT) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "-o",
        "--output",
        type=Path,
        default=root / "doc/test-coverage.md",
        help="Markdown report path (default: doc/test-coverage.md)",
    )
    args = parser.parse_args(argv)
    try:
        total_steps = 11
        print(
            f"[1/{total_steps}] Discovering workspace packages and modules...",
            file=sys.stderr,
            flush=True,
        )
        packages = workspace_packages(root)
        modules = discover_modules(root, packages)
        print(f"  Discovered {len(modules)} modules.", file=sys.stderr, flush=True)
        with tempfile.TemporaryDirectory(prefix="zar-test-coverage-") as directory:
            temp = Path(directory)
            collectors: list[
                tuple[str, tuple[str, ...], Callable[..., None], tuple[object, ...]]
            ] = [
                ("Rust", ("Rust",), collect_rust, (temp, root)),
                ("Python", ("Python",), collect_python, (temp, root)),
                ("Go", ("Go",), collect_go, (temp, root)),
                ("Node.js", ("JavaScript",), collect_node, (temp, root)),
                ("Java", ("Java",), collect_java, (temp, root)),
                ("C#", ("C#",), collect_dotnet, (temp, root)),
                ("C", ("C",), collect_c, (temp, root)),
                ("Lua", ("Lua",), collect_lua, (temp, root)),
                ("C++", ("C++",), collect_cpp, (temp, root)),
            ]
            for step, (name, languages, collector, collector_args) in enumerate(
                collectors, start=2
            ):
                print(
                    f"[{step}/{total_steps}] Collecting {name} coverage...",
                    file=sys.stderr,
                    flush=True,
                )
                collect_safely(modules, languages, collector, *collector_args)
                print(f"  Finished {name} coverage.", file=sys.stderr, flush=True)
        print(
            f"[{total_steps}/{total_steps}] Writing Markdown report...",
            file=sys.stderr,
            flush=True,
        )
        output = args.output if args.output.is_absolute() else root / args.output
        output.parent.mkdir(parents=True, exist_ok=True)
        output.write_text(markdown(modules, root=root), encoding="utf-8")
    except (
        OSError,
        ValueError,
        KeyError,
        TypeError,
        json.JSONDecodeError,
        subprocess.SubprocessError,
    ) as error:
        print(f"coverage report error: {error}", file=sys.stderr)
        return 2
    print(f"Wrote coverage report to {output}")
    incomplete = [module for module in modules if module.status != "Measured"]
    print(f"Measured {len(modules) - len(incomplete)} of {len(modules)} modules.")
    test_failures = any(
        module.detail.startswith("Rust workspace tests failed") for module in modules
    )
    if test_failures:
        print(
            "One or more Rust tests failed; see the report for the affected packages."
        )
    return int(bool(incomplete or test_failures))


if __name__ == "__main__":
    sys.exit(main())
